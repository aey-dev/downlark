use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tokio::sync::Notify;

/// Maximum bytes requested in a single GCRA acquire step.
/// Matches `BURST_MIN` so every single acquire can always make progress.
pub const MAX_ACQUIRE: usize = 64 * 1024;

/// Burst window to absorb Windows ~15.6 ms timer granularity and bursty reads.
pub const BURST_WINDOW: Duration = Duration::from_millis(250);

/// Minimum burst allowance in bytes. Always >= `MAX_ACQUIRE`.
pub const BURST_MIN: u64 = 64 * 1024;

const NANOS_PER_SEC: u128 = 1_000_000_000;
const MAX_SLEEP_SLICE: Duration = Duration::from_secs(3600);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SpeedLimitMode {
    #[default]
    Off,
    Always,
    EnabledWhenBusy,
}

impl SpeedLimitMode {
    /// Returns the effective bytes/sec limit (`0` = unlimited) for the current user activity state.
    pub fn effective_rate_bps(self, configured_bps: u64, is_user_active: bool) -> u64 {
        match self {
            SpeedLimitMode::Off => 0,
            SpeedLimitMode::Always => configured_bps,
            SpeedLimitMode::EnabledWhenBusy => {
                if is_user_active {
                    configured_bps
                } else {
                    0
                }
            }
        }
    }
}

/// Shared GCRA (Generic Cell Rate Algorithm) rate limiter using overflow-free `u128` TAT math.
///
/// Raising or disabling the rate calls `reset_notify.notify_waiters()` after clearing `tat_ns`,
/// waking blocked workers immediately instead of leaving them asleep for an old slow schedule.
pub struct GcraLimiter {
    origin: Instant,
    rate_bps: AtomicU64,
    tat_ns: Mutex<Option<u128>>,
    reset_notify: Notify,
}

impl GcraLimiter {
    pub fn new(rate_bps: u64) -> Arc<Self> {
        Arc::new(Self {
            origin: Instant::now(),
            rate_bps: AtomicU64::new(rate_bps),
            tat_ns: Mutex::new(None),
            reset_notify: Notify::new(),
        })
    }

    pub fn rate_bps(&self) -> u64 {
        self.rate_bps.load(Ordering::Acquire)
    }

    pub fn is_limited(&self) -> bool {
        self.rate_bps() > 0
    }

    /// Updates the rate in bytes/sec (`0` = unlimited), resets TAT, and wakes all waiters immediately.
    pub fn set_rate(&self, bps: u64) {
        {
            let mut guard = self.tat_ns.lock();
            self.rate_bps.store(bps, Ordering::Release);
            *guard = None;
        }
        self.reset_notify.notify_waiters();
    }

    /// Waits until `bytes` are permitted by this limiter. Splits larger requests into `MAX_ACQUIRE` steps.
    pub async fn acquire(&self, bytes: usize) {
        if bytes == 0 || !self.is_limited() {
            return;
        }
        let mut remaining = bytes;
        while remaining > 0 {
            let chunk = remaining.min(MAX_ACQUIRE);
            self.acquire_chunk(chunk).await;
            remaining -= chunk;
        }
    }

    async fn acquire_chunk(&self, chunk_bytes: usize) {
        loop {
            if self.rate_bps.load(Ordering::Acquire) == 0 || chunk_bytes == 0 {
                return;
            }

            let notified = self.reset_notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();

            let sleep_dur = {
                let mut guard = self.tat_ns.lock();
                let rate = self.rate_bps.load(Ordering::Acquire);
                if rate == 0 {
                    return;
                }

                let now_ns = self.origin.elapsed().as_nanos();
                let cost_ns = ceil_div_u128(
                    (chunk_bytes as u128).saturating_mul(NANOS_PER_SEC),
                    rate as u128,
                );
                let burst_bytes = ((rate as u128)
                    .saturating_mul(BURST_WINDOW.as_nanos())
                    / NANOS_PER_SEC)
                    .max(BURST_MIN as u128);
                let burst_ns = ceil_div_u128(
                    burst_bytes.saturating_mul(NANOS_PER_SEC),
                    rate as u128,
                );

                let base_tat = guard.unwrap_or(now_ns).max(now_ns);
                let new_tat = base_tat.saturating_add(cost_ns);
                let allow_at = new_tat.saturating_sub(burst_ns);

                if allow_at <= now_ns {
                    *guard = Some(new_tat);
                    None
                } else {
                    // Do not commit TAT while sleeping: keeps cancellation leak-free
                    // and lets all waiters re-evaluate immediately if rate changes.
                    let wait_ns = allow_at.saturating_sub(now_ns);
                    Some(duration_from_nanos_clamped(wait_ns))
                }
            };

            match sleep_dur {
                None => return,
                Some(dur) => {
                    let sleep_fut = tokio::time::sleep(dur);
                    tokio::select! {
                        biased;
                        _ = &mut notified => continue,
                        _ = sleep_fut => continue,
                    }
                }
            }
        }
    }
}

/// Acquires tokens sequentially across a chain of limiters (e.g., global, queue, per-job).
pub async fn acquire_chain(limiters: &[Arc<GcraLimiter>], bytes: usize) {
    if bytes == 0 || !is_any_limited(limiters) {
        return;
    }
    let mut remaining = bytes;
    while remaining > 0 {
        let chunk = remaining.min(MAX_ACQUIRE);
        for limiter in limiters {
            if limiter.is_limited() {
                limiter.acquire_chunk(chunk).await;
            }
        }
        remaining -= chunk;
    }
}

/// Returns `true` if any limiter in the slice currently enforces a non-zero speed cap.
/// Used to disable speculative `TailRacer` workers when speed limiting is active.
pub fn is_any_limited(limiters: &[Arc<GcraLimiter>]) -> bool {
    limiters.iter().any(|l| l.is_limited())
}

#[inline]
fn ceil_div_u128(num: u128, den: u128) -> u128 {
    debug_assert!(den > 0);
    num.saturating_add(den - 1) / den
}

#[inline]
fn duration_from_nanos_clamped(nanos: u128) -> Duration {
    let max_nanos = MAX_SLEEP_SLICE.as_nanos();
    let clamped = nanos.min(max_nanos);
    let secs = (clamped / NANOS_PER_SEC) as u64;
    let subsec_nanos = (clamped % NANOS_PER_SEC) as u32;
    Duration::new(secs, subsec_nanos).max(Duration::from_millis(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speed_limit_mode_effective_rate() {
        assert_eq!(SpeedLimitMode::Off.effective_rate_bps(1000, true), 0);
        assert_eq!(SpeedLimitMode::Off.effective_rate_bps(1000, false), 0);
        assert_eq!(SpeedLimitMode::Always.effective_rate_bps(1000, true), 1000);
        assert_eq!(SpeedLimitMode::Always.effective_rate_bps(1000, false), 1000);
        assert_eq!(
            SpeedLimitMode::EnabledWhenBusy.effective_rate_bps(1000, true),
            1000
        );
        assert_eq!(
            SpeedLimitMode::EnabledWhenBusy.effective_rate_bps(1000, false),
            0
        );
    }

    #[tokio::test]
    async fn unlimited_fast_path() {
        let limiter = GcraLimiter::new(0);
        let start = Instant::now();
        for _ in 0..100 {
            limiter.acquire(1024 * 1024).await;
        }
        assert!(start.elapsed() < Duration::from_millis(50));
        assert!(!is_any_limited(&[limiter]));
    }

    #[tokio::test]
    async fn enforces_rate_accuracy() {
        // 512 KiB/s; burst is max(128 KiB, 64 KiB) = 128 KiB.
        // Acquiring 320 KiB should consume ~192 KiB beyond burst => ~375 ms wait.
        let limiter = GcraLimiter::new(512 * 1024);
        assert!(is_any_limited(std::slice::from_ref(&limiter)));
        let start = Instant::now();
        let mut total = 0usize;
        while total < 320 * 1024 {
            limiter.acquire(32 * 1024).await;
            total += 32 * 1024;
        }
        let elapsed = start.elapsed();
        assert!(
            elapsed >= Duration::from_millis(280),
            "limiter was too fast: {elapsed:?}"
        );
        assert!(
            elapsed <= Duration::from_millis(900),
            "limiter was too slow: {elapsed:?}"
        );
    }

    #[tokio::test]
    async fn live_rate_increase_wakes_waiter_immediately() {
        // Very slow rate (8 KiB/s) => after burst, next chunk would sleep ~8 s.
        let limiter = GcraLimiter::new(8 * 1024);
        limiter.acquire(MAX_ACQUIRE).await;

        let limiter_clone = limiter.clone();
        let waiter = tokio::spawn(async move {
            let t0 = Instant::now();
            limiter_clone.acquire(MAX_ACQUIRE).await;
            t0.elapsed()
        });

        tokio::time::sleep(Duration::from_millis(40)).await;
        limiter.set_rate(0); // unlimit immediately

        let waited = tokio::time::timeout(Duration::from_millis(250), waiter)
            .await
            .expect("waiter must wake within 250 ms")
            .expect("task join");
        assert!(waited < Duration::from_millis(250), "waited too long: {waited:?}");
    }

    #[tokio::test]
    async fn chain_limiting_enforces_strictest_limiter() {
        let fast = GcraLimiter::new(10 * 1024 * 1024);
        let slow = GcraLimiter::new(256 * 1024); // burst 64 KiB
        let chain = vec![fast, slow];
        assert!(is_any_limited(&chain));

        let start = Instant::now();
        acquire_chain(&chain, 160 * 1024).await; // ~96 KiB beyond burst => ~375 ms
        let elapsed = start.elapsed();
        assert!(
            elapsed >= Duration::from_millis(260),
            "chain limiter was too fast: {elapsed:?}"
        );
    }

    #[test]
    fn high_rate_and_large_byte_math_never_overflows() {
        let rate = u64::MAX as u128;
        let cost = ceil_div_u128((MAX_ACQUIRE as u128).saturating_mul(NANOS_PER_SEC), rate);
        assert!(cost >= 1);
        let dur = duration_from_nanos_clamped(u128::MAX);
        assert_eq!(dur, MAX_SLEEP_SLICE);
    }
}
