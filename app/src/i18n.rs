//! Zero-bloat compile-time TR / EN localization for My Download Manager.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Lang {
    #[default]
    Tr,
    En,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LanguagePref {
    #[default]
    System,
    Tr,
    En,
}

impl LanguagePref {
    pub fn from_setting(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "tr" | "tr-tr" | "turkish" => Self::Tr,
            "en" | "en-us" | "en-gb" | "english" => Self::En,
            _ => Self::System,
        }
    }

    pub fn as_setting(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Tr => "tr",
            Self::En => "en",
        }
    }
}

impl Lang {
    pub fn from_code(code: &str) -> Self {
        if code.trim().to_ascii_lowercase().starts_with("tr") {
            Self::Tr
        } else {
            Self::En
        }
    }

    pub fn as_code(self) -> &'static str {
        match self {
            Self::Tr => "tr",
            Self::En => "en",
        }
    }

    pub fn is_en(self) -> bool {
        matches!(self, Self::En)
    }

    /// Lowercase text respecting Turkish dotted/dotless `I` rules when `self == Lang::Tr`.
    pub fn lowercase(self, input: &str) -> String {
        match self {
            Self::Tr => {
                let mut out = String::with_capacity(input.len());
                for ch in input.chars() {
                    match ch {
                        'İ' => out.push('i'),
                        'I' => out.push('ı'),
                        other => {
                            for lc in other.to_lowercase() {
                                out.push(lc);
                            }
                        }
                    }
                }
                out
            }
            Self::En => input.to_lowercase(),
        }
    }
}

pub fn resolve_lang(pref: &str) -> Lang {
    match LanguagePref::from_setting(pref) {
        LanguagePref::Tr => Lang::Tr,
        LanguagePref::En => Lang::En,
        LanguagePref::System => Lang::from_code(crate::platform::detect_system_language()),
    }
}

#[inline]
pub fn t(lang: Lang, tr: &'static str, en: &'static str) -> &'static str {
    match lang {
        Lang::Tr => tr,
        Lang::En => en,
    }
}

pub fn status_label(lang: Lang, status: &str) -> &'static str {
    match status {
        "downloading" => t(lang, "İndiriliyor", "Downloading"),
        "paused" => t(lang, "Duraklatıldı", "Paused"),
        "completed" => t(lang, "Tamamlandı", "Completed"),
        "failed" => t(lang, "Hata", "Failed"),
        "queued" => t(lang, "Sırada", "Queued"),
        "cancelled" | "canceled" => t(lang, "İptal edildi", "Cancelled"),
        _ => t(lang, "Bilinmiyor", "Unknown"),
    }
}

pub fn queue_display_name(lang: Lang, id: &str, fallback_name: &str) -> String {
    match (lang, id) {
        (Lang::En, "default") => "General".to_string(),
        (Lang::Tr, "default") => "Genel".to_string(),
        _ => fallback_name.to_string(),
    }
}

pub fn category_display_name(lang: Lang, id: &str, fallback_name: &str) -> String {
    match (lang, id) {
        (Lang::En, "archives") => "Archives".to_string(),
        (Lang::En, "documents") => "Documents".to_string(),
        (Lang::En, "music") => "Music".to_string(),
        (Lang::En, "programs") => "Programs".to_string(),
        (Lang::En, "videos") => "Videos".to_string(),
        (Lang::Tr, "archives") => "Arşivler".to_string(),
        (Lang::Tr, "documents") => "Belgeler".to_string(),
        (Lang::Tr, "music") => "Müzik".to_string(),
        (Lang::Tr, "programs") => "Programlar".to_string(),
        (Lang::Tr, "videos") => "Videolar".to_string(),
        _ => fallback_name.to_string(),
    }
}

pub fn error_action_label(lang: Lang, action: &str) -> &'static str {
    match action {
        "retry" => t(lang, "Yeniden dene", "Retry"),
        "refreshLink" => t(lang, "Link yenile", "Refresh link"),
        "openSettings" => t(lang, "Ayarlar", "Settings"),
        "checkDisk" => t(lang, "Klasörü kontrol et", "Check folder"),
        "openInBrowser" => t(lang, "Tarayıcıda aç", "Open in browser"),
        "editAuth" => t(lang, "Kimlik gir", "Enter credentials"),
        _ => t(lang, "Yeniden dene", "Retry"),
    }
}

pub fn power_action_label(lang: Lang, action: &str) -> &'static str {
    match action {
        "sleep" => t(lang, "Uyku", "Sleep"),
        "hibernate" => t(lang, "Hazırda beklet", "Hibernate"),
        "lock" => t(lang, "Kilitle", "Lock"),
        "shutdown" => t(lang, "Kapat", "Shutdown"),
        _ => t(lang, "Yok", "None"),
    }
}

pub fn weekday_short(lang: Lang, bit_idx: u8) -> &'static str {
    match (lang, bit_idx) {
        (Lang::Tr, 0) => "Pzt",
        (Lang::Tr, 1) => "Sal",
        (Lang::Tr, 2) => "Çar",
        (Lang::Tr, 3) => "Per",
        (Lang::Tr, 4) => "Cum",
        (Lang::Tr, 5) => "Cmt",
        (Lang::Tr, 6) => "Paz",
        (Lang::En, 0) => "Mon",
        (Lang::En, 1) => "Tue",
        (Lang::En, 2) => "Wed",
        (Lang::En, 3) => "Thu",
        (Lang::En, 4) => "Fri",
        (Lang::En, 5) => "Sat",
        (Lang::En, 6) => "Sun",
        _ => "?",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turkish_lowercase_handles_dotted_and_dotless_i() {
        assert_eq!(Lang::Tr.lowercase("İNDİRME IŞIK"), "indirme ışık");
        assert_eq!(Lang::En.lowercase("DOWNLOAD INFO"), "download info");
    }

    #[test]
    fn lang_pref_parsing_and_labels() {
        assert_eq!(LanguagePref::from_setting("tr"), LanguagePref::Tr);
        assert_eq!(LanguagePref::from_setting("EN-US"), LanguagePref::En);
        assert_eq!(LanguagePref::from_setting("auto"), LanguagePref::System);
        assert_eq!(status_label(Lang::En, "completed"), "Completed");
        assert_eq!(status_label(Lang::Tr, "completed"), "Tamamlandı");
        assert_eq!(category_display_name(Lang::En, "videos", "Videolar"), "Videos");
        assert_eq!(category_display_name(Lang::Tr, "videos", "Videos"), "Videolar");
        assert_eq!(queue_display_name(Lang::En, "default", "Genel"), "General");
        assert_eq!(queue_display_name(Lang::Tr, "default", "General"), "Genel");
        assert_eq!(queue_display_name(Lang::En, "custom", "Night"), "Night");
    }
}
