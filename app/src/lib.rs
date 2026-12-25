pub mod engine;
mod ipc;
mod platform;
pub(crate) mod ui;

use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use engine::persist::Store;
use engine::queue::QueueManager;
use engine::DownloadRequest;
use mdm_proto::{read_frame_sync, write_frame_sync, MAX_IPC_FRAME};
use single_instance::SingleInstance;

#[derive(Debug, Default)]
struct CliArgs {
    background: bool,
    headless: bool,
    add_url: Option<String>,
    import_path: Option<PathBuf>,
    export_path: Option<PathBuf>,
}

impl CliArgs {
    fn from_env() -> Self {
        let mut parsed = Self::default();
        let mut iter = std::env::args().skip(1);
        while let Some(arg) = iter.next() {
            if arg == "--background" {
                parsed.background = true;
            } else if arg == "--headless" {
                parsed.headless = true;
            } else if arg == "--add" {
                parsed.add_url = iter.next();
            } else if let Some(val) = arg.strip_prefix("--add=") {
                if !val.is_empty() {
                    parsed.add_url = Some(val.to_string());
                }
            } else if arg == "--import" {
                parsed.import_path = iter.next().map(PathBuf::from);
            } else if let Some(val) = arg.strip_prefix("--import=") {
                if !val.is_empty() {
                    parsed.import_path = Some(PathBuf::from(val));
                }
            } else if arg == "--export" {
                parsed.export_path = iter.next().map(PathBuf::from);
            } else if let Some(val) = arg.strip_prefix("--export=") {
                if !val.is_empty() {
                    parsed.export_path = Some(PathBuf::from(val));
                }
            }
        }
        parsed
    }
}

fn data_dir() -> PathBuf {
    let default = dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("my-download-manager");
    mdm_proto::portable::resolve_data_dir(default)
}

pub fn launched_in_background() -> bool {
    std::env::args().any(|arg| arg == "--background")
}

fn find_sibling_native_host() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let candidate = exe.parent()?.join("mdm-native-host.exe");
    candidate.is_file().then_some(candidate)
}

fn send_pipe_request(payload: &[u8]) -> std::io::Result<Vec<u8>> {
    let mut pipe = OpenOptions::new()
        .read(true)
        .write(true)
        .open(ipc::PIPE_NAME)?;
    write_frame_sync(&mut pipe, payload, MAX_IPC_FRAME)?;
    pipe.flush()?;
    read_frame_sync(&mut pipe, MAX_IPC_FRAME)
}

fn request_show_existing() {
    let _ = send_pipe_request(br#"{"type":"show"}"#);
}

fn send_add_existing(url: &str) {
    let payload = serde_json::json!({
        "type": "capture",
        "url": url,
    });
    if let Ok(bytes) = serde_json::to_vec(&payload) {
        let _ = send_pipe_request(&bytes);
    }
}

fn wire_platform_hooks(
    manager: &Arc<QueueManager>,
    keep_awake: &platform::KeepAwakeController,
    clipboard_enabled: &Arc<AtomicBool>,
) {
    let ka = keep_awake.clone();
    manager.set_keep_awake_hook(Arc::new(move |active: bool| {
        ka.set_active(active);
    }));
    manager.set_idle_check_hook(Arc::new(|| platform::is_user_idle(Duration::from_secs(30))));
    manager.set_power_action_hook(Arc::new(|action: &str, force: bool| {
        let _ = platform::execute_power_action(action, force);
    }));
    manager.set_clipboard_flag(Arc::clone(clipboard_enabled));
}

pub fn run() {
    platform::leave_windows_folder();
    platform::keep_explorerframe_loaded();

    let cli = CliArgs::from_env();

    if cli.import_path.is_some() || cli.export_path.is_some() {
        run_import_export(&cli);
        return;
    }

    let instance = SingleInstance::new("my-download-manager-lock").expect("single instance lock");
    if !instance.is_single() {
        if let Some(url) = cli.add_url.as_deref() {
            send_add_existing(url);
        } else if !cli.background && !cli.headless {
            request_show_existing();
        }
        return;
    }

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let handle = runtime.handle().clone();

    let dir = data_dir();
    std::fs::create_dir_all(&dir).expect("data dir");

    if !mdm_proto::portable::is_portable() {
        if let Some(host_exe) = find_sibling_native_host() {
            let _ = mdm_proto::registration::ensure_registered(&host_exe, &dir);
        }
    }

    let store = Store::open(&dir.join("mdm.sqlite")).expect("sqlite");
    store.mark_interrupted_as_paused().expect("pause interrupted");
    let mut settings = store.load_settings().expect("settings");

    // Respect Task Manager StartupApproved\Run state instead of clobbering it on boot.
    #[cfg(windows)]
    {
        settings.start_with_windows = platform::is_autostart_enabled();
    }
    #[cfg(not(windows))]
    {
        platform::apply_autostart(settings.start_with_windows);
    }

    let bridge_slot: Arc<parking_lot::Mutex<Option<Arc<ui::UiBridge>>>> =
        Arc::new(parking_lot::Mutex::new(None));
    let show_requested = Arc::new(AtomicBool::new(!cli.background && !cli.headless));
    let clipboard_enabled = Arc::new(AtomicBool::new(settings.clipboard_watch));
    let keep_awake = platform::KeepAwakeController::new();

    let notify_slot = bridge_slot.clone();
    let notify = Arc::new(move || {
        if let Some(bridge) = notify_slot.lock().as_ref() {
            bridge.request_refresh();
        }
    });

    let complete_slot = bridge_slot.clone();
    let on_complete = Arc::new(move |view: engine::DownloadView| {
        platform::notify_complete(&view.filename);
        if let Some(bridge) = complete_slot.lock().as_ref() {
            bridge.request_refresh();
        }
    });

    let manager = QueueManager::with_complete_hook(
        store,
        settings,
        handle.clone(),
        notify,
        on_complete,
    )
    .expect("queue manager");

    wire_platform_hooks(&manager, &keep_awake, &clipboard_enabled);
    manager.start_scheduler();

    if cli.headless {
        if let Some(url) = cli.add_url {
            let req = DownloadRequest {
                url,
                ..DownloadRequest::default()
            };
            if let Err(err) = runtime.block_on(manager.enqueue_fast(req)) {
                eprintln!("headless add failed: {err}");
            } else {
                // Allow background probe/start task to register active count.
                std::thread::sleep(Duration::from_millis(150));
                loop {
                    let (downloading, queued, _) = manager.active_summary();
                    if downloading == 0 && queued == 0 {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(200));
                }
            }
        }
        runtime.block_on(manager.shutdown_graceful(Duration::from_secs(4)));
        return;
    }

    let show_flag = show_requested.clone();
    let show_slot = bridge_slot.clone();
    let on_show = Arc::new(move || {
        show_flag.store(true, Ordering::SeqCst);
        if let Some(bridge) = show_slot.lock().as_ref() {
            bridge.request_refresh();
        }
    });
    ipc::spawn_pipe_server(manager.clone(), handle.clone(), on_show);

    if let Some(url) = cli.add_url {
        let mgr = manager.clone();
        handle.spawn(async move {
            let req = DownloadRequest {
                url,
                ..DownloadRequest::default()
            };
            let _ = mgr.enqueue_fast(req).await;
        });
    }

    let clipboard_flag = clipboard_enabled.clone();
    let clipboard_slot = bridge_slot.clone();
    let clipboard_watcher = platform::spawn_clipboard_watcher(
        clipboard_flag,
        Arc::new(move |url| {
            if let Some(bridge) = clipboard_slot.lock().as_ref() {
                ui::apply_clipboard_url(bridge.window.clone(), url);
            }
        }),
    );

    let manager_for_shutdown = manager.clone();
    ui::run_ui(
        manager,
        runtime,
        bridge_slot,
        show_requested,
        clipboard_enabled,
        cli.background,
    );

    clipboard_watcher.stop();
    if let Ok(shutdown_rt) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        shutdown_rt.block_on(manager_for_shutdown.shutdown_graceful(Duration::from_secs(4)));
    }
    keep_awake.set_active(false);
}

fn run_import_export(cli: &CliArgs) {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let handle = runtime.handle().clone();
    let dir = data_dir();
    std::fs::create_dir_all(&dir).expect("data dir");

    let store = Store::open(&dir.join("mdm.sqlite")).expect("sqlite");
    let settings = store.load_settings().expect("settings");
    let manager = QueueManager::with_complete_hook(
        store,
        settings,
        handle,
        Arc::new(|| {}),
        Arc::new(|_| {}),
    )
    .expect("queue manager");

    if let Some(path) = cli.import_path.as_deref() {
        match std::fs::read_to_string(path) {
            Ok(json) => {
                if let Err(err) = runtime.block_on(manager.import_list_json(&json)) {
                    eprintln!("import failed: {err}");
                }
            }
            Err(err) => eprintln!("failed to read {}: {err}", path.display()),
        }
    }

    if let Some(path) = cli.export_path.as_deref() {
        match runtime.block_on(manager.export_list_json()) {
            Ok(json) => {
                if let Err(err) = std::fs::write(path, json) {
                    eprintln!("failed to write {}: {err}", path.display());
                }
            }
            Err(err) => eprintln!("export failed: {err}"),
        }
    }

    runtime.block_on(manager.shutdown_graceful(Duration::from_secs(2)));
}
