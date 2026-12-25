use std::collections::HashMap;
use std::io::Cursor;

use mdm_lib::engine::filename::sanitize_filename;
use mdm_lib::engine::media::{parse_dash, parse_hls, MAX_SEGMENTS, MAX_TRACK_URL_BYTES};
use mdm_lib::engine::persist::SegmentRecord;
use mdm_lib::engine::probe::{filename_from_disposition, parse_content_range_value};
use mdm_lib::engine::segment::{Assignment, SegmentPlan, SegmentTable};
use mdm_proto::{parse_request, read_frame_sync, MAX_IPC_FRAME};

fn is_windows_reserved_name(name: &str) -> bool {
    let base = name
        .split_once('.')
        .map(|(stem, _)| stem)
        .unwrap_or(name)
        .trim_end_matches([' ', '.']);
    let upper = base.to_ascii_uppercase();
    if matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL") {
        return true;
    }
    if upper.len() == 4 {
        let b = upper.as_bytes();
        if (b.starts_with(b"COM") || b.starts_with(b"LPT")) && b[3].is_ascii_digit() {
            return true;
        }
    }
    false
}

fn is_bidi(ch: char) -> bool {
    matches!(
        ch,
        '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
    )
}

fn rand_string(rng: &mut fastrand::Rng, max_len: usize) -> String {
    const ALPHABET: &[char] = &[
        'a', 'z', '0', '9', '.', ' ', '_', '-', '/', '\\', ':', '*', '?', '"', '<', '>', '|', ';',
        '+', '=', '%', '\0', '\n', '\r', '\t', 'ç', 'ğ', 'ö', 'ş', 'ü', 'İ', '\u{202E}', '\u{2066}',
        '\u{200F}', '😀',
    ];
    let len = rng.usize(0..=max_len);
    (0..len)
        .map(|_| ALPHABET[rng.usize(0..ALPHABET.len())])
        .collect()
}

#[test]
fn sanitize_filename_invariants_2500() {
    let mut rng = fastrand::Rng::with_seed(0x5A17_F00D);
    let edge_cases = [
        "",
        ".",
        "..",
        "...",
        "CON",
        "CON.txt",
        "aux.tar.gz",
        "LPT9.zip",
        "C:evil.exe",
        "../../etc/passwd",
        "a\\b\\c.bin",
        "name\u{202E}gpj.exe",
        "trailing. . ",
    ];

    for (i, sample) in edge_cases
        .iter()
        .map(|s| s.to_string())
        .chain((0..2500).map(|_| rand_string(&mut rng, 280)))
        .enumerate()
    {
        let got = sanitize_filename(&sample);
        assert!(!got.is_empty(), "iter {i}: empty output for {sample:?}");
        assert!(
            got.len() <= 200,
            "iter {i}: UTF-8 byte len {} > 200 for {got:?}",
            got.len()
        );
        assert!(
            got.encode_utf16().count() <= 200,
            "iter {i}: UTF-16 unit len > 200 for {got:?}"
        );
        assert_ne!(got, ".", "iter {i}: returned '.'");
        assert_ne!(got, "..", "iter {i}: returned '..'");
        assert!(
            !got.ends_with('.') && !got.ends_with(' '),
            "iter {i}: trailing dot/space in {got:?}"
        );
        assert!(
            !got.chars().any(|c| matches!(c, '/' | '\\' | '<' | '>' | ':' | '"' | '|' | '?' | '*')),
            "iter {i}: forbidden char in {got:?}"
        );
        assert!(
            !got.chars().any(|c| c.is_control() || is_bidi(c)),
            "iter {i}: control or bidi char in {got:?}"
        );
        assert!(
            !is_windows_reserved_name(&got),
            "iter {i}: reserved Windows device name {got:?} (from {sample:?})"
        );
        let bytes = got.as_bytes();
        assert!(
            !(bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'),
            "iter {i}: drive-relative prefix leaked in {got:?}"
        );
    }
}

#[test]
fn content_range_and_disposition_fuzz_2500() {
    let mut rng = fastrand::Rng::with_seed(0xC0DE_1234);
    for _ in 0..2500 {
        let mode = rng.usize(0..5);
        let range_str = match mode {
            0 => format!(
                "bytes {}-{}/{}",
                rng.u64(0..10_000),
                rng.u64(0..10_000),
                rng.u64(0..10_000)
            ),
            1 => format!("bytes {}-{}/*", rng.u64(0..10_000), rng.u64(0..10_000)),
            2 => format!("bytes */{}", rng.u64(0..10_000)),
            _ => rand_string(&mut rng, 64),
        };
        if let Some(cr) = parse_content_range_value(&range_str) {
            assert!(
                cr.start <= cr.end,
                "invalid range start > end for {range_str:?}: {cr:?}"
            );
            if let Some(total) = cr.total {
                assert!(
                    cr.end < total,
                    "invalid range end >= total for {range_str:?}: {cr:?}"
                );
            }
        }

        let disp = match rng.usize(0..3) {
            0 => format!("attachment; filename=\"{}\"", rand_string(&mut rng, 80)),
            1 => format!("attachment; filename*=UTF-8''{}", rand_string(&mut rng, 80)),
            _ => rand_string(&mut rng, 100),
        };
        let _ = filename_from_disposition(&disp);
    }
}

#[test]
fn proto_framing_and_parse_request_fuzz_2500() {
    let mut rng = fastrand::Rng::with_seed(0xB007_CAFE);

    // Explicitly reject 0 and > MAX_IPC_FRAME (including u32::MAX) without OOM.
    for len in [0u32, (MAX_IPC_FRAME as u32) + 1, u32::MAX] {
        let mut cursor = Cursor::new(len.to_le_bytes());
        assert!(read_frame_sync(&mut cursor, MAX_IPC_FRAME).is_err());
    }

    for _ in 0..2500 {
        let len = rng.usize(0..=128);
        let buf: Vec<u8> = (0..len).map(|_| rng.u8(..)).collect();
        let _ = parse_request(&buf);

        // Random frame header over tiny backing slice never panics or OOMs.
        let hdr = match rng.usize(0..4) {
            0 => 0u32,
            1 => (MAX_IPC_FRAME as u32).saturating_add(rng.u32(1..1024)),
            2 => u32::MAX,
            _ => rng.u32(1..64),
        };
        let mut framed = hdr.to_le_bytes().to_vec();
        framed.extend_from_slice(&buf);
        let mut cursor = Cursor::new(framed);
        let _ = read_frame_sync(&mut cursor, MAX_IPC_FRAME);
    }
}

#[test]
fn media_parsers_fuzz_and_limits_2500() {
    let mut rng = fastrand::Rng::with_seed(0xFEED_FACE);

    // XXE / DTD rejection.
    assert!(parse_dash(
        r#"<?xml version="1.0"?><!DOCTYPE foo [<!ENTITY xxe "boom">]><MPD></MPD>"#,
        "https://cdn.example.com/v.mpd"
    )
    .is_err());
    assert!(parse_dash(
        r#"<MPD><Period><!ENTITY bomb "lol"></Period></MPD>"#,
        "https://cdn.example.com/v.mpd"
    )
    .is_err());

    // Segment count cap enforcement.
    let mut huge_hls = String::from("#EXTM3U\n#EXT-X-TARGETDURATION:1\n");
    for i in 0..=MAX_SEGMENTS {
        huge_hls.push_str("#EXTINF:1,\n");
        huge_hls.push_str(&format!("{i}.ts\n"));
    }
    assert!(parse_hls(&huge_hls, "https://cdn.example.com/live.m3u8").is_err());

    // Verify URL byte limit constant is enforced (> MAX_TRACK_URL_BYTES rejected).
    let long_seg = format!("s_{}.ts", "a".repeat(1024));
    let repeats = (MAX_TRACK_URL_BYTES / long_seg.len()) + 2;
    let mut huge_url_hls = String::from("#EXTM3U\n#EXT-X-TARGETDURATION:1\n");
    for _ in 0..repeats.min(MAX_SEGMENTS) {
        huge_url_hls.push_str("#EXTINF:1,\n");
        huge_url_hls.push_str(&long_seg);
        huge_url_hls.push('\n');
    }
    // Either exceeds MAX_MANIFEST_BYTES or MAX_TRACK_URL_BYTES; either way must return Err.
    assert!(parse_hls(&huge_url_hls, "https://cdn.example.com/live.m3u8").is_err());

    for _ in 0..2500 {
        let choice = rng.usize(0..3);
        let body = match choice {
            0 => format!("#EXTM3U\n#EXTINF:2,\n{}\n", rand_string(&mut rng, 80)),
            1 => format!("<MPD><Period>{}</Period></MPD>", rand_string(&mut rng, 80)),
            _ => rand_string(&mut rng, 120),
        };
        let _ = parse_hls(&body, "https://cdn.example.com/master.m3u8");
        let _ = parse_dash(&body, "https://cdn.example.com/manifest.mpd");
    }
}

#[test]
fn segment_table_randomized_model_3000_steps() {
    let mut rng = fastrand::Rng::with_seed(0xD00D_BEEF);
    let total_size = 32 * 1024 * 1024u64;
    let plans = SegmentPlan::split(total_size, 4, true);
    let records: Vec<SegmentRecord> = plans
        .into_iter()
        .map(|p| SegmentRecord {
            download_id: "inv-1".into(),
            idx: p.index,
            start_byte: p.start,
            end_byte: p.end,
            downloaded: 0,
        })
        .collect();

    let table = SegmentTable::from_records(total_size, &records);
    let mut active: Vec<(u32, u32, u64, u64, bool)> = Vec::new(); // (worker, seg_idx, pos, end, is_racer)

    for step in 0..3000 {
        let op = rng.usize(0..6);
        match op {
            0 => {
                let worker = rng.u32(1..=10);
                if active.iter().any(|(w, ..)| *w == worker) {
                    continue;
                }
                let allow_split = rng.bool();
                let allow_race = rng.bool();
                let speed_limited = rng.bool();
                if let Some(assign) = table.acquire(worker, allow_split, allow_race, 512_000.0, speed_limited) {
                    match assign {
                        Assignment::Owned {
                            seg_idx, pos, end, ..
                        } => active.push((worker, seg_idx, pos, end, false)),
                        Assignment::TailRacer { seg_idx, pos, end } => {
                            active.push((worker, seg_idx, pos, end, true))
                        }
                    }
                }
            }
            1 => {
                if !active.is_empty() {
                    let i = rng.usize(0..active.len());
                    let (worker, seg_idx, _, _, _) = active[i];
                    let _ = table.extend_safe_zone(seg_idx, worker);
                }
            }
            2 => {
                if !active.is_empty() {
                    let i = rng.usize(0..active.len());
                    let (worker, seg_idx, pos, end, is_racer) = active[i];
                    let delta = rng.u64(1..=1_500_000);
                    let new_pos = pos.saturating_add(delta).min(end.saturating_add(1));
                    let _ = table.advance_pos(seg_idx, worker, new_pos, is_racer);
                    active[i].2 = new_pos;
                    if new_pos > end {
                        active.remove(i);
                    }
                }
            }
            3 => {
                if !active.is_empty() {
                    let i = rng.usize(0..active.len());
                    let (worker, seg_idx, _, _, is_racer) = active[i];
                    if !is_racer {
                        let _ = table.take_over_neighbor(seg_idx, worker, None);
                    }
                }
            }
            4 => {
                let snap = table.snapshot_records("inv-1");
                let mut durable = HashMap::new();
                for rec in &snap {
                    let boost = rng.u64(0..=512 * 1024);
                    durable.insert(rec.idx, rec.start_byte.saturating_add(rec.downloaded).saturating_add(boost));
                }
                table.mark_durable(&durable);
            }
            _ => {
                if !active.is_empty() {
                    let i = rng.usize(0..active.len());
                    let (worker, seg_idx, _, _, _) = active.remove(i);
                    table.release(seg_idx, worker);
                }
            }
        }
        table
            .check_invariants(total_size)
            .unwrap_or_else(|e| panic!("invariant failed at step {step}: {e}"));
    }
}
