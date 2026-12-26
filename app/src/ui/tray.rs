use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use parking_lot::Mutex;

use super::UiEvent;

const ICON_PNG: &[u8] = include_bytes!("../../icons/32x32.png");

#[cfg(windows)]
const WM_UPDATE_TOOLTIP: u32 = 0x8000 + 1; // WM_APP + 1
#[cfg(windows)]
const WM_UPDATE_ICON: u32 = 0x8000 + 2; // WM_APP + 2

pub struct TrayHandle {
    #[cfg(windows)]
    hwnd: Arc<AtomicIsize>,
    tooltip_slot: Arc<Mutex<Option<String>>>,
    stopped: Arc<AtomicBool>,
    join: std::sync::Mutex<Option<JoinHandle<()>>>,
}

impl TrayHandle {
    pub fn spawn_with_manager(
        tx: mpsc::Sender<UiEvent>,
        on_show: Arc<dyn Fn() + Send + Sync>,
        manager: Arc<crate::engine::queue::QueueManager>,
    ) -> Self {
        let tooltip_slot: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let stopped = Arc::new(AtomicBool::new(false));
        #[cfg(windows)]
        let hwnd = Arc::new(AtomicIsize::new(0));

        #[cfg(windows)]
        let join = {
            let hwnd_ref = Arc::clone(&hwnd);
            let tooltip_ref = Arc::clone(&tooltip_slot);
            let stopped_ref = Arc::clone(&stopped);
            thread::Builder::new()
                .name("mdm-tray".to_string())
                .spawn(move || {
                    if let Err(err) =
                        run_windows_tray_loop(tx, on_show, manager, hwnd_ref, tooltip_ref, stopped_ref)
                    {
                        crate::platform::log_error("tray", format!("tray loop error: {err}"));
                    }
                })
                .ok()
        };

        #[cfg(not(windows))]
        let join = {
            let _ = (tx, on_show, manager);
            None
        };

        Self {
            #[cfg(windows)]
            hwnd,
            tooltip_slot,
            stopped,
            join: std::sync::Mutex::new(join),
        }
    }

    pub fn update_tooltip(&self, text: String) {
        if self.stopped.load(Ordering::SeqCst) {
            return;
        }
        *self.tooltip_slot.lock() = Some(text);
        #[cfg(windows)]
        {
            let raw = self.hwnd.load(Ordering::SeqCst);
            if raw != 0 {
                use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
                use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(raw as *mut core::ffi::c_void)),
                        WM_UPDATE_TOOLTIP,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
        }
    }

    pub fn stop(&self) {
        if self.stopped.swap(true, Ordering::SeqCst) {
            return;
        }
        #[cfg(windows)]
        {
            let raw = self.hwnd.swap(0, Ordering::SeqCst);
            if raw != 0 {
                use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
                use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(raw as *mut core::ffi::c_void)),
                        WM_CLOSE,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
        }
        if let Some(handle) = self.join.lock().unwrap_or_else(|e| e.into_inner()).take() {
            if thread::current().id() != handle.thread().id() {
                let _ = handle.join();
            }
        }
    }
}

#[cfg(windows)]
fn load_tray_icon(light_taskbar: bool) -> Option<tray_icon::Icon> {
    let img = image::load_from_memory_with_format(ICON_PNG, image::ImageFormat::Png).ok()?;
    let mut rgba = img.to_rgba8();
    // Subtle contrast adaptation so the tray icon stays crisp on both light and dark taskbars.
    if light_taskbar {
        for px in rgba.pixels_mut() {
            if px[3] > 0 {
                px[0] = ((px[0] as u16 * 88) / 100) as u8;
                px[1] = ((px[1] as u16 * 88) / 100) as u8;
                px[2] = ((px[2] as u16 * 92) / 100) as u8;
            }
        }
    } else {
        for px in rgba.pixels_mut() {
            if px[3] > 0 {
                px[0] = px[0].saturating_add((255u8.saturating_sub(px[0])) / 12);
                px[1] = px[1].saturating_add((255u8.saturating_sub(px[1])) / 12);
                px[2] = px[2].saturating_add((255u8.saturating_sub(px[2])) / 12);
            }
        }
    }
    let (w, h) = rgba.dimensions();
    tray_icon::Icon::from_rgba(rgba.into_raw(), w, h).ok()
}

#[cfg(windows)]
fn run_windows_tray_loop(
    tx: mpsc::Sender<UiEvent>,
    on_show: Arc<dyn Fn() + Send + Sync>,
    manager: Arc<crate::engine::queue::QueueManager>,
    hwnd_slot: Arc<AtomicIsize>,
    tooltip_slot: Arc<Mutex<Option<String>>>,
    stopped: Arc<AtomicBool>,
) -> Result<(), String> {
    use std::cell::RefCell;

    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
    use windows::core::w;
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
        PostQuitMessage, RegisterClassW, TranslateMessage, HWND_MESSAGE, MSG, WINDOW_EX_STYLE,
        WM_CLOSE, WM_DESTROY, WNDCLASSW,
    };

    type TrayState = (TrayIcon, Arc<Mutex<Option<String>>>);

    thread_local! {
        static TRAY_STATE: RefCell<Option<TrayState>> = const { RefCell::new(None) };
    }

    unsafe extern "system" fn wndproc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_UPDATE_TOOLTIP => {
                TRAY_STATE.with(|slot| {
                    if let Some((tray, pending)) = slot.borrow().as_ref() {
                        if let Some(tip) = pending.lock().take() {
                            let _ = tray.set_tooltip(Some(tip));
                        }
                    }
                });
                LRESULT(0)
            }
            WM_UPDATE_ICON => {
                let light = wparam.0 != 0;
                TRAY_STATE.with(|slot| {
                    if let Some((tray, _)) = slot.borrow().as_ref() {
                        if let Some(icon) = load_tray_icon(light) {
                            let _ = tray.set_icon(Some(icon));
                        }
                    }
                });
                LRESULT(0)
            }
            WM_CLOSE => {
                TRAY_STATE.with(|slot| {
                    let _ = slot.borrow_mut().take();
                });
                let _ = unsafe { DestroyWindow(hwnd) };
                LRESULT(0)
            }
            WM_DESTROY => {
                unsafe { PostQuitMessage(0) };
                LRESULT(0)
            }
            _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    }

    let lang = crate::i18n::resolve_lang(&manager.settings.lock().language);
    let menu = Menu::new();
    let item_open = MenuItem::with_id("open", crate::i18n::t(lang, "Aç", "Open"), true, None);
    let item_new = MenuItem::with_id("new_dl", crate::i18n::t(lang, "Yeni İndirme", "New Download"), true, None);
    let item_pause_all = MenuItem::with_id("pause_all", crate::i18n::t(lang, "Tümünü duraklat", "Pause all"), true, None);
    let item_resume_all = MenuItem::with_id("resume_all", crate::i18n::t(lang, "Tümünü sürdür", "Resume all"), true, None);
    let item_toggle_cap = MenuItem::with_id("toggle_cap", crate::i18n::t(lang, "Tarayıcı yakalamayı aç/kapat", "Toggle browser capture"), true, None);
    let item_spd_0 = MenuItem::with_id("spd_0", crate::i18n::t(lang, "Hız sınırı: Limitsiz", "Speed limit: Unlimited"), true, None);
    let item_spd_1 = MenuItem::with_id("spd_1", crate::i18n::t(lang, "Hız sınırı: 512 KB/s", "Speed limit: 512 KB/s"), true, None);
    let item_spd_2 = MenuItem::with_id("spd_2", crate::i18n::t(lang, "Hız sınırı: 1 MB/s", "Speed limit: 1 MB/s"), true, None);
    let item_spd_3 = MenuItem::with_id("spd_3", crate::i18n::t(lang, "Hız sınırı: 5 MB/s", "Speed limit: 5 MB/s"), true, None);
    let item_spd_4 = MenuItem::with_id("spd_4", crate::i18n::t(lang, "Hız sınırı: 10 MB/s", "Speed limit: 10 MB/s"), true, None);
    let item_quit = MenuItem::with_id("quit", crate::i18n::t(lang, "Çıkış", "Quit"), true, None);

    menu.append(&item_open).map_err(|e| e.to_string())?;
    menu.append(&item_new).map_err(|e| e.to_string())?;
    menu.append(&PredefinedMenuItem::separator())
        .map_err(|e| e.to_string())?;
    menu.append(&item_pause_all).map_err(|e| e.to_string())?;
    menu.append(&item_resume_all).map_err(|e| e.to_string())?;
    menu.append(&item_toggle_cap).map_err(|e| e.to_string())?;
    menu.append(&PredefinedMenuItem::separator())
        .map_err(|e| e.to_string())?;
    menu.append(&item_spd_0).map_err(|e| e.to_string())?;
    menu.append(&item_spd_1).map_err(|e| e.to_string())?;
    menu.append(&item_spd_2).map_err(|e| e.to_string())?;
    menu.append(&item_spd_3).map_err(|e| e.to_string())?;
    menu.append(&item_spd_4).map_err(|e| e.to_string())?;
    menu.append(&PredefinedMenuItem::separator())
        .map_err(|e| e.to_string())?;
    menu.append(&item_quit).map_err(|e| e.to_string())?;

    let mut builder = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip("My Download Manager")
        .with_menu_on_left_click(false);
    if let Some(icon) = load_tray_icon(crate::platform::is_taskbar_light_theme()) {
        builder = builder.with_icon(icon);
    }

    let instance = unsafe { GetModuleHandleW(None) }.map_err(|e| e.to_string())?;
    let class_name = w!("MdmTrayWindow");
    let class = WNDCLASSW {
        lpfnWndProc: Some(wndproc),
        hInstance: instance.into(),
        lpszClassName: class_name,
        ..Default::default()
    };
    unsafe { RegisterClassW(&class) };

    let hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class_name,
            w!("MdmTrayWindow"),
            Default::default(),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(instance.into()),
            None,
        )
    }
    .map_err(|e| e.to_string())?;

    hwnd_slot.store(hwnd.0 as isize, Ordering::SeqCst);

    let hwnd_theme = hwnd.0 as isize;
    let _taskbar_theme_watcher = crate::platform::spawn_taskbar_theme_watcher(Arc::new(move |is_light| {
        use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
        unsafe {
            let _ = PostMessageW(
                Some(HWND(hwnd_theme as *mut core::ffi::c_void)),
                WM_UPDATE_ICON,
                WPARAM(usize::from(is_light)),
                LPARAM(0),
            );
        }
    }));

    let tray = builder.build().map_err(|e| e.to_string())?;
    if let Some(tip) = tooltip_slot.lock().take() {
        let _ = tray.set_tooltip(Some(tip));
    }
    TRAY_STATE.with(|slot| {
        *slot.borrow_mut() = Some((tray, Arc::clone(&tooltip_slot)));
    });

    let tx_click = tx.clone();
    let show_click = Arc::clone(&on_show);
    TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
        if let TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } = event
        {
            show_click();
            let _ = tx_click.send(UiEvent::ShowWindow);
        }
    }));

    let tx_menu = tx;
    let show_menu = on_show;
    let mgr_menu = manager;
    MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
        match event.id.0.as_str() {
            "open" => {
                show_menu();
                let _ = tx_menu.send(UiEvent::ShowWindow);
            }
            "new_dl" => {
                show_menu();
                let _ = tx_menu.send(UiEvent::ShowWindow);
            }
            // Execute directly against QueueManager so actions work immediately even at 0 Hz hidden!
            "pause_all" => {
                let m = mgr_menu.clone();
                let m2 = m.clone();
                m.spawn(async move {
                    let _ = m2.pause_all().await;
                });
            }
            "resume_all" => {
                let m = mgr_menu.clone();
                let m2 = m.clone();
                m.spawn(async move {
                    let _ = m2.resume_all().await;
                });
            }
            "toggle_cap" => {
                let mut next = mgr_menu.settings.lock().clone();
                next.capture_enabled = !next.capture_enabled;
                let _ = mgr_menu.update_settings(next);
            }
            "spd_0" | "spd_1" | "spd_2" | "spd_3" | "spd_4" => {
                let idx = match event.id.0.as_str() {
                    "spd_1" => 1,
                    "spd_2" => 2,
                    "spd_3" => 3,
                    "spd_4" => 4,
                    _ => 0,
                };
                let bps = super::format::speed_limit_bps_for_index(idx);
                let mode = if bps == 0 { "off" } else { "always" };
                let _ = mgr_menu.set_global_speed_limit(bps, mode);
            }
            "quit" => {
                // Only reveal window if there are active downloads requiring confirmation.
                let (dl, _, _) = mgr_menu.active_summary();
                if dl > 0 {
                    show_menu();
                }
                let _ = tx_menu.send(UiEvent::QuitApp);
            }
            _ => {}
        }
    })));

    if stopped.load(Ordering::SeqCst) {
        TRAY_STATE.with(|slot| {
            let _ = slot.borrow_mut().take();
        });
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        hwnd_slot.store(0, Ordering::SeqCst);
        return Ok(());
    }

    unsafe {
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).into() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    TrayIconEvent::set_event_handler::<fn(TrayIconEvent)>(None);
    MenuEvent::set_event_handler(None);
    TRAY_STATE.with(|slot| {
        let _ = slot.borrow_mut().take();
    });
    hwnd_slot.store(0, Ordering::SeqCst);
    Ok(())
}
