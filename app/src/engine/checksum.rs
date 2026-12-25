use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use reqwest::header::HeaderMap;
use serde::{Deserialize, Serialize};
use sha2::{Digest as Sha2Digest, Sha256, Sha512};

/// Streaming read buffer size (1 MiB).
pub const STREAM_BUFFER_SIZE: usize = 1024 * 1024;

/// Number of overlapping bytes verified when resuming without strong HTTP validators.
pub const OVERLAP_CHECK: usize = 64 * 1024;

// RFC 1321 MD5 shift amounts and sine-derived constants.
const MD5_S: [u32; 64] = [
    7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22,
    5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20,
    4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23,
    6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
];

const MD5_K: [u32; 64] = [
    0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee,
    0xf57c0faf, 0x4787c62a, 0xa8304613, 0xfd469501,
    0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be,
    0x6b901122, 0xfd987193, 0xa679438e, 0x49b40821,
    0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa,
    0xd62f105d, 0x02441453, 0xd8a1e681, 0xe7d3fbc8,
    0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed,
    0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a,
    0xfffa3942, 0x8771f681, 0x6d9d6122, 0xfde5380c,
    0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70,
    0x289b7ec6, 0xeaa127fa, 0xd4ef3085, 0x04881d05,
    0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665,
    0xf4292244, 0x432aff97, 0xab9423a7, 0xfc93a039,
    0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
    0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1,
    0xf7537e82, 0xbd3af235, 0x2ad7d2bb, 0xeb86d391,
];

/// Pure-Rust RFC 1321 MD5 streaming hasher.
#[derive(Clone)]
pub struct Md5 {
    state: [u32; 4],
    buf: [u8; 64],
    buf_len: usize,
    total_len: u64,
}

impl Default for Md5 {
    fn default() -> Self {
        Self::new()
    }
}

impl Md5 {
    pub fn new() -> Self {
        Self {
            state: [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476],
            buf: [0u8; 64],
            buf_len: 0,
            total_len: 0,
        }
    }

    pub fn update(&mut self, mut data: &[u8]) {
        self.total_len = self.total_len.wrapping_add(data.len() as u64);
        if self.buf_len > 0 {
            let take = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                let block = self.buf;
                self.compress(&block);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            let mut block = [0u8; 64];
            block.copy_from_slice(&data[..64]);
            self.compress(&block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    pub fn finalize(mut self) -> [u8; 16] {
        let bit_len = self.total_len.wrapping_mul(8);
        self.buf[self.buf_len] = 0x80;
        self.buf_len += 1;

        if self.buf_len > 56 {
            for b in &mut self.buf[self.buf_len..64] {
                *b = 0;
            }
            let block = self.buf;
            self.compress(&block);
            self.buf_len = 0;
        }
        for b in &mut self.buf[self.buf_len..56] {
            *b = 0;
        }
        self.buf[56..64].copy_from_slice(&bit_len.to_le_bytes());
        let block = self.buf;
        self.compress(&block);

        let mut out = [0u8; 16];
        for (i, word) in self.state.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&word.to_le_bytes());
        }
        out
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut m = [0u32; 16];
        for (i, word) in m.iter_mut().enumerate() {
            *word = u32::from_le_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ]);
        }

        let mut a = self.state[0];
        let mut b = self.state[1];
        let mut c = self.state[2];
        let mut d = self.state[3];

        for i in 0..64 {
            let (f, g) = match i {
                0..=15 => ((b & c) | ((!b) & d), i),
                16..=31 => ((d & b) | ((!d) & c), (5 * i + 1) % 16),
                32..=47 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | (!d)), (7 * i) % 16),
            };
            let temp = d;
            d = c;
            c = b;
            let sum = a
                .wrapping_add(f)
                .wrapping_add(MD5_K[i])
                .wrapping_add(m[g]);
            b = b.wrapping_add(sum.rotate_left(MD5_S[i]));
            a = temp;
        }

        self.state[0] = self.state[0].wrapping_add(a);
        self.state[1] = self.state[1].wrapping_add(b);
        self.state[2] = self.state[2].wrapping_add(c);
        self.state[3] = self.state[3].wrapping_add(d);
    }
}

/// Pure-Rust FIPS 180-4 SHA-1 streaming hasher.
#[derive(Clone)]
pub struct Sha1 {
    state: [u32; 5],
    buf: [u8; 64],
    buf_len: usize,
    total_len: u64,
}

impl Default for Sha1 {
    fn default() -> Self {
        Self::new()
    }
}

impl Sha1 {
    pub fn new() -> Self {
        Self {
            state: [
                0x6745_2301,
                0xefcd_ab89,
                0x98ba_dcfe,
                0x1032_5476,
                0xc3d2_e1f0,
            ],
            buf: [0u8; 64],
            buf_len: 0,
            total_len: 0,
        }
    }

    pub fn update(&mut self, mut data: &[u8]) {
        self.total_len = self.total_len.wrapping_add(data.len() as u64);
        if self.buf_len > 0 {
            let take = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                let block = self.buf;
                self.compress(&block);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            let mut block = [0u8; 64];
            block.copy_from_slice(&data[..64]);
            self.compress(&block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    pub fn finalize(mut self) -> [u8; 20] {
        let bit_len = self.total_len.wrapping_mul(8);
        self.buf[self.buf_len] = 0x80;
        self.buf_len += 1;

        if self.buf_len > 56 {
            for b in &mut self.buf[self.buf_len..64] {
                *b = 0;
            }
            let block = self.buf;
            self.compress(&block);
            self.buf_len = 0;
        }
        for b in &mut self.buf[self.buf_len..56] {
            *b = 0;
        }
        self.buf[56..64].copy_from_slice(&bit_len.to_be_bytes());
        let block = self.buf;
        self.compress(&block);

        let mut out = [0u8; 20];
        for (i, word) in self.state.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
        }
        out
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 80];
        for (i, slot) in w.iter_mut().take(16).enumerate() {
            *slot = u32::from_be_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }

        let mut a = self.state[0];
        let mut b = self.state[1];
        let mut c = self.state[2];
        let mut d = self.state[3];
        let mut e = self.state[4];

        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5a82_7999u32),
                20..=39 => (b ^ c ^ d, 0x6ed9_eba1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8f1b_bcdcu32),
                _ => (b ^ c ^ d, 0xca62_c1d6u32),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }

        self.state[0] = self.state[0].wrapping_add(a);
        self.state[1] = self.state[1].wrapping_add(b);
        self.state[2] = self.state[2].wrapping_add(c);
        self.state[3] = self.state[3].wrapping_add(d);
        self.state[4] = self.state[4].wrapping_add(e);
    }
}

pub fn md5_hex(data: &[u8]) -> String {
    let mut h = Md5::new();
    h.update(data);
    hex::encode(h.finalize())
}

pub fn sha1_hex(data: &[u8]) -> String {
    let mut h = Sha1::new();
    h.update(data);
    hex::encode(h.finalize())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChecksumAlgo {
    Md5,
    Sha1,
    Sha256,
    Sha512,
}

impl ChecksumAlgo {
    pub fn expected_hex_len(self) -> usize {
        match self {
            ChecksumAlgo::Md5 => 32,
            ChecksumAlgo::Sha1 => 40,
            ChecksumAlgo::Sha256 => 64,
            ChecksumAlgo::Sha512 => 128,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ChecksumAlgo::Md5 => "md5",
            ChecksumAlgo::Sha1 => "sha1",
            ChecksumAlgo::Sha256 => "sha256",
            ChecksumAlgo::Sha512 => "sha512",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExpectedChecksum {
    pub algo: ChecksumAlgo,
    pub hex_digest: String,
}

impl ExpectedChecksum {
    /// Parses `<algo>:<hex>` or length-inferred bare hex (32=MD5, 40=SHA-1, 64=SHA-256, 128=SHA-512).
    pub fn parse(spec: &str) -> Option<Self> {
        let trimmed = spec.trim();
        if trimmed.is_empty() {
            return None;
        }
        let (algo, raw_hex) = if let Some((prefix, rest)) = trimmed.split_once(':') {
            let algo = match prefix.trim().to_ascii_lowercase().as_str() {
                "md5" => ChecksumAlgo::Md5,
                "sha1" | "sha-1" => ChecksumAlgo::Sha1,
                "sha256" | "sha-256" => ChecksumAlgo::Sha256,
                "sha512" | "sha-512" => ChecksumAlgo::Sha512,
                _ => return None,
            };
            (algo, rest.trim())
        } else {
            let algo = match trimmed.len() {
                32 => ChecksumAlgo::Md5,
                40 => ChecksumAlgo::Sha1,
                64 => ChecksumAlgo::Sha256,
                128 => ChecksumAlgo::Sha512,
                _ => return None,
            };
            (algo, trimmed)
        };

        if raw_hex.len() != algo.expected_hex_len()
            || !raw_hex.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return None;
        }
        Some(Self {
            algo,
            hex_digest: raw_hex.to_ascii_lowercase(),
        })
    }

    pub fn format_spec(&self) -> String {
        format!("{}:{}", self.algo.label(), self.hex_digest)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChecksumOutcome {
    Match {
        actual: String,
    },
    Mismatch {
        expected: String,
        actual: String,
    },
    Cancelled,
}

enum StreamingHasher {
    Md5(Md5),
    Sha1(Sha1),
    Sha256(Sha256),
    Sha512(Sha512),
}

impl StreamingHasher {
    fn new(algo: ChecksumAlgo) -> Self {
        match algo {
            ChecksumAlgo::Md5 => Self::Md5(Md5::new()),
            ChecksumAlgo::Sha1 => Self::Sha1(Sha1::new()),
            ChecksumAlgo::Sha256 => Self::Sha256(Sha256::new()),
            ChecksumAlgo::Sha512 => Self::Sha512(Sha512::new()),
        }
    }

    fn update(&mut self, data: &[u8]) {
        match self {
            Self::Md5(h) => h.update(data),
            Self::Sha1(h) => h.update(data),
            Self::Sha256(h) => h.update(data),
            Self::Sha512(h) => h.update(data),
        }
    }

    fn finalize_hex(self) -> String {
        match self {
            Self::Md5(h) => hex::encode(h.finalize()),
            Self::Sha1(h) => hex::encode(h.finalize()),
            Self::Sha256(h) => hex::encode(h.finalize()),
            Self::Sha512(h) => hex::encode(h.finalize()),
        }
    }
}

/// Computes and verifies a file's checksum using a 1 MiB streaming buffer.
/// Checks `cancel` between every block read.
pub fn verify_file_streaming(
    path: &Path,
    expected: &ExpectedChecksum,
    cancel: &AtomicBool,
    on_progress: impl Fn(u64, u64),
) -> io::Result<ChecksumOutcome> {
    let mut file = File::open(path)?;
    let total = file.metadata()?.len();
    let mut hasher = StreamingHasher::new(expected.algo);
    let mut buf = vec![0u8; STREAM_BUFFER_SIZE];
    let mut done = 0u64;

    loop {
        if cancel.load(Ordering::Acquire) {
            return Ok(ChecksumOutcome::Cancelled);
        }
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        done = done.saturating_add(n as u64);
        on_progress(done, total);
    }

    let actual = hasher.finalize_hex();
    if actual.eq_ignore_ascii_case(&expected.hex_digest) {
        Ok(ChecksumOutcome::Match { actual })
    } else {
        Ok(ChecksumOutcome::Mismatch {
            expected: expected.hex_digest.clone(),
            actual,
        })
    }
}

/// Compares up to `OVERLAP_CHECK` (64 KiB) of freshly fetched remote bytes against existing local bytes.
pub fn verify_overlap_64k(path: &Path, offset: u64, remote_bytes: &[u8]) -> io::Result<bool> {
    let check_len = remote_bytes.len().min(OVERLAP_CHECK);
    if check_len == 0 {
        return Ok(true);
    }
    let mut file = File::open(path)?;
    let file_len = file.metadata()?.len();
    if offset.saturating_add(check_len as u64) > file_len {
        return Ok(false);
    }
    file.seek(SeekFrom::Start(offset))?;
    let mut local = vec![0u8; check_len];
    file.read_exact(&mut local)?;
    Ok(local == remote_bytes[..check_len])
}

/// Extracts a whole-file lowercase hex MD5 from Azure (`x-ms-blob-content-md5`)
/// or Google Cloud Storage (`x-goog-hash: md5=...`) response headers.
pub fn extract_whole_file_md5(headers: &HeaderMap) -> Option<String> {
    if let Some(val) = headers
        .get("x-ms-blob-content-md5")
        .and_then(|v| v.to_str().ok())
    {
        if let Some(hex_md5) = decode_b64_md5(val.trim()) {
            return Some(hex_md5);
        }
    }

    for val in headers.get_all("x-goog-hash").iter() {
        let Ok(s) = val.to_str() else { continue };
        for part in s.split(',') {
            let trimmed = part.trim();
            if let Some(b64) = trimmed
                .strip_prefix("md5=")
                .or_else(|| trimmed.strip_prefix("MD5="))
            {
                if let Some(hex_md5) = decode_b64_md5(b64.trim()) {
                    return Some(hex_md5);
                }
            }
        }
    }
    None
}

fn decode_b64_md5(b64: &str) -> Option<String> {
    let raw = BASE64_STANDARD.decode(b64).ok()?;
    if raw.len() != 16 {
        return None;
    }
    Some(hex::encode(raw))
}

/// Parses GNU (`<hex>  file` / `<hex> *file`) or BSD (`SHA256 (file) = <hex>`) sidecar checksum files.
pub fn parse_sidecar_checksum(text: &str, target_filename: &str) -> Option<ExpectedChecksum> {
    let target = target_filename.trim();
    if target.is_empty() {
        return None;
    }
    let target_base = Path::new(target)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(target);

    for line in text.lines() {
        let line = line.trim().trim_start_matches('\u{feff}');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }

        // BSD format: "SHA256 (archive.tar.gz) = <hex>"
        if let Some(eq_idx) = line.rfind('=') {
            let left = line[..eq_idx].trim();
            let digest = line[eq_idx + 1..].trim();
            if let (Some(open), Some(close)) = (left.find('('), left.rfind(')')) {
                if open < close {
                    let algo_str = left[..open].trim();
                    let name = left[open + 1..close].trim();
                    let name_base = Path::new(name)
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or(name);
                    if name.eq_ignore_ascii_case(target)
                        || name_base.eq_ignore_ascii_case(target_base)
                    {
                        let spec = format!("{algo_str}:{digest}");
                        if let Some(parsed) = ExpectedChecksum::parse(&spec) {
                            return Some(parsed);
                        }
                    }
                }
            }
        }

        // GNU format: "<hex>  filename" or "<hex> *filename"
        let mut split_idx = None;
        for (idx, ch) in line.char_indices() {
            if ch.is_ascii_whitespace() {
                split_idx = Some(idx);
                break;
            }
        }
        if let Some(idx) = split_idx {
            let digest = &line[..idx];
            let rest = line[idx..].trim_start();
            let name = rest.strip_prefix('*').unwrap_or(rest).trim();
            let name_base = Path::new(name)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(name);
            if name.eq_ignore_ascii_case(target) || name_base.eq_ignore_ascii_case(target_base) {
                if let Some(parsed) = ExpectedChecksum::parse(digest) {
                    return Some(parsed);
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::HeaderValue;
    use std::io::Write;

    #[test]
    fn rfc_md5_and_sha1_vectors() {
        assert_eq!(md5_hex(b""), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(md5_hex(b"abc"), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(
            md5_hex(b"message digest"),
            "f96b697d7cb7938d525a2f31aaf161d0"
        );

        assert_eq!(
            sha1_hex(b""),
            "da39a3ee5e6b4b0d3255bfef95601890afd80709"
        );
        assert_eq!(
            sha1_hex(b"abc"),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        assert_eq!(
            sha1_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "84983e441c3bd26ebaae4aa1f95129e5e54670f1"
        );
    }

    #[test]
    fn parse_expected_checksum_prefixed_and_bare() {
        let s256 = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let p1 = ExpectedChecksum::parse(&s256.to_ascii_uppercase()).unwrap();
        assert_eq!(p1.algo, ChecksumAlgo::Sha256);
        assert_eq!(p1.hex_digest, s256);

        let p2 = ExpectedChecksum::parse("MD5:900150983CD24FB0D6963F7D28E17F72").unwrap();
        assert_eq!(p2.algo, ChecksumAlgo::Md5);
        assert_eq!(p2.format_spec(), "md5:900150983cd24fb0d6963f7d28e17f72");

        assert!(ExpectedChecksum::parse("sha256:short").is_none());
        assert!(ExpectedChecksum::parse("unknown:abcd").is_none());
    }

    #[test]
    fn streaming_verify_and_cancel_and_overlap() {
        let path = std::env::temp_dir().join(format!("mdm-ck-{}.bin", fastrand::u64(..)));
        let data = b"abc".to_vec();
        {
            let mut f = File::create(&path).unwrap();
            f.write_all(&data).unwrap();
        }

        let expected = ExpectedChecksum::parse(
            "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        )
        .unwrap();
        let cancel = AtomicBool::new(false);
        let outcome = verify_file_streaming(&path, &expected, &cancel, |_, _| {}).unwrap();
        assert!(matches!(outcome, ChecksumOutcome::Match { .. }));

        cancel.store(true, Ordering::Release);
        let cancelled = verify_file_streaming(&path, &expected, &cancel, |_, _| {}).unwrap();
        assert_eq!(cancelled, ChecksumOutcome::Cancelled);

        assert!(verify_overlap_64k(&path, 0, b"abc").unwrap());
        assert!(!verify_overlap_64k(&path, 0, b"abd").unwrap());
        assert!(!verify_overlap_64k(&path, 2, b"cd").unwrap());

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn whole_file_md5_and_sidecar_parsing() {
        let raw_md5 = hex::decode("900150983cd24fb0d6963f7d28e17f72").unwrap();
        let b64 = BASE64_STANDARD.encode(&raw_md5);
        let mut h = HeaderMap::new();
        h.insert("x-ms-blob-content-md5", HeaderValue::from_str(&b64).unwrap());
        assert_eq!(
            extract_whole_file_md5(&h).as_deref(),
            Some("900150983cd24fb0d6963f7d28e17f72")
        );

        let mut g = HeaderMap::new();
        g.insert(
            "x-goog-hash",
            HeaderValue::from_str(&format!("crc32c=AAAAAA==, md5={b64}")).unwrap(),
        );
        assert_eq!(
            extract_whole_file_md5(&g).as_deref(),
            Some("900150983cd24fb0d6963f7d28e17f72")
        );

        let sidecar = "\
            d41d8cd98f00b204e9800998ecf8427e  other.zip\n\
            900150983cd24fb0d6963f7d28e17f72 *release.bin\n\
            SHA256 (foo.iso) = ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad\n";
        let gnu = parse_sidecar_checksum(sidecar, "release.bin").unwrap();
        assert_eq!(gnu.algo, ChecksumAlgo::Md5);
        assert_eq!(gnu.hex_digest, "900150983cd24fb0d6963f7d28e17f72");

        let bsd = parse_sidecar_checksum(sidecar, "foo.iso").unwrap();
        assert_eq!(bsd.algo, ChecksumAlgo::Sha256);
    }
}
