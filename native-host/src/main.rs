use std::env;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::{self, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use mdm_proto::{
    caller_allowed_with_ids, read_frame_sync, write_frame_sync, IpcReply, RejectReason, MAX_IPC_FRAME,
    MAX_NATIVE_OUT_FRAME, PIPE_NAME,
};
use serde_json::{json, Value};

const UPDATE_POLL_INTERVAL: Duration = Duration::from_secs(15);
const LAUNCH_CONNECT_DEADLINE: Duration = Duration::from_secs(12);
const LAUNCH_DEBOUNCE: Duration = Duration::from_secs(3);
const ERROR_FILE_NOT_FOUND: i32 = 2;
const ERROR_PIPE_BUSY: i32 = 231;

static LAST_LAUNCH: Mutex<Option<Instant>> = Mutex::new(None);

struct ActiveCounter {
    count: Mutex<usize>,
    zero: Condvar,
}

impl ActiveCounter {
    fn new() -> Self {
        Self {
            count: Mutex::new(0),
            zero: Condvar::new(),
        }
    }

    fn inc(&self) {
        let mut guard = self.count.lock().unwrap_or_else(|e| e.into_inner());
        *guard += 1;
    }

    fn dec(&self) {
        let mut guard = self.count.lock().unwrap_or_else(|e| e.into_inner());
        *guard = guard.saturating_sub(1);
        if *guard == 0 {
            self.zero.notify_all();
        }
    }

    fn current(&self) -> usize {
        *self.count.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn wait_zero(&self) {
        let mut guard = self.count.lock().unwrap_or_else(|e| e.into_inner());
        while *guard > 0 {
            guard = self.zero.wait(guard).unwrap_or_else(|e| e.into_inner());
        }
    }
}

/// IDs the user added in Settings, read from the manifest the app registered
/// (same folder rule as `manifest_dir()` in the app).
fn extra_chromium_ids() -> Vec<String> {
    let Some(local) = env::var_os("LOCALAPPDATA") else {
        return Vec::new();
    };
    let installed = PathBuf::from(local).join("my-download-manager");
    let dir = mdm_proto::portable::resolve_data_dir(installed);
    mdm_proto::registration::extra_chromium_ids_in(&dir)
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    if !caller_allowed_with_ids(&args, &extra_chromium_ids()) {
        eprintln!("mdm-native-host: caller not allowed");
        process::exit(1);
    }

    let stdout_lock = Arc::new(Mutex::new(io::stdout()));
    let active = Arc::new(ActiveCounter::new());

    spawn_update_watcher(Arc::clone(&stdout_lock), Arc::clone(&active));

    if let Err(err) = run(&stdout_lock, &active) {
        let reply = serde_json::to_value(IpcReply::err(err)).unwrap_or_else(|_| {
            json!({ "ok": false, "accepted": false, "error": "native host error" })
        });
        let _ = write_message(&stdout_lock, &reply);
    }

    active.wait_zero();
}

fn run(stdout_lock: &Arc<Mutex<io::Stdout>>, active: &Arc<ActiveCounter>) -> Result<(), String> {
    let stdin = io::stdin();
    let mut reader = stdin.lock();

    loop {
        let payload = match read_frame_sync(&mut reader, MAX_IPC_FRAME) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == io::ErrorKind::UnexpectedEof => return Ok(()),
            Err(err) => return Err(err.to_string()),
        };

        let message: Value = match serde_json::from_slice(&payload) {
            Ok(val) => val,
            Err(err) => {
                let reply = serde_json::to_value(IpcReply::err_with_reason(
                    RejectReason::InvalidMessage,
                    err.to_string(),
                ))
                .unwrap_or_else(
                    |_| json!({ "ok": false, "accepted": false, "error": "invalid json" }),
                );
                write_message(stdout_lock, &reply).map_err(|e| e.to_string())?;
                continue;
            }
        };

        let stdout = Arc::clone(stdout_lock);
        let counter = Arc::clone(active);
        // Bound concurrent frame worker threads to prevent unbounded spawning under flood.
        if counter.current() >= 32 {
            let reply = json!({
                "ok": false,
                "accepted": false,
                "error": "Too many concurrent requests"
            });
            let _ = write_message(&stdout, &reply);
            continue;
        }
        counter.inc();
        thread::spawn(move || {
            let _guard = ActiveGuard(counter);
            let mut reply = handle_message(&message);
            attach_request_id(&message, &mut reply);
            let _ = write_message(&stdout, &reply);
        });
    }
}

struct ActiveGuard(Arc<ActiveCounter>);

impl Drop for ActiveGuard {
    fn drop(&mut self) {
        self.0.dec();
    }
}

fn attach_request_id(request: &Value, reply: &mut Value) {
    if let (Some(req_id), Some(obj)) = (
        request.get("requestId").and_then(Value::as_str),
        reply.as_object_mut(),
    ) {
        obj.entry("requestId".to_string())
            .or_insert_with(|| Value::String(req_id.to_string()));
    }
}

fn exe_fingerprint(path: &PathBuf) -> Option<(u64, Option<SystemTime>)> {
    let meta = fs::metadata(path).ok()?;
    Some((meta.len(), meta.modified().ok()))
}

fn spawn_update_watcher(stdout_lock: Arc<Mutex<io::Stdout>>, active: Arc<ActiveCounter>) {
    let Ok(exe_path) = env::current_exe() else {
        return;
    };
    let Some(initial) = exe_fingerprint(&exe_path) else {
        return;
    };

    thread::spawn(move || loop {
        thread::sleep(UPDATE_POLL_INTERVAL);
        let Some(current) = exe_fingerprint(&exe_path) else {
            continue;
        };
        if current != initial {
            // Drain active requests briefly before exiting on binary update.
            let deadline = Instant::now() + Duration::from_secs(5);
            while active.current() > 0 && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(50));
            }
            let _guard = stdout_lock.lock().unwrap_or_else(|e| e.into_inner());
            process::exit(0);
        }
    });
}

enum PipeError {
    NotFound,
    Busy,
    Other(String),
}

fn handle_message(message: &Value) -> Value {
    let no_launch = message
        .get("noLaunch")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let deadline = Instant::now() + LAUNCH_CONNECT_DEADLINE;

    match send_to_app_once(message) {
        Ok(reply) => reply,
        Err(PipeError::Busy) => wait_on_busy_pipe(message, deadline),
        Err(PipeError::NotFound) => {
            if no_launch {
                return error_json("Uygulama çalışmıyor");
            }
            if let Err(err) = launch_app_debounced() {
                return error_json(err);
            }
            wait_after_launch(message, deadline)
        }
        Err(PipeError::Other(err)) => error_json(err),
    }
}

fn wait_on_busy_pipe(message: &Value, deadline: Instant) -> Value {
    let mut backoff_ms = 10u64;
    while Instant::now() < deadline {
        thread::sleep(Duration::from_millis(backoff_ms));
        match send_to_app_once(message) {
            Ok(reply) => return reply,
            Err(PipeError::Busy) => {
                backoff_ms = (backoff_ms * 2).min(100);
            }
            Err(PipeError::NotFound) => return error_json("Uygulama bağlantısı kapandı"),
            Err(PipeError::Other(err)) => return error_json(err),
        }
    }
    error_json("Uygulama meşgul")
}

fn wait_after_launch(message: &Value, deadline: Instant) -> Value {
    while Instant::now() < deadline {
        thread::sleep(Duration::from_millis(50));
        match send_to_app_once(message) {
            Ok(reply) => return reply,
            Err(PipeError::NotFound) | Err(PipeError::Busy) => continue,
            Err(PipeError::Other(err)) => return error_json(err),
        }
    }
    error_json("Uygulamaya bağlanılamadı")
}

fn send_to_app_once(message: &Value) -> Result<Value, PipeError> {
    let mut pipe = match OpenOptions::new().read(true).write(true).open(PIPE_NAME) {
        Ok(file) => file,
        Err(err) => {
            if err.raw_os_error() == Some(ERROR_PIPE_BUSY) {
                return Err(PipeError::Busy);
            }
            if err.kind() == io::ErrorKind::NotFound
                || err.raw_os_error() == Some(ERROR_FILE_NOT_FOUND)
            {
                return Err(PipeError::NotFound);
            }
            return Err(PipeError::Other(err.to_string()));
        }
    };

    let encoded = serde_json::to_vec(message).map_err(|e| PipeError::Other(e.to_string()))?;
    write_frame_sync(&mut pipe, &encoded, MAX_IPC_FRAME)
        .map_err(|e| PipeError::Other(e.to_string()))?;
    let _ = pipe.flush();
    let payload =
        read_frame_sync(&mut pipe, MAX_IPC_FRAME).map_err(|e| PipeError::Other(e.to_string()))?;
    serde_json::from_slice(&payload).map_err(|e| PipeError::Other(e.to_string()))
}

fn launch_app_debounced() -> Result<(), String> {
    let mut last = LAST_LAUNCH.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(prev) = *last {
        if prev.elapsed() < LAUNCH_DEBOUNCE {
            return Ok(());
        }
    }
    launch_app()?;
    *last = Some(Instant::now());
    Ok(())
}

fn launch_app() -> Result<(), String> {
    let path = find_app_exe().ok_or_else(|| "Uygulama bulunamadı".to_string())?;
    let work_dir = path.parent();

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;

        const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let base_flags = DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW;
        let primary_flags = CREATE_BREAKAWAY_FROM_JOB | base_flags;

        let spawn_with_flags = |flags: u32| {
            let mut cmd = Command::new(&path);
            if let Some(d) = work_dir {
                cmd.current_dir(d);
            }
            cmd.arg("--background")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(flags)
                .spawn()
        };

        if spawn_with_flags(primary_flags).is_ok() {
            return Ok(());
        }
        spawn_with_flags(base_flags)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    #[cfg(not(windows))]
    {
        let mut cmd = Command::new(&path);
        if let Some(d) = work_dir {
            cmd.current_dir(d);
        }
        cmd.arg("--background")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

fn find_app_exe() -> Option<PathBuf> {
    let exe = env::current_exe().ok();
    let dir = exe.as_ref().and_then(|p| p.parent());

    // Always prefer the sibling binary next to mdm-native-host.exe first
    // (both portable and installed builds) to prevent env/PATH hijacking.
    if let Some(d) = dir {
        let sibling = d.join("my-download-manager.exe");
        if sibling.is_file() {
            return Some(sibling);
        }
        let alt = d.join("My Download Manager.exe");
        if alt.is_file() {
            return Some(alt);
        }
    }

    if let Ok(local) = env::var("LOCALAPPDATA") {
        let installed = PathBuf::from(local)
            .join("Programs")
            .join("MyDownloadManager")
            .join("my-download-manager.exe");
        if installed.is_file() {
            return Some(installed);
        }
    }

    #[cfg(debug_assertions)]
    {
        if let Ok(custom) = env::var("MDM_APP_EXE") {
            let trimmed = custom.trim();
            if !trimmed.is_empty() {
                let path = PathBuf::from(trimmed);
                if path.is_file() {
                    return Some(path);
                }
            }
        }

        let dir = dir?;
        let candidates = [
            dir.join("..").join("my-download-manager.exe"),
            dir.join("target")
                .join("release")
                .join("my-download-manager.exe"),
            dir.join("target")
                .join("debug")
                .join("my-download-manager.exe"),
            dir.join("..")
                .join("target")
                .join("release")
                .join("my-download-manager.exe"),
            dir.join("..")
                .join("target")
                .join("debug")
                .join("my-download-manager.exe"),
            dir.join("..")
                .join("..")
                .join("target")
                .join("release")
                .join("my-download-manager.exe"),
            dir.join("..")
                .join("..")
                .join("target")
                .join("debug")
                .join("my-download-manager.exe"),
            dir.join("..")
                .join("..")
                .join("..")
                .join("target")
                .join("release")
                .join("my-download-manager.exe"),
            dir.join("..")
                .join("..")
                .join("..")
                .join("target")
                .join("debug")
                .join("my-download-manager.exe"),
            dir.join("..")
                .join("..")
                .join("app")
                .join("target")
                .join("release")
                .join("my-download-manager.exe"),
            dir.join("..")
                .join("..")
                .join("app")
                .join("target")
                .join("debug")
                .join("my-download-manager.exe"),
            dir.join("..")
                .join("..")
                .join("..")
                .join("app")
                .join("target")
                .join("release")
                .join("my-download-manager.exe"),
            dir.join("..")
                .join("..")
                .join("..")
                .join("app")
                .join("target")
                .join("debug")
                .join("my-download-manager.exe"),
        ];
        candidates.into_iter().find(|path| path.is_file())
    }

    #[cfg(not(debug_assertions))]
    None
}

fn error_json(message: impl Into<String>) -> Value {
    serde_json::to_value(IpcReply::err(message)).unwrap_or_else(|_| {
        json!({ "ok": false, "accepted": false, "error": "native host error" })
    })
}

fn write_message(stdout_lock: &Mutex<io::Stdout>, value: &Value) -> io::Result<()> {
    let mut payload = serde_json::to_vec(value)
        .unwrap_or_else(|_| br#"{"ok":false,"accepted":false,"error":"serialize error"}"#.to_vec());
    if payload.len() > MAX_NATIVE_OUT_FRAME {
        let mut fallback = error_json("Yanıt boyut sınırını aştı");
        if let Some(req_id) = value.get("requestId").and_then(Value::as_str) {
            if let Some(obj) = fallback.as_object_mut() {
                obj.insert("requestId".to_string(), Value::String(req_id.to_string()));
            }
        }
        payload = serde_json::to_vec(&fallback).unwrap_or_else(|_| {
            br#"{"ok":false,"accepted":false,"error":"response too large"}"#.to_vec()
        });
    }

    let mut guard = stdout_lock.lock().unwrap_or_else(|e| e.into_inner());
    write_frame_sync(&mut *guard, &payload, MAX_NATIVE_OUT_FRAME)?;
    guard.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attach_request_id_copies_when_absent() {
        let req = json!({ "type": "ping", "requestId": "abc-1" });
        let mut reply = json!({ "ok": true, "accepted": true });
        attach_request_id(&req, &mut reply);
        assert_eq!(reply["requestId"], "abc-1");

        let mut existing = json!({ "ok": true, "accepted": true, "requestId": "server-2" });
        attach_request_id(&req, &mut existing);
        assert_eq!(existing["requestId"], "server-2");
    }

    #[test]
    fn error_json_omits_paths_and_sets_false_flags() {
        let val = error_json("test error");
        assert_eq!(val["ok"], false);
        assert_eq!(val["accepted"], false);
        assert_eq!(val["error"], "test error");
        assert!(val.get("dataDir").is_none());
    }
}
