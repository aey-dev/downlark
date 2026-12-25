use chrono::{DateTime, Datelike, Local, LocalResult, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta, TimeZone, Timelike, Weekday};
use serde::{Deserialize, Serialize};

/// Catch-up window (30 minutes) after waking from sleep or launching the app late.
pub const CATCH_UP_WINDOW_SECS: i64 = 30 * 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ScheduleKind {
    OneTime,
    #[default]
    Weekly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PowerAction {
    #[default]
    None,
    Sleep,
    Hibernate,
    Lock,
    Shutdown,
}

/// Persisted schedule entry supporting independent start and stop times,
/// weekly weekday bitmasks (bit 0 = Monday .. bit 6 = Sunday), and midnight wrap.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleEntry {
    pub id: String,
    pub queue_id: String,
    pub kind: ScheduleKind,
    pub start_hm: (u8, u8),
    pub stop_hm: Option<(u8, u8)>,
    pub days_mask: u8,
    pub one_time_ts: Option<i64>,
    pub power_action: PowerAction,
    pub enabled: bool,
    pub stop_pending: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScheduledEventKind {
    Start,
    Stop,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduledEvent {
    pub entry_id: String,
    pub queue_id: String,
    pub kind: ScheduledEventKind,
    pub at: DateTime<Local>,
    pub is_catch_up: bool,
    pub power_action: PowerAction,
}

pub fn day_bit(weekday: Weekday) -> u8 {
    1u8 << weekday.num_days_from_monday()
}

pub fn is_day_enabled(days_mask: u8, weekday: Weekday) -> bool {
    (days_mask & day_bit(weekday)) != 0
}

/// Computes the exact next `Start` or `Stop` event across all enabled schedules for `sleep_until` (0 Hz polling).
///
/// Handles:
/// - `OneTime` schedules (with 30-minute catch-up window after missed start).
/// - `Weekly` schedules scanning `offset in -1..=7` so midnight-wrapping stop times
///   (`stop_hm <= start_hm`) properly match the previous weekday's start.
/// - Independent start and stop events so restarts mid-window still fire `Stop`.
/// - DST gaps/ambiguities via `Local.from_local_datetime`.
pub fn next_event(entries: &[ScheduleEntry], now: DateTime<Local>) -> Option<ScheduledEvent> {
    let mut best: Option<ScheduledEvent> = None;

    for entry in entries {
        if !entry.enabled {
            continue;
        }
        if let Some(candidate) = next_event_for_entry(entry, now) {
            let replace = match &best {
                None => true,
                Some(current) => {
                    candidate.at < current.at
                        || (candidate.at == current.at
                            && candidate.kind == ScheduledEventKind::Start
                            && current.kind == ScheduledEventKind::Stop)
                }
            };
            if replace {
                best = Some(candidate);
            }
        }
    }

    best
}

fn next_event_for_entry(entry: &ScheduleEntry, now: DateTime<Local>) -> Option<ScheduledEvent> {
    let mut best: Option<ScheduledEvent> = None;
    let mut consider = |ev: ScheduledEvent| {
        let replace = match &best {
            None => true,
            Some(cur) => {
                ev.at < cur.at
                    || (ev.at == cur.at
                        && ev.kind == ScheduledEventKind::Start
                        && cur.kind == ScheduledEventKind::Stop)
            }
        };
        if replace {
            best = Some(ev);
        }
    };

    match entry.kind {
        ScheduleKind::OneTime => {
            if let Some(ts) = entry.one_time_ts {
                if let Some(utc) = DateTime::from_timestamp(ts, 0) {
                    let start_dt = utc.with_timezone(&Local);
                    let stop_dt = entry.stop_hm.and_then(|(sh, sm)| {
                        let base_date = start_dt.date_naive();
                        let mut stop_date = base_date;
                        if (sh, sm) <= (start_dt.time().hour() as u8, start_dt.time().minute() as u8)
                        {
                            stop_date = stop_date.succ_opt()?;
                        }
                        resolve_local_hm(stop_date, sh, sm)
                    });

                    if !entry.stop_pending {
                        if start_dt >= now {
                            consider(ScheduledEvent {
                                entry_id: entry.id.clone(),
                                queue_id: entry.queue_id.clone(),
                                kind: ScheduledEventKind::Start,
                                at: start_dt,
                                is_catch_up: false,
                                power_action: PowerAction::None,
                            });
                        } else {
                            let late_secs = now.signed_duration_since(start_dt).num_seconds();
                            let window_open = stop_dt.map(|s| now < s).unwrap_or(true);
                            if late_secs <= CATCH_UP_WINDOW_SECS && window_open {
                                consider(ScheduledEvent {
                                    entry_id: entry.id.clone(),
                                    queue_id: entry.queue_id.clone(),
                                    kind: ScheduledEventKind::Start,
                                    at: now,
                                    is_catch_up: true,
                                    power_action: PowerAction::None,
                                });
                            }
                        }
                    }

                    if let Some(s_dt) = stop_dt {
                        if s_dt >= now {
                            consider(ScheduledEvent {
                                entry_id: entry.id.clone(),
                                queue_id: entry.queue_id.clone(),
                                kind: ScheduledEventKind::Stop,
                                at: s_dt,
                                is_catch_up: false,
                                power_action: entry.power_action,
                            });
                        }
                    }
                }
            } else if entry.stop_pending {
                if let Some((sh, sm)) = entry.stop_hm {
                    let today = now.date_naive();
                    if let Some(cand_today) = resolve_local_hm(today, sh, sm) {
                        let at = if cand_today >= now {
                            cand_today
                        } else {
                            today
                                .succ_opt()
                                .and_then(|d| resolve_local_hm(d, sh, sm))
                                .unwrap_or(cand_today)
                        };
                        consider(ScheduledEvent {
                            entry_id: entry.id.clone(),
                            queue_id: entry.queue_id.clone(),
                            kind: ScheduledEventKind::Stop,
                            at,
                            is_catch_up: false,
                            power_action: entry.power_action,
                        });
                    }
                }
            }
        }
        ScheduleKind::Weekly => {
            if entry.days_mask == 0 {
                return None;
            }
            let (start_h, start_m) = entry.start_hm;
            if start_h >= 24 || start_m >= 60 {
                return None;
            }
            let today = now.date_naive();

            // Scan -1..=7 so midnight-wrapping stops from yesterday (offset = -1) are caught.
            for offset in -1i64..=7i64 {
                let Some(start_date) = today.checked_add_signed(TimeDelta::days(offset)) else {
                    continue;
                };
                if !is_day_enabled(entry.days_mask, start_date.weekday()) {
                    continue;
                }
                let Some(start_dt) = resolve_local_hm(start_date, start_h, start_m) else {
                    continue;
                };

                let stop_dt = entry.stop_hm.and_then(|(stop_h, stop_m)| {
                    if stop_h >= 24 || stop_m >= 60 {
                        return None;
                    }
                    let stop_date = if (stop_h, stop_m) <= (start_h, start_m) {
                        start_date.succ_opt()?
                    } else {
                        start_date
                    };
                    resolve_local_hm(stop_date, stop_h, stop_m)
                });

                if !entry.stop_pending {
                    if start_dt >= now {
                        consider(ScheduledEvent {
                            entry_id: entry.id.clone(),
                            queue_id: entry.queue_id.clone(),
                            kind: ScheduledEventKind::Start,
                            at: start_dt,
                            is_catch_up: false,
                            power_action: PowerAction::None,
                        });
                    } else {
                        let late_secs = now.signed_duration_since(start_dt).num_seconds();
                        let window_open = stop_dt.map(|s| now < s).unwrap_or(true);
                        if late_secs <= CATCH_UP_WINDOW_SECS && window_open {
                            consider(ScheduledEvent {
                                entry_id: entry.id.clone(),
                                queue_id: entry.queue_id.clone(),
                                kind: ScheduledEventKind::Start,
                                at: now,
                                is_catch_up: true,
                                power_action: PowerAction::None,
                            });
                        }
                    }
                }

                if let Some(s_dt) = stop_dt {
                    if s_dt >= now {
                        consider(ScheduledEvent {
                            entry_id: entry.id.clone(),
                            queue_id: entry.queue_id.clone(),
                            kind: ScheduledEventKind::Stop,
                            at: s_dt,
                            is_catch_up: false,
                            power_action: entry.power_action,
                        });
                    }
                }
            }
        }
    }

    best
}

fn resolve_local_hm(date: NaiveDate, hour: u8, minute: u8) -> Option<DateTime<Local>> {
    let time = NaiveTime::from_hms_opt(hour as u32, minute as u32, 0)?;
    let naive = NaiveDateTime::new(date, time);
    match Local.from_local_datetime(&naive) {
        LocalResult::Single(dt) => Some(dt),
        LocalResult::Ambiguous(earliest, _) => Some(earliest),
        LocalResult::None => {
            // Spring-forward DST gap: shift forward by 1 hour.
            let shifted = naive.checked_add_signed(TimeDelta::hours(1))?;
            Local.from_local_datetime(&shifted).earliest()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local_at(y: i32, m: u32, d: u32, hh: u32, mm: u32) -> DateTime<Local> {
        let date = NaiveDate::from_ymd_opt(y, m, d).unwrap();
        let time = NaiveTime::from_hms_opt(hh, mm, 0).unwrap();
        Local
            .from_local_datetime(&NaiveDateTime::new(date, time))
            .earliest()
            .unwrap()
    }

    #[test]
    fn disabled_entry_ignored() {
        let now = local_at(2026, 6, 1, 10, 0);
        let entry = ScheduleEntry {
            id: "1".into(),
            queue_id: "default".into(),
            kind: ScheduleKind::Weekly,
            start_hm: (11, 0),
            stop_hm: Some((12, 0)),
            days_mask: 0x7f,
            one_time_ts: None,
            power_action: PowerAction::None,
            enabled: false,
            stop_pending: false,
        };
        assert!(next_event(&[entry], now).is_none());
    }

    #[test]
    fn weekly_midnight_wrap_matches_previous_weekday() {
        // 2026-06-01 is Monday. Entry runs ONLY on Sunday (bit 6), 23:00 -> 02:00.
        // At Monday 00:30, next event MUST be Stop at Monday 02:00 (from Sunday's start)!
        let now = local_at(2026, 6, 1, 0, 30);
        assert_eq!(now.weekday(), Weekday::Mon);
        let entry = ScheduleEntry {
            id: "wrap".into(),
            queue_id: "night".into(),
            kind: ScheduleKind::Weekly,
            start_hm: (23, 0),
            stop_hm: Some((2, 0)),
            days_mask: day_bit(Weekday::Sun),
            one_time_ts: None,
            power_action: PowerAction::Sleep,
            enabled: true,
            stop_pending: false,
        };
        let ev = next_event(&[entry], now).expect("should find wrapped stop event");
        assert_eq!(ev.kind, ScheduledEventKind::Stop);
        assert_eq!(ev.at, local_at(2026, 6, 1, 2, 0));
        assert_eq!(ev.power_action, PowerAction::Sleep);
    }

    #[test]
    fn catch_up_window_triggers_missed_start_within_30_min() {
        let now = local_at(2026, 6, 1, 10, 15);
        let entry = ScheduleEntry {
            id: "c1".into(),
            queue_id: "q".into(),
            kind: ScheduleKind::Weekly,
            start_hm: (10, 0),
            stop_hm: Some((12, 0)),
            days_mask: day_bit(Weekday::Mon),
            one_time_ts: None,
            power_action: PowerAction::None,
            enabled: true,
            stop_pending: false,
        };
        let ev = next_event(std::slice::from_ref(&entry), now).unwrap();
        assert_eq!(ev.kind, ScheduledEventKind::Start);
        assert!(ev.is_catch_up);
        assert_eq!(ev.at, now);

        // Outside 30-min catch-up window: only Stop at 12:00 remains.
        let late = local_at(2026, 6, 1, 10, 45);
        let ev2 = next_event(&[entry], late).unwrap();
        assert_eq!(ev2.kind, ScheduledEventKind::Stop);
        assert_eq!(ev2.at, local_at(2026, 6, 1, 12, 0));
    }

    #[test]
    fn one_time_schedule_and_catch_up() {
        let target = local_at(2026, 6, 10, 14, 0);
        let entry = ScheduleEntry {
            id: "ot".into(),
            queue_id: "q".into(),
            kind: ScheduleKind::OneTime,
            start_hm: (14, 0),
            stop_hm: Some((16, 0)),
            days_mask: 0,
            one_time_ts: Some(target.timestamp()),
            power_action: PowerAction::Shutdown,
            enabled: true,
            stop_pending: false,
        };

        let before = local_at(2026, 6, 10, 13, 30);
        let ev = next_event(std::slice::from_ref(&entry), before).unwrap();
        assert_eq!(ev.kind, ScheduledEventKind::Start);
        assert!(!ev.is_catch_up);

        let after_10m = local_at(2026, 6, 10, 14, 10);
        let ev2 = next_event(&[entry], after_10m).unwrap();
        assert_eq!(ev2.kind, ScheduledEventKind::Start);
        assert!(ev2.is_catch_up);
    }
}
