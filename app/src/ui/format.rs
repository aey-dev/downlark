use crate::engine::DownloadView;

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

/// Formats ETA using crisp Turkish units (`sa` / `dk` / `sn`).
pub fn format_eta(secs: Option<u64>) -> String {
    let Some(secs) = secs else {
        return "—".into();
    };
    if secs < 60 {
        return format!("{secs} sn");
    }
    if secs < 3600 {
        let mins = secs / 60;
        let rem = secs % 60;
        if rem == 0 {
            return format!("{mins} dk");
        }
        return format!("{mins} dk {rem} sn");
    }
    let hours = secs / 3600;
    let mins = (secs % 3600) / 60;
    if mins == 0 {
        format!("{hours} sa")
    } else {
        format!("{hours} sa {mins} dk")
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

pub fn percent_text(item: &DownloadView) -> String {
    let ratio = progress_ratio(item);
    let pct = (ratio * 100.0).clamp(0.0, 100.0);
    if item.status == "completed" || pct >= 100.0 {
        "%100".into()
    } else if pct <= 0.0 {
        "%0".into()
    } else {
        format!("%{pct:.1}")
    }
}

pub fn status_label(item: &DownloadView) -> String {
    let status = match item.status.as_str() {
        "queued" => "Kuyrukta",
        "downloading" => "İndiriliyor",
        "paused" => "Duraklatıldı",
        "completed" => "Tamamlandı",
        "error" => "Hata",
        "cancelled" => "İptal",
        other => other,
    };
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

pub fn speed_limit_label(index: i32) -> &'static str {
    match index {
        1 => "512 KB/s",
        2 => "1 MB/s",
        3 => "5 MB/s",
        4 => "10 MB/s",
        _ => "Limitsiz",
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
        _ => 0,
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
}
