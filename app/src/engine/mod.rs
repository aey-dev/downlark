pub mod auth;
pub mod batch;
pub mod checksum;
pub mod encoding;
pub mod errors;
pub mod external;
pub mod filename;
pub mod limiter;
pub mod media;
pub mod persist;
pub mod probe;
pub mod queue;
pub mod refresh;
pub mod retry;
pub mod scheduler;
pub mod segment;
pub mod site;
pub mod speed;
pub mod writer;

use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::Bytes;
use futures_util::StreamExt;
use parking_lot::Mutex;
use reqwest::header::{
    HeaderMap, HeaderValue, ACCEPT_ENCODING, COOKIE, IF_RANGE, RANGE, REFERER, USER_AGENT,
};
use reqwest::{Client, Response};
use serde::{Deserialize, Serialize};
use tokio::sync::Notify;

pub use filename::{filename_from_url, percent_decode_preserve_plus, sanitize_filename, unique_path};

use auth::SensitiveHeaders;
use checksum::{verify_file_streaming, verify_overlap_64k, ChecksumOutcome, ExpectedChecksum};
use encoding::{decode_file_if_needed, DecodeOutcome};
use errors::{describe_error_text, ErrorAction};
use external::{
    build_ffmpeg_remux_args, build_ytdlp_resolve_args, ffmpeg_concat_escape_line, find_tool,
    run_defender_scan, CommandRule, ScanResult, ToolKind,
};
use limiter::{acquire_chain, is_any_limited, GcraLimiter};
use persist::{DownloadRecord, SegmentRecord, Store};
use probe::ProbeResult;
use refresh::{probe_refreshed_url, LinkRefresher, MirrorPool};
use retry::{
    classify_http, is_disk_full_error, parse_retry_after, DownloadClock, HostLimits,
    RetryOutcome, RetryPolicy, Trouble,
};
use segment::{
    adaptive_next_request_size, pieces_make_up_file, Assignment, SegmentPlan, SegmentTable,
    MIN_REQUEST_SIZE,
};
use speed::{ShownSpeed, SpeedMeter};
use writer::{
    allocate_file, apply_server_timestamp, available_disk_space, clear_sparse_and_finish,
    is_delete_pending, parts, rename_no_replace, rescue_deleted_file, write_zone_identifier,
    MemoryBudget, WritePacket, WriterHandle, DEFAULT_MEMORY_BUDGET, DEFAULT_WRITE_BUFFER,
};

pub const DEFAULT_CONNECTIONS: u32 = 8;
pub const DEFAULT_MAX_CONCURRENT: u32 = 3;
pub const MIN_SPLIT_SIZE: u64 = 1024 * 1024;
const DEFAULT_USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:162.0) Gecko/20100101 Firefox/162.0";
const IGNORED_RANGES_LIMIT: u32 = 8;
const SINGLE_STREAM_FALLBACK_MAX: u64 = 64 * 1024 * 1024;
const CHECKPOINT_INTERVAL: Duration = Duration::from_millis(2500);
const PROGRESS_EMIT_INTERVAL: Duration = Duration::from_millis(250);
const OVERLAP_VERIFY_BYTES: u64 = 64 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("{0}")]
    Message(String),
    #[error(transparent)]
    Http(#[from] reqwest::Error),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Db(#[from] rusqlite::Error),
}

pub(crate) fn error_action_label(action: ErrorAction) -> &'static str {
    match action {
        ErrorAction::None => "none",
        ErrorAction::Retry => "retry",
        ErrorAction::RefreshLink => "refreshLink",
        ErrorAction::OpenSettings => "openSettings",
        ErrorAction::CheckDisk => "checkDisk",
        ErrorAction::OpenInBrowser => "openInBrowser",
        ErrorAction::EditAuth => "editAuth",
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadRequest {
    pub url: String,
    pub filename: Option<String>,
    pub cookies: Option<String>,
    pub referrer: Option<String>,
    pub user_agent: Option<String>,
    #[serde(default)]
    pub original_url: Option<String>,
    #[serde(default)]
    pub final_url: Option<String>,
    #[serde(default)]
    pub final_url_cookies: Option<String>,
    #[serde(default)]
    pub origin: Option<String>,
    /// RAM-only authorization header; never persisted to SQLite.
    #[serde(default)]
    pub authorization: Option<String>,
    #[serde(default)]
    pub expected_checksum: Option<String>,
    #[serde(default)]
    pub source_url: Option<String>,
    #[serde(default)]
    pub queue_id: Option<String>,
    #[serde(default)]
    pub category_id: Option<String>,
    #[serde(default)]
    pub dest_dir: Option<String>,
    #[serde(default)]
    pub connections: Option<u32>,
    #[serde(default)]
    pub mirror_urls: Vec<String>,
    #[serde(default)]
    pub incognito: bool,
    #[serde(default)]
    pub media_kind: Option<String>,
    #[serde(default)]
    pub manifest_body: Option<String>,
    #[serde(default)]
    pub content_type: Option<String>,
    #[serde(default)]
    pub file_size_hint: Option<u64>,
    #[serde(default)]
    pub priority: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadView {
    pub id: String,
    pub url: String,
    pub filename: String,
    pub dest_path: String,
    pub total_size: Option<u64>,
    pub downloaded: u64,
    pub status: String,
    pub error: Option<String>,
    pub connections: u32,
    pub speed_bps: u64,
    pub eta_secs: Option<u64>,
    pub created_at: i64,
    #[serde(default)]
    pub queue_id: Option<String>,
    #[serde(default)]
    pub category_id: Option<String>,
    #[serde(default)]
    pub expected_checksum: Option<String>,
    #[serde(default)]
    pub error_title: Option<String>,
    #[serde(default)]
    pub error_solution: Option<String>,
    #[serde(default)]
    pub error_action: Option<String>,
    #[serde(default)]
    pub priority: i32,
    #[serde(default)]
    pub total_speed_ready: bool,
}

fn default_true() -> bool {
    true
}
fn default_speed_mode() -> String {
    "off".into()
}
fn default_read_timeout_secs() -> u64 {
    30
}
fn default_memory_budget_mb() -> u64 {
    64
}
fn default_duplicate_strategy() -> String {
    "rename".into()
}
fn default_theme_mode() -> String {
    "system".into()
}
fn default_accent_color() -> String {
    "blue".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub download_dir: String,
    pub connections: u32,
    pub max_concurrent: u32,
    pub start_with_windows: bool,
    pub clipboard_watch: bool,
    pub notify_on_complete: bool,
    #[serde(default)]
    pub speed_limit_bps: u64,
    #[serde(default = "default_speed_mode")]
    pub speed_limit_mode: String,
    #[serde(default)]
    pub proxy_url: String,
    #[serde(default = "default_true")]
    pub http1_only: bool,
    #[serde(default = "default_read_timeout_secs")]
    pub read_timeout_secs: u64,
    #[serde(default = "default_memory_budget_mb")]
    pub memory_budget_mb: u64,
    #[serde(default)]
    pub min_capture_size_kb: u64,
    #[serde(default = "default_true")]
    pub capture_enabled: bool,
    #[serde(default)]
    pub hold_to_capture: bool,
    #[serde(default)]
    pub allow_incognito_capture: bool,
    #[serde(default)]
    pub excluded_sites: Vec<String>,
    #[serde(default = "default_true")]
    pub keep_awake: bool,
    #[serde(default)]
    pub apply_server_timestamp: bool,
    #[serde(default)]
    pub defender_scan_on_complete: bool,
    #[serde(default = "default_duplicate_strategy")]
    pub duplicate_strategy: String,
    #[serde(default)]
    pub custom_ffmpeg_path: String,
    #[serde(default)]
    pub custom_ytdlp_path: String,
    #[serde(default)]
    pub post_complete_command: String,
    #[serde(default = "default_theme_mode")]
    pub theme_mode: String,
    #[serde(default = "default_accent_color")]
    pub accent_color: String,
    #[serde(default = "default_true")]
    pub mica_enabled: bool,
}

impl Default for Settings {
    fn default() -> Self {
        let download_dir = dirs::download_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("."))
            .to_string_lossy()
            .into_owned();
        Self {
            download_dir,
            connections: DEFAULT_CONNECTIONS,
            max_concurrent: DEFAULT_MAX_CONCURRENT,
            start_with_windows: false,
            // H-16: opt-in by default so clipboard contents are not read silently.
            clipboard_watch: false,
            notify_on_complete: true,
            speed_limit_bps: 0,
            speed_limit_mode: "off".into(),
            proxy_url: String::new(),
            http1_only: true,
            read_timeout_secs: 30,
            memory_budget_mb: 64,
            min_capture_size_kb: 0,
            capture_enabled: true,
            hold_to_capture: false,
            allow_incognito_capture: false,
            excluded_sites: Vec::new(),
            keep_awake: true,
            apply_server_timestamp: false,
            defender_scan_on_complete: false,
            duplicate_strategy: "rename".into(),
            custom_ffmpeg_path: String::new(),
            custom_ytdlp_path: String::new(),
            post_complete_command: String::new(),
            theme_mode: "system".into(),
            accent_color: "blue".into(),
            mica_enabled: true,
        }
    }
}

impl Settings {
    pub fn clamped(mut self) -> Self {
        self.connections = self.connections.clamp(1, 16);
        self.max_concurrent = self.max_concurrent.clamp(1, 8);
        self.read_timeout_secs = self.read_timeout_secs.clamp(5, 600);
        self.memory_budget_mb = self.memory_budget_mb.clamp(4, 256);
        let mode = self.speed_limit_mode.trim().to_ascii_lowercase();
        self.speed_limit_mode = match mode.as_str() {
            "always" => "always".into(),
            "when_busy" | "whenbusy" | "enabledwhenbusy" => "when_busy".into(),
            _ => "off".into(),
        };
        let dup = self.duplicate_strategy.trim().to_ascii_lowercase();
        self.duplicate_strategy = match dup.as_str() {
            "skip" => "skip".into(),
            "overwrite" => "overwrite".into(),
            "ask" => "ask".into(),
            _ => "rename".into(),
        };
        let theme = self.theme_mode.trim().to_ascii_lowercase();
        self.theme_mode = match theme.as_str() {
            "light" => "light".into(),
            "dark" => "dark".into(),
            _ => "system".into(),
        };
        let accent = self.accent_color.trim().to_ascii_lowercase();
        self.accent_color = match accent.as_str() {
            "violet" => "violet".into(),
            "emerald" => "emerald".into(),
            "coral" => "coral".into(),
            "amber" => "amber".into(),
            _ => "blue".into(),
        };
        self
    }

    pub fn from_map(map: &BTreeMap<String, String>) -> Self {
        let mut s = Self::default();
        for (key, value) in map {
            match key.as_str() {
                "download_dir" => s.download_dir = value.clone(),
                "connections" => {
                    if let Ok(n) = value.parse() {
                        s.connections = n;
                    }
                }
                "max_concurrent" => {
                    if let Ok(n) = value.parse() {
                        s.max_concurrent = n;
                    }
                }
                "start_with_windows" => s.start_with_windows = parse_flag(value),
                "clipboard_watch" => s.clipboard_watch = parse_flag(value),
                "notify_on_complete" => s.notify_on_complete = parse_flag(value),
                "speed_limit_bps" => {
                    if let Ok(n) = value.parse() {
                        s.speed_limit_bps = n;
                    }
                }
                "speed_limit_mode" => s.speed_limit_mode = value.clone(),
                "proxy_url" => s.proxy_url = value.clone(),
                "http1_only" => s.http1_only = parse_flag(value),
                "read_timeout_secs" => {
                    if let Ok(n) = value.parse() {
                        s.read_timeout_secs = n;
                    }
                }
                "memory_budget_mb" => {
                    if let Ok(n) = value.parse() {
                        s.memory_budget_mb = n;
                    }
                }
                "min_capture_size_kb" => {
                    if let Ok(n) = value.parse() {
                        s.min_capture_size_kb = n;
                    }
                }
                "capture_enabled" => s.capture_enabled = parse_flag(value),
                "hold_to_capture" => s.hold_to_capture = parse_flag(value),
                "allow_incognito_capture" => s.allow_incognito_capture = parse_flag(value),
                "excluded_sites" => {
                    if let Ok(list) = serde_json::from_str::<Vec<String>>(value) {
                        s.excluded_sites = list;
                    } else {
                        s.excluded_sites = value
                            .lines()
                            .map(str::trim)
                            .filter(|l| !l.is_empty())
                            .map(ToOwned::to_owned)
                            .collect();
                    }
                }
                "keep_awake" => s.keep_awake = parse_flag(value),
                "apply_server_timestamp" => s.apply_server_timestamp = parse_flag(value),
                "defender_scan_on_complete" => s.defender_scan_on_complete = parse_flag(value),
                "duplicate_strategy" => s.duplicate_strategy = value.clone(),
                "custom_ffmpeg_path" => s.custom_ffmpeg_path = value.clone(),
                "custom_ytdlp_path" => s.custom_ytdlp_path = value.clone(),
                "post_complete_command" => s.post_complete_command = value.clone(),
                "theme_mode" => s.theme_mode = value.clone(),
                "accent_color" => s.accent_color = value.clone(),
                "mica_enabled" => s.mica_enabled = parse_flag(value),
                _ => {}
            }
        }
        s.clamped()
    }

    pub fn to_map(&self) -> Vec<(&'static str, String)> {
        let excluded_json =
            serde_json::to_string(&self.excluded_sites).unwrap_or_else(|_| "[]".into());
        vec![
            ("download_dir", self.download_dir.clone()),
            ("connections", self.connections.to_string()),
            ("max_concurrent", self.max_concurrent.to_string()),
            ("start_with_windows", flag_text(self.start_with_windows).into()),
            ("clipboard_watch", flag_text(self.clipboard_watch).into()),
            ("notify_on_complete", flag_text(self.notify_on_complete).into()),
            ("speed_limit_bps", self.speed_limit_bps.to_string()),
            ("speed_limit_mode", self.speed_limit_mode.clone()),
            ("proxy_url", self.proxy_url.clone()),
            ("http1_only", flag_text(self.http1_only).into()),
            ("read_timeout_secs", self.read_timeout_secs.to_string()),
            ("memory_budget_mb", self.memory_budget_mb.to_string()),
            ("min_capture_size_kb", self.min_capture_size_kb.to_string()),
            ("capture_enabled", flag_text(self.capture_enabled).into()),
            ("hold_to_capture", flag_text(self.hold_to_capture).into()),
            (
                "allow_incognito_capture",
                flag_text(self.allow_incognito_capture).into(),
            ),
            ("excluded_sites", excluded_json),
            ("keep_awake", flag_text(self.keep_awake).into()),
            (
                "apply_server_timestamp",
                flag_text(self.apply_server_timestamp).into(),
            ),
            (
                "defender_scan_on_complete",
                flag_text(self.defender_scan_on_complete).into(),
            ),
            ("duplicate_strategy", self.duplicate_strategy.clone()),
            ("custom_ffmpeg_path", self.custom_ffmpeg_path.clone()),
            ("custom_ytdlp_path", self.custom_ytdlp_path.clone()),
            ("post_complete_command", self.post_complete_command.clone()),
            ("theme_mode", self.theme_mode.clone()),
            ("accent_color", self.accent_color.clone()),
            ("mica_enabled", flag_text(self.mica_enabled).into()),
        ]
    }
}

fn parse_flag(value: &str) -> bool {
    matches!(value.trim(), "1" | "true" | "TRUE" | "yes")
}

fn flag_text(value: bool) -> &'static str {
    if value { "1" } else { "0" }
}

pub struct JobControl {
    pub serial: u64,
    pub pause: AtomicBool,
    pub cancel: AtomicBool,
    pub fatal_cancel: AtomicBool,
    pub notify: Notify,
    pub refresh_notify: Notify,
    pub source_generation: AtomicU64,
    pub segment_table: Mutex<Option<Arc<SegmentTable>>>,
}

impl JobControl {
    pub fn new() -> Arc<Self> {
        Self::with_serial(0)
    }

    pub fn with_serial(serial: u64) -> Arc<Self> {
        Arc::new(Self {
            serial,
            pause: AtomicBool::new(false),
            cancel: AtomicBool::new(false),
            fatal_cancel: AtomicBool::new(false),
            notify: Notify::new(),
            refresh_notify: Notify::new(),
            source_generation: AtomicU64::new(0),
            segment_table: Mutex::new(None),
        })
    }

    pub fn request_pause(&self) {
        self.pause.store(true, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    pub fn request_cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
        self.pause.store(true, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    pub fn request_fatal_cancel(&self) {
        self.fatal_cancel.store(true, Ordering::SeqCst);
        self.pause.store(true, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    pub fn stopped(&self) -> bool {
        self.pause.load(Ordering::SeqCst)
            || self.cancel.load(Ordering::SeqCst)
            || self.fatal_cancel.load(Ordering::SeqCst)
    }
}

pub struct RunContext {
    pub store: Arc<Mutex<Store>>,
    pub client: Client,
    pub id: String,
    pub control: Arc<JobControl>,
    pub settings: Settings,
    pub budget: Arc<MemoryBudget>,
    pub limiters: Vec<Arc<GcraLimiter>>,
    pub host_limits: Arc<Mutex<HostLimits>>,
    pub sensitive_headers: Arc<SensitiveHeaders>,
    pub mirror_urls: Vec<String>,
    pub media_kind: Option<String>,
    pub manifest_body: Option<String>,
    pub on_progress: Arc<dyn Fn(DownloadView) + Send + Sync>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetectedMedia {
    Hls,
    Dash,
    YtDlp,
}

/// Detects whether a download request/record should be handled by the HLS/DASH/yt-dlp pipeline.
pub fn detect_media_kind(
    url: &str,
    media_kind: Option<&str>,
    content_type: Option<&str>,
    manifest_body: Option<&str>,
) -> Option<DetectedMedia> {
    if let Some(kind) = media_kind {
        match kind.trim().to_ascii_lowercase().as_str() {
            "hls" | "m3u8" => return Some(DetectedMedia::Hls),
            "dash" | "mpd" => return Some(DetectedMedia::Dash),
            "ytdlp" | "yt-dlp" => return Some(DetectedMedia::YtDlp),
            _ => {}
        }
    }
    if let Some(body) = manifest_body {
        let trimmed = body.trim_start_matches('\u{feff}').trim_start();
        if trimmed.starts_with("#EXTM3U") {
            return Some(DetectedMedia::Hls);
        }
        if trimmed.contains("<MPD") {
            return Some(DetectedMedia::Dash);
        }
    }
    if let Some(ct) = content_type {
        let low = ct.to_ascii_lowercase();
        if low.contains("mpegurl") {
            return Some(DetectedMedia::Hls);
        }
        if low.contains("dash+xml") {
            return Some(DetectedMedia::Dash);
        }
    }
    if let Ok(parsed) = url::Url::parse(url) {
        let path = parsed.path().to_ascii_lowercase();
        if path.ends_with(".m3u8") {
            return Some(DetectedMedia::Hls);
        }
        if path.ends_with(".mpd") {
            return Some(DetectedMedia::Dash);
        }
    }
    None
}

pub fn normalize_proxy_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix("socks5://") {
        Some(format!("socks5h://{rest}"))
    } else {
        Some(trimmed.to_string())
    }
}

pub fn http_client() -> Result<Client, EngineError> {
    http_client_with_opts(true, None, Duration::from_secs(30))
}

pub fn http_client_with_opts(
    http1_only: bool,
    proxy_url: Option<&str>,
    read_timeout: Duration,
) -> Result<Client, EngineError> {
    let policy = reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= 10 {
            return attempt.error("Çok fazla yönlendirme");
        }
        let initial = attempt
            .previous()
            .first()
            .map(|u| u.as_str())
            .unwrap_or("");
        let target = attempt.url().as_str();
        if site::is_ssrf_redirect_blocked(initial, target) {
            return attempt.error("Güvenlik nedeniyle yönlendirme engellendi");
        }
        attempt.follow()
    });

    let mut builder = Client::builder()
        .use_native_tls()
        .redirect(policy)
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(read_timeout.max(Duration::from_secs(5)))
        .referer(false)
        .tcp_nodelay(true)
        .user_agent(DEFAULT_USER_AGENT);

    if http1_only {
        builder = builder.http1_only();
    }

    if let Some(proxy_str) = proxy_url.and_then(normalize_proxy_url) {
        let proxy = reqwest::Proxy::all(&proxy_str)
            .map_err(|e| EngineError::Message(format!("Geçersiz proxy adresi: {e}")))?;
        builder = builder.proxy(proxy);
    } else {
        // Avoid routing loopback test traffic through environment proxies.
        builder = builder.no_proxy();
    }

    builder.build().map_err(EngineError::from)
}

pub fn build_headers(req: &DownloadRequest) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(ACCEPT_ENCODING, HeaderValue::from_static("identity"));

    if let Some(cookies) = req.cookies.as_deref().filter(|v| !v.is_empty()) {
        if !site::is_blocked_header("cookie") {
            if let Ok(value) = HeaderValue::from_str(cookies) {
                headers.insert(COOKIE, value);
            }
        }
    }
    if let Some(referrer) = req.referrer.as_deref().filter(|v| !v.is_empty()) {
        if !site::is_blocked_header("referer") {
            if let Ok(value) = HeaderValue::from_str(referrer) {
                headers.insert(REFERER, value);
            }
        }
    }
    let ua = req
        .user_agent
        .as_deref()
        .filter(|v| !v.is_empty())
        .unwrap_or(DEFAULT_USER_AGENT);
    if !site::is_blocked_header("user-agent") {
        if let Ok(value) = HeaderValue::from_str(ua) {
            headers.insert(USER_AGENT, value);
        }
    }
    if let Some(auth) = req.authorization.as_deref().filter(|v| !v.is_empty()) {
        if let Ok(value) = HeaderValue::from_str(auth) {
            headers.insert(reqwest::header::AUTHORIZATION, value);
        }
    }
    headers
}

pub fn prepare_record(
    store: &Store,
    settings: &Settings,
    request: DownloadRequest,
    probe: &ProbeResult,
) -> Result<DownloadRecord, EngineError> {
    let dir = request
        .dest_dir
        .clone()
        .filter(|d| !d.trim().is_empty())
        .unwrap_or_else(|| settings.download_dir.clone());
    prepare_record_with_dir(store, settings, request, probe, Path::new(&dir))
}

pub fn prepare_record_with_dir(
    store: &Store,
    settings: &Settings,
    request: DownloadRequest,
    probe: &ProbeResult,
    target_dir: &Path,
) -> Result<DownloadRecord, EngineError> {
    std::fs::create_dir_all(filename::long_path(target_dir))?;
    let raw_name = request
        .filename
        .as_deref()
        .filter(|v| !v.is_empty())
        .map(sanitize_filename)
        .or_else(|| probe.filename.clone())
        .unwrap_or_else(|| filename_from_url(&probe.final_url));
    let safe_name = filename::apply_mime_extension(&raw_name, probe.content_type.as_deref());
    let dest = unique_path(target_dir, &safe_name);
    let wanted_conns = request
        .connections
        .unwrap_or(settings.connections)
        .clamp(1, 16);
    let connections = if probe.accept_ranges
        && probe.size.unwrap_or(0) >= MIN_SPLIT_SIZE
        && wanted_conns > 1
    {
        wanted_conns
    } else {
        1
    };

    let now = chrono::Utc::now().timestamp();
    let persist_cookies = if request.incognito {
        None
    } else {
        request.cookies.clone()
    };
    let record = DownloadRecord {
        id: uuid::Uuid::new_v4().to_string(),
        url: request.url,
        final_url: probe.final_url.clone(),
        filename: dest
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&safe_name)
            .to_string(),
        dest_path: dest.to_string_lossy().into_owned(),
        total_size: probe.size,
        downloaded: 0,
        status: "queued".into(),
        error: None,
        connections,
        accept_ranges: probe.accept_ranges,
        etag: probe.etag.clone(),
        last_modified: probe.last_modified.clone(),
        cookies: persist_cookies,
        referrer: request.referrer,
        user_agent: request.user_agent,
        created_at: now,
        updated_at: now,
        category_id: request.category_id,
        queue_id: request.queue_id.or_else(|| Some("default".into())),
        expected_checksum: request.expected_checksum,
        source_url: request.source_url,
        min_speed_note: None,
        priority: request.priority,
        server_mtime: probe.last_modified.clone(),
        content_encoding: probe.content_encoding.clone(),
        content_type: probe.content_type.clone(),
    };
    store.insert_download(&record)?;
    if let Some(size) = probe.size {
        if size > 0 {
            let plans = SegmentPlan::split(size, connections, probe.accept_ranges);
            let segments: Vec<SegmentRecord> = plans
                .into_iter()
                .map(|plan| SegmentRecord {
                    download_id: record.id.clone(),
                    idx: plan.index,
                    start_byte: plan.start,
                    end_byte: plan.end,
                    downloaded: 0,
                })
                .collect();
            store.replace_segments(&record.id, &segments)?;
        }
        let cancel = AtomicBool::new(false);
        allocate_file(&dest, size, &cancel, |_, _| {})?;
    }
    Ok(record)
}

/// Backward-compatible 5-arg entry point wrapping [`run_download_with_ctx`].
pub async fn run_download(
    store: Arc<Mutex<Store>>,
    client: Client,
    id: String,
    control: Arc<JobControl>,
    on_progress: Arc<dyn Fn(DownloadView) + Send + Sync>,
) -> Result<(), EngineError> {
    let settings = {
        let store_c = store.clone();
        tokio::task::spawn_blocking(move || store_c.lock().load_settings())
            .await
            .map_err(|e| EngineError::Message(e.to_string()))??
    };
    let budget_bytes = (settings.memory_budget_mb.clamp(4, 256) as usize) * 1024 * 1024;
    let ctx = RunContext {
        store,
        client,
        id,
        control,
        settings,
        budget: MemoryBudget::new(budget_bytes.max(DEFAULT_MEMORY_BUDGET.min(budget_bytes))),
        limiters: Vec::new(),
        host_limits: Arc::new(Mutex::new(HostLimits::new())),
        sensitive_headers: Arc::new(SensitiveHeaders::new()),
        mirror_urls: Vec::new(),
        media_kind: None,
        manifest_body: None,
        on_progress,
    };
    run_download_with_ctx(ctx).await
}

struct OwnerGuard {
    path: PathBuf,
    owner: String,
}

impl Drop for OwnerGuard {
    fn drop(&mut self) {
        parts::release_owner(&self.path, &self.owner);
    }
}

/// Full segmented download execution with outer error persistence guarantee (H-3).
pub async fn run_download_with_ctx(ctx: RunContext) -> Result<(), EngineError> {
    let store = ctx.store.clone();
    let id = ctx.id.clone();
    let on_progress = ctx.on_progress.clone();
    let control = ctx.control.clone();

    let result = run_download_inner(ctx).await;

    if let Err(ref err) = result {
        if !control.cancel.load(Ordering::SeqCst) {
            let err_text = err.to_string();
            let store_c = store.clone();
            let id_c = id.clone();
            let _ = tokio::task::spawn_blocking(move || {
                let db = store_c.lock();
                let _ = db.set_status(&id_c, "error", Some(err_text));
            })
            .await;
            emit_snapshot_async(&store, &id, 0, None, &on_progress).await;
        }
    }
    result
}

async fn run_download_inner(ctx: RunContext) -> Result<(), EngineError> {
    let RunContext {
        store,
        client,
        id,
        control,
        settings,
        budget,
        limiters,
        host_limits,
        sensitive_headers,
        mirror_urls,
        media_kind,
        manifest_body,
        on_progress,
    } = ctx;

    let read_timeout = Duration::from_secs(settings.read_timeout_secs.clamp(5, 600));

    let record = {
        let store_c = store.clone();
        let id_c = id.clone();
        tokio::task::spawn_blocking(move || store_c.lock().get_download(&id_c))
            .await
            .map_err(|e| EngineError::Message(e.to_string()))??
            .ok_or_else(|| EngineError::Message("İndirme bulunamadı".into()))?
    };

    {
        let store_c = store.clone();
        let id_c = id.clone();
        tokio::task::spawn_blocking(move || store_c.lock().set_status(&id_c, "downloading", None))
            .await
            .map_err(|e| EngineError::Message(e.to_string()))??;
    }

    let ram_auth = sensitive_headers.get(&id);
    let request = DownloadRequest {
        url: record.final_url.clone(),
        filename: Some(record.filename.clone()),
        cookies: record.cookies.clone(),
        referrer: record.referrer.clone(),
        user_agent: record.user_agent.clone(),
        authorization: ram_auth.clone(),
        ..DownloadRequest::default()
    };
    let mut headers = build_headers(&request);
    if !site::cookies_may_go(&record.url, &record.final_url) {
        headers.remove(COOKIE);
    }

    let mut segments = {
        let store_c = store.clone();
        let id_c = id.clone();
        tokio::task::spawn_blocking(move || store_c.lock().segments(&id_c))
            .await
            .map_err(|e| EngineError::Message(e.to_string()))??
    };

    let mut current_record = record;
    let mut initial_response: Option<Response> = None;

    if let Some(mut detected) = detect_media_kind(
        &current_record.final_url,
        media_kind.as_deref(),
        current_record.content_type.as_deref(),
        manifest_body.as_deref(),
    ) {
        let mut active_manifest = manifest_body;
        if detected == DetectedMedia::YtDlp {
            let resolved = resolve_ytdlp_media(&current_record, &settings).await?;
            current_record.final_url = resolved.url.clone();
            if !site::cookies_may_go(&current_record.url, &current_record.final_url) {
                headers.remove(COOKIE);
                headers.remove(reqwest::header::AUTHORIZATION);
            }
            if let Some(new_name) = resolved.filename {
                let dest_dir = Path::new(&current_record.dest_path)
                    .parent()
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| PathBuf::from(&settings.download_dir));
                let next_dest = unique_path(&dest_dir, &new_name);
                let final_name = next_dest
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(&new_name)
                    .to_string();
                let dest_s = next_dest.to_string_lossy().into_owned();
                current_record.filename = final_name.clone();
                current_record.dest_path = dest_s.clone();
                let store_c = store.clone();
                let id_c = id.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    let _ = store_c
                        .lock()
                        .update_filename_and_dest(&id_c, &final_name, &dest_s);
                })
                .await;
            }
            if let Some(next_media) = detect_media_kind(
                &current_record.final_url,
                resolved.media_kind.as_deref(),
                None,
                None,
            ) {
                detected = next_media;
                active_manifest = None;
            } else {
                // Direct HTTP stream resolved by yt-dlp; continue through standard segmented engine.
                detected = DetectedMedia::YtDlp;
            }
        }

        match detected {
            DetectedMedia::Hls => {
                return run_hls_download(
                    store,
                    client,
                    current_record,
                    headers,
                    control,
                    settings,
                    limiters,
                    sensitive_headers,
                    read_timeout,
                    active_manifest,
                    on_progress,
                )
                .await;
            }
            DetectedMedia::Dash => {
                return run_dash_download(
                    store,
                    client,
                    current_record,
                    headers,
                    control,
                    settings,
                    limiters,
                    sensitive_headers,
                    read_timeout,
                    active_manifest,
                    on_progress,
                )
                .await;
            }
            DetectedMedia::YtDlp => {
                // Resolved to a direct HTTP file above; fall through to standard segmented download.
            }
        }
    }

    if segments.is_empty() && current_record.total_size.is_none() {
        let now_unix = chrono::Utc::now().timestamp();
        let single_only = site::one_request_only(&current_record.final_url, now_unix);
        let outcome = probe::probe_with_stream(
            &client,
            &current_record.final_url,
            &headers,
            single_only,
            true,
        )
        .await?;
        let probed = outcome.result;
        initial_response = outcome.initial_response;

        if probed.is_browser_check {
            return Err(EngineError::Message("Tarayıcı doğrulaması gerekli".into()));
        }
        if probed.is_web_page {
            return Err(EngineError::Message("Dosya yerine web sayfası alındı".into()));
        }

        let host = host_from_url(&probed.final_url);
        let allowed = host_limits
            .lock()
            .allowed_connections(&host, current_record.connections.max(1));
        let connections = if probed.accept_ranges && probed.size.unwrap_or(0) >= MIN_SPLIT_SIZE {
            allowed
        } else {
            1
        };

        {
            let store_c = store.clone();
            let id_c = id.clone();
            let probed_c = probed.clone();
            tokio::task::spawn_blocking(move || {
                store_c
                    .lock()
                    .update_probe_full(&id_c, &probed_c, connections, None)
            })
            .await
            .map_err(|e| EngineError::Message(e.to_string()))??;
        }

        current_record.final_url = probed.final_url;
        current_record.total_size = probed.size;
        current_record.accept_ranges = probed.accept_ranges;
        current_record.etag = probed.etag;
        current_record.last_modified = probed.last_modified.clone();
        current_record.server_mtime = probed.last_modified;
        current_record.content_type = probed.content_type;
        current_record.content_encoding = probed.content_encoding;
        current_record.connections = connections;

        if let Some(size) = current_record.total_size {
            if size == 0 {
                return finalize_zero_byte_download(
                    &store,
                    &current_record,
                    &sensitive_headers,
                    &settings,
                    &on_progress,
                )
                .await;
            }
            let plans = SegmentPlan::split(size, connections, current_record.accept_ranges);
            segments = plans
                .into_iter()
                .map(|plan| SegmentRecord {
                    download_id: id.clone(),
                    idx: plan.index,
                    start_byte: plan.start,
                    end_byte: plan.end,
                    downloaded: 0,
                })
                .collect();
            let store_c = store.clone();
            let id_c = id.clone();
            let segs_c = segments.clone();
            tokio::task::spawn_blocking(move || store_c.lock().replace_segments(&id_c, &segs_c))
                .await
                .map_err(|e| EngineError::Message(e.to_string()))??;
        } else {
            return run_unknown_size(
                store,
                client,
                current_record,
                headers,
                control,
                limiters,
                read_timeout,
                sensitive_headers,
                settings,
                initial_response,
                on_progress,
            )
            .await;
        }
    } else if current_record.total_size == Some(0) {
        return finalize_zero_byte_download(
            &store,
            &current_record,
            &sensitive_headers,
            &settings,
            &on_progress,
        )
        .await;
    }

    let Some(total_size) = current_record.total_size else {
        return run_unknown_size(
            store,
            client,
            current_record,
            headers,
            control,
            limiters,
            read_timeout,
            sensitive_headers,
            settings,
            initial_response,
            on_progress,
        )
        .await;
    };

    if segments.is_empty() && total_size > 0 {
        let plans = SegmentPlan::split(
            total_size,
            current_record.connections.max(1),
            current_record.accept_ranges,
        );
        segments = plans
            .into_iter()
            .map(|plan| SegmentRecord {
                download_id: id.clone(),
                idx: plan.index,
                start_byte: plan.start,
                end_byte: plan.end,
                downloaded: 0,
            })
            .collect();
        let store_c = store.clone();
        let id_c = id.clone();
        let segs_c = segments.clone();
        tokio::task::spawn_blocking(move || store_c.lock().replace_segments(&id_c, &segs_c))
            .await
            .map_err(|e| EngineError::Message(e.to_string()))??;
    }

    let dest_path = PathBuf::from(&current_record.dest_path);

    // Pre-flight disk space check accounting for already allocated partial size.
    let alloc_check_path = dest_path.clone();
    let check_res = tokio::task::spawn_blocking(move || {
        let existing_len = std::fs::metadata(filename::long_path(&alloc_check_path))
            .map(|m| m.len())
            .unwrap_or(0);
        let parent = alloc_check_path.parent().unwrap_or_else(|| Path::new("."));
        let avail = available_disk_space(parent);
        (existing_len, avail)
    })
    .await
    .map_err(|e| EngineError::Message(e.to_string()))?;
    let need = total_size.saturating_sub(check_res.0);
    if let Some(avail) = check_res.1 {
        if need > 0 && avail < need {
            return Err(EngineError::Message("Disk alanı yetersiz".into()));
        }
    }

    // Allocate or extend file without truncating existing partial data.
    {
        let alloc_path = dest_path.clone();
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let cancel_clone = cancel_flag.clone();
        let res = tokio::task::spawn_blocking(move || {
            allocate_file(&alloc_path, total_size, &cancel_clone, |_, _| {})
        })
        .await
        .map_err(|e| EngineError::Message(e.to_string()))?;
        if let Err(err) = res {
            if is_disk_full_error(&err) {
                return Err(EngineError::Message("Disk alanı yetersiz".into()));
            }
            return Err(EngineError::from(err));
        }
    }

    if !parts::claim_owner(&dest_path, &id) {
        return Err(EngineError::Message(
            "Hedef dosya başka bir indirme tarafından kullanılıyor".into(),
        ));
    }
    let _owner_guard = OwnerGuard {
        path: dest_path.clone(),
        owner: id.clone(),
    };

    let writer = {
        let p = dest_path.clone();
        let b = budget.clone();
        tokio::task::spawn_blocking(move || WriterHandle::open(&p, b, DEFAULT_WRITE_BUFFER))
            .await
            .map_err(|e| EngineError::Message(e.to_string()))??
    };
    let writer = Arc::new(writer);

    let table = Arc::new(SegmentTable::from_records(total_size, &segments));
    struct SegmentTableGuard(Arc<JobControl>);
    impl Drop for SegmentTableGuard {
        fn drop(&mut self) {
            *self.0.segment_table.lock() = None;
        }
    }
    *control.segment_table.lock() = Some(table.clone());
    let _segment_table_guard = SegmentTableGuard(control.clone());
    let clock = DownloadClock::new_shared();
    clock.start_run();

    let host = host_from_url(&current_record.final_url);
    let max_workers = if current_record.accept_ranges && total_size >= MIN_SPLIT_SIZE {
        host_limits
            .lock()
            .allowed_connections(&host, current_record.connections.max(1))
            .clamp(1, 16)
    } else {
        1
    };

    let speed_meter = Arc::new(Mutex::new(SpeedMeter::new()));
    let shown_speed = Arc::new(Mutex::new(ShownSpeed::new()));
    let mirror_pool = Arc::new(Mutex::new(MirrorPool::new(
        current_record.final_url.clone(),
        mirror_urls,
    )));
    let refresher = Arc::new(Mutex::new(LinkRefresher::new(
        current_record.source_url.clone(),
        if site::is_same_site(
            current_record.source_url.as_deref().unwrap_or(""),
            &current_record.url,
        ) {
            current_record.cookies.clone()
        } else {
            None
        },
    )));
    let active_url = Arc::new(Mutex::new(current_record.final_url.clone()));
    let via_final_url = Arc::new(AtomicBool::new(
        current_record.final_url != current_record.url,
    ));
    let ignored_ranges = Arc::new(AtomicU32::new(0));
    let strong_etag = current_record
        .etag
        .as_deref()
        .and_then(probe::extract_strong_etag);
    let whole_md5: Option<String> = None;
    let first_error: Arc<Mutex<Option<EngineError>>> = Arc::new(Mutex::new(None));
    let peers_reading = Arc::new(AtomicU32::new(0));
    let done_workers = Arc::new(AtomicBool::new(false));

    // Drop any unused single-stream response if we ended up with known size.
    let mut first_worker_stream = initial_response;

    let mut handles = Vec::with_capacity(max_workers as usize);
    for worker_id in 0..max_workers {
        let initial_resp = if worker_id == 0 {
            first_worker_stream.take()
        } else {
            None
        };
        let client_w = client.clone();
        let headers_w = headers.clone();
        let dest_w = dest_path.clone();
        let table_w = table.clone();
        let writer_w = writer.clone();
        let budget_w = budget.clone();
        let limiters_w = limiters.clone();
        let control_w = control.clone();
        let clock_w = clock.clone();
        let host_limits_w = host_limits.clone();
        let speed_w = speed_meter.clone();
        let mirror_w = mirror_pool.clone();
        let refresher_w = refresher.clone();
        let active_url_w = active_url.clone();
        let via_final_w = via_final_url.clone();
        let ignored_w = ignored_ranges.clone();
        let first_err_w = first_error.clone();
        let peers_w = peers_reading.clone();
        let orig_url = current_record.url.clone();
        let strong_etag_w = strong_etag.clone();
        let last_mod_w = current_record.last_modified.clone();
        let whole_md5_w = whole_md5.clone();
        let allow_ranges = current_record.accept_ranges;
        let user_agent_w = current_record.user_agent.clone();

        handles.push(tokio::spawn(async move {
            let mut retry_policy = RetryPolicy::new();
            let mut req_size = MIN_REQUEST_SIZE;
            let mut prev_speed = 0.0f64;
            let mut pending_initial = initial_resp;

            loop {
                if control_w.stopped() || writer_w.is_poisoned() {
                    break;
                }
                let typical = speed_w.lock().peek_rate(Instant::now()) as f64;
                let limited = is_any_limited(&limiters_w);
                let assignment = table_w.acquire(
                    worker_id,
                    allow_ranges && max_workers > 1,
                    allow_ranges && max_workers > 1,
                    typical,
                    limited,
                );
                let Some(assign) = assignment else {
                    if table_w.downloaded_bytes() >= total_size {
                        break;
                    }
                    tokio::select! {
                        _ = control_w.notify.notified() => break,
                        _ = tokio::time::sleep(Duration::from_millis(40)) => continue,
                    }
                };

                let (seg_idx, start_pos, seg_end, is_racer, seg_orig_start) = match assign {
                    Assignment::Owned {
                        seg_idx,
                        start,
                        pos,
                        end,
                        ..
                    } => (seg_idx, pos, end, false, start),
                    Assignment::TailRacer { seg_idx, pos, end } => (seg_idx, pos, end, true, pos),
                };

                let target_url = if mirror_w.lock().mirrors.is_empty() {
                    active_url_w.lock().clone()
                } else {
                    mirror_w.lock().pick(worker_id as usize).to_string()
                };
                let target_host = host_from_url(&target_url);
                let is_mirror = target_url != *active_url_w.lock();
                let few_reqs = host_limits_w.lock().should_few_requests(&target_host);

                let bounded_end = if allow_ranges && !is_racer {
                    let cap_end = start_pos
                        .saturating_add(req_size.saturating_sub(1))
                        .min(seg_end);
                    table_w.set_req_end(seg_idx, worker_id, Some(cap_end));
                    cap_end
                } else {
                    seg_end
                };

                let need_overlap = allow_ranges
                    && !is_racer
                    && start_pos > seg_orig_start
                    && strong_etag_w.is_none()
                    && last_mod_w.is_none()
                    && whole_md5_w.is_none();
                let overlap_len = if need_overlap {
                    start_pos.saturating_sub(seg_orig_start).min(OVERLAP_VERIFY_BYTES)
                } else {
                    0
                };
                let fetch_start = start_pos.saturating_sub(overlap_len);

                let mut req_headers = headers_w.clone();
                if !site::cookies_may_go(&orig_url, &target_url) {
                    req_headers.remove(COOKIE);
                    req_headers.remove(reqwest::header::AUTHORIZATION);
                }

                // Prefer strong ETag -> else Last-Modified (mirror prefers Last-Modified).
                if is_mirror {
                    if let Some(lm) = last_mod_w.as_deref() {
                        if let Ok(v) = HeaderValue::from_str(lm) {
                            req_headers.insert(IF_RANGE, v);
                        }
                    }
                } else if let Some(se) = strong_etag_w.as_deref() {
                    if let Ok(v) = HeaderValue::from_str(se) {
                        req_headers.insert(IF_RANGE, v);
                    }
                } else if let Some(lm) = last_mod_w.as_deref() {
                    if let Ok(v) = HeaderValue::from_str(lm) {
                        req_headers.insert(IF_RANGE, v);
                    }
                }

                let response_res = if let Some(resp) = pending_initial.take() {
                    Ok(resp)
                } else {
                    let mut req = client_w.get(&target_url).headers(req_headers);
                    if allow_ranges {
                        req = req.header(RANGE, format!("bytes={fetch_start}-{bounded_end}"));
                    }
                    req.send().await
                };

                let response = match response_res {
                    Ok(r) => r,
                    Err(err) => {
                        table_w.release(seg_idx, worker_id);
                        if control_w.stopped() {
                            break;
                        }
                        match retry_policy.next_delay(false, None) {
                            RetryOutcome::Delay(d) => {
                                tokio::select! {
                                    _ = control_w.notify.notified() => break,
                                    _ = tokio::time::sleep(d) => continue,
                                }
                            }
                            RetryOutcome::Exhausted(_) => {
                                set_first_error(
                                    &first_err_w,
                                    EngineError::Message(format!("Bağlantı hatası: {err}")),
                                );
                                control_w.request_fatal_cancel();
                                break;
                            }
                        }
                    }
                };

                let status = response.status().as_u16();
                if status != 200 && status != 206 {
                    let rh = response.headers().clone();
                    let has_auth = rh.contains_key(reqwest::header::WWW_AUTHENTICATE)
                        || rh.contains_key(reqwest::header::PROXY_AUTHENTICATE);
                    let peers = peers_w.load(Ordering::Relaxed) > 0;
                    let stalled = clock_w.is_stalled();
                    let via_final = via_final_w.load(Ordering::Relaxed);
                    let trouble = classify_http(status, &rh, has_auth, peers, stalled, via_final, false);
                    let retry_after = parse_retry_after(&rh, std::time::SystemTime::now());
                    table_w.release(seg_idx, worker_id);

                    match trouble {
                        Trouble::AuthChallenge => {
                            set_first_error(
                                &first_err_w,
                                EngineError::Message("Kimlik doğrulama gerekli".into()),
                            );
                            control_w.request_fatal_cancel();
                            break;
                        }
                        Trouble::RefreshRedirect => {
                            *active_url_w.lock() = orig_url.clone();
                            via_final_w.store(false, Ordering::Release);
                            continue;
                        }
                        Trouble::RefusedWait => {
                            host_limits_w.lock().record_refused(
                                &target_host,
                                max_workers,
                                retry_after.is_some(),
                            );
                            match retry_policy.next_delay(false, retry_after) {
                                RetryOutcome::Delay(d) => {
                                    tokio::select! {
                                        _ = control_w.notify.notified() => break,
                                        _ = tokio::time::sleep(d.max(Duration::from_millis(500))) => continue,
                                    }
                                }
                                RetryOutcome::Exhausted(_) => {
                                    set_first_error(
                                        &first_err_w,
                                        EngineError::Message(format!("HTTP {status}")),
                                    );
                                    control_w.request_fatal_cancel();
                                    break;
                                }
                            }
                        }
                        Trouble::LinkExpired => {
                            let dl_now = table_w.downloaded_bytes();
                            let can_refresh = refresher_w.lock().can_auto_refresh(dl_now);
                            if can_refresh {
                                let src = refresher_w.lock().source_url.clone();
                                refresher_w.lock().mark_attempt(dl_now);
                                if let Some(src_url) = src {
                                    let sh = refresher_w
                                        .lock()
                                        .source_headers(&src_url, user_agent_w.as_deref());
                                    if let Ok(refreshed) = probe_refreshed_url(
                                        &client_w,
                                        &src_url,
                                        &sh,
                                        Some(total_size),
                                        last_mod_w.as_deref(),
                                        strong_etag_w.as_deref(),
                                    )
                                    .await
                                    {
                                        *active_url_w.lock() = refreshed.final_url;
                                        continue;
                                    }
                                }
                            }
                            set_first_error(
                                &first_err_w,
                                EngineError::Message("Bağlantının süresi dolmuş".into()),
                            );
                            control_w.request_fatal_cancel();
                            break;
                        }
                        Trouble::Wait(wait_d) => {
                            match retry_policy.next_delay(false, Some(wait_d)) {
                                RetryOutcome::Delay(d) => {
                                    tokio::select! {
                                        _ = control_w.notify.notified() => break,
                                        _ = tokio::time::sleep(d) => continue,
                                    }
                                }
                                RetryOutcome::Exhausted(_) => {
                                    set_first_error(
                                        &first_err_w,
                                        EngineError::Message("Sunucu meşgul".into()),
                                    );
                                    control_w.request_fatal_cancel();
                                    break;
                                }
                            }
                        }
                        Trouble::RetryNow | Trouble::NonStandardHostRetry => {
                            req_size = MIN_REQUEST_SIZE;
                            match retry_policy.next_delay(false, retry_after) {
                                RetryOutcome::Delay(d) => {
                                    tokio::select! {
                                        _ = control_w.notify.notified() => break,
                                        _ = tokio::time::sleep(d) => continue,
                                    }
                                }
                                RetryOutcome::Exhausted(_) => {
                                    set_first_error(
                                        &first_err_w,
                                        EngineError::Message(format!("HTTP {status}")),
                                    );
                                    control_w.request_fatal_cancel();
                                    break;
                                }
                            }
                        }
                        Trouble::Fatal(_) => {
                            set_first_error(
                                &first_err_w,
                                EngineError::Message(format!("HTTP {status}")),
                            );
                            control_w.request_fatal_cancel();
                            break;
                        }
                    }
                }

                // Validate 200 vs 206 strictly (including segment 0 resume — C-3!).
                let check = if allow_ranges {
                    probe::validate_partial_response(
                        status,
                        response.headers(),
                        fetch_start,
                        Some(total_size),
                        strong_etag_w.as_deref(),
                        whole_md5_w.as_deref(),
                        is_mirror,
                    )
                } else {
                    Ok(probe::PartialCheck {
                        range: None,
                        is_full_body: status == 200,
                        is_short_continuation: false,
                        etag_mismatch: false,
                    })
                };

                let check = match check {
                    Ok(c) => c,
                    Err(err) => {
                        table_w.release(seg_idx, worker_id);
                        if status == 200 && allow_ranges {
                            let count = ignored_w.fetch_add(1, Ordering::Relaxed) + 1;
                            if count >= IGNORED_RANGES_LIMIT && total_size <= SINGLE_STREAM_FALLBACK_MAX {
                                set_first_error(&first_err_w, err);
                                control_w.request_fatal_cancel();
                                break;
                            }
                        }
                        set_first_error(&first_err_w, err);
                        control_w.request_fatal_cancel();
                        break;
                    }
                };

                let response_max_end = check.range.map(|r| r.end);
                let mut stream = response.bytes_stream();
                let mut cur_pos = start_pos;
                let cur_seg_idx = seg_idx;
                let mut cur_seg_end = seg_end;
                let mut overlap_rem = overlap_len as usize;
                let mut overlap_buf = if overlap_rem > 0 {
                    Vec::with_capacity(overlap_rem)
                } else {
                    Vec::new()
                };
                let mut bytes_this_req = 0u64;
                let req_started = Instant::now();
                let mut progressed = false;

                peers_w.fetch_add(1, Ordering::Relaxed);
                let mut stream_err: Option<EngineError> = None;

                loop {
                    if control_w.stopped() || writer_w.is_poisoned() {
                        break;
                    }
                    let next_item = tokio::select! {
                        _ = control_w.notify.notified() => break,
                        res = tokio::time::timeout(read_timeout, stream.next()) => {
                            match res {
                                Ok(opt) => opt,
                                Err(_) => {
                                    stream_err = Some(EngineError::Message("Bağlantı zaman aşımı".into()));
                                    break;
                                }
                            }
                        }
                    };
                    let Some(chunk_res) = next_item else { break };
                    let chunk = match chunk_res {
                        Ok(c) => c,
                        Err(err) => {
                            stream_err = Some(EngineError::from(err));
                            break;
                        }
                    };

                    let mut slice: Bytes = chunk;
                    if overlap_rem > 0 {
                        let take = slice.len().min(overlap_rem);
                        overlap_buf.extend_from_slice(&slice[..take]);
                        overlap_rem -= take;
                        slice = slice.slice(take..);
                        if overlap_rem == 0 {
                            let dest_chk = dest_w.clone();
                            let chk_data = std::mem::take(&mut overlap_buf);
                            let ok = tokio::task::spawn_blocking(move || {
                                verify_overlap_64k(&dest_chk, fetch_start, &chk_data)
                            })
                            .await
                            .unwrap_or(Ok(false))
                            .unwrap_or(false);
                            if !ok {
                                stream_err = Some(EngineError::Message(
                                    "Uzak dosya değişmiş (overlap doğrulama hatası)".into(),
                                ));
                                control_w.request_fatal_cancel();
                                break;
                            }
                        }
                        if slice.is_empty() {
                            continue;
                        }
                    }

                    let remaining = cur_seg_end.saturating_add(1).saturating_sub(cur_pos);
                    if remaining == 0 {
                        if let Some(absorbed) =
                            table_w.take_over_neighbor(cur_seg_idx, worker_id, response_max_end)
                        {
                            let _ = absorbed;
                            // Refresh current end from snapshot.
                            let snap = table_w.snapshot_records("");
                            if let Some(s) = snap.iter().find(|r| r.idx == cur_seg_idx) {
                                cur_seg_end = s.end_byte;
                            } else {
                                break;
                            }
                        } else {
                            break;
                        }
                    }

                    let remaining = cur_seg_end.saturating_add(1).saturating_sub(cur_pos);
                    if remaining == 0 {
                        break;
                    }
                    let take = (slice.len() as u64).min(remaining) as usize;
                    let write_bytes = if take == slice.len() {
                        slice
                    } else {
                        slice.slice(..take)
                    };

                    if !limiters_w.is_empty() {
                        acquire_chain(&limiters_w, take).await;
                    }
                    let Ok(permit) = budget_w.acquire(take).await else {
                        break;
                    };

                    if control_w.stopped() || writer_w.is_poisoned() {
                        budget_w.release_permit(permit);
                        break;
                    }

                    let pkt = WritePacket {
                        seg_idx: cur_seg_idx,
                        offset: cur_pos,
                        data: write_bytes,
                        permit,
                    };
                    if let Err(err) = writer_w.enqueue(pkt) {
                        stream_err = Some(EngineError::from(err));
                        control_w.request_fatal_cancel();
                        break;
                    }

                    cur_pos = cur_pos.saturating_add(take as u64);
                    bytes_this_req = bytes_this_req.saturating_add(take as u64);
                    progressed = true;
                    clock_w.record_data();
                    speed_w.lock().record(take as u64);

                    let outcome = table_w.advance_pos(cur_seg_idx, worker_id, cur_pos, is_racer);
                    if !is_racer {
                        let _ = table_w.extend_safe_zone(cur_seg_idx, worker_id);
                    }
                    match outcome {
                        segment::AdvanceOutcome::RacerWon => {
                            let _ = cur_seg_idx;
                            break;
                        }
                        segment::AdvanceOutcome::Finished => {
                            if let Some(_absorbed) =
                                table_w.take_over_neighbor(cur_seg_idx, worker_id, response_max_end)
                            {
                                let snap = table_w.snapshot_records("");
                                if let Some(s) = snap.iter().find(|r| r.idx == cur_seg_idx) {
                                    cur_seg_end = s.end_byte;
                                    continue;
                                }
                            }
                            break;
                        }
                        segment::AdvanceOutcome::Ignored => break,
                        segment::AdvanceOutcome::Progressed => {}
                    }
                }

                peers_w.fetch_sub(1, Ordering::Relaxed);

                if progressed {
                    let elapsed = req_started.elapsed().as_secs_f64().max(0.05);
                    let cur_speed = (bytes_this_req as f64) / elapsed;
                    table_w.record_peak_rate(cur_seg_idx, cur_speed);
                    req_size = adaptive_next_request_size(req_size, cur_speed, prev_speed, few_reqs);
                    prev_speed = cur_speed;
                    retry_policy.reset();
                }

                table_w.release(cur_seg_idx, worker_id);

                if let Some(err) = stream_err {
                    if control_w.stopped() {
                        break;
                    }
                    req_size = MIN_REQUEST_SIZE;
                    match retry_policy.next_delay(progressed, None) {
                        RetryOutcome::Delay(d) => {
                            if !d.is_zero() {
                                tokio::select! {
                                    _ = control_w.notify.notified() => break,
                                    _ = tokio::time::sleep(d) => continue,
                                }
                            }
                        }
                        RetryOutcome::Exhausted(_) => {
                            set_first_error(&first_err_w, err);
                            control_w.request_fatal_cancel();
                            break;
                        }
                    }
                }
            }
        }));
    }

    // Periodic progress emitter (4 Hz raw, 1 Hz shown) + 2.5 s dirty-only SQLite checkpoint.
    let reporter_handle = {
        let store_r = store.clone();
        let writer_r = writer.clone();
        let table_r = table.clone();
        let speed_r = speed_meter.clone();
        let shown_r = shown_speed.clone();
        let on_prog_r = on_progress.clone();
        let done_r = done_workers.clone();
        let rec_r = current_record.clone();
        let id_r = id.clone();

        tokio::spawn(async move {
            let mut last_checkpoint = Instant::now();
            let mut last_durable_bytes = table_r.snapshot_records(&id_r).iter().map(|s| s.downloaded).sum::<u64>();
            while !done_r.load(Ordering::Acquire) {
                tokio::time::sleep(PROGRESS_EMIT_INTERVAL).await;
                let now = Instant::now();
                let raw = speed_r.lock().rate(now);
                let shown = shown_r.lock().update(raw, now);
                let dl = table_r.downloaded_bytes().min(total_size);
                let eta = shown_r.lock().eta_secs(Some(total_size.saturating_sub(dl)));
                on_prog_r(DownloadView {
                    id: id_r.clone(),
                    url: rec_r.url.clone(),
                    filename: rec_r.filename.clone(),
                    dest_path: rec_r.dest_path.clone(),
                    total_size: Some(total_size),
                    downloaded: dl,
                    status: "downloading".into(),
                    error: None,
                    connections: rec_r.connections,
                    speed_bps: shown,
                    eta_secs: eta,
                    created_at: rec_r.created_at,
                    queue_id: rec_r.queue_id.clone(),
                    category_id: rec_r.category_id.clone(),
                    expected_checksum: rec_r.expected_checksum.clone(),
                    error_title: None,
                    error_solution: None,
                    error_action: None,
                    priority: rec_r.priority,
                    total_speed_ready: true,
                });

                if last_checkpoint.elapsed() >= CHECKPOINT_INTERVAL && !writer_r.is_poisoned() {
                    last_checkpoint = Instant::now();
                    if let Ok(durable_map) = writer_r.checkpoint(true).await {
                        table_r.mark_durable(&durable_map);
                        let snap = table_r.snapshot_records(&id_r);
                        let durable_sum: u64 = snap.iter().map(|s| s.downloaded).sum();
                        if durable_sum != last_durable_bytes {
                            last_durable_bytes = durable_sum;
                            let store_c = store_r.clone();
                            let id_c = id_r.clone();
                            let _ = tokio::task::spawn_blocking(move || {
                                let _ = store_c
                                    .lock()
                                    .batch_upsert_progress(&[(id_c, durable_sum, snap)]);
                            })
                            .await;
                        }
                    }
                }
            }
        })
    };

    for handle in handles {
        let _ = handle.await;
    }
    done_workers.store(true, Ordering::Release);
    let _ = reporter_handle.await;

    // Cancel path: discard pending writes without fsync, delete only if owned, clear cookies.
    if control.cancel.load(Ordering::SeqCst) {
        let writer_c = writer.clone();
        let _ = tokio::task::spawn_blocking(move || writer_c.discard()).await;
        let _ = parts::remove_if_owned(&dest_path, &id);
        sensitive_headers.remove(&id);
        {
            let store_c = store.clone();
            let id_c = id.clone();
            let _ = tokio::task::spawn_blocking(move || {
                let db = store_c.lock();
                let _ = db.clear_cookies_for_download(&id_c);
                let _ = db.set_status(&id_c, "cancelled", None);
            })
            .await;
        }
        emit_snapshot_async(&store, &id, 0, None, &on_progress).await;
        return Ok(());
    }

    // Pause path: flush durable bytes without clearing NTFS sparse flag (#70).
    if control.pause.load(Ordering::SeqCst) && !control.fatal_cancel.load(Ordering::SeqCst) {
        let writer_c = writer.clone();
        if !writer.is_poisoned() {
            if let Ok(Ok(durable_map)) =
                tokio::task::spawn_blocking(move || writer_c.finish(true)).await
            {
                table.mark_durable(&durable_map);
            }
        } else {
            let _ = tokio::task::spawn_blocking(move || writer_c.discard()).await;
        }
        let snap = table.snapshot_records(&id);
        let durable_sum: u64 = snap.iter().map(|s| s.downloaded).sum();
        {
            let store_c = store.clone();
            let id_c = id.clone();
            let _ = tokio::task::spawn_blocking(move || {
                let db = store_c.lock();
                let _ = db.batch_upsert_progress(&[(id_c.clone(), durable_sum, snap)]);
                let _ = db.set_status(&id_c, "paused", None);
            })
            .await;
        }
        emit_snapshot_async(&store, &id, 0, None, &on_progress).await;
        return Ok(());
    }

    // Error / poisoned path.
    if writer.is_poisoned() {
        let err_msg = writer
            .last_error()
            .unwrap_or_else(|| "Disk yazma hatası".into());
        let writer_c = writer.clone();
        let _ = tokio::task::spawn_blocking(move || writer_c.discard()).await;
        return Err(EngineError::Message(err_msg));
    }

    let first_err = first_error.lock().take();
    if let Some(err) = first_err {
        let writer_c = writer.clone();
        if let Ok(Ok(durable_map)) =
            tokio::task::spawn_blocking(move || writer_c.finish(true)).await
        {
            table.mark_durable(&durable_map);
        }
        let snap = table.snapshot_records(&id);
        let durable_sum: u64 = snap.iter().map(|s| s.downloaded).sum();
        let store_c = store.clone();
        let id_c = id.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let _ = store_c
                .lock()
                .batch_upsert_progress(&[(id_c, durable_sum, snap)]);
        })
        .await;
        return Err(err);
    }

    // Final flush & strict completion verification.
    let writer_c = writer.clone();
    let durable_map = tokio::task::spawn_blocking(move || writer_c.finish(true))
        .await
        .map_err(|e| EngineError::Message(e.to_string()))??;
    table.mark_durable(&durable_map);
    let final_segs = table.snapshot_records(&id);
    if !pieces_make_up_file(total_size, &final_segs) {
        let store_c = store.clone();
        let id_c = id.clone();
        let dl_sum: u64 = final_segs.iter().map(|s| s.downloaded).sum();
        let _ = tokio::task::spawn_blocking(move || {
            let _ = store_c
                .lock()
                .batch_upsert_progress(&[(id_c, dl_sum, final_segs)]);
        })
        .await;
        return Err(EngineError::Message("Eksik veri alındı".into()));
    }

    // Post-completion pipeline: delete-pending rescue, encoding decode, checksum,
    // clear sparse (#70), timestamp, Zone.Identifier, Defender scan, custom command.
    let final_path = dest_path.clone();
    let content_enc = current_record.content_encoding.clone();
    let fname = current_record.filename.clone();
    let expected_cs = current_record.expected_checksum.clone();
    let last_mod = current_record
        .last_modified
        .clone()
        .or_else(|| current_record.server_mtime.clone());
    let apply_ts = settings.apply_server_timestamp;
    let final_url = current_record.final_url.clone();
    let referrer = current_record.referrer.clone();
    let run_defender = settings.defender_scan_on_complete;
    let post_cmd = settings.post_complete_command.clone();
    let cancel_ctrl = control.clone();

    let final_size = tokio::task::spawn_blocking(move || -> Result<u64, EngineError> {
        let target_long = filename::long_path(&final_path);
        if let Ok(f) = OpenOptions::new().read(true).write(true).open(&target_long) {
            if is_delete_pending(&f) {
                let _ = rescue_deleted_file(&f, &final_path)?;
            }
        }

        let mut size_out = total_size;
        if let Ok(DecodeOutcome::Decoded {
            path: decoded_path,
            bytes_written,
        }) = decode_file_if_needed(
            &target_long,
            content_enc.as_deref(),
            &fname,
            &cancel_ctrl.cancel,
        )
        {
            if let Ok(()) = std::fs::remove_file(&target_long) {
                rename_no_replace(&decoded_path, &final_path)?;
                size_out = bytes_written;
            }
        }

        if let Some(spec) = expected_cs.as_deref().filter(|s| !s.trim().is_empty()) {
            let parsed = ExpectedChecksum::parse(spec).ok_or_else(|| {
                EngineError::Message("Geçersiz sağlama toplamı (checksum) biçimi".into())
            })?;
            match verify_file_streaming(
                &filename::long_path(&final_path),
                &parsed,
                &cancel_ctrl.cancel,
                |_, _| {},
            )? {
                ChecksumOutcome::Match { .. } => {}
                ChecksumOutcome::Mismatch { expected, actual } => {
                    return Err(EngineError::Message(format!(
                        "Sağlama toplamı (checksum) uyuşmuyor: beklenen {expected}, bulunan {actual}"
                    )));
                }
                ChecksumOutcome::Cancelled => {
                    return Err(EngineError::Message("İndirme iptal edildi".into()));
                }
            }
        }

        if let Ok(f) = OpenOptions::new()
            .read(true)
            .write(true)
            .open(filename::long_path(&final_path))
        {
            let _ = clear_sparse_and_finish(&f);
        }

        if apply_ts {
            if let Some(lm) = last_mod.as_deref() {
                let _ = apply_server_timestamp(&final_path, lm);
            }
        }

        let _ = write_zone_identifier(&final_path, &final_url, referrer.as_deref());

        if run_defender {
            if let Ok(ScanResult::ThreatDetected) = run_defender_scan(&final_path) {
                return Err(EngineError::Message(
                    "Windows Defender indirilen dosyada tehdit algıladı".into(),
                ));
            }
        }

        if !post_cmd.trim().is_empty() {
            let rule = CommandRule {
                template: post_cmd,
                enabled: true,
            };
            let _ = rule.execute(&final_path);
        }

        Ok(size_out)
    })
    .await
    .map_err(|e| EngineError::Message(e.to_string()))??;

    sensitive_headers.remove(&id);
    {
        let store_c = store.clone();
        let id_c = id.clone();
        tokio::task::spawn_blocking(move || {
            let db = store_c.lock();
            let _ = db.batch_upsert_progress(&[(id_c.clone(), final_size, final_segs)]);
            let _ = db.set_total_and_downloaded(&id_c, Some(final_size), final_size);
            let _ = db.clear_cookies_for_download(&id_c);
            let _ = db.set_status(&id_c, "completed", None);
        })
        .await
        .map_err(|e| EngineError::Message(e.to_string()))?;
    }
    emit_snapshot_async(&store, &id, 0, None, &on_progress).await;
    Ok(())
}

async fn finalize_zero_byte_download(
    store: &Arc<Mutex<Store>>,
    record: &DownloadRecord,
    sensitive_headers: &Arc<SensitiveHeaders>,
    settings: &Settings,
    on_progress: &Arc<dyn Fn(DownloadView) + Send + Sync>,
) -> Result<(), EngineError> {
    let dest = PathBuf::from(&record.dest_path);
    let url = record.final_url.clone();
    let referrer = record.referrer.clone();
    let apply_ts = settings.apply_server_timestamp;
    let last_mod = record.last_modified.clone();
    tokio::task::spawn_blocking(move || -> Result<(), EngineError> {
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(filename::long_path(parent))?;
        }
        let target = filename::long_path(&dest);
        if !target.exists() {
            OpenOptions::new().create_new(true).write(true).open(&target)?;
        }
        if apply_ts {
            if let Some(lm) = last_mod.as_deref() {
                let _ = apply_server_timestamp(&dest, lm);
            }
        }
        let _ = write_zone_identifier(&dest, &url, referrer.as_deref());
        Ok(())
    })
    .await
    .map_err(|e| EngineError::Message(e.to_string()))??;

    sensitive_headers.remove(&record.id);
    {
        let store_c = store.clone();
        let id_c = record.id.clone();
        tokio::task::spawn_blocking(move || {
            let db = store_c.lock();
            let _ = db.set_total_and_downloaded(&id_c, Some(0), 0);
            let _ = db.clear_cookies_for_download(&id_c);
            let _ = db.set_status(&id_c, "completed", None);
        })
        .await
        .map_err(|e| EngineError::Message(e.to_string()))?;
    }
    emit_snapshot_async(store, &record.id, 0, None, on_progress).await;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn run_unknown_size(
    store: Arc<Mutex<Store>>,
    client: Client,
    record: DownloadRecord,
    headers: HeaderMap,
    control: Arc<JobControl>,
    limiters: Vec<Arc<GcraLimiter>>,
    read_timeout: Duration,
    sensitive_headers: Arc<SensitiveHeaders>,
    settings: Settings,
    initial_response: Option<Response>,
    on_progress: Arc<dyn Fn(DownloadView) + Send + Sync>,
) -> Result<(), EngineError> {
    let dest = PathBuf::from(&record.dest_path);
    let mut downloaded = record.downloaded;
    let mut retry_policy = RetryPolicy::new();
    let mut pending_initial = initial_response;
    let mut speed_meter = SpeedMeter::new();
    let mut shown = ShownSpeed::new();
    let mut last_emit = Instant::now();
    let mut last_db_flush = Instant::now();

    let res = loop {
        if control.stopped() {
            break Ok(());
        }
        let resp = if let Some(r) = pending_initial.take() {
            r
        } else {
            let mut builder = client.get(&record.final_url).headers(headers.clone());
            if downloaded > 0 {
                builder = builder.header(RANGE, format!("bytes={downloaded}-"));
            }
            match builder.send().await {
                Ok(r) => r,
                Err(err) => match retry_policy.next_delay(false, None) {
                    RetryOutcome::Delay(d) => {
                        tokio::select! {
                            _ = control.notify.notified() => break Ok(()),
                            _ = tokio::time::sleep(d) => continue,
                        }
                    }
                    RetryOutcome::Exhausted(_) => break Err(EngineError::from(err)),
                },
            }
        };

        let status = resp.status().as_u16();
        if downloaded > 0 && status != 206 {
            break Err(EngineError::Message(
                "Sunucu Range isteğini yok saydı".into(),
            ));
        }
        if status != 200 && status != 206 {
            break Err(EngineError::Message(format!("HTTP {status}")));
        }

        let open_dest = dest.clone();
        let start_at = downloaded;
        let mut file = tokio::task::spawn_blocking(move || -> std::io::Result<std::fs::File> {
            if let Some(parent) = open_dest.parent() {
                std::fs::create_dir_all(filename::long_path(parent))?;
            }
            let f = OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(start_at == 0)
                .open(filename::long_path(&open_dest))?;
            Ok(f)
        })
        .await
        .map_err(|e| EngineError::Message(e.to_string()))??;

        let mut stream = resp.bytes_stream();
        let mut progressed = false;
        let mut stream_err: Option<EngineError> = None;

        loop {
            if control.stopped() {
                break;
            }
            let next_chunk = tokio::select! {
                _ = control.notify.notified() => break,
                item = tokio::time::timeout(read_timeout, stream.next()) => {
                    match item {
                        Ok(opt) => opt,
                        Err(_) => {
                            stream_err = Some(EngineError::Message("Bağlantı zaman aşımı".into()));
                            break;
                        }
                    }
                }
            };
            let Some(chunk_res) = next_chunk else { break };
            let chunk = match chunk_res {
                Ok(c) => c,
                Err(err) => {
                    stream_err = Some(EngineError::from(err));
                    break;
                }
            };
            if !limiters.is_empty() {
                acquire_chain(&limiters, chunk.len()).await;
            }
            let write_off = downloaded;
            let chunk_len = chunk.len() as u64;
            let chunk_c = chunk.clone();
            file = tokio::task::spawn_blocking(move || -> std::io::Result<std::fs::File> {
                use std::io::{Seek, SeekFrom, Write};
                let mut f = file;
                f.seek(SeekFrom::Start(write_off))?;
                f.write_all(&chunk_c)?;
                Ok(f)
            })
            .await
            .map_err(|e| EngineError::Message(e.to_string()))??;

            downloaded = downloaded.saturating_add(chunk_len);
            progressed = true;
            speed_meter.record(chunk_len);

            if last_db_flush.elapsed() >= CHECKPOINT_INTERVAL {
                last_db_flush = Instant::now();
                let store_c = store.clone();
                let id_c = record.id.clone();
                let dl_c = downloaded;
                let _ = tokio::task::spawn_blocking(move || {
                    let _ = store_c.lock().set_downloaded(&id_c, dl_c);
                })
                .await;
            }
            if last_emit.elapsed() >= PROGRESS_EMIT_INTERVAL {
                last_emit = Instant::now();
                let now = Instant::now();
                let raw = speed_meter.rate(now);
                let spd = shown.update(raw, now);
                emit_live(&record, downloaded, None, "downloading", spd, &on_progress);
            }
        }

        let _ = tokio::task::spawn_blocking(move || {
            let _ = file.sync_data();
        })
        .await;

        if let Some(err) = stream_err {
            if control.stopped() {
                break Ok(());
            }
            match retry_policy.next_delay(progressed, None) {
                RetryOutcome::Delay(d) => {
                    if !d.is_zero() {
                        tokio::select! {
                            _ = control.notify.notified() => break Ok(()),
                            _ = tokio::time::sleep(d) => continue,
                        }
                    }
                    continue;
                }
                RetryOutcome::Exhausted(_) => break Err(err),
            }
        }
        break Ok(());
    };

    if control.cancel.load(Ordering::SeqCst) {
        let _ = std::fs::remove_file(filename::long_path(&dest));
        sensitive_headers.remove(&record.id);
        let store_c = store.clone();
        let id_c = record.id.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let db = store_c.lock();
            let _ = db.clear_cookies_for_download(&id_c);
            let _ = db.set_status(&id_c, "cancelled", None);
        })
        .await;
        emit_snapshot_async(&store, &record.id, 0, None, &on_progress).await;
        return Ok(());
    }

    if control.pause.load(Ordering::SeqCst) {
        let store_c = store.clone();
        let id_c = record.id.clone();
        let dl_c = downloaded;
        let _ = tokio::task::spawn_blocking(move || {
            let db = store_c.lock();
            let _ = db.set_downloaded(&id_c, dl_c);
            let _ = db.set_status(&id_c, "paused", None);
        })
        .await;
        emit_snapshot_async(&store, &record.id, 0, None, &on_progress).await;
        return Ok(());
    }

    res?;

    let content_enc = record.content_encoding.clone();
    let fname = record.filename.clone();
    let expected_cs = record.expected_checksum.clone();
    let apply_ts = settings.apply_server_timestamp;
    let last_mod = record
        .last_modified
        .clone()
        .or_else(|| record.server_mtime.clone());
    let url = record.final_url.clone();
    let referrer = record.referrer.clone();
    let run_defender = settings.defender_scan_on_complete;
    let post_cmd = settings.post_complete_command.clone();
    let cancel_ctrl = control.clone();
    let dest_c = dest.clone();
    let final_size = tokio::task::spawn_blocking(move || -> Result<u64, EngineError> {
        let target_long = filename::long_path(&dest_c);
        let mut size_out = downloaded;
        if let Ok(DecodeOutcome::Decoded {
            path: decoded_path,
            bytes_written,
        }) = decode_file_if_needed(
            &target_long,
            content_enc.as_deref(),
            &fname,
            &cancel_ctrl.cancel,
        )
        {
            if let Ok(()) = std::fs::remove_file(&target_long) {
                rename_no_replace(&decoded_path, &dest_c)?;
                size_out = bytes_written;
            }
        }
        if let Some(spec) = expected_cs.as_deref().filter(|s| !s.trim().is_empty()) {
            let parsed = ExpectedChecksum::parse(spec).ok_or_else(|| {
                EngineError::Message("Geçersiz sağlama toplamı (checksum) biçimi".into())
            })?;
            match verify_file_streaming(
                &filename::long_path(&dest_c),
                &parsed,
                &cancel_ctrl.cancel,
                |_, _| {},
            )? {
                ChecksumOutcome::Match { .. } => {}
                ChecksumOutcome::Mismatch { expected, actual } => {
                    return Err(EngineError::Message(format!(
                        "Sağlama toplamı (checksum) uyuşmuyor: beklenen {expected}, bulunan {actual}"
                    )));
                }
                ChecksumOutcome::Cancelled => {
                    return Err(EngineError::Message("İndirme iptal edildi".into()));
                }
            }
        }
        if apply_ts {
            if let Some(lm) = last_mod.as_deref() {
                let _ = apply_server_timestamp(&dest_c, lm);
            }
        }
        let _ = write_zone_identifier(&dest_c, &url, referrer.as_deref());
        if run_defender {
            if let Ok(ScanResult::ThreatDetected) = run_defender_scan(&dest_c) {
                return Err(EngineError::Message(
                    "Windows Defender indirilen dosyada tehdit algıladı".into(),
                ));
            }
        }
        if !post_cmd.trim().is_empty() {
            let rule = CommandRule {
                template: post_cmd,
                enabled: true,
            };
            let _ = rule.execute(&dest_c);
        }
        Ok(size_out)
    })
    .await
    .map_err(|e| EngineError::Message(e.to_string()))??;

    sensitive_headers.remove(&record.id);
    {
        let store_c = store.clone();
        let id_c = record.id.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let db = store_c.lock();
            let _ = db.set_total_and_downloaded(&id_c, Some(final_size), final_size);
            let _ = db.clear_cookies_for_download(&id_c);
            let _ = db.set_status(&id_c, "completed", None);
        })
        .await;
    }
    emit_live(
        &record,
        final_size,
        Some(final_size),
        "completed",
        0,
        &on_progress,
    );
    Ok(())
}

fn host_from_url(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.to_ascii_lowercase()))
        .unwrap_or_default()
}

fn set_first_error(slot: &Mutex<Option<EngineError>>, err: EngineError) {
    let mut guard = slot.lock();
    if guard.is_none() {
        *guard = Some(err);
    }
}

async fn emit_snapshot_async(
    store: &Arc<Mutex<Store>>,
    id: &str,
    speed: u64,
    eta: Option<u64>,
    on_progress: &Arc<dyn Fn(DownloadView) + Send + Sync>,
) {
    let store_c = store.clone();
    let id_c = id.to_string();
    let view = tokio::task::spawn_blocking(move || {
        store_c
            .lock()
            .get_download(&id_c)
            .ok()
            .flatten()
            .map(|record| record.to_view(speed, eta))
    })
    .await
    .ok()
    .flatten();
    if let Some(view) = view {
        on_progress(view);
    }
}

fn emit_live(
    record: &DownloadRecord,
    downloaded: u64,
    total: Option<u64>,
    status: &str,
    speed: u64,
    on_progress: &Arc<dyn Fn(DownloadView) + Send + Sync>,
) {
    let eff_total = total.or(record.total_size);
    let eta = match (eff_total, speed) {
        (Some(total), speed) if speed > 0 && total > downloaded => Some((total - downloaded) / speed),
        _ => None,
    };
    let guidance = record.error.as_deref().map(describe_error_text);
    on_progress(DownloadView {
        id: record.id.clone(),
        url: record.url.clone(),
        filename: record.filename.clone(),
        dest_path: record.dest_path.clone(),
        total_size: eff_total,
        downloaded,
        status: status.into(),
        error: record.error.clone(),
        connections: record.connections,
        speed_bps: speed,
        eta_secs: eta,
        created_at: record.created_at,
        queue_id: record.queue_id.clone(),
        category_id: record.category_id.clone(),
        expected_checksum: record.expected_checksum.clone(),
        error_title: guidance.as_ref().map(|g| g.title.clone()),
        error_solution: guidance.as_ref().map(|g| g.solution.clone()),
        error_action: guidance
            .as_ref()
            .map(|g| error_action_label(g.action).to_string()),
        priority: record.priority,
        total_speed_ready: speed > 0,
    });
}

pub fn views_from_store(store: &Store) -> Result<Vec<DownloadView>, EngineError> {
    Ok(store
        .list_downloads()?
        .into_iter()
        .map(|record| record.to_view(0, None))
        .collect())
}

// =========================================================================
// Live Runtime HLS / DASH / yt-dlp / FFmpeg Media Pipeline
// =========================================================================

#[cfg(windows)]
const MEDIA_CREATE_NO_WINDOW: u32 = 0x0800_0000;

struct ResolvedYtDlp {
    url: String,
    filename: Option<String>,
    media_kind: Option<String>,
}

fn managed_tools_dir() -> Option<PathBuf> {
    dirs::data_local_dir().map(|d| d.join("MyDownloadManager").join("tools"))
}

fn non_empty_path(s: &str) -> Option<&Path> {
    let t = s.trim();
    if t.is_empty() {
        None
    } else {
        Some(Path::new(t))
    }
}

async fn resolve_ytdlp_media(
    record: &DownloadRecord,
    settings: &Settings,
) -> Result<ResolvedYtDlp, EngineError> {
    let custom_ytdlp = non_empty_path(&settings.custom_ytdlp_path).map(Path::to_path_buf);
    let managed = managed_tools_dir();
    let url = record.final_url.clone();
    let cookies = record.cookies.clone();
    let ua = record.user_agent.clone();

    tokio::task::spawn_blocking(move || -> Result<ResolvedYtDlp, EngineError> {
        let Some(ytdlp) = find_tool(
            ToolKind::YtDlp,
            custom_ytdlp.as_deref(),
            managed.as_deref(),
            &[],
        ) else {
            return Err(EngineError::Message(
                "yt-dlp bulunamadı; ayarlardan özel yt-dlp yolunu belirtin".into(),
            ));
        };
        let deno = find_tool(ToolKind::Deno, None, managed.as_deref(), &[]);
        let args = build_ytdlp_resolve_args(
            &url,
            deno.as_ref().map(|t| t.path.as_path()),
            cookies.as_deref(),
            ua.as_deref(),
        );
        let mut cmd = std::process::Command::new(&ytdlp.path);
        cmd.args(&args);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(MEDIA_CREATE_NO_WINDOW);
        }
        let output = cmd
            .output()
            .map_err(|e| EngineError::Message(format!("yt-dlp çalıştırılamadı: {e}")))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let msg = stderr.trim();
            return Err(EngineError::Message(if msg.is_empty() {
                format!("yt-dlp çözücü başarısız oldu (kod: {:?})", output.status.code())
            } else {
                format!("yt-dlp hatası: {msg}")
            }));
        }
        let json: serde_json::Value = serde_json::from_slice(&output.stdout)
            .map_err(|e| EngineError::Message(format!("yt-dlp JSON ayrıştırılamadı: {e}")))?;

        let selected_fmt = if json
            .get("url")
            .and_then(|v| v.as_str())
            .is_some_and(|s| !s.is_empty())
        {
            None
        } else {
            json.get("requested_formats")
                .and_then(|f| f.as_array())
                .and_then(|arr| arr.first())
                .filter(|fmt| {
                    fmt.get("url")
                        .and_then(|v| v.as_str())
                        .is_some_and(|s| !s.is_empty())
                })
                .or_else(|| {
                    json.get("formats")
                        .and_then(|f| f.as_array())
                        .and_then(|arr| arr.last())
                })
        };

        let resolved_url = json
            .get("url")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .or_else(|| {
                selected_fmt
                    .and_then(|fmt| fmt.get("url"))
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
            })
            .ok_or_else(|| EngineError::Message("yt-dlp geçerli medya bağlantısı döndürmedi".into()))?
            .to_string();

        let protocol = selected_fmt
            .and_then(|fmt| fmt.get("protocol"))
            .and_then(|v| v.as_str())
            .or_else(|| json.get("protocol").and_then(|v| v.as_str()))
            .unwrap_or("")
            .to_ascii_lowercase();
        let media_kind = if protocol.contains("m3u8") {
            Some("hls".to_string())
        } else if protocol.contains("dash") {
            Some("dash".to_string())
        } else {
            None
        };

        let title = json.get("title").and_then(|v| v.as_str());
        let ext = selected_fmt
            .and_then(|fmt| fmt.get("ext"))
            .and_then(|v| v.as_str())
            .or_else(|| json.get("ext").and_then(|v| v.as_str()))
            .unwrap_or("mp4");
        let filename = title.map(|t| sanitize_filename(&format!("{t}.{ext}")));

        Ok(ResolvedYtDlp {
            url: resolved_url,
            filename,
            media_kind,
        })
    })
    .await
    .map_err(|e| EngineError::Message(e.to_string()))?
}

async fn fetch_manifest_text(
    client: &Client,
    origin_url: &str,
    url: &str,
    base_headers: &HeaderMap,
    control: &Arc<JobControl>,
    read_timeout: Duration,
) -> Result<String, EngineError> {
    if control.stopped() {
        return Ok(String::new());
    }
    let mut headers = base_headers.clone();
    if !site::cookies_may_go(origin_url, url) {
        headers.remove(COOKIE);
        headers.remove(reqwest::header::AUTHORIZATION);
    }
    let resp = tokio::select! {
        _ = control.notify.notified() => return Ok(String::new()),
        r = tokio::time::timeout(read_timeout, client.get(url).headers(headers).send()) => {
            r.map_err(|_| EngineError::Message("Medya bildirimi zaman aşımına uğradı".into()))??
        }
    };
    if !resp.status().is_success() {
        return Err(EngineError::Message(format!(
            "Medya bildirimi HTTP {}",
            resp.status().as_u16()
        )));
    }
    let mut bytes = Vec::new();
    let mut stream = resp.bytes_stream();
    loop {
        if control.stopped() {
            return Ok(String::new());
        }
        let next = tokio::select! {
            _ = control.notify.notified() => return Ok(String::new()),
            item = tokio::time::timeout(read_timeout, stream.next()) => {
                item.map_err(|_| EngineError::Message("Medya bildirimi okuma zaman aşımı".into()))?
            }
        };
        let Some(chunk_res) = next else { break };
        let chunk = chunk_res?;
        if bytes.len().saturating_add(chunk.len()) > media::MAX_MANIFEST_BYTES {
            return Err(EngineError::Message(
                media::MediaError::TooLarge("Medya bildirimi > 32 MiB").to_string(),
            ));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

struct MediaSegmentTask {
    url: String,
    byte_range: Option<media::ByteRange>,
}

#[allow(clippy::too_many_arguments)]
async fn download_media_segments(
    client: &Client,
    origin_url: &str,
    tasks: &[MediaSegmentTask],
    dest_dir: &Path,
    prefix: &str,
    base_headers: &HeaderMap,
    control: &Arc<JobControl>,
    limiters: &[Arc<GcraLimiter>],
    read_timeout: Duration,
    record: &DownloadRecord,
    total_downloaded: &mut u64,
    store: &Arc<Mutex<Store>>,
    on_progress: &Arc<dyn Fn(DownloadView) + Send + Sync>,
) -> Result<Vec<PathBuf>, EngineError> {
    let dir_c = dest_dir.to_path_buf();
    tokio::task::spawn_blocking(move || std::fs::create_dir_all(filename::long_path(&dir_c)))
        .await
        .map_err(|e| EngineError::Message(e.to_string()))??;

    let mut out_paths = Vec::with_capacity(tasks.len());
    let mut speed_meter = SpeedMeter::new();
    let mut shown = ShownSpeed::new();
    let mut last_emit = Instant::now();
    let mut last_db = Instant::now();

    for (idx, seg) in tasks.iter().enumerate() {
        if control.stopped() {
            return Ok(out_paths);
        }
        let seg_ext = url::Url::parse(&seg.url)
            .ok()
            .and_then(|u| {
                Path::new(u.path())
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|s| s.to_ascii_lowercase())
            })
            .filter(|e| matches!(e.as_str(), "ts" | "m4s" | "mp4" | "aac" | "m4a" | "webm"))
            .unwrap_or_else(|| "ts".to_string());
        let seg_path = dest_dir.join(format!("{prefix}_{idx:06}.{seg_ext}"));

        // Resume support: reuse already-completed segment files on disk without re-fetching.
        let check_p = seg_path.clone();
        let existing_len = tokio::task::spawn_blocking(move || {
            std::fs::metadata(filename::long_path(&check_p))
                .ok()
                .filter(|m| m.is_file() && m.len() > 0)
                .map(|m| m.len())
        })
        .await
        .ok()
        .flatten();
        if let Some(len) = existing_len {
            *total_downloaded = total_downloaded.saturating_add(len);
            out_paths.push(seg_path);
            continue;
        }

        let mut req_headers = base_headers.clone();
        if !site::cookies_may_go(origin_url, &seg.url) {
            req_headers.remove(COOKIE);
            req_headers.remove(reqwest::header::AUTHORIZATION);
        }
        if let Some(ref br) = seg.byte_range {
            let val = format!("bytes={}-{}", br.offset, br.end_inclusive());
            if let Ok(hv) = HeaderValue::from_str(&val) {
                req_headers.insert(RANGE, hv);
            }
        }

        let resp = tokio::select! {
            _ = control.notify.notified() => return Ok(out_paths),
            r = tokio::time::timeout(read_timeout, client.get(&seg.url).headers(req_headers).send()) => {
                r.map_err(|_| EngineError::Message("Medya segmenti zaman aşımına uğradı".into()))??
            }
        };
        let status = resp.status().as_u16();
        if status != 200 && status != 206 {
            return Err(EngineError::Message(format!(
                "Medya segmenti HTTP {status}"
            )));
        }

        let mut buf = Vec::new();
        let mut stream = resp.bytes_stream();
        loop {
            if control.stopped() {
                return Ok(out_paths);
            }
            let next = tokio::select! {
                _ = control.notify.notified() => return Ok(out_paths),
                item = tokio::time::timeout(read_timeout, stream.next()) => {
                    item.map_err(|_| EngineError::Message("Medya segmenti okuma zaman aşımı".into()))?
                }
            };
            let Some(chunk_res) = next else { break };
            let chunk = chunk_res?;
            if !limiters.is_empty() {
                acquire_chain(limiters, chunk.len()).await;
            }
            let len = chunk.len() as u64;
            buf.extend_from_slice(&chunk);
            *total_downloaded = total_downloaded.saturating_add(len);
            speed_meter.record(len);

            if last_emit.elapsed() >= PROGRESS_EMIT_INTERVAL {
                last_emit = Instant::now();
                let now = Instant::now();
                let spd = shown.update(speed_meter.rate(now), now);
                emit_live(record, *total_downloaded, None, "downloading", spd, on_progress);
            }
            if last_db.elapsed() >= CHECKPOINT_INTERVAL {
                last_db = Instant::now();
                let store_c = store.clone();
                let id_c = record.id.clone();
                let dl = *total_downloaded;
                let _ = tokio::task::spawn_blocking(move || {
                    let _ = store_c.lock().set_downloaded(&id_c, dl);
                })
                .await;
            }
        }

        // Write via temp file + rename so an interrupted write is never treated as complete on resume.
        let p_c = seg_path.clone();
        tokio::task::spawn_blocking(move || -> std::io::Result<()> {
            let tmp = PathBuf::from(format!("{}.part", p_c.to_string_lossy()));
            std::fs::write(filename::long_path(&tmp), &buf)?;
            std::fs::rename(filename::long_path(&tmp), filename::long_path(&p_c))?;
            Ok(())
        })
        .await
        .map_err(|e| EngineError::Message(e.to_string()))??;
        out_paths.push(seg_path);
    }

    Ok(out_paths)
}

fn ensure_media_output_path(original_dest: &Path, desired_ext: &str) -> PathBuf {
    let ext = original_dest
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if matches!(ext.as_str(), "m3u8" | "mpd" | "") {
        let mut p = original_dest.to_path_buf();
        p.set_extension(desired_ext);
        if filename::long_path(&p).exists() {
            if let (Some(parent), Some(fname)) = (p.parent(), p.file_name().and_then(|s| s.to_str())) {
                return unique_path(parent, fname);
            }
        }
        p
    } else {
        original_dest.to_path_buf()
    }
}

fn try_run_ffmpeg_concat(
    ffmpeg_path: &Path,
    video_segs: &[PathBuf],
    audio_segs: Option<&[PathBuf]>,
    work_dir: &Path,
    output_path: &Path,
) -> Result<bool, EngineError> {
    let v_list = work_dir.join("video_concat.txt");
    let v_body: String = video_segs
        .iter()
        .map(|p| ffmpeg_concat_escape_line(p))
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(filename::long_path(&v_list), v_body)?;

    let a_list = if let Some(a_segs) = audio_segs {
        let path = work_dir.join("audio_concat.txt");
        let body: String = a_segs
            .iter()
            .map(|p| ffmpeg_concat_escape_line(p))
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(filename::long_path(&path), body)?;
        Some(path)
    } else {
        None
    };

    let is_mp4 = output_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.eq_ignore_ascii_case("mp4"))
        .unwrap_or(true);
    let args = build_ffmpeg_remux_args(&v_list, a_list.as_deref(), output_path, is_mp4);
    let mut cmd = std::process::Command::new(ffmpeg_path);
    cmd.args(&args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(MEDIA_CREATE_NO_WINDOW);
    }
    let status = cmd.status()?;
    Ok(status.success() && filename::long_path(output_path).is_file())
}

#[allow(clippy::too_many_arguments)]
async fn finalize_media_completion(
    store: &Arc<Mutex<Store>>,
    record: &mut DownloadRecord,
    final_path: &Path,
    final_size: u64,
    settings: &Settings,
    sensitive_headers: &Arc<SensitiveHeaders>,
    on_progress: &Arc<dyn Fn(DownloadView) + Send + Sync>,
) -> Result<(), EngineError> {
    let final_name = final_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(&record.filename)
        .to_string();
    let final_dest_str = final_path.to_string_lossy().into_owned();
    record.filename = final_name.clone();
    record.dest_path = final_dest_str.clone();

    let url = record.final_url.clone();
    let referrer = record.referrer.clone();
    let run_defender = settings.defender_scan_on_complete;
    let post_cmd = settings.post_complete_command.clone();
    let fp_c = final_path.to_path_buf();
    tokio::task::spawn_blocking(move || -> Result<(), EngineError> {
        let _ = write_zone_identifier(&fp_c, &url, referrer.as_deref());
        if run_defender {
            if let Ok(ScanResult::ThreatDetected) = run_defender_scan(&fp_c) {
                return Err(EngineError::Message(
                    "Windows Defender indirilen dosyada tehdit algıladı".into(),
                ));
            }
        }
        if !post_cmd.trim().is_empty() {
            let rule = CommandRule {
                template: post_cmd,
                enabled: true,
            };
            let _ = rule.execute(&fp_c);
        }
        Ok(())
    })
    .await
    .map_err(|e| EngineError::Message(e.to_string()))??;

    sensitive_headers.remove(&record.id);
    let store_c = store.clone();
    let id_c = record.id.clone();
    let _ = tokio::task::spawn_blocking(move || {
        let db = store_c.lock();
        let _ = db.update_filename_and_dest(&id_c, &final_name, &final_dest_str);
        let _ = db.set_total_and_downloaded(&id_c, Some(final_size), final_size);
        let _ = db.clear_cookies_for_download(&id_c);
        let _ = db.set_status(&id_c, "completed", None);
    })
    .await;

    emit_live(
        record,
        final_size,
        Some(final_size),
        "completed",
        0,
        on_progress,
    );
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn handle_media_stop(
    store: &Arc<Mutex<Store>>,
    record: &DownloadRecord,
    control: &Arc<JobControl>,
    sensitive_headers: &Arc<SensitiveHeaders>,
    total_downloaded: u64,
    work_dir: Option<&Path>,
    on_progress: &Arc<dyn Fn(DownloadView) + Send + Sync>,
) -> Result<(), EngineError> {
    if control.cancel.load(Ordering::SeqCst) {
        if let Some(dir) = work_dir {
            let _ = std::fs::remove_dir_all(filename::long_path(dir));
        }
        sensitive_headers.remove(&record.id);
        let store_c = store.clone();
        let id_c = record.id.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let db = store_c.lock();
            let _ = db.clear_cookies_for_download(&id_c);
            let _ = db.set_status(&id_c, "cancelled", None);
        })
        .await;
        emit_snapshot_async(store, &record.id, 0, None, on_progress).await;
        return Ok(());
    }
    if control.pause.load(Ordering::SeqCst) {
        let store_c = store.clone();
        let id_c = record.id.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let db = store_c.lock();
            let _ = db.set_downloaded(&id_c, total_downloaded);
            let _ = db.set_status(&id_c, "paused", None);
        })
        .await;
        emit_snapshot_async(store, &record.id, 0, None, on_progress).await;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn run_hls_download(
    store: Arc<Mutex<Store>>,
    client: Client,
    mut record: DownloadRecord,
    headers: HeaderMap,
    control: Arc<JobControl>,
    settings: Settings,
    limiters: Vec<Arc<GcraLimiter>>,
    sensitive_headers: Arc<SensitiveHeaders>,
    read_timeout: Duration,
    manifest_body: Option<String>,
    on_progress: Arc<dyn Fn(DownloadView) + Send + Sync>,
) -> Result<(), EngineError> {
    let manifest_url = record.final_url.clone();
    let raw_manifest = match manifest_body {
        Some(body) if !body.trim().is_empty() => body,
        _ => {
            fetch_manifest_text(
                &client,
                &record.url,
                &manifest_url,
                &headers,
                &control,
                read_timeout,
            )
            .await?
        }
    };
    if control.stopped() {
        return handle_media_stop(&store, &record, &control, &sensitive_headers, 0, None, &on_progress).await;
    }
    let parsed = media::parse_hls(&raw_manifest, &manifest_url)
        .map_err(|e| EngineError::Message(e.to_string()))?;

    let (video_segments, audio_segments) = match parsed {
        media::HlsPlaylist::Media { segments, .. } => (segments, None),
        media::HlsPlaylist::Master { variants, tracks } => {
            let best = variants
                .into_iter()
                .max_by_key(|v| (v.bandwidth.unwrap_or(0), v.height.unwrap_or(0)))
                .ok_or_else(|| EngineError::Message("HLS ana bildiriminde akış bulunamadı".into()))?;
            let variant_text = fetch_manifest_text(
                &client,
                &manifest_url,
                &best.url,
                &headers,
                &control,
                read_timeout,
            )
            .await?;
            if control.stopped() {
                return handle_media_stop(&store, &record, &control, &sensitive_headers, 0, None, &on_progress).await;
            }
            let variant_pl = media::parse_hls(&variant_text, &best.url)
                .map_err(|e| EngineError::Message(e.to_string()))?;
            let v_segs = match variant_pl {
                media::HlsPlaylist::Media { segments, .. } => segments,
                _ => {
                    return Err(EngineError::Message(
                        "HLS alt bildirimi medya akışı değil".into(),
                    ))
                }
            };
            let audio_segs = if let Some(group) = best.audio_group.as_deref() {
                if let Some(audio_url) = tracks
                    .iter()
                    .find(|t| {
                        t.media_type.eq_ignore_ascii_case("AUDIO")
                            && t.group_id.as_deref() == Some(group)
                            && t.url.is_some()
                    })
                    .and_then(|t| t.url.as_deref())
                {
                    let a_text = fetch_manifest_text(
                        &client,
                        &manifest_url,
                        audio_url,
                        &headers,
                        &control,
                        read_timeout,
                    )
                    .await?;
                    if control.stopped() {
                        return handle_media_stop(&store, &record, &control, &sensitive_headers, 0, None, &on_progress).await;
                    }
                    match media::parse_hls(&a_text, audio_url) {
                        Ok(media::HlsPlaylist::Media { segments, .. }) if !segments.is_empty() => {
                            Some(segments)
                        }
                        _ => None,
                    }
                } else {
                    None
                }
            } else {
                None
            };
            (v_segs, audio_segs)
        }
    };

    if video_segments.is_empty() {
        return Err(EngineError::Message("HLS bildiriminde segment yok".into()));
    }

    let mut video_tasks = Vec::with_capacity(video_segments.len() + 1);
    if let Some(ref map) = video_segments[0].init_map {
        video_tasks.push(MediaSegmentTask {
            url: map.url.clone(),
            byte_range: map.byte_range.clone(),
        });
    }
    for s in &video_segments {
        video_tasks.push(MediaSegmentTask {
            url: s.url.clone(),
            byte_range: s.byte_range.clone(),
        });
    }

    let audio_tasks: Option<Vec<MediaSegmentTask>> = audio_segments.map(|segs| {
        let mut tasks = Vec::with_capacity(segs.len() + 1);
        if let Some(first) = segs.first() {
            if let Some(ref map) = first.init_map {
                tasks.push(MediaSegmentTask {
                    url: map.url.clone(),
                    byte_range: map.byte_range.clone(),
                });
            }
        }
        for s in segs {
            tasks.push(MediaSegmentTask {
                url: s.url,
                byte_range: s.byte_range,
            });
        }
        tasks
    });

    let orig_dest = PathBuf::from(&record.dest_path);
    let output_path = ensure_media_output_path(&orig_dest, "mp4");
    let work_dir = PathBuf::from(format!("{}.mdm-hls", output_path.to_string_lossy()));
    let mut total_downloaded = 0u64;

    let video_files = download_media_segments(
        &client,
        &manifest_url,
        &video_tasks,
        &work_dir,
        "v",
        &headers,
        &control,
        &limiters,
        read_timeout,
        &record,
        &mut total_downloaded,
        &store,
        &on_progress,
    )
    .await?;

    let audio_files = if !control.stopped() {
        if let Some(ref a_tasks) = audio_tasks {
            Some(
                download_media_segments(
                    &client,
                    &manifest_url,
                    a_tasks,
                    &work_dir,
                    "a",
                    &headers,
                    &control,
                    &limiters,
                    read_timeout,
                    &record,
                    &mut total_downloaded,
                    &store,
                    &on_progress,
                )
                .await?,
            )
        } else {
            None
        }
    } else {
        None
    };

    if control.cancel.load(Ordering::SeqCst) {
        let _ = std::fs::remove_dir_all(filename::long_path(&work_dir));
        sensitive_headers.remove(&record.id);
        let store_c = store.clone();
        let id_c = record.id.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let db = store_c.lock();
            let _ = db.clear_cookies_for_download(&id_c);
            let _ = db.set_status(&id_c, "cancelled", None);
        })
        .await;
        emit_snapshot_async(&store, &record.id, 0, None, &on_progress).await;
        return Ok(());
    }
    if control.pause.load(Ordering::SeqCst) {
        let store_c = store.clone();
        let id_c = record.id.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let db = store_c.lock();
            let _ = db.set_downloaded(&id_c, total_downloaded);
            let _ = db.set_status(&id_c, "paused", None);
        })
        .await;
        emit_snapshot_async(&store, &record.id, 0, None, &on_progress).await;
        return Ok(());
    }

    let custom_ffmpeg = non_empty_path(&settings.custom_ffmpeg_path).map(Path::to_path_buf);
    let managed = managed_tools_dir();
    let work_c = work_dir.clone();
    let out_c = output_path.clone();
    let v_c = video_files.clone();
    let a_c = audio_files.clone();

    let (final_path, final_size) = tokio::task::spawn_blocking(move || -> Result<(PathBuf, u64), EngineError> {
        let remuxed = if let Some(ff) = find_tool(
            ToolKind::Ffmpeg,
            custom_ffmpeg.as_deref(),
            managed.as_deref(),
            &[],
        ) {
            try_run_ffmpeg_concat(&ff.path, &v_c, a_c.as_deref(), &work_c, &out_c).unwrap_or(false)
        } else {
            false
        };

        if remuxed {
            let size = std::fs::metadata(filename::long_path(&out_c))
                .map(|m| m.len())
                .unwrap_or(total_downloaded);
            let _ = std::fs::remove_dir_all(filename::long_path(&work_c));
            Ok((out_c, size))
        } else {
            // Non-destructive PlaylistFolder fallback when FFmpeg is absent or remux fails.
            let playlist_path = media::write_local_playlist_folder(&work_c, &v_c)?;
            Ok((playlist_path, total_downloaded))
        }
    })
    .await
    .map_err(|e| EngineError::Message(e.to_string()))??;

    finalize_media_completion(
        &store,
        &mut record,
        &final_path,
        final_size,
        &settings,
        &sensitive_headers,
        &on_progress,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn run_dash_download(
    store: Arc<Mutex<Store>>,
    client: Client,
    mut record: DownloadRecord,
    headers: HeaderMap,
    control: Arc<JobControl>,
    settings: Settings,
    limiters: Vec<Arc<GcraLimiter>>,
    sensitive_headers: Arc<SensitiveHeaders>,
    read_timeout: Duration,
    manifest_body: Option<String>,
    on_progress: Arc<dyn Fn(DownloadView) + Send + Sync>,
) -> Result<(), EngineError> {
    let manifest_url = record.final_url.clone();
    let raw_xml = match manifest_body {
        Some(body) if !body.trim().is_empty() => body,
        _ => {
            fetch_manifest_text(
                &client,
                &record.url,
                &manifest_url,
                &headers,
                &control,
                read_timeout,
            )
            .await?
        }
    };
    if control.stopped() {
        return handle_media_stop(&store, &record, &control, &sensitive_headers, 0, None, &on_progress).await;
    }
    let parsed = media::parse_dash(&raw_xml, &manifest_url)
        .map_err(|e| EngineError::Message(e.to_string()))?;

    let video_rep = parsed
        .representations
        .iter()
        .filter(|r| {
            r.mime_type
                .as_deref()
                .map(|m| m.starts_with("video/"))
                .unwrap_or(true)
        })
        .max_by_key(|r| (r.bandwidth.unwrap_or(0), r.height.unwrap_or(0)))
        .or_else(|| parsed.representations.first())
        .cloned()
        .ok_or_else(|| EngineError::Message("DASH bildiriminde temsil bulunamadı".into()))?;

    let audio_rep = parsed
        .representations
        .iter()
        .filter(|r| {
            r.mime_type
                .as_deref()
                .map(|m| m.starts_with("audio/"))
                .unwrap_or(false)
                && r.id != video_rep.id
        })
        .max_by_key(|r| r.bandwidth.unwrap_or(0))
        .cloned();

    let build_tasks = |rep: &media::DashRepresentation| -> Vec<MediaSegmentTask> {
        let mut tasks = Vec::with_capacity(rep.segments.len() + 1);
        if let Some(ref init) = rep.init_url {
            tasks.push(MediaSegmentTask {
                url: init.clone(),
                byte_range: None,
            });
        }
        for s in &rep.segments {
            tasks.push(MediaSegmentTask {
                url: s.url.clone(),
                byte_range: s.byte_range.clone(),
            });
        }
        tasks
    };

    let video_tasks = build_tasks(&video_rep);
    if video_tasks.is_empty() {
        return Err(EngineError::Message("DASH bildiriminde segment yok".into()));
    }
    let audio_tasks = audio_rep.as_ref().map(build_tasks);

    let orig_dest = PathBuf::from(&record.dest_path);
    let output_path = ensure_media_output_path(&orig_dest, "mp4");
    let work_dir = PathBuf::from(format!("{}.mdm-dash", output_path.to_string_lossy()));
    let mut total_downloaded = 0u64;

    let video_files = download_media_segments(
        &client,
        &manifest_url,
        &video_tasks,
        &work_dir,
        "dv",
        &headers,
        &control,
        &limiters,
        read_timeout,
        &record,
        &mut total_downloaded,
        &store,
        &on_progress,
    )
    .await?;

    let audio_files = if !control.stopped() {
        if let Some(ref a_tasks) = audio_tasks {
            Some(
                download_media_segments(
                    &client,
                    &manifest_url,
                    a_tasks,
                    &work_dir,
                    "da",
                    &headers,
                    &control,
                    &limiters,
                    read_timeout,
                    &record,
                    &mut total_downloaded,
                    &store,
                    &on_progress,
                )
                .await?,
            )
        } else {
            None
        }
    } else {
        None
    };

    if control.cancel.load(Ordering::SeqCst) {
        let _ = std::fs::remove_dir_all(filename::long_path(&work_dir));
        sensitive_headers.remove(&record.id);
        let store_c = store.clone();
        let id_c = record.id.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let db = store_c.lock();
            let _ = db.clear_cookies_for_download(&id_c);
            let _ = db.set_status(&id_c, "cancelled", None);
        })
        .await;
        emit_snapshot_async(&store, &record.id, 0, None, &on_progress).await;
        return Ok(());
    }
    if control.pause.load(Ordering::SeqCst) {
        let store_c = store.clone();
        let id_c = record.id.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let db = store_c.lock();
            let _ = db.set_downloaded(&id_c, total_downloaded);
            let _ = db.set_status(&id_c, "paused", None);
        })
        .await;
        emit_snapshot_async(&store, &record.id, 0, None, &on_progress).await;
        return Ok(());
    }

    let custom_ffmpeg = non_empty_path(&settings.custom_ffmpeg_path).map(Path::to_path_buf);
    let managed = managed_tools_dir();
    let work_c = work_dir.clone();
    let out_c = output_path.clone();

    let (final_path, final_size) = tokio::task::spawn_blocking(move || -> Result<(PathBuf, u64), EngineError> {
        let concat_to_file = |parts: &[PathBuf], dst: &Path| -> std::io::Result<u64> {
            use std::io::Write;
            let mut f = std::fs::File::create(filename::long_path(dst))?;
            let mut written = 0u64;
            for p in parts {
                let data = std::fs::read(filename::long_path(p))?;
                f.write_all(&data)?;
                written = written.saturating_add(data.len() as u64);
            }
            f.flush()?;
            Ok(written)
        };

        let video_joined = work_c.join("video_track.mp4");
        let v_bytes = concat_to_file(&video_files, &video_joined)?;
        let audio_joined = if let Some(ref a_files) = audio_files {
            if !a_files.is_empty() {
                let ap = work_c.join("audio_track.m4a");
                let _ = concat_to_file(a_files, &ap)?;
                Some(ap)
            } else {
                None
            }
        } else {
            None
        };

        if let Some(ff) = find_tool(
            ToolKind::Ffmpeg,
            custom_ffmpeg.as_deref(),
            managed.as_deref(),
            &[],
        ) {
            let mut cmd = std::process::Command::new(&ff.path);
            cmd.args(["-y", "-nostdin", "-i"])
                .arg(&video_joined);
            if let Some(ref ap) = audio_joined {
                cmd.arg("-i").arg(ap);
            }
            cmd.args(["-c", "copy", "-movflags", "+faststart"])
                .arg(&out_c);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(MEDIA_CREATE_NO_WINDOW);
            }
            if let Ok(st) = cmd.status() {
                if st.success() && filename::long_path(&out_c).is_file() {
                    let size = std::fs::metadata(filename::long_path(&out_c))
                        .map(|m| m.len())
                        .unwrap_or(total_downloaded);
                    let _ = std::fs::remove_dir_all(filename::long_path(&work_c));
                    return Ok((out_c, size));
                }
            }
        }

        if audio_joined.is_none() {
            // Single-track DASH fMP4 is directly playable once init + segments are joined.
            std::fs::copy(filename::long_path(&video_joined), filename::long_path(&out_c))?;
            let _ = std::fs::remove_dir_all(filename::long_path(&work_c));
            Ok((out_c, v_bytes))
        } else {
            let playlist_path = media::write_local_playlist_folder(&work_c, &video_files)?;
            Ok((playlist_path, total_downloaded))
        }
    })
    .await
    .map_err(|e| EngineError::Message(e.to_string()))??;

    finalize_media_completion(
        &store,
        &mut record,
        &final_path,
        final_size,
        &settings,
        &sensitive_headers,
        &on_progress,
    )
    .await
}
