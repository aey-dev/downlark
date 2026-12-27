use std::cmp::Ordering;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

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
    let html_url = if raw_html.starts_with("https://github.com/aey-dev/mdm/") {
        raw_html.to_string()
    } else {
        "https://github.com/aey-dev/mdm/releases".to_string()
    };
    let notes = v
        .get("body")
        .and_then(|b| b.as_str())
        .unwrap_or("")
        .trim()
        .chars()
        .take(4000)
        .collect::<String>();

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
            } else if lower.contains("firefox") && lower.ends_with(".xpi") {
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
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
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
    let total = resp.content_length().unwrap_or(expected_size);
    let tmp = dest.with_extension(format!(
        "{}.part",
        dest.extension()
            .and_then(|e| e.to_str())
            .unwrap_or("tmp")
    ));
    let mut file = File::create(&tmp).map_err(|e| e.to_string())?;
    let mut written: u64 = 0;
    let mut last_pct: f32 = -1.0;
    let mut stream = resp.bytes_stream();
    while let Some(chunk_res) = stream.next().await {
        let chunk = match chunk_res {
            Ok(c) => c,
            Err(e) => {
                drop(file);
                let _ = fs::remove_file(&tmp);
                return Err(e.to_string());
            }
        };
        written = written.saturating_add(chunk.len() as u64);
        if written > MAX_DOWNLOAD_BYTES {
            drop(file);
            let _ = fs::remove_file(&tmp);
            return Err("Downloaded asset exceeds size limit".into());
        }
        if let Err(e) = file.write_all(&chunk) {
            drop(file);
            let _ = fs::remove_file(&tmp);
            return Err(e.to_string());
        }
        if total > 0 {
            let pct = (written as f32 / total as f32).clamp(0.0, 1.0);
            if pct - last_pct >= 0.02 || pct >= 0.999 {
                last_pct = pct;
                on_progress(pct);
            }
        }
    }
    file.flush().map_err(|e| e.to_string())?;
    drop(file);
    if dest.exists() {
        let _ = fs::remove_file(dest);
    }
    fs::rename(&tmp, dest).map_err(|e| e.to_string())?;
    on_progress(1.0);
    Ok(written)
}

/// Checks GitHub Releases for the latest MDM release (falls back to `/releases?per_page=5` if `/latest` is 404).
pub async fn fetch_latest_release(proxy_url: &str) -> Result<ReleaseInfo, String> {
    let client = api_client(proxy_url, 15)?;
    let latest_url = "https://api.github.com/repos/aey-dev/mdm/releases/latest";
    match fetch_json_bounded(&client, latest_url).await {
        Ok(v) => parse_release_json(&v),
        Err(err) if err == "HTTP 404" => {
            let list = fetch_json_bounded(
                &client,
                "https://api.github.com/repos/aey-dev/mdm/releases?per_page=5",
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

/// Downloads, SHA-256 verifies, extracts, and prepares the self-update PowerShell swap script.
pub async fn download_and_stage_app_update<F>(
    release: &ReleaseInfo,
    is_portable: bool,
    proxy_url: &str,
    mut on_progress: F,
) -> Result<StagedUpdate, String>
where
    F: FnMut(f32, String),
{
    let asset = release
        .app_asset_for_mode(is_portable)
        .ok_or_else(|| "Release has no Windows ZIP asset".to_string())?
        .clone();
    let sums_url = release
        .sha256sums_url
        .clone()
        .ok_or_else(|| "Release has no SHA256SUMS.txt for verification".to_string())?;

    let client = api_client(proxy_url, 60)?;
    let updates_dir = crate::data_dir().join("updates");
    let staging_dir = updates_dir.join("staging");
    let _ = fs::remove_dir_all(&staging_dir);
    fs::create_dir_all(&staging_dir).map_err(|e| e.to_string())?;

    let zip_path = updates_dir.join(&asset.name);
    on_progress(0.05, format!("{}...", asset.name));
    download_to_file_with_progress(&client, &asset.download_url, &zip_path, asset.size, |p| {
        on_progress(0.05 + p * 0.65, asset.name.clone());
    })
    .await?;

    on_progress(0.75, "SHA-256...".into());
    let sums_text = fetch_text_bounded(&client, &sums_url, MAX_SUMS_BYTES).await?;
    verify_sha256_against_manifest(&zip_path, &sums_text, &asset.name)?;

    on_progress(0.85, "Extracting...".into());
    let extract_dir = staging_dir.clone();
    let zip_clone = zip_path.clone();
    tokio::task::spawn_blocking(move || extract_zip_safe(&zip_clone, &extract_dir, MAX_ZIP_EXTRACT_BYTES))
        .await
        .map_err(|e| e.to_string())??;
    let _ = fs::remove_file(&zip_path);

    let payload_root = find_single_root_dir(&staging_dir);
    let cur_exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let target_dir = cur_exe
        .parent()
        .ok_or_else(|| "Cannot determine executable directory".to_string())?
        .to_path_buf();
    let exe_name = cur_exe
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("my-download-manager.exe")
        .to_string();

    let script_path = updates_dir.join("apply-update.ps1");
    let pid = std::process::id();
    let src_s = payload_root.to_string_lossy().replace('\'', "''");
    let dst_s = target_dir.to_string_lossy().replace('\'', "''");
    let stage_s = staging_dir.to_string_lossy().replace('\'', "''");
    let exe_s = exe_name.replace('\'', "''");

    let script = format!(
        "$ErrorActionPreference = 'Stop'\n\
         $pidToWait = {pid}\n\
         $src = '{src_s}'\n\
         $dst = '{dst_s}'\n\
         $stage = '{stage_s}'\n\
         $exe = Join-Path $dst '{exe_s}'\n\
         for ($i = 0; $i -lt 60; $i++) {{\n\
           if (-not (Get-Process -Id $pidToWait -ErrorAction SilentlyContinue)) {{ break }}\n\
           Start-Sleep -Milliseconds 250\n\
         }}\n\
         Get-ChildItem -LiteralPath $src -Force | ForEach-Object {{\n\
           if ($_.Name -ieq 'data' -or $_.Name -ieq 'mdm.sqlite' -or $_.Name -ieq 'mdm.sqlite-wal' -or $_.Name -ieq 'mdm.sqlite-shm') {{ return }}\n\
           $target = Join-Path $dst $_.Name\n\
           Copy-Item -LiteralPath $_.FullName -Destination $target -Recurse -Force\n\
         }}\n\
         if (Test-Path -LiteralPath $exe) {{\n\
           Start-Process -FilePath $exe -WorkingDirectory $dst\n\
         }}\n\
         Start-Sleep -Milliseconds 500\n\
         Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue\n"
    );
    fs::write(&script_path, script).map_err(|e| e.to_string())?;
    on_progress(1.0, "Ready".into());

    Ok(StagedUpdate {
        staging_dir: payload_root,
        script_path,
        target_dir,
        exe_name,
    })
}

pub fn launch_staged_update_script(staged: &StagedUpdate) -> Result<(), String> {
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
        if let Some(dir) = exe.parent() {
            let candidates = [
                dir.join("extension").join("mdm-extension-firefox-signed.xpi"),
                dir.join("extension").join("mdm-extension-firefox.xpi"),
                dir.join("extension").join("dist").join("mdm-extension-firefox.xpi"),
            ];
            for c in candidates {
                if c.is_file() {
                    return Ok(c);
                }
            }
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
            "https://github.com/aey-dev/mdm/releases/download/v0.3.5-beta/mdm.zip"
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
}
