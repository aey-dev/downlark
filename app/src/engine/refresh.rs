use std::time::{Duration, Instant};

use reqwest::header::{
    HeaderMap, HeaderValue, ACCEPT_ENCODING, CONTENT_RANGE, COOKIE, ETAG, LAST_MODIFIED, RANGE,
    USER_AGENT,
};
use reqwest::Client;

use super::checksum::extract_whole_file_md5;

/// Minimum cooldown between automatic link refresh attempts.
pub const MIN_REFRESH_INTERVAL: Duration = Duration::from_secs(30);

/// Duration a failing mirror is benched before being retried.
pub const MIRROR_BENCH: Duration = Duration::from_secs(60);

#[derive(Debug, Clone)]
pub struct RefreshedTarget {
    pub final_url: String,
    pub total_size: Option<u64>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub whole_file_md5: Option<String>,
}

/// Tracks automatic refresh eligibility for short-lived signed links.
#[derive(Debug, Clone)]
pub struct LinkRefresher {
    pub source_url: Option<String>,
    source_cookie: Option<String>,
    last_attempt: Option<Instant>,
    last_downloaded: u64,
    min_interval: Duration,
}

impl Default for LinkRefresher {
    fn default() -> Self {
        Self::new(None, None)
    }
}

impl LinkRefresher {
    pub fn new(source_url: Option<String>, source_cookie: Option<String>) -> Self {
        Self {
            source_url,
            source_cookie,
            last_attempt: None,
            last_downloaded: 0,
            min_interval: MIN_REFRESH_INTERVAL,
        }
    }

    /// Returns `true` only when a source URL exists AND (either never attempted,
    /// or cooldown elapsed AND forward progress occurred since the last attempt).
    pub fn can_auto_refresh(&self, downloaded: u64) -> bool {
        self.can_auto_refresh_at(downloaded, Instant::now())
    }

    pub fn can_auto_refresh_at(&self, downloaded: u64, now: Instant) -> bool {
        if self.source_url.as_deref().unwrap_or("").trim().is_empty() {
            return false;
        }
        let Some(last) = self.last_attempt else {
            return true;
        };
        now.saturating_duration_since(last) >= self.min_interval && downloaded > self.last_downloaded
    }

    pub fn mark_attempt(&mut self, downloaded: u64) {
        self.mark_attempt_at(downloaded, Instant::now());
    }

    pub fn mark_attempt_at(&mut self, downloaded: u64, now: Instant) {
        self.last_attempt = Some(now);
        self.last_downloaded = downloaded;
    }

    /// Builds headers scoped strictly to the configured `source_url` host.
    pub fn source_headers(&self, target_url: &str, user_agent: Option<&str>) -> HeaderMap {
        let mut headers = HeaderMap::new();
        if let (Some(src), Some(cookie)) = (self.source_url.as_deref(), self.source_cookie.as_deref())
        {
            if !cookie.is_empty() && same_host(src, target_url) {
                if let Ok(val) = HeaderValue::from_str(cookie) {
                    headers.insert(COOKIE, val);
                }
            }
        }
        if let Some(ua) = user_agent.filter(|s| !s.is_empty()) {
            if let Ok(val) = HeaderValue::from_str(ua) {
                headers.insert(USER_AGENT, val);
            }
        }
        headers
    }
}

/// Validates a refreshed URL using `Range: bytes=0-0` before resuming existing segments.
pub async fn probe_refreshed_url(
    client: &Client,
    new_url: &str,
    headers: &HeaderMap,
    expected_total: Option<u64>,
    expected_last_modified: Option<&str>,
    expected_etag: Option<&str>,
) -> Result<RefreshedTarget, String> {
    let req = client
        .get(new_url)
        .headers(headers.clone())
        .header(ACCEPT_ENCODING, "identity")
        .header(RANGE, "bytes=0-0");
    let resp = req.send().await.map_err(|e| e.to_string())?;
    let status = resp.status().as_u16();
    if status != 206 && status != 200 {
        return Err(format!("HTTP {status}"));
    }

    let final_url = resp.url().to_string();
    let rh = resp.headers();
    let total_size = if status == 206 {
        rh.get(CONTENT_RANGE)
            .and_then(|v| v.to_str().ok())
            .and_then(parse_total_from_content_range)
    } else {
        rh.get(reqwest::header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok())
    };
    let etag = rh
        .get(ETAG)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string());
    let last_modified = rh
        .get(LAST_MODIFIED)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string());
    let whole_file_md5 = extract_whole_file_md5(rh);

    if let (Some(exp), Some(got)) = (expected_total, total_size) {
        if exp != got {
            return Err(format!(
                "Dosya boyutu uyuşmuyor (beklenen {exp}, gelen {got})"
            ));
        }
    }
    if let (Some(exp_lm), Some(got_lm)) = (expected_last_modified, last_modified.as_deref()) {
        if !exp_lm.is_empty() && exp_lm != got_lm {
            return Err("Last-Modified doğrulayıcısı uyuşmuyor".into());
        }
    }
    if let (Some(exp_et), Some(got_et)) = (expected_etag, etag.as_deref()) {
        if is_strong_etag(exp_et) && is_strong_etag(got_et) && exp_et != got_et {
            return Err("ETag doğrulayıcısı uyuşmuyor".into());
        }
    }

    // Drop stream promptly; we only needed the headers.
    drop(resp);

    Ok(RefreshedTarget {
        final_url,
        total_size,
        etag,
        last_modified,
        whole_file_md5,
    })
}

#[derive(Debug, Clone)]
pub struct MirrorState {
    pub url: String,
    pub verified: bool,
    pub benched_until: Option<Instant>,
}

/// Manages verified fallback mirrors with 60 s failure benching and round-robin selection.
#[derive(Debug, Clone)]
pub struct MirrorPool {
    pub primary: String,
    pub mirrors: Vec<MirrorState>,
    bench_duration: Duration,
}

impl MirrorPool {
    pub fn new(primary: impl Into<String>, mirror_urls: impl IntoIterator<Item = String>) -> Self {
        let primary = primary.into();
        let mut mirrors = Vec::new();
        for url in mirror_urls {
            let trimmed = url.trim().to_string();
            if !trimmed.is_empty() && trimmed != primary && !mirrors.iter().any(|m: &MirrorState| m.url == trimmed) {
                mirrors.push(MirrorState {
                    url: trimmed,
                    verified: false,
                    benched_until: None,
                });
            }
        }
        Self {
            primary,
            mirrors,
            bench_duration: MIRROR_BENCH,
        }
    }

    /// Picks a verified, unbenched mirror round-robin by `worker_id`, falling back to `primary`.
    pub fn pick(&self, worker_id: usize) -> &str {
        self.pick_at(worker_id, Instant::now())
    }

    pub fn pick_at(&self, worker_id: usize, now: Instant) -> &str {
        let mut candidates: Vec<&str> = Vec::with_capacity(self.mirrors.len() + 1);
        candidates.push(&self.primary);
        for m in &self.mirrors {
            let benched = m.benched_until.map(|until| now < until).unwrap_or(false);
            if m.verified && !benched {
                candidates.push(&m.url);
            }
        }
        candidates[worker_id % candidates.len()]
    }

    pub fn mark_verified(&mut self, idx: usize) {
        if let Some(m) = self.mirrors.get_mut(idx) {
            m.verified = true;
            m.benched_until = None;
        }
    }

    pub fn bench(&mut self, idx: usize) {
        self.bench_at(idx, Instant::now());
    }

    pub fn bench_at(&mut self, idx: usize, now: Instant) {
        if let Some(m) = self.mirrors.get_mut(idx) {
            m.benched_until = Some(now + self.bench_duration);
        }
    }

    /// Validates that a mirror serves the exact same object as the primary target.
    pub fn validate_mirror(
        primary_total: Option<u64>,
        primary_last_modified: Option<&str>,
        primary_md5: Option<&str>,
        mirror: &RefreshedTarget,
    ) -> Result<(), String> {
        let exp_total = primary_total.ok_or_else(|| "Ana dosyanın boyutu bilinmiyor".to_string())?;
        let got_total = mirror
            .total_size
            .ok_or_else(|| "Mirror dosya boyutu bildirmedi".to_string())?;
        if exp_total != got_total {
            return Err("Mirror dosya boyutu uyuşmuyor".into());
        }

        if let (Some(p_md5), Some(m_md5)) = (primary_md5, mirror.whole_file_md5.as_deref()) {
            if !p_md5.is_empty() && !m_md5.is_empty() {
                if p_md5.eq_ignore_ascii_case(m_md5) {
                    return Ok(());
                }
                return Err("Mirror MD5 özeti uyuşmuyor".into());
            }
        }

        if let (Some(p_lm), Some(m_lm)) = (primary_last_modified, mirror.last_modified.as_deref()) {
            if !p_lm.is_empty() && p_lm == m_lm {
                return Ok(());
            }
            return Err("Mirror Last-Modified değeri uyuşmuyor".into());
        }

        Err("Mirror için doğrulayıcı (Last-Modified veya whole_file_md5) yok".into())
    }
}

fn parse_total_from_content_range(value: &str) -> Option<u64> {
    let (_, total_part) = value.rsplit_once('/')?;
    let total = total_part.trim();
    if total == "*" {
        return None;
    }
    total.parse::<u64>().ok()
}

fn is_strong_etag(etag: &str) -> bool {
    let trimmed = etag.trim();
    !trimmed.is_empty() && !trimmed.starts_with("W/") && !trimmed.starts_with("w/")
}

fn same_host(a: &str, b: &str) -> bool {
    let (Ok(ua), Ok(ub)) = (url::Url::parse(a), url::Url::parse(b)) else {
        return false;
    };
    ua.scheme().eq_ignore_ascii_case(ub.scheme())
        && ua.host_str().map(|h| h.to_ascii_lowercase())
            == ub.host_str().map(|h| h.to_ascii_lowercase())
        && ua.port_or_known_default() == ub.port_or_known_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_refresher_enforces_cooldown_and_progress() {
        let t0 = Instant::now();
        let mut r = LinkRefresher::new(
            Some("https://origin.example/page".into()),
            Some("sid=abc".into()),
        );
        assert!(r.can_auto_refresh_at(0, t0));
        r.mark_attempt_at(1024, t0);

        // Cooldown not elapsed.
        assert!(!r.can_auto_refresh_at(2048, t0 + Duration::from_secs(10)));
        // Cooldown elapsed but NO progress since last attempt.
        assert!(!r.can_auto_refresh_at(1024, t0 + Duration::from_secs(35)));
        // Both cooldown elapsed AND progress made.
        assert!(r.can_auto_refresh_at(2048, t0 + Duration::from_secs(35)));

        // Cookie scoped strictly to same origin.
        assert!(r.source_headers("https://origin.example/file", None).contains_key(COOKIE));
        assert!(!r.source_headers("https://cdn.other.example/file", None).contains_key(COOKIE));
    }

    #[test]
    fn mirror_pool_round_robin_bench_and_validate() {
        let t0 = Instant::now();
        let mut pool = MirrorPool::new(
            "https://primary.example/a.bin",
            vec!["https://m1.example/a.bin".into(), "https://m2.example/a.bin".into()],
        );
        // Unverified mirrors are never picked.
        assert_eq!(pool.pick_at(1, t0), "https://primary.example/a.bin");

        pool.mark_verified(0);
        assert_eq!(pool.pick_at(0, t0), "https://primary.example/a.bin");
        assert_eq!(pool.pick_at(1, t0), "https://m1.example/a.bin");

        pool.bench_at(0, t0);
        assert_eq!(pool.pick_at(1, t0 + Duration::from_secs(10)), "https://primary.example/a.bin");
        assert_eq!(pool.pick_at(1, t0 + Duration::from_secs(61)), "https://m1.example/a.bin");

        let ok_mirror = RefreshedTarget {
            final_url: "https://m1.example/a.bin".into(),
            total_size: Some(1000),
            etag: None,
            last_modified: Some("Wed, 21 Oct 2015 07:28:00 GMT".into()),
            whole_file_md5: None,
        };
        assert!(MirrorPool::validate_mirror(
            Some(1000),
            Some("Wed, 21 Oct 2015 07:28:00 GMT"),
            None,
            &ok_mirror
        )
        .is_ok());

        let md5_mismatch = RefreshedTarget {
            whole_file_md5: Some("00000000000000000000000000000000".into()),
            ..ok_mirror.clone()
        };
        assert!(MirrorPool::validate_mirror(
            Some(1000),
            Some("Wed, 21 Oct 2015 07:28:00 GMT"),
            Some("900150983cd24fb0d6963f7d28e17f72"),
            &md5_mismatch
        )
        .is_err());
    }
}
