#![no_main]

use libfuzzer_sys::fuzz_target;
use mdm_lib::engine::batch::expand_wildcard;

fuzz_target!(|data: &[u8]| {
    if let Ok(text) = std::str::from_utf8(data) {
        if let Ok(expanded) = expand_wildcard(text, 64) {
            assert!(expanded.len() <= 64);
        }
    }
});
