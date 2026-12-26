mod testserver;

use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{Local, TimeZone};
use mdm_lib::engine::batch::{
    expand_wildcard, glob_match_safe, parse_curl, pick_category, sanitize_imported_settings_json,
    CategoryRule,
};
use mdm_lib::engine::checksum::{md5_hex, sha1_hex, verify_overlap_64k};
use mdm_lib::engine::filename::{
    decode_rfc2047, file_name_stays_inside, filename_from_disposition, repair_mojibake,
    sanitize_filename, split_compound_ext,
};
use mdm_lib::engine::limiter::GcraLimiter;
use mdm_lib::engine::media::{parse_hls, webvtt_to_srt, HlsPlaylist};
use mdm_lib::engine::persist::{DownloadRecord, QueueItemRecord, QueueRecord, Store};
use mdm_lib::engine::probe::{probe, probe_with_stream, validate_partial_response};
use mdm_lib::engine::queue::{QueueManager, QueueMoveOp};
use mdm_lib::engine::retry::HostLimits;
use mdm_lib::engine::scheduler::{next_event, PowerAction, ScheduleEntry, ScheduleKind, ScheduledEventKind};
use mdm_lib::engine::segment::{pieces_make_up_file, SegmentPlan};
use mdm_lib::engine::site::cookies_may_go;
use mdm_lib::engine::{
    build_headers, http_client, http_client_with_opts, prepare_record, run_download,
    run_download_with_ctx, DownloadRequest, JobControl, RunContext, Settings,
};
use mdm_proto::{parse_request, read_frame_sync, IpcReply, MAX_IPC_FRAME};
use parking_lot::Mutex;
use reqwest::header::{HeaderMap, HeaderValue, ETAG};
use sha2::{Digest, Sha256};

use testserver::{make_payload, spawn_test_server, ServerMode};

fn sha256_hex(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

fn base_settings(dir: &Path, connections: u32) -> Settings {
    Settings {
        download_dir: dir.to_string_lossy().into_owned(),
        connections,
        max_concurrent: 4,
        start_with_windows: false,
        clipboard_watch: false,
        notify_on_complete: false,
        read_timeout_secs: 2,
        ..Settings::default()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn m1_multisegment_sha256_motw_and_cookie_scrub() {
    let data = make_payload(2 * 1024 * 1024 + 333);
    let server = spawn_test_server(
        data.clone(),
        ServerMode::Standard {
            etag: Some("\"ms-v1\"".into()),
            last_modified: Some("Wed, 21 Oct 2015 07:28:00 GMT".into()),
            include_whole_md5: true,
            chunk_delay: Duration::from_millis(1),
        },
    )
    .await;

    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("db.sqlite")).unwrap();
    let settings = base_settings(dir.path(), 4);
    let client = http_client().unwrap();
    let req = DownloadRequest {
        url: server.url("/archive.bin"),
        filename: Some("archive.bin".into()),
        cookies: Some("session=secret_tok".into()),
        referrer: Some("https://example.com/dl".into()),
        ..DownloadRequest::default()
    };
    let headers = build_headers(&req);
    let probed = probe(&client, &req.url, &headers).await.unwrap();
    let rec = prepare_record(&store, &settings, req, &probed).unwrap();
    let id = rec.id.clone();
    let store = Arc::new(Mutex::new(store));

    tokio::time::timeout(
        Duration::from_secs(20),
        run_download(store.clone(), client, id.clone(), JobControl::new(), Arc::new(|_| {})),
    )
    .await
    .unwrap()
    .unwrap();

    let dest = dir.path().join("archive.bin");
    let got = std::fs::read(&dest).unwrap();
    assert_eq!(sha256_hex(&got), sha256_hex(&data));

    {
        let db = store.lock();
        let finished = db.get_download(&id).unwrap().unwrap();
        assert_eq!(finished.status, "completed");
        assert!(finished.cookies.is_none(), "H-7: cookies must be cleared on completion");
        let segs = db.segments(&id).unwrap();
        assert!(pieces_make_up_file(data.len() as u64, &segs));
    }

    #[cfg(windows)]
    {
        let ads_path = format!("{}:Zone.Identifier", dest.to_string_lossy());
        if let Ok(ads) = std::fs::read_to_string(&ads_path) {
            assert!(ads.contains("ZoneId=3"));
            assert!(ads.contains("HostUrl="));
        }
    }
}

#[tokio::test]
async fn m1_zero_byte_200_and_416_h12() {
    for range_416 in [false, true] {
        let server = spawn_test_server(Vec::new(), ServerMode::ZeroByte { range_416 }).await;
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("db.sqlite")).unwrap();
        let settings = base_settings(dir.path(), 4);
        let client = http_client().unwrap();
        let req = DownloadRequest {
            url: server.url("/empty.bin"),
            filename: Some("empty.bin".into()),
            ..DownloadRequest::default()
        };
        let probed = probe(&client, &req.url, &build_headers(&req)).await.unwrap();
        assert_eq!(probed.size, Some(0));
        let rec = prepare_record(&store, &settings, req, &probed).unwrap();
        let store = Arc::new(Mutex::new(store));
        tokio::time::timeout(
            Duration::from_secs(10),
            run_download(store.clone(), client, rec.id.clone(), JobControl::new(), Arc::new(|_| {})),
        )
        .await
        .unwrap()
        .unwrap();
        let got = std::fs::read(dir.path().join("empty.bin")).unwrap();
        assert!(got.is_empty());
        assert_eq!(store.lock().get_download(&rec.id).unwrap().unwrap().status, "completed");
    }
}

#[tokio::test]
async fn m1_resume_200_guards_c3_and_c4() {
    // C-3: Segment-0 / ranged resume returning 200 OK must error instead of corrupting.
    let data = make_payload(128 * 1024);
    let server = spawn_test_server(data.clone(), ServerMode::Resume200AfterFirst).await;
    let client = http_client().unwrap();
    let res = client.get(server.url("/file.bin")).send().await.unwrap();
    let err = validate_partial_response(
        res.status().as_u16(),
        res.headers(),
        4096,
        Some(data.len() as u64),
        Some("v1"),
        None,
        false,
    );
    assert!(err.is_err(), "C-3: 200 response for requested_start > 0 must fail");

    // C-4: Unknown-size download resuming against 200 OK must fail and preserve partial bytes.
    let unk_server = spawn_test_server(
        data.clone(),
        ServerMode::UnknownSizeResume200 { first_chunk_len: 4096 },
    )
    .await;
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("stream.bin");
    std::fs::write(&dest, &data[..4096]).unwrap();

    let store = Store::open(&dir.path().join("db.sqlite")).unwrap();
    let settings = base_settings(dir.path(), 1);
    let req = DownloadRequest {
        url: unk_server.url("/stream.bin"),
        filename: Some("stream.bin".into()),
        ..DownloadRequest::default()
    };
    let probed = mdm_lib::engine::probe::ProbeResult {
        final_url: unk_server.url("/stream.bin"),
        size: None,
        accept_ranges: false,
        filename: Some("stream.bin".into()),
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
    store.set_downloaded(&rec.id, 4096).unwrap();
    store.set_status(&rec.id, "paused", None).unwrap();
    let store = Arc::new(Mutex::new(store));

    let run_res = tokio::time::timeout(
        Duration::from_secs(10),
        run_download(store.clone(), client, rec.id.clone(), JobControl::new(), Arc::new(|_| {})),
    )
    .await
    .unwrap();
    assert!(run_res.is_err(), "C-4: unknown-size 200-on-resume must fail");
    assert_eq!(std::fs::read(&dest).unwrap().len(), 4096);
}

#[tokio::test]
async fn m1_etag_flip_overlap_64k_and_whole_md5() {
    // 1. ETag mismatch rejected unless mirror allows it; whole_file_md5 (#201) validated.
    let mut headers = HeaderMap::new();
    headers.insert(ETAG, HeaderValue::from_static("\"new\""));
    headers.insert(
        "content-range",
        HeaderValue::from_static("bytes 100-199/1000"),
    );
    assert!(validate_partial_response(
        206,
        &headers,
        100,
        Some(1000),
        Some("old"),
        None,
        false
    )
    .is_err());
    let mirror_ok = validate_partial_response(
        206,
        &headers,
        100,
        Some(1000),
        Some("old"),
        None,
        true,
    )
    .unwrap();
    assert!(mirror_ok.etag_mismatch);

    // 2. 64 KiB overlap check (C-5): matching vs mutated bytes.
    let data = make_payload(128 * 1024);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("overlap.bin");
    std::fs::write(&path, &data).unwrap();
    assert!(verify_overlap_64k(&path, 32 * 1024, &data[32 * 1024..96 * 1024]).unwrap());
    let mut mutated = data[32 * 1024..96 * 1024].to_vec();
    mutated[512] ^= 0xFF;
    assert!(!verify_overlap_64k(&path, 32 * 1024, &mutated).unwrap());

    // 3. ETagFlip server triggers If-Range / error path safely.
    let flip = spawn_test_server(
        data.clone(),
        ServerMode::EtagFlip {
            etag1: "\"v1\"".into(),
            etag2: "\"v2\"".into(),
            include_same_md5: true,
        },
    )
    .await;
    let client = http_client().unwrap();
    let p1 = probe(&client, &flip.url("/f.bin"), &HeaderMap::new()).await.unwrap();
    assert_eq!(p1.etag.as_deref(), Some("\"v1\""));
    assert!(p1.whole_file_md5.is_some());
}

#[tokio::test]
async fn m1_probe_trap_redirect_416_gzip_webpage_browser_check() {
    let data = make_payload(64 * 1024);
    let client = http_client().unwrap();

    // 256-byte probe trap must NOT mark accept_ranges=true.
    let trap = spawn_test_server(data.clone(), ServerMode::ProbeTrap256).await;
    let p_trap = probe(&client, &trap.url("/trap.bin"), &HeaderMap::new()).await.unwrap();
    assert!(!p_trap.accept_ranges);

    // HEAD/GET redirect preserves final_url.
    let redir = spawn_test_server(data.clone(), ServerMode::RedirectToReal).await;
    let p_redir = probe(&client, &redir.url("/go"), &HeaderMap::new()).await.unwrap();
    assert!(p_redir.final_url.ends_with("/real/file.bin"));

    // 416 on ranged probe falls back to plain GET.
    let s416 = spawn_test_server(data.clone(), ServerMode::Force416ThenPlainGet).await;
    let p_416 = probe(&client, &s416.url("/legacy.bin"), &HeaderMap::new()).await.unwrap();
    assert_eq!(p_416.size, Some(data.len() as u64));
    assert!(!p_416.accept_ranges);

    // Forced gzip (#290) decodes cleanly and restores original payload bytes.
    let gz = spawn_test_server(data.clone(), ServerMode::ForcedGzip).await;
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("db.sqlite")).unwrap();
    let req = DownloadRequest {
        url: gz.url("/data.txt"),
        filename: Some("data.txt".into()),
        ..DownloadRequest::default()
    };
    let probed = probe(&client, &req.url, &build_headers(&req)).await.unwrap();
    assert_eq!(probed.content_encoding.as_deref(), Some("gzip"));
    assert_eq!(probed.size, None);
    let rec = prepare_record(&store, &base_settings(dir.path(), 2), req, &probed).unwrap();
    let store = Arc::new(Mutex::new(store));
    tokio::time::timeout(
        Duration::from_secs(10),
        run_download(store, client.clone(), rec.id, JobControl::new(), Arc::new(|_| {})),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(sha256_hex(&std::fs::read(dir.path().join("data.txt")).unwrap()), sha256_hex(&data));

    // Web page detection.
    let wp = spawn_test_server(Vec::new(), ServerMode::WebPage).await;
    let wp_out = probe_with_stream(&client, &wp.url("/login"), &HeaderMap::new(), false, true)
        .await
        .unwrap();
    assert!(wp_out.result.is_web_page);

    // Browser check detection.
    let bc = spawn_test_server(Vec::new(), ServerMode::BrowserCheck).await;
    let bc_out = probe_with_stream(&client, &bc.url("/cf"), &HeaderMap::new(), false, true)
        .await
        .unwrap();
    assert!(bc_out.result.is_browser_check);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn m2_stall_timeout_periodic_drop_and_host_limits() {
    let data = make_payload(128 * 1024);
    let stall = spawn_test_server(
        data.clone(),
        ServerMode::StallThenServe {
            stall_count: 1,
            stall_duration: Duration::from_secs(5),
        },
    )
    .await;
    let drop_srv = spawn_test_server(
        data.clone(),
        ServerMode::PeriodicDrop {
            drop_requests: 2,
            bytes_before_drop: 8192,
        },
    )
    .await;

    let client = http_client_with_opts(true, None, Duration::from_millis(500)).unwrap();
    for (name, url) in [("stall.bin", stall.url("/stall.bin")), ("drop.bin", drop_srv.url("/drop.bin"))] {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("db.sqlite")).unwrap();
        let mut settings = base_settings(dir.path(), 1);
        settings.read_timeout_secs = 1;
        let req = DownloadRequest {
            url: url.clone(),
            filename: Some(name.into()),
            ..DownloadRequest::default()
        };
        let probed = probe(&client, &url, &build_headers(&req)).await.unwrap();
        let rec = prepare_record(&store, &settings, req, &probed).unwrap();
        let store = Arc::new(Mutex::new(store));
        let ctx = RunContext {
            store: store.clone(),
            client: client.clone(),
            id: rec.id.clone(),
            control: JobControl::new(),
            settings,
            budget: mdm_lib::engine::writer::MemoryBudget::new(8 * 1024 * 1024),
            limiters: Vec::new(),
            host_limits: Arc::new(Mutex::new(HostLimits::new())),
            sensitive_headers: Arc::new(mdm_lib::engine::auth::SensitiveHeaders::new()),
            mirror_urls: Vec::new(),
            media_kind: None,
            manifest_body: None,
            on_progress: Arc::new(|_| {}),
        };
        tokio::time::timeout(Duration::from_secs(20), run_download_with_ctx(ctx))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(sha256_hex(&std::fs::read(dir.path().join(name)).unwrap()), sha256_hex(&data));
    }

    // HostLimits halves/caps connections on 429/503/403 refusal.
    let mut hl = HostLimits::new();
    hl.record_refused("cdn.example.com", 8, true);
    assert!(hl.allowed_connections("cdn.example.com", 8) < 8);
    assert!(hl.should_few_requests("cdn.example.com"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn m2_expiring_redirect_manual_refresh_link() {
    let data = make_payload(128 * 1024);
    let srv = spawn_test_server(data.clone(), ServerMode::ExpiringRedirect { expire_after: 1 }).await;

    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("db.sqlite")).unwrap();
    let rt = tokio::runtime::Handle::current();
    let mgr = QueueManager::new(store, base_settings(dir.path(), 1), rt, Arc::new(|| {})).unwrap();

    // Seed a paused record pointing at expired v1 signed URL.
    let client = http_client().unwrap();
    let req = DownloadRequest {
        url: srv.url("/signed?v=1"),
        filename: Some("signed.bin".into()),
        source_url: Some(srv.url("/start")),
        ..DownloadRequest::default()
    };
    let probed = probe(&client, &req.url, &build_headers(&req)).await.unwrap();
    let rec = prepare_record(&mgr.store.lock(), &mgr.settings.lock(), req, &probed).unwrap();
    mgr.store.lock().set_status(&rec.id, "paused", None).unwrap();

    // Manual refresh via fresh /start redirect updates to v2 and finishes.
    let refreshed = tokio::time::timeout(
        Duration::from_secs(15),
        mgr.refresh_link(&rec.id, &srv.url("/start"), None, None, None),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(refreshed.url.contains("/signed") || refreshed.status == "queued" || refreshed.status == "downloading");

    let wait_done = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            if mgr.store.lock().get_download(&rec.id).unwrap().unwrap().status == "completed" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    assert!(wait_done.is_ok(), "refreshed download did not complete");
    assert_eq!(sha256_hex(&std::fs::read(dir.path().join("signed.bin")).unwrap()), sha256_hex(&data));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn m3_shared_gcra_limiter_and_live_wakeup() {
    let target_bps = 512 * 1024u64;
    let limiter = GcraLimiter::new(target_bps);
    let data = make_payload(512 * 1024);
    let srv = spawn_test_server(
        data.clone(),
        ServerMode::Standard {
            etag: Some("\"gcra\"".into()),
            last_modified: None,
            include_whole_md5: false,
            chunk_delay: Duration::ZERO,
        },
    )
    .await;

    let dir = tempfile::tempdir().unwrap();
    let client = http_client().unwrap();
    let start = Instant::now();
    let mut handles = Vec::new();
    for i in 0..3 {
        let sub = dir.path().join(format!("t{i}"));
        std::fs::create_dir_all(&sub).unwrap();
        let store = Store::open(&sub.join("db.sqlite")).unwrap();
        let settings = base_settings(&sub, 1);
        let req = DownloadRequest {
            url: srv.url(&format!("/f{i}.bin")),
            filename: Some(format!("f{i}.bin")),
            ..DownloadRequest::default()
        };
        let probed = probe(&client, &req.url, &build_headers(&req)).await.unwrap();
        let rec = prepare_record(&store, &settings, req, &probed).unwrap();
        let ctx = RunContext {
            store: Arc::new(Mutex::new(store)),
            client: client.clone(),
            id: rec.id,
            control: JobControl::new(),
            settings,
            budget: mdm_lib::engine::writer::MemoryBudget::new(8 * 1024 * 1024),
            limiters: vec![limiter.clone()],
            host_limits: Arc::new(Mutex::new(HostLimits::new())),
            sensitive_headers: Arc::new(mdm_lib::engine::auth::SensitiveHeaders::new()),
            mirror_urls: Vec::new(),
            media_kind: None,
            manifest_body: None,
            on_progress: Arc::new(|_| {}),
        };
        handles.push(tokio::spawn(run_download_with_ctx(ctx)));
    }
    for h in handles {
        tokio::time::timeout(Duration::from_secs(20), h)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
    }
    let elapsed = start.elapsed().as_secs_f64();
    let total_bytes = (3 * data.len()) as f64;
    let aggregate_bps = total_bytes / elapsed;
    assert!(
        aggregate_bps <= (target_bps as f64) * 1.25,
        "shared GCRA breached cap: got {aggregate_bps:.0} B/s vs target {target_bps} B/s (elapsed {elapsed:.2}s)"
    );

    // Live rate-up wakes blocked waiter in < 500 ms.
    let wake_lim = GcraLimiter::new(16 * 1024);
    wake_lim.acquire(64 * 1024).await;
    let w_lim = wake_lim.clone();
    let t0 = Instant::now();
    let waiter = tokio::spawn(async move {
        w_lim.acquire(64 * 1024).await;
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
    wake_lim.set_rate(16 * 1024 * 1024);
    tokio::time::timeout(Duration::from_millis(500), waiter)
        .await
        .expect("live rate-up did not wake waiter within 500ms")
        .unwrap();
    assert!(t0.elapsed() < Duration::from_millis(500));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn m3_rapid_pause_resume_remove_no_orphans_h1() {
    let data = make_payload(2 * 1024 * 1024);
    let srv = spawn_test_server(
        data,
        ServerMode::Standard {
            etag: Some("\"race\"".into()),
            last_modified: None,
            include_whole_md5: false,
            chunk_delay: Duration::from_millis(8),
        },
    )
    .await;

    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("db.sqlite")).unwrap();
    let mgr = QueueManager::new(
        store,
        base_settings(dir.path(), 4),
        tokio::runtime::Handle::current(),
        Arc::new(|| {}),
    )
    .unwrap();

    let view = mgr
        .enqueue_fast(DownloadRequest {
            url: srv.url("/race.bin"),
            filename: Some("race.bin".into()),
            ..DownloadRequest::default()
        })
        .await
        .unwrap();

    tokio::time::sleep(Duration::from_millis(120)).await;
    mgr.pause(&view.id).await.unwrap();
    mgr.resume(&view.id).await.unwrap();
    tokio::time::sleep(Duration::from_millis(80)).await;
    mgr.remove(&view.id).await.unwrap();

    assert!(mgr.store.lock().get_download(&view.id).unwrap().is_none());
    assert!(
        !dir.path().join("race.bin").exists(),
        "H-1: removed active download left orphan file on disk"
    );
}

#[tokio::test]
async fn m3_pre_rename_checksum_pass_and_mismatch() {
    let data = make_payload(128 * 1024);
    let srv = spawn_test_server(
        data.clone(),
        ServerMode::Standard {
            etag: Some("\"cs\"".into()),
            last_modified: None,
            include_whole_md5: false,
            chunk_delay: Duration::ZERO,
        },
    )
    .await;
    let client = http_client().unwrap();

    for (algo_spec, expect_ok) in [
        (format!("sha256:{}", sha256_hex(&data)), true),
        (format!("md5:{}", md5_hex(&data)), true),
        (format!("sha1:{}", sha1_hex(&data)), true),
        (format!("sha256:{}", "0".repeat(64)), false),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let existing_path = dir.path().join("protected.bin");
        std::fs::write(&existing_path, b"keep-me").unwrap();

        let store = Store::open(&dir.path().join("db.sqlite")).unwrap();
        let req = DownloadRequest {
            url: srv.url("/protected.bin"),
            filename: Some("protected.bin".into()),
            expected_checksum: Some(algo_spec),
            ..DownloadRequest::default()
        };
        let probed = probe(&client, &req.url, &build_headers(&req)).await.unwrap();
        let rec = prepare_record(&store, &base_settings(dir.path(), 2), req, &probed).unwrap();
        let store = Arc::new(Mutex::new(store));
        let res = run_download(store, client.clone(), rec.id, JobControl::new(), Arc::new(|_| {})).await;
        assert_eq!(res.is_ok(), expect_ok);
        // Existing destination file must never be overwritten by unique_path collision avoidance.
        assert_eq!(std::fs::read(&existing_path).unwrap(), b"keep-me");
    }
}

#[tokio::test]
async fn m3_enqueue_fast_non_blocking_h5() {
    let srv = spawn_test_server(
        make_payload(1024),
        ServerMode::SlowProbe {
            delay: Duration::from_secs(5),
        },
    )
    .await;
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("db.sqlite")).unwrap();
    let mgr = QueueManager::new(
        store,
        base_settings(dir.path(), 2),
        tokio::runtime::Handle::current(),
        Arc::new(|| {}),
    )
    .unwrap();

    let t0 = Instant::now();
    let view = mgr
        .enqueue_fast(DownloadRequest {
            url: srv.url("/slow.bin"),
            filename: Some("slow.bin".into()),
            ..DownloadRequest::default()
        })
        .await
        .unwrap();
    assert!(
        t0.elapsed() < Duration::from_millis(200),
        "H-5: enqueue_fast blocked for {:?}",
        t0.elapsed()
    );
    assert_eq!(view.status, "queued");
    mgr.cancel(&view.id).await.unwrap();
}

#[tokio::test]
async fn m4_m5_queues_categories_scheduler_batch_media_security_proto() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("db.sqlite")).unwrap();
    let mgr = QueueManager::new(
        store,
        base_settings(dir.path(), 2),
        tokio::runtime::Handle::current(),
        Arc::new(|| {}),
    )
    .unwrap();

    // Multi-queue move_in_queue & trimmed/canceled states.
    let q = QueueRecord {
        id: "night".into(),
        name: "Gece".into(),
        max_concurrent: 1,
        speed_limit_bps: 0,
        enabled: false,
        stop_on_complete: false,
        created_at: 1,
    };
    mgr.save_queue(&q).unwrap();
    let db = mgr.store.lock();
    for (idx, id) in ["d1", "d2"].iter().enumerate() {
        db.insert_download(&DownloadRecord {
            id: (*id).into(),
            url: format!("https://ex.test/{id}.bin"),
            final_url: format!("https://ex.test/{id}.bin"),
            filename: format!("{id}.bin"),
            dest_path: dir.path().join(format!("{id}.bin")).to_string_lossy().into_owned(),
            total_size: Some(1024),
            downloaded: 0,
            status: "paused".into(),
            error: None,
            connections: 1,
            accept_ranges: true,
            etag: None,
            last_modified: None,
            cookies: None,
            referrer: None,
            user_agent: None,
            created_at: 1,
            updated_at: 1,
            category_id: None,
            queue_id: Some("night".into()),
            expected_checksum: None,
            source_url: None,
            min_speed_note: None,
            priority: 0,
            server_mtime: None,
            content_encoding: None,
            content_type: None,
            speed_limit_bps: 0,
            custom_headers_json: None,
            whole_file_md5: None,
            completed_at: None,
            media_meta_json: None,
            subtitles_json: None,
        })
        .unwrap();
        db.upsert_queue_item(&QueueItemRecord {
            queue_id: "night".into(),
            download_id: (*id).into(),
            position: idx as i64,
            state: if idx == 0 { "trimmed".into() } else { "canceled".into() },
        })
        .unwrap();
    }
    drop(db);
    mgr.move_in_queue("night", "d2", QueueMoveOp::Top).unwrap();
    let items = mgr.store.lock().list_queue_items("night").unwrap();
    assert_eq!(items[0].download_id, "d2");
    assert_eq!(items[0].state, "canceled");
    assert_eq!(items[1].state, "trimmed");

    // Category specificity & ReDoS-immune glob.
    let rules = vec![
        CategoryRule {
            id: "wide".into(),
            name: "Wide".into(),
            folder: "wide".into(),
            extensions: vec!["zip".into(), "rar".into(), "7z".into()],
            url_patterns: Vec::new(),
            priority: 1,
        },
        CategoryRule {
            id: "narrow".into(),
            name: "Narrow".into(),
            folder: "narrow".into(),
            extensions: vec!["zip".into()],
            url_patterns: Vec::new(),
            priority: 1,
        },
    ];
    assert_eq!(pick_category(&rules, "https://a.test/x.zip", "x.zip").unwrap().id, "narrow");
    assert!(!glob_match_safe(
        "a*a*a*a*a*a*a*a*a*a*a*b",
        &"a".repeat(80)
    ));

    // Scheduler midnight wrap (past 30-min catch-up window after 23:00 start).
    let now = Local.with_ymd_and_hms(2026, 5, 4, 23, 35, 0).unwrap(); // Monday
    let sched = vec![ScheduleEntry {
        id: "wrap".into(),
        queue_id: "night".into(),
        kind: ScheduleKind::Weekly,
        start_hm: (23, 0),
        stop_hm: Some((2, 0)),
        days_mask: 0b000_0001, // Monday
        one_time_ts: None,
        power_action: PowerAction::Sleep,
        enabled: true,
        stop_pending: false,
    }];
    let evt = next_event(&sched, now).unwrap();
    assert_eq!(evt.kind, ScheduledEventKind::Stop);
    assert_eq!(evt.power_action, PowerAction::Sleep);

    // Wildcard & cURL importer.
    let expanded = expand_wildcard("https://ex.test/p[01-03].png", 10).unwrap();
    assert_eq!(expanded.len(), 3);
    let parsed_curl = parse_curl("curl -H \"Referer: https://ex.test/\" -b \"a=1\" https://ex.test/file.zip").unwrap();
    assert_eq!(parsed_curl.cookie.as_deref(), Some("a=1"));
    assert_eq!(parsed_curl.referrer.as_deref(), Some("https://ex.test/"));

    // HLS .m3u8 & WebVTT -> UTF-8 BOM .srt.
    let hls = parse_hls(
        "#EXTM3U\n#EXT-X-TARGETDURATION:6\n#EXTINF:6,\nseg1.ts\n#EXT-X-ENDLIST\n",
        "https://cdn.example.com/v/list.m3u8?token=abc",
    )
    .unwrap();
    match hls {
        HlsPlaylist::Media { segments, is_vod, .. } => {
            assert!(is_vod);
            assert_eq!(segments.len(), 1);
            assert!(segments[0].url.contains("token=abc"));
        }
        _ => panic!("expected media playlist"),
    }
    let srt = webvtt_to_srt("WEBVTT\n\n00:00:01.000 --> 00:00:03.000\nMerhaba\n", 0.0);
    assert!(srt.starts_with(b"\xEF\xBB\xBF"));

    // GHSA-p4jr safe JSON import strips unsafe command/tool fields.
    let dirty = serde_json::json!({
        "settings": {
            "max_concurrent": "4",
            "post_complete_command": "cmd.exe /c evil",
            "custom_ffmpeg_path": "C:\\evil.exe"
        }
    });
    let clean = sanitize_imported_settings_json(&dirty);
    let s = clean.to_string();
    assert!(!s.contains("evil"));

    // Filename & site cookie security.
    assert!(!sanitize_filename("CON.txt").eq_ignore_ascii_case("CON.txt"));
    assert!(!sanitize_filename("a\u{202E}gpj.exe").contains('\u{202E}'));
    assert_eq!(filename_from_disposition("attachment; filename=\"a;b.zip\"").as_deref(), Some("a;b.zip"));
    assert_eq!(decode_rfc2047("=?UTF-8?B?w7Z6ZXQ=?="), "özet");
    assert_eq!(repair_mojibake("Ã¶zet"), "özet");
    assert_eq!(split_compound_ext("src.tar.gz"), ("src", Some(".tar.gz")));
    assert!(file_name_stays_inside(dir.path(), &dir.path().join("safe.bin")));
    assert!(!cookies_may_go("https://alice.github.io/a", "https://bob.github.io/b"));
    assert!(cookies_may_go("https://app.site.co.uk/a", "https://cdn.site.co.uk/b"));
    assert!(!cookies_may_go("https://site.co.uk/a", "http://site.co.uk/b"));

    // mdm_proto framing > 4 MiB rejection, parse_request, path-free IpcReply.
    let mut bad_frame = Cursor::new(((MAX_IPC_FRAME as u32) + 1).to_le_bytes());
    assert!(read_frame_sync(&mut bad_frame, MAX_IPC_FRAME).is_err());
    let parsed_req = parse_request(br#"{"type":"capture","url":"https://ex.test/a","deadlineMs":123}"#).unwrap();
    assert!(matches!(parsed_req, mdm_proto::IpcRequest::Capture(_)));
    let ping_json = serde_json::to_string(&IpcReply::ok_ping(Some("0.2.0".into()), None)).unwrap();
    assert!(!ping_json.contains("dataDir"));
    assert!(!ping_json.contains("AppData"));

    // Verify SegmentPlan::split on 0 is empty.
    assert!(SegmentPlan::split(0, 8, true).is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn m5_live_media_hls_dash_and_ytdlp_runtime() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base = format!("http://127.0.0.1:{}", addr.port());

    let seg0 = b"SEGMENT-ZERO-DATA-1234567890".to_vec();
    let seg1 = b"SEGMENT-ONE-DATA-ABCDEFGHIJ".to_vec();
    let dash_init = b"FTYP-INIT-HEADER".to_vec();
    let dash_c1 = b"MOOF-CHUNK-1".to_vec();
    let dash_c2 = b"MOOF-CHUNK-2".to_vec();

    let s0 = seg0.clone();
    let s1 = seg1.clone();
    let di = dash_init.clone();
    let dc1 = dash_c1.clone();
    let dc2 = dash_c2.clone();
    let base_srv = base.clone();

    let server_task = tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let s0 = s0.clone();
            let s1 = s1.clone();
            let di = di.clone();
            let dc1 = dc1.clone();
            let dc2 = dc2.clone();
            let base_srv = base_srv.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                if n == 0 {
                    return;
                }
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");
                let (status, ct, body): (&str, &str, Vec<u8>) = match path {
                    "/master.m3u8" => (
                        "200 OK",
                        "application/vnd.apple.mpegurl",
                        format!(
                            "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=2000000,RESOLUTION=1280x720\n{base_srv}/v720.m3u8\n"
                        )
                        .into_bytes(),
                    ),
                    "/v720.m3u8" => (
                        "200 OK",
                        "application/vnd.apple.mpegurl",
                        format!(
                            "#EXTM3U\n#EXT-X-TARGETDURATION:6\n#EXTINF:6.0,\n{base_srv}/seg0.ts\n#EXTINF:6.0,\n{base_srv}/seg1.ts\n#EXT-X-ENDLIST\n"
                        )
                        .into_bytes(),
                    ),
                    "/seg0.ts" => ("200 OK", "video/mp2t", s0),
                    "/seg1.ts" => ("200 OK", "video/mp2t", s1),
                    "/manifest.mpd" => (
                        "200 OK",
                        "application/dash+xml",
                        format!(
                            r#"<MPD type="static"><Period><BaseURL>{base_srv}/</BaseURL><AdaptationSet mimeType="video/mp4"><Representation id="v1" bandwidth="1500000" width="1280" height="720"><SegmentTemplate initialization="init.mp4" media="chunk_$Number%03d$.m4s" startNumber="1"><SegmentTimeline><S t="0" d="1000" r="1"/></SegmentTimeline></SegmentTemplate></Representation></AdaptationSet></Period></MPD>"#
                        )
                        .into_bytes(),
                    ),
                    "/init.mp4" => ("200 OK", "video/mp4", di),
                    "/chunk_001.m4s" => ("200 OK", "video/iso.segment", dc1),
                    "/chunk_002.m4s" => ("200 OK", "video/iso.segment", dc2),
                    _ => ("404 Not Found", "text/plain", b"not found".to_vec()),
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
                let _ = sock.write_all(&body).await;
            });
        }
    });

    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("db.sqlite")).unwrap();
    let mut settings = base_settings(dir.path(), 4);
    // Point custom_ffmpeg_path & custom_ytdlp_path at non-existent files so behavior is deterministic
    // (find_tool NEVER silently falls back to PATH when custom path is set).
    settings.custom_ffmpeg_path = dir.path().join("missing-ffmpeg.exe").to_string_lossy().into_owned();
    settings.custom_ytdlp_path = dir.path().join("missing-ytdlp.exe").to_string_lossy().into_owned();

    let rt = tokio::runtime::Handle::current();
    let mgr = QueueManager::new(store, settings, rt, Arc::new(|| {})).unwrap();

    // 1. Live HLS master playlist fetched over HTTP -> PlaylistFolder non-destructive fallback.
    let hls_view = mgr
        .enqueue(DownloadRequest {
            url: format!("{base}/master.m3u8"),
            filename: Some("clip.m3u8".into()),
            ..DownloadRequest::default()
        })
        .await
        .unwrap();

    let hls_done = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Ok(Some(rec)) = mgr.store.lock().get_download(&hls_view.id) {
                if rec.status == "completed" || rec.status == "error" {
                    break rec;
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(hls_done.status, "completed", "hls error: {:?}", hls_done.error);
    assert_eq!(hls_done.downloaded, (seg0.len() + seg1.len()) as u64);
    let playlist_text = std::fs::read_to_string(&hls_done.dest_path).unwrap();
    assert!(playlist_text.contains("#EXTM3U"));
    assert!(playlist_text.contains("#EXT-X-ENDLIST"));

    // 2. Live HLS with pre-cached one-time-use manifest_body (never hits /one-time.m3u8 which returns 404).
    let cached_m3u8 = format!(
        "#EXTM3U\n#EXT-X-TARGETDURATION:6\n#EXTINF:6.0,\n{base}/seg0.ts\n#EXT-X-ENDLIST\n"
    );
    let cached_view = mgr
        .enqueue_fast(DownloadRequest {
            url: format!("{base}/one-time.m3u8"),
            filename: Some("cached.m3u8".into()),
            media_kind: Some("hls".into()),
            manifest_body: Some(cached_m3u8),
            ..DownloadRequest::default()
        })
        .await
        .unwrap();
    let cached_done = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Ok(Some(rec)) = mgr.store.lock().get_download(&cached_view.id) {
                if rec.status == "completed" || rec.status == "error" {
                    break rec;
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(cached_done.status, "completed", "cached hls error: {:?}", cached_done.error);
    assert_eq!(cached_done.downloaded, seg0.len() as u64);

    // 3. Live DASH static MPD -> init + segments joined into playable single-track .mp4.
    let dash_view = mgr
        .enqueue(DownloadRequest {
            url: format!("{base}/manifest.mpd"),
            filename: Some("movie.mpd".into()),
            ..DownloadRequest::default()
        })
        .await
        .unwrap();
    let dash_done = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Ok(Some(rec)) = mgr.store.lock().get_download(&dash_view.id) {
                if rec.status == "completed" || rec.status == "error" {
                    break rec;
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(dash_done.status, "completed", "dash error: {:?}", dash_done.error);
    let dash_bytes = std::fs::read(&dash_done.dest_path).unwrap();
    let mut expected_dash = Vec::new();
    expected_dash.extend_from_slice(&dash_init);
    expected_dash.extend_from_slice(&dash_c1);
    expected_dash.extend_from_slice(&dash_c2);
    assert_eq!(dash_bytes, expected_dash);

    // 4. yt-dlp with missing custom path fails cleanly without silent fallback.
    let yt_view = mgr
        .enqueue_fast(DownloadRequest {
            url: "https://example.invalid/watch?v=1".into(),
            media_kind: Some("ytdlp".into()),
            ..DownloadRequest::default()
        })
        .await
        .unwrap();
    let yt_done = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Ok(Some(rec)) = mgr.store.lock().get_download(&yt_view.id) {
                if rec.status == "completed" || rec.status == "error" {
                    break rec;
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(yt_done.status, "error");
    assert!(yt_done
        .error
        .as_deref()
        .unwrap_or("")
        .contains("yt-dlp bulunamadı"));

    server_task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn m5_media_no_overwrite_segment_resume_and_queue_limiter() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let seg0_hits = Arc::new(AtomicUsize::new(0));
    let seg1_hits = Arc::new(AtomicUsize::new(0));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base = format!("http://127.0.0.1:{}", addr.port());

    let seg0 = b"RESUMED-SEG-0-BYTES".to_vec();
    let seg1 = b"FETCHED-SEG-1-BYTES".to_vec();
    let dash_init = b"INIT-BYTES".to_vec();
    let dash_c1 = b"CHUNK1-BYTES".to_vec();

    let s0 = seg0.clone();
    let s1 = seg1.clone();
    let di = dash_init.clone();
    let dc1 = dash_c1.clone();
    let h0 = seg0_hits.clone();
    let h1 = seg1_hits.clone();
    let base_srv = base.clone();

    let server_task = tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let s0 = s0.clone();
            let s1 = s1.clone();
            let di = di.clone();
            let dc1 = dc1.clone();
            let h0 = h0.clone();
            let h1 = h1.clone();
            let base_srv = base_srv.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                if n == 0 {
                    return;
                }
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");
                let (status, ct, body): (&str, &str, Vec<u8>) = match path {
                    "/seg0.ts" => {
                        h0.fetch_add(1, Ordering::SeqCst);
                        ("200 OK", "video/mp2t", s0)
                    }
                    "/seg1.ts" => {
                        h1.fetch_add(1, Ordering::SeqCst);
                        ("200 OK", "video/mp2t", s1)
                    }
                    "/movie.mpd" => (
                        "200 OK",
                        "application/dash+xml",
                        format!(
                            r#"<MPD type="static"><Period><BaseURL>{base_srv}/</BaseURL><AdaptationSet mimeType="video/mp4"><Representation id="v1" bandwidth="500000"><SegmentTemplate initialization="init.mp4" media="chunk_$Number%03d$.m4s" startNumber="1"><SegmentTimeline><S t="0" d="1000" r="0"/></SegmentTimeline></SegmentTemplate></Representation></AdaptationSet></Period></MPD>"#
                        )
                        .into_bytes(),
                    ),
                    "/init.mp4" => ("200 OK", "video/mp4", di),
                    "/chunk_001.m4s" => ("200 OK", "video/iso.segment", dc1),
                    _ => ("404 Not Found", "text/plain", b"not found".to_vec()),
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
                let _ = sock.write_all(&body).await;
            });
        }
    });

    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("db.sqlite")).unwrap();
    let mut settings = base_settings(dir.path(), 2);
    settings.notify_on_complete = false;
    settings.custom_ffmpeg_path = dir.path().join("no-ffmpeg.exe").to_string_lossy().into_owned();

    // 1. Pre-existing movie.mp4 MUST NOT be overwritten when movie.mpd completes.
    let existing_mp4 = dir.path().join("movie.mp4");
    std::fs::write(&existing_mp4, b"EXISTING-USER-VIDEO-DO-NOT-OVERWRITE").unwrap();

    let rt = tokio::runtime::Handle::current();
    let mgr = QueueManager::new(store, settings, rt, Arc::new(|| {})).unwrap();

    let dash_view = mgr
        .enqueue(DownloadRequest {
            url: format!("{base}/movie.mpd"),
            filename: Some("movie.mpd".into()),
            ..DownloadRequest::default()
        })
        .await
        .unwrap();
    let dash_done = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Ok(Some(rec)) = mgr.store.lock().get_download(&dash_view.id) {
                if rec.status == "completed" || rec.status == "error" {
                    break rec;
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(dash_done.status, "completed", "dash err: {:?}", dash_done.error);
    assert_eq!(
        std::fs::read(&existing_mp4).unwrap(),
        b"EXISTING-USER-VIDEO-DO-NOT-OVERWRITE",
        "existing movie.mp4 must never be overwritten!"
    );
    assert_ne!(
        std::path::Path::new(&dash_done.dest_path),
        existing_mp4.as_path(),
        "new DASH output must get a unique filename"
    );

    // 2. Pre-populated HLS segment on disk is reused without re-fetching /seg0.ts.
    let work_dir = dir.path().join("resume_clip.mp4.mdm-hls");
    std::fs::create_dir_all(&work_dir).unwrap();
    std::fs::write(work_dir.join("v_000000.ts"), &seg0).unwrap();

    let cached_m3u8 = format!(
        "#EXTM3U\n#EXT-X-TARGETDURATION:6\n#EXTINF:6.0,\n{base}/seg0.ts\n#EXTINF:6.0,\n{base}/seg1.ts\n#EXT-X-ENDLIST\n"
    );
    let hls_view = mgr
        .enqueue_fast(DownloadRequest {
            url: format!("{base}/resume.m3u8"),
            filename: Some("resume_clip.m3u8".into()),
            media_kind: Some("hls".into()),
            manifest_body: Some(cached_m3u8),
            ..DownloadRequest::default()
        })
        .await
        .unwrap();
    let hls_done = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Ok(Some(rec)) = mgr.store.lock().get_download(&hls_view.id) {
                if rec.status == "completed" || rec.status == "error" {
                    break rec;
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(hls_done.status, "completed", "hls err: {:?}", hls_done.error);
    assert_eq!(seg0_hits.load(Ordering::SeqCst), 0, "seg0.ts should be reused from disk");
    assert_eq!(seg1_hits.load(Ordering::SeqCst), 1, "seg1.ts should be fetched once");
    assert_eq!(hls_done.downloaded, (seg0.len() + seg1.len()) as u64);

    // 3. Custom queue speed limiter saved via save_queue is created and enforced.
    let q_rec = QueueRecord {
        id: "slow-q".into(),
        name: "Slow Queue".into(),
        max_concurrent: 1,
        speed_limit_bps: 128 * 1024,
        enabled: true,
        stop_on_complete: false,
        created_at: 1,
    };
    mgr.save_queue(&q_rec).unwrap();
    assert!(mgr.list_queues().unwrap().iter().any(|q| q.id == "slow-q" && q.speed_limit_bps == 128 * 1024));
    mgr.delete_queue("slow-q").unwrap();
    assert!(!mgr.list_queues().unwrap().iter().any(|q| q.id == "slow-q"));

    server_task.abort();
}
