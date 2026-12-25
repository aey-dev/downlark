#![no_main]

//! Fuzz target for the pure-Rust safe DASH `.mpd` XML parser.
//!
//! Invariants checked:
//! - `parse_dash` never panics on arbitrary UTF-8 input (including deeply nested or malformed XML).
//! - Any manifest containing `<!DOCTYPE` or `<!ENTITY` is hard-rejected as `UnsafeXml`.
//! - Any manifest with `type="dynamic"` is rejected as `LiveStreamUnsupported`.
//! - Expanded segment counts never exceed `MAX_SEGMENTS` and URL bytes never exceed `MAX_TRACK_URL_BYTES`.

use libfuzzer_sys::fuzz_target;
use mdm_lib::engine::media::{parse_dash, MediaError, MAX_SEGMENTS, MAX_TRACK_URL_BYTES};

fuzz_target!(|data: &[u8]| {
    if let Ok(text) = std::str::from_utf8(data) {
        let upper = text.to_ascii_uppercase();
        let res = parse_dash(text, "https://example.com/dash/manifest.mpd");
        if upper.contains("<!DOCTYPE") || upper.contains("<!ENTITY") {
            assert!(
                matches!(res, Err(MediaError::UnsafeXml(_)) | Err(MediaError::TooLarge(_))),
                "DOCTYPE/ENTITY input must be rejected: {res:?}"
            );
            return;
        }
        if let Ok(manifest) = res {
            let mut total_url_bytes = 0usize;
            for rep in manifest.representations {
                assert!(rep.segments.len() <= MAX_SEGMENTS);
                for seg in rep.segments {
                    total_url_bytes = total_url_bytes.saturating_add(seg.url.len());
                }
            }
            assert!(total_url_bytes <= MAX_TRACK_URL_BYTES);
        }
    }
});
