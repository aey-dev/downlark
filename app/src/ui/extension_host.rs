//! Everything the extension page does to the machine, behind a trait so tests
//! never reach the registry, the manifest folder or a browser.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;

use mdm_proto::registration::{self, BrowserRegistrationStatus};

use crate::updater::ReleaseInfo;

pub type Prepare = Pin<Box<dyn Future<Output = Result<PathBuf, String>> + Send>>;

/// All methods except [`BrowserHost::portable`] may block.
pub trait BrowserHost: Send + Sync {
    fn portable(&self) -> bool;
    fn host_exe(&self) -> Option<PathBuf>;
    fn detect(&self) -> Vec<BrowserRegistrationStatus>;
    /// Whether the (Firefox, Chromium) manifests are the ones `host` needs.
    fn manifests_current(&self, host: &Path, extra_ids: &[String]) -> (bool, bool);
    fn register(&self, host: &Path, extra_ids: &[String]) -> Result<(), String>;
    fn unregister(&self) -> Result<(), String>;
    fn manifest_dir(&self) -> PathBuf;
    fn extension_dir(&self) -> PathBuf;
    /// Puts the Firefox `.xpi` or the Chromium folder in place.
    fn prepare(&self, gecko: bool, release: Option<ReleaseInfo>, proxy: String) -> Prepare;
    /// Whether [`BrowserHost::open_in_firefox`] can reach Firefox itself.
    fn has_firefox(&self) -> bool;
    fn open_in_firefox(&self, xpi: &Path) -> Result<(), String>;
    fn open_folder(&self, path: &Path);
    fn autostart_enabled(&self) -> bool;
    fn set_autostart(&self, on: bool);
    /// Rewrites registrations that already exist with the new extension ids.
    /// Returns at once.
    fn renew_manifest(&self, extra_ids: Vec<String>);
}

pub struct RealHost;

impl BrowserHost for RealHost {
    fn portable(&self) -> bool {
        mdm_proto::portable::is_portable()
    }

    fn host_exe(&self) -> Option<PathBuf> {
        crate::find_sibling_native_host()
    }

    fn detect(&self) -> Vec<BrowserRegistrationStatus> {
        registration::detect_browsers_and_status(&crate::manifest_dir())
    }

    fn manifests_current(&self, host: &Path, extra_ids: &[String]) -> (bool, bool) {
        let dir = crate::manifest_dir();
        let is = |path: PathBuf, want: String| {
            std::fs::read_to_string(path).is_ok_and(|have| have == want)
        };
        (
            is(
                registration::firefox_manifest_path(&dir),
                registration::firefox_manifest_json(host),
            ),
            is(
                registration::chromium_manifest_path(&dir),
                registration::chromium_manifest_json_with_ids(host, extra_ids),
            ),
        )
    }

    fn register(&self, host: &Path, extra_ids: &[String]) -> Result<(), String> {
        let dir = crate::manifest_dir();
        registration::ensure_registered_with_ids(host, &dir, extra_ids).map_err(|e| e.to_string())
    }

    fn unregister(&self) -> Result<(), String> {
        let legacy = crate::legacy_manifest_dir();
        registration::unregister_with_legacy(&crate::manifest_dir(), &[&legacy])
            .map_err(|e| e.to_string())
    }

    fn manifest_dir(&self) -> PathBuf {
        crate::manifest_dir()
    }

    fn extension_dir(&self) -> PathBuf {
        crate::data_dir().join("extension")
    }

    fn prepare(&self, gecko: bool, release: Option<ReleaseInfo>, proxy: String) -> Prepare {
        Box::pin(async move {
            if gecko {
                crate::updater::prepare_firefox_xpi(release.as_ref(), &proxy).await
            } else {
                crate::updater::prepare_chromium_extension_dir(release.as_ref(), &proxy).await
            }
        })
    }

    fn has_firefox(&self) -> bool {
        crate::updater::find_firefox_exe().is_some()
    }

    fn open_in_firefox(&self, xpi: &Path) -> Result<(), String> {
        crate::updater::launch_xpi_in_firefox(xpi)
    }

    fn open_folder(&self, path: &Path) {
        crate::platform::open_path(&path.to_string_lossy());
    }

    fn autostart_enabled(&self) -> bool {
        crate::platform::is_autostart_enabled()
    }

    fn set_autostart(&self, on: bool) {
        crate::platform::apply_autostart(on);
    }

    fn renew_manifest(&self, extra_ids: Vec<String>) {
        std::thread::spawn(move || {
            let dir = crate::manifest_dir();
            if !registration::chromium_manifest_path(&dir).is_file() {
                return;
            }
            let Some(host) = crate::find_sibling_native_host() else {
                return;
            };
            if let Err(err) = registration::ensure_registered_with_ids(&host, &dir, &extra_ids) {
                crate::platform::log_warn("native-host", format!("manifest not renewed: {err}"));
            }
        });
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item {
    HostFile,
    FirefoxManifest,
    ChromiumManifest,
    /// The registry entry of a browser, by its detected name.
    Registry(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Ok,
    Fixed,
    Broken,
}

#[derive(Debug, Clone, Default)]
pub struct Report {
    pub items: Vec<(Item, Outcome)>,
    /// What the registration itself answered when it failed.
    pub error: Option<String>,
}

impl Report {
    pub fn all_good(&self) -> bool {
        self.items.iter().all(|(_, o)| *o != Outcome::Broken)
    }
}

fn inspect(host: &dyn BrowserHost, exe: Option<&Path>, extra_ids: &[String]) -> Vec<(Item, bool)> {
    let (firefox, chromium) = exe.map_or((false, false), |exe| {
        host.manifests_current(exe, extra_ids)
    });
    let mut items = vec![
        (Item::HostFile, exe.is_some()),
        (Item::FirefoxManifest, firefox),
        (Item::ChromiumManifest, chromium),
    ];
    items.extend(
        host.detect()
            .iter()
            .filter(|b| b.installed)
            .map(|b| (Item::Registry(b.name), b.registered && b.host_exists)),
    );
    items
}

/// Checks the helper program, both manifests and each installed browser's
/// registry entry. With `write`, registers again when something is wrong.
pub fn check_and_repair(host: &dyn BrowserHost, extra_ids: &[String], write: bool) -> Report {
    let exe = host.host_exe();
    let before = inspect(host, exe.as_deref(), extra_ids);
    let mut error = None;
    let mut after = None;
    if let Some(exe) = exe.as_deref() {
        if write && before.iter().any(|(_, ok)| !ok) {
            error = host.register(exe, extra_ids).err();
            after = Some(inspect(host, Some(exe), extra_ids));
        }
    }
    let items = before
        .iter()
        .map(|&(item, was_ok)| {
            let now_ok = after.as_ref().map_or(was_ok, |after| {
                after.iter().any(|&(i, ok)| i == item && ok)
            });
            let outcome = match (was_ok, now_ok) {
                (true, true) => Outcome::Ok,
                (false, true) => Outcome::Fixed,
                (_, false) => Outcome::Broken,
            };
            (item, outcome)
        })
        .collect();
    Report { items, error }
}

#[cfg(test)]
pub(super) mod fake {
    use std::sync::atomic::{AtomicBool, Ordering};

    use parking_lot::Mutex;

    use super::*;

    /// A machine that exists only in memory. `calls` lists what would have
    /// changed or opened something.
    #[derive(Default)]
    pub struct FakeHost {
        pub portable: AtomicBool,
        pub no_host_file: AtomicBool,
        pub registered: AtomicBool,
        pub register_fails: AtomicBool,
        pub no_browsers: AtomicBool,
        pub autostart: AtomicBool,
        pub calls: Mutex<Vec<String>>,
    }

    impl BrowserHost for FakeHost {
        fn portable(&self) -> bool {
            self.portable.load(Ordering::SeqCst)
        }
        fn host_exe(&self) -> Option<PathBuf> {
            (!self.no_host_file.load(Ordering::SeqCst)).then(|| "app/helper.exe".into())
        }
        fn detect(&self) -> Vec<BrowserRegistrationStatus> {
            let ok = self.registered.load(Ordering::SeqCst);
            let present = !self.no_browsers.load(Ordering::SeqCst);
            [
                ("Firefox / Zen / Floorp", "gecko", present),
                ("Google Chrome", "chromium", present),
                ("Vivaldi", "chromium", false),
            ]
            .into_iter()
            .map(|(name, family, installed)| BrowserRegistrationStatus {
                name,
                family,
                installed,
                registered: ok,
                host_exists: ok,
                manifest_path: ok.then(|| "manifests/host.json".into()),
            })
            .collect()
        }
        fn manifests_current(&self, _: &Path, _: &[String]) -> (bool, bool) {
            let ok = self.registered.load(Ordering::SeqCst);
            (ok, ok)
        }
        fn register(&self, _: &Path, _: &[String]) -> Result<(), String> {
            self.calls.lock().push("register".into());
            if self.register_fails.load(Ordering::SeqCst) {
                return Err("access denied".into());
            }
            self.registered.store(true, Ordering::SeqCst);
            Ok(())
        }
        fn unregister(&self) -> Result<(), String> {
            self.calls.lock().push("unregister".into());
            self.registered.store(false, Ordering::SeqCst);
            Ok(())
        }
        fn manifest_dir(&self) -> PathBuf {
            "manifests".into()
        }
        fn extension_dir(&self) -> PathBuf {
            "data/extension".into()
        }
        fn prepare(&self, gecko: bool, _: Option<ReleaseInfo>, _: String) -> Prepare {
            self.calls.lock().push(format!("prepare gecko={gecko}"));
            let path = if gecko {
                "data/extension/downlark.xpi"
            } else {
                "data/extension/chromium"
            };
            Box::pin(async move { Ok(path.into()) })
        }
        fn has_firefox(&self) -> bool {
            true
        }
        fn open_in_firefox(&self, _: &Path) -> Result<(), String> {
            self.calls.lock().push("open firefox".into());
            Ok(())
        }
        fn open_folder(&self, _: &Path) {
            self.calls.lock().push("open folder".into());
        }
        fn autostart_enabled(&self) -> bool {
            self.autostart.load(Ordering::SeqCst)
        }
        fn set_autostart(&self, on: bool) {
            self.calls.lock().push(format!("autostart {on}"));
            self.autostart.store(on, Ordering::SeqCst);
        }
        fn renew_manifest(&self, extra_ids: Vec<String>) {
            self.calls.lock().push(format!("renew {}", extra_ids.join(",")));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use super::fake::FakeHost;
    use super::*;

    fn outcomes(report: &Report) -> Vec<Outcome> {
        report.items.iter().map(|(_, o)| *o).collect()
    }

    #[test]
    fn repair_writes_only_when_allowed_and_needed() {
        use Outcome::{Broken, Fixed, Ok};
        let host = FakeHost::default();

        let checked = check_and_repair(&host, &[], false);
        assert_eq!(outcomes(&checked), [Ok, Broken, Broken, Broken, Broken]);
        assert!(host.calls.lock().is_empty());

        let repaired = check_and_repair(&host, &[], true);
        assert_eq!(outcomes(&repaired), [Ok, Fixed, Fixed, Fixed, Fixed]);
        assert!(repaired.all_good());

        let again = check_and_repair(&host, &[], true);
        assert_eq!(outcomes(&again), [Ok; 5]);
        assert_eq!(host.calls.lock().len(), 1);
    }

    #[test]
    fn repair_reports_a_missing_file_and_a_refused_write() {
        let host = FakeHost::default();
        host.no_host_file.store(true, Ordering::SeqCst);
        let report = check_and_repair(&host, &[], true);
        assert!(!report.all_good());
        assert_eq!(report.items[0], (Item::HostFile, Outcome::Broken));
        assert!(host.calls.lock().is_empty());

        host.no_host_file.store(false, Ordering::SeqCst);
        host.register_fails.store(true, Ordering::SeqCst);
        let report = check_and_repair(&host, &[], true);
        assert!(!report.all_good());
        assert_eq!(report.error.as_deref(), Some("access denied"));
    }
}
