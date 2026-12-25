use std::collections::HashMap;
use std::io;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use parking_lot::Mutex;
use reqwest::header::{HeaderMap, RETRY_AFTER};
use serde::{Deserialize, Serialize};

/// Stall threshold shared across all segments of a download.
pub const STALL_MS: u64 = 15_000;

/// Maximum `Retry-After` wait we honor before clamping.
pub const MAX_RETRY_AFTER: Duration = Duration::from_secs(60);

/// Equal-jitter backoff base and cap.
pub const BACKOFF_BASE: Duration = Duration::from_millis(500);
pub const BACKOFF_CAP: Duration = Duration::from_secs(30);

/// Total retry time budget without forward progress.
pub const RETRY_BUDGET: Duration = Duration::from_secs(300);

/// Persistence TTL for learned per-host limits.
pub const HOST_LIMIT_TTL_SECS: i64 = 24 * 60 * 60;

/// Probe-up backoff intervals for relaxing learned connection limits.
pub const PROBE_UP_FIRST_SECS: u64 = 20;
pub const PROBE_UP_MAX_SECS: u64 = 300;
pub const RATE_LIMITED_PROBE_SECS: u64 = 300;
const MAX_HOST_LIMIT_ENTRIES: usize = 512;

#[derive(Debug)]
struct ClockState {
    run_started: Instant,
    last_data: Option<Instant>,
}

/// Monotonic stall clock shared across all segments of a single download.
/// Progress on *any* segment resets the stall clock for the whole job.
#[derive(Debug)]
pub struct DownloadClock {
    stall_after: Duration,
    state: Mutex<ClockState>,
}

impl Default for DownloadClock {
    fn default() -> Self {
        Self::new()
    }
}

impl DownloadClock {
    pub fn new() -> Self {
        Self::with_stall(Duration::from_millis(STALL_MS))
    }

    pub fn new_shared() -> Arc<Self> {
        Arc::new(Self::new())
    }

    pub fn with_stall(stall_after: Duration) -> Self {
        Self {
            stall_after,
            state: Mutex::new(ClockState {
                run_started: Instant::now(),
                last_data: None,
            }),
        }
    }

    pub fn start_run(&self) {
        self.start_run_at(Instant::now());
    }

    pub fn start_run_at(&self, now: Instant) {
        let mut st = self.state.lock();
        st.run_started = now;
        st.last_data = None;
    }

    pub fn record_data(&self) {
        self.record_data_at(Instant::now());
    }

    pub fn record_data_at(&self, now: Instant) {
        let mut st = self.state.lock();
        st.last_data = Some(now);
    }

    pub fn is_stalled(&self) -> bool {
        self.is_stalled_at(Instant::now())
    }

    pub fn is_stalled_at(&self, now: Instant) -> bool {
        let st = self.state.lock();
        let anchor = st.last_data.unwrap_or(st.run_started);
        now.saturating_duration_since(anchor) >= self.stall_after
    }

    pub fn idle_elapsed(&self) -> Duration {
        let now = Instant::now();
        let st = self.state.lock();
        let anchor = st.last_data.unwrap_or(st.run_started);
        now.saturating_duration_since(anchor)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FatalKind {
    BadRequest,
    Unauthorized,
    Forbidden,
    NotFound,
    RangeNotSatisfiable,
    Gone,
    ServerBusy,
    ClientError(u16),
    Other(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trouble {
    RetryNow,
    Wait(Duration),
    RefreshRedirect,
    AuthChallenge,
    RefusedWait,
    LinkExpired,
    NonStandardHostRetry,
    Fatal(FatalKind),
}

pub type RetryDecision = Trouble;

/// Classifies an HTTP failure status into a recovery decision.
pub fn classify_http(
    status: u16,
    headers: &HeaderMap,
    has_auth_challenge: bool,
    has_peers_reading: bool,
    clock_stalled: bool,
    via_final_url: bool,
    probe_succeeded: bool,
) -> Trouble {
    classify_http_at(
        status,
        headers,
        has_auth_challenge,
        has_peers_reading,
        clock_stalled,
        via_final_url,
        probe_succeeded,
        SystemTime::now(),
    )
}

#[allow(clippy::too_many_arguments)]
pub fn classify_http_at(
    status: u16,
    headers: &HeaderMap,
    has_auth_challenge: bool,
    has_peers_reading: bool,
    clock_stalled: bool,
    via_final_url: bool,
    probe_succeeded: bool,
    now: SystemTime,
) -> Trouble {
    match status {
        401 | 407 => {
            if has_auth_challenge {
                Trouble::AuthChallenge
            } else {
                Trouble::Fatal(FatalKind::Unauthorized)
            }
        }
        403 => {
            if has_auth_challenge {
                Trouble::AuthChallenge
            } else if via_final_url {
                Trouble::RefreshRedirect
            } else if has_peers_reading || !clock_stalled || probe_succeeded {
                Trouble::RefusedWait
            } else {
                Trouble::LinkExpired
            }
        }
        404 => {
            if via_final_url {
                Trouble::RefreshRedirect
            } else {
                Trouble::Fatal(FatalKind::NotFound)
            }
        }
        408 => Trouble::RetryNow,
        410 => {
            if via_final_url {
                Trouble::RefreshRedirect
            } else {
                Trouble::LinkExpired
            }
        }
        416 => Trouble::Fatal(FatalKind::RangeNotSatisfiable),
        429 | 503 => {
            if let Some(wait) = parse_retry_after(headers, now) {
                Trouble::Wait(wait)
            } else {
                Trouble::RefusedWait
            }
        }
        452..=499 => Trouble::NonStandardHostRetry,
        400 => Trouble::Fatal(FatalKind::BadRequest),
        402..=451 => Trouble::Fatal(FatalKind::ClientError(status)),
        500..=599 => {
            if let Some(wait) = parse_retry_after(headers, now) {
                Trouble::Wait(wait)
            } else {
                Trouble::RetryNow
            }
        }
        _ => Trouble::RetryNow,
    }
}

/// Parses `Retry-After` as either delta-seconds or HTTP-date (IMF-fixdate / RFC 850 / asctime).
/// Returns `None` if absent, malformed, or `<= 0`. Clamps positive delays to `MAX_RETRY_AFTER`.
pub fn parse_retry_after(headers: &HeaderMap, now: SystemTime) -> Option<Duration> {
    let raw = headers.get(RETRY_AFTER)?.to_str().ok()?.trim();
    if raw.is_empty() {
        return None;
    }

    if let Ok(secs) = raw.parse::<i64>() {
        if secs <= 0 {
            return None;
        }
        return Some(Duration::from_secs(secs as u64).min(MAX_RETRY_AFTER));
    }

    let target = parse_http_date(raw)?;
    let wait = target.duration_since(now).ok()?;
    if wait.is_zero() {
        return None;
    }
    Some(wait.min(MAX_RETRY_AFTER))
}

fn parse_http_date(s: &str) -> Option<SystemTime> {
    // 1. Standard RFC 2822 / IMF-fixdate ("Wed, 21 Oct 2015 07:28:00 GMT").
    if let Ok(dt) = chrono::DateTime::parse_from_rfc2822(s) {
        let ts = dt.timestamp();
        if ts >= 0 {
            return Some(UNIX_EPOCH + Duration::from_secs(ts as u64));
        }
        return None;
    }

    // 2. Fallback for RFC 850 ("Sunday, 06-Nov-94 08:49:37 GMT") and asctime ("Sun Nov  6 08:49:37 1994").
    let tokens: Vec<&str> = s.split_whitespace().collect();
    let (day, month, year, hms) = if tokens.len() == 4 && tokens[1].contains('-') {
        // RFC 850
        let mut date_parts = tokens[1].split('-');
        let d: u32 = date_parts.next()?.parse().ok()?;
        let m = parse_month(date_parts.next()?)?;
        let y2: i32 = date_parts.next()?.parse().ok()?;
        let y = if y2 < 70 { 2000 + y2 } else { 1900 + y2 };
        (d, m, y, tokens[2])
    } else if tokens.len() == 5 {
        // asctime
        let m = parse_month(tokens[1])?;
        let d: u32 = tokens[2].parse().ok()?;
        let y: i32 = tokens[4].parse().ok()?;
        (d, m, y, tokens[3])
    } else {
        return None;
    };

    let mut tparts = hms.split(':');
    let hour: u32 = tparts.next()?.parse().ok()?;
    let min: u32 = tparts.next()?.parse().ok()?;
    let sec: u32 = tparts.next()?.parse().ok()?;
    if tparts.next().is_some() {
        return None;
    }

    let date = chrono::NaiveDate::from_ymd_opt(year, month, day)?;
    let time = chrono::NaiveTime::from_hms_opt(hour, min, sec)?;
    let ts = chrono::NaiveDateTime::new(date, time).and_utc().timestamp();
    if ts < 0 {
        return None;
    }
    Some(UNIX_EPOCH + Duration::from_secs(ts as u64))
}

fn parse_month(m: &str) -> Option<u32> {
    match m.to_ascii_lowercase().as_str() {
        "jan" => Some(1),
        "feb" => Some(2),
        "mar" => Some(3),
        "apr" => Some(4),
        "may" => Some(5),
        "jun" => Some(6),
        "jul" => Some(7),
        "aug" => Some(8),
        "sep" => Some(9),
        "oct" => Some(10),
        "nov" => Some(11),
        "dec" => Some(12),
        _ => None,
    }
}

/// Equal-jitter exponential backoff producing delays in `[d/2, d)`.
#[derive(Debug, Clone)]
pub struct EqualJitterBackoff {
    pub base: Duration,
    pub cap: Duration,
}

impl Default for EqualJitterBackoff {
    fn default() -> Self {
        Self {
            base: BACKOFF_BASE,
            cap: BACKOFF_CAP,
        }
    }
}

impl EqualJitterBackoff {
    pub fn new(base: Duration, cap: Duration) -> Self {
        Self { base, cap }
    }

    pub fn delay_for(&self, attempt: u32) -> Duration {
        let base_ms = self.base.as_millis() as u64;
        let cap_ms = (self.cap.as_millis() as u64).max(base_ms).max(1);
        let shift = attempt.min(20);
        let exp_ms = base_ms.saturating_mul(1u64 << shift).min(cap_ms);
        let half_ms = exp_ms / 2;
        let span_ms = exp_ms.saturating_sub(half_ms).max(1);
        let jitter_ms = fastrand::u64(0..span_ms);
        Duration::from_millis(half_ms.saturating_add(jitter_ms))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RetryOutcome {
    Delay(Duration),
    Exhausted(FatalKind),
}

/// Budgeted retry policy with instant `0 ms` progress reset and `Retry-After` budget short-circuit.
#[derive(Debug, Clone)]
pub struct RetryPolicy {
    pub failures: u32,
    budget_started: Option<Instant>,
    pub budget: Duration,
    pub backoff: EqualJitterBackoff,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self::new()
    }
}

impl RetryPolicy {
    pub fn new() -> Self {
        Self {
            failures: 0,
            budget_started: None,
            budget: RETRY_BUDGET,
            backoff: EqualJitterBackoff::default(),
        }
    }

    pub fn with_budget(budget: Duration) -> Self {
        Self {
            budget,
            ..Self::new()
        }
    }

    pub fn reset(&mut self) {
        self.failures = 0;
        self.budget_started = None;
    }

    pub fn next_delay(&mut self, progressed: bool, retry_after: Option<Duration>) -> RetryOutcome {
        self.next_delay_at(progressed, retry_after, Instant::now())
    }

    pub fn next_delay_at(
        &mut self,
        progressed: bool,
        retry_after: Option<Duration>,
        now: Instant,
    ) -> RetryOutcome {
        if progressed {
            self.failures = 0;
            self.budget_started = None;
            return RetryOutcome::Delay(Duration::ZERO);
        }

        let started = *self.budget_started.get_or_insert(now);
        let elapsed = now.saturating_duration_since(started);
        if elapsed >= self.budget {
            return RetryOutcome::Exhausted(FatalKind::Other("Yeniden deneme süresi doldu".into()));
        }

        if let Some(ra) = retry_after {
            let clamped = ra.min(MAX_RETRY_AFTER);
            if elapsed.saturating_add(clamped) > self.budget {
                return RetryOutcome::Exhausted(FatalKind::ServerBusy);
            }
            self.failures = self.failures.saturating_add(1);
            return RetryOutcome::Delay(clamped);
        }

        let delay = self.backoff.delay_for(self.failures);
        self.failures = self.failures.saturating_add(1);
        if elapsed.saturating_add(delay) > self.budget {
            return RetryOutcome::Exhausted(FatalKind::Other("Yeniden deneme süresi doldu".into()));
        }
        RetryOutcome::Delay(delay)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostLimitRecord {
    pub host: String,
    pub max_connections: u32,
    pub few_requests: bool,
    pub updated_at: i64,
}

#[derive(Debug, Clone)]
pub struct HostLimitEntry {
    pub max_connections: u32,
    pub few_requests: bool,
    pub updated_at: i64,
    pub next_probe_at: Option<Instant>,
    pub probe_backoff_secs: u64,
}

/// Adaptive per-host connection and request-rate limits with exponential probe-up recovery.
#[derive(Debug, Default)]
pub struct HostLimits {
    entries: HashMap<String, HostLimitEntry>,
}

impl HostLimits {
    pub fn new() -> Self {
        Self {
            entries: HashMap::new(),
        }
    }

    pub fn normalize_host(host: &str) -> String {
        host.trim().trim_end_matches('.').to_ascii_lowercase()
    }

    pub fn record_refused(&mut self, host: &str, active_conns: u32, retry_after_present: bool) {
        self.record_refused_at(
            host,
            active_conns,
            retry_after_present,
            Instant::now(),
            chrono::Utc::now().timestamp(),
        );
    }

    pub fn record_refused_at(
        &mut self,
        host: &str,
        active_conns: u32,
        retry_after_present: bool,
        now_instant: Instant,
        now_unix: i64,
    ) {
        let key = Self::normalize_host(host);
        if key.is_empty() {
            return;
        }
        self.prune_expired(now_unix);
        if !self.entries.contains_key(&key) && self.entries.len() >= MAX_HOST_LIMIT_ENTRIES {
            if let Some(oldest_key) = self
                .entries
                .iter()
                .min_by_key(|(_, v)| v.updated_at)
                .map(|(k, _)| k.clone())
            {
                self.entries.remove(&oldest_key);
            }
        }

        let target_conns = active_conns.saturating_sub(1).max(1);
        let probe_secs = if retry_after_present {
            RATE_LIMITED_PROBE_SECS
        } else {
            PROBE_UP_FIRST_SECS
        };

        let entry = self.entries.entry(key).or_insert_with(|| HostLimitEntry {
            max_connections: target_conns,
            few_requests: retry_after_present,
            updated_at: now_unix,
            next_probe_at: Some(now_instant + Duration::from_secs(probe_secs)),
            probe_backoff_secs: probe_secs,
        });

        entry.max_connections = entry.max_connections.min(target_conns).max(1);
        if retry_after_present {
            entry.few_requests = true;
            entry.probe_backoff_secs = RATE_LIMITED_PROBE_SECS;
        } else {
            entry.probe_backoff_secs = entry
                .probe_backoff_secs
                .saturating_mul(2)
                .clamp(PROBE_UP_FIRST_SECS, PROBE_UP_MAX_SECS);
        }
        entry.updated_at = now_unix;
        entry.next_probe_at = Some(now_instant + Duration::from_secs(entry.probe_backoff_secs));
    }

    pub fn allowed_connections(&self, host: &str, requested: u32) -> u32 {
        self.allowed_connections_at(host, requested, chrono::Utc::now().timestamp())
    }

    pub fn allowed_connections_at(&self, host: &str, requested: u32, now_unix: i64) -> u32 {
        let req = requested.max(1);
        let key = Self::normalize_host(host);
        let Some(entry) = self.entries.get(&key) else {
            return req;
        };
        if now_unix.saturating_sub(entry.updated_at) > HOST_LIMIT_TTL_SECS {
            return req;
        }
        req.min(entry.max_connections.max(1))
    }

    pub fn should_few_requests(&self, host: &str) -> bool {
        self.should_few_requests_at(host, chrono::Utc::now().timestamp())
    }

    pub fn should_few_requests_at(&self, host: &str, now_unix: i64) -> bool {
        let key = Self::normalize_host(host);
        self.entries
            .get(&key)
            .filter(|e| now_unix.saturating_sub(e.updated_at) <= HOST_LIMIT_TTL_SECS)
            .map(|e| e.few_requests)
            .unwrap_or(false)
    }

    /// Relaxes a host's connection limit by +1 once its probe-up timer expires.
    pub fn maybe_probe_up(&mut self, host: &str, hard_cap: u32) -> bool {
        self.maybe_probe_up_at(host, hard_cap, Instant::now(), chrono::Utc::now().timestamp())
    }

    pub fn maybe_probe_up_at(
        &mut self,
        host: &str,
        hard_cap: u32,
        now_instant: Instant,
        now_unix: i64,
    ) -> bool {
        let key = Self::normalize_host(host);
        let Some(entry) = self.entries.get_mut(&key) else {
            return false;
        };
        if now_unix.saturating_sub(entry.updated_at) > HOST_LIMIT_TTL_SECS {
            self.entries.remove(&key);
            return false;
        }
        let Some(next_at) = entry.next_probe_at else {
            return false;
        };
        if now_instant < next_at {
            return false;
        }
        let cap = hard_cap.max(1);
        if entry.max_connections >= cap {
            entry.next_probe_at = None;
            entry.few_requests = false;
            return false;
        }
        entry.max_connections = entry.max_connections.saturating_add(1).min(cap);
        entry.probe_backoff_secs = entry
            .probe_backoff_secs
            .saturating_mul(2)
            .clamp(PROBE_UP_FIRST_SECS, PROBE_UP_MAX_SECS);
        entry.updated_at = now_unix;
        entry.next_probe_at = if entry.max_connections < cap {
            Some(now_instant + Duration::from_secs(entry.probe_backoff_secs))
        } else {
            entry.few_requests = false;
            None
        };
        true
    }

    pub fn get(&self, host: &str) -> Option<&HostLimitEntry> {
        let key = Self::normalize_host(host);
        self.entries.get(&key)
    }

    pub fn export_records(&self) -> Vec<HostLimitRecord> {
        self.entries
            .iter()
            .map(|(host, e)| HostLimitRecord {
                host: host.clone(),
                max_connections: e.max_connections,
                few_requests: e.few_requests,
                updated_at: e.updated_at,
            })
            .collect()
    }

    pub fn import_records(&mut self, records: Vec<HostLimitRecord>) {
        let now_unix = chrono::Utc::now().timestamp();
        let now_instant = Instant::now();
        for rec in records {
            if now_unix.saturating_sub(rec.updated_at) > HOST_LIMIT_TTL_SECS {
                continue;
            }
            let key = Self::normalize_host(&rec.host);
            if key.is_empty() {
                continue;
            }
            let backoff = if rec.few_requests {
                RATE_LIMITED_PROBE_SECS
            } else {
                PROBE_UP_FIRST_SECS
            };
            self.entries.insert(
                key,
                HostLimitEntry {
                    max_connections: rec.max_connections.max(1),
                    few_requests: rec.few_requests,
                    updated_at: rec.updated_at,
                    next_probe_at: Some(now_instant + Duration::from_secs(backoff)),
                    probe_backoff_secs: backoff,
                },
            );
        }
    }

    fn prune_expired(&mut self, now_unix: i64) {
        self.entries
            .retain(|_, v| now_unix.saturating_sub(v.updated_at) <= HOST_LIMIT_TTL_SECS);
    }
}

/// Detects disk-full I/O errors across Windows (`ERROR_DISK_FULL = 112`, `ERROR_HANDLE_DISK_FULL = 39`),
/// Unix (`ENOSPC = 28`), and common localized error messages.
pub fn is_disk_full_error(err: &io::Error) -> bool {
    if matches!(err.raw_os_error(), Some(112) | Some(39) | Some(28)) {
        return true;
    }
    let msg = err.to_string().to_ascii_lowercase();
    msg.contains("not enough space")
        || msg.contains("no space left")
        || msg.contains("disk full")
        || msg.contains("disk is full")
        || msg.contains("yer yok")
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::HeaderValue;

    #[test]
    fn clock_tracks_stall_and_resets_on_data() {
        let t0 = Instant::now();
        let clock = DownloadClock::with_stall(Duration::from_secs(15));
        clock.start_run_at(t0);
        assert!(!clock.is_stalled_at(t0 + Duration::from_secs(10)));
        assert!(clock.is_stalled_at(t0 + Duration::from_secs(15)));

        clock.record_data_at(t0 + Duration::from_secs(14));
        assert!(!clock.is_stalled_at(t0 + Duration::from_secs(28)));
        assert!(clock.is_stalled_at(t0 + Duration::from_secs(29)));
    }

    #[test]
    fn classify_http_covers_key_statuses() {
        let empty = HeaderMap::new();
        let now = UNIX_EPOCH + Duration::from_secs(1_700_000_000);

        assert_eq!(
            classify_http_at(401, &empty, true, false, true, false, false, now),
            Trouble::AuthChallenge
        );
        assert_eq!(
            classify_http_at(401, &empty, false, false, true, false, false, now),
            Trouble::Fatal(FatalKind::Unauthorized)
        );
        // 403 while peers are reading => connection limit, not expired link.
        assert_eq!(
            classify_http_at(403, &empty, false, true, true, false, false, now),
            Trouble::RefusedWait
        );
        // 403 while clock is NOT stalled => connection limit.
        assert_eq!(
            classify_http_at(403, &empty, false, false, false, false, false, now),
            Trouble::RefusedWait
        );
        // 403 with final_url tries refreshing redirect first.
        assert_eq!(
            classify_http_at(403, &empty, false, false, true, true, false, now),
            Trouble::RefreshRedirect
        );
        // 403 stalled, no peers, probe failed => link expired.
        assert_eq!(
            classify_http_at(403, &empty, false, false, true, false, false, now),
            Trouble::LinkExpired
        );
        assert_eq!(
            classify_http_at(410, &empty, false, false, true, false, false, now),
            Trouble::LinkExpired
        );
        assert_eq!(
            classify_http_at(416, &empty, false, false, true, false, false, now),
            Trouble::Fatal(FatalKind::RangeNotSatisfiable)
        );
        assert_eq!(
            classify_http_at(429, &empty, false, false, true, false, false, now),
            Trouble::RefusedWait
        );
        assert_eq!(
            classify_http_at(455, &empty, false, false, true, false, false, now),
            Trouble::NonStandardHostRetry
        );
        assert_eq!(
            classify_http_at(499, &empty, false, false, true, false, false, now),
            Trouble::NonStandardHostRetry
        );
        assert_eq!(
            classify_http_at(503, &empty, false, false, true, false, false, now),
            Trouble::RefusedWait
        );
        assert_eq!(
            classify_http_at(404, &empty, false, false, true, false, false, now),
            Trouble::Fatal(FatalKind::NotFound)
        );
    }

    #[test]
    fn parse_retry_after_delta_and_http_date() {
        let now = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let mut h = HeaderMap::new();

        h.insert(RETRY_AFTER, HeaderValue::from_static("12"));
        assert_eq!(parse_retry_after(&h, now), Some(Duration::from_secs(12)));

        h.insert(RETRY_AFTER, HeaderValue::from_static("999"));
        assert_eq!(parse_retry_after(&h, now), Some(MAX_RETRY_AFTER));

        h.insert(RETRY_AFTER, HeaderValue::from_static("0"));
        assert_eq!(parse_retry_after(&h, now), None);

        h.insert(RETRY_AFTER, HeaderValue::from_static("-5"));
        assert_eq!(parse_retry_after(&h, now), None);

        // 1_700_000_025 => Tue, 14 Nov 2023 22:13:45 GMT
        let target_dt = chrono::DateTime::from_timestamp(1_700_000_025, 0).unwrap();
        let date_str = target_dt.to_rfc2822();
        h.insert(RETRY_AFTER, HeaderValue::from_str(&date_str).unwrap());
        assert_eq!(parse_retry_after(&h, now), Some(Duration::from_secs(25)));

        // Past date ignored.
        let past_dt = chrono::DateTime::from_timestamp(1_699_999_900, 0).unwrap();
        h.insert(
            RETRY_AFTER,
            HeaderValue::from_str(&past_dt.to_rfc2822()).unwrap(),
        );
        assert_eq!(parse_retry_after(&h, now), None);
    }

    #[test]
    fn retry_policy_resets_to_zero_on_progress_and_short_circuits_budget() {
        let t0 = Instant::now();
        let mut policy = RetryPolicy::with_budget(Duration::from_secs(60));
        let d1 = policy.next_delay_at(false, None, t0);
        assert!(matches!(d1, RetryOutcome::Delay(d) if d >= Duration::from_millis(250) && d < Duration::from_millis(500)));
        assert_eq!(policy.failures, 1);

        let reset = policy.next_delay_at(true, None, t0 + Duration::from_secs(5));
        assert_eq!(reset, RetryOutcome::Delay(Duration::ZERO));
        assert_eq!(policy.failures, 0);

        // Retry-After exceeding remaining budget short-circuits to ServerBusy.
        let _ = policy.next_delay_at(false, None, t0);
        let too_long = policy.next_delay_at(
            false,
            Some(Duration::from_secs(45)),
            t0 + Duration::from_secs(30),
        );
        assert_eq!(too_long, RetryOutcome::Exhausted(FatalKind::ServerBusy));
    }

    #[test]
    fn host_limits_clamp_and_probe_up() {
        let t0 = Instant::now();
        let unix = 1_700_000_000;
        let mut limits = HostLimits::new();
        limits.record_refused_at("CDN.Example.com.", 8, false, t0, unix);
        assert_eq!(limits.allowed_connections_at("cdn.example.com", 8, unix), 7);
        assert!(!limits.should_few_requests_at("cdn.example.com", unix));

        assert!(!limits.maybe_probe_up_at("cdn.example.com", 8, t0 + Duration::from_secs(10), unix + 10));
        assert!(limits.maybe_probe_up_at("cdn.example.com", 8, t0 + Duration::from_secs(41), unix + 41));
        assert_eq!(limits.allowed_connections_at("cdn.example.com", 8, unix + 41), 8);

        // Retry-After marks few_requests = true and 300s probe backoff.
        limits.record_refused_at("api.example.com", 4, true, t0, unix);
        assert!(limits.should_few_requests_at("api.example.com", unix));
        assert!(!limits.maybe_probe_up_at("api.example.com", 8, t0 + Duration::from_secs(200), unix + 200));
        assert!(limits.maybe_probe_up_at("api.example.com", 8, t0 + Duration::from_secs(301), unix + 301));
    }

    #[test]
    fn disk_full_detection() {
        assert!(is_disk_full_error(&io::Error::from_raw_os_error(112)));
        assert!(is_disk_full_error(&io::Error::from_raw_os_error(39)));
        assert!(is_disk_full_error(&io::Error::from_raw_os_error(28)));
        assert!(is_disk_full_error(&io::Error::other("There is not enough space on the disk")));
        assert!(!is_disk_full_error(&io::Error::other("connection reset")));
    }
}
