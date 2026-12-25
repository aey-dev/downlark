#![no_main]

//! Fuzz target for HTTP `Content-Range` header parsing.
//!
//! Invariants checked:
//! - `parse_content_range_value` never panics on arbitrary UTF-8 input.
//! - Whenever `Some(range)` is returned, `range.start <= range.end`.
//! - Whenever `range.total` is `Some(total)`, `range.end < total` and `total > 0`.

use libfuzzer_sys::fuzz_target;
use mdm_lib::engine::probe::parse_content_range_value;

fuzz_target!(|data: &[u8]| {
    if let Ok(text) = std::str::from_utf8(data) {
        if let Some(range) = parse_content_range_value(text) {
            assert!(
                range.start <= range.end,
                "invalid Content-Range start > end: {range:?}"
            );
            if let Some(total) = range.total {
                assert!(total > 0, "total must be positive for satisfied range: {range:?}");
                assert!(
                    range.end < total,
                    "Content-Range end must be < total: {range:?}"
                );
            }
        }
    }
});
