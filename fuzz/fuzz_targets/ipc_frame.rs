#![no_main]

//! Fuzz target for native-messaging / named-pipe IPC framing and JSON request parsing.
//!
//! Invariants checked:
//! - `read_frame_sync` never panics and never returns payloads larger than `MAX_IPC_FRAME`
//!   or empty payloads (guards against H-6 unbounded length-prefix OOM).
//! - `parse_request` never panics on arbitrary bytes, including legacy untagged captures.

use libfuzzer_sys::fuzz_target;
use mdm_proto::{parse_request, read_frame_sync, MAX_IPC_FRAME};
use std::io::Cursor;

fuzz_target!(|data: &[u8]| {
    let mut cursor = Cursor::new(data);
    if let Ok(frame) = read_frame_sync(&mut cursor, MAX_IPC_FRAME) {
        assert!(!frame.is_empty(), "read_frame_sync must reject 0-length frames");
        assert!(
            frame.len() <= MAX_IPC_FRAME,
            "read_frame_sync exceeded MAX_IPC_FRAME: {}",
            frame.len()
        );
        let _ = parse_request(&frame);
    }
    let _ = parse_request(data);
});
