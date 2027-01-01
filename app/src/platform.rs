use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

#[cfg(windows)]
const RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
#[cfg(windows)]
const STARTUP_APPROVED_SUBKEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
#[cfg(windows)]
const AUTOSTART_VALUE_NAME: &str = "MyDownloadManager";
#[cfg(windows)]
const PERSONALIZE_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";

const CLIPBOARD_READ_ATTEMPTS: u32 = 3;
const CLIPBOARD_RETRY_DELAY: Duration = Duration::from_millis(25);

const EXECUTABLE_EXTENSIONS: &[&str] = &[
    "exe", "msi", "msp", "msix", "appx", "bat", "cmd", "com", "scr", "pif", "ps1", "ps2", "psm1",
    "vbs", "vbe", "js", "jse", "wsf", "wsh", "hta", "cpl", "reg", "lnk", "jar", "iso", "img",
    "vhd", "vhdx", "gadget", "scf", "url", "dll", "sys",
];

const DOWNLOADABLE_EXTENSIONS: &[&str] = &[
    "zip", "rar", "7z", "tar", "gz", "tgz", "bz2", "xz", "zst", "cab", "exe", "msi", "msix",
    "appx", "dmg", "pkg", "deb", "rpm", "appimage", "apk", "ipa", "iso", "img", "vhd", "vhdx",
    "ova", "pdf", "epub", "mobi", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "csv", "mp4",
    "mkv", "webm", "avi", "mov", "flv", "mp3", "flac", "wav", "m4a", "ogg", "opus", "aac", "bin",
    "whl", "jar", "torrent", "onnx", "gguf", "safetensors", "m3u8", "mpd",
];

pub const APP_AUMID: &str = "com.mydownloadmanager.app";
const MAX_LOG_ENTRIES: usize = 500;

#[derive(Debug, Clone)]
pub struct LogEntry {
    pub timestamp: String,
    pub level: &'static str,
    pub module: &'static str,
    pub message: String,
}

#[derive(Default)]
struct AppLogger {
    entries: Mutex<std::collections::VecDeque<LogEntry>>,
}

static APP_LOGGER: std::sync::OnceLock<AppLogger> = std::sync::OnceLock::new();

fn logger() -> &'static AppLogger {
    APP_LOGGER.get_or_init(AppLogger::default)
}

pub fn log_event(level: &'static str, module: &'static str, message: impl Into<String>) {
    let ts = chrono::Local::now().format("%H:%M:%S").to_string();
    let entry = LogEntry {
        timestamp: ts,
        level,
        module,
        message: message.into(),
    };
    let mut guard = logger().entries.lock().unwrap_or_else(|e| e.into_inner());
    if guard.len() >= MAX_LOG_ENTRIES {
        guard.pop_front();
    }
    guard.push_back(entry);
}

pub fn log_info(module: &'static str, message: impl Into<String>) {
    log_event("INFO", module, message);
}

pub fn log_warn(module: &'static str, message: impl Into<String>) {
    log_event("WARN", module, message);
}

pub fn log_error(module: &'static str, message: impl Into<String>) {
    log_event("ERROR", module, message);
}

pub fn recent_logs() -> Vec<LogEntry> {
    let guard = logger().entries.lock().unwrap_or_else(|e| e.into_inner());
    guard.iter().cloned().collect()
}

pub fn clear_logs() {
    let mut guard = logger().entries.lock().unwrap_or_else(|e| e.into_inner());
    guard.clear();
}

pub fn set_explicit_aumid() {
    #[cfg(windows)]
    {
        use windows::core::PCWSTR;
        use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
        let wide = wide_null(APP_AUMID);
        unsafe {
            let _ = SetCurrentProcessExplicitAppUserModelID(PCWSTR(wide.as_ptr()));
        }
    }
}

pub fn detect_system_language() -> &'static str {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetUserDefaultUILanguage() -> u16;
        }
        let lang_id = unsafe { GetUserDefaultUILanguage() };
        if (lang_id & 0x3FF) == 0x1F {
            "tr"
        } else {
            "en"
        }
    }
    #[cfg(not(windows))]
    {
        "en"
    }
}

/// Decrypts AES-128-CBC with PKCS#7 padding via Windows CNG (`bcrypt.dll`).
/// Zero external crypto crate dependency.
pub fn decrypt_aes128_cbc_pkcs7(
    key: &[u8; 16],
    iv: &[u8; 16],
    ciphertext: &[u8],
) -> Result<Vec<u8>, String> {
    #[cfg(windows)]
    {
        use windows::core::w;
        use windows::Win32::Security::Cryptography::{
            BCryptCloseAlgorithmProvider, BCryptDecrypt, BCryptDestroyKey,
            BCryptGenerateSymmetricKey, BCryptOpenAlgorithmProvider, BCryptSetProperty,
            BCRYPT_AES_ALGORITHM, BCRYPT_ALG_HANDLE, BCRYPT_BLOCK_PADDING, BCRYPT_CHAINING_MODE,
            BCRYPT_CHAIN_MODE_CBC, BCRYPT_KEY_HANDLE,
        };

        if ciphertext.is_empty() || ciphertext.len() % 16 != 0 {
            return Err("AES-128 ciphertext length must be a non-zero multiple of 16".into());
        }

        let mut alg = BCRYPT_ALG_HANDLE::default();
        let status = unsafe {
            BCryptOpenAlgorithmProvider(&mut alg, BCRYPT_AES_ALGORITHM, None, Default::default())
        };
        if !status.is_ok() {
            return Err(format!("BCryptOpenAlgorithmProvider failed: {status:?}"));
        }

        struct AlgGuard(BCRYPT_ALG_HANDLE);
        impl Drop for AlgGuard {
            fn drop(&mut self) {
                unsafe {
                    let _ = BCryptCloseAlgorithmProvider(self.0, 0);
                }
            }
        }
        let _alg_guard = AlgGuard(alg);

        let mode_wide: Vec<u16> = unsafe { BCRYPT_CHAIN_MODE_CBC.as_wide() }
            .iter()
            .copied()
            .chain(std::iter::once(0))
            .collect();
        let mode_bytes = unsafe {
            std::slice::from_raw_parts(mode_wide.as_ptr() as *const u8, mode_wide.len() * 2)
        };
        let status = unsafe { BCryptSetProperty(alg.into(), BCRYPT_CHAINING_MODE, mode_bytes, 0) };
        if !status.is_ok() {
            return Err(format!("BCryptSetProperty(CBC) failed: {status:?}"));
        }

        let mut key_handle = BCRYPT_KEY_HANDLE::default();
        let status = unsafe {
            BCryptGenerateSymmetricKey(alg, &mut key_handle, None, key, 0)
        };
        if !status.is_ok() {
            return Err(format!("BCryptGenerateSymmetricKey failed: {status:?}"));
        }

        struct KeyGuard(BCRYPT_KEY_HANDLE);
        impl Drop for KeyGuard {
            fn drop(&mut self) {
                unsafe {
                    let _ = BCryptDestroyKey(self.0);
                }
            }
        }
        let _key_guard = KeyGuard(key_handle);

        let mut iv_copy = *iv;
        let mut out = vec![0u8; ciphertext.len()];
        let mut written = 0u32;
        let _ = w!("");
        let status = unsafe {
            BCryptDecrypt(
                key_handle,
                Some(ciphertext),
                None,
                Some(&mut iv_copy),
                Some(&mut out),
                &mut written,
                BCRYPT_BLOCK_PADDING,
            )
        };
        if !status.is_ok() {
            return Err(format!("BCryptDecrypt failed: {status:?}"));
        }
        out.truncate(written as usize);
        Ok(out)
    }
    #[cfg(not(windows))]
    {
        let _ = (key, iv, ciphertext);
        Err("AES-128 CNG decryption is only available on Windows".into())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskbarState {
    NoProgress,
    Indeterminate,
    Normal,
    Error,
    Paused,
}

/// Thin wrapper over Windows `ITaskbarList3` for taskbar progress overlay.
pub struct TaskbarProgress {
    #[cfg(windows)]
    raw: Option<windows::Win32::UI::Shell::ITaskbarList3>,
    #[cfg(windows)]
    hwnd: isize,
}

impl Default for TaskbarProgress {
    fn default() -> Self {
        Self::new()
    }
}

impl TaskbarProgress {
    pub fn new() -> Self {
        #[cfg(windows)]
        {
            use windows::Win32::System::Com::{
                CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
            };
            use windows::Win32::UI::Shell::{ITaskbarList3, TaskbarList};
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                let obj: Option<ITaskbarList3> =
                    CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER).ok();
                if let Some(ref tb) = obj {
                    let _ = tb.HrInit();
                }
                Self { raw: obj, hwnd: 0 }
            }
        }
        #[cfg(not(windows))]
        {
            Self {}
        }
    }

    pub fn set_hwnd(&mut self, hwnd: isize) {
        #[cfg(windows)]
        {
            self.hwnd = hwnd;
        }
        #[cfg(not(windows))]
        {
            let _ = hwnd;
        }
    }

    pub fn update(&self, state: TaskbarState, completed: u64, total: u64) {
        #[cfg(windows)]
        {
            use windows::Win32::Foundation::HWND;
            use windows::Win32::UI::Shell::{
                TBPF_ERROR, TBPF_INDETERMINATE, TBPF_NOPROGRESS, TBPF_NORMAL, TBPF_PAUSED,
            };
            if self.hwnd == 0 {
                return;
            }
            let Some(ref tb) = self.raw else {
                return;
            };
            let hwnd = HWND(self.hwnd as *mut core::ffi::c_void);
            let flag = match state {
                TaskbarState::NoProgress => TBPF_NOPROGRESS,
                TaskbarState::Indeterminate => TBPF_INDETERMINATE,
                TaskbarState::Normal => TBPF_NORMAL,
                TaskbarState::Error => TBPF_ERROR,
                TaskbarState::Paused => TBPF_PAUSED,
            };
            unsafe {
                let _ = tb.SetProgressState(hwnd, flag);
                if matches!(state, TaskbarState::Normal | TaskbarState::Paused | TaskbarState::Error)
                    && total > 0
                {
                    let _ = tb.SetProgressValue(hwnd, completed.min(total), total);
                }
            }
        }
        #[cfg(not(windows))]
        {
            let _ = (state, completed, total);
        }
    }
}

#[cfg(windows)]
pub(crate) fn wide_null(s: &str) -> Vec<u16> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

#[cfg(windows)]
struct ComGuard(bool);

#[cfg(windows)]
impl ComGuard {
    fn apartment() -> Self {
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        Self(hr.is_ok())
    }
}

#[cfg(windows)]
impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe {
                windows::Win32::System::Com::CoUninitialize();
            }
        }
    }
}

/// Leaves `%SystemRoot%` (e.g. `C:\Windows\System32`) if inherited as CWD (#386).
pub fn leave_windows_folder() {
    #[cfg(windows)]
    {
        let Ok(cwd) = std::env::current_dir() else {
            return;
        };
        let sys_root = std::env::var("SystemRoot")
            .or_else(|_| std::env::var("WINDIR"))
            .unwrap_or_else(|_| r"C:\Windows".to_string());
        let norm_cwd = cwd.to_string_lossy().replace('/', "\\").to_ascii_lowercase();
        let norm_sys = sys_root
            .trim_end_matches(&['\\', '/'][..])
            .replace('/', "\\")
            .to_ascii_lowercase();
        if norm_cwd == norm_sys || norm_cwd.starts_with(&format!(r"{norm_sys}\")) {
            let target = std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(Path::to_path_buf))
                .or_else(dirs::data_local_dir);
            if let Some(dir) = target {
                let _ = std::env::set_current_dir(dir);
            }
        }
    }
}

/// Pins `explorerframe.dll` for the lifetime of the process (#411).
pub fn keep_explorerframe_loaded() {
    #[cfg(windows)]
    {
        use std::sync::Once;
        use windows::core::w;
        use windows::Win32::System::LibraryLoader::{LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};

        static PIN: Once = Once::new();
        PIN.call_once(|| unsafe {
            // Deliberately leak the HMODULE so explorerframe.dll never unloads.
            let _ = LoadLibraryExW(w!("explorerframe.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32);
        });
    }
}

/// Manages `SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED)` on a
/// single dedicated OS thread only while active count > 0.
#[derive(Clone, Default)]
pub struct KeepAwakeController {
    inner: Arc<KeepAwakeInner>,
}

#[derive(Default)]
struct KeepAwakeInner {
    state: Mutex<KeepAwakeState>,
    cv: Condvar,
}

#[derive(Default)]
struct KeepAwakeState {
    engaged: bool,
    count: usize,
    thread_running: bool,
}

#[cfg(test)]
pub struct KeepAwakeGuard {
    controller: KeepAwakeController,
}

#[cfg(test)]
impl Drop for KeepAwakeGuard {
    fn drop(&mut self) {
        self.controller.release_guard();
    }
}

impl KeepAwakeController {
    pub fn new() -> Self {
        Self::default()
    }

    #[allow(dead_code)]
    pub fn is_active(&self) -> bool {
        let guard = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.engaged || guard.count > 0
    }

    #[cfg(test)]
    pub fn acquire(&self) -> KeepAwakeGuard {
        let mut guard = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.count = guard.count.saturating_add(1);
        self.ensure_thread_locked(guard);
        KeepAwakeGuard {
            controller: self.clone(),
        }
    }

    #[cfg(test)]
    fn release_guard(&self) {
        let mut guard = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.count = guard.count.saturating_sub(1);
        self.inner.cv.notify_all();
    }

    /// Idempotent toggle for queue active state — repeated `true` calls never leak ref-counts.
    pub fn set_active(&self, active: bool) {
        let mut guard = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        if guard.engaged == active {
            return;
        }
        guard.engaged = active;
        if active {
            self.ensure_thread_locked(guard);
        } else {
            self.inner.cv.notify_all();
        }
    }

    pub fn force_clear(&self) {
        let mut guard = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.engaged = false;
        guard.count = 0;
        self.inner.cv.notify_all();
    }

    fn ensure_thread_locked(&self, mut guard: std::sync::MutexGuard<'_, KeepAwakeState>) {
        if !guard.thread_running {
            guard.thread_running = true;
            let inner = Arc::clone(&self.inner);
            drop(guard);
            let spawned = thread::Builder::new()
                .name("mdm-keep-awake".to_string())
                .spawn(move || keep_awake_thread(inner));
            if spawned.is_err() {
                let mut st = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
                st.thread_running = false;
            }
        } else {
            self.inner.cv.notify_all();
        }
    }
}

fn keep_awake_thread(inner: Arc<KeepAwakeInner>) {
    #[cfg(windows)]
    {
        use windows::Win32::System::Power::{
            SetThreadExecutionState, ES_CONTINUOUS, ES_SYSTEM_REQUIRED,
        };
        unsafe {
            SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED);
        }
        let mut guard = inner.state.lock().unwrap_or_else(|e| e.into_inner());
        while guard.engaged || guard.count > 0 {
            guard = inner.cv.wait(guard).unwrap_or_else(|e| e.into_inner());
        }
        unsafe {
            SetThreadExecutionState(ES_CONTINUOUS);
        }
        guard.thread_running = false;
    }

    #[cfg(not(windows))]
    {
        let mut guard = inner.state.lock().unwrap_or_else(|e| e.into_inner());
        while guard.engaged || guard.count > 0 {
            guard = inner.cv.wait(guard).unwrap_or_else(|e| e.into_inner());
        }
        guard.thread_running = false;
    }
}

/// Reads whether Windows apps are configured to use the light theme (`AppsUseLightTheme`).
pub fn is_apps_light_theme() -> bool {
    #[cfg(windows)]
    {
        let hkcu = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
        let Ok(key) = hkcu.open_subkey_with_flags(PERSONALIZE_SUBKEY, winreg::enums::KEY_READ)
        else {
            return false;
        };
        let val: u32 = key.get_value("AppsUseLightTheme").unwrap_or(0);
        val != 0
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// The Windows "animation effects" accessibility setting. `true` when it cannot be read.
pub fn client_area_animation_enabled() -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::UI::WindowsAndMessaging::{
            SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
        };
        let mut enabled = windows::core::BOOL(1);
        let read = unsafe {
            SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                Some(&mut enabled as *mut _ as *mut core::ffi::c_void),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
        };
        read.is_err() || enabled.as_bool()
    }
    #[cfg(not(windows))]
    {
        true
    }
}

/// Applies Win32 DWM dark mode, native rounded corners, window icons, and optional Win11 Mica.
/// Returns `true` ONLY when Windows 11 Mica backdrop (`DWMSBT_MAINWINDOW`) actually succeeded.
pub fn apply_win32_window_chrome(hwnd_raw: isize, dark: bool, mica_requested: bool) -> bool {
    if hwnd_raw == 0 {
        return false;
    }
    #[cfg(windows)]
    {
        use windows::core::PCWSTR;
        use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
        use windows::Win32::Graphics::Dwm::{
            DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWINDOWATTRIBUTE,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
        };
        use windows::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows::Win32::UI::Controls::MARGINS;
        use windows::Win32::UI::WindowsAndMessaging::{
            LoadIconW, SendMessageW, ICON_BIG, ICON_SMALL, WM_SETICON,
        };

        const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
        const DWMWCP_ROUND: i32 = 2;
        const DWMWA_SYSTEMBACKDROP_TYPE: u32 = 38;
        const DWMSBT_NONE: i32 = 1;
        const DWMSBT_MAINWINDOW: i32 = 2;

        let hwnd = HWND(hwnd_raw as *mut core::ffi::c_void);
        let dark_flag: i32 = if dark { 1 } else { 0 };
        let round: i32 = DWMWCP_ROUND;

        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                &dark_flag as *const i32 as *const core::ffi::c_void,
                std::mem::size_of::<i32>() as u32,
            );
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWINDOWATTRIBUTE(19),
                &dark_flag as *const i32 as *const core::ffi::c_void,
                std::mem::size_of::<i32>() as u32,
            );
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWINDOWATTRIBUTE(DWMWA_WINDOW_CORNER_PREFERENCE as i32),
                &round as *const i32 as *const core::ffi::c_void,
                std::mem::size_of::<i32>() as u32,
            );

            if let Ok(instance) = GetModuleHandleW(None) {
                if let Ok(icon) = LoadIconW(
                    Some(instance.into()),
                    PCWSTR(std::ptr::without_provenance::<u16>(1)),
                ) {
                    let _ = SendMessageW(
                        hwnd,
                        WM_SETICON,
                        Some(WPARAM(ICON_BIG as usize)),
                        Some(LPARAM(icon.0 as isize)),
                    );
                    let _ = SendMessageW(
                        hwnd,
                        WM_SETICON,
                        Some(WPARAM(ICON_SMALL as usize)),
                        Some(LPARAM(icon.0 as isize)),
                    );
                }
            }

            if mica_requested {
                let full_margins = MARGINS {
                    cxLeftWidth: -1,
                    cxRightWidth: -1,
                    cyTopHeight: -1,
                    cyBottomHeight: -1,
                };
                let backdrop: i32 = DWMSBT_MAINWINDOW;
                let ext_ok = DwmExtendFrameIntoClientArea(hwnd, &full_margins).is_ok();
                let attr_ok = DwmSetWindowAttribute(
                    hwnd,
                    DWMWINDOWATTRIBUTE(DWMWA_SYSTEMBACKDROP_TYPE as i32),
                    &backdrop as *const i32 as *const core::ffi::c_void,
                    std::mem::size_of::<i32>() as u32,
                )
                .is_ok();
                if ext_ok && attr_ok {
                    return true;
                }
            }

            let zero_margins = MARGINS {
                cxLeftWidth: 0,
                cxRightWidth: 0,
                cyTopHeight: 0,
                cyBottomHeight: 0,
            };
            let none_backdrop: i32 = DWMSBT_NONE;
            let _ = DwmExtendFrameIntoClientArea(hwnd, &zero_margins);
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWINDOWATTRIBUTE(DWMWA_SYSTEMBACKDROP_TYPE as i32),
                &none_backdrop as *const i32 as *const core::ffi::c_void,
                std::mem::size_of::<i32>() as u32,
            );
            false
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (dark, mica_requested);
        false
    }
}

pub fn show_and_focus_hwnd(hwnd_raw: isize) {
    if hwnd_raw == 0 {
        return;
    }
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{
            IsIconic, SetForegroundWindow, ShowWindow, SW_RESTORE, SW_SHOW,
        };
        let hwnd = HWND(hwnd_raw as *mut core::ffi::c_void);
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOW);
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let _ = SetForegroundWindow(hwnd);
        }
    }
}

pub fn hide_hwnd(hwnd_raw: isize) {
    if hwnd_raw == 0 {
        return;
    }
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_HIDE};
        let hwnd = HWND(hwnd_raw as *mut core::ffi::c_void);
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }
}

pub fn post_close_hwnd(hwnd_raw: isize) {
    if hwnd_raw == 0 {
        return;
    }
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
        let hwnd = HWND(hwnd_raw as *mut core::ffi::c_void);
        unsafe {
            let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}

pub fn wake_hwnd(hwnd_raw: isize) {
    if hwnd_raw == 0 {
        return;
    }
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_NULL};
        let hwnd = HWND(hwnd_raw as *mut core::ffi::c_void);
        unsafe {
            let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        }
    }
}

pub fn is_hwnd_visible_and_not_minimized(hwnd_raw: isize) -> bool {
    if hwnd_raw == 0 {
        return false;
    }
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{IsIconic, IsWindowVisible};
        let hwnd = HWND(hwnd_raw as *mut core::ffi::c_void);
        unsafe { IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() }
    }
    #[cfg(not(windows))]
    {
        true
    }
}

/// Decodes Windows `StartupApproved\Run` 12-byte `REG_BINARY` flag.
/// First byte `0x02`/`0x06` means enabled, `0x03` means disabled by user/Task Manager.
pub fn startup_approved_is_enabled(bytes: &[u8]) -> bool {
    match bytes.first().copied() {
        Some(0x02) | Some(0x06) => true,
        Some(0x03) => false,
        Some(b) => (b & 0x01) == 0,
        None => true,
    }
}

pub fn is_autostart_enabled() -> bool {
    #[cfg(windows)]
    {
        let hkcu = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
        let Ok(run_key) = hkcu.open_subkey_with_flags(RUN_SUBKEY, winreg::enums::KEY_READ) else {
            return false;
        };
        let Ok(cmd) = run_key.get_value::<String, _>(AUTOSTART_VALUE_NAME) else {
            return false;
        };
        if cmd.trim().is_empty() {
            return false;
        }
        if let Ok(approved_key) =
            hkcu.open_subkey_with_flags(STARTUP_APPROVED_SUBKEY, winreg::enums::KEY_READ)
        {
            if let Ok(raw) = approved_key.get_raw_value(AUTOSTART_VALUE_NAME) {
                return startup_approved_is_enabled(&raw.bytes);
            }
        }
        true
    }
    #[cfg(not(windows))]
    {
        false
    }
}

pub fn apply_autostart(enabled: bool) {
    #[cfg(windows)]
    {
        let hkcu = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
        if let Ok((run_key, _)) = hkcu.create_subkey(RUN_SUBKEY) {
            if enabled {
                if let Ok(exe) = std::env::current_exe() {
                    let value = format!("\"{}\" --background", exe.display());
                    let _ = run_key.set_value(AUTOSTART_VALUE_NAME, &value);
                }
            } else {
                let _ = run_key.delete_value(AUTOSTART_VALUE_NAME);
            }
        }
        if let Ok((approved_key, _)) = hkcu.create_subkey(STARTUP_APPROVED_SUBKEY) {
            if enabled {
                let mut bytes = vec![0u8; 12];
                bytes[0] = 0x02u8;
                let raw = winreg::RegValue {
                    bytes,
                    vtype: winreg::enums::RegType::REG_BINARY,
                };
                let _ = approved_key.set_raw_value(AUTOSTART_VALUE_NAME, &raw);
            } else {
                let _ = approved_key.delete_value(AUTOSTART_VALUE_NAME);
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = enabled;
    }
}

pub fn notify_complete_with_action(filename: &str, path: &str, lang: crate::i18n::Lang) {
    if is_fullscreen_or_busy() {
        return;
    }
    let body = if path.is_empty() {
        filename.to_string()
    } else {
        format!("{filename}\n{path}")
    };
    let title = crate::i18n::t(lang, "İndirme tamamlandı", "Download completed");
    let mut n = notify_rust::Notification::new();
    n.summary(title).body(&body);
    #[cfg(windows)]
    {
        n.app_id(APP_AUMID);
    }
    let _ = n.show();
}

pub fn notify_failed(filename: &str, err: &str, lang: crate::i18n::Lang) {
    if is_fullscreen_or_busy() {
        return;
    }
    let title = crate::i18n::t(lang, "İndirme başarısız", "Download failed");
    let short_err: String = err.chars().take(120).collect();
    let body = format!("{filename}\n{short_err}");
    let mut n = notify_rust::Notification::new();
    n.summary(title).body(&body);
    #[cfg(windows)]
    {
        n.app_id(APP_AUMID);
    }
    let _ = n.show();
}

pub fn is_executable_extension(path: &str) -> bool {
    let trimmed = path.trim();
    let Some(ext) = Path::new(trimmed).extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let lower = ext.to_ascii_lowercase();
    EXECUTABLE_EXTENSIONS.contains(&lower.as_str())
}

pub fn open_http_url(url: &str) {
    let trimmed = url.trim();
    let Ok(parsed) = url::Url::parse(trimmed) else {
        return;
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return;
    }
    open_path(parsed.as_str());
}

#[cfg(windows)]
fn system32_exe(name: &str) -> std::path::PathBuf {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| std::ffi::OsString::from(r"C:\Windows"));
    std::path::PathBuf::from(root).join("System32").join(name)
}

fn normalize_shell_path(raw: &str) -> String {
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(raw).trim();
    if stripped.is_empty() {
        return String::new();
    }
    let p = Path::new(stripped);
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else if let Ok(cwd) = std::env::current_dir() {
        cwd.join(p)
    } else {
        p.to_path_buf()
    };
    let s = abs.to_string_lossy().into_owned();
    s.strip_prefix(r"\\?\").unwrap_or(&s).to_string()
}

pub fn open_path(path: &str) {
    let normalized = normalize_shell_path(path);
    if normalized.is_empty() {
        return;
    }
    #[cfg(windows)]
    {
        std::thread::spawn(move || {
            use windows::core::{w, PCWSTR};
            use windows::Win32::UI::Shell::{
                ILCreateFromPathW, ILFree, ShellExecuteExW, SEE_MASK_IDLIST, SEE_MASK_NOASYNC,
                SHELLEXECUTEINFOW,
            };
            use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

            let _com = ComGuard::apartment();
            let wide = wide_null(&normalized);
            unsafe {
                let pidl = ILCreateFromPathW(PCWSTR(wide.as_ptr()));
                let mut info = SHELLEXECUTEINFOW {
                    cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
                    lpVerb: w!("open"),
                    nShow: SW_SHOWNORMAL.0,
                    ..Default::default()
                };
                if !pidl.is_null() {
                    info.fMask = SEE_MASK_NOASYNC | SEE_MASK_IDLIST;
                    info.lpIDList = pidl as *mut core::ffi::c_void;
                } else {
                    info.fMask = SEE_MASK_NOASYNC;
                    info.lpFile = PCWSTR(wide.as_ptr());
                }
                let _ = ShellExecuteExW(&mut info);
                if !pidl.is_null() {
                    ILFree(Some(pidl));
                }
            }
        });
    }
    #[cfg(not(windows))]
    {
        let _ = normalized;
    }
}

pub fn reveal_path(path: &str) {
    let normalized = normalize_shell_path(path);
    if normalized.is_empty() {
        return;
    }
    #[cfg(windows)]
    {
        std::thread::spawn(move || {
            use windows::core::PCWSTR;
            use windows::Win32::UI::Shell::{ILCreateFromPathW, ILFree, SHOpenFolderAndSelectItems};

            let target = Path::new(&normalized);
            if !target.exists() {
                if let Some(parent) = target.parent().filter(|p| p.exists()) {
                    let parent_s = parent.to_string_lossy().into_owned();
                    let _ = std::process::Command::new("explorer.exe").arg(parent_s).spawn();
                }
                return;
            }

            let _com = ComGuard::apartment();
            let wide = wide_null(&normalized);
            let mut ok = false;
            unsafe {
                let pidl = ILCreateFromPathW(PCWSTR(wide.as_ptr()));
                if !pidl.is_null() {
                    ok = SHOpenFolderAndSelectItems(pidl, None, 0).is_ok();
                    ILFree(Some(pidl));
                }
            }
            if !ok {
                let _ = std::process::Command::new("explorer.exe")
                    .arg(format!("/select,{normalized}"))
                    .spawn();
            }
        });
    }
    #[cfg(not(windows))]
    {
        let _ = normalized;
    }
}

pub fn open_with_dialog(path: &str) {
    if path.is_empty() {
        return;
    }
    #[cfg(windows)]
    {
        use windows::core::PCWSTR;
        use windows::Win32::UI::Shell::{
            SHOpenWithDialog, OAIF_ALLOW_REGISTRATION, OAIF_EXEC, OPENASINFO,
        };

        let _com = ComGuard::apartment();
        let wide = wide_null(path);
        let info = OPENASINFO {
            pcszFile: PCWSTR(wide.as_ptr()),
            pcszClass: PCWSTR::null(),
            oaifInFlags: OAIF_EXEC | OAIF_ALLOW_REGISTRATION,
        };
        unsafe {
            let _ = SHOpenWithDialog(None, &info);
        }
    }
    #[cfg(not(windows))]
    {
        let _ = path;
    }
}

#[cfg(windows)]
fn is_clipboard_sensitive() -> bool {
    use windows::core::w;
    use windows::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
        RegisterClipboardFormatW,
    };

    #[link(name = "kernel32")]
    extern "system" {
        fn GlobalLock(hmem: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
        fn GlobalUnlock(hmem: *mut core::ffi::c_void) -> i32;
        fn GlobalSize(hmem: *mut core::ffi::c_void) -> usize;
    }

    unsafe {
        let exclude_fmt = RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing"));
        if exclude_fmt != 0 && IsClipboardFormatAvailable(exclude_fmt).is_ok() {
            return true;
        }

        let history_fmt = RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory"));
        if history_fmt != 0
            && IsClipboardFormatAvailable(history_fmt).is_ok()
            && OpenClipboard(None).is_ok()
        {
            let mut blocked = false;
            if let Ok(handle) = GetClipboardData(history_fmt) {
                if !handle.0.is_null() && GlobalSize(handle.0) >= std::mem::size_of::<u32>() {
                    let ptr = GlobalLock(handle.0);
                    if !ptr.is_null() {
                        let val = *(ptr as *const u32);
                        blocked = val == 0;
                        let _ = GlobalUnlock(handle.0);
                    }
                }
            }
            let _ = CloseClipboard();
            if blocked {
                return true;
            }
        }
    }
    false
}

pub fn read_clipboard() -> Option<String> {
    #[cfg(windows)]
    if is_clipboard_sensitive() {
        return None;
    }

    for attempt in 0..CLIPBOARD_READ_ATTEMPTS {
        if let Ok(mut clipboard) = arboard::Clipboard::new() {
            if let Ok(text) = clipboard.get_text() {
                return Some(text);
            }
        }
        if attempt + 1 < CLIPBOARD_READ_ATTEMPTS {
            thread::sleep(CLIPBOARD_RETRY_DELAY);
        }
    }
    None
}

pub fn write_clipboard(text: &str) {
    if let Ok(mut clipboard) = arboard::Clipboard::new() {
        let _ = clipboard.set_text(text.to_string());
    }
}

pub fn extract_http_url(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.starts_with("https://") || trimmed.starts_with("http://") {
        let first = trimmed.split_whitespace().next().unwrap_or(trimmed);
        if first.starts_with("http://") || first.starts_with("https://") {
            return Some(first.to_string());
        }
    }
    None
}

/// Filters clipboard URLs for automatic monitoring to avoid nagging on regular web links (M-9).
pub fn extract_downloadable_url(text: &str) -> Option<String> {
    let url = extract_http_url(text)?;
    let no_frag = url.split_once('#').map(|(before, _)| before).unwrap_or(&url);
    let (path_part, query_part) = no_frag.split_once('?').unwrap_or((no_frag, ""));
    let query_lower = query_part.to_ascii_lowercase();
    if query_lower.contains("filename=")
        || query_lower.contains("response-content-disposition=")
        || query_lower.contains("download=1")
    {
        return Some(url);
    }
    let after_scheme = path_part
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(path_part);
    let (_, tail) = after_scheme.rsplit_once('/')?;
    let (_, ext) = tail.rsplit_once('.')?;
    let lower = ext.to_ascii_lowercase();
    if DOWNLOADABLE_EXTENSIONS.contains(&lower.as_str()) {
        Some(url)
    } else {
        None
    }
}

/// Handle for stopping the background clipboard watcher cleanly (L-7).
/// Dropping the handle leaves the watcher running for fire-and-forget callers.
pub struct ClipboardWatcherHandle {
    hwnd: Arc<AtomicIsize>,
    stopped: Arc<AtomicBool>,
    join: Mutex<Option<JoinHandle<()>>>,
}

impl ClipboardWatcherHandle {
    #[allow(dead_code)]
    pub fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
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

pub fn spawn_clipboard_watcher(
    enabled: Arc<AtomicBool>,
    on_url: Arc<dyn Fn(String) + Send + Sync>,
) -> ClipboardWatcherHandle {
    let hwnd = Arc::new(AtomicIsize::new(0));
    let stopped = Arc::new(AtomicBool::new(false));

    #[cfg(windows)]
    let join = {
        let hwnd_ref = Arc::clone(&hwnd);
        let stopped_ref = Arc::clone(&stopped);
        thread::Builder::new()
            .name("mdm-clipboard-watcher".to_string())
            .spawn(move || {
                if let Err(err) = windows_clipboard_loop(enabled, on_url, hwnd_ref, stopped_ref) {
                    eprintln!("clipboard watcher stopped: {err}");
                }
            })
            .ok()
    };

    #[cfg(not(windows))]
    let join = {
        let _ = (enabled, on_url);
        None
    };

    ClipboardWatcherHandle {
        hwnd,
        stopped,
        join: Mutex::new(join),
    }
}

#[cfg(windows)]
fn windows_clipboard_loop(
    enabled: Arc<AtomicBool>,
    on_url: Arc<dyn Fn(String) + Send + Sync>,
    hwnd_slot: Arc<AtomicIsize>,
    stopped: Arc<AtomicBool>,
) -> windows::core::Result<()> {
    use windows::core::w;
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::DataExchange::{
        AddClipboardFormatListener, RemoveClipboardFormatListener,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
        PostQuitMessage, RegisterClassW, TranslateMessage, HWND_MESSAGE, MSG, WINDOW_EX_STYLE,
        WM_CLIPBOARDUPDATE, WM_CLOSE, WM_DESTROY, WNDCLASSW,
    };

    static SENDER: parking_lot::Mutex<Option<mpsc::Sender<()>>> = parking_lot::Mutex::new(None);

    unsafe extern "system" fn wndproc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_CLIPBOARDUPDATE => {
                if let Some(sender) = SENDER.lock().as_ref() {
                    let _ = sender.send(());
                }
                LRESULT(0)
            }
            WM_CLOSE => {
                let _ = unsafe { RemoveClipboardFormatListener(hwnd) };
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

    let (tx, rx) = mpsc::channel();
    *SENDER.lock() = Some(tx);

    let worker = thread::spawn(move || {
        let mut last = String::new();
        while rx.recv().is_ok() {
            if stopped.load(Ordering::SeqCst) {
                break;
            }
            if !enabled.load(Ordering::SeqCst) {
                continue;
            }
            let Some(text) = read_clipboard() else {
                continue;
            };
            if text == last {
                continue;
            }
            last = text.clone();
            if let Some(url) = extract_downloadable_url(&text) {
                on_url(url);
            }
        }
    });

    let result = unsafe {
        let instance = GetModuleHandleW(None)?;
        let class_name = w!("MdmClipboardWatcher");
        let class = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassW(&class);
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class_name,
            w!("MdmClipboardWatcher"),
            Default::default(),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(instance.into()),
            None,
        )?;
        hwnd_slot.store(hwnd.0 as isize, Ordering::SeqCst);
        AddClipboardFormatListener(hwnd)?;
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).into() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        Ok(())
    };

    hwnd_slot.store(0, Ordering::SeqCst);
    *SENDER.lock() = None;
    let _ = worker.join();
    result
}

/// Rollover-safe user idle check using `GetLastInputInfo` + `GetTickCount64`.
pub fn is_user_idle(threshold: Duration) -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::System::SystemInformation::GetTickCount64;
        use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};

        let mut info = LASTINPUTINFO {
            cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
            dwTime: 0,
        };
        unsafe {
            if !GetLastInputInfo(&mut info).as_bool() {
                return false;
            }
            let now32 = GetTickCount64() as u32;
            let elapsed_ms = now32.wrapping_sub(info.dwTime) as u64;
            Duration::from_millis(elapsed_ms) >= threshold
        }
    }
    #[cfg(not(windows))]
    {
        let _ = threshold;
        false
    }
}

pub fn is_fullscreen_or_busy() -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::UI::Shell::{
            SHQueryUserNotificationState, QUNS_BUSY, QUNS_PRESENTATION_MODE,
            QUNS_RUNNING_D3D_FULL_SCREEN,
        };
        unsafe {
            match SHQueryUserNotificationState() {
                Ok(state) => matches!(
                    state,
                    QUNS_BUSY | QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE
                ),
                Err(_) => false,
            }
        }
    }
    #[cfg(not(windows))]
    {
        false
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerActionKind {
    None,
    Sleep,
    Hibernate,
    Lock,
    Shutdown,
}

impl PowerActionKind {
    pub fn parse(action: &str) -> Self {
        match action.trim().to_lowercase().as_str() {
            "sleep" | "uyku" => Self::Sleep,
            "hibernate" | "hazirda_beklet" | "hazirda beklet" | "hazırda beklet" => Self::Hibernate,
            "lock" | "kilit" | "kilitle" => Self::Lock,
            "shutdown" | "kapat" | "bilgisayari kapat" | "bilgisayarı kapat" => Self::Shutdown,
            _ => Self::None,
        }
    }
}

pub fn execute_power_action(action: &str, force: bool) -> io::Result<()> {
    let kind = PowerActionKind::parse(action);
    match kind {
        PowerActionKind::None => Ok(()),
        PowerActionKind::Sleep => suspend_system(false, force),
        PowerActionKind::Hibernate => suspend_system(true, force),
        PowerActionKind::Lock => lock_workstation(),
        PowerActionKind::Shutdown => schedule_shutdown(force),
    }
}

fn suspend_system(hibernate: bool, force: bool) -> io::Result<()> {
    #[cfg(windows)]
    {
        use windows::Win32::System::Power::SetSuspendState;
        if unsafe { SetSuspendState(hibernate, force, false) } {
            return Ok(());
        }
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let hib_flag = if hibernate { "1" } else { "0" };
        let force_flag = if force { "1" } else { "0" };
        let status = std::process::Command::new(system32_exe("rundll32.exe"))
            .creation_flags(CREATE_NO_WINDOW)
            .args([
                "powrprof.dll,SetSuspendState",
                &format!("{hib_flag},{force_flag},0"),
            ])
            .status()?;
        if status.success() {
            Ok(())
        } else {
            Err(io::Error::other(format!(
                "SetSuspendState fallback exited with {status}"
            )))
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (hibernate, force);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "power actions are only supported on Windows",
        ))
    }
}

fn lock_workstation() -> io::Result<()> {
    #[cfg(windows)]
    {
        #[link(name = "user32")]
        extern "system" {
            fn LockWorkStation() -> i32;
        }
        if unsafe { LockWorkStation() } != 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
    #[cfg(not(windows))]
    {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "lock workstation is only supported on Windows",
        ))
    }
}

fn schedule_shutdown(force: bool) -> io::Result<()> {
    #[cfg(windows)]
    {
        let mut cmd = std::process::Command::new(system32_exe("shutdown.exe"));
        cmd.args(["/s", "/t", "60"]);
        if force {
            cmd.arg("/f");
        }
        let status = cmd.status()?;
        if status.success() {
            Ok(())
        } else {
            Err(io::Error::other(format!("shutdown exited with {status}")))
        }
    }
    #[cfg(not(windows))]
    {
        let _ = force;
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "shutdown is only supported on Windows",
        ))
    }
}

pub fn cancel_pending_shutdown() -> io::Result<()> {
    #[cfg(windows)]
    {
        let status = std::process::Command::new(system32_exe("shutdown.exe")).arg("/a").status()?;
        // 1116 = ERROR_NO_SHUTDOWN_IN_PROGRESS
        if status.success() || status.code() == Some(1116) {
            Ok(())
        } else {
            Err(io::Error::other(format!(
                "shutdown /a exited with {status}"
            )))
        }
    }
    #[cfg(not(windows))]
    {
        Ok(())
    }
}

pub fn is_taskbar_light_theme() -> bool {
    #[cfg(windows)]
    {
        let hkcu = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
        let Ok(key) = hkcu.open_subkey_with_flags(PERSONALIZE_SUBKEY, winreg::enums::KEY_READ)
        else {
            return false;
        };
        let val: u32 = key.get_value("SystemUsesLightTheme").unwrap_or(0);
        val != 0
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Handle for stopping the zero-polling taskbar theme watcher.
/// Dropping the handle leaves the watcher running unless `stop()` is called.
#[allow(dead_code)]
pub struct ThemeWatcherHandle {
    stop_event: Arc<AtomicIsize>,
    stopped: Arc<AtomicBool>,
    join: Mutex<Option<JoinHandle<()>>>,
}

#[allow(dead_code)]
impl ThemeWatcherHandle {
    #[allow(dead_code)]
    pub fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }

    pub fn stop(&self) {
        if self.stopped.swap(true, Ordering::SeqCst) {
            return;
        }
        #[cfg(windows)]
        {
            let raw = self.stop_event.load(Ordering::SeqCst);
            if raw != 0 {
                use windows::Win32::Foundation::HANDLE;
                use windows::Win32::System::Threading::SetEvent;
                unsafe {
                    let _ = SetEvent(HANDLE(raw as *mut core::ffi::c_void));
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

pub fn spawn_app_theme_watcher(
    on_change: Arc<dyn Fn(bool) + Send + Sync>,
) -> ThemeWatcherHandle {
    let stop_event = Arc::new(AtomicIsize::new(0));
    let stopped = Arc::new(AtomicBool::new(false));

    #[cfg(windows)]
    let join = {
        let stop_event_ref = Arc::clone(&stop_event);
        let stopped_ref = Arc::clone(&stopped);
        thread::Builder::new()
            .name("mdm-app-theme-watcher".to_string())
            .spawn(move || theme_watcher_loop_key(on_change, stop_event_ref, stopped_ref, "AppsUseLightTheme"))
            .ok()
    };

    #[cfg(not(windows))]
    let join = {
        let _ = on_change;
        None
    };

    ThemeWatcherHandle {
        stop_event,
        stopped,
        join: Mutex::new(join),
    }
}

pub fn spawn_taskbar_theme_watcher(
    on_change: Arc<dyn Fn(bool) + Send + Sync>,
) -> ThemeWatcherHandle {
    let stop_event = Arc::new(AtomicIsize::new(0));
    let stopped = Arc::new(AtomicBool::new(false));

    #[cfg(windows)]
    let join = {
        let stop_event_ref = Arc::clone(&stop_event);
        let stopped_ref = Arc::clone(&stopped);
        thread::Builder::new()
            .name("mdm-theme-watcher".to_string())
            .spawn(move || theme_watcher_loop_key(on_change, stop_event_ref, stopped_ref, "SystemUsesLightTheme"))
            .ok()
    };

    #[cfg(not(windows))]
    let join = {
        let _ = on_change;
        None
    };

    ThemeWatcherHandle {
        stop_event,
        stopped,
        join: Mutex::new(join),
    }
}

#[cfg(windows)]
fn theme_watcher_loop_key(
    on_change: Arc<dyn Fn(bool) + Send + Sync>,
    stop_event_slot: Arc<AtomicIsize>,
    stopped: Arc<AtomicBool>,
    value_name: &str,
) {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, WAIT_EVENT, WAIT_OBJECT_0};
    use windows::Win32::System::Registry::{
        RegCloseKey, RegNotifyChangeKeyValue, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, KEY_NOTIFY,
        REG_NOTIFY_CHANGE_LAST_SET,
    };
    use windows::Win32::System::Threading::{CreateEventW, WaitForMultipleObjects, INFINITE};

    let read_val = || {
        let hkcu = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
        hkcu.open_subkey_with_flags(PERSONALIZE_SUBKEY, winreg::enums::KEY_READ)
            .ok()
            .map(|k| k.get_value::<u32, _>(value_name).unwrap_or(0) != 0)
            .unwrap_or(false)
    };

    let subkey = wide_null(PERSONALIZE_SUBKEY);
    let mut hkey = HKEY::default();
    let open_err = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            None,
            KEY_NOTIFY,
            &mut hkey,
        )
    };
    if open_err != ERROR_SUCCESS {
        return;
    }

    let Ok(stop_event) = (unsafe { CreateEventW(None, true, false, PCWSTR::null()) }) else {
        unsafe {
            let _ = RegCloseKey(hkey);
        }
        return;
    };
    let Ok(change_event) = (unsafe { CreateEventW(None, false, false, PCWSTR::null()) }) else {
        unsafe {
            let _ = CloseHandle(stop_event);
            let _ = RegCloseKey(hkey);
        }
        return;
    };

    stop_event_slot.store(stop_event.0 as isize, Ordering::SeqCst);
    if stopped.load(Ordering::SeqCst) {
        stop_event_slot.store(0, Ordering::SeqCst);
        unsafe {
            let _ = CloseHandle(change_event);
            let _ = CloseHandle(stop_event);
            let _ = RegCloseKey(hkey);
        }
        return;
    }

    let mut last_light = read_val();
    let handles = [stop_event, change_event];

    while !stopped.load(Ordering::SeqCst) {
        let reg_err = unsafe {
            RegNotifyChangeKeyValue(
                hkey,
                false,
                REG_NOTIFY_CHANGE_LAST_SET,
                Some(change_event),
                true,
            )
        };
        if reg_err != ERROR_SUCCESS {
            break;
        }
        let waited = unsafe { WaitForMultipleObjects(&handles, false, INFINITE) };
        if waited == WAIT_OBJECT_0 || stopped.load(Ordering::SeqCst) {
            break;
        }
        if waited == WAIT_EVENT(WAIT_OBJECT_0.0 + 1) {
            let current = read_val();
            if current != last_light {
                last_light = current;
                on_change(current);
            }
        } else {
            break;
        }
    }

    stop_event_slot.store(0, Ordering::SeqCst);
    unsafe {
        let _ = CloseHandle(change_event);
        let _ = CloseHandle(stop_event);
        let _ = RegCloseKey(hkey);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_http_url_accepts_http_and_https() {
        assert_eq!(
            extract_http_url("  https://example.com/page?a=1 extra text "),
            Some("https://example.com/page?a=1".to_string())
        );
        assert_eq!(
            extract_http_url("http://example.com/file"),
            Some("http://example.com/file".to_string())
        );
        assert_eq!(extract_http_url("ftp://example.com/file.zip"), None);
        assert_eq!(extract_http_url("not a url"), None);
    }

    #[test]
    fn extract_downloadable_url_filters_web_pages() {
        assert_eq!(
            extract_downloadable_url("https://cdn.example.com/app-v1.0.zip?token=abc#frag"),
            Some("https://cdn.example.com/app-v1.0.zip?token=abc#frag".to_string())
        );
        assert_eq!(
            extract_downloadable_url("https://cdn.example.com/app-v1.0.zip#frag"),
            Some("https://cdn.example.com/app-v1.0.zip#frag".to_string())
        );
        assert_eq!(
            extract_downloadable_url("https://example.com/ubuntu.ISO"),
            Some("https://example.com/ubuntu.ISO".to_string())
        );
        assert_eq!(
            extract_downloadable_url("https://example.com/video.mp4"),
            Some("https://example.com/video.mp4".to_string())
        );
        assert_eq!(
            extract_downloadable_url("https://example.com/article.html"),
            None
        );
        assert_eq!(extract_downloadable_url("https://example.com/"), None);
        assert_eq!(extract_downloadable_url("https://example.com/foo.bar/"), None);
    }

    #[test]
    fn is_executable_extension_detects_installers_and_scripts() {
        assert!(is_executable_extension(r"C:\Downloads\setup.exe"));
        assert!(is_executable_extension("installer.MSI"));
        assert!(is_executable_extension("script.ps1"));
        assert!(is_executable_extension("run.bat"));
        assert!(is_executable_extension("disk.iso"));
        assert!(!is_executable_extension("archive.zip"));
        assert!(!is_executable_extension("report.pdf"));
        assert!(!is_executable_extension("README"));
    }

    #[test]
    fn startup_approved_is_enabled_matches_windows_flags() {
        assert!(startup_approved_is_enabled(&[0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]));
        assert!(startup_approved_is_enabled(&[0x06, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]));
        assert!(!startup_approved_is_enabled(&[0x03, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8]));
        assert!(startup_approved_is_enabled(&[]));
    }

    #[test]
    fn keep_awake_is_idempotent_and_guard_releases() {
        let k = KeepAwakeController::new();
        k.set_active(true);
        k.set_active(true);
        k.set_active(false);
        assert!(!k.is_active());
        {
            let _g = k.acquire();
            assert!(k.is_active());
        }
        assert!(!k.is_active());
        k.force_clear();
    }

    #[test]
    fn power_action_kind_parses_english_and_turkish() {
        assert_eq!(PowerActionKind::parse("sleep"), PowerActionKind::Sleep);
        assert_eq!(PowerActionKind::parse("Uyku"), PowerActionKind::Sleep);
        assert_eq!(
            PowerActionKind::parse("hazırda beklet"),
            PowerActionKind::Hibernate
        );
        assert_eq!(PowerActionKind::parse("lock"), PowerActionKind::Lock);
        assert_eq!(PowerActionKind::parse("kapat"), PowerActionKind::Shutdown);
        assert_eq!(PowerActionKind::parse("none"), PowerActionKind::None);
    }
}
