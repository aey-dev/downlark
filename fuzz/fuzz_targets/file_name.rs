#![no_main]

//! Fuzz target for filename sanitization and `Content-Disposition` parsing.
//!
//! Invariants checked:
//! - `sanitize_filename` never panics on arbitrary UTF-8 input.
//! - Output is never empty, `.`, or `..`.
//! - Output contains no path separators (`/`, `\`), reserved characters (`<>:"|?*`),
//!   ASCII control characters, or Unicode BiDi override characters.
//! - Output never exceeds 200 UTF-8 bytes or 200 UTF-16 code units.
//! - Output stem never equals a reserved Windows device name (`CON`, `PRN`, `AUX`, `NUL`, `COM0..9`, `LPT0..9`).
//! - `filename_from_disposition` never panics and yields safe filenames when present.

use libfuzzer_sys::fuzz_target;
use mdm_lib::engine::filename::{filename_from_disposition, sanitize_filename};

fn assert_safe_filename(name: &str) {
    assert!(!name.is_empty(), "sanitized filename must not be empty");
    assert!(name != "." && name != "..", "sanitized filename must not be dot entry");
    assert!(name.len() <= 200, "sanitized filename exceeded 200 UTF-8 bytes: {}", name.len());
    assert!(
        name.encode_utf16().count() <= 200,
        "sanitized filename exceeded 200 UTF-16 units"
    );
    for ch in name.chars() {
        assert!(
            !matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'),
            "forbidden filename char {ch:?} in {name:?}"
        );
        assert!(!ch.is_control(), "control char in {name:?}");
        assert!(
            !matches!(ch, '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'),
            "BiDi char in {name:?}"
        );
    }
    let stem = name.split_once('.').map(|(s, _)| s).unwrap_or(name).to_ascii_uppercase();
    assert!(
        !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL"),
        "reserved DOS device stem {stem:?}"
    );
    if stem.len() == 4 {
        let b = stem.as_bytes();
        assert!(
            !((b.starts_with(b"COM") || b.starts_with(b"LPT")) && b[3].is_ascii_digit()),
            "reserved DOS port stem {stem:?}"
        );
    }
}

fuzz_target!(|data: &[u8]| {
    if let Ok(text) = std::str::from_utf8(data) {
        let sanitized = sanitize_filename(text);
        assert_safe_filename(&sanitized);
        if let Some(disp) = filename_from_disposition(text) {
            assert_safe_filename(&disp);
        }
    }
});
