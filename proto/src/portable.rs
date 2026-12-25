use std::env;
use std::path::{Path, PathBuf};

pub const PORTABLE_MARKER: &str = "portable.txt";
pub const PORTABLE_DATA_DIR_NAME: &str = "data";

pub fn is_portable_in(exe_dir: &Path) -> bool {
    exe_dir.join(PORTABLE_MARKER).is_file()
}

pub fn resolve_data_dir_in(exe_dir: &Path, default_dir: PathBuf) -> PathBuf {
    if is_portable_in(exe_dir) {
        exe_dir.join(PORTABLE_DATA_DIR_NAME)
    } else {
        default_dir
    }
}

pub fn is_portable() -> bool {
    env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(is_portable_in))
        .unwrap_or(false)
}

pub fn resolve_data_dir(default_dir: PathBuf) -> PathBuf {
    env::current_exe()
        .ok()
        .and_then(|exe| {
            exe.parent()
                .map(|dir| resolve_data_dir_in(dir, default_dir.clone()))
        })
        .unwrap_or(default_dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = env::temp_dir().join(format!("mdm_proto_portable_{label}_{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn portable_marker_redirects_data_dir() {
        let dir = unique_temp_dir("marker");
        let default_dir = PathBuf::from("default-data-dir");

        assert!(!is_portable_in(&dir));
        assert_eq!(resolve_data_dir_in(&dir, default_dir.clone()), default_dir);

        fs::write(dir.join(PORTABLE_MARKER), "").unwrap();
        assert!(is_portable_in(&dir));
        assert_eq!(
            resolve_data_dir_in(&dir, default_dir),
            dir.join(PORTABLE_DATA_DIR_NAME)
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
