use serde::{Deserialize, Serialize};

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

/// Maps a structured `DownloadFailure` to a concise Turkish `(Başlık, Açıklama, Çözüm)` triple.
pub fn describe_failure(failure: &DownloadFailure) -> ErrorGuidance {
    match failure {
        DownloadFailure::Network => ErrorGuidance::new(
            "Bağlantı hatası",
            "Sunucuyla ağ bağlantısı kurulamadı veya aktarım sırasında kesildi.",
            "İnternet bağlantınızı, VPN/proxy ayarlarınızı kontrol edip indirmeyi yeniden deneyin.",
            ErrorAction::Retry,
        ),
        DownloadFailure::Timeout => ErrorGuidance::new(
            "Bağlantı zaman aşımı",
            "Sunucu belirlenen süre içinde yanıt vermedi veya veri akışı durdu.",
            "Sunucu yoğun olabilir. Birkaç dakika sonra indirmeyi yeniden başlatın.",
            ErrorAction::Retry,
        ),
        DownloadFailure::Http(400) => ErrorGuidance::new(
            "Geçersiz istek (HTTP 400)",
            "Sunucu gönderilen indirme isteğini kabul etmedi.",
            "Bağlantının tam ve doğru olduğunu kontrol edin veya tarayıcıdan yeniden yakalayın.",
            ErrorAction::RefreshLink,
        ),
        DownloadFailure::Http(401) | DownloadFailure::Http(407) | DownloadFailure::AuthRequired => {
            ErrorGuidance::new(
                "Kimlik doğrulama gerekli",
                "Sunucu veya proxy bu dosya için kullanıcı adı ve parola istiyor.",
                "Kimlik bilgilerini girin veya dosyayı tarayıcıda oturum açtıktan sonra yakalayın.",
                ErrorAction::EditAuth,
            )
        }
        DownloadFailure::Http(403) => ErrorGuidance::new(
            "Erişim reddedildi (HTTP 403)",
            "Sunucu indirmeye izin vermedi; oturum çerezi veya imzalı bağlantı geçersiz olabilir.",
            "Dosyayı tarayıcıdan yeniden açıp bağlantıyı yenileyin ya da bağlantı sayısını düşürün.",
            ErrorAction::RefreshLink,
        ),
        DownloadFailure::Http(404) => ErrorGuidance::new(
            "Dosya bulunamadı (HTTP 404)",
            "Sunucuda bu adrese karşılık gelen bir dosya yok veya kaldırılmış.",
            "Bağlantının güncelliğini kontrol edin veya kaynak sayfadan yeni link alın.",
            ErrorAction::RefreshLink,
        ),
        DownloadFailure::Http(410) | DownloadFailure::LinkExpired => ErrorGuidance::new(
            "Bağlantının süresi dolmuş",
            "Geçici veya imzalı indirme bağlantısı artık geçerli değil.",
            "Kaynak sayfadan bağlantıyı yenileyin; mevcut indirilen kısımlar korunacaktır.",
            ErrorAction::RefreshLink,
        ),
        DownloadFailure::Http(416) => ErrorGuidance::new(
            "Aralık hatası (HTTP 416)",
            "Sunucu istenen bayt aralığını sağlayamadı; uzak dosya değişmiş olabilir.",
            "Bağlantıyı yenileyin veya indirmeyi baştan başlatın.",
            ErrorAction::RefreshLink,
        ),
        DownloadFailure::Http(429) | DownloadFailure::Http(503) | DownloadFailure::ServerBusy => {
            ErrorGuidance::new(
                "Sunucu meşgul veya hız limiti",
                "Sunucu çok fazla istek aldığını bildirdi ve geçici olarak bekletiyor.",
                "Bir süre bekleyip tekrar deneyin veya ayarlardan bağlantı sayısını azaltın.",
                ErrorAction::OpenSettings,
            )
        }
        DownloadFailure::Http(code) if *code >= 500 => ErrorGuidance::new(
            &format!("Sunucu hatası (HTTP {code})"),
            "Uzak sunucuda geçici bir iç hata oluştu.",
            "Sorun genellikle geçicidir; birkaç dakika sonra yeniden deneyin.",
            ErrorAction::Retry,
        ),
        DownloadFailure::Http(code) if (452..=499).contains(code) => ErrorGuidance::new(
            &format!("Geçici sunucu engeli (HTTP {code})"),
            "Sunucu standart dışı bir durum kodu ile isteği durdurdu.",
            "Bağlantı sayısını düşürerek veya biraz bekleyerek yeniden deneyin.",
            ErrorAction::Retry,
        ),
        DownloadFailure::Http(code) => ErrorGuidance::new(
            &format!("HTTP hatası ({code})"),
            "Sunucu beklenmeyen bir HTTP durum kodu döndürdü.",
            "Bağlantıyı kontrol edip yeniden deneyin veya tarayıcıda açın.",
            ErrorAction::OpenInBrowser,
        ),
        DownloadFailure::ValidatorMismatch => ErrorGuidance::new(
            "Uzak dosya değişmiş",
            "Sunucudaki dosyanın boyutu, ETag değeri veya içeriği önceki parçalarla uyuşmuyor.",
            "Bozuk dosya oluşmaması için indirme durduruldu. Baştan indirmeyi başlatın.",
            ErrorAction::Retry,
        ),
        DownloadFailure::BrowserCheck => ErrorGuidance::new(
            "Tarayıcı doğrulaması gerekli",
            "Site insan doğrulaması veya tarayıcı kontrolü (Cloudflare vb.) istiyor.",
            "Bağlantıyı tarayıcıda açıp doğrulamayı tamamlayın, ardından eklentiyle yakalayın.",
            ErrorAction::OpenInBrowser,
        ),
        DownloadFailure::WebPage => ErrorGuidance::new(
            "Dosya yerine web sayfası alındı",
            "Sunucu beklenen dosya yerine HTML bir sayfa (giriş veya hata ekranı) gönderdi.",
            "Bağlantıyı tarayıcıda açarak oturum açın ve doğrudan indirme bağlantısını alın.",
            ErrorAction::OpenInBrowser,
        ),
        DownloadFailure::NoSpace => ErrorGuidance::new(
            "Disk alanı yetersiz",
            "Hedef sürücüde bu dosyayı kaydetmek için yeterli boş yer yok.",
            "Diskte yer açın veya ayarlardan farklı bir indirme klasörü seçin.",
            ErrorAction::CheckDisk,
        ),
        DownloadFailure::IoPoisoned => ErrorGuidance::new(
            "Disk yazma hatası",
            "Dosyaya yazılırken donanım, çıkarılan sürücü veya sistem hatası oluştu.",
            "Sürücünün bağlı olduğundan ve sağlıklı çalıştığından emin olup tekrar deneyin.",
            ErrorAction::CheckDisk,
        ),
        DownloadFailure::PermissionDenied => ErrorGuidance::new(
            "Dosya erişim izni yok",
            "Hedef klasöre veya dosyaya yazma izni alınamadı; dosya başka bir programda açık olabilir.",
            "Dosyayı kullanan programı kapatın veya yazma izni olan bir klasör seçin.",
            ErrorAction::OpenSettings,
        ),
        DownloadFailure::DiskPathMissing => ErrorGuidance::new(
            "Klasör bulunamadı",
            "Hedef indirme klasörü veya sürücü artık erişilebilir değil.",
            "Çıkarılabilir sürücüyü takın ya da ayarlardan geçerli bir klasör belirleyin.",
            ErrorAction::OpenSettings,
        ),
        DownloadFailure::ChecksumMismatch => ErrorGuidance::new(
            "Sağlama toplamı (checksum) uyuşmuyor",
            "İndirilen dosyanın özeti beklenen değerle eşleşmedi; dosya bozuk veya değiştirilmiş olabilir.",
            "Dosyayı kullanmayın. Güvenilir bir kaynaktan tekrar indirin.",
            ErrorAction::Retry,
        ),
        DownloadFailure::TooManyRetries => ErrorGuidance::new(
            "Çok fazla deneme yapıldı",
            "Ardışık yeniden denemeler boyunca indirme tamamlanamadı.",
            "Ağ kararlılığını kontrol edip daha sonra yeniden deneyin.",
            ErrorAction::Retry,
        ),
        DownloadFailure::InvalidUrl => ErrorGuidance::new(
            "Geçersiz indirme adresi",
            "Girilen bağlantı desteklenen bir http:// veya https:// URL formatında değil.",
            "Adresin başında http:// veya https:// bulunduğunu doğrulayın.",
            ErrorAction::None,
        ),
        DownloadFailure::Cancelled => ErrorGuidance::new(
            "İndirme iptal edildi",
            "İşlem kullanıcı tarafından durduruldu.",
            "Gerekirse indirmeyi yeniden ekleyebilirsiniz.",
            ErrorAction::None,
        ),
        DownloadFailure::Other(detail) => {
            let trimmed = detail.trim();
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

/// Best-effort mapper from a raw error string (e.g., persisted DB error message) to Turkish guidance.
pub fn describe_error_text(msg: &str) -> ErrorGuidance {
    let lower = msg.to_ascii_lowercase();
    let failure = if lower.contains("not enough space")
        || lower.contains("no space left")
        || lower.contains("disk full")
        || lower.contains("disk alanı")
        || lower.contains("yer yok")
    {
        DownloadFailure::NoSpace
    } else if lower.contains("checksum") || lower.contains("sağlama toplamı") || lower.contains("uyuşmuyor") {
        if lower.contains("etag") || lower.contains("validator") || lower.contains("değişmiş") {
            DownloadFailure::ValidatorMismatch
        } else {
            DownloadFailure::ChecksumMismatch
        }
    } else if lower.contains("etag") || lower.contains("validator") || lower.contains("overlap") || lower.contains("range isteğini yok saydı") {
        DownloadFailure::ValidatorMismatch
    } else if lower.contains("web page") || lower.contains("web sayfası") || lower.contains("text/html") {
        DownloadFailure::WebPage
    } else if lower.contains("cloudflare") || lower.contains("captcha") || lower.contains("tarayıcı doğrulama") || lower.contains("browser check") {
        DownloadFailure::BrowserCheck
    } else if lower.contains("expired") || lower.contains("süresi dolmuş") {
        DownloadFailure::LinkExpired
    } else if lower.contains("permission denied") || lower.contains("access is denied") || lower.contains("erişim engellendi") || lower.contains("izin") {
        DownloadFailure::PermissionDenied
    } else if lower.contains("cannot find the path") || lower.contains("klasör bulunamadı") || lower.contains("system cannot find") {
        DownloadFailure::DiskPathMissing
    } else if lower.contains("poisoned") || lower.contains("ruined") || lower.contains("disk yazma") {
        DownloadFailure::IoPoisoned
    } else if lower.contains("timed out") || lower.contains("timeout") || lower.contains("zaman aşımı") {
        DownloadFailure::Timeout
    } else if lower.contains("too many retries") || lower.contains("deneme süresi doldu") {
        DownloadFailure::TooManyRetries
    } else if lower.contains("server busy") || lower.contains("sunucu meşgul") {
        DownloadFailure::ServerBusy
    } else if lower.contains("invalid url") || lower.contains("geçersiz url") || lower.contains("geçersiz adres") {
        DownloadFailure::InvalidUrl
    } else if lower.contains("cancelled") || lower.contains("iptal") {
        DownloadFailure::Cancelled
    } else if let Some(code) = extract_http_status(&lower) {
        DownloadFailure::Http(code)
    } else if lower.contains("connection")
        || lower.contains("dns")
        || lower.contains("network")
        || lower.contains("reset")
        || lower.contains("ağ")
        || lower.contains("bağlantı")
    {
        DownloadFailure::Network
    } else {
        DownloadFailure::Other(msg.to_string())
    };
    describe_failure(&failure)
}

fn extract_http_status(lower: &str) -> Option<u16> {
    let idx = lower.find("http")?;
    let rest = &lower[idx + 4..];
    let digits: String = rest
        .chars()
        .skip_while(|c| *c == ' ' || *c == ':' || *c == '/')
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(|c| c.is_ascii_digit())
        .collect();
    // Guard against "http/1.1 403" by checking if first token is 1 or 2.
    if digits.len() == 3 {
        let code: u16 = digits.parse().ok()?;
        if (400..=599).contains(&code) {
            return Some(code);
        }
    }
    // Search any standalone 3-digit HTTP error code after "http".
    for part in rest.split(|c: char| !c.is_ascii_digit()) {
        if part.len() == 3 {
            if let Ok(code) = part.parse::<u16>() {
                if (400..=599).contains(&code) {
                    return Some(code);
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describes_structured_failures_in_turkish() {
        let g = describe_failure(&DownloadFailure::NoSpace);
        assert_eq!(g.action, ErrorAction::CheckDisk);
        assert!(g.title.contains("Disk"));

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
    fn describes_raw_error_texts() {
        assert_eq!(
            describe_error_text("HTTP 404 Not Found").action,
            ErrorAction::RefreshLink
        );
        assert_eq!(
            describe_error_text("HTTP/1.1 503 Service Unavailable").action,
            ErrorAction::OpenSettings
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
    }

    #[test]
    fn other_preserves_custom_message() {
        let g = describe_failure(&DownloadFailure::Other("Özel hata detayı".into()));
        assert_eq!(g.description, "Özel hata detayı");
    }
}
