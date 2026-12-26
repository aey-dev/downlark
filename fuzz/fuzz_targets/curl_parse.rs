#![no_main]

use libfuzzer_sys::fuzz_target;
use mdm_lib::engine::batch::parse_curl;

fuzz_target!(|data: &[u8]| {
    if let Ok(text) = std::str::from_utf8(data) {
        let _ = parse_curl(text);
    }
});
