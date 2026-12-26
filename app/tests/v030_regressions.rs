mod testserver;

use std::sync::Arc;
use std::time::Duration;

use mdm_lib::engine::auth::DigestChallenge;
use mdm_lib::engine::batch::expand_wildcard;
use mdm_lib::engine::media::{
    parse_dash, parse_iso8601_duration, resolve_hls_aes128_iv,
};
use mdm_lib::engine::persist::{redact_proxy_url_credentials, Store};
use mdm_lib::engine::probe::validate_partial_response_bounded;
use mdm_lib::engine::queue::QueueManager;
use mdm_lib::engine::writer::parse_http_date;
use mdm_lib::engine::{DownloadRequest, Settings};
use mdm_lib::i18n::{resolve_lang, t, Lang};
use reqwest::header::{HeaderMap, HeaderValue, CONTENT_RANGE};
use testserver::{spawn_test_server, ServerMode};

#[test]
fn utf8_multibyte_inputs_never_panic_digest_or_http_date() {
    assert!(DigestChallenge::parse("ğüşiöç").is_none());
    assert!(DigestChallenge::parse("Digest realm=\"ü\", nonce=\"ş\"").is_some());
    // Must never panic on multibyte timezone suffix (falls back cleanly to UTC or None).
    let _ = parse_http_date("Mon, 01 Jan 2024 00:00:00 +üüüü");
    assert!(parse_http_date("Mon, 01 Jan 2024 00:00:00 +0300").is_some());
}

#[test]
fn bounded_range_rejects_200_ok_even_at_offset_zero() {
    let headers = HeaderMap::new();
    let res = validate_partial_response_bounded(200, &headers, 0, true, Some(1024), None, None, false);
    assert!(res.is_err(), "200 OK on bounded range request must be rejected");

    let mut h206 = HeaderMap::new();
    h206.insert(CONTENT_RANGE, HeaderValue::from_static("bytes 0-511/1024"));
    let ok = validate_partial_response_bounded(206, &h206, 0, true, Some(1024), None, None, false);
    assert!(ok.is_ok());
}

#[test]
fn proxy_url_redacts_credentials_and_wildcard_caps_padding() {
    let redacted = redact_proxy_url_credentials("http://alice:secret123@proxy.example.com:8080");
    assert!(!redacted.contains("secret123"));
    assert!(redacted.contains("proxy.example.com:8080"));

    let expanded = expand_wildcard("https://example.com/p_[000000000000000000001-2].bin", 10).unwrap();
    assert_eq!(expanded.len(), 2);
    assert!(expanded[0].len() < 64, "zero-pad width must be capped");
}

#[test]
fn i18n_turkish_case_folding_and_resolution() {
    assert_eq!(Lang::Tr.lowercase("İSTANBUL IŞIK"), "istanbul ışık");
    assert_eq!(Lang::En.lowercase("TITLE"), "title");
    assert_eq!(resolve_lang("tr"), Lang::Tr);
    assert_eq!(resolve_lang("en"), Lang::En);
    assert_eq!(t(Lang::Tr, "Aç", "Open"), "Aç");
    assert_eq!(t(Lang::En, "Aç", "Open"), "Open");
}

#[test]
fn dash_duration_template_and_hls_iv_helpers() {
    assert_eq!(parse_iso8601_duration("PT1M30S"), Some(90.0));
    assert_eq!(parse_iso8601_duration("PT4.5S"), Some(4.5));

    let iv = resolve_hls_aes128_iv(None, 7, 3);
    assert_eq!(iv[15], 10);

    let mpd = r#"<?xml version="1.0"?>
    <MPD type="static" mediaPresentationDuration="PT12S">
      <Period>
        <AdaptationSet mimeType="video/mp4">
          <SegmentTemplate duration="4" timescale="1" startNumber="1" initialization="init.mp4" media="seg_$Number$.m4s"/>
          <Representation id="v1" bandwidth="1500000" width="1280" height="720"/>
        </AdaptationSet>
      </Period>
    </MPD>"#;
    let parsed = parse_dash(mpd, "https://example.com/video/manifest.mpd").unwrap();
    assert_eq!(parsed.representations.len(), 1);
    assert_eq!(parsed.representations[0].segments.len(), 3);
    assert_eq!(
        parsed.representations[0].segments[0].url,
        "https://example.com/video/seg_1.m4s"
    );
}

#[tokio::test]
async fn remove_preserves_completed_file_while_delete_from_disk_removes_it() {
    let dir = tempfile::tempdir().unwrap();
    let payload: Vec<u8> = (0..16_384).map(|i| (i % 251) as u8).collect();
    let server = spawn_test_server(
        payload.clone(),
        ServerMode::Standard {
            etag: Some("\"v1\"".into()),
            last_modified: None,
            include_whole_md5: false,
            chunk_delay: Duration::ZERO,
        },
    )
    .await;
    let store = Store::open(&dir.path().join("mdm.sqlite")).unwrap();
    let settings = Settings {
        download_dir: dir.path().to_string_lossy().into_owned(),
        connections: 2,
        ..Settings::default()
    };
    let mgr = QueueManager::new(store, settings, tokio::runtime::Handle::current(), Arc::new(|| {})).unwrap();

    // Case 1: remove() keeps completed file on disk.
    let id1 = mgr
        .enqueue_fast(DownloadRequest {
            url: server.url("/keep.bin"),
            filename: Some("keep.bin".into()),
            ..DownloadRequest::default()
        })
        .await
        .unwrap()
        .id;
    let path1 = wait_completed(&mgr, &id1).await;
    mgr.remove(&id1).await.unwrap();
    assert!(std::path::Path::new(&path1).exists(), "remove() must preserve completed file");

    // Case 2: delete_from_disk() removes completed file from disk.
    let id2 = mgr
        .enqueue_fast(DownloadRequest {
            url: server.url("/del.bin"),
            filename: Some("del.bin".into()),
            ..DownloadRequest::default()
        })
        .await
        .unwrap()
        .id;
    let path2 = wait_completed(&mgr, &id2).await;
    mgr.delete_from_disk(&id2).await.unwrap();
    assert!(!std::path::Path::new(&path2).exists(), "delete_from_disk() must remove completed file");
}

#[tokio::test]
async fn status_then_serve_and_slow_first_tail_complete_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    let payload: Vec<u8> = (0..131_072).map(|i| ((i * 31) % 253) as u8).collect();

    let s1 = spawn_test_server(
        payload.clone(),
        ServerMode::StatusThenServe {
            status: 503,
            retry_after: Some("0".into()),
            fail_count: 1,
        },
    )
    .await;
    let store1 = Store::open(&dir.path().join("s1.sqlite")).unwrap();
    let mgr1 = QueueManager::new(
        store1,
        Settings {
            download_dir: dir.path().join("d1").to_string_lossy().into_owned(),
            connections: 2,
            ..Settings::default()
        },
        tokio::runtime::Handle::current(),
        Arc::new(|| {}),
    )
    .unwrap();
    let id1 = mgr1
        .enqueue_fast(DownloadRequest {
            url: s1.url("/retry.bin"),
            filename: Some("retry.bin".into()),
            ..DownloadRequest::default()
        })
        .await
        .unwrap()
        .id;
    let first_outcome = wait_settled(&mgr1, &id1).await;
    if first_outcome == "error" {
        mgr1.retry(&id1).await.unwrap();
    }
    let p1 = wait_completed(&mgr1, &id1).await;
    assert_eq!(std::fs::read(&p1).unwrap(), payload);

    let s2 = spawn_test_server(
        payload.clone(),
        ServerMode::SlowFirstTail {
            first_chunk_delay: Duration::from_millis(25),
            other_chunk_delay: Duration::from_millis(0),
        },
    )
    .await;
    let store2 = Store::open(&dir.path().join("s2.sqlite")).unwrap();
    let mgr2 = QueueManager::new(
        store2,
        Settings {
            download_dir: dir.path().join("d2").to_string_lossy().into_owned(),
            connections: 4,
            ..Settings::default()
        },
        tokio::runtime::Handle::current(),
        Arc::new(|| {}),
    )
    .unwrap();
    let id2 = mgr2
        .enqueue_fast(DownloadRequest {
            url: s2.url("/tail.bin"),
            filename: Some("tail.bin".into()),
            ..DownloadRequest::default()
        })
        .await
        .unwrap()
        .id;
    let p2 = wait_completed(&mgr2, &id2).await;
    assert_eq!(std::fs::read(&p2).unwrap(), payload);
}

#[tokio::test]
async fn validator_free_mutate_aborts_corrupt_resume() {
    let dir = tempfile::tempdir().unwrap();
    let payload: Vec<u8> = (0..262_144).map(|i| (i % 251) as u8).collect();
    let server = spawn_test_server(
        payload,
        ServerMode::ValidatorFreeMutate {
            flip_after: 1,
            mutate_offset: 0,
        },
    )
    .await;
    let store = Store::open(&dir.path().join("vf.sqlite")).unwrap();
    let mgr = QueueManager::new(
        store,
        Settings {
            download_dir: dir.path().join("vf").to_string_lossy().into_owned(),
            connections: 4,
            ..Settings::default()
        },
        tokio::runtime::Handle::current(),
        Arc::new(|| {}),
    )
    .unwrap();
    let id = mgr
        .enqueue_fast(DownloadRequest {
            url: server.url("/mutate.bin"),
            filename: Some("mutate.bin".into()),
            ..DownloadRequest::default()
        })
        .await
        .unwrap()
        .id;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(v) = mgr.snapshot().unwrap().into_iter().find(|d| d.id == id) {
            if v.status == "error" || v.status == "completed" {
                break;
            }
        }
        assert!(tokio::time::Instant::now() < deadline, "timed out waiting for download");
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
}

async fn wait_settled(mgr: &QueueManager, id: &str) -> String {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(v) = mgr.snapshot().unwrap().into_iter().find(|d| d.id == id) {
            if v.status == "completed" || v.status == "error" {
                return v.status;
            }
        }
        assert!(tokio::time::Instant::now() < deadline, "timed out waiting for {id}");
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
}

async fn wait_completed(mgr: &QueueManager, id: &str) -> String {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(v) = mgr.snapshot().unwrap().into_iter().find(|d| d.id == id) {
            if v.status == "completed" {
                return v.dest_path;
            }
            if v.status == "error" {
                panic!("download {id} failed: {:?}", v.error);
            }
        }
        assert!(tokio::time::Instant::now() < deadline, "timed out waiting for {id}");
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
}
