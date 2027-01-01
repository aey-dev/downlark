use std::cmp::Ordering;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use flate2::read::DeflateDecoder;
use futures_util::StreamExt;
use sha2::{Digest, Sha256};

use crate::engine::external::ToolKind;
use crate::engine::{http_client_with_opts, managed_tools_dir};

const MAX_RELEASE_JSON_BYTES: usize = 512 * 1024;
const MAX_SUMS_BYTES: usize = 512 * 1024;
const MAX_DOWNLOAD_BYTES: u64 = 512 * 1024 * 1024;
const MAX_ZIP_EXTRACT_BYTES: u64 = 1024 * 1024 * 1024;
const MAX_ZIP_ENTRIES: usize = 4096;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Strict SemVer representation supporting optional `-beta[.N]` / `-rc[.N]` / `-alpha[.N]` pre-release tags.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemVer {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
    /// `None` = stable release (sorts higher than any pre-release of the same core version).
    pub pre_kind: Option<String>,
    pub pre_num: u32,
}

impl SemVer {
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        let without_v = trimmed
            .strip_prefix('v')
            .or_else(|| trimmed.strip_prefix('V'))
            .unwrap_or(trimmed);
        let core_and_pre = without_v.split('+').next().unwrap_or(without_v);
        let (core, pre) = match core_and_pre.split_once('-') {
            Some((c, p)) => (c, Some(p)),
            None => (core_and_pre, None),
        };
        let mut parts = core.split('.');
        let major: u32 = parts.next()?.parse().ok()?;
        let minor: u32 = parts.next().unwrap_or("0").parse().ok()?;
        let patch: u32 = parts.next().unwrap_or("0").parse().ok()?;
        let (pre_kind, pre_num) = match pre {
            None | Some("") => (None, 0),
            Some(p) => {
                let mut sp = p.split('.');
                let kind = sp.next().unwrap_or("").to_ascii_lowercase();
                let num = sp.next().and_then(|n| n.parse::<u32>().ok()).unwrap_or(0);
                (Some(kind), num)
            }
        };
        Some(Self {
            major,
            minor,
            patch,
            pre_kind,
            pre_num,
        })
    }

    pub fn is_newer_than(&self, other: &SemVer) -> bool {
        self > other
    }
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self.major, self.minor, self.patch).cmp(&(other.major, other.minor, other.patch)) {
            Ordering::Equal => {}
            ord => return ord,
        }
        match (&self.pre_kind, &other.pre_kind) {
            (None, None) => Ordering::Equal,
            (None, Some(_)) => Ordering::Greater,
            (Some(_), None) => Ordering::Less,
            (Some(a), Some(b)) => {
                let rank = |k: &str| match k {
                    "alpha" | "a" => 1u8,
                    "beta" | "b" => 2u8,
                    "rc" => 3u8,
                    _ => 0u8,
                };
                match rank(a).cmp(&rank(b)) {
                    Ordering::Equal => match a.cmp(b) {
                        Ordering::Equal => self.pre_num.cmp(&other.pre_num),
                        ord => ord,
                    },
                    ord => ord,
                }
            }
        }
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Debug, Clone)]
pub struct ReleaseAsset {
    pub name: String,
    pub download_url: String,
    pub size: u64,
}

#[derive(Debug, Clone)]
pub struct ReleaseInfo {
    pub tag: String,
    pub version: Option<SemVer>,
    pub html_url: String,
    pub notes: String,
    /// `notes` was shortened; the rest is on `html_url`.
    pub notes_truncated: bool,
    /// Publication time, Unix seconds.
    pub published_at: Option<i64>,
    pub sha256sums_url: Option<String>,
    pub app_zip: Option<ReleaseAsset>,
    pub portable_zip: Option<ReleaseAsset>,
    pub firefox_xpi: Option<ReleaseAsset>,
    pub chromium_zip: Option<ReleaseAsset>,
}

impl ReleaseInfo {
    pub fn is_newer_than_current(&self) -> bool {
        let Some(ref remote) = self.version else {
            return false;
        };
        let Some(cur) = SemVer::parse(env!("CARGO_PKG_VERSION")) else {
            return false;
        };
        remote.is_newer_than(&cur)
    }

    /// Download size of the package this install kind would fetch.
    pub fn download_size(&self, is_portable: bool) -> Option<u64> {
        self.app_asset_for_mode(is_portable)
            .map(|a| a.size)
            .filter(|&size| size > 0)
    }

    pub fn app_asset_for_mode(&self, is_portable: bool) -> Option<&ReleaseAsset> {
        if is_portable {
            self.portable_zip.as_ref().or(self.app_zip.as_ref())
        } else {
            self.app_zip.as_ref().or(self.portable_zip.as_ref())
        }
    }
}

#[derive(Debug, Clone)]
pub struct StagedUpdate {
    pub staging_dir: PathBuf,
    pub script_path: PathBuf,
    pub target_dir: PathBuf,
    pub exe_name: String,
}

fn api_client(proxy_url: &str, timeout_secs: u64) -> Result<reqwest::Client, String> {
    let proxy_opt = (!proxy_url.trim().is_empty()).then_some(proxy_url.trim());
    http_client_with_opts(true, proxy_opt, Duration::from_secs(timeout_secs))
        .map_err(|e| e.to_string())
}

/// Allows downloads only from official HTTPS GitHub release origins.
pub fn is_trusted_github_asset_url(raw: &str) -> bool {
    let Ok(parsed) = url::Url::parse(raw.trim()) else {
        return false;
    };
    if parsed.scheme() != "https" {
        return false;
    }
    let Some(host) = parsed.host_str() else {
        return false;
    };
    matches!(
        host.to_ascii_lowercase().as_str(),
        "github.com" | "objects.githubusercontent.com" | "release-assets.githubusercontent.com"
    )
}

const MAX_NOTES_CHARS: usize = 4000;

/// Shortens long notes at a line, sentence or word end; says whether it did.
fn truncate_notes(body: &str) -> (String, bool) {
    let Some((end, _)) = body.char_indices().nth(MAX_NOTES_CHARS) else {
        return (body.to_string(), false);
    };
    let head = &body[..end];
    let cut = head
        .rfind('\n')
        .or_else(|| head.rfind(". ").map(|i| i + 1))
        .or_else(|| head.rfind(char::is_whitespace))
        .unwrap_or(end);
    (head[..cut].trim_end().to_string(), true)
}

fn parse_release_json(v: &serde_json::Value) -> Result<ReleaseInfo, String> {
    let tag = v
        .get("tag_name")
        .and_then(|t| t.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if tag.is_empty() {
        return Err("Missing tag_name in release metadata".into());
    }
    let raw_html = v.get("html_url").and_then(|u| u.as_str()).unwrap_or("");
    let html_url = if raw_html.starts_with("https://github.com/aey-dev/downlark/") {
        raw_html.to_string()
    } else {
        "https://github.com/aey-dev/downlark/releases".to_string()
    };
    let (notes, notes_truncated) = truncate_notes(
        v.get("body")
            .and_then(|b| b.as_str())
            .unwrap_or("")
            .trim(),
    );
    let published_at = v
        .get("published_at")
        .and_then(|d| d.as_str())
        .and_then(|d| chrono::DateTime::parse_from_rfc3339(d.trim()).ok())
        .map(|d| d.timestamp());

    let mut sha256sums_url = None;
    let mut app_zip = None;
    let mut portable_zip = None;
    let mut firefox_xpi = None;
    let mut chromium_zip = None;

    if let Some(assets) = v.get("assets").and_then(|a| a.as_array()) {
        for a in assets {
            let name = a.get("name").and_then(|x| x.as_str()).unwrap_or("").to_string();
            let dl = a
                .get("browser_download_url")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
            let size = a.get("size").and_then(|x| x.as_u64()).unwrap_or(0);
            if name.is_empty() || !is_trusted_github_asset_url(&dl) {
                continue;
            }
            let lower = name.to_ascii_lowercase();
            let asset = ReleaseAsset {
                name: name.clone(),
                download_url: dl.clone(),
                size,
            };
            if lower == "sha256sums.txt" {
                sha256sums_url = Some(dl);
            } else if lower.contains("firefox") && lower.ends_with("-signed.xpi") {
                firefox_xpi = Some(asset);
            } else if lower.contains("chromium") && !lower.contains("store") && lower.ends_with(".zip") {
                chromium_zip = Some(asset);
            } else if lower.contains("portable") && lower.ends_with(".zip") {
                portable_zip = Some(asset);
            } else if lower.ends_with(".zip")
                && !lower.contains("extension")
                && !lower.contains("chromium")
                && !lower.contains("firefox")
                && app_zip.is_none()
            {
                app_zip = Some(asset);
            }
        }
    }

    Ok(ReleaseInfo {
        version: SemVer::parse(&tag),
        tag,
        html_url,
        notes,
        notes_truncated,
        published_at,
        sha256sums_url,
        app_zip,
        portable_zip,
        firefox_xpi,
        chromium_zip,
    })
}

async fn fetch_json_bounded(client: &reqwest::Client, url: &str) -> Result<serde_json::Value, String> {
    let resp = client
        .get(url)
        .header(
            reqwest::header::USER_AGENT,
            format!("MyDownloadManager/{}", env!("CARGO_PKG_VERSION")),
        )
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status().as_u16()));
    }
    let mut bytes = Vec::new();
    let mut stream = resp.bytes_stream();
    while let Some(chunk_res) = stream.next().await {
        let chunk = chunk_res.map_err(|e| e.to_string())?;
        if bytes.len().saturating_add(chunk.len()) > MAX_RELEASE_JSON_BYTES {
            return Err("Release JSON response too large".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).map_err(|e| e.to_string())
}

async fn fetch_text_bounded(client: &reqwest::Client, url: &str, max_bytes: usize) -> Result<String, String> {
    let resp = client
        .get(url)
        .header(
            reqwest::header::USER_AGENT,
            format!("MyDownloadManager/{}", env!("CARGO_PKG_VERSION")),
        )
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status().as_u16()));
    }
    let mut bytes = Vec::new();
    let mut stream = resp.bytes_stream();
    while let Some(chunk_res) = stream.next().await {
        let chunk = chunk_res.map_err(|e| e.to_string())?;
        if bytes.len().saturating_add(chunk.len()) > max_bytes {
            return Err("Text response too large".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Asks a running download or staging step to stop.
#[derive(Debug, Clone, Default)]
pub struct CancelToken(Arc<CancelState>);

#[derive(Debug, Default)]
struct CancelState {
    cancelled: AtomicBool,
    notify: tokio::sync::Notify,
}

impl CancelToken {
    pub fn cancel(&self) {
        self.0.cancelled.store(true, AtomicOrdering::SeqCst);
        self.0.notify.notify_waiters();
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.cancelled.load(AtomicOrdering::SeqCst)
    }

    async fn cancelled(&self) {
        let notified = self.0.notify.notified();
        tokio::pin!(notified);
        // Registered before the flag is read, so a cancel cannot slip between.
        notified.as_mut().enable();
        if !self.is_cancelled() {
            notified.await;
        }
    }

    /// `future`, unless cancelled first.
    async fn guard<T>(&self, future: impl std::future::Future<Output = T>) -> Result<T, StageError> {
        tokio::select! {
            biased;
            () = self.cancelled() => Err(StageError::Cancelled),
            value = future => Ok(value),
        }
    }

    fn check(&self) -> Result<(), StageError> {
        if self.is_cancelled() {
            Err(StageError::Cancelled)
        } else {
            Ok(())
        }
    }
}

/// Why an update was not staged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StageError {
    Cancelled,
    Download(String),
    Verify(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateProgress {
    Downloading {
        done: u64,
        total: u64,
        speed_bps: u64,
    },
    /// Checksum and extraction.
    Verifying,
}

const PROGRESS_INTERVAL: Duration = Duration::from_millis(200);

/// Limits progress reports to one per [`PROGRESS_INTERVAL`] and measures the speed.
#[derive(Default)]
struct ProgressThrottle {
    last: Option<(Instant, u64)>,
    speed: f64,
}

impl ProgressThrottle {
    fn sample(&mut self, now: Instant, done: u64, total: u64) -> Option<UpdateProgress> {
        if let Some((at, before)) = self.last {
            let elapsed = now.saturating_duration_since(at);
            let finished = total > 0 && done >= total && before < done;
            if elapsed < PROGRESS_INTERVAL && !finished {
                return None;
            }
            if elapsed >= PROGRESS_INTERVAL {
                let current = done.saturating_sub(before) as f64 / elapsed.as_secs_f64();
                self.speed = if self.speed > 0.0 {
                    0.6 * current + 0.4 * self.speed
                } else {
                    current
                };
            }
        }
        self.last = Some((now, done));
        Some(UpdateProgress::Downloading {
            done,
            total,
            speed_bps: self.speed as u64,
        })
    }
}

async fn download_to_file_with_progress<F>(
    client: &reqwest::Client,
    url: &str,
    dest: &Path,
    expected_size: u64,
    mut on_progress: F,
) -> Result<u64, String>
where
    F: FnMut(f32),
{
    if !is_trusted_github_asset_url(url) {
        return Err("Refused untrusted download origin (expected official GitHub HTTPS)".into());
    }
    let mut last_pct: f32 = -1.0;
    let written = stream_to_file(
        client,
        url,
        dest,
        expected_size,
        &CancelToken::default(),
        |done, total| {
            if total > 0 {
                let pct = (done as f32 / total as f32).clamp(0.0, 1.0);
                if pct - last_pct >= 0.02 || pct >= 0.999 {
                    last_pct = pct;
                    on_progress(pct);
                }
            }
        },
    )
    .await
    .map_err(|e| match e {
        StageError::Download(m) | StageError::Verify(m) => m,
        StageError::Cancelled => "cancelled".into(),
    })?;
    on_progress(1.0);
    Ok(written)
}

/// Streams `url` into `dest` through a `.part` file that is removed on failure or cancel.
/// The caller decides whether `url` may be fetched.
async fn stream_to_file(
    client: &reqwest::Client,
    url: &str,
    dest: &Path,
    expected_size: u64,
    cancel: &CancelToken,
    mut on_bytes: impl FnMut(u64, u64),
) -> Result<u64, StageError> {
    let failed = |e: &dyn std::fmt::Display| StageError::Download(e.to_string());
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| failed(&e))?;
    }
    let request = client.get(url).header(
        reqwest::header::USER_AGENT,
        format!("MyDownloadManager/{}", env!("CARGO_PKG_VERSION")),
    );
    let resp = cancel
        .guard(request.send())
        .await?
        .map_err(|e| failed(&e))?;
    if !resp.status().is_success() {
        return Err(failed(&format!("HTTP {}", resp.status().as_u16())));
    }
    let total = resp.content_length().unwrap_or(expected_size);
    let tmp = part_path(dest);
    let mut file = File::create(&tmp).map_err(|e| failed(&e))?;
    let mut stream = resp.bytes_stream();
    let result = async {
        let mut written: u64 = 0;
        on_bytes(0, total);
        while let Some(chunk) = cancel.guard(stream.next()).await? {
            let chunk = chunk.map_err(|e| failed(&e))?;
            written = written.saturating_add(chunk.len() as u64);
            if written > MAX_DOWNLOAD_BYTES {
                return Err(failed(&"Downloaded asset exceeds size limit"));
            }
            file.write_all(&chunk).map_err(|e| failed(&e))?;
            on_bytes(written, total);
        }
        file.flush().map_err(|e| failed(&e))?;
        Ok(written)
    }
    .await;
    drop(file);
    let result = result.and_then(|written| {
        if dest.exists() {
            let _ = fs::remove_file(dest);
        }
        fs::rename(&tmp, dest).map_err(|e| failed(&e))?;
        Ok(written)
    });
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

fn part_path(dest: &Path) -> PathBuf {
    dest.with_extension(format!(
        "{}.part",
        dest.extension().and_then(|e| e.to_str()).unwrap_or("tmp")
    ))
}

/// Checks GitHub Releases for the latest MDM release (falls back to `/releases?per_page=5` if `/latest` is 404).
pub async fn fetch_latest_release(proxy_url: &str) -> Result<ReleaseInfo, String> {
    let client = api_client(proxy_url, 15)?;
    let latest_url = "https://api.github.com/repos/aey-dev/downlark/releases/latest";
    match fetch_json_bounded(&client, latest_url).await {
        Ok(v) => parse_release_json(&v),
        Err(err) if err == "HTTP 404" => {
            let list = fetch_json_bounded(
                &client,
                "https://api.github.com/repos/aey-dev/downlark/releases?per_page=5",
            )
            .await?;
            let first = list
                .as_array()
                .and_then(|arr| arr.first())
                .ok_or_else(|| "No releases found".to_string())?;
            parse_release_json(first)
        }
        Err(err) => Err(err),
    }
}

/// Verifies a file's SHA-256 digest against a `SHA256SUMS.txt` style manifest.
pub fn verify_sha256_against_manifest(
    file_path: &Path,
    sums_text: &str,
    expected_filename: &str,
) -> Result<(), String> {
    let target_lower = expected_filename.trim().to_ascii_lowercase();
    let mut expected_hex: Option<String> = None;
    for line in sums_text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(hash) = parts.next() else {
            continue;
        };
        let Some(name_raw) = parts.next() else {
            continue;
        };
        let name = name_raw.trim_start_matches('*').trim_start_matches("./");
        let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
        if base.eq_ignore_ascii_case(&target_lower) && hash.len() == 64 {
            expected_hex = Some(hash.to_ascii_lowercase());
            break;
        }
    }
    let Some(expected) = expected_hex else {
        return Err(format!("Checksum entry not found for {expected_filename}"));
    };
    let actual = compute_file_sha256(file_path)?;
    if actual != expected {
        return Err(format!(
            "SHA-256 mismatch for {expected_filename}: expected {expected}, got {actual}"
        ));
    }
    Ok(())
}

pub fn compute_file_sha256(file_path: &Path) -> Result<String, String> {
    let mut f = File::open(file_path).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

fn read_u16_le(data: &[u8], off: usize) -> Option<u16> {
    Some(u16::from_le_bytes(data.get(off..off + 2)?.try_into().ok()?))
}

fn read_u32_le(data: &[u8], off: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(off..off + 4)?.try_into().ok()?))
}

fn sanitize_zip_rel_path(raw: &str) -> Option<PathBuf> {
    let norm = raw.replace('\\', "/");
    if norm.is_empty() || norm.starts_with('/') || norm.contains('\0') {
        return None;
    }
    let p = Path::new(&norm);
    let mut out = PathBuf::new();
    for comp in p.components() {
        match comp {
            Component::Normal(part) => {
                let s = part.to_string_lossy();
                let b = s.as_bytes();
                if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
                    return None;
                }
                out.push(part);
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    if out.as_os_str().is_empty() {
        None
    } else {
        Some(out)
    }
}

/// Pure-Rust ZIP extractor using `flate2` (supports Stored=0 and Deflate=8).
/// Enforces Zip-Slip containment, entry count cap, and total extracted byte limit.
pub fn extract_zip_safe(zip_path: &Path, dest_dir: &Path, max_total_bytes: u64) -> Result<Vec<PathBuf>, String> {
    let data = fs::read(zip_path).map_err(|e| e.to_string())?;
    extract_zip_bytes_safe(&data, dest_dir, max_total_bytes)
}

pub fn extract_zip_bytes_safe(data: &[u8], dest_dir: &Path, max_total_bytes: u64) -> Result<Vec<PathBuf>, String> {
    const EOCD_SIG: u32 = 0x0605_4b50;
    const CD_SIG: u32 = 0x0201_4b50;
    const LFH_SIG: u32 = 0x0403_4b50;

    if data.len() < 22 {
        return Err("Invalid ZIP archive (too small)".into());
    }
    let search_start = data.len().saturating_sub(22 + 65_535);
    let mut eocd_off = None;
    for i in (search_start..=data.len() - 22).rev() {
        if read_u32_le(data, i) == Some(EOCD_SIG) {
            eocd_off = Some(i);
            break;
        }
    }
    let Some(eocd) = eocd_off else {
        return Err("ZIP end-of-central-directory not found".into());
    };
    let entry_count = read_u16_le(data, eocd + 10).ok_or("Invalid EOCD")? as usize;
    let cd_offset = read_u32_le(data, eocd + 16).ok_or("Invalid EOCD offset")? as usize;
    if entry_count > MAX_ZIP_ENTRIES {
        return Err("ZIP contains too many entries".into());
    }

    fs::create_dir_all(dest_dir).map_err(|e| e.to_string())?;
    let mut extracted = Vec::new();
    let mut total_written: u64 = 0;
    let mut pos = cd_offset;

    for _ in 0..entry_count {
        if read_u32_le(data, pos) != Some(CD_SIG) {
            return Err("Corrupt ZIP central directory entry".into());
        }
        let method = read_u16_le(data, pos + 10).ok_or("Invalid method")?;
        let comp_size = read_u32_le(data, pos + 20).ok_or("Invalid comp_size")? as usize;
        let name_len = read_u16_le(data, pos + 28).ok_or("Invalid name_len")? as usize;
        let extra_len = read_u16_le(data, pos + 30).ok_or("Invalid extra_len")? as usize;
        let comment_len = read_u16_le(data, pos + 32).ok_or("Invalid comment_len")? as usize;
        let local_off = read_u32_le(data, pos + 42).ok_or("Invalid local offset")? as usize;

        let name_bytes = data
            .get(pos + 46..pos + 46 + name_len)
            .ok_or("Truncated ZIP filename")?;
        let raw_name = String::from_utf8_lossy(name_bytes).into_owned();
        pos = pos + 46 + name_len + extra_len + comment_len;

        if raw_name.ends_with('/') || raw_name.ends_with('\\') {
            if let Some(rel) = sanitize_zip_rel_path(raw_name.trim_end_matches(['/', '\\'])) {
                fs::create_dir_all(dest_dir.join(rel)).map_err(|e| e.to_string())?;
            }
            continue;
        }
        let rel = sanitize_zip_rel_path(&raw_name)
            .ok_or_else(|| format!("Unsafe path in ZIP rejected: {raw_name}"))?;

        if read_u32_le(data, local_off) != Some(LFH_SIG) {
            return Err("Corrupt ZIP local file header".into());
        }
        let l_name_len = read_u16_le(data, local_off + 26).ok_or("Invalid LFH name len")? as usize;
        let l_extra_len = read_u16_le(data, local_off + 28).ok_or("Invalid LFH extra len")? as usize;
        let data_start = local_off
            .checked_add(30)
            .and_then(|v| v.checked_add(l_name_len))
            .and_then(|v| v.checked_add(l_extra_len))
            .ok_or("ZIP offset overflow")?;
        let comp_slice = data
            .get(data_start..data_start.saturating_add(comp_size))
            .ok_or("Truncated ZIP entry payload")?;

        let target = dest_dir.join(&rel);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut out = File::create(&target).map_err(|e| e.to_string())?;
        let mut buf = [0u8; 32 * 1024];

        match method {
            0 => {
                total_written = total_written.saturating_add(comp_slice.len() as u64);
                if total_written > max_total_bytes {
                    drop(out);
                    let _ = fs::remove_file(&target);
                    return Err("ZIP extraction exceeded safety limit".into());
                }
                out.write_all(comp_slice).map_err(|e| e.to_string())?;
            }
            8 => {
                let mut dec = DeflateDecoder::new(comp_slice);
                loop {
                    let n = dec.read(&mut buf).map_err(|e| e.to_string())?;
                    if n == 0 {
                        break;
                    }
                    total_written = total_written.saturating_add(n as u64);
                    if total_written > max_total_bytes {
                        drop(out);
                        let _ = fs::remove_file(&target);
                        return Err("ZIP extraction exceeded safety limit".into());
                    }
                    out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
                }
            }
            other => {
                return Err(format!("Unsupported ZIP compression method: {other}"));
            }
        }
        out.flush().map_err(|e| e.to_string())?;
        extracted.push(target);
    }

    Ok(extracted)
}

fn find_single_root_dir(dir: &Path) -> PathBuf {
    let entries: Vec<_> = match fs::read_dir(dir) {
        Ok(rd) => rd.flatten().collect(),
        Err(_) => return dir.to_path_buf(),
    };
    if entries.len() == 1 && entries[0].path().is_dir() {
        entries[0].path()
    } else {
        dir.to_path_buf()
    }
}

/// The portable marker would switch an installed copy to an empty `.\data` folder.
fn strip_portable_files(payload: &Path) -> Result<(), String> {
    for name in [mdm_proto::portable::PORTABLE_MARKER, "PORTABLE-README.txt"] {
        match fs::remove_file(payload.join(name)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.to_string()),
            _ => {}
        }
    }
    Ok(())
}

/// 60 x 250 ms = 15 s for the old process to exit before the update is abandoned.
const UPDATE_WAIT_STEPS: u32 = 60;

/// Body of `apply-update.ps1`. Running executables cannot be overwritten but can be renamed,
/// so each `.exe` is moved aside first (same approach as `scripts/install-app.ps1`).
const UPDATE_SCRIPT_BODY: &str = r#"$exe = Join-Path $dst $exeName
$log = Join-Path $PSScriptRoot 'apply-update.log'
$replaced = New-Object System.Collections.ArrayList

function Write-Log([string]$Message) {
  try { Add-Content -LiteralPath $log -Value ((Get-Date -Format s) + ' ' + $Message) -Encoding UTF8 } catch {}
}

$rollbackFailed = $false

# Read by the app on its next start.
function Write-Result([string]$State) {
  try {
    [System.IO.File]::WriteAllText((Join-Path $PSScriptRoot 'apply-update.result'), (@($State, $oldVersion, $newVersion) -join "`n"))
  } catch { Write-Log "Result not written: $_" }
}

function Get-BackupPath([string]$Path) {
  return $Path + '.' + (Get-Date).ToString('yyyyMMddHHmmssfff') + '.old.exe'
}

function Install-BinaryWithRename([string]$Source, [string]$Destination) {
  if (-not (Test-Path -LiteralPath $Destination)) {
    Copy-Item -LiteralPath $Source -Destination $Destination -Force
    return
  }
  $backup = Get-BackupPath $Destination
  Move-Item -LiteralPath $Destination -Destination $backup -Force
  try {
    Copy-Item -LiteralPath $Source -Destination $Destination -Force
  } catch {
    Remove-Item -LiteralPath $Destination -Force -ErrorAction SilentlyContinue
    Move-Item -LiteralPath $backup -Destination $Destination -Force -ErrorAction SilentlyContinue
    if (Test-Path -LiteralPath $backup) { $script:rollbackFailed = $true }
    throw
  }
  [void]$replaced.Add(@{ Path = $Destination; Backup = $backup })
}

for ($i = 0; $i -lt $waitSteps; $i++) {
  if (-not (Get-Process -Id $pidToWait -ErrorAction SilentlyContinue)) { break }
  Start-Sleep -Milliseconds 250
}
if (Get-Process -Id $pidToWait -ErrorAction SilentlyContinue) {
  Write-Log "Update skipped: process $pidToWait is still running."
  Write-Result 'not-applied'
  exit 1
}

$ok = $false
try {
  foreach ($name in @($exeName, 'mdm-native-host.exe')) {
    $pattern = '^' + [regex]::Escape($name) + '\.\d{17}\.old\.exe$'
    Get-ChildItem -LiteralPath $dst -Force -ErrorAction SilentlyContinue |
      Where-Object { -not $_.PSIsContainer -and $_.Name -match $pattern } |
      ForEach-Object { Remove-Item -LiteralPath $_.FullName -Force -ErrorAction SilentlyContinue }
  }
  $root = (Get-Item -LiteralPath $src -Force).FullName.TrimEnd('\')
  # Executables last: a failure on any other file leaves them untouched.
  $files = @(Get-ChildItem -LiteralPath $root -Recurse -Force |
    Where-Object { -not $_.PSIsContainer } |
    Sort-Object @{ Expression = { $_.Extension -ieq '.exe' } }, FullName)
  foreach ($file in $files) {
    $rel = $file.FullName.Substring($root.Length).TrimStart('\')
    if (@('data', 'mdm.sqlite', 'mdm.sqlite-wal', 'mdm.sqlite-shm') -contains ($rel -split '\\')[0]) { continue }
    $target = Join-Path $dst $rel
    [void][System.IO.Directory]::CreateDirectory((Split-Path -Path $target -Parent))
    if ($file.Extension -ieq '.exe') {
      Install-BinaryWithRename $file.FullName $target
    } else {
      Copy-Item -LiteralPath $file.FullName -Destination $target -Force
    }
  }
  $ok = $true
  foreach ($item in $replaced) {
    Remove-Item -LiteralPath $item.Backup -Force -ErrorAction SilentlyContinue
  }
} catch {
  Write-Log "Update failed: $_"
  foreach ($item in $replaced) {
    try {
      # Rename rather than delete: the new file may already be running.
      if (Test-Path -LiteralPath $item.Path) {
        Move-Item -LiteralPath $item.Path -Destination (Get-BackupPath $item.Path) -Force
      }
      Move-Item -LiteralPath $item.Backup -Destination $item.Path -Force
    } catch {
      $rollbackFailed = $true
      Write-Log "Rollback failed for $($item.Path): $_"
    }
  }
} finally {
  Write-Result $(if ($rollbackFailed) { 'broken' } elseif ($ok) { 'updated' } else { 'rolled-back' })
  if (Test-Path -LiteralPath $exe) {
    try {
      $start = New-Object System.Diagnostics.ProcessStartInfo
      $start.FileName = $exe
      $start.WorkingDirectory = $dst
      [void][System.Diagnostics.Process]::Start($start)
    } catch {
      Write-Log "Restart failed: $_"
    }
  }
}
if ($ok) {
  Start-Sleep -Milliseconds 500
  Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue
}
"#;

/// PowerShell single-quoted literal; PowerShell also treats typographic quotes as `'`.
fn ps_literal(raw: &str) -> String {
    let mut out = String::from("'");
    for c in raw.chars() {
        if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201a}' | '\u{201b}') {
            out.push(c);
        }
        out.push(c);
    }
    out.push('\'');
    out
}

/// Starts with a UTF-8 BOM: Windows PowerShell 5.1 reads BOM-less files as ANSI.
#[allow(clippy::too_many_arguments)]
fn build_update_script(
    pid: u32,
    src: &Path,
    dst: &Path,
    stage: &Path,
    exe_name: &str,
    wait_steps: u32,
    old_version: &str,
    new_version: &str,
) -> String {
    let src = ps_literal(&src.to_string_lossy());
    let dst = ps_literal(&dst.to_string_lossy());
    let stage = ps_literal(&stage.to_string_lossy());
    let exe_name = ps_literal(exe_name);
    let old_version = ps_literal(old_version);
    let new_version = ps_literal(new_version);
    format!(
        "\u{feff}$ErrorActionPreference = 'Stop'\n\
         $pidToWait = {pid}\n\
         $waitSteps = {wait_steps}\n\
         $src = {src}\n\
         $dst = {dst}\n\
         $stage = {stage}\n\
         $exeName = {exe_name}\n\
         $oldVersion = {old_version}\n\
         $newVersion = {new_version}\n\
         {UPDATE_SCRIPT_BODY}"
    )
}

const UPDATE_RESULT_FILE: &str = "apply-update.result";

/// What the restart script reported.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateResultKind {
    Updated,
    RolledBack,
    /// The old process did not exit; nothing was touched.
    NotApplied,
    /// The copy failed and the old files could not all be put back.
    Broken,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateOutcome {
    pub kind: UpdateResultKind,
    pub old: String,
    pub new: String,
}

/// Reads and removes the restart script's result. A result that does not match
/// the running version is stale and only removed.
pub fn take_update_result(updates_dir: &Path, current: &str) -> Option<UpdateOutcome> {
    let path = updates_dir.join(UPDATE_RESULT_FILE);
    let mut text = String::new();
    let read = File::open(&path).and_then(|f| f.take(1024).read_to_string(&mut text));
    if read.is_err() && !path.is_file() {
        return None;
    }
    let _ = fs::remove_file(&path);
    let mut lines = text.trim_start_matches('\u{feff}').lines().map(str::trim);
    let kind = match lines.next()? {
        "updated" => UpdateResultKind::Updated,
        "rolled-back" => UpdateResultKind::RolledBack,
        "not-applied" => UpdateResultKind::NotApplied,
        "broken" => UpdateResultKind::Broken,
        _ => return None,
    };
    let (old, new) = (lines.next()?, lines.next()?);
    let current = SemVer::parse(current)?;
    let (old_version, new_version) = (SemVer::parse(old)?, SemVer::parse(new)?);
    let expected = match kind {
        UpdateResultKind::Updated => new_version,
        _ => old_version,
    };
    (current == expected).then(|| UpdateOutcome {
        kind,
        old: old.to_string(),
        new: new.to_string(),
    })
}

/// Only one staging job touches the `updates` folder at a time.
static STAGE_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Checks the download against the manifest and unpacks it into `staging_dir`.
/// A cancel takes effect as soon as the running step ends.
async fn verify_and_extract(
    zip_path: &Path,
    sums_text: String,
    asset_name: &str,
    staging_dir: &Path,
    cancel: &CancelToken,
) -> Result<(), StageError> {
    let joined = |e: tokio::task::JoinError| StageError::Verify(e.to_string());
    let (zip, name) = (zip_path.to_path_buf(), asset_name.to_string());
    tokio::task::spawn_blocking(move || verify_sha256_against_manifest(&zip, &sums_text, &name))
        .await
        .map_err(joined)?
        .map_err(StageError::Verify)?;
    cancel.check()?;
    let (zip, dir) = (zip_path.to_path_buf(), staging_dir.to_path_buf());
    tokio::task::spawn_blocking(move || extract_zip_safe(&zip, &dir, MAX_ZIP_EXTRACT_BYTES))
        .await
        .map_err(joined)?
        .map_err(StageError::Verify)?;
    cancel.check()
}

/// Downloads, SHA-256 verifies, extracts, and prepares the self-update PowerShell swap script.
pub async fn download_and_stage_app_update<F>(
    release: &ReleaseInfo,
    is_portable: bool,
    proxy_url: &str,
    cancel: &CancelToken,
    mut on_progress: F,
) -> Result<StagedUpdate, StageError>
where
    F: FnMut(UpdateProgress),
{
    let asset = release
        .app_asset_for_mode(is_portable)
        .ok_or_else(|| StageError::Download("Release has no Windows ZIP asset".into()))?
        .clone();
    let sums_url = release.sha256sums_url.clone().ok_or_else(|| {
        StageError::Verify("Release has no SHA256SUMS.txt for verification".into())
    })?;
    if !is_trusted_github_asset_url(&asset.download_url) {
        return Err(StageError::Download(
            "Refused untrusted download origin (expected official GitHub HTTPS)".into(),
        ));
    }

    let _guard = cancel.guard(STAGE_LOCK.lock()).await?;
    let client = api_client(proxy_url, 60).map_err(StageError::Download)?;
    let updates_dir = crate::data_dir().join("updates");
    let staging_dir = updates_dir.join("staging");
    let zip_path = updates_dir.join(&asset.name);

    let result = async {
        let _ = fs::remove_dir_all(&staging_dir);
        fs::create_dir_all(&staging_dir).map_err(|e| StageError::Download(e.to_string()))?;

        let mut throttle = ProgressThrottle::default();
        stream_to_file(
            &client,
            &asset.download_url,
            &zip_path,
            asset.size,
            cancel,
            |done, total| {
                if let Some(progress) = throttle.sample(Instant::now(), done, total) {
                    on_progress(progress);
                }
            },
        )
        .await?;

        on_progress(UpdateProgress::Verifying);
        let sums_text = cancel
            .guard(fetch_text_bounded(&client, &sums_url, MAX_SUMS_BYTES))
            .await?
            .map_err(StageError::Verify)?;
        verify_and_extract(&zip_path, sums_text, &asset.name, &staging_dir, cancel).await?;
        prepare_script(release, &updates_dir, &staging_dir, is_portable)
    }
    .await;

    let _ = fs::remove_file(&zip_path);
    if result.is_err() {
        let _ = fs::remove_dir_all(&staging_dir);
    }
    result
}

fn prepare_script(
    release: &ReleaseInfo,
    updates_dir: &Path,
    staging_dir: &Path,
    is_portable: bool,
) -> Result<StagedUpdate, StageError> {
    let failed = |e: String| StageError::Verify(e);
    let payload_root = find_single_root_dir(staging_dir);
    if !is_portable {
        strip_portable_files(&payload_root).map_err(failed)?;
    }
    let cur_exe = std::env::current_exe().map_err(|e| failed(e.to_string()))?;
    let target_dir = cur_exe
        .parent()
        .ok_or_else(|| failed("Cannot determine executable directory".into()))?
        .to_path_buf();
    let exe_name = cur_exe
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("my-download-manager.exe")
        .to_string();

    let script_path = updates_dir.join("apply-update.ps1");
    let script = build_update_script(
        std::process::id(),
        &payload_root,
        &target_dir,
        staging_dir,
        &exe_name,
        UPDATE_WAIT_STEPS,
        env!("CARGO_PKG_VERSION"),
        &release.tag,
    );
    fs::write(&script_path, script).map_err(|e| failed(e.to_string()))?;

    Ok(StagedUpdate {
        staging_dir: payload_root,
        script_path,
        target_dir,
        exe_name,
    })
}

pub fn launch_staged_update_script(staged: &StagedUpdate) -> Result<(), String> {
    if !staged.script_path.is_file() {
        return Err("The prepared update script is missing".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use std::process::{Command, Stdio};
        let ps = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
            .join("System32")
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe");
        let exe = if ps.is_file() { ps } else { PathBuf::from("powershell.exe") };
        Command::new(exe)
            .args([
                "-NoProfile",
                "-ExecutionPolicy",
                "Bypass",
                "-WindowStyle",
                "Hidden",
                "-File",
            ])
            .arg(&staged.script_path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = staged;
        Err("Auto-update restart is supported on Windows".into())
    }
}

/// Signed `.xpi` shipped next to the app; unsigned builds are never used (Firefox rejects them).
fn local_signed_xpi(app_dir: &Path) -> Option<PathBuf> {
    Some(app_dir.join("extension").join("mdm-extension-firefox-signed.xpi")).filter(|p| p.is_file())
}

/// Finds a local or downloaded signed Firefox `.xpi`, verifies SHA-256 if downloaded, and returns its path.
pub async fn prepare_firefox_xpi(
    release_opt: Option<&ReleaseInfo>,
    proxy_url: &str,
) -> Result<PathBuf, String> {
    let ext_dir = crate::data_dir().join("extension");
    fs::create_dir_all(&ext_dir).map_err(|e| e.to_string())?;
    let target = ext_dir.join("mdm-extension-firefox-signed.xpi");

    if let Some(release) = release_opt {
        if let Some(ref asset) = release.firefox_xpi {
            let client = api_client(proxy_url, 30)?;
            download_to_file_with_progress(&client, &asset.download_url, &target, asset.size, |_| {}).await?;
            if let Some(ref sums_url) = release.sha256sums_url {
                let sums = fetch_text_bounded(&client, sums_url, MAX_SUMS_BYTES).await?;
                if verify_sha256_against_manifest(&target, &sums, &asset.name).is_err() {
                    let _ = fs::remove_file(&target);
                    return Err("Firefox .xpi SHA-256 verification failed".into());
                }
            }
            return Ok(target);
        }
    }

    if let Ok(exe) = std::env::current_exe() {
        if let Some(c) = exe.parent().and_then(local_signed_xpi) {
            return Ok(c);
        }
    }
    Err("Signed Firefox .xpi not found locally or in latest GitHub release".into())
}

pub fn find_firefox_exe() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let mut candidates = Vec::new();
        for env_key in ["ProgramFiles", "ProgramFiles(x86)"] {
            if let Some(base) = std::env::var_os(env_key) {
                candidates.push(PathBuf::from(base).join("Mozilla Firefox").join("firefox.exe"));
            }
        }
        for c in candidates {
            if c.is_file() {
                return Some(c);
            }
        }
        use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
        use winreg::RegKey;
        for hive in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
            let rk = RegKey::predef(hive);
            if let Ok(sub) = rk.open_subkey(r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\firefox.exe") {
                if let Ok(val) = sub.get_value::<String, _>("") {
                    let p = PathBuf::from(val.trim_matches('"'));
                    if p.is_file() {
                        return Some(p);
                    }
                }
            }
        }
        None
    }
    #[cfg(not(windows))]
    {
        None
    }
}

pub fn launch_xpi_in_firefox(xpi_path: &Path) -> Result<(), String> {
    if let Some(ff) = find_firefox_exe() {
        std::process::Command::new(ff)
            .arg(xpi_path)
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    } else {
        crate::platform::open_path(&xpi_path.to_string_lossy());
        Ok(())
    }
}

/// Downloads (or copies from local install) Chromium extension files into a stable managed directory
/// `<data_dir>/extension/chromium/` so existing unpacked installs update in-place.
pub async fn prepare_chromium_extension_dir(
    release_opt: Option<&ReleaseInfo>,
    proxy_url: &str,
) -> Result<PathBuf, String> {
    let ext_root = crate::data_dir().join("extension");
    let target_dir = ext_root.join("chromium");

    if let Some(release) = release_opt {
        if let Some(ref asset) = release.chromium_zip {
            let client = api_client(proxy_url, 30)?;
            let zip_path = ext_root.join(&asset.name);
            download_to_file_with_progress(&client, &asset.download_url, &zip_path, asset.size, |_| {}).await?;
            if let Some(ref sums_url) = release.sha256sums_url {
                let sums = fetch_text_bounded(&client, sums_url, MAX_SUMS_BYTES).await?;
                if verify_sha256_against_manifest(&zip_path, &sums, &asset.name).is_err() {
                    let _ = fs::remove_file(&zip_path);
                    return Err("Chromium extension ZIP SHA-256 verification failed".into());
                }
            }
            let tmp_dir = ext_root.join("chromium.staging");
            let _ = fs::remove_dir_all(&tmp_dir);
            let zc = zip_path.clone();
            let tc = tmp_dir.clone();
            tokio::task::spawn_blocking(move || extract_zip_safe(&zc, &tc, 64 * 1024 * 1024))
                .await
                .map_err(|e| e.to_string())??;
            let _ = fs::remove_file(&zip_path);
            let src = find_single_root_dir(&tmp_dir);
            replace_dir_contents(&src, &target_dir)?;
            let _ = fs::remove_dir_all(&tmp_dir);
            return Ok(target_dir);
        }
    }

    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let candidates = [
                dir.join("extension").join("chromium"),
                dir.join("extension").join("dist").join("chromium"),
            ];
            for c in candidates {
                if c.is_dir() && c.join("manifest.json").is_file() {
                    replace_dir_contents(&c, &target_dir)?;
                    return Ok(target_dir);
                }
            }
        }
    }
    Err("Chromium extension package not found locally or in latest GitHub release".into())
}

fn replace_dir_contents(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir_all(dst).map_err(|e| e.to_string())?;
    copy_dir_recursive(src, dst)
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir_all(dst).map_err(|e| e.to_string())?;
    for entry in fs::read_dir(src).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let sp = entry.path();
        let dp = dst.join(entry.file_name());
        if sp.is_dir() {
            copy_dir_recursive(&sp, &dp)?;
        } else {
            fs::copy(&sp, &dp).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// Downloads and installs an optional external tool (`yt-dlp`, `ffmpeg`, `deno`) into `managed_tools_dir()`.
pub async fn install_managed_tool<F>(
    kind: ToolKind,
    proxy_url: &str,
    mut on_progress: F,
) -> Result<PathBuf, String>
where
    F: FnMut(f32, String),
{
    let tools_dir =
        managed_tools_dir().ok_or_else(|| "Cannot determine managed tools folder".to_string())?;
    fs::create_dir_all(&tools_dir).map_err(|e| e.to_string())?;
    let client = api_client(proxy_url, 60)?;
    let target_exe = tools_dir.join(kind.exe_name());

    match kind {
        ToolKind::YtDlp => {
            on_progress(0.05, "yt-dlp...".into());
            let rel = fetch_json_bounded(
                &client,
                "https://api.github.com/repos/yt-dlp/yt-dlp/releases/latest",
            )
            .await?;
            let assets = rel
                .get("assets")
                .and_then(|a| a.as_array())
                .ok_or_else(|| "yt-dlp release assets missing".to_string())?;
            let exe_asset = assets
                .iter()
                .find(|a| {
                    a.get("name")
                        .and_then(|n| n.as_str())
                        .is_some_and(|n| n.eq_ignore_ascii_case("yt-dlp.exe"))
                })
                .ok_or_else(|| "yt-dlp.exe asset not found".to_string())?;
            let url = exe_asset
                .get("browser_download_url")
                .and_then(|u| u.as_str())
                .ok_or_else(|| "yt-dlp.exe URL missing".to_string())?;
            let size = exe_asset.get("size").and_then(|s| s.as_u64()).unwrap_or(0);
            let sums_url = assets
                .iter()
                .find(|a| {
                    a.get("name")
                        .and_then(|n| n.as_str())
                        .is_some_and(|n| n.eq_ignore_ascii_case("SHA2-256SUMS"))
                })
                .and_then(|a| a.get("browser_download_url").and_then(|u| u.as_str()));

            download_to_file_with_progress(&client, url, &target_exe, size, |p| {
                on_progress(0.05 + p * 0.85, "yt-dlp.exe".into());
            })
            .await?;
            if let Some(su) = sums_url {
                let sums = fetch_text_bounded(&client, su, MAX_SUMS_BYTES).await?;
                if let Err(err) = verify_sha256_against_manifest(&target_exe, &sums, "yt-dlp.exe") {
                    let _ = fs::remove_file(&target_exe);
                    return Err(err);
                }
            }
            on_progress(1.0, "yt-dlp.exe".into());
            Ok(target_exe)
        }
        ToolKind::Deno => {
            on_progress(0.05, "deno...".into());
            let rel = fetch_json_bounded(
                &client,
                "https://api.github.com/repos/denoland/deno/releases/latest",
            )
            .await?;
            let assets = rel
                .get("assets")
                .and_then(|a| a.as_array())
                .ok_or_else(|| "deno release assets missing".to_string())?;
            let zip_asset = assets
                .iter()
                .find(|a| {
                    a.get("name")
                        .and_then(|n| n.as_str())
                        .is_some_and(|n| n.eq_ignore_ascii_case("deno-x86_64-pc-windows-msvc.zip"))
                })
                .ok_or_else(|| "deno Windows ZIP asset not found".to_string())?;
            let url = zip_asset
                .get("browser_download_url")
                .and_then(|u| u.as_str())
                .ok_or_else(|| "deno ZIP URL missing".to_string())?;
            let size = zip_asset.get("size").and_then(|s| s.as_u64()).unwrap_or(0);
            let sums_url = assets
                .iter()
                .find(|a| {
                    a.get("name")
                        .and_then(|n| n.as_str())
                        .is_some_and(|n| n.eq_ignore_ascii_case("deno-x86_64-pc-windows-msvc.zip.sha256sum"))
                })
                .and_then(|a| a.get("browser_download_url").and_then(|u| u.as_str()));
            let tmp_zip = tools_dir.join("deno-dl.zip");
            download_to_file_with_progress(&client, url, &tmp_zip, size, |p| {
                on_progress(0.05 + p * 0.75, "deno.zip".into());
            })
            .await?;
            if let Some(su) = sums_url {
                if is_trusted_github_asset_url(su) {
                    let sums = fetch_text_bounded(&client, su, MAX_SUMS_BYTES).await?;
                    let expected = sums
                        .split_whitespace()
                        .find(|t| t.len() == 64 && t.bytes().all(|b| b.is_ascii_hexdigit()))
                        .map(|t| t.to_ascii_lowercase());
                    if let Some(exp) = expected {
                        let actual = compute_file_sha256(&tmp_zip)?;
                        if actual != exp {
                            let _ = fs::remove_file(&tmp_zip);
                            return Err(format!(
                                "SHA-256 mismatch for deno zip: expected {exp}, got {actual}"
                            ));
                        }
                    }
                }
            }
            let tmp_ext = tools_dir.join("deno-extract");
            let _ = fs::remove_dir_all(&tmp_ext);
            let zc = tmp_zip.clone();
            let tc = tmp_ext.clone();
            on_progress(0.85, "deno.exe...".into());
            tokio::task::spawn_blocking(move || extract_zip_safe(&zc, &tc, MAX_ZIP_EXTRACT_BYTES))
                .await
                .map_err(|e| e.to_string())??;
            let _ = fs::remove_file(&tmp_zip);
            let found = find_file_recursive(&tmp_ext, kind.exe_name())
                .ok_or_else(|| "deno.exe not found inside ZIP".to_string())?;
            if target_exe.exists() {
                let _ = fs::remove_file(&target_exe);
            }
            fs::rename(&found, &target_exe).map_err(|e| e.to_string())?;
            let _ = fs::remove_dir_all(&tmp_ext);
            on_progress(1.0, "deno.exe".into());
            Ok(target_exe)
        }
        ToolKind::Ffmpeg => {
            on_progress(0.05, "ffmpeg...".into());
            let rel = fetch_json_bounded(
                &client,
                "https://api.github.com/repos/BtbN/FFmpeg-Builds/releases/latest",
            )
            .await?;
            let assets = rel
                .get("assets")
                .and_then(|a| a.as_array())
                .ok_or_else(|| "FFmpeg release assets missing".to_string())?;
            let zip_asset = assets
                .iter()
                .find(|a| {
                    a.get("name").and_then(|n| n.as_str()).is_some_and(|n| {
                        let l = n.to_ascii_lowercase();
                        l.contains("win64-gpl") && !l.contains("shared") && !l.contains("vulkan") && l.ends_with(".zip")
                    })
                })
                .ok_or_else(|| "FFmpeg win64-gpl ZIP asset not found".to_string())?;
            let url = zip_asset
                .get("browser_download_url")
                .and_then(|u| u.as_str())
                .ok_or_else(|| "FFmpeg ZIP URL missing".to_string())?;
            let size = zip_asset.get("size").and_then(|s| s.as_u64()).unwrap_or(0);
            let zip_name = zip_asset
                .get("name")
                .and_then(|n| n.as_str())
                .unwrap_or("ffmpeg.zip")
                .to_string();
            let sums_url = assets
                .iter()
                .find(|a| {
                    a.get("name")
                        .and_then(|n| n.as_str())
                        .is_some_and(|n| n.eq_ignore_ascii_case("checksums.sha256"))
                })
                .and_then(|a| a.get("browser_download_url").and_then(|u| u.as_str()));
            let tmp_zip = tools_dir.join("ffmpeg-dl.zip");
            download_to_file_with_progress(&client, url, &tmp_zip, size, |p| {
                on_progress(0.05 + p * 0.72, "ffmpeg.zip".into());
            })
            .await?;
            if let Some(su) = sums_url {
                if is_trusted_github_asset_url(su) {
                    let sums = fetch_text_bounded(&client, su, MAX_SUMS_BYTES).await?;
                    if let Err(err) = verify_sha256_against_manifest(&tmp_zip, &sums, &zip_name) {
                        let _ = fs::remove_file(&tmp_zip);
                        return Err(err);
                    }
                }
            }
            let tmp_ext = tools_dir.join("ffmpeg-extract");
            let _ = fs::remove_dir_all(&tmp_ext);
            let zc = tmp_zip.clone();
            let tc = tmp_ext.clone();
            on_progress(0.84, "ffmpeg.exe...".into());
            tokio::task::spawn_blocking(move || extract_zip_safe(&zc, &tc, MAX_ZIP_EXTRACT_BYTES))
                .await
                .map_err(|e| e.to_string())??;
            let _ = fs::remove_file(&tmp_zip);
            let found = find_file_recursive(&tmp_ext, kind.exe_name())
                .ok_or_else(|| "ffmpeg.exe not found inside ZIP".to_string())?;
            if target_exe.exists() {
                let _ = fs::remove_file(&target_exe);
            }
            fs::rename(&found, &target_exe).map_err(|e| e.to_string())?;
            let _ = fs::remove_dir_all(&tmp_ext);
            on_progress(1.0, "ffmpeg.exe".into());
            Ok(target_exe)
        }
    }
}

fn find_file_recursive(dir: &Path, target_name: &str) -> Option<PathBuf> {
    let rd = fs::read_dir(dir).ok()?;
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() {
            if let Some(found) = find_file_recursive(&p, target_name) {
                return Some(found);
            }
        } else if p
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case(target_name))
        {
            return Some(p);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installed_update_never_receives_the_portable_marker() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["portable.txt", "PORTABLE-README.txt", "my-download-manager.exe"] {
            fs::write(dir.path().join(name), b"x").unwrap();
        }
        strip_portable_files(dir.path()).unwrap();
        strip_portable_files(dir.path()).unwrap();
        assert!(!mdm_proto::portable::is_portable_in(dir.path()));
        assert!(dir.path().join("my-download-manager.exe").is_file());

        let base = "https://github.com/aey-dev/downlark/releases/download/v0.4.0-beta/";
        let assets: Vec<_> = [
            "Downlark-Extension-Chromium.zip",
            "Downlark-Extension-Firefox-signed.xpi",
            "Downlark-Portable-x64.zip",
            "Downlark-Setup-x64.exe",
            "Downlark-Update-x64.zip",
            "SHA256SUMS.txt",
        ]
            .iter()
            .map(|n| serde_json::json!({"name": n, "browser_download_url": format!("{base}{n}"), "size": 1}))
            .collect();
        let release = serde_json::json!({"tag_name": "v0.4.0-beta", "assets": assets});
        let info = parse_release_json(&release).unwrap();
        assert_eq!(info.app_asset_for_mode(false).unwrap().name, "Downlark-Update-x64.zip");
        assert_eq!(info.app_asset_for_mode(true).unwrap().name, "Downlark-Portable-x64.zip");
        assert_eq!(info.chromium_zip.unwrap().name, "Downlark-Extension-Chromium.zip");
        assert_eq!(info.firefox_xpi.unwrap().name, "Downlark-Extension-Firefox-signed.xpi");
        assert!(info.sha256sums_url.is_some());
    }

    #[test]
    fn semver_ordering_handles_prerelease_and_stable() {
        let v030_beta = SemVer::parse("v0.3.0-beta").unwrap();
        let v030_beta2 = SemVer::parse("0.3.0-beta.2").unwrap();
        let v030 = SemVer::parse("v0.3.0").unwrap();
        let v031 = SemVer::parse("0.3.1").unwrap();
        let v035 = SemVer::parse("v0.3.5").unwrap();

        assert!(v035 > v031);
        assert!(v031 > v030);
        assert!(v030 > v030_beta2);
        assert!(v030_beta2 > v030_beta);
        assert!(SemVer::parse("invalid").is_none());
    }

    #[test]
    fn verify_sha256_manifest_matches_and_rejects_tampering() {
        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("asset.zip");
        fs::write(&f, b"hello mdm").unwrap();
        let digest = compute_file_sha256(&f).unwrap();
        let sums = format!("{digest}  asset.zip\n");
        assert!(verify_sha256_against_manifest(&f, &sums, "asset.zip").is_ok());
        assert!(verify_sha256_against_manifest(&f, &sums, "other.zip").is_err());
        let bad_sums = format!("{}  asset.zip\n", "0".repeat(64));
        assert!(verify_sha256_against_manifest(&f, &bad_sums, "asset.zip").is_err());
    }

    fn build_stored_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut cd = Vec::new();
        for (name, data) in entries {
            let nb = name.as_bytes();
            let local_off = out.len() as u32;
            out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes()); // stored
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes()); // crc unused by extractor
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(nb.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(nb);
            out.extend_from_slice(data);

            cd.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&(data.len() as u32).to_le_bytes());
            cd.extend_from_slice(&(data.len() as u32).to_le_bytes());
            cd.extend_from_slice(&(nb.len() as u16).to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&local_off.to_le_bytes());
            cd.extend_from_slice(nb);
        }
        let cd_off = out.len() as u32;
        out.extend_from_slice(&cd);
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(cd.len() as u32).to_le_bytes());
        out.extend_from_slice(&cd_off.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    #[test]
    fn zip_extractor_extracts_valid_and_rejects_slip() {
        let tmp = tempfile::tempdir().unwrap();
        let good = build_stored_zip(&[("sub/hello.txt", b"Merhaba")]);
        let files = extract_zip_bytes_safe(&good, tmp.path(), 1024).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(fs::read_to_string(&files[0]).unwrap(), "Merhaba");

        let slip = build_stored_zip(&[("../evil.txt", b"bad")]);
        assert!(extract_zip_bytes_safe(&slip, tmp.path(), 1024).is_err());

        let too_big = build_stored_zip(&[("big.bin", &[0u8; 64])]);
        assert!(extract_zip_bytes_safe(&too_big, tmp.path(), 32).is_err());
    }

    #[test]
    fn trusts_only_official_github_https_asset_urls() {
        assert!(is_trusted_github_asset_url(
            "https://github.com/aey-dev/downlark/releases/download/v0.3.5-beta/mdm.zip"
        ));
        assert!(is_trusted_github_asset_url(
            "https://objects.githubusercontent.com/abc/file.zip"
        ));
        assert!(is_trusted_github_asset_url(
            "https://release-assets.githubusercontent.com/abc/file.zip"
        ));
        assert!(!is_trusted_github_asset_url("http://github.com/a/b.zip"));
        assert!(!is_trusted_github_asset_url("https://evil.example/a.zip"));
        assert!(!is_trusted_github_asset_url("https://github.com.evil.example/a.zip"));
    }

    #[test]
    fn publish_date_and_size_are_read_and_absent_when_unusable() {
        let release = parse_release_json(&serde_json::json!({
            "tag_name": "v9.0.0",
            "published_at": "2026-03-04T05:06:07Z",
            "assets": [{
                "name": "Downlark-Update-x64.zip",
                "size": 1234,
                "browser_download_url": "https://github.com/aey-dev/downlark/a.zip"
            }]
        }))
        .unwrap();
        assert_eq!(release.published_at, Some(1_772_600_767));
        assert_eq!(release.download_size(false), Some(1234));
        let bare = parse_release_json(&serde_json::json!({
            "tag_name": "v9.0.0", "published_at": "yesterday"
        }))
        .unwrap();
        assert_eq!(bare.published_at, None);
        assert_eq!(bare.download_size(false), None);
    }

    #[test]
    fn long_notes_are_cut_at_a_boundary() {
        let line = "- a change that spans a few words\n";
        let (cut, truncated) = truncate_notes(&line.repeat(200));
        assert!(truncated && cut.chars().count() <= MAX_NOTES_CHARS);
        assert!(cut.ends_with("few words"), "{cut:?}");
        let (cut, _) = truncate_notes(&"ğüş. ".repeat(1500));
        assert!(cut.ends_with('.'));
        assert_eq!(truncate_notes("short"), ("short".into(), false));
    }

    #[test]
    fn stale_or_broken_results_are_dropped_silently() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(UPDATE_RESULT_FILE);
        for text in [
            "",
            "updated",
            "nonsense\n1.0.0\n2.0.0",
            "updated\n1.0.0\n2.0.0",
            "rolled-back\n1.0.0\n2.0.0",
            "updated\nx\ny",
        ] {
            fs::write(&path, text).unwrap();
            assert_eq!(take_update_result(dir.path(), "3.0.0"), None, "{text:?}");
            assert!(!path.exists(), "{text:?}");
        }
        fs::write(&path, [0xff, 0xfe, 0x00]).unwrap();
        assert_eq!(take_update_result(dir.path(), "3.0.0"), None);
        assert!(!path.exists());
        fs::write(&path, "broken\n3.0.0\n4.0.0").unwrap();
        assert_eq!(
            take_update_result(dir.path(), "3.0.0").map(|o| o.kind),
            Some(UpdateResultKind::Broken)
        );
        assert_eq!(take_update_result(dir.path(), "3.0.0"), None);
    }

    #[test]
    fn progress_is_reported_at_most_every_interval() {
        let mut throttle = ProgressThrottle::default();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let reports: Vec<_> = (0..=100u64)
            .filter_map(|i| throttle.sample(at(i * 10), i * 100, 1_000_000))
            .collect();
        assert_eq!(reports.len(), 6, "one per 200 ms over one second");
        let Some(UpdateProgress::Downloading { speed_bps, .. }) = reports.last() else {
            panic!("{reports:?}");
        };
        assert!((9_000..=11_000).contains(speed_bps), "{speed_bps}");
        assert!(throttle.sample(at(1001), 1_000_000, 1_000_000).is_some());
    }

    /// Serves one response: headers announcing `announced` bytes, then `body`,
    /// then holds the connection until the client leaves.
    fn serve_once(announced: usize, body: &'static [u8]) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/asset.zip", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut request = [0u8; 2048];
            let _ = socket.read(&mut request);
            let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {announced}\r\n\r\n");
            let _ = socket.write_all(head.as_bytes());
            let _ = socket.write_all(body);
            let _ = socket.flush();
            let _ = socket.read(&mut request);
        });
        url
    }

    fn local_client() -> reqwest::Client {
        reqwest::Client::builder().no_proxy().build().unwrap()
    }

    #[tokio::test]
    async fn cancel_while_waiting_for_a_chunk_removes_the_part_file() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("asset.zip");
        let url = serve_once(1_000, b"partial");
        let cancel = CancelToken::default();
        let token = cancel.clone();
        let mut seen = 0;
        let result = tokio::time::timeout(
            Duration::from_secs(5),
            stream_to_file(&local_client(), &url, &dest, 0, &cancel, |done, total| {
                assert_eq!(total, 1_000);
                seen = done;
                if done > 0 {
                    let token = token.clone();
                    tokio::spawn(async move { token.cancel() });
                }
            }),
        )
        .await
        .expect("cancel must not wait for the next chunk");
        assert_eq!(result, Err(StageError::Cancelled));
        assert_eq!(seen, 7);
        assert!(!part_path(&dest).exists() && !dest.exists());
    }

    #[tokio::test]
    async fn a_finished_download_is_renamed_into_place() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("asset.zip");
        let url = serve_once(4, b"data");
        let mut last = (0, 0);
        let written = stream_to_file(
            &local_client(),
            &url,
            &dest,
            0,
            &CancelToken::default(),
            |done, total| last = (done, total),
        )
        .await;
        assert_eq!(written, Ok(4));
        assert_eq!(last, (4, 4));
        assert_eq!(fs::read(&dest).unwrap(), b"data");
        assert!(!part_path(&dest).exists());
    }

    #[tokio::test]
    async fn bad_checksum_and_late_cancel_stop_before_staging() {
        let dir = tempfile::tempdir().unwrap();
        let zip = dir.path().join("a.zip");
        fs::write(&zip, b"not the promised bytes").unwrap();
        let stage = dir.path().join("staging");
        let sums = format!("{}  a.zip\n", "0".repeat(64));
        let result =
            verify_and_extract(&zip, sums, "a.zip", &stage, &CancelToken::default()).await;
        assert!(matches!(result, Err(StageError::Verify(_))), "{result:?}");
        assert!(!stage.exists());

        let digest = Sha256::digest(fs::read(&zip).unwrap());
        let sums: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        let cancel = CancelToken::default();
        cancel.cancel();
        let result =
            verify_and_extract(&zip, format!("{sums}  a.zip\n"), "a.zip", &stage, &cancel).await;
        assert_eq!(result, Err(StageError::Cancelled));
        assert!(!stage.exists(), "nothing is extracted after a cancel");
    }

    fn release_with_assets(names: &[&str]) -> ReleaseInfo {
        let assets: Vec<_> = names
            .iter()
            .map(|n| {
                serde_json::json!({
                    "name": n,
                    "browser_download_url": format!("https://github.com/aey-dev/downlark/releases/download/v1/{n}"),
                    "size": 1,
                })
            })
            .collect();
        parse_release_json(&serde_json::json!({ "tag_name": "v1.0.0", "assets": assets })).unwrap()
    }

    #[test]
    fn firefox_asset_is_always_the_signed_xpi() {
        const SIGNED: &str = "mdm-extension-firefox-signed.xpi";
        const UNSIGNED: &str = "mdm-extension-firefox.xpi";
        for names in [[SIGNED, UNSIGNED], [UNSIGNED, SIGNED]] {
            assert_eq!(release_with_assets(&names).firefox_xpi.unwrap().name, SIGNED);
        }
        assert!(release_with_assets(&[UNSIGNED]).firefox_xpi.is_none());
    }

    #[test]
    fn local_xpi_lookup_ignores_unsigned_builds() {
        let tmp = tempfile::tempdir().unwrap();
        let ext = tmp.path().join("extension");
        fs::create_dir_all(ext.join("dist")).unwrap();
        fs::write(ext.join("mdm-extension-firefox.xpi"), b"u").unwrap();
        fs::write(ext.join("dist").join("mdm-extension-firefox.xpi"), b"u").unwrap();
        assert_eq!(local_signed_xpi(tmp.path()), None);
        let signed = ext.join("mdm-extension-firefox-signed.xpi");
        fs::write(&signed, b"s").unwrap();
        assert_eq!(local_signed_xpi(tmp.path()), Some(signed));
    }

    #[cfg(windows)]
    mod update_script {
        use super::*;
        use std::os::windows::fs::OpenOptionsExt;
        use std::os::windows::process::CommandExt;
        use std::process::{Child, Command, Stdio};

        const HOST: &str = "mdm-native-host.exe";
        const APP: &str = "my-download-manager.exe";

        struct KillOnDrop(Child);
        impl Drop for KillOnDrop {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }

        fn system32(rel: &str) -> PathBuf {
            PathBuf::from(std::env::var_os("SystemRoot").unwrap())
                .join("System32")
                .join(rel)
        }

        fn powershell() -> Command {
            let mut cmd = Command::new(system32(r"WindowsPowerShell\v1.0\powershell.exe"));
            cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass"])
                .env_remove("PSModulePath")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(CREATE_NO_WINDOW);
            cmd
        }

        /// Windowless exe that only writes `restarted.txt` next to itself and exits.
        fn restart_probe(dir: &Path) -> Vec<u8> {
            let out = dir.join("probe.exe");
            let source = "class P { static void Main() { System.IO.File.WriteAllText(\
                System.IO.Path.Combine(System.AppDomain.CurrentDomain.BaseDirectory, \
                \"restarted.txt\"), \"ok\"); } }";
            let status = powershell()
                .arg("-Command")
                .arg("Add-Type -TypeDefinition $env:MDM_PROBE_SRC -OutputType WindowsApplication -OutputAssembly $env:MDM_PROBE_OUT")
                .env("MDM_PROBE_SRC", source)
                .env("MDM_PROBE_OUT", &out)
                .status()
                .unwrap();
            assert!(status.success());
            fs::read(out).unwrap()
        }

        fn put(root: &Path, rel: &str, data: &[u8]) {
            let p = root.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, data).unwrap();
        }

        struct Dirs {
            _tmp: tempfile::TempDir,
            stage: PathBuf,
            src: PathBuf,
            dst: PathBuf,
            script: PathBuf,
            log: PathBuf,
        }

        fn dirs() -> Dirs {
            let tmp = tempfile::tempdir().unwrap();
            let base = tmp.path().join("Yeni klas\u{f6}r \u{11f}\u{fc}\u{15f}\u{131}\u{f6}\u{e7}");
            let d = Dirs {
                stage: base.join("staging"),
                src: base.join("staging").join("payload"),
                dst: base.join("dst"),
                script: base.join("apply-update.ps1"),
                log: base.join("apply-update.log"),
                _tmp: tmp,
            };
            fs::create_dir_all(&d.src).unwrap();
            fs::create_dir_all(&d.dst).unwrap();
            d
        }

        fn run(d: &Dirs, pid: u32, wait_steps: u32) {
            let script = build_update_script(
                pid, &d.src, &d.dst, &d.stage, APP, wait_steps, OLD, "v9.0.0-beta.1",
            );
            fs::write(&d.script, script).unwrap();
            powershell().arg("-File").arg(&d.script).status().unwrap();
        }

        const OLD: &str = "0.4.3-beta";

        fn outcome(d: &Dirs, current: &str) -> Option<UpdateResultKind> {
            let dir = d.script.parent().unwrap();
            let found = take_update_result(dir, current);
            assert!(!dir.join(UPDATE_RESULT_FILE).exists(), "result is shown once");
            found.map(|o| o.kind)
        }

        fn exited_pid() -> u32 {
            let mut c = Command::new(system32("whoami.exe"))
                .stdout(Stdio::null())
                .creation_flags(CREATE_NO_WINDOW)
                .spawn()
                .unwrap();
            c.wait().unwrap();
            c.id()
        }

        fn wait_restart(dst: &Path) -> bool {
            (0..50).any(|_| {
                std::thread::sleep(Duration::from_millis(100));
                dst.join("restarted.txt").is_file()
            })
        }

        #[test]
        fn replaces_running_host_keeps_user_data_and_restarts() {
            let d = dirs();
            let probe = restart_probe(d._tmp.path());
            put(&d.src, APP, &probe);
            put(&d.src, HOST, b"new-host");
            put(&d.src, "extension/dist/a.txt", b"new-ext");
            put(&d.src, "data/mdm.sqlite", b"payload-db");
            put(&d.src, "mdm.sqlite", b"payload-db");
            put(&d.dst, APP, b"old-app");
            put(&d.dst, "extension/dist/a.txt", b"old-ext");
            put(&d.dst, "data/mdm.sqlite", b"user-db");
            put(&d.dst, "mdm.sqlite", b"user-db");
            let stale = format!("{HOST}.20200101000000000.old.exe");
            let foreign = "other.exe.20200101000000000.old.exe";
            put(&d.dst, &stale, b"x");
            put(&d.dst, foreign, b"x");
            fs::copy(system32("PING.EXE"), d.dst.join(HOST)).unwrap();
            let mut host = KillOnDrop(
                Command::new(d.dst.join(HOST))
                    .args(["-n", "30", "127.0.0.1"])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .creation_flags(CREATE_NO_WINDOW)
                    .spawn()
                    .unwrap(),
            );

            run(&d, exited_pid(), UPDATE_WAIT_STEPS);

            assert!(host.0.try_wait().unwrap().is_none(), "old host must still be running");
            assert!(!d.log.exists(), "{}", fs::read_to_string(&d.log).unwrap_or_default());
            assert_eq!(fs::read(d.dst.join(HOST)).unwrap(), b"new-host");
            assert_eq!(fs::read(d.dst.join("extension/dist/a.txt")).unwrap(), b"new-ext");
            assert!(!d.dst.join("extension/extension").exists());
            assert!(!d.dst.join("extension/dist/dist").exists());
            assert_eq!(fs::read(d.dst.join("data/mdm.sqlite")).unwrap(), b"user-db");
            assert_eq!(fs::read(d.dst.join("mdm.sqlite")).unwrap(), b"user-db");
            assert!(!d.dst.join(stale).exists());
            assert!(d.dst.join(foreign).exists());
            assert!(!d.stage.exists());
            assert!(wait_restart(&d.dst), "app was not restarted");
            assert_eq!(outcome(&d, "9.0.0-beta.1"), Some(UpdateResultKind::Updated));
        }

        #[test]
        fn failure_restores_executables_logs_and_restarts() {
            let d = dirs();
            let old_app = restart_probe(d._tmp.path());
            let mut new_app = old_app.clone();
            new_app.extend_from_slice(b"NEW");
            for (name, new, old) in [
                (APP, new_app.as_slice(), old_app.as_slice()),
                (HOST, b"new-host", b"old-host"),
                ("zz-locked.exe", b"new", b"old"),
            ] {
                put(&d.src, name, new);
                put(&d.dst, name, old);
            }
            let lock = fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(d.dst.join("zz-locked.exe"))
                .unwrap();

            run(&d, exited_pid(), UPDATE_WAIT_STEPS);
            drop(lock);

            assert_eq!(fs::read(d.dst.join(APP)).unwrap(), old_app);
            assert_eq!(fs::read(d.dst.join(HOST)).unwrap(), b"old-host");
            assert!(fs::read_to_string(&d.log).unwrap().contains("Update failed"));
            assert!(d.stage.exists());
            assert!(wait_restart(&d.dst), "app was not restarted");
            assert_eq!(outcome(&d, OLD), Some(UpdateResultKind::RolledBack));
        }

        #[test]
        fn still_running_app_skips_copy_and_restart() {
            let d = dirs();
            put(&d.src, APP, b"new-app");
            put(&d.dst, APP, b"old-app");

            run(&d, std::process::id(), 2);

            assert_eq!(fs::read(d.dst.join(APP)).unwrap(), b"old-app");
            assert!(fs::read_to_string(&d.log).unwrap().contains("still running"));
            assert!(d.stage.exists());
            assert_eq!(outcome(&d, OLD), Some(UpdateResultKind::NotApplied));
        }
    }
}
