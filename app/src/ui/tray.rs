use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use parking_lot::Mutex;

use super::UiEvent;

const ICON_PNG: &[u8] = include_bytes!("../../icons/32x32.png");

#[cfg(windows)]
const WM_UPDATE_TOOLTIP: u32 = 0x8000 + 1; // WM_APP + 1

pub struct TrayHandle {
    #[cfg(windows)]
    hwnd: Arc<AtomicIsize>,
    tooltip_slot: Arc<Mutex<Option<String>>>,
    stopped: Arc<AtomicBool>,
    join: std::sync::Mutex<Option<JoinHandle<()>>>,
}

impl TrayHandle {
    pub fn spawn(
        tx: mpsc::Sender<UiEvent>,
        on_show: Arc<dyn Fn() + Send + Sync>,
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
                        run_windows_tray_loop(tx, on_show, hwnd_ref, tooltip_ref, stopped_ref)
                    {
                        eprintln!("tray loop error: {err}");
                    }
                })
                .ok()
        };

        #[cfg(not(windows))]
        let join = {
            let _ = (tx, on_show);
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
fn load_tray_icon() -> Option<tray_icon::Icon> {
    let img = image::load_from_memory_with_format(ICON_PNG, image::ImageFormat::Png).ok()?;
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    tray_icon::Icon::from_rgba(rgba.into_raw(), w, h).ok()
}

#[cfg(windows)]
fn run_windows_tray_loop(
    tx: mpsc::Sender<UiEvent>,
    on_show: Arc<dyn Fn() + Send + Sync>,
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

    let menu = Menu::new();
    let item_open = MenuItem::with_id("open", "Aç", true, None);
    let item_pause_all = MenuItem::with_id("pause_all", "Tümünü duraklat", true, None);
    let item_resume_all = MenuItem::with_id("resume_all", "Tümünü sürdür", true, None);
    let item_spd_0 = MenuItem::with_id("spd_0", "Hız sınırı: Limitsiz", true, None);
    let item_spd_1 = MenuItem::with_id("spd_1", "Hız sınırı: 512 KB/s", true, None);
    let item_spd_2 = MenuItem::with_id("spd_2", "Hız sınırı: 1 MB/s", true, None);
    let item_spd_3 = MenuItem::with_id("spd_3", "Hız sınırı: 5 MB/s", true, None);
    let item_spd_4 = MenuItem::with_id("spd_4", "Hız sınırı: 10 MB/s", true, None);
    let item_quit = MenuItem::with_id("quit", "Çıkış", true, None);

    menu.append(&item_open).map_err(|e| e.to_string())?;
    menu.append(&item_pause_all).map_err(|e| e.to_string())?;
    menu.append(&item_resume_all).map_err(|e| e.to_string())?;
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
    if let Some(icon) = load_tray_icon() {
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
    MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
        match event.id.0.as_str() {
            "open" => {
                show_menu();
                let _ = tx_menu.send(UiEvent::ShowWindow);
            }
            "pause_all" => {
                let _ = tx_menu.send(UiEvent::PauseAll);
            }
            "resume_all" => {
                let _ = tx_menu.send(UiEvent::ResumeAll);
            }
            "spd_0" => {
                let _ = tx_menu.send(UiEvent::SetSpeedLimit(0));
            }
            "spd_1" => {
                let _ = tx_menu.send(UiEvent::SetSpeedLimit(1));
            }
            "spd_2" => {
                let _ = tx_menu.send(UiEvent::SetSpeedLimit(2));
            }
            "spd_3" => {
                let _ = tx_menu.send(UiEvent::SetSpeedLimit(3));
            }
            "spd_4" => {
                let _ = tx_menu.send(UiEvent::SetSpeedLimit(4));
            }
            "quit" => {
                show_menu();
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
