use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ToolKind {
    Ffmpeg,
    YtDlp,
    Deno,
}

impl ToolKind {
    pub fn exe_name(self) -> &'static str {
        #[cfg(windows)]
        {
            match self {
                ToolKind::Ffmpeg => "ffmpeg.exe",
                ToolKind::YtDlp => "yt-dlp.exe",
                ToolKind::Deno => "deno.exe",
            }
        }
        #[cfg(not(windows))]
        {
            match self {
                ToolKind::Ffmpeg => "ffmpeg",
                ToolKind::YtDlp => "yt-dlp",
                ToolKind::Deno => "deno",
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ToolOrigin {
    Custom,
    Managed,
    System,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolInfo {
    pub path: PathBuf,
    pub origin: ToolOrigin,
    pub size: u64,
    pub mtime: i64,
    pub version: Option<String>,
}

impl ToolInfo {
    pub fn cache_key(&self, is_custom: bool) -> (bool, PathBuf, ToolOrigin, u64, i64) {
        (is_custom, self.path.clone(), self.origin, self.size, self.mtime)
    }
}

/// Discovers an external tool strictly in order `CUSTOM` -> `MANAGED` -> `SYSTEM` (`PATH` + WinGet Links).
/// If `custom_path` is explicitly configured and missing/broken, returns `None` and NEVER falls back silently.
pub fn find_tool(
    kind: ToolKind,
    custom_path: Option<&Path>,
    managed_dir: Option<&Path>,
    cached: &[ToolInfo],
) -> Option<ToolInfo> {
    if let Some(custom) = custom_path.filter(|p| !p.as_os_str().is_empty()) {
        return probe_candidate(custom, ToolOrigin::Custom, true, cached);
    }

    if let Some(dir) = managed_dir {
        let candidate = dir.join(kind.exe_name());
        if let Some(info) = probe_candidate(&candidate, ToolOrigin::Managed, false, cached) {
            return Some(info);
        }
    }

    for dir in system_search_dirs() {
        let candidate = dir.join(kind.exe_name());
        if let Some(info) = probe_candidate(&candidate, ToolOrigin::System, false, cached) {
            return Some(info);
        }
    }

    None
}

fn probe_candidate(
    path: &Path,
    origin: ToolOrigin,
    is_custom: bool,
    cached: &[ToolInfo],
) -> Option<ToolInfo> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let size = meta.len();
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);

    let key = (is_custom, path.to_path_buf(), origin, size, mtime);
    let version = cached
        .iter()
        .find(|c| c.cache_key(is_custom) == key)
        .and_then(|c| c.version.clone());

    Some(ToolInfo {
        path: path.to_path_buf(),
        origin,
        size,
        mtime,
        version,
    })
}

fn system_search_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(path_var) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path_var));
    }
    #[cfg(windows)]
    if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA") {
        dirs.push(
            PathBuf::from(local_app_data)
                .join("Microsoft")
                .join("WinGet")
                .join("Links"),
        );
    }
    dirs
}

/// Builds hardened `yt-dlp` JSON-resolution arguments, always placing `--` before the URL.
/// Cookies are passed via a temporary Netscape cookie file (`--cookies`) instead of argv headers.
pub fn build_ytdlp_resolve_args(
    url: &str,
    deno_path: Option<&Path>,
    cookies_file: Option<&Path>,
    proxy_url: Option<&str>,
    user_agent: Option<&str>,
) -> Vec<String> {
    let mut args = vec![
        "-J".to_string(),
        "--ignore-config".to_string(),
        "--no-progress".to_string(),
    ];

    if let Some(deno) = deno_path.filter(|p| !p.as_os_str().is_empty()) {
        args.push("--js-runtimes".to_string());
        args.push(format!("deno:{}", deno.to_string_lossy()));
    }
    if let Some(cfile) = cookies_file.filter(|p| !p.as_os_str().is_empty()) {
        args.push("--cookies".to_string());
        args.push(cfile.to_string_lossy().into_owned());
    }
    if let Some(proxy) = proxy_url.filter(|p| !p.trim().is_empty() && is_header_safe(p)) {
        args.push("--proxy".to_string());
        args.push(proxy.trim().to_string());
    }
    if let Some(ua) = user_agent.filter(|u| !u.trim().is_empty() && is_header_safe(u)) {
        args.push("--user-agent".to_string());
        args.push(ua.to_string());
    }

    args.push("--".to_string());
    args.push(url.to_string());
    args
}

/// Writes a Netscape-format cookie file for a single `url` host so `yt-dlp` never exposes cookies in CLI argv.
pub fn write_netscape_cookies_file(path: &Path, target_url: &str, cookie_header: &str) -> io::Result<()> {
    let domain = url::Url::parse(target_url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .unwrap_or_default();
    if domain.is_empty() {
        return Ok(());
    }
    let secure = if target_url.trim_start().to_ascii_lowercase().starts_with("https://") {
        "TRUE"
    } else {
        "FALSE"
    };
    let mut body = String::from("# Netscape HTTP Cookie File\n");
    for part in cookie_header.split(';') {
        let trimmed = part.trim();
        let Some((name, val)) = trimmed.split_once('=') else {
            continue;
        };
        let name = name.trim();
        let val = val.trim();
        if !name.is_empty() && is_header_safe(name) && is_header_safe(val) {
            body.push_str(&format!("{domain}\tFALSE\t/\t{secure}\t0\t{name}\t{val}\n"));
        }
    }
    fs::write(path, body)
}

/// Probes an external tool's `--version` / `-version` first line.
pub fn probe_tool_version(kind: ToolKind, path: &Path) -> Option<String> {
    let flag = match kind {
        ToolKind::Ffmpeg => "-version",
        ToolKind::YtDlp | ToolKind::Deno => "--version",
    };
    let mut cmd = Command::new(path);
    cmd.arg(flag);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    text.lines()
        .next()
        .map(|l| l.trim().chars().take(64).collect::<String>())
        .filter(|s| !s.is_empty())
}

fn is_header_safe(s: &str) -> bool {
    !s.contains('\r') && !s.contains('\n') && !s.contains('\0')
}

/// Escapes a path line for FFmpeg's `concat` demuxer list file (`\` -> `/`, `'` -> `'\''`).
pub fn ffmpeg_concat_escape_line(path: &Path) -> String {
    let normalized = path.to_string_lossy().replace('\\', "/");
    let escaped = normalized.replace('\'', "'\\''");
    format!("file '{escaped}'")
}

/// Builds FFmpeg stream-copy remux arguments from concat segment list(s).
pub fn build_ffmpeg_remux_args(
    video_list: &Path,
    audio_list: Option<&Path>,
    output: &Path,
    is_mp4: bool,
) -> Vec<String> {
    let mut args = vec![
        "-y".to_string(),
        "-nostdin".to_string(),
        "-f".to_string(),
        "concat".to_string(),
        "-safe".to_string(),
        "0".to_string(),
        "-i".to_string(),
        video_list.to_string_lossy().into_owned(),
    ];

    if let Some(audio) = audio_list {
        args.push("-f".to_string());
        args.push("concat".to_string());
        args.push("-safe".to_string());
        args.push("0".to_string());
        args.push("-i".to_string());
        args.push(audio.to_string_lossy().into_owned());
    }

    args.push("-c".to_string());
    args.push("copy".to_string());
    if is_mp4 {
        args.push("-movflags".to_string());
        args.push("+faststart".to_string());
    }
    args.push(output.to_string_lossy().into_owned());
    args
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScanResult {
    Clean,
    ThreatDetected,
    Unavailable,
    Failed(i32),
}

pub fn find_defender_exe() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let candidates = [
            std::env::var_os("ProgramFiles")
                .map(|p| PathBuf::from(p).join("Windows Defender").join("MpCmdRun.exe")),
            std::env::var_os("ProgramData").map(|p| {
                PathBuf::from(p)
                    .join("Microsoft")
                    .join("Windows Defender")
                    .join("Platform")
            }),
        ];
        if let Some(Some(p)) = candidates.first() {
            if p.is_file() {
                return Some(p.clone());
            }
        }
        if let Some(Some(platform_dir)) = candidates.get(1) {
            if let Ok(entries) = fs::read_dir(platform_dir) {
                let mut versions: Vec<PathBuf> = entries
                    .flatten()
                    .map(|e| e.path().join("MpCmdRun.exe"))
                    .filter(|p| p.is_file())
                    .collect();
                versions.sort();
                if let Some(latest) = versions.pop() {
                    return Some(latest);
                }
            }
        }
        None
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Runs Windows Defender CLI scan on a single completed file (`CREATE_NO_WINDOW`, exit `2` = threat).
pub fn run_defender_scan(file: &Path) -> io::Result<ScanResult> {
    let Some(exe) = find_defender_exe() else {
        return Ok(ScanResult::Unavailable);
    };

    let mut cmd = Command::new(exe);
    cmd.args([
        "-Scan",
        "-ScanType",
        "3",
        "-DisableRemediation",
        "-File",
    ])
    .arg(file);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let status = cmd.status()?;
    match status.code() {
        Some(0) => Ok(ScanResult::Clean),
        Some(2) => Ok(ScanResult::ThreatDetected),
        Some(code) => Ok(ScanResult::Failed(code)),
        None => Ok(ScanResult::Failed(-1)),
    }
}

/// Shell-less post-download command runner supporting single-pass `%file%`, `%dir%`, `%name%` substitution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandRule {
    pub template: String,
    pub enabled: bool,
}

impl CommandRule {
    pub fn execute(&self, file: &Path) -> io::Result<Option<ExitStatus>> {
        if !self.enabled {
            return Ok(None);
        }
        let tokens = tokenize_command(&self.template)
            .map_err(|msg| io::Error::new(io::ErrorKind::InvalidInput, msg))?;
        let Some((exe, raw_args)) = tokens.split_first() else {
            return Ok(None);
        };
        let exe_sub = substitute_placeholders_once(exe, file);
        let args: Vec<String> = raw_args
            .iter()
            .map(|a| substitute_placeholders_once(a, file))
            .collect();

        let mut cmd = Command::new(exe_sub);
        cmd.args(args);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        cmd.status().map(Some)
    }
}

/// Splits a command template into argv tokens without invoking `cmd.exe` or PowerShell.
pub fn tokenize_command(template: &str) -> Result<Vec<String>, String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut in_token = false;
    let mut quote: Option<char> = None;
    let chars: Vec<char> = template.chars().collect();
    let mut i = 0;

    while i < chars.len() {
        let ch = chars[i];
        match quote {
            None => {
                if ch == '"' || ch == '\'' {
                    quote = Some(ch);
                    in_token = true;
                    i += 1;
                } else if ch.is_whitespace() {
                    if in_token {
                        tokens.push(std::mem::take(&mut cur));
                        in_token = false;
                    }
                    i += 1;
                } else {
                    cur.push(ch);
                    in_token = true;
                    i += 1;
                }
            }
            Some(q) => {
                if ch == '\\' && q == '"' && i + 1 < chars.len() && matches!(chars[i + 1], '"' | '\\')
                {
                    cur.push(chars[i + 1]);
                    i += 2;
                } else if ch == q {
                    quote = None;
                    i += 1;
                } else {
                    cur.push(ch);
                    i += 1;
                }
            }
        }
    }

    if quote.is_some() {
        return Err("Komut şablonunda kapatılmamış tırnak".into());
    }
    if in_token {
        tokens.push(cur);
    }
    Ok(tokens)
}

/// Single-pass placeholder substitution so values inside `%file%` / `%name%` are never re-expanded.
pub fn substitute_placeholders_once(arg: &str, file: &Path) -> String {
    let file_s = file.to_string_lossy();
    let dir_s = file
        .parent()
        .map(|p| p.to_string_lossy())
        .unwrap_or_default();
    let name_s = file
        .file_name()
        .map(|n| n.to_string_lossy())
        .unwrap_or_default();

    let mut out = String::with_capacity(arg.len());
    let mut rest = arg;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("%file%") {
            out.push_str(&file_s);
            rest = after;
        } else if let Some(after) = rest.strip_prefix("%dir%") {
            out.push_str(&dir_s);
            rest = after;
        } else if let Some(after) = rest.strip_prefix("%name%") {
            out.push_str(&name_s);
            rest = after;
        } else {
            let ch = rest.chars().next().unwrap();
            out.push(ch);
            rest = &rest[ch.len_utf8()..];
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_tool_never_falls_back_when_missing() {
        let dir = std::env::temp_dir().join(format!("mdm-tools-{}", fastrand::u64(..)));
        fs::create_dir_all(&dir).unwrap();
        let managed = dir.join(ToolKind::Ffmpeg.exe_name());
        fs::write(&managed, b"dummy").unwrap();

        // Broken custom path MUST return None rather than falling back to managed.
        let missing = dir.join("does-not-exist.exe");
        assert!(find_tool(ToolKind::Ffmpeg, Some(&missing), Some(&dir), &[]).is_none());

        // Without custom path, managed dir is found.
        let found = find_tool(ToolKind::Ffmpeg, None, Some(&dir), &[]).unwrap();
        assert_eq!(found.origin, ToolOrigin::Managed);
        assert_eq!(found.path, managed);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn ytdlp_args_always_place_double_dash_before_url() {
        let args = build_ytdlp_resolve_args(
            "-evil-flag-looking-url",
            Some(Path::new("C:\\tools\\deno.exe")),
            Some(Path::new("C:\\tmp\\cookies.txt")),
            Some("http://127.0.0.1:8080"),
            Some("UA/1.0"),
        );
        let len = args.len();
        assert_eq!(args[len - 2], "--");
        assert_eq!(args[len - 1], "-evil-flag-looking-url");
        assert!(args.contains(&"--ignore-config".to_string()));
        assert!(args.contains(&"-J".to_string()));
    }

    #[test]
    fn ffmpeg_concat_escaping_and_remux_args() {
        let line = ffmpeg_concat_escape_line(Path::new(r"C:\My Videos\it's part 1.ts"));
        assert_eq!(line, "file 'C:/My Videos/it'\\''s part 1.ts'");

        let args = build_ffmpeg_remux_args(
            Path::new("v.txt"),
            Some(Path::new("a.txt")),
            Path::new("out.mp4"),
            true,
        );
        assert!(args.contains(&"+faststart".to_string()));
        assert!(args.contains(&"copy".to_string()));
    }

    #[test]
    fn command_rule_single_pass_substitution() {
        let tokens = tokenize_command(r#""C:\Program Files\tool.exe" --in "%file%" --name "%name%""#).unwrap();
        assert_eq!(tokens[0], r"C:\Program Files\tool.exe");
        assert_eq!(tokens[2], "%file%");

        // File literally named "%dir%.zip" must NOT be expanded into parent dir twice.
        let p = Path::new(r"D:\dl\%dir%.zip");
        assert_eq!(
            substitute_placeholders_once("%name%", p),
            "%dir%.zip"
        );
        assert_eq!(
            substitute_placeholders_once("dir=%dir% file=%file%", p),
            r"dir=D:\dl file=D:\dl\%dir%.zip"
        );
    }
}
