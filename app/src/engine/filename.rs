use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Component, Path, PathBuf};

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;

const MAX_FILENAME_UTF8_BYTES: usize = 200;
const MAX_FILENAME_UTF16_UNITS: usize = 200;
const MAX_EXT_BYTES: usize = 16;
const MAX_EXT_UTF16_UNITS: usize = 16;
const UNIQUE_CLAIM_ATTEMPTS: usize = 64;
const LONG_PATH_THRESHOLD: usize = 240;

const COMPOUND_EXTENSIONS: &[&str] = &[
    ".tar.gz",
    ".tar.bz2",
    ".tar.xz",
    ".tar.zst",
    ".tar.7z",
];

const SCRIPT_EXTENSIONS: &[&str] = &[
    "php", "phtml", "asp", "aspx", "jsp", "jspx", "cgi", "pl", "do", "action", "cfm", "py",
];

/// Returns true for Unicode bidirectional formatting/override characters
/// that can spoof displayed file extensions.
fn is_bidi_control(ch: char) -> bool {
    matches!(
        ch,
        '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
    )
}

/// Checks whether a filename stem refers to a reserved Windows DOS device name
/// (`CON`, `PRN`, `AUX`, `NUL`, `COM0`..`COM9`, `LPT0`..`LPT9`), ignoring
/// anything after the first dot and trailing whitespace/dots.
fn is_windows_reserved(name: &str) -> bool {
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
        let bytes = upper.as_bytes();
        if (bytes.starts_with(b"COM") || bytes.starts_with(b"LPT")) && bytes[3].is_ascii_digit() {
            return true;
        }
    }
    false
}

/// Splits a filename into `(stem, Some(".ext"))` preserving compound archive
/// extensions (`.tar.gz`, `.tar.bz2`, `.tar.xz`, `.tar.zst`, `.tar.7z`).
/// Leading-dot dotfiles with no further extension return `(name, None)`.
pub fn split_compound_ext(name: &str) -> (&str, Option<&str>) {
    let lower = name.to_ascii_lowercase();
    for compound in COMPOUND_EXTENSIONS {
        if lower.ends_with(compound) && name.len() > compound.len() {
            let split = name.len() - compound.len();
            if name.is_char_boundary(split) {
                return (&name[..split], Some(&name[split..]));
            }
        }
    }
    if let Some(dot) = name.rfind('.') {
        if dot > 0 && dot + 1 < name.len() {
            return (&name[..dot], Some(&name[dot..]));
        }
    }
    (name, None)
}

/// Sanitizes an untrusted filename for safe local storage on Windows and POSIX.
pub fn sanitize_filename(name: &str) -> String {
    // Strip any directory components using the last '/' or '\'.
    let mut base = name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(name);

    // Strip Windows drive-relative prefixes such as `C:foo.txt` or `C:`.
    let bytes = base.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        base = &base[2..];
    }

    let mut cleaned = String::with_capacity(base.len());
    for ch in base.chars() {
        if is_bidi_control(ch) {
            continue;
        }
        match ch {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => cleaned.push('_'),
            c if c.is_control() => cleaned.push('_'),
            c => cleaned.push(c),
        }
    }

    let mut out = cleaned
        .trim()
        .trim_end_matches(['.', ' '])
        .to_string();
    if out.is_empty() || out == "." || out == ".." {
        return "download.bin".into();
    }

    if is_windows_reserved(&out) {
        out.insert(0, '_');
    }

    out = clamp_filename(&out);

    let out = out
        .trim()
        .trim_end_matches(['.', ' '])
        .to_string();
    if out.is_empty() || out == "." || out == ".." {
        return "download.bin".into();
    }
    if is_windows_reserved(&out) {
        let mut prefixed = String::with_capacity(out.len() + 1);
        prefixed.push('_');
        prefixed.push_str(&out);
        clamp_filename(&prefixed)
    } else {
        out
    }
}

fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

fn truncate_to_limits(s: &str, max_bytes: usize, max_utf16: usize) -> &str {
    let mut bytes = 0usize;
    let mut units = 0usize;
    let mut end = 0usize;
    for ch in s.chars() {
        let next_bytes = bytes + ch.len_utf8();
        let next_units = units + ch.len_utf16();
        if next_bytes > max_bytes || next_units > max_utf16 {
            break;
        }
        bytes = next_bytes;
        units = next_units;
        end += ch.len_utf8();
    }
    &s[..end]
}

fn clamp_filename(name: &str) -> String {
    if name.len() <= MAX_FILENAME_UTF8_BYTES && utf16_len(name) <= MAX_FILENAME_UTF16_UNITS {
        return name.to_string();
    }
    let (stem, ext) = split_compound_ext(name);
    let kept_ext = match ext {
        Some(e) if e.len() <= MAX_EXT_BYTES && utf16_len(e) <= MAX_EXT_UTF16_UNITS => e,
        _ => "",
    };
    if kept_ext.is_empty() {
        return truncate_to_limits(name, MAX_FILENAME_UTF8_BYTES, MAX_FILENAME_UTF16_UNITS)
            .trim_end_matches([' ', '.'])
            .to_string();
    }
    let max_stem_bytes = MAX_FILENAME_UTF8_BYTES.saturating_sub(kept_ext.len());
    let max_stem_units = MAX_FILENAME_UTF16_UNITS.saturating_sub(utf16_len(kept_ext));
    let trunc_stem = truncate_to_limits(stem, max_stem_bytes, max_stem_units)
        .trim_end_matches([' ', '.']);
    if trunc_stem.is_empty() {
        let mut fallback = String::from("download");
        fallback.push_str(kept_ext);
        fallback
    } else {
        let mut combined = String::with_capacity(trunc_stem.len() + kept_ext.len());
        combined.push_str(trunc_stem);
        combined.push_str(kept_ext);
        combined
    }
}

/// Repairs Latin-1 mojibake (UTF-8 bytes mistakenly interpreted as ISO-8859-1)
/// only when every char fits in `0x00..=0xFF`, the raw byte stream is valid
/// UTF-8, and it actually contains multi-byte UTF-8 sequences.
/// Leaves genuine Latin-1 text like `"café"` untouched.
pub fn repair_mojibake(s: &str) -> String {
    let mut has_high = false;
    let mut raw = Vec::with_capacity(s.len());
    for ch in s.chars() {
        let cp = ch as u32;
        if cp > 0xFF {
            return s.to_string();
        }
        if cp >= 0x80 {
            has_high = true;
        }
        raw.push(cp as u8);
    }
    if !has_high {
        return s.to_string();
    }
    match String::from_utf8(raw) {
        Ok(decoded) if decoded != s => decoded,
        _ => s.to_string(),
    }
}

/// Decodes raw HTTP header bytes preferring UTF-8, repairing double-decoded
/// Latin-1 mojibake, and recognizing Turkish `windows-1254` / `iso-8859-9`
/// bytes before falling back to ISO-8859-1.
pub fn header_text(val: &[u8]) -> String {
    match std::str::from_utf8(val) {
        Ok(s) => repair_mojibake(s),
        Err(_) => {
            if looks_like_windows_1254(val) {
                decode_windows_1254(val)
            } else {
                let latin1: String = val.iter().map(|&b| b as char).collect();
                repair_mojibake(&latin1)
            }
        }
    }
}

fn looks_like_windows_1254(bytes: &[u8]) -> bool {
    bytes
        .iter()
        .any(|&b| matches!(b, 0x80..=0x9F | 0xD0 | 0xDD | 0xDE | 0xF0 | 0xFD | 0xFE))
}

fn decode_win1252_ctrl(b: u8) -> char {
    match b {
        0x80 => '€',
        0x82 => '‚',
        0x83 => 'ƒ',
        0x84 => '„',
        0x85 => '…',
        0x86 => '†',
        0x87 => '‡',
        0x88 => 'ˆ',
        0x89 => '‰',
        0x8A => 'Š',
        0x8B => '‹',
        0x8C => 'Œ',
        0x8E => 'Ž',
        0x91 => '‘',
        0x92 => '’',
        0x93 => '“',
        0x94 => '”',
        0x95 => '•',
        0x96 => '–',
        0x97 => '—',
        0x98 => '˜',
        0x99 => '™',
        0x9A => 'š',
        0x9B => '›',
        0x9C => 'œ',
        0x9E => 'ž',
        0x9F => 'Ÿ',
        other => other as char,
    }
}

/// Decodes Windows-1252 (Western European) single-byte text.
pub fn decode_windows_1252(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|&b| {
            if matches!(b, 0x80..=0x9F) {
                decode_win1252_ctrl(b)
            } else {
                b as char
            }
        })
        .collect()
}

/// Decodes Windows-1254 / ISO-8859-9 (Turkish) single-byte text.
pub fn decode_windows_1254(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|&b| match b {
            0xD0 => 'Ğ',
            0xDD => 'İ',
            0xDE => 'Ş',
            0xF0 => 'ğ',
            0xFD => 'ı',
            0xFE => 'ş',
            0x80..=0x9F => decode_win1252_ctrl(b),
            other => other as char,
        })
        .collect()
}

/// Repairs RFC 2047 encoded words, Latin-1 mojibake, and stray percent-encoded
/// UTF-8 / Windows-1254 filename sequences (common on ASP.NET / Turkish portals).
pub fn repair_filename_encoding(raw: &str) -> String {
    let decoded = repair_mojibake(&decode_rfc2047(raw.trim()));
    if contains_percent_hex(&decoded) {
        let pct_bytes = percent_decode_bytes_preserve_plus(&decoded);
        let pct_text = match String::from_utf8(pct_bytes) {
            Ok(s) => repair_mojibake(&s),
            Err(err) => {
                let raw_bytes = err.into_bytes();
                if looks_like_windows_1254(&raw_bytes) {
                    decode_windows_1254(&raw_bytes)
                } else {
                    String::from_utf8_lossy(&raw_bytes).into_owned()
                }
            }
        };
        if pct_text != decoded
            && (!pct_text.is_ascii()
                || decoded.contains("%20")
                || decoded.contains("%28")
                || decoded.contains("%29"))
        {
            return pct_text;
        }
    }
    decoded
}

fn contains_percent_hex(s: &str) -> bool {
    let b = s.as_bytes();
    let mut i = 0;
    while i + 2 < b.len() {
        if b[i] == b'%' && hex_val(b[i + 1]).is_some() && hex_val(b[i + 2]).is_some() {
            return true;
        }
        i += 1;
    }
    false
}

/// Percent-decodes `%XX` sequences while preserving literal `+` characters.
/// Prefers UTF-8 and falls back to Turkish `windows-1254` instead of replacing
/// single-byte Turkish characters like `%FD` (`ı`) with U+FFFD.
pub fn percent_decode_preserve_plus(input: &str) -> String {
    let out = percent_decode_bytes_preserve_plus(input);
    match String::from_utf8(out) {
        Ok(s) => repair_mojibake(&s),
        Err(err) => {
            let raw = err.into_bytes();
            if looks_like_windows_1254(&raw) {
                decode_windows_1254(&raw)
            } else {
                String::from_utf8_lossy(&raw).into_owned()
            }
        }
    }
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn decode_charset_bytes(bytes: &[u8], charset: &str) -> String {
    let cs = charset.trim().to_ascii_lowercase();
    match cs.as_str() {
        "windows-1254" | "cp1254" | "iso-8859-9" | "latin5" | "latin-5" | "csisolatin5" => {
            decode_windows_1254(bytes)
        }
        "windows-1252" | "cp1252" => decode_windows_1252(bytes),
        "iso-8859-1" | "latin1" | "latin-1" | "us-ascii" | "ascii" => {
            bytes.iter().map(|&b| b as char).collect()
        }
        _ => match std::str::from_utf8(bytes) {
            Ok(s) => s.to_string(),
            Err(_) if looks_like_windows_1254(bytes) => decode_windows_1254(bytes),
            Err(_) => String::from_utf8_lossy(bytes).into_owned(),
        },
    }
}

/// Decodes RFC 2047 encoded-word tokens (`=?charset?B?...?=` and `=?charset?Q?...?=`).
/// Supports UTF-8 and ISO-8859-1 / ASCII charsets and converts `_` to space in Q mode.
pub fn decode_rfc2047(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    let mut prev_was_encoded = false;

    while let Some(start) = rest.find("=?") {
        let between = &rest[..start];
        // Per RFC 2047 §6.2, ignore linear whitespace between adjacent encoded words.
        if !(prev_was_encoded && between.bytes().all(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))) {
            out.push_str(between);
        }

        let after_prefix = &rest[start + 2..];
        let Some(q1) = after_prefix.find('?') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let charset = &after_prefix[..q1];
        let after_cs = &after_prefix[q1 + 1..];
        let Some(q2) = after_cs.find('?') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let encoding = &after_cs[..q2];
        let after_enc = &after_cs[q2 + 1..];
        let Some(end) = after_enc.find("?=") else {
            out.push_str(&rest[start..]);
            return out;
        };
        let payload = &after_enc[..end];

        let decoded_word = if encoding.eq_ignore_ascii_case("B") {
            BASE64_STANDARD
                .decode(payload.trim().as_bytes())
                .ok()
                .map(|bytes| decode_charset_bytes(&bytes, charset))
        } else if encoding.eq_ignore_ascii_case("Q") {
            let pb = payload.as_bytes();
            let mut buf = Vec::with_capacity(pb.len());
            let mut i = 0;
            while i < pb.len() {
                if pb[i] == b'_' {
                    buf.push(b' ');
                    i += 1;
                } else if pb[i] == b'=' && i + 2 < pb.len() {
                    if let (Some(hi), Some(lo)) = (hex_val(pb[i + 1]), hex_val(pb[i + 2])) {
                        buf.push((hi << 4) | lo);
                        i += 3;
                        continue;
                    }
                    buf.push(pb[i]);
                    i += 1;
                } else {
                    buf.push(pb[i]);
                    i += 1;
                }
            }
            Some(decode_charset_bytes(&buf, charset))
        } else {
            None
        };

        if let Some(word) = decoded_word {
            out.push_str(&word);
            prev_was_encoded = true;
        } else {
            let consumed = start + 2 + q1 + 1 + q2 + 1 + end + 2;
            out.push_str(&rest[start..consumed]);
            prev_was_encoded = false;
        }
        rest = &after_enc[end + 2..];
    }

    out.push_str(rest);
    out
}

/// Quote-aware `Content-Disposition` parameter lexer and filename extractor.
/// Prefers `filename*=` (RFC 5987 / 6266) over `filename=` (RFC 2047 + mojibake repair).
/// Correctly handles quoted semicolons like `filename="a;b.zip"`.
pub fn filename_from_disposition(value: &str) -> Option<String> {
    let mut ext_name: Option<String> = None;
    let mut plain_name: Option<String> = None;

    for (raw_key, raw_val) in parse_disposition_params(value) {
        let key = raw_key.trim().to_ascii_lowercase();
        if key == "filename*" {
            let cleaned = raw_val.trim();
            if let Some(decoded) = decode_rfc5987_value(cleaned) {
                let s = sanitize_filename(&decoded);
                if !s.is_empty() {
                    ext_name = Some(s);
                }
            }
        } else if key == "filename" && plain_name.is_none() {
            let decoded = repair_filename_encoding(raw_val.trim());
            if !decoded.trim().is_empty() {
                plain_name = Some(sanitize_filename(&decoded));
            }
        }
    }

    ext_name.or(plain_name)
}

fn parse_disposition_params(input: &str) -> Vec<(String, String)> {
    let mut params = Vec::new();
    let chars: Vec<char> = input.chars().collect();
    let len = chars.len();
    let mut i = 0;

    // Skip disposition type token up to the first unquoted ';'.
    while i < len && chars[i] != ';' {
        i += 1;
    }
    if i < len {
        i += 1;
    }

    while i < len {
        while i < len && chars[i].is_whitespace() {
            i += 1;
        }
        if i >= len {
            break;
        }

        let key_start = i;
        while i < len && chars[i] != '=' && chars[i] != ';' {
            i += 1;
        }
        let key: String = chars[key_start..i].iter().collect();
        if i >= len || chars[i] == ';' {
            i += 1;
            continue;
        }
        // Skip '='.
        i += 1;
        while i < len && chars[i].is_whitespace() {
            i += 1;
        }

        let val = if i < len && chars[i] == '"' {
            i += 1;
            let mut buf = String::new();
            while i < len {
                match chars[i] {
                    '\\' if i + 1 < len => {
                        i += 1;
                        buf.push(chars[i]);
                        i += 1;
                    }
                    '"' => {
                        i += 1;
                        break;
                    }
                    c => {
                        buf.push(c);
                        i += 1;
                    }
                }
            }
            // Advance to next ';'.
            while i < len && chars[i] != ';' {
                i += 1;
            }
            if i < len {
                i += 1;
            }
            buf
        } else {
            let val_start = i;
            while i < len && chars[i] != ';' {
                i += 1;
            }
            let buf: String = chars[val_start..i].iter().collect();
            if i < len {
                i += 1;
            }
            buf
        };

        if !key.trim().is_empty() {
            params.push((key, val));
        }
    }

    params
}

fn decode_rfc5987_value(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_matches('"');
    let (charset, rest) = trimmed.split_once('\'')?;
    let (_lang, encoded) = rest.split_once('\'')?;
    let decoded = percent_decode_bytes_preserve_plus(encoded);
    let text = decode_charset_bytes(&decoded, charset);
    if text.trim().is_empty() {
        None
    } else {
        Some(text)
    }
}

fn percent_decode_bytes_preserve_plus(input: &str) -> Vec<u8> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

/// Extracts a sanitized filename from a URL, checking `?filename=` first and
/// falling back to the last non-empty path segment (fragment stripped, `+` preserved).
pub fn filename_from_url(url: &str) -> String {
    let Ok(parsed) = url::Url::parse(url) else {
        return "download.bin".into();
    };

    if let Some(query) = parsed.query() {
        for pair in query.split('&') {
            if let Some((k, v)) = pair.split_once('=') {
                if k.eq_ignore_ascii_case("filename") && !v.is_empty() {
                    let decoded = percent_decode_preserve_plus(v);
                    if !decoded.trim().is_empty() {
                        return sanitize_filename(&decoded);
                    }
                }
            }
        }
    }

    if let Some(segs) = parsed.path_segments() {
        if let Some(last) = segs.rev().find(|s| !s.is_empty() && *s != "/") {
            let decoded = percent_decode_preserve_plus(last);
            if !decoded.trim().is_empty() {
                return sanitize_filename(&decoded);
            }
        }
    }

    "download.bin".into()
}

/// Applies a MIME-derived extension to `filename`:
/// - Ignores generic MIME types (`application/octet-stream`, etc.).
/// - Adds the extension when missing or when `filename` has a script extension.
/// - Replaces the extension only when both extensions belong to the same media family.
/// - Preserves mismatched extensions (e.g. `.jar` with `application/zip`).
pub fn apply_mime_extension(filename: &str, content_type: Option<&str>) -> String {
    let Some(ct_raw) = content_type else {
        return filename.to_string();
    };
    let mime = ct_raw
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if mime.is_empty() || is_generic_mime(&mime) {
        return filename.to_string();
    }
    let Some((mapped_ext, mime_family)) = mime_to_ext(&mime) else {
        return filename.to_string();
    };

    let (stem, ext_opt) = split_compound_ext(filename);
    match ext_opt {
        None => clamp_filename(&format!("{stem}.{mapped_ext}")),
        Some(existing) => {
            let existing_clean = existing.trim_start_matches('.').to_ascii_lowercase();
            if existing_clean.is_empty() || SCRIPT_EXTENSIONS.contains(&existing_clean.as_str()) {
                return clamp_filename(&format!("{stem}.{mapped_ext}"));
            }
            if existing_clean == mapped_ext {
                return filename.to_string();
            }
            if let Some(existing_family) = ext_media_family(&existing_clean) {
                if existing_family == mime_family {
                    return clamp_filename(&format!("{stem}.{mapped_ext}"));
                }
            }
            filename.to_string()
        }
    }
}

fn is_generic_mime(mime: &str) -> bool {
    matches!(
        mime,
        "application/octet-stream"
            | "binary/octet-stream"
            | "application/force-download"
            | "force-download"
            | "application/download"
            | "application/x-download"
            | "application/unknown"
            | "application/x-unknown"
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MediaFamily {
    Image,
    Video,
    Audio,
    Document,
    Archive,
}

fn mime_to_ext(mime: &str) -> Option<(&'static str, MediaFamily)> {
    match mime {
        "image/jpeg" | "image/jpg" => Some(("jpg", MediaFamily::Image)),
        "image/png" => Some(("png", MediaFamily::Image)),
        "image/webp" => Some(("webp", MediaFamily::Image)),
        "image/gif" => Some(("gif", MediaFamily::Image)),
        "image/avif" => Some(("avif", MediaFamily::Image)),
        "image/svg+xml" => Some(("svg", MediaFamily::Image)),
        "image/bmp" => Some(("bmp", MediaFamily::Image)),
        "image/tiff" => Some(("tiff", MediaFamily::Image)),
        "image/x-icon" | "image/vnd.microsoft.icon" => Some(("ico", MediaFamily::Image)),
        "video/mp4" => Some(("mp4", MediaFamily::Video)),
        "video/webm" => Some(("webm", MediaFamily::Video)),
        "video/x-matroska" => Some(("mkv", MediaFamily::Video)),
        "video/quicktime" => Some(("mov", MediaFamily::Video)),
        "video/x-msvideo" => Some(("avi", MediaFamily::Video)),
        "video/mp2t" => Some(("ts", MediaFamily::Video)),
        "audio/mpeg" | "audio/mp3" => Some(("mp3", MediaFamily::Audio)),
        "audio/mp4" | "audio/x-m4a" | "audio/aac" => Some(("m4a", MediaFamily::Audio)),
        "audio/ogg" | "application/ogg" => Some(("ogg", MediaFamily::Audio)),
        "audio/flac" => Some(("flac", MediaFamily::Audio)),
        "audio/wav" | "audio/x-wav" => Some(("wav", MediaFamily::Audio)),
        "audio/webm" => Some(("weba", MediaFamily::Audio)),
        "audio/opus" => Some(("opus", MediaFamily::Audio)),
        "application/pdf" => Some(("pdf", MediaFamily::Document)),
        "application/zip" | "application/x-zip-compressed" => Some(("zip", MediaFamily::Archive)),
        "application/gzip" | "application/x-gzip" => Some(("gz", MediaFamily::Archive)),
        "application/x-tar" => Some(("tar", MediaFamily::Archive)),
        "application/x-7z-compressed" => Some(("7z", MediaFamily::Archive)),
        "application/x-rar-compressed" | "application/vnd.rar" => Some(("rar", MediaFamily::Archive)),
        "application/x-xz" => Some(("xz", MediaFamily::Archive)),
        "application/x-bzip2" => Some(("bz2", MediaFamily::Archive)),
        "application/zstd" => Some(("zst", MediaFamily::Archive)),
        "text/plain" => Some(("txt", MediaFamily::Document)),
        "text/csv" => Some(("csv", MediaFamily::Document)),
        "text/html" | "application/xhtml+xml" => Some(("html", MediaFamily::Document)),
        "application/json" => Some(("json", MediaFamily::Document)),
        _ => None,
    }
}

fn ext_media_family(ext: &str) -> Option<MediaFamily> {
    match ext {
        "jpg" | "jpeg" | "png" | "webp" | "gif" | "avif" | "svg" | "bmp" | "tif" | "tiff"
        | "ico" => Some(MediaFamily::Image),
        "mp4" | "m4v" | "webm" | "mkv" | "mov" | "avi" | "ts" | "flv" | "wmv" => {
            Some(MediaFamily::Video)
        }
        "mp3" | "m4a" | "aac" | "ogg" | "oga" | "flac" | "wav" | "weba" | "opus" => {
            Some(MediaFamily::Audio)
        }
        _ => None,
    }
}

/// Generates a candidate unique filename path inside `dir`, preserving compound
/// extensions (`archive.tar.gz` -> `archive (1).tar.gz`).
/// Prefer [`claim_unique_file`] when creating a new file to avoid TOCTOU races.
pub fn unique_path(dir: &Path, filename: &str) -> PathBuf {
    let safe = sanitize_filename(filename);
    let candidate = dir.join(&safe);
    if !long_path(&candidate).exists() {
        return candidate;
    }
    let (stem, ext) = split_compound_ext(&safe);
    for i in 1..10_000 {
        let name = format_indexed_name(stem, ext, i);
        let next = dir.join(name);
        if !long_path(&next).exists() {
            return next;
        }
    }
    dir.join(format!("{}-{}.bin", stem, uuid::Uuid::new_v4()))
}

fn format_indexed_name(stem: &str, ext: Option<&str>, index: usize) -> String {
    let suffix = format!(" ({index})");
    match ext {
        Some(e) => {
            let max_stem_bytes = MAX_FILENAME_UTF8_BYTES
                .saturating_sub(e.len())
                .saturating_sub(suffix.len());
            let max_stem_units = MAX_FILENAME_UTF16_UNITS
                .saturating_sub(utf16_len(e))
                .saturating_sub(utf16_len(&suffix));
            let s = truncate_to_limits(stem, max_stem_bytes, max_stem_units);
            format!("{s}{suffix}{e}")
        }
        None => {
            let max_stem_bytes = MAX_FILENAME_UTF8_BYTES.saturating_sub(suffix.len());
            let max_stem_units = MAX_FILENAME_UTF16_UNITS.saturating_sub(utf16_len(&suffix));
            let s = truncate_to_limits(stem, max_stem_bytes, max_stem_units);
            format!("{s}{suffix}")
        }
    }
}

/// Atomically claims and creates a unique file inside `dir` using
/// `OpenOptions::create_new(true)` (up to 64 attempts, TOCTOU-free).
/// Returns the logical path (without `\\?\`) paired with the opened `File`.
pub fn claim_unique_file(dir: &Path, filename: &str) -> io::Result<(PathBuf, File)> {
    fs::create_dir_all(long_path(dir))?;
    let safe = sanitize_filename(filename);
    let (stem, ext) = split_compound_ext(&safe);

    for attempt in 0..UNIQUE_CLAIM_ATTEMPTS {
        let name = if attempt == 0 {
            safe.clone()
        } else {
            format_indexed_name(stem, ext, attempt)
        };
        let logical = dir.join(&name);
        if !file_name_stays_inside(dir, &logical) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "path escapes destination directory",
            ));
        }
        let target = long_path(&logical);
        match OpenOptions::new()
            .write(true)
            .read(true)
            .create_new(true)
            .open(&target)
        {
            Ok(file) => return Ok((logical, file)),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }

    let uuid_name = match ext {
        Some(e) => clamp_filename(&format!("{stem}-{}{e}", uuid::Uuid::new_v4())),
        None => clamp_filename(&format!("{stem}-{}", uuid::Uuid::new_v4())),
    };
    let logical = dir.join(uuid_name);
    if !file_name_stays_inside(dir, &logical) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "path escapes destination directory",
        ));
    }
    let file = OpenOptions::new()
        .write(true)
        .read(true)
        .create_new(true)
        .open(long_path(&logical))?;
    Ok((logical, file))
}

/// Verifies that `candidate` stays strictly inside `dir` using only
/// `Component::Normal` relative components (rejects `..`, drive prefixes,
/// root overrides, and drive-relative `C:foo`).
pub fn file_name_stays_inside(dir: &Path, candidate: &Path) -> bool {
    let rel = if candidate.is_absolute() || has_prefix(candidate) {
        let Ok(stripped) = candidate.strip_prefix(dir) else {
            return false;
        };
        stripped
    } else {
        candidate
    };

    let mut saw_normal = false;
    for comp in rel.components() {
        match comp {
            Component::Normal(part) => {
                let s = part.to_string_lossy();
                let b = s.as_bytes();
                if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
                    return false;
                }
                saw_normal = true;
            }
            Component::ParentDir
            | Component::RootDir
            | Component::Prefix(_)
            | Component::CurDir => return false,
        }
    }
    saw_normal
}

fn has_prefix(path: &Path) -> bool {
    path.components().any(|c| matches!(c, Component::Prefix(_)))
}

/// Prepends the Windows extended-length prefix (`\\?\` or `\\?\UNC\`) when an
/// absolute path reaches [`LONG_PATH_THRESHOLD`] UTF-16 units.
/// On non-Windows targets (or shorter paths), returns `path.to_path_buf()`.
pub fn long_path(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        let raw = path.as_os_str().to_string_lossy();
        if raw.starts_with(r"\\?\") {
            return path.to_path_buf();
        }
        let abs = if path.is_absolute() {
            raw.into_owned()
        } else {
            match std::env::current_dir() {
                Ok(cwd) => cwd.join(path).to_string_lossy().into_owned(),
                Err(_) => return path.to_path_buf(),
            }
        };
        if abs.encode_utf16().count() < LONG_PATH_THRESHOLD {
            return path.to_path_buf();
        }
        let normalized = abs.replace('/', "\\");
        if let Some(unc_tail) = normalized.strip_prefix(r"\\") {
            PathBuf::from(format!(r"\\?\UNC\{unc_tail}"))
        } else {
            PathBuf::from(format!(r"\\?\{normalized}"))
        }
    }
    #[cfg(not(windows))]
    {
        let _ = LONG_PATH_THRESHOLD;
        path.to_path_buf()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_traversal_bidi_reserved_and_drive_relative() {
        assert_eq!(sanitize_filename("../../evil/file.zip"), "file.zip");
        assert_eq!(sanitize_filename(r"C:\Temp\..\secret.txt"), "secret.txt");
        assert_eq!(sanitize_filename("C:foo.txt"), "foo.txt");
        assert_eq!(sanitize_filename("C:"), "download.bin");
        assert_eq!(sanitize_filename(".."), "download.bin");
        assert_eq!(sanitize_filename("."), "download.bin");
        assert_eq!(sanitize_filename("CON"), "_CON");
        assert_eq!(sanitize_filename("con.txt"), "_con.txt");
        assert_eq!(sanitize_filename("LPT9.tar.gz"), "_LPT9.tar.gz");
        assert_eq!(sanitize_filename("COM0"), "_COM0");
        assert_eq!(sanitize_filename("invoice\u{202E}fdp.exe"), "invoicefdp.exe");
        assert_eq!(sanitize_filename("bad:name?.bin."), "bad_name_.bin");
    }

    #[test]
    fn clamps_utf8_and_utf16_preserving_extension() {
        let long_ascii = format!("{}.tar.gz", "a".repeat(250));
        let out = sanitize_filename(&long_ascii);
        assert!(out.len() <= MAX_FILENAME_UTF8_BYTES);
        assert!(utf16_len(&out) <= MAX_FILENAME_UTF16_UNITS);
        assert!(out.ends_with(".tar.gz"));

        let long_emoji = format!("{}.mp4", "😀".repeat(120));
        let out_emoji = sanitize_filename(&long_emoji);
        assert!(out_emoji.len() <= MAX_FILENAME_UTF8_BYTES);
        assert!(utf16_len(&out_emoji) <= MAX_FILENAME_UTF16_UNITS);
        assert!(out_emoji.ends_with(".mp4"));
    }

    #[test]
    fn repairs_mojibake_without_breaking_latin1() {
        assert_eq!(repair_mojibake("café"), "café");
        assert_eq!(repair_mojibake("simple.txt"), "simple.txt");
        // UTF-8 bytes of "อ" (U+0E2D) are E0 B8 AD -> as Latin-1 chars: "à¸\u{AD}"
        let garbled = "\u{00E0}\u{00B8}\u{00AD}";
        assert_eq!(repair_mojibake(garbled), "อ");
        assert_eq!(header_text(garbled.as_bytes()), "อ");
        assert_eq!(header_text(&[0x63, 0x61, 0x66, 0xE9]), "café");
    }

    #[test]
    fn decodes_rfc2047_and_disposition_with_semicolons() {
        assert_eq!(
            decode_rfc2047("=?UTF-8?Q?rapor_2025=2Epdf?="),
            "rapor 2025.pdf"
        );
        assert_eq!(
            decode_rfc2047("=?UTF-8?B?bcO8emlrLm1wMw==?="),
            "müzik.mp3"
        );
        assert_eq!(
            filename_from_disposition(r#"attachment; filename="a;b.zip""#),
            Some("a;b.zip".into())
        );
        assert_eq!(
            filename_from_disposition(
                r#"attachment; filename="fallback.txt"; filename*=UTF-8''hello+world%20%C3%BC.pdf"#
            ),
            Some("hello+world ü.pdf".into())
        );
        assert_eq!(
            filename_from_disposition(r#"attachment; filename="=?UTF-8?Q?dosya=5F1.zip?=""#),
            Some("dosya_1.zip".into())
        );
    }

    #[test]
    fn url_filename_and_mime_extension_rules() {
        assert_eq!(
            filename_from_url("https://example.com/get?filename=a+b%20c.zip#frag"),
            "a+b c.zip"
        );
        assert_eq!(
            filename_from_url("https://example.com/files/c++.tar.gz#top"),
            "c++.tar.gz"
        );
        assert_eq!(
            apply_mime_extension("photo.jpg", Some("image/webp")),
            "photo.webp"
        );
        assert_eq!(
            apply_mime_extension("download.php", Some("application/pdf")),
            "download.pdf"
        );
        assert_eq!(
            apply_mime_extension("app.jar", Some("application/zip")),
            "app.jar"
        );
        assert_eq!(
            apply_mime_extension("blob", Some("application/octet-stream")),
            "blob"
        );
        assert_eq!(
            apply_mime_extension("noext", Some("video/mp4; codecs=avc1")),
            "noext.mp4"
        );
    }

    #[test]
    fn compound_ext_and_unique_claim() {
        assert_eq!(split_compound_ext("archive.tar.gz"), ("archive", Some(".tar.gz")));
        assert_eq!(split_compound_ext(".gitignore"), (".gitignore", None));
        let tmp = tempfile::tempdir().unwrap();
        let (p1, _f1) = claim_unique_file(tmp.path(), "archive.tar.gz").unwrap();
        let (p2, _f2) = claim_unique_file(tmp.path(), "archive.tar.gz").unwrap();
        assert_eq!(p1.file_name().unwrap().to_string_lossy(), "archive.tar.gz");
        assert_eq!(
            p2.file_name().unwrap().to_string_lossy(),
            "archive (1).tar.gz"
        );
    }

    #[test]
    fn containment_rejects_escapes() {
        let dir = Path::new(r"C:\Downloads");
        assert!(file_name_stays_inside(dir, Path::new(r"C:\Downloads\ok.zip")));
        assert!(!file_name_stays_inside(dir, Path::new(r"C:\Downloads\..\evil.zip")));
        assert!(!file_name_stays_inside(dir, Path::new(r"C:\Other\evil.zip")));
        assert!(!file_name_stays_inside(dir, Path::new("C:evil.zip")));
    }

    #[cfg(windows)]
    #[test]
    fn long_path_prefixes_deep_paths() {
        let short = Path::new(r"C:\Temp\a.bin");
        assert_eq!(long_path(short), short);
        let deep = PathBuf::from(format!(r"C:\Temp\{}\file.bin", "x".repeat(250)));
        assert!(long_path(&deep).to_string_lossy().starts_with(r"\\?\C:\Temp\"));
        let unc = PathBuf::from(format!(r"\\server\share\{}\file.bin", "x".repeat(250)));
        assert!(long_path(&unc)
            .to_string_lossy()
            .starts_with(r"\\?\UNC\server\share\"));
    }

    #[test]
    fn preserves_turkish_unicode_cp1254_mojibake_and_percent_encoding() {
        assert_eq!(sanitize_filename("kış_raporu.pdf"), "kış_raporu.pdf");
        assert_eq!(
            sanitize_filename("İğne_Şeker_Üzüm_Çay_Öğrenci.zip"),
            "İğne_Şeker_Üzüm_Çay_Öğrenci.zip"
        );
        // UTF-8 "kış_raporu.pdf" mistakenly decoded as Latin-1 -> "kÄ±ÅŸ_raporu.pdf"
        let tr_utf8_bytes = "kış_raporu.pdf".as_bytes();
        let mojibake: String = tr_utf8_bytes.iter().map(|&b| b as char).collect();
        assert_eq!(repair_mojibake(&mojibake), "kış_raporu.pdf");
        assert_eq!(repair_filename_encoding(&mojibake), "kış_raporu.pdf");

        // RFC 5987 windows-1254 & iso-8859-9
        assert_eq!(
            filename_from_disposition("attachment; filename*=windows-1254''k%FD%FE_raporu.pdf"),
            Some("kış_raporu.pdf".into())
        );
        assert_eq!(
            filename_from_disposition("attachment; filename*=iso-8859-9''%DD%F0ne.zip"),
            Some("İğne.zip".into())
        );

        // Raw non-UTF-8 windows-1254 header bytes
        let raw_hdr = b"attachment; filename=\"k\xfd\xfe.pdf\"";
        assert_eq!(
            filename_from_disposition(&header_text(raw_hdr)),
            Some("kış.pdf".into())
        );

        // Percent-encoded plain filename= (ASP.NET / Turkish portals)
        assert_eq!(
            filename_from_disposition(r#"attachment; filename="k%C4%B1%C5%9F.pdf""#),
            Some("kış.pdf".into())
        );
        assert_eq!(
            percent_decode_preserve_plus("k%FD%FE_raporu.pdf"),
            "kış_raporu.pdf"
        );
    }
}
