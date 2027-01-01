//! What is known about updates and what is being done about them.
//!
//! Every change goes through [`UpdateModel::apply`]. Answers carry the number of
//! the job that produced them, so a late or cancelled one is dropped.

use crate::updater::{ReleaseInfo, StageError, StagedUpdate, UpdateProgress};

const DAY_SECS: i64 = 24 * 60 * 60;
const HOUR_SECS: i64 = 60 * 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailStage {
    Check,
    Download,
    Verify,
    Restart,
}

#[derive(Debug, Clone, Default)]
pub enum UpdateState {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available,
    Downloading {
        done: u64,
        total: u64,
        speed_bps: u64,
    },
    /// Checksum and extraction.
    Verifying,
    ReadyToRestart(StagedUpdate),
    Failed {
        stage: FailStage,
        reason: String,
    },
}

pub enum UpdateEvent {
    CheckStarted,
    CheckFinished {
        job: u64,
        result: Result<Box<ReleaseInfo>, String>,
        now: i64,
    },
    DownloadStarted,
    Progress {
        job: u64,
        progress: UpdateProgress,
    },
    Staged {
        job: u64,
        result: Result<StagedUpdate, StageError>,
    },
    CancelRequested,
    RestartFailed(String),
    RestartRetried,
}

#[derive(Default)]
pub struct UpdateModel {
    /// Newest release seen; kept when a later check fails.
    pub release: Option<ReleaseInfo>,
    /// Last successful check, Unix seconds.
    pub last_checked: Option<i64>,
    pub state: UpdateState,
    pub check_job: u64,
    pub download_job: u64,
    retry_staged: Option<StagedUpdate>,
}

impl UpdateModel {
    /// A download, its verification or a staged update that checks must not disturb.
    pub fn busy(&self) -> bool {
        matches!(
            self.state,
            UpdateState::Downloading { .. }
                | UpdateState::Verifying
                | UpdateState::ReadyToRestart(_)
        )
    }

    pub fn newer_release(&self) -> Option<&ReleaseInfo> {
        self.release.as_ref().filter(|r| r.is_newer_than_current())
    }

    pub fn is_skipped(&self, skipped_tag: &str) -> bool {
        self.newer_release().is_some_and(|r| r.tag == skipped_tag)
    }

    /// The tag to draw attention to: newer than this build and not skipped.
    pub fn notify_tag(&self, skipped_tag: &str) -> Option<&str> {
        self.newer_release()
            .map(|r| r.tag.as_str())
            .filter(|&tag| tag != skipped_tag)
    }

    /// Applies one event; `false` means it did not fit and changed nothing.
    pub fn apply(&mut self, event: UpdateEvent) -> bool {
        use UpdateState as S;
        let running = matches!(self.state, S::Downloading { .. } | S::Verifying);
        match event {
            UpdateEvent::CheckStarted => {
                if self.busy() || matches!(self.state, S::Checking) {
                    return false;
                }
                self.check_job += 1;
                self.state = S::Checking;
            }
            UpdateEvent::CheckFinished { job, result, now } => {
                if job != self.check_job || !matches!(self.state, S::Checking) {
                    return false;
                }
                match result {
                    Ok(release) => {
                        self.last_checked = Some(now);
                        self.state = if release.is_newer_than_current() {
                            S::Available
                        } else {
                            S::UpToDate
                        };
                        self.release = Some(*release);
                    }
                    Err(reason) => {
                        self.state = S::Failed {
                            stage: FailStage::Check,
                            reason,
                        };
                    }
                }
            }
            UpdateEvent::DownloadStarted => {
                if self.busy() || matches!(self.state, S::Checking) {
                    return false;
                }
                let Some(total) = self.newer_release().map(|r| {
                    r.download_size(mdm_proto::portable::is_portable())
                        .unwrap_or(0)
                }) else {
                    return false;
                };
                self.download_job += 1;
                self.state = S::Downloading {
                    done: 0,
                    total,
                    speed_bps: 0,
                };
            }
            UpdateEvent::Progress { job, progress } => {
                if job != self.download_job || !running {
                    return false;
                }
                match progress {
                    UpdateProgress::Downloading {
                        done,
                        total,
                        speed_bps,
                    } => {
                        if !matches!(self.state, S::Downloading { .. }) {
                            return false;
                        }
                        self.state = S::Downloading {
                            done,
                            total,
                            speed_bps,
                        };
                    }
                    UpdateProgress::Verifying => self.state = S::Verifying,
                }
            }
            UpdateEvent::Staged { job, result } => {
                if job != self.download_job || !running {
                    return false;
                }
                self.state = match result {
                    Ok(staged) => S::ReadyToRestart(staged),
                    Err(StageError::Cancelled) => S::Available,
                    Err(StageError::Download(reason)) => S::Failed {
                        stage: FailStage::Download,
                        reason,
                    },
                    Err(StageError::Verify(reason)) => S::Failed {
                        stage: FailStage::Verify,
                        reason,
                    },
                };
            }
            UpdateEvent::CancelRequested => {
                if !running {
                    return false;
                }
                self.download_job += 1;
                self.state = S::Available;
            }
            UpdateEvent::RestartFailed(reason) => {
                let S::ReadyToRestart(staged) = &self.state else {
                    return false;
                };
                self.retry_staged = Some(staged.clone());
                self.state = S::Failed {
                    stage: FailStage::Restart,
                    reason,
                };
            }
            UpdateEvent::RestartRetried => {
                if !matches!(
                    self.state,
                    S::Failed {
                        stage: FailStage::Restart,
                        ..
                    }
                ) {
                    return false;
                }
                let Some(staged) = self.retry_staged.take() else {
                    return false;
                };
                self.state = S::ReadyToRestart(staged);
            }
        }
        true
    }
}

/// Whether the daily mode should check now. Zero means "never happened".
/// A failed check is repeated at most once an hour.
pub fn daily_check_due(last_success: i64, last_attempt: i64, now: i64) -> bool {
    // A time in the future (clock moved back) does not count as recent.
    let recent = |at: i64, window: i64| at > 0 && (0..window).contains(&(now - at));
    !recent(last_success, DAY_SECS) && !recent(last_attempt, HOUR_SECS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::updater::SemVer;

    fn release(version: &str) -> Box<ReleaseInfo> {
        Box::new(ReleaseInfo {
            tag: format!("v{version}"),
            version: SemVer::parse(version),
            html_url: String::new(),
            notes: String::new(),
            notes_truncated: false,
            published_at: None,
            sha256sums_url: None,
            app_zip: None,
            portable_zip: None,
            firefox_xpi: None,
            chromium_zip: None,
        })
    }

    fn staged() -> StagedUpdate {
        StagedUpdate {
            staging_dir: "stage".into(),
            script_path: "apply-update.ps1".into(),
            target_dir: "app".into(),
            exe_name: "app.exe".into(),
        }
    }

    fn checked(version: &str) -> UpdateModel {
        let mut model = UpdateModel::default();
        assert!(model.apply(UpdateEvent::CheckStarted));
        let job = model.check_job;
        assert!(model.apply(UpdateEvent::CheckFinished {
            job,
            result: Ok(release(version)),
            now: 100,
        }));
        model
    }

    fn downloading() -> UpdateModel {
        let mut model = checked("999.0.0");
        assert!(model.apply(UpdateEvent::DownloadStarted));
        model
    }

    fn progress(done: u64) -> UpdateProgress {
        UpdateProgress::Downloading {
            done,
            total: 10,
            speed_bps: 5,
        }
    }

    #[test]
    fn a_check_ends_available_up_to_date_or_failed() {
        assert!(matches!(checked("999.0.0").state, UpdateState::Available));
        let mut model = checked("0.0.1");
        assert!(matches!(model.state, UpdateState::UpToDate));
        assert_eq!(model.last_checked, Some(100));
        assert!(model.apply(UpdateEvent::CheckStarted));
        assert!(!model.apply(UpdateEvent::CheckStarted), "one check at a time");
        let job = model.check_job;
        assert!(model.apply(UpdateEvent::CheckFinished {
            job,
            result: Err("offline".into()),
            now: 200,
        }));
        assert!(matches!(
            model.state,
            UpdateState::Failed {
                stage: FailStage::Check,
                ..
            }
        ));
        assert!(model.release.is_some(), "a failed check keeps what is known");
        assert_eq!(model.last_checked, Some(100));
    }

    #[test]
    fn download_verify_ready_and_restart_retry() {
        let mut model = downloading();
        let job = model.download_job;
        assert!(model.apply(UpdateEvent::Progress {
            job,
            progress: progress(4)
        }));
        assert!(matches!(
            model.state,
            UpdateState::Downloading { done: 4, .. }
        ));
        assert!(model.apply(UpdateEvent::Progress {
            job,
            progress: UpdateProgress::Verifying
        }));
        assert!(!model.apply(UpdateEvent::Progress {
            job,
            progress: progress(9)
        }));
        assert!(model.apply(UpdateEvent::Staged {
            job,
            result: Ok(staged())
        }));
        assert!(!model.apply(UpdateEvent::CheckStarted), "ready is not disturbed");
        assert!(!model.apply(UpdateEvent::DownloadStarted));
        assert!(model.apply(UpdateEvent::RestartFailed("no powershell".into())));
        assert!(model.apply(UpdateEvent::RestartRetried));
        assert!(matches!(model.state, UpdateState::ReadyToRestart(_)));
    }

    #[test]
    fn stage_errors_keep_their_stage_and_can_be_retried() {
        for (error, stage) in [
            (StageError::Download("x".into()), FailStage::Download),
            (StageError::Verify("x".into()), FailStage::Verify),
        ] {
            let mut model = downloading();
            let job = model.download_job;
            assert!(model.apply(UpdateEvent::Staged {
                job,
                result: Err(error)
            }));
            assert!(matches!(model.state, UpdateState::Failed { stage: s, .. } if s == stage));
            assert!(model.apply(UpdateEvent::DownloadStarted));
        }
        let mut model = downloading();
        let job = model.download_job;
        assert!(model.apply(UpdateEvent::Staged {
            job,
            result: Err(StageError::Cancelled)
        }));
        assert!(matches!(model.state, UpdateState::Available));
    }

    #[test]
    fn answers_of_cancelled_or_old_jobs_are_ignored() {
        let mut model = downloading();
        let old = model.download_job;
        assert!(model.apply(UpdateEvent::CancelRequested));
        assert!(matches!(model.state, UpdateState::Available));
        assert!(!model.apply(UpdateEvent::CancelRequested));
        assert!(model.apply(UpdateEvent::DownloadStarted));
        assert!(!model.apply(UpdateEvent::Progress {
            job: old,
            progress: progress(9)
        }));
        assert!(!model.apply(UpdateEvent::Staged {
            job: old,
            result: Ok(staged())
        }));
        assert!(matches!(
            model.state,
            UpdateState::Downloading { done: 0, .. }
        ));

        let mut model = UpdateModel::default();
        model.apply(UpdateEvent::CheckStarted);
        assert!(!model.apply(UpdateEvent::CheckFinished {
            job: model.check_job + 1,
            result: Ok(release("999.0.0")),
            now: 1,
        }));
        assert!(model.release.is_none());
    }

    #[test]
    fn nothing_downloads_without_a_newer_release() {
        assert!(!UpdateModel::default().apply(UpdateEvent::DownloadStarted));
        assert!(!checked("0.0.1").apply(UpdateEvent::DownloadStarted));
    }

    #[test]
    fn a_skipped_version_is_silent_until_a_newer_one() {
        let model = checked("999.0.0");
        assert_eq!(model.notify_tag(""), Some("v999.0.0"));
        assert_eq!(model.notify_tag("v999.0.0"), None);
        assert!(model.is_skipped("v999.0.0"));
        assert_eq!(checked("999.0.1").notify_tag("v999.0.0"), Some("v999.0.1"));
        assert_eq!(checked("0.0.1").notify_tag(""), None);
    }

    #[test]
    fn old_settings_read_as_startup_and_new_keys_round_trip() {
        use crate::engine::Settings;
        let old = [("check_updates_on_start".to_string(), "1".to_string())];
        let mut settings = Settings::from_map(&old.into_iter().collect());
        assert_eq!(settings.update_check_mode, "startup");
        assert_eq!(Settings::from_map(&Default::default()).update_check_mode, "");

        settings.update_check_mode = "daily".into();
        settings.update_skipped_tag = "v9.0.0".into();
        settings.update_last_check = 123;
        settings.update_last_attempt = 456;
        let map = settings
            .to_map()
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect();
        let back = Settings::from_map(&map);
        assert_eq!(back.update_check_mode, "daily");
        assert_eq!(back.update_skipped_tag, "v9.0.0");
        assert_eq!((back.update_last_check, back.update_last_attempt), (123, 456));
        assert!(back.check_updates_on_start, "the old key is still written");
    }

    #[test]
    fn daily_checks_wait_a_day_and_retry_failures_hourly() {
        let now = 10 * DAY_SECS;
        assert!(daily_check_due(0, 0, now));
        assert!(!daily_check_due(now - DAY_SECS + 1, 0, now));
        assert!(daily_check_due(now - DAY_SECS, 0, now));
        assert!(!daily_check_due(0, now - HOUR_SECS + 1, now));
        assert!(daily_check_due(now - 2 * DAY_SECS, now - HOUR_SECS, now));
        assert!(daily_check_due(now + DAY_SECS, now + DAY_SECS, now));
    }
}
