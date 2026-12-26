use reqwest::header::{
    HeaderMap, HeaderValue, ACCEPT_ENCODING, ACCEPT_RANGES, CONTENT_DISPOSITION, CONTENT_ENCODING,
    CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, ETAG, LAST_MODIFIED, RANGE,
};
use reqwest::{Client, Response};
use serde::{Deserialize, Serialize};

use super::filename::{apply_mime_extension, filename_from_disposition as parse_disposition, header_text};
use super::EngineError;

const PROBE_WINDOW_END: u64 = 255;
const WEB_PAGE_MAX_BYTES: u64 = 2 * 1024 * 1024;

pub use super::filename::filename_from_disposition;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProbeResult {
    pub final_url: String,
    pub size: Option<u64>,
    pub accept_ranges: bool,
    pub filename: Option<String>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    #[serde(default)]
    pub content_type: Option<String>,
    #[serde(default)]
    pub content_encoding: Option<String>,
    #[serde(default)]
    pub whole_file_md5: Option<String>,
    #[serde(default)]
    pub strong_etag: Option<String>,
    #[serde(default)]
    pub is_web_page: bool,
    #[serde(default)]
    pub is_browser_check: bool,
}

/// Wrapper preserving `Serialize`/`Clone` on [`ProbeResult`] while optionally
/// returning the live HTTP response for single-request-only streams.
pub struct ProbeOutcome {
    pub result: ProbeResult,
    pub initial_response: Option<Response>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContentRange {
    pub start: u64,
    pub end: u64,
    pub total: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PartialCheck {
    pub range: Option<ContentRange>,
    pub is_full_body: bool,
    pub is_short_continuation: bool,
    pub etag_mismatch: bool,
}

/// Legacy metadata-only probe delegating to [`probe_with_stream`].
pub async fn probe(
    client: &Client,
    url: &str,
    headers: &HeaderMap,
) -> Result<ProbeResult, EngineError> {
    let outcome = probe_with_stream(client, url, headers, false, false).await?;
    Ok(outcome.result)
}

/// Single-RTT probe using `GET Range: bytes=0-255` (or `bytes=0-` when
/// `single_request_only` is true, returning the live response stream).
/// Always sends `Accept-Encoding: identity`.
pub async fn probe_with_stream(
    client: &Client,
    url: &str,
    headers: &HeaderMap,
    single_request_only: bool,
    expect_file: bool,
) -> Result<ProbeOutcome, EngineError> {
    let mut base_headers = headers.clone();
    base_headers.insert(ACCEPT_ENCODING, HeaderValue::from_static("identity"));

    let window_header = format!("bytes=0-{PROBE_WINDOW_END}");
    let range_hdr = if single_request_only {
        "bytes=0-"
    } else {
        window_header.as_str()
    };

    let first_attempt = client
        .get(url)
        .headers(base_headers.clone())
        .header(RANGE, range_hdr)
        .send()
        .await;

    let response = match first_attempt {
        Ok(resp) => {
            let status = resp.status().as_u16();
            if status == 416 {
                if parse_content_range_unsatisfied_total(resp.headers()) == Some(0) {
                    let final_url = resp.url().as_str().to_string();
                    let mut result = from_headers(&final_url, resp.headers(), Some(0), expect_file);
                    result.size = Some(0);
                    result.accept_ranges = false;
                    return Ok(ProbeOutcome {
                        result,
                        initial_response: None,
                    });
                }
                if !single_request_only {
                    send_unranged(client, url, &base_headers).await?
                } else {
                    resp
                }
            } else if !single_request_only && matches!(status, 400 | 501) {
                send_unranged(client, url, &base_headers).await?
            } else {
                resp
            }
        }
        Err(err) if !single_request_only => {
            let _ = err;
            send_unranged(client, url, &base_headers).await?
        }
        Err(err) => return Err(EngineError::from(err)),
    };

    let status = response.status().as_u16();
    let final_url = response.url().as_str().to_string();
    let is_browser_check = is_cloudflare_challenge(response.headers());

    if is_browser_check {
        let mut result = from_headers(&final_url, response.headers(), None, expect_file);
        result.is_browser_check = true;
        return Ok(ProbeOutcome {
            result,
            initial_response: None,
        });
    }

    if !response.status().is_success() && status != 206 {
        return Err(EngineError::Message(format!(
            "Sunucu yanıt vermedi: HTTP {}",
            response.status()
        )));
    }

    let mut result = from_headers(&final_url, response.headers(), None, expect_file);
    let encoded_body = is_transfer_compressed(result.content_encoding.as_deref());

    if status == 206 {
        if let Some(cr) = parse_content_range(response.headers()) {
            result.accept_ranges = true;
            if let Some(total) = cr.total {
                result.size = Some(total);
            }
        } else {
            result.accept_ranges = false;
        }
    } else {
        // 200 OK in response to a ranged probe (including the 256-byte trap where
        // a server ignores Range and returns 256 bytes with 200): do not mark resumable.
        result.accept_ranges = false;
        let cl = response.content_length().or(result.size);
        if result.size.is_none() {
            result.size = cl;
        }
    }

    if encoded_body {
        // Compressed Content-Length does not equal decoded file length.
        result.size = None;
    }

    if let Some(fname) = result.filename.take() {
        result.filename = Some(apply_mime_extension(&fname, result.content_type.as_deref()));
    }

    result.is_web_page = detect_web_page(
        result.content_type.as_deref(),
        result.size,
        expect_file,
    );

    let keep_stream = single_request_only && (status == 200 || status == 206);
    Ok(ProbeOutcome {
        result,
        initial_response: if keep_stream { Some(response) } else { None },
    })
}

async fn send_unranged(
    client: &Client,
    url: &str,
    base_headers: &HeaderMap,
) -> Result<Response, EngineError> {
    client
        .get(url)
        .headers(base_headers.clone())
        .send()
        .await
        .map_err(EngineError::from)
}

fn from_headers(
    final_url: &str,
    headers: &HeaderMap,
    fallback_size: Option<u64>,
    expect_file: bool,
) -> ProbeResult {
    let content_type = headers
        .get(CONTENT_TYPE)
        .map(|v| header_text(v.as_bytes()).trim().to_string())
        .filter(|s| !s.is_empty());

    let content_encoding = headers
        .get(CONTENT_ENCODING)
        .map(|v| header_text(v.as_bytes()).trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty() && s != "identity");

    let size = if is_transfer_compressed(content_encoding.as_deref()) {
        None
    } else {
        headers
            .get(CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.trim().parse::<u64>().ok())
            .or(fallback_size)
    };

    let accept_ranges = headers
        .get(ACCEPT_RANGES)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.trim().eq_ignore_ascii_case("bytes"))
        .unwrap_or(false);

    let filename = headers
        .get(CONTENT_DISPOSITION)
        .map(|v| header_text(v.as_bytes()))
        .and_then(|text| parse_disposition(&text));

    let etag = headers
        .get(ETAG)
        .map(|v| header_text(v.as_bytes()).trim().to_string())
        .filter(|s| !s.is_empty());

    let strong_etag = etag.as_deref().and_then(extract_strong_etag);

    let last_modified = headers
        .get(LAST_MODIFIED)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let whole_file_md5 = extract_whole_file_md5(headers);
    let is_browser_check = is_cloudflare_challenge(headers);
    let is_web_page = detect_web_page(content_type.as_deref(), size, expect_file);

    ProbeResult {
        final_url: final_url.to_string(),
        size,
        accept_ranges,
        filename,
        etag,
        last_modified,
        content_type,
        content_encoding,
        whole_file_md5,
        strong_etag,
        is_web_page,
        is_browser_check,
    }
}

fn is_transfer_compressed(encoding: Option<&str>) -> bool {
    let Some(enc) = encoding else {
        return false;
    };
    enc.split(',').any(|token| {
        let t = token.trim().to_ascii_lowercase();
        matches!(t.as_str(), "gzip" | "x-gzip" | "deflate" | "br" | "zstd")
    })
}

fn is_cloudflare_challenge(headers: &HeaderMap) -> bool {
    headers
        .get("cf-mitigated")
        .and_then(|v| v.to_str().ok())
        .map(|v| v.trim().eq_ignore_ascii_case("challenge"))
        .unwrap_or(false)
}

fn detect_web_page(content_type: Option<&str>, size: Option<u64>, expect_file: bool) -> bool {
    if !expect_file {
        return false;
    }
    let Some(ct) = content_type else {
        return false;
    };
    let mime = ct.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    let is_html = matches!(mime.as_str(), "text/html" | "application/xhtml+xml");
    if !is_html {
        return false;
    }
    match size {
        Some(s) => s < WEB_PAGE_MAX_BYTES,
        None => true,
    }
}

/// Returns `Some(etag)` only if `raw` is a strong entity-tag (quoted, not `W/`).
pub fn extract_strong_etag(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.starts_with("W/") || trimmed.starts_with("w/") {
        return None;
    }
    if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        Some(trimmed.to_string())
    } else {
        None
    }
}

/// Extracts a normalized lowercase hex whole-file MD5 from `x-ms-blob-content-md5` or `x-goog-hash`.
pub fn extract_whole_file_md5(headers: &HeaderMap) -> Option<String> {
    super::checksum::extract_whole_file_md5(headers)
}

/// Parses an HTTP `Content-Range` header value (e.g. `bytes 0-99/100`, `0-5/*`).
/// Overflow-safe; rejects `start > end` and `end >= total`.
/// For unsatisfied `bytes */N`, returns `None`; use [`parse_content_range_unsatisfied_total`].
pub fn parse_content_range_value(value: &str) -> Option<ContentRange> {
    let trimmed = value.trim();
    let spec = if trimmed.get(..6).is_some_and(|p| p.eq_ignore_ascii_case("bytes ")) {
        trimmed[6..].trim()
    } else {
        trimmed
    };
    let (range_part, total_part) = spec.split_once('/')?;
    let range_part = range_part.trim();
    let total_part = total_part.trim();
    if range_part == "*" {
        return None;
    }
    let total = if total_part == "*" {
        None
    } else {
        Some(total_part.parse::<u64>().ok()?)
    };
    let (start_str, end_str) = range_part.split_once('-')?;
    let start = start_str.trim().parse::<u64>().ok()?;
    let end = end_str.trim().parse::<u64>().ok()?;
    if start > end {
        return None;
    }
    if let Some(t) = total {
        if t == 0 || end >= t {
            return None;
        }
    }
    Some(ContentRange { start, end, total })
}

/// Extracts the total size from a `Content-Range: bytes */N` header.
pub fn parse_content_range_unsatisfied_total(headers: &HeaderMap) -> Option<u64> {
    let raw = headers.get(CONTENT_RANGE)?.to_str().ok()?.trim();
    let spec = if raw.get(..6).is_some_and(|p| p.eq_ignore_ascii_case("bytes ")) {
        raw[6..].trim()
    } else {
        raw
    };
    let (range_part, total_part) = spec.split_once('/')?;
    if range_part.trim() != "*" {
        return None;
    }
    let total_part = total_part.trim();
    if total_part == "*" {
        None
    } else {
        total_part.parse::<u64>().ok()
    }
}

pub fn parse_content_range(headers: &HeaderMap) -> Option<ContentRange> {
    let val = headers.get(CONTENT_RANGE)?.to_str().ok()?;
    parse_content_range_value(val)
}

/// Validates a ranged download response against expected offset, total length,
/// strong ETag, and whole-file MD5 checksum.
///
/// When `bounded_request` is `true` (e.g. `Range: bytes=0-N`), `200 OK` is strictly rejected
/// even if `requested_start == 0` so servers ignoring bounded ranges never corrupt segments.
#[allow(clippy::too_many_arguments)]
pub fn validate_partial_response_bounded(
    status: u16,
    headers: &HeaderMap,
    requested_start: u64,
    bounded_request: bool,
    expected_total: Option<u64>,
    expected_strong_etag: Option<&str>,
    expected_whole_md5: Option<&str>,
    allow_mirror_etag_diff: bool,
) -> Result<PartialCheck, EngineError> {
    if status == 200 {
        if requested_start > 0 || bounded_request {
            return Err(EngineError::Message(
                "Sunucu Range isteğini yok saydı".into(),
            ));
        }
        let resp_md5 = extract_whole_file_md5(headers);
        if let (Some(exp), Some(got)) = (expected_whole_md5, resp_md5.as_deref()) {
            if exp != got {
                return Err(EngineError::Message(
                    "Dosya içeriği değişti (MD5 uyuşmazlığı)".into(),
                ));
            }
        }
        let resp_strong = headers
            .get(ETAG)
            .and_then(|v| v.to_str().ok())
            .and_then(extract_strong_etag);
        let etag_mismatch = match (expected_strong_etag, resp_strong.as_deref()) {
            (Some(exp), Some(got)) if exp != got => {
                if !allow_mirror_etag_diff {
                    return Err(EngineError::Message(
                        "Dosya içeriği değişti (ETag uyuşmazlığı)".into(),
                    ));
                }
                true
            }
            _ => false,
        };
        return Ok(PartialCheck {
            range: None,
            is_full_body: true,
            is_short_continuation: false,
            etag_mismatch,
        });
    }

    if status != 206 {
        return Err(EngineError::Message(format!("HTTP {status}")));
    }

    let cr = parse_content_range(headers).ok_or_else(|| {
        EngineError::Message("Geçersiz veya eksik Content-Range başlığı".into())
    })?;
    if cr.start != requested_start {
        return Err(EngineError::Message(format!(
            "Content-Range başlangıç offset'i uyuşmuyor (beklenen {requested_start}, gelen {})",
            cr.start
        )));
    }
    if let (Some(exp), Some(got)) = (expected_total, cr.total) {
        if exp != got {
            return Err(EngineError::Message(format!(
                "Dosya boyutu uyuşmuyor (beklenen {exp}, gelen {got})"
            )));
        }
    }
    let resp_md5 = extract_whole_file_md5(headers);
    if let (Some(exp), Some(got)) = (expected_whole_md5, resp_md5.as_deref()) {
        if exp != got {
            return Err(EngineError::Message(
                "Dosya içeriği değişti (MD5 uyuşmazlığı)".into(),
            ));
        }
    }
    let resp_strong = headers
        .get(ETAG)
        .and_then(|v| v.to_str().ok())
        .and_then(extract_strong_etag);
    let etag_mismatch = match (expected_strong_etag, resp_strong.as_deref()) {
        (Some(exp), Some(got)) if exp != got => {
            if !allow_mirror_etag_diff {
                return Err(EngineError::Message(
                    "Dosya içeriği değişti (ETag uyuşmazlığı)".into(),
                ));
            }
            true
        }
        _ => false,
    };
    let is_short_continuation = expected_total
        .or(cr.total)
        .is_some_and(|tot| tot > 0 && cr.end + 1 < tot);

    Ok(PartialCheck {
        range: Some(cr),
        is_full_body: false,
        is_short_continuation,
        etag_mismatch,
    })
}

pub fn validate_partial_response(
    status: u16,
    headers: &HeaderMap,
    requested_start: u64,
    expected_total: Option<u64>,
    expected_strong_etag: Option<&str>,
    expected_whole_md5: Option<&str>,
    allow_mirror_etag_diff: bool,
) -> Result<PartialCheck, EngineError> {
    validate_partial_response_bounded(
        status,
        headers,
        requested_start,
        false,
        expected_total,
        expected_strong_etag,
        expected_whole_md5,
        allow_mirror_etag_diff,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_content_range_edge_cases() {
        assert_eq!(
            parse_content_range_value("bytes 0-99/100"),
            Some(ContentRange {
                start: 0,
                end: 99,
                total: Some(100)
            })
        );
        assert_eq!(
            parse_content_range_value("BYTES 0-5/*"),
            Some(ContentRange {
                start: 0,
                end: 5,
                total: None
            })
        );
        assert_eq!(parse_content_range_value("0-5/*"), Some(ContentRange { start: 0, end: 5, total: None }));
        assert_eq!(parse_content_range_value("bytes */0"), None);
        assert_eq!(parse_content_range_value("bytes 10-5/100"), None);
        assert_eq!(parse_content_range_value("bytes 0-100/100"), None);
        assert_eq!(parse_content_range_value("bytes 0-999999999999999999999999999999/*"), None);

        let mut h = HeaderMap::new();
        h.insert(CONTENT_RANGE, HeaderValue::from_static("bytes */0"));
        assert_eq!(parse_content_range_unsatisfied_total(&h), Some(0));
    }

    #[test]
    fn extracts_strong_etag_and_whole_file_md5() {
        assert_eq!(extract_strong_etag("\"abc123\""), Some("\"abc123\"".into()));
        assert_eq!(extract_strong_etag("W/\"abc123\""), None);
        assert_eq!(extract_strong_etag("unquoted"), None);

        let mut h = HeaderMap::new();
        h.insert("x-goog-hash", HeaderValue::from_static("crc32c=aaaa, md5=1B2M2Y8AsgTpgAmY7PhCfg=="));
        assert_eq!(
            extract_whole_file_md5(&h),
            Some("d41d8cd98f00b204e9800998ecf8427e".into())
        );

        h.insert("x-ms-blob-content-md5", HeaderValue::from_static("XrY7u+Ae7tCTyyK7j1rNww=="));
        assert_eq!(
            extract_whole_file_md5(&h),
            Some("5eb63bbbe01eeed093cb22bb8f5acdc3".into())
        );
    }

    #[test]
    fn detects_web_page_and_compression() {
        let mut h = HeaderMap::new();
        h.insert(CONTENT_TYPE, HeaderValue::from_static("text/html; charset=utf-8"));
        h.insert(CONTENT_LENGTH, HeaderValue::from_static("4096"));
        let res = from_headers("https://example.com/dl", &h, None, true);
        assert!(res.is_web_page);

        h.insert(CONTENT_ENCODING, HeaderValue::from_static("gzip"));
        let res_gz = from_headers("https://example.com/dl", &h, None, true);
        assert!(res_gz.size.is_none());
    }

    #[test]
    fn validates_partial_responses() {
        let mut h = HeaderMap::new();
        h.insert(CONTENT_RANGE, HeaderValue::from_static("bytes 100-199/1000"));
        h.insert(ETAG, HeaderValue::from_static("\"v1\""));
        let ok = validate_partial_response(
            206,
            &h,
            100,
            Some(1000),
            Some("\"v1\""),
            None,
            false,
        )
        .unwrap();
        assert!(ok.is_short_continuation);
        assert!(!ok.etag_mismatch);

        // Wrong start offset rejected.
        assert!(validate_partial_response(206, &h, 0, Some(1000), None, None, false).is_err());
        // Strong ETag mismatch rejected unless mirror override allowed.
        assert!(validate_partial_response(206, &h, 100, Some(1000), Some("\"v2\""), None, false).is_err());
        let mirror = validate_partial_response(206, &h, 100, Some(1000), Some("\"v2\""), None, true).unwrap();
        assert!(mirror.etag_mismatch);
        // 200 on non-zero start rejected.
        assert!(validate_partial_response(200, &HeaderMap::new(), 100, Some(1000), None, None, false).is_err());
    }
}
