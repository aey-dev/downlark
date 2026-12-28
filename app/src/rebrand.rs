//! Keeps the Windows-facing traces of an installed copy in step with the running version.
//! The in-app updater swaps only the binaries, so shortcuts, the Installed Apps entry, the
//! toast identity, and the uninstaller written by an older `install-app.ps1` are renewed here.

use std::io;
use std::path::{Path, PathBuf};

use windows::core::{Interface, GUID, PCWSTR};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IPersistFile,
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, STGM_READ,
};
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_Programs, IShellLinkW, SHChangeNotify, SHGetKnownFolderPath,
    ShellLink, KF_FLAG_DEFAULT, SHCNE_ASSOCCHANGED, SHCNF_IDLIST,
};
use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WRITE};
use winreg::RegKey;

use crate::platform::{log_info, log_warn, wide_null, APP_AUMID};

const APP_NAME: &str = "Downlark";
const PUBLISHER: &str = "Downlark Contributors";
const SHORTCUT: &str = "Downlark.lnk";
const LEGACY_SHORTCUT: &str = "My Download Manager.lnk";
const LEGACY_AUMID: &str = "MyDownloadManager.App";
/// Installed Apps entries: one written by `Downlark-Setup-x64.exe`, one by `install-app.ps1`.
const UNINSTALL_SUBKEYS: [&str; 2] = [
    r"Software\Microsoft\Windows\CurrentVersion\Uninstall\MyDownloadManager_is1",
    r"Software\Microsoft\Windows\CurrentVersion\Uninstall\MyDownloadManager",
];
const AUMID_ROOT: &str = r"Software\Classes\AppUserModelId";
const UNINSTALLER: &[u8] = include_bytes!("../../scripts/uninstall-app.ps1");
const ICON: &[u8] = include_bytes!("../icons/app.ico");

/// Runs on its own thread: COM needs an apartment and startup must not wait for disk I/O.
pub fn spawn_refresh() {
    let spawned = std::thread::Builder::new()
        .name("mdm-rebrand".into())
        .spawn(|| match refresh(crate::APP_VERSION) {
            Ok(true) => log_info("rebrand", "Windows registration renewed"),
            Ok(false) => {}
            Err(err) => log_warn("rebrand", format!("renewal failed, will retry: {err}")),
        });
    if let Err(err) = spawned {
        log_warn("rebrand", format!("thread failed: {err}"));
    }
}

fn refresh(version: &str) -> io::Result<bool> {
    let exe = std::env::current_exe()?;
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let stale = UNINSTALL_SUBKEYS
        .iter()
        .filter_map(|subkey| hkcu.open_subkey_with_flags(subkey, KEY_READ | KEY_WRITE).ok())
        .find(|entry| needs_refresh(entry, &exe, version));
    let Some(entry) = stale else {
        return Ok(false);
    };

    {
        let _com = ComGuard::new()?;
        for folder in [FOLDERID_Desktop, FOLDERID_Programs] {
            // One unreadable shortcut must not hold back the rest; the next version tries again.
            if let Err(err) = known_folder(&folder).and_then(|dir| rename_shortcut(&dir, &exe)) {
                log_warn("rebrand", format!("shortcut not renamed: {err}"));
            }
        }
    }
    if let Some(dir) = exe.parent() {
        std::fs::write(dir.join("uninstall-app.ps1"), UNINSTALLER)?;
        refresh_icon_file(dir)?;
    }
    let (aumids, _) = hkcu.create_subkey(AUMID_ROOT)?;
    refresh_aumid(&aumids)?;
    // Written last: an interrupted run is repeated on the next start.
    write_entry(&entry, version)?;
    // Explorer keeps showing the cached icon of the replaced executable until told otherwise.
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
    Ok(true)
}

/// Early installers left an `app.ico` next to the executable; current ones do not add it.
fn refresh_icon_file(dir: &Path) -> io::Result<()> {
    let icon = dir.join("app.ico");
    if icon.is_file() {
        std::fs::write(icon, ICON)?;
    }
    Ok(())
}

/// True only for the installed copy itself, never for a dev build or a second folder.
fn needs_refresh(entry: &RegKey, exe: &Path, version: &str) -> bool {
    let value = |name: &str| entry.get_value::<String, _>(name).unwrap_or_default();
    let location = value("InstallLocation");
    let is_this_copy = exe
        .parent()
        .is_some_and(|dir| same_path(dir, Path::new(location.trim_end_matches('\\'))));
    is_this_copy && (value("DisplayName") != APP_NAME || value("DisplayVersion") != version)
}

fn write_entry(entry: &RegKey, version: &str) -> io::Result<()> {
    entry.set_value("Publisher", &PUBLISHER)?;
    entry.set_value("DisplayName", &APP_NAME)?;
    entry.set_value("DisplayVersion", &version)
}

fn refresh_aumid(aumids: &RegKey) -> io::Result<()> {
    let (key, _) = aumids.create_subkey(APP_AUMID)?;
    key.set_value("DisplayName", &APP_NAME)?;
    match aumids.delete_subkey_all(LEGACY_AUMID) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => Err(err),
        _ => Ok(()),
    }
}

/// Renames the old shortcut if it opens this copy. A shortcut the user deleted stays deleted.
fn rename_shortcut(folder: &Path, exe: &Path) -> io::Result<()> {
    let legacy = folder.join(LEGACY_SHORTCUT);
    if !legacy.is_file() {
        return Ok(());
    }
    let link = load_shortcut(&legacy)?;
    if !same_path(&shortcut_target(&link)?, exe) {
        return Ok(());
    }
    let renamed = folder.join(SHORTCUT);
    if !renamed.exists() {
        save_shortcut(&link, &renamed)?;
    }
    std::fs::remove_file(&legacy)
}

fn load_shortcut(path: &Path) -> io::Result<IShellLinkW> {
    let wide = wide_null(&path.to_string_lossy());
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.cast::<IPersistFile>()?.Load(PCWSTR(wide.as_ptr()), STGM_READ)?;
        Ok(link)
    }
}

fn shortcut_target(link: &IShellLinkW) -> io::Result<PathBuf> {
    let mut buf = [0u16; 1024];
    unsafe { link.GetPath(&mut buf, std::ptr::null_mut(), 0)? };
    let len = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    Ok(PathBuf::from(String::from_utf16_lossy(&buf[..len])))
}

fn save_shortcut(link: &IShellLinkW, path: &Path) -> io::Result<()> {
    let name = wide_null(APP_NAME);
    let wide = wide_null(&path.to_string_lossy());
    unsafe {
        link.SetDescription(PCWSTR(name.as_ptr()))?;
        link.cast::<IPersistFile>()?.Save(PCWSTR(wide.as_ptr()), true)?;
    }
    Ok(())
}

fn known_folder(id: &GUID) -> io::Result<PathBuf> {
    unsafe {
        let raw = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None)?;
        let path = String::from_utf16_lossy(raw.as_wide());
        CoTaskMemFree(Some(raw.0 as *const _));
        Ok(PathBuf::from(path))
    }
}

/// Windows may hand back the long form of an 8.3 path (`RUNNER~1`), so existing paths are
/// resolved before the comparison.
fn same_path(a: &Path, b: &Path) -> bool {
    let key = |path: &Path| {
        let full = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        full.to_string_lossy().to_lowercase()
    };
    key(a) == key(b)
}

struct ComGuard;

impl ComGuard {
    fn new() -> io::Result<Self> {
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
        Ok(Self)
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_shortcut(path: &Path, target: &Path) {
        let wide = wide_null(&target.to_string_lossy());
        unsafe {
            let link: IShellLinkW =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            link.SetPath(PCWSTR(wide.as_ptr())).unwrap();
            save_shortcut(&link, path).unwrap();
        }
    }

    #[test]
    fn renames_only_a_shortcut_to_this_copy() {
        let _com = ComGuard::new().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("my-download-manager.exe");
        let other = dir.path().join("other.exe");
        std::fs::write(&exe, b"x").unwrap();
        std::fs::write(&other, b"x").unwrap();
        let (old, new) = (dir.path().join(LEGACY_SHORTCUT), dir.path().join(SHORTCUT));

        rename_shortcut(dir.path(), &exe).unwrap();
        assert!(!new.exists(), "a deleted shortcut must not come back");

        make_shortcut(&old, &other);
        rename_shortcut(dir.path(), &exe).unwrap();
        assert!(old.exists() && !new.exists());

        make_shortcut(&old, &exe);
        rename_shortcut(dir.path(), &exe).unwrap();
        assert!(!old.exists());
        let target = shortcut_target(&load_shortcut(&new).unwrap()).unwrap();
        assert_eq!(target.file_name(), exe.file_name());
    }

    #[test]
    fn icon_file_is_replaced_but_never_added() {
        let dir = tempfile::tempdir().unwrap();
        let icon = dir.path().join("app.ico");
        refresh_icon_file(dir.path()).unwrap();
        assert!(!icon.exists());
        std::fs::write(&icon, b"old").unwrap();
        refresh_icon_file(dir.path()).unwrap();
        assert_eq!(std::fs::read(&icon).unwrap(), ICON);
    }

    #[test]
    fn registry_is_renewed_once_and_only_for_the_installed_copy() {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let root_path = format!(r"Software\DownlarkTest-{}", std::process::id());
        let (root, _) = hkcu.create_subkey(&root_path).unwrap();
        root.set_value("InstallLocation", &r"C:\Apps\MDM").unwrap();
        root.set_value("DisplayName", &"My Download Manager").unwrap();
        root.set_value("DisplayVersion", &"0.3.6").unwrap();
        root.create_subkey(LEGACY_AUMID).unwrap();
        let exe = Path::new(r"c:\apps\mdm\my-download-manager.exe");

        let before = needs_refresh(&root, exe, "0.4.0");
        let elsewhere = needs_refresh(&root, Path::new(r"C:\dev\app.exe"), "0.4.0");
        refresh_aumid(&root).unwrap();
        refresh_aumid(&root).unwrap();
        write_entry(&root, "0.4.0").unwrap();
        let after = needs_refresh(&root, exe, "0.4.0");
        let next_update = needs_refresh(&root, exe, "0.4.1");
        let legacy_left = root.open_subkey(LEGACY_AUMID).is_ok();
        let toast_name: String =
            root.open_subkey(APP_AUMID).unwrap().get_value("DisplayName").unwrap();
        hkcu.delete_subkey_all(&root_path).unwrap();

        assert!(before && !elsewhere && !after && next_update);
        assert!(!legacy_left);
        assert_eq!(toast_name, APP_NAME);
    }
}
