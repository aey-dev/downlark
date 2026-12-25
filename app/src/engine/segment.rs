use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use parking_lot::Mutex;

use super::persist::SegmentRecord;

pub const SAFE_ZONE_SIZE: u64 = 1024 * 1024;
pub const SPLIT_ALIGN: u64 = 4096;
pub const MIN_SPLIT_SIZE: u64 = 1024 * 1024;
pub const TAKEOVER_COOLDOWN: Duration = Duration::from_secs(5);
pub const MIN_REQUEST_SIZE: u64 = 4 * 1024 * 1024;
pub const MAX_REQUEST_SIZE: u64 = 64 * 1024 * 1024;
const TAIL_RACE_MIN_ETA_SECS: f64 = 3.0;
const TAIL_RACE_ETA_RATIO: f64 = 4.0;
const TAIL_RACE_TINY_BYTES: u64 = 256 * 1024;
const TAIL_RACE_TINY_GRACE: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SegmentPlan {
    pub index: u32,
    pub start: u64,
    pub end: u64,
}

impl SegmentPlan {
    /// Splits `size` bytes into contiguous inclusive byte ranges.
    /// Zero-byte files return an empty list (no segments).
    pub fn split(size: u64, connections: u32, accept_ranges: bool) -> Vec<Self> {
        if size == 0 {
            return Vec::new();
        }
        let parts = if accept_ranges {
            connections.max(1) as u64
        } else {
            1
        };
        let parts = parts.min(size);
        let base = size / parts;
        let mut plans = Vec::with_capacity(parts as usize);
        let mut start = 0u64;
        for index in 0..parts {
            let extra = if index < size % parts { 1 } else { 0 };
            let len = base + extra;
            let end = start + len - 1;
            plans.push(Self {
                index: index as u32,
                start,
                end,
            });
            start = end + 1;
        }
        plans
    }
}

impl SegmentRecord {
    pub fn len(&self) -> u64 {
        if self.end_byte < self.start_byte {
            0
        } else {
            self.end_byte
                .saturating_sub(self.start_byte)
                .saturating_add(1)
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Checks that `segments` cover `[0, total_size)` completely with no gaps,
/// no overlaps, and every segment fully downloaded.
pub fn pieces_make_up_file(total_size: u64, segments: &[SegmentRecord]) -> bool {
    if total_size == 0 {
        return segments.is_empty();
    }
    if segments.is_empty() {
        return false;
    }
    let mut sorted: Vec<&SegmentRecord> = segments.iter().collect();
    sorted.sort_by_key(|s| (s.start_byte, s.end_byte));

    let mut expected_start = 0u64;
    for seg in sorted {
        if seg.end_byte < seg.start_byte {
            return false;
        }
        if seg.start_byte != expected_start {
            return false;
        }
        let seg_len = seg.len();
        if seg.downloaded < seg_len {
            return false;
        }
        let Some(next) = seg.end_byte.checked_add(1) else {
            return total_size == u64::MAX && expected_start == 0;
        };
        expected_start = next;
    }
    expected_start == total_size
}

/// Adaptive bounded request size scaling from 4 MiB to 64 MiB.
/// Never shrinks purely because throughput dropped; callers reset to
/// [`MIN_REQUEST_SIZE`] explicitly on error.
pub fn adaptive_next_request_size(
    prev_size: u64,
    speed_bps: f64,
    prev_speed_bps: f64,
    few_requests: bool,
) -> u64 {
    if few_requests {
        return MAX_REQUEST_SIZE;
    }
    let prev = prev_size.clamp(MIN_REQUEST_SIZE, MAX_REQUEST_SIZE);
    let target = if speed_bps.is_finite() && speed_bps > 0.0 {
        (speed_bps * 2.0) as u64
    } else {
        prev
    };
    let doubled = if prev_speed_bps > 0.0 && speed_bps > prev_speed_bps * 1.10 {
        prev.saturating_mul(2)
    } else {
        prev
    };
    target
        .max(doubled)
        .max(prev)
        .clamp(MIN_REQUEST_SIZE, MAX_REQUEST_SIZE)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Assignment {
    Owned {
        seg_idx: u32,
        start: u64,
        pos: u64,
        end: u64,
        safe_zone: u64,
        req_end: Option<u64>,
    },
    TailRacer {
        seg_idx: u32,
        pos: u64,
        end: u64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdvanceOutcome {
    Progressed,
    Finished,
    RacerWon,
    Ignored,
}

#[derive(Debug, Clone)]
struct Seg {
    idx: u32,
    start: u64,
    end: u64,
    /// Read cursor (next byte to read from network).
    pos: u64,
    /// Inclusive upper bound guaranteed not to be split away from `owner`.
    safe_zone: u64,
    /// Durable cursor (strictly updated from `Writer::checkpoint`).
    written: u64,
    /// Optional bounded HTTP request upper bound hint for cleaner splits.
    req_end: Option<u64>,
    owner: Option<u32>,
    racer: Option<u32>,
    racer_pos: u64,
    last_takeover: Option<Instant>,
    started_at: Option<Instant>,
    peak_rate: f64,
    /// Optional secondary range recorded when a racer reads out-of-order.
    extra: Option<(u64, u64)>,
}

impl Seg {
    fn is_done(&self) -> bool {
        self.pos > self.end
    }

    fn remaining(&self) -> u64 {
        if self.pos > self.end {
            0
        } else {
            self.end - self.pos + 1
        }
    }

    fn safe_remaining(&self) -> u64 {
        self.end.saturating_sub(self.safe_zone)
    }

    fn downloaded_from_pos(&self) -> u64 {
        self.pos.saturating_sub(self.start)
    }

    fn durable_downloaded(&self) -> u64 {
        self.written.saturating_sub(self.start)
    }
}

struct Inner {
    segs: Vec<Seg>,
    next_idx: u32,
    total_size: u64,
}

/// Thread-safe dynamic segment table supporting SafeZone splitting, 4 KiB
/// `req_end` split hints, adjacent zero-byte takeovers, and TailRacer hedging.
pub struct SegmentTable {
    inner: Mutex<Inner>,
    downloaded_atomic: AtomicU64,
}

impl SegmentTable {
    pub fn from_records(total_size: u64, records: &[SegmentRecord]) -> Self {
        let mut segs: Vec<Seg> = Vec::with_capacity(records.len());
        let mut next_idx = 0u32;
        let mut durable_total = 0u64;

        for rec in records {
            if rec.end_byte < rec.start_byte {
                continue;
            }
            let len = rec.len();
            let dl = rec.downloaded.min(len);
            let pos = rec.start_byte.saturating_add(dl);
            let safe_zone = if pos > rec.end_byte {
                rec.end_byte
            } else {
                pos.saturating_add(SAFE_ZONE_SIZE.saturating_sub(1))
                    .min(rec.end_byte)
            };
            durable_total = durable_total.saturating_add(dl);
            next_idx = next_idx.max(rec.idx.saturating_add(1));
            segs.push(Seg {
                idx: rec.idx,
                start: rec.start_byte,
                end: rec.end_byte,
                pos,
                safe_zone,
                written: pos,
                req_end: None,
                owner: None,
                racer: None,
                racer_pos: pos,
                last_takeover: None,
                started_at: None,
                peak_rate: 0.0,
                extra: None,
            });
        }
        segs.sort_by_key(|s| s.start);

        Self {
            inner: Mutex::new(Inner {
                segs,
                next_idx,
                total_size,
            }),
            downloaded_atomic: AtomicU64::new(durable_total),
        }
    }

    pub fn downloaded_bytes(&self) -> u64 {
        self.downloaded_atomic.load(Ordering::Relaxed)
    }

    pub fn total_size(&self) -> u64 {
        self.inner.lock().total_size
    }

    pub fn is_complete(&self) -> bool {
        let inner = self.inner.lock();
        if inner.total_size == 0 {
            return true;
        }
        !inner.segs.is_empty() && inner.segs.iter().all(|s| s.written > s.end)
    }

    /// Sets the active bounded request upper bound hint on a segment.
    pub fn set_req_end(&self, seg_idx: u32, worker_id: u32, req_end: Option<u64>) {
        let mut inner = self.inner.lock();
        if let Some(seg) = inner.segs.iter_mut().find(|s| s.idx == seg_idx) {
            if seg.owner == Some(worker_id) {
                seg.req_end = req_end.map(|r| r.min(seg.end));
            }
        }
    }

    /// Records the observed instantaneous speed for tail-racing ETA decisions.
    pub fn record_peak_rate(&self, seg_idx: u32, rate_bps: f64) {
        if !rate_bps.is_finite() || rate_bps <= 0.0 {
            return;
        }
        let mut inner = self.inner.lock();
        if let Some(seg) = inner.segs.iter_mut().find(|s| s.idx == seg_idx) {
            if rate_bps > seg.peak_rate {
                seg.peak_rate = rate_bps;
            }
        }
    }

    /// Acquires work for `worker_id` in priority order:
    /// 1. Unowned unfinished segment with largest remaining bytes.
    /// 2. Split candidate ordered by `end - safe_zone` descending (honoring 4 KiB
    ///    alignment and `req_end` hint).
    /// 3. `TailRacer` candidate only when `!speed_limited`.
    pub fn acquire(
        &self,
        worker_id: u32,
        allow_split: bool,
        allow_race: bool,
        typical_rate: f64,
        speed_limited: bool,
    ) -> Option<Assignment> {
        let now = Instant::now();
        let mut inner = self.inner.lock();

        // 1. Unowned unfinished segment with largest remaining bytes (tie-break by lowest start).
        if let Some(pos_idx) = inner
            .segs
            .iter()
            .enumerate()
            .filter(|(_, s)| s.owner.is_none() && !s.is_done())
            .max_by_key(|(_, s)| (s.remaining(), std::cmp::Reverse(s.start)))
            .map(|(i, _)| i)
        {
            let seg = &mut inner.segs[pos_idx];
            seg.owner = Some(worker_id);
            seg.started_at = Some(now);
            seg.safe_zone = seg
                .pos
                .saturating_add(SAFE_ZONE_SIZE.saturating_sub(1))
                .min(seg.end);
            return Some(Assignment::Owned {
                seg_idx: seg.idx,
                start: seg.start,
                pos: seg.pos,
                end: seg.end,
                safe_zone: seg.safe_zone,
                req_end: seg.req_end,
            });
        }

        // 2. Dynamic split ordered strictly by `end - safe_zone` descending.
        if allow_split {
            if let Some((best_pos, split_at)) = find_best_split(&inner.segs) {
                let new_idx = inner.next_idx;
                inner.next_idx = inner.next_idx.saturating_add(1);

                let new_end = inner.segs[best_pos].end;
                inner.segs[best_pos].end = split_at - 1;
                if inner.segs[best_pos].safe_zone > inner.segs[best_pos].end {
                    inner.segs[best_pos].safe_zone = inner.segs[best_pos].end;
                }
                if let Some(re) = inner.segs[best_pos].req_end {
                    if re > inner.segs[best_pos].end {
                        inner.segs[best_pos].req_end = Some(inner.segs[best_pos].end);
                    }
                }

                let safe_zone = split_at
                    .saturating_add(SAFE_ZONE_SIZE.saturating_sub(1))
                    .min(new_end);
                let new_seg = Seg {
                    idx: new_idx,
                    start: split_at,
                    end: new_end,
                    pos: split_at,
                    safe_zone,
                    written: split_at,
                    req_end: None,
                    owner: Some(worker_id),
                    racer: None,
                    racer_pos: split_at,
                    last_takeover: None,
                    started_at: Some(now),
                    peak_rate: 0.0,
                    extra: None,
                };
                inner.segs.insert(best_pos + 1, new_seg);

                return Some(Assignment::Owned {
                    seg_idx: new_idx,
                    start: split_at,
                    pos: split_at,
                    end: new_end,
                    safe_zone,
                    req_end: None,
                });
            }
        }

        // 3. TailRacer hedging — strictly suppressed under any speed limit.
        if allow_race && !speed_limited {
            let typical = if typical_rate.is_finite() && typical_rate > 0.0 {
                typical_rate
            } else {
                0.0
            };
            let typical_eta = if typical > 0.0 {
                (SAFE_ZONE_SIZE as f64) / typical
            } else {
                f64::INFINITY
            };

            let mut best: Option<(usize, u64)> = None;
            for (i, seg) in inner.segs.iter().enumerate() {
                if seg.is_done() || seg.owner.is_none() || seg.owner == Some(worker_id) || seg.racer.is_some() {
                    continue;
                }
                let rem = seg.remaining();
                let slow_tail = if seg.peak_rate > 0.0 {
                    let rem_eta = (rem as f64) / seg.peak_rate;
                    rem_eta > TAIL_RACE_MIN_ETA_SECS
                        && rem_eta > TAIL_RACE_ETA_RATIO * typical_eta.min(rem_eta)
                } else {
                    false
                };
                let tiny_stalled = rem <= TAIL_RACE_TINY_BYTES
                    && seg
                        .started_at
                        .map(|st| now.duration_since(st) >= TAIL_RACE_TINY_GRACE)
                        .unwrap_or(false);
                if (slow_tail || tiny_stalled)
                    && best.map(|(_, b_rem)| rem > b_rem).unwrap_or(true)
                {
                    best = Some((i, rem));
                }
            }
            if let Some((idx, _)) = best {
                let seg = &mut inner.segs[idx];
                seg.racer = Some(worker_id);
                seg.racer_pos = seg.pos;
                seg.extra = Some((seg.pos, seg.end));
                return Some(Assignment::TailRacer {
                    seg_idx: seg.idx,
                    pos: seg.pos,
                    end: seg.end,
                });
            }
        }

        None
    }

    /// Extends `safe_zone` ahead of the owning worker's current read position.
    pub fn extend_safe_zone(&self, seg_idx: u32, worker_id: u32) -> Option<u64> {
        let mut inner = self.inner.lock();
        let seg = inner.segs.iter_mut().find(|s| s.idx == seg_idx)?;
        if seg.owner != Some(worker_id) || seg.is_done() {
            return None;
        }
        let target = seg
            .pos
            .saturating_add(SAFE_ZONE_SIZE.saturating_sub(1))
            .min(seg.end);
        if target > seg.safe_zone {
            seg.safe_zone = target;
        }
        Some(seg.safe_zone)
    }

    /// Attempts to absorb the immediately adjacent zero-byte segment onto the
    /// same open socket, avoiding a TLS reconnect. Enforces a 5 s cooldown.
    pub fn take_over_neighbor(
        &self,
        seg_idx: u32,
        worker_id: u32,
        response_max_byte_end: Option<u64>,
    ) -> Option<u32> {
        let now = Instant::now();
        let mut inner = self.inner.lock();
        let pos_idx = inner.segs.iter().position(|s| s.idx == seg_idx)?;
        let cur_owner = inner.segs[pos_idx].owner;
        if cur_owner != Some(worker_id) && !(cur_owner.is_none() && inner.segs[pos_idx].is_done()) {
            return None;
        }
        if let Some(last) = inner.segs[pos_idx].last_takeover {
            if now.duration_since(last) < TAKEOVER_COOLDOWN {
                return None;
            }
        }
        let neighbor_idx = pos_idx + 1;
        if neighbor_idx >= inner.segs.len() {
            return None;
        }
        let cur_end = inner.segs[pos_idx].end;
        let nb = &inner.segs[neighbor_idx];
        if nb.start != cur_end.checked_add(1)? {
            return None;
        }
        if nb.downloaded_from_pos() != 0 || nb.racer.is_some() {
            return None;
        }
        if let Some(max_end) = response_max_byte_end {
            if nb.end > max_end {
                return None;
            }
        }

        let absorbed_id = nb.idx;
        let absorbed_end = nb.end;
        inner.segs.remove(neighbor_idx);
        let cur = &mut inner.segs[pos_idx];
        cur.owner = Some(worker_id);
        cur.end = absorbed_end;
        cur.last_takeover = Some(now);
        cur.safe_zone = cur
            .pos
            .saturating_add(SAFE_ZONE_SIZE.saturating_sub(1))
            .min(cur.end);
        Some(absorbed_id)
    }

    /// Advances the read cursor for either the segment owner or tail racer.
    pub fn advance_pos(
        &self,
        seg_idx: u32,
        worker_id: u32,
        new_pos: u64,
        is_racer: bool,
    ) -> AdvanceOutcome {
        let mut inner = self.inner.lock();
        let Some(seg) = inner.segs.iter_mut().find(|s| s.idx == seg_idx) else {
            return AdvanceOutcome::Ignored;
        };
        let end_plus_one = seg.end.saturating_add(1);
        let clamped = new_pos.min(end_plus_one);

        if is_racer {
            if seg.racer != Some(worker_id) {
                return AdvanceOutcome::Ignored;
            }
            if clamped > seg.racer_pos {
                seg.racer_pos = clamped;
            }
            if seg.racer_pos > seg.pos {
                let delta = seg.racer_pos - seg.pos;
                seg.pos = seg.racer_pos;
                self.downloaded_atomic.fetch_add(delta, Ordering::Relaxed);
                let target_safe = seg
                    .pos
                    .saturating_add(SAFE_ZONE_SIZE.saturating_sub(1))
                    .min(seg.end);
                if target_safe > seg.safe_zone {
                    seg.safe_zone = target_safe;
                }
            }
            if clamped > seg.end {
                seg.owner = Some(worker_id);
                seg.racer = None;
                seg.extra = None;
                return AdvanceOutcome::RacerWon;
            }
            return AdvanceOutcome::Progressed;
        }

        if seg.owner != Some(worker_id) {
            return AdvanceOutcome::Ignored;
        }
        if clamped > seg.pos {
            let delta = clamped - seg.pos;
            seg.pos = clamped;
            self.downloaded_atomic.fetch_add(delta, Ordering::Relaxed);
            let target_safe = seg
                .pos
                .saturating_add(SAFE_ZONE_SIZE.saturating_sub(1))
                .min(seg.end);
            if target_safe > seg.safe_zone {
                seg.safe_zone = target_safe;
            }
        }
        if seg.is_done() {
            seg.owner = None;
            seg.racer = None;
            seg.extra = None;
            AdvanceOutcome::Finished
        } else {
            AdvanceOutcome::Progressed
        }
    }

    /// Releases a worker on failure/cancel. If a `TailRacer` is active on the
    /// segment, promotes the racer to `owner` immediately.
    pub fn release(&self, seg_idx: u32, worker_id: u32) {
        let mut inner = self.inner.lock();
        if let Some(seg) = inner.segs.iter_mut().find(|s| s.idx == seg_idx) {
            if seg.owner == Some(worker_id) {
                if let Some(racer_id) = seg.racer.take() {
                    seg.owner = Some(racer_id);
                    seg.extra = None;
                } else {
                    seg.owner = None;
                }
            } else if seg.racer == Some(worker_id) {
                seg.racer = None;
                seg.extra = None;
            }
        }
    }

    /// Updates durable `written` cursors strictly from `Writer::checkpoint` output.
    pub fn mark_durable(&self, durable_map: &HashMap<u32, u64>) {
        let mut inner = self.inner.lock();
        for seg in &mut inner.segs {
            if let Some(&end_exclusive) = durable_map.get(&seg.idx) {
                let capped = end_exclusive.min(seg.pos).min(seg.end.saturating_add(1));
                if capped > seg.written {
                    seg.written = capped;
                }
            }
        }
    }

    /// Snapshots durable segment progress (`written - start` ONLY) for SQLite persistence.
    pub fn snapshot_records(&self, download_id: &str) -> Vec<SegmentRecord> {
        let inner = self.inner.lock();
        inner
            .segs
            .iter()
            .map(|seg| SegmentRecord {
                download_id: download_id.to_string(),
                idx: seg.idx,
                start_byte: seg.start,
                end_byte: seg.end,
                downloaded: seg.durable_downloaded(),
            })
            .collect()
    }

    /// Verifies structural and cursor invariants across the entire segment table.
    pub fn check_invariants(&self, total_size: u64) -> Result<(), String> {
        let inner = self.inner.lock();
        if inner.total_size != total_size {
            return Err(format!(
                "total_size mismatch: table={} expected={total_size}",
                inner.total_size
            ));
        }
        if total_size == 0 {
            return if inner.segs.is_empty() {
                Ok(())
            } else {
                Err("zero-byte file must have zero segments".into())
            };
        }
        if inner.segs.is_empty() {
            return Err("non-empty file has no segments".into());
        }

        let mut expected_start = 0u64;
        for seg in &inner.segs {
            if seg.end < seg.start {
                return Err(format!("seg {} inverted: {}..={}", seg.idx, seg.start, seg.end));
            }
            if seg.start != expected_start {
                return Err(format!(
                    "gap/overlap before seg {}: expected {expected_start}, got {}",
                    seg.idx, seg.start
                ));
            }
            let end_excl = seg.end.saturating_add(1);
            if seg.written < seg.start || seg.written > seg.pos {
                return Err(format!(
                    "seg {} durable cursor invalid: start={} written={} pos={}",
                    seg.idx, seg.start, seg.written, seg.pos
                ));
            }
            if seg.pos > end_excl {
                return Err(format!(
                    "seg {} pos past end: pos={} end={}",
                    seg.idx, seg.pos, seg.end
                ));
            }
            if !seg.is_done() && seg.safe_zone.saturating_add(1) < seg.pos {
                return Err(format!(
                    "seg {} safe_zone behind pos: safe={} pos={}",
                    seg.idx, seg.safe_zone, seg.pos
                ));
            }
            expected_start = end_excl;
        }
        if expected_start != total_size {
            return Err(format!(
                "coverage mismatch: covered={expected_start} total={total_size}"
            ));
        }
        Ok(())
    }
}

fn align_up(value: u64, align: u64) -> u64 {
    if align == 0 {
        return value;
    }
    let rem = value % align;
    if rem == 0 {
        value
    } else {
        value.saturating_add(align - rem)
    }
}

fn find_best_split(segs: &[Seg]) -> Option<(usize, u64)> {
    let mut best: Option<(usize, u64, u64)> = None;
    for (i, seg) in segs.iter().enumerate() {
        if seg.is_done() {
            continue;
        }
        let safe_rem = seg.safe_remaining();
        if safe_rem < MIN_SPLIT_SIZE {
            continue;
        }
        let min_after_safe = seg.safe_zone.saturating_add(1);
        let raw_mid = min_after_safe.saturating_add(safe_rem / 2);
        let mut split_at = align_up(raw_mid, SPLIT_ALIGN);

        // Prefer the owning worker's bounded `req_end` hint when it splits cleanly.
        if let Some(hint) = seg.req_end {
            let aligned_hint = align_up(hint.saturating_add(1), SPLIT_ALIGN);
            if aligned_hint > raw_mid
                && aligned_hint < seg.end
                && seg.end.saturating_sub(aligned_hint) >= MIN_SPLIT_SIZE
            {
                split_at = aligned_hint;
            }
        }

        if split_at <= min_after_safe || split_at > seg.end {
            continue;
        }
        if seg.end.saturating_sub(split_at).saturating_add(1) < MIN_SPLIT_SIZE / 2 {
            continue;
        }
        if best.map(|(_, _, b_rem)| safe_rem > b_rem).unwrap_or(true) {
            best = Some((i, split_at, safe_rem));
        }
    }
    best.map(|(i, at, _)| (i, at))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recs_from_plans(id: &str, plans: Vec<SegmentPlan>) -> Vec<SegmentRecord> {
        plans
            .into_iter()
            .map(|p| SegmentRecord {
                download_id: id.into(),
                idx: p.index,
                start_byte: p.start,
                end_byte: p.end,
                downloaded: 0,
            })
            .collect()
    }

    #[test]
    fn zero_byte_has_no_segments() {
        assert!(SegmentPlan::split(0, 8, true).is_empty());
        assert!(pieces_make_up_file(0, &[]));
        let table = SegmentTable::from_records(0, &[]);
        assert!(table.is_complete());
        assert!(table.check_invariants(0).is_ok());
    }

    #[test]
    fn splits_evenly_and_validates_pieces() {
        let parts = SegmentPlan::split(1000, 8, true);
        assert_eq!(parts.len(), 8);
        assert_eq!(parts[0].start, 0);
        assert_eq!(parts.last().unwrap().end, 999);
        let mut recs = recs_from_plans("d1", parts);
        assert!(!pieces_make_up_file(1000, &recs));
        for r in &mut recs {
            r.downloaded = r.len();
        }
        assert!(pieces_make_up_file(1000, &recs));
    }

    #[test]
    fn safe_zone_split_ordering_and_req_end_hint() {
        let total = 32 * 1024 * 1024;
        let recs = recs_from_plans("d2", SegmentPlan::split(total, 1, true));
        let table = SegmentTable::from_records(total, &recs);

        let a1 = table.acquire(1, true, false, 0.0, false).unwrap();
        assert!(matches!(a1, Assignment::Owned { seg_idx: 0, .. }));
        let hint = 20 * 1024 * 1024 - 1;
        table.set_req_end(0, 1, Some(hint));

        let a2 = table.acquire(2, true, false, 0.0, false).unwrap();
        match a2 {
            Assignment::Owned { start, end, .. } => {
                assert_eq!(start, 20 * 1024 * 1024);
                assert_eq!(start % SPLIT_ALIGN, 0);
                assert_eq!(end, total - 1);
            }
            _ => panic!("expected split Owned assignment"),
        }
        assert!(table.check_invariants(total).is_ok());
    }

    #[test]
    fn takeover_and_tail_racer_suppressed_under_speed_limit() {
        let total = 8 * 1024 * 1024;
        let recs = recs_from_plans("d3", SegmentPlan::split(total, 2, true));
        let table = SegmentTable::from_records(total, &recs);

        let a1 = table.acquire(1, false, false, 0.0, false).unwrap();
        let seg0 = match a1 {
            Assignment::Owned { seg_idx, .. } => seg_idx,
            _ => panic!("expected owned"),
        };
        assert_eq!(table.take_over_neighbor(seg0, 1, Some(total - 1)), Some(1));
        assert!(table.check_invariants(total).is_ok());

        table.record_peak_rate(seg0, 1024.0);
        // Suppressed under speed limit.
        assert!(table.acquire(2, false, true, 10_000_000.0, true).is_none());
        // Enabled when unlimited.
        assert!(matches!(
            table.acquire(2, false, true, 10_000_000.0, false),
            Some(Assignment::TailRacer { .. })
        ));
    }

    #[test]
    fn durable_snapshot_only_persists_written_bytes() {
        let total = 4 * 1024 * 1024;
        let recs = recs_from_plans("d4", SegmentPlan::split(total, 1, true));
        let table = SegmentTable::from_records(total, &recs);
        assert!(table.acquire(1, false, false, 0.0, false).is_some());
        assert_eq!(
            table.advance_pos(0, 1, 1024 * 1024, false),
            AdvanceOutcome::Progressed
        );
        // Before mark_durable, snapshot still reports 0 bytes durable.
        assert_eq!(table.snapshot_records("d4")[0].downloaded, 0);
        let mut durable = HashMap::new();
        durable.insert(0, 512 * 1024);
        table.mark_durable(&durable);
        assert_eq!(table.snapshot_records("d4")[0].downloaded, 512 * 1024);
        assert!(table.check_invariants(total).is_ok());
    }

    #[test]
    fn adaptive_request_size_rules() {
        assert_eq!(
            adaptive_next_request_size(MIN_REQUEST_SIZE, 100.0, 1000.0, false),
            MIN_REQUEST_SIZE
        );
        assert_eq!(
            adaptive_next_request_size(MIN_REQUEST_SIZE, 2_000_000.0, 1_000_000.0, false),
            MIN_REQUEST_SIZE * 2
        );
        assert_eq!(
            adaptive_next_request_size(MIN_REQUEST_SIZE, 10_000.0, 10_000.0, true),
            MAX_REQUEST_SIZE
        );
        assert_eq!(
            adaptive_next_request_size(MAX_REQUEST_SIZE, 500_000_000.0, 1.0, false),
            MAX_REQUEST_SIZE
        );
    }
}
