use std::path::Path;

use crate::engine::DownloadView;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    Video,
    Audio,
    Archive,
    Executable,
    Document,
    Image,
    DiskImage,
    Code,
    Other,
}

pub fn classify_filename(filename: &str) -> FileKind {
    let ext = Path::new(filename.trim())
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "mp4" | "mkv" | "webm" | "avi" | "mov" | "flv" | "wmv" | "m4v" | "ts" | "m3u8" => {
            FileKind::Video
        }
        "mp3" | "flac" | "wav" | "m4a" | "ogg" | "opus" | "aac" | "wma" | "alac" => FileKind::Audio,
        "zip" | "rar" | "7z" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "zst" | "cab" => {
            FileKind::Archive
        }
        "exe" | "msi" | "msp" | "msix" | "appx" | "bat" | "cmd" | "ps1" | "dmg" | "pkg" | "deb"
        | "rpm" | "appimage" | "apk" | "ipa" => FileKind::Executable,
        "pdf" | "epub" | "mobi" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt"
        | "rtf" | "csv" | "md" => FileKind::Document,
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg" | "bmp" | "tiff" | "ico" | "avif"
        | "heic" => FileKind::Image,
        "iso" | "img" | "vhd" | "vhdx" | "ova" | "vdi" | "qcow2" => FileKind::DiskImage,
        "rs" | "js" | "mjs" | "cjs" | "tsx" | "jsx" | "py" | "go" | "c" | "cpp" | "h"
        | "hpp" | "java" | "kt" | "json" | "toml" | "yaml" | "yml" | "xml" | "html" | "css"
        | "sql" | "sh" | "wasm" | "onnx" | "gguf" | "safetensors" => FileKind::Code,
        _ => FileKind::Other,
    }
}

pub fn format_status_short(status: &str) -> &'static str {
    format_status_short_lang(status, crate::i18n::Lang::Tr)
}

pub fn format_status_short_lang(status: &str, lang: crate::i18n::Lang) -> &'static str {
    match status {
        "queued" => crate::i18n::t(lang, "Kuyrukta", "Queued"),
        "downloading" => crate::i18n::t(lang, "İndiriliyor", "Downloading"),
        "paused" => crate::i18n::t(lang, "Duraklatıldı", "Paused"),
        "completed" => crate::i18n::t(lang, "Tamamlandı", "Completed"),
        "error" => crate::i18n::t(lang, "Hata", "Error"),
        "cancelled" => crate::i18n::t(lang, "İptal", "Cancelled"),
        _ => crate::i18n::t(lang, "Bilinmiyor", "Unknown"),
    }
}

#[allow(dead_code)]
pub fn format_power_action(action: &str) -> &'static str {
    format_power_action_lang(action, crate::i18n::Lang::Tr)
}

pub fn format_power_action_lang(action: &str, lang: crate::i18n::Lang) -> &'static str {
    match action.trim().to_ascii_lowercase().as_str() {
        "sleep" => crate::i18n::t(lang, "Uyku", "Sleep"),
        "hibernate" => crate::i18n::t(lang, "Hazırda beklet", "Hibernate"),
        "lock" => crate::i18n::t(lang, "Ekran kilitle", "Lock"),
        "shutdown" => crate::i18n::t(lang, "Kapatma", "Shutdown"),
        _ => "",
    }
}

pub fn format_bytes(value: Option<u64>) -> String {
    let Some(value) = value else {
        return "—".into();
    };
    let units = ["B", "KB", "MB", "GB", "TB"];
    let mut size = value as f64;
    let mut unit = 0;
    while size >= 1024.0 && unit < units.len() - 1 {
        size /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{size:.0} {}", units[unit])
    } else {
        format!("{size:.1} {}", units[unit])
    }
}

pub fn format_speed(bps: u64) -> String {
    if bps == 0 {
        "—".into()
    } else {
        format!("{}/s", format_bytes(Some(bps)))
    }
}

/// Formats ETA using crisp TR (`sa`/`dk`/`sn`) or EN (`h`/`m`/`s`) units.
#[cfg(test)]
pub fn format_eta(secs: Option<u64>) -> String {
    format_eta_lang(secs, crate::i18n::Lang::Tr)
}

pub fn format_eta_lang(secs: Option<u64>, lang: crate::i18n::Lang) -> String {
    let Some(secs) = secs else {
        return "—".into();
    };
    let (h_u, m_u, s_u) = if lang.is_en() {
        ("h", "m", "s")
    } else {
        ("sa", "dk", "sn")
    };
    if secs < 60 {
        return format!("{secs} {s_u}");
    }
    if secs < 3600 {
        let mins = secs / 60;
        let rem = secs % 60;
        if rem == 0 {
            return format!("{mins} {m_u}");
        }
        return format!("{mins} {m_u} {rem} {s_u}");
    }
    let hours = secs / 3600;
    let mins = (secs % 3600) / 60;
    if mins == 0 {
        format!("{hours} {h_u}")
    } else {
        format!("{hours} {h_u} {mins} {m_u}")
    }
}

/// Smooth completion ratio in `[0.0, 1.0]` without integer truncation jumps.
pub fn progress_ratio(item: &DownloadView) -> f32 {
    match item.total_size {
        Some(total) if total > 0 => {
            let clamped = item.downloaded.min(total);
            (clamped as f64 / total as f64).clamp(0.0, 1.0) as f32
        }
        _ if item.status == "completed" => 1.0,
        _ => 0.0,
    }
}

#[cfg(test)]
pub fn percent_text(item: &DownloadView) -> String {
    percent_text_lang(item, crate::i18n::Lang::Tr)
}

pub fn percent_text_lang(item: &DownloadView, lang: crate::i18n::Lang) -> String {
    let ratio = progress_ratio(item);
    let pct = (ratio * 100.0).clamp(0.0, 100.0);
    if item.status == "completed" || pct >= 100.0 {
        if lang.is_en() { "100%".into() } else { "%100".into() }
    } else if pct <= 0.0 {
        if lang.is_en() { "0%".into() } else { "%0".into() }
    } else if lang.is_en() {
        format!("{pct:.1}%")
    } else {
        format!("%{pct:.1}")
    }
}

#[allow(dead_code)]
pub fn status_label(item: &DownloadView) -> String {
    let status = format_status_short(&item.status);
    if item.status == "error" {
        if let Some(title) = item.error_title.as_deref().filter(|s| !s.is_empty()) {
            return format!("{status} · {title}");
        }
        if let Some(error) = item.error.as_deref().filter(|s| !s.is_empty()) {
            return format!("{status} · {error}");
        }
    }
    if item.connections > 1 && item.status == "downloading" {
        format!("{status} · {} bağlantı", item.connections)
    } else {
        status.into()
    }
}

pub fn size_text(item: &DownloadView) -> String {
    format!(
        "{} / {}",
        format_bytes(Some(item.downloaded)),
        format_bytes(item.total_size)
    )
}

#[allow(dead_code)]
pub fn speed_limit_label(index: i32) -> &'static str {
    speed_limit_label_lang(index, crate::i18n::Lang::Tr)
}

pub fn speed_limit_label_lang(index: i32, lang: crate::i18n::Lang) -> &'static str {
    match index {
        1 => "512 KB/s",
        2 => "1 MB/s",
        3 => "5 MB/s",
        4 => "10 MB/s",
        _ => crate::i18n::t(lang, "Limitsiz", "Unlimited"),
    }
}

pub fn speed_limit_display_label(bps: u64, mode: &str, lang: crate::i18n::Lang) -> String {
    if mode.eq_ignore_ascii_case("off") || bps == 0 {
        return crate::i18n::t(lang, "Limitsiz", "Unlimited").to_string();
    }
    match bps {
        v if v == 512 * 1024 => "512 KB/s".into(),
        v if v == 1024 * 1024 => "1 MB/s".into(),
        v if v == 5 * 1024 * 1024 => "5 MB/s".into(),
        v if v == 10 * 1024 * 1024 => "10 MB/s".into(),
        custom => format_speed(custom),
    }
}

pub fn speed_limit_bps_for_index(index: i32) -> u64 {
    match index {
        1 => 512 * 1024,
        2 => 1024 * 1024,
        3 => 5 * 1024 * 1024,
        4 => 10 * 1024 * 1024,
        _ => 0,
    }
}

pub fn speed_limit_index_for_bps(bps: u64) -> i32 {
    match bps {
        0 => 0,
        v if v == 512 * 1024 => 1,
        v if v == 1024 * 1024 => 2,
        v if v == 5 * 1024 * 1024 => 3,
        v if v == 10 * 1024 * 1024 => 4,
        _ => -1, // custom value — never falsely display as "Unlimited"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_view(downloaded: u64, total_size: Option<u64>, status: &str) -> DownloadView {
        DownloadView {
            id: "1".into(),
            url: "https://example.com/a.zip".into(),
            filename: "a.zip".into(),
            dest_path: "C:\\a.zip".into(),
            total_size,
            downloaded,
            status: status.into(),
            error: None,
            connections: 4,
            speed_bps: 1024,
            eta_secs: None,
            created_at: 0,
            queue_id: None,
            category_id: None,
            expected_checksum: None,
            error_title: None,
            error_solution: None,
            error_action: None,
            priority: 0,
            total_speed_ready: true,
            auto_retry: false,
            speed_limit_bps: 0,
            final_url: "https://example.com/a.zip".into(),
            source_url: None,
            content_type: None,
            accept_ranges: true,
            etag: None,
            last_modified: None,
            completed_at: None,
            media_meta_json: None,
        }
    }

    #[test]
    fn formats_turkish_eta_units() {
        assert_eq!(format_eta(None), "—");
        assert_eq!(format_eta(Some(0)), "0 sn");
        assert_eq!(format_eta(Some(25)), "25 sn");
        assert_eq!(format_eta(Some(120)), "2 dk");
        assert_eq!(format_eta(Some(252)), "4 dk 12 sn");
        assert_eq!(format_eta(Some(3600)), "1 sa");
        assert_eq!(format_eta(Some(3900)), "1 sa 5 dk");
    }

    #[test]
    fn formats_bytes_and_speed() {
        assert_eq!(format_bytes(None), "—");
        assert_eq!(format_bytes(Some(512)), "512 B");
        assert_eq!(format_bytes(Some(1536)), "1.5 KB");
        assert_eq!(format_speed(0), "—");
        assert_eq!(format_speed(1024 * 1024), "1.0 MB/s");
    }

    #[test]
    fn smooth_progress_ratio_and_percent_text() {
        let v = sample_view(1234, Some(10_000), "downloading");
        let r = progress_ratio(&v);
        assert!((r - 0.1234).abs() < 0.0005);
        assert_eq!(percent_text(&v), "%12.3");

        let done = sample_view(10_000, Some(10_000), "completed");
        assert_eq!(progress_ratio(&done), 1.0);
        assert_eq!(percent_text(&done), "%100");
    }

    #[test]
    fn status_label_prefers_error_title() {
        let mut v = sample_view(0, Some(100), "error");
        v.error = Some("HTTP 403".into());
        v.error_title = Some("Erişim reddedildi (HTTP 403)".into());
        assert_eq!(status_label(&v), "Hata · Erişim reddedildi (HTTP 403)");
    }

    #[test]
    fn classifies_common_file_extensions() {
        assert_eq!(classify_filename("movie.MKV"), FileKind::Video);
        assert_eq!(classify_filename("track.flac"), FileKind::Audio);
        assert_eq!(classify_filename("backup.tar.gz"), FileKind::Archive);
        assert_eq!(classify_filename("setup.exe"), FileKind::Executable);
        assert_eq!(classify_filename("report.pdf"), FileKind::Document);
        assert_eq!(classify_filename("photo.webp"), FileKind::Image);
        assert_eq!(classify_filename("ubuntu.iso"), FileKind::DiskImage);
        assert_eq!(classify_filename("model.onnx"), FileKind::Code);
        assert_eq!(classify_filename("README"), FileKind::Other);
    }
}
