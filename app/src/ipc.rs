use std::collections::HashMap;
use std::io;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use mdm_proto::{
    parse_request, CapturePayload, CaptureRulesDto, DownloadSummaryDto, IpcReply, IpcRequest,
    RejectReason, MAX_IPC_FRAME,
};
use parking_lot::Mutex;
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::engine::queue::QueueManager;
use crate::engine::DownloadRequest;

pub use mdm_proto::PIPE_NAME;

pub const MAX_REQUEST_IDS: usize = 512;
pub const REQUEST_ID_TTL: Duration = Duration::from_secs(5 * 60);
pub const SAME_CAPTURE_WINDOW: Duration = Duration::from_secs(30);
pub const MAX_PLAYLIST_ENTRIES: usize = 64;
pub const MAX_PLAYLIST_BYTES: usize = 2 * 1024 * 1024;

type PlaylistKey = (Option<i64>, String);

struct PlaylistEntry {
    body: String,
    last_used: u64,
}

#[derive(Default)]
struct PlaylistCacheInner {
    entries: HashMap<PlaylistKey, PlaylistEntry>,
    total_bytes: usize,
    seq: u64,
}

/// Bounded LRU cache for HLS playlists sent ahead of capture via `cachePlaylist`.
#[derive(Default)]
pub struct PlaylistTextCache {
    inner: Mutex<PlaylistCacheInner>,
}

impl PlaylistTextCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn put(&self, tab_id: Option<i64>, url: &str, body: String) -> bool {
        if body.len() > MAX_PLAYLIST_BYTES {
            return false;
        }
        let key = (tab_id, strip_fragment(url));
        let mut inner = self.inner.lock();
        inner.seq = inner.seq.wrapping_add(1);
        let seq = inner.seq;

        if let Some(old) = inner.entries.remove(&key) {
            inner.total_bytes = inner.total_bytes.saturating_sub(old.body.len());
        }

        while inner.entries.len() >= MAX_PLAYLIST_ENTRIES
            || inner.total_bytes.saturating_add(body.len()) > MAX_PLAYLIST_BYTES
        {
            let Some(oldest_key) = inner
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            if let Some(removed) = inner.entries.remove(&oldest_key) {
                inner.total_bytes = inner.total_bytes.saturating_sub(removed.body.len());
            }
        }

        inner.total_bytes = inner.total_bytes.saturating_add(body.len());
        inner.entries.insert(
            key,
            PlaylistEntry {
                body,
                last_used: seq,
            },
        );
        true
    }

    pub fn get(&self, tab_id: Option<i64>, url: &str) -> Option<String> {
        let key = (tab_id, strip_fragment(url));
        let mut inner = self.inner.lock();
        inner.seq = inner.seq.wrapping_add(1);
        let seq = inner.seq;
        let entry = inner.entries.get_mut(&key)?;
        entry.last_used = seq;
        Some(entry.body.clone())
    }

    #[allow(dead_code)]
    pub fn len(&self) -> usize {
        self.inner.lock().entries.len()
    }

    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.inner.lock().entries.is_empty()
    }

    #[allow(dead_code)]
    pub fn total_bytes(&self) -> usize {
        self.inner.lock().total_bytes
    }
}

fn strip_fragment(url: &str) -> String {
    url.split_once('#')
        .map(|(before, _)| before)
        .unwrap_or(url)
        .to_string()
}

#[derive(Default)]
struct CaptureDeduper {
    request_ids: HashMap<String, Instant>,
    recent_urls: HashMap<String, Instant>,
}

impl CaptureDeduper {
    fn check_and_record_request_id_at(&mut self, request_id: &str, now: Instant) -> bool {
        self.request_ids
            .retain(|_, seen| now.saturating_duration_since(*seen) < REQUEST_ID_TTL);
        if self.request_ids.contains_key(request_id) {
            return false;
        }
        while self.request_ids.len() >= MAX_REQUEST_IDS {
            let Some(oldest) = self
                .request_ids
                .iter()
                .min_by_key(|(_, seen)| *seen)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            self.request_ids.remove(&oldest);
        }
        self.request_ids.insert(request_id.to_string(), now);
        true
    }

    fn check_and_record_url_at(&mut self, url: &str, now: Instant) -> bool {
        self.recent_urls
            .retain(|_, seen| now.saturating_duration_since(*seen) < SAME_CAPTURE_WINDOW);
        if self.recent_urls.contains_key(url) {
            return false;
        }
        while self.recent_urls.len() >= MAX_REQUEST_IDS {
            let Some(oldest) = self
                .recent_urls
                .iter()
                .min_by_key(|(_, seen)| *seen)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            self.recent_urls.remove(&oldest);
        }
        self.recent_urls.insert(url.to_string(), now);
        true
    }
}

struct IpcState {
    deduper: Mutex<CaptureDeduper>,
    playlists: Arc<PlaylistTextCache>,
}

impl IpcState {
    fn new(playlists: Arc<PlaylistTextCache>) -> Self {
        Self {
            deduper: Mutex::new(CaptureDeduper::default()),
            playlists,
        }
    }
}

fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

fn is_http_url(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}

fn url_matches_excluded(url: &str, excluded_sites: &[String]) -> bool {
    let Ok(parsed) = url::Url::parse(url) else {
        return false;
    };
    let Some(host_raw) = parsed.host_str() else {
        return false;
    };
    let host = host_raw
        .trim_matches(&['[', ']'][..])
        .to_ascii_lowercase();
    if host.is_empty() {
        return false;
    }

    excluded_sites.iter().any(|pattern| {
        let pat = pattern
            .trim()
            .trim_start_matches("*.")
            .trim_start_matches('.')
            .trim_end_matches('/')
            .to_ascii_lowercase();
        let pat = pat
            .split_once("://")
            .map(|(_, rest)| rest)
            .unwrap_or(&pat);
        let pat = pat.split('/').next().unwrap_or(pat);
        let pat = pat.split(':').next().unwrap_or(pat);
        !pat.is_empty() && (host == pat || host.ends_with(&format!(".{pat}")))
    })
}

fn validate_capture_rules(
    payload: &CapturePayload,
    rules: &CaptureRulesDto,
    now_ms: i64,
) -> Result<(), (RejectReason, &'static str)> {
    if !is_http_url(&payload.url) {
        return Err((RejectReason::UnsupportedUrl, "Desteklenmeyen URL"));
    }
    if let Some(deadline_ms) = payload.deadline_ms {
        if now_ms > deadline_ms {
            return Err((RejectReason::Late, "Yakalama süresi doldu"));
        }
    }
    if !rules.enabled {
        return Err((RejectReason::ExcludedSite, "Tarayıcı yakalama devre dışı"));
    }
    if payload.incognito && !rules.allow_incognito {
        return Err((RejectReason::IncognitoBlocked, "Gizli pencere engellendi"));
    }
    if rules.hold_to_capture && payload.hold_to_capture != Some(true) {
        return Err((RejectReason::HoldRequired, "Tuş basılı tutma gerekli"));
    }
    if url_matches_excluded(&payload.url, &rules.excluded_sites)
        || payload
            .original_url
            .as_deref()
            .is_some_and(|u| url_matches_excluded(u, &rules.excluded_sites))
    {
        return Err((RejectReason::ExcludedSite, "Site hariç tutuldu"));
    }
    if rules.min_size_kb > 0 {
        if let Some(size) = payload.file_size {
            if size < rules.min_size_kb.saturating_mul(1024) {
                return Err((RejectReason::MinSize, "Dosya boyutu eşiğin altında"));
            }
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Default)]
pub struct ExtensionConnectionInfo {
    pub extension_version: Option<String>,
    pub last_seen_unix: Option<i64>,
    pub ping_count: u64,
}

static EXT_STATUS: std::sync::OnceLock<Mutex<ExtensionConnectionInfo>> = std::sync::OnceLock::new();

pub fn extension_connection_info() -> ExtensionConnectionInfo {
    EXT_STATUS
        .get_or_init(|| Mutex::new(ExtensionConnectionInfo::default()))
        .lock()
        .clone()
}

fn record_extension_heartbeat(extension_version: Option<String>) {
    let slot = EXT_STATUS.get_or_init(|| Mutex::new(ExtensionConnectionInfo::default()));
    let mut guard = slot.lock();
    if let Some(v) = extension_version.filter(|s| !s.trim().is_empty()) {
        guard.extension_version = Some(v);
    }
    guard.last_seen_unix = Some(chrono::Utc::now().timestamp());
    guard.ping_count = guard.ping_count.saturating_add(1);
}

fn capture_to_request(payload: CapturePayload, playlists: &PlaylistTextCache) -> DownloadRequest {
    let manifest_body = payload
        .manifest_body
        .or_else(|| playlists.get(payload.tab_id, &payload.url));
    let filename = payload
        .filename
        .map(|f| {
            let repaired = crate::engine::filename::repair_filename_encoding(&f);
            crate::engine::filename::sanitize_filename(&repaired)
        })
        .filter(|f| !f.trim().is_empty());
    DownloadRequest {
        url: payload.url,
        filename,
        cookies: payload.cookies,
        referrer: payload.referrer,
        user_agent: payload.user_agent,
        original_url: payload.original_url,
        final_url: payload.final_url,
        final_url_cookies: payload.final_url_cookies,
        origin: payload.origin,
        authorization: payload.authorization,
        incognito: payload.incognito,
        media_kind: payload.media_kind,
        manifest_body,
        content_type: payload.content_type,
        file_size_hint: payload.file_size,
        queue_id: payload.queue_id,
        category_id: payload.category_id,
        dest_dir: payload.dest_dir,
        custom_headers: payload.custom_headers,
        subtitles: payload.subtitles,
        ..DownloadRequest::default()
    }
}

pub type CapturePromptCallback = Arc<dyn Fn(DownloadRequest) + Send + Sync>;

pub fn spawn_pipe_server(
    manager: Arc<QueueManager>,
    runtime: tokio::runtime::Handle,
    on_show: Arc<dyn Fn() + Send + Sync>,
    on_capture_prompt: Option<CapturePromptCallback>,
) {
    spawn_pipe_server_with_cache(
        manager,
        runtime,
        on_show,
        on_capture_prompt,
        Arc::new(PlaylistTextCache::new()),
    );
}

pub fn spawn_pipe_server_with_cache(
    manager: Arc<QueueManager>,
    runtime: tokio::runtime::Handle,
    on_show: Arc<dyn Fn() + Send + Sync>,
    on_capture_prompt: Option<CapturePromptCallback>,
    playlists: Arc<PlaylistTextCache>,
) {
    let state = Arc::new(IpcState::new(playlists));
    runtime.spawn(async move {
        if let Err(err) = run_pipe_server(manager, on_show, on_capture_prompt, state).await {
            eprintln!("pipe server stopped: {err}");
        }
    });
}

#[cfg(windows)]
struct HandleGuard(windows::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Drop for HandleGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

#[cfg(windows)]
struct SecurityDescriptorGuard(windows::Win32::Security::PSECURITY_DESCRIPTOR);

#[cfg(windows)]
impl Drop for SecurityDescriptorGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = windows::Win32::Foundation::LocalFree(Some(
                    windows::Win32::Foundation::HLOCAL(self.0 .0),
                ));
            }
        }
    }
}

/// Builds a DACL granting access exclusively to the current process user SID (H-6).
#[cfg(windows)]
fn build_current_user_sd() -> io::Result<SecurityDescriptorGuard> {
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Foundation::{LocalFree, HANDLE, HLOCAL};
    use windows::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
        SDDL_REVISION_1,
    };
    use windows::Win32::Security::{
        GetTokenInformation, TokenUser, PSECURITY_DESCRIPTOR, TOKEN_QUERY, TOKEN_USER,
    };
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)
            .map_err(|e| io::Error::other(e.to_string()))?;
        let _token_guard = HandleGuard(token);

        let mut needed = 0u32;
        let _ = GetTokenInformation(token, TokenUser, None, 0, &mut needed);
        if needed == 0 {
            return Err(io::Error::other("GetTokenInformation returned zero length"));
        }

        let words = (needed as usize).div_ceil(std::mem::size_of::<usize>());
        let mut buf = vec![0usize; words];
        GetTokenInformation(
            token,
            TokenUser,
            Some(buf.as_mut_ptr() as *mut core::ffi::c_void),
            (buf.len() * std::mem::size_of::<usize>()) as u32,
            &mut needed,
        )
        .map_err(|e| io::Error::other(e.to_string()))?;

        let token_user = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut sid_pwstr = PWSTR::null();
        ConvertSidToStringSidW(token_user.User.Sid, &mut sid_pwstr)
            .map_err(|e| io::Error::other(e.to_string()))?;

        let sid_result = sid_pwstr
            .to_string()
            .map_err(|e| io::Error::other(e.to_string()));
        let _ = LocalFree(Some(HLOCAL(sid_pwstr.0 as *mut core::ffi::c_void)));
        let sid_string = sid_result?;

        let sddl = format!("D:(A;;GA;;;{sid_string})");
        let sddl_wide: Vec<u16> = sddl.encode_utf16().chain(std::iter::once(0)).collect();

        let mut sd = PSECURITY_DESCRIPTOR::default();
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(sddl_wide.as_ptr()),
            SDDL_REVISION_1,
            &mut sd,
            None,
        )
        .map_err(|e| io::Error::other(e.to_string()))?;

        if sd.is_invalid() {
            return Err(io::Error::other("invalid security descriptor"));
        }
        Ok(SecurityDescriptorGuard(sd))
    }
}

#[cfg(windows)]
fn create_pipe_instance(
    first: bool,
) -> io::Result<tokio::net::windows::named_pipe::NamedPipeServer> {
    use tokio::net::windows::named_pipe::ServerOptions;
    use windows::core::BOOL;
    use windows::Win32::Security::SECURITY_ATTRIBUTES;

    let sd = build_current_user_sd()?;
    let mut sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.0 .0,
        bInheritHandle: BOOL(0),
    };
    unsafe {
        ServerOptions::new()
            .first_pipe_instance(first)
            .reject_remote_clients(true)
            .create_with_security_attributes_raw(
                PIPE_NAME,
                &mut sa as *mut _ as *mut core::ffi::c_void,
            )
    }
}

#[cfg(windows)]
async fn run_pipe_server(
    manager: Arc<QueueManager>,
    on_show: Arc<dyn Fn() + Send + Sync>,
    on_capture_prompt: Option<CapturePromptCallback>,
    state: Arc<IpcState>,
) -> io::Result<()> {
    const MAX_CONCURRENT_PIPE_CLIENTS: usize = 64;
    let sem = Arc::new(tokio::sync::Semaphore::new(MAX_CONCURRENT_PIPE_CLIENTS));
    // Pre-create the next instance before spawning client handling to eliminate ERROR_PIPE_BUSY gaps.
    let mut server = create_pipe_instance(true)?;
    loop {
        server.connect().await?;
        let next_server = create_pipe_instance(false)?;
        let current = std::mem::replace(&mut server, next_server);
        let Ok(permit) = sem.clone().try_acquire_owned() else {
            drop(current);
            continue;
        };
        let manager = manager.clone();
        let on_show = on_show.clone();
        let on_capture_prompt = on_capture_prompt.clone();
        let state = state.clone();
        tokio::spawn(async move {
            let _permit = permit;
            if let Err(err) =
                handle_client(current, manager, on_show, on_capture_prompt, state).await
            {
                eprintln!("pipe client error: {err}");
            }
        });
    }
}

#[cfg(not(windows))]
async fn run_pipe_server(
    _manager: Arc<QueueManager>,
    _on_show: Arc<dyn Fn() + Send + Sync>,
    _on_capture_prompt: Option<CapturePromptCallback>,
    _state: Arc<IpcState>,
) -> io::Result<()> {
    Ok(())
}

#[cfg(windows)]
async fn handle_client(
    mut server: tokio::net::windows::named_pipe::NamedPipeServer,
    manager: Arc<QueueManager>,
    on_show: Arc<dyn Fn() + Send + Sync>,
    on_capture_prompt: Option<CapturePromptCallback>,
    state: Arc<IpcState>,
) -> io::Result<()> {
    const IPC_IO_TIMEOUT: Duration = Duration::from_secs(5);
    let payload = tokio::time::timeout(IPC_IO_TIMEOUT, read_frame(&mut server))
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "ipc read timeout"))??;
    let req_id = serde_json::from_slice::<Value>(&payload)
        .ok()
        .and_then(|v| v.get("requestId").and_then(Value::as_str).map(str::to_string));

    let reply = process_payload(&manager, &payload, &on_show, &on_capture_prompt, &state).await;
    let mut reply_val = serde_json::to_value(&reply)
        .unwrap_or_else(|_| serde_json::json!({ "ok": false, "accepted": false }));
    if let (Some(id), Some(obj)) = (req_id, reply_val.as_object_mut()) {
        obj.entry("requestId".to_string())
            .or_insert_with(|| Value::String(id));
    }

    let bytes = serde_json::to_vec(&reply_val)
        .unwrap_or_else(|_| br#"{"ok":false,"accepted":false}"#.to_vec());
    tokio::time::timeout(IPC_IO_TIMEOUT, write_frame(&mut server, &bytes))
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "ipc write timeout"))??;
    let _ = tokio::time::timeout(IPC_IO_TIMEOUT, server.flush()).await;
    Ok(())
}

async fn process_payload(
    manager: &Arc<QueueManager>,
    payload: &[u8],
    on_show: &Arc<dyn Fn() + Send + Sync>,
    on_capture_prompt: &Option<CapturePromptCallback>,
    state: &Arc<IpcState>,
) -> IpcReply {
    let request = match parse_request(payload) {
        Ok(req) => req,
        Err(_) => {
            return IpcReply::err_with_reason(RejectReason::InvalidMessage, "Geçersiz mesaj");
        }
    };

    match request {
        IpcRequest::Ping => {
            record_extension_heartbeat(None);
            let mut rules = manager.capture_rules();
            rules.language = Some(
                crate::i18n::resolve_lang(&manager.settings.lock().language)
                    .as_code()
                    .to_string(),
            );
            IpcReply::ok_ping(Some(env!("CARGO_PKG_VERSION").to_string()), Some(rules))
        }
        IpcRequest::Hello {
            extension_version, ..
        } => {
            record_extension_heartbeat(extension_version);
            let mut rules = manager.capture_rules();
            rules.language = Some(
                crate::i18n::resolve_lang(&manager.settings.lock().language)
                    .as_code()
                    .to_string(),
            );
            IpcReply::ok_ping(Some(env!("CARGO_PKG_VERSION").to_string()), Some(rules))
        }
        IpcRequest::Show => {
            on_show();
            IpcReply::ok_accepted(None)
        }
        IpcRequest::CachePlaylist { tab_id, url, body } => {
            if !is_http_url(&url) {
                return IpcReply::rejected(RejectReason::UnsupportedUrl, "Desteklenmeyen URL");
            }
            if state.playlists.put(tab_id, &url, body) {
                IpcReply::ok_accepted(None)
            } else {
                IpcReply::rejected(
                    RejectReason::PayloadTooLarge,
                    "Playlist boyut sınırı aşıldı",
                )
            }
        }
        IpcRequest::CliAdd(capture) => {
            let capture = *capture;
            if !is_http_url(&capture.url) {
                return IpcReply::rejected(RejectReason::UnsupportedUrl, "Desteklenmeyen URL");
            }
            let mut req = capture_to_request(capture, &state.playlists);
            // Browser captures must obey app download/category rules rather than caller-supplied paths.
            req.dest_dir = None;
            match manager.enqueue_fast(req).await {
                Ok(view) => IpcReply::ok_accepted(Some(view.id)),
                Err(err) => IpcReply::err(err.to_string()),
            }
        }
        IpcRequest::ListDownloads { limit } => {
            let cap = limit.unwrap_or(20).clamp(1, 50);
            let (dl_cnt, _q_cnt, total_speed) = manager.active_summary();
            let lang = crate::i18n::resolve_lang(&manager.settings.lock().language);
            let list = manager
                .snapshot()
                .unwrap_or_default()
                .into_iter()
                .take(cap)
                .map(|v| DownloadSummaryDto {
                    id: v.id,
                    filename: v.filename,
                    status: v.status,
                    downloaded: v.downloaded,
                    total_size: v.total_size,
                    speed_bps: v.speed_bps,
                    eta_secs: v.eta_secs,
                    error: v
                        .error
                        .map(|e| crate::engine::errors::describe_error_text_lang(&e, lang).title),
                })
                .collect();
            IpcReply::ok_downloads(list, dl_cnt, total_speed)
        }
        IpcRequest::DownloadAction { id, action } => {
            let res = match action.trim().to_ascii_lowercase().as_str() {
                "pause" => manager.pause(&id).await,
                "resume" | "retry" => manager.resume(&id).await,
                "cancel" => manager.cancel(&id).await,
                "pauseall" | "pause_all" => manager.pause_all().await,
                "resumeall" | "resume_all" => manager.resume_all().await,
                "open" => {
                    if let Ok(Some(rec)) = manager.store.lock().get_download(&id) {
                        if rec.status == "completed" {
                            if crate::platform::is_executable_extension(&rec.dest_path) {
                                return IpcReply::rejected(
                                    RejectReason::InvalidMessage,
                                    "Çalıştırılabilir dosyalar uygulama içinden onaylanarak açılmalıdır",
                                );
                            }
                            crate::platform::open_path(&rec.dest_path);
                        }
                    }
                    Ok(())
                }
                "reveal" => {
                    if let Ok(Some(rec)) = manager.store.lock().get_download(&id) {
                        crate::platform::reveal_path(&rec.dest_path);
                    }
                    Ok(())
                }
                _ => return IpcReply::err_with_reason(RejectReason::InvalidMessage, "Unknown action"),
            };
            match res {
                Ok(()) => IpcReply::ok_accepted(Some(id)),
                Err(err) => IpcReply::err(err.to_string()),
            }
        }
        IpcRequest::UpdateRules(rules) => {
            let mut next = manager.settings.lock().clone();
            next.capture_enabled = rules.enabled;
            next.min_capture_size_kb = rules.min_size_kb;
            next.hold_to_capture = rules.hold_to_capture;
            next.allow_incognito_capture = rules.allow_incognito;
            next.excluded_sites = rules
                .excluded_sites
                .into_iter()
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty())
                .collect();
            if let Some(lang) = rules.language.as_deref() {
                if matches!(lang, "tr" | "en" | "system") {
                    next.language = lang.to_string();
                }
            }
            match manager.update_settings(next) {
                Ok(_) => {
                    manager.emit_snapshot();
                    let mut updated = manager.capture_rules();
                    updated.language = Some(
                        crate::i18n::resolve_lang(&manager.settings.lock().language)
                            .as_code()
                            .to_string(),
                    );
                    IpcReply::ok_ping(Some(env!("CARGO_PKG_VERSION").to_string()), Some(updated))
                }
                Err(err) => IpcReply::err(err.to_string()),
            }
        }
        IpcRequest::Capture(capture) => {
            let capture = *capture;
            let rules = manager.capture_rules();
            let now_ms = now_unix_ms();
            let now_inst = Instant::now();

            if let Some(req_id) = capture.request_id.as_deref() {
                if !state
                    .deduper
                    .lock()
                    .check_and_record_request_id_at(req_id, now_inst)
                {
                    return IpcReply::rejected(RejectReason::Duplicate, "Yinelenen istek");
                }
            }

            if let Err((reason, msg)) = validate_capture_rules(&capture, &rules, now_ms) {
                return IpcReply::rejected(reason, msg);
            }

            let confirm_capture = manager.settings.lock().confirm_browser_capture;
            if !state
                .deduper
                .lock()
                .check_and_record_url_at(&capture.url, now_inst)
            {
                if !confirm_capture {
                    on_show();
                }
                return IpcReply::rejected(RejectReason::Duplicate, "Aynı indirme zaten eklendi");
            }

            let mut req = capture_to_request(capture, &state.playlists);
            // Browser captures must obey app download/category rules rather than caller-supplied paths.
            req.dest_dir = None;
            if confirm_capture {
                if let Some(cb) = on_capture_prompt.as_ref() {
                    cb(req);
                    return IpcReply::ok_accepted(None);
                }
            }
            match manager.enqueue_fast(req).await {
                Ok(view) => IpcReply::ok_accepted(Some(view.id)),
                Err(err) => IpcReply::err(err.to_string()),
            }
        }
        IpcRequest::CaptureBatch { request_id, items } => {
            let now_ms = now_unix_ms();
            let now_inst = Instant::now();
            if let Some(req_id) = request_id.as_deref() {
                if !state
                    .deduper
                    .lock()
                    .check_and_record_request_id_at(req_id, now_inst)
                {
                    return IpcReply::rejected(RejectReason::Duplicate, "Yinelenen toplu istek");
                }
            }

            let rules = manager.capture_rules();
            let total_items = items.len();
            let reqs: Vec<DownloadRequest> = items
                .into_iter()
                .filter(|item| validate_capture_rules(item, &rules, now_ms).is_ok())
                .map(|mut item| {
                    item.dest_dir = None;
                    capture_to_request(item, &state.playlists)
                })
                .collect();
            let rejected = total_items.saturating_sub(reqs.len());

            if reqs.is_empty() {
                let mut reply = IpcReply::rejected(
                    RejectReason::UnsupportedUrl,
                    "Kabul edilen indirme yok",
                );
                reply.accepted_count = Some(0);
                reply.rejected_count = Some(rejected);
                return reply;
            }

            match manager.enqueue_batch(reqs).await {
                Ok(views) => IpcReply::ok_batch(views.len(), total_items.saturating_sub(views.len())),
                Err(err) => IpcReply::err(err.to_string()),
            }
        }
    }
}

pub async fn read_frame<R: AsyncReadExt + Unpin>(reader: &mut R) -> io::Result<Vec<u8>> {
    let mut len_buf = [0u8; 4];
    reader.read_exact(&mut len_buf).await?;
    let len = u32::from_le_bytes(len_buf);
    if len == 0 || (len as u64) > (MAX_IPC_FRAME as u64) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid frame length",
        ));
    }
    let expected = len as usize;
    let mut payload = Vec::with_capacity(expected.min(64 * 1024));
    reader.take(expected as u64).read_to_end(&mut payload).await?;
    if payload.len() != expected {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "truncated ipc frame",
        ));
    }
    Ok(payload)
}

pub async fn write_frame<W: AsyncWriteExt + Unpin>(
    writer: &mut W,
    payload: &[u8],
) -> io::Result<()> {
    if payload.is_empty() || payload.len() > MAX_IPC_FRAME || payload.len() > u32::MAX as usize {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid outgoing frame length",
        ));
    }
    let len = (payload.len() as u32).to_le_bytes();
    writer.write_all(&len).await?;
    writer.write_all(payload).await?;
    Ok(())
}

#[allow(dead_code)]
pub fn parse_json(payload: &[u8]) -> Option<Value> {
    serde_json::from_slice(payload).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn default_rules() -> CaptureRulesDto {
        CaptureRulesDto {
            enabled: true,
            min_size_kb: 0,
            hold_to_capture: false,
            excluded_sites: vec![],
            allow_incognito: false,
            language: Some("system".into()),
        }
    }

    #[test]
    fn validate_capture_rules_checks_deadline_size_incognito_hold_and_exclusions() {
        let mut payload = CapturePayload {
            url: "https://sub.example.com/file.zip".to_string(),
            ..Default::default()
        };
        let mut rules = default_rules();

        assert!(validate_capture_rules(&payload, &rules, 1000).is_ok());

        payload.url = "ftp://example.com/file.zip".to_string();
        assert_eq!(
            validate_capture_rules(&payload, &rules, 1000).unwrap_err().0,
            RejectReason::UnsupportedUrl
        );
        payload.url = "https://sub.example.com/file.zip".to_string();

        payload.deadline_ms = Some(999);
        assert_eq!(
            validate_capture_rules(&payload, &rules, 1000).unwrap_err().0,
            RejectReason::Late
        );
        payload.deadline_ms = Some(1500);
        assert!(validate_capture_rules(&payload, &rules, 1000).is_ok());

        payload.incognito = true;
        assert_eq!(
            validate_capture_rules(&payload, &rules, 1000).unwrap_err().0,
            RejectReason::IncognitoBlocked
        );
        rules.allow_incognito = true;
        assert!(validate_capture_rules(&payload, &rules, 1000).is_ok());

        rules.hold_to_capture = true;
        assert_eq!(
            validate_capture_rules(&payload, &rules, 1000).unwrap_err().0,
            RejectReason::HoldRequired
        );
        payload.hold_to_capture = Some(true);
        assert!(validate_capture_rules(&payload, &rules, 1000).is_ok());

        rules.excluded_sites = vec!["*.example.com".to_string()];
        assert_eq!(
            validate_capture_rules(&payload, &rules, 1000).unwrap_err().0,
            RejectReason::ExcludedSite
        );
        payload.url = "https://notexample.com/file.zip".to_string();
        assert!(validate_capture_rules(&payload, &rules, 1000).is_ok());

        rules.min_size_kb = 100;
        payload.file_size = Some(50 * 1024);
        assert_eq!(
            validate_capture_rules(&payload, &rules, 1000).unwrap_err().0,
            RejectReason::MinSize
        );
        payload.file_size = Some(100 * 1024);
        assert!(validate_capture_rules(&payload, &rules, 1000).is_ok());
    }

    #[test]
    fn deduper_enforces_request_id_and_url_windows() {
        let mut deduper = CaptureDeduper::default();
        let t0 = Instant::now();

        assert!(deduper.check_and_record_request_id_at("req-1", t0));
        assert!(!deduper.check_and_record_request_id_at("req-1", t0 + Duration::from_secs(60)));
        assert!(deduper.check_and_record_request_id_at("req-1", t0 + REQUEST_ID_TTL));

        assert!(deduper.check_and_record_url_at("https://example.com/a.zip", t0));
        assert!(!deduper.check_and_record_url_at(
            "https://example.com/a.zip",
            t0 + Duration::from_secs(10)
        ));
        assert!(deduper.check_and_record_url_at(
            "https://example.com/a.zip",
            t0 + SAME_CAPTURE_WINDOW
        ));
    }

    #[test]
    fn playlist_cache_strips_fragments_and_enforces_bounds() {
        let cache = PlaylistTextCache::new();
        assert!(cache.put(Some(1), "https://cdn/master.m3u8#t=10", "#EXTM3U".to_string()));
        assert_eq!(
            cache.get(Some(1), "https://cdn/master.m3u8#other").as_deref(),
            Some("#EXTM3U")
        );

        let oversized = "x".repeat(MAX_PLAYLIST_BYTES + 1);
        assert!(!cache.put(Some(1), "https://cdn/big.m3u8", oversized));

        for i in 0..(MAX_PLAYLIST_ENTRIES + 5) {
            assert!(cache.put(
                Some(2),
                &format!("https://cdn/p{i}.m3u8"),
                format!("#EXTM3U-{i}")
            ));
        }
        assert!(cache.len() <= MAX_PLAYLIST_ENTRIES);
        assert!(cache.total_bytes() <= MAX_PLAYLIST_BYTES);
        assert!(cache.get(Some(2), "https://cdn/p0.m3u8").is_none());
    }

    #[tokio::test]
    async fn read_frame_rejects_zero_and_over_4mib() {
        let mut zero = Cursor::new(0u32.to_le_bytes().to_vec());
        assert_eq!(
            read_frame(&mut zero).await.unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );

        let over = (MAX_IPC_FRAME as u32) + 1;
        let mut big = Cursor::new(over.to_le_bytes().to_vec());
        assert_eq!(
            read_frame(&mut big).await.unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );

        let mut buf = Vec::new();
        write_frame(&mut buf, br#"{"type":"ping"}"#).await.unwrap();
        let mut cursor = Cursor::new(buf);
        assert_eq!(read_frame(&mut cursor).await.unwrap(), br#"{"type":"ping"}"#);
    }

    #[test]
    fn ping_reply_contains_no_paths() {
        let reply = IpcReply::ok_ping(Some("0.1.0".to_string()), Some(default_rules()));
        let text = serde_json::to_string(&reply).unwrap();
        assert!(!text.contains("dataDir"));
        assert!(!text.contains("C:\\"));
        assert!(parse_request(br#"{"type":"ping"}"#).is_ok());
    }
}
