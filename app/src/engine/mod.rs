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
pub mod ytdlp_stream;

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
    build_ffmpeg_remux_args, ffmpeg_concat_escape_line, find_tool,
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
    #[serde(default)]
    pub speed_limit_bps: u64,
    #[serde(default)]
    pub custom_headers: Vec<(String, String)>,
    #[serde(default)]
    pub subtitles: Vec<mdm_proto::SubtitleTrackDto>,
    #[serde(default)]
    pub media_meta_json: Option<String>,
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
    /// The download failed for a temporary reason and will be tried again by itself.
    #[serde(default)]
    pub auto_retry: bool,
    #[serde(default)]
    pub speed_limit_bps: u64,
    #[serde(default)]
    pub final_url: String,
    #[serde(default)]
    pub source_url: Option<String>,
    #[serde(default)]
    pub content_type: Option<String>,
    #[serde(default)]
    pub accept_ranges: bool,
    #[serde(default)]
    pub etag: Option<String>,
    #[serde(default)]
    pub last_modified: Option<String>,
    #[serde(default)]
    pub completed_at: Option<i64>,
    #[serde(default)]
    pub media_meta_json: Option<String>,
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
fn default_ui_motion() -> String {
    "system".into()
}
fn default_accent_color() -> String {
    "blue".into()
}
fn default_language() -> String {
    "system".into()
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
    #[serde(default = "default_language")]
    pub language: String,
    #[serde(default)]
    pub user_agent: String,
    #[serde(default)]
    pub custom_deno_path: String,
    #[serde(default)]
    pub extra_chromium_ids: Vec<String>,
    #[serde(default)]
    pub check_updates_on_start: bool,
    /// "off", "startup" or "daily"; empty until the user has chosen.
    #[serde(default)]
    pub update_check_mode: String,
    #[serde(default)]
    pub update_skipped_tag: String,
    /// Last successful update check, Unix seconds; 0 if never.
    #[serde(default)]
    pub update_last_check: i64,
    #[serde(default)]
    pub update_last_attempt: i64,
    #[serde(default = "default_true")]
    pub confirm_browser_capture: bool,
    #[serde(default)]
    pub window_state_json: String,
    /// "system", "full" or "reduced".
    #[serde(default = "default_ui_motion")]
    pub ui_motion: String,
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
            language: "system".into(),
            user_agent: String::new(),
            custom_deno_path: String::new(),
            extra_chromium_ids: Vec::new(),
            check_updates_on_start: false,
            update_check_mode: String::new(),
            update_skipped_tag: String::new(),
            update_last_check: 0,
            update_last_attempt: 0,
            confirm_browser_capture: true,
            window_state_json: String::new(),
            ui_motion: default_ui_motion(),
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
        let mode = self.update_check_mode.trim().to_ascii_lowercase();
        self.update_check_mode = match mode.as_str() {
            "off" | "startup" | "daily" => mode,
            // Saved before there was a mode: the checkbox meant "on startup".
            _ if self.check_updates_on_start => "startup".into(),
            _ => String::new(),
        };
        let motion = self.ui_motion.trim().to_ascii_lowercase();
        self.ui_motion = match motion.as_str() {
            "full" => "full".into(),
            "reduced" => "reduced".into(),
            _ => "system".into(),
        };
        let lang = self.language.trim().to_ascii_lowercase();
        self.language = match lang.as_str() {
            "tr" | "tr-tr" => "tr".into(),
            "en" | "en-us" | "en-gb" => "en".into(),
            _ => "system".into(),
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
                "language" => s.language = value.clone(),
                "user_agent" => s.user_agent = value.clone(),
                "custom_deno_path" => s.custom_deno_path = value.clone(),
                "extra_chromium_ids" => {
                    if let Ok(list) = serde_json::from_str::<Vec<String>>(value) {
                        s.extra_chromium_ids = list;
                    } else {
                        s.extra_chromium_ids = value
                            .lines()
                            .map(str::trim)
                            .filter(|l| !l.is_empty())
                            .map(ToOwned::to_owned)
                            .collect();
                    }
                }
                "check_updates_on_start" => s.check_updates_on_start = parse_flag(value),
                "update_check_mode" => s.update_check_mode = value.clone(),
                "update_skipped_tag" => s.update_skipped_tag = value.clone(),
                "update_last_check" => s.update_last_check = value.trim().parse().unwrap_or(0),
                "update_last_attempt" => s.update_last_attempt = value.trim().parse().unwrap_or(0),
                "confirm_browser_capture" => s.confirm_browser_capture = parse_flag(value),
                "window_state_json" => s.window_state_json = value.clone(),
                "ui_motion" => s.ui_motion = value.clone(),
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
            ("language", self.language.clone()),
            ("user_agent", self.user_agent.clone()),
            ("custom_deno_path", self.custom_deno_path.clone()),
            (
                "extra_chromium_ids",
                serde_json::to_string(&self.extra_chromium_ids)
                    .unwrap_or_else(|_| "[]".into()),
            ),
            (
                "check_updates_on_start",
                flag_text(self.check_updates_on_start).into(),
            ),
            ("update_check_mode", self.update_check_mode.clone()),
            ("update_skipped_tag", self.update_skipped_tag.clone()),
            ("update_last_check", self.update_last_check.to_string()),
            ("update_last_attempt", self.update_last_attempt.to_string()),
            (
                "confirm_browser_capture",
                flag_text(self.confirm_browser_capture).into(),
            ),
            ("window_state_json", self.window_state_json.clone()),
            ("ui_motion", self.ui_motion.clone()),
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

    /// Resolves once the job is asked to stop, even if the request arrived before this call.
    pub async fn wait_stopped(&self) {
        loop {
            let notified = self.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.stopped() {
                return;
            }
            notified.await;
        }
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

const LOOPBACK_NO_PROXY: &str = "127.0.0.1,localhost,::1,[::1]";

fn is_loopback_host(url: &url::Url) -> bool {
    match url.host_str() {
        Some(host) => {
            let h = host.trim_matches(&['[', ']'][..]).to_ascii_lowercase();
            h == "localhost" || h == "127.0.0.1" || h == "::1" || h.starts_with("127.")
        }
        None => false,
    }
}

fn env_proxy_url(scheme: &str) -> Option<String> {
    let keys: &[&str] = match scheme {
        "https" => &["HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy"],
        _ => &["HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"],
    };
    for key in keys {
        if let Ok(val) = std::env::var(key) {
            if let Some(norm) = normalize_proxy_url(&val) {
                return Some(norm);
            }
        }
    }
    None
}

#[cfg(windows)]
fn windows_system_proxy_url(scheme: &str) -> Option<String> {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let key = hkcu
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings")
        .ok()?;
    let enabled: u32 = key.get_value("ProxyEnable").unwrap_or(0);
    if enabled == 0 {
        return None;
    }
    let server: String = key.get_value("ProxyServer").ok()?;
    let trimmed = server.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.contains('=') {
        let mut fallback: Option<String> = None;
        for part in trimmed.split(';') {
            if let Some((k, v)) = part.split_once('=') {
                let k = k.trim().to_ascii_lowercase();
                let v = v.trim();
                if v.is_empty() {
                    continue;
                }
                let candidate = if v.contains("://") {
                    v.to_string()
                } else {
                    format!("http://{v}")
                };
                if k == scheme {
                    return normalize_proxy_url(&candidate);
                }
                if k == "http" || fallback.is_none() {
                    fallback = normalize_proxy_url(&candidate);
                }
            }
        }
        fallback
    } else {
        let candidate = if trimmed.contains("://") {
            trimmed.to_string()
        } else {
            format!("http://{trimmed}")
        };
        normalize_proxy_url(&candidate)
    }
}

#[cfg(not(windows))]
fn windows_system_proxy_url(_scheme: &str) -> Option<String> {
    None
}

pub fn should_bypass_proxy_for_url(url: &url::Url) -> bool {
    if is_loopback_host(url) {
        return true;
    }
    if let Some(np) = std::env::var("NO_PROXY")
        .ok()
        .or_else(|| std::env::var("no_proxy").ok())
    {
        if let Some(host) = url.host_str() {
            let h = host.trim_matches(&['[', ']'][..]).to_ascii_lowercase();
            for entry in np.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                if entry == "*" {
                    return true;
                }
                let pat = entry.trim_start_matches('.').to_ascii_lowercase();
                if h == pat || h.ends_with(&format!(".{pat}")) {
                    return true;
                }
            }
        }
    }
    false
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
            .map_err(|e| EngineError::Message(format!("Geçersiz proxy adresi: {e}")))?
            .no_proxy(reqwest::NoProxy::from_string(LOOPBACK_NO_PROXY));
        builder = builder.proxy(proxy);
    } else {
        // Exempt loopback addresses (127.0.0.1, localhost, ::1) from env/system proxies automatically.
        let proxy = reqwest::Proxy::custom(|url| {
            if should_bypass_proxy_for_url(url) {
                return None;
            }
            let scheme = url.scheme();
            env_proxy_url(scheme).or_else(|| windows_system_proxy_url(scheme))
        });
        builder = builder.no_proxy().proxy(proxy);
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
    for (k, v) in &req.custom_headers {
        let name_lower = k.trim().to_ascii_lowercase();
        if name_lower.is_empty()
            || site::is_blocked_header(&name_lower)
            || name_lower == "authorization"
            || name_lower == "cookie"
            || name_lower == "host"
            || name_lower == "content-length"
        {
            continue;
        }
        if let (Ok(hn), Ok(hv)) = (
            reqwest::header::HeaderName::from_bytes(name_lower.as_bytes()),
            HeaderValue::from_str(v.trim()),
        ) {
            headers.insert(hn, hv);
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
    let dest = if settings.duplicate_strategy.eq_ignore_ascii_case("overwrite") {
        target_dir.join(&safe_name)
    } else {
        unique_path(target_dir, &safe_name)
    };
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
    let safe_headers: Vec<(String, String)> = request
        .custom_headers
        .into_iter()
        .filter(|(k, _)| {
            let l = k.trim().to_ascii_lowercase();
            !l.is_empty() && l != "authorization" && l != "cookie" && l != "proxy-authorization"
        })
        .collect();
    let custom_headers_json = if safe_headers.is_empty() {
        None
    } else {
        serde_json::to_string(&safe_headers).ok()
    };
    let subtitles_json = if request.subtitles.is_empty() {
        None
    } else {
        serde_json::to_string(&request.subtitles).ok()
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
        speed_limit_bps: request.speed_limit_bps,
        custom_headers_json,
        whole_file_md5: probe.whole_file_md5.clone(),
        completed_at: None,
        media_meta_json: request.media_meta_json,
        subtitles_json,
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
    let ram_cookies = sensitive_headers.get_cookies(&id);
    let ram_final_cookies = sensitive_headers.get_final_cookies(&id);
    let ram_proxy_auth = sensitive_headers.get_proxy_auth(&id);
    let custom_headers: Vec<(String, String)> = record
        .custom_headers_json
        .as_deref()
        .and_then(|j| serde_json::from_str::<Vec<(String, String)>>(j).ok())
        .unwrap_or_else(|| sensitive_headers.get_custom_headers(&id));
    let effective_ua = record
        .user_agent
        .clone()
        .filter(|u| !u.trim().is_empty())
        .or_else(|| {
            let s = settings.user_agent.trim();
            (!s.is_empty()).then(|| s.to_string())
        });
    let effective_cookies = if record.final_url != record.url && ram_final_cookies.is_some() {
        ram_final_cookies.clone()
    } else if record.cookies.is_some() {
        record.cookies.clone()
    } else {
        ram_cookies.clone()
    };
    let request = DownloadRequest {
        url: record.final_url.clone(),
        filename: Some(record.filename.clone()),
        cookies: effective_cookies,
        referrer: record.referrer.clone(),
        user_agent: effective_ua,
        authorization: ram_auth.clone(),
        custom_headers,
        ..DownloadRequest::default()
    };
    let mut headers = build_headers(&request);
    if let Some(pa) = ram_proxy_auth.as_deref() {
        if record.final_url.trim_start().get(..7).is_some_and(|p| p.eq_ignore_ascii_case("http://"))
        {
            if let Ok(v) = HeaderValue::from_str(pa) {
                headers.insert(reqwest::header::PROXY_AUTHORIZATION, v);
            }
        }
    }
    if site::is_account_lock_site(&record.final_url) {
        headers.remove(reqwest::header::AUTHORIZATION);
    }
    if !site::cookies_may_go(&record.url, &record.final_url) && ram_final_cookies.is_none() {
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

    let mut detected_media = detect_media_kind(
        &current_record.final_url,
        media_kind.as_deref().or_else(|| {
            current_record
                .media_meta_json
                .as_deref()
                .and_then(|j| serde_json::from_str::<serde_json::Value>(j).ok())
                .and_then(|v| v.get("mediaKind").and_then(|k| k.as_str()).map(String::from))
                .as_deref()
                .map(|_| "")
        }),
        current_record.content_type.as_deref(),
        manifest_body.as_deref(),
    );
    if detected_media.is_none() {
        if let Some(meta_raw) = current_record.media_meta_json.as_deref() {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(meta_raw) {
                if let Some(mk) = v.get("mediaKind").and_then(|k| k.as_str()) {
                    detected_media = detect_media_kind(&current_record.final_url, Some(mk), None, None);
                }
            }
        }
    }
    if let Some(mut detected) = detected_media {
        let mut active_manifest = manifest_body;
        let mut ytdlp_split: Option<(ytdlp_stream::YtStream, ytdlp_stream::YtStream)> = None;
        if detected == DetectedMedia::YtDlp {
            let resolved = resolve_ytdlp_media(&current_record, &settings).await?;
            ytdlp_split = resolved.split;
            current_record.final_url = resolved.url.clone();
            if !site::cookies_may_go(&current_record.url, &current_record.final_url) {
                headers.remove(COOKIE);
                headers.remove(reqwest::header::AUTHORIZATION);
            }
            // An unfinished job keeps its destination (and thus its partial data).
            let continuing = {
                let dest = PathBuf::from(&current_record.dest_path);
                !segments.is_empty()
                    || (current_record.downloaded > 0 && filename::long_path(&dest).is_file())
                    || ytdlp_stream::is_continuation(&dest, &id, current_record.downloaded)
            };
            if segments.is_empty() {
                // A total stored by an earlier split attempt must not skip the probe below.
                current_record.total_size = None;
            }
            if let Some(new_name) = resolved.filename.filter(|_| !continuing) {
                let dest_dir = Path::new(&current_record.dest_path)
                    .parent()
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| PathBuf::from(&settings.download_dir));
                let next_dest = ytdlp_stream::reserve_dest(
                    &dest_dir,
                    &new_name,
                    &id,
                    ytdlp_split.is_some(),
                )?;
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
                // Direct HTTP stream resolved by yt-dlp; continue through standard or split mux path.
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
                if let Some((video, audio)) = ytdlp_split {
                    let orig_dest = PathBuf::from(&current_record.dest_path);
                    let output_path = ensure_media_output_path(&orig_dest, "mp4");
                    let work_dir = ytdlp_stream::work_dir_for(&orig_dest);
                    let outcome = ytdlp_stream::download_split_streams(
                        &client,
                        &video,
                        &audio,
                        &work_dir,
                        &headers,
                        &control,
                        &limiters,
                        read_timeout,
                        &current_record,
                        &store,
                        &on_progress,
                    )
                    .await?;
                    let total_dl = outcome.downloaded;
                    if control.stopped() {
                        return handle_media_stop(
                            &store,
                            &current_record,
                            &control,
                            &sensitive_headers,
                            total_dl,
                            Some(&work_dir),
                            &on_progress,
                        )
                        .await;
                    }
                    let mut v_files = outcome.files;
                    let a_files = v_files.split_off(v_files.len().min(1));
                    let custom_ffmpeg = non_empty_path(&settings.custom_ffmpeg_path).map(Path::to_path_buf);
                    let managed = managed_tools_dir();
                    let out_c = output_path.clone();
                    let work_c = work_dir.clone();
                    let (final_path, final_size) = tokio::task::spawn_blocking(move || -> Result<(PathBuf, u64), EngineError> {
                        if let (Some(ff), Some(vf), Some(af)) = (
                            find_tool(ToolKind::Ffmpeg, custom_ffmpeg.as_deref(), managed.as_deref(), &[]),
                            v_files.first(),
                            a_files.first(),
                        ) {
                            let mut cmd = std::process::Command::new(&ff.path);
                            cmd.args(["-y", "-nostdin", "-i"])
                                .arg(vf)
                                .arg("-i")
                                .arg(af)
                                .args(["-c", "copy", "-movflags", "+faststart"])
                                .arg(&out_c);
                            #[cfg(windows)]
                            {
                                use std::os::windows::process::CommandExt;
                                cmd.creation_flags(MEDIA_CREATE_NO_WINDOW);
                            }
                            if cmd.status().is_ok_and(|s| s.success() && filename::long_path(&out_c).is_file()) {
                                let sz = std::fs::metadata(filename::long_path(&out_c))
                                    .map(|m| m.len())
                                    .unwrap_or(total_dl);
                                let _ = std::fs::remove_dir_all(filename::long_path(&work_c));
                                return Ok((out_c, sz));
                            }
                        }
                        if let Some(vf) = v_files.first() {
                            std::fs::copy(filename::long_path(vf), filename::long_path(&out_c))?;
                            let sz = std::fs::metadata(filename::long_path(&out_c))
                                .map(|m| m.len())
                                .unwrap_or(total_dl);
                            let _ = std::fs::remove_dir_all(filename::long_path(&work_c));
                            return Ok((out_c, sz));
                        }
                        Err(EngineError::Message("yt-dlp akışı indirilemedi".into()))
                    })
                    .await
                    .map_err(|e| EngineError::Message(e.to_string()))??;
                    save_attached_subtitles(&client, &current_record.url, &headers, &current_record, &final_path, read_timeout).await;
                    return finalize_media_completion(
                        &store,
                        &mut current_record,
                        &final_path,
                        final_size,
                        &settings,
                        &sensitive_headers,
                        &on_progress,
                    )
                    .await;
                }
                // Resolved to a single stream: any earlier split work directory is obsolete.
                let dest = PathBuf::from(&current_record.dest_path);
                if ytdlp_stream::is_continuation(&dest, &id, 0) {
                    ytdlp_stream::remove_work_dir(&dest, &id);
                }
            }
        }
    }

    if segments.is_empty() && current_record.total_size.is_none() {
        let now_unix = chrono::Utc::now().timestamp();
        let single_only = site::one_request_only(&current_record.final_url, now_unix);
        let probe_res = tokio::select! {
            _ = control.wait_stopped() => None,
            res = probe::probe_with_stream(
                &client,
                &current_record.final_url,
                &headers,
                single_only,
                true,
            ) => Some(res),
        };
        let Some(probe_res) = probe_res else {
            let cancelled = control.cancel.load(Ordering::SeqCst);
            if cancelled {
                sensitive_headers.remove(&id);
            }
            let store_c = store.clone();
            let id_c = id.clone();
            let _ = tokio::task::spawn_blocking(move || {
                let db = store_c.lock();
                if cancelled {
                    let _ = db.clear_cookies_for_download(&id_c);
                    let _ = db.set_status(&id_c, "cancelled", None);
                } else {
                    let _ = db.set_status(&id_c, "paused", None);
                }
            })
            .await;
            emit_snapshot_async(&store, &id, 0, None, &on_progress).await;
            return Ok(());
        };
        let outcome = probe_res?;
        let probed = outcome.result;
        // A probe stream always starts at byte 0, so it can never continue saved bytes.
        initial_response = outcome
            .initial_response
            .filter(|_| current_record.downloaded == 0);
        if current_record.downloaded > 0
            && probed.size.is_none()
            && validators_differ(
                current_record.etag.as_deref(),
                current_record.last_modified.as_deref(),
                probed.etag.as_deref(),
                probed.last_modified.as_deref(),
            )
        {
            return Err(EngineError::Message("Uzak dosya değişmiş".into()));
        }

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
        let connections = if single_only {
            1
        } else if probed.accept_ranges && probed.size.unwrap_or(0) >= MIN_SPLIT_SIZE {
            allowed
        } else {
            1
        };

        // Sync dest_path with resolved filename from Content-Disposition before file allocation.
        let mut resolved_filename: Option<String> = None;
        let mut resolved_dest: Option<String> = None;
        if let Some(ref pf) = probed.filename {
            let safe_pf = filename::apply_mime_extension(
                &sanitize_filename(pf),
                probed.content_type.as_deref(),
            );
            if current_record.downloaded == 0
                && !safe_pf.eq_ignore_ascii_case(&current_record.filename)
            {
                let parent = Path::new(&current_record.dest_path)
                    .parent()
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| PathBuf::from(&settings.download_dir));
                let next_dest = if settings.duplicate_strategy.eq_ignore_ascii_case("overwrite") {
                    parent.join(&safe_pf)
                } else {
                    unique_path(&parent, &safe_pf)
                };
                let final_name = next_dest
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(&safe_pf)
                    .to_string();
                let dest_str = next_dest.to_string_lossy().into_owned();
                resolved_filename = Some(final_name.clone());
                resolved_dest = Some(dest_str.clone());
                current_record.filename = final_name;
                current_record.dest_path = dest_str;
            }
        }

        {
            let store_c = store.clone();
            let id_c = id.clone();
            let probed_c = probed.clone();
            let rf = resolved_filename.clone();
            let rd = resolved_dest.clone();
            tokio::task::spawn_blocking(move || {
                let db = store_c.lock();
                db.update_probe_full(&id_c, &probed_c, connections, rf.as_deref())?;
                if let (Some(f), Some(d)) = (rf.as_deref(), rd.as_deref()) {
                    db.update_filename_and_dest(&id_c, f, d)?;
                }
                if probed_c.whole_file_md5.is_some() {
                    let _ = db.update_whole_file_md5(&id_c, probed_c.whole_file_md5.as_deref());
                }
                Ok::<(), EngineError>(())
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
        current_record.whole_file_md5 = probed.whole_file_md5;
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

    // Pre-flight disk space check accounting for actually downloaded bytes (not sparse metadata.len()).
    let already_downloaded: u64 = segments.iter().map(|s| s.downloaded).sum();
    let alloc_check_path = dest_path.clone();
    let avail = tokio::task::spawn_blocking(move || {
        let parent = alloc_check_path.parent().unwrap_or_else(|| Path::new("."));
        available_disk_space(parent)
    })
    .await
    .map_err(|e| EngineError::Message(e.to_string()))?;
    let need = total_size.saturating_sub(already_downloaded);
    if let Some(avail) = avail {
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
    let now_unix_workers = chrono::Utc::now().timestamp();
    let single_only_workers = site::one_request_only(&current_record.final_url, now_unix_workers);
    let max_workers = if single_only_workers {
        1
    } else if current_record.accept_ranges && total_size >= MIN_SPLIT_SIZE {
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
    // Bumped whenever `active_url` is replaced, so answers for an older link are not trusted.
    let link_generation = Arc::new(AtomicU64::new(0));
    let refresh_gate = Arc::new(tokio::sync::Mutex::new(()));
    let ignored_ranges = Arc::new(AtomicU32::new(0));
    let strong_etag = current_record
        .etag
        .as_deref()
        .and_then(probe::extract_strong_etag);
    let whole_md5: Option<String> = current_record.whole_file_md5.clone();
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
        let link_gen_w = link_generation.clone();
        let refresh_gate_w = refresh_gate.clone();
        let ignored_w = ignored_ranges.clone();
        let first_err_w = first_error.clone();
        let peers_w = peers_reading.clone();
        let orig_url = current_record.url.clone();
        let strong_etag_w = strong_etag.clone();
        let etag_w = current_record.etag.clone();
        let last_mod_w = current_record.last_modified.clone();
        let whole_md5_w = whole_md5.clone();
        let allow_ranges = current_record.accept_ranges;
        let user_agent_w = current_record.user_agent.clone();
        let sens_w = sensitive_headers.clone();
        let id_w = id.clone();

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
                        _ = control_w.wait_stopped() => break,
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

                let link_gen = link_gen_w.load(Ordering::Acquire);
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

                // Without Range support the body restarts at byte 0, so saved bytes are
                // skipped and the tail of the skipped part is compared with the disk.
                let need_overlap = start_pos > seg_orig_start
                    && !is_racer
                    && (!allow_ranges
                        || (strong_etag_w.is_none()
                            && last_mod_w.is_none()
                            && whole_md5_w.is_none()));
                let overlap_len = if need_overlap {
                    start_pos.saturating_sub(seg_orig_start).min(OVERLAP_VERIFY_BYTES)
                } else {
                    0
                };
                let fetch_start = start_pos.saturating_sub(overlap_len);

                let mut req_headers = headers_w.clone();
                if let Some(pa) = sens_w.get_proxy_auth(&id_w) {
                    if target_url
                        .trim_start()
                        .get(..7)
                        .is_some_and(|p| p.eq_ignore_ascii_case("http://"))
                    {
                        if let Ok(v) = HeaderValue::from_str(&pa) {
                            req_headers.insert(reqwest::header::PROXY_AUTHORIZATION, v);
                        }
                    } else {
                        req_headers.remove(reqwest::header::PROXY_AUTHORIZATION);
                    }
                } else {
                    req_headers.remove(reqwest::header::PROXY_AUTHORIZATION);
                }
                if !site::cookies_may_go(&orig_url, &target_url) {
                    req_headers.remove(COOKIE);
                    req_headers.remove(reqwest::header::AUTHORIZATION);
                } else if let Some(auth_val) = sens_w.get(&id_w) {
                    if let Ok(v) = HeaderValue::from_str(&auth_val) {
                        req_headers.insert(reqwest::header::AUTHORIZATION, v);
                    }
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
                    tokio::select! {
                        _ = control_w.wait_stopped() => {
                            table_w.release(seg_idx, worker_id);
                            break;
                        }
                        res = req.send() => res,
                    }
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
                                    _ = control_w.wait_stopped() => break,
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
                    let via_final = !is_mirror && target_url != orig_url;
                    let trouble = classify_http(status, &rh, has_auth, peers, stalled, via_final, false);
                    let retry_after = parse_retry_after(&rh, std::time::SystemTime::now());
                    table_w.release(seg_idx, worker_id);

                    // Another worker already replaced the link this request used.
                    if matches!(
                        trouble,
                        Trouble::RefreshRedirect | Trouble::LinkExpired | Trouble::Fatal(_)
                    ) && link_gen_w.load(Ordering::Acquire) != link_gen
                    {
                        continue;
                    }

                    match trouble {
                        Trouble::AuthChallenge => {
                            let is_proxy = status == 407;
                            let challenge_hdr = if is_proxy {
                                rh.get(reqwest::header::PROXY_AUTHENTICATE)
                            } else {
                                rh.get(reqwest::header::WWW_AUTHENTICATE)
                            }
                            .and_then(|v| v.to_str().ok());
                            if let (Some(ch_raw), Some((user, pass))) = (
                                challenge_hdr,
                                sens_w.get_credentials(&id_w, is_proxy),
                            ) {
                                if let Some(digest) = auth::DigestChallenge::parse(ch_raw) {
                                    let req_uri = url::Url::parse(&target_url)
                                        .map(|u| {
                                            let mut p = u.path().to_string();
                                            if let Some(q) = u.query() {
                                                p.push('?');
                                                p.push_str(q);
                                            }
                                            p
                                        })
                                        .unwrap_or_else(|_| "/".into());
                                    let hdr_val = digest.build_header(
                                        &user,
                                        &pass,
                                        "GET",
                                        &req_uri,
                                        1,
                                        None,
                                    );
                                    if is_proxy {
                                        sens_w.set_proxy_auth(id_w.clone(), hdr_val);
                                    } else {
                                        sens_w.set(id_w.clone(), hdr_val);
                                    }
                                    if matches!(retry_policy.next_delay(false, None), RetryOutcome::Delay(_)) {
                                        continue;
                                    }
                                }
                            }
                            set_first_error(
                                &first_err_w,
                                EngineError::Message(if is_proxy {
                                    "Proxy kimlik doğrulama gerekli (HTTP 407)".into()
                                } else {
                                    "Kimlik doğrulama gerekli (HTTP 401)".into()
                                }),
                            );
                            control_w.request_fatal_cancel();
                            break;
                        }
                        Trouble::RefreshRedirect => {
                            let mut active = active_url_w.lock();
                            if *active == target_url {
                                *active = orig_url.clone();
                                link_gen_w.fetch_add(1, Ordering::AcqRel);
                            }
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
                                        _ = control_w.wait_stopped() => break,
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
                            // One refresh at a time; the others reuse its result.
                            let _gate = tokio::select! {
                                _ = control_w.wait_stopped() => break,
                                gate = refresh_gate_w.lock() => gate,
                            };
                            if link_gen_w.load(Ordering::Acquire) != link_gen {
                                continue;
                            }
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
                                        link_gen_w.fetch_add(1, Ordering::AcqRel);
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
                                        _ = control_w.wait_stopped() => break,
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
                                        _ = control_w.wait_stopped() => break,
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

                // Validate 200 vs 206 strictly (including bounded 0-N and segment 0 resume — C-3!).
                let check = if allow_ranges {
                    let is_bounded = !is_racer || fetch_start > 0;
                    probe::validate_partial_response_bounded(
                        status,
                        response.headers(),
                        fetch_start,
                        is_bounded,
                        Some(total_size),
                        strong_etag_w.as_deref(),
                        whole_md5_w.as_deref(),
                        is_mirror,
                    )
                } else if start_pos > 0 && !full_body_matches(
                    status,
                    response.headers(),
                    total_size,
                    etag_w.as_deref(),
                    last_mod_w.as_deref(),
                ) {
                    Err(EngineError::Message("Uzak dosya değişmiş".into()))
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
                            let _ = ignored_w.fetch_add(1, Ordering::Relaxed);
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
                let mut skip_rem = if allow_ranges { 0 } else { fetch_start };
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
                        _ = control_w.wait_stopped() => break,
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
                    let Some(chunk_res) = next_item else {
                        if !progressed {
                            stream_err =
                                Some(EngineError::Message("Bağlantı veri gelmeden kapandı".into()));
                        }
                        break;
                    };
                    let chunk = match chunk_res {
                        Ok(c) => c,
                        Err(err) => {
                            stream_err = Some(EngineError::from(err));
                            break;
                        }
                    };

                    let mut slice: Bytes = chunk;
                    if skip_rem > 0 {
                        let take = (slice.len() as u64).min(skip_rem) as usize;
                        if !limiters_w.is_empty() {
                            tokio::select! {
                                _ = control_w.wait_stopped() => break,
                                _ = acquire_chain(&limiters_w, take) => {}
                            }
                        }
                        skip_rem -= take as u64;
                        clock_w.record_data();
                        slice = slice.slice(take..);
                        if slice.is_empty() {
                            continue;
                        }
                    }
                    if overlap_rem > 0 {
                        let take = slice.len().min(overlap_rem);
                        overlap_buf.extend_from_slice(&slice[..take]);
                        overlap_rem -= take;
                        slice = slice.slice(take..);
                        if overlap_rem == 0 {
                            // Flush buffered writes to disk before comparing overlap bytes (#verify_overlap_64k).
                            let _ = writer_w.checkpoint(true).await;
                            let dest_chk = dest_w.clone();
                            let chk_data = std::mem::take(&mut overlap_buf);
                            let ok = tokio::task::spawn_blocking(move || {
                                verify_overlap_64k(&dest_chk, fetch_start, &chk_data)
                            })
                            .await
                            .unwrap_or(Ok(false))
                            .unwrap_or(false);
                            if !ok {
                                set_first_error(
                                    &first_err_w,
                                    EngineError::Message(
                                        "Uzak dosya değişmiş (overlap doğrulama hatası)".into(),
                                    ),
                                );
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
                        tokio::select! {
                            _ = control_w.wait_stopped() => break,
                            _ = acquire_chain(&limiters_w, take) => {}
                        }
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
                        set_first_error(&first_err_w, EngineError::from(err));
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
                                    _ = control_w.wait_stopped() => break,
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
                    auto_retry: false,
                    speed_limit_bps: rec_r.speed_limit_bps,
                    final_url: rec_r.final_url.clone(),
                    source_url: rec_r.source_url.clone(),
                    content_type: rec_r.content_type.clone(),
                    accept_ranges: rec_r.accept_ranges,
                    etag: rec_r.etag.clone(),
                    last_modified: rec_r.last_modified.clone(),
                    completed_at: rec_r.completed_at,
                    media_meta_json: rec_r.media_meta_json.clone(),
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
        let mut motw_targets = vec![final_path.clone()];
        if let Ok(f) = OpenOptions::new().read(true).write(true).open(&target_long) {
            if is_delete_pending(&f) {
                let rescued = rescue_deleted_file(&f, &final_path)?;
                if rescued != final_path {
                    motw_targets.push(rescued);
                }
            }
        }

        let mut size_out = total_size;
        match decode_file_if_needed(
            &target_long,
            content_enc.as_deref(),
            &fname,
            &cancel_ctrl.cancel,
        ) {
            Ok(DecodeOutcome::Decoded {
                path: decoded_path,
                bytes_written,
            }) => {
                #[cfg(windows)]
                {
                    use std::os::windows::ffi::OsStrExt;
                    use windows::core::PCWSTR;
                    use windows::Win32::Storage::FileSystem::{
                        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
                    };
                    let src_w: Vec<u16> = decoded_path
                        .as_os_str()
                        .encode_wide()
                        .chain(std::iter::once(0))
                        .collect();
                    let dst_w: Vec<u16> = filename::long_path(&final_path)
                        .as_os_str()
                        .encode_wide()
                        .chain(std::iter::once(0))
                        .collect();
                    unsafe {
                        MoveFileExW(
                            PCWSTR(src_w.as_ptr()),
                            PCWSTR(dst_w.as_ptr()),
                            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
                        )
                        .map_err(|e| EngineError::Message(format!("Decoded dosya taşınamadı: {e}")))?;
                    }
                    size_out = bytes_written;
                }
                #[cfg(not(windows))]
                {
                    std::fs::rename(&decoded_path, &final_path)?;
                    size_out = bytes_written;
                }
            }
            Ok(DecodeOutcome::SkippedAlreadyCompressed)
            | Ok(DecodeOutcome::NotNeeded)
            | Ok(DecodeOutcome::AsIs)
            | Ok(DecodeOutcome::Cancelled) => {}
            Err(err) => {
                return Err(EngineError::Message(format!(
                    "İçerik çözme hatası (gzip/deflate): {err}"
                )));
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

        for target in &motw_targets {
            let _ = write_zone_identifier(target, &final_url, referrer.as_deref());
        }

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

    host_limits.lock().maybe_probe_up(&host, max_workers);
    sensitive_headers.remove(&id);
    {
        let store_c = store.clone();
        let id_c = id.clone();
        let now_ts = chrono::Utc::now().timestamp();
        tokio::task::spawn_blocking(move || {
            let db = store_c.lock();
            let _ = db.batch_upsert_progress(&[(id_c.clone(), final_size, final_segs)]);
            let _ = db.set_total_and_downloaded(&id_c, Some(final_size), final_size);
            let _ = db.set_completed_at(&id_c, Some(now_ts));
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
        let now_ts = chrono::Utc::now().timestamp();
        tokio::task::spawn_blocking(move || {
            let db = store_c.lock();
            let _ = db.set_total_and_downloaded(&id_c, Some(0), 0);
            let _ = db.set_completed_at(&id_c, Some(now_ts));
            let _ = db.clear_cookies_for_download(&id_c);
            let _ = db.set_status(&id_c, "completed", None);
        })
        .await
        .map_err(|e| EngineError::Message(e.to_string()))?;
    }
    emit_snapshot_async(store, &record.id, 0, None, on_progress).await;
    Ok(())
}

/// True when both sides carry the same kind of validator and the values differ.
fn validators_differ(
    saved_etag: Option<&str>,
    saved_modified: Option<&str>,
    etag: Option<&str>,
    modified: Option<&str>,
) -> bool {
    let strong = |v: Option<&str>| v.and_then(probe::extract_strong_etag);
    if let (Some(a), Some(b)) = (strong(saved_etag), strong(etag)) {
        return a != b;
    }
    matches!((saved_modified, modified), (Some(a), Some(b)) if a.trim() != b.trim())
}

/// Checks that a full `200` body can replace the one saved bytes came from.
fn full_body_matches(
    status: u16,
    headers: &HeaderMap,
    total_size: u64,
    saved_etag: Option<&str>,
    saved_modified: Option<&str>,
) -> bool {
    let text = |name| headers.get(name).and_then(|v: &HeaderValue| v.to_str().ok());
    let length = text(reqwest::header::CONTENT_LENGTH).and_then(|v| v.trim().parse::<u64>().ok());
    status == 200
        && length.is_none_or(|len| len == total_size)
        && !validators_differ(
            saved_etag,
            saved_modified,
            text(reqwest::header::ETAG),
            text(reqwest::header::LAST_MODIFIED),
        )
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
        // Re-read the tail of the saved bytes to prove the remote file is still the same.
        let overlap_len = downloaded.min(OVERLAP_VERIFY_BYTES);
        let resp = if let Some(r) = pending_initial.take() {
            r
        } else {
            let mut builder = client.get(&record.final_url).headers(headers.clone());
            if downloaded > 0 {
                builder = builder.header(RANGE, format!("bytes={}-", downloaded - overlap_len));
                let validator = record
                    .etag
                    .as_deref()
                    .and_then(probe::extract_strong_etag)
                    .or_else(|| record.last_modified.clone());
                if let Some(v) = validator.and_then(|v| HeaderValue::from_str(&v).ok()) {
                    builder = builder.header(IF_RANGE, v);
                }
            }
            let sent = tokio::select! {
                _ = control.wait_stopped() => break Ok(()),
                res = builder.send() => res,
            };
            match sent {
                Ok(r) => r,
                Err(err) => match retry_policy.next_delay(false, None) {
                    RetryOutcome::Delay(d) => {
                        tokio::select! {
                            _ = control.wait_stopped() => break Ok(()),
                            _ = tokio::time::sleep(d) => continue,
                        }
                    }
                    RetryOutcome::Exhausted(_) => break Err(EngineError::from(err)),
                },
            }
        };

        let status = resp.status().as_u16();
        if downloaded > 0 && status == 200 {
            break Err(EngineError::Message(
                "Sunucu Range isteğini yok saydı".into(),
            ));
        }
        if matches!(status, 408 | 429 | 500..=599) {
            let retry_after = parse_retry_after(resp.headers(), std::time::SystemTime::now());
            match retry_policy.next_delay(false, retry_after) {
                RetryOutcome::Delay(d) => {
                    tokio::select! {
                        _ = control.wait_stopped() => break Ok(()),
                        _ = tokio::time::sleep(d.max(Duration::from_millis(500))) => continue,
                    }
                }
                RetryOutcome::Exhausted(_) => {
                    break Err(EngineError::Message(format!("HTTP {status}")));
                }
            }
        }
        if status == 416 && downloaded > 0 {
            break Err(EngineError::Message("Uzak dosya değişmiş".into()));
        }
        if status != 200 && status != 206 {
            break Err(EngineError::Message(format!("HTTP {status}")));
        }
        let mut expected_total = None;
        if status == 206 {
            let range = probe::parse_content_range(resp.headers());
            match range {
                Some(cr) if cr.start == downloaded - overlap_len => expected_total = cr.total,
                None if downloaded == 0 => {}
                _ => {
                    break Err(EngineError::Message(
                        "Uzak dosya değişmiş (Content-Range uyuşmuyor)".into(),
                    ));
                }
            }
        }
        let mut overlap_rem = overlap_len as usize;
        let mut overlap_buf: Vec<u8> = Vec::with_capacity(overlap_rem);
        let mut changed = false;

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
                _ = control.wait_stopped() => break,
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
            let Some(chunk_res) = next_chunk else {
                if overlap_rem > 0 || expected_total.is_some_and(|t| downloaded < t) {
                    stream_err = Some(EngineError::Message("Bağlantı erken kapandı".into()));
                }
                break;
            };
            let mut chunk = match chunk_res {
                Ok(c) => c,
                Err(err) => {
                    stream_err = Some(EngineError::from(err));
                    break;
                }
            };
            if overlap_rem > 0 {
                let take = chunk.len().min(overlap_rem);
                overlap_buf.extend_from_slice(&chunk[..take]);
                overlap_rem -= take;
                chunk = chunk.slice(take..);
                if overlap_rem == 0 {
                    let dest_chk = filename::long_path(&dest);
                    let offset = downloaded - overlap_len;
                    let data = std::mem::take(&mut overlap_buf);
                    let same = tokio::task::spawn_blocking(move || {
                        verify_overlap_64k(&dest_chk, offset, &data)
                    })
                    .await
                    .unwrap_or(Ok(false))
                    .unwrap_or(false);
                    if !same {
                        changed = true;
                        break;
                    }
                }
                if chunk.is_empty() {
                    continue;
                }
            }
            if !limiters.is_empty() {
                tokio::select! {
                    _ = control.wait_stopped() => break,
                    _ = acquire_chain(&limiters, chunk.len()) => {}
                }
            }
            let write_off = downloaded;
            let chunk_len = chunk.len() as u64;
            let chunk_c = chunk.clone();
            // Progress is only recorded for bytes that already reached the disk.
            let sync_now = last_db_flush.elapsed() >= CHECKPOINT_INTERVAL;
            file = tokio::task::spawn_blocking(move || -> std::io::Result<std::fs::File> {
                use std::io::{Seek, SeekFrom, Write};
                let mut f = file;
                f.seek(SeekFrom::Start(write_off))?;
                f.write_all(&chunk_c)?;
                if sync_now {
                    f.sync_data()?;
                }
                Ok(f)
            })
            .await
            .map_err(|e| EngineError::Message(e.to_string()))??;

            downloaded = downloaded.saturating_add(chunk_len);
            progressed = true;
            speed_meter.record(chunk_len);

            if sync_now {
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

        if changed {
            break Err(EngineError::Message(
                "Uzak dosya değişmiş (overlap doğrulama hatası)".into(),
            ));
        }
        if progressed {
            retry_policy.reset();
        }
        if let Some(err) = stream_err {
            if control.stopped() {
                break Ok(());
            }
            match retry_policy.next_delay(progressed, None) {
                RetryOutcome::Delay(d) => {
                    if !d.is_zero() {
                        tokio::select! {
                            _ = control.wait_stopped() => break Ok(()),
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

    if res.is_err() {
        let store_c = store.clone();
        let id_c = record.id.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let _ = store_c.lock().set_downloaded(&id_c, downloaded);
        })
        .await;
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
        auto_retry: false,
        speed_limit_bps: record.speed_limit_bps,
        final_url: record.final_url.clone(),
        source_url: record.source_url.clone(),
        content_type: record.content_type.clone(),
        accept_ranges: record.accept_ranges,
        etag: record.etag.clone(),
        last_modified: record.last_modified.clone(),
        completed_at: record.completed_at,
        media_meta_json: record.media_meta_json.clone(),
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
    /// Video and audio when `yt-dlp` returned them as separate streams.
    split: Option<(ytdlp_stream::YtStream, ytdlp_stream::YtStream)>,
    filename: Option<String>,
    media_kind: Option<String>,
}

pub fn managed_tools_dir() -> Option<PathBuf> {
    if mdm_proto::portable::is_portable() {
        return Some(crate::data_dir().join("tools"));
    }
    dirs::data_local_dir().map(|d| d.join("my-download-manager").join("tools"))
}

fn non_empty_path(s: &str) -> Option<&Path> {
    let t = s.trim();
    if t.is_empty() {
        None
    } else {
        Some(Path::new(t))
    }
}

/// Runs `yt-dlp -J --no-playlist` to fetch title and selectable quality options for a video page URL.
pub async fn probe_ytdlp_qualities(
    url: &str,
    cookies: Option<&str>,
    ua: Option<&str>,
    settings: &Settings,
) -> Result<(Option<String>, Vec<external::YtDlpQualityOption>), String> {
    let custom_ytdlp = non_empty_path(&settings.custom_ytdlp_path).map(Path::to_path_buf);
    let custom_deno = non_empty_path(&settings.custom_deno_path).map(Path::to_path_buf);
    let proxy_opt = {
        let p = settings.proxy_url.trim();
        (!p.is_empty()).then(|| p.to_string())
    };
    let managed = managed_tools_dir();
    let Some(ytdlp) = find_tool(
        ToolKind::YtDlp,
        custom_ytdlp.as_deref(),
        managed.as_deref(),
        &[],
    ) else {
        return Err("yt-dlp kurulu değil".into());
    };
    let deno = find_tool(ToolKind::Deno, custom_deno.as_deref(), managed.as_deref(), &[]);

    let cookie_file = if let Some(ck) = cookies.filter(|c| !c.trim().is_empty()) {
        let p = std::env::temp_dir().join(format!("mdm-probe-ck-{}.txt", uuid::Uuid::new_v4()));
        if external::write_netscape_cookies_file(&p, url, ck).is_ok() {
            Some(p)
        } else {
            None
        }
    } else {
        None
    };
    struct ProbeCookieGuard(Option<PathBuf>);
    impl Drop for ProbeCookieGuard {
        fn drop(&mut self) {
            if let Some(ref p) = self.0 {
                let _ = std::fs::remove_file(p);
            }
        }
    }
    let _guard = ProbeCookieGuard(cookie_file.clone());

    let args = external::build_ytdlp_resolve_args_with_format(
        url,
        deno.as_ref().map(|t| t.path.as_path()),
        cookie_file.as_deref(),
        proxy_opt.as_deref(),
        ua,
        None,
    );
    let mut cmd = tokio::process::Command::new(&ytdlp.path);
    cmd.args(&args)
        .env("PYTHONUTF8", "1")
        .env("PYTHONIOENCODING", "utf-8")
        .kill_on_drop(true);
    #[cfg(windows)]
    {
        cmd.creation_flags(MEDIA_CREATE_NO_WINDOW);
    }
    let output = tokio::time::timeout(Duration::from_secs(25), cmd.output())
        .await
        .map_err(|_| "yt-dlp zaman aşımına uğradı".to_string())?
        .map_err(|e| format!("yt-dlp çalıştırılamadı: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let msg = stderr.trim();
        return Err(if msg.is_empty() {
            format!("yt-dlp başarısız oldu (kod: {:?})", output.status.code())
        } else {
            msg.chars().take(180).collect()
        });
    }
    let json: serde_json::Value =
        serde_json::from_slice(&output.stdout).map_err(|e| format!("JSON ayrıştırılamadı: {e}"))?;
    Ok(external::parse_ytdlp_quality_options(&json))
}

fn ytdlp_stream_from_json(fmt: &serde_json::Value, url: &str) -> ytdlp_stream::YtStream {
    let size = external::ytdlp_format_size(fmt);
    ytdlp_stream::YtStream {
        url: url.to_string(),
        format_id: fmt
            .get("format_id")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string(),
        size: size.map(|(bytes, _)| bytes),
        exact_size: size.is_some_and(|(_, exact)| exact),
    }
}

async fn resolve_ytdlp_media(
    record: &DownloadRecord,
    settings: &Settings,
) -> Result<ResolvedYtDlp, EngineError> {
    let custom_ytdlp = non_empty_path(&settings.custom_ytdlp_path).map(Path::to_path_buf);
    let custom_deno = non_empty_path(&settings.custom_deno_path).map(Path::to_path_buf);
    let proxy_opt = {
        let p = settings.proxy_url.trim();
        (!p.is_empty()).then(|| p.to_string())
    };
    let managed = managed_tools_dir();
    let url = record.final_url.clone();
    let cookies = record.cookies.clone();
    let ua = record.user_agent.clone().or_else(|| {
        let u = settings.user_agent.trim();
        (!u.is_empty()).then(|| u.to_string())
    });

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
    let deno = find_tool(ToolKind::Deno, custom_deno.as_deref(), managed.as_deref(), &[]);

    // Write Netscape cookiefile so cookies are NEVER exposed in process argv!
    let cookie_file = if let Some(ck) = cookies.as_deref().filter(|c| !c.trim().is_empty()) {
        let p = std::env::temp_dir().join(format!("mdm-ck-{}.txt", uuid::Uuid::new_v4()));
        if external::write_netscape_cookies_file(&p, &url, ck).is_ok() {
            Some(p)
        } else {
            None
        }
    } else {
        None
    };

    struct CookieFileGuard(Option<PathBuf>);
    impl Drop for CookieFileGuard {
        fn drop(&mut self) {
            if let Some(ref p) = self.0 {
                let _ = std::fs::remove_file(p);
            }
        }
    }
    let _cookie_guard = CookieFileGuard(cookie_file.clone());

    let format_selector = record
        .media_meta_json
        .as_deref()
        .and_then(|j| serde_json::from_str::<serde_json::Value>(j).ok())
        .and_then(|v| v.get("ytdlpFormat").and_then(|f| f.as_str()).map(String::from));

    let args = external::build_ytdlp_resolve_args_with_format(
        &url,
        deno.as_ref().map(|t| t.path.as_path()),
        cookie_file.as_deref(),
        proxy_opt.as_deref(),
        ua.as_deref(),
        format_selector.as_deref(),
    );

    let mut cmd = tokio::process::Command::new(&ytdlp.path);
    cmd.args(&args)
        .env("PYTHONUTF8", "1")
        .env("PYTHONIOENCODING", "utf-8")
        .kill_on_drop(true);
    #[cfg(windows)]
    {
        cmd.creation_flags(MEDIA_CREATE_NO_WINDOW);
    }
    let output = cmd
        .output()
        .await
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

    let mut video_url: Option<String> = None;
    let mut audio: Option<ytdlp_stream::YtStream> = None;
    let mut video = ytdlp_stream::YtStream::default();
    let mut protocol = json
        .get("protocol")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let mut ext = json
        .get("ext")
        .and_then(|v| v.as_str())
        .unwrap_or("mp4")
        .to_string();

    if let Some(u) = json.get("url").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
        video_url = Some(u.to_string());
    } else if let Some(req_arr) = json.get("requested_formats").and_then(|f| f.as_array()) {
        for fmt in req_arr {
            let Some(fu) = fmt.get("url").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) else {
                continue;
            };
            let vcodec = fmt.get("vcodec").and_then(|v| v.as_str()).unwrap_or("none");
            let acodec = fmt.get("acodec").and_then(|v| v.as_str()).unwrap_or("none");
            if vcodec != "none" && video_url.is_none() {
                video_url = Some(fu.to_string());
                video = ytdlp_stream_from_json(fmt, fu);
                if let Some(p) = fmt.get("protocol").and_then(|v| v.as_str()) {
                    protocol = p.to_ascii_lowercase();
                }
                if let Some(e) = fmt.get("ext").and_then(|v| v.as_str()) {
                    ext = e.to_string();
                }
            } else if acodec != "none" && vcodec == "none" && audio.is_none() {
                audio = Some(ytdlp_stream_from_json(fmt, fu));
            } else if video_url.is_none() {
                video_url = Some(fu.to_string());
                video = ytdlp_stream_from_json(fmt, fu);
            }
        }
    } else if let Some(last_fmt) = json.get("formats").and_then(|f| f.as_array()).and_then(|a| a.last()) {
        if let Some(u) = last_fmt.get("url").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
            video_url = Some(u.to_string());
        }
        if let Some(p) = last_fmt.get("protocol").and_then(|v| v.as_str()) {
            protocol = p.to_ascii_lowercase();
        }
        if let Some(e) = last_fmt.get("ext").and_then(|v| v.as_str()) {
            ext = e.to_string();
        }
    }

    let resolved_url = video_url
        .ok_or_else(|| EngineError::Message("yt-dlp geçerli medya bağlantısı döndürmedi".into()))?;
    if site::is_ssrf_redirect_blocked(&record.url, &resolved_url) {
        return Err(EngineError::Message(
            "Güvenlik nedeniyle yt-dlp medya adresi engellendi".into(),
        ));
    }
    if let Some(ref au) = audio {
        if site::is_ssrf_redirect_blocked(&record.url, &au.url) {
            return Err(EngineError::Message(
                "Güvenlik nedeniyle yt-dlp ses adresi engellendi".into(),
            ));
        }
    }
    let media_kind = if protocol.contains("m3u8") {
        Some("hls".to_string())
    } else if protocol.contains("dash") {
        Some("dash".to_string())
    } else {
        None
    };
    let title = json.get("title").and_then(|v| v.as_str());
    let filename = title.map(|t| sanitize_filename(&format!("{t}.{ext}")));

    video.url.clone_from(&resolved_url);
    Ok(ResolvedYtDlp {
        url: resolved_url,
        split: audio.map(|audio| (video, audio)),
        filename,
        media_kind,
    })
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
    if site::is_ssrf_redirect_blocked(origin_url, url) {
        return Err(EngineError::Message(
            "Güvenlik nedeniyle medya bildirimi adresi engellendi".into(),
        ));
    }
    let mut headers = base_headers.clone();
    if !site::cookies_may_go(origin_url, url) {
        headers.remove(COOKIE);
        headers.remove(reqwest::header::AUTHORIZATION);
    }
    let resp = tokio::select! {
        _ = control.wait_stopped() => return Ok(String::new()),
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
            _ = control.wait_stopped() => return Ok(String::new()),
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
    hls_key: Option<media::HlsKey>,
    media_seq: u64,
}

async fn fetch_hls_aes128_key(
    client: &Client,
    origin_url: &str,
    key_url: &str,
    base_headers: &HeaderMap,
    read_timeout: Duration,
    key_cache: &mut std::collections::HashMap<String, [u8; 16]>,
) -> Result<[u8; 16], EngineError> {
    if let Some(k) = key_cache.get(key_url) {
        return Ok(*k);
    }
    if site::is_ssrf_redirect_blocked(origin_url, key_url) {
        return Err(EngineError::Message("Güvenlik nedeniyle HLS anahtar adresi engellendi".into()));
    }
    let mut hdrs = base_headers.clone();
    if !site::cookies_may_go(origin_url, key_url) {
        hdrs.remove(COOKIE);
        hdrs.remove(reqwest::header::AUTHORIZATION);
    }
    let resp = tokio::time::timeout(read_timeout, client.get(key_url).headers(hdrs).send())
        .await
        .map_err(|_| EngineError::Message("HLS AES-128 anahtar isteği zaman aşımına uğradı".into()))??;
    if !resp.status().is_success() {
        return Err(EngineError::Message(format!(
            "HLS AES-128 anahtarı alınamadı (HTTP {})",
            resp.status().as_u16()
        )));
    }
    let mut key_buf = Vec::with_capacity(32);
    let mut stream = resp.bytes_stream();
    while let Some(chunk_res) = tokio::time::timeout(read_timeout, stream.next())
        .await
        .map_err(|_| EngineError::Message("HLS AES-128 anahtar okuma zaman aşımına uğradı".into()))?
    {
        let chunk = chunk_res?;
        if key_buf.len().saturating_add(chunk.len()) > 64 {
            return Err(EngineError::Message("Geçersiz HLS AES-128 anahtar uzunluğu".into()));
        }
        key_buf.extend_from_slice(&chunk);
    }
    if key_buf.len() != 16 {
        return Err(EngineError::Message("Geçersiz HLS AES-128 anahtar uzunluğu".into()));
    }
    let mut key = [0u8; 16];
    key.copy_from_slice(&key_buf);
    key_cache.insert(key_url.to_string(), key);
    Ok(key)
}

const MAX_ENCRYPTED_SEGMENT_BYTES: usize = 64 * 1024 * 1024;
const MAX_SUBTITLE_BYTES: usize = 4 * 1024 * 1024;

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
    let mut key_cache: std::collections::HashMap<String, [u8; 16]> = std::collections::HashMap::new();
    let mut speed_meter = SpeedMeter::new();
    let mut shown = ShownSpeed::new();
    let mut last_emit = Instant::now();
    let mut last_db = Instant::now();
    let total_tasks = tasks.len() as u64;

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

        if site::is_ssrf_redirect_blocked(origin_url, &seg.url) {
            return Err(EngineError::Message(
                "Güvenlik nedeniyle medya segment adresi engellendi".into(),
            ));
        }

        let is_aes128 = seg
            .hls_key
            .as_ref()
            .is_some_and(|k| k.method.eq_ignore_ascii_case("AES-128"));
        let tmp_part = PathBuf::from(format!("{}.part", seg_path.to_string_lossy()));

        let mut seg_retry = RetryPolicy::new();
        let encrypted_buf: Option<Vec<u8>> = loop {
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

            let resp_res = tokio::select! {
                _ = control.wait_stopped() => return Ok(out_paths),
                r = tokio::time::timeout(read_timeout, client.get(&seg.url).headers(req_headers).send()) => r
            };
            let resp = match resp_res {
                Ok(Ok(r)) => r,
                Ok(Err(e)) => {
                    if let RetryOutcome::Delay(d) = seg_retry.next_delay(false, None) {
                        tokio::select! {
                            _ = control.wait_stopped() => return Ok(out_paths),
                            _ = tokio::time::sleep(d) => continue,
                        }
                    }
                    return Err(EngineError::from(e));
                }
                Err(_) => {
                    if let RetryOutcome::Delay(d) = seg_retry.next_delay(false, None) {
                        tokio::select! {
                            _ = control.wait_stopped() => return Ok(out_paths),
                            _ = tokio::time::sleep(d) => continue,
                        }
                    }
                    return Err(EngineError::Message("Medya segmenti zaman aşımına uğradı".into()));
                }
            };
            let status = resp.status().as_u16();
            if status != 200 && status != 206 {
                if matches!(status, 429 | 500 | 502 | 503 | 504) {
                    let retry_after = parse_retry_after(resp.headers(), std::time::SystemTime::now());
                    if let RetryOutcome::Delay(d) = seg_retry.next_delay(false, retry_after) {
                        tokio::select! {
                            _ = control.wait_stopped() => return Ok(out_paths),
                            _ = tokio::time::sleep(d) => continue,
                        }
                    }
                }
                return Err(EngineError::Message(format!("Medya segmenti HTTP {status}")));
            }

            let mut seg_buf = Vec::new();
            let mut part_file = if !is_aes128 {
                Some(
                    tokio::fs::File::create(filename::long_path(&tmp_part))
                        .await
                        .map_err(EngineError::from)?,
                )
            } else {
                None
            };
            let mut stream = resp.bytes_stream();
            let mut failed_stream = None;
            loop {
                if control.stopped() {
                    drop(part_file);
                    let _ = std::fs::remove_file(filename::long_path(&tmp_part));
                    return Ok(out_paths);
                }
                let next = tokio::select! {
                    _ = control.wait_stopped() => {
                        drop(part_file);
                        let _ = std::fs::remove_file(filename::long_path(&tmp_part));
                        return Ok(out_paths);
                    },
                    item = tokio::time::timeout(read_timeout, stream.next()) => item
                };
                match next {
                    Ok(Some(Ok(chunk))) => {
                        if !limiters.is_empty() {
                            acquire_chain(limiters, chunk.len()).await;
                        }
                        let len = chunk.len() as u64;
                        if let Some(ref mut pf) = part_file {
                            use tokio::io::AsyncWriteExt;
                            if let Err(e) = pf.write_all(&chunk).await {
                                failed_stream = Some(EngineError::from(e));
                                break;
                            }
                        } else {
                            if seg_buf.len().saturating_add(chunk.len()) > MAX_ENCRYPTED_SEGMENT_BYTES {
                                return Err(EngineError::Message(
                                    "Şifreli HLS segment boyutu sınırı aşıldı".into(),
                                ));
                            }
                            seg_buf.extend_from_slice(&chunk);
                        }
                        *total_downloaded = total_downloaded.saturating_add(len);
                        speed_meter.record(len);

                        if last_emit.elapsed() >= PROGRESS_EMIT_INTERVAL {
                            last_emit = Instant::now();
                            let now = Instant::now();
                            let spd = shown.update(speed_meter.rate(now), now);
                            let done_segs = (idx as u64).max(1);
                            let est_total = total_downloaded
                                .saturating_mul(total_tasks)
                                .checked_div(done_segs)
                                .filter(|t| *t >= *total_downloaded);
                            emit_live(record, *total_downloaded, est_total, "downloading", spd, on_progress);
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
                    Ok(Some(Err(e))) => {
                        failed_stream = Some(EngineError::from(e));
                        break;
                    }
                    Ok(None) => break,
                    Err(_) => {
                        failed_stream = Some(EngineError::Message("Medya segmenti okuma zaman aşımı".into()));
                        break;
                    }
                }
            }
            if let Some(ref mut pf) = part_file {
                use tokio::io::AsyncWriteExt;
                if failed_stream.is_none() {
                    if let Err(e) = pf.flush().await {
                        failed_stream = Some(EngineError::from(e));
                    }
                }
                drop(part_file);
            }
            if let Some(err) = failed_stream {
                let _ = std::fs::remove_file(filename::long_path(&tmp_part));
                if let RetryOutcome::Delay(d) = seg_retry.next_delay(false, None) {
                    tokio::select! {
                        _ = control.wait_stopped() => return Ok(out_paths),
                        _ = tokio::time::sleep(d) => continue,
                    }
                }
                return Err(err);
            }
            break if is_aes128 { Some(seg_buf) } else { None };
        };

        // Decrypt HLS METHOD=AES-128 segment via Windows CNG if encrypted, then atomically rename .part.
        if let Some(buf) = encrypted_buf {
            let key_info = seg.hls_key.as_ref().unwrap();
            let final_buf = if let Some(ref key_url) = key_info.uri {
                let key_bytes = fetch_hls_aes128_key(
                    client,
                    origin_url,
                    key_url,
                    base_headers,
                    read_timeout,
                    &mut key_cache,
                )
                .await?;
                let iv = media::resolve_hls_aes128_iv(key_info.iv.as_deref(), seg.media_seq, 0);
                media::decrypt_hls_aes128_segment(&key_bytes, &iv, &buf)
                    .map_err(|e| EngineError::Message(format!("HLS AES-128 şifre çözme hatası: {e}")))?
            } else {
                return Err(EngineError::Message("HLS AES-128 anahtar URI eksik".into()));
            };
            let p_c = seg_path.clone();
            let tmp_c = tmp_part.clone();
            tokio::task::spawn_blocking(move || -> std::io::Result<()> {
                std::fs::write(filename::long_path(&tmp_c), &final_buf)?;
                std::fs::rename(filename::long_path(&tmp_c), filename::long_path(&p_c))?;
                Ok(())
            })
            .await
            .map_err(|e| EngineError::Message(e.to_string()))??;
        } else {
            let p_c = seg_path.clone();
            let tmp_c = tmp_part.clone();
            tokio::task::spawn_blocking(move || -> std::io::Result<()> {
                std::fs::rename(filename::long_path(&tmp_c), filename::long_path(&p_c))?;
                Ok(())
            })
            .await
            .map_err(|e| EngineError::Message(e.to_string()))??;
        }
        out_paths.push(seg_path);
    }

    Ok(out_paths)
}

/// Streams multiple segment files sequentially into `dst` using a 64 KiB buffer (never loads full segments into RAM).
fn stream_concat_files(parts: &[PathBuf], dst: &Path) -> std::io::Result<u64> {
    use std::io::Write;
    let mut out = std::fs::File::create(filename::long_path(dst))?;
    let mut written = 0u64;
    for p in parts {
        let mut src = std::fs::File::open(filename::long_path(p))?;
        let n = std::io::copy(&mut src, &mut out)?;
        written = written.saturating_add(n);
    }
    out.flush()?;
    Ok(written)
}

/// Downloads and converts attached WebVTT subtitles to UTF-8 BOM `.srt` files next to `output_path`.
async fn save_attached_subtitles(
    client: &Client,
    origin_url: &str,
    base_headers: &HeaderMap,
    record: &DownloadRecord,
    output_path: &Path,
    read_timeout: Duration,
) {
    let Some(raw_json) = record.subtitles_json.as_deref() else {
        return;
    };
    let Ok(subs) = serde_json::from_str::<Vec<mdm_proto::SubtitleTrackDto>>(raw_json) else {
        return;
    };
    let stem = output_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("video");
    let parent = output_path.parent().unwrap_or_else(|| Path::new("."));
    for (idx, sub) in subs.iter().enumerate() {
        let vtt_text = if let Some(ref inline) = sub.vtt {
            if !inline.trim().is_empty() {
                inline.clone()
            } else {
                continue;
            }
        } else if let Some(ref sub_url) = sub.url {
            if site::is_ssrf_redirect_blocked(origin_url, sub_url) {
                continue;
            }
            let mut hdrs = base_headers.clone();
            if !site::cookies_may_go(origin_url, sub_url) {
                hdrs.remove(COOKIE);
                hdrs.remove(reqwest::header::AUTHORIZATION);
            }
            match tokio::time::timeout(read_timeout, client.get(sub_url).headers(hdrs).send()).await {
                Ok(Ok(r)) if r.status().is_success() => {
                    let mut buf = Vec::new();
                    let mut stream = r.bytes_stream();
                    let mut ok = true;
                    while let Ok(Some(chunk_res)) = tokio::time::timeout(read_timeout, stream.next()).await {
                        match chunk_res {
                            Ok(chunk) => {
                                if buf.len().saturating_add(chunk.len()) > MAX_SUBTITLE_BYTES {
                                    ok = false;
                                    break;
                                }
                                buf.extend_from_slice(&chunk);
                            }
                            Err(_) => {
                                ok = false;
                                break;
                            }
                        }
                    }
                    if !ok {
                        continue;
                    }
                    String::from_utf8_lossy(&buf).into_owned()
                }
                _ => continue,
            }
        } else {
            continue;
        };
        let srt_bytes = media::webvtt_to_srt(&vtt_text, 0.0);
        let body = srt_bytes
            .strip_prefix(&[0xEF, 0xBB, 0xBF])
            .unwrap_or(&srt_bytes);
        if body.iter().all(|b| b.is_ascii_whitespace()) {
            continue;
        }
        let fallback_tag = format!("sub{}", idx + 1);
        let raw_lang = if sub.lang.trim().is_empty() {
            fallback_tag.as_str()
        } else {
            sub.lang.trim()
        };
        let lang_tag = sanitize_filename(raw_lang);
        let sub_path = parent.join(format!("{stem}.{lang_tag}.srt"));
        let _ = tokio::task::spawn_blocking(move || {
            let _ = std::fs::write(filename::long_path(&sub_path), srt_bytes);
        })
        .await;
    }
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

    let mut video_tasks = Vec::with_capacity(video_segments.len() + 2);
    let mut last_map_url: Option<String> = None;
    let mut has_fmp4_map = false;
    for (i, s) in video_segments.iter().enumerate() {
        if let Some(ref map) = s.init_map {
            has_fmp4_map = true;
            if last_map_url.as_deref() != Some(map.url.as_str()) {
                video_tasks.push(MediaSegmentTask {
                    url: map.url.clone(),
                    byte_range: map.byte_range.clone(),
                    hls_key: None,
                    media_seq: 0,
                });
                last_map_url = Some(map.url.clone());
            }
        }
        video_tasks.push(MediaSegmentTask {
            url: s.url.clone(),
            byte_range: s.byte_range.clone(),
            hls_key: s.key.clone(),
            media_seq: i as u64,
        });
    }

    let audio_tasks: Option<Vec<MediaSegmentTask>> = audio_segments.map(|segs| {
        let mut tasks = Vec::with_capacity(segs.len() + 2);
        let mut last_amap: Option<String> = None;
        for (i, s) in segs.into_iter().enumerate() {
            if let Some(ref map) = s.init_map {
                if last_amap.as_deref() != Some(map.url.as_str()) {
                    tasks.push(MediaSegmentTask {
                        url: map.url.clone(),
                        byte_range: map.byte_range.clone(),
                        hls_key: None,
                        media_seq: 0,
                    });
                    last_amap = Some(map.url.clone());
                }
            }
            tasks.push(MediaSegmentTask {
                url: s.url,
                byte_range: s.byte_range,
                hls_key: s.key,
                media_seq: i as u64,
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
            if has_fmp4_map {
                // Stream-concatenate fMP4 init + fragments instead of passing headerless .m4s to concat demuxer.
                let v_joined = work_c.join("hls_video_track.mp4");
                if stream_concat_files(&v_c, &v_joined).is_ok() {
                    let a_joined = a_c.as_ref().and_then(|af| {
                        let ap = work_c.join("hls_audio_track.m4a");
                        stream_concat_files(af, &ap).ok().map(|_| ap)
                    });
                    let mut cmd = std::process::Command::new(&ff.path);
                    cmd.args(["-y", "-nostdin", "-i"]).arg(&v_joined);
                    if let Some(ref ap) = a_joined {
                        cmd.arg("-i").arg(ap);
                    }
                    cmd.args(["-c", "copy", "-movflags", "+faststart"]).arg(&out_c);
                    #[cfg(windows)]
                    {
                        use std::os::windows::process::CommandExt;
                        cmd.creation_flags(MEDIA_CREATE_NO_WINDOW);
                    }
                    cmd.status().is_ok_and(|s| s.success() && filename::long_path(&out_c).is_file())
                } else {
                    false
                }
            } else {
                try_run_ffmpeg_concat(&ff.path, &v_c, a_c.as_deref(), &work_c, &out_c).unwrap_or(false)
            }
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

    save_attached_subtitles(&client, &manifest_url, &headers, &record, &final_path, read_timeout).await;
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
                hls_key: None,
                media_seq: 0,
            });
        }
        for s in &rep.segments {
            tasks.push(MediaSegmentTask {
                url: s.url.clone(),
                byte_range: s.byte_range.clone(),
                hls_key: None,
                media_seq: 0,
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
        let video_joined = work_c.join("video_track.mp4");
        let v_bytes = stream_concat_files(&video_files, &video_joined)?;
        let audio_joined = if let Some(ref a_files) = audio_files {
            if !a_files.is_empty() {
                let ap = work_c.join("audio_track.m4a");
                let _ = stream_concat_files(a_files, &ap)?;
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

    save_attached_subtitles(&client, &manifest_url, &headers, &record, &final_path, read_timeout).await;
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
