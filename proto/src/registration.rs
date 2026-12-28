use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::{
    chromium_origins, is_valid_chromium_id, CHROMIUM_EXTENSION_ID, FIREFOX_EXTENSION_IDS, HOST_NAME,
};

pub const FIREFOX_MANIFEST_NAME: &str = "com.mydownloadmanager.host.json";
pub const CHROMIUM_MANIFEST_NAME: &str = "com.mydownloadmanager.host.chromium.json";

pub const FIREFOX_REG_SUBKEY: &str =
    r"Software\Mozilla\NativeMessagingHosts\com.mydownloadmanager.host";

pub const FIREFOX_REG_SUBKEYS: &[&str] = &[
    r"Software\Mozilla\NativeMessagingHosts\com.mydownloadmanager.host",
    r"Software\LibreWolf\NativeMessagingHosts\com.mydownloadmanager.host",
    r"Software\Waterfox\NativeMessagingHosts\com.mydownloadmanager.host",
];

pub const CHROMIUM_REG_SUBKEYS: &[&str] = &[
    r"Software\Google\Chrome\NativeMessagingHosts\com.mydownloadmanager.host",
    r"Software\Chromium\NativeMessagingHosts\com.mydownloadmanager.host",
    r"Software\Microsoft\Edge\NativeMessagingHosts\com.mydownloadmanager.host",
    r"Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\com.mydownloadmanager.host",
    r"Software\BraveSoftware\Brave-Browser-Beta\NativeMessagingHosts\com.mydownloadmanager.host",
    r"Software\BraveSoftware\Brave-Browser-Nightly\NativeMessagingHosts\com.mydownloadmanager.host",
    r"Software\Vivaldi\NativeMessagingHosts\com.mydownloadmanager.host",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserRegistrationStatus {
    pub name: &'static str,
    pub family: &'static str, // "gecko" | "chromium"
    pub installed: bool,
    pub registered: bool,
    pub host_exists: bool,
    pub manifest_path: Option<String>,
}

#[derive(Serialize)]
struct FirefoxManifest<'a> {
    name: &'a str,
    description: &'a str,
    path: String,
    #[serde(rename = "type")]
    host_type: &'a str,
    allowed_extensions: &'a [&'a str],
}

#[derive(Serialize)]
struct ChromiumManifest<'a> {
    name: &'a str,
    description: &'a str,
    path: String,
    #[serde(rename = "type")]
    host_type: &'a str,
    allowed_origins: Vec<String>,
}

fn clean_display_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    raw.strip_prefix(r"\\?\").unwrap_or(&raw).to_string()
}

pub fn firefox_manifest_json(host_exe: &Path) -> String {
    let manifest = FirefoxManifest {
        name: HOST_NAME,
        description: "Downlark native messaging host",
        path: clean_display_path(host_exe),
        host_type: "stdio",
        allowed_extensions: FIREFOX_EXTENSION_IDS,
    };
    serde_json::to_string_pretty(&manifest).expect("manifest serialization cannot fail")
}

pub fn chromium_manifest_json(host_exe: &Path) -> String {
    chromium_manifest_json_with_ids(host_exe, &[])
}

pub fn chromium_manifest_json_with_ids(host_exe: &Path, extra_ids: &[String]) -> String {
    let manifest = ChromiumManifest {
        name: HOST_NAME,
        description: "Downlark native messaging host",
        path: clean_display_path(host_exe),
        host_type: "stdio",
        allowed_origins: chromium_origins(extra_ids),
    };
    serde_json::to_string_pretty(&manifest).expect("manifest serialization cannot fail")
}

pub fn firefox_manifest_path(data_dir: &Path) -> PathBuf {
    data_dir.join(FIREFOX_MANIFEST_NAME)
}

pub fn chromium_manifest_path(data_dir: &Path) -> PathBuf {
    data_dir.join(CHROMIUM_MANIFEST_NAME)
}

/// Extra Chromium extension IDs the app wrote into the manifest in `manifest_dir`.
/// The native host reads them back so its own caller check agrees with the browser's.
/// Invalid origins are ignored; a missing or broken manifest yields no extra IDs.
pub fn extra_chromium_ids_in(manifest_dir: &Path) -> Vec<String> {
    let Ok(text) = fs::read_to_string(chromium_manifest_path(manifest_dir)) else {
        return Vec::new();
    };
    let Ok(manifest) = serde_json::from_str::<serde_json::Value>(&text) else {
        return Vec::new();
    };
    manifest["allowed_origins"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|origin| origin.as_str())
        .filter_map(|origin| {
            origin
                .strip_prefix("chrome-extension://")?
                .strip_suffix('/')
        })
        .filter(|id| is_valid_chromium_id(id) && *id != CHROMIUM_EXTENSION_ID)
        .map(String::from)
        .collect()
}

/// Writes UTF-8 (without BOM) only when the existing file differs or does not exist.
/// Returns `Ok(true)` if written, `Ok(false)` if unchanged.
pub fn write_if_changed(path: &Path, content: &str) -> io::Result<bool> {
    let target_bytes = content.as_bytes();
    if let Ok(existing) = fs::read(path) {
        if existing == target_bytes {
            return Ok(false);
        }
    }

    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let tmp_name = match path.file_name().and_then(|n| n.to_str()) {
        Some(name) => format!(".{name}.{}.tmp", std::process::id()),
        None => format!(".manifest.{}.tmp", std::process::id()),
    };
    let tmp_path = path.with_file_name(tmp_name);
    fs::write(&tmp_path, target_bytes)?;
    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    Ok(true)
}

pub fn ensure_registered(host_exe: &Path, manifest_dir: &Path) -> io::Result<()> {
    ensure_registered_with_ids(host_exe, manifest_dir, &[])
}

pub fn ensure_registered_with_ids(
    host_exe: &Path,
    manifest_dir: &Path,
    extra_chromium_ids: &[String],
) -> io::Result<()> {
    let ff_manifest = firefox_manifest_path(manifest_dir);
    let cr_manifest = chromium_manifest_path(manifest_dir);

    write_if_changed(&ff_manifest, &firefox_manifest_json(host_exe))?;
    write_if_changed(
        &cr_manifest,
        &chromium_manifest_json_with_ids(host_exe, extra_chromium_ids),
    )?;

    #[cfg(windows)]
    {
        register_windows_keys(&ff_manifest, &cr_manifest)?;
    }
    Ok(())
}

pub fn unregister(manifest_dir: &Path) -> io::Result<()> {
    unregister_with_legacy(manifest_dir, &[])
}

pub fn unregister_with_legacy(manifest_dir: &Path, legacy_dirs: &[&Path]) -> io::Result<()> {
    let mut dirs_to_clean = vec![manifest_dir];
    for d in legacy_dirs {
        if !dirs_to_clean.contains(d) {
            dirs_to_clean.push(d);
        }
    }

    for dir in dirs_to_clean {
        let ff_manifest = firefox_manifest_path(dir);
        let cr_manifest = chromium_manifest_path(dir);

        #[cfg(windows)]
        {
            unregister_windows_keys(&ff_manifest, &cr_manifest)?;
        }

        for path in [ff_manifest, cr_manifest] {
            match fs::remove_file(&path) {
                Ok(()) => {}
                Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                Err(err) => return Err(err),
            }
        }
    }
    Ok(())
}

pub fn detect_browsers_and_status(manifest_dir: &Path) -> Vec<BrowserRegistrationStatus> {
    #[cfg(windows)]
    {
        use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ};
        use winreg::RegKey;

        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);

        let local = std::env::var("LOCALAPPDATA").unwrap_or_default();
        let pf = std::env::var("ProgramFiles").unwrap_or_default();
        let pf86 = std::env::var("ProgramFiles(x86)").unwrap_or_default();

        let exists_any = |paths: &[PathBuf]| paths.iter().any(|p| p.exists());
        let expected_ff = normalize_win_path(&clean_display_path(&firefox_manifest_path(manifest_dir)));
        let expected_cr = normalize_win_path(&clean_display_path(&chromium_manifest_path(manifest_dir)));

        let specs: &[(&str, &str, &str, &[&str])] = &[
            (
                "Firefox / Zen / Floorp",
                "gecko",
                r"Software\Mozilla\NativeMessagingHosts\com.mydownloadmanager.host",
                &[
                    r"Mozilla Firefox\firefox.exe",
                    r"Zen Browser\zen.exe",
                    r"Ablaze Floorp\floorp.exe",
                ],
            ),
            (
                "LibreWolf",
                "gecko",
                r"Software\LibreWolf\NativeMessagingHosts\com.mydownloadmanager.host",
                &[r"LibreWolf\librewolf.exe"],
            ),
            (
                "Waterfox",
                "gecko",
                r"Software\Waterfox\NativeMessagingHosts\com.mydownloadmanager.host",
                &[r"Waterfox\waterfox.exe"],
            ),
            (
                "Google Chrome",
                "chromium",
                r"Software\Google\Chrome\NativeMessagingHosts\com.mydownloadmanager.host",
                &[r"Google\Chrome\Application\chrome.exe"],
            ),
            (
                "Microsoft Edge",
                "chromium",
                r"Software\Microsoft\Edge\NativeMessagingHosts\com.mydownloadmanager.host",
                &[r"Microsoft\Edge\Application\msedge.exe"],
            ),
            (
                "Brave",
                "chromium",
                r"Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\com.mydownloadmanager.host",
                &[r"BraveSoftware\Brave-Browser\Application\brave.exe"],
            ),
            (
                "Vivaldi",
                "chromium",
                r"Software\Vivaldi\NativeMessagingHosts\com.mydownloadmanager.host",
                &[r"Vivaldi\Application\vivaldi.exe"],
            ),
            (
                "Chromium",
                "chromium",
                r"Software\Chromium\NativeMessagingHosts\com.mydownloadmanager.host",
                &[r"Chromium\Application\chrome.exe"],
            ),
        ];

        specs
            .iter()
            .map(|(name, family, subkey, rel_exes)| {
                let mut candidates = Vec::new();
                for rel in *rel_exes {
                    if !pf.is_empty() {
                        candidates.push(Path::new(&pf).join(rel));
                    }
                    if !pf86.is_empty() {
                        candidates.push(Path::new(&pf86).join(rel));
                    }
                    if !local.is_empty() {
                        candidates.push(Path::new(&local).join(rel));
                    }
                }
                let reg_installed = hkcu
                    .open_subkey_with_flags(
                        subkey.split(r"\NativeMessagingHosts").next().unwrap_or(subkey),
                        KEY_READ,
                    )
                    .is_ok()
                    || hklm
                        .open_subkey_with_flags(
                            subkey.split(r"\NativeMessagingHosts").next().unwrap_or(subkey),
                            KEY_READ,
                        )
                        .is_ok();
                let installed = exists_any(&candidates) || reg_installed;
                let manifest_path = hkcu
                    .open_subkey_with_flags(subkey, KEY_READ)
                    .ok()
                    .and_then(|k| k.get_value::<String, _>("").ok());
                let expected = if *family == "gecko" {
                    &expected_ff
                } else {
                    &expected_cr
                };
                let (registered, host_exists) = match manifest_path.as_deref() {
                    Some(mp) => {
                        let norm = normalize_win_path(mp);
                        let matches_dir = norm == *expected || Path::new(mp).is_file();
                        let host_ok = fs::read_to_string(mp)
                            .ok()
                            .and_then(|txt| serde_json::from_str::<serde_json::Value>(&txt).ok())
                            .and_then(|v| v.get("path").and_then(|p| p.as_str()).map(String::from))
                            .is_some_and(|p| Path::new(&p).is_file());
                        (matches_dir, host_ok)
                    }
                    None => (false, false),
                };

                BrowserRegistrationStatus {
                    name,
                    family,
                    installed,
                    registered,
                    host_exists,
                    manifest_path,
                }
            })
            .collect()
    }
    #[cfg(not(windows))]
    {
        let _ = manifest_dir;
        Vec::new()
    }
}

#[cfg(windows)]
fn register_windows_keys(ff_manifest: &Path, cr_manifest: &Path) -> io::Result<()> {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let ff_value = clean_display_path(ff_manifest);
    let cr_value = clean_display_path(cr_manifest);

    for subkey in FIREFOX_REG_SUBKEYS {
        set_default_if_changed(&hkcu, subkey, &ff_value)?;
    }
    for subkey in CHROMIUM_REG_SUBKEYS {
        set_default_if_changed(&hkcu, subkey, &cr_value)?;
    }
    Ok(())
}

#[cfg(windows)]
fn set_default_if_changed(hkcu: &winreg::RegKey, subkey: &str, value: &str) -> io::Result<()> {
    let (key, _) = hkcu.create_subkey(subkey)?;
    let existing: Result<String, _> = key.get_value("");
    if existing.ok().as_deref() == Some(value) {
        return Ok(());
    }
    key.set_value("", &value)
}

#[cfg(windows)]
fn unregister_windows_keys(ff_manifest: &Path, cr_manifest: &Path) -> io::Result<()> {
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ};
    use winreg::RegKey;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let ff_expected = normalize_win_path(&clean_display_path(ff_manifest));
    let cr_expected = normalize_win_path(&clean_display_path(cr_manifest));

    for subkey in FIREFOX_REG_SUBKEYS {
        delete_subkey_if_matches(&hkcu, subkey, &ff_expected, KEY_READ)?;
    }
    for subkey in CHROMIUM_REG_SUBKEYS {
        delete_subkey_if_matches(&hkcu, subkey, &cr_expected, KEY_READ)?;
    }
    Ok(())
}

#[cfg(windows)]
fn delete_subkey_if_matches(
    hkcu: &winreg::RegKey,
    subkey: &str,
    expected_norm: &str,
    flags: u32,
) -> io::Result<()> {
    let key = match hkcu.open_subkey_with_flags(subkey, flags) {
        Ok(k) => k,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err),
    };
    let current: String = match key.get_value("") {
        Ok(v) => v,
        Err(_) => return Ok(()),
    };
    drop(key);
    if normalize_win_path(&current) == expected_norm {
        match hkcu.delete_subkey(subkey) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
    }
    Ok(())
}

#[cfg(windows)]
fn normalize_win_path(p: &str) -> String {
    p.trim()
        .trim_matches('"')
        .replace('/', "\\")
        .to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = env::temp_dir().join(format!("mdm_proto_reg_{label}_{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn write_if_changed_is_idempotent_and_bom_free() {
        let dir = unique_temp_dir("write");
        let path = dir.join("nested").join("host.json");
        let content = "{\"ok\":true}\n";

        assert!(write_if_changed(&path, content).unwrap());
        let bytes = fs::read(&path).unwrap();
        assert!(!bytes.starts_with(&[0xEF, 0xBB, 0xBF]));
        assert_eq!(bytes, content.as_bytes());

        assert!(!write_if_changed(&path, content).unwrap());
        assert!(write_if_changed(&path, "{\"ok\":false}\n").unwrap());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn manifests_contain_expected_ids_without_verbatim_prefix() {
        let host = Path::new(r"\\?\C:\Programs\MyDownloadManager\mdm-native-host.exe");
        let ff: serde_json::Value = serde_json::from_str(&firefox_manifest_json(host)).unwrap();
        assert_eq!(ff["name"], HOST_NAME);
        assert_eq!(
            ff["path"],
            r"C:\Programs\MyDownloadManager\mdm-native-host.exe"
        );
        assert_eq!(ff["allowed_extensions"][0], FIREFOX_EXTENSION_IDS[0]);
        assert!(ff["allowed_extensions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "my-download-manager@local"));
        assert!(ff.get("allowed_origins").is_none());

        let extra = vec!["abcdefghijklmnopabcdefghijklmnop".to_string()];
        let cr: serde_json::Value =
            serde_json::from_str(&chromium_manifest_json_with_ids(host, &extra)).unwrap();
        assert_eq!(cr["name"], HOST_NAME);
        assert_eq!(cr["allowed_origins"].as_array().unwrap().len(), 2);
        assert!(cr.get("allowed_extensions").is_none());
    }

    #[test]
    fn extra_ids_in_manifest_let_their_extension_call_the_host() {
        let dir = unique_temp_dir("extra");
        assert!(extra_chromium_ids_in(&dir).is_empty());

        let id = "abcdefghijklmnopabcdefghijklmnop".to_string();
        let caller = [format!("chrome-extension://{id}/")];
        let host = Path::new(r"C:\Programs\MyDownloadManager\mdm-native-host.exe");
        let path = chromium_manifest_path(&dir);

        write_if_changed(&path, &chromium_manifest_json(host)).unwrap();
        let none = extra_chromium_ids_in(&dir);
        assert!(none.is_empty());
        assert!(!crate::caller_allowed_with_ids(&caller, &none));

        let json = chromium_manifest_json_with_ids(host, std::slice::from_ref(&id));
        write_if_changed(&path, &json).unwrap();
        let extra = extra_chromium_ids_in(&dir);
        assert_eq!(extra, vec![id]);
        assert!(crate::caller_allowed_with_ids(&caller, &extra));

        write_if_changed(
            &path,
            r#"{"allowed_origins":["chrome-extension://*/","https://example.com/",7]}"#,
        )
        .unwrap();
        assert!(extra_chromium_ids_in(&dir).is_empty());
        write_if_changed(&path, "not json").unwrap();
        assert!(extra_chromium_ids_in(&dir).is_empty());

        let _ = fs::remove_dir_all(&dir);
    }
}
