use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use url::Url;

pub const MAX_MANIFEST_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_SEGMENTS: usize = 200_000;
pub const MAX_TRACK_URL_BYTES: usize = 64 * 1024 * 1024;
pub const JOIN_GAP_MS: i64 = 40;
const MPEGTS_WRAP: u64 = 1u64 << 33; // 33-bit 90 kHz clock

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MediaError {
    TooLarge(&'static str),
    InvalidFormat(String),
    UnsafeXml(&'static str),
    LiveStreamUnsupported,
    DrmProtected(String),
}

impl std::fmt::Display for MediaError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MediaError::TooLarge(what) => write!(f, "Medya bildirimi sınırı aşıldı: {what}"),
            MediaError::InvalidFormat(msg) => write!(f, "Geçersiz medya bildirimi: {msg}"),
            MediaError::UnsafeXml(msg) => write!(f, "Güvenli olmayan XML reddedildi: {msg}"),
            MediaError::LiveStreamUnsupported => {
                write!(f, "Canlı yayın (dynamic) akışı desteklenmiyor")
            }
            MediaError::DrmProtected(method) => write!(f, "DRM korumalı akış: {method}"),
        }
    }
}

impl std::error::Error for MediaError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ByteRange {
    pub offset: u64,
    pub length: u64,
}

impl ByteRange {
    pub fn end_inclusive(&self) -> u64 {
        self.offset.saturating_add(self.length).saturating_sub(1)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HlsKey {
    pub method: String,
    pub uri: Option<String>,
    pub iv: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HlsSegment {
    pub url: String,
    pub duration: f64,
    pub byte_range: Option<ByteRange>,
    pub discontinuity: bool,
    pub key: Option<HlsKey>,
    pub init_map: Option<HlsInitMap>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HlsInitMap {
    pub url: String,
    pub byte_range: Option<ByteRange>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HlsVariant {
    pub url: String,
    pub bandwidth: Option<u64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub codecs: Option<String>,
    pub name: Option<String>,
    pub audio_group: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HlsMediaTrack {
    pub media_type: String,
    pub group_id: Option<String>,
    pub name: Option<String>,
    pub language: Option<String>,
    pub url: Option<String>,
    pub is_default: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum HlsPlaylist {
    Master {
        variants: Vec<HlsVariant>,
        tracks: Vec<HlsMediaTrack>,
    },
    Media {
        target_duration: Option<f64>,
        is_vod: bool,
        segments: Vec<HlsSegment>,
        single_file_byterange: Option<String>,
    },
}

/// Decodes an ISO-8601 duration string such as `PT1H2M3.5S` into seconds.
pub fn parse_iso8601_duration(raw: &str) -> Option<f64> {
    let s = raw.trim();
    let rest = s.strip_prefix("PT").or_else(|| s.strip_prefix("pt"))?;
    let mut num = String::new();
    let mut total = 0.0f64;
    for ch in rest.chars() {
        if ch.is_ascii_digit() || ch == '.' {
            num.push(ch);
        } else {
            let val: f64 = num.parse().ok()?;
            num.clear();
            match ch.to_ascii_uppercase() {
                'H' => total += val * 3600.0,
                'M' => total += val * 60.0,
                'S' => total += val,
                _ => return None,
            }
        }
    }
    if total > 0.0 { Some(total) } else { None }
}

/// Parses an HLS `#EXT-X-KEY` `IV` attribute (`0x...`) or derives the RFC 8216 §5.2
/// default 128-bit big-endian IV from `media_sequence + seg_index`.
pub fn resolve_hls_aes128_iv(iv_hex: Option<&str>, media_sequence: u64, seg_index: u64) -> [u8; 16] {
    if let Some(raw) = iv_hex {
        let stripped = raw
            .trim()
            .strip_prefix("0x")
            .or_else(|| raw.trim().strip_prefix("0X"))
            .unwrap_or(raw.trim());
        let padded = if stripped.len() < 32 {
            format!("{:0>32}", stripped)
        } else {
            stripped[stripped.len() - 32..].to_string()
        };
        if let Ok(bytes) = hex::decode(&padded) {
            if bytes.len() == 16 {
                let mut out = [0u8; 16];
                out.copy_from_slice(&bytes);
                return out;
            }
        }
    }
    let seq = media_sequence.saturating_add(seg_index);
    let mut out = [0u8; 16];
    out[8..16].copy_from_slice(&seq.to_be_bytes());
    out
}

/// Decrypts an HLS `METHOD=AES-128` segment using Windows CNG (`BCryptDecrypt`).
pub fn decrypt_hls_aes128_segment(
    key: &[u8; 16],
    iv: &[u8; 16],
    ciphertext: &[u8],
) -> Result<Vec<u8>, MediaError> {
    crate::platform::decrypt_aes128_cbc_pkcs7(key, iv, ciphertext)
        .map_err(MediaError::InvalidFormat)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaVideoOption {
    pub id: String,
    pub label: String,
    pub url: String,
    pub bandwidth: Option<u64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub codecs: Option<String>,
    pub audio_group: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaAudioOption {
    pub id: String,
    pub label: String,
    pub language: Option<String>,
    pub url: Option<String>,
    pub is_default: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaSubtitleOption {
    pub label: String,
    pub language: Option<String>,
    pub url: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaInspection {
    pub kind: String, // "hls" | "dash" | "ytdlp"
    pub title: Option<String>,
    pub video_options: Vec<MediaVideoOption>,
    pub audio_options: Vec<MediaAudioOption>,
    pub subtitle_options: Vec<MediaSubtitleOption>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaSelection {
    pub media_kind: Option<String>,
    pub video_id: Option<String>,
    pub video_url: Option<String>,
    pub audio_id: Option<String>,
    pub audio_url: Option<String>,
    pub download_subtitles: bool,
    pub subtitle_langs: Vec<String>,
}

pub fn inspect_hls_manifest(body: &str, base_url: &str) -> Result<MediaInspection, MediaError> {
    let parsed = parse_hls(body, base_url)?;
    match parsed {
        HlsPlaylist::Master { variants, tracks } => {
            let mut video_options: Vec<MediaVideoOption> = variants
                .into_iter()
                .enumerate()
                .map(|(idx, v)| {
                    let res = match (v.width, v.height) {
                        (Some(w), Some(h)) => format!("{h}p ({w}x{h})"),
                        (None, Some(h)) => format!("{h}p"),
                        _ => v.name.clone().unwrap_or_else(|| format!("Stream #{}", idx + 1)),
                    };
                    let label = match v.bandwidth {
                        Some(bw) if bw > 0 => format!("{res} · {:.1} Mbps", bw as f64 / 1_000_000.0),
                        _ => res,
                    };
                    MediaVideoOption {
                        id: format!("v{idx}"),
                        label,
                        url: v.url,
                        bandwidth: v.bandwidth,
                        width: v.width,
                        height: v.height,
                        codecs: v.codecs,
                        audio_group: v.audio_group,
                    }
                })
                .collect();
            video_options.sort_by(|a, b| {
                (b.height.unwrap_or(0), b.bandwidth.unwrap_or(0))
                    .cmp(&(a.height.unwrap_or(0), a.bandwidth.unwrap_or(0)))
            });
            let audio_options = tracks
                .iter()
                .enumerate()
                .filter(|(_, t)| t.media_type.eq_ignore_ascii_case("AUDIO"))
                .map(|(idx, t)| MediaAudioOption {
                    id: format!("a{idx}"),
                    label: t
                        .name
                        .clone()
                        .or_else(|| t.language.clone())
                        .unwrap_or_else(|| format!("Audio #{}", idx + 1)),
                    language: t.language.clone(),
                    url: t.url.clone(),
                    is_default: t.is_default,
                })
                .collect();
            let subtitle_options = tracks
                .iter()
                .filter(|t| t.media_type.eq_ignore_ascii_case("SUBTITLES"))
                .map(|t| MediaSubtitleOption {
                    label: t
                        .name
                        .clone()
                        .or_else(|| t.language.clone())
                        .unwrap_or_else(|| "Subtitles".into()),
                    language: t.language.clone(),
                    url: t.url.clone(),
                })
                .collect();
            Ok(MediaInspection {
                kind: "hls".into(),
                title: None,
                video_options,
                audio_options,
                subtitle_options,
            })
        }
        HlsPlaylist::Media { .. } => Ok(MediaInspection {
            kind: "hls".into(),
            title: None,
            video_options: vec![MediaVideoOption {
                id: "default".into(),
                label: "Default stream".into(),
                url: base_url.into(),
                bandwidth: None,
                width: None,
                height: None,
                codecs: None,
                audio_group: None,
            }],
            audio_options: Vec::new(),
            subtitle_options: Vec::new(),
        }),
    }
}

pub fn inspect_dash_manifest(xml: &str, base_url: &str) -> Result<MediaInspection, MediaError> {
    let parsed = parse_dash(xml, base_url)?;
    let mut video_options = Vec::new();
    let mut audio_options = Vec::new();
    for rep in parsed.representations {
        let is_audio = rep
            .mime_type
            .as_deref()
            .is_some_and(|m| m.starts_with("audio/"));
        if is_audio {
            let label = match rep.bandwidth {
                Some(bw) => format!("{} · {} kbps", rep.id, bw / 1000),
                None => rep.id.clone(),
            };
            audio_options.push(MediaAudioOption {
                id: rep.id,
                label,
                language: None,
                url: None,
                is_default: false,
            });
        } else {
            let res = match (rep.width, rep.height) {
                (Some(w), Some(h)) => format!("{h}p ({w}x{h})"),
                (None, Some(h)) => format!("{h}p"),
                _ => rep.id.clone(),
            };
            let label = match rep.bandwidth {
                Some(bw) if bw > 0 => format!("{res} · {:.1} Mbps", bw as f64 / 1_000_000.0),
                _ => res,
            };
            video_options.push(MediaVideoOption {
                id: rep.id,
                label,
                url: base_url.into(),
                bandwidth: rep.bandwidth,
                width: rep.width,
                height: rep.height,
                codecs: rep.codecs,
                audio_group: None,
            });
        }
    }
    video_options.sort_by(|a, b| {
        (b.height.unwrap_or(0), b.bandwidth.unwrap_or(0))
            .cmp(&(a.height.unwrap_or(0), a.bandwidth.unwrap_or(0)))
    });
    Ok(MediaInspection {
        kind: "dash".into(),
        title: None,
        video_options,
        audio_options,
        subtitle_options: Vec::new(),
    })
}

/// Copies the query string from `base_url` onto `resolved` ONLY when `resolved` has no query
/// AND shares the exact same `(scheme, host, port)` origin (prevents token leakage).
pub fn apply_query_if_same_origin(base_url: &str, resolved: &str) -> String {
    let (Ok(base), Ok(mut target)) = (Url::parse(base_url), Url::parse(resolved)) else {
        return resolved.to_string();
    };
    if target.query().is_some() {
        return resolved.to_string();
    }
    let Some(base_query) = base.query() else {
        return resolved.to_string();
    };
    if same_origin(&base, &target) {
        target.set_query(Some(base_query));
        target.to_string()
    } else {
        resolved.to_string()
    }
}

fn same_origin(a: &Url, b: &Url) -> bool {
    a.scheme().eq_ignore_ascii_case(b.scheme())
        && a.host_str().map(|h| h.to_ascii_lowercase())
            == b.host_str().map(|h| h.to_ascii_lowercase())
        && a.port_or_known_default() == b.port_or_known_default()
}

fn resolve_media_url(base_url: &str, raw_ref: &str) -> String {
    let resolved = Url::parse(base_url)
        .ok()
        .and_then(|b| b.join(raw_ref).ok())
        .map(|u| u.to_string())
        .unwrap_or_else(|| raw_ref.to_string());
    apply_query_if_same_origin(base_url, &resolved)
}

/// Pure-Rust HLS `.m3u8` parser supporting master & media playlists.
pub fn parse_hls(body: &str, base_url: &str) -> Result<HlsPlaylist, MediaError> {
    if body.len() > MAX_MANIFEST_BYTES {
        return Err(MediaError::TooLarge("HLS manifest > 32 MiB"));
    }
    let clean = body.strip_prefix('\u{feff}').unwrap_or(body);
    let mut lines = clean
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty());

    let Some(first) = lines.next() else {
        return Err(MediaError::InvalidFormat("Boş m3u8 içeriği".into()));
    };
    if first != "#EXTM3U" {
        return Err(MediaError::InvalidFormat("#EXTM3U başlığı eksik".into()));
    }

    let mut is_master = false;
    let mut variants = Vec::new();
    let mut tracks = Vec::new();
    let mut pending_stream_inf: Option<HashMap<String, String>> = None;

    let mut target_duration: Option<f64> = None;
    let mut is_vod = false;
    let mut segments: Vec<HlsSegment> = Vec::new();
    let mut total_url_bytes: usize = 0;

    let mut pending_duration: Option<f64> = None;
    let mut pending_byterange: Option<ByteRange> = None;
    let mut prev_seg_end: HashMap<String, u64> = HashMap::new();
    let mut pending_discontinuity = false;
    let mut current_key: Option<HlsKey> = None;
    let mut current_map: Option<HlsInitMap> = None;
    let mut prev_map_end: u64 = 0;

    for line in lines {
        if let Some(rest) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            is_master = true;
            pending_stream_inf = Some(parse_hls_attrs(rest));
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXT-X-MEDIA:") {
            is_master = true;
            let attrs = parse_hls_attrs(rest);
            let url = attrs.get("URI").map(|u| resolve_media_url(base_url, u));
            tracks.push(HlsMediaTrack {
                media_type: attrs.get("TYPE").cloned().unwrap_or_default(),
                group_id: attrs.get("GROUP-ID").cloned(),
                name: attrs.get("NAME").cloned(),
                language: attrs.get("LANGUAGE").cloned(),
                url,
                is_default: attrs
                    .get("DEFAULT")
                    .map(|v| v.eq_ignore_ascii_case("YES"))
                    .unwrap_or(false),
            });
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXT-X-TARGETDURATION:") {
            target_duration = rest.trim().parse::<f64>().ok();
            continue;
        }
        if line == "#EXT-X-ENDLIST" {
            is_vod = true;
            continue;
        }
        // Exact tag match so `#EXT-X-DISCONTINUITY-SEQUENCE:` is NEVER mistaken for `#EXT-X-DISCONTINUITY`.
        if line == "#EXT-X-DISCONTINUITY" {
            pending_discontinuity = true;
            continue;
        }
        if line.starts_with("#EXT-X-DISCONTINUITY-SEQUENCE:") {
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXTINF:") {
            let dur_part = rest.split(',').next().unwrap_or("").trim();
            pending_duration = dur_part.parse::<f64>().ok();
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXT-X-BYTERANGE:") {
            pending_byterange = parse_byterange(rest.trim(), None);
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXT-X-MAP:") {
            let attrs = parse_hls_attrs(rest);
            if let Some(uri) = attrs.get("URI") {
                let url = resolve_media_url(base_url, uri);
                let br = attrs
                    .get("BYTERANGE")
                    .and_then(|b| parse_byterange(b, Some(prev_map_end)));
                if let Some(ref range) = br {
                    prev_map_end = range.offset.saturating_add(range.length);
                }
                current_map = Some(HlsInitMap { url, byte_range: br });
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXT-X-KEY:") {
            let attrs = parse_hls_attrs(rest);
            let method = attrs
                .get("METHOD")
                .map(|m| m.to_ascii_uppercase())
                .unwrap_or_default();
            if method == "NONE" {
                current_key = None;
            } else if method.starts_with("SAMPLE-AES") {
                return Err(MediaError::DrmProtected(method));
            } else if method == "AES-128" {
                let uri = attrs.get("URI").map(|u| resolve_media_url(base_url, u));
                let iv = attrs.get("IV").cloned();
                current_key = Some(HlsKey { method, uri, iv });
            } else if !method.is_empty() {
                return Err(MediaError::DrmProtected(method));
            }
            continue;
        }
        if line.starts_with('#') {
            continue;
        }

        // URI line
        let resolved = resolve_media_url(base_url, line);
        if let Some(attrs) = pending_stream_inf.take() {
            let (width, height) = attrs
                .get("RESOLUTION")
                .and_then(|r| {
                    let (w, h) = r.split_once('x')?;
                    Some((w.parse().ok()?, h.parse().ok()?))
                })
                .map(|(w, h)| (Some(w), Some(h)))
                .unwrap_or((None, None));
            variants.push(HlsVariant {
                url: resolved,
                bandwidth: attrs.get("BANDWIDTH").and_then(|b| b.parse().ok()),
                width,
                height,
                codecs: attrs.get("CODECS").cloned(),
                name: attrs.get("NAME").cloned(),
                audio_group: attrs.get("AUDIO").cloned(),
            });
            continue;
        }

        if segments.len() >= MAX_SEGMENTS {
            return Err(MediaError::TooLarge("HLS segment sayısı > 200_000"));
        }
        total_url_bytes = total_url_bytes.saturating_add(resolved.len());
        if total_url_bytes > MAX_TRACK_URL_BYTES {
            return Err(MediaError::TooLarge("HLS toplam URL boyutu > 64 MiB"));
        }

        // Single-segment scope for `#EXT-X-BYTERANGE`, resolving implicit offset against previous end of same URI.
        let byte_range = pending_byterange.take().map(|br| {
            let offset = if br.offset == u64::MAX {
                *prev_seg_end.get(&resolved).unwrap_or(&0)
            } else {
                br.offset
            };
            let resolved_br = ByteRange {
                offset,
                length: br.length,
            };
            prev_seg_end.insert(resolved.clone(), offset.saturating_add(br.length));
            resolved_br
        });

        segments.push(HlsSegment {
            url: resolved,
            duration: pending_duration.take().unwrap_or(0.0),
            byte_range,
            discontinuity: std::mem::take(&mut pending_discontinuity),
            key: current_key.clone(),
            init_map: current_map.clone(),
        });
    }

    if is_master {
        Ok(HlsPlaylist::Master { variants, tracks })
    } else {
        let single_file_byterange = detect_single_file_byterange(&segments);
        Ok(HlsPlaylist::Media {
            target_duration,
            is_vod,
            segments,
            single_file_byterange,
        })
    }
}

fn detect_single_file_byterange(segments: &[HlsSegment]) -> Option<String> {
    let first = segments.first()?;
    first.byte_range.as_ref()?;
    let url = &first.url;
    if segments
        .iter()
        .all(|s| &s.url == url && s.byte_range.is_some())
    {
        Some(url.clone())
    } else {
        None
    }
}

fn parse_byterange(spec: &str, default_offset: Option<u64>) -> Option<ByteRange> {
    let (len_s, off_s) = match spec.split_once('@') {
        Some((l, o)) => (l.trim(), Some(o.trim())),
        None => (spec.trim(), None),
    };
    let length: u64 = len_s.parse().ok()?;
    let offset = match off_s {
        Some(o) => o.parse::<u64>().ok()?,
        None => default_offset.unwrap_or(u64::MAX),
    };
    Some(ByteRange { offset, length })
}

fn parse_hls_attrs(input: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b',' || bytes[i] == b'\t') {
            i += 1;
        }
        let key_start = i;
        while i < bytes.len() && bytes[i] != b'=' && bytes[i] != b',' {
            i += 1;
        }
        let key = input[key_start..i].trim().to_ascii_uppercase();
        if i >= bytes.len() || bytes[i] != b'=' {
            continue;
        }
        i += 1; // skip '='
        let val = if i < bytes.len() && bytes[i] == b'"' {
            i += 1;
            let val_start = i;
            while i < bytes.len() && bytes[i] != b'"' {
                i += 1;
            }
            let v = input[val_start..i].to_string();
            if i < bytes.len() {
                i += 1;
            }
            v
        } else {
            let val_start = i;
            while i < bytes.len() && bytes[i] != b',' {
                i += 1;
            }
            input[val_start..i].trim().to_string()
        };
        if !key.is_empty() {
            map.insert(key, val);
        }
    }
    map
}

// =========================================================================
// Pure-Rust Safe DASH (.mpd) Parser (zero external XML deps, blocks XXE)
// =========================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DashSegment {
    pub url: String,
    pub byte_range: Option<ByteRange>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DashRepresentation {
    pub id: String,
    pub mime_type: Option<String>,
    pub codecs: Option<String>,
    pub bandwidth: Option<u64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub init_url: Option<String>,
    pub segments: Vec<DashSegment>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DashManifest {
    pub representations: Vec<DashRepresentation>,
}

#[derive(Debug, Clone)]
struct XmlNode {
    name: String,
    attrs: HashMap<String, String>,
    text: String,
    children: Vec<XmlNode>,
}

impl XmlNode {
    fn local_name(&self) -> &str {
        self.name.rsplit(':').next().unwrap_or(&self.name)
    }

    fn attr(&self, key: &str) -> Option<&str> {
        self.attrs.get(key).map(String::as_str)
    }

    fn child(&self, local: &str) -> Option<&XmlNode> {
        self.children.iter().find(|c| c.local_name() == local)
    }

    fn children_named<'a>(&'a self, local: &'a str) -> impl Iterator<Item = &'a XmlNode> {
        self.children.iter().filter(move |c| c.local_name() == local)
    }
}

/// Pure-Rust DASH `.mpd` parser that hard-blocks `<!DOCTYPE`/`<!ENTITY` (XXE/billion-laughs),
/// rejects `type="dynamic"` live manifests, and detects `<ContentProtection>` DRM.
pub fn parse_dash(xml: &str, base_url: &str) -> Result<DashManifest, MediaError> {
    if xml.len() > MAX_MANIFEST_BYTES {
        return Err(MediaError::TooLarge("DASH manifest > 32 MiB"));
    }
    let clean = xml.strip_prefix('\u{feff}').unwrap_or(xml);
    let upper = clean.to_ascii_uppercase();
    if upper.contains("<!DOCTYPE") || upper.contains("<!ENTITY") {
        return Err(MediaError::UnsafeXml("DOCTYPE/ENTITY yasaktır"));
    }

    let root = parse_xml_minimal(clean)?;
    if root.local_name() != "MPD" {
        return Err(MediaError::InvalidFormat("Kök element MPD değil".into()));
    }
    if root
        .attr("type")
        .map(|t| t.eq_ignore_ascii_case("dynamic"))
        .unwrap_or(false)
    {
        return Err(MediaError::LiveStreamUnsupported);
    }

    let mpd_base = apply_base_url(base_url, &root);
    let mpd_duration = root
        .attr("mediaPresentationDuration")
        .and_then(parse_iso8601_duration);
    let mut representations = Vec::new();
    let mut total_url_bytes = 0usize;

    for period in root.children_named("Period") {
        let period_base = apply_base_url(&mpd_base, period);
        let period_duration = period
            .attr("duration")
            .and_then(parse_iso8601_duration)
            .or(mpd_duration);
        let period_template = period.child("SegmentTemplate");
        let period_list = period.child("SegmentList");

        for adapt in period.children_named("AdaptationSet") {
            if adapt.child("ContentProtection").is_some() {
                return Err(MediaError::DrmProtected("DASH ContentProtection".into()));
            }
            let adapt_base = apply_base_url(&period_base, adapt);
            let adapt_template = adapt.child("SegmentTemplate").or(period_template);
            let adapt_list = adapt.child("SegmentList").or(period_list);

            for rep in adapt.children_named("Representation") {
                if rep.child("ContentProtection").is_some() {
                    return Err(MediaError::DrmProtected("DASH ContentProtection".into()));
                }
                let rep_id = rep.attr("id").unwrap_or("0").to_string();
                let rep_base = apply_base_url(&adapt_base, rep);
                let bw = rep.attr("bandwidth").and_then(|s| s.parse::<u64>().ok());
                let width = rep
                    .attr("width")
                    .or_else(|| adapt.attr("width"))
                    .and_then(|s| s.parse().ok());
                let height = rep
                    .attr("height")
                    .or_else(|| adapt.attr("height"))
                    .and_then(|s| s.parse().ok());
                let mime_type = rep
                    .attr("mimeType")
                    .or_else(|| adapt.attr("mimeType"))
                    .map(str::to_string);
                let codecs = rep
                    .attr("codecs")
                    .or_else(|| adapt.attr("codecs"))
                    .map(str::to_string);

                let (init_url, segs) = if let Some(tpl) = rep.child("SegmentTemplate").or(adapt_template) {
                    expand_segment_template(tpl, &rep_base, &rep_id, bw, period_duration)?
                } else if let Some(list) = rep.child("SegmentList").or(adapt_list) {
                    expand_segment_list(list, &rep_base)?
                } else if let Some(sb) = rep.child("SegmentBase") {
                    let init_br = sb.child("Initialization").and_then(|n| n.attr("range")).and_then(parse_dash_range);
                    let index_br = sb.attr("indexRange").and_then(parse_dash_range);
                    let _ = (init_br, index_br);
                    (
                        None,
                        vec![DashSegment {
                            url: rep_base.clone(),
                            byte_range: None,
                        }],
                    )
                } else {
                    (
                        None,
                        vec![DashSegment {
                            url: rep_base.clone(),
                            byte_range: None,
                        }],
                    )
                };

                if segs.len() > MAX_SEGMENTS {
                    return Err(MediaError::TooLarge("DASH segment sayısı > 200_000"));
                }
                for s in &segs {
                    total_url_bytes = total_url_bytes.saturating_add(s.url.len());
                    if total_url_bytes > MAX_TRACK_URL_BYTES {
                        return Err(MediaError::TooLarge("DASH toplam URL boyutu > 64 MiB"));
                    }
                }

                representations.push(DashRepresentation {
                    id: rep_id,
                    mime_type,
                    codecs,
                    bandwidth: bw,
                    width,
                    height,
                    init_url,
                    segments: segs,
                });
            }
        }
    }

    Ok(DashManifest { representations })
}

fn apply_base_url(parent: &str, node: &XmlNode) -> String {
    if let Some(base_node) = node.child("BaseURL") {
        let txt = base_node.text.trim();
        if !txt.is_empty() {
            return resolve_media_url(parent, txt);
        }
    }
    parent.to_string()
}

fn expand_segment_template(
    tpl: &XmlNode,
    base_url: &str,
    rep_id: &str,
    bandwidth: Option<u64>,
    period_duration_secs: Option<f64>,
) -> Result<(Option<String>, Vec<DashSegment>), MediaError> {
    let init_url = tpl.attr("initialization").map(|pat| {
        let sub = replace_dash_vars(pat, rep_id, bandwidth, None, None);
        resolve_media_url(base_url, &sub)
    });
    let Some(media_pat) = tpl.attr("media") else {
        return Ok((init_url, Vec::new()));
    };

    let start_number: u64 = tpl
        .attr("startNumber")
        .and_then(|s| s.parse().ok())
        .unwrap_or(1);

    let mut segments = Vec::new();
    if let Some(timeline) = tpl.child("SegmentTimeline") {
        let mut current_time = 0u64;
        let mut number = start_number;
        for s_node in timeline.children_named("S") {
            if let Some(t) = s_node.attr("t").and_then(|v| v.parse::<u64>().ok()) {
                current_time = t;
            }
            let d = s_node
                .attr("d")
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(0);
            let r_raw = s_node
                .attr("r")
                .and_then(|v| v.parse::<i64>().ok())
                .unwrap_or(0);
            if r_raw < 0 {
                return Err(MediaError::LiveStreamUnsupported);
            }
            let count = (r_raw as u64).saturating_add(1);
            if (segments.len() as u64).saturating_add(count) > MAX_SEGMENTS as u64 {
                return Err(MediaError::TooLarge("DASH SegmentTimeline > 200_000"));
            }
            for _ in 0..count {
                let rel = replace_dash_vars(media_pat, rep_id, bandwidth, Some(number), Some(current_time));
                segments.push(DashSegment {
                    url: resolve_media_url(base_url, &rel),
                    byte_range: None,
                });
                current_time = current_time.saturating_add(d);
                number = number.saturating_add(1);
            }
        }
    } else {
        // Duration-based VOD SegmentTemplate: compute count from mediaPresentationDuration / (duration/timescale).
        let timescale: f64 = tpl
            .attr("timescale")
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|v| *v > 0.0)
            .unwrap_or(1.0);
        let seg_dur: Option<f64> = tpl
            .attr("duration")
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|v| *v > 0.0);
        let count: u64 = match (period_duration_secs, seg_dur) {
            (Some(total_s), Some(dur)) => {
                let seg_s = dur / timescale;
                if seg_s > 0.0 {
                    ((total_s / seg_s).ceil() as u64).clamp(1, MAX_SEGMENTS as u64)
                } else {
                    1
                }
            }
            _ => 1,
        };
        let dur_ticks = seg_dur.map(|d| d as u64).unwrap_or(0);
        for offset in 0..count {
            let num = start_number.saturating_add(offset);
            let time = offset.saturating_mul(dur_ticks);
            let rel = replace_dash_vars(media_pat, rep_id, bandwidth, Some(num), Some(time));
            segments.push(DashSegment {
                url: resolve_media_url(base_url, &rel),
                byte_range: None,
            });
        }
    }

    Ok((init_url, segments))
}

fn expand_segment_list(
    list: &XmlNode,
    base_url: &str,
) -> Result<(Option<String>, Vec<DashSegment>), MediaError> {
    let init_url = list
        .child("Initialization")
        .and_then(|n| n.attr("sourceURL"))
        .map(|s| resolve_media_url(base_url, s));

    let mut segments = Vec::new();
    for su in list.children_named("SegmentURL") {
        if segments.len() >= MAX_SEGMENTS {
            return Err(MediaError::TooLarge("DASH SegmentList > 200_000"));
        }
        let media = su.attr("media").unwrap_or("");
        let url = if media.is_empty() {
            base_url.to_string()
        } else {
            resolve_media_url(base_url, media)
        };
        let byte_range = su.attr("mediaRange").and_then(parse_dash_range);
        segments.push(DashSegment { url, byte_range });
    }
    Ok((init_url, segments))
}

fn parse_dash_range(range: &str) -> Option<ByteRange> {
    let (start_s, end_s) = range.trim().split_once('-')?;
    let start: u64 = start_s.trim().parse().ok()?;
    let end: u64 = end_s.trim().parse().ok()?;
    if end < start {
        return None;
    }
    Some(ByteRange {
        offset: start,
        length: end - start + 1,
    })
}

fn replace_dash_vars(
    pattern: &str,
    rep_id: &str,
    bandwidth: Option<u64>,
    number: Option<u64>,
    time: Option<u64>,
) -> String {
    let mut out = String::with_capacity(pattern.len() + 16);
    let mut rest = pattern;
    while let Some(start) = rest.find('$') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('$') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let token = &after[..end];
        if token.is_empty() {
            out.push('$');
        } else if token == "RepresentationID" {
            out.push_str(rep_id);
        } else if token == "Bandwidth" {
            out.push_str(&bandwidth.unwrap_or(0).to_string());
        } else if let Some(val) = format_dash_num_token(token, "Number", number) {
            out.push_str(&val);
        } else if let Some(val) = format_dash_num_token(token, "Time", time) {
            out.push_str(&val);
        } else {
            out.push('$');
            out.push_str(token);
            out.push('$');
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

fn format_dash_num_token(token: &str, prefix: &str, value: Option<u64>) -> Option<String> {
    if token == prefix {
        return Some(value.unwrap_or(0).to_string());
    }
    let fmt = token.strip_prefix(prefix)?.strip_prefix('%')?;
    let digits = fmt.strip_suffix('d')?;
    let width: usize = digits.parse().ok()?;
    if width > 20 {
        return None;
    }
    let val = value.unwrap_or(0);
    Some(format!("{val:0width$}"))
}

fn parse_xml_minimal(input: &str) -> Result<XmlNode, MediaError> {
    let mut stack: Vec<XmlNode> = Vec::new();
    let mut root: Option<XmlNode> = None;
    let bytes = input.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] == b'<' {
            if input[i..].starts_with("<!--") {
                let end = input[i + 4..]
                    .find("-->")
                    .ok_or_else(|| MediaError::InvalidFormat("Kapatılmamış XML yorumu".into()))?;
                i += 4 + end + 3;
                continue;
            }
            if input[i..].starts_with("<?") {
                let end = input[i + 2..]
                    .find("?>")
                    .ok_or_else(|| MediaError::InvalidFormat("Kapatılmamış XML bildirim".into()))?;
                i += 2 + end + 2;
                continue;
            }
            if input[i..].starts_with("<![CDATA[") {
                let end = input[i + 9..]
                    .find("]]>")
                    .ok_or_else(|| MediaError::InvalidFormat("Kapatılmamış CDATA".into()))?;
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(&input[i + 9..i + 9 + end]);
                }
                i += 9 + end + 3;
                continue;
            }
            if input[i..].starts_with("</") {
                let end = find_tag_end(input, i + 2)?;
                let close_name = input[i + 2..end].trim();
                let node = stack
                    .pop()
                    .ok_or_else(|| MediaError::InvalidFormat(format!("Fazla kapanış: {close_name}")))?;
                if node.name != close_name {
                    return Err(MediaError::InvalidFormat(format!(
                        "Etiket uyuşmazlığı: {} != {}",
                        node.name, close_name
                    )));
                }
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(node);
                } else {
                    root = Some(node);
                }
                i = end + 1;
                continue;
            }

            let end = find_tag_end(input, i + 1)?;
            let inside = input[i + 1..end].trim();
            let (body, self_closing) = if let Some(stripped) = inside.strip_suffix('/') {
                (stripped.trim(), true)
            } else {
                (inside, false)
            };
            let (name, attrs) = parse_xml_start_tag(body)?;
            let node = XmlNode {
                name,
                attrs,
                text: String::new(),
                children: Vec::new(),
            };
            if self_closing {
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(node);
                } else {
                    root = Some(node);
                }
            } else {
                if stack.len() > 64 {
                    return Err(MediaError::UnsafeXml("XML derinlik sınırı aşıldı"));
                }
                stack.push(node);
            }
            i = end + 1;
        } else {
            let next_lt = input[i..].find('<').map(|p| i + p).unwrap_or(input.len());
            if let Some(top) = stack.last_mut() {
                top.text.push_str(&decode_xml_entities(&input[i..next_lt]));
            }
            i = next_lt;
        }
    }

    if !stack.is_empty() {
        return Err(MediaError::InvalidFormat("Kapatılmamış XML etiketi".into()));
    }
    root.ok_or_else(|| MediaError::InvalidFormat("XML kök elementi yok".into()))
}

fn find_tag_end(input: &str, start: usize) -> Result<usize, MediaError> {
    let bytes = input.as_bytes();
    let mut i = start;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'>' => return Ok(i),
            None => {}
        }
        i += 1;
    }
    Err(MediaError::InvalidFormat("Kapatılmamış XML etiketi".into()))
}

fn parse_xml_start_tag(body: &str) -> Result<(String, HashMap<String, String>), MediaError> {
    let bytes = body.as_bytes();
    let mut i = 0;
    while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    let name = body[..i].to_string();
    if name.is_empty() {
        return Err(MediaError::InvalidFormat("Boş XML etiket adı".into()));
    }
    let mut attrs = HashMap::new();
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let k_start = i;
        while i < bytes.len() && bytes[i] != b'=' && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let key = body[k_start..i].to_string();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let q = bytes[i];
        if q != b'"' && q != b'\'' {
            return Err(MediaError::InvalidFormat("Tırnaksız XML özniteliği".into()));
        }
        i += 1;
        let v_start = i;
        while i < bytes.len() && bytes[i] != q {
            i += 1;
        }
        let val = decode_xml_entities(&body[v_start..i]);
        if i < bytes.len() {
            i += 1;
        }
        attrs.insert(key, val);
    }
    Ok((name, attrs))
}

fn decode_xml_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let Some(semi) = after.find(';') else {
            out.push('&');
            rest = after;
            continue;
        };
        let ent = &after[..semi];
        match ent {
            "amp" => out.push('&'),
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            num if num.starts_with("#x") || num.starts_with("#X") => {
                if let Ok(cp) = u32::from_str_radix(&num[2..], 16) {
                    if let Some(ch) = char::from_u32(cp) {
                        out.push(ch);
                    }
                }
            }
            num if num.starts_with('#') => {
                if let Ok(cp) = num[1..].parse::<u32>() {
                    if let Some(ch) = char::from_u32(cp) {
                        out.push(ch);
                    }
                }
            }
            _ => {
                out.push('&');
                out.push_str(ent);
                out.push(';');
            }
        }
        rest = &after[semi + 1..];
    }
    out.push_str(rest);
    out
}

// =========================================================================
// WebVTT -> UTF-8 BOM SRT Converter
// =========================================================================

#[derive(Debug, Clone)]
struct SubtitleCue {
    start_ms: i64,
    end_ms: i64,
    text: String,
}

/// Converts WebVTT subtitle content into SRT bytes prefixed with UTF-8 BOM (`EF BB BF`).
/// Handles `X-TIMESTAMP-MAP=MPEGTS:<90kHz>,LOCAL:<cue>` with 33-bit wraparound and joins
/// adjacent duplicate cues separated by `<= JOIN_GAP_MS` (40 ms).
pub fn webvtt_to_srt(vtt: &str, timeline_offset_sec: f64) -> Vec<u8> {
    let clean = vtt.strip_prefix('\u{feff}').unwrap_or(vtt).replace("\r\n", "\n");
    let mut map_offset_ms: i64 = (timeline_offset_sec * 1000.0).round() as i64;
    let mut cues: Vec<SubtitleCue> = Vec::new();

    for block in clean.split("\n\n") {
        let trimmed = block.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with("WEBVTT") || trimmed.starts_with("X-TIMESTAMP-MAP") {
            for line in trimmed.lines() {
                if let Some(delta_ms) = parse_x_timestamp_map(line.trim()) {
                    map_offset_ms = map_offset_ms.saturating_add(delta_ms);
                }
            }
            continue;
        }
        if trimmed.starts_with("NOTE") || trimmed.starts_with("STYLE") || trimmed.starts_with("REGION") {
            continue;
        }

        let lines: Vec<&str> = trimmed.lines().collect();
        let Some(timing_idx) = lines.iter().position(|l| l.contains("-->")) else {
            continue;
        };
        let timing_line = lines[timing_idx];
        let Some((start_s, end_part)) = timing_line.split_once("-->") else {
            continue;
        };
        let end_s = end_part.split_whitespace().next().unwrap_or("");
        let (Some(raw_start), Some(raw_end)) = (parse_vtt_time_ms(start_s.trim()), parse_vtt_time_ms(end_s.trim())) else {
            continue;
        };
        let start_ms = raw_start.saturating_add(map_offset_ms).max(0);
        let end_ms = raw_end.saturating_add(map_offset_ms).max(start_ms);
        let text = lines[timing_idx + 1..].join("\n").trim().to_string();
        if text.is_empty() {
            continue;
        }

        if let Some(prev) = cues.last_mut() {
            if prev.text == text && start_ms - prev.end_ms <= JOIN_GAP_MS && start_ms >= prev.start_ms {
                prev.end_ms = prev.end_ms.max(end_ms);
                continue;
            }
        }
        cues.push(SubtitleCue {
            start_ms,
            end_ms,
            text,
        });
    }

    let mut out: Vec<u8> = vec![0xEF, 0xBB, 0xBF];
    for (idx, cue) in cues.iter().enumerate() {
        let entry = format!(
            "{}\r\n{} --> {}\r\n{}\r\n\r\n",
            idx + 1,
            format_srt_time_ms(cue.start_ms),
            format_srt_time_ms(cue.end_ms),
            cue.text.replace('\n', "\r\n"),
        );
        out.extend_from_slice(entry.as_bytes());
    }
    out
}

fn parse_x_timestamp_map(line: &str) -> Option<i64> {
    let rest = line.strip_prefix("X-TIMESTAMP-MAP=")?;
    let mut mpegts: Option<u64> = None;
    let mut local_ms: Option<i64> = None;
    for part in rest.split(',') {
        let trimmed = part.trim();
        if let Some(v) = trimmed.strip_prefix("MPEGTS:") {
            mpegts = v.trim().parse::<u64>().ok().map(|t| t % MPEGTS_WRAP);
        } else if let Some(v) = trimmed.strip_prefix("LOCAL:") {
            local_ms = parse_vtt_time_ms(v.trim());
        }
    }
    let ts_ms = (mpegts? as f64 / 90.0).round() as i64;
    Some(ts_ms.saturating_sub(local_ms.unwrap_or(0)))
}

fn parse_vtt_time_ms(s: &str) -> Option<i64> {
    let parts: Vec<&str> = s.split(':').collect();
    let (h, m, sec_ms) = match parts.as_slice() {
        [mm, ss] => (0i64, mm.parse::<i64>().ok()?, *ss),
        [hh, mm, ss] => (hh.parse::<i64>().ok()?, mm.parse::<i64>().ok()?, *ss),
        _ => return None,
    };
    let (sec_s, ms_s) = sec_ms.split_once('.').unwrap_or((sec_ms, "0"));
    if !ms_s.is_ascii() {
        return None;
    }
    let sec: i64 = sec_s.parse().ok()?;
    let ms_padded = format!("{:0<3}", &ms_s[..ms_s.len().min(3)]);
    let ms: i64 = ms_padded.parse().ok()?;
    Some(((h * 3600) + (m * 60) + sec) * 1000 + ms)
}

fn format_srt_time_ms(total_ms: i64) -> String {
    let clamped = total_ms.max(0);
    let hours = clamped / 3_600_000;
    let mins = (clamped % 3_600_000) / 60_000;
    let secs = (clamped % 60_000) / 1000;
    let ms = clamped % 1000;
    format!("{hours:02}:{mins:02}:{secs:02},{ms:03}")
}

/// Non-destructive fallback writing a local `index.m3u8` referencing downloaded segment files.
pub fn write_local_playlist_folder(dir: &Path, segments: &[PathBuf]) -> io::Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let playlist_path = dir.join("index.m3u8");
    let mut file = File::create(&playlist_path)?;
    writeln!(file, "#EXTM3U")?;
    writeln!(file, "#EXT-X-VERSION:3")?;
    writeln!(file, "#EXT-X-TARGETDURATION:10")?;
    writeln!(file, "#EXT-X-MEDIA-SEQUENCE:0")?;
    for seg in segments {
        let name = seg
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| seg.to_string_lossy().into_owned());
        writeln!(file, "#EXTINF:10.0,")?;
        writeln!(file, "{name}")?;
    }
    writeln!(file, "#EXT-X-ENDLIST")?;
    file.flush()?;
    Ok(playlist_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hls_bom_byterange_discontinuity_and_same_origin_query() {
        let m3u8 = "\u{feff}#EXTM3U\n\
            #EXT-X-TARGETDURATION:6\n\
            #EXT-X-DISCONTINUITY-SEQUENCE:2\n\
            #EXT-X-MAP:URI=\"init.mp4\",BYTERANGE=\"100@0\"\n\
            #EXT-X-BYTERANGE:500@100\n\
            #EXTINF:6.0,\n\
            video.mp4\n\
            #EXT-X-BYTERANGE:400\n\
            #EXTINF:6.0,\n\
            video.mp4\n\
            #EXT-X-DISCONTINUITY\n\
            #EXTINF:4.0,\n\
            https://other.cdn.example/seg3.ts\n\
            #EXT-X-ENDLIST\n";

        let parsed = parse_hls(m3u8, "https://origin.example/v/master.m3u8?token=secret").unwrap();
        match parsed {
            HlsPlaylist::Media {
                is_vod,
                segments,
                single_file_byterange,
                ..
            } => {
                assert!(is_vod);
                assert_eq!(segments.len(), 3);
                assert!(single_file_byterange.is_none()); // seg 3 is different URL

                // Same-origin token propagated to video.mp4, NOT to other.cdn.example!
                assert_eq!(
                    segments[0].url,
                    "https://origin.example/v/video.mp4?token=secret"
                );
                assert_eq!(segments[0].byte_range, Some(ByteRange { offset: 100, length: 500 }));
                assert!(!segments[0].discontinuity);

                assert_eq!(segments[1].byte_range, Some(ByteRange { offset: 600, length: 400 }));
                assert!(!segments[1].discontinuity);

                assert_eq!(segments[2].url, "https://other.cdn.example/seg3.ts");
                assert!(segments[2].byte_range.is_none()); // single-segment scope reset!
                assert!(segments[2].discontinuity);
            }
            _ => panic!("expected Media playlist"),
        }
    }

    #[test]
    fn hls_rejects_sample_aes_and_parses_master() {
        let drm = "#EXTM3U\n#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"skd://x\"\n#EXTINF:4.0,\na.ts\n";
        assert!(matches!(
            parse_hls(drm, "https://ex.com/p.m3u8"),
            Err(MediaError::DrmProtected(_))
        ));

        let master = "#EXTM3U\n\
            #EXT-X-STREAM-INF:BANDWIDTH=1500000,RESOLUTION=1280x720,CODECS=\"avc1.4d401f\"\n\
            720p.m3u8\n";
        match parse_hls(master, "https://ex.com/master.m3u8").unwrap() {
            HlsPlaylist::Master { variants, .. } => {
                assert_eq!(variants.len(), 1);
                assert_eq!(variants[0].height, Some(720));
                assert_eq!(variants[0].url, "https://ex.com/720p.m3u8");
            }
            _ => panic!("expected Master playlist"),
        }
    }

    #[test]
    fn dash_blocks_xxe_dynamic_and_drm_and_parses_timeline() {
        let xxe = "<!DOCTYPE foo [<!ENTITY xxe SYSTEM \"file:///etc/passwd\">]><MPD/>";
        assert!(matches!(
            parse_dash(xxe, "https://ex.com/m.mpd"),
            Err(MediaError::UnsafeXml(_))
        ));

        let live = "<MPD type=\"dynamic\"></MPD>";
        assert!(matches!(
            parse_dash(live, "https://ex.com/m.mpd"),
            Err(MediaError::LiveStreamUnsupported)
        ));

        let drm = "<MPD type=\"static\"><Period><AdaptationSet><ContentProtection/></AdaptationSet></Period></MPD>";
        assert!(matches!(
            parse_dash(drm, "https://ex.com/m.mpd"),
            Err(MediaError::DrmProtected(_))
        ));

        let vod = r#"<MPD type="static">
            <Period>
                <BaseURL>https://ex.com/media/</BaseURL>
                <AdaptationSet mimeType="video/mp4">
                    <Representation id="v1" bandwidth="2000000" width="1920" height="1080">
                        <SegmentTemplate initialization="$RepresentationID$-init.mp4" media="$RepresentationID$-$Number%03d$.m4s" startNumber="1">
                            <SegmentTimeline>
                                <S t="0" d="1000" r="2"/>
                            </SegmentTimeline>
                        </SegmentTemplate>
                    </Representation>
                </AdaptationSet>
            </Period>
        </MPD>"#;
        let parsed = parse_dash(vod, "https://ex.com/m.mpd").unwrap();
        assert_eq!(parsed.representations.len(), 1);
        let rep = &parsed.representations[0];
        assert_eq!(rep.init_url.as_deref(), Some("https://ex.com/media/v1-init.mp4"));
        assert_eq!(rep.segments.len(), 3);
        assert_eq!(rep.segments[2].url, "https://ex.com/media/v1-003.m4s");
    }

    #[test]
    fn webvtt_to_srt_bom_and_join_gap() {
        let vtt = "\u{feff}WEBVTT\nX-TIMESTAMP-MAP=MPEGTS:90000,LOCAL:00:00:00.000\n\n\
            00:00:01.000 --> 00:00:02.000\nMerhaba dünya\n\n\
            00:00:02.030 --> 00:00:03.500\nMerhaba dünya\n";
        let srt_bytes = webvtt_to_srt(vtt, 0.0);
        assert!(srt_bytes.starts_with(&[0xEF, 0xBB, 0xBF]));
        let text = String::from_utf8(srt_bytes[3..].to_vec()).unwrap();
        // MPEGTS 90000 / 90 = 1000 ms offset -> 2.000 -> 4.500 merged!
        assert!(text.contains("00:00:02,000 --> 00:00:04,500"));
        assert_eq!(text.matches("Merhaba dünya").count(), 1);
    }

    #[test]
    fn writes_local_playlist_folder() {
        let dir = std::env::temp_dir().join(format!("mdm-m3u8-{}", fastrand::u64(..)));
        let out = write_local_playlist_folder(
            &dir,
            &[PathBuf::from("seg0.ts"), PathBuf::from("seg1.ts")],
        )
        .unwrap();
        let content = fs::read_to_string(&out).unwrap();
        assert!(content.contains("#EXTM3U"));
        assert!(content.contains("seg0.ts"));
        assert!(content.contains("#EXT-X-ENDLIST"));
        let _ = fs::remove_dir_all(&dir);
    }
}
