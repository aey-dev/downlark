mod downloads;
mod format;
mod inspector;
mod modals;
mod scheduler;
mod settings;
mod sidebar;
mod theme;
mod tray;
mod widgets;

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{Key, ViewportBuilder, ViewportCommand};
use parking_lot::Mutex;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use crate::engine::checksum::ExpectedChecksum;
use crate::engine::errors::{ErrorAction, ErrorGuidance};
use crate::engine::persist::{CategoryRecord, QueueRecord, ScheduleRecord, SegmentRecord};
use crate::engine::queue::{QueueManager, QueueMoveOp};
use crate::engine::{DownloadRequest, DownloadView, Settings};
use crate::platform;

use theme::{AccentPreset, ThemeMode, ThemePalette};
use widgets::{ToastItem, ToastKind};

const TRAY_UPDATE_INTERVAL: Duration = Duration::from_secs(1);
const HIDDEN_PAINT_INTERVAL: Duration = Duration::from_millis(700);
const SPEED_SAMPLE_INTERVAL: Duration = Duration::from_millis(500);
const MAX_SPEED_SAMPLES: usize = 60;
const APP_ICON_PNG: &[u8] = include_bytes!("../../icons/256x256.png");

#[derive(Debug, Clone)]
pub enum UiEvent {
    ShowWindow,
    QuitApp,
    Toast(ToastKind, String),
    ErrorBanner(Option<String>, String),
    ClipboardSuggestion(String),
    PickedDownloadDir(String),
    PickedNewDestDir(String),
    PickedCategoryDir(String, String),
    PickedCaptureDir(String),
    PickedFfmpegPath(String),
    PickedYtdlpPath(String),
    PickedDenoPath(String),
    CapturePrompt(Box<DownloadRequest>),
    CaptureStarted {
        probe_id: u64,
        result: Result<Box<DownloadView>, String>,
    },
    CapturePreProbeDone {
        probe_id: u64,
        filename: Option<String>,
        size: Option<u64>,
        accept_ranges: bool,
    },
    CaptureQualitiesReady {
        probe_id: u64,
        title: Option<String>,
        options: Vec<crate::engine::external::YtDlpQualityOption>,
        error: Option<String>,
    },
    DuplicateWarning(String),
    SystemThemeChanged(bool),
    RefreshNeeded,
    HashesComputed {
        id: String,
        sha256: String,
        sha1: String,
        md5: String,
    },
    ToolsStatusReady(Vec<(String, Option<crate::engine::external::ToolInfo>)>),
    HostLimitsReady(Vec<crate::engine::persist::HostLimitRecord>),
    BrowsersReady(Vec<mdm_proto::registration::BrowserRegistrationStatus>),
    UpdateCheckResult(Result<Box<crate::updater::ReleaseInfo>, String>),
    AppUpdateProgress(f32, String),
    AppUpdateReady(Result<crate::updater::StagedUpdate, String>),
    ToolInstallProgress {
        tool: String,
        progress: f32,
        label: String,
    },
    ToolInstallDone {
        tool: String,
        result: Result<String, String>,
    },
    ExtensionActionDone(Result<String, String>),
    MediaInspected(crate::engine::media::MediaInspection),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NavSection {
    Downloads,
    Scheduler,
    Queue(String),
    Category(String),
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortCol {
    Created,
    Filename,
    Size,
    Progress,
    Speed,
    Status,
}

impl SortCol {
    pub const ALL: [Self; 6] = [
        Self::Created,
        Self::Filename,
        Self::Size,
        Self::Progress,
        Self::Speed,
        Self::Status,
    ];

    pub fn label_lang(self, lang: crate::i18n::Lang) -> &'static str {
        match self {
            Self::Created => crate::i18n::t(lang, "Eklenme", "Added"),
            Self::Filename => crate::i18n::t(lang, "Ad", "Name"),
            Self::Size => crate::i18n::t(lang, "Boyut", "Size"),
            Self::Progress => crate::i18n::t(lang, "İlerleme", "Progress"),
            Self::Speed => crate::i18n::t(lang, "Hız", "Speed"),
            Self::Status => crate::i18n::t(lang, "Durum", "Status"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowAction {
    Pause,
    Resume,
    Retry,
    Refresh,
    SpeedLimit(u64),
    Checksum,
    MoveTop,
    MoveUp,
    MoveDown,
    MoveBottom,
    Open,
    OpenWith,
    Reveal,
    CopyUrl,
    CopyPath,
    Cancel,
    Remove,
    DeleteFromDisk,
}

#[derive(Default)]
pub struct StatusCounts {
    pub all: usize,
    pub downloading: usize,
    pub queued: usize,
    pub paused: usize,
    pub completed: usize,
    pub error: usize,
}

pub struct NewDownloadState {
    pub open: bool,
    pub focus_url: bool,
    pub mode: usize,
    pub url_text: String,
    pub batch_text: String,
    pub filename: String,
    pub dest_dir: String,
    pub connections: u32,
    pub queue_index: usize,
    pub category_index: usize,
    pub priority_index: usize,
    pub speed_limit_kbps: String,
    pub checksum: String,
    pub referer: String,
    pub cookie: String,
    pub custom_headers: String,
    pub authorization: String,
    pub media_mode: bool,
    pub duplicate_warning: String,
    pub advanced_open: bool,
}

impl Default for NewDownloadState {
    fn default() -> Self {
        Self {
            open: false,
            focus_url: false,
            mode: 0,
            url_text: String::new(),
            batch_text: String::new(),
            filename: String::new(),
            dest_dir: String::new(),
            connections: 8,
            queue_index: 0,
            category_index: 0,
            priority_index: 1,
            speed_limit_kbps: "0".into(),
            checksum: String::new(),
            referer: String::new(),
            cookie: String::new(),
            custom_headers: String::new(),
            authorization: String::new(),
            media_mode: false,
            duplicate_warning: String::new(),
            advanced_open: false,
        }
    }
}

#[derive(Default)]
pub struct RefreshModalState {
    pub open: bool,
    pub target_id: String,
    pub target_name: String,
    pub new_url: String,
    pub cookies: String,
    pub referrer: String,
    pub auth: String,
}

pub struct ScheduleFormState {
    pub open: bool,
    pub editing_id: Option<String>,
    pub queue_index: usize,
    pub kind_index: usize,
    pub days_mask: u8,
    pub one_time_date: String,
    pub start_hm: String,
    pub stop_hm: String,
    pub power_index: usize,
}

impl Default for ScheduleFormState {
    fn default() -> Self {
        Self {
            open: false,
            editing_id: None,
            queue_index: 0,
            kind_index: 0,
            days_mask: 0x7F,
            one_time_date: chrono::Local::now().format("%Y-%m-%d").to_string(),
            start_hm: "02:00".into(),
            stop_hm: "07:00".into(),
            power_index: 0,
        }
    }
}

pub struct QueueModalState {
    pub open: bool,
    pub editing_id: Option<String>,
    pub name: String,
    pub concurrent: String,
    pub speed_kbps: String,
}

impl Default for QueueModalState {
    fn default() -> Self {
        Self {
            open: false,
            editing_id: None,
            name: String::new(),
            concurrent: "2".into(),
            speed_kbps: "0".into(),
        }
    }
}

#[derive(Default)]
pub struct CategoryModalState {
    pub open: bool,
    pub editing_id: Option<String>,
    pub name: String,
    pub folder: String,
    pub extensions: String,
    pub url_patterns: String,
}

pub struct SettingsDraft {
    pub dirty: bool,
    pub download_dir: String,
    pub connections: u32,
    pub max_concurrent: u32,
    pub speed_limit_kbps: String,
    pub speed_mode_index: usize,
    pub duplicate_index: usize,
    pub proxy_url: String,
    pub http1_only: bool,
    pub read_timeout_secs: String,
    pub memory_budget_mb: String,
    pub start_with_windows: bool,
    pub clipboard_watch: bool,
    pub notify_on_complete: bool,
    pub keep_awake: bool,
    pub apply_server_timestamp: bool,
    pub defender_scan_on_complete: bool,
    pub capture_enabled: bool,
    pub min_capture_kb: String,
    pub hold_to_capture: bool,
    pub allow_incognito_capture: bool,
    pub excluded_sites: String,
    pub custom_ffmpeg_path: String,
    pub custom_ytdlp_path: String,
    pub custom_deno_path: String,
    pub post_complete_command: String,
    pub language_index: usize,
    pub user_agent: String,
    pub extra_chromium_ids: String,
    pub check_updates_on_start: bool,
    pub confirm_browser_capture: bool,
}

#[derive(Debug, Clone)]
pub struct CategoryDraft {
    pub name: String,
    pub folder: String,
    pub extensions: String,
    pub url_patterns: String,
}

pub struct CapturePromptItem {
    pub request: DownloadRequest,
    pub filename: String,
    pub category_index: usize, // 0 = Default/None, 1.. = app.categories[i-1]
    pub dest_dir: String,
    pub total_size: Option<u64>,
    pub accept_ranges: Option<bool>,
    pub probing: bool,
    pub dont_ask_again: bool,
    pub needs_media_tools: bool,
    pub is_ytdlp: bool,
    pub quality_options: Vec<crate::engine::external::YtDlpQualityOption>,
    pub selected_quality: usize, // 0 = Best Auto, 1.. = quality_options[i-1]
    pub quality_error: Option<String>,
    pub probe_id: u64,
}

#[derive(Default)]
pub struct CapturePromptState {
    pub queue: VecDeque<DownloadRequest>,
    pub active: Option<CapturePromptItem>,
    pub next_probe_id: u64,
    pub windows: Vec<ProgressWindow>,
}

/// Small window of a download started from the capture prompt; same OS window as the prompt.
pub struct ProgressWindow {
    pub probe_id: u64,
    pub download_id: Option<String>,
    pub filename: String,
    pub site: String,
    pub view: Option<DownloadView>,
    pub segments: Vec<SegmentRecord>,
    pub error: Option<String>,
    pub confirm_cancel: bool,
    pub confirm_open: bool,
}

pub fn capture_viewport_id(probe_id: u64) -> egui::ViewportId {
    egui::ViewportId::from_hash_of(("mdm_capture_prompt", probe_id))
}

pub fn url_site(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .unwrap_or_else(|| url.to_string())
}

impl SettingsDraft {
    fn from_settings(s: &Settings) -> Self {
        let speed_mode_index = match s.speed_limit_mode.as_str() {
            "always" => 1,
            "when_busy" => 2,
            _ => 0,
        };
        let duplicate_index = match s.duplicate_strategy.as_str() {
            "overwrite" => 1,
            "skip" => 2,
            _ => 0,
        };
        let language_index = match s.language.as_str() {
            "tr" => 1,
            "en" => 2,
            _ => 0,
        };
        Self {
            dirty: false,
            download_dir: s.download_dir.clone(),
            connections: s.connections,
            max_concurrent: s.max_concurrent,
            speed_limit_kbps: (s.speed_limit_bps / 1024).to_string(),
            speed_mode_index,
            duplicate_index,
            proxy_url: s.proxy_url.clone(),
            http1_only: s.http1_only,
            read_timeout_secs: s.read_timeout_secs.to_string(),
            memory_budget_mb: s.memory_budget_mb.to_string(),
            start_with_windows: s.start_with_windows,
            clipboard_watch: s.clipboard_watch,
            notify_on_complete: s.notify_on_complete,
            keep_awake: s.keep_awake,
            apply_server_timestamp: s.apply_server_timestamp,
            defender_scan_on_complete: s.defender_scan_on_complete,
            capture_enabled: s.capture_enabled,
            min_capture_kb: s.min_capture_size_kb.to_string(),
            hold_to_capture: s.hold_to_capture,
            allow_incognito_capture: s.allow_incognito_capture,
            excluded_sites: s.excluded_sites.join(", "),
            custom_ffmpeg_path: s.custom_ffmpeg_path.clone(),
            custom_ytdlp_path: s.custom_ytdlp_path.clone(),
            custom_deno_path: s.custom_deno_path.clone(),
            post_complete_command: s.post_complete_command.clone(),
            language_index,
            user_agent: s.user_agent.clone(),
            extra_chromium_ids: s.extra_chromium_ids.join(", "),
            check_updates_on_start: s.check_updates_on_start,
            confirm_browser_capture: s.confirm_browser_capture,
        }
    }
}

pub struct UiBridge {
    egui_ctx: Mutex<Option<egui::Context>>,
    hwnd: AtomicIsize,
    window_visible: AtomicBool,
    show_requested: Arc<AtomicBool>,
    force_quit: AtomicBool,
    needs_reveal_sync: AtomicBool,
    dirty: AtomicBool,
    snapshot_dirty: AtomicBool,
    /// Progress windows need repaints even while the main window is hidden.
    progress_open: AtomicBool,
    event_tx: mpsc::Sender<UiEvent>,
    tray: Mutex<Option<tray::TrayHandle>>,
    manager: Arc<QueueManager>,
    last_tray_update: Mutex<Option<Instant>>,
    last_tray_tooltip: Mutex<String>,
}

impl UiBridge {
    /// Coalesces engine refresh bursts properly (`dirty` cleared only when consumed),
    /// updates tray tooltip strictly from lock-free `active_summary()` at <= 1 Hz
    /// (resetting immediately to idle when active count drops to 0),
    /// and skips all SQLite/UI repaints when hidden.
    pub fn request_refresh(&self) {
        self.snapshot_dirty.store(true, Ordering::Release);

        // Update tray tooltip BEFORE coalescing early-return so completion events are never dropped.
        let (dl, queued, speed) = self.manager.active_summary();
        let active = dl + queued;
        let next_tip = if active == 0 {
            "Downlark".to_string()
        } else {
            let lang = crate::i18n::resolve_lang(&self.manager.settings.lock().language);
            format!(
                "Downlark · {active} {} · {}",
                crate::i18n::t(lang, "aktif", "active"),
                format::format_speed(speed)
            )
        };
        let needs_idle_reset = active == 0 && *self.last_tray_tooltip.lock() != next_tip;
        let now = Instant::now();
        let should_tray = if needs_idle_reset {
            *self.last_tray_update.lock() = Some(now);
            true
        } else {
            let mut last = self.last_tray_update.lock();
            if last
                .map(|t| now.saturating_duration_since(t) >= TRAY_UPDATE_INTERVAL)
                .unwrap_or(true)
            {
                *last = Some(now);
                true
            } else {
                false
            }
        };
        if should_tray {
            let changed = {
                let mut prev = self.last_tray_tooltip.lock();
                if *prev != next_tip {
                    *prev = next_tip.clone();
                    true
                } else {
                    false
                }
            };
            if changed {
                if let Some(tray) = self.tray.lock().as_ref() {
                    tray.update_tooltip(next_tip);
                }
            }
        }

        if self.dirty.swap(true, Ordering::AcqRel) {
            return;
        }

        if self.hwnd.load(Ordering::SeqCst) != 0 && self.show_requested.swap(false, Ordering::SeqCst) {
            self.dirty.store(false, Ordering::Release);
            self.reveal_window();
            return;
        }

        if !self.progress_open.load(Ordering::Acquire) && !self.is_visible_live() {
            self.dirty.store(false, Ordering::Release);
            return;
        }

        if let Some(ctx) = self.egui_ctx.lock().as_ref() {
            ctx.request_repaint();
        }
        self.dirty.store(false, Ordering::Release);
    }

    pub fn request_quit(&self) {
        let (dl, _, _) = self.manager.active_summary();
        let _ = self.event_tx.send(UiEvent::QuitApp);
        if dl > 0 {
            self.reveal_window();
        } else {
            self.force_quit.store(true, Ordering::SeqCst);
            if let Some(ctx) = self.egui_ctx.lock().as_ref() {
                ctx.send_viewport_cmd(ViewportCommand::Close);
                ctx.request_repaint();
            }
            platform::post_close_hwnd(self.hwnd.load(Ordering::SeqCst));
        }
    }

    pub fn reveal_window(&self) {
        self.window_visible.store(true, Ordering::SeqCst);
        self.snapshot_dirty.store(true, Ordering::Release);
        self.needs_reveal_sync.store(true, Ordering::SeqCst);
        if let Some(ctx) = self.egui_ctx.lock().as_ref() {
            ctx.send_viewport_cmd(ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(ViewportCommand::Focus);
            ctx.request_repaint();
        }
        let hwnd = self.hwnd.load(Ordering::SeqCst);
        platform::show_and_focus_hwnd(hwnd);
    }

    pub fn hide_window(&self) {
        self.window_visible.store(false, Ordering::SeqCst);
        if let Some(ctx) = self.egui_ctx.lock().as_ref() {
            ctx.send_viewport_cmd(ViewportCommand::Visible(false));
        }
        let hwnd = self.hwnd.load(Ordering::SeqCst);
        platform::hide_hwnd(hwnd);
    }

    pub fn is_visible_live(&self) -> bool {
        if !self.window_visible.load(Ordering::SeqCst) {
            return false;
        }
        let hwnd = self.hwnd.load(Ordering::SeqCst);
        if hwnd == 0 {
            return true;
        }
        platform::is_hwnd_visible_and_not_minimized(hwnd)
    }

    pub fn post_clipboard_url(&self, url: String) {
        let _ = self.event_tx.send(UiEvent::ClipboardSuggestion(url));
        if self.is_visible_live() {
            if let Some(ctx) = self.egui_ctx.lock().as_ref() {
                ctx.request_repaint();
            }
        }
    }

    pub fn post_capture_prompt(&self, req: DownloadRequest) {
        let _ = self.event_tx.send(UiEvent::CapturePrompt(Box::new(req)));
        if let Some(ctx) = self.egui_ctx.lock().as_ref() {
            ctx.request_repaint();
        }
        platform::wake_hwnd(self.hwnd.load(Ordering::SeqCst));
    }

    fn take_snapshot_dirty(&self) -> bool {
        self.snapshot_dirty.swap(false, Ordering::AcqRel)
    }
}

pub struct MdmApp {
    pub manager: Arc<QueueManager>,
    pub bridge: Arc<UiBridge>,
    pub clipboard_enabled: Arc<AtomicBool>,
    event_rx: mpsc::Receiver<UiEvent>,
    event_tx: mpsc::Sender<UiEvent>,
    theme_watcher: Option<platform::ThemeWatcherHandle>,

    pub theme_mode: ThemeMode,
    pub accent_preset: AccentPreset,
    pub system_light: bool,
    pub mica_requested: bool,
    pub mica_active: bool,
    pub lang: crate::i18n::Lang,
    pub palette: ThemePalette,
    pub logo_texture: Option<egui::TextureHandle>,
    pub taskbar: platform::TaskbarProgress,
    needs_chrome_apply: bool,
    quitting: bool,
    pub confirm_quit_open: bool,
    pub confirm_delete: Option<(Vec<String>, bool)>, // (ids, delete_from_disk)
    pub auth_modal: Option<(String, String, String, bool)>, // (id, user, pass, is_proxy)
    pub media_picker: Option<crate::engine::media::MediaInspection>,
    pub computed_hashes: Option<(String, String, String, String)>, // (id, sha256, sha1, md5)
    pub tools_status: Vec<(String, Option<crate::engine::external::ToolInfo>)>,
    pub host_limits_list: Vec<crate::engine::persist::HostLimitRecord>,
    pub browsers_status: Vec<mdm_proto::registration::BrowserRegistrationStatus>,
    pub update_status: Option<String>,
    pub latest_release: Option<crate::updater::ReleaseInfo>,
    pub app_update_progress: Option<(f32, String)>,
    pub tool_install_progress: HashMap<String, (f32, String)>,
    pub extension_action_busy: bool,
    pub capture_prompt: CapturePromptState,
    capture_kick: bool,
    last_hidden_paint: Option<Instant>,
    pub category_drafts: HashMap<String, CategoryDraft>,
    pub error_banner_target_id: Option<String>,
    pub inspector_edit_checksum: String,
    pub inspector_edit_speed_kbps: String,
    /// Download and limit the speed field was last filled from.
    pub inspector_speed_source: Option<(String, u64)>,
    pub inspector_show_raw_error: bool,
    last_selected_id_for_segs: Option<String>,

    pub nav: NavSection,
    pub status_filter: String,
    pub search: String,
    pub search_input_id: Option<egui::Id>,
    pub request_search_focus: bool,
    pub sort_col: SortCol,
    pub sort_asc: bool,
    pub queues_expanded: bool,
    pub categories_expanded: bool,

    pub snapshot: Vec<DownloadView>,
    pub queues: Vec<QueueRecord>,
    pub categories: Vec<CategoryRecord>,
    pub schedules: Vec<ScheduleRecord>,
    pub selected_id: Option<String>,
    pub selected_ids: BTreeSet<String>,
    pub selected_segments: Vec<SegmentRecord>,
    pub inspector_open: bool,

    pub speed_limit_index: i32,
    pub global_speed_samples: VecDeque<u64>,
    pub per_item_speed_samples: HashMap<String, VecDeque<u64>>,
    last_speed_sample: Instant,

    pub error_banner: Option<ErrorGuidance>,
    pub clipboard_suggestion: Option<String>,
    pub confirm_open: Option<(String, String)>,
    pub toasts: Vec<ToastItem>,
    next_toast_id: u64,

    pub new_dialog: NewDownloadState,
    pub refresh_modal: RefreshModalState,
    pub schedule_form: ScheduleFormState,
    pub queue_modal: QueueModalState,
    pub category_modal: CategoryModalState,
    pub settings_tab: usize,
    pub settings_draft: SettingsDraft,

    dropped_urls_checked: bool,
    last_dup_check_at: Option<Instant>,
    dup_check_pending: bool,
    startup_update_checked: bool,
    last_window_state_json: String,
    last_window_state_save: Instant,
    window_state_restored: bool,
}

impl MdmApp {
    #[allow(clippy::too_many_arguments)]
    fn new(
        cc: &eframe::CreationContext<'_>,
        manager: Arc<QueueManager>,
        bridge: Arc<UiBridge>,
        clipboard_enabled: Arc<AtomicBool>,
        event_tx: mpsc::Sender<UiEvent>,
        event_rx: mpsc::Receiver<UiEvent>,
        start_hidden: bool,
    ) -> Self {
        theme::install_fonts(&cc.egui_ctx);

        let hwnd_raw = cc
            .window_handle()
            .ok()
            .and_then(|h| match h.as_raw() {
                RawWindowHandle::Win32(w) => Some(w.hwnd.get()),
                _ => None,
            })
            .unwrap_or(0);
        bridge.hwnd.store(hwnd_raw, Ordering::SeqCst);
        *bridge.egui_ctx.lock() = Some(cc.egui_ctx.clone());

        let settings = manager.settings.lock().clone();
        let theme_mode = ThemeMode::parse(&settings.theme_mode);
        let accent_preset = AccentPreset::parse(&settings.accent_color);
        let system_light = platform::is_apps_light_theme();
        let mica_requested = settings.mica_enabled;
        let dark = theme_mode.is_dark(system_light);
        let mica_active = platform::apply_win32_window_chrome(hwnd_raw, dark, mica_requested);
        let palette = ThemePalette::build(dark, accent_preset, mica_active);
        theme::apply_egui_style(&cc.egui_ctx, &palette);
        let logo_texture = load_logo_texture(&cc.egui_ctx);

        // Always consume the request: a leftover one would raise the window on the first download.
        let show_requested = bridge.show_requested.swap(false, Ordering::SeqCst);
        let should_start_visible = !start_hidden || show_requested;
        if !should_start_visible {
            bridge.hide_window();
        } else {
            bridge.window_visible.store(true, Ordering::SeqCst);
        }

        let tx_theme = event_tx.clone();
        let ctx_theme = cc.egui_ctx.clone();
        let theme_watcher = platform::spawn_app_theme_watcher(Arc::new(move |is_light| {
            let _ = tx_theme.send(UiEvent::SystemThemeChanged(is_light));
            ctx_theme.request_repaint();
        }));

        let speed_limit_index = format::speed_limit_index_for_bps(settings.speed_limit_bps);
        let lang = crate::i18n::resolve_lang(&settings.language);
        let draft = SettingsDraft::from_settings(&settings);
        let snapshot = manager.snapshot().unwrap_or_default();
        let queues = manager.list_queues().unwrap_or_default();
        let categories = manager.list_categories().unwrap_or_default();
        let schedules = manager.list_schedules().unwrap_or_default();
        let mut taskbar = platform::TaskbarProgress::new();
        taskbar.set_hwnd(hwnd_raw);
        let browsers_status = mdm_proto::registration::detect_browsers_and_status(&crate::manifest_dir());
        let host_limits_list = manager.list_host_limits().unwrap_or_default();
        let ws = serde_json::from_str::<serde_json::Value>(&settings.window_state_json).ok();
        let init_inspector_open = ws
            .as_ref()
            .and_then(|v| v.get("inspectorOpen"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let init_sort_asc = ws
            .as_ref()
            .and_then(|v| v.get("sortAsc"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let init_sort_col = ws
            .as_ref()
            .and_then(|v| v.get("sortCol"))
            .and_then(|v| v.as_u64())
            .and_then(|i| SortCol::ALL.get(i as usize).copied())
            .unwrap_or(SortCol::Created);
        let init_ws_json = settings.window_state_json.clone();

        Self {
            manager,
            bridge,
            clipboard_enabled,
            event_rx,
            event_tx,
            theme_watcher: Some(theme_watcher),
            theme_mode,
            accent_preset,
            system_light,
            mica_requested,
            mica_active,
            lang,
            palette,
            logo_texture,
            taskbar,
            needs_chrome_apply: false,
            quitting: false,
            confirm_quit_open: false,
            confirm_delete: None,
            auth_modal: None,
            media_picker: None,
            computed_hashes: None,
            tools_status: Vec::new(),
            host_limits_list,
            browsers_status,
            update_status: None,
            latest_release: None,
            app_update_progress: None,
            tool_install_progress: HashMap::new(),
            extension_action_busy: false,
            capture_prompt: CapturePromptState::default(),
            capture_kick: false,
            last_hidden_paint: None,
            category_drafts: HashMap::new(),
            error_banner_target_id: None,
            inspector_edit_checksum: String::new(),
            inspector_edit_speed_kbps: String::new(),
            inspector_speed_source: None,
            inspector_show_raw_error: false,
            last_selected_id_for_segs: None,
            nav: NavSection::Downloads,
            status_filter: "all".into(),
            search: String::new(),
            search_input_id: None,
            request_search_focus: false,
            sort_col: init_sort_col,
            sort_asc: init_sort_asc,
            queues_expanded: true,
            categories_expanded: true,
            snapshot,
            queues,
            categories,
            schedules,
            selected_id: None,
            selected_ids: BTreeSet::new(),
            selected_segments: Vec::new(),
            inspector_open: init_inspector_open,
            speed_limit_index,
            global_speed_samples: VecDeque::with_capacity(MAX_SPEED_SAMPLES),
            per_item_speed_samples: HashMap::new(),
            last_speed_sample: Instant::now(),
            error_banner: None,
            clipboard_suggestion: None,
            confirm_open: None,
            toasts: Vec::new(),
            next_toast_id: 1,
            new_dialog: NewDownloadState::default(),
            refresh_modal: RefreshModalState::default(),
            schedule_form: ScheduleFormState::default(),
            queue_modal: QueueModalState::default(),
            category_modal: CategoryModalState::default(),
            settings_tab: 0,
            settings_draft: draft,
            dropped_urls_checked: false,
            last_dup_check_at: None,
            dup_check_pending: false,
            startup_update_checked: false,
            last_window_state_json: init_ws_json,
            last_window_state_save: Instant::now(),
            window_state_restored: false,
        }
    }

    pub fn focus_downloads(&mut self) {
        self.refresh_snapshot_now();
    }

    pub fn refresh_snapshot_now(&mut self) {
        if let Ok(snap) = self.manager.snapshot() {
            self.snapshot = snap;
        }
        if let Some(sel) = self.selected_id.clone() {
            if self.snapshot.iter().any(|d| d.id == sel) {
                self.selected_segments = self.manager.segments_snapshot(&sel);
            } else {
                self.selected_id = None;
                self.selected_segments.clear();
                self.inspector_open = false;
            }
        }
        self.selected_ids
            .retain(|id| self.snapshot.iter().any(|d| &d.id == id));
        self.per_item_speed_samples
            .retain(|id, _| self.snapshot.iter().any(|d| &d.id == id && d.status != "cancelled"));
    }

    pub fn reload_management_lists(&mut self) {
        if let Ok(qs) = self.manager.list_queues() {
            self.queues = qs;
        }
        if let Ok(cs) = self.manager.list_categories() {
            self.categories = cs;
        }
        if let Ok(ss) = self.manager.list_schedules() {
            self.schedules = ss;
        }
        if let NavSection::Queue(qid) = &self.nav {
            if !self.queues.iter().any(|q| &q.id == qid) {
                self.nav = NavSection::Downloads;
            }
        }
        if let NavSection::Category(cid) = &self.nav {
            if !self.categories.iter().any(|c| &c.id == cid) {
                self.nav = NavSection::Downloads;
            }
        }
    }

    pub fn push_toast(&mut self, kind: ToastKind, text: impl Into<String>) {
        let id = self.next_toast_id;
        self.next_toast_id = self.next_toast_id.wrapping_add(1);
        self.toasts.push(ToastItem {
            id,
            text: text.into(),
            kind,
            created_at: Instant::now(),
        });
        if self.toasts.len() > 6 {
            self.toasts.remove(0);
        }
    }

    pub fn set_error_banner_for(&mut self, target_id: Option<String>, message: &str) {
        self.error_banner_target_id = target_id;
        self.error_banner = Some(crate::engine::errors::describe_error_text_lang(message, self.lang));
    }

    pub fn execute_error_banner_action(&mut self, action: ErrorAction) {
        let target = self.error_banner_target_id.take().or_else(|| self.selected_id.clone());
        self.error_banner = None;
        match action {
            ErrorAction::Retry => {
                if let Some(id) = target {
                    self.perform_row_action(&id, RowAction::Retry);
                }
            }
            ErrorAction::RefreshLink => {
                if let Some(id) = target {
                    self.perform_row_action(&id, RowAction::Refresh);
                }
            }
            ErrorAction::EditAuth => {
                if let Some(id) = target {
                    self.auth_modal = Some((id, String::new(), String::new(), false));
                }
            }
            ErrorAction::OpenSettings | ErrorAction::CheckDisk => {
                self.nav = NavSection::Settings;
                self.sync_settings_draft();
            }
            ErrorAction::OpenInBrowser => {
                if let Some(url) = target
                    .and_then(|id| self.snapshot.iter().find(|d| d.id == id))
                    .map(|d| d.url.clone())
                {
                    platform::open_http_url(&url);
                }
            }
            ErrorAction::None => {}
        }
    }

    pub fn refresh_diagnostics_async(&self) {
        let mgr = self.manager.clone();
        let tx = self.event_tx.clone();
        mgr.clone().spawn(async move {
            let tools = tokio::task::spawn_blocking(move || mgr.detect_tools_status())
                .await
                .unwrap_or_default();
            let _ = tx.send(UiEvent::ToolsStatusReady(tools));
        });
        let m2 = self.manager.clone();
        let tx2 = self.event_tx.clone();
        m2.clone().spawn(async move {
            let limits = m2.list_host_limits().unwrap_or_default();
            let _ = tx2.send(UiEvent::HostLimitsReady(limits));
        });
        let tx3 = self.event_tx.clone();
        self.manager.clone().spawn(async move {
            let b = tokio::task::spawn_blocking(|| {
                mdm_proto::registration::detect_browsers_and_status(&crate::manifest_dir())
            })
            .await
            .unwrap_or_default();
            let _ = tx3.send(UiEvent::BrowsersReady(b));
        });
    }

    pub fn check_for_updates_async(&mut self) {
        self.update_status = Some(crate::i18n::t(self.lang, "Kontrol ediliyor…", "Checking…").into());
        let tx = self.event_tx.clone();
        let proxy_url = self.manager.resolve_settings_proxy();
        let ctx_opt = self.bridge.egui_ctx.lock().clone();
        self.manager.clone().spawn(async move {
            let res = crate::updater::fetch_latest_release(&proxy_url).await.map(Box::new);
            let _ = tx.send(UiEvent::UpdateCheckResult(res));
            if let Some(ctx) = ctx_opt {
                ctx.request_repaint();
            }
        });
    }

    pub fn start_app_update_async(&mut self) {
        let Some(release) = self.latest_release.clone() else {
            return;
        };
        if self.app_update_progress.is_some() {
            return;
        }
        self.app_update_progress = Some((0.02, crate::i18n::t(self.lang, "Hazırlanıyor…", "Preparing…").into()));
        let tx = self.event_tx.clone();
        let proxy_url = self.manager.resolve_settings_proxy();
        let is_portable = mdm_proto::portable::is_portable();
        let ctx_opt = self.bridge.egui_ctx.lock().clone();
        self.manager.clone().spawn(async move {
            let tx_p = tx.clone();
            let ctx_p = ctx_opt.clone();
            let res = crate::updater::download_and_stage_app_update(
                &release,
                is_portable,
                &proxy_url,
                move |pct, label| {
                    let _ = tx_p.send(UiEvent::AppUpdateProgress(pct, label));
                    if let Some(ref ctx) = ctx_p {
                        ctx.request_repaint();
                    }
                },
            )
            .await;
            let _ = tx.send(UiEvent::AppUpdateReady(res));
            if let Some(ctx) = ctx_opt {
                ctx.request_repaint();
            }
        });
    }

    pub fn install_firefox_ext_async(&mut self) {
        if self.extension_action_busy {
            return;
        }
        self.extension_action_busy = true;
        self.register_native_host_now();
        let release = self.latest_release.clone();
        let proxy_url = self.manager.resolve_settings_proxy();
        let tx = self.event_tx.clone();
        let lang = self.lang;
        let ctx_opt = self.bridge.egui_ctx.lock().clone();
        self.manager.clone().spawn(async move {
            let res = match crate::updater::prepare_firefox_xpi(release.as_ref(), &proxy_url).await {
                Ok(xpi) => crate::updater::launch_xpi_in_firefox(&xpi).map(|()| {
                    crate::i18n::t(
                        lang,
                        "Firefox eklenti kurulum/güncelleme penceresi açıldı.",
                        "Firefox extension install/update dialog opened.",
                    )
                    .to_string()
                }),
                Err(e) => Err(e),
            };
            let _ = tx.send(UiEvent::ExtensionActionDone(res));
            if let Some(ctx) = ctx_opt {
                ctx.request_repaint();
            }
        });
    }

    pub fn install_chromium_ext_async(&mut self) {
        if self.extension_action_busy {
            return;
        }
        self.extension_action_busy = true;
        self.register_native_host_now();
        let release = self.latest_release.clone();
        let proxy_url = self.manager.resolve_settings_proxy();
        let tx = self.event_tx.clone();
        let lang = self.lang;
        let ctx_opt = self.bridge.egui_ctx.lock().clone();
        self.manager.clone().spawn(async move {
            let res = match crate::updater::prepare_chromium_extension_dir(release.as_ref(), &proxy_url).await {
                Ok(dir) => {
                    platform::open_path(&dir.to_string_lossy());
                    Ok(if lang.is_en() {
                        format!("Chromium extension updated in {}. Reload it on chrome://extensions.", dir.display())
                    } else {
                        format!("Chromium eklentisi {} konumunda güncellendi. Tarayıcıda chrome://extensions üzerinden Yenile veya Paketsiz Yükle seçin.", dir.display())
                    })
                }
                Err(e) => Err(e),
            };
            let _ = tx.send(UiEvent::ExtensionActionDone(res));
            if let Some(ctx) = ctx_opt {
                ctx.request_repaint();
            }
        });
    }

    pub fn install_tool_async(&mut self, kind: crate::engine::external::ToolKind) {
        let name = match kind {
            crate::engine::external::ToolKind::Ffmpeg => "ffmpeg",
            crate::engine::external::ToolKind::YtDlp => "yt-dlp",
            crate::engine::external::ToolKind::Deno => "deno",
        }
        .to_string();
        if self.tool_install_progress.contains_key(&name) {
            return;
        }
        self.tool_install_progress
            .insert(name.clone(), (0.02, format!("{name}…")));
        let tx = self.event_tx.clone();
        let proxy_url = self.manager.resolve_settings_proxy();
        let lang = self.lang;
        let ctx_opt = self.bridge.egui_ctx.lock().clone();
        self.manager.clone().spawn(async move {
            let tx_p = tx.clone();
            let name_p = name.clone();
            let ctx_p = ctx_opt.clone();
            let res = crate::updater::install_managed_tool(kind, &proxy_url, move |pct, label| {
                let _ = tx_p.send(UiEvent::ToolInstallProgress {
                    tool: name_p.clone(),
                    progress: pct,
                    label,
                });
                if let Some(ref ctx) = ctx_p {
                    ctx.request_repaint();
                }
            })
            .await
            .map(|_| {
                if lang.is_en() {
                    format!("{name} installed successfully.")
                } else {
                    format!("{name} başarıyla kuruldu.")
                }
            });
            let _ = tx.send(UiEvent::ToolInstallDone { tool: name, result: res });
            if let Some(ctx) = ctx_opt {
                ctx.request_repaint();
            }
        });
    }

    pub fn install_all_missing_tools_async(&mut self) {
        use crate::engine::external::ToolKind;
        for kind in [ToolKind::YtDlp, ToolKind::Ffmpeg, ToolKind::Deno] {
            let name = match kind {
                ToolKind::Ffmpeg => "ffmpeg",
                ToolKind::YtDlp => "yt-dlp",
                ToolKind::Deno => "deno",
            };
            let installed = self
                .tools_status
                .iter()
                .any(|(n, info)| n == name && info.is_some());
            if !installed {
                self.install_tool_async(kind);
            }
        }
    }

    pub fn pick_category_folder(&self, category_id: String) {
        let tx = self.event_tx.clone();
        let bridge = self.bridge.clone();
        std::thread::spawn(move || {
            if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                let _ = tx.send(UiEvent::PickedCategoryDir(
                    category_id,
                    dir.to_string_lossy().into_owned(),
                ));
                bridge.request_refresh();
            }
        });
    }

    pub fn pick_capture_folder(&self) {
        let tx = self.event_tx.clone();
        let ctx_opt = self.bridge.egui_ctx.lock().clone();
        std::thread::spawn(move || {
            if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                let _ = tx.send(UiEvent::PickedCaptureDir(dir.to_string_lossy().into_owned()));
                if let Some(ctx) = ctx_opt {
                    ctx.request_repaint();
                }
            }
        });
    }

    pub fn enqueue_next_capture_prompt(&mut self) {
        if self.capture_prompt.active.is_some() {
            return;
        }
        let Some(req) = self.capture_prompt.queue.pop_front() else {
            return;
        };
        let default_dir = self.manager.settings.lock().download_dir.clone();
        let raw_name = req
            .filename
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| crate::engine::filename::filename_from_url(&req.url));
        let filename = crate::engine::filename::sanitize_filename(
            &crate::engine::filename::repair_filename_encoding(&raw_name),
        );
        let lower_ext = crate::engine::filename::split_compound_ext(&filename)
            .1
            .map(|e| e.trim_start_matches('.').to_ascii_lowercase())
            .unwrap_or_default();
        let lower_url = req.url.to_ascii_lowercase();
        let mut cat_idx = 0usize;
        let mut dest_dir = default_dir.clone();
        for (i, c) in self.categories.iter().enumerate() {
            let ext_match = !lower_ext.is_empty()
                && c.extensions
                    .split(',')
                    .map(|e| e.trim().trim_start_matches('.').to_ascii_lowercase())
                    .any(|e| e == lower_ext);
            let url_match = c
                .url_patterns
                .split(',')
                .map(|p| p.trim().to_ascii_lowercase())
                .filter(|p| !p.is_empty())
                .any(|p| lower_url.contains(&p));
            if ext_match || url_match {
                cat_idx = i + 1;
                dest_dir = crate::engine::queue::resolve_folder_against(&default_dir, &c.folder);
                break;
            }
        }
        let is_ytdlp = matches!(
            req.media_kind.as_deref().map(|s| s.to_ascii_lowercase()).as_deref(),
            Some("ytdlp" | "yt-dlp")
        );
        let is_media = is_ytdlp
            || matches!(
                req.media_kind.as_deref().map(|s| s.to_ascii_lowercase()).as_deref(),
                Some("hls" | "dash")
            );
        let s_snap = self.manager.settings.lock().clone();
        let managed = crate::engine::managed_tools_dir();
        let ytdlp_ok = if is_ytdlp {
            crate::engine::external::find_tool(
                crate::engine::external::ToolKind::YtDlp,
                (!s_snap.custom_ytdlp_path.trim().is_empty()).then(|| Path::new(s_snap.custom_ytdlp_path.trim())),
                managed.as_deref(),
                &[],
            )
            .is_some()
        } else {
            true
        };
        let ff_ok = if is_media {
            crate::engine::external::find_tool(
                crate::engine::external::ToolKind::Ffmpeg,
                (!s_snap.custom_ffmpeg_path.trim().is_empty()).then(|| Path::new(s_snap.custom_ffmpeg_path.trim())),
                managed.as_deref(),
                &[],
            )
            .is_some()
        } else {
            true
        };
        let needs_media_tools = is_media && (!ytdlp_ok || !ff_ok);

        self.capture_prompt.next_probe_id = self.capture_prompt.next_probe_id.wrapping_add(1);
        let probe_id = self.capture_prompt.next_probe_id;
        let initial_size = req.file_size_hint;
        let should_probe = !is_media && (req.url.starts_with("http://") || req.url.starts_with("https://"));
        let should_probe_ytdlp = is_ytdlp && ytdlp_ok;

        if should_probe_ytdlp {
            let url = req.url.clone();
            let cookies = req.cookies.clone();
            let ua = req.user_agent.clone();
            let settings_c = s_snap.clone();
            let tx = self.event_tx.clone();
            let ctx_opt = self.bridge.egui_ctx.lock().clone();
            self.manager.clone().spawn(async move {
                let res = crate::engine::probe_ytdlp_qualities(
                    &url,
                    cookies.as_deref(),
                    ua.as_deref(),
                    &settings_c,
                )
                .await;
                match res {
                    Ok((title, options)) => {
                        let _ = tx.send(UiEvent::CaptureQualitiesReady {
                            probe_id,
                            title,
                            options,
                            error: None,
                        });
                    }
                    Err(err) => {
                        let _ = tx.send(UiEvent::CaptureQualitiesReady {
                            probe_id,
                            title: None,
                            options: Vec::new(),
                            error: Some(err),
                        });
                    }
                }
                if let Some(ctx) = ctx_opt {
                    ctx.request_repaint();
                }
            });
        } else if should_probe {
            let url = req.url.clone();
            let headers = crate::engine::build_headers(&req);
            let proxy_url = self.manager.resolve_settings_proxy();
            let http1_only = self.manager.settings.lock().http1_only;
            let tx = self.event_tx.clone();
            let ctx_opt = self.bridge.egui_ctx.lock().clone();
            self.manager.clone().spawn(async move {
                let proxy_opt = (!proxy_url.trim().is_empty()).then_some(proxy_url.trim());
                if let Ok(client) = crate::engine::http_client_with_opts(
                    http1_only,
                    proxy_opt,
                    Duration::from_secs(8),
                ) {
                    if let Ok(res) = crate::engine::probe::probe(&client, &url, &headers).await {
                        let clean_name = res.filename.map(|f| {
                            crate::engine::filename::sanitize_filename(
                                &crate::engine::filename::repair_filename_encoding(&f),
                            )
                        });
                        let _ = tx.send(UiEvent::CapturePreProbeDone {
                            probe_id,
                            filename: clean_name,
                            size: res.size,
                            accept_ranges: res.accept_ranges,
                        });
                        if let Some(ctx) = ctx_opt {
                            ctx.request_repaint();
                        }
                        return;
                    }
                }
                let _ = tx.send(UiEvent::CapturePreProbeDone {
                    probe_id,
                    filename: None,
                    size: None,
                    accept_ranges: false,
                });
                if let Some(ctx) = ctx_opt {
                    ctx.request_repaint();
                }
            });
        }

        self.capture_kick = true;
        self.capture_prompt.active = Some(CapturePromptItem {
            request: req,
            filename,
            category_index: cat_idx,
            dest_dir,
            total_size: initial_size,
            accept_ranges: None,
            probing: should_probe || should_probe_ytdlp,
            dont_ask_again: false,
            needs_media_tools,
            is_ytdlp,
            quality_options: Vec::new(),
            selected_quality: 0,
            quality_error: None,
            probe_id,
        });
    }

    pub fn accept_capture_prompt(&mut self, start_now: bool) {
        let Some(item) = self.capture_prompt.active.take() else {
            return;
        };
        if item.dont_ask_again {
            self.settings_draft.confirm_browser_capture = false;
            self.save_instant_settings(|s| s.confirm_browser_capture = false);
        }
        let mut req = item.request;
        let clean_name = crate::engine::filename::sanitize_filename(item.filename.trim());
        if !clean_name.is_empty() {
            req.filename = Some(clean_name);
        }
        let trimmed_dir = item.dest_dir.trim();
        if !trimmed_dir.is_empty() {
            req.dest_dir = Some(trimmed_dir.to_string());
        }
        if item.category_index > 0 {
            if let Some(cat) = self.categories.get(item.category_index - 1) {
                req.category_id = Some(cat.id.clone());
            }
        }
        if item.is_ytdlp {
            let mut meta = serde_json::json!({ "mediaKind": "ytdlp" });
            if item.selected_quality > 0 {
                if let Some(opt) = item.quality_options.get(item.selected_quality - 1) {
                    meta["ytdlpFormat"] = serde_json::Value::String(opt.format_selector.clone());
                }
            }
            req.media_meta_json = Some(meta.to_string());
        }
        let mgr = self.manager.clone();
        let tx = self.event_tx.clone();
        let lang = self.lang;
        if start_now {
            let probe_id = item.probe_id;
            self.capture_prompt.windows.push(ProgressWindow {
                probe_id,
                download_id: None,
                filename: req.filename.clone().unwrap_or(item.filename),
                site: url_site(&req.url),
                view: None,
                segments: Vec::new(),
                error: None,
                confirm_cancel: false,
                confirm_open: false,
            });
            self.sync_progress_open();
            let ctx_opt = self.bridge.egui_ctx.lock().clone();
            let hwnd = self.bridge.hwnd.load(Ordering::SeqCst);
            mgr.clone().spawn(async move {
                let result = mgr
                    .enqueue_fast(req)
                    .await
                    .map(Box::new)
                    .map_err(|e| e.to_string());
                let _ = tx.send(UiEvent::CaptureStarted { probe_id, result });
                if let Some(ctx) = ctx_opt {
                    ctx.request_repaint();
                }
                platform::wake_hwnd(hwnd);
            });
            self.enqueue_next_capture_prompt();
            return;
        }
        mgr.clone().spawn(async move {
            match mgr.enqueue_fast(req).await {
                Ok(v) => {
                    {
                        let _ = mgr.pause(&v.id).await;
                    }
                    let msg = if lang.is_en() {
                        format!("Queued: {}", v.filename)
                    } else {
                        format!("Kuyruğa eklendi: {}", v.filename)
                    };
                    let _ = tx.send(UiEvent::Toast(ToastKind::Success, msg));
                }
                Err(err) => {
                    let _ = tx.send(UiEvent::Toast(ToastKind::Error, err.to_string()));
                }
            }
        });
        self.enqueue_next_capture_prompt();
    }

    pub fn dismiss_capture_prompt(&mut self) {
        self.capture_prompt.active = None;
        self.enqueue_next_capture_prompt();
    }

    fn sync_progress_open(&self) {
        self.bridge
            .progress_open
            .store(!self.capture_prompt.windows.is_empty(), Ordering::Release);
    }

    /// Re-reads only the downloads that have a progress window.
    fn refresh_progress_windows(&mut self) {
        let before = self.capture_prompt.windows.len();
        if before == 0 {
            return;
        }
        let manager = self.manager.clone();
        self.capture_prompt.windows.retain_mut(|w| {
            let Some(id) = w.download_id.as_deref() else {
                return true;
            };
            match manager.download_view(id) {
                Some(view) if view.status != "cancelled" => {
                    w.segments = manager.segments_snapshot(id);
                    w.view = Some(view);
                    true
                }
                _ => false,
            }
        });
        if self.capture_prompt.windows.len() != before {
            self.sync_progress_open();
            // One more pass so eframe closes the window that is no longer shown.
            self.capture_kick = true;
        }
    }

    /// eframe skips `ui` while the main window is hidden and no child counts as visible
    /// (none yet, or minimized), so ask for a frame. Throttled: the command itself
    /// triggers another `logic` call.
    fn paint_child_windows_while_hidden(&mut self, ctx: &egui::Context) {
        let kick = std::mem::take(&mut self.capture_kick);
        if self.bridge.is_visible_live() {
            return;
        }
        let has_child =
            self.capture_prompt.active.is_some() || !self.capture_prompt.windows.is_empty();
        let due = has_child
            && self
                .last_hidden_paint
                .is_none_or(|t| t.elapsed() >= HIDDEN_PAINT_INTERVAL);
        if kick || due {
            self.last_hidden_paint = Some(Instant::now());
            ctx.send_viewport_cmd(ViewportCommand::RequestPaintWhileHidden);
            ctx.request_repaint();
        }
    }

    pub fn retry_all_failed(&mut self) {
        let mgr = self.manager.clone();
        let tx = self.event_tx.clone();
        let lang = self.lang;
        mgr.clone().spawn(async move {
            match mgr.retry_all_failed().await {
                Ok(n) => {
                    let _ = tx.send(UiEvent::Toast(
                        ToastKind::Info,
                        if lang.is_en() {
                            format!("Retrying {n} failed download(s).")
                        } else {
                            format!("{n} başarısız indirme yeniden başlatılıyor.")
                        },
                    ));
                }
                Err(err) => {
                    let _ = tx.send(UiEvent::ErrorBanner(None, err.to_string()));
                }
            }
            let _ = tx.send(UiEvent::RefreshNeeded);
        });
    }

    pub fn compute_hashes_async(&self, id: String) {
        let mgr = self.manager.clone();
        let tx = self.event_tx.clone();
        mgr.clone().spawn(async move {
            match mgr.compute_file_hashes(&id).await {
                Ok((sha256, sha1, md5)) => {
                    let _ = tx.send(UiEvent::HashesComputed { id, sha256, sha1, md5 });
                }
                Err(err) => {
                    let _ = tx.send(UiEvent::ErrorBanner(Some(id), err.to_string()));
                }
            }
        });
    }

    pub fn register_native_host_now(&mut self) {
        let mdir = crate::manifest_dir();
        if let Some(host_exe) = crate::find_sibling_native_host() {
            let extra = self.manager.settings.lock().extra_chromium_ids.clone();
            match mdm_proto::registration::ensure_registered_with_ids(&host_exe, &mdir, &extra) {
                Ok(()) => {
                    self.push_toast(
                        ToastKind::Success,
                        crate::i18n::t(
                            self.lang,
                            "Tarayıcı bağlantısı (Native Host) kaydedildi.",
                            "Browser native host registered.",
                        ),
                    );
                }
                Err(e) => self.push_toast(ToastKind::Error, e.to_string()),
            }
        } else {
            self.push_toast(
                ToastKind::Error,
                crate::i18n::t(
                    self.lang,
                    "mdm-native-host.exe aynı klasörde bulunamadı.",
                    "mdm-native-host.exe not found next to app.",
                ),
            );
        }
        self.browsers_status = mdm_proto::registration::detect_browsers_and_status(&mdir);
    }

    pub fn unregister_native_host_now(&mut self) {
        let mdir = crate::manifest_dir();
        let legacy = crate::legacy_manifest_dir();
        match mdm_proto::registration::unregister_with_legacy(&mdir, &[&legacy]) {
            Ok(()) => {
                self.push_toast(
                    ToastKind::Info,
                    crate::i18n::t(
                        self.lang,
                        "Tarayıcı kayıtları ve manifest izleri temizlendi.",
                        "Browser host keys and manifests removed.",
                    ),
                );
            }
            Err(e) => self.push_toast(ToastKind::Error, e.to_string()),
        }
        self.browsers_status = mdm_proto::registration::detect_browsers_and_status(&mdir);
    }

    pub fn apply_palette(&mut self, ctx: &egui::Context) {
        let dark = self.theme_mode.is_dark(self.system_light);
        let hwnd = self.bridge.hwnd.load(Ordering::SeqCst);
        self.mica_active = platform::apply_win32_window_chrome(hwnd, dark, self.mica_requested);
        self.palette = ThemePalette::build(dark, self.accent_preset, self.mica_active);
        theme::apply_egui_style(ctx, &self.palette);
        ctx.request_repaint();
    }

    pub fn cycle_theme_mode(&mut self) {
        self.set_theme_mode(self.theme_mode.next());
    }

    pub fn set_theme_mode(&mut self, mode: ThemeMode) {
        self.theme_mode = mode;
        self.needs_chrome_apply = true;
        let mode_str = mode.as_str().to_string();
        self.save_instant_settings(move |s| s.theme_mode = mode_str);
    }

    pub fn set_accent_preset(&mut self, preset: AccentPreset) {
        self.accent_preset = preset;
        self.needs_chrome_apply = true;
        let accent_str = preset.as_str().to_string();
        self.save_instant_settings(move |s| s.accent_color = accent_str);
    }

    pub fn set_mica_enabled(&mut self, enabled: bool) {
        self.mica_requested = enabled;
        self.needs_chrome_apply = true;
        self.save_instant_settings(move |s| s.mica_enabled = enabled);
    }

    pub fn save_instant_settings(&mut self, mutator: impl FnOnce(&mut Settings)) {
        let mut next = self.manager.settings.lock().clone();
        mutator(&mut next);
        if let Err(err) = self.manager.update_settings(next) {
            self.push_toast(ToastKind::Error, err.to_string());
        }
    }

    pub fn sync_settings_draft(&mut self) {
        let s = self.manager.settings.lock().clone();
        self.settings_draft = SettingsDraft::from_settings(&s);
        self.settings_draft.start_with_windows = platform::is_autostart_enabled();
    }

    pub fn save_settings_draft(&mut self) {
        if let Err(err) = validate_download_dir(&self.settings_draft.download_dir, self.lang) {
            self.push_toast(ToastKind::Error, err);
            return;
        }
        let speed_kbps = self
            .settings_draft
            .speed_limit_kbps
            .trim()
            .parse::<u64>()
            .unwrap_or(0);
        let speed_limit_bps = speed_kbps.saturating_mul(1024);
        let speed_limit_mode = match self.settings_draft.speed_mode_index {
            1 => "always",
            2 => "when_busy",
            _ => "off",
        }
        .to_string();
        let duplicate_strategy = match self.settings_draft.duplicate_index {
            1 => "overwrite",
            2 => "skip",
            _ => "rename",
        }
        .to_string();
        let read_timeout_secs = self
            .settings_draft
            .read_timeout_secs
            .trim()
            .parse::<u64>()
            .unwrap_or(30)
            .clamp(5, 600);
        let memory_budget_mb = self
            .settings_draft
            .memory_budget_mb
            .trim()
            .parse::<u64>()
            .unwrap_or(64)
            .clamp(4, 256);
        let min_capture_size_kb = self
            .settings_draft
            .min_capture_kb
            .trim()
            .parse::<u64>()
            .unwrap_or(0);
        let excluded_sites: Vec<String> = self
            .settings_draft
            .excluded_sites
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .collect();

        let next = Settings {
            download_dir: self.settings_draft.download_dir.trim().to_string(),
            connections: self.settings_draft.connections.clamp(1, 16),
            max_concurrent: self.settings_draft.max_concurrent.clamp(1, 8),
            start_with_windows: self.settings_draft.start_with_windows,
            clipboard_watch: self.settings_draft.clipboard_watch,
            notify_on_complete: self.settings_draft.notify_on_complete,
            speed_limit_bps,
            speed_limit_mode,
            proxy_url: self.settings_draft.proxy_url.trim().to_string(),
            http1_only: self.settings_draft.http1_only,
            read_timeout_secs,
            memory_budget_mb,
            min_capture_size_kb,
            capture_enabled: self.settings_draft.capture_enabled,
            hold_to_capture: self.settings_draft.hold_to_capture,
            allow_incognito_capture: self.settings_draft.allow_incognito_capture,
            excluded_sites,
            keep_awake: self.settings_draft.keep_awake,
            apply_server_timestamp: self.settings_draft.apply_server_timestamp,
            defender_scan_on_complete: self.settings_draft.defender_scan_on_complete,
            duplicate_strategy,
            custom_ffmpeg_path: self.settings_draft.custom_ffmpeg_path.trim().to_string(),
            custom_ytdlp_path: self.settings_draft.custom_ytdlp_path.trim().to_string(),
            custom_deno_path: self.settings_draft.custom_deno_path.trim().to_string(),
            post_complete_command: self.settings_draft.post_complete_command.trim().to_string(),
            theme_mode: self.theme_mode.as_str().to_string(),
            accent_color: self.accent_preset.as_str().to_string(),
            mica_enabled: self.mica_requested,
            language: match self.settings_draft.language_index {
                1 => "tr".into(),
                2 => "en".into(),
                _ => "system".into(),
            },
            user_agent: self.settings_draft.user_agent.trim().to_string(),
            extra_chromium_ids: self
                .settings_draft
                .extra_chromium_ids
                .split(',')
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| mdm_proto::is_valid_chromium_id(s))
                .collect(),
            check_updates_on_start: self.settings_draft.check_updates_on_start,
            confirm_browser_capture: self.settings_draft.confirm_browser_capture,
            window_state_json: self.manager.settings.lock().window_state_json.clone(),
        };

        if !mdm_proto::portable::is_portable() {
            platform::apply_autostart(next.start_with_windows);
        }
        self.clipboard_enabled
            .store(next.clipboard_watch, Ordering::SeqCst);

        let old_ids = self.manager.settings.lock().extra_chromium_ids.clone();
        match self.manager.update_settings(next) {
            Ok(saved) => {
                if saved.extra_chromium_ids != old_ids {
                    renew_browser_manifest(saved.extra_chromium_ids.clone());
                }
                self.lang = crate::i18n::resolve_lang(&saved.language);
                self.speed_limit_index = format::speed_limit_index_for_bps(saved.speed_limit_bps);
                self.settings_draft = SettingsDraft::from_settings(&saved);
                self.push_toast(
                    ToastKind::Success,
                    crate::i18n::t(self.lang, "Ayarlar kaydedildi.", "Settings saved."),
                );
            }
            Err(err) => self.push_toast(ToastKind::Error, err.to_string()),
        }
    }

    pub fn apply_speed_limit_preset(&mut self, index: i32) {
        self.speed_limit_index = index.clamp(0, 4);
        let bps = format::speed_limit_bps_for_index(self.speed_limit_index);
        let mode = if bps > 0 { "always" } else { "off" };
        match self.manager.set_global_speed_limit(bps, mode) {
            Ok(()) => {
                self.settings_draft.speed_limit_kbps = (bps / 1024).to_string();
                self.settings_draft.speed_mode_index = if bps > 0 { 1 } else { 0 };
                let lbl = format::speed_limit_label_lang(self.speed_limit_index, self.lang);
                self.push_toast(
                    ToastKind::Info,
                    if self.lang.is_en() {
                        format!("Speed limit: {lbl}")
                    } else {
                        format!("Hız sınırı: {lbl}")
                    },
                );
            }
            Err(err) => self.push_toast(ToastKind::Error, err.to_string()),
        }
    }

    pub fn status_counts(&self) -> StatusCounts {
        let mut c = StatusCounts::default();
        for item in &self.snapshot {
            if item.status == "cancelled" {
                continue;
            }
            if !self.matches_nav_scope(item) {
                continue;
            }
            c.all += 1;
            match item.status.as_str() {
                "downloading" => c.downloading += 1,
                "queued" => c.queued += 1,
                "paused" => c.paused += 1,
                "completed" => c.completed += 1,
                "error" => c.error += 1,
                _ => {}
            }
        }
        c
    }

    fn matches_nav_scope(&self, item: &DownloadView) -> bool {
        match &self.nav {
            NavSection::Queue(qid) => item.queue_id.as_deref() == Some(qid.as_str()),
            NavSection::Category(cid) => item.category_id.as_deref() == Some(cid.as_str()),
            _ => true,
        }
    }

    pub fn filtered_sorted_items(&self) -> Vec<DownloadView> {
        let q = self.lang.lowercase(self.search.trim());
        let mut list: Vec<DownloadView> = self
            .snapshot
            .iter()
            .filter(|d| {
                if d.status == "cancelled" {
                    return false;
                }
                if !self.matches_nav_scope(d) {
                    return false;
                }
                if self.status_filter != "all" && d.status != self.status_filter {
                    return false;
                }
                if !q.is_empty() {
                    let hay_name = self.lang.lowercase(&d.filename);
                    let hay_url = self.lang.lowercase(&d.url);
                    let hay_path = self.lang.lowercase(&d.dest_path);
                    let hay_err = d.error.as_deref().map(|e| self.lang.lowercase(e)).unwrap_or_default();
                    if !hay_name.contains(&q)
                        && !hay_url.contains(&q)
                        && !hay_path.contains(&q)
                        && !hay_err.contains(&q)
                    {
                        return false;
                    }
                }
                true
            })
            .cloned()
            .collect();

        list.sort_by(|a, b| {
            let ord = match self.sort_col {
                SortCol::Created => a.created_at.cmp(&b.created_at),
                SortCol::Filename => self.lang.lowercase(&a.filename).cmp(&self.lang.lowercase(&b.filename)),
                SortCol::Size => a.total_size.unwrap_or(0).cmp(&b.total_size.unwrap_or(0)),
                SortCol::Progress => format::progress_ratio(a)
                    .partial_cmp(&format::progress_ratio(b))
                    .unwrap_or(std::cmp::Ordering::Equal),
                SortCol::Speed => a.speed_bps.cmp(&b.speed_bps),
                SortCol::Status => a.status.cmp(&b.status),
            };
            if self.sort_asc { ord } else { ord.reverse() }
        });
        list
    }

    pub fn selected_item(&self) -> Option<DownloadView> {
        let id = self.selected_id.as_deref()?;
        self.snapshot.iter().find(|d| d.id == id).cloned()
    }

    pub fn select_single_row(&mut self, id: &str, open_inspector: bool) {
        self.selected_id = Some(id.to_string());
        self.selected_ids.clear();
        self.selected_ids.insert(id.to_string());
        self.selected_segments = self.manager.segments_snapshot(id);
        if open_inspector {
            self.inspector_open = true;
        }
    }

    pub fn toggle_row_selection(&mut self, id: &str) {
        if self.selected_ids.contains(id) {
            self.selected_ids.remove(id);
            if self.selected_id.as_deref() == Some(id) {
                self.selected_id = self.selected_ids.iter().next().cloned();
            }
        } else {
            self.selected_ids.insert(id.to_string());
            self.selected_id = Some(id.to_string());
            self.selected_segments = self.manager.segments_snapshot(id);
        }
    }

    pub fn select_all_visible(&mut self) {
        let items = self.filtered_sorted_items();
        self.selected_ids = items.iter().map(|i| i.id.clone()).collect();
        if let Some(first) = items.first() {
            self.selected_id = Some(first.id.clone());
            self.selected_segments = self.manager.segments_snapshot(&first.id);
        }
    }

    pub fn select_range_to(&mut self, id: &str) {
        let visible = self.filtered_sorted_items();
        let Some(target_idx) = visible.iter().position(|d| d.id == id) else {
            self.select_single_row(id, false);
            return;
        };
        let anchor_idx = self
            .selected_id
            .as_deref()
            .and_then(|aid| visible.iter().position(|d| d.id == aid))
            .unwrap_or(target_idx);
        let (lo, hi) = if anchor_idx <= target_idx {
            (anchor_idx, target_idx)
        } else {
            (target_idx, anchor_idx)
        };
        for item in &visible[lo..=hi] {
            self.selected_ids.insert(item.id.clone());
        }
        self.selected_id = Some(id.to_string());
        self.selected_segments = self.manager.segments_snapshot(id);
    }

    pub fn open_new_dialog(&mut self) {
        let s = self.manager.settings.lock().clone();
        self.new_dialog = NewDownloadState {
            open: true,
            focus_url: true,
            mode: 0,
            dest_dir: s.download_dir,
            connections: s.connections,
            ..Default::default()
        };
        if let Some(text) = platform::read_clipboard() {
            if let Some(url) = platform::extract_http_url(&text) {
                self.new_dialog.url_text = url;
                self.trigger_duplicate_check();
            }
        }
    }

    pub fn enqueue_quick_url(&mut self, url: String) {
        let trimmed = url.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        let manager = self.manager.clone();
        let tx = self.event_tx.clone();
        let lang = self.lang;
        manager.clone().spawn(async move {
            let req = DownloadRequest {
                url: trimmed,
                ..DownloadRequest::default()
            };
            match manager.enqueue_fast(req).await {
                Ok(_) => {
                    let _ = tx.send(UiEvent::Toast(
                        ToastKind::Success,
                        crate::i18n::t(lang, "İndirme eklendi.", "Download added.").into(),
                    ));
                    let _ = tx.send(UiEvent::RefreshNeeded);
                }
                Err(err) => {
                    let _ = tx.send(UiEvent::ErrorBanner(None, err.to_string()));
                }
            }
        });
    }

    pub fn trigger_duplicate_check(&mut self) {
        self.dup_check_pending = true;
        self.last_dup_check_at = Some(Instant::now());
    }

    fn run_due_duplicate_check(&mut self) {
        if !self.dup_check_pending {
            return;
        }
        if let Some(t) = self.last_dup_check_at {
            if t.elapsed() < Duration::from_millis(250) {
                return;
            }
        }
        self.dup_check_pending = false;
        let url = self.new_dialog.url_text.trim().to_string();
        let name = self.new_dialog.filename.trim().to_string();
        if url.is_empty() && name.is_empty() {
            let _ = self.event_tx.send(UiEvent::DuplicateWarning(String::new()));
            return;
        }
        let manager = self.manager.clone();
        let tx = self.event_tx.clone();
        let lang = self.lang;
        manager.clone().spawn(async move {
            match manager.check_duplicate(&url, &name, None).await {
                Ok(dups) if !dups.is_empty() => {
                    let st = format::format_status_short_lang(&dups[0].status, lang);
                    let msg = if lang.is_en() {
                        format!("A similar entry already exists: {} ({st})", dups[0].filename)
                    } else {
                        format!("Benzer bir kayıt zaten var: {} ({st})", dups[0].filename)
                    };
                    let _ = tx.send(UiEvent::DuplicateWarning(msg));
                }
                _ => {
                    let _ = tx.send(UiEvent::DuplicateWarning(String::new()));
                }
            }
        });
    }

    pub fn inspect_media_url_async(&mut self) {
        let url = self.new_dialog.url_text.trim().to_string();
        if url.is_empty() {
            self.push_toast(
                ToastKind::Error,
                crate::i18n::t(self.lang, "Önce bir URL girin.", "Enter a URL first."),
            );
            return;
        }
        let manager = self.manager.clone();
        let tx = self.event_tx.clone();
        self.push_toast(
            ToastKind::Info,
            crate::i18n::t(self.lang, "Akış kaliteleri taranıyor…", "Inspecting stream qualities…"),
        );
        manager.clone().spawn(async move {
            match manager.inspect_media_url(&url, None).await {
                Ok(info) => {
                    let _ = tx.send(UiEvent::MediaInspected(info));
                }
                Err(err) => {
                    let _ = tx.send(UiEvent::Toast(ToastKind::Error, err.to_string()));
                }
            }
        });
    }

    pub fn submit_new_dialog(&mut self) {
        let mode = self.new_dialog.mode;
        let url_text = self.new_dialog.url_text.trim().to_string();
        let batch_text = self.new_dialog.batch_text.trim().to_string();
        let filename = opt_non_empty(&self.new_dialog.filename);
        let dest_dir = opt_non_empty(&self.new_dialog.dest_dir);
        let connections = Some(self.new_dialog.connections.clamp(1, 16));
        let expected_checksum = opt_non_empty(&self.new_dialog.checksum);
        let referrer = opt_non_empty(&self.new_dialog.referer);
        let cookies = opt_non_empty(&self.new_dialog.cookie);
        let authorization = opt_non_empty(&self.new_dialog.authorization);
        let speed_limit_bps = self
            .new_dialog
            .speed_limit_kbps
            .trim()
            .parse::<u64>()
            .unwrap_or(0)
            .saturating_mul(1024);
        let priority = match self.new_dialog.priority_index {
            0 => -1,
            2 => 1,
            _ => 0,
        };
        let category_id = if self.new_dialog.category_index > 0 {
            self.categories
                .get(self.new_dialog.category_index - 1)
                .map(|c| c.id.clone())
        } else {
            None
        };
        let custom_headers: Vec<(String, String)> = self
            .new_dialog
            .custom_headers
            .lines()
            .filter_map(|line| {
                let (k, v) = line.split_once(':')?;
                let kt = k.trim();
                let vt = v.trim();
                if kt.is_empty() {
                    None
                } else {
                    Some((kt.to_string(), vt.to_string()))
                }
            })
            .collect();
        let queue_id = self
            .queues
            .get(self.new_dialog.queue_index)
            .map(|q| q.id.clone());

        let manager = self.manager.clone();
        let tx = self.event_tx.clone();
        let lang = self.lang;

        match mode {
            0 => {
                if url_text.is_empty() {
                    self.push_toast(
                        ToastKind::Error,
                        crate::i18n::t(self.lang, "Lütfen geçerli bir indirme bağlantısı girin.", "Please enter a valid download URL."),
                    );
                    return;
                }
                self.new_dialog.open = false;
                manager.clone().spawn(async move {
                    let req = DownloadRequest {
                        url: url_text,
                        filename,
                        dest_dir,
                        connections,
                        queue_id,
                        category_id,
                        priority,
                        speed_limit_bps,
                        expected_checksum,
                        referrer,
                        cookies,
                        authorization,
                        custom_headers,
                        ..DownloadRequest::default()
                    };
                    match manager.enqueue_fast(req).await {
                        Ok(_) => {
                            let _ = tx.send(UiEvent::Toast(
                                ToastKind::Success,
                                crate::i18n::t(lang, "İndirme başlatıldı.", "Download started.").into(),
                            ));
                            let _ = tx.send(UiEvent::RefreshNeeded);
                        }
                        Err(err) => {
                            let _ = tx.send(UiEvent::ErrorBanner(None, err.to_string()));
                        }
                    }
                });
            }
            1 => {
                if batch_text.is_empty() {
                    self.push_toast(
                        ToastKind::Error,
                        crate::i18n::t(self.lang, "Lütfen en az bir URL girin.", "Please enter at least one URL."),
                    );
                    return;
                }
                self.new_dialog.open = false;
                manager.clone().spawn(async move {
                    match manager.enqueue_url_list(&batch_text, queue_id, dest_dir).await {
                        Ok(ids) => {
                            let msg = if lang.is_en() {
                                format!("{} download(s) added to queue.", ids.len())
                            } else {
                                format!("{} indirme kuyruğa eklendi.", ids.len())
                            };
                            let _ = tx.send(UiEvent::Toast(ToastKind::Success, msg));
                            let _ = tx.send(UiEvent::RefreshNeeded);
                        }
                        Err(err) => {
                            let _ = tx.send(UiEvent::ErrorBanner(None, err.to_string()));
                        }
                    }
                });
            }
            2 => {
                if url_text.is_empty() {
                    self.push_toast(
                        ToastKind::Error,
                        crate::i18n::t(self.lang, "Lütfen bir wildcard URL girin.", "Please enter a wildcard URL."),
                    );
                    return;
                }
                self.new_dialog.open = false;
                manager.clone().spawn(async move {
                    match manager
                        .enqueue_wildcard(
                            &url_text,
                            crate::engine::batch::MAX_WILDCARD_ITEMS,
                            queue_id,
                            dest_dir,
                        )
                        .await
                    {
                        Ok(ids) => {
                            let msg = if lang.is_en() {
                                format!("{} wildcard download(s) added.", ids.len())
                            } else {
                                format!("{} wildcard indirme eklendi.", ids.len())
                            };
                            let _ = tx.send(UiEvent::Toast(ToastKind::Success, msg));
                            let _ = tx.send(UiEvent::RefreshNeeded);
                        }
                        Err(err) => {
                            let _ = tx.send(UiEvent::ErrorBanner(None, err.to_string()));
                        }
                    }
                });
            }
            _ => {
                if batch_text.is_empty() {
                    self.push_toast(
                        ToastKind::Error,
                        crate::i18n::t(self.lang, "Lütfen bir cURL komutu yapıştırın.", "Please paste a cURL command."),
                    );
                    return;
                }
                self.new_dialog.open = false;
                manager.clone().spawn(async move {
                    match manager.enqueue_curl(&batch_text, queue_id, dest_dir).await {
                        Ok(_) => {
                            let _ = tx.send(UiEvent::Toast(
                                ToastKind::Success,
                                crate::i18n::t(lang, "cURL indirmesi başlatıldı.", "cURL download started.").into(),
                            ));
                            let _ = tx.send(UiEvent::RefreshNeeded);
                        }
                        Err(err) => {
                            let _ = tx.send(UiEvent::ErrorBanner(None, err.to_string()));
                        }
                    }
                });
            }
        }
    }

    pub fn submit_refresh_modal(&mut self) {
        let id = self.refresh_modal.target_id.clone();
        let new_url = self.refresh_modal.new_url.trim().to_string();
        if new_url.is_empty() {
            self.push_toast(
                ToastKind::Error,
                crate::i18n::t(self.lang, "Yeni indirme bağlantısı boş olamaz.", "New download URL cannot be empty."),
            );
            return;
        }
        let cookies = opt_non_empty(&self.refresh_modal.cookies);
        let referrer = opt_non_empty(&self.refresh_modal.referrer);
        let auth = opt_non_empty(&self.refresh_modal.auth);
        self.refresh_modal.open = false;

        let manager = self.manager.clone();
        let tx = self.event_tx.clone();
        let id_err = id.clone();
        let lang = self.lang;
        manager.clone().spawn(async move {
            match manager.refresh_link(&id, &new_url, cookies, referrer, auth).await {
                Ok(_) => {
                    let _ = tx.send(UiEvent::Toast(
                        ToastKind::Success,
                        crate::i18n::t(
                            lang,
                            "Bağlantı yenilendi ve devam ettiriliyor.",
                            "Link refreshed and resuming.",
                        )
                        .into(),
                    ));
                    let _ = tx.send(UiEvent::RefreshNeeded);
                }
                Err(err) => {
                    let _ = tx.send(UiEvent::ErrorBanner(Some(id_err), err.to_string()));
                }
            }
        });
    }

    pub fn pause_all(&self) {
        let manager = self.manager.clone();
        let tx = self.event_tx.clone();
        manager.clone().spawn(async move {
            if let Err(err) = manager.pause_all().await {
                let _ = tx.send(UiEvent::ErrorBanner(None, err.to_string()));
            } else {
                let _ = tx.send(UiEvent::RefreshNeeded);
            }
        });
    }

    pub fn resume_all(&self) {
        let manager = self.manager.clone();
        let tx = self.event_tx.clone();
        manager.clone().spawn(async move {
            if let Err(err) = manager.resume_all().await {
                let _ = tx.send(UiEvent::ErrorBanner(None, err.to_string()));
            } else {
                let _ = tx.send(UiEvent::RefreshNeeded);
            }
        });
    }

    pub fn clear_completed(&mut self) {
        match self.manager.clear_completed() {
            Ok(n) => {
                self.refresh_snapshot_now();
                let msg = if self.lang.is_en() {
                    format!("Cleared {n} completed item(s).")
                } else {
                    format!("{n} tamamlanan kayıt temizlendi.")
                };
                self.push_toast(ToastKind::Info, msg);
            }
            Err(err) => self.push_toast(ToastKind::Error, err.to_string()),
        }
    }

    pub fn set_row_speed_limit(&mut self, id: &str, bps: u64) {
        if let Err(err) = self.manager.set_download_speed_limit(id, bps) {
            self.push_toast(ToastKind::Error, err.to_string());
        }
        self.refresh_snapshot_now();
    }

    pub fn perform_row_action(&mut self, id: &str, action: RowAction) {
        let Some(item) = self.snapshot.iter().find(|d| d.id == id).cloned() else {
            return;
        };
        match action {
            RowAction::Pause => self.run_id_op(id, "pause"),
            RowAction::Resume => self.run_id_op(id, "resume"),
            RowAction::Retry => self.run_id_op(id, "retry"),
            RowAction::Cancel => self.run_id_op(id, "cancel"),
            RowAction::Remove => self.run_id_op(id, "remove"),
            RowAction::Refresh => {
                self.refresh_modal = RefreshModalState {
                    open: true,
                    target_id: item.id,
                    target_name: item.filename,
                    new_url: item.url,
                    ..Default::default()
                };
            }
            RowAction::SpeedLimit(bps) => self.set_row_speed_limit(id, bps),
            RowAction::Checksum => self.run_checksum_verify(item),
            RowAction::MoveTop => self.run_queue_move(id, QueueMoveOp::Top),
            RowAction::MoveUp => self.run_queue_move(id, QueueMoveOp::Up),
            RowAction::MoveDown => self.run_queue_move(id, QueueMoveOp::Down),
            RowAction::MoveBottom => self.run_queue_move(id, QueueMoveOp::Bottom),
            RowAction::Open => {
                if platform::is_executable_extension(&item.dest_path) {
                    self.confirm_open = Some((item.dest_path, item.filename));
                } else {
                    platform::open_path(&item.dest_path);
                }
            }
            RowAction::OpenWith => platform::open_with_dialog(&item.dest_path),
            RowAction::Reveal => platform::reveal_path(&item.dest_path),
            RowAction::CopyUrl => {
                platform::write_clipboard(&item.url);
                self.push_toast(
                    ToastKind::Info,
                    crate::i18n::t(self.lang, "Bağlantı panoya kopyalandı.", "URL copied to clipboard."),
                );
            }
            RowAction::CopyPath => {
                platform::write_clipboard(&item.dest_path);
                self.push_toast(
                    ToastKind::Info,
                    crate::i18n::t(self.lang, "Dosya yolu panoya kopyalandı.", "Path copied to clipboard."),
                );
            }
            RowAction::DeleteFromDisk => {
                self.confirm_delete = Some((vec![item.id.clone()], true));
            }
        }
    }

    pub fn batch_action(&mut self, action: RowAction) {
        let ids: Vec<String> = self.selected_ids.iter().cloned().collect();
        if action == RowAction::DeleteFromDisk {
            self.confirm_delete = Some((ids, true));
            return;
        }
        if action == RowAction::Remove {
            self.confirm_delete = Some((ids, false));
            return;
        }
        for id in ids {
            self.perform_row_action(&id, action);
        }
    }

    fn run_id_op(&self, id: &str, op: &'static str) {
        let manager = self.manager.clone();
        let tx = self.event_tx.clone();
        let id = id.to_string();
        manager.clone().spawn(async move {
            let res = match op {
                "pause" => manager.pause(&id).await,
                "resume" => manager.resume(&id).await,
                "retry" => manager.retry(&id).await,
                "cancel" => manager.cancel(&id).await,
                "remove" => manager.remove(&id).await,
                "delete_disk" => manager.delete_from_disk(&id).await,
                _ => Ok(()),
            };
            if let Err(err) = res {
                let _ = tx.send(UiEvent::ErrorBanner(Some(id), err.to_string()));
            }
            let _ = tx.send(UiEvent::RefreshNeeded);
        });
    }

    fn run_queue_move(&mut self, id: &str, op: QueueMoveOp) {
        let qid = self
            .snapshot
            .iter()
            .find(|d| d.id == id)
            .and_then(|d| d.queue_id.clone())
            .unwrap_or_else(|| "default".into());
        if let Err(err) = self.manager.move_in_queue(&qid, id, op) {
            self.push_toast(ToastKind::Error, err.to_string());
        } else {
            self.refresh_snapshot_now();
        }
    }

    fn run_checksum_verify(&mut self, item: DownloadView) {
        let Some(expected) = item
            .expected_checksum
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(ToOwned::to_owned)
        else {
            self.push_toast(
                ToastKind::Info,
                crate::i18n::t(
                    self.lang,
                    "Bu kayıt için beklenen checksum tanımlanmadı.",
                    "No expected checksum is set for this item.",
                ),
            );
            return;
        };
        if ExpectedChecksum::parse(&expected).is_none() {
            self.push_toast(
                ToastKind::Error,
                crate::i18n::t(
                    self.lang,
                    "Checksum biçimi geçersiz (ör. sha256:..., md5:...).",
                    "Invalid checksum format (e.g. sha256:..., md5:...).",
                ),
            );
            return;
        }
        let manager = self.manager.clone();
        let tx = self.event_tx.clone();
        let id = item.id;
        let name = item.filename;
        let lang = self.lang;
        manager.clone().spawn(async move {
            match manager.verify_checksum(&id, &expected).await {
                Ok(true) => {
                    let msg = if lang.is_en() {
                        format!("{name}: Checksum verified.")
                    } else {
                        format!("{name}: Checksum doğrulandı.")
                    };
                    let _ = tx.send(UiEvent::Toast(ToastKind::Success, msg));
                }
                Ok(false) => {
                    let msg = if lang.is_en() {
                        format!("{name}: Checksum mismatch!")
                    } else {
                        format!("{name}: Checksum uyuşmazlığı!")
                    };
                    let _ = tx.send(UiEvent::ErrorBanner(Some(id.clone()), msg));
                }
                Err(err) => {
                    let _ = tx.send(UiEvent::ErrorBanner(Some(id.clone()), err.to_string()));
                }
            }
        });
    }

    pub fn submit_add_schedule(&mut self) {
        let start_hm = self.schedule_form.start_hm.trim().to_string();
        let stop_hm_raw = self.schedule_form.stop_hm.trim().to_string();
        let Some((sh, sm)) = parse_hm_str(&start_hm) else {
            self.push_toast(
                ToastKind::Error,
                crate::i18n::t(
                    self.lang,
                    "Başlangıç saati SS:DD biçiminde olmalıdır (ör. 02:00).",
                    "Start time must use HH:MM format (e.g. 02:00).",
                ),
            );
            return;
        };
        let stop_hm = if stop_hm_raw.is_empty() {
            None
        } else if parse_hm_str(&stop_hm_raw).is_some() {
            Some(stop_hm_raw)
        } else {
            self.push_toast(
                ToastKind::Error,
                crate::i18n::t(
                    self.lang,
                    "Bitiş saati SS:DD biçiminde olmalıdır (ör. 07:00).",
                    "Stop time must use HH:MM format (e.g. 07:00).",
                ),
            );
            return;
        };
        let queue_id = self
            .queues
            .get(self.schedule_form.queue_index)
            .map(|q| q.id.clone())
            .unwrap_or_else(|| "default".into());
        let is_one_time = self.schedule_form.kind_index == 1;
        let kind = if is_one_time { "one_time" } else { "weekly" }.to_string();
        let one_time_ts = if is_one_time {
            let now = chrono::Local::now();
            let date = chrono::NaiveDate::parse_from_str(
                self.schedule_form.one_time_date.trim(),
                "%Y-%m-%d",
            )
            .unwrap_or_else(|_| now.date_naive());
            let mut target = date
                .and_hms_opt(sh as u32, sm as u32, 0)
                .and_then(|ndt| ndt.and_local_timezone(chrono::Local).single())
                .unwrap_or(now);
            if target <= now && self.schedule_form.editing_id.is_none() {
                target += chrono::Duration::days(1);
            }
            Some(target.timestamp())
        } else {
            None
        };
        let power_action = match self.schedule_form.power_index {
            1 => Some("sleep".to_string()),
            2 => Some("hibernate".to_string()),
            3 => Some("lock".to_string()),
            4 => Some("shutdown".to_string()),
            _ => None,
        };
        let is_edit = self.schedule_form.editing_id.is_some();
        let sched = ScheduleRecord {
            id: self
                .schedule_form
                .editing_id
                .clone()
                .unwrap_or_else(|| format!("sched-{}", uuid::Uuid::new_v4())),
            queue_id,
            kind,
            start_hm: Some(format!("{sh:02}:{sm:02}")),
            stop_hm,
            days_mask: if is_one_time || self.schedule_form.days_mask == 0 {
                0x7F
            } else {
                i32::from(self.schedule_form.days_mask)
            },
            one_time_ts,
            power_action,
            enabled: true,
            stop_pending: false,
        };
        match self.manager.save_schedule(&sched) {
            Ok(()) => {
                self.schedule_form = ScheduleFormState::default();
                self.reload_management_lists();
                self.push_toast(
                    ToastKind::Success,
                    if is_edit {
                        crate::i18n::t(self.lang, "Zamanlayıcı kuralı güncellendi.", "Schedule rule updated.")
                    } else {
                        crate::i18n::t(self.lang, "Zamanlayıcı kuralı eklendi.", "Schedule rule added.")
                    },
                );
            }
            Err(err) => self.push_toast(ToastKind::Error, err.to_string()),
        }
    }

    pub fn toggle_schedule(&mut self, id: &str) {
        if let Some(mut sched) = self.schedules.iter().find(|s| s.id == id).cloned() {
            sched.enabled = !sched.enabled;
            match self.manager.save_schedule(&sched) {
                Ok(()) => {
                    self.reload_management_lists();
                    self.push_toast(
                        ToastKind::Info,
                        if sched.enabled {
                            crate::i18n::t(self.lang, "Zamanlayıcı etkinleştirildi.", "Schedule enabled.")
                        } else {
                            crate::i18n::t(self.lang, "Zamanlayıcı duraklatıldı.", "Schedule paused.")
                        },
                    );
                }
                Err(err) => self.push_toast(ToastKind::Error, err.to_string()),
            }
        }
    }

    pub fn delete_schedule(&mut self, id: &str) {
        match self.manager.delete_schedule(id) {
            Ok(()) => {
                self.reload_management_lists();
                self.push_toast(
                    ToastKind::Info,
                    crate::i18n::t(self.lang, "Zamanlayıcı kuralı silindi.", "Schedule rule deleted."),
                );
            }
            Err(err) => self.push_toast(ToastKind::Error, err.to_string()),
        }
    }

    pub fn submit_add_queue(&mut self) {
        let name = self.queue_modal.name.trim().to_string();
        if name.is_empty() {
            self.push_toast(
                ToastKind::Error,
                crate::i18n::t(self.lang, "Kuyruk adı boş olamaz.", "Queue name cannot be empty."),
            );
            return;
        }
        let max_concurrent = self
            .queue_modal
            .concurrent
            .trim()
            .parse::<u32>()
            .unwrap_or(2)
            .clamp(1, 8);
        let speed_kbps = self
            .queue_modal
            .speed_kbps
            .trim()
            .parse::<u64>()
            .unwrap_or(0);
        let is_edit = self.queue_modal.editing_id.is_some();
        let existing = self
            .queue_modal
            .editing_id
            .as_deref()
            .and_then(|id| self.queues.iter().find(|q| q.id == id));
        let queue = QueueRecord {
            id: self
                .queue_modal
                .editing_id
                .clone()
                .unwrap_or_else(|| format!("q-{}", uuid::Uuid::new_v4())),
            name,
            max_concurrent,
            speed_limit_bps: speed_kbps.saturating_mul(1024),
            enabled: existing.map(|q| q.enabled).unwrap_or(true),
            stop_on_complete: existing.map(|q| q.stop_on_complete).unwrap_or(false),
            created_at: existing
                .map(|q| q.created_at)
                .unwrap_or_else(|| chrono::Utc::now().timestamp()),
        };
        match self.manager.save_queue(&queue) {
            Ok(()) => {
                self.queue_modal.editing_id = None;
                self.queue_modal.name.clear();
                self.queue_modal.concurrent = "2".into();
                self.queue_modal.speed_kbps = "0".into();
                self.reload_management_lists();
                self.push_toast(
                    ToastKind::Success,
                    if is_edit {
                        crate::i18n::t(self.lang, "Kuyruk güncellendi.", "Queue updated.")
                    } else {
                        crate::i18n::t(self.lang, "Yeni kuyruk eklendi.", "Queue added.")
                    },
                );
            }
            Err(err) => self.push_toast(ToastKind::Error, err.to_string()),
        }
    }

    pub fn delete_queue(&mut self, id: &str) {
        match self.manager.delete_queue(id) {
            Ok(()) => {
                self.reload_management_lists();
                self.push_toast(
                    ToastKind::Info,
                    crate::i18n::t(self.lang, "Kuyruk silindi.", "Queue deleted."),
                );
            }
            Err(err) => self.push_toast(ToastKind::Error, err.to_string()),
        }
    }

    pub fn submit_add_category(&mut self) {
        let name = self.category_modal.name.trim().to_string();
        if name.is_empty() {
            self.push_toast(
                ToastKind::Error,
                crate::i18n::t(self.lang, "Kategori adı boş olamaz.", "Category name cannot be empty."),
            );
            return;
        }
        let folder = self.category_modal.folder.trim().to_string();
        let is_edit = self.category_modal.editing_id.is_some();
        let cat = CategoryRecord {
            id: self
                .category_modal
                .editing_id
                .clone()
                .unwrap_or_else(|| format!("cat-{}", uuid::Uuid::new_v4())),
            name: name.clone(),
            folder: if folder.is_empty() { name } else { folder },
            extensions: self.category_modal.extensions.trim().to_string(),
            url_patterns: self.category_modal.url_patterns.trim().to_string(),
            priority: 10,
        };
        match self.manager.save_category(&cat) {
            Ok(()) => {
                self.category_modal.editing_id = None;
                self.category_modal.name.clear();
                self.category_modal.folder.clear();
                self.category_modal.extensions.clear();
                self.category_modal.url_patterns.clear();
                self.reload_management_lists();
                self.push_toast(
                    ToastKind::Success,
                    if is_edit {
                        crate::i18n::t(self.lang, "Kategori güncellendi.", "Category updated.")
                    } else {
                        crate::i18n::t(self.lang, "Yeni kategori eklendi.", "Category added.")
                    },
                );
            }
            Err(err) => self.push_toast(ToastKind::Error, err.to_string()),
        }
    }

    pub fn delete_category(&mut self, id: &str) {
        match self.manager.delete_category(id) {
            Ok(()) => {
                self.reload_management_lists();
                self.push_toast(
                    ToastKind::Info,
                    crate::i18n::t(self.lang, "Kategori silindi.", "Category deleted."),
                );
            }
            Err(err) => self.push_toast(ToastKind::Error, err.to_string()),
        }
    }

    pub fn pick_download_folder(&self) {
        let tx = self.event_tx.clone();
        let bridge = self.bridge.clone();
        std::thread::spawn(move || {
            if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                let _ = tx.send(UiEvent::PickedDownloadDir(dir.to_string_lossy().into_owned()));
                bridge.request_refresh();
            }
        });
    }

    pub fn pick_new_dest_folder(&self) {
        let tx = self.event_tx.clone();
        let bridge = self.bridge.clone();
        std::thread::spawn(move || {
            if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                let _ = tx.send(UiEvent::PickedNewDestDir(dir.to_string_lossy().into_owned()));
                bridge.request_refresh();
            }
        });
    }

    pub fn pick_tool_exe(&self, is_ffmpeg: bool) {
        let tx = self.event_tx.clone();
        let bridge = self.bridge.clone();
        std::thread::spawn(move || {
            if let Some(file) = rfd::FileDialog::new()
                .add_filter("Uygulama", &["exe"])
                .pick_file()
            {
                let p = file.to_string_lossy().into_owned();
                let ev = if is_ffmpeg {
                    UiEvent::PickedFfmpegPath(p)
                } else {
                    UiEvent::PickedYtdlpPath(p)
                };
                let _ = tx.send(ev);
                bridge.request_refresh();
            }
        });
    }

    pub fn pick_deno_exe(&self) {
        let tx = self.event_tx.clone();
        let bridge = self.bridge.clone();
        std::thread::spawn(move || {
            if let Some(file) = rfd::FileDialog::new()
                .add_filter("Executable", &["exe"])
                .pick_file()
            {
                let _ = tx.send(UiEvent::PickedDenoPath(file.to_string_lossy().into_owned()));
                bridge.request_refresh();
            }
        });
    }

    pub fn export_list(&self) {
        let manager = self.manager.clone();
        let tx = self.event_tx.clone();
        let bridge = self.bridge.clone();
        let lang = self.lang;
        std::thread::spawn(move || {
            if let Some(path) = rfd::FileDialog::new()
                .set_file_name("mdm-downloads.json")
                .add_filter("JSON", &["json"])
                .save_file()
            {
                let tx2 = tx.clone();
                manager.clone().spawn(async move {
                    match manager.export_list_json().await {
                        Ok(json) => {
                            if let Err(err) = std::fs::write(&path, json) {
                                let _ = tx2.send(UiEvent::Toast(ToastKind::Error, err.to_string()));
                            } else {
                                let _ = tx2.send(UiEvent::Toast(
                                    ToastKind::Success,
                                    crate::i18n::t(lang, "Liste dışa aktarıldı.", "List exported.").into(),
                                ));
                            }
                        }
                        Err(err) => {
                            let _ = tx2.send(UiEvent::Toast(ToastKind::Error, err.to_string()));
                        }
                    }
                    bridge.request_refresh();
                });
            }
        });
    }

    pub fn import_list(&self) {
        let manager = self.manager.clone();
        let tx = self.event_tx.clone();
        let bridge = self.bridge.clone();
        let lang = self.lang;
        std::thread::spawn(move || {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("JSON", &["json"])
                .pick_file()
            {
                let tx2 = tx.clone();
                manager.clone().spawn(async move {
                    let res = match std::fs::read_to_string(&path) {
                        Ok(txt) => manager.import_list_json(&txt).await,
                        Err(err) => Err(crate::engine::EngineError::from(err)),
                    };
                    match res {
                        Ok(count) => {
                            let msg = if lang.is_en() {
                                format!("Safely imported {count} item(s).")
                            } else {
                                format!("{count} kayıt güvenle içe aktarıldı.")
                            };
                            let _ = tx2.send(UiEvent::Toast(ToastKind::Success, msg));
                        }
                        Err(err) => {
                            let _ = tx2.send(UiEvent::ErrorBanner(None, err.to_string()));
                        }
                    }
                    let _ = tx2.send(UiEvent::RefreshNeeded);
                    bridge.request_refresh();
                });
            }
        });
    }

    pub fn remove_missing_files(&mut self) {
        match self.manager.remove_missing_from_disk() {
            Ok(n) => {
                self.refresh_snapshot_now();
                let msg = if self.lang.is_en() {
                    format!("Removed {n} missing entry/entries.")
                } else {
                    format!("{n} eksik kayıt kaldırıldı.")
                };
                self.push_toast(ToastKind::Info, msg);
            }
            Err(err) => self.push_toast(ToastKind::Error, err.to_string()),
        }
    }

    fn drain_events(&mut self, ctx: &egui::Context) {
        while let Ok(ev) = self.event_rx.try_recv() {
            match ev {
                UiEvent::ShowWindow => {
                    self.bridge.reveal_window();
                }
                UiEvent::QuitApp => {
                    let (dl, _, _) = self.manager.active_summary();
                    if dl > 0 {
                        self.confirm_quit_open = true;
                        self.bridge.reveal_window();
                    } else {
                        self.quitting = true;
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                    }
                }
                UiEvent::Toast(kind, text) => self.push_toast(kind, text),
                UiEvent::ErrorBanner(target_id, msg) => self.set_error_banner_for(target_id, &msg),
                UiEvent::ClipboardSuggestion(url) => {
                    self.clipboard_suggestion = Some(url);
                }
                UiEvent::PickedDownloadDir(dir) => {
                    self.settings_draft.download_dir = dir;
                    self.settings_draft.dirty = true;
                }
                UiEvent::PickedNewDestDir(dir) => {
                    self.new_dialog.dest_dir = dir;
                }
                UiEvent::PickedCategoryDir(cat_id, dir) => {
                    if let Some(draft) = self.category_drafts.get_mut(&cat_id) {
                        draft.folder = dir;
                    } else if let Some(cat) = self.categories.iter().find(|c| c.id == cat_id) {
                        self.category_drafts.insert(
                            cat_id,
                            CategoryDraft {
                                name: cat.name.clone(),
                                folder: dir,
                                extensions: cat.extensions.clone(),
                                url_patterns: cat.url_patterns.clone(),
                            },
                        );
                    }
                }
                UiEvent::PickedCaptureDir(dir) => {
                    if let Some(ref mut item) = self.capture_prompt.active {
                        item.dest_dir = dir;
                    }
                }
                UiEvent::CapturePrompt(req) => {
                    self.capture_prompt.queue.push_back(*req);
                    self.enqueue_next_capture_prompt();
                }
                UiEvent::CaptureStarted { probe_id, result } => {
                    let found = self
                        .capture_prompt
                        .windows
                        .iter_mut()
                        .find(|w| w.probe_id == probe_id);
                    if let Some(w) = found {
                        match result {
                            Ok(view) => {
                                w.download_id = Some(view.id.clone());
                                w.filename = view.filename.clone();
                                w.view = Some(*view);
                            }
                            Err(err) => w.error = Some(err),
                        }
                    }
                    self.refresh_progress_windows();
                }
                UiEvent::CapturePreProbeDone {
                    probe_id,
                    filename,
                    size,
                    accept_ranges,
                } => {
                    if let Some(ref mut item) = self.capture_prompt.active {
                        if item.probe_id == probe_id {
                            item.probing = false;
                            if size.is_some() {
                                item.total_size = size;
                            }
                            item.accept_ranges = Some(accept_ranges);
                            if let Some(name) = filename {
                                if !name.trim().is_empty() {
                                    item.filename = name;
                                }
                            }
                        }
                    }
                }
                UiEvent::CaptureQualitiesReady {
                    probe_id,
                    title,
                    options,
                    error,
                } => {
                    if let Some(ref mut item) = self.capture_prompt.active {
                        if item.probe_id == probe_id {
                            item.probing = false;
                            item.quality_error = error;
                            if let Some(t) = title {
                                let clean = crate::engine::filename::sanitize_filename(&t);
                                if !clean.is_empty() {
                                    item.filename = if clean.to_ascii_lowercase().ends_with(".mp4") {
                                        clean
                                    } else {
                                        format!("{clean}.mp4")
                                    };
                                }
                            }
                            if let Some(first) = options.first() {
                                item.total_size = first.approx_size;
                            }
                            item.quality_options = options;
                            item.selected_quality = usize::from(!item.quality_options.is_empty());
                        }
                    }
                }
                UiEvent::PickedFfmpegPath(path) => {
                    self.settings_draft.custom_ffmpeg_path = path;
                    self.settings_draft.dirty = true;
                }
                UiEvent::PickedYtdlpPath(path) => {
                    self.settings_draft.custom_ytdlp_path = path;
                    self.settings_draft.dirty = true;
                }
                UiEvent::PickedDenoPath(path) => {
                    self.settings_draft.custom_deno_path = path;
                    self.settings_draft.dirty = true;
                }
                UiEvent::DuplicateWarning(msg) => {
                    self.new_dialog.duplicate_warning = msg;
                }
                UiEvent::SystemThemeChanged(is_light) => {
                    self.system_light = is_light;
                    if self.theme_mode == ThemeMode::System {
                        self.needs_chrome_apply = true;
                    }
                }
                UiEvent::RefreshNeeded => {
                    // A progress-window action while hidden must not read the whole list.
                    if self.capture_prompt.windows.is_empty() || self.bridge.is_visible_live() {
                        self.refresh_snapshot_now();
                        self.reload_management_lists();
                    }
                    self.refresh_progress_windows();
                }
                UiEvent::HashesComputed {
                    id,
                    sha256,
                    sha1,
                    md5,
                } => {
                    self.computed_hashes = Some((id, sha256, sha1, md5));
                    self.push_toast(
                        ToastKind::Success,
                        crate::i18n::t(self.lang, "Hash değerleri hesaplandı.", "Hashes computed."),
                    );
                }
                UiEvent::ToolsStatusReady(list) => self.tools_status = list,
                UiEvent::HostLimitsReady(list) => self.host_limits_list = list,
                UiEvent::BrowsersReady(list) => self.browsers_status = list,
                UiEvent::UpdateCheckResult(res) => match res {
                    Ok(info) => {
                        let is_newer = info.is_newer_than_current();
                        self.update_status = Some(if !is_newer {
                            crate::i18n::t(self.lang, "Güncel sürümü kullanıyorsunuz.", "You are up to date.").into()
                        } else if self.lang.is_en() {
                            format!("New release available: {}", info.tag)
                        } else {
                            format!("Yeni sürüm mevcut: {}", info.tag)
                        });
                        self.latest_release = Some(*info);
                    }
                    Err(err) => {
                        self.update_status = Some(if self.lang.is_en() {
                            format!("Check failed: {err}")
                        } else {
                            format!("Kontrol başarısız: {err}")
                        });
                    }
                },
                UiEvent::AppUpdateProgress(pct, label) => {
                    self.app_update_progress = Some((pct, label));
                }
                UiEvent::AppUpdateReady(res) => {
                    self.app_update_progress = None;
                    match res {
                        Ok(staged) => {
                            if let Err(err) = crate::updater::launch_staged_update_script(&staged) {
                                self.push_toast(ToastKind::Error, err);
                            } else {
                                self.quitting = true;
                                ctx.send_viewport_cmd(ViewportCommand::Close);
                            }
                        }
                        Err(err) => {
                            self.push_toast(ToastKind::Error, err);
                        }
                    }
                }
                UiEvent::ToolInstallProgress {
                    tool,
                    progress,
                    label,
                } => {
                    self.tool_install_progress.insert(tool, (progress, label));
                }
                UiEvent::ToolInstallDone { tool, result } => {
                    self.tool_install_progress.remove(&tool);
                    match result {
                        Ok(msg) => {
                            self.push_toast(ToastKind::Success, msg);
                            self.refresh_diagnostics_async();
                            if let Some(ref mut item) = self.capture_prompt.active {
                                let managed = crate::engine::managed_tools_dir();
                                let s = self.manager.settings.lock().clone();
                                let ff_ok = crate::engine::external::find_tool(
                                    crate::engine::external::ToolKind::Ffmpeg,
                                    (!s.custom_ffmpeg_path.trim().is_empty()).then(|| Path::new(s.custom_ffmpeg_path.trim())),
                                    managed.as_deref(),
                                    &[],
                                )
                                .is_some();
                                let yt_ok = crate::engine::external::find_tool(
                                    crate::engine::external::ToolKind::YtDlp,
                                    (!s.custom_ytdlp_path.trim().is_empty()).then(|| Path::new(s.custom_ytdlp_path.trim())),
                                    managed.as_deref(),
                                    &[],
                                )
                                .is_some();
                                if ff_ok && yt_ok {
                                    item.needs_media_tools = false;
                                }
                                if yt_ok && item.is_ytdlp && item.quality_options.is_empty() && !item.probing {
                                    item.probing = true;
                                    item.quality_error = None;
                                    let pid = item.probe_id;
                                    let url = item.request.url.clone();
                                    let cookies = item.request.cookies.clone();
                                    let ua = item.request.user_agent.clone();
                                    let settings_c = s.clone();
                                    let tx_q = self.event_tx.clone();
                                    let ctx_q = self.bridge.egui_ctx.lock().clone();
                                    self.manager.clone().spawn(async move {
                                        match crate::engine::probe_ytdlp_qualities(
                                            &url,
                                            cookies.as_deref(),
                                            ua.as_deref(),
                                            &settings_c,
                                        )
                                        .await
                                        {
                                            Ok((title, options)) => {
                                                let _ = tx_q.send(UiEvent::CaptureQualitiesReady {
                                                    probe_id: pid,
                                                    title,
                                                    options,
                                                    error: None,
                                                });
                                            }
                                            Err(err) => {
                                                let _ = tx_q.send(UiEvent::CaptureQualitiesReady {
                                                    probe_id: pid,
                                                    title: None,
                                                    options: Vec::new(),
                                                    error: Some(err),
                                                });
                                            }
                                        }
                                        if let Some(ctx) = ctx_q {
                                            ctx.request_repaint();
                                        }
                                    });
                                }
                            }
                        }
                        Err(err) => self.push_toast(ToastKind::Error, err),
                    }
                }
                UiEvent::ExtensionActionDone(res) => {
                    self.extension_action_busy = false;
                    match res {
                        Ok(msg) => self.push_toast(ToastKind::Success, msg),
                        Err(err) => self.push_toast(ToastKind::Error, err),
                    }
                    self.refresh_diagnostics_async();
                }
                UiEvent::MediaInspected(info) => {
                    self.media_picker = Some(info);
                }
            }
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        let modal_open = self.new_dialog.open
            || self.refresh_modal.open
            || self.queue_modal.open
            || self.category_modal.open;
        let typing = ctx.egui_wants_keyboard_input();

        let (ctrl_f, ctrl_n, ctrl_a, ctrl_v, ctrl_c, ctrl_comma, esc, del, space, enter, up, down) =
            ctx.input(|i| {
                let cmd = i.modifiers.ctrl || i.modifiers.command;
                (
                    cmd && i.key_pressed(Key::F),
                    cmd && i.key_pressed(Key::N),
                    cmd && i.key_pressed(Key::A),
                    cmd && i.key_pressed(Key::V),
                    cmd && i.key_pressed(Key::C),
                    cmd && i.key_pressed(Key::Comma),
                    i.key_pressed(Key::Escape),
                    i.key_pressed(Key::Delete),
                    i.key_pressed(Key::Space),
                    i.key_pressed(Key::Enter),
                    i.key_pressed(Key::ArrowUp),
                    i.key_pressed(Key::ArrowDown),
                )
            });

        if ctrl_comma && !modal_open {
            self.nav = NavSection::Settings;
            if !self.settings_draft.dirty {
                self.sync_settings_draft();
            }
            self.refresh_diagnostics_async();
        }
        if ctrl_c && !modal_open && !typing {
            if let Some(item) = self.selected_item() {
                self.perform_row_action(&item.id, RowAction::CopyUrl);
            }
        }
        if (up || down) && !modal_open && !typing {
            let visible = self.filtered_sorted_items();
            if !visible.is_empty() {
                let cur_idx = self
                    .selected_id
                    .as_deref()
                    .and_then(|id| visible.iter().position(|d| d.id == id));
                let next_idx = match (cur_idx, up) {
                    (Some(i), true) => i.saturating_sub(1),
                    (Some(i), false) => (i + 1).min(visible.len() - 1),
                    (None, _) => 0,
                };
                let next_id = visible[next_idx].id.clone();
                self.selected_id = Some(next_id.clone());
                self.selected_ids.clear();
                self.selected_ids.insert(next_id);
            }
        }

        if ctrl_f && !modal_open {
            if matches!(self.nav, NavSection::Settings | NavSection::Scheduler) {
                self.nav = NavSection::Downloads;
            }
            self.request_search_focus = true;
        }
        if ctrl_n && !modal_open {
            self.open_new_dialog();
        }
        if esc {
            if self.new_dialog.open {
                self.new_dialog.open = false;
            } else if self.refresh_modal.open {
                self.refresh_modal.open = false;
            } else if self.queue_modal.open {
                self.queue_modal.open = false;
            } else if self.category_modal.open {
                self.category_modal.open = false;
            } else if self.confirm_open.is_some() {
                self.confirm_open = None;
            } else if self.inspector_open {
                self.inspector_open = false;
            }
        }

        if modal_open || typing {
            return;
        }

        if ctrl_a {
            self.select_all_visible();
        }
        if ctrl_v {
            if let Some(text) = platform::read_clipboard() {
                if let Some(url) = platform::extract_http_url(&text) {
                    self.new_dialog = NewDownloadState {
                        open: true,
                        focus_url: true,
                        mode: 0,
                        url_text: url,
                        dest_dir: self.manager.settings.lock().download_dir.clone(),
                        connections: self.manager.settings.lock().connections,
                        ..Default::default()
                    };
                    self.trigger_duplicate_check();
                }
            }
        }
        if del {
            if self.selected_ids.len() > 1 {
                self.batch_action(RowAction::Remove);
            } else if let Some(id) = self.selected_id.clone() {
                self.perform_row_action(&id, RowAction::Remove);
            }
        }
        if space {
            if let Some(item) = self.selected_item() {
                if matches!(item.status.as_str(), "downloading" | "queued") {
                    self.perform_row_action(&item.id, RowAction::Pause);
                } else if matches!(item.status.as_str(), "paused" | "error") {
                    self.perform_row_action(&item.id, RowAction::Resume);
                }
            }
        }
        if enter {
            if let Some(item) = self.selected_item() {
                if item.status == "completed" {
                    self.perform_row_action(&item.id, RowAction::Open);
                }
            }
        }
    }

    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        if dropped.is_empty() {
            self.dropped_urls_checked = false;
            return;
        }
        if self.dropped_urls_checked {
            return;
        }
        self.dropped_urls_checked = true;

        let paths: Vec<std::path::PathBuf> = dropped.into_iter().map(|f| f.path().to_path_buf()).collect();
        let tx = self.event_tx.clone();
        self.manager.clone().spawn(async move {
            let found = tokio::task::spawn_blocking(move || {
                for p in paths {
                    if let Ok(content) = std::fs::read_to_string(&p) {
                        if let Some(url) = content.lines().find_map(|line| {
                            let stripped = line.strip_prefix("URL=").unwrap_or(line);
                            platform::extract_http_url(stripped)
                        }) {
                            return Some(url);
                        }
                    }
                }
                None
            })
            .await
            .ok()
            .flatten();
            if let Some(url) = found {
                let _ = tx.send(UiEvent::ClipboardSuggestion(url));
            }
        });
    }

    fn restore_window_state_once(&mut self, ctx: &egui::Context) {
        if self.window_state_restored {
            return;
        }
        self.window_state_restored = true;
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&self.last_window_state_json) {
            let cur_size = ctx.input(|i| i.viewport().inner_rect.map(|r| r.size()));
            if let Some(sz) = cur_size {
                if sz.x < 900.0 || sz.y < 560.0 {
                    let w = v.get("w").and_then(|x| x.as_f64()).map(|x| x as f32).unwrap_or(1200.0).clamp(920.0, 7680.0);
                    let h = v.get("h").and_then(|x| x.as_f64()).map(|x| x as f32).unwrap_or(760.0).clamp(580.0, 4320.0);
                    ctx.send_viewport_cmd(ViewportCommand::InnerSize(egui::Vec2::new(w, h)));
                }
            }
            if v.get("maximized").and_then(|x| x.as_bool()).unwrap_or(false) {
                ctx.send_viewport_cmd(ViewportCommand::Maximized(true));
            }
        }
    }

    fn maybe_save_window_state(&mut self, ctx: &egui::Context, force: bool) {
        if !self.bridge.is_visible_live() {
            return;
        }
        if !force && self.last_window_state_save.elapsed() < Duration::from_secs(2) {
            return;
        }
        let (size, maximized) = ctx.input(|i| {
            let vp = i.viewport();
            (vp.inner_rect.map(|r| r.size()), vp.maximized.unwrap_or(false))
        });
        let Some(size) = size else {
            return;
        };
        if size.x < 640.0 || size.y < 420.0 {
            return;
        }
        let sort_idx = SortCol::ALL.iter().position(|c| *c == self.sort_col).unwrap_or(0);
        let payload = serde_json::json!({
            "w": size.x.round(),
            "h": size.y.round(),
            "maximized": maximized,
            "inspectorOpen": self.inspector_open,
            "sortCol": sort_idx,
            "sortAsc": self.sort_asc,
        })
        .to_string();
        if payload != self.last_window_state_json {
            self.last_window_state_json = payload.clone();
            self.last_window_state_save = Instant::now();
            let mut next = self.manager.settings.lock().clone();
            next.window_state_json = payload;
            let _ = self.manager.update_settings(next);
        }
    }

    fn sample_speeds_if_due(&mut self) {
        let now = Instant::now();
        if now.saturating_duration_since(self.last_speed_sample) < SPEED_SAMPLE_INTERVAL {
            return;
        }
        self.last_speed_sample = now;

        let (_, _, total_speed) = self.manager.active_summary();
        if self.global_speed_samples.len() >= MAX_SPEED_SAMPLES {
            self.global_speed_samples.pop_front();
        }
        self.global_speed_samples.push_back(total_speed);

        for item in &self.snapshot {
            if item.status == "downloading" || item.speed_bps > 0 {
                let buf = self
                    .per_item_speed_samples
                    .entry(item.id.clone())
                    .or_insert_with(|| VecDeque::with_capacity(MAX_SPEED_SAMPLES));
                if buf.len() >= MAX_SPEED_SAMPLES {
                    buf.pop_front();
                }
                buf.push_back(item.speed_bps);
            }
        }
    }
}

/// Browsers and the native host both read the allowed extension IDs from the manifest, so a
/// changed list is written there at once. Does nothing while the host is not registered.
fn renew_browser_manifest(extra_ids: Vec<String>) {
    std::thread::spawn(move || {
        let dir = crate::manifest_dir();
        if !mdm_proto::registration::chromium_manifest_path(&dir).is_file() {
            return;
        }
        let Some(host) = crate::find_sibling_native_host() else {
            return;
        };
        if let Err(err) =
            mdm_proto::registration::ensure_registered_with_ids(&host, &dir, &extra_ids)
        {
            platform::log_warn("native-host", format!("manifest not renewed: {err}"));
        }
    });
}

impl eframe::App for MdmApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        if self.mica_active {
            [0.0, 0.0, 0.0, 0.0]
        } else {
            self.palette.canvas.to_normalized_gamma_f32()
        }
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.bridge.force_quit.load(Ordering::SeqCst) {
            self.quitting = true;
            self.maybe_save_window_state(ctx, true);
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }

        let close_requested = ctx.input(|i| i.viewport().close_requested());
        if close_requested && !self.quitting {
            self.maybe_save_window_state(ctx, true);
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.bridge.hide_window();
            return;
        }
        if close_requested && self.quitting {
            self.maybe_save_window_state(ctx, true);
        }

        // Guard against eframe unhiding a --background window after its first frame.
        if !self.bridge.window_visible.load(Ordering::SeqCst) {
            let hwnd = self.bridge.hwnd.load(Ordering::SeqCst);
            if hwnd != 0 && platform::is_hwnd_visible_and_not_minimized(hwnd) {
                self.bridge.hide_window();
            }
        }

        if self.bridge.needs_reveal_sync.swap(false, Ordering::SeqCst) {
            self.needs_chrome_apply = true;
            ctx.request_repaint();
        }

        self.drain_events(ctx);

        if self.needs_chrome_apply {
            self.needs_chrome_apply = false;
            self.apply_palette(ctx);
        }

        if self.bridge.take_snapshot_dirty() {
            if self.bridge.is_visible_live() {
                self.refresh_snapshot_now();
            }
            self.refresh_progress_windows();
        }
        self.paint_child_windows_while_hidden(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        ctx.data_mut(|d| d.insert_temp(egui::Id::unique("mdm_lang_en"), self.lang.is_en()));

        if !self.startup_update_checked {
            self.startup_update_checked = true;
            if self.manager.settings.lock().check_updates_on_start {
                self.check_for_updates_async();
            }
        }

        if !self.bridge.is_visible_live() {
            // Progress windows first: a prompt accepted below becomes one next pass.
            modals::show_progress_windows(&ctx, self);
            if self.capture_prompt.active.is_some() {
                modals::show_capture_prompt_viewport(&ctx, self);
            }
            return;
        }

        self.restore_window_state_once(&ctx);
        self.run_due_duplicate_check();
        self.handle_shortcuts(&ctx);
        self.handle_dropped_files(&ctx);
        self.maybe_save_window_state(&ctx, false);

        let (dl, queued, _) = self.manager.active_summary();
        let has_active = dl + queued > 0;
        let has_power = self.manager.pending_power_action().is_some();

        if has_active {
            self.sample_speeds_if_due();
            if let Some(sel) = self.selected_id.clone() {
                if self.inspector_open {
                    let is_active = self.snapshot.iter().any(|d| d.id == sel && d.status == "downloading");
                    if is_active || self.last_selected_id_for_segs.as_deref() != Some(sel.as_str()) {
                        self.selected_segments = self.manager.segments_snapshot(&sel);
                        self.last_selected_id_for_segs = Some(sel);
                    }
                }
            }
        }

        // Update Windows ITaskbarList3 taskbar progress overlay when visible.
        if has_active {
            let (done_sum, total_sum, has_err) = self.snapshot.iter().fold((0u64, 0u64, false), |acc, d| {
                if d.status == "downloading" || d.status == "queued" {
                    if let Some(ts) = d.total_size {
                        return (acc.0.saturating_add(d.downloaded.min(ts)), acc.1.saturating_add(ts), acc.2);
                    }
                }
                (acc.0, acc.1, acc.2 || d.status == "error")
            });
            if has_err && total_sum == 0 {
                self.taskbar.update(platform::TaskbarState::Error, 1, 1);
            } else if total_sum > 0 {
                self.taskbar.update(platform::TaskbarState::Normal, done_sum, total_sum);
            } else {
                self.taskbar.update(platform::TaskbarState::Indeterminate, 0, 0);
            }
        } else {
            let (p_done, p_total, has_paused) = self.snapshot.iter().fold((0u64, 0u64, false), |acc, d| {
                if d.status == "paused" && d.downloaded > 0 {
                    let ts = d.total_size.unwrap_or(d.downloaded);
                    (acc.0.saturating_add(d.downloaded.min(ts)), acc.1.saturating_add(ts), true)
                } else {
                    acc
                }
            });
            if has_paused && p_total > 0 {
                self.taskbar.update(platform::TaskbarState::Paused, p_done, p_total);
            } else {
                self.taskbar.update(platform::TaskbarState::NoProgress, 0, 0);
            }
        }

        let is_maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        widgets::handle_frameless_resize(&ctx, is_maximized);

        // Left sidebar (seamless to top edge)
        sidebar::show_sidebar(ui, self);

        // Right inspector drawer (only when open & row selected on list views)
        let on_list_view = matches!(
            self.nav,
            NavSection::Downloads | NavSection::Queue(_) | NavSection::Category(_)
        );
        if on_list_view && self.inspector_open {
            if let Some(item) = self.selected_item() {
                inspector::show_inspector(ui, self, &item);
            }
        }

        // Main central workspace with integrated frameless titlebar
        let p = self.palette;
        let mut req_minimize = false;
        let mut req_close_to_tray = false;

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(p.canvas))
            .show(ui, |ui| {
                widgets::custom_titlebar(
                    ui,
                    &ctx,
                    &p,
                    self.lang,
                    is_maximized,
                    &mut req_minimize,
                    &mut req_close_to_tray,
                );

                match self.nav {
                    NavSection::Scheduler => scheduler::show_scheduler(ui, self),
                    NavSection::Settings => settings::show_settings(ui, self),
                    NavSection::Downloads | NavSection::Queue(_) | NavSection::Category(_) => {
                        downloads::show_downloads(ui, self);
                    }
                }
            });

        if req_minimize {
            ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
        }
        if req_close_to_tray {
            self.bridge.hide_window();
        }

        // Modals, secondary capture viewport & floating toasts
        modals::show_modals(&ctx, self);
        modals::show_progress_windows(&ctx, self);
        if self.capture_prompt.active.is_some() {
            modals::show_capture_prompt_viewport(&ctx, self);
        }
        widgets::draw_toasts(&ctx, &mut self.toasts, self.lang, &p);

        // Only schedule timed repaints when actually animating/downloading/counting down.
        if has_active || has_power || !self.toasts.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let Some(watcher) = self.theme_watcher.take() {
            watcher.stop();
        }
        if let Some(tray) = self.bridge.tray.lock().take() {
            tray.stop();
        }
    }
}

fn validate_download_dir(dir: &str, lang: crate::i18n::Lang) -> Result<(), String> {
    let trimmed = dir.trim();
    if trimmed.is_empty() {
        return Err(crate::i18n::t(
            lang,
            "İndirme klasörü boş olamaz.",
            "Download folder cannot be empty.",
        )
        .into());
    }
    let path = Path::new(trimmed);
    std::fs::create_dir_all(path).map_err(|e| {
        if lang.is_en() {
            format!("Failed to create folder: {e}")
        } else {
            format!("Klasör oluşturulamadı: {e}")
        }
    })?;
    let probe = path.join(format!(".mdm-write-test-{}.tmp", fastrand::u64(..)));
    std::fs::write(&probe, b"ok").map_err(|e| {
        if lang.is_en() {
            format!("No write permission for folder: {e}")
        } else {
            format!("Klasöre yazma izni yok: {e}")
        }
    })?;
    let _ = std::fs::remove_file(&probe);
    Ok(())
}

fn opt_non_empty(s: &str) -> Option<String> {
    let t = s.trim();
    if t.is_empty() {
        None
    } else {
        Some(t.to_string())
    }
}

fn parse_hm_str(s: &str) -> Option<(u8, u8)> {
    let (h, m) = s.trim().split_once(':')?;
    let hh: u8 = h.trim().parse().ok()?;
    let mm: u8 = m.trim().parse().ok()?;
    if hh < 24 && mm < 60 {
        Some((hh, mm))
    } else {
        None
    }
}

fn load_app_icon() -> Option<egui::IconData> {
    let img = image::load_from_memory_with_format(APP_ICON_PNG, image::ImageFormat::Png).ok()?;
    let rgba = img.to_rgba8();
    let (width, height) = rgba.dimensions();
    Some(egui::IconData {
        rgba: rgba.into_raw(),
        width,
        height,
    })
}

fn load_logo_texture(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    let img = image::load_from_memory_with_format(APP_ICON_PNG, image::ImageFormat::Png).ok()?;
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let color_image = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], rgba.as_raw());
    Some(ctx.load_texture("mdm_brand_logo", color_image, egui::TextureOptions::LINEAR))
}

pub fn run_ui(
    manager: Arc<QueueManager>,
    bridge_slot: Arc<Mutex<Option<Arc<UiBridge>>>>,
    show_requested: Arc<AtomicBool>,
    clipboard_enabled: Arc<AtomicBool>,
    start_hidden: bool,
) {
    let (event_tx, event_rx) = mpsc::channel();

    let bridge = Arc::new(UiBridge {
        egui_ctx: Mutex::new(None),
        hwnd: AtomicIsize::new(0),
        window_visible: AtomicBool::new(!start_hidden),
        show_requested,
        force_quit: AtomicBool::new(false),
        needs_reveal_sync: AtomicBool::new(false),
        dirty: AtomicBool::new(false),
        snapshot_dirty: AtomicBool::new(true),
        progress_open: AtomicBool::new(false),
        event_tx: event_tx.clone(),
        tray: Mutex::new(None),
        manager: manager.clone(),
        last_tray_update: Mutex::new(None),
        last_tray_tooltip: Mutex::new(String::new()),
    });

    let bridge_for_tray = bridge.clone();
    let bridge_for_tray_quit = bridge.clone();
    let tray_handle = tray::TrayHandle::spawn_with_manager(
        event_tx.clone(),
        Arc::new(move || {
            bridge_for_tray.reveal_window();
        }),
        Arc::new(move || {
            bridge_for_tray_quit.request_quit();
        }),
        manager.clone(),
    );
    *bridge.tray.lock() = Some(tray_handle);
    *bridge_slot.lock() = Some(bridge.clone());

    let (init_w, init_h, init_max) = {
        let ws_raw = manager.settings.lock().window_state_json.clone();
        let parsed = serde_json::from_str::<serde_json::Value>(&ws_raw).ok();
        let w = parsed
            .as_ref()
            .and_then(|v| v.get("w"))
            .and_then(|x| x.as_f64())
            .map(|x| x as f32)
            .filter(|x| (920.0..=7680.0).contains(x))
            .unwrap_or(1200.0);
        let h = parsed
            .as_ref()
            .and_then(|v| v.get("h"))
            .and_then(|x| x.as_f64())
            .map(|x| x as f32)
            .filter(|x| (580.0..=4320.0).contains(x))
            .unwrap_or(760.0);
        let max = parsed
            .as_ref()
            .and_then(|v| v.get("maximized"))
            .and_then(|x| x.as_bool())
            .unwrap_or(false);
        (w, h, max)
    };

    let mut viewport = ViewportBuilder::default()
        .with_title("Downlark")
        .with_inner_size([init_w, init_h])
        .with_min_inner_size([920.0, 580.0])
        .with_maximized(init_max && !start_hidden)
        .with_decorations(false)
        .with_transparent(true)
        .with_resizable(true)
        .with_visible(!start_hidden);

    if let Some(icon) = load_app_icon() {
        viewport = viewport.with_icon(Arc::new(icon));
    }

    let options = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };

    let mgr_for_app = manager.clone();
    let bridge_for_app = bridge.clone();
    let clip_for_app = clipboard_enabled;

    let _ = eframe::run_native(
        "Downlark",
        options,
        Box::new(move |cc| {
            Ok(Box::new(MdmApp::new(
                cc,
                mgr_for_app,
                bridge_for_app,
                clip_for_app,
                event_tx,
                event_rx,
                start_hidden,
            )))
        }),
    );

    let tray_opt = bridge.tray.lock().take();
    if let Some(tray) = tray_opt {
        tray.stop();
    }
}
