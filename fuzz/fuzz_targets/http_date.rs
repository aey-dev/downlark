#![no_main]

use libfuzzer_sys::fuzz_target;
use mdm_lib::engine::writer::parse_http_date;

fuzz_target!(|data: &[u8]| {
    if let Ok(text) = std::str::from_utf8(data) {
        let _ = parse_http_date(text);
    }
});
