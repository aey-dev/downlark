//! Interruption scenarios: dropped connections, expired links, dead networks, restarts.

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use mdm_lib::engine::persist::Store;
use mdm_lib::engine::probe::ProbeResult;
use mdm_lib::engine::queue::QueueManager;
use mdm_lib::engine::{
    http_client, prepare_record, run_download, DownloadRequest, JobControl, Settings,
};
use parking_lot::Mutex;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// Bytes without a short period, so data written at a wrong offset cannot look right.
fn payload(size: usize, seed: u32) -> Vec<u8> {
    let mut x = seed | 1;
    (0..size)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x >> 16) as u8
        })
        .collect()
}

struct Req {
    n: usize,
    path: String,
    range: Option<(usize, Option<usize>)>,
}

async fn serve<F, Fut>(handler: F) -> String
where
    F: Fn(Req, TcpStream) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let handler = Arc::new(handler);
    let count = Arc::new(AtomicUsize::new(0));
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let handler = handler.clone();
            let count = count.clone();
            tokio::spawn(async move {
                let mut head = Vec::new();
                let mut buf = [0u8; 2048];
                while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                    match sock.read(&mut buf).await {
                        Ok(n) if n > 0 => head.extend_from_slice(&buf[..n]),
                        _ => return,
                    }
                }
                let head = String::from_utf8_lossy(&head).to_ascii_lowercase();
                let path = head.split(' ').nth(1).unwrap_or("/").to_string();
                let range = head
                    .lines()
                    .find_map(|l| l.strip_prefix("range: bytes="))
                    .and_then(|r| r.split_once('-'))
                    .map(|(a, b)| (a.parse().unwrap(), b.trim().parse().ok()));
                let n = count.fetch_add(1, Ordering::SeqCst);
                handler(Req { n, path, range }, sock).await;
            });
        }
    });
    base
}

async fn send(sock: &mut TcpStream, head: &str, body: &[u8]) {
    let head = format!("HTTP/1.1 {head}\r\nConnection: close\r\n\r\n");
    let _ = sock.write_all(head.as_bytes()).await;
    let _ = sock.write_all(body).await;
    let _ = sock.shutdown().await;
}

async fn send_range(sock: &mut TcpStream, data: &[u8], range: Option<(usize, Option<usize>)>) {
    let (start, end) = range.unwrap_or((0, None));
    let end = end.unwrap_or(data.len() - 1).min(data.len() - 1);
    let head = format!(
        "206 Partial Content\r\nETag: \"v1\"\r\nContent-Length: {}\r\nContent-Range: bytes {start}-{end}/{}",
        end + 1 - start,
        data.len()
    );
    send(sock, &head, &data[start..=end]).await;
}

fn new_download(
    dir: &Path,
    url: &str,
    final_url: &str,
    size: Option<u64>,
    accept_ranges: bool,
    connections: u32,
) -> (Arc<Mutex<Store>>, String) {
    let store = Store::open(&dir.join("db.sqlite")).unwrap();
    let settings = Settings {
        download_dir: dir.to_string_lossy().into_owned(),
        connections,
        read_timeout_secs: 2,
        ..Settings::default()
    };
    let req = DownloadRequest {
        url: url.into(),
        filename: Some("file.bin".into()),
        ..DownloadRequest::default()
    };
    let probed = ProbeResult {
        final_url: final_url.into(),
        size,
        accept_ranges,
        filename: Some("file.bin".into()),
        etag: None,
        last_modified: None,
        content_type: None,
        content_encoding: None,
        whole_file_md5: None,
        strong_etag: None,
        is_web_page: false,
        is_browser_check: false,
    };
    let rec = prepare_record(&store, &settings, req, &probed).unwrap();
    (Arc::new(Mutex::new(store)), rec.id)
}

async fn run(store: &Arc<Mutex<Store>>, id: &str, control: Arc<JobControl>) -> Result<(), String> {
    tokio::time::timeout(
        Duration::from_secs(20),
        run_download(
            store.clone(),
            http_client().unwrap(),
            id.to_string(),
            control,
            Arc::new(|_| {}),
        ),
    )
    .await
    .expect("download must not hang")
    .map_err(|e| e.to_string())
}

/// Server without Range support that cuts the first body, then serves `second` in full.
async fn cut_then_full(first: Vec<u8>, second: Vec<u8>) -> String {
    let (first, second) = (Arc::new(first), Arc::new(second));
    serve(move |req, mut sock| {
        let (first, second) = (first.clone(), second.clone());
        async move {
            let head = format!("200 OK\r\nContent-Length: {}", first.len());
            if req.n == 0 {
                send(&mut sock, &head, &first[..150_001]).await;
            } else {
                send(&mut sock, &head, &second).await;
            }
        }
    })
    .await
}

#[tokio::test]
async fn drop_without_range_support_keeps_the_file_intact() {
    let data = payload(400_000, 7);
    let base = cut_then_full(data.clone(), data.clone()).await;
    let dir = tempfile::tempdir().unwrap();
    let url = format!("{base}/f");
    let (store, id) = new_download(dir.path(), &url, &url, Some(400_000), false, 1);
    run(&store, &id, JobControl::new()).await.unwrap();
    assert!(std::fs::read(dir.path().join("file.bin")).unwrap() == data);
}

#[tokio::test]
async fn drop_without_range_support_rejects_a_changed_file() {
    let base = cut_then_full(payload(400_000, 7), payload(400_000, 99)).await;
    let dir = tempfile::tempdir().unwrap();
    let url = format!("{base}/f");
    let (store, id) = new_download(dir.path(), &url, &url, Some(400_000), false, 1);
    let err = run(&store, &id, JobControl::new()).await.unwrap_err();
    assert!(err.contains("değişmiş"), "{err}");
}

#[tokio::test]
async fn late_errors_for_a_replaced_link_do_not_stop_the_download() {
    let data = Arc::new(payload(8 * 1024 * 1024, 3));
    let served = data.clone();
    let base = serve(move |req, mut sock| {
        let data = served.clone();
        async move {
            if req.path == "/old" {
                // The first segment learns about the dead link before the others do.
                if req.range.is_some_and(|(start, _)| start > 0) {
                    tokio::time::sleep(Duration::from_millis(400)).await;
                }
                send(&mut sock, "404 Not Found\r\nContent-Length: 0", &[]).await;
            } else {
                send_range(&mut sock, &data, req.range).await;
            }
        }
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let size = data.len() as u64;
    let (store, id) = new_download(
        dir.path(),
        &format!("{base}/file"),
        &format!("{base}/old"),
        Some(size),
        true,
        4,
    );
    run(&store, &id, JobControl::new()).await.unwrap();
    assert!(std::fs::read(dir.path().join("file.bin")).unwrap() == *data);
}

/// Unknown-size server: refuses once, then continues with `206 bytes a-b/*`.
async fn unknown_size_server(data: Vec<u8>) -> String {
    let data = Arc::new(data);
    serve(move |req, mut sock| {
        let data = data.clone();
        async move {
            match req.range {
                Some((_, None)) if req.n < 2 => {
                    send(&mut sock, "503 Busy\r\nContent-Length: 0", &[]).await;
                }
                Some((start, None)) => {
                    let head = format!(
                        "206 Partial Content\r\nContent-Range: bytes {start}-{}/*",
                        data.len() - 1
                    );
                    send(&mut sock, &head, &data[start..]).await;
                }
                _ => send(&mut sock, "200 OK", &data).await,
            }
        }
    })
    .await
}

async fn resume_unknown_size(remote: Vec<u8>, saved: &[u8]) -> (Result<(), String>, Vec<u8>) {
    let base = unknown_size_server(remote).await;
    let dir = tempfile::tempdir().unwrap();
    let url = format!("{base}/f");
    let (store, id) = new_download(dir.path(), &url, &url, None, false, 1);
    std::fs::write(dir.path().join("file.bin"), saved).unwrap();
    store.lock().set_downloaded(&id, saved.len() as u64).unwrap();
    let res = run(&store, &id, JobControl::new()).await;
    (res, std::fs::read(dir.path().join("file.bin")).unwrap())
}

#[tokio::test]
async fn unknown_size_resume_survives_a_busy_server() {
    let data = payload(300_000, 5);
    let (res, file) = resume_unknown_size(data.clone(), &data[..100_000]).await;
    res.unwrap();
    assert!(file == data);
}

#[tokio::test]
async fn unknown_size_resume_rejects_a_changed_file() {
    let saved = payload(100_000, 5);
    let (res, file) = resume_unknown_size(payload(300_000, 77), &saved).await;
    assert!(res.unwrap_err().contains("değişmiş"));
    assert!(file == saved, "saved bytes must stay untouched");
}

#[tokio::test]
async fn pause_works_while_the_server_is_silent() {
    let base = serve(|_, sock| async move {
        tokio::time::sleep(Duration::from_secs(60)).await;
        drop(sock);
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let url = format!("{base}/f");
    let (store, id) = new_download(dir.path(), &url, &url, Some(400_000), true, 1);
    let control = JobControl::new();
    let stopper = control.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(500)).await;
        stopper.request_pause();
    });
    let started = std::time::Instant::now();
    run(&store, &id, control).await.unwrap();
    assert!(started.elapsed() < Duration::from_secs(4));
}

/// Answers `503` to the first `failures` requests, then serves the file (slowly if asked).
async fn flaky_server(data: Vec<u8>, failures: usize, delay: Duration) -> String {
    let data = Arc::new(data);
    serve(move |req, mut sock| {
        let data = data.clone();
        async move {
            if req.n < failures {
                send(&mut sock, "503 Busy\r\nContent-Length: 0", &[]).await;
            } else {
                if req.range != Some((0, Some(255))) {
                    tokio::time::sleep(delay).await;
                }
                send_range(&mut sock, &data, req.range).await;
            }
        }
    })
    .await
}

fn manager(dir: &Path, on_error: Arc<AtomicUsize>) -> Arc<QueueManager> {
    let settings = Settings {
        download_dir: dir.to_string_lossy().into_owned(),
        connections: 1,
        notify_on_complete: true,
        ..Settings::default()
    };
    let mgr = QueueManager::with_complete_hook(
        Store::open(&dir.join("db.sqlite")).unwrap(),
        settings,
        tokio::runtime::Handle::current(),
        Arc::new(|| {}),
        Arc::new(move |view| {
            if view.status == "error" {
                on_error.fetch_add(1, Ordering::SeqCst);
            }
        }),
    )
    .unwrap();
    mgr.set_auto_retry_base(Duration::from_millis(300));
    mgr
}

async fn wait_for(mgr: &Arc<QueueManager>, id: &str, status: &str) {
    for _ in 0..200 {
        let now = mgr.store.lock().get_download(id).unwrap().unwrap();
        if now.status == status {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let now = mgr.store.lock().get_download(id).unwrap().unwrap();
    panic!("expected {status}, got {} ({:?})", now.status, now.error);
}

fn request(url: String) -> DownloadRequest {
    DownloadRequest {
        url,
        filename: Some("file.bin".into()),
        ..DownloadRequest::default()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn temporary_failures_are_retried_without_the_user() {
    let data = payload(300_000, 11);
    let base = flaky_server(data.clone(), 3, Duration::ZERO).await;
    let dir = tempfile::tempdir().unwrap();
    let errors = Arc::new(AtomicUsize::new(0));
    let mgr = manager(dir.path(), errors.clone());
    let added = mgr.enqueue_fast(request(format!("{base}/f"))).await.unwrap();
    wait_for(&mgr, &added.id, "completed").await;
    assert_eq!(errors.load(Ordering::SeqCst), 0, "no failure toast while retrying");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pausing_a_waiting_download_stops_its_retry() {
    let base = flaky_server(payload(1000, 1), usize::MAX, Duration::ZERO).await;
    let dir = tempfile::tempdir().unwrap();
    let mgr = manager(dir.path(), Arc::new(AtomicUsize::new(0)));
    mgr.set_auto_retry_base(Duration::from_secs(1));
    let added = mgr.enqueue_fast(request(format!("{base}/f"))).await.unwrap();
    wait_for(&mgr, &added.id, "error").await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(mgr.snapshot().unwrap()[0].auto_retry);
    mgr.pause(&added.id).await.unwrap();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let rec = mgr.store.lock().get_download(&added.id).unwrap().unwrap();
    assert_eq!(rec.status, "paused");
}

/// Runs a slow download, closes the app and returns the status after the next start.
async fn restart(pause_first: bool) -> String {
    let data = payload(300_000, 13);
    let base = flaky_server(data, 0, Duration::from_secs(1)).await;
    let dir = tempfile::tempdir().unwrap();
    let mgr = manager(dir.path(), Arc::new(AtomicUsize::new(0)));
    let added = mgr.enqueue_fast(request(format!("{base}/f"))).await.unwrap();
    wait_for(&mgr, &added.id, "downloading").await;
    if pause_first {
        mgr.pause(&added.id).await.unwrap();
        wait_for(&mgr, &added.id, "paused").await;
    }
    mgr.shutdown_graceful(Duration::from_secs(4)).await;
    drop(mgr);

    let mgr = manager(dir.path(), Arc::new(AtomicUsize::new(0)));
    mgr.resume_interrupted().await.unwrap();
    tokio::time::sleep(Duration::from_secs(4)).await;
    let rec = mgr.store.lock().get_download(&added.id).unwrap().unwrap();
    rec.status
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn running_downloads_continue_after_a_restart() {
    assert_eq!(restart(false).await, "completed");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn paused_downloads_stay_paused_after_a_restart() {
    assert_eq!(restart(true).await, "paused");
}

#[test]
fn a_crash_is_remembered_for_the_next_start() {
    let dir = tempfile::tempdir().unwrap();
    let (store, id) = new_download(dir.path(), "http://h/f", "http://h/f", Some(10), true, 1);
    let db = store.lock();
    db.set_status(&id, "downloading", None).unwrap();
    db.mark_interrupted_as_paused().unwrap();
    assert_eq!(db.get_download(&id).unwrap().unwrap().status, "paused");
    db.queue_interrupted().unwrap();
    assert_eq!(db.get_download(&id).unwrap().unwrap().status, "queued");
}

/// Answers the probe at once, then drips the body at about 640 KiB/s.
async fn slow_server(data: Vec<u8>) -> String {
    let data = Arc::new(data);
    serve(move |req, mut sock| {
        let data = data.clone();
        async move {
            if req.range == Some((0, Some(255))) {
                send_range(&mut sock, &data, req.range).await;
                return;
            }
            let head = format!(
                "HTTP/1.1 206 Partial Content\r\nETag: \"v1\"\r\nContent-Length: {0}\r\nContent-Range: bytes 0-{1}/{0}\r\nConnection: close\r\n\r\n",
                data.len(),
                data.len() - 1
            );
            let _ = sock.write_all(head.as_bytes()).await;
            for chunk in data.chunks(64 * 1024) {
                if sock.write_all(chunk).await.is_err() {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            let _ = sock.shutdown().await;
        }
    })
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn live_progress_is_visible_before_the_first_checkpoint() {
    let base = slow_server(payload(4 * 1024 * 1024, 5)).await;
    let dir = tempfile::tempdir().unwrap();
    let mgr = manager(dir.path(), Arc::new(AtomicUsize::new(0)));
    let added = mgr.enqueue_fast(request(format!("{base}/f"))).await.unwrap();
    wait_for(&mgr, &added.id, "downloading").await;
    let sample = || {
        let listed = mgr.snapshot().unwrap();
        let single = mgr.download_view(&added.id).unwrap();
        (listed[0].downloaded, single.downloaded)
    };
    tokio::time::sleep(Duration::from_millis(700)).await;
    let first = sample();
    tokio::time::sleep(Duration::from_millis(700)).await;
    let second = sample();
    assert!(first.0 > 0 && first.1 > 0, "{first:?}");
    assert!(second.0 > first.0 && second.1 > first.1, "{first:?} {second:?}");
    mgr.cancel(&added.id).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_limit_set_later_slows_an_unlimited_download() {
    let data = payload(4 * 1024 * 1024, 9);
    let base = flaky_server(data, 0, Duration::from_secs(1)).await;
    let dir = tempfile::tempdir().unwrap();
    let mgr = manager(dir.path(), Arc::new(AtomicUsize::new(0)));
    let added = mgr.enqueue_fast(request(format!("{base}/f"))).await.unwrap();
    wait_for(&mgr, &added.id, "downloading").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    mgr.set_download_speed_limit(&added.id, 200 * 1024).unwrap();
    tokio::time::sleep(Duration::from_secs(3)).await;
    let view = mgr.download_view(&added.id).unwrap();
    assert_eq!(view.status, "downloading");
    assert!(view.downloaded < 2 * 1024 * 1024, "{}", view.downloaded);
    mgr.cancel(&added.id).await.unwrap();
}
