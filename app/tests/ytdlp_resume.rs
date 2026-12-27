mod testserver;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use mdm_lib::engine::external::parse_ytdlp_quality_options;
use mdm_lib::engine::persist::{DownloadRecord, Store};
use mdm_lib::engine::queue::QueueManager;
use mdm_lib::engine::ytdlp_stream::{
    download_split_streams, is_continuation, reserve_dest, work_dir_for, SplitOutcome, YtStream,
};
use mdm_lib::engine::{DownloadView, JobControl, Settings};
use parking_lot::Mutex;
use reqwest::header::HeaderMap;
use testserver::{make_payload, spawn_test_server, ServerMode, TestServer};

const LEN: usize = 400 * 1024;

fn standard(etag: Option<&str>, delay_ms: u64) -> ServerMode {
    ServerMode::Standard {
        etag: etag.map(String::from),
        last_modified: None,
        include_whole_md5: false,
        chunk_delay: Duration::from_millis(delay_ms),
    }
}

fn record(dir: &Path, url: &str) -> DownloadRecord {
    serde_json::from_value(serde_json::json!({
        "id": "job-1", "url": url, "final_url": url, "filename": "v.mp4",
        "dest_path": dir.join("v.mp4").to_string_lossy(), "downloaded": 0,
        "status": "downloading", "connections": 1, "accept_ranges": true,
        "created_at": 0, "updated_at": 0,
    }))
    .unwrap()
}

struct Job {
    dir: tempfile::TempDir,
    work: PathBuf,
    store: Arc<Mutex<Store>>,
}

impl Job {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let work = work_dir_for(&dir.path().join("v.mp4"));
        let store = Arc::new(Mutex::new(Store::open(&dir.path().join("db.sqlite")).unwrap()));
        Self { dir, work, store }
    }

    fn part(&self) -> PathBuf {
        self.work.join("yv_000000.ts.part")
    }

    /// Runs both streams; pauses once `pause_after` bytes have been reported.
    async fn run(
        &self,
        video: &YtStream,
        audio: &YtStream,
        pause_after: Option<u64>,
    ) -> (SplitOutcome, Vec<DownloadView>) {
        let record = record(self.dir.path(), &video.url);
        if self.store.lock().get_download(&record.id).unwrap().is_none() {
            self.store.lock().insert_download(&record).unwrap();
        }
        let control = JobControl::new();
        let views = Arc::new(Mutex::new(Vec::new()));
        let (seen, ctl) = (views.clone(), control.clone());
        let on_progress: Arc<dyn Fn(DownloadView) + Send + Sync> = Arc::new(move |v| {
            if pause_after.is_some_and(|n| v.downloaded >= n) {
                ctl.request_pause();
            }
            seen.lock().push(v);
        });
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let outcome = download_split_streams(
            &client,
            video,
            audio,
            &self.work,
            &HeaderMap::new(),
            &control,
            &[],
            Duration::from_secs(10),
            &record,
            &self.store,
            &on_progress,
        )
        .await
        .unwrap();
        let views = views.lock().clone();
        (outcome, views)
    }
}

fn stream(server: &TestServer, format_id: &str) -> YtStream {
    YtStream {
        url: server.url("/videoplayback"),
        format_id: format_id.into(),
        size: Some(LEN as u64),
        exact_size: false,
    }
}

fn assert_outputs(outcome: &SplitOutcome, video: &[u8], audio: &[u8]) {
    assert_eq!(outcome.files.len(), 2);
    assert_eq!(std::fs::read(&outcome.files[0]).unwrap(), video);
    assert_eq!(std::fs::read(&outcome.files[1]).unwrap(), audio);
    assert_eq!(outcome.downloaded, (video.len() + audio.len()) as u64);
}

/// Pauses a slow video download and returns the size of the preserved `.part`.
async fn pause_midway(job: &Job, etag: Option<&str>, format_id: &str) -> u64 {
    let slow = spawn_test_server(make_payload(LEN), standard(etag, 60)).await;
    let audio = spawn_test_server(make_payload(1000), standard(etag, 0)).await;
    let (outcome, _) = job
        .run(&stream(&slow, format_id), &stream(&audio, "a"), Some(1))
        .await;
    // The first report is zero bytes, so the pause lands after real data arrived.
    assert!(outcome.files.is_empty());
    let have = std::fs::metadata(job.part()).expect(".part must survive pause").len();
    assert!(have > 0 && have < LEN as u64, "partial length {have}");
    assert_eq!(outcome.downloaded, have);
    have
}

#[tokio::test]
async fn pause_then_resume_requests_the_remaining_range() {
    for etag in [Some("\"v1\""), None] {
        let job = Job::new();
        let have = pause_midway(&job, etag, "137").await;
        let row = job.store.lock().get_download("job-1").unwrap().unwrap();
        assert_eq!(row.downloaded, have);
        assert_eq!(row.total_size, Some(2 * LEN as u64), "estimate is persisted");

        let data = make_payload(LEN);
        let sound = make_payload(5000);
        let video = spawn_test_server(data.clone(), standard(etag, 0)).await;
        let audio = spawn_test_server(sound.clone(), standard(etag, 0)).await;
        let (outcome, views) = job
            .run(&stream(&video, "137"), &stream(&audio, "a"), None)
            .await;
        assert_outputs(&outcome, &data, &sound);
        // Without a validator the last 64 KiB are fetched again and compared.
        let from = if etag.is_some() {
            have
        } else {
            have.saturating_sub(64 * 1024)
        };
        assert_eq!(*video.range_log.lock().unwrap(), vec![format!("bytes={from}-")]);
        assert_eq!(views[0].downloaded, have, "counter resumes from the .part size");

        let total = (LEN + 5000) as u64;
        assert_eq!(views.last().unwrap().total_size, Some(total));
        let row = job.store.lock().get_download("job-1").unwrap().unwrap();
        assert_eq!((row.total_size, row.downloaded), (Some(total), total));
    }
}

#[tokio::test]
async fn ignored_range_restarts_without_appending() {
    let job = Job::new();
    pause_midway(&job, Some("\"v1\""), "137").await;
    let data = make_payload(LEN);
    let video = spawn_test_server(data.clone(), ServerMode::RangeDisabled).await;
    let audio = spawn_test_server(data.clone(), standard(None, 0)).await;
    let (outcome, _) = job
        .run(&stream(&video, "137"), &stream(&audio, "a"), None)
        .await;
    assert_outputs(&outcome, &data, &data);
    assert_eq!(video.range_requests(), 1);
}

#[tokio::test]
async fn changed_format_or_size_starts_clean() {
    for (format_id, exact_size) in [("248", false), ("137", true)] {
        let job = Job::new();
        pause_midway(&job, Some("\"v1\""), "137").await;
        let len = if exact_size { LEN + 77 } else { LEN };
        let data: Vec<u8> = make_payload(len).iter().map(|b| !b).collect();
        let video = spawn_test_server(data.clone(), standard(Some("\"v1\""), 0)).await;
        let audio = spawn_test_server(data.clone(), standard(None, 0)).await;
        let mut fresh = stream(&video, format_id);
        fresh.size = Some(len as u64);
        fresh.exact_size = exact_size;
        let (outcome, _) = job.run(&fresh, &stream(&audio, "a"), None).await;
        assert_outputs(&outcome, &data, &data);
        assert_eq!(video.range_requests(), 0);
    }
}

#[tokio::test]
async fn truncated_body_is_retried_from_where_it_stopped() {
    let job = Job::new();
    let data = make_payload(LEN);
    let cut = 100 * 1024;
    let video = spawn_test_server(
        data.clone(),
        ServerMode::CutFirst {
            etag: "\"v1\"".into(),
            cut_after: cut,
        },
    )
    .await;
    let audio = spawn_test_server(data.clone(), standard(None, 0)).await;
    let (outcome, _) = job
        .run(&stream(&video, "137"), &stream(&audio, "a"), None)
        .await;
    assert_outputs(&outcome, &data, &data);
    assert_eq!(*video.range_log.lock().unwrap(), vec![format!("bytes={cut}-")]);

    // A later resume reuses both finished streams without any request.
    let (again, _) = job
        .run(&stream(&video, "137"), &stream(&audio, "a"), None)
        .await;
    assert_outputs(&again, &data, &data);
    assert_eq!((video.requests(), audio.requests()), (2, 1));
}

#[test]
fn work_directory_keeps_jobs_apart() {
    let dir = tempfile::tempdir().unwrap();
    let first = reserve_dest(dir.path(), "T.mp4", "one", true).unwrap();
    assert!(is_continuation(&first, "one", 0));
    assert!(!is_continuation(&first, "two", 9));
    let second = reserve_dest(dir.path(), "T.mp4", "two", true).unwrap();
    assert_ne!(first, second);
    let third = reserve_dest(dir.path(), "T.mp4", "three", false).unwrap();
    assert!(third != first && third != second);
}

#[tokio::test]
async fn removing_an_unfinished_job_drops_only_its_work_directory() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("db.sqlite")).unwrap();
    for (id, status) in [("open", "paused"), ("done", "completed")] {
        let mut row = record(dir.path(), "http://127.0.0.1:1/x");
        row.id = id.into();
        row.status = status.into();
        row.dest_path = dir.path().join(format!("{id}.mp4")).to_string_lossy().into_owned();
        store.insert_download(&row).unwrap();
    }
    let open = reserve_dest(dir.path(), "open.mp4", "open", true).unwrap();
    let done = dir.path().join("done.mp4");
    std::fs::write(&done, b"keep").unwrap();
    let mgr = QueueManager::new(
        store,
        Settings {
            download_dir: dir.path().to_string_lossy().into_owned(),
            ..Settings::default()
        },
        tokio::runtime::Handle::current(),
        Arc::new(|| {}),
    )
    .unwrap();
    mgr.remove("open").await.unwrap();
    mgr.remove("done").await.unwrap();
    assert!(!work_dir_for(&open).exists());
    assert!(done.exists());
}

#[test]
fn quality_sizes_accept_float_estimates() {
    let json = serde_json::json!({ "formats": [
        { "vcodec": "avc1", "acodec": "none", "height": 720, "ext": "mp4", "filesize_approx": 1500.7 },
    ]});
    let (_, options) = parse_ytdlp_quality_options(&json);
    assert_eq!(options[0].approx_size, Some(1500));
}
