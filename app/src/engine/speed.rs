use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// EWMA time constant for raw transfer speed measurement (seconds).
pub const SPEED_TAU_SECS: f64 = 2.0;

/// Minimum elapsed time between EWMA updates to avoid division spikes.
pub const MIN_UPDATE_INTERVAL: Duration = Duration::from_millis(50);

/// EWMA time constant for smoothed UI display speed (seconds).
pub const SHOWN_TAU_SECS: f64 = 3.0;

/// Cadence for updating the smoothed display speed (~1 Hz).
pub const SHOWN_UPDATE_INTERVAL: Duration = Duration::from_millis(990);

/// Maximum number of samples retained in `SpeedHistory` (2 minutes at 2 Hz).
pub const HISTORY_MAX_SAMPLES: usize = 240;

/// Sample interval for `SpeedHistory` (2 Hz).
pub const HISTORY_SAMPLE_INTERVAL: Duration = Duration::from_millis(500);

/// Exponentially weighted moving average speed meter that decays naturally to `0` when idle.
#[derive(Debug, Clone)]
pub struct SpeedMeter {
    tau_secs: f64,
    ewma_bps: f64,
    pending_bytes: u64,
    last_update: Option<Instant>,
    last_data_at: Option<Instant>,
}

impl Default for SpeedMeter {
    fn default() -> Self {
        Self::new()
    }
}

impl SpeedMeter {
    pub fn new() -> Self {
        Self::with_tau(SPEED_TAU_SECS)
    }

    pub fn with_tau(tau_secs: f64) -> Self {
        Self {
            tau_secs: tau_secs.max(0.1),
            ewma_bps: 0.0,
            pending_bytes: 0,
            last_update: None,
            last_data_at: None,
        }
    }

    pub fn reset(&mut self) {
        self.ewma_bps = 0.0;
        self.pending_bytes = 0;
        self.last_update = None;
        self.last_data_at = None;
    }

    pub fn record(&mut self, bytes: u64) {
        self.record_at(bytes, Instant::now());
    }

    pub fn record_at(&mut self, bytes: u64, now: Instant) {
        if bytes == 0 {
            return;
        }
        self.pending_bytes = self.pending_bytes.saturating_add(bytes);
        self.last_data_at = Some(now);
        match self.last_update {
            None => {
                self.last_update = Some(now);
            }
            Some(prev) => {
                if now.saturating_duration_since(prev) >= MIN_UPDATE_INTERVAL {
                    self.flush_at(now);
                }
            }
        }
    }

    /// Returns the instantaneous EWMA speed in bytes/sec at `now`, decaying naturally toward `0` when idle.
    pub fn rate(&mut self, now: Instant) -> u64 {
        let Some(prev) = self.last_update else {
            return 0;
        };
        let elapsed = now.saturating_duration_since(prev);
        if elapsed >= MIN_UPDATE_INTERVAL {
            self.flush_at(now);
        }
        if self.ewma_bps < 1.0 || !self.ewma_bps.is_finite() {
            self.ewma_bps = 0.0;
            return 0;
        }
        self.ewma_bps.round() as u64
    }

    /// Non-mutating read of the decayed rate at `now`.
    pub fn peek_rate(&self, now: Instant) -> u64 {
        let Some(prev) = self.last_update else {
            return 0;
        };
        let dt = now.saturating_duration_since(prev).as_secs_f64();
        if dt <= 0.0 {
            return self.ewma_bps.max(0.0).round() as u64;
        }
        let decayed = if self.pending_bytes > 0 && dt >= MIN_UPDATE_INTERVAL.as_secs_f64() {
            let alpha = 1.0 - (-dt / self.tau_secs).exp();
            let inst = self.pending_bytes as f64 / dt;
            self.ewma_bps + alpha * (inst - self.ewma_bps)
        } else {
            self.ewma_bps * (-dt / self.tau_secs).exp()
        };
        if decayed < 1.0 || !decayed.is_finite() {
            0
        } else {
            decayed.round() as u64
        }
    }

    pub fn last_data_at(&self) -> Option<Instant> {
        self.last_data_at
    }

    fn flush_at(&mut self, now: Instant) {
        let Some(prev) = self.last_update else {
            self.last_update = Some(now);
            return;
        };
        let dt = now.saturating_duration_since(prev).as_secs_f64();
        if dt < MIN_UPDATE_INTERVAL.as_secs_f64() {
            return;
        }
        if dt >= self.tau_secs * 30.0 && self.pending_bytes == 0 {
            self.ewma_bps = 0.0;
            self.last_update = Some(now);
            return;
        }
        let alpha = 1.0 - (-dt / self.tau_secs).exp();
        let inst_bps = self.pending_bytes as f64 / dt;
        let next = self.ewma_bps + alpha * (inst_bps - self.ewma_bps);
        self.ewma_bps = if next < 1.0 || !next.is_finite() {
            0.0
        } else {
            next
        };
        self.pending_bytes = 0;
        self.last_update = Some(now);
    }
}

/// 1 Hz smoothed display speed (`TAU = 3.0 s`) to keep UI readouts and ETA calm and legible.
#[derive(Debug, Clone)]
pub struct ShownSpeed {
    tau_secs: f64,
    shown_bps: f64,
    last_emit: Option<Instant>,
}

impl Default for ShownSpeed {
    fn default() -> Self {
        Self::new()
    }
}

impl ShownSpeed {
    pub fn new() -> Self {
        Self {
            tau_secs: SHOWN_TAU_SECS,
            shown_bps: 0.0,
            last_emit: None,
        }
    }

    pub fn reset(&mut self) {
        self.shown_bps = 0.0;
        self.last_emit = None;
    }

    pub fn current(&self) -> u64 {
        if self.shown_bps < 1.0 || !self.shown_bps.is_finite() {
            0
        } else {
            self.shown_bps.round() as u64
        }
    }

    /// Updates at most once per `SHOWN_UPDATE_INTERVAL` (990 ms). Returns the displayed speed in bps.
    pub fn update(&mut self, raw_bps: u64, now: Instant) -> u64 {
        match self.last_emit {
            None => {
                self.shown_bps = raw_bps as f64;
                self.last_emit = Some(now);
            }
            Some(prev) => {
                let elapsed = now.saturating_duration_since(prev);
                if elapsed >= SHOWN_UPDATE_INTERVAL {
                    let dt = elapsed.as_secs_f64();
                    let alpha = 1.0 - (-dt / self.tau_secs).exp();
                    let next = self.shown_bps + alpha * (raw_bps as f64 - self.shown_bps);
                    self.shown_bps = if next < 1.0 || !next.is_finite() {
                        0.0
                    } else {
                        next
                    };
                    self.last_emit = Some(now);
                }
            }
        }
        self.current()
    }

    /// Estimates remaining seconds using the currently displayed smoothed speed.
    pub fn eta_secs(&self, remaining: Option<u64>) -> Option<u64> {
        eta_secs_from_speed(self.current(), remaining)
    }
}

/// Computes ETA in seconds rounded up, or `None` when remaining size or speed is unknown/zero.
pub fn eta_secs_from_speed(speed_bps: u64, remaining: Option<u64>) -> Option<u64> {
    let rem = remaining?;
    if rem == 0 {
        return Some(0);
    }
    if speed_bps == 0 {
        return None;
    }
    Some(rem.div_ceil(speed_bps))
}

/// Bounded ring buffer of recent speed samples (default 240 samples at 2 Hz = 2 minutes).
#[derive(Debug, Clone)]
pub struct SpeedHistory {
    max_samples: usize,
    samples: VecDeque<u64>,
    last_push: Option<Instant>,
}

impl Default for SpeedHistory {
    fn default() -> Self {
        Self::new(HISTORY_MAX_SAMPLES)
    }
}

impl SpeedHistory {
    pub fn new(max_samples: usize) -> Self {
        let cap = max_samples.max(1);
        Self {
            max_samples: cap,
            samples: VecDeque::with_capacity(cap),
            last_push: None,
        }
    }

    pub fn push(&mut self, bps: u64) {
        if self.samples.len() >= self.max_samples {
            self.samples.pop_front();
        }
        self.samples.push_back(bps);
    }

    /// Appends a sample only if at least `HISTORY_SAMPLE_INTERVAL` (500 ms) has elapsed.
    pub fn push_at(&mut self, bps: u64, now: Instant) -> bool {
        if let Some(prev) = self.last_push {
            if now.saturating_duration_since(prev) < HISTORY_SAMPLE_INTERVAL {
                return false;
            }
        }
        self.last_push = Some(now);
        self.push(bps);
        true
    }

    pub fn samples(&self) -> &VecDeque<u64> {
        &self.samples
    }

    pub fn as_vec(&self) -> Vec<u64> {
        self.samples.iter().copied().collect()
    }

    pub fn clear(&mut self) {
        self.samples.clear();
        self.last_push = None;
    }

    pub fn len(&self) -> usize {
        self.samples.len()
    }

    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ewma_converges_to_constant_rate() {
        let t0 = Instant::now();
        let mut meter = SpeedMeter::new();
        meter.record_at(100_000, t0); // seed timestamp
        let mut now = t0;
        // Feed exactly 1_000_000 B/s (100_000 B per 100 ms) for 12 seconds (~6 * TAU).
        for _ in 0..120 {
            now += Duration::from_millis(100);
            meter.record_at(100_000, now);
        }
        let rate = meter.rate(now);
        assert!(
            (950_000..=1_050_000).contains(&rate),
            "expected ~1_000_000 B/s, got {rate}"
        );
    }

    #[test]
    fn ewma_decays_to_zero_when_idle() {
        let t0 = Instant::now();
        let mut meter = SpeedMeter::new();
        meter.record_at(500_000, t0);
        let mut now = t0;
        for _ in 0..40 {
            now += Duration::from_millis(100);
            meter.record_at(100_000, now);
        }
        assert!(meter.rate(now) > 500_000);

        let after_5s = meter.rate(now + Duration::from_secs(5));
        assert!(after_5s < 150_000, "expected decay after 5s, got {after_5s}");

        let after_40s = meter.rate(now + Duration::from_secs(40));
        assert_eq!(after_40s, 0, "expected exact 0 after long idle");
    }

    #[test]
    fn reset_clears_state_and_handles_zero_elapsed() {
        let t0 = Instant::now();
        let mut meter = SpeedMeter::new();
        meter.record_at(1_000_000, t0);
        meter.record_at(1_000_000, t0 + Duration::from_millis(100));
        assert!(meter.rate(t0 + Duration::from_millis(100)) > 0);
        meter.reset();
        assert_eq!(meter.rate(t0 + Duration::from_millis(100)), 0);
        assert_eq!(meter.peek_rate(t0), 0);
    }

    #[test]
    fn shown_speed_paces_updates_and_computes_eta() {
        let t0 = Instant::now();
        let mut shown = ShownSpeed::new();
        assert_eq!(shown.update(1_000, t0), 1_000);
        // Before 990 ms elapses, value stays stable.
        assert_eq!(shown.update(5_000, t0 + Duration::from_millis(500)), 1_000);
        let after_1s = shown.update(5_000, t0 + Duration::from_secs(1));
        assert!(after_1s > 1_000 && after_1s < 5_000, "got {after_1s}");
        assert_eq!(shown.eta_secs(None), None);
        assert_eq!(shown.eta_secs(Some(0)), Some(0));
        assert_eq!(eta_secs_from_speed(0, Some(100)), None);
        assert_eq!(eta_secs_from_speed(100, Some(250)), Some(3));
    }

    #[test]
    fn history_bounds_capacity_and_2hz_cadence() {
        let mut hist = SpeedHistory::new(HISTORY_MAX_SAMPLES);
        let t0 = Instant::now();
        assert!(hist.push_at(10, t0));
        assert!(!hist.push_at(20, t0 + Duration::from_millis(200)));
        assert!(hist.push_at(30, t0 + Duration::from_millis(500)));
        assert_eq!(hist.len(), 2);

        for i in 0..300 {
            hist.push(i);
        }
        assert_eq!(hist.len(), HISTORY_MAX_SAMPLES);
        assert_eq!(hist.as_vec().last().copied(), Some(299));
        hist.clear();
        assert!(hist.is_empty());
    }
}
