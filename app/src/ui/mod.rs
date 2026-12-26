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
use crate::engine::errors::{describe_error_text, ErrorAction, ErrorGuidance};
use crate::engine::persist::{CategoryRecord, QueueRecord, ScheduleRecord, SegmentRecord};
use crate::engine::queue::{QueueManager, QueueMoveOp};
use crate::engine::{DownloadRequest, DownloadView, Settings};
use crate::platform;

use theme::{AccentPreset, ThemeMode, ThemePalette};
use widgets::{ToastItem, ToastKind};

const TRAY_UPDATE_INTERVAL: Duration = Duration::from_secs(1);
const SPEED_SAMPLE_INTERVAL: Duration = Duration::from_millis(500);
const MAX_SPEED_SAMPLES: usize = 60;
const APP_ICON_PNG: &[u8] = include_bytes!("../../icons/256x256.png");

#[derive(Debug, Clone)]
pub enum UiEvent {
    ShowWindow,
    PauseAll,
    ResumeAll,
    SetSpeedLimit(i32),
    QuitApp,
    Toast(ToastKind, String),
    ErrorBanner(String),
    ClipboardSuggestion(String),
    PickedDownloadDir(String),
    PickedNewDestDir(String),
    PickedFfmpegPath(String),
    PickedYtdlpPath(String),
    DuplicateWarning(String),
    SystemThemeChanged(bool),
    RefreshNeeded,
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

    pub fn label(self) -> &'static str {
        match self {
            Self::Created => "Eklenme",
            Self::Filename => "Ad",
            Self::Size => "Boyut",
            Self::Progress => "İlerleme",
            Self::Speed => "Hız",
            Self::Status => "Durum",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowAction {
    Pause,
    Resume,
    Retry,
    Refresh,
    Checksum,
    MoveTop,
    MoveUp,
    MoveDown,
    MoveBottom,
    Open,
    Reveal,
    CopyUrl,
    Cancel,
    Remove,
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
    pub checksum: String,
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
            checksum: String::new(),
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
    pub queue_index: usize,
    pub kind_index: usize,
    pub start_hm: String,
    pub stop_hm: String,
    pub power_index: usize,
}

impl Default for ScheduleFormState {
    fn default() -> Self {
        Self {
            open: false,
            queue_index: 0,
            kind_index: 0,
            start_hm: "02:00".into(),
            stop_hm: "07:00".into(),
            power_index: 0,
        }
    }
}

pub struct QueueModalState {
    pub open: bool,
    pub name: String,
    pub concurrent: String,
    pub speed_kbps: String,
}

impl Default for QueueModalState {
    fn default() -> Self {
        Self {
            open: false,
            name: String::new(),
            concurrent: "2".into(),
            speed_kbps: "0".into(),
        }
    }
}

#[derive(Default)]
pub struct CategoryModalState {
    pub open: bool,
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
    pub post_complete_command: String,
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
            post_complete_command: s.post_complete_command.clone(),
        }
    }
}

pub struct UiBridge {
    egui_ctx: Mutex<Option<egui::Context>>,
    hwnd: AtomicIsize,
    window_visible: AtomicBool,
    show_requested: Arc<AtomicBool>,
    dirty: AtomicBool,
    snapshot_dirty: AtomicBool,
    event_tx: mpsc::Sender<UiEvent>,
    tray: Mutex<Option<tray::TrayHandle>>,
    manager: Arc<QueueManager>,
    last_tray_update: Mutex<Option<Instant>>,
    last_tray_tooltip: Mutex<String>,
}

impl UiBridge {
    /// Coalesces engine refresh bursts, updates tray tooltip strictly from lock-free
    /// `active_summary()` at <= 1 Hz, and skips all SQLite/UI repaints when hidden.
    pub fn request_refresh(&self) {
        self.snapshot_dirty.store(true, Ordering::Release);
        if self.dirty.swap(true, Ordering::AcqRel) {
            return;
        }
        self.dirty.store(false, Ordering::Release);

        let now = Instant::now();
        let should_tray = {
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
            let (dl, queued, speed) = self.manager.active_summary();
            let active = dl + queued;
            let next_tip = if active == 0 {
                "My Download Manager".to_string()
            } else {
                format!(
                    "My Download Manager · {active} aktif · {}",
                    format::format_speed(speed)
                )
            };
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

        if self.show_requested.swap(false, Ordering::SeqCst) {
            self.reveal_window();
            return;
        }

        if !self.is_visible_live() {
            return;
        }

        if let Some(ctx) = self.egui_ctx.lock().as_ref() {
            ctx.request_repaint();
        }
    }

    pub fn reveal_window(&self) {
        let hwnd = self.hwnd.load(Ordering::SeqCst);
        platform::show_and_focus_hwnd(hwnd);
        self.window_visible.store(true, Ordering::SeqCst);
        self.snapshot_dirty.store(true, Ordering::Release);
        if let Some(ctx) = self.egui_ctx.lock().as_ref() {
            ctx.request_repaint();
        }
    }

    pub fn hide_window(&self) {
        let hwnd = self.hwnd.load(Ordering::SeqCst);
        platform::hide_hwnd(hwnd);
        self.window_visible.store(false, Ordering::SeqCst);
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
    pub palette: ThemePalette,
    pub logo_texture: Option<egui::TextureHandle>,
    needs_chrome_apply: bool,
    quitting: bool,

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

        if start_hidden {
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
        let draft = SettingsDraft::from_settings(&settings);
        let snapshot = manager.snapshot().unwrap_or_default();
        let queues = manager.list_queues().unwrap_or_default();
        let categories = manager.list_categories().unwrap_or_default();
        let schedules = manager.list_schedules().unwrap_or_default();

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
            palette,
            logo_texture,
            needs_chrome_apply: false,
            quitting: false,
            nav: NavSection::Downloads,
            status_filter: "all".into(),
            search: String::new(),
            search_input_id: None,
            request_search_focus: false,
            sort_col: SortCol::Created,
            sort_asc: false,
            queues_expanded: true,
            categories_expanded: true,
            snapshot,
            queues,
            categories,
            schedules,
            selected_id: None,
            selected_ids: BTreeSet::new(),
            selected_segments: Vec::new(),
            inspector_open: false,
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

    pub fn set_error_banner(&mut self, message: &str) {
        self.error_banner = Some(describe_error_text(message));
    }

    pub fn execute_error_banner_action(&mut self, action: ErrorAction) {
        self.error_banner = None;
        match action {
            ErrorAction::Retry => {
                if let Some(id) = self.selected_id.clone() {
                    self.perform_row_action(&id, RowAction::Retry);
                }
            }
            ErrorAction::RefreshLink | ErrorAction::EditAuth => {
                if let Some(id) = self.selected_id.clone() {
                    self.perform_row_action(&id, RowAction::Refresh);
                }
            }
            ErrorAction::OpenSettings | ErrorAction::CheckDisk => {
                self.nav = NavSection::Settings;
                self.sync_settings_draft();
            }
            ErrorAction::OpenInBrowser => {
                if let Some(item) = self.selected_item() {
                    platform::open_path(&item.url);
                }
            }
            ErrorAction::None => {}
        }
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
        if let Err(err) = validate_download_dir(&self.settings_draft.download_dir) {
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
            post_complete_command: self.settings_draft.post_complete_command.trim().to_string(),
            theme_mode: self.theme_mode.as_str().to_string(),
            accent_color: self.accent_preset.as_str().to_string(),
            mica_enabled: self.mica_requested,
        };

        platform::apply_autostart(next.start_with_windows);
        self.clipboard_enabled
            .store(next.clipboard_watch, Ordering::SeqCst);

        match self.manager.update_settings(next) {
            Ok(saved) => {
                self.speed_limit_index = format::speed_limit_index_for_bps(saved.speed_limit_bps);
                self.settings_draft = SettingsDraft::from_settings(&saved);
                self.push_toast(ToastKind::Success, "Ayarlar kaydedildi.");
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
                self.push_toast(
                    ToastKind::Info,
                    format!("Hız sınırı: {}", format::speed_limit_label(self.speed_limit_index)),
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
        let q = self.search.trim().to_ascii_lowercase();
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
                    let hay_name = d.filename.to_ascii_lowercase();
                    let hay_url = d.url.to_ascii_lowercase();
                    if !hay_name.contains(&q) && !hay_url.contains(&q) {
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
                SortCol::Filename => a
                    .filename
                    .to_ascii_lowercase()
                    .cmp(&b.filename.to_ascii_lowercase()),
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
        manager.clone().spawn(async move {
            let req = DownloadRequest {
                url: trimmed,
                ..DownloadRequest::default()
            };
            match manager.enqueue_fast(req).await {
                Ok(_) => {
                    let _ = tx.send(UiEvent::Toast(ToastKind::Success, "İndirme eklendi.".into()));
                    let _ = tx.send(UiEvent::RefreshNeeded);
                }
                Err(err) => {
                    let _ = tx.send(UiEvent::ErrorBanner(err.to_string()));
                }
            }
        });
    }

    pub fn trigger_duplicate_check(&self) {
        let url = self.new_dialog.url_text.trim().to_string();
        let name = self.new_dialog.filename.trim().to_string();
        if url.is_empty() && name.is_empty() {
            let _ = self.event_tx.send(UiEvent::DuplicateWarning(String::new()));
            return;
        }
        let manager = self.manager.clone();
        let tx = self.event_tx.clone();
        manager.clone().spawn(async move {
            match manager.check_duplicate(&url, &name, None).await {
                Ok(dups) if !dups.is_empty() => {
                    let _ = tx.send(UiEvent::DuplicateWarning(format!(
                        "Benzer bir kayıt zaten var: {} ({})",
                        dups[0].filename, dups[0].status
                    )));
                }
                _ => {
                    let _ = tx.send(UiEvent::DuplicateWarning(String::new()));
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
        let queue_id = self
            .queues
            .get(self.new_dialog.queue_index)
            .map(|q| q.id.clone());

        let manager = self.manager.clone();
        let tx = self.event_tx.clone();

        match mode {
            0 => {
                if url_text.is_empty() {
                    self.push_toast(ToastKind::Error, "Lütfen geçerli bir indirme bağlantısı girin.");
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
                        expected_checksum,
                        ..DownloadRequest::default()
                    };
                    match manager.enqueue_fast(req).await {
                        Ok(_) => {
                            let _ = tx.send(UiEvent::Toast(
                                ToastKind::Success,
                                "İndirme başlatıldı.".into(),
                            ));
                            let _ = tx.send(UiEvent::RefreshNeeded);
                        }
                        Err(err) => {
                            let _ = tx.send(UiEvent::ErrorBanner(err.to_string()));
                        }
                    }
                });
            }
            1 => {
                if batch_text.is_empty() {
                    self.push_toast(ToastKind::Error, "Lütfen en az bir URL girin.");
                    return;
                }
                self.new_dialog.open = false;
                manager.clone().spawn(async move {
                    match manager.enqueue_url_list(&batch_text, queue_id, dest_dir).await {
                        Ok(ids) => {
                            let _ = tx.send(UiEvent::Toast(
                                ToastKind::Success,
                                format!("{} indirme kuyruğa eklendi.", ids.len()),
                            ));
                            let _ = tx.send(UiEvent::RefreshNeeded);
                        }
                        Err(err) => {
                            let _ = tx.send(UiEvent::ErrorBanner(err.to_string()));
                        }
                    }
                });
            }
            2 => {
                if url_text.is_empty() {
                    self.push_toast(ToastKind::Error, "Lütfen bir wildcard URL girin.");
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
                            let _ = tx.send(UiEvent::Toast(
                                ToastKind::Success,
                                format!("{} wildcard indirme eklendi.", ids.len()),
                            ));
                            let _ = tx.send(UiEvent::RefreshNeeded);
                        }
                        Err(err) => {
                            let _ = tx.send(UiEvent::ErrorBanner(err.to_string()));
                        }
                    }
                });
            }
            _ => {
                if batch_text.is_empty() {
                    self.push_toast(ToastKind::Error, "Lütfen bir cURL komutu yapıştırın.");
                    return;
                }
                self.new_dialog.open = false;
                manager.clone().spawn(async move {
                    match manager.enqueue_curl(&batch_text, queue_id, dest_dir).await {
                        Ok(_) => {
                            let _ = tx.send(UiEvent::Toast(
                                ToastKind::Success,
                                "cURL indirmesi başlatıldı.".into(),
                            ));
                            let _ = tx.send(UiEvent::RefreshNeeded);
                        }
                        Err(err) => {
                            let _ = tx.send(UiEvent::ErrorBanner(err.to_string()));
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
            self.push_toast(ToastKind::Error, "Yeni indirme bağlantısı boş olamaz.");
            return;
        }
        let cookies = opt_non_empty(&self.refresh_modal.cookies);
        let referrer = opt_non_empty(&self.refresh_modal.referrer);
        let auth = opt_non_empty(&self.refresh_modal.auth);
        self.refresh_modal.open = false;

        let manager = self.manager.clone();
        let tx = self.event_tx.clone();
        manager.clone().spawn(async move {
            match manager.refresh_link(&id, &new_url, cookies, referrer, auth).await {
                Ok(_) => {
                    let _ = tx.send(UiEvent::Toast(
                        ToastKind::Success,
                        "Bağlantı yenilendi ve devam ettiriliyor.".into(),
                    ));
                    let _ = tx.send(UiEvent::RefreshNeeded);
                }
                Err(err) => {
                    let _ = tx.send(UiEvent::ErrorBanner(err.to_string()));
                }
            }
        });
    }

    pub fn pause_all(&self) {
        let manager = self.manager.clone();
        let tx = self.event_tx.clone();
        manager.clone().spawn(async move {
            if let Err(err) = manager.pause_all().await {
                let _ = tx.send(UiEvent::ErrorBanner(err.to_string()));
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
                let _ = tx.send(UiEvent::ErrorBanner(err.to_string()));
            } else {
                let _ = tx.send(UiEvent::RefreshNeeded);
            }
        });
    }

    pub fn clear_completed(&mut self) {
        match self.manager.clear_completed() {
            Ok(n) => {
                self.refresh_snapshot_now();
                self.push_toast(ToastKind::Info, format!("{n} tamamlanan kayıt temizlendi."));
            }
            Err(err) => self.push_toast(ToastKind::Error, err.to_string()),
        }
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
            RowAction::Reveal => platform::reveal_path(&item.dest_path),
            RowAction::CopyUrl => {
                platform::write_clipboard(&item.url);
                self.push_toast(ToastKind::Info, "Bağlantı panoya kopyalandı.");
            }
        }
    }

    pub fn batch_action(&mut self, action: RowAction) {
        let ids: Vec<String> = self.selected_ids.iter().cloned().collect();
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
                _ => Ok(()),
            };
            if let Err(err) = res {
                let _ = tx.send(UiEvent::ErrorBanner(err.to_string()));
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
            self.push_toast(ToastKind::Info, "Bu kayıt için beklenen checksum tanımlanmadı.");
            return;
        };
        if ExpectedChecksum::parse(&expected).is_none() {
            self.push_toast(
                ToastKind::Error,
                "Checksum biçimi geçersiz (ör. sha256:..., md5:...).",
            );
            return;
        }
        let manager = self.manager.clone();
        let tx = self.event_tx.clone();
        let id = item.id;
        let name = item.filename;
        manager.clone().spawn(async move {
            match manager.verify_checksum(&id, &expected).await {
                Ok(true) => {
                    let _ = tx.send(UiEvent::Toast(
                        ToastKind::Success,
                        format!("{name}: Checksum doğrulandı."),
                    ));
                }
                Ok(false) => {
                    let _ = tx.send(UiEvent::ErrorBanner(format!(
                        "{name}: Checksum uyuşmazlığı!"
                    )));
                }
                Err(err) => {
                    let _ = tx.send(UiEvent::ErrorBanner(err.to_string()));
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
                "Başlangıç saati SS:DD biçiminde olmalıdır (ör. 02:00).",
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
                "Bitiş saati SS:DD biçiminde olmalıdır (ör. 07:00).",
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
            let mut target = now
                .date_naive()
                .and_hms_opt(sh as u32, sm as u32, 0)
                .and_then(|ndt| ndt.and_local_timezone(chrono::Local).single())
                .unwrap_or(now);
            if target <= now {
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
        let sched = ScheduleRecord {
            id: format!("sched-{}", uuid::Uuid::new_v4()),
            queue_id,
            kind,
            start_hm: Some(format!("{sh:02}:{sm:02}")),
            stop_hm,
            days_mask: 0x7F,
            one_time_ts,
            power_action,
            enabled: true,
            stop_pending: false,
        };
        match self.manager.save_schedule(&sched) {
            Ok(()) => {
                self.schedule_form.open = false;
                self.reload_management_lists();
                self.push_toast(ToastKind::Success, "Zamanlayıcı kuralı eklendi.");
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
                            "Zamanlayıcı etkinleştirildi."
                        } else {
                            "Zamanlayıcı duraklatıldı."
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
                self.push_toast(ToastKind::Info, "Zamanlayıcı kuralı silindi.");
            }
            Err(err) => self.push_toast(ToastKind::Error, err.to_string()),
        }
    }

    pub fn submit_add_queue(&mut self) {
        let name = self.queue_modal.name.trim().to_string();
        if name.is_empty() {
            self.push_toast(ToastKind::Error, "Kuyruk adı boş olamaz.");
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
        let queue = QueueRecord {
            id: format!("q-{}", uuid::Uuid::new_v4()),
            name,
            max_concurrent,
            speed_limit_bps: speed_kbps.saturating_mul(1024),
            enabled: true,
            stop_on_complete: false,
            created_at: chrono::Utc::now().timestamp(),
        };
        match self.manager.save_queue(&queue) {
            Ok(()) => {
                self.queue_modal.name.clear();
                self.reload_management_lists();
                self.push_toast(ToastKind::Success, "Yeni kuyruk eklendi.");
            }
            Err(err) => self.push_toast(ToastKind::Error, err.to_string()),
        }
    }

    pub fn delete_queue(&mut self, id: &str) {
        match self.manager.delete_queue(id) {
            Ok(()) => {
                self.reload_management_lists();
                self.push_toast(ToastKind::Info, "Kuyruk silindi.");
            }
            Err(err) => self.push_toast(ToastKind::Error, err.to_string()),
        }
    }

    pub fn submit_add_category(&mut self) {
        let name = self.category_modal.name.trim().to_string();
        if name.is_empty() {
            self.push_toast(ToastKind::Error, "Kategori adı boş olamaz.");
            return;
        }
        let folder = self.category_modal.folder.trim().to_string();
        let cat = CategoryRecord {
            id: format!("cat-{}", uuid::Uuid::new_v4()),
            name: name.clone(),
            folder: if folder.is_empty() { name } else { folder },
            extensions: self.category_modal.extensions.trim().to_string(),
            url_patterns: self.category_modal.url_patterns.trim().to_string(),
            priority: 10,
        };
        match self.manager.save_category(&cat) {
            Ok(()) => {
                self.category_modal.name.clear();
                self.category_modal.folder.clear();
                self.category_modal.extensions.clear();
                self.category_modal.url_patterns.clear();
                self.reload_management_lists();
                self.push_toast(ToastKind::Success, "Yeni kategori eklendi.");
            }
            Err(err) => self.push_toast(ToastKind::Error, err.to_string()),
        }
    }

    pub fn delete_category(&mut self, id: &str) {
        match self.manager.delete_category(id) {
            Ok(()) => {
                self.reload_management_lists();
                self.push_toast(ToastKind::Info, "Kategori silindi.");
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

    pub fn export_list(&self) {
        let manager = self.manager.clone();
        let tx = self.event_tx.clone();
        let bridge = self.bridge.clone();
        std::thread::spawn(move || {
            if let Some(path) = rfd::FileDialog::new()
                .set_file_name("mdm-indirmeler.json")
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
                                    "Liste dışa aktarıldı.".into(),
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
                            let _ = tx2.send(UiEvent::Toast(
                                ToastKind::Success,
                                format!("{count} kayıt güvenle içe aktarıldı."),
                            ));
                        }
                        Err(err) => {
                            let _ = tx2.send(UiEvent::ErrorBanner(err.to_string()));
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
                self.push_toast(ToastKind::Info, format!("{n} eksik kayıt kaldırıldı."));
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
                UiEvent::PauseAll => self.pause_all(),
                UiEvent::ResumeAll => self.resume_all(),
                UiEvent::SetSpeedLimit(idx) => self.apply_speed_limit_preset(idx),
                UiEvent::QuitApp => {
                    self.quitting = true;
                    self.bridge.reveal_window();
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
                UiEvent::Toast(kind, text) => self.push_toast(kind, text),
                UiEvent::ErrorBanner(msg) => self.set_error_banner(&msg),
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
                UiEvent::PickedFfmpegPath(path) => {
                    self.settings_draft.custom_ffmpeg_path = path;
                    self.settings_draft.dirty = true;
                }
                UiEvent::PickedYtdlpPath(path) => {
                    self.settings_draft.custom_ytdlp_path = path;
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
                    self.refresh_snapshot_now();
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

        let (ctrl_f, ctrl_n, ctrl_a, ctrl_v, esc, del, space, enter) = ctx.input(|i| {
            let cmd = i.modifiers.ctrl || i.modifiers.command;
            (
                cmd && i.key_pressed(Key::F),
                cmd && i.key_pressed(Key::N),
                cmd && i.key_pressed(Key::A),
                cmd && i.key_pressed(Key::V),
                i.key_pressed(Key::Escape),
                i.key_pressed(Key::Delete),
                i.key_pressed(Key::Space),
                i.key_pressed(Key::Enter),
            )
        });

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
            if let Some(id) = self.selected_id.clone() {
                self.perform_row_action(&id, RowAction::Open);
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

        for file in dropped {
            if let Ok(content) = std::fs::read_to_string(file.path()) {
                if let Some(url) = content.lines().find_map(|line| {
                    let stripped = line.strip_prefix("URL=").unwrap_or(line);
                    platform::extract_http_url(stripped)
                }) {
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
                    break;
                }
            }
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

impl eframe::App for MdmApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        if self.mica_active {
            [0.0, 0.0, 0.0, 0.0]
        } else {
            self.palette.canvas.to_normalized_gamma_f32()
        }
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if ctx.input(|i| i.viewport().close_requested()) && !self.quitting {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.bridge.hide_window();
            return;
        }

        self.drain_events(ctx);

        if self.needs_chrome_apply {
            self.needs_chrome_apply = false;
            self.apply_palette(ctx);
        }

        if self.bridge.take_snapshot_dirty() && self.bridge.is_visible_live() {
            self.refresh_snapshot_now();
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();

        if !self.bridge.is_visible_live() {
            return;
        }

        self.handle_shortcuts(&ctx);
        self.handle_dropped_files(&ctx);

        let (dl, queued, _) = self.manager.active_summary();
        let has_active = dl + queued > 0;
        let has_power = self.manager.pending_power_action().is_some();

        if has_active {
            self.sample_speeds_if_due();
            if let Some(sel) = self.selected_id.clone() {
                if self.inspector_open {
                    self.selected_segments = self.manager.segments_snapshot(&sel);
                }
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

        // Modals & floating toasts
        modals::show_modals(&ctx, self);
        widgets::draw_toasts(&ctx, &mut self.toasts, &p);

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

fn validate_download_dir(dir: &str) -> Result<(), String> {
    let trimmed = dir.trim();
    if trimmed.is_empty() {
        return Err("İndirme klasörü boş olamaz.".into());
    }
    let path = Path::new(trimmed);
    std::fs::create_dir_all(path).map_err(|e| format!("Klasör oluşturulamadı: {e}"))?;
    let probe = path.join(format!(".mdm-write-test-{}.tmp", fastrand::u64(..)));
    std::fs::write(&probe, b"ok").map_err(|e| format!("Klasöre yazma izni yok: {e}"))?;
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
    runtime: tokio::runtime::Runtime,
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
        dirty: AtomicBool::new(false),
        snapshot_dirty: AtomicBool::new(true),
        event_tx: event_tx.clone(),
        tray: Mutex::new(None),
        manager: manager.clone(),
        last_tray_update: Mutex::new(None),
        last_tray_tooltip: Mutex::new(String::new()),
    });

    let bridge_for_tray = bridge.clone();
    let tray_handle = tray::TrayHandle::spawn(
        event_tx.clone(),
        Arc::new(move || {
            bridge_for_tray.reveal_window();
        }),
    );
    *bridge.tray.lock() = Some(tray_handle);
    *bridge_slot.lock() = Some(bridge.clone());

    let mut viewport = ViewportBuilder::default()
        .with_title("My Download Manager")
        .with_inner_size([1200.0, 760.0])
        .with_min_inner_size([920.0, 580.0])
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
        "My Download Manager",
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

    if let Some(tray) = bridge.tray.lock().take() {
        tray.stop();
    }
    drop(runtime);
}
