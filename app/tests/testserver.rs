#![allow(dead_code)]

use std::collections::HashMap;
use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use flate2::write::GzEncoder;
use flate2::Compression;
use mdm_lib::engine::checksum::Md5;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

#[derive(Debug, Clone)]
pub enum ServerMode {
    /// Standard 206 multi-range with optional ETag and Last-Modified.
    Standard {
        etag: Option<String>,
        last_modified: Option<String>,
        include_whole_md5: bool,
        chunk_delay: Duration,
    },
    /// Ignores Range header and always returns 200 OK full body.
    RangeDisabled,
    /// Returns 200 OK empty or 416 `bytes */0` on ranged probe.
    ZeroByte { range_416: bool },
    /// First request returns 206 (or initial body); subsequent Range: bytes=N- (N>0) returns 200 full body.
    Resume200AfterFirst,
    /// Unknown size (no Content-Length); first request drops mid-stream, resume returns 200 OK.
    UnknownSizeResume200 { first_chunk_len: usize },
    /// Returns ETag `etag1` on first request, then `etag2` on subsequent requests.
    EtagFlip {
        etag1: String,
        etag2: String,
        include_same_md5: bool,
    },
    /// No ETag / Last-Modified; after `flip_after` requests mutates bytes starting at `mutate_offset`.
    ValidatorFreeMutate {
        flip_after: usize,
        mutate_offset: usize,
    },
    /// 256-byte probe trap: GET bytes=0-255 returns 200 OK with exactly 256 bytes.
    ProbeTrap256,
    /// Returns 416 on any ranged request, 200 OK full body on plain GET.
    Force416ThenPlainGet,
    /// Always sends gzip-compressed payload even when Accept-Encoding: identity is sent.
    ForcedGzip,
    /// Returns HTML page (< 2 MiB) instead of binary file.
    WebPage,
    /// Returns Cloudflare browser check header (`cf-mitigated: challenge`).
    BrowserCheck,
    /// Sends headers + tiny chunk then hangs longer than read_timeout for the first `stall_count` requests.
    StallThenServe {
        stall_count: usize,
        stall_duration: Duration,
    },
    /// Periodically drops socket mid-stream before finishing, for the first `drop_requests` requests.
    PeriodicDrop {
        drop_requests: usize,
        bytes_before_drop: usize,
    },
    /// Returns HTTP status (403/429/503) with optional Retry-After for first `fail_count` requests.
    StatusThenServe {
        status: u16,
        retry_after: Option<String>,
        fail_count: usize,
    },
    /// Redirects `/start` -> `/signed?v=1` (expires with `410` after `expire_after`) and switches to `/signed?v=2`.
    ExpiringRedirect {
        expire_after: usize,
    },
    /// First range request runs slow per chunk, subsequent range requests run fast (tests split/tail race).
    SlowFirstTail {
        first_chunk_delay: Duration,
        other_chunk_delay: Duration,
    },
    /// Redirects HEAD or GET `/head` -> `/real/file`.
    RedirectToReal,
    /// First response is truncated mid-body; later ones honour `Range` / `If-Range`.
    CutFirst {
        etag: String,
        cut_after: usize,
    },
    /// Sleeps before answering probe/GET (tests non-blocking enqueue_fast).
    SlowProbe {
        delay: Duration,
    },
}

#[derive(Clone)]
pub struct TestServer {
    pub base_url: String,
    pub request_count: Arc<AtomicUsize>,
    pub range_request_count: Arc<AtomicUsize>,
    pub signed_v1_hits: Arc<AtomicUsize>,
    pub signed_v2_hits: Arc<AtomicUsize>,
    pub saw_if_range: Arc<AtomicBool>,
    /// Every `Range` header value, in arrival order.
    pub range_log: Arc<std::sync::Mutex<Vec<String>>>,
    pub shutdown: Arc<AtomicBool>,
}

impl TestServer {
    pub fn url(&self, path: &str) -> String {
        let p = if path.starts_with('/') {
            path.to_string()
        } else {
            format!("/{path}")
        };
        format!("{}{}", self.base_url, p)
    }

    pub fn requests(&self) -> usize {
        self.request_count.load(Ordering::SeqCst)
    }

    pub fn range_requests(&self) -> usize {
        self.range_request_count.load(Ordering::SeqCst)
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
    }
}

pub fn make_payload(size: usize) -> Vec<u8> {
    (0..size).map(|i| ((i * 31 + 17) % 256) as u8).collect()
}

fn md5_base64(data: &[u8]) -> String {
    let mut h = Md5::new();
    h.update(data);
    BASE64_STANDARD.encode(h.finalize())
}

fn gzip_compress(data: &[u8]) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(data).unwrap();
    encoder.finish().unwrap()
}

fn parse_range_header(val: &str, total: usize) -> Option<(usize, usize)> {
    let spec = val.strip_prefix("bytes=")?;
    let (start_s, end_s) = spec.split_once('-')?;
    if total == 0 {
        return None;
    }
    let start: usize = start_s.trim().parse().ok()?;
    if start >= total {
        return None;
    }
    let end: usize = if end_s.trim().is_empty() {
        total - 1
    } else {
        end_s.trim().parse::<usize>().ok()?.min(total - 1)
    };
    if end < start {
        return None;
    }
    Some((start, end))
}

async fn write_in_chunks(
    socket: &mut tokio::net::TcpStream,
    data: &[u8],
    chunk_size: usize,
    delay: Duration,
) -> bool {
    for chunk in data.chunks(chunk_size.max(1)) {
        if socket.write_all(chunk).await.is_err() {
            return false;
        }
        if !delay.is_zero() {
            tokio::time::sleep(delay).await;
        }
    }
    true
}

pub async fn spawn_test_server(data: Vec<u8>, mode: ServerMode) -> TestServer {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://{addr}");
    let request_count = Arc::new(AtomicUsize::new(0));
    let range_request_count = Arc::new(AtomicUsize::new(0));
    let signed_v1_hits = Arc::new(AtomicUsize::new(0));
    let signed_v2_hits = Arc::new(AtomicUsize::new(0));
    let saw_if_range = Arc::new(AtomicBool::new(false));
    let range_log = Arc::new(std::sync::Mutex::new(Vec::new()));
    let log_c = range_log.clone();
    let shutdown = Arc::new(AtomicBool::new(false));

    let data_arc = Arc::new(data);
    let req_c = request_count.clone();
    let range_c = range_request_count.clone();
    let v1_c = signed_v1_hits.clone();
    let v2_c = signed_v2_hits.clone();
    let if_range_c = saw_if_range.clone();
    let shut_c = shutdown.clone();
    let base_c = base_url.clone();

    tokio::spawn(async move {
        while !shut_c.load(Ordering::Relaxed) {
            let accept = tokio::time::timeout(Duration::from_millis(200), listener.accept()).await;
            let Ok(Ok((mut socket, _))) = accept else {
                continue;
            };
            let data = data_arc.clone();
            let mode = mode.clone();
            let req_c = req_c.clone();
            let range_c = range_c.clone();
            let v1_c = v1_c.clone();
            let v2_c = v2_c.clone();
            let if_range_c = if_range_c.clone();
            let log_c = log_c.clone();
            let base = base_c.clone();

            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                if n == 0 {
                    return;
                }
                let raw = String::from_utf8_lossy(&buf[..n]);
                let mut lines = raw.lines();
                let req_line = lines.next().unwrap_or("");
                let mut parts = req_line.split_whitespace();
                let method = parts.next().unwrap_or("GET");
                let path = parts.next().unwrap_or("/");
                let mut headers = HashMap::new();
                for line in lines {
                    if line.is_empty() {
                        break;
                    }
                    if let Some((k, v)) = line.split_once(':') {
                        headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
                    }
                }

                let idx = req_c.fetch_add(1, Ordering::SeqCst);
                let range_hdr = headers.get("range").cloned();
                if range_hdr.is_some() {
                    range_c.fetch_add(1, Ordering::SeqCst);
                    log_c.lock().unwrap().extend(range_hdr.clone());
                }
                let if_range = headers.get("if-range").cloned();
                if if_range.is_some() {
                    if_range_c.store(true, Ordering::SeqCst);
                }

                match mode {
                    ServerMode::CutFirst { etag, cut_after } => {
                        if idx == 0 {
                            // Promise the whole body, then drop the connection early.
                            let header = format!(
                                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\nETag: {etag}\r\nConnection: close\r\n\r\n",
                                data.len()
                            );
                            let _ = socket.write_all(header.as_bytes()).await;
                            let _ = socket.write_all(&data[..cut_after.min(data.len())]).await;
                            let _ = socket.flush().await;
                        } else {
                            serve_standard(
                                &mut socket,
                                method,
                                &data,
                                range_hdr.as_deref(),
                                if_range.as_deref(),
                                Some(etag.as_str()),
                                None,
                                false,
                                Duration::ZERO,
                            )
                            .await;
                        }
                    }
                    ServerMode::Standard {
                        etag,
                        last_modified,
                        include_whole_md5,
                        chunk_delay,
                    } => {
                        serve_standard(
                            &mut socket,
                            method,
                            &data,
                            range_hdr.as_deref(),
                            if_range.as_deref(),
                            etag.as_deref(),
                            last_modified.as_deref(),
                            include_whole_md5,
                            chunk_delay,
                        )
                        .await;
                    }
                    ServerMode::RangeDisabled => {
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            data.len()
                        );
                        let _ = socket.write_all(header.as_bytes()).await;
                        if method != "HEAD" {
                            let _ = write_in_chunks(&mut socket, &data, 32 * 1024, Duration::ZERO).await;
                        }
                    }
                    ServerMode::ZeroByte { range_416 } => {
                        if range_416 && range_hdr.is_some() {
                            let resp = "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */0\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                            let _ = socket.write_all(resp.as_bytes()).await;
                        } else {
                            let resp = "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                            let _ = socket.write_all(resp.as_bytes()).await;
                        }
                    }
                    ServerMode::Resume200AfterFirst => {
                        if let Some(rh) = range_hdr.as_deref() {
                            if let Some((start, end)) = parse_range_header(rh, data.len()) {
                                if start == 0 && idx == 0 {
                                    let chunk = &data[start..=end];
                                    let header = format!(
                                        "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\nAccept-Ranges: bytes\r\nETag: \"v1\"\r\nConnection: close\r\n\r\n",
                                        chunk.len(),
                                        start,
                                        end,
                                        data.len()
                                    );
                                    let _ = socket.write_all(header.as_bytes()).await;
                                    let _ = write_in_chunks(&mut socket, chunk, 16 * 1024, Duration::ZERO).await;
                                    return;
                                }
                            }
                        }
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\nETag: \"v1\"\r\nConnection: close\r\n\r\n",
                            data.len()
                        );
                        let _ = socket.write_all(header.as_bytes()).await;
                        if method != "HEAD" {
                            let _ = write_in_chunks(&mut socket, &data, 32 * 1024, Duration::ZERO).await;
                        }
                    }
                    ServerMode::UnknownSizeResume200 { first_chunk_len } => {
                        if range_hdr.is_some() {
                            // Always ignore Range with 200 OK and no Content-Length.
                            let header = "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n";
                            let _ = socket.write_all(header.as_bytes()).await;
                            let end = if idx == 0 {
                                first_chunk_len.min(data.len())
                            } else {
                                data.len()
                            };
                            let _ = socket.write_all(&data[..end]).await;
                            return;
                        }
                        let header = "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n";
                        let _ = socket.write_all(header.as_bytes()).await;
                        let _ = socket.write_all(&data).await;
                    }
                    ServerMode::EtagFlip {
                        etag1,
                        etag2,
                        include_same_md5,
                    } => {
                        let active_etag = if idx == 0 { &etag1 } else { &etag2 };
                        if let Some(ir) = if_range.as_deref() {
                            if ir != active_etag.as_str() {
                                let md5_line = if include_same_md5 {
                                    format!("x-ms-blob-content-md5: {}\r\n", md5_base64(&data))
                                } else {
                                    String::new()
                                };
                                let header = format!(
                                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nETag: {}\r\n{md5_line}Connection: close\r\n\r\n",
                                    data.len(),
                                    active_etag,
                                );
                                let _ = socket.write_all(header.as_bytes()).await;
                                let _ = socket.write_all(&data).await;
                                return;
                            }
                        }
                        serve_standard(
                            &mut socket,
                            method,
                            &data,
                            range_hdr.as_deref(),
                            None,
                            Some(active_etag.as_str()),
                            None,
                            include_same_md5,
                            Duration::ZERO,
                        )
                        .await;
                    }
                    ServerMode::ValidatorFreeMutate {
                        flip_after,
                        mutate_offset,
                    } => {
                        let mut body = (*data).clone();
                        if idx >= flip_after && mutate_offset < body.len() {
                            let end = body.len().min(mutate_offset + 64);
                            for b in &mut body[mutate_offset..end] {
                                *b ^= 0xFF;
                            }
                        }
                        serve_standard(
                            &mut socket,
                            method,
                            &body,
                            range_hdr.as_deref(),
                            None,
                            None,
                            None,
                            false,
                            Duration::ZERO,
                        )
                        .await;
                    }
                    ServerMode::ProbeTrap256 => {
                        let slice_len = 256.min(data.len());
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            slice_len
                        );
                        let _ = socket.write_all(header.as_bytes()).await;
                        if method != "HEAD" {
                            let _ = socket.write_all(&data[..slice_len]).await;
                        }
                    }
                    ServerMode::Force416ThenPlainGet => {
                        if range_hdr.is_some() {
                            let resp = format!(
                                "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                                data.len()
                            );
                            let _ = socket.write_all(resp.as_bytes()).await;
                        } else {
                            let header = format!(
                                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                data.len()
                            );
                            let _ = socket.write_all(header.as_bytes()).await;
                            let _ = socket.write_all(&data).await;
                        }
                    }
                    ServerMode::ForcedGzip => {
                        let gz = gzip_compress(&data);
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\nContent-Type: application/octet-stream\r\nConnection: close\r\n\r\n",
                            gz.len()
                        );
                        let _ = socket.write_all(header.as_bytes()).await;
                        if method != "HEAD" {
                            let _ = socket.write_all(&gz).await;
                        }
                    }
                    ServerMode::WebPage => {
                        let html = b"<!doctype html><html><body><h1>Login required</h1></body></html>";
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            html.len()
                        );
                        let _ = socket.write_all(header.as_bytes()).await;
                        let _ = socket.write_all(html).await;
                    }
                    ServerMode::BrowserCheck => {
                        let body = b"<html>challenge</html>";
                        let header = format!(
                            "HTTP/1.1 403 Forbidden\r\ncf-mitigated: challenge\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = socket.write_all(header.as_bytes()).await;
                        let _ = socket.write_all(body).await;
                    }
                    ServerMode::StallThenServe {
                        stall_count,
                        stall_duration,
                    } => {
                        if idx > 0 && idx <= stall_count {
                            if let Some((start, end)) =
                                range_hdr.as_deref().and_then(|r| parse_range_header(r, data.len()))
                            {
                                let chunk = &data[start..=end];
                                let header = format!(
                                    "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n\r\n",
                                    chunk.len(),
                                    start,
                                    end,
                                    data.len()
                                );
                                let _ = socket.write_all(header.as_bytes()).await;
                                let lead = chunk.len().min(1024);
                                let _ = socket.write_all(&chunk[..lead]).await;
                                tokio::time::sleep(stall_duration).await;
                                return;
                            }
                        }
                        serve_standard(
                            &mut socket,
                            method,
                            &data,
                            range_hdr.as_deref(),
                            None,
                            Some("\"stall-etag\""),
                            None,
                            false,
                            Duration::ZERO,
                        )
                        .await;
                    }
                    ServerMode::PeriodicDrop {
                        drop_requests,
                        bytes_before_drop,
                    } => {
                        if let Some((start, end)) =
                            range_hdr.as_deref().and_then(|r| parse_range_header(r, data.len()))
                        {
                            let chunk = &data[start..=end];
                            let header = format!(
                                "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\nAccept-Ranges: bytes\r\nETag: \"drop-v1\"\r\nConnection: close\r\n\r\n",
                                chunk.len(),
                                start,
                                end,
                                data.len()
                            );
                            let _ = socket.write_all(header.as_bytes()).await;
                            if idx > 0 && idx <= drop_requests && chunk.len() > bytes_before_drop {
                                let _ = socket.write_all(&chunk[..bytes_before_drop]).await;
                                // Abruptly drop socket mid-stream.
                                return;
                            }
                            let _ = write_in_chunks(&mut socket, chunk, 16 * 1024, Duration::ZERO).await;
                            return;
                        }
                        serve_standard(
                            &mut socket,
                            method,
                            &data,
                            None,
                            None,
                            Some("\"drop-v1\""),
                            None,
                            false,
                            Duration::ZERO,
                        )
                        .await;
                    }
                    ServerMode::StatusThenServe {
                        status,
                        retry_after,
                        fail_count,
                    } => {
                        if idx < fail_count {
                            let ra_hdr = retry_after
                                .as_deref()
                                .map(|v| format!("Retry-After: {v}\r\n"))
                                .unwrap_or_default();
                            let resp = format!(
                                "HTTP/1.1 {status} Error\r\n{ra_hdr}Content-Length: 0\r\nConnection: close\r\n\r\n"
                            );
                            let _ = socket.write_all(resp.as_bytes()).await;
                            return;
                        }
                        serve_standard(
                            &mut socket,
                            method,
                            &data,
                            range_hdr.as_deref(),
                            None,
                            Some("\"ok-v1\""),
                            None,
                            false,
                            Duration::ZERO,
                        )
                        .await;
                    }
                    ServerMode::ExpiringRedirect { expire_after } => {
                        if path.starts_with("/start") {
                            let target = if v1_c.load(Ordering::SeqCst) >= expire_after {
                                format!("{base}/signed?v=2")
                            } else {
                                format!("{base}/signed?v=1")
                            };
                            let resp = format!(
                                "HTTP/1.1 302 Found\r\nLocation: {target}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            );
                            let _ = socket.write_all(resp.as_bytes()).await;
                        } else if path.starts_with("/signed?v=1") {
                            let hits = v1_c.fetch_add(1, Ordering::SeqCst);
                            if hits >= expire_after {
                                let resp = "HTTP/1.1 410 Gone\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                                let _ = socket.write_all(resp.as_bytes()).await;
                            } else {
                                serve_standard(
                                    &mut socket,
                                    method,
                                    &data,
                                    range_hdr.as_deref(),
                                    None,
                                    Some("\"signed-etag\""),
                                    None,
                                    false,
                                    Duration::ZERO,
                                )
                                .await;
                            }
                        } else {
                            v2_c.fetch_add(1, Ordering::SeqCst);
                            serve_standard(
                                &mut socket,
                                method,
                                &data,
                                range_hdr.as_deref(),
                                None,
                                Some("\"signed-etag\""),
                                None,
                                false,
                                Duration::ZERO,
                            )
                            .await;
                        }
                    }
                    ServerMode::SlowFirstTail {
                        first_chunk_delay,
                        other_chunk_delay,
                    } => {
                        let delay = if idx <= 1 {
                            first_chunk_delay
                        } else {
                            other_chunk_delay
                        };
                        serve_standard(
                            &mut socket,
                            method,
                            &data,
                            range_hdr.as_deref(),
                            None,
                            Some("\"tail-etag\""),
                            None,
                            false,
                            delay,
                        )
                        .await;
                    }
                    ServerMode::RedirectToReal => {
                        if path.starts_with("/real/") {
                            serve_standard(
                                &mut socket,
                                method,
                                &data,
                                range_hdr.as_deref(),
                                None,
                                Some("\"real-etag\""),
                                None,
                                false,
                                Duration::ZERO,
                            )
                            .await;
                        } else {
                            let target = format!("{base}/real/file.bin");
                            let resp = format!(
                                "HTTP/1.1 302 Found\r\nLocation: {target}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            );
                            let _ = socket.write_all(resp.as_bytes()).await;
                        }
                    }
                    ServerMode::SlowProbe { delay } => {
                        tokio::time::sleep(delay).await;
                        serve_standard(
                            &mut socket,
                            method,
                            &data,
                            range_hdr.as_deref(),
                            None,
                            Some("\"slow-etag\""),
                            None,
                            false,
                            Duration::ZERO,
                        )
                        .await;
                    }
                }
            });
        }
    });

    TestServer {
        base_url,
        request_count,
        range_request_count,
        signed_v1_hits,
        signed_v2_hits,
        saw_if_range,
        range_log,
        shutdown,
    }
}

#[allow(clippy::too_many_arguments)]
async fn serve_standard(
    socket: &mut tokio::net::TcpStream,
    method: &str,
    data: &[u8],
    range_hdr: Option<&str>,
    if_range: Option<&str>,
    etag: Option<&str>,
    last_modified: Option<&str>,
    include_whole_md5: bool,
    chunk_delay: Duration,
) {
    let mut extra = String::new();
    if let Some(et) = etag {
        extra.push_str(&format!("ETag: {et}\r\n"));
    }
    if let Some(lm) = last_modified {
        extra.push_str(&format!("Last-Modified: {lm}\r\n"));
    }
    if include_whole_md5 {
        extra.push_str(&format!("x-ms-blob-content-md5: {}\r\n", md5_base64(data)));
    }

    if method == "HEAD" {
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\n{extra}Connection: close\r\n\r\n",
            data.len()
        );
        let _ = socket.write_all(resp.as_bytes()).await;
        return;
    }

    let if_range_matches = match (if_range, etag) {
        (Some(ir), Some(et)) => ir.trim() == et.trim(),
        (Some(_), None) => false,
        _ => true,
    };

    if if_range_matches {
        if let Some(rh) = range_hdr {
            if let Some((start, end)) = parse_range_header(rh, data.len()) {
                let chunk = &data[start..=end];
                let header = format!(
                    "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\nAccept-Ranges: bytes\r\n{extra}Connection: close\r\n\r\n",
                    chunk.len(),
                    start,
                    end,
                    data.len()
                );
                let _ = socket.write_all(header.as_bytes()).await;
                let _ = write_in_chunks(socket, chunk, 16 * 1024, chunk_delay).await;
                return;
            }
        }
    }

    let header = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\n{extra}Connection: close\r\n\r\n",
        data.len()
    );
    let _ = socket.write_all(header.as_bytes()).await;
    let _ = write_in_chunks(socket, data, 16 * 1024, chunk_delay).await;
}
