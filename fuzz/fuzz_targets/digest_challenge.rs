#![no_main]

use libfuzzer_sys::fuzz_target;
use mdm_lib::engine::auth::DigestChallenge;

fuzz_target!(|data: &[u8]| {
    if let Ok(text) = std::str::from_utf8(data) {
        if let Some(ch) = DigestChallenge::parse(text) {
            let _ = ch.build_header("user", "pass", "GET", "/file.bin", 1, Some("cnonce"));
        }
    }
});
