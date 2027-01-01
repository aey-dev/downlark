use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use reqwest::Client;
use tokio::sync::Notify;
use tokio::task::JoinHandle;

use super::auth::SensitiveHeaders;
use super::batch::{
    expand_wildcard, parse_curl, parse_url_list, pick_category, sanitize_imported_settings_json,
    CategoryRule,
};
use super::checksum::{verify_file_streaming, ChecksumOutcome, ExpectedChecksum};
use super::limiter::{GcraLimiter, SpeedLimitMode};
use super::persist::{
    CategoryRecord, DownloadRecord, QueueItemRecord, QueueRecord, ScheduleRecord, Store,
};
use super::refresh::probe_refreshed_url;
use super::retry::HostLimits;
use super::scheduler::{next_event, PowerAction, ScheduleEntry, ScheduleKind, ScheduledEventKind};
use super::writer::{is_removable_drive, MemoryBudget, DEFAULT_MEMORY_BUDGET};
use super::{
    build_headers, filename, http_client_with_opts, prepare_record_with_dir, probe,
    run_download_with_ctx, views_from_store, DownloadRequest, DownloadView, EngineError,
    JobControl, RunContext, Settings,
};

const HANDLE_STOP_TIMEOUT: Duration = Duration::from_secs(5);
const POWER_COUNTDOWN_SECS: u64 = 30;
const SHAKE_DEBOUNCE: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueMoveOp {
    Top,
    Up,
    Down,
    Bottom,
}

struct ActiveJob {
    control: Arc<JobControl>,
    handle: JoinHandle<()>,
    serial: u64,
}

/// Waiting times between automatic retries, as multiples of the base delay (15 s).
const AUTO_RETRY_STEPS: [u32; 5] = [1, 2, 4, 8, 20];
const AUTO_RETRY_BASE: Duration = Duration::from_secs(15);
/// Retries without any new byte before giving up (about five hours).
const AUTO_RETRY_LIMIT: u32 = 60;

struct AutoRetry {
    attempt: u32,
    downloaded: u64,
    serial: u64,
    waiting: bool,
}

type BoolHook = Arc<dyn Fn(bool) + Send + Sync>;
type IdleHook = Arc<dyn Fn() -> bool + Send + Sync>;
type PowerHook = Arc<dyn Fn(&str, bool) + Send + Sync>;
type MediaHintMap = HashMap<String, (Option<String>, Option<String>)>;

/// Resolves a category/request folder against `base_dir` (`download_dir`).
/// Empty folders return `base_dir`; absolute paths are preserved; relative paths
/// like `"Videos"` are joined cleanly under `base_dir`.
pub fn resolve_folder_against(base_dir: &str, folder: &str) -> String {
    let trimmed = folder.trim();
    if trimmed.is_empty() {
        return base_dir.to_string();
    }
    let p = Path::new(trimmed);
    if p.is_absolute() {
        trimmed.to_string()
    } else {
        Path::new(base_dir).join(p).to_string_lossy().into_owned()
    }
}

pub struct QueueManager {
    pub store: Arc<Mutex<Store>>,
    pub settings: Arc<Mutex<Settings>>,
    jobs: Mutex<HashMap<String, ActiveJob>>,
    pub speeds: Mutex<HashMap<String, (u64, Option<u64>)>>,
    /// `(downloaded, total)` of running jobs; the store only has 2.5 s checkpoints.
    live_progress: Mutex<HashMap<String, (u64, Option<u64>)>>,
    client: Mutex<Client>,
    global_limiter: Arc<GcraLimiter>,
    queue_limiters: Mutex<HashMap<String, Arc<GcraLimiter>>>,
    job_limiters: Mutex<HashMap<String, Arc<GcraLimiter>>>,
    memory_budget: Arc<MemoryBudget>,
    host_limits: Arc<Mutex<HostLimits>>,
    sensitive_headers: Arc<SensitiveHeaders>,
    media_hints: Mutex<MediaHintMap>,
    serial_counter: AtomicU64,
    active_downloading: AtomicUsize,
    active_queued: AtomicUsize,
    total_speed_bps: AtomicU64,
    notify: Arc<dyn Fn() + Send + Sync>,
    on_complete: Arc<dyn Fn(DownloadView) + Send + Sync>,
    keep_awake_hook: Mutex<Option<BoolHook>>,
    idle_check_hook: Mutex<Option<IdleHook>>,
    power_action_hook: Mutex<Option<PowerHook>>,
    clipboard_flag: Mutex<Option<Arc<AtomicBool>>>,
    scheduler_notify: Arc<Notify>,
    scheduler_started: AtomicBool,
    busy_monitor_started: AtomicBool,
    busy_monitor_notify: Arc<Notify>,
    pending_power: Arc<Mutex<Option<(String, u64)>>>,
    shake_pending: Arc<AtomicBool>,
    auto_retries: Mutex<HashMap<String, AutoRetry>>,
    auto_retry_base: Mutex<Duration>,
    runtime: tokio::runtime::Handle,
    /// Browsers the extension said hello from.
    pub(crate) extension_link: Mutex<crate::ext_status::Link>,
}

impl QueueManager {
    pub fn new(
        store: Store,
        settings: Settings,
        runtime: tokio::runtime::Handle,
        notify: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<Arc<Self>, EngineError> {
        Self::with_complete_hook(store, settings, runtime, notify, Arc::new(|_| {}))
    }

    pub fn with_complete_hook(
        store: Store,
        settings: Settings,
        runtime: tokio::runtime::Handle,
        notify: Arc<dyn Fn() + Send + Sync>,
        on_complete: Arc<dyn Fn(DownloadView) + Send + Sync>,
    ) -> Result<Arc<Self>, EngineError> {
        let clamped = settings.clamped();
        let proxy = if clamped.proxy_url.trim().is_empty() {
            None
        } else {
            Some(clamped.proxy_url.as_str())
        };
        let client = http_client_with_opts(
            clamped.http1_only,
            proxy,
            Duration::from_secs(clamped.read_timeout_secs),
        )?;
        let budget_bytes = (clamped.memory_budget_mb.clamp(4, 256) as usize) * 1024 * 1024;
        let mode = parse_speed_mode(&clamped.speed_limit_mode);
        let init_rate = mode.effective_rate_bps(clamped.speed_limit_bps, true);

        let mut host_limits = HostLimits::new();
        if let Ok(saved_limits) = store.list_host_limits() {
            host_limits.import_records(
                saved_limits
                    .into_iter()
                    .map(|r| super::retry::HostLimitRecord {
                        host: r.host,
                        max_connections: r.max_connections,
                        few_requests: r.few_requests,
                        updated_at: r.updated_at,
                    })
                    .collect(),
            );
        }

        let mut queue_limiters = HashMap::new();
        if let Ok(saved_queues) = store.list_queues() {
            for q in saved_queues {
                if q.speed_limit_bps > 0 {
                    queue_limiters.insert(q.id, GcraLimiter::new(q.speed_limit_bps));
                }
            }
        }
        let mut job_limiters = HashMap::new();
        if let Ok(saved_dls) = store.list_downloads() {
            for d in saved_dls {
                if d.speed_limit_bps > 0 {
                    job_limiters.insert(d.id, GcraLimiter::new(d.speed_limit_bps));
                }
            }
        }

        let extension_link = Mutex::new(crate::ext_status::Link::from_saved(
            store
                .load_all_settings_map()
                .ok()
                .as_ref()
                .and_then(|map| map.get(crate::ext_status::STATE_KEY))
                .map(String::as_str),
        ));

        let mgr = Arc::new(Self {
            extension_link,
            store: Arc::new(Mutex::new(store)),
            settings: Arc::new(Mutex::new(clamped)),
            jobs: Mutex::new(HashMap::new()),
            speeds: Mutex::new(HashMap::new()),
            live_progress: Mutex::new(HashMap::new()),
            client: Mutex::new(client),
            global_limiter: GcraLimiter::new(init_rate),
            queue_limiters: Mutex::new(queue_limiters),
            job_limiters: Mutex::new(job_limiters),
            memory_budget: MemoryBudget::new(budget_bytes.max(DEFAULT_MEMORY_BUDGET.min(budget_bytes))),
            host_limits: Arc::new(Mutex::new(host_limits)),
            sensitive_headers: Arc::new(SensitiveHeaders::new()),
            media_hints: Mutex::new(HashMap::new()),
            serial_counter: AtomicU64::new(1),
            active_downloading: AtomicUsize::new(0),
            active_queued: AtomicUsize::new(0),
            total_speed_bps: AtomicU64::new(0),
            notify,
            on_complete,
            keep_awake_hook: Mutex::new(None),
            idle_check_hook: Mutex::new(None),
            power_action_hook: Mutex::new(None),
            clipboard_flag: Mutex::new(None),
            scheduler_notify: Arc::new(Notify::new()),
            scheduler_started: AtomicBool::new(false),
            busy_monitor_started: AtomicBool::new(false),
            busy_monitor_notify: Arc::new(Notify::new()),
            pending_power: Arc::new(Mutex::new(None)),
            shake_pending: Arc::new(AtomicBool::new(false)),
            auto_retries: Mutex::new(HashMap::new()),
            auto_retry_base: Mutex::new(AUTO_RETRY_BASE),
            runtime,
        });
        mgr.refresh_summary_counters();
        Ok(mgr)
    }

    pub fn spawn<F>(&self, future: F)
    where
        F: std::future::Future<Output = ()> + Send + 'static,
    {
        self.runtime.spawn(future);
    }

    /// Lock-free summary for tray tooltip without touching SQLite (H-14).
    pub fn active_summary(&self) -> (usize, usize, u64) {
        (
            self.active_downloading.load(Ordering::Relaxed),
            self.active_queued.load(Ordering::Relaxed),
            self.total_speed_bps.load(Ordering::Relaxed),
        )
    }

    pub fn set_keep_awake_hook(&self, hook: BoolHook) {
        *self.keep_awake_hook.lock() = Some(hook);
    }

    pub fn set_idle_check_hook(&self, hook: IdleHook) {
        *self.idle_check_hook.lock() = Some(hook);
    }

    pub fn set_power_action_hook(&self, hook: PowerHook) {
        *self.power_action_hook.lock() = Some(hook);
    }

    pub fn set_clipboard_flag(&self, flag: Arc<AtomicBool>) {
        *self.clipboard_flag.lock() = Some(flag);
    }

    pub fn resolve_settings_proxy(&self) -> String {
        self.settings.lock().proxy_url.clone()
    }

    pub fn capture_rules(&self) -> mdm_proto::CaptureRulesDto {
        let s = self.settings.lock();
        mdm_proto::CaptureRulesDto {
            enabled: s.capture_enabled,
            min_size_kb: s.min_capture_size_kb,
            hold_to_capture: s.hold_to_capture,
            excluded_sites: s.excluded_sites.clone(),
            allow_incognito: s.allow_incognito_capture,
            language: Some(s.language.clone()),
        }
    }

    pub fn snapshot(&self) -> Result<Vec<DownloadView>, EngineError> {
        let store = self.store.lock();
        let mut views = views_from_store(&store)?;
        drop(store);
        {
            let retries = self.auto_retries.lock();
            for view in views.iter_mut().filter(|v| v.status == "error") {
                view.auto_retry = retries.get(&view.id).is_some_and(|r| r.waiting);
            }
        }
        for view in &mut views {
            self.overlay_live(view);
        }
        Ok(views)
    }

    /// One record with live progress, without reading the whole list.
    pub fn download_view(&self, id: &str) -> Option<DownloadView> {
        let record = self.store.lock().get_download(id).ok().flatten()?;
        let mut view = record.to_view(0, None);
        if view.status == "error" {
            view.auto_retry = self.auto_retries.lock().get(id).is_some_and(|r| r.waiting);
        }
        self.overlay_live(&mut view);
        Some(view)
    }

    fn overlay_live(&self, view: &mut DownloadView) {
        let speed = self.speeds.lock().get(&view.id).copied();
        if let Some((speed, eta)) = speed {
            view.speed_bps = speed;
            view.eta_secs = eta;
            view.total_speed_ready = true;
        }
        if view.status == "downloading" {
            let live = self.live_progress.lock().get(&view.id).copied();
            if let Some((downloaded, total)) = live {
                view.downloaded = downloaded;
                view.total_size = view.total_size.or(total);
            }
        }
    }

    /// Returns a live snapshot of segment progress if the download is currently active,
    /// falling back to persisted SQLite segments when idle/paused/completed.
    pub fn segments_snapshot(&self, id: &str) -> Vec<super::persist::SegmentRecord> {
        let ctrl = self.jobs.lock().get(id).map(|j| j.control.clone());
        if let Some(control) = ctrl {
            let table = control.segment_table.lock().clone();
            if let Some(t) = table {
                return t.snapshot_records(id);
            }
        }
        self.store.lock().segments(id).unwrap_or_default()
    }

    pub fn emit_snapshot(&self) {
        (self.notify)();
    }

    fn refresh_summary_counters(&self) {
        let (dl, q) = {
            let store = self.store.lock();
            (
                store.count_status("downloading").unwrap_or(0) as usize,
                store.count_status("queued").unwrap_or(0) as usize,
            )
        };
        let active_jobs = self.jobs.lock().len();
        self.active_downloading.store(dl.max(active_jobs), Ordering::Relaxed);
        self.active_queued.store(q, Ordering::Relaxed);
        let spd: u64 = self.speeds.lock().values().map(|(s, _)| *s).sum();
        self.total_speed_bps.store(spd, Ordering::Relaxed);

        let keep = self.settings.lock().keep_awake && active_jobs > 0;
        if let Some(hook) = self.keep_awake_hook.lock().as_ref() {
            hook(keep);
        }
    }

    /// Probes synchronously then queues (backward-compatible behavior).
    pub async fn enqueue(
        self: &Arc<Self>,
        request: DownloadRequest,
    ) -> Result<DownloadView, EngineError> {
        let url = request.url.trim().to_string();
        if !url.starts_with("http://") && !url.starts_with("https://") {
            return Err(EngineError::Message("Geçersiz indirme adresi".into()));
        }
        if super::detect_media_kind(
            &url,
            request.media_kind.as_deref(),
            request.content_type.as_deref(),
            request.manifest_body.as_deref(),
        )
        .is_some()
        {
            return self.enqueue_fast(request).await;
        }
        let client = self.client.lock().clone();
        let headers = build_headers(&request);
        let probed = probe::probe(&client, &url, &headers).await?;
        let settings = self.settings.lock().clone();
        let store_c = self.store.clone();
        let ram_auth = request.authorization.clone();
        let (matched_cat, dest_dir) = self
            .resolve_category_dir(&request, &settings, probed.filename.as_deref())
            .await;
        let mut req = request;
        if req.category_id.is_none() {
            req.category_id = matched_cat;
        }
        let qid_for_item = req.queue_id.clone().unwrap_or_else(|| "default".into());
        let is_incognito = req.incognito;
        let ram_cookies = if is_incognito { req.cookies.clone() } else { None };
        let ram_final_cookies = req.final_url_cookies.clone();
        let ram_custom_hdrs = req.custom_headers.clone();
        let record = tokio::task::spawn_blocking(move || {
            let db = store_c.lock();
            let r = prepare_record_with_dir(&db, &settings, req, &probed, Path::new(&dest_dir))?;
            let pos = db
                .list_queue_items(&qid_for_item)
                .map(|v| v.len() as i64)
                .unwrap_or(0);
            let _ = db.upsert_queue_item(&QueueItemRecord {
                queue_id: qid_for_item,
                download_id: r.id.clone(),
                position: pos,
                state: "pending".into(),
            });
            Ok::<DownloadRecord, EngineError>(r)
        })
        .await
        .map_err(|e| EngineError::Message(e.to_string()))??;

        if let Some(auth) = ram_auth {
            self.sensitive_headers.set(record.id.clone(), auth);
        }
        if let Some(ck) = ram_cookies {
            self.sensitive_headers.set_cookies(record.id.clone(), ck);
        }
        if let Some(fck) = ram_final_cookies {
            self.sensitive_headers.set_final_cookies(record.id.clone(), fck);
        }
        if !ram_custom_hdrs.is_empty() {
            self.sensitive_headers.set_custom_headers(record.id.clone(), ram_custom_hdrs);
        }
        if record.speed_limit_bps > 0 {
            self.job_limiters
                .lock()
                .insert(record.id.clone(), GcraLimiter::new(record.speed_limit_bps));
        }
        self.refresh_summary_counters();
        self.emit_snapshot();
        self.pump().await?;

        let store_c = self.store.clone();
        let id_c = record.id.clone();
        let view = tokio::task::spawn_blocking(move || {
            store_c
                .lock()
                .get_download(&id_c)
                .ok()
                .flatten()
                .map(|r| r.to_view(0, None))
        })
        .await
        .ok()
        .flatten()
        .unwrap_or_else(|| record.to_view(0, None));
        Ok(view)
    }

    /// Fast insert path (< 10 ms) preventing duplicate browser capture (H-5).
    /// Inserts the DB record immediately and runs probe/start in the background.
    pub async fn enqueue_fast(
        self: &Arc<Self>,
        request: DownloadRequest,
    ) -> Result<DownloadView, EngineError> {
        let url = request.url.trim().to_string();
        if !url.starts_with("http://") && !url.starts_with("https://") {
            return Err(EngineError::Message("Geçersiz indirme adresi".into()));
        }
        let settings = self.settings.lock().clone();
        let guessed_name = request
            .filename
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(filename::sanitize_filename)
            .unwrap_or_else(|| filename::filename_from_url(&url));

        // Enforce duplicate_strategy = "skip" early before creating a new DB entry.
        if settings.duplicate_strategy.eq_ignore_ascii_case("skip") {
            let store_c = self.store.clone();
            let u_c = url.clone();
            let f_c = guessed_name.clone();
            let existing = tokio::task::spawn_blocking(move || {
                store_c
                    .lock()
                    .find_duplicates(&u_c, &f_c, request.file_size_hint, None)
                    .ok()
                    .and_then(|v| v.into_iter().next())
            })
            .await
            .ok()
            .flatten();
            if let Some(dup) = existing {
                return Ok(dup.to_view(0, None));
            }
        }

        let (matched_cat, dest_dir) = self
            .resolve_category_dir(&request, &settings, Some(&guessed_name))
            .await;

        let now = chrono::Utc::now().timestamp();
        let id = uuid::Uuid::new_v4().to_string();
        let ram_auth = request.authorization.clone();
        let ram_cookies = if request.incognito {
            request.cookies.clone()
        } else {
            None
        };
        let ram_final_cookies = request.final_url_cookies.clone();
        let final_url = request
            .final_url
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| url.clone());
        let persist_cookies = if request.incognito {
            None
        } else {
            request.cookies.clone()
        };
        let queue_id = request.queue_id.clone().unwrap_or_else(|| "default".into());
        let wanted_conns = request
            .connections
            .unwrap_or(settings.connections)
            .clamp(1, 16);
        let safe_headers: Vec<(String, String)> = request
            .custom_headers
            .iter()
            .filter(|(k, _)| {
                let l = k.trim().to_ascii_lowercase();
                !l.is_empty() && l != "authorization" && l != "cookie" && l != "proxy-authorization"
            })
            .cloned()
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
        let media_meta_json = request.media_meta_json.clone().or_else(|| {
            if request.media_kind.is_some() || request.manifest_body.is_some() {
                serde_json::to_string(&serde_json::json!({
                    "mediaKind": request.media_kind,
                }))
                .ok()
            } else {
                None
            }
        });
        let category_id = request.category_id.clone().or(matched_cat);

        let record = DownloadRecord {
            id: id.clone(),
            url: url.clone(),
            final_url,
            filename: guessed_name.clone(),
            dest_path: Path::new(&dest_dir)
                .join(&guessed_name)
                .to_string_lossy()
                .into_owned(),
            total_size: request.file_size_hint,
            downloaded: 0,
            status: "queued".into(),
            error: None,
            connections: wanted_conns,
            accept_ranges: false,
            etag: None,
            last_modified: None,
            cookies: persist_cookies,
            referrer: request.referrer.clone(),
            user_agent: request.user_agent.clone(),
            created_at: now,
            updated_at: now,
            category_id,
            queue_id: Some(queue_id.clone()),
            expected_checksum: request.expected_checksum.clone(),
            source_url: request.source_url.clone(),
            min_speed_note: None,
            priority: request.priority,
            server_mtime: None,
            content_encoding: None,
            content_type: request.content_type.clone(),
            speed_limit_bps: request.speed_limit_bps,
            custom_headers_json,
            whole_file_md5: None,
            completed_at: None,
            media_meta_json,
            subtitles_json,
        };

        if let Some(auth) = ram_auth {
            self.sensitive_headers.set(id.clone(), auth);
        }
        if let Some(ck) = ram_cookies {
            self.sensitive_headers.set_cookies(id.clone(), ck);
        }
        if let Some(fck) = ram_final_cookies {
            self.sensitive_headers.set_final_cookies(id.clone(), fck);
        }
        if !safe_headers.is_empty() {
            self.sensitive_headers
                .set_custom_headers(id.clone(), safe_headers);
        }
        if request.speed_limit_bps > 0 {
            self.job_limiters
                .lock()
                .insert(id.clone(), GcraLimiter::new(request.speed_limit_bps));
        }
        if request.media_kind.is_some() || request.manifest_body.is_some() {
            self.media_hints.lock().insert(
                id.clone(),
                (request.media_kind.clone(), request.manifest_body.clone()),
            );
        }

        let dup_overwrite = settings.duplicate_strategy.eq_ignore_ascii_case("overwrite");
        let store_c = self.store.clone();
        let rec_c = record.clone();
        let qid_c = queue_id.clone();
        let id_c = id.clone();
        let saved_record = tokio::task::spawn_blocking(move || -> Result<DownloadRecord, EngineError> {
            std::fs::create_dir_all(filename::long_path(Path::new(&dest_dir)))?;
            let db = store_c.lock();
            let unique = if dup_overwrite {
                Path::new(&dest_dir).join(&rec_c.filename)
            } else {
                filename::unique_path(Path::new(&dest_dir), &rec_c.filename)
            };
            let mut r = rec_c;
            if let Some(name) = unique.file_name().and_then(|s| s.to_str()) {
                r.filename = name.to_string();
            }
            r.dest_path = unique.to_string_lossy().into_owned();
            db.insert_download(&r)?;
            let pos = db
                .list_queue_items(&qid_c)
                .map(|v| v.len() as i64)
                .unwrap_or(0);
            let _ = db.upsert_queue_item(&QueueItemRecord {
                queue_id: qid_c,
                download_id: id_c,
                position: pos,
                state: "pending".into(),
            });
            Ok(r)
        })
        .await
        .map_err(|e| EngineError::Message(e.to_string()))??;

        self.refresh_summary_counters();
        self.emit_snapshot();
        self.pump().await?;
        Ok(saved_record.to_view(0, None))
    }

    pub async fn enqueue_batch(
        self: &Arc<Self>,
        requests: Vec<DownloadRequest>,
    ) -> Result<Vec<DownloadView>, EngineError> {
        let mut views = Vec::with_capacity(requests.len());
        for req in requests {
            if let Ok(v) = self.enqueue_fast(req).await {
                views.push(v);
            }
        }
        Ok(views)
    }

    pub async fn enqueue_url_list(
        self: &Arc<Self>,
        text_or_urls: &str,
        queue_id: Option<String>,
        dest_dir: Option<String>,
    ) -> Result<Vec<DownloadView>, EngineError> {
        let urls = parse_url_list(text_or_urls);
        let reqs = urls
            .into_iter()
            .map(|url| DownloadRequest {
                url,
                queue_id: queue_id.clone(),
                dest_dir: dest_dir.clone(),
                ..DownloadRequest::default()
            })
            .collect();
        self.enqueue_batch(reqs).await
    }

    pub async fn enqueue_wildcard(
        self: &Arc<Self>,
        pattern: &str,
        max_items: usize,
        queue_id: Option<String>,
        dest_dir: Option<String>,
    ) -> Result<Vec<DownloadView>, EngineError> {
        let urls = expand_wildcard(pattern, max_items).map_err(EngineError::Message)?;
        let mut views = Vec::with_capacity(urls.len());
        for url in urls {
            let req = DownloadRequest {
                url,
                queue_id: queue_id.clone(),
                dest_dir: dest_dir.clone(),
                ..DownloadRequest::default()
            };
            if let Ok(v) = self.enqueue_fast(req).await {
                views.push(v);
            }
        }
        Ok(views)
    }

    pub async fn enqueue_curl(
        self: &Arc<Self>,
        curl_cmd: &str,
        queue_id: Option<String>,
        dest_dir: Option<String>,
    ) -> Result<DownloadView, EngineError> {
        let parsed = parse_curl(curl_cmd).map_err(EngineError::Message)?;
        let auth = parsed
            .basic_auth
            .map(|(u, p)| super::auth::basic_auth_header(&u, &p));
        let req = DownloadRequest {
            url: parsed.url,
            filename: parsed.output,
            cookies: parsed.cookie,
            referrer: parsed.referrer,
            user_agent: parsed.user_agent,
            authorization: auth,
            custom_headers: parsed.headers,
            queue_id,
            dest_dir,
            ..DownloadRequest::default()
        };
        self.enqueue_fast(req).await
    }

    async fn resolve_category_dir(
        &self,
        request: &DownloadRequest,
        settings: &Settings,
        filename_opt: Option<&str>,
    ) -> (Option<String>, String) {
        if let Some(explicit) = request.dest_dir.as_deref().filter(|d| !d.trim().is_empty()) {
            return (
                request.category_id.clone(),
                resolve_folder_against(&settings.download_dir, explicit),
            );
        }
        let store_c = self.store.clone();
        let cats = tokio::task::spawn_blocking(move || store_c.lock().list_categories())
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default();
        let rules: Vec<CategoryRule> = cats
            .into_iter()
            .map(|c| CategoryRule {
                id: c.id,
                name: c.name,
                folder: c.folder,
                extensions: c
                    .extensions
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
                    .collect(),
                url_patterns: c
                    .url_patterns
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
                    .collect(),
                priority: c.priority,
            })
            .collect();
        let fname = filename_opt.unwrap_or("");
        if let Some(rule) = pick_category(&rules, &request.url, fname) {
            let dir = resolve_folder_against(&settings.download_dir, &rule.folder);
            return (Some(rule.id.clone()), dir);
        }
        (request.category_id.clone(), settings.download_dir.clone())
    }

    /// Shortens the automatic retry delays (tests only).
    #[doc(hidden)]
    pub fn set_auto_retry_base(&self, base: Duration) {
        *self.auto_retry_base.lock() = base;
    }

    /// Continues downloads that were running when the app last closed or crashed.
    pub async fn resume_interrupted(self: &Arc<Self>) -> Result<(), EngineError> {
        let store_c = self.store.clone();
        tokio::task::spawn_blocking(move || store_c.lock().queue_interrupted())
            .await
            .map_err(|e| EngineError::Message(e.to_string()))??;
        self.refresh_summary_counters();
        self.emit_snapshot();
        self.pump().await
    }

    /// Plans another try after a temporary failure. The download does not hold a slot meanwhile.
    fn schedule_auto_retry(self: &Arc<Self>, id: &str, downloaded: u64, serial: u64) -> bool {
        let attempt = {
            let mut retries = self.auto_retries.lock();
            let entry = retries.entry(id.to_string()).or_insert(AutoRetry {
                attempt: 0,
                downloaded,
                serial,
                waiting: false,
            });
            if downloaded > entry.downloaded {
                entry.attempt = 0;
            }
            if entry.attempt >= AUTO_RETRY_LIMIT {
                retries.remove(id);
                return false;
            }
            entry.attempt += 1;
            entry.downloaded = downloaded;
            entry.serial = serial;
            entry.waiting = true;
            entry.attempt
        };
        let step = (attempt as usize - 1).min(AUTO_RETRY_STEPS.len() - 1);
        let delay = *self.auto_retry_base.lock() * AUTO_RETRY_STEPS[step];
        let mgr = self.clone();
        let id = id.to_string();
        self.runtime.spawn(async move {
            tokio::time::sleep(delay).await;
            let mgr_c = mgr.clone();
            let queued = tokio::task::spawn_blocking(move || {
                // Held during the update so a pause cannot slip in between.
                let mut retries = mgr_c.auto_retries.lock();
                let Some(entry) = retries.get_mut(&id).filter(|r| r.waiting && r.serial == serial)
                else {
                    return false;
                };
                entry.waiting = false;
                let db = mgr_c.store.lock();
                let failed = matches!(db.get_download(&id), Ok(Some(r)) if r.status == "error");
                failed && db.set_status(&id, "queued", None).is_ok()
            })
            .await
            .unwrap_or(false);
            if queued {
                mgr.emit_snapshot();
                mgr.pump_sync();
            }
        });
        true
    }

    /// Drops every planned retry and returns the downloads that were waiting for one.
    fn take_waiting_retries(&self) -> Vec<String> {
        self.auto_retries
            .lock()
            .drain()
            .filter(|(_, r)| r.waiting)
            .map(|(id, _)| id)
            .collect()
    }

    pub async fn pause(&self, id: &str) -> Result<(), EngineError> {
        let was_waiting = self.auto_retries.lock().remove(id).is_some_and(|r| r.waiting);
        let maybe_ctrl = self.jobs.lock().get(id).map(|j| j.control.clone());
        if let Some(control) = maybe_ctrl {
            control.request_pause();
            return Ok(());
        }
        let store_c = self.store.clone();
        let id_c = id.to_string();
        tokio::task::spawn_blocking(move || -> Result<(), EngineError> {
            let db = store_c.lock();
            if let Some(record) = db.get_download(&id_c)? {
                if record.status == "queued" || (was_waiting && record.status == "error") {
                    db.set_status(&id_c, "paused", None)?;
                }
            }
            Ok(())
        })
        .await
        .map_err(|e| EngineError::Message(e.to_string()))??;
        self.refresh_summary_counters();
        self.emit_snapshot();
        Ok(())
    }

    async fn await_job_exit(&self, id: &str) {
        let existing = self.jobs.lock().remove(id);
        if let Some(mut job) = existing {
            let _ = tokio::time::timeout(HANDLE_STOP_TIMEOUT, &mut job.handle).await;
        }
    }

    pub async fn resume(self: &Arc<Self>, id: &str) -> Result<(), EngineError> {
        self.auto_retries.lock().remove(id);
        // Wait for any exiting old task for this ID before restarting (H-1).
        let maybe_ctrl = self.jobs.lock().get(id).map(|j| j.control.clone());
        if let Some(ctrl) = maybe_ctrl {
            if ctrl.stopped() {
                self.await_job_exit(id).await;
            } else {
                return Ok(());
            }
        }
        let store_c = self.store.clone();
        let id_c = id.to_string();
        tokio::task::spawn_blocking(move || -> Result<(), EngineError> {
            let db = store_c.lock();
            if let Some(record) = db.get_download(&id_c)? {
                if matches!(record.status.as_str(), "paused" | "error" | "queued") {
                    db.set_status(&id_c, "queued", None)?;
                }
            }
            Ok(())
        })
        .await
        .map_err(|e| EngineError::Message(e.to_string()))??;
        self.refresh_summary_counters();
        self.emit_snapshot();
        self.pump().await
    }

    pub async fn retry(self: &Arc<Self>, id: &str) -> Result<(), EngineError> {
        self.resume(id).await
    }

    /// Batched pause-all emitting only one snapshot (M-8).
    pub async fn pause_all(self: &Arc<Self>) -> Result<(), EngineError> {
        let active_ctrls: Vec<Arc<JobControl>> = {
            self.jobs
                .lock()
                .values()
                .map(|j| j.control.clone())
                .collect()
        };
        for ctrl in active_ctrls {
            ctrl.request_pause();
        }
        let waiting = self.take_waiting_retries();
        let store_c = self.store.clone();
        tokio::task::spawn_blocking(move || -> Result<(), EngineError> {
            let db = store_c.lock();
            let mut ids = db.ids_with_status("queued")?;
            let failed = db.ids_with_status("error")?;
            ids.extend(waiting.into_iter().filter(|id| failed.contains(id)));
            for id in ids {
                let _ = db.set_status(&id, "paused", None);
            }
            Ok(())
        })
        .await
        .map_err(|e| EngineError::Message(e.to_string()))??;
        self.refresh_summary_counters();
        self.emit_snapshot();
        Ok(())
    }

    /// Batched resume-all emitting once and pumping once (M-8).
    pub async fn resume_all(self: &Arc<Self>) -> Result<(), EngineError> {
        let store_c = self.store.clone();
        tokio::task::spawn_blocking(move || -> Result<(), EngineError> {
            let db = store_c.lock();
            let ids = db.ids_with_statuses(&["paused", "error"])?;
            for id in ids {
                let _ = db.set_status(&id, "queued", None);
            }
            Ok(())
        })
        .await
        .map_err(|e| EngineError::Message(e.to_string()))??;
        self.refresh_summary_counters();
        self.emit_snapshot();
        self.pump().await
    }

    pub async fn retry_all_failed(self: &Arc<Self>) -> Result<u32, EngineError> {
        let store_c = self.store.clone();
        let count = tokio::task::spawn_blocking(move || -> Result<u32, EngineError> {
            let db = store_c.lock();
            let ids = db.ids_with_status("error")?;
            let mut n = 0u32;
            for id in ids {
                let _ = db.set_status(&id, "queued", None);
                n += 1;
            }
            Ok(n)
        })
        .await
        .map_err(|e| EngineError::Message(e.to_string()))??;
        if count > 0 {
            self.refresh_summary_counters();
            self.emit_snapshot();
            self.pump().await?;
        }
        Ok(count)
    }

    pub async fn pause_queue(self: &Arc<Self>, queue_id: &str) -> Result<(), EngineError> {
        let target = queue_id.to_string();
        let active_ids: Vec<(String, Arc<JobControl>)> = {
            let db = self.store.lock();
            let jobs = self.jobs.lock();
            jobs.iter()
                .filter_map(|(id, j)| {
                    let qid = db
                        .get_download(id)
                        .ok()
                        .flatten()
                        .and_then(|r| r.queue_id)
                        .unwrap_or_else(|| "default".into());
                    if qid == target {
                        Some((id.clone(), j.control.clone()))
                    } else {
                        None
                    }
                })
                .collect()
        };
        for (_, ctrl) in active_ids {
            ctrl.request_pause();
        }
        let waiting: Vec<String> = {
            let retries = self.auto_retries.lock();
            retries.iter().filter(|(_, r)| r.waiting).map(|(id, _)| id.clone()).collect()
        };
        let mut waiting_here = Vec::new();
        {
            let db = self.store.lock();
            for id in waiting {
                if let Ok(Some(rec)) = db.get_download(&id) {
                    if rec.queue_id.as_deref().unwrap_or("default") == target {
                        waiting_here.push(id);
                    }
                }
            }
        }
        {
            let mut retries = self.auto_retries.lock();
            waiting_here.retain(|id| retries.remove(id).is_some_and(|r| r.waiting));
        }
        let store_c = self.store.clone();
        let qid_c = target;
        tokio::task::spawn_blocking(move || -> Result<(), EngineError> {
            let db = store_c.lock();
            for id in waiting_here {
                let _ = db.set_status(&id, "paused", None);
            }
            for id in db.queued_records_for_queue(&qid_c)? {
                let _ = db.set_status(&id, "paused", None);
            }
            Ok(())
        })
        .await
        .map_err(|e| EngineError::Message(e.to_string()))??;
        self.refresh_summary_counters();
        self.emit_snapshot();
        Ok(())
    }

    pub async fn resume_queue(self: &Arc<Self>, queue_id: &str) -> Result<(), EngineError> {
        let qid_c = queue_id.to_string();
        let store_c = self.store.clone();
        tokio::task::spawn_blocking(move || -> Result<(), EngineError> {
            let db = store_c.lock();
            let ids = db.ids_with_statuses(&["paused", "error"])?;
            for id in ids {
                if let Some(rec) = db.get_download(&id)? {
                    let qid = rec.queue_id.as_deref().unwrap_or("default");
                    if qid == qid_c {
                        let _ = db.set_status(&id, "queued", None);
                    }
                }
            }
            Ok(())
        })
        .await
        .map_err(|e| EngineError::Message(e.to_string()))??;
        self.refresh_summary_counters();
        self.emit_snapshot();
        self.pump().await
    }

    pub fn clear_completed(&self) -> Result<u32, EngineError> {
        let removed = {
            let store = self.store.lock();
            store.delete_by_status("completed")?
        };
        self.refresh_summary_counters();
        self.emit_snapshot();
        Ok(removed)
    }

    pub async fn cancel(self: &Arc<Self>, id: &str) -> Result<(), EngineError> {
        self.auto_retries.lock().remove(id);
        let maybe_ctrl = self.jobs.lock().get(id).map(|j| j.control.clone());
        if let Some(control) = maybe_ctrl {
            control.request_cancel();
            self.await_job_exit(id).await;
            self.job_limiters.lock().remove(id);
            self.refresh_summary_counters();
            self.emit_snapshot();
            self.pump_sync();
            return Ok(());
        }
        let store_c = self.store.clone();
        let id_c = id.to_string();
        let (status, dest) =
            tokio::task::spawn_blocking(move || -> Result<(Option<String>, Option<String>), EngineError> {
                let db = store_c.lock();
                let rec = db.get_download(&id_c)?;
                let status = rec.as_ref().map(|r| r.status.clone());
                let dest = rec.map(|r| r.dest_path);
                if status.as_deref() != Some("completed") {
                    if let Some(path) = dest.as_deref() {
                        super::ytdlp_stream::remove_work_dir(Path::new(path), &id_c);
                    }
                }
                db.clear_cookies_for_download(&id_c)?;
                if status.as_deref() != Some("completed") {
                    db.set_status(&id_c, "cancelled", None)?;
                }
                Ok((status, dest))
            })
            .await
            .map_err(|e| EngineError::Message(e.to_string()))??;
        self.sensitive_headers.remove(id);
        self.media_hints.lock().remove(id);
        self.job_limiters.lock().remove(id);
        // Never delete a completed file during cancel/remove!
        if status.as_deref() != Some("completed") {
            if let Some(path) = dest {
                let _ = std::fs::remove_file(filename::long_path(Path::new(&path)));
            }
        }
        self.refresh_summary_counters();
        self.emit_snapshot();
        self.pump_sync();
        Ok(())
    }

    /// Removes a download entry from the list; preserves COMPLETED files on disk.
    pub async fn remove(self: &Arc<Self>, id: &str) -> Result<(), EngineError> {
        self.cancel(id).await?;
        let store_c = self.store.clone();
        let id_c = id.to_string();
        tokio::task::spawn_blocking(move || store_c.lock().delete_download(&id_c))
            .await
            .map_err(|e| EngineError::Message(e.to_string()))??;
        self.refresh_summary_counters();
        self.emit_snapshot();
        Ok(())
    }

    /// Removes a download entry from the list AND explicitly deletes its file from disk (including completed files).
    pub async fn delete_from_disk(self: &Arc<Self>, id: &str) -> Result<(), EngineError> {
        self.auto_retries.lock().remove(id);
        let maybe_ctrl = self.jobs.lock().get(id).map(|j| j.control.clone());
        if let Some(control) = maybe_ctrl {
            control.request_cancel();
            self.await_job_exit(id).await;
        }
        let store_c = self.store.clone();
        let id_c = id.to_string();
        let dest = tokio::task::spawn_blocking(move || -> Result<Option<String>, EngineError> {
            let db = store_c.lock();
            let dest = db.get_download(&id_c)?.map(|r| r.dest_path);
            if let Some(path) = dest.as_deref() {
                super::ytdlp_stream::remove_work_dir(Path::new(path), &id_c);
            }
            db.delete_download(&id_c)?;
            Ok(dest)
        })
        .await
        .map_err(|e| EngineError::Message(e.to_string()))??;
        self.sensitive_headers.remove(id);
        self.media_hints.lock().remove(id);
        self.job_limiters.lock().remove(id);
        if let Some(path) = dest {
            let _ = std::fs::remove_file(filename::long_path(Path::new(&path)));
        }
        self.refresh_summary_counters();
        self.emit_snapshot();
        self.pump_sync();
        Ok(())
    }

    pub fn set_download_speed_limit(&self, id: &str, bps: u64) -> Result<(), EngineError> {
        let db = self.store.lock();
        if let Some(rec) = db.get_download(id)? {
            db.update_download_metadata(
                id,
                rec.queue_id.as_deref(),
                rec.category_id.as_deref(),
                rec.priority,
                rec.connections,
                bps,
                rec.expected_checksum.as_deref(),
            )?;
        }
        drop(db);
        let mut lims = self.job_limiters.lock();
        if bps > 0 {
            lims.entry(id.to_string())
                .and_modify(|l| l.set_rate(bps))
                .or_insert_with(|| GcraLimiter::new(bps));
        } else if let Some(l) = lims.get(id) {
            l.set_rate(0);
        }
        drop(lims);
        self.emit_snapshot();
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_download_settings(
        &self,
        id: &str,
        queue_id: Option<&str>,
        category_id: Option<&str>,
        priority: i32,
        connections: u32,
        speed_limit_bps: u64,
        expected_checksum: Option<&str>,
    ) -> Result<(), EngineError> {
        self.store.lock().update_download_metadata(
            id,
            queue_id,
            category_id,
            priority,
            connections,
            speed_limit_bps,
            expected_checksum,
        )?;
        let mut lims = self.job_limiters.lock();
        if speed_limit_bps > 0 {
            lims.entry(id.to_string())
                .and_modify(|l| l.set_rate(speed_limit_bps))
                .or_insert_with(|| GcraLimiter::new(speed_limit_bps));
        } else if let Some(l) = lims.get(id) {
            l.set_rate(0);
        }
        drop(lims);
        self.emit_snapshot();
        Ok(())
    }

    pub fn provide_credentials(
        &self,
        id: &str,
        username: &str,
        password: &str,
        is_proxy: bool,
    ) {
        let header = super::auth::basic_auth_header(username, password);
        self.sensitive_headers.set_credentials(
            id.to_string(),
            username.to_string(),
            password.to_string(),
            is_proxy,
        );
        if is_proxy {
            self.sensitive_headers.set_proxy_auth(id.to_string(), header);
            // Also configure proxy auth on reqwest::Client so HTTPS CONNECT tunnels
            // authenticate to the proxy without leaking Proxy-Authorization inside TLS.
            let s = self.settings.lock().clone();
            if let Some(proxy_str) = super::normalize_proxy_url(&s.proxy_url) {
                if let Ok(proxy) = reqwest::Proxy::all(&proxy_str)
                    .map(|p| p.basic_auth(username, password))
                {
                    let policy = reqwest::redirect::Policy::custom(|attempt| {
                        if attempt.previous().len() >= 10 {
                            return attempt.error("Çok fazla yönlendirme");
                        }
                        let initial = attempt.previous().first().map(|u| u.as_str()).unwrap_or("");
                        if super::site::is_ssrf_redirect_blocked(initial, attempt.url().as_str()) {
                            return attempt.error("Güvenlik nedeniyle yönlendirme engellendi");
                        }
                        attempt.follow()
                    });
                    let mut builder = reqwest::Client::builder()
                        .use_native_tls()
                        .redirect(policy)
                        .connect_timeout(Duration::from_secs(15))
                        .read_timeout(Duration::from_secs(s.read_timeout_secs.clamp(5, 600)))
                        .referer(false)
                        .tcp_nodelay(true)
                        .user_agent(super::DEFAULT_USER_AGENT)
                        .proxy(proxy);
                    if s.http1_only {
                        builder = builder.http1_only();
                    }
                    if let Ok(rebuilt) = builder.build() {
                        *self.client.lock() = rebuilt;
                    }
                }
            }
        } else {
            self.sensitive_headers.set(id.to_string(), header);
        }
    }

    pub fn list_host_limits(&self) -> Result<Vec<super::persist::HostLimitRecord>, EngineError> {
        self.store.lock().list_host_limits()
    }

    pub fn reset_host_limit(&self, host: &str) -> Result<(), EngineError> {
        self.store.lock().delete_host_limit(host)?;
        self.host_limits.lock().import_records(
            self.store
                .lock()
                .list_host_limits()?
                .into_iter()
                .map(|r| super::retry::HostLimitRecord {
                    host: r.host,
                    max_connections: r.max_connections,
                    few_requests: r.few_requests,
                    updated_at: r.updated_at,
                })
                .collect(),
        );
        Ok(())
    }

    pub fn reset_all_host_limits(&self) -> Result<(), EngineError> {
        self.store.lock().clear_host_limits()?;
        self.host_limits.lock().import_records(Vec::new());
        Ok(())
    }

    pub fn maintain_db(&self) -> Result<String, EngineError> {
        self.store.lock().maintain_db()
    }

    pub fn detect_tools_status(&self) -> Vec<(String, Option<super::external::ToolInfo>)> {
        let s = self.settings.lock().clone();
        let managed = super::managed_tools_dir();
        let custom_opt = |p: &str| {
            let t = p.trim();
            (!t.is_empty()).then(|| Path::new(t).to_path_buf())
        };
        let specs = [
            ("ffmpeg", super::external::ToolKind::Ffmpeg, custom_opt(&s.custom_ffmpeg_path)),
            ("yt-dlp", super::external::ToolKind::YtDlp, custom_opt(&s.custom_ytdlp_path)),
            ("deno", super::external::ToolKind::Deno, custom_opt(&s.custom_deno_path)),
        ];
        let mut results = Vec::new();
        let db = self.store.lock();
        for (name, kind, custom) in specs {
            let cached: Vec<super::external::ToolInfo> = db
                .get_tool_cache(name)
                .ok()
                .flatten()
                .map(|c| {
                    vec![super::external::ToolInfo {
                        path: std::path::PathBuf::from(c.path),
                        origin: match c.origin.as_str() {
                            "custom" => super::external::ToolOrigin::Custom,
                            "managed" => super::external::ToolOrigin::Managed,
                            _ => super::external::ToolOrigin::System,
                        },
                        size: c.size,
                        mtime: c.mtime,
                        version: (!c.version.is_empty()).then_some(c.version),
                    }]
                })
                .unwrap_or_default();
            let found = super::external::find_tool(
                kind,
                custom.as_deref(),
                managed.as_deref(),
                &cached,
            )
            .map(|mut info| {
                if info.version.is_none() {
                    info.version = super::external::probe_tool_version(kind, &info.path);
                    let origin_str = match info.origin {
                        super::external::ToolOrigin::Custom => "custom",
                        super::external::ToolOrigin::Managed => "managed",
                        super::external::ToolOrigin::System => "system",
                    };
                    let _ = db.upsert_tool_cache(&super::persist::ToolCacheRecord {
                        name: name.to_string(),
                        path: info.path.to_string_lossy().into_owned(),
                        origin: origin_str.to_string(),
                        size: info.size,
                        mtime: info.mtime,
                        version: info.version.clone().unwrap_or_default(),
                        is_custom: info.origin == super::external::ToolOrigin::Custom,
                    });
                }
                info
            });
            results.push((name.to_string(), found));
        }
        results
    }

    pub async fn inspect_media_url(
        &self,
        url: &str,
        media_kind: Option<&str>,
    ) -> Result<super::media::MediaInspection, EngineError> {
        let trimmed = url.trim();
        if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
            return Err(EngineError::Message("Geçersiz medya adresi".into()));
        }
        let client = self.client.lock().clone();
        let resp = client.get(trimmed).send().await?;
        let mut bytes = Vec::new();
        let mut stream = resp.bytes_stream();
        use futures_util::StreamExt;
        while let Some(chunk_res) = stream.next().await {
            let chunk = chunk_res?;
            if bytes.len().saturating_add(chunk.len()) > super::media::MAX_MANIFEST_BYTES {
                return Err(EngineError::Message(
                    super::media::MediaError::TooLarge("Medya bildirimi > 32 MiB").to_string(),
                ));
            }
            bytes.extend_from_slice(&chunk);
        }
        let text = String::from_utf8_lossy(&bytes).into_owned();
        let lower = trimmed.to_ascii_lowercase();
        let is_dash = media_kind.is_some_and(|k| k.eq_ignore_ascii_case("dash"))
            || lower.contains(".mpd")
            || text.trim_start().starts_with("<MPD");
        if is_dash {
            super::media::inspect_dash_manifest(&text, trimmed)
                .map_err(|e| EngineError::Message(e.to_string()))
        } else {
            super::media::inspect_hls_manifest(&text, trimmed)
                .map_err(|e| EngineError::Message(e.to_string()))
        }
    }

    pub async fn compute_file_hashes(
        &self,
        id: &str,
    ) -> Result<(String, String, String), EngineError> {
        let store_c = self.store.clone();
        let id_c = id.to_string();
        let path_str = tokio::task::spawn_blocking(move || {
            store_c
                .lock()
                .get_download(&id_c)
                .ok()
                .flatten()
                .map(|r| r.dest_path)
        })
        .await
        .map_err(|e| EngineError::Message(e.to_string()))?
        .ok_or_else(|| EngineError::Message("İndirme bulunamadı".into()))?;

        tokio::task::spawn_blocking(move || -> Result<(String, String, String), EngineError> {
            use std::io::Read;
            use sha2::Digest;
            let mut file = std::fs::File::open(filename::long_path(Path::new(&path_str)))?;
            let mut sha256 = sha2::Sha256::new();
            let mut md5_ctx = super::checksum::Md5::new();
            let mut sha1_ctx = super::checksum::Sha1::new();
            let mut buf = vec![0u8; 256 * 1024];
            loop {
                let n = file.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                sha256.update(&buf[..n]);
                md5_ctx.update(&buf[..n]);
                sha1_ctx.update(&buf[..n]);
            }
            Ok((
                hex::encode(sha256.finalize()),
                hex::encode(sha1_ctx.finalize()),
                hex::encode(md5_ctx.finalize()),
            ))
        })
        .await
        .map_err(|e| EngineError::Message(e.to_string()))?
    }

    /// Writes the extension's last-known record; blocking.
    pub(crate) fn save_extension_record(&self, json: &str) -> Result<(), EngineError> {
        self.store
            .lock()
            .save_settings_map(&[(crate::ext_status::STATE_KEY, json)])
    }

    pub fn update_settings(self: &Arc<Self>, settings: Settings) -> Result<Settings, EngineError> {
        let next = settings.clamped();
        let proxy_changed;
        let http1_changed;
        let timeout_changed;
        let conc_increased;
        {
            let prev = self.settings.lock();
            proxy_changed = prev.proxy_url != next.proxy_url;
            http1_changed = prev.http1_only != next.http1_only;
            timeout_changed = prev.read_timeout_secs != next.read_timeout_secs;
            conc_increased = next.max_concurrent > prev.max_concurrent;
        }
        if proxy_changed || http1_changed || timeout_changed {
            let proxy = if next.proxy_url.trim().is_empty() {
                None
            } else {
                Some(next.proxy_url.as_str())
            };
            let rebuilt = http_client_with_opts(
                next.http1_only,
                proxy,
                Duration::from_secs(next.read_timeout_secs),
            )?;
            *self.client.lock() = rebuilt;
        }
        {
            let store = self.store.lock();
            store.save_settings(&next)?;
        }
        self.memory_budget
            .resize((next.memory_budget_mb.clamp(4, 256) as usize) * 1024 * 1024);
        self.apply_speed_limit_internal(&next.speed_limit_bps, &next.speed_limit_mode);
        if let Some(flag) = self.clipboard_flag.lock().as_ref() {
            flag.store(next.clipboard_watch, Ordering::SeqCst);
        }
        *self.settings.lock() = next.clone();
        self.busy_monitor_notify.notify_waiters();
        if conc_increased {
            self.pump_sync();
        } else {
            self.refresh_summary_counters();
        }
        Ok(next)
    }

    pub fn set_global_speed_limit(&self, bps: u64, mode: &str) -> Result<(), EngineError> {
        let mut next = self.settings.lock().clone();
        next.speed_limit_bps = bps;
        next.speed_limit_mode = mode.to_string();
        let next = next.clamped();
        self.store.lock().save_settings(&next)?;
        self.apply_speed_limit_internal(&next.speed_limit_bps, &next.speed_limit_mode);
        *self.settings.lock() = next;
        self.busy_monitor_notify.notify_waiters();
        self.emit_snapshot();
        Ok(())
    }

    fn apply_speed_limit_internal(&self, bps: &u64, mode_str: &str) {
        let mode = parse_speed_mode(mode_str);
        let is_active = self
            .idle_check_hook
            .lock()
            .as_ref()
            .map(|h| !h())
            .unwrap_or(true);
        let eff = mode.effective_rate_bps(*bps, is_active);
        self.global_limiter.set_rate(eff);
    }

    pub async fn check_duplicate(
        &self,
        url: &str,
        filename: &str,
        size: Option<u64>,
    ) -> Result<Vec<DownloadView>, EngineError> {
        let store_c = self.store.clone();
        let u = url.to_string();
        let f = filename.to_string();
        tokio::task::spawn_blocking(move || -> Result<Vec<DownloadView>, EngineError> {
            let db = store_c.lock();
            Ok(db
                .find_duplicates(&u, &f, size, None)?
                .into_iter()
                .map(|r| r.to_view(0, None))
                .collect())
        })
        .await
        .map_err(|e| EngineError::Message(e.to_string()))?
    }

    pub fn list_queues(&self) -> Result<Vec<QueueRecord>, EngineError> {
        self.store.lock().list_queues()
    }

    pub fn save_queue(&self, queue: &QueueRecord) -> Result<(), EngineError> {
        self.store.lock().upsert_queue(queue)?;
        let mut limiters = self.queue_limiters.lock();
        if queue.speed_limit_bps > 0 {
            limiters
                .entry(queue.id.clone())
                .and_modify(|lim| lim.set_rate(queue.speed_limit_bps))
                .or_insert_with(|| GcraLimiter::new(queue.speed_limit_bps));
        } else if let Some(lim) = limiters.get(&queue.id) {
            lim.set_rate(0);
        }
        drop(limiters);
        self.emit_snapshot();
        Ok(())
    }

    pub fn delete_queue(&self, id: &str) -> Result<(), EngineError> {
        if id == "default" {
            return Err(EngineError::Message("Varsayılan kuyruk silinemez".into()));
        }
        self.store.lock().delete_queue(id)?;
        self.queue_limiters.lock().remove(id);
        self.emit_snapshot();
        Ok(())
    }

    pub fn move_in_queue(
        self: &Arc<Self>,
        queue_id: &str,
        download_id: &str,
        op: QueueMoveOp,
    ) -> Result<(), EngineError> {
        {
            let db = self.store.lock();
            let mut items = db.list_queue_items(queue_id)?;
            let Some(pos) = items.iter().position(|it| it.download_id == download_id) else {
                return Ok(());
            };
            let entry = items.remove(pos);
            let new_pos = match op {
                QueueMoveOp::Top => 0,
                QueueMoveOp::Up => pos.saturating_sub(1),
                QueueMoveOp::Down => (pos + 1).min(items.len()),
                QueueMoveOp::Bottom => items.len(),
            };
            items.insert(new_pos, entry);
            let ordered: Vec<String> = items.into_iter().map(|i| i.download_id).collect();
            db.reorder_queue_items(queue_id, &ordered)?;
        }
        self.emit_snapshot();
        self.schedule_shake();
        Ok(())
    }

    /// 500 ms debounced queue re-balance trigger after manual reorders.
    fn schedule_shake(self: &Arc<Self>) {
        if self.shake_pending.swap(true, Ordering::AcqRel) {
            return;
        }
        let mgr = self.clone();
        self.runtime.spawn(async move {
            tokio::time::sleep(SHAKE_DEBOUNCE).await;
            mgr.shake_pending.store(false, Ordering::Release);
            mgr.pump_sync();
        });
    }

    pub fn list_categories(&self) -> Result<Vec<CategoryRecord>, EngineError> {
        self.store.lock().list_categories()
    }

    pub fn save_category(&self, cat: &CategoryRecord) -> Result<(), EngineError> {
        self.store.lock().upsert_category(cat)?;
        self.emit_snapshot();
        Ok(())
    }

    pub fn delete_category(&self, id: &str) -> Result<(), EngineError> {
        self.store.lock().delete_category(id)?;
        self.emit_snapshot();
        Ok(())
    }

    pub fn list_schedules(&self) -> Result<Vec<ScheduleRecord>, EngineError> {
        self.store.lock().list_schedules()
    }

    pub fn save_schedule(&self, sched: &ScheduleRecord) -> Result<(), EngineError> {
        self.store.lock().upsert_schedule(sched)?;
        self.scheduler_notify.notify_waiters();
        Ok(())
    }

    pub fn delete_schedule(&self, id: &str) -> Result<(), EngineError> {
        self.store.lock().delete_schedule(id)?;
        self.scheduler_notify.notify_waiters();
        Ok(())
    }

    pub async fn refresh_link(
        self: &Arc<Self>,
        id: &str,
        new_url: &str,
        cookies: Option<String>,
        referrer: Option<String>,
        authorization: Option<String>,
    ) -> Result<DownloadView, EngineError> {
        let rec = {
            let store_c = self.store.clone();
            let id_c = id.to_string();
            tokio::task::spawn_blocking(move || store_c.lock().get_download(&id_c))
                .await
                .map_err(|e| EngineError::Message(e.to_string()))??
                .ok_or_else(|| EngineError::Message("İndirme bulunamadı".into()))?
        };
        let req = DownloadRequest {
            url: new_url.to_string(),
            cookies: cookies.clone(),
            referrer: referrer.clone(),
            user_agent: rec.user_agent.clone(),
            authorization: authorization.clone(),
            ..DownloadRequest::default()
        };
        let client = self.client.lock().clone();
        let headers = build_headers(&req);
        let target = probe_refreshed_url(
            &client,
            new_url,
            &headers,
            rec.total_size,
            rec.last_modified.as_deref(),
            rec.etag.as_deref(),
        )
        .await
        .map_err(EngineError::Message)?;

        let maybe_ctrl = self.jobs.lock().get(id).map(|j| j.control.clone());
        if let Some(ctrl) = maybe_ctrl {
            ctrl.request_pause();
            self.await_job_exit(id).await;
        }
        if let Some(auth) = authorization {
            self.sensitive_headers.set(id.to_string(), auth);
        }
        {
            let store_c = self.store.clone();
            let id_c = id.to_string();
            let final_url = target.final_url.clone();
            let etag = target.etag.clone();
            let lm = target.last_modified.clone();
            let cookies_c = cookies.clone();
            let ref_c = referrer.clone();
            tokio::task::spawn_blocking(move || -> Result<(), EngineError> {
                let db = store_c.lock();
                let probed = probe::ProbeResult {
                    final_url: final_url.clone(),
                    size: target.total_size.or(rec.total_size),
                    accept_ranges: rec.accept_ranges,
                    filename: None,
                    etag: etag.clone(),
                    last_modified: lm.clone(),
                    content_type: rec.content_type,
                    content_encoding: rec.content_encoding,
                    whole_file_md5: target.whole_file_md5,
                    strong_etag: None,
                    is_web_page: false,
                    is_browser_check: false,
                };
                db.update_probe(&id_c, &probed)?;
                db.update_refresh_credentials(
                    &id_c,
                    &final_url,
                    cookies_c.as_deref(),
                    ref_c.as_deref(),
                    etag.as_deref(),
                    lm.as_deref(),
                )?;
                db.set_status(&id_c, "queued", None)?;
                Ok(())
            })
            .await
            .map_err(|e| EngineError::Message(e.to_string()))??;
        }
        self.resume(id).await?;
        let store_c = self.store.clone();
        let id_c = id.to_string();
        tokio::task::spawn_blocking(move || store_c.lock().get_download(&id_c))
            .await
            .map_err(|e| EngineError::Message(e.to_string()))??
            .map(|r| r.to_view(0, None))
            .ok_or_else(|| EngineError::Message("İndirme bulunamadı".into()))
    }

    pub async fn verify_checksum(&self, id: &str, expected: &str) -> Result<bool, EngineError> {
        let parsed = ExpectedChecksum::parse(expected)
            .ok_or_else(|| EngineError::Message("Geçersiz sağlama toplamı biçimi".into()))?;
        let store_c = self.store.clone();
        let id_c = id.to_string();
        let path_str = tokio::task::spawn_blocking(move || {
            store_c
                .lock()
                .get_download(&id_c)
                .ok()
                .flatten()
                .map(|r| r.dest_path)
        })
        .await
        .map_err(|e| EngineError::Message(e.to_string()))?
        .ok_or_else(|| EngineError::Message("İndirme bulunamadı".into()))?;

        let outcome = tokio::task::spawn_blocking(move || {
            let cancel = AtomicBool::new(false);
            verify_file_streaming(&filename::long_path(Path::new(&path_str)), &parsed, &cancel, |_, _| {})
        })
        .await
        .map_err(|e| EngineError::Message(e.to_string()))??;

        Ok(matches!(outcome, ChecksumOutcome::Match { .. }))
    }

    /// Removes completed/paused entries whose target files are missing from disk,
    /// skipping removable drives so unplugged USB drives never lose history.
    pub fn remove_missing_from_disk(&self) -> Result<u32, EngineError> {
        let mut removed = 0u32;
        let records = self.store.lock().list_downloads()?;
        let db = self.store.lock();
        for rec in records {
            if rec.status == "downloading" || rec.status == "queued" {
                continue;
            }
            let p = Path::new(&rec.dest_path);
            if is_removable_drive(p) {
                continue;
            }
            if !filename::long_path(p).exists() {
                db.delete_download(&rec.id)?;
                removed += 1;
            }
        }
        drop(db);
        if removed > 0 {
            self.refresh_summary_counters();
            self.emit_snapshot();
        }
        Ok(removed)
    }

    pub async fn export_list_json(&self) -> Result<String, EngineError> {
        let store_c = self.store.clone();
        tokio::task::spawn_blocking(move || store_c.lock().export_snapshot_json())
            .await
            .map_err(|e| EngineError::Message(e.to_string()))?
    }

    pub async fn import_list_json(&self, raw_json: &str) -> Result<usize, EngineError> {
        let parsed: serde_json::Value = serde_json::from_str(raw_json)
            .map_err(|e| EngineError::Message(format!("JSON okunamadı: {e}")))?;
        let sanitized = sanitize_imported_settings_json(&parsed);
        let safe_text = serde_json::to_string(&sanitized)
            .map_err(|e| EngineError::Message(format!("JSON yazılamadı: {e}")))?;
        let store_c = self.store.clone();
        let count = tokio::task::spawn_blocking(move || store_c.lock().import_snapshot_json(&safe_text))
            .await
            .map_err(|e| EngineError::Message(e.to_string()))??;
        // Reload settings, queue limiters, and scheduler state into RAM after import.
        let (reloaded_settings, reloaded_queues) = {
            let db = self.store.lock();
            (db.load_settings().ok(), db.list_queues().ok())
        };
        if let Some(s) = reloaded_settings {
            let clamped = s.clamped();
            self.apply_speed_limit_internal(&clamped.speed_limit_bps, &clamped.speed_limit_mode);
            *self.settings.lock() = clamped;
        }
        if let Some(qs) = reloaded_queues {
            let mut lims = self.queue_limiters.lock();
            lims.clear();
            for q in qs {
                if q.speed_limit_bps > 0 {
                    lims.insert(q.id, GcraLimiter::new(q.speed_limit_bps));
                }
            }
        }
        self.scheduler_notify.notify_waiters();
        self.busy_monitor_notify.notify_waiters();
        self.refresh_summary_counters();
        self.emit_snapshot();
        Ok(count)
    }

    pub fn pending_power_action(&self) -> Option<(String, u64)> {
        let guard = self.pending_power.lock();
        let (action, deadline) = guard.as_ref()?;
        let now = chrono::Utc::now().timestamp().max(0) as u64;
        Some((action.clone(), deadline.saturating_sub(now)))
    }

    pub fn cancel_power_action(&self) {
        *self.pending_power.lock() = None;
        let _ = crate::platform::cancel_pending_shutdown();
        self.emit_snapshot();
    }

    /// Starts a lightweight idle-aware monitor for `speed_limit_mode = "when_busy"`.
    /// Sleeps indefinitely (`0 Hz`) when no downloads are active or mode != `"when_busy"`.
    pub fn start_busy_monitor(self: &Arc<Self>) {
        if self.busy_monitor_started.swap(true, Ordering::AcqRel) {
            return;
        }
        let mgr = self.clone();
        self.runtime.spawn(async move {
            loop {
                let active = !mgr.jobs.lock().is_empty();
                let (mode, bps) = {
                    let s = mgr.settings.lock();
                    (s.speed_limit_mode.clone(), s.speed_limit_bps)
                };
                if !active || mode != "when_busy" || bps == 0 {
                    mgr.busy_monitor_notify.notified().await;
                    continue;
                }
                mgr.apply_speed_limit_internal(&bps, &mode);
                tokio::select! {
                    _ = mgr.busy_monitor_notify.notified() => {}
                    _ = tokio::time::sleep(Duration::from_secs(5)) => {}
                }
            }
        });
    }

    /// Starts the zero-polling (`sleep_until`) scheduler loop for queues & power actions.
    pub fn start_scheduler(self: &Arc<Self>) {
        if self.scheduler_started.swap(true, Ordering::AcqRel) {
            return;
        }
        let mgr = self.clone();
        self.runtime.spawn(async move {
            loop {
                let records = {
                    let store_c = mgr.store.clone();
                    tokio::task::spawn_blocking(move || store_c.lock().list_schedules())
                        .await
                        .ok()
                        .and_then(Result::ok)
                        .unwrap_or_default()
                };
                let entries: Vec<ScheduleEntry> = records
                    .iter()
                    .filter_map(record_to_schedule_entry)
                    .collect();
                let now = chrono::Local::now();
                let Some(ev) = next_event(&entries, now) else {
                    mgr.scheduler_notify.notified().await;
                    continue;
                };
                let wait = ev
                    .at
                    .signed_duration_since(now)
                    .to_std()
                    .unwrap_or(Duration::ZERO);
                if !wait.is_zero() {
                    tokio::select! {
                        _ = mgr.scheduler_notify.notified() => continue,
                        _ = tokio::time::sleep(wait) => {}
                    }
                }
                match ev.kind {
                    ScheduledEventKind::Start => {
                        // Persist stop_pending = true and disable OneTime start-only rules to prevent 30-min spin!
                        let store_c = mgr.store.clone();
                        let sched_id = ev.entry_id.clone();
                        let has_stop = records
                            .iter()
                            .find(|r| r.id == sched_id)
                            .is_some_and(|r| r.stop_hm.as_deref().is_some_and(|s| !s.trim().is_empty()));
                        let is_one_time = records
                            .iter()
                            .find(|r| r.id == sched_id)
                            .is_some_and(|r| {
                                r.kind.eq_ignore_ascii_case("onetime")
                                    || r.kind.eq_ignore_ascii_case("one_time")
                            });
                        let _ = tokio::task::spawn_blocking(move || {
                            let db = store_c.lock();
                            if has_stop {
                                let _ = db.set_schedule_stop_pending(&sched_id, true);
                            } else if is_one_time {
                                let _ = db.set_schedule_enabled(&sched_id, false);
                            }
                        })
                        .await;
                        if ev.queue_id.is_empty() || ev.queue_id == "__all__" {
                            let _ = mgr.resume_all().await;
                        } else {
                            let _ = mgr.resume_queue(&ev.queue_id).await;
                        }
                    }
                    ScheduledEventKind::Stop => {
                        let store_c = mgr.store.clone();
                        let sched_id = ev.entry_id.clone();
                        let is_one_time = records
                            .iter()
                            .find(|r| r.id == sched_id)
                            .is_some_and(|r| {
                                r.kind.eq_ignore_ascii_case("onetime")
                                    || r.kind.eq_ignore_ascii_case("one_time")
                            });
                        let _ = tokio::task::spawn_blocking(move || {
                            let db = store_c.lock();
                            let _ = db.set_schedule_stop_pending(&sched_id, false);
                            if is_one_time {
                                let _ = db.set_schedule_enabled(&sched_id, false);
                            }
                        })
                        .await;
                        if ev.queue_id.is_empty() || ev.queue_id == "__all__" {
                            let _ = mgr.pause_all().await;
                        } else {
                            let _ = mgr.pause_queue(&ev.queue_id).await;
                        }
                        if ev.power_action != PowerAction::None {
                            let label = power_action_label(ev.power_action).to_string();
                            let deadline = chrono::Utc::now().timestamp().max(0) as u64
                                + POWER_COUNTDOWN_SECS;
                            *mgr.pending_power.lock() = Some((label.clone(), deadline));
                            mgr.emit_snapshot();
                            let mgr_p = mgr.clone();
                            mgr.runtime.spawn(async move {
                                tokio::time::sleep(Duration::from_secs(POWER_COUNTDOWN_SECS)).await;
                                let fire = {
                                    let mut guard = mgr_p.pending_power.lock();
                                    if guard.as_ref().map(|(a, _)| a.as_str()) == Some(label.as_str()) {
                                        guard.take();
                                        true
                                    } else {
                                        false
                                    }
                                };
                                if fire {
                                    if let Some(hook) = mgr_p.power_action_hook.lock().as_ref() {
                                        hook(&label, false);
                                    }
                                }
                                mgr_p.emit_snapshot();
                            });
                        }
                    }
                }
                // Brief guard to avoid spinning at identical second boundary.
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        });
    }

    /// Signals pause on all jobs, awaits worker handles up to `timeout`,
    /// truncates the WAL cleanly, and clears keep-awake.
    pub async fn shutdown_graceful(&self, timeout: Duration) {
        let jobs: Vec<(String, ActiveJob)> = self.jobs.lock().drain().collect();
        // Remember what the user did not stop, so the next start continues it.
        let mut interrupted = self.take_waiting_retries();
        let jobs: Vec<ActiveJob> = jobs
            .into_iter()
            .map(|(id, job)| {
                if !job.control.stopped() {
                    interrupted.push(id);
                }
                job.control.request_pause();
                job
            })
            .collect();
        let deadline = Instant::now() + timeout;
        for mut j in jobs {
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                break;
            }
            let _ = tokio::time::timeout(rem, &mut j.handle).await;
        }
        let host_recs: Vec<super::persist::HostLimitRecord> = self
            .host_limits
            .lock()
            .export_records()
            .into_iter()
            .map(|r| super::persist::HostLimitRecord {
                host: r.host,
                max_connections: r.max_connections,
                few_requests: r.few_requests,
                updated_at: r.updated_at,
            })
            .collect();
        let store_c = self.store.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let db = store_c.lock();
            for r in &host_recs {
                let _ = db.upsert_host_limit(r);
            }
            let _ = db.remember_for_next_start(&interrupted);
            let _ = db.wal_checkpoint_truncate();
        })
        .await;
        if let Some(hook) = self.keep_awake_hook.lock().as_ref() {
            hook(false);
        }
    }

    pub async fn pump(self: &Arc<Self>) -> Result<(), EngineError> {
        self.pump_sync();
        Ok(())
    }

    pub fn pump_sync(self: &Arc<Self>) {
        let global_max = self.settings.lock().max_concurrent.clamp(1, 8);
        loop {
            let active_total = self.jobs.lock().len() as u32;
            if active_total >= global_max {
                break;
            }
            let next_id = {
                let db = self.store.lock();
                let queues = db.list_queues().unwrap_or_default();
                let enabled_queues: HashMap<String, u32> = queues
                    .into_iter()
                    .filter(|q| q.enabled)
                    .map(|q| (q.id, q.max_concurrent.max(1)))
                    .collect();
                let active_ids: Vec<String> = self.jobs.lock().keys().cloned().collect();
                let mut per_queue_active: HashMap<String, u32> = HashMap::new();
                for aid in &active_ids {
                    let qid = db
                        .get_download(aid)
                        .ok()
                        .flatten()
                        .and_then(|r| r.queue_id)
                        .unwrap_or_else(|| "default".into());
                    *per_queue_active.entry(qid).or_insert(0) += 1;
                }
                let candidates = db.queued_ids().unwrap_or_default();
                let mut picked = None;
                for cid in candidates {
                    if self.jobs.lock().contains_key(&cid) {
                        continue;
                    }
                    let qid = db
                        .get_download(&cid)
                        .ok()
                        .flatten()
                        .and_then(|r| r.queue_id)
                        .unwrap_or_else(|| "default".into());
                    if let Some(&q_max) = enabled_queues.get(&qid) {
                        let q_cur = per_queue_active.get(&qid).copied().unwrap_or(0);
                        if q_cur < q_max {
                            picked = Some(cid);
                            break;
                        }
                    } else if qid == "default" {
                        // Fallback if default queue entry is somehow absent.
                        picked = Some(cid);
                        break;
                    }
                }
                picked
            };
            let Some(id) = next_id else { break };
            self.start_job(id);
        }
        self.busy_monitor_notify.notify_waiters();
        self.refresh_summary_counters();
    }

    fn start_job(self: &Arc<Self>, id: String) {
        let serial = self.serial_counter.fetch_add(1, Ordering::Relaxed);
        let control = JobControl::with_serial(serial);
        let settings = self.settings.lock().clone();
        self.live_progress.lock().remove(&id);
        let (queue_id, job_bps) = {
            let db = self.store.lock();
            let _ = db.set_status(&id, "downloading", None);
            let record = db.get_download(&id).ok().flatten();
            let job_bps = record.as_ref().map_or(0, |r| r.speed_limit_bps);
            let queue_id = record
                .and_then(|r| r.queue_id)
                .unwrap_or_else(|| "default".into());
            (queue_id, job_bps)
        };
        let client = self.client.lock().clone();
        let mut limiters = vec![self.global_limiter.clone()];
        if let Some(qlim) = self.queue_limiters.lock().get(&queue_id).cloned() {
            limiters.push(qlim);
        }
        // Every job gets one (0 = unlimited) so a limit set later reaches it.
        limiters.push(
            self.job_limiters
                .lock()
                .entry(id.clone())
                .or_insert_with(|| GcraLimiter::new(job_bps))
                .clone(),
        );

        let manager = self.clone();
        let store = self.store.clone();
        let budget = self.memory_budget.clone();
        let host_limits = self.host_limits.clone();
        let sensitive = self.sensitive_headers.clone();
        let (media_kind, manifest_body) = self
            .media_hints
            .lock()
            .get(&id)
            .cloned()
            .unwrap_or((None, None));
        let ctrl_run = control.clone();
        let id_run = id.clone();

        {
            let mut jobs = self.jobs.lock();
            let handle = self.runtime.spawn(async move {
                let progress_manager = manager.clone();
                let on_progress = Arc::new(move |view: DownloadView| {
                    {
                        let mut speeds = progress_manager.speeds.lock();
                        speeds.insert(view.id.clone(), (view.speed_bps, view.eta_secs));
                        let total_spd: u64 = speeds.values().map(|(s, _)| *s).sum();
                        progress_manager
                            .total_speed_bps
                            .store(total_spd, Ordering::Relaxed);
                    }
                    if view.status == "downloading" {
                        progress_manager
                            .live_progress
                            .lock()
                            .insert(view.id.clone(), (view.downloaded, view.total_size));
                    }
                    progress_manager.emit_snapshot();
                });
                let ctrl_end = ctrl_run.clone();
                let ctx = RunContext {
                    store,
                    client,
                    id: id_run.clone(),
                    control: ctrl_run,
                    settings,
                    budget,
                    limiters,
                    host_limits,
                    sensitive_headers: sensitive,
                    mirror_urls: Vec::new(),
                    media_kind,
                    manifest_body,
                    on_progress,
                };
                let result = run_download_with_ctx(ctx).await;
                let transient = matches!(&result, Err(e) if super::errors::is_transient(e))
                    && !ctrl_end.pause.load(Ordering::SeqCst)
                    && !ctrl_end.cancel.load(Ordering::SeqCst);

                // Serial-guarded cleanup so a stale exiting job never removes a restarted replacement (H-1).
                let removed_self = {
                    let mut jobs = manager.jobs.lock();
                    if jobs.get(&id_run).map(|j| j.serial) == Some(serial) {
                        jobs.remove(&id_run);
                        true
                    } else {
                        false
                    }
                };
                if removed_self {
                    manager.speeds.lock().remove(&id_run);
                    manager.live_progress.lock().remove(&id_run);
                    let store_c = manager.store.clone();
                    let id_c = id_run.clone();
                    let finished = tokio::task::spawn_blocking(move || {
                        store_c
                            .lock()
                            .get_download(&id_c)
                            .ok()
                            .flatten()
                            .map(|r| {
                                let status = r.status.clone();
                                (status, r.to_view(0, None))
                            })
                    })
                    .await
                    .ok()
                    .flatten();
                    if let Some((status, view)) = finished {
                        if status == "completed" || status == "cancelled" {
                            manager.media_hints.lock().remove(&id_run);
                        }
                        let will_retry = status == "error"
                            && transient
                            && manager.schedule_auto_retry(&id_run, view.downloaded, serial);
                        if !will_retry {
                            manager.auto_retries.lock().remove(&id_run);
                        }
                        if matches!(status.as_str(), "completed" | "error")
                            && !will_retry
                            && manager.settings.lock().notify_on_complete
                        {
                            (manager.on_complete)(view);
                        }
                    }
                    manager.refresh_summary_counters();
                    manager.emit_snapshot();
                    manager.pump_sync();
                }
            });
            jobs.insert(
                id,
                ActiveJob {
                    control,
                    handle,
                    serial,
                },
            );
        }
        self.refresh_summary_counters();
        self.emit_snapshot();
    }
}

fn parse_speed_mode(mode: &str) -> SpeedLimitMode {
    match mode.trim().to_ascii_lowercase().as_str() {
        "always" => SpeedLimitMode::Always,
        "when_busy" | "whenbusy" | "enabledwhenbusy" => SpeedLimitMode::EnabledWhenBusy,
        _ => SpeedLimitMode::Off,
    }
}

fn parse_hm(s: &str) -> Option<(u8, u8)> {
    let (h, m) = s.trim().split_once(':')?;
    let hh: u8 = h.trim().parse().ok()?;
    let mm: u8 = m.trim().parse().ok()?;
    if hh < 24 && mm < 60 {
        Some((hh, mm))
    } else {
        None
    }
}

fn record_to_schedule_entry(rec: &ScheduleRecord) -> Option<ScheduleEntry> {
    let kind = if rec.kind.eq_ignore_ascii_case("onetime")
        || rec.kind.eq_ignore_ascii_case("one_time")
    {
        ScheduleKind::OneTime
    } else {
        ScheduleKind::Weekly
    };
    let power_action = match rec
        .power_action
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "sleep" => PowerAction::Sleep,
        "hibernate" => PowerAction::Hibernate,
        "lock" => PowerAction::Lock,
        "shutdown" => PowerAction::Shutdown,
        _ => PowerAction::None,
    };
    let start_hm = rec
        .start_hm
        .as_deref()
        .and_then(parse_hm);
    let stop_hm = rec.stop_hm.as_deref().and_then(parse_hm);
    // Skip invalid schedule entries with neither start nor stop time.
    let effective_start = match (start_hm, stop_hm) {
        (Some(st), _) => st,
        (None, Some(_)) if !rec.stop_pending => return None,
        (None, Some(sp)) => sp,
        (None, None) => return None,
    };
    Some(ScheduleEntry {
        id: rec.id.clone(),
        queue_id: rec.queue_id.clone(),
        kind,
        start_hm: effective_start,
        stop_hm,
        days_mask: (rec.days_mask & 0x7F) as u8,
        one_time_ts: rec.one_time_ts,
        power_action,
        enabled: rec.enabled,
        stop_pending: rec.stop_pending,
    })
}

fn power_action_label(action: PowerAction) -> &'static str {
    match action {
        PowerAction::None => "none",
        PowerAction::Sleep => "sleep",
        PowerAction::Hibernate => "hibernate",
        PowerAction::Lock => "lock",
        PowerAction::Shutdown => "shutdown",
    }
}

#[cfg(test)]
mod tests {
    use super::super::persist::SegmentRecord;
    use super::*;

    #[test]
    fn settings_ui_preferences_round_trip_and_clamp() {
        let mut s = Settings {
            theme_mode: "invalid".into(),
            accent_color: "neon".into(),
            mica_enabled: false,
            ..Settings::default()
        };
        s = s.clamped();
        assert_eq!(s.theme_mode, "system");
        assert_eq!(s.accent_color, "blue");
        assert!(!s.mica_enabled);

        s.theme_mode = "light".into();
        s.accent_color = "violet".into();
        s.mica_enabled = true;
        let map: std::collections::BTreeMap<String, String> = s
            .to_map()
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect();
        let restored = Settings::from_map(&map);
        assert_eq!(restored.theme_mode, "light");
        assert_eq!(restored.accent_color, "violet");
        assert!(restored.mica_enabled);
    }

    #[tokio::test]
    async fn segments_snapshot_falls_back_to_store() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("mdm.sqlite")).unwrap();
        let rec = DownloadRecord {
            id: "dl-seg-test".into(),
            url: "https://example.com/file.bin".into(),
            final_url: "https://example.com/file.bin".into(),
            filename: "file.bin".into(),
            dest_path: dir.path().join("file.bin").to_string_lossy().into_owned(),
            total_size: Some(1024),
            downloaded: 512,
            status: "paused".into(),
            error: None,
            connections: 2,
            accept_ranges: true,
            etag: None,
            last_modified: None,
            cookies: None,
            referrer: None,
            user_agent: None,
            created_at: 1,
            updated_at: 1,
            category_id: None,
            queue_id: Some("default".into()),
            expected_checksum: None,
            source_url: None,
            min_speed_note: None,
            priority: 0,
            server_mtime: None,
            content_encoding: None,
            content_type: None,
            speed_limit_bps: 0,
            custom_headers_json: None,
            whole_file_md5: None,
            completed_at: None,
            media_meta_json: None,
            subtitles_json: None,
        };
        store.insert_download(&rec).unwrap();
        let segs = vec![
            SegmentRecord {
                download_id: rec.id.clone(),
                idx: 0,
                start_byte: 0,
                end_byte: 511,
                downloaded: 512,
            },
            SegmentRecord {
                download_id: rec.id.clone(),
                idx: 1,
                start_byte: 512,
                end_byte: 1023,
                downloaded: 0,
            },
        ];
        store.replace_segments(&rec.id, &segs).unwrap();

        let mgr = QueueManager::new(
            store,
            Settings::default(),
            tokio::runtime::Handle::current(),
            Arc::new(|| {}),
        )
        .unwrap();
        let snap = mgr.segments_snapshot(&rec.id);
        assert_eq!(snap.len(), 2);
        assert_eq!(snap[0].downloaded, 512);
        assert_eq!(snap[1].downloaded, 0);
        assert!(mgr.segments_snapshot("missing").is_empty());
    }

    #[tokio::test]
    async fn reuses_existing_english_category_folder_without_error() {
        let dir = tempfile::tempdir().unwrap();
        let archives_dir = dir.path().join("Archives");
        std::fs::create_dir_all(&archives_dir).unwrap();
        let existing_file = archives_dir.join("sample.zip");
        std::fs::write(&existing_file, b"existing").unwrap();

        let store = Store::open(&dir.path().join("mdm.sqlite")).unwrap();
        let settings = Settings {
            download_dir: dir.path().to_string_lossy().into_owned(),
            ..Settings::default()
        };
        let mgr = QueueManager::new(
            store,
            settings.clone(),
            tokio::runtime::Handle::current(),
            Arc::new(|| {}),
        )
        .unwrap();

        let req = DownloadRequest {
            url: "https://example.com/sample.zip".into(),
            filename: Some("sample.zip".into()),
            ..DownloadRequest::default()
        };
        let (_cat_id, resolved) = mgr
            .resolve_category_dir(&req, &settings, Some("sample.zip"))
            .await;
        assert_eq!(Path::new(&resolved), archives_dir.as_path());

        let probe = super::super::probe::ProbeResult {
            final_url: req.url.clone(),
            size: Some(1024),
            accept_ranges: true,
            filename: Some("sample.zip".into()),
            etag: None,
            last_modified: None,
            content_type: Some("application/zip".into()),
            content_encoding: None,
            whole_file_md5: None,
            strong_etag: None,
            is_web_page: false,
            is_browser_check: false,
        };
        let rec = prepare_record_with_dir(
            &mgr.store.lock(),
            &settings,
            req,
            &probe,
            Path::new(&resolved),
        )
        .unwrap();
        let dest_path = Path::new(&rec.dest_path);
        assert_eq!(dest_path.parent(), Some(archives_dir.as_path()));
        assert_ne!(dest_path, existing_file.as_path());
        assert_eq!(std::fs::read(&existing_file).unwrap(), b"existing");
    }

    #[test]
    fn resolve_folder_against_joins_relative_and_preserves_absolute() {
        let base = r"C:\Users\Test\Downloads";
        assert_eq!(resolve_folder_against(base, ""), base);
        assert_eq!(
            resolve_folder_against(base, "Videos"),
            Path::new(base).join("Videos").to_string_lossy()
        );
        let abs = r"D:\CustomVideos";
        assert_eq!(resolve_folder_against(base, abs), abs);
    }
}
