mod format;

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use slint::{CloseRequestResponse, ComponentHandle, Model, ModelRc, SharedString, VecModel};

use crate::engine::checksum::ExpectedChecksum;
use crate::engine::errors::{describe_error_text, ErrorAction};
use crate::engine::persist::{CategoryRecord, QueueRecord, ScheduleRecord};
use crate::engine::queue::{QueueManager, QueueMoveOp};
use crate::engine::{DownloadRequest, DownloadView, Settings};
use crate::platform;

slint::include_modules!();

const TRAY_UPDATE_INTERVAL: Duration = Duration::from_secs(1);

pub struct UiBridge {
    pub window: slint::Weak<MainWindow>,
    pub tray: slint::Weak<AppTray>,
    pub show_requested: Arc<AtomicBool>,
    dirty: Arc<AtomicBool>,
}

impl UiBridge {
    /// Coalesces bursts of engine updates into a single event-loop dispatch.
    pub fn request_refresh(&self) {
        if self.dirty.swap(true, Ordering::AcqRel) {
            return;
        }
        let dirty = self.dirty.clone();
        let window = self.window.clone();
        let tray = self.tray.clone();
        let show_requested = self.show_requested.clone();
        let _ = slint::invoke_from_event_loop(move || {
            dirty.store(false, Ordering::Release);
            if show_requested.swap(false, Ordering::SeqCst) {
                if let Some(window) = window.upgrade() {
                    let _ = window.show();
                    window.window().set_minimized(false);
                    platform::apply_window_chrome(&window);
                    STATE.with(|slot| {
                        if let Some(state) = slot.borrow_mut().as_mut() {
                            state.window_visible = true;
                        }
                    });
                }
            }
            refresh_ui(&window, &tray, false);
        });
    }
}

thread_local! {
    static STATE: RefCell<Option<UiState>> = const { RefCell::new(None) };
}

#[derive(Clone, PartialEq, Eq)]
struct StructuralKey {
    ordered_ids: Vec<String>,
    filter: String,
    active_queue_id: String,
    active_category_id: String,
    search: String,
    sort_col: String,
    sort_asc: bool,
    selected_ids: Vec<String>,
}

struct UiState {
    manager: Arc<QueueManager>,
    runtime_handle: tokio::runtime::Handle,
    snapshot: Vec<DownloadView>,
    queues: Vec<QueueRecord>,
    categories: Vec<CategoryRecord>,
    schedules: Vec<ScheduleRecord>,
    filter: String,
    active_queue_id: String,
    active_category_id: String,
    search: String,
    sort_col: String,
    sort_asc: bool,
    selected_id: String,
    selected_ids: BTreeSet<String>,
    window_visible: bool,
    last_tray_update: Option<Instant>,
    last_tray_tooltip: String,
    last_structural_key: Option<StructuralKey>,
    last_rows: Vec<DownloadRow>,
    pending_error_action: ErrorAction,
    sidebar_dirty: bool,
}

pub fn run_ui(
    manager: Arc<QueueManager>,
    runtime: tokio::runtime::Runtime,
    bridge_slot: Arc<parking_lot::Mutex<Option<Arc<UiBridge>>>>,
    show_requested: Arc<AtomicBool>,
    clipboard_enabled: Arc<AtomicBool>,
    start_hidden: bool,
) {
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("winit-software".into())
        .select()
        .expect("slint software backend");

    let window = MainWindow::new().expect("main window");
    let tray = AppTray::new().expect("tray");
    let model = Rc::new(VecModel::<DownloadRow>::from(Vec::new()));
    window.set_downloads(ModelRc::from(model.clone()));

    let settings = manager.settings.lock().clone();
    apply_settings_to_window(&window, &settings);
    window.set_settings_autostart(platform::is_autostart_enabled());
    clipboard_enabled.store(settings.clipboard_watch, Ordering::SeqCst);

    let queues = manager.list_queues().unwrap_or_default();
    let categories = manager.list_categories().unwrap_or_default();
    let schedules = manager.list_schedules().unwrap_or_default();
    let runtime_handle = runtime.handle().clone();

    STATE.with(|slot| {
        *slot.borrow_mut() = Some(UiState {
            manager: manager.clone(),
            runtime_handle,
            snapshot: manager.snapshot().unwrap_or_default(),
            queues,
            categories,
            schedules,
            filter: "all".into(),
            active_queue_id: String::new(),
            active_category_id: String::new(),
            search: String::new(),
            sort_col: "created".into(),
            sort_asc: false,
            selected_id: String::new(),
            selected_ids: BTreeSet::new(),
            window_visible: !start_hidden,
            last_tray_update: None,
            last_tray_tooltip: String::new(),
            last_structural_key: None,
            last_rows: Vec::new(),
            pending_error_action: ErrorAction::None,
            sidebar_dirty: true,
        });
    });

    let bridge = Arc::new(UiBridge {
        window: window.as_weak(),
        tray: tray.as_weak(),
        show_requested: show_requested.clone(),
        dirty: Arc::new(AtomicBool::new(false)),
    });
    *bridge_slot.lock() = Some(bridge.clone());

    wire_window(&window, manager.clone(), model.clone(), clipboard_enabled.clone());
    wire_tray(&window, &tray, manager.clone());

    window.window().on_close_requested({
        let window_weak = window.as_weak();
        move || {
            if let Some(window) = window_weak.upgrade() {
                let _ = window.hide();
                STATE.with(|slot| {
                    if let Some(state) = slot.borrow_mut().as_mut() {
                        state.window_visible = false;
                    }
                });
            }
            CloseRequestResponse::HideWindow
        }
    });

    refresh_ui(&window.as_weak(), &tray.as_weak(), true);

    tray.show().expect("show tray");
    if start_hidden {
        let _ = window.hide();
    } else {
        window.show().expect("show window");
        platform::apply_window_chrome(&window);
    }

    slint::run_event_loop().expect("event loop");
    drop(runtime);
}

fn wire_tray(window: &MainWindow, tray: &AppTray, manager: Arc<QueueManager>) {
    tray.on_show_window({
        let window_weak = window.as_weak();
        let tray_weak = tray.as_weak();
        move || {
            show_window(&window_weak);
            refresh_ui(&window_weak, &tray_weak, true);
        }
    });
    tray.on_pause_all({
        let manager = manager.clone();
        let window_weak = window.as_weak();
        move || {
            let manager = manager.clone();
            let window_weak = window_weak.clone();
            manager.clone().spawn(async move {
                if let Err(err) = manager.pause_all().await {
                    post_error(&window_weak, &err.to_string());
                }
            });
        }
    });
    tray.on_resume_all({
        let manager = manager.clone();
        let window_weak = window.as_weak();
        move || {
            let manager = manager.clone();
            let window_weak = window_weak.clone();
            manager.clone().spawn(async move {
                if let Err(err) = manager.resume_all().await {
                    post_error(&window_weak, &err.to_string());
                }
            });
        }
    });
    tray.on_set_speed_limit({
        let manager = manager.clone();
        let window_weak = window.as_weak();
        move |idx| {
            apply_speed_limit_preset(&manager, &window_weak, idx);
        }
    });
    tray.on_quit_app({
        let manager = manager.clone();
        move || {
            let handle = STATE.with(|slot| slot.borrow().as_ref().map(|s| s.runtime_handle.clone()));
            if let Some(handle) = handle {
                handle.block_on(manager.shutdown_graceful(Duration::from_secs(4)));
            }
            let _ = slint::quit_event_loop();
        }
    });
}

fn wire_window(
    window: &MainWindow,
    manager: Arc<QueueManager>,
    model: Rc<VecModel<DownloadRow>>,
    clipboard_enabled: Arc<AtomicBool>,
) {
    window.on_add_download({
        let manager = manager.clone();
        let window_weak = window.as_weak();
        move |url| {
            let url = url.trim().to_string();
            if url.is_empty() {
                set_error(&window_weak, "URL boş olamaz");
                return;
            }
            if let Some(win) = window_weak.upgrade() {
                win.set_url_text(SharedString::new());
                clear_error(&win);
            }
            let manager = manager.clone();
            let window_weak = window_weak.clone();
            manager.clone().spawn(async move {
                let req = DownloadRequest {
                    url,
                    ..DownloadRequest::default()
                };
                if let Err(err) = manager.enqueue_fast(req).await {
                    post_error(&window_weak, &err.to_string());
                }
            });
        }
    });

    window.on_search_changed({
        let window_weak = window.as_weak();
        let model = model.clone();
        move |text| {
            STATE.with(|slot| {
                if let Some(state) = slot.borrow_mut().as_mut() {
                    state.search = text.to_string();
                }
            });
            if let Some(win) = window_weak.upgrade() {
                publish_rows(&win, &model);
            }
        }
    });

    window.on_filter_changed({
        let window_weak = window.as_weak();
        let model = model.clone();
        move |filter| {
            STATE.with(|slot| {
                if let Some(state) = slot.borrow_mut().as_mut() {
                    if filter.as_str() != "settings" {
                        state.filter = filter.to_string();
                        state.active_queue_id.clear();
                        state.active_category_id.clear();
                    }
                    state.sidebar_dirty = true;
                }
            });
            if let Some(win) = window_weak.upgrade() {
                if filter.as_str() == "settings" {
                    win.set_settings_open(true);
                } else {
                    win.set_filter(filter);
                    win.set_active_queue_id(SharedString::new());
                    win.set_active_category_id(SharedString::new());
                    win.set_settings_open(false);
                    publish_sidebar(&win);
                    publish_rows(&win, &model);
                }
            }
        }
    });

    window.on_queue_filter_changed({
        let window_weak = window.as_weak();
        let model = model.clone();
        move |queue_id| {
            let qid = queue_id.to_string();
            STATE.with(|slot| {
                if let Some(state) = slot.borrow_mut().as_mut() {
                    state.filter = "all".into();
                    state.active_queue_id = qid.clone();
                    state.active_category_id.clear();
                    state.sidebar_dirty = true;
                }
            });
            if let Some(win) = window_weak.upgrade() {
                win.set_active_queue_id(qid.into());
                win.set_active_category_id(SharedString::new());
                win.set_settings_open(false);
                publish_sidebar(&win);
                publish_rows(&win, &model);
            }
        }
    });

    window.on_category_filter_changed({
        let window_weak = window.as_weak();
        let model = model.clone();
        move |cat_id| {
            let cid = cat_id.to_string();
            STATE.with(|slot| {
                if let Some(state) = slot.borrow_mut().as_mut() {
                    state.filter = "all".into();
                    state.active_queue_id.clear();
                    state.active_category_id = cid.clone();
                    state.sidebar_dirty = true;
                }
            });
            if let Some(win) = window_weak.upgrade() {
                win.set_active_queue_id(SharedString::new());
                win.set_active_category_id(cid.into());
                win.set_settings_open(false);
                publish_sidebar(&win);
                publish_rows(&win, &model);
            }
        }
    });

    window.on_sort_changed({
        let window_weak = window.as_weak();
        let model = model.clone();
        move |col| {
            let (next_col, next_asc) = STATE.with(|slot| {
                let mut borrow = slot.borrow_mut();
                let Some(state) = borrow.as_mut() else {
                    return ("created".to_string(), false);
                };
                if state.sort_col == col.as_str() {
                    state.sort_asc = !state.sort_asc;
                } else {
                    state.sort_col = col.to_string();
                    state.sort_asc = col.as_str() == "filename" || col.as_str() == "status";
                }
                (state.sort_col.clone(), state.sort_asc)
            });
            if let Some(win) = window_weak.upgrade() {
                win.set_sort_col(next_col.into());
                win.set_sort_asc(next_asc);
                publish_rows(&win, &model);
            }
        }
    });

    window.on_select_row({
        let window_weak = window.as_weak();
        let model = model.clone();
        move |id| {
            let id_str = id.to_string();
            STATE.with(|slot| {
                if let Some(state) = slot.borrow_mut().as_mut() {
                    state.selected_id = id_str.clone();
                    state.selected_ids.clear();
                    if !id_str.is_empty() {
                        state.selected_ids.insert(id_str);
                    }
                }
            });
            if let Some(win) = window_weak.upgrade() {
                publish_rows(&win, &model);
            }
        }
    });

    window.on_toggle_row_selection({
        let window_weak = window.as_weak();
        let model = model.clone();
        move |id| {
            let id_str = id.to_string();
            STATE.with(|slot| {
                if let Some(state) = slot.borrow_mut().as_mut() {
                    if !state.selected_ids.remove(&id_str) {
                        state.selected_ids.insert(id_str.clone());
                        state.selected_id = id_str;
                    } else if state.selected_id == id_str {
                        state.selected_id = state.selected_ids.iter().next().cloned().unwrap_or_default();
                    }
                }
            });
            if let Some(win) = window_weak.upgrade() {
                publish_rows(&win, &model);
            }
        }
    });

    window.on_select_all_rows({
        let window_weak = window.as_weak();
        let model = model.clone();
        move || {
            STATE.with(|slot| {
                if let Some(state) = slot.borrow_mut().as_mut() {
                    let visible_ids: Vec<String> = filtered_sorted_items(state)
                        .into_iter()
                        .map(|item| item.id.clone())
                        .collect();
                    state.selected_ids.clear();
                    for id in &visible_ids {
                        state.selected_ids.insert(id.clone());
                    }
                    if let Some(first) = visible_ids.first() {
                        state.selected_id = first.clone();
                    }
                }
            });
            if let Some(win) = window_weak.upgrade() {
                publish_rows(&win, &model);
            }
        }
    });

    window.on_open_row({
        let window_weak = window.as_weak();
        move |id| {
            if let Some(item) = find_item(id.as_str()) {
                if item.status == "completed" {
                    request_open_file(&window_weak, &item);
                } else {
                    platform::reveal_path(&item.dest_path);
                }
            }
        }
    });

    window.on_row_context_action({
        let manager = manager.clone();
        let window_weak = window.as_weak();
        let model = model.clone();
        move |id, action| {
            let id_str = id.to_string();
            STATE.with(|slot| {
                if let Some(state) = slot.borrow_mut().as_mut() {
                    state.selected_id = id_str.clone();
                    state.selected_ids.clear();
                    state.selected_ids.insert(id_str.clone());
                }
            });
            if let Some(win) = window_weak.upgrade() {
                publish_rows(&win, &model);
            }

            let Some(item) = find_item(&id_str) else {
                return;
            };
            match action.as_str() {
                "pause" => run_id_action(&manager, &window_weak, id_str, Action::Pause),
                "resume" => run_id_action(&manager, &window_weak, id_str, Action::Resume),
                "retry" => run_id_action(&manager, &window_weak, id_str, Action::Retry),
                "cancel" => run_id_action(&manager, &window_weak, id_str, Action::Cancel),
                "remove" => run_id_action(&manager, &window_weak, id_str, Action::Remove),
                "open" => request_open_file(&window_weak, &item),
                "reveal" => platform::reveal_path(&item.dest_path),
                "copy-url" => {
                    platform::write_clipboard(&item.url);
                    set_info(&window_weak, "Bağlantı panoya kopyalandı.");
                }
                "refresh" => open_refresh_for_item(&window_weak, &item),
                "checksum" => run_checksum_verify(&manager, &window_weak, &item),
                "move-top" => run_queue_move(&manager, &window_weak, &item, QueueMoveOp::Top),
                "move-up" => run_queue_move(&manager, &window_weak, &item, QueueMoveOp::Up),
                "move-down" => run_queue_move(&manager, &window_weak, &item, QueueMoveOp::Down),
                "move-bottom" => run_queue_move(&manager, &window_weak, &item, QueueMoveOp::Bottom),
                _ => {}
            }
        }
    });

    bind_id_action(window, manager.clone(), window.as_weak(), Action::Pause);
    bind_id_action(window, manager.clone(), window.as_weak(), Action::Resume);
    bind_id_action(window, manager.clone(), window.as_weak(), Action::Retry);
    bind_id_action(window, manager.clone(), window.as_weak(), Action::Cancel);
    bind_id_action(window, manager.clone(), window.as_weak(), Action::Remove);

    window.on_open_selected({
        let window_weak = window.as_weak();
        move || {
            if let Some(item) = selected_item() {
                request_open_file(&window_weak, &item);
            }
        }
    });
    window.on_confirm_open_exec({
        let window_weak = window.as_weak();
        move || {
            if let Some(win) = window_weak.upgrade() {
                let path = win.get_confirm_open_path().to_string();
                win.set_confirm_open_path(SharedString::new());
                win.set_confirm_open_name(SharedString::new());
                if !path.is_empty() {
                    platform::open_path(&path);
                }
            }
        }
    });
    window.on_dismiss_open_exec({
        let window_weak = window.as_weak();
        move || {
            if let Some(win) = window_weak.upgrade() {
                win.set_confirm_open_path(SharedString::new());
                win.set_confirm_open_name(SharedString::new());
            }
        }
    });
    window.on_reveal_selected(|| {
        if let Some(item) = selected_item() {
            platform::reveal_path(&item.dest_path);
        }
    });
    window.on_copy_selected_url({
        let window_weak = window.as_weak();
        move || {
            if let Some(item) = selected_item() {
                platform::write_clipboard(&item.url);
                set_info(&window_weak, "Bağlantı panoya kopyalandı.");
            }
        }
    });
    window.on_open_refresh_dialog({
        let window_weak = window.as_weak();
        move || {
            if let Some(item) = selected_item() {
                open_refresh_for_item(&window_weak, &item);
            }
        }
    });
    window.on_close_refresh_dialog({
        let window_weak = window.as_weak();
        move || {
            if let Some(win) = window_weak.upgrade() {
                win.set_refresh_open(false);
                win.set_refresh_auth(SharedString::new());
            }
        }
    });
    window.on_submit_refresh_link({
        let manager = manager.clone();
        let window_weak = window.as_weak();
        move || {
            let Some(win) = window_weak.upgrade() else {
                return;
            };
            let id = win.get_refresh_target_id().to_string();
            let new_url = win.get_refresh_new_url().trim().to_string();
            if new_url.is_empty() {
                set_error(&window_weak, "Yeni bağlantı boş olamaz");
                return;
            }
            let cookies = opt_non_empty(win.get_refresh_cookies().as_str());
            let referrer = opt_non_empty(win.get_refresh_referrer().as_str());
            let auth = opt_non_empty(win.get_refresh_auth().as_str());
            win.set_refresh_open(false);
            win.set_refresh_auth(SharedString::new());

            let manager = manager.clone();
            let window_weak = window_weak.clone();
            manager.clone().spawn(async move {
                match manager
                    .refresh_link(&id, &new_url, cookies, referrer, auth)
                    .await
                {
                    Ok(_) => post_info(&window_weak, "Bağlantı yenilendi ve indirme sürdürüldü."),
                    Err(err) => post_error(&window_weak, &err.to_string()),
                }
            });
        }
    });
    window.on_verify_selected_checksum({
        let manager = manager.clone();
        let window_weak = window.as_weak();
        move || {
            if let Some(item) = selected_item() {
                run_checksum_verify(&manager, &window_weak, &item);
            }
        }
    });
    window.on_toggle_pause_selected({
        let manager = manager.clone();
        let window_weak = window.as_weak();
        move || {
            let Some(item) = selected_item() else {
                return;
            };
            if item.status == "downloading" || item.status == "queued" {
                run_id_action(&manager, &window_weak, item.id, Action::Pause);
            } else if matches!(item.status.as_str(), "paused" | "error") {
                run_id_action(&manager, &window_weak, item.id, Action::Resume);
            }
        }
    });
    window.on_pause_all({
        let manager = manager.clone();
        let window_weak = window.as_weak();
        move || {
            let manager = manager.clone();
            let window_weak = window_weak.clone();
            manager.clone().spawn(async move {
                if let Err(err) = manager.pause_all().await {
                    post_error(&window_weak, &err.to_string());
                }
            });
        }
    });
    window.on_resume_all({
        let manager = manager.clone();
        let window_weak = window.as_weak();
        move || {
            let manager = manager.clone();
            let window_weak = window_weak.clone();
            manager.clone().spawn(async move {
                if let Err(err) = manager.resume_all().await {
                    post_error(&window_weak, &err.to_string());
                }
            });
        }
    });
    window.on_clear_completed({
        let manager = manager.clone();
        let window_weak = window.as_weak();
        move || match manager.clear_completed() {
            Ok(n) => set_info(&window_weak, &format!("{n} tamamlanan kayıt temizlendi.")),
            Err(err) => set_error(&window_weak, &err.to_string()),
        }
    });
    window.on_speed_limit_changed({
        let manager = manager.clone();
        let window_weak = window.as_weak();
        move |idx| {
            apply_speed_limit_preset(&manager, &window_weak, idx);
        }
    });
    window.on_dismiss_error({
        let window_weak = window.as_weak();
        move || {
            if let Some(win) = window_weak.upgrade() {
                clear_error(&win);
            }
        }
    });
    window.on_error_action_clicked({
        let manager = manager.clone();
        let window_weak = window.as_weak();
        move || {
            let action = STATE.with(|slot| {
                slot.borrow()
                    .as_ref()
                    .map(|s| s.pending_error_action)
                    .unwrap_or(ErrorAction::None)
            });
            match action {
                ErrorAction::Retry => {
                    if let Some(item) = selected_item() {
                        run_id_action(&manager, &window_weak, item.id, Action::Retry);
                    }
                }
                ErrorAction::RefreshLink => {
                    if let Some(item) = selected_item() {
                        open_refresh_for_item(&window_weak, &item);
                    }
                }
                ErrorAction::OpenSettings | ErrorAction::CheckDisk => {
                    if let Some(win) = window_weak.upgrade() {
                        win.set_settings_open(true);
                    }
                }
                ErrorAction::OpenInBrowser => {
                    if let Some(item) = selected_item() {
                        platform::open_path(&item.url);
                    }
                }
                ErrorAction::EditAuth => {
                    if let Some(item) = selected_item() {
                        open_refresh_for_item(&window_weak, &item);
                    }
                }
                ErrorAction::None => {}
            }
            if let Some(win) = window_weak.upgrade() {
                clear_error(&win);
            }
        }
    });
    window.on_dismiss_info({
        let window_weak = window.as_weak();
        move || {
            if let Some(win) = window_weak.upgrade() {
                win.set_info_text(SharedString::new());
            }
        }
    });
    window.on_accept_clipboard_suggestion({
        let manager = manager.clone();
        let window_weak = window.as_weak();
        move || {
            let Some(win) = window_weak.upgrade() else {
                return;
            };
            let url = win.get_clipboard_suggestion_url().trim().to_string();
            win.set_clipboard_suggestion_url(SharedString::new());
            if url.is_empty() {
                return;
            }
            let manager = manager.clone();
            let window_weak = window_weak.clone();
            manager.clone().spawn(async move {
                let req = DownloadRequest {
                    url,
                    ..DownloadRequest::default()
                };
                if let Err(err) = manager.enqueue_fast(req).await {
                    post_error(&window_weak, &err.to_string());
                }
            });
        }
    });
    window.on_dismiss_clipboard_suggestion({
        let window_weak = window.as_weak();
        move || {
            if let Some(win) = window_weak.upgrade() {
                win.set_clipboard_suggestion_url(SharedString::new());
            }
        }
    });
    window.on_cancel_power_action({
        let manager = manager.clone();
        let window_weak = window.as_weak();
        move || {
            manager.cancel_power_action();
            let shutdown_res = platform::cancel_pending_shutdown();
            if let Some(win) = window_weak.upgrade() {
                win.set_power_action_label(SharedString::new());
                win.set_power_action_secs(0);
            }
            match shutdown_res {
                Ok(()) => set_info(&window_weak, "Planlanan güç eylemi iptal edildi."),
                Err(err) => set_error(
                    &window_weak,
                    &format!("Planlanan kapatma iptal edilemedi: {err}"),
                ),
            }
        }
    });

    // New Download / Batch / Wildcard / cURL dialog
    window.on_open_new_dialog({
        let manager = manager.clone();
        let window_weak = window.as_weak();
        move || {
            let Some(win) = window_weak.upgrade() else {
                return;
            };
            let settings = manager.settings.lock().clone();
            win.set_new_dest_dir(settings.download_dir.into());
            win.set_new_connections(settings.connections as f32);
            win.set_new_filename(SharedString::new());
            win.set_new_checksum(SharedString::new());
            win.set_new_duplicate_warning(SharedString::new());
            win.set_new_queue_index(0);
            win.set_new_dialog_open(true);
        }
    });
    window.on_close_new_dialog({
        let window_weak = window.as_weak();
        move || {
            if let Some(win) = window_weak.upgrade() {
                win.set_new_dialog_open(false);
            }
        }
    });
    window.on_pick_new_dest_folder({
        let window_weak = window.as_weak();
        move || {
            if let Some(path) = rfd::FileDialog::new().pick_folder() {
                if let Some(win) = window_weak.upgrade() {
                    win.set_new_dest_dir(path.to_string_lossy().into_owned().into());
                }
            }
        }
    });
    window.on_check_new_duplicate({
        let manager = manager.clone();
        let window_weak = window.as_weak();
        move || {
            let Some(win) = window_weak.upgrade() else {
                return;
            };
            let url = win.get_new_url_text().trim().to_string();
            let filename = win.get_new_filename().trim().to_string();
            if url.len() < 8 && filename.is_empty() {
                win.set_new_duplicate_warning(SharedString::new());
                return;
            }
            let manager = manager.clone();
            let window_weak = window_weak.clone();
            manager.clone().spawn(async move {
                if let Ok(dups) = manager.check_duplicate(&url, &filename, None).await {
                    let msg = if let Some(first) = dups.first() {
                        format!(
                            "Benzer kayıt mevcut: {} ({})",
                            first.filename, first.status
                        )
                    } else {
                        String::new()
                    };
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = window_weak.upgrade() {
                            w.set_new_duplicate_warning(msg.into());
                        }
                    });
                }
            });
        }
    });
    window.on_submit_new_dialog({
        let manager = manager.clone();
        let window_weak = window.as_weak();
        move || {
            let Some(win) = window_weak.upgrade() else {
                return;
            };
            let mode = win.get_new_dialog_mode();
            let url_text = win.get_new_url_text().trim().to_string();
            let batch_text = win.get_new_batch_text().to_string();
            let filename = opt_non_empty(win.get_new_filename().as_str());
            let dest_dir = opt_non_empty(win.get_new_dest_dir().as_str());
            let connections = Some(win.get_new_connections().round().clamp(1.0, 16.0) as u32);
            let checksum = opt_non_empty(win.get_new_checksum().as_str());
            let queue_idx = win.get_new_queue_index();
            let queue_id = STATE.with(|slot| {
                let s = slot.borrow();
                s.as_ref()
                    .and_then(|st| st.queues.get(queue_idx.max(0) as usize))
                    .map(|q| q.id.clone())
            });

            win.set_new_dialog_open(false);
            let manager = manager.clone();
            let window_weak = window_weak.clone();
            manager.clone().spawn(async move {
                let result: Result<String, crate::engine::EngineError> = match mode {
                    0 => {
                        let req = DownloadRequest {
                            url: url_text,
                            filename,
                            dest_dir,
                            connections,
                            queue_id,
                            expected_checksum: checksum,
                            ..DownloadRequest::default()
                        };
                        manager.enqueue_fast(req).await.map(|_| "İndirme eklendi.".into())
                    }
                    1 => manager
                        .enqueue_url_list(&batch_text, queue_id, dest_dir)
                        .await
                        .map(|v| format!("{} toplu indirme eklendi.", v.len())),
                    2 => manager
                        .enqueue_wildcard(&url_text, 1000, queue_id, dest_dir)
                        .await
                        .map(|v| format!("{} wildcard indirme eklendi.", v.len())),
                    _ => manager
                        .enqueue_curl(&batch_text, queue_id, dest_dir)
                        .await
                        .map(|_| "cURL indirmesi eklendi.".into()),
                };
                match result {
                    Ok(msg) => post_info(&window_weak, &msg),
                    Err(err) => post_error(&window_weak, &err.to_string()),
                }
            });
        }
    });

    window.on_pick_folder({
        let window_weak = window.as_weak();
        move || {
            if let Some(path) = rfd::FileDialog::new().pick_folder() {
                if let Some(win) = window_weak.upgrade() {
                    win.set_settings_dir(path.to_string_lossy().into_owned().into());
                }
            }
        }
    });
    window.on_save_settings({
        let manager = manager.clone();
        let window_weak = window.as_weak();
        move || {
            let Some(win) = window_weak.upgrade() else {
                return;
            };
            let dir = win.get_settings_dir().trim().to_string();
            if let Err(msg) = validate_download_dir(&dir) {
                set_error(&window_weak, &msg);
                return;
            }
            let speed_kbps: u64 = win
                .get_settings_speed_limit_kbps()
                .trim()
                .parse::<u64>()
                .unwrap_or(0);
            let speed_mode = match win.get_settings_speed_mode_index() {
                1 => "always",
                2 => "when_busy",
                _ => "off",
            };
            let dup_strategy = match win.get_settings_duplicate_index() {
                1 => "overwrite",
                2 => "skip",
                _ => "rename",
            };
            let read_timeout_secs = win
                .get_settings_read_timeout_secs()
                .trim()
                .parse::<u64>()
                .unwrap_or(30)
                .clamp(5, 600);
            let memory_budget_mb = win
                .get_settings_memory_budget_mb()
                .trim()
                .parse::<u64>()
                .unwrap_or(64)
                .clamp(4, 256);
            let min_capture_size_kb = win
                .get_settings_min_capture_kb()
                .trim()
                .parse::<u64>()
                .unwrap_or(0);
            let excluded_sites: Vec<String> = win
                .get_settings_excluded_sites()
                .split([',', ';', '\n'])
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();

            let next = Settings {
                download_dir: dir,
                connections: win.get_settings_connections().round().clamp(1.0, 16.0) as u32,
                max_concurrent: win.get_settings_concurrent().round().clamp(1.0, 8.0) as u32,
                start_with_windows: win.get_settings_autostart(),
                clipboard_watch: win.get_settings_clipboard(),
                notify_on_complete: win.get_settings_notify(),
                speed_limit_bps: speed_kbps.saturating_mul(1024),
                speed_limit_mode: speed_mode.into(),
                proxy_url: win.get_settings_proxy_url().trim().to_string(),
                http1_only: win.get_settings_http1_only(),
                read_timeout_secs,
                memory_budget_mb,
                min_capture_size_kb,
                capture_enabled: win.get_settings_capture_enabled(),
                hold_to_capture: win.get_settings_hold_to_capture(),
                allow_incognito_capture: win.get_settings_allow_incognito(),
                excluded_sites,
                keep_awake: win.get_settings_keep_awake(),
                apply_server_timestamp: win.get_settings_server_timestamp(),
                defender_scan_on_complete: win.get_settings_defender_scan(),
                duplicate_strategy: dup_strategy.into(),
                custom_ffmpeg_path: win.get_settings_custom_ffmpeg().trim().to_string(),
                custom_ytdlp_path: win.get_settings_custom_ytdlp().trim().to_string(),
                post_complete_command: win.get_settings_post_command().trim().to_string(),
            };
            match manager.update_settings(next) {
                Ok(saved) => {
                    apply_settings_to_window(&win, &saved);
                    platform::apply_autostart(saved.start_with_windows);
                    clipboard_enabled.store(saved.clipboard_watch, Ordering::SeqCst);
                    clear_error(&win);
                    win.set_info_text("Ayarlar kaydedildi.".into());
                    win.set_settings_open(false);
                }
                Err(err) => set_error(&window_weak, &err.to_string()),
            }
        }
    });
    window.on_export_list({
        let manager = manager.clone();
        let window_weak = window.as_weak();
        move || {
            let Some(path) = rfd::FileDialog::new()
                .add_filter("JSON", &["json"])
                .set_file_name("mdm-export.json")
                .save_file()
            else {
                return;
            };
            let manager = manager.clone();
            let window_weak = window_weak.clone();
            manager.clone().spawn(async move {
                match manager.export_list_json().await.and_then(|txt| {
                    std::fs::write(&path, txt).map_err(crate::engine::EngineError::from)
                }) {
                    Ok(()) => post_info(&window_weak, "Liste dışa aktarıldı."),
                    Err(err) => post_error(&window_weak, &err.to_string()),
                }
            });
        }
    });
    window.on_import_list({
        let manager = manager.clone();
        let window_weak = window.as_weak();
        move || {
            let Some(path) = rfd::FileDialog::new()
                .add_filter("JSON", &["json"])
                .pick_file()
            else {
                return;
            };
            let manager = manager.clone();
            let window_weak = window_weak.clone();
            manager.clone().spawn(async move {
                let res = match std::fs::read_to_string(&path) {
                    Ok(txt) => manager.import_list_json(&txt).await,
                    Err(err) => Err(crate::engine::EngineError::from(err)),
                };
                match res {
                    Ok(count) => post_info(&window_weak, &format!("{count} kayıt güvenle içe aktarıldı.")),
                    Err(err) => post_error(&window_weak, &err.to_string()),
                }
            });
        }
    });
    window.on_remove_missing_files({
        let manager = manager.clone();
        let window_weak = window.as_weak();
        move || match manager.remove_missing_from_disk() {
            Ok(n) => set_info(&window_weak, &format!("{n} eksik kayıt kaldırıldı.")),
            Err(err) => set_error(&window_weak, &err.to_string()),
        }
    });
    window.on_paste_url({
        let window_weak = window.as_weak();
        move || {
            if let Some(text) = platform::read_clipboard() {
                if let Some(win) = window_weak.upgrade() {
                    if let Some(url) = platform::extract_http_url(&text) {
                        win.set_url_text(url.into());
                    } else {
                        win.set_url_text(text.trim().into());
                    }
                    win.invoke_focus_url();
                }
            }
        }
    });

    // Scheduler management (P2-1)
    window.on_add_schedule({
        let manager = manager.clone();
        let window_weak = window.as_weak();
        move || {
            let Some(win) = window_weak.upgrade() else {
                return;
            };
            let start_hm = win.get_sched_start_hm().trim().to_string();
            let stop_hm_raw = win.get_sched_stop_hm().trim().to_string();
            let Some((sh, sm)) = parse_hm_str(&start_hm) else {
                set_error(&window_weak, "Başlangıç saati SS:DD biçiminde olmalıdır (ör. 02:00)");
                return;
            };
            let stop_hm = if stop_hm_raw.is_empty() {
                None
            } else if parse_hm_str(&stop_hm_raw).is_some() {
                Some(stop_hm_raw)
            } else {
                set_error(&window_weak, "Bitiş saati SS:DD biçiminde olmalıdır (ör. 07:00)");
                return;
            };
            let queue_idx = win.get_sched_queue_index().max(0) as usize;
            let queue_id = STATE.with(|slot| {
                slot.borrow()
                    .as_ref()
                    .and_then(|st| st.queues.get(queue_idx))
                    .map(|q| q.id.clone())
                    .unwrap_or_else(|| "default".into())
            });
            let is_one_time = win.get_sched_kind_index() == 1;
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
            let power_action = match win.get_sched_power_index() {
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
            match manager.save_schedule(&sched) {
                Ok(()) => {
                    reload_management_lists(&manager, &win);
                    set_info(&window_weak, "Zamanlayıcı kuralı eklendi.");
                }
                Err(err) => set_error(&window_weak, &err.to_string()),
            }
        }
    });
    window.on_toggle_schedule({
        let manager = manager.clone();
        let window_weak = window.as_weak();
        move |id| {
            let Some(win) = window_weak.upgrade() else {
                return;
            };
            let id_str = id.to_string();
            let maybe = STATE.with(|slot| {
                slot.borrow()
                    .as_ref()
                    .and_then(|st| st.schedules.iter().find(|s| s.id == id_str).cloned())
            });
            if let Some(mut sched) = maybe {
                sched.enabled = !sched.enabled;
                match manager.save_schedule(&sched) {
                    Ok(()) => {
                        reload_management_lists(&manager, &win);
                        set_info(
                            &window_weak,
                            if sched.enabled {
                                "Zamanlayıcı etkinleştirildi."
                            } else {
                                "Zamanlayıcı duraklatıldı."
                            },
                        );
                    }
                    Err(err) => set_error(&window_weak, &err.to_string()),
                }
            }
        }
    });
    window.on_delete_schedule({
        let manager = manager.clone();
        let window_weak = window.as_weak();
        move |id| {
            let Some(win) = window_weak.upgrade() else {
                return;
            };
            match manager.delete_schedule(id.as_str()) {
                Ok(()) => {
                    reload_management_lists(&manager, &win);
                    set_info(&window_weak, "Zamanlayıcı kuralı silindi.");
                }
                Err(err) => set_error(&window_weak, &err.to_string()),
            }
        }
    });

    // Queue management (P1-6)
    window.on_add_queue({
        let manager = manager.clone();
        let window_weak = window.as_weak();
        move || {
            let Some(win) = window_weak.upgrade() else {
                return;
            };
            let name = win.get_queue_new_name().trim().to_string();
            if name.is_empty() {
                set_error(&window_weak, "Kuyruk adı boş olamaz.");
                return;
            }
            let max_concurrent = win
                .get_queue_new_concurrent()
                .trim()
                .parse::<u32>()
                .unwrap_or(2)
                .clamp(1, 8);
            let speed_kbps = win
                .get_queue_new_speed_kbps()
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
            match manager.save_queue(&queue) {
                Ok(()) => {
                    win.set_queue_new_name(SharedString::new());
                    reload_management_lists(&manager, &win);
                    set_info(&window_weak, "Yeni kuyruk eklendi.");
                }
                Err(err) => set_error(&window_weak, &err.to_string()),
            }
        }
    });
    window.on_delete_queue({
        let manager = manager.clone();
        let window_weak = window.as_weak();
        move |id| {
            let Some(win) = window_weak.upgrade() else {
                return;
            };
            match manager.delete_queue(id.as_str()) {
                Ok(()) => {
                    reload_management_lists(&manager, &win);
                    set_info(&window_weak, "Kuyruk silindi.");
                }
                Err(err) => set_error(&window_weak, &err.to_string()),
            }
        }
    });

    // Category management (P1-6)
    window.on_add_category({
        let manager = manager.clone();
        let window_weak = window.as_weak();
        move || {
            let Some(win) = window_weak.upgrade() else {
                return;
            };
            let name = win.get_cat_new_name().trim().to_string();
            if name.is_empty() {
                set_error(&window_weak, "Kategori adı boş olamaz.");
                return;
            }
            let folder = win.get_cat_new_folder().trim().to_string();
            let extensions = win.get_cat_new_extensions().trim().to_string();
            let url_patterns = win.get_cat_new_url_patterns().trim().to_string();
            let cat = CategoryRecord {
                id: format!("cat-{}", uuid::Uuid::new_v4()),
                name: name.clone(),
                folder: if folder.is_empty() { name } else { folder },
                extensions,
                url_patterns,
                priority: 10,
            };
            match manager.save_category(&cat) {
                Ok(()) => {
                    win.set_cat_new_name(SharedString::new());
                    win.set_cat_new_folder(SharedString::new());
                    win.set_cat_new_extensions(SharedString::new());
                    win.set_cat_new_url_patterns(SharedString::new());
                    reload_management_lists(&manager, &win);
                    set_info(&window_weak, "Yeni kategori eklendi.");
                }
                Err(err) => set_error(&window_weak, &err.to_string()),
            }
        }
    });
    window.on_delete_category({
        let manager = manager.clone();
        let window_weak = window.as_weak();
        move |id| {
            let Some(win) = window_weak.upgrade() else {
                return;
            };
            match manager.delete_category(id.as_str()) {
                Ok(()) => {
                    reload_management_lists(&manager, &win);
                    set_info(&window_weak, "Kategori silindi.");
                }
                Err(err) => set_error(&window_weak, &err.to_string()),
            }
        }
    });
}

#[derive(Clone, Copy)]
enum Action {
    Pause,
    Resume,
    Retry,
    Cancel,
    Remove,
}

fn bind_id_action(
    window: &MainWindow,
    manager: Arc<QueueManager>,
    window_weak: slint::Weak<MainWindow>,
    action: Action,
) {
    let handler = move || {
        let targets = selected_ids();
        if targets.is_empty() {
            return;
        }
        for id in targets {
            run_id_action(&manager, &window_weak, id, action);
        }
    };
    match action {
        Action::Pause => window.on_pause_selected(handler),
        Action::Resume => window.on_resume_selected(handler),
        Action::Retry => window.on_retry_selected(handler),
        Action::Cancel => window.on_cancel_selected(handler),
        Action::Remove => window.on_remove_selected(handler),
    }
}

fn run_id_action(
    manager: &Arc<QueueManager>,
    window_weak: &slint::Weak<MainWindow>,
    id: String,
    action: Action,
) {
    let manager = manager.clone();
    let window_weak = window_weak.clone();
    manager.clone().spawn(async move {
        let res = match action {
            Action::Pause => manager.pause(&id).await,
            Action::Resume => manager.resume(&id).await,
            Action::Retry => manager.retry(&id).await,
            Action::Cancel => manager.cancel(&id).await,
            Action::Remove => manager.remove(&id).await,
        };
        if let Err(err) = res {
            post_error(&window_weak, &err.to_string());
        }
    });
}

fn run_queue_move(
    manager: &Arc<QueueManager>,
    window_weak: &slint::Weak<MainWindow>,
    item: &DownloadView,
    op: QueueMoveOp,
) {
    let qid = item.queue_id.as_deref().unwrap_or("default");
    if let Err(err) = manager.move_in_queue(qid, &item.id, op) {
        set_error(window_weak, &err.to_string());
    }
}

fn run_checksum_verify(
    manager: &Arc<QueueManager>,
    window_weak: &slint::Weak<MainWindow>,
    item: &DownloadView,
) {
    let spec = item
        .expected_checksum
        .clone()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            platform::read_clipboard().and_then(|c| {
                ExpectedChecksum::parse(&c).map(|parsed| parsed.format_spec())
            })
        });
    let Some(expected) = spec else {
        set_info(
            window_weak,
            "Checksum bulunamadı. Önce beklenen hash değerini panoya kopyalayıp tekrar deneyin.",
        );
        return;
    };
    let manager = manager.clone();
    let window_weak = window_weak.clone();
    let id = item.id.clone();
    manager.clone().spawn(async move {
        match manager.verify_checksum(&id, &expected).await {
            Ok(true) => post_info(&window_weak, "Sağlama toplamı (checksum) doğrulandı."),
            Ok(false) => post_error(&window_weak, "Sağlama toplamı (checksum) uyuşmuyor!"),
            Err(err) => post_error(&window_weak, &err.to_string()),
        }
    });
}

fn open_refresh_for_item(window_weak: &slint::Weak<MainWindow>, item: &DownloadView) {
    if let Some(win) = window_weak.upgrade() {
        win.set_refresh_target_id(item.id.clone().into());
        win.set_refresh_target_name(item.filename.clone().into());
        win.set_refresh_new_url(item.url.clone().into());
        win.set_refresh_cookies(SharedString::new());
        win.set_refresh_referrer(SharedString::new());
        win.set_refresh_auth(SharedString::new());
        win.set_refresh_open(true);
    }
}

fn request_open_file(window_weak: &slint::Weak<MainWindow>, item: &DownloadView) {
    if platform::is_executable_extension(&item.dest_path) {
        if let Some(win) = window_weak.upgrade() {
            win.set_confirm_open_path(item.dest_path.clone().into());
            win.set_confirm_open_name(item.filename.clone().into());
        }
    } else {
        platform::open_path(&item.dest_path);
    }
}

fn apply_speed_limit_preset(
    manager: &Arc<QueueManager>,
    window_weak: &slint::Weak<MainWindow>,
    idx: i32,
) {
    let bps = format::speed_limit_bps_for_index(idx);
    let mode = if bps == 0 { "off" } else { "always" };
    match manager.set_global_speed_limit(bps, mode) {
        Ok(()) => {
            if let Some(win) = window_weak.upgrade() {
                win.set_speed_limit_index(idx);
                win.set_settings_speed_limit_kbps((bps / 1024).to_string().into());
                win.set_settings_speed_mode_index(if bps == 0 { 0 } else { 1 });
            }
            let label = format::speed_limit_label(idx);
            set_info(window_weak, &format!("Hız sınırı: {label}"));
        }
        Err(err) => set_error(window_weak, &err.to_string()),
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

fn show_window(window_weak: &slint::Weak<MainWindow>) {
    if let Some(window) = window_weak.upgrade() {
        let _ = window.show();
        window.window().set_minimized(false);
        platform::apply_window_chrome(&window);
        STATE.with(|slot| {
            if let Some(state) = slot.borrow_mut().as_mut() {
                state.window_visible = true;
            }
        });
    }
}

fn post_error(window_weak: &slint::Weak<MainWindow>, message: &str) {
    let msg = message.to_string();
    let weak = window_weak.clone();
    let _ = slint::invoke_from_event_loop(move || {
        set_error(&weak, &msg);
    });
}

fn post_info(window_weak: &slint::Weak<MainWindow>, message: &str) {
    let msg = message.to_string();
    let weak = window_weak.clone();
    let _ = slint::invoke_from_event_loop(move || {
        set_info(&weak, &msg);
    });
}

fn set_error(window_weak: &slint::Weak<MainWindow>, message: &str) {
    let guidance = describe_error_text(message);
    let action_label = match guidance.action {
        ErrorAction::Retry => "Yeniden dene",
        ErrorAction::RefreshLink => "Link yenile",
        ErrorAction::OpenSettings => "Ayarlar",
        ErrorAction::CheckDisk => "Ayarlar",
        ErrorAction::OpenInBrowser => "Tarayıcıda aç",
        ErrorAction::EditAuth => "Kimlik gir",
        ErrorAction::None => "",
    };
    STATE.with(|slot| {
        if let Some(state) = slot.borrow_mut().as_mut() {
            state.pending_error_action = guidance.action;
        }
    });
    if let Some(win) = window_weak.upgrade() {
        win.set_error_text(format!("{} — {}", guidance.title, guidance.description).into());
        win.set_error_solution(guidance.solution.into());
        win.set_error_action_label(action_label.into());
    }
}

fn clear_error(win: &MainWindow) {
    STATE.with(|slot| {
        if let Some(state) = slot.borrow_mut().as_mut() {
            state.pending_error_action = ErrorAction::None;
        }
    });
    win.set_error_text(SharedString::new());
    win.set_error_solution(SharedString::new());
    win.set_error_action_label(SharedString::new());
}

fn set_info(window_weak: &slint::Weak<MainWindow>, message: &str) {
    if let Some(win) = window_weak.upgrade() {
        win.set_info_text(message.into());
    }
}

fn apply_settings_to_window(window: &MainWindow, settings: &Settings) {
    window.set_settings_dir(settings.download_dir.clone().into());
    window.set_settings_connections(settings.connections as f32);
    window.set_settings_concurrent(settings.max_concurrent as f32);
    window.set_settings_speed_limit_kbps((settings.speed_limit_bps / 1024).to_string().into());
    let mode_idx = match settings.speed_limit_mode.as_str() {
        "always" => 1,
        "when_busy" => 2,
        _ => 0,
    };
    window.set_settings_speed_mode_index(mode_idx);
    window.set_speed_limit_index(format::speed_limit_index_for_bps(settings.speed_limit_bps));
    let dup_idx = match settings.duplicate_strategy.as_str() {
        "overwrite" => 1,
        "skip" => 2,
        _ => 0,
    };
    window.set_settings_duplicate_index(dup_idx);
    window.set_settings_proxy_url(settings.proxy_url.clone().into());
    window.set_settings_http1_only(settings.http1_only);
    window.set_settings_read_timeout_secs(settings.read_timeout_secs.to_string().into());
    window.set_settings_memory_budget_mb(settings.memory_budget_mb.to_string().into());
    window.set_settings_autostart(settings.start_with_windows);
    window.set_settings_clipboard(settings.clipboard_watch);
    window.set_settings_notify(settings.notify_on_complete);
    window.set_settings_keep_awake(settings.keep_awake);
    window.set_settings_server_timestamp(settings.apply_server_timestamp);
    window.set_settings_defender_scan(settings.defender_scan_on_complete);
    window.set_settings_capture_enabled(settings.capture_enabled);
    window.set_settings_min_capture_kb(settings.min_capture_size_kb.to_string().into());
    window.set_settings_hold_to_capture(settings.hold_to_capture);
    window.set_settings_allow_incognito(settings.allow_incognito_capture);
    window.set_settings_excluded_sites(settings.excluded_sites.join(", ").into());
    window.set_settings_custom_ffmpeg(settings.custom_ffmpeg_path.clone().into());
    window.set_settings_custom_ytdlp(settings.custom_ytdlp_path.clone().into());
    window.set_settings_post_command(settings.post_complete_command.clone().into());
}

/// Zero-idle-CPU UI refresh:
/// - Updates tray tooltip strictly from lock-free `manager.active_summary()` at <= 1 Hz.
/// - Returns immediately with 0 SQLite reads and 0 Slint mutations when hidden/minimized.
pub fn refresh_ui(window: &slint::Weak<MainWindow>, tray: &slint::Weak<AppTray>, force: bool) {
    let Some(window) = window.upgrade() else {
        return;
    };

    let visible = window.window().is_visible() && !window.window().is_minimized();
    let now = Instant::now();

    let (tooltip_update, power_action) = STATE.with(|slot| {
        let mut borrow = slot.borrow_mut();
        let Some(state) = borrow.as_mut() else {
            return (None, None);
        };
        state.window_visible = visible;

        let should_tray = force
            || state
                .last_tray_update
                .map(|t| now.saturating_duration_since(t) >= TRAY_UPDATE_INTERVAL)
                .unwrap_or(true);
        let tip = if should_tray {
            state.last_tray_update = Some(now);
            let (dl, queued, speed) = state.manager.active_summary();
            let active = dl + queued;
            let next_tip = if active == 0 {
                "My Download Manager".to_string()
            } else {
                format!(
                    "My Download Manager · {active} aktif · {}",
                    format::format_speed(speed)
                )
            };
            if next_tip != state.last_tray_tooltip {
                state.last_tray_tooltip = next_tip.clone();
                Some(next_tip)
            } else {
                None
            }
        } else {
            None
        };

        let pending_power = state.manager.pending_power_action();
        (tip, pending_power)
    });

    if let Some(tip) = tooltip_update {
        if let Some(tray) = tray.upgrade() {
            tray.set_status_tooltip(tip.into());
        }
    }

    if !visible && !force {
        return;
    }

    if let Some((action, secs)) = power_action {
        let label = match action.as_str() {
            "sleep" => "Uyku",
            "hibernate" => "Hazırda beklet",
            "lock" => "Ekran kilitle",
            "shutdown" => "Kapatma",
            other => other,
        };
        window.set_power_action_label(label.into());
        window.set_power_action_secs(secs.min(i32::MAX as u64) as i32);
    } else if window.get_power_action_secs() > 0 {
        window.set_power_action_label(SharedString::new());
        window.set_power_action_secs(0);
    }

    STATE.with(|slot| {
        if let Some(state) = slot.borrow_mut().as_mut() {
            if let Ok(snapshot) = state.manager.snapshot() {
                state.snapshot = snapshot;
            }
            if force || state.sidebar_dirty {
                if let Ok(qs) = state.manager.list_queues() {
                    state.queues = qs;
                }
                if let Ok(cs) = state.manager.list_categories() {
                    state.categories = cs;
                }
                if let Ok(ss) = state.manager.list_schedules() {
                    state.schedules = ss;
                }
                state.sidebar_dirty = false;
            }
        }
    });

    publish_sidebar(&window);

    let model = window.get_downloads();
    if let Some(model) = model.as_any().downcast_ref::<VecModel<DownloadRow>>() {
        publish_rows(&window, model);
    } else {
        let rows = STATE.with(|slot| {
            let s = slot.borrow();
            s.as_ref().map(build_rows).unwrap_or_default()
        });
        window.set_downloads(ModelRc::new(VecModel::from(rows)));
        update_chrome(&window);
    }
}

fn publish_sidebar(window: &MainWindow) {
    STATE.with(|slot| {
        let borrow = slot.borrow();
        let Some(state) = borrow.as_ref() else {
            return;
        };
        let queue_items: Vec<SidebarItem> = state
            .queues
            .iter()
            .map(|q| {
                let count = state
                    .snapshot
                    .iter()
                    .filter(|d| d.status != "cancelled" && d.queue_id.as_deref() == Some(q.id.as_str()))
                    .count();
                SidebarItem {
                    id: q.id.clone().into(),
                    label: q.name.clone().into(),
                    count: count.to_string().into(),
                    active: state.active_queue_id == q.id,
                }
            })
            .collect();
        let queue_names: Vec<SharedString> = if state.queues.is_empty() {
            vec!["Genel".into()]
        } else {
            state.queues.iter().map(|q| q.name.clone().into()).collect()
        };
        let cat_items: Vec<SidebarItem> = state
            .categories
            .iter()
            .map(|c| {
                let count = state
                    .snapshot
                    .iter()
                    .filter(|d| d.status != "cancelled" && d.category_id.as_deref() == Some(c.id.as_str()))
                    .count();
                SidebarItem {
                    id: c.id.clone().into(),
                    label: c.name.clone().into(),
                    count: count.to_string().into(),
                    active: state.active_category_id == c.id,
                }
            })
            .collect();

        let manage_queues: Vec<QueueManageRow> = state
            .queues
            .iter()
            .map(|q| {
                let spd = if q.speed_limit_bps == 0 {
                    "Limitsiz".to_string()
                } else {
                    format::format_speed(q.speed_limit_bps)
                };
                QueueManageRow {
                    id: q.id.clone().into(),
                    name: q.name.clone().into(),
                    meta: format!("{} eşzamanlı · {}", q.max_concurrent, spd).into(),
                    removable: q.id != "default",
                }
            })
            .collect();

        let manage_categories: Vec<CategoryManageRow> = state
            .categories
            .iter()
            .map(|c| {
                let mut parts = vec![format!("Klasör: {}", c.folder)];
                if !c.extensions.trim().is_empty() {
                    parts.push(format!("Uzantılar: {}", c.extensions));
                }
                if !c.url_patterns.trim().is_empty() {
                    parts.push(format!("URL: {}", c.url_patterns));
                }
                CategoryManageRow {
                    id: c.id.clone().into(),
                    name: c.name.clone().into(),
                    meta: parts.join(" · ").into(),
                }
            })
            .collect();

        let schedule_rows: Vec<ScheduleRow> = state
            .schedules
            .iter()
            .map(|sc| {
                let qname = state
                    .queues
                    .iter()
                    .find(|q| q.id == sc.queue_id)
                    .map(|q| q.name.as_str())
                    .unwrap_or(&sc.queue_id);
                let kind_lbl = if sc.kind.eq_ignore_ascii_case("one_time") {
                    "Tek seferlik"
                } else {
                    "Haftalık"
                };
                let start = sc.start_hm.as_deref().unwrap_or("--:--");
                let stop = sc.stop_hm.as_deref().unwrap_or("—");
                let power = match sc.power_action.as_deref().unwrap_or("") {
                    "sleep" => " · Uyku",
                    "hibernate" => " · Hazırda beklet",
                    "lock" => " · Kilitle",
                    "shutdown" => " · Kapat",
                    _ => "",
                };
                ScheduleRow {
                    id: sc.id.clone().into(),
                    queue_name: qname.into(),
                    summary: format!("{kind_lbl} · {start} → {stop}{power}").into(),
                    enabled: sc.enabled,
                }
            })
            .collect();

        window.set_queues(ModelRc::new(VecModel::from(queue_items)));
        window.set_queue_names(ModelRc::new(VecModel::from(queue_names)));
        window.set_categories(ModelRc::new(VecModel::from(cat_items)));
        window.set_manage_queues(ModelRc::new(VecModel::from(manage_queues)));
        window.set_manage_categories(ModelRc::new(VecModel::from(manage_categories)));
        window.set_schedules(ModelRc::new(VecModel::from(schedule_rows)));
    });
}

fn reload_management_lists(manager: &Arc<QueueManager>, window: &MainWindow) {
    let max_queue_idx = STATE.with(|slot| {
        if let Some(state) = slot.borrow_mut().as_mut() {
            if let Ok(qs) = manager.list_queues() {
                state.queues = qs;
            }
            if let Ok(cs) = manager.list_categories() {
                state.categories = cs;
            }
            if let Ok(ss) = manager.list_schedules() {
                state.schedules = ss;
            }
            if !state.active_queue_id.is_empty()
                && !state.queues.iter().any(|q| q.id == state.active_queue_id)
            {
                state.active_queue_id.clear();
            }
            if !state.active_category_id.is_empty()
                && !state
                    .categories
                    .iter()
                    .any(|c| c.id == state.active_category_id)
            {
                state.active_category_id.clear();
            }
            state.sidebar_dirty = false;
            state.queues.len().saturating_sub(1) as i32
        } else {
            0
        }
    });
    if window.get_sched_queue_index() > max_queue_idx {
        window.set_sched_queue_index(0);
    }
    if window.get_new_queue_index() > max_queue_idx {
        window.set_new_queue_index(0);
    }
    publish_sidebar(window);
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

/// Diffs against the previous structural key so progress ticks only update changed rows via `set_row_data`.
fn publish_rows(window: &MainWindow, model: &VecModel<DownloadRow>) {
    let (new_key, new_rows) = STATE.with(|slot| {
        let borrow = slot.borrow();
        let Some(state) = borrow.as_ref() else {
            return (None, Vec::new());
        };
        let items = filtered_sorted_items(state);
        let key = StructuralKey {
            ordered_ids: items.iter().map(|i| i.id.clone()).collect(),
            filter: state.filter.clone(),
            active_queue_id: state.active_queue_id.clone(),
            active_category_id: state.active_category_id.clone(),
            search: state.search.clone(),
            sort_col: state.sort_col.clone(),
            sort_asc: state.sort_asc,
            selected_ids: state.selected_ids.iter().cloned().collect(),
        };
        let rows = items
            .iter()
            .map(|item| to_row(item, state))
            .collect::<Vec<_>>();
        (Some(key), rows)
    });

    if let Some(key) = new_key {
        let structural_changed = STATE.with(|slot| {
            let mut borrow = slot.borrow_mut();
            let Some(state) = borrow.as_mut() else {
                return true;
            };
            let changed = state.last_structural_key.as_ref() != Some(&key)
                || state.last_rows.len() != new_rows.len();
            if changed {
                state.last_structural_key = Some(key);
                state.last_rows = new_rows.clone();
                true
            } else {
                false
            }
        });

        if structural_changed {
            model.set_vec(new_rows);
        } else {
            let mut diffs: Vec<(usize, DownloadRow)> = Vec::new();
            STATE.with(|slot| {
                let mut borrow = slot.borrow_mut();
                if let Some(state) = borrow.as_mut() {
                    for (i, row) in new_rows.into_iter().enumerate() {
                        if state.last_rows.get(i).map(|old| !rows_equal(old, &row)).unwrap_or(true) {
                            state.last_rows[i] = row.clone();
                            diffs.push((i, row));
                        }
                    }
                }
            });
            for (i, row) in diffs {
                model.set_row_data(i, row);
            }
        }
    }

    update_chrome(window);
}

fn rows_equal(a: &DownloadRow, b: &DownloadRow) -> bool {
    a.id == b.id
        && a.filename == b.filename
        && a.url == b.url
        && a.dest_path == b.dest_path
        && a.size_text == b.size_text
        && (a.progress - b.progress).abs() < 0.0001
        && a.progress_text == b.progress_text
        && a.speed_text == b.speed_text
        && a.eta_text == b.eta_text
        && a.status == b.status
        && a.status_text == b.status_text
        && a.error_text == b.error_text
        && a.selected == b.selected
}

fn build_rows(state: &UiState) -> Vec<DownloadRow> {
    filtered_sorted_items(state)
        .iter()
        .map(|item| to_row(item, state))
        .collect()
}

fn to_row(item: &DownloadView, state: &UiState) -> DownloadRow {
    DownloadRow {
        id: item.id.clone().into(),
        filename: item.filename.clone().into(),
        url: item.url.clone().into(),
        dest_path: item.dest_path.clone().into(),
        size_text: format::size_text(item).into(),
        progress: format::progress_ratio(item),
        progress_text: format::percent_text(item).into(),
        speed_text: format::format_speed(item.speed_bps).into(),
        eta_text: format::format_eta(item.eta_secs).into(),
        status: item.status.clone().into(),
        status_text: format::status_label(item).into(),
        error_text: item.error.clone().unwrap_or_default().into(),
        selected: item.id == state.selected_id || state.selected_ids.contains(&item.id),
    }
}

fn filtered_sorted_items<'a>(state: &'a UiState) -> Vec<&'a DownloadView> {
    let mut items: Vec<&'a DownloadView> = state
        .snapshot
        .iter()
        .filter(|item| matches_filter(item, state))
        .collect();

    items.sort_by(|a, b| {
        let ord = match state.sort_col.as_str() {
            "filename" => a.filename.to_lowercase().cmp(&b.filename.to_lowercase()),
            "size" => a.total_size.unwrap_or(0).cmp(&b.total_size.unwrap_or(0)),
            "progress" => format::progress_ratio(a)
                .partial_cmp(&format::progress_ratio(b))
                .unwrap_or(std::cmp::Ordering::Equal),
            "speed" => a.speed_bps.cmp(&b.speed_bps),
            "status" => a.status.cmp(&b.status),
            _ => a.created_at.cmp(&b.created_at),
        };
        if state.sort_asc {
            ord
        } else {
            ord.reverse()
        }
    });
    items
}

fn matches_filter(item: &DownloadView, state: &UiState) -> bool {
    if !state.active_queue_id.is_empty()
        && item.queue_id.as_deref() != Some(state.active_queue_id.as_str())
    {
        return false;
    }
    if !state.active_category_id.is_empty()
        && item.category_id.as_deref() != Some(state.active_category_id.as_str())
    {
        return false;
    }

    let status_ok = match state.filter.as_str() {
        "downloading" => item.status == "downloading",
        "queued" => item.status == "queued",
        "paused" => item.status == "paused",
        "completed" => item.status == "completed",
        "error" => item.status == "error",
        _ => item.status != "cancelled",
    };
    if !status_ok {
        return false;
    }
    if state.search.trim().is_empty() {
        return true;
    }
    let needle = state.search.to_lowercase();
    item.filename.to_lowercase().contains(&needle) || item.url.to_lowercase().contains(&needle)
}

fn update_chrome(window: &MainWindow) {
    STATE.with(|slot| {
        let borrow = slot.borrow();
        let Some(state) = borrow.as_ref() else {
            return;
        };
        let count = |status: &str| {
            state
                .snapshot
                .iter()
                .filter(|item| item.status == status)
                .count()
                .to_string()
        };
        let visible_count = state
            .snapshot
            .iter()
            .filter(|item| item.status != "cancelled")
            .count();
        window.set_count_all(visible_count.to_string().into());
        window.set_count_downloading(count("downloading").into());
        window.set_count_queued(count("queued").into());
        window.set_count_paused(count("paused").into());
        window.set_count_completed(count("completed").into());
        window.set_count_error(count("error").into());

        let (active, queued, total_speed) = state.manager.active_summary();
        window.set_status_text(
            format!(
                "{active} indiriliyor · {queued} kuyrukta · toplam {}",
                format::format_speed(total_speed)
            )
            .into(),
        );

        let sel_count = state.selected_ids.len();
        window.set_selected_count(sel_count as i32);
        if sel_count > 0 {
            let total_bytes: u64 = state
                .snapshot
                .iter()
                .filter(|d| state.selected_ids.contains(&d.id))
                .map(|d| d.total_size.unwrap_or(d.downloaded))
                .sum();
            window.set_selected_size_text(format::format_bytes(Some(total_bytes)).into());
        } else {
            window.set_selected_size_text(SharedString::new());
        }

        if let Some(item) = state.snapshot.iter().find(|item| item.id == state.selected_id) {
            window.set_has_selection(true);
            window.set_can_pause(item.status == "downloading" || item.status == "queued");
            window.set_can_resume(item.status == "paused" || item.status == "error");
            window.set_selected_id(item.id.clone().into());
            window.set_detail_name(item.filename.clone().into());
            window.set_detail_url(item.url.clone().into());
            window.set_detail_path(item.dest_path.clone().into());
            window.set_detail_error(item.error.clone().unwrap_or_default().into());
            window.set_detail_solution(item.error_solution.clone().unwrap_or_default().into());
            window.set_detail_checksum(
                item.expected_checksum
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .map(|s| format!("Checksum: {s}"))
                    .unwrap_or_default()
                    .into(),
            );
            window.set_detail_meta(
                format!(
                    "{} · {}",
                    format::status_label(item),
                    format::size_text(item)
                )
                .into(),
            );
        } else {
            window.set_has_selection(false);
            window.set_can_pause(false);
            window.set_can_resume(false);
            window.set_detail_name("Bir indirme seçin".into());
            window.set_detail_url(SharedString::new());
            window.set_detail_path(SharedString::new());
            window.set_detail_error(SharedString::new());
            window.set_detail_solution(SharedString::new());
            window.set_detail_checksum(SharedString::new());
            window.set_detail_meta(SharedString::new());
        }
    });
}

fn selected_item() -> Option<DownloadView> {
    STATE.with(|slot| {
        let state = slot.borrow();
        let state = state.as_ref()?;
        state
            .snapshot
            .iter()
            .find(|item| item.id == state.selected_id)
            .cloned()
    })
}

fn selected_ids() -> Vec<String> {
    STATE.with(|slot| {
        let borrow = slot.borrow();
        let Some(state) = borrow.as_ref() else {
            return Vec::new();
        };
        if !state.selected_ids.is_empty() {
            state.selected_ids.iter().cloned().collect()
        } else if !state.selected_id.is_empty() {
            vec![state.selected_id.clone()]
        } else {
            Vec::new()
        }
    })
}

fn find_item(id: &str) -> Option<DownloadView> {
    STATE.with(|slot| {
        let state = slot.borrow();
        let state = state.as_ref()?;
        state.snapshot.iter().find(|item| item.id == id).cloned()
    })
}

/// Shows a non-intrusive clipboard suggestion strip without stealing focus
/// or overwriting whatever URL the user is currently typing (H-16).
pub fn apply_clipboard_url(window: slint::Weak<MainWindow>, url: String) {
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(window) = window.upgrade() {
            window.set_clipboard_suggestion_url(url.into());
        }
    });
}
