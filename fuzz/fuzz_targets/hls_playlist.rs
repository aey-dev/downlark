#![no_main]

//! Fuzz target for the pure-Rust HLS `.m3u8` parser and WebVTT-to-SRT converter.
//!
//! Invariants checked:
//! - `parse_hls` never panics on arbitrary UTF-8 input.
//! - Returned media playlist segment counts never exceed `MAX_SEGMENTS`.
//! - Total segment URL bytes never exceed `MAX_TRACK_URL_BYTES`.
//! - `webvtt_to_srt` never panics and always emits a UTF-8 BOM (`EF BB BF`) prefix.

use libfuzzer_sys::fuzz_target;
use mdm_lib::engine::media::{
    parse_hls, webvtt_to_srt, HlsPlaylist, MAX_SEGMENTS, MAX_TRACK_URL_BYTES,
};

fuzz_target!(|data: &[u8]| {
    if let Ok(text) = std::str::from_utf8(data) {
        if let Ok(HlsPlaylist::Media { segments, .. }) =
            parse_hls(text, "https://example.com/live/master.m3u8?token=abc")
        {
            assert!(segments.len() <= MAX_SEGMENTS);
            let total_url_bytes: usize = segments.iter().map(|s| s.url.len()).sum();
            assert!(total_url_bytes <= MAX_TRACK_URL_BYTES);
        }

        let srt = webvtt_to_srt(text, 0.0);
        assert!(srt.starts_with(&[0xEF, 0xBB, 0xBF]), "SRT output must start with UTF-8 BOM");
    }
});
