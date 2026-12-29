use serde::{Deserialize, Serialize};

use crate::i18n::Lang;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ErrorAction {
    #[default]
    None,
    Retry,
    RefreshLink,
    OpenSettings,
    CheckDisk,
    OpenInBrowser,
    EditAuth,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ErrorGuidance {
    pub title: String,
    pub description: String,
    pub solution: String,
    pub action: ErrorAction,
}

impl ErrorGuidance {
    fn new(title: &str, description: &str, solution: &str, action: ErrorAction) -> Self {
        Self {
            title: title.to_string(),
            description: description.to_string(),
            solution: solution.to_string(),
            action,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownloadFailure {
    Network,
    Timeout,
    Http(u16),
    LinkExpired,
    ValidatorMismatch,
    BrowserCheck,
    WebPage,
    AuthRequired,
    NoSpace,
    IoPoisoned,
    PermissionDenied,
    DiskPathMissing,
    ChecksumMismatch,
    TooManyRetries,
    ServerBusy,
    InvalidUrl,
    Cancelled,
    Other(String),
}

pub fn describe_failure(failure: &DownloadFailure) -> ErrorGuidance {
    describe_failure_lang(failure, Lang::Tr)
}

/// Maps a structured `DownloadFailure` to a localized `(title, description, solution)` guidance card.
pub fn describe_failure_lang(failure: &DownloadFailure, lang: Lang) -> ErrorGuidance {
    let en = lang.is_en();
    match failure {
        DownloadFailure::Network => {
            if en {
                ErrorGuidance::new(
                    "Connection error",
                    "Could not connect to the server or the transfer was interrupted.",
                    "Check your internet connection, VPN, or proxy settings and retry.",
                    ErrorAction::Retry,
                )
            } else {
                ErrorGuidance::new(
                    "Bağlantı hatası",
                    "Sunucuyla ağ bağlantısı kurulamadı veya aktarım sırasında kesildi.",
                    "İnternet bağlantınızı, VPN/proxy ayarlarınızı kontrol edip indirmeyi yeniden deneyin.",
                    ErrorAction::Retry,
                )
            }
        }
        DownloadFailure::Timeout => {
            if en {
                ErrorGuidance::new(
                    "Connection timed out",
                    "The server did not respond in time or data flow stalled.",
                    "The server may be busy. Try resuming the download in a few minutes.",
                    ErrorAction::Retry,
                )
            } else {
                ErrorGuidance::new(
                    "Bağlantı zaman aşımı",
                    "Sunucu belirlenen süre içinde yanıt vermedi veya veri akışı durdu.",
                    "Sunucu yoğun olabilir. Birkaç dakika sonra indirmeyi yeniden başlatın.",
                    ErrorAction::Retry,
                )
            }
        }
        DownloadFailure::Http(400) => {
            if en {
                ErrorGuidance::new(
                    "Bad request (HTTP 400)",
                    "The server rejected the download request.",
                    "Verify the URL or recapture the link from your browser.",
                    ErrorAction::RefreshLink,
                )
            } else {
                ErrorGuidance::new(
                    "Geçersiz istek (HTTP 400)",
                    "Sunucu gönderilen indirme isteğini kabul etmedi.",
                    "Bağlantının tam ve doğru olduğunu kontrol edin veya tarayıcıdan yeniden yakalayın.",
                    ErrorAction::RefreshLink,
                )
            }
        }
        DownloadFailure::Http(401) | DownloadFailure::Http(407) | DownloadFailure::AuthRequired => {
            if en {
                ErrorGuidance::new(
                    "Authentication required",
                    "The server or proxy requires a username and password for this file.",
                    "Enter credentials or sign in via your browser and recapture the link.",
                    ErrorAction::EditAuth,
                )
            } else {
                ErrorGuidance::new(
                    "Kimlik doğrulama gerekli",
                    "Sunucu veya proxy bu dosya için kullanıcı adı ve parola istiyor.",
                    "Kimlik bilgilerini girin veya dosyayı tarayıcıda oturum açtıktan sonra yakalayın.",
                    ErrorAction::EditAuth,
                )
            }
        }
        DownloadFailure::Http(403) => {
            if en {
                ErrorGuidance::new(
                    "Access denied (HTTP 403)",
                    "The server refused access; cookies or signed link may be invalid.",
                    "Reopen the source page in your browser and refresh the link, or reduce connections.",
                    ErrorAction::RefreshLink,
                )
            } else {
                ErrorGuidance::new(
                    "Erişim reddedildi (HTTP 403)",
                    "Sunucu indirmeye izin vermedi; oturum çerezi veya imzalı bağlantı geçersiz olabilir.",
                    "Dosyayı tarayıcıdan yeniden açıp bağlantıyı yenileyin ya da bağlantı sayısını düşürün.",
                    ErrorAction::RefreshLink,
                )
            }
        }
        DownloadFailure::Http(404) => {
            if en {
                ErrorGuidance::new(
                    "File not found (HTTP 404)",
                    "No file exists at this URL or it was removed.",
                    "Check the URL or obtain a fresh link from the source page.",
                    ErrorAction::RefreshLink,
                )
            } else {
                ErrorGuidance::new(
                    "Dosya bulunamadı (HTTP 404)",
                    "Sunucuda bu adrese karşılık gelen bir dosya yok veya kaldırılmış.",
                    "Bağlantının güncelliğini kontrol edin veya kaynak sayfadan yeni link alın.",
                    ErrorAction::RefreshLink,
                )
            }
        }
        DownloadFailure::Http(410) | DownloadFailure::LinkExpired => {
            if en {
                ErrorGuidance::new(
                    "Link expired",
                    "The temporary or signed download URL is no longer valid.",
                    "Refresh the link from the source page; downloaded parts are preserved.",
                    ErrorAction::RefreshLink,
                )
            } else {
                ErrorGuidance::new(
                    "Bağlantının süresi dolmuş",
                    "Geçici veya imzalı indirme bağlantısı artık geçerli değil.",
                    "Kaynak sayfadan bağlantıyı yenileyin; mevcut indirilen kısımlar korunacaktır.",
                    ErrorAction::RefreshLink,
                )
            }
        }
        DownloadFailure::Http(416) => {
            if en {
                ErrorGuidance::new(
                    "Range error (HTTP 416)",
                    "The server could not satisfy the requested byte range; the remote file may have changed.",
                    "Refresh the link or restart the download from scratch.",
                    ErrorAction::RefreshLink,
                )
            } else {
                ErrorGuidance::new(
                    "Aralık hatası (HTTP 416)",
                    "Sunucu istenen bayt aralığını sağlayamadı; uzak dosya değişmiş olabilir.",
                    "Bağlantıyı yenileyin veya indirmeyi baştan başlatın.",
                    ErrorAction::RefreshLink,
                )
            }
        }
        DownloadFailure::Http(429) | DownloadFailure::Http(503) | DownloadFailure::ServerBusy => {
            if en {
                ErrorGuidance::new(
                    "Server busy or rate limited",
                    "The server reported too many requests and asked us to slow down.",
                    "Wait a moment and retry, or lower the connection count in Settings.",
                    ErrorAction::OpenSettings,
                )
            } else {
                ErrorGuidance::new(
                    "Sunucu meşgul veya hız limiti",
                    "Sunucu çok fazla istek aldığını bildirdi ve geçici olarak bekletiyor.",
                    "Bir süre bekleyip tekrar deneyin veya ayarlardan bağlantı sayısını azaltın.",
                    ErrorAction::OpenSettings,
                )
            }
        }
        DownloadFailure::Http(code) if *code >= 500 => {
            if en {
                ErrorGuidance::new(
                    &format!("Server error (HTTP {code})"),
                    "A temporary internal error occurred on the remote server.",
                    "This is usually transient; retry in a few minutes.",
                    ErrorAction::Retry,
                )
            } else {
                ErrorGuidance::new(
                    &format!("Sunucu hatası (HTTP {code})"),
                    "Uzak sunucuda geçici bir iç hata oluştu.",
                    "Sorun genellikle geçicidir; birkaç dakika sonra yeniden deneyin.",
                    ErrorAction::Retry,
                )
            }
        }
        DownloadFailure::Http(code) if (452..=499).contains(code) => {
            if en {
                ErrorGuidance::new(
                    &format!("Temporary server block (HTTP {code})"),
                    "The server stopped the request with a non-standard status code.",
                    "Lower the connection count or wait briefly and retry.",
                    ErrorAction::Retry,
                )
            } else {
                ErrorGuidance::new(
                    &format!("Geçici sunucu engeli (HTTP {code})"),
                    "Sunucu standart dışı bir durum kodu ile isteği durdurdu.",
                    "Bağlantı sayısını düşürerek veya biraz bekleyerek yeniden deneyin.",
                    ErrorAction::Retry,
                )
            }
        }
        DownloadFailure::Http(code) => {
            if en {
                ErrorGuidance::new(
                    &format!("HTTP error ({code})"),
                    "The server returned an unexpected HTTP status code.",
                    "Check the link and retry, or open it in your browser.",
                    ErrorAction::OpenInBrowser,
                )
            } else {
                ErrorGuidance::new(
                    &format!("HTTP hatası ({code})"),
                    "Sunucu beklenmeyen bir HTTP durum kodu döndürdü.",
                    "Bağlantıyı kontrol edip yeniden deneyin veya tarayıcıda açın.",
                    ErrorAction::OpenInBrowser,
                )
            }
        }
        DownloadFailure::ValidatorMismatch => {
            if en {
                ErrorGuidance::new(
                    "Remote file changed",
                    "The remote file size, ETag, Last-Modified, or content no longer matches downloaded parts.",
                    "Stopped to prevent corruption. Restart the download from the beginning.",
                    ErrorAction::Retry,
                )
            } else {
                ErrorGuidance::new(
                    "Uzak dosya değişmiş",
                    "Sunucudaki dosyanın boyutu, ETag değeri veya içeriği önceki parçalarla uyuşmuyor.",
                    "Bozuk dosya oluşmaması için indirme durduruldu. Baştan indirmeyi başlatın.",
                    ErrorAction::Retry,
                )
            }
        }
        DownloadFailure::BrowserCheck => {
            if en {
                ErrorGuidance::new(
                    "Browser verification required",
                    "The site requires a human verification or browser check.",
                    "Open the URL in your browser, complete the check, and recapture via the extension.",
                    ErrorAction::OpenInBrowser,
                )
            } else {
                ErrorGuidance::new(
                    "Tarayıcı doğrulaması gerekli",
                    "Site insan doğrulaması veya tarayıcı kontrolü (Cloudflare vb.) istiyor.",
                    "Bağlantıyı tarayıcıda açıp doğrulamayı tamamlayın, ardından eklentiyle yakalayın.",
                    ErrorAction::OpenInBrowser,
                )
            }
        }
        DownloadFailure::WebPage => {
            if en {
                ErrorGuidance::new(
                    "Web page received instead of file",
                    "The server returned an HTML page (login or error screen) instead of a downloadable file.",
                    "Open the link in your browser, sign in, and capture the direct download link.",
                    ErrorAction::OpenInBrowser,
                )
            } else {
                ErrorGuidance::new(
                    "Dosya yerine web sayfası alındı",
                    "Sunucu beklenen dosya yerine HTML bir sayfa (giriş veya hata ekranı) gönderdi.",
                    "Bağlantıyı tarayıcıda açarak oturum açın ve doğrudan indirme bağlantısını alın.",
                    ErrorAction::OpenInBrowser,
                )
            }
        }
        DownloadFailure::NoSpace => {
            if en {
                ErrorGuidance::new(
                    "Insufficient disk space",
                    "There is not enough free space on the destination drive.",
                    "Free up disk space or choose another download folder in Settings.",
                    ErrorAction::CheckDisk,
                )
            } else {
                ErrorGuidance::new(
                    "Disk alanı yetersiz",
                    "Hedef sürücüde bu dosyayı kaydetmek için yeterli boş yer yok.",
                    "Diskte yer açın veya ayarlardan farklı bir indirme klasörü seçin.",
                    ErrorAction::CheckDisk,
                )
            }
        }
        DownloadFailure::IoPoisoned => {
            if en {
                ErrorGuidance::new(
                    "Disk write error",
                    "A hardware, disconnected drive, or OS error occurred while writing the file.",
                    "Ensure the drive is connected and healthy, then retry.",
                    ErrorAction::CheckDisk,
                )
            } else {
                ErrorGuidance::new(
                    "Disk yazma hatası",
                    "Dosyaya yazılırken donanım, çıkarılan sürücü veya sistem hatası oluştu.",
                    "Sürücünün bağlı olduğundan ve sağlıklı çalıştığından emin olup tekrar deneyin.",
                    ErrorAction::CheckDisk,
                )
            }
        }
        DownloadFailure::PermissionDenied => {
            if en {
                ErrorGuidance::new(
                    "Permission denied",
                    "Cannot write to the destination file or folder; it may be locked by another app.",
                    "Close programs using the file or pick a writable folder in Settings.",
                    ErrorAction::OpenSettings,
                )
            } else {
                ErrorGuidance::new(
                    "Dosya erişim izni yok",
                    "Hedef klasöre veya dosyaya yazma izni alınamadı; dosya başka bir programda açık olabilir.",
                    "Dosyayı kullanan programı kapatın veya yazma izni olan bir klasör seçin.",
                    ErrorAction::OpenSettings,
                )
            }
        }
        DownloadFailure::DiskPathMissing => {
            if en {
                ErrorGuidance::new(
                    "Folder not found",
                    "The destination download folder or drive is no longer accessible.",
                    "Reconnect the removable drive or select a valid folder in Settings.",
                    ErrorAction::OpenSettings,
                )
            } else {
                ErrorGuidance::new(
                    "Klasör bulunamadı",
                    "Hedef indirme klasörü veya sürücü artık erişilebilir değil.",
                    "Çıkarılabilir sürücüyü takın ya da ayarlardan geçerli bir klasör belirleyin.",
                    ErrorAction::OpenSettings,
                )
            }
        }
        DownloadFailure::ChecksumMismatch => {
            if en {
                ErrorGuidance::new(
                    "Checksum mismatch",
                    "The downloaded file hash does not match the expected checksum.",
                    "Do not use this file. Download it again from a trusted source.",
                    ErrorAction::Retry,
                )
            } else {
                ErrorGuidance::new(
                    "Sağlama toplamı (checksum) uyuşmuyor",
                    "İndirilen dosyanın özeti beklenen değerle eşleşmedi; dosya bozuk veya değiştirilmiş olabilir.",
                    "Dosyayı kullanmayın. Güvenilir bir kaynaktan tekrar indirin.",
                    ErrorAction::Retry,
                )
            }
        }
        DownloadFailure::TooManyRetries => {
            if en {
                ErrorGuidance::new(
                    "Too many retries",
                    "The download could not complete after repeated attempts.",
                    "Check network stability and retry later.",
                    ErrorAction::Retry,
                )
            } else {
                ErrorGuidance::new(
                    "Çok fazla deneme yapıldı",
                    "Ardışık yeniden denemeler boyunca indirme tamamlanamadı.",
                    "Ağ kararlılığını kontrol edip daha sonra yeniden deneyin.",
                    ErrorAction::Retry,
                )
            }
        }
        DownloadFailure::InvalidUrl => {
            if en {
                ErrorGuidance::new(
                    "Invalid download URL",
                    "The URL is not a supported http:// or https:// address.",
                    "Verify the URL starts with http:// or https://.",
                    ErrorAction::None,
                )
            } else {
                ErrorGuidance::new(
                    "Geçersiz indirme adresi",
                    "Girilen bağlantı desteklenen bir http:// veya https:// URL formatında değil.",
                    "Adresin başında http:// veya https:// bulunduğunu doğrulayın.",
                    ErrorAction::None,
                )
            }
        }
        DownloadFailure::Cancelled => {
            if en {
                ErrorGuidance::new(
                    "Download cancelled",
                    "The download was stopped by the user.",
                    "You can re-add the download if needed.",
                    ErrorAction::None,
                )
            } else {
                ErrorGuidance::new(
                    "İndirme iptal edildi",
                    "İşlem kullanıcı tarafından durduruldu.",
                    "Gerekirse indirmeyi yeniden ekleyebilirsiniz.",
                    ErrorAction::None,
                )
            }
        }
        DownloadFailure::Other(detail) => {
            let trimmed = detail.trim();
            if en {
                let desc = if trimmed.is_empty() {
                    "An unexpected error occurred during the download."
                } else {
                    trimmed
                };
                ErrorGuidance::new(
                    "Download error",
                    desc,
                    "If the issue persists, refresh the link or open it in your browser.",
                    ErrorAction::Retry,
                )
            } else {
                let desc = if trimmed.is_empty() {
                    "İndirme sırasında beklenmeyen bir hata oluştu."
                } else {
                    trimmed
                };
                ErrorGuidance::new(
                    "İndirme hatası",
                    desc,
                    "Sorun sürerse bağlantıyı yenileyin veya tarayıcıda açmayı deneyin.",
                    ErrorAction::Retry,
                )
            }
        }
    }
}

pub fn describe_error_text(msg: &str) -> ErrorGuidance {
    describe_error_text_lang(msg, Lang::Tr)
}

pub fn describe_error_text_lang(msg: &str, lang: Lang) -> ErrorGuidance {
    describe_failure_lang(&failure_from_text(msg, lang), lang)
}

/// True for failures that usually go away on their own (network down, busy server).
pub fn is_transient(err: &super::EngineError) -> bool {
    let text = match err {
        super::EngineError::Http(e) => return !e.is_builder() && !e.is_redirect(),
        super::EngineError::Message(text) => text,
        _ => return false,
    };
    match failure_from_text(text, Lang::Tr) {
        DownloadFailure::Timeout | DownloadFailure::ServerBusy | DownloadFailure::TooManyRetries => {
            true
        }
        DownloadFailure::Http(code) => matches!(code, 408 | 429 | 500..=599),
        DownloadFailure::Network => {
            let lower = text.to_lowercase();
            ["bağlantı", "connection", "network", "dns"]
                .iter()
                .any(|word| lower.contains(word))
        }
        _ => false,
    }
}

fn failure_from_text(msg: &str, lang: Lang) -> DownloadFailure {
    let lower = lang.lowercase(msg);
    let ascii = msg.to_ascii_lowercase();
    let has = |needle: &str| lower.contains(needle) || ascii.contains(needle);

    if has("not enough space")
        || has("no space left")
        || has("disk full")
        || has("disk alanı")
        || has("yer yok")
    {
        DownloadFailure::NoSpace
    } else if has("kimlik doğrulama")
        || has("authentication required")
        || has("proxy auth")
        || has("unauthorized")
        || has("http 401")
        || has("http 407")
    {
        DownloadFailure::AuthRequired
    } else if has("last-modified")
        || has("dosya boyutu")
        || has("etag")
        || has("validator")
        || has("overlap")
        || has("range isteğini yok saydı")
        || has("değişmiş")
        || has("değişti")
    {
        DownloadFailure::ValidatorMismatch
    } else if has("checksum") || has("sağlama toplamı") || has("uyuşmuyor") {
        DownloadFailure::ChecksumMismatch
    } else if has("web page") || has("web sayfası") || has("text/html") {
        DownloadFailure::WebPage
    } else if has("cloudflare")
        || has("captcha")
        || has("tarayıcı doğrulama")
        || has("browser check")
    {
        DownloadFailure::BrowserCheck
    } else if has("expired") || has("süresi dolmuş") {
        DownloadFailure::LinkExpired
    } else if has("permission denied")
        || has("access is denied")
        || has("erişim engellendi")
        || has("izin")
    {
        DownloadFailure::PermissionDenied
    } else if has("cannot find the path")
        || has("klasör bulunamadı")
        || has("system cannot find")
    {
        DownloadFailure::DiskPathMissing
    } else if has("poisoned") || has("ruined") || has("disk yazma") {
        DownloadFailure::IoPoisoned
    } else if has("timed out") || has("timeout") || has("zaman aşımı") {
        DownloadFailure::Timeout
    } else if has("too many retries") || has("deneme süresi doldu") {
        DownloadFailure::TooManyRetries
    } else if has("server busy") || has("sunucu meşgul") {
        DownloadFailure::ServerBusy
    } else if has("invalid url") || has("geçersiz url") || has("geçersiz adres") {
        DownloadFailure::InvalidUrl
    } else if has("cancelled") || has("canceled") || has("iptal") {
        DownloadFailure::Cancelled
    } else if let Some(code) = extract_http_status(&ascii) {
        DownloadFailure::Http(code)
    } else if has("connection")
        || has("dns")
        || has("network")
        || has("reset")
        || has("ağ")
        || has("bağlantı")
    {
        DownloadFailure::Network
    } else {
        DownloadFailure::Other(msg.to_string())
    }
}

/// Anchored HTTP status code extractor: matches `HTTP 403`, `HTTP/1.1 503`, `status 404`
/// without falsely matching digits embedded inside URLs like `https://example.com/500/file`.
fn extract_http_status(lower: &str) -> Option<u16> {
    let bytes = lower.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let rest = &lower[i..];
        let after_prefix = rest
            .strip_prefix("http/1.1 ")
            .or_else(|| rest.strip_prefix("http/1.0 "))
            .or_else(|| rest.strip_prefix("http/2 "))
            .or_else(|| rest.strip_prefix("http/3 "))
            .or_else(|| rest.strip_prefix("http "))
            .or_else(|| rest.strip_prefix("http: "))
            .or_else(|| rest.strip_prefix("status "))
            .or_else(|| rest.strip_prefix("status: "));
        if let Some(after) = after_prefix {
            let trimmed = after.trim_start();
            if trimmed.len() >= 3 && trimmed.as_bytes()[..3].iter().all(|b| b.is_ascii_digit()) {
                let fourth_is_digit = trimmed.as_bytes().get(3).is_some_and(|b| b.is_ascii_digit());
                if !fourth_is_digit {
                    if let Ok(code) = trimmed[..3].parse::<u16>() {
                        if (400..=599).contains(&code) {
                            return Some(code);
                        }
                    }
                }
            }
        }
        i += 1;
        while i < bytes.len() && !lower.is_char_boundary(i) {
            i += 1;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describes_structured_failures_in_both_languages() {
        let g = describe_failure(&DownloadFailure::NoSpace);
        assert_eq!(g.action, ErrorAction::CheckDisk);
        assert!(g.title.contains("Disk"));

        let g_en = describe_failure_lang(&DownloadFailure::NoSpace, Lang::En);
        assert_eq!(g_en.action, ErrorAction::CheckDisk);
        assert!(g_en.title.contains("Insufficient"));

        let g403 = describe_failure(&DownloadFailure::Http(403));
        assert_eq!(g403.action, ErrorAction::RefreshLink);
        assert!(g403.title.contains("403"));

        let g429 = describe_failure(&DownloadFailure::Http(429));
        assert_eq!(g429.action, ErrorAction::OpenSettings);

        let g470 = describe_failure(&DownloadFailure::Http(470));
        assert_eq!(g470.action, ErrorAction::Retry);
        assert!(g470.title.contains("470"));
    }

    #[test]
    fn describes_raw_error_texts_without_misclassifying() {
        assert_eq!(
            describe_error_text("HTTP 404 Not Found").action,
            ErrorAction::RefreshLink
        );
        assert_eq!(
            describe_error_text("HTTP/1.1 503 Service Unavailable").action,
            ErrorAction::OpenSettings
        );
        assert_eq!(
            describe_error_text("Kimlik doğrulama gerekli").action,
            ErrorAction::EditAuth
        );
        assert_eq!(
            describe_error_text("Last-Modified doğrulayıcısı uyuşmuyor").action,
            ErrorAction::Retry
        );
        assert_eq!(
            describe_error_text("Dosya boyutu uyuşmuyor").action,
            ErrorAction::Retry
        );
        assert_eq!(
            describe_error_text("There is not enough space on the disk").action,
            ErrorAction::CheckDisk
        );
        assert_eq!(
            describe_error_text("Sunucu text/html döndürdü").action,
            ErrorAction::OpenInBrowser
        );
        assert_eq!(
            describe_error_text("request timed out").action,
            ErrorAction::Retry
        );
        assert_eq!(
            describe_error_text("Checksum uyuşmuyor").title,
            "Sağlama toplamı (checksum) uyuşmuyor"
        );
        assert_eq!(
            extract_http_status("error fetching https://example.com/500/archive.zip"),
            None
        );
    }

    #[test]
    fn stored_turkish_errors_get_english_titles() {
        for (raw, title) in [
            ("HTTP 404", "File not found (HTTP 404)"),
            ("Dosya bulunamadı (HTTP 404)", "File not found (HTTP 404)"),
            ("Dosya boyutu uyuşmuyor", "Remote file changed"),
            ("Bağlantı hatası", "Connection error"),
            ("", "Download error"),
        ] {
            assert_eq!(describe_error_text_lang(raw, Lang::En).title, title);
        }
    }

    #[test]
    fn other_preserves_custom_message() {
        let g = describe_failure(&DownloadFailure::Other("Özel hata detayı".into()));
        assert_eq!(g.description, "Özel hata detayı");
    }
}
