use std::net::{IpAddr, Ipv6Addr};

use reqwest::header::{HeaderMap, AUTHORIZATION, COOKIE};
use url::{Host, Url};

/// Multi-tenant hosting suffixes where distinct subdomains belong to separate sites.
pub const SHARED_HOSTING: &[&str] = &[
    "github.io",
    "gitlab.io",
    "pages.dev",
    "workers.dev",
    "r2.dev",
    "netlify.app",
    "vercel.app",
    "web.app",
    "firebaseapp.com",
    "appspot.com",
    "herokuapp.com",
    "cloudfront.net",
    "amazonaws.com",
    "azurewebsites.net",
    "blob.core.windows.net",
    "onrender.com",
    "railway.app",
    "fly.dev",
    "surge.sh",
    "glitch.me",
    "repl.co",
    "bitbucket.io",
    "readthedocs.io",
    "myshopify.com",
    "blogspot.com",
    "wordpress.com",
    "tumblr.com",
    "wixsite.com",
    "notion.site",
    "substack.com",
    "s3.amazonaws.com",
];

/// Common two-level public country suffixes.
const TWO_LEVEL_CCTLDS: &[&str] = &[
    "co.uk", "org.uk", "ac.uk", "gov.uk", "me.uk", "net.uk",
    "com.tr", "org.tr", "net.tr", "gov.tr", "edu.tr", "gen.tr", "web.tr", "bel.tr", "av.tr",
    "com.au", "net.au", "org.au", "edu.au", "gov.au",
    "co.jp", "ne.jp", "or.jp", "ac.jp", "go.jp",
    "com.br", "org.br", "net.br", "gov.br",
    "com.cn", "org.cn", "net.cn", "gov.cn",
    "com.mx", "com.ar", "co.kr", "co.in", "org.in", "net.in",
    "co.nz", "co.za", "com.sg", "com.hk", "com.tw", "co.id",
    "com.ua", "co.il", "com.pl", "com.sa", "com.eg", "com.pk",
];

/// Sites whose anti-abuse controls lock accounts on automated pre-probes or cookie replay.
pub const ACCOUNT_LOCK_SITES: &[&str] = &[
    "instagram.com",
    "threads.net",
    "facebook.com",
    "fb.com",
    "messenger.com",
    "linkedin.com",
    "netflix.com",
    "primevideo.com",
    "hotstar.com",
    "disneyplus.com",
    "hulu.com",
    "max.com",
];

const ONE_REQUEST_WINDOW_SECS: i64 = 15 * 60;

fn normalize_host(host: &str) -> String {
    host.trim()
        .trim_end_matches('.')
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase()
}

fn host_matches_domain(host: &str, domain: &str) -> bool {
    host == domain
        || (host.len() > domain.len()
            && host.ends_with(domain)
            && host.as_bytes()[host.len() - domain.len() - 1] == b'.')
}

fn parse_host_str(input: &str) -> Option<String> {
    if let Ok(u) = Url::parse(input) {
        return u.host_str().map(normalize_host);
    }
    let h = normalize_host(input);
    if h.is_empty() || h.contains('/') || h.contains(' ') {
        None
    } else {
        Some(h)
    }
}

/// Computes the registrable site boundary honoring [`SHARED_HOSTING`] and common ccTLDs.
pub fn registrable_site(host: &str) -> Option<String> {
    let norm = normalize_host(host);
    if norm.is_empty() {
        return None;
    }
    if norm.parse::<IpAddr>().is_ok() {
        return Some(norm);
    }
    let labels: Vec<&str> = norm.split('.').filter(|s| !s.is_empty()).collect();
    if labels.len() <= 2 {
        return Some(norm);
    }
    let last2 = format!("{}.{}", labels[labels.len() - 2], labels[labels.len() - 1]);
    for shared in SHARED_HOSTING {
        if host_matches_domain(&norm, shared) {
            let shared_count = shared.split('.').count();
            if labels.len() > shared_count {
                return Some(labels[labels.len() - shared_count - 1..].join("."));
            }
            return Some((*shared).to_string());
        }
    }
    if TWO_LEVEL_CCTLDS.contains(&last2.as_str()) {
        return Some(labels[labels.len() - 3..].join("."));
    }
    Some(last2)
}

/// Returns true if two URLs (or hostnames) share the same registrable site.
pub fn is_same_site(a: &str, b: &str) -> bool {
    let (Some(ha), Some(hb)) = (parse_host_str(a), parse_host_str(b)) else {
        return false;
    };
    let (Some(sa), Some(sb)) = (registrable_site(&ha), registrable_site(&hb)) else {
        return false;
    };
    sa == sb
}

/// Returns true if two URLs have the exact same origin (scheme, host, effective port).
pub fn is_same_origin(a: &str, b: &str) -> bool {
    let (Ok(ua), Ok(ub)) = (Url::parse(a), Url::parse(b)) else {
        return false;
    };
    ua.scheme().eq_ignore_ascii_case(ub.scheme())
        && ua.host_str().map(normalize_host) == ub.host_str().map(normalize_host)
        && ua.port_or_known_default() == ub.port_or_known_default()
}

fn is_scheme_downgrade(from_url: &str, to_url: &str) -> bool {
    let (Ok(uf), Ok(ut)) = (Url::parse(from_url), Url::parse(to_url)) else {
        return true;
    };
    uf.scheme().eq_ignore_ascii_case("https") && ut.scheme().eq_ignore_ascii_case("http")
}

/// Determines whether cookies from `from_url` may be attached to `to_url`.
/// Requires same site and refuses HTTPS -> HTTP downgrades.
pub fn cookies_may_go(from_url: &str, to_url: &str) -> bool {
    !is_scheme_downgrade(from_url, to_url) && is_same_site(from_url, to_url)
}

/// Blocks hop-by-hop, framing, range, conditional, proxy, and encoding headers
/// supplied by untrusted callers/extensions.
pub fn is_blocked_header(name: &str) -> bool {
    let n = name.trim().to_ascii_lowercase();
    if matches!(
        n.as_str(),
        "host"
            | "content-length"
            | "transfer-encoding"
            | "connection"
            | "accept-encoding"
            | "range"
            | "expect"
            | "te"
            | "upgrade"
            | "keep-alive"
            | "trailer"
    ) {
        return true;
    }
    n.starts_with("if-") || n.starts_with("proxy-")
}

/// Strips `Cookie` and `Authorization` headers when following a cross-origin
/// redirect or downgrading from HTTPS to HTTP.
pub fn strip_redirect_headers(headers: &mut HeaderMap, from_url: &str, to_url: &str) {
    if !is_same_origin(from_url, to_url) || is_scheme_downgrade(from_url, to_url) {
        headers.remove(COOKIE);
        headers.remove(AUTHORIZATION);
    }
}

/// Returns true for sites listed in [`ACCOUNT_LOCK_SITES`].
pub fn is_account_lock_site(url: &str) -> bool {
    let Some(host) = parse_host_str(url) else {
        return false;
    };
    ACCOUNT_LOCK_SITES
        .iter()
        .any(|site| host_matches_domain(&host, site))
}

fn is_loopback_host(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(d)) => {
            let norm = normalize_host(d);
            norm == "localhost" || norm.ends_with(".localhost")
        }
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => is_ipv6_loopback(ip),
        None => false,
    }
}

fn is_ipv6_loopback(ip: Ipv6Addr) -> bool {
    if ip.is_loopback() {
        return true;
    }
    if let Some(v4) = ip.to_ipv4_mapped() {
        return v4.is_loopback();
    }
    false
}

fn is_private_or_cgnat_host(url: &Url) -> bool {
    match url.host() {
        Some(Host::Ipv4(ip)) => {
            let oct = ip.octets();
            ip.is_private() || (oct[0] == 100 && (oct[1] & 0xc0) == 64)
        }
        Some(Host::Ipv6(ip)) => {
            if let Some(v4) = ip.to_ipv4_mapped() {
                let oct = v4.octets();
                return v4.is_private() || (oct[0] == 100 && (oct[1] & 0xc0) == 64);
            }
            // fc00::/7 Unique Local Address
            (ip.segments()[0] & 0xfe00) == 0xfc00
        }
        Some(Host::Domain(d)) => {
            let norm = normalize_host(d);
            norm.ends_with(".local") || norm.ends_with(".internal")
        }
        None => false,
    }
}

fn is_link_local_or_unspecified(url: &Url) -> bool {
    match url.host() {
        Some(Host::Ipv4(ip)) => ip.is_link_local() || ip.is_unspecified(),
        Some(Host::Ipv6(ip)) => {
            if ip.is_unspecified() {
                return true;
            }
            if let Some(v4) = ip.to_ipv4_mapped() {
                return v4.is_link_local() || v4.is_unspecified();
            }
            // fe80::/10 link-local IPv6 unicast
            (ip.segments()[0] & 0xffc0) == 0xfe80
        }
        Some(Host::Domain(d)) => {
            let norm = normalize_host(d);
            norm == "metadata.google.internal" || norm == "metadata"
        }
        None => true,
    }
}

/// Checks whether redirecting from `initial_url` to `target_url` must be blocked
/// to prevent SSRF:
/// - Rejects non-`http`/`https` schemes and invalid URLs.
/// - Always rejects link-local (`169.254.0.0/16`, `fe80::/10`), cloud metadata, and unspecified addresses.
/// - Allows loopback redirects only when the user explicitly entered a loopback `initial_url`.
/// - Allows private/CGNAT redirects only when the user explicitly entered a private/CGNAT or loopback `initial_url`.
pub fn is_ssrf_redirect_blocked(initial_url: &str, target_url: &str) -> bool {
    let (Ok(init), Ok(target)) = (Url::parse(initial_url), Url::parse(target_url)) else {
        return true;
    };
    if !matches!(target.scheme(), "http" | "https") {
        return true;
    }
    if is_link_local_or_unspecified(&target) {
        return true;
    }
    if is_loopback_host(&target) && !is_loopback_host(&init) {
        return true;
    }
    if is_private_or_cgnat_host(&target)
        && !is_private_or_cgnat_host(&init)
        && !is_loopback_host(&init)
    {
        return true;
    }
    false
}

/// Howard Hinnant's civil-to-days algorithm (days since 1970-01-01 Unix epoch).
pub fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = month as u64;
    let d = day as u64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

fn parse_sigv4_date(raw: &str) -> Option<i64> {
    let b = raw.trim().as_bytes();
    // Basic ISO-8601 UTC format: YYYYMMDDTHHMMSSZ
    if b.len() != 16 || b[8] != b'T' || b[15] != b'Z' {
        return None;
    }
    let year: i64 = std::str::from_utf8(&b[0..4]).ok()?.parse().ok()?;
    let month: u32 = std::str::from_utf8(&b[4..6]).ok()?.parse().ok()?;
    let day: u32 = std::str::from_utf8(&b[6..8]).ok()?.parse().ok()?;
    let hour: i64 = std::str::from_utf8(&b[9..11]).ok()?.parse().ok()?;
    let min: i64 = std::str::from_utf8(&b[11..13]).ok()?.parse().ok()?;
    let sec: i64 = std::str::from_utf8(&b[13..15]).ok()?.parse().ok()?;
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || min > 59
        || sec > 59
    {
        return None;
    }
    let days = days_from_civil(year, month, day);
    Some(days * 86_400 + hour * 3_600 + min * 60 + sec)
}

/// Returns true when a URL should be fetched with a single direct `GET` request
/// (avoiding separate `HEAD`/probe round-trips):
/// - Bandcamp single-use media hosts (`bcbits.com`).
/// - AWS/GCS SigV4 presigned URLs expiring within 15 minutes of `now_unix`.
pub fn one_request_only(url: &str, now_unix: i64) -> bool {
    let Ok(parsed) = Url::parse(url) else {
        return false;
    };
    if let Some(host) = parsed.host_str().map(normalize_host) {
        if host_matches_domain(&host, "bcbits.com") {
            return true;
        }
    }

    let mut amz_date: Option<String> = None;
    let mut amz_expires: Option<i64> = None;
    let mut goog_date: Option<String> = None;
    let mut goog_expires: Option<i64> = None;

    for (k, v) in parsed.query_pairs() {
        let key = k.to_ascii_lowercase();
        match key.as_str() {
            "x-amz-date" => amz_date = Some(v.into_owned()),
            "x-amz-expires" => amz_expires = v.parse::<i64>().ok(),
            "x-goog-date" => goog_date = Some(v.into_owned()),
            "x-goog-expires" => goog_expires = v.parse::<i64>().ok(),
            _ => {}
        }
    }

    for (date_opt, exp_opt) in [(amz_date, amz_expires), (goog_date, goog_expires)] {
        if let Some(expires) = exp_opt {
            match date_opt.as_deref().and_then(parse_sigv4_date) {
                Some(signed_at) => {
                    let remaining = signed_at.saturating_add(expires).saturating_sub(now_unix);
                    if remaining <= ONE_REQUEST_WINDOW_SECS {
                        return true;
                    }
                }
                None => {
                    if expires <= ONE_REQUEST_WINDOW_SECS {
                        return true;
                    }
                }
            }
        }
    }

    false
}

/// Strips embedded `user:pass@` credentials and removes CR/LF characters.
pub fn redact_url_credentials(url: &str) -> String {
    let clean: String = url.chars().filter(|&c| c != '\r' && c != '\n').collect();
    if let Ok(mut parsed) = Url::parse(&clean) {
        if !parsed.username().is_empty() || parsed.password().is_some() {
            let _ = parsed.set_username("");
            let _ = parsed.set_password(None);
        }
        return parsed.into();
    }
    clean
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::HeaderValue;

    #[test]
    fn shared_hosting_and_cctld_boundaries() {
        assert!(!is_same_site(
            "https://alice.github.io/a",
            "https://bob.github.io/b"
        ));
        assert!(is_same_site(
            "https://sub.alice.github.io/a",
            "https://alice.github.io/b"
        ));
        assert!(is_same_site(
            "https://cdn.example.com.tr/a",
            "https://www.example.com.tr/b"
        ));
        assert!(!is_same_site(
            "https://foo.com.tr/a",
            "https://bar.com.tr/b"
        ));
        assert!(!cookies_may_go(
            "https://example.com/a",
            "http://example.com/b"
        ));
        assert!(cookies_may_go(
            "https://a.example.com/1",
            "https://b.example.com/2"
        ));
    }

    #[test]
    fn blocked_and_redirect_headers() {
        assert!(is_blocked_header("Host"));
        assert!(is_blocked_header("If-Match"));
        assert!(is_blocked_header("Proxy-Authorization"));
        assert!(is_blocked_header("Accept-Encoding"));
        assert!(!is_blocked_header("Referer"));

        let mut h = HeaderMap::new();
        h.insert(COOKIE, HeaderValue::from_static("sid=1"));
        h.insert(AUTHORIZATION, HeaderValue::from_static("Bearer abc"));
        strip_redirect_headers(&mut h, "https://a.example.com/1", "https://b.example.com/2");
        assert!(h.get(COOKIE).is_none());
        assert!(h.get(AUTHORIZATION).is_none());

        let mut h2 = HeaderMap::new();
        h2.insert(COOKIE, HeaderValue::from_static("sid=1"));
        strip_redirect_headers(&mut h2, "https://a.example.com/1", "https://a.example.com/2");
        assert!(h2.get(COOKIE).is_some());
    }

    #[test]
    fn ssrf_and_account_lock_checks() {
        assert!(is_account_lock_site("https://www.instagram.com/reel/123"));
        assert!(!is_account_lock_site("https://example.com/file.zip"));

        assert!(is_ssrf_redirect_blocked(
            "https://example.com/dl",
            "http://127.0.0.1:8080/secret"
        ));
        assert!(is_ssrf_redirect_blocked(
            "https://example.com/dl",
            "http://169.254.169.254/latest/meta-data/"
        ));
        assert!(is_ssrf_redirect_blocked(
            "http://127.0.0.1:9000/a",
            "file:///C:/Windows/win.ini"
        ));
        assert!(is_ssrf_redirect_blocked(
            "http://127.0.0.1:9000/a",
            "http://169.254.169.254/"
        ));
        assert!(!is_ssrf_redirect_blocked(
            "http://127.0.0.1:9000/a",
            "http://127.0.0.1:9000/b"
        ));
        let ip_10 = format!("http://{}.{}.{}.{}/internal", 10, 0, 0, 1);
        let ip_172 = format!("http://{}.{}.{}.{}/internal", 172, 16, 5, 4);
        let ip_192_1 = format!("http://{}.{}.{}.{}/router", 192, 168, 1, 1);
        let ip_192_10 = format!("http://{}.{}.{}.{}/a", 192, 168, 1, 10);
        let ip_192_20 = format!("http://{}.{}.{}.{}/b", 192, 168, 1, 20);
        let ip_mapped = format!("http://[::ffff:{}.{}.{}.{}]/mapped", 192, 168, 1, 1);
        assert!(is_ssrf_redirect_blocked("https://example.com/dl", &ip_10));
        assert!(is_ssrf_redirect_blocked("https://example.com/dl", &ip_172));
        assert!(is_ssrf_redirect_blocked("https://example.com/dl", &ip_192_1));
        assert!(is_ssrf_redirect_blocked(
            "https://example.com/dl",
            "http://100.64.0.1/cgnat"
        ));
        assert!(is_ssrf_redirect_blocked(
            "https://example.com/dl",
            "http://[fd00::1]/ula"
        ));
        assert!(is_ssrf_redirect_blocked("https://example.com/dl", &ip_mapped));
        assert!(!is_ssrf_redirect_blocked(&ip_192_10, &ip_192_20));
    }

    #[test]
    fn one_request_and_credential_redaction() {
        assert!(one_request_only("https://t4.bcbits.com/stream/abc", 0));
        // 2026-01-01T00:00:00Z
        let jan1 = days_from_civil(2026, 1, 1) * 86_400;
        let url_soon =
            "https://bucket.s3.amazonaws.com/f?X-Amz-Date=20260101T000000Z&X-Amz-Expires=600";
        assert!(one_request_only(url_soon, jan1 + 100));
        let url_long =
            "https://bucket.s3.amazonaws.com/f?X-Amz-Date=20260101T000000Z&X-Amz-Expires=3600";
        assert!(!one_request_only(url_long, jan1));
        assert!(one_request_only(url_long, jan1 + 2800));

        assert_eq!(
            redact_url_credentials("https://user:pass@example.com/a\r\nb"),
            "https://example.com/ab"
        );
    }
}
