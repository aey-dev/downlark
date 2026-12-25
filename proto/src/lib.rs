pub mod portable;
pub mod registration;

use std::io::{self, Read, Write};

use serde::{de, Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};

pub const PIPE_NAME: &str = r"\\.\pipe\mydownloadmanager";
pub const HOST_NAME: &str = "com.mydownloadmanager.host";
pub const MAX_IPC_FRAME: usize = 4 * 1024 * 1024;
pub const MAX_NATIVE_OUT_FRAME: usize = 1024 * 1024 - 1;

pub const FIREFOX_EXTENSION_IDS: &[&str] = &["my-download-manager@local"];
// matched with @extension (#7)
pub const CHROMIUM_EXTENSION_ID: &str = "clfbglfpfmgfdfkpkdbakicjbbhjpeen";

pub fn chromium_origin() -> String {
    format!("chrome-extension://{CHROMIUM_EXTENSION_ID}/")
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubtitleTrackDto {
    pub label: String,
    pub lang: String,
    pub url: Option<String>,
    pub vtt: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureRulesDto {
    pub enabled: bool,
    pub min_size_kb: u64,
    pub hold_to_capture: bool,
    pub excluded_sites: Vec<String>,
    pub allow_incognito: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RejectReason {
    Late,
    MinSize,
    UnsupportedUrl,
    ExcludedSite,
    IncognitoBlocked,
    HoldRequired,
    Duplicate,
    InvalidMessage,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CapturePayload {
    pub request_id: Option<String>,
    pub deadline_ms: Option<i64>,
    pub url: String,
    pub original_url: Option<String>,
    pub final_url: Option<String>,
    pub filename: Option<String>,
    pub file_size: Option<u64>,
    pub content_type: Option<String>,
    pub cookies: Option<String>,
    pub final_url_cookies: Option<String>,
    pub referrer: Option<String>,
    pub origin: Option<String>,
    pub user_agent: Option<String>,
    pub tab_id: Option<i64>,
    #[serde(default)]
    pub incognito: bool,
    pub hold_to_capture: Option<bool>,
    pub silent_add: Option<bool>,
    pub media_kind: Option<String>,
    pub manifest_body: Option<String>,
    #[serde(default)]
    pub subtitles: Vec<SubtitleTrackDto>,
    pub authorization: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IpcRequest {
    Ping,
    Hello {
        no_launch: bool,
        extension_version: Option<String>,
    },
    Show,
    Capture(Box<CapturePayload>),
    CaptureBatch {
        request_id: Option<String>,
        items: Vec<CapturePayload>,
    },
    CachePlaylist {
        tab_id: Option<i64>,
        url: String,
        body: String,
    },
}

impl Serialize for IpcRequest {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let value = match self {
            IpcRequest::Ping => {
                let mut m = Map::new();
                m.insert("type".to_string(), Value::String("ping".to_string()));
                Value::Object(m)
            }
            IpcRequest::Hello {
                no_launch,
                extension_version,
            } => {
                let mut m = Map::new();
                m.insert("type".to_string(), Value::String("hello".to_string()));
                m.insert("noLaunch".to_string(), Value::Bool(*no_launch));
                if let Some(version) = extension_version {
                    m.insert(
                        "extensionVersion".to_string(),
                        Value::String(version.clone()),
                    );
                }
                Value::Object(m)
            }
            IpcRequest::Show => {
                let mut m = Map::new();
                m.insert("type".to_string(), Value::String("show".to_string()));
                Value::Object(m)
            }
            IpcRequest::Capture(payload) => {
                let mut val = serde_json::to_value(payload).map_err(serde::ser::Error::custom)?;
                if let Some(obj) = val.as_object_mut() {
                    obj.insert("type".to_string(), Value::String("capture".to_string()));
                }
                val
            }
            IpcRequest::CaptureBatch { request_id, items } => {
                let mut m = Map::new();
                m.insert(
                    "type".to_string(),
                    Value::String("captureBatch".to_string()),
                );
                if let Some(id) = request_id {
                    m.insert("requestId".to_string(), Value::String(id.clone()));
                }
                m.insert(
                    "items".to_string(),
                    serde_json::to_value(items).map_err(serde::ser::Error::custom)?,
                );
                Value::Object(m)
            }
            IpcRequest::CachePlaylist { tab_id, url, body } => {
                let mut m = Map::new();
                m.insert(
                    "type".to_string(),
                    Value::String("cachePlaylist".to_string()),
                );
                if let Some(id) = tab_id {
                    m.insert("tabId".to_string(), Value::from(*id));
                }
                m.insert("url".to_string(), Value::String(url.clone()));
                m.insert("body".to_string(), Value::String(body.clone()));
                Value::Object(m)
            }
        };
        value.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for IpcRequest {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        parse_request_value(value).map_err(de::Error::custom)
    }
}

pub fn parse_request(bytes: &[u8]) -> Result<IpcRequest, serde_json::Error> {
    let value: Value = serde_json::from_slice(bytes)?;
    parse_request_value(value)
}

fn parse_request_value(value: Value) -> Result<IpcRequest, serde_json::Error> {
    let Some(obj) = value.as_object() else {
        return Err(de::Error::custom("request must be a JSON object"));
    };

    let msg_type = match obj.get("type") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.as_str()),
        Some(_) => return Err(de::Error::custom("field 'type' must be a string")),
    };

    match msg_type {
        Some("ping") => Ok(IpcRequest::Ping),
        Some("hello") => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct HelloFields {
                #[serde(default)]
                no_launch: bool,
                extension_version: Option<String>,
            }
            let fields: HelloFields = serde_json::from_value(value)?;
            Ok(IpcRequest::Hello {
                no_launch: fields.no_launch,
                extension_version: fields.extension_version,
            })
        }
        Some("show") => Ok(IpcRequest::Show),
        Some("capture") => {
            let payload: CapturePayload = serde_json::from_value(value)?;
            Ok(IpcRequest::Capture(Box::new(payload)))
        }
        Some("captureBatch") => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct BatchFields {
                request_id: Option<String>,
                items: Vec<CapturePayload>,
            }
            let fields: BatchFields = serde_json::from_value(value)?;
            Ok(IpcRequest::CaptureBatch {
                request_id: fields.request_id,
                items: fields.items,
            })
        }
        Some("cachePlaylist") => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct PlaylistFields {
                tab_id: Option<i64>,
                url: String,
                body: String,
            }
            let fields: PlaylistFields = serde_json::from_value(value)?;
            Ok(IpcRequest::CachePlaylist {
                tab_id: fields.tab_id,
                url: fields.url,
                body: fields.body,
            })
        }
        None if obj.get("url").and_then(Value::as_str).is_some() => {
            let payload: CapturePayload = serde_json::from_value(value)?;
            Ok(IpcRequest::Capture(Box::new(payload)))
        }
        None => Err(de::Error::custom("missing 'type' and 'url' fields")),
        Some(other) => Err(de::Error::custom(format!("unknown request type: {other}"))),
    }
}

/// Wire reply returned over the named pipe and native messaging channel.
/// Never include `data_dir` or user filesystem paths in this struct (GHSA-v59w).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IpcReply {
    pub ok: bool,
    pub accepted: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<RejectReason>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rules: Option<CaptureRulesDto>,
}

impl IpcReply {
    pub fn ok_ping(version: Option<String>, rules: Option<CaptureRulesDto>) -> Self {
        Self {
            ok: true,
            accepted: true,
            download_id: None,
            reason: None,
            error: None,
            version,
            rules,
        }
    }

    pub fn ok_accepted(download_id: Option<String>) -> Self {
        Self {
            ok: true,
            accepted: true,
            download_id,
            reason: None,
            error: None,
            version: None,
            rules: None,
        }
    }

    pub fn rejected(reason: RejectReason, error: impl Into<String>) -> Self {
        Self {
            ok: true,
            accepted: false,
            download_id: None,
            reason: Some(reason),
            error: Some(error.into()),
            version: None,
            rules: None,
        }
    }

    pub fn err(error: impl Into<String>) -> Self {
        Self {
            ok: false,
            accepted: false,
            download_id: None,
            reason: None,
            error: Some(error.into()),
            version: None,
            rules: None,
        }
    }

    pub fn err_with_reason(reason: RejectReason, error: impl Into<String>) -> Self {
        Self {
            ok: false,
            accepted: false,
            download_id: None,
            reason: Some(reason),
            error: Some(error.into()),
            version: None,
            rules: None,
        }
    }
}

pub fn read_frame_sync<R: Read>(reader: &mut R, max_len: usize) -> io::Result<Vec<u8>> {
    let mut len_buf = [0u8; 4];
    reader.read_exact(&mut len_buf)?;
    let len = u32::from_le_bytes(len_buf);
    if len == 0 || (len as u64) > (max_len as u64) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid frame length: {len}"),
        ));
    }
    let mut payload = vec![0u8; len as usize];
    reader.read_exact(&mut payload)?;
    Ok(payload)
}

pub fn write_frame_sync<W: Write>(
    writer: &mut W,
    payload: &[u8],
    max_len: usize,
) -> io::Result<()> {
    if payload.is_empty() || payload.len() > max_len || payload.len() > u32::MAX as usize {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid outgoing frame length: {}", payload.len()),
        ));
    }
    let len = (payload.len() as u32).to_le_bytes();
    writer.write_all(&len)?;
    writer.write_all(payload)?;
    Ok(())
}

pub fn is_allowed_caller_arg(arg: &str) -> bool {
    let expected_chromium = chromium_origin();
    if arg == expected_chromium {
        return true;
    }
    FIREFOX_EXTENSION_IDS.contains(&arg)
}

/// Validates browser-supplied native messaging CLI arguments (excluding `argv[0]`).
/// Empty args are allowed so direct manual CLI probes work.
pub fn caller_allowed(args: &[String]) -> bool {
    if args.is_empty() {
        return true;
    }

    // Firefox passes: [manifest_path.json, extension_id]
    if args.len() == 2 && args[0].to_ascii_lowercase().ends_with(".json") {
        return FIREFOX_EXTENSION_IDS.contains(&args[1].as_str());
    }

    let expected_chromium = chromium_origin();
    let mut saw_allowed = false;

    for arg in args {
        if arg.starts_with("--parent-window=") {
            continue;
        }
        if arg.starts_with("chrome-extension://") {
            if arg == &expected_chromium {
                saw_allowed = true;
                continue;
            }
            return false;
        }
        if is_allowed_caller_arg(arg) {
            saw_allowed = true;
            continue;
        }
        return false;
    }

    saw_allowed
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn framing_rejects_zero_and_oversized_without_allocating() {
        let mut zero = Cursor::new(0u32.to_le_bytes().to_vec());
        let err = read_frame_sync(&mut zero, MAX_IPC_FRAME).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);

        let too_big = (MAX_IPC_FRAME as u32) + 1;
        let mut big = Cursor::new(too_big.to_le_bytes().to_vec());
        let err = read_frame_sync(&mut big, MAX_IPC_FRAME).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);

        let mut u32_max = Cursor::new(u32::MAX.to_le_bytes().to_vec());
        let err = read_frame_sync(&mut u32_max, MAX_IPC_FRAME).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn framing_round_trip_and_write_limits() {
        let payload = br#"{"type":"ping"}"#;
        let mut buf = Vec::new();
        write_frame_sync(&mut buf, payload, MAX_NATIVE_OUT_FRAME).unwrap();
        let mut cursor = Cursor::new(buf);
        let decoded = read_frame_sync(&mut cursor, MAX_IPC_FRAME).unwrap();
        assert_eq!(decoded, payload);

        let mut empty_out = Vec::new();
        assert!(write_frame_sync(&mut empty_out, b"", 16).is_err());
        assert!(write_frame_sync(&mut empty_out, &[b'a'; 17], 16).is_err());
    }

    #[test]
    fn parse_request_all_variants_and_legacy_capture() {
        let ping = parse_request(br#"{"type":"ping"}"#).unwrap();
        assert_eq!(ping, IpcRequest::Ping);
        assert_eq!(
            parse_request(&serde_json::to_vec(&ping).unwrap()).unwrap(),
            ping
        );

        let hello =
            parse_request(br#"{"type":"hello","noLaunch":true,"extensionVersion":"1.2.3"}"#)
                .unwrap();
        assert_eq!(
            hello,
            IpcRequest::Hello {
                no_launch: true,
                extension_version: Some("1.2.3".to_string()),
            }
        );
        assert_eq!(
            parse_request(&serde_json::to_vec(&hello).unwrap()).unwrap(),
            hello
        );

        let show = parse_request(br#"{"type":"show"}"#).unwrap();
        assert_eq!(show, IpcRequest::Show);

        let capture = parse_request(
            br#"{"type":"capture","requestId":"r1","deadlineMs":999,"url":"https://example.com/a.zip","incognito":true,"subtitles":[{"label":"TR","lang":"tr","url":"https://example.com/tr.vtt","vtt":null}]}"#,
        )
        .unwrap();
        match &capture {
            IpcRequest::Capture(p) => {
                assert_eq!(p.request_id.as_deref(), Some("r1"));
                assert_eq!(p.deadline_ms, Some(999));
                assert_eq!(p.url, "https://example.com/a.zip");
                assert!(p.incognito);
                assert_eq!(p.subtitles.len(), 1);
                assert_eq!(p.subtitles[0].lang, "tr");
            }
            _ => panic!("expected Capture"),
        }
        assert_eq!(
            parse_request(&serde_json::to_vec(&capture).unwrap()).unwrap(),
            capture
        );

        let legacy =
            parse_request(br#"{"url":"https://example.com/legacy.bin","filename":"legacy.bin"}"#)
                .unwrap();
        match legacy {
            IpcRequest::Capture(p) => {
                assert_eq!(p.url, "https://example.com/legacy.bin");
                assert_eq!(p.filename.as_deref(), Some("legacy.bin"));
                assert!(!p.incognito);
                assert!(p.subtitles.is_empty());
            }
            _ => panic!("expected legacy Capture"),
        }

        let batch = parse_request(
            br#"{"type":"captureBatch","requestId":"b1","items":[{"url":"https://example.com/1"},{"url":"https://example.com/2"}]}"#,
        )
        .unwrap();
        match &batch {
            IpcRequest::CaptureBatch { request_id, items } => {
                assert_eq!(request_id.as_deref(), Some("b1"));
                assert_eq!(items.len(), 2);
            }
            _ => panic!("expected CaptureBatch"),
        }
        assert_eq!(
            parse_request(&serde_json::to_vec(&batch).unwrap()).unwrap(),
            batch
        );

        let playlist = parse_request(
            br##"{"type":"cachePlaylist","tabId":7,"url":"https://cdn/master.m3u8","body":"#EXTM3U"}"##,
        )
        .unwrap();
        match &playlist {
            IpcRequest::CachePlaylist { tab_id, url, body } => {
                assert_eq!(*tab_id, Some(7));
                assert_eq!(url, "https://cdn/master.m3u8");
                assert_eq!(body, "#EXTM3U");
            }
            _ => panic!("expected CachePlaylist"),
        }
        assert_eq!(
            parse_request(&serde_json::to_vec(&playlist).unwrap()).unwrap(),
            playlist
        );

        assert!(parse_request(br#"{"type":"unknown"}"#).is_err());
        assert!(parse_request(br#"{}"#).is_err());
    }

    #[test]
    fn caller_allowed_checks_firefox_and_chromium() {
        assert!(caller_allowed(&[]));
        assert!(caller_allowed(&[chromium_origin()]));
        assert!(caller_allowed(&[
            chromium_origin(),
            "--parent-window=12345".to_string(),
        ]));
        assert!(!caller_allowed(&[
            "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/".to_string()
        ]));
        assert!(!caller_allowed(&[format!("{}evil", chromium_origin())]));
        assert!(!caller_allowed(&["--parent-window=12345".to_string()]));

        assert!(caller_allowed(&[
            r"C:\Users\Test\AppData\Local\my-download-manager\com.mydownloadmanager.host.json"
                .to_string(),
            "my-download-manager@local".to_string(),
        ]));
        assert!(!caller_allowed(&[
            r"C:\Users\Test\manifest.json".to_string(),
            "evil@other".to_string(),
        ]));
        assert!(caller_allowed(&["my-download-manager@local".to_string()]));
        assert!(!caller_allowed(&["evil@other".to_string()]));
        assert!(!caller_allowed(&[
            r"C:\Users\Test\manifest.json".to_string()
        ]));
    }

    #[test]
    fn reply_constructors_and_no_path_leak() {
        let rules = CaptureRulesDto {
            enabled: true,
            min_size_kb: 64,
            hold_to_capture: false,
            excluded_sites: vec!["example.org".to_string()],
            allow_incognito: false,
        };
        let ping = IpcReply::ok_ping(Some("0.1.0".to_string()), Some(rules));
        let json = serde_json::to_string(&ping).unwrap();
        assert!(!json.contains("dataDir"));
        assert!(json.contains("\"version\":\"0.1.0\""));

        let rej = IpcReply::rejected(RejectReason::MinSize, "too small");
        assert!(rej.ok);
        assert!(!rej.accepted);
        assert_eq!(rej.reason, Some(RejectReason::MinSize));
        assert!(serde_json::to_string(&rej)
            .unwrap()
            .contains("\"minSize\""));
    }
}
