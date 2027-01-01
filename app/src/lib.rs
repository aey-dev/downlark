pub mod engine;
mod ext_status;
pub mod i18n;
mod ipc;
mod platform;
#[cfg(windows)]
mod rebrand;
pub(crate) mod ui;
pub mod updater;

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

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Default)]
struct CliArgs {
    background: bool,
    headless: bool,
    show_help: bool,
    show_version: bool,
    add_url: Option<String>,
    output: Option<String>,
    dir: Option<String>,
    queue: Option<String>,
    proxy: Option<String>,
    headers: Vec<(String, String)>,
    import_path: Option<PathBuf>,
    export_path: Option<PathBuf>,
}

impl CliArgs {
    fn from_args<I, S>(args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let mut parsed = Self::default();
        let mut iter = args.into_iter().map(Into::into);
        while let Some(arg) = iter.next() {
            match arg.as_str() {
                "-h" | "--help" => parsed.show_help = true,
                "-V" | "--version" => parsed.show_version = true,
                "--background" => parsed.background = true,
                "--headless" => parsed.headless = true,
                "--add" => parsed.add_url = iter.next(),
                "-o" | "--output" => parsed.output = iter.next(),
                "-d" | "--dir" => parsed.dir = iter.next(),
                "--queue" => parsed.queue = iter.next(),
                "--proxy" => parsed.proxy = iter.next(),
                "-H" | "--header" => {
                    if let Some(raw) = iter.next() {
                        if let Some((k, v)) = raw.split_once(':') {
                            parsed.headers.push((k.trim().into(), v.trim().into()));
                        }
                    }
                }
                "--import" => parsed.import_path = iter.next().map(PathBuf::from),
                "--export" => parsed.export_path = iter.next().map(PathBuf::from),
                _ => {
                    if let Some(val) = arg.strip_prefix("--add=") {
                        if !val.is_empty() {
                            parsed.add_url = Some(val.to_string());
                        }
                    } else if let Some(val) = arg.strip_prefix("--output=") {
                        if !val.is_empty() {
                            parsed.output = Some(val.to_string());
                        }
                    } else if let Some(val) = arg.strip_prefix("--dir=") {
                        if !val.is_empty() {
                            parsed.dir = Some(val.to_string());
                        }
                    } else if let Some(val) = arg.strip_prefix("--queue=") {
                        if !val.is_empty() {
                            parsed.queue = Some(val.to_string());
                        }
                    } else if let Some(val) = arg.strip_prefix("--proxy=") {
                        if !val.is_empty() {
                            parsed.proxy = Some(val.to_string());
                        }
                    } else if let Some(val) = arg.strip_prefix("--header=") {
                        if let Some((k, v)) = val.split_once(':') {
                            parsed.headers.push((k.trim().into(), v.trim().into()));
                        }
                    } else if let Some(val) = arg.strip_prefix("--import=") {
                        if !val.is_empty() {
                            parsed.import_path = Some(PathBuf::from(val));
                        }
                    } else if let Some(val) = arg.strip_prefix("--export=") {
                        if !val.is_empty() {
                            parsed.export_path = Some(PathBuf::from(val));
                        }
                    }
                }
            }
        }
        parsed
    }

    fn from_env() -> Self {
        Self::from_args(std::env::args().skip(1))
    }

    fn is_cli_only(&self) -> bool {
        self.show_help
            || self.show_version
            || self.headless
            || self.import_path.is_some()
            || self.export_path.is_some()
    }
}

fn attach_parent_console_if_needed() {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn AttachConsole(dw_process_id: u32) -> i32;
        }
        const ATTACH_PARENT_PROCESS: u32 = 0xFFFF_FFFF;
        unsafe {
            let _ = AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

pub fn data_dir() -> PathBuf {
    let default = dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("my-download-manager");
    mdm_proto::portable::resolve_data_dir(default)
}

/// Unified native messaging manifest directory:
/// - Installed: `%LOCALAPPDATA%\my-download-manager` (matches `install-app.ps1` / `uninstall-app.ps1`)
/// - Portable: `<portable_dir>\data`
pub fn manifest_dir() -> PathBuf {
    if mdm_proto::portable::is_portable() {
        return data_dir();
    }
    dirs::data_local_dir()
        .or_else(dirs::data_dir)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("my-download-manager")
}

pub fn legacy_manifest_dir() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("my-download-manager")
}

pub fn launched_in_background() -> bool {
    std::env::args().any(|arg| arg == "--background")
}

pub fn find_sibling_native_host() -> Option<PathBuf> {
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

fn send_add_existing(cli: &CliArgs) {
    let Some(url) = cli.add_url.as_deref() else {
        return;
    };
    let payload = serde_json::json!({
        "type": "cliAdd",
        "url": url,
        "filename": cli.output,
        "destDir": cli.dir,
        "queueId": cli.queue,
        "customHeaders": cli.headers,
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

fn print_help() {
    println!(
        "Downlark {APP_VERSION}\n\
         Usage: my-download-manager [OPTIONS]\n\n\
         Options:\n\
           -h, --help              Show this help message\n\
           -V, --version           Show version\n\
               --background        Start hidden in system tray\n\
               --add <URL>         Add a download URL\n\
               --headless          Download --add URL without UI and exit\n\
           -o, --output <NAME>     Override output filename\n\
           -d, --dir <DIR>         Override destination folder\n\
               --queue <ID>        Target queue ID\n\
           -H, --header <K:V>      Add custom HTTP header (repeatable)\n\
               --proxy <URL>       Temporary proxy URL for --headless\n\
               --import <FILE>     Import JSON snapshot (GHSA-p4jr sanitized)\n\
               --export <FILE>     Export sanitized JSON snapshot"
    );
}

pub fn run() {
    platform::leave_windows_folder();
    platform::keep_explorerframe_loaded();
    platform::set_explicit_aumid();

    let cli = CliArgs::from_env();
    if cli.is_cli_only() {
        attach_parent_console_if_needed();
    }
    if cli.show_help {
        print_help();
        return;
    }
    if cli.show_version {
        println!("my-download-manager {APP_VERSION}");
        return;
    }

    let instance = SingleInstance::new("my-download-manager-lock").expect("single instance lock");

    if cli.import_path.is_some() || cli.export_path.is_some() {
        if !instance.is_single() {
            eprintln!("Cannot run --import/--export while Downlark is already running.");
            std::process::exit(1);
        }
        let exit_code = run_import_export(&cli);
        if exit_code != 0 {
            std::process::exit(exit_code);
        }
        return;
    }

    if !instance.is_single() {
        if cli.add_url.is_some() {
            send_add_existing(&cli);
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

    let store = Store::open(&dir.join("mdm.sqlite")).expect("sqlite");
    store.mark_interrupted_as_paused().expect("pause interrupted");
    let mut settings = store.load_settings().expect("settings");

    // In installed mode, unify native host manifests under %LOCALAPPDATA%\my-download-manager.
    // Portable mode stays zero-trace unless the user registers it on the Extension page.
    if !mdm_proto::portable::is_portable() {
        if let Some(host_exe) = find_sibling_native_host() {
            let mdir = manifest_dir();
            let _ = std::fs::create_dir_all(&mdir);
            if let Err(err) = mdm_proto::registration::ensure_registered_with_ids(
                &host_exe,
                &mdir,
                &settings.extra_chromium_ids,
            ) {
                platform::log_warn("native-host", format!("auto-register failed: {err}"));
            }
        }
        #[cfg(windows)]
        {
            let os_enabled = platform::is_autostart_enabled();
            if settings.start_with_windows != os_enabled {
                settings.start_with_windows = os_enabled;
                let _ = store.save_settings(&settings);
            } else if os_enabled {
                // Refresh exe path in Run key if binary was moved.
                platform::apply_autostart(true);
            }
            rebrand::spawn_refresh();
        }
    }

    let initial_lang = i18n::resolve_lang(&settings.language);
    if let Some(proxy_override) = cli.proxy.clone() {
        if cli.headless {
            settings.proxy_url = proxy_override;
        }
    }

    platform::log_info("boot", format!("Downlark v{APP_VERSION} starting (portable={})", mdm_proto::portable::is_portable()));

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
    let lang_for_toast = Arc::new(parking_lot::Mutex::new(initial_lang));
    let lang_hook = lang_for_toast.clone();
    let on_complete = Arc::new(move |view: engine::DownloadView| {
        let active_lang = *lang_hook.lock();
        if view.status == "error" {
            let err_msg = view.error.as_deref().unwrap_or("");
            let reason = engine::errors::describe_error_text_lang(err_msg, active_lang).title;
            platform::notify_failed(&view.filename, &reason, active_lang);
            platform::log_warn("download", format!("Failed: {} ({err_msg})", view.filename));
        } else {
            platform::notify_complete_with_action(&view.filename, &view.dest_path, active_lang);
            platform::log_info("download", format!("Completed: {}", view.filename));
        }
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
    manager.start_busy_monitor();

    if cli.headless {
        let mut exit_code = 0;
        if let Some(url) = cli.add_url {
            let req = DownloadRequest {
                url,
                filename: cli.output,
                dest_dir: cli.dir,
                queue_id: cli.queue,
                custom_headers: cli.headers,
                ..DownloadRequest::default()
            };
            match runtime.block_on(manager.enqueue_fast(req)) {
                Err(err) => {
                    eprintln!("headless add failed: {err}");
                    exit_code = 1;
                }
                Ok(added) => {
                    let target_id = added.id;
                    loop {
                        let status = manager
                            .store
                            .lock()
                            .get_download(&target_id)
                            .ok()
                            .flatten()
                            .map(|r| (r.status, r.error));
                        match status {
                            Some((s, _)) if s == "completed" => break,
                            Some((s, err)) if s == "error" || s == "failed" || s == "cancelled" => {
                                eprintln!(
                                    "headless download ended with status '{s}': {}",
                                    err.unwrap_or_default()
                                );
                                exit_code = 1;
                                break;
                            }
                            None => {
                                exit_code = 1;
                                break;
                            }
                            _ => std::thread::sleep(Duration::from_millis(120)),
                        }
                    }
                }
            }
        }
        runtime.block_on(manager.shutdown_graceful(Duration::from_secs(4)));
        keep_awake.force_clear();
        drop(runtime);
        if exit_code != 0 {
            std::process::exit(exit_code);
        }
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
    let capture_slot = bridge_slot.clone();
    let on_capture_prompt = Arc::new(move |req: DownloadRequest| {
        if let Some(bridge) = capture_slot.lock().as_ref() {
            bridge.post_capture_prompt(req);
        }
    });
    ipc::spawn_pipe_server(manager.clone(), handle.clone(), on_show, Some(on_capture_prompt));

    {
        let mgr = manager.clone();
        handle.spawn(async move {
            let _ = mgr.resume_interrupted().await;
        });
    }

    if let Some(url) = cli.add_url {
        let mgr = manager.clone();
        let req = DownloadRequest {
            url,
            filename: cli.output,
            dest_dir: cli.dir,
            queue_id: cli.queue,
            custom_headers: cli.headers,
            ..DownloadRequest::default()
        };
        handle.spawn(async move {
            let _ = mgr.enqueue_fast(req).await;
        });
    }

    let clipboard_flag = clipboard_enabled.clone();
    let clipboard_slot = bridge_slot.clone();
    let clipboard_watcher = platform::spawn_clipboard_watcher(
        clipboard_flag,
        Arc::new(move |url| {
            if let Some(bridge) = clipboard_slot.lock().as_ref() {
                bridge.post_clipboard_url(url);
            }
        }),
    );

    let manager_for_shutdown = manager.clone();
    ui::run_ui(
        manager,
        bridge_slot,
        show_requested,
        clipboard_enabled,
        cli.background,
    );

    clipboard_watcher.stop();
    // Critical fix: shutdown gracefully on the LIVE Tokio runtime BEFORE dropping it!
    runtime.block_on(manager_for_shutdown.shutdown_graceful(Duration::from_secs(4)));
    keep_awake.force_clear();
    drop(runtime);
}

fn run_import_export(cli: &CliArgs) -> i32 {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let handle = runtime.handle().clone();
    let dir = data_dir();
    if let Err(err) = std::fs::create_dir_all(&dir) {
        eprintln!("failed to create data dir: {err}");
        return 1;
    }

    let store = match Store::open(&dir.join("mdm.sqlite")) {
        Ok(s) => s,
        Err(err) => {
            eprintln!("sqlite open failed: {err}");
            return 1;
        }
    };
    let settings = store.load_settings().unwrap_or_default();
    let manager = match QueueManager::with_complete_hook(
        store,
        settings,
        handle,
        Arc::new(|| {}),
        Arc::new(|_| {}),
    ) {
        Ok(m) => m,
        Err(err) => {
            eprintln!("queue manager init failed: {err}");
            return 1;
        }
    };

    let mut code = 0;
    if let Some(path) = cli.import_path.as_deref() {
        match std::fs::read_to_string(path) {
            Ok(json) => {
                if let Err(err) = runtime.block_on(manager.import_list_json(&json)) {
                    eprintln!("import failed: {err}");
                    code = 1;
                }
            }
            Err(err) => {
                eprintln!("failed to read {}: {err}", path.display());
                code = 1;
            }
        }
    }

    if let Some(path) = cli.export_path.as_deref() {
        match runtime.block_on(manager.export_list_json()) {
            Ok(json) => {
                if let Err(err) = std::fs::write(path, json) {
                    eprintln!("failed to write {}: {err}", path.display());
                    code = 1;
                }
            }
            Err(err) => {
                eprintln!("export failed: {err}");
                code = 1;
            }
        }
    }

    runtime.block_on(manager.shutdown_graceful(Duration::from_secs(2)));
    code
}
