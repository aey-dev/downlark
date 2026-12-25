use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use mdm_lib::engine::persist::Store;
use mdm_lib::engine::{
    build_headers, http_client, prepare_record, probe, run_download, DownloadRequest, JobControl,
    Settings,
};
use parking_lot::Mutex;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn payload(size: usize) -> Vec<u8> {
    (0..size).map(|i| ((i * 31 + 17) % 256) as u8).collect()
}

fn sha256(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

async fn spawn_server(data: Vec<u8>, ranges: bool) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let data = data.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let mut lines = req.lines();
                let request_line = lines.next().unwrap_or("");
                let method = request_line.split_whitespace().next().unwrap_or("GET");
                let mut headers = HashMap::new();
                for line in lines {
                    if let Some((k, v)) = line.split_once(':') {
                        headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
                    }
                }
                if method == "HEAD" {
                    let response = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nAccept-Ranges: {}\r\nContent-Disposition: attachment; filename=\"sample.bin\"\r\nConnection: close\r\n\r\n",
                        data.len(),
                        if ranges { "bytes" } else { "none" }
                    );
                    let _ = socket.write_all(response.as_bytes()).await;
                    return;
                }
                if ranges {
                    if let Some(range) = headers.get("range") {
                        if let Some(spec) = range.strip_prefix("bytes=") {
                            let (start_s, end_s) = spec.split_once('-').unwrap_or(("0", ""));
                            let start: usize = start_s.parse().unwrap_or(0);
                            let end: usize = if end_s.is_empty() {
                                data.len() - 1
                            } else {
                                end_s.parse().unwrap_or(data.len() - 1)
                            };
                            let end = end.min(data.len() - 1);
                            let chunk = &data[start..=end];
                            let header = format!(
                                "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n\r\n",
                                chunk.len(),
                                start,
                                end,
                                data.len()
                            );
                            let _ = socket.write_all(header.as_bytes()).await;
                            for piece in chunk.chunks(16 * 1024) {
                                if socket.write_all(piece).await.is_err() {
                                    return;
                                }
                                tokio::time::sleep(Duration::from_millis(8)).await;
                            }
                            return;
                        }
                    }
                }
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    data.len()
                );
                let _ = socket.write_all(header.as_bytes()).await;
                for piece in data.chunks(16 * 1024) {
                    if socket.write_all(piece).await.is_err() {
                        return;
                    }
                    tokio::time::sleep(Duration::from_millis(4)).await;
                }
            });
        }
    });
    format!("http://{addr}/sample.bin")
}

async fn download_once(url: &str, connections: u32, dir: &std::path::Path) -> Vec<u8> {
    let store = Store::open(&dir.join("test.sqlite")).unwrap();
    let settings = Settings {
        download_dir: dir.to_string_lossy().into_owned(),
        connections,
        max_concurrent: 2,
        start_with_windows: false,
        clipboard_watch: false,
        notify_on_complete: false,
        ..Settings::default()
    };
    let client = http_client().unwrap();
    let request = DownloadRequest {
        url: url.to_string(),
        filename: Some("sample.bin".into()),
        cookies: None,
        referrer: None,
        user_agent: None,
        ..DownloadRequest::default()
    };
    let headers = build_headers(&request);
    let probed = probe::probe(&client, url, &headers).await.unwrap();
    let record = prepare_record(&store, &settings, request, &probed).unwrap();
    let store = Arc::new(Mutex::new(store));
    let control = JobControl::new();
    run_download(
        store,
        client,
        record.id,
        control,
        Arc::new(|_| {}),
    )
    .await
    .unwrap();
    std::fs::read(dir.join("sample.bin")).unwrap()
}

#[tokio::test]
async fn segmented_download_matches_source() {
    let data = payload(2 * 1024 * 1024);
    let url = spawn_server(data.clone(), true).await;
    let dir = tempfile::tempdir().unwrap();
    let got = download_once(&url, 8, dir.path()).await;
    assert_eq!(got.len(), data.len());
    assert_eq!(sha256(&got), sha256(&data));
}

#[tokio::test]
async fn falls_back_without_ranges() {
    let data = payload(512 * 1024);
    let url = spawn_server(data.clone(), false).await;
    let dir = tempfile::tempdir().unwrap();
    let got = download_once(&url, 8, dir.path()).await;
    assert_eq!(sha256(&got), sha256(&data));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pause_then_resume_completes() {
    let data = payload(3 * 1024 * 1024);
    let url = spawn_server(data.clone(), true).await;
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("test.sqlite")).unwrap();
    let settings = Settings {
        download_dir: dir.path().to_string_lossy().into_owned(),
        connections: 4,
        max_concurrent: 1,
        start_with_windows: false,
        clipboard_watch: false,
        notify_on_complete: false,
        ..Settings::default()
    };
    let client = http_client().unwrap();
    let request = DownloadRequest {
        url: url.clone(),
        filename: Some("sample.bin".into()),
        cookies: None,
        referrer: None,
        user_agent: None,
        ..DownloadRequest::default()
    };
    let headers = build_headers(&request);
    let probed = probe::probe(&client, &url, &headers).await.unwrap();
    let record = prepare_record(&store, &settings, request, &probed).unwrap();
    let id = record.id.clone();
    let store = Arc::new(Mutex::new(store));
    let control = JobControl::new();
    let started = Arc::new(AtomicBool::new(false));
    let started_flag = started.clone();
    let pause_control = control.clone();

    let store_run = store.clone();
    let client_run = client.clone();
    let id_run = id.clone();
    let handle = tokio::spawn(async move {
        run_download(
            store_run,
            client_run,
            id_run,
            control,
            Arc::new(move |view| {
                if view.downloaded > 64 * 1024 {
                    started_flag.store(true, Ordering::SeqCst);
                }
            }),
        )
        .await
    });

    let wait_started = tokio::time::timeout(Duration::from_secs(10), async {
        while !started.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(wait_started.is_ok(), "download did not start");
    pause_control.request_pause();
    tokio::time::timeout(Duration::from_secs(15), handle)
        .await
        .expect("pause did not stop the download")
        .unwrap()
        .unwrap();

    {
        let db = store.lock();
        let paused = db.get_download(&id).unwrap().unwrap();
        assert_eq!(paused.status, "paused");
        assert!(paused.downloaded > 0);
        assert!(paused.downloaded < data.len() as u64);
    }

    let resume = JobControl::new();
    run_download(store.clone(), client, id.clone(), resume, Arc::new(|_| {}))
        .await
        .unwrap();
    let got = std::fs::read(dir.path().join("sample.bin")).unwrap();
    assert_eq!(sha256(&got), sha256(&data));
}
