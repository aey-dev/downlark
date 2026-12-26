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

type BoolHook = Arc<dyn Fn(bool) + Send + Sync>;
type IdleHook = Arc<dyn Fn() -> bool + Send + Sync>;
type PowerHook = Arc<dyn Fn(&str, bool) + Send + Sync>;
type MediaHintMap = HashMap<String, (Option<String>, Option<String>)>;

pub struct QueueManager {
    pub store: Arc<Mutex<Store>>,
    pub settings: Arc<Mutex<Settings>>,
    jobs: Mutex<HashMap<String, ActiveJob>>,
    pub speeds: Mutex<HashMap<String, (u64, Option<u64>)>>,
    client: Mutex<Client>,
    global_limiter: Arc<GcraLimiter>,
    queue_limiters: Mutex<HashMap<String, Arc<GcraLimiter>>>,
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
    pending_power: Arc<Mutex<Option<(String, u64)>>>,
    shake_pending: Arc<AtomicBool>,
    runtime: tokio::runtime::Handle,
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

        let mgr = Arc::new(Self {
            store: Arc::new(Mutex::new(store)),
            settings: Arc::new(Mutex::new(clamped)),
            jobs: Mutex::new(HashMap::new()),
            speeds: Mutex::new(HashMap::new()),
            client: Mutex::new(client),
            global_limiter: GcraLimiter::new(init_rate),
            queue_limiters: Mutex::new(queue_limiters),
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
            pending_power: Arc::new(Mutex::new(None)),
            shake_pending: Arc::new(AtomicBool::new(false)),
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
        }
    }

    pub fn snapshot(&self) -> Result<Vec<DownloadView>, EngineError> {
        let store = self.store.lock();
        let mut views = views_from_store(&store)?;
        let speeds = self.speeds.lock();
        for view in &mut views {
            if let Some((speed, eta)) = speeds.get(&view.id) {
                view.speed_bps = *speed;
                view.eta_secs = *eta;
                view.total_speed_ready = true;
            }
        }
        Ok(views)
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
        let dest_dir = self.resolve_category_dir(&request, &settings, probed.filename.as_deref()).await;
        let record = tokio::task::spawn_blocking(move || {
            let db = store_c.lock();
            prepare_record_with_dir(&db, &settings, request, &probed, Path::new(&dest_dir))
        })
        .await
        .map_err(|e| EngineError::Message(e.to_string()))??;

        if let Some(auth) = ram_auth {
            self.sensitive_headers.set(record.id.clone(), auth);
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
        let dest_dir = self
            .resolve_category_dir(&request, &settings, Some(&guessed_name))
            .await;

        let now = chrono::Utc::now().timestamp();
        let id = uuid::Uuid::new_v4().to_string();
        let ram_auth = request.authorization.clone();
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
            category_id: request.category_id.clone(),
            queue_id: Some(queue_id.clone()),
            expected_checksum: request.expected_checksum.clone(),
            source_url: request.source_url.clone(),
            min_speed_note: None,
            priority: request.priority,
            server_mtime: None,
            content_encoding: None,
            content_type: request.content_type.clone(),
        };

        if let Some(auth) = ram_auth {
            self.sensitive_headers.set(id.clone(), auth);
        }
        if request.media_kind.is_some() || request.manifest_body.is_some() {
            self.media_hints.lock().insert(
                id.clone(),
                (request.media_kind.clone(), request.manifest_body.clone()),
            );
        }

        let store_c = self.store.clone();
        let rec_c = record.clone();
        let qid_c = queue_id.clone();
        let id_c = id.clone();
        let saved_record = tokio::task::spawn_blocking(move || -> Result<DownloadRecord, EngineError> {
            std::fs::create_dir_all(filename::long_path(Path::new(&dest_dir)))?;
            let db = store_c.lock();
            let unique = filename::unique_path(Path::new(&dest_dir), &rec_c.filename);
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
    ) -> String {
        if let Some(explicit) = request.dest_dir.as_deref().filter(|d| !d.trim().is_empty()) {
            return explicit.to_string();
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
            if !rule.folder.trim().is_empty() {
                let base = Path::new(&settings.download_dir);
                let p = Path::new(&rule.folder);
                if p.is_absolute() {
                    return rule.folder.clone();
                }
                return base.join(p).to_string_lossy().into_owned();
            }
        }
        settings.download_dir.clone()
    }

    pub async fn pause(&self, id: &str) -> Result<(), EngineError> {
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
                if record.status == "queued" {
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
        let store_c = self.store.clone();
        tokio::task::spawn_blocking(move || -> Result<(), EngineError> {
            let db = store_c.lock();
            let ids = db.ids_with_status("queued")?;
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
        let maybe_ctrl = self.jobs.lock().get(id).map(|j| j.control.clone());
        if let Some(control) = maybe_ctrl {
            control.request_cancel();
            self.await_job_exit(id).await;
            self.refresh_summary_counters();
            self.emit_snapshot();
            self.pump_sync();
            return Ok(());
        }
        let store_c = self.store.clone();
        let id_c = id.to_string();
        let dest = tokio::task::spawn_blocking(move || -> Result<Option<String>, EngineError> {
            let db = store_c.lock();
            let dest = db.get_download(&id_c)?.map(|r| r.dest_path);
            db.clear_cookies_for_download(&id_c)?;
            db.set_status(&id_c, "cancelled", None)?;
            Ok(dest)
        })
        .await
        .map_err(|e| EngineError::Message(e.to_string()))??;
        self.sensitive_headers.remove(id);
        self.media_hints.lock().remove(id);
        if let Some(path) = dest {
            let _ = std::fs::remove_file(filename::long_path(Path::new(&path)));
        }
        self.refresh_summary_counters();
        self.emit_snapshot();
        self.pump_sync();
        Ok(())
    }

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

    pub fn update_settings(&self, settings: Settings) -> Result<Settings, EngineError> {
        let next = settings.clamped();
        let proxy_changed;
        let http1_changed;
        let timeout_changed;
        {
            let prev = self.settings.lock();
            proxy_changed = prev.proxy_url != next.proxy_url;
            http1_changed = prev.http1_only != next.http1_only;
            timeout_changed = prev.read_timeout_secs != next.read_timeout_secs;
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
        self.refresh_summary_counters();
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

        if let Some(auth) = authorization {
            self.sensitive_headers.set(id.to_string(), auth);
        }
        {
            let store_c = self.store.clone();
            let id_c = id.to_string();
            let final_url = target.final_url.clone();
            let etag = target.etag.clone();
            let lm = target.last_modified.clone();
            tokio::task::spawn_blocking(move || -> Result<(), EngineError> {
                let db = store_c.lock();
                let probed = probe::ProbeResult {
                    final_url,
                    size: target.total_size.or(rec.total_size),
                    accept_ranges: rec.accept_ranges,
                    filename: None,
                    etag,
                    last_modified: lm,
                    content_type: rec.content_type,
                    content_encoding: rec.content_encoding,
                    whole_file_md5: target.whole_file_md5,
                    strong_etag: None,
                    is_web_page: false,
                    is_browser_check: false,
                };
                db.update_probe(&id_c, &probed)?;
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
        self.emit_snapshot();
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
                        let _ = mgr.resume_all().await;
                    }
                    ScheduledEventKind::Stop => {
                        let _ = mgr.pause_all().await;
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
        let jobs: Vec<ActiveJob> = self.jobs.lock().drain().map(|(_, j)| j).collect();
        for j in &jobs {
            j.control.request_pause();
        }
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
        let max = self.settings.lock().max_concurrent.clamp(1, 8);
        loop {
            let active = self.jobs.lock().len() as u32;
            if active >= max {
                break;
            }
            let next_id = {
                let store = self.store.lock();
                store.queued_ids().ok().and_then(|ids| ids.into_iter().next())
            };
            let Some(id) = next_id else { break };
            if self.jobs.lock().contains_key(&id) {
                break;
            }
            self.start_job(id);
        }
        self.refresh_summary_counters();
    }

    fn start_job(self: &Arc<Self>, id: String) {
        let serial = self.serial_counter.fetch_add(1, Ordering::Relaxed);
        let control = JobControl::with_serial(serial);
        let settings = self.settings.lock().clone();
        let queue_id = {
            let db = self.store.lock();
            let _ = db.set_status(&id, "downloading", None);
            db.get_download(&id)
                .ok()
                .flatten()
                .and_then(|r| r.queue_id)
                .unwrap_or_else(|| "default".into())
        };
        let client = self.client.lock().clone();
        let mut limiters = vec![self.global_limiter.clone()];
        if let Some(qlim) = self.queue_limiters.lock().get(&queue_id).cloned() {
            limiters.push(qlim);
        }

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
                    progress_manager.emit_snapshot();
                });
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
                let _ = run_download_with_ctx(ctx).await;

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
                        if status == "completed" && manager.settings.lock().notify_on_complete {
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
        .and_then(parse_hm)
        .unwrap_or((0, 0));
    let stop_hm = rec.stop_hm.as_deref().and_then(parse_hm);
    Some(ScheduleEntry {
        id: rec.id.clone(),
        queue_id: rec.queue_id.clone(),
        kind,
        start_hm,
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
        let resolved = mgr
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
}
