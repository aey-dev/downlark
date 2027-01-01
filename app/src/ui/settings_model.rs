//! What the settings page knows without drawing anything: the list of settings
//! (shared by the page and its search), text validation and section reset.

use crate::engine::Settings;
use crate::i18n::{t, Lang};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Section {
    #[default]
    General,
    Downloads,
    Network,
    Appearance,
    Tools,
    Data,
    About,
}

impl Section {
    pub const ALL: [Section; 7] = [
        Section::General,
        Section::Downloads,
        Section::Network,
        Section::Appearance,
        Section::Tools,
        Section::Data,
        Section::About,
    ];

    pub fn label(self, lang: Lang) -> &'static str {
        match self {
            Section::General => t(lang, "Genel", "General"),
            Section::Downloads => t(lang, "İndirme ve klasörler", "Downloads and folders"),
            Section::Network => t(lang, "Ağ ve hız", "Network and speed"),
            Section::Appearance => t(lang, "Görünüm", "Appearance"),
            Section::Tools => t(lang, "Araçlar", "Tools"),
            Section::Data => t(lang, "Veri ve gizlilik", "Data and privacy"),
            Section::About => t(lang, "Hakkında", "About"),
        }
    }

    /// Whether the section holds settings that have a default to go back to.
    pub fn resettable(self) -> bool {
        !matches!(self, Section::Data | Section::About)
    }
}

/// Defines [`Item`] with its texts, so none can be listed without them.
macro_rules! items {
    ($($name:ident: $section:ident, $advanced:literal,
        ($tr:literal, $en:literal), ($dtr:literal, $den:literal);)*) => {
        /// One row (or card) of the settings page.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Item { $($name),* }

        impl Item {
            pub const ALL: &'static [Item] = &[$(Item::$name),*];

            pub fn section(self) -> Section {
                match self { $(Item::$name => Section::$section),* }
            }
            /// Whether it sits under the closed "Advanced" block.
            pub fn advanced(self) -> bool {
                match self { $(Item::$name => $advanced),* }
            }
            pub fn title(self, lang: Lang) -> &'static str {
                match self { $(Item::$name => t(lang, $tr, $en)),* }
            }
            pub fn description(self, lang: Lang) -> &'static str {
                match self { $(Item::$name => t(lang, $dtr, $den)),* }
            }
        }
    };
}

items! {
    Language: General, false, ("Arayüz dili", "Interface language"),
        ("Sistem, Türkçe veya English.", "System, Türkçe or English.");
    Autostart: General, false, ("Windows ile başlat", "Start with Windows"),
        ("Oturum açılışında tepside başlar; Görev Yöneticisi ayarına uyar.",
         "Starts in the tray at sign-in and respects Task Manager.");
    Clipboard: General, false, ("Pano önerisi", "Clipboard suggestions"),
        ("Panoya kopyalanan bağlantıları sessizce önerir.", "Quietly suggests links you copy.");
    Notify: General, false, ("Bitince bildirim", "Notify when finished"),
        ("İndirme tamamlanınca bildirim gösterir.", "Shows a notification when a download finishes.");
    KeepAwake: General, false, ("Bilgisayarı uyanık tut", "Keep the PC awake"),
        ("İndirme sürerken uyku moduna geçilmez.", "No sleep while a download is running.");

    Folder: Downloads, false, ("Varsayılan indirme klasörü", "Default download folder"),
        ("Kategorisi olmayan dosyalar buraya iner.", "Files without a category are saved here.");
    Connections: Downloads, false, ("Dosya başına parça", "Connections per file"),
        ("Bir dosyaya açılan bağlantı sayısı (1-16).", "Connections opened for one file (1-16).");
    MaxConcurrent: Downloads, false, ("Aynı anda indirme", "Simultaneous downloads"),
        ("Birlikte çalışan indirme sayısı (1-8).", "Downloads running together (1-8).");
    Duplicate: Downloads, false, ("Aynı adlı dosya", "Duplicate file name"),
        ("Dosya zaten varsa ne yapılacağı.", "What to do when the file already exists.");
    ServerDate: Downloads, false, ("Sunucu dosya tarihi", "Server file date"),
        ("Dosyaya sunucudaki tarihi verir.", "Gives the file the date the server reports.");
    Defender: Downloads, false, ("Windows Defender taraması", "Windows Defender scan"),
        ("Biten dosyayı taratır.", "Scans each finished file.");
    PostCommand: Downloads, false, ("Tamamlanınca komut", "Command when finished"),
        ("%file%, %dir%, %name% kullanılabilir; kabuk açılmaz.",
         "Accepts %file%, %dir% and %name%; no shell is used.");
    Categories: Downloads, false, ("Kategoriler", "Categories"),
        ("Uzantı veya adrese göre klasör seçer.", "Picks a folder by extension or address.");

    SpeedLimit: Network, false, ("Hız sınırı", "Speed limit"),
        ("Tüm indirmelerin toplamı; 0 sınırsız.", "Total for all downloads; 0 means unlimited.");
    SpeedMode: Network, false, ("Hız sınırı ne zaman", "When to limit speed"),
        ("Kapalı, her zaman veya bilgisayar meşgulken.", "Off, always, or while the PC is busy.");
    Proxy: Network, false, ("Proxy", "Proxy"),
        ("Boşsa Windows ayarı kullanılır. Örnek: http://127.0.0.1:8080",
         "Empty uses the Windows setting. Example: http://127.0.0.1:8080");
    HostLimits: Network, false, ("Öğrenilen sunucu limitleri", "Learned server limits"),
        ("Bazı sunucular için bağlantı sayısı azaltılır.", "Some servers get fewer connections.");
    Http1: Network, true, ("Yalnızca HTTP/1.1", "HTTP/1.1 only"),
        ("HTTP/2 yerine HTTP/1.1 kullanır.", "Uses HTTP/1.1 instead of HTTP/2.");
    Timeout: Network, true, ("Okuma zaman aşımı", "Read timeout"),
        ("Veri gelmezse bağlantı yenilenir (5-600 sn).", "Reconnects when no data arrives (5-600 s).");
    Memory: Network, true, ("Bellek bütçesi", "Memory budget"),
        ("Diske yazılmayı bekleyen veri (4-256 MB).", "Data waiting to be written (4-256 MB).");
    UserAgent: Network, true, ("User-Agent", "User-Agent"),
        ("Boşsa varsayılan tarayıcı başlığı gönderilir.", "Empty sends the default browser header.");

    Theme: Appearance, false, ("Tema", "Theme"),
        ("Sistem, açık veya koyu.", "System, light or dark.");
    Accent: Appearance, false, ("Vurgu rengi", "Accent color"),
        ("Düğme ve ilerleme rengi.", "Color of buttons and progress.");
    Motion: Appearance, false, ("Hareket", "Motion"),
        ("Animasyonlar. Sistem, Windows ayarına uyar.", "Animations. System follows Windows.");
    Mica: Appearance, false, ("Windows 11 Mica", "Windows 11 Mica"),
        ("Yarı saydam pencere arka planı.", "Translucent window background.");

    ToolStatus: Tools, false, ("Medya araçları: yt-dlp, ffmpeg, deno", "Media tools: yt-dlp, ffmpeg, deno"),
        ("İsteğe bağlı; durum ve kurulum.", "Optional; status and installation.");
    FfmpegPath: Tools, true, ("ffmpeg yolu", "ffmpeg path"),
        ("Boşsa otomatik bulunur.", "Found automatically when empty.");
    YtdlpPath: Tools, true, ("yt-dlp yolu", "yt-dlp path"),
        ("Boşsa otomatik bulunur.", "Found automatically when empty.");
    DenoPath: Tools, true, ("deno yolu", "deno path"),
        ("Boşsa otomatik bulunur.", "Found automatically when empty.");

    Export: Data, false, ("İndirme listesini dışa aktar", "Export the download list"),
        ("JSON dosyasına yazar; parolalar gizlenir.", "Writes a JSON file; passwords are masked.");
    Import: Data, false, ("Listeyi içe aktar", "Import a list"),
        ("Dışa aktarılmış JSON dosyasını ekler.", "Adds an exported JSON file.");
    RemoveMissing: Data, false, ("Eksik kayıtları temizle", "Clean up missing entries"),
        ("Dosyası silinmiş kayıtları listeden çıkarır.", "Removes entries whose file is gone.");
    Optimize: Data, false, ("Veritabanını optimize et", "Optimize the database"),
        ("Veritabanı dosyasını sıkıştırır.", "Compacts the database file.");
    DataFolder: Data, false, ("Veri klasörü", "Data folder"),
        ("Ayarlar ve indirme listesi burada durur.", "Settings and the download list live here.");
    Log: Data, false, ("Teşhis günlüğü", "Diagnostics log"),
        ("Son kayıtlar; yalnız bu bilgisayarda.", "Recent entries; they stay on this PC.");

    Version: About, false, ("Sürüm", "Version"),
        ("Sürüm ve kurulum modu.", "Version and install mode.");
    License: About, false, ("Lisans ve teknik bilgi", "License and technical details"),
        ("GPL-3.0-or-later.", "GPL-3.0-or-later.");
    Updates: About, false, ("Güncellemeler", "Updates"),
        ("Yeni sürümler ayrı sayfada.", "New versions have their own page.");
}

/// A value typed as text, here or on the extension page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Field {
    DownloadDir,
    Connections,
    MaxConcurrent,
    SpeedLimit,
    Proxy,
    Timeout,
    Memory,
    UserAgent,
    Ffmpeg,
    Ytdlp,
    Deno,
    PostCommand,
    MinCapture,
    ExcludedSites,
    ExtraIds,
}

impl Field {
    /// The section whose reset covers it; extension page fields have none.
    pub fn section(self) -> Option<Section> {
        match self {
            Field::DownloadDir | Field::Connections | Field::MaxConcurrent | Field::PostCommand => {
                Some(Section::Downloads)
            }
            Field::SpeedLimit
            | Field::Proxy
            | Field::Timeout
            | Field::Memory
            | Field::UserAgent => Some(Section::Network),
            Field::Ffmpeg | Field::Ytdlp | Field::Deno => Some(Section::Tools),
            Field::MinCapture | Field::ExcludedSites | Field::ExtraIds => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    NotNumber,
    OutOfRange(u64, u64),
    EmptyFolder,
    BadIds(Vec<String>),
    ControlCharacters,
    /// Already worded for the user.
    Other(String),
}

impl Problem {
    pub fn message(&self, lang: Lang) -> String {
        match self {
            Problem::NotNumber => t(
                lang,
                "Yalnız rakam girin; kaydedilmedi.",
                "Enter digits only; not saved.",
            )
            .into(),
            Problem::OutOfRange(min, max) => {
                if lang.is_en() {
                    format!("Enter a number from {min} to {max}; not saved.")
                } else {
                    format!("{min} ile {max} arasında bir sayı girin; kaydedilmedi.")
                }
            }
            Problem::EmptyFolder => t(
                lang,
                "İndirme klasörü boş olamaz.",
                "Download folder cannot be empty.",
            )
            .into(),
            Problem::BadIds(ids) => {
                let ids = ids.join(", ");
                if lang.is_en() {
                    format!("Not an extension ID (32 letters a-p): {ids}. Not saved.")
                } else {
                    format!("Eklenti kimliği değil (32 harf, a-p): {ids}. Kaydedilmedi.")
                }
            }
            Problem::ControlCharacters => t(
                lang,
                "Satır sonu veya denetim karakteri içeremez.",
                "Line breaks and control characters are not allowed.",
            )
            .into(),
            Problem::Other(text) => text.clone(),
        }
    }
}

/// Largest speed limit in KB/s that still fits in bytes per second.
pub const MAX_SPEED_KB: u64 = u64::MAX / 1024;

pub fn range(field: Field) -> (u64, u64) {
    match field {
        Field::Connections => (1, 16),
        Field::MaxConcurrent => (1, 8),
        Field::SpeedLimit => (0, MAX_SPEED_KB),
        Field::Timeout => (5, 600),
        Field::Memory => (4, 256),
        _ => (0, u64::MAX),
    }
}

pub fn parse_number(text: &str, (min, max): (u64, u64)) -> Result<u64, Problem> {
    let text = text.trim();
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Problem::NotNumber);
    }
    match text.parse::<u64>() {
        Ok(n) if (min..=max).contains(&n) => Ok(n),
        _ => Err(Problem::OutOfRange(min, max)),
    }
}

fn list(text: &str) -> impl Iterator<Item = &str> {
    text.split(',').map(str::trim).filter(|s| !s.is_empty())
}

/// The saved value of `field` as it is shown in its box.
pub fn value_of(field: Field, s: &Settings) -> String {
    match field {
        Field::DownloadDir => s.download_dir.clone(),
        Field::Connections => s.connections.to_string(),
        Field::MaxConcurrent => s.max_concurrent.to_string(),
        Field::SpeedLimit => (s.speed_limit_bps / 1024).to_string(),
        Field::Proxy => s.proxy_url.clone(),
        Field::Timeout => s.read_timeout_secs.to_string(),
        Field::Memory => s.memory_budget_mb.to_string(),
        Field::UserAgent => s.user_agent.clone(),
        Field::Ffmpeg => s.custom_ffmpeg_path.clone(),
        Field::Ytdlp => s.custom_ytdlp_path.clone(),
        Field::Deno => s.custom_deno_path.clone(),
        Field::PostCommand => s.post_complete_command.clone(),
        Field::MinCapture => s.min_capture_size_kb.to_string(),
        Field::ExcludedSites => s.excluded_sites.join(", "),
        Field::ExtraIds => s.extra_chromium_ids.join(", "),
    }
}

/// Puts the typed text into `s`, or leaves `s` untouched and says why not.
/// The download folder is only checked for being empty; the disk is asked
/// elsewhere, off the UI thread.
pub fn apply_text(field: Field, text: &str, s: &mut Settings) -> Result<(), Problem> {
    let trimmed = text.trim();
    let number = || parse_number(trimmed, range(field));
    match field {
        Field::DownloadDir => {
            if trimmed.is_empty() {
                return Err(Problem::EmptyFolder);
            }
            s.download_dir = trimmed.into();
        }
        Field::Connections => s.connections = number()? as u32,
        Field::MaxConcurrent => s.max_concurrent = number()? as u32,
        Field::SpeedLimit => {
            let kb = number()?;
            // An unchanged box must not round off a limit set in bytes.
            if kb != s.speed_limit_bps / 1024 {
                s.speed_limit_bps = kb * 1024;
            }
        }
        Field::Proxy => s.proxy_url = trimmed.into(),
        Field::Timeout => s.read_timeout_secs = number()?,
        Field::Memory => s.memory_budget_mb = number()?,
        Field::UserAgent => {
            if trimmed.chars().any(char::is_control) {
                return Err(Problem::ControlCharacters);
            }
            s.user_agent = trimmed.into();
        }
        Field::Ffmpeg => s.custom_ffmpeg_path = trimmed.into(),
        Field::Ytdlp => s.custom_ytdlp_path = trimmed.into(),
        Field::Deno => s.custom_deno_path = trimmed.into(),
        Field::PostCommand => s.post_complete_command = trimmed.into(),
        Field::MinCapture => s.min_capture_size_kb = number()?,
        Field::ExcludedSites => s.excluded_sites = list(trimmed).map(str::to_string).collect(),
        Field::ExtraIds => {
            let ids: Vec<String> = list(trimmed).map(str::to_ascii_lowercase).collect();
            let bad: Vec<String> = ids
                .iter()
                .filter(|id| !mdm_proto::is_valid_chromium_id(id))
                .cloned()
                .collect();
            if !bad.is_empty() {
                return Err(Problem::BadIds(bad));
            }
            s.extra_chromium_ids = ids;
        }
    }
    Ok(())
}

/// Puts the settings of one section back to their defaults. Categories, learned
/// server limits, the download list and the download folder are left alone.
pub fn reset_section(section: Section, s: &mut Settings) {
    let d = Settings::default();
    match section {
        Section::General => {
            s.language = d.language;
            s.start_with_windows = d.start_with_windows;
            s.clipboard_watch = d.clipboard_watch;
            s.notify_on_complete = d.notify_on_complete;
            s.keep_awake = d.keep_awake;
        }
        Section::Downloads => {
            s.connections = d.connections;
            s.max_concurrent = d.max_concurrent;
            s.duplicate_strategy = d.duplicate_strategy;
            s.apply_server_timestamp = d.apply_server_timestamp;
            s.defender_scan_on_complete = d.defender_scan_on_complete;
            s.post_complete_command = d.post_complete_command;
        }
        Section::Network => {
            s.speed_limit_bps = d.speed_limit_bps;
            s.speed_limit_mode = d.speed_limit_mode;
            s.proxy_url = d.proxy_url;
            s.http1_only = d.http1_only;
            s.read_timeout_secs = d.read_timeout_secs;
            s.memory_budget_mb = d.memory_budget_mb;
            s.user_agent = d.user_agent;
        }
        Section::Appearance => {
            s.theme_mode = d.theme_mode;
            s.accent_color = d.accent_color;
            s.mica_enabled = d.mica_enabled;
            s.ui_motion = d.ui_motion;
        }
        Section::Tools => {
            s.custom_ffmpeg_path = d.custom_ffmpeg_path;
            s.custom_ytdlp_path = d.custom_ytdlp_path;
            s.custom_deno_path = d.custom_deno_path;
        }
        Section::Data | Section::About => {}
    }
}

/// Lower case without Turkish marks, so "İNDİRME", "indirme" and "ındırme" match.
pub fn fold(text: &str) -> String {
    text.chars()
        .flat_map(|c| {
            let plain = match c {
                'İ' | 'I' | 'ı' => 'i',
                'Ş' | 'ş' => 's',
                'Ğ' | 'ğ' => 'g',
                'Ü' | 'ü' => 'u',
                'Ö' | 'ö' => 'o',
                'Ç' | 'ç' => 'c',
                other => other,
            };
            plain.to_lowercase()
        })
        .collect()
}

/// Settings whose Turkish or English texts contain every word of `query`.
pub fn search(query: &str) -> Vec<Item> {
    let words: Vec<String> = fold(query).split_whitespace().map(str::to_string).collect();
    if words.is_empty() {
        return Vec::new();
    }
    Item::ALL
        .iter()
        .copied()
        .filter(|item| {
            let text = fold(
                &[Lang::Tr, Lang::En]
                    .map(|l| {
                        let section = item.section().label(l);
                        format!("{} {} {section}", item.title(l), item.description(l))
                    })
                    .join(" "),
            );
            words.iter().all(|w| text.contains(w.as_str()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_refused_instead_of_replaced() {
        assert_eq!(parse_number(" 30 ", (5, 600)), Ok(30));
        for text in ["", "abc", "-1", "3.5", "30s"] {
            assert_eq!(parse_number(text, (5, 600)), Err(Problem::NotNumber), "{text}");
        }
        for text in ["4", "601", "99999999999999999999999"] {
            assert_eq!(
                parse_number(text, (5, 600)),
                Err(Problem::OutOfRange(5, 600)),
                "{text}"
            );
        }
        let mut s = Settings {
            read_timeout_secs: 90,
            ..Settings::default()
        };
        assert!(apply_text(Field::Timeout, "x", &mut s).is_err());
        assert_eq!(s.read_timeout_secs, 90);
    }

    #[test]
    fn a_bad_extension_id_is_named_and_nothing_is_saved() {
        let good = "a".repeat(32);
        let mut s = Settings::default();
        let err = apply_text(Field::ExtraIds, &format!("{good}, nope"), &mut s);
        assert_eq!(err, Err(Problem::BadIds(vec!["nope".into()])));
        assert!(s.extra_chromium_ids.is_empty());
        apply_text(Field::ExtraIds, &good.to_uppercase(), &mut s).unwrap();
        assert_eq!(s.extra_chromium_ids, vec![good]);
    }

    #[test]
    fn an_unchanged_speed_box_keeps_the_exact_limit() {
        let mut s = Settings {
            speed_limit_bps: 1500,
            ..Settings::default()
        };
        apply_text(Field::SpeedLimit, "1", &mut s).unwrap();
        assert_eq!(s.speed_limit_bps, 1500);
    }

    #[test]
    fn reset_touches_only_its_section_and_never_the_folder() {
        let changed = Settings {
            download_dir: "somewhere".into(),
            connections: 3,
            proxy_url: "http://127.0.0.1:1".into(),
            language: "tr".into(),
            theme_mode: "dark".into(),
            min_capture_size_kb: 7,
            ..Settings::default()
        };
        let d = Settings::default();
        let mut s = changed.clone();
        reset_section(Section::Downloads, &mut s);
        assert_eq!(s.connections, d.connections);
        assert_eq!(s.download_dir, "somewhere");
        assert_eq!(s.proxy_url, changed.proxy_url);
        assert_eq!(s.language, "tr");
        for section in Section::ALL {
            reset_section(section, &mut s);
        }
        assert_eq!(s.proxy_url, d.proxy_url);
        assert_eq!(s.theme_mode, d.theme_mode);
        assert_eq!(s.download_dir, "somewhere");
        assert_eq!(s.min_capture_size_kb, 7);
    }

    #[test]
    fn search_ignores_turkish_marks_and_knows_both_languages() {
        assert_eq!(fold("IĞDIR İŞÇÖÜ ışçöü"), "igdir iscou iscou");
        for query in ["hız sınırı", "HIZ SINIRI", "hiz sinir", "speed limit"] {
            assert!(search(query).contains(&Item::SpeedLimit), "{query}");
        }
        assert!(search("gorunum").contains(&Item::Theme));
        assert!(search("zaman asimi").contains(&Item::Timeout));
        assert!(search("   ").is_empty());
        assert!(search("qqqq").is_empty());
    }

    #[test]
    fn every_section_has_items() {
        for section in Section::ALL {
            assert!(Item::ALL.iter().any(|i| i.section() == section));
        }
    }
}
