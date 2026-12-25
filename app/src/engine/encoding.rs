use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use flate2::read::{DeflateDecoder, MultiGzDecoder, ZlibDecoder};

const COPY_BUF_SIZE: usize = 256 * 1024;
const GZIP_MAGIC: [u8; 2] = [0x1f, 0x8b];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContentEnc {
    Gzip,
    Deflate,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeOutcome {
    /// File was not encoded with gzip/deflate or header did not apply.
    NotNeeded,
    /// Skipped because the destination extension is already an archive/compressed format.
    SkippedAlreadyCompressed,
    /// File kept as-is (e.g., server lied about gzip or ambiguous deflate).
    AsIs,
    /// Decoded into `<src>.decoded` (caller should replace `<src>` safely after checks).
    Decoded {
        path: PathBuf,
        bytes_written: u64,
    },
    Cancelled,
}

/// Parses `Content-Encoding` header value to detect single `gzip`/`x-gzip` or `deflate` encoding.
pub fn is_gzip_or_deflate(content_encoding: Option<&str>) -> Option<ContentEnc> {
    let raw = content_encoding?.trim();
    if raw.is_empty() {
        return None;
    }
    let lowered = raw.to_ascii_lowercase();
    let token = lowered
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "identity")
        .collect::<Vec<_>>();
    if token.len() != 1 {
        return None;
    }
    match token[0] {
        "gzip" | "x-gzip" => Some(ContentEnc::Gzip),
        "deflate" => Some(ContentEnc::Deflate),
        _ => None,
    }
}

/// Returns `true` for extensions that are inherently gzip-compressed and must never be auto-decoded.
pub fn is_already_compressed_ext(filename: &str) -> bool {
    let lower = filename.trim().to_ascii_lowercase();
    [".gz", ".tgz", ".gzip", ".svgz", ".z"]
        .iter()
        .any(|ext| lower.ends_with(ext))
}

/// Post-download content-encoding decoder writing into `<src>.decoded`.
/// Cleans up the temporary `.decoded` file on any error or cancellation.
pub fn decode_file_if_needed(
    src: &Path,
    content_encoding: Option<&str>,
    filename: &str,
    cancel: &AtomicBool,
) -> io::Result<DecodeOutcome> {
    let Some(enc) = is_gzip_or_deflate(content_encoding) else {
        return Ok(DecodeOutcome::NotNeeded);
    };
    if is_already_compressed_ext(filename) {
        return Ok(DecodeOutcome::SkippedAlreadyCompressed);
    }

    let decoded_path = decoded_sibling_path(src);
    let src_len = fs::metadata(src)?.len();

    match enc {
        ContentEnc::Gzip => {
            if src_len < 2 {
                return Ok(DecodeOutcome::AsIs);
            }
            let mut magic = [0u8; 2];
            {
                let mut probe = File::open(src)?;
                probe.read_exact(&mut magic)?;
            }
            if magic != GZIP_MAGIC {
                return Ok(DecodeOutcome::AsIs);
            }

            let file = File::open(src)?;
            let mut decoder = MultiGzDecoder::new(file);
            match stream_decode_to(&mut decoder, &decoded_path, cancel) {
                Ok(Some(bytes_written)) => Ok(DecodeOutcome::Decoded {
                    path: decoded_path,
                    bytes_written,
                }),
                Ok(None) => {
                    let _ = fs::remove_file(&decoded_path);
                    Ok(DecodeOutcome::Cancelled)
                }
                Err(err) => {
                    let _ = fs::remove_file(&decoded_path);
                    Err(err)
                }
            }
        }
        ContentEnc::Deflate => {
            // Try zlib-wrapped deflate first (RFC 1950), ensuring no unexpected trailing garbage.
            {
                let file = File::open(src)?;
                let mut zdec = ZlibDecoder::new(file);
                match stream_decode_to(&mut zdec, &decoded_path, cancel) {
                    Ok(None) => {
                        let _ = fs::remove_file(&decoded_path);
                        return Ok(DecodeOutcome::Cancelled);
                    }
                    Ok(Some(bytes_written)) => {
                        if zdec.total_in() == src_len {
                            return Ok(DecodeOutcome::Decoded {
                                path: decoded_path,
                                bytes_written,
                            });
                        }
                        // Trailing bytes: treat as ambiguous deflate and fall back below.
                        let _ = fs::remove_file(&decoded_path);
                    }
                    Err(_) => {
                        let _ = fs::remove_file(&decoded_path);
                    }
                }
            }

            // Fallback to raw deflate (RFC 1951).
            {
                let file = File::open(src)?;
                let mut rdec = DeflateDecoder::new(file);
                match stream_decode_to(&mut rdec, &decoded_path, cancel) {
                    Ok(None) => {
                        let _ = fs::remove_file(&decoded_path);
                        Ok(DecodeOutcome::Cancelled)
                    }
                    Ok(Some(bytes_written)) => {
                        if rdec.total_in() == src_len {
                            Ok(DecodeOutcome::Decoded {
                                path: decoded_path,
                                bytes_written,
                            })
                        } else {
                            let _ = fs::remove_file(&decoded_path);
                            Ok(DecodeOutcome::AsIs)
                        }
                    }
                    Err(_) => {
                        let _ = fs::remove_file(&decoded_path);
                        Ok(DecodeOutcome::AsIs)
                    }
                }
            }
        }
    }
}

fn decoded_sibling_path(src: &Path) -> PathBuf {
    let mut os = src.as_os_str().to_os_string();
    os.push(".decoded");
    PathBuf::from(os)
}

fn stream_decode_to<R: Read>(
    reader: &mut R,
    dest: &Path,
    cancel: &AtomicBool,
) -> io::Result<Option<u64>> {
    let mut out = File::create(dest)?;
    let mut buf = vec![0u8; COPY_BUF_SIZE];
    let mut written = 0u64;
    loop {
        if cancel.load(Ordering::Acquire) {
            return Ok(None);
        }
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n])?;
        written = written.saturating_add(n as u64);
    }
    out.flush()?;
    Ok(Some(written))
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::{DeflateEncoder, GzEncoder, ZlibEncoder};
    use flate2::Compression;

    fn temp_path(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!("mdm-enc-{tag}-{}.bin", fastrand::u64(..)))
    }

    #[test]
    fn header_and_extension_detection() {
        assert_eq!(is_gzip_or_deflate(Some("gzip")), Some(ContentEnc::Gzip));
        assert_eq!(is_gzip_or_deflate(Some("X-Gzip")), Some(ContentEnc::Gzip));
        assert_eq!(
            is_gzip_or_deflate(Some("deflate")),
            Some(ContentEnc::Deflate)
        );
        assert_eq!(is_gzip_or_deflate(Some("identity")), None);
        assert_eq!(is_gzip_or_deflate(Some("gzip, br")), None);
        assert_eq!(is_gzip_or_deflate(None), None);

        assert!(is_already_compressed_ext("archive.tgz"));
        assert!(is_already_compressed_ext("data.tar.GZ"));
        assert!(is_already_compressed_ext("icon.svgz"));
        assert!(!is_already_compressed_ext("report.txt"));
    }

    #[test]
    fn decodes_gzip_zlib_and_raw_deflate() {
        let payload = b"hello world from my download manager! ".repeat(64);
        let cancel = AtomicBool::new(false);

        // gzip
        let gz_src = temp_path("gz");
        {
            let mut enc = GzEncoder::new(File::create(&gz_src).unwrap(), Compression::default());
            enc.write_all(&payload).unwrap();
            enc.finish().unwrap();
        }
        match decode_file_if_needed(&gz_src, Some("gzip"), "file.txt", &cancel).unwrap() {
            DecodeOutcome::Decoded { path, bytes_written } => {
                assert_eq!(bytes_written, payload.len() as u64);
                assert_eq!(fs::read(&path).unwrap(), payload);
                let _ = fs::remove_file(&path);
            }
            other => panic!("expected Decoded, got {other:?}"),
        }
        let _ = fs::remove_file(&gz_src);

        // zlib deflate
        let zl_src = temp_path("zlib");
        {
            let mut enc = ZlibEncoder::new(File::create(&zl_src).unwrap(), Compression::default());
            enc.write_all(&payload).unwrap();
            enc.finish().unwrap();
        }
        match decode_file_if_needed(&zl_src, Some("deflate"), "file.txt", &cancel).unwrap() {
            DecodeOutcome::Decoded { path, bytes_written } => {
                assert_eq!(bytes_written, payload.len() as u64);
                assert_eq!(fs::read(&path).unwrap(), payload);
                let _ = fs::remove_file(&path);
            }
            other => panic!("expected Decoded, got {other:?}"),
        }
        let _ = fs::remove_file(&zl_src);

        // raw deflate
        let rd_src = temp_path("raw");
        {
            let mut enc =
                DeflateEncoder::new(File::create(&rd_src).unwrap(), Compression::default());
            enc.write_all(&payload).unwrap();
            enc.finish().unwrap();
        }
        match decode_file_if_needed(&rd_src, Some("deflate"), "file.txt", &cancel).unwrap() {
            DecodeOutcome::Decoded { path, bytes_written } => {
                assert_eq!(bytes_written, payload.len() as u64);
                assert_eq!(fs::read(&path).unwrap(), payload);
                let _ = fs::remove_file(&path);
            }
            other => panic!("expected Decoded, got {other:?}"),
        }
        let _ = fs::remove_file(&rd_src);
    }

    #[test]
    fn skips_tgz_and_errors_on_corrupt_gzip() {
        let cancel = AtomicBool::new(false);
        let tgz = temp_path("tgz");
        fs::write(&tgz, [0x1f, 0x8b, 0x08, 0x00]).unwrap();
        assert_eq!(
            decode_file_if_needed(&tgz, Some("gzip"), "bundle.tgz", &cancel).unwrap(),
            DecodeOutcome::SkippedAlreadyCompressed
        );
        let _ = fs::remove_file(&tgz);

        let bad_gz = temp_path("badgz");
        fs::write(&bad_gz, [0x1f, 0x8b, 0xff, 0xff, 0xde, 0xad]).unwrap();
        assert!(decode_file_if_needed(&bad_gz, Some("gzip"), "file.bin", &cancel).is_err());
        assert!(!decoded_sibling_path(&bad_gz).exists());
        let _ = fs::remove_file(&bad_gz);

        let fake_gz = temp_path("fakegz");
        fs::write(&fake_gz, b"plain text already decoded").unwrap();
        assert_eq!(
            decode_file_if_needed(&fake_gz, Some("gzip"), "file.txt", &cancel).unwrap(),
            DecodeOutcome::AsIs
        );
        let _ = fs::remove_file(&fake_gz);
    }
}
