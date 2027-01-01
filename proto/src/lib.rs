pub mod portable;
pub mod registration;

use std::io::{self, Read, Write};

use serde::{de, Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};

pub const PIPE_NAME: &str = r"\\.\pipe\mydownloadmanager";
pub const HOST_NAME: &str = "com.mydownloadmanager.host";
pub const MAX_IPC_FRAME: usize = 4 * 1024 * 1024;
pub const MAX_NATIVE_OUT_FRAME: usize = 1024 * 1024 - 1;

pub const FIREFOX_EXTENSION_IDS: &[&str] = &[
    "my-download-manager@aey-dev.github.io",
    "my-download-manager@local",
];
// matched with @extension (#7)
pub const CHROMIUM_EXTENSION_ID: &str = "clfbglfpfmgfdfkpkdbakicjbbhjpeen";

pub fn is_valid_chromium_id(id: &str) -> bool {
    let trimmed = id.trim();
    trimmed.len() == 32 && trimmed.bytes().all(|b| matches!(b, b'a'..=b'p'))
}

pub fn chromium_origin() -> String {
    format!("chrome-extension://{CHROMIUM_EXTENSION_ID}/")
}

pub fn chromium_origins(extra_ids: &[String]) -> Vec<String> {
    let mut out = vec![chromium_origin()];
    for id in extra_ids {
        let trimmed = id.trim().to_ascii_lowercase();
        if is_valid_chromium_id(&trimmed) {
            let origin = format!("chrome-extension://{trimmed}/");
            if !out.contains(&origin) {
                out.push(origin);
            }
        }
    }
    out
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
    #[serde(default)]
    pub language: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadSummaryDto {
    pub id: String,
    pub filename: String,
    pub status: String,
    pub downloaded: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_size: Option<u64>,
    pub speed_bps: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub eta_secs: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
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
    PayloadTooLarge,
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
    #[serde(default)]
    pub queue_id: Option<String>,
    #[serde(default)]
    pub category_id: Option<String>,
    #[serde(default)]
    pub dest_dir: Option<String>,
    #[serde(default)]
    pub custom_headers: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IpcRequest {
    Ping,
    Hello {
        no_launch: bool,
        extension_version: Option<String>,
        /// Short id the extension gives its browser; old extensions send none.
        browser: Option<String>,
    },
    Show,
    Capture(Box<CapturePayload>),
    CliAdd(Box<CapturePayload>),
    CaptureBatch {
        request_id: Option<String>,
        items: Vec<CapturePayload>,
    },
    CachePlaylist {
        tab_id: Option<i64>,
        url: String,
        body: String,
    },
    ListDownloads {
        limit: Option<usize>,
    },
    DownloadAction {
        id: String,
        action: String,
    },
    UpdateRules(CaptureRulesDto),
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
                browser,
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
                if let Some(browser) = browser {
                    m.insert("browser".to_string(), Value::String(browser.clone()));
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
            IpcRequest::CliAdd(payload) => {
                let mut val = serde_json::to_value(payload).map_err(serde::ser::Error::custom)?;
                if let Some(obj) = val.as_object_mut() {
                    obj.insert("type".to_string(), Value::String("cliAdd".to_string()));
                }
                val
            }
            IpcRequest::ListDownloads { limit } => {
                let mut m = Map::new();
                m.insert("type".to_string(), Value::String("listDownloads".to_string()));
                if let Some(lim) = limit {
                    m.insert("limit".to_string(), Value::from(*lim as u64));
                }
                Value::Object(m)
            }
            IpcRequest::DownloadAction { id, action } => {
                let mut m = Map::new();
                m.insert("type".to_string(), Value::String("downloadAction".to_string()));
                m.insert("id".to_string(), Value::String(id.clone()));
                m.insert("action".to_string(), Value::String(action.clone()));
                Value::Object(m)
            }
            IpcRequest::UpdateRules(rules) => {
                let mut val = serde_json::to_value(rules).map_err(serde::ser::Error::custom)?;
                if let Some(obj) = val.as_object_mut() {
                    obj.insert("type".to_string(), Value::String("updateRules".to_string()));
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
                // Any JSON: an odd value must not reject the hello.
                browser: Option<Value>,
            }
            let fields: HelloFields = serde_json::from_value(value)?;
            Ok(IpcRequest::Hello {
                no_launch: fields.no_launch,
                extension_version: fields.extension_version,
                browser: fields
                    .browser
                    .as_ref()
                    .and_then(Value::as_str)
                    .map(str::to_string),
            })
        }
        Some("show") => Ok(IpcRequest::Show),
        Some("capture") => {
            let payload: CapturePayload = serde_json::from_value(value)?;
            Ok(IpcRequest::Capture(Box::new(payload)))
        }
        Some("cliAdd") => {
            let payload: CapturePayload = serde_json::from_value(value)?;
            Ok(IpcRequest::CliAdd(Box::new(payload)))
        }
        Some("listDownloads") => {
            #[derive(Deserialize)]
            struct ListFields {
                limit: Option<usize>,
            }
            let fields: ListFields = serde_json::from_value(value)?;
            Ok(IpcRequest::ListDownloads { limit: fields.limit })
        }
        Some("downloadAction") => {
            #[derive(Deserialize)]
            struct ActionFields {
                id: String,
                action: String,
            }
            let fields: ActionFields = serde_json::from_value(value)?;
            Ok(IpcRequest::DownloadAction {
                id: fields.id,
                action: fields.action,
            })
        }
        Some("updateRules") => {
            let rules: CaptureRulesDto = serde_json::from_value(value)?;
            Ok(IpcRequest::UpdateRules(rules))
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
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub downloads: Option<Vec<DownloadSummaryDto>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_speed_bps: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accepted_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rejected_count: Option<usize>,
}

impl IpcReply {
    pub fn ok_ping(version: Option<String>, rules: Option<CaptureRulesDto>) -> Self {
        Self {
            ok: true,
            accepted: true,
            version,
            rules,
            ..Self::default()
        }
    }

    pub fn ok_accepted(download_id: Option<String>) -> Self {
        Self {
            ok: true,
            accepted: true,
            download_id,
            ..Self::default()
        }
    }

    pub fn ok_batch(accepted_count: usize, rejected_count: usize) -> Self {
        Self {
            ok: true,
            accepted: accepted_count > 0,
            accepted_count: Some(accepted_count),
            rejected_count: Some(rejected_count),
            ..Self::default()
        }
    }

    pub fn ok_downloads(
        downloads: Vec<DownloadSummaryDto>,
        active_count: usize,
        total_speed_bps: u64,
    ) -> Self {
        Self {
            ok: true,
            accepted: true,
            downloads: Some(downloads),
            active_count: Some(active_count),
            total_speed_bps: Some(total_speed_bps),
            ..Self::default()
        }
    }

    pub fn rejected(reason: RejectReason, error: impl Into<String>) -> Self {
        Self {
            ok: true,
            accepted: false,
            reason: Some(reason),
            error: Some(error.into()),
            ..Self::default()
        }
    }

    pub fn err(error: impl Into<String>) -> Self {
        Self {
            ok: false,
            accepted: false,
            error: Some(error.into()),
            ..Self::default()
        }
    }

    pub fn err_with_reason(reason: RejectReason, error: impl Into<String>) -> Self {
        Self {
            ok: false,
            accepted: false,
            reason: Some(reason),
            error: Some(error.into()),
            ..Self::default()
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
    is_allowed_caller_arg_with_ids(arg, &[])
}

pub fn is_allowed_caller_arg_with_ids(arg: &str, extra_chromium_ids: &[String]) -> bool {
    let allowed = chromium_origins(extra_chromium_ids);
    if allowed.iter().any(|o| o == arg) {
        return true;
    }
    FIREFOX_EXTENSION_IDS.contains(&arg)
}

/// Validates browser-supplied native messaging CLI arguments (excluding `argv[0]`).
/// Empty args are allowed so direct manual CLI probes work.
pub fn caller_allowed(args: &[String]) -> bool {
    caller_allowed_with_ids(args, &[])
}

pub fn caller_allowed_with_ids(args: &[String], extra_chromium_ids: &[String]) -> bool {
    if args.is_empty() {
        #[cfg(any(debug_assertions, test))]
        return true;
        #[cfg(not(any(debug_assertions, test)))]
        return false;
    }

    // Firefox / Gecko passes: [manifest_path.json, extension_id]
    if args.len() == 2 && args[0].to_ascii_lowercase().ends_with(".json") {
        return FIREFOX_EXTENSION_IDS.contains(&args[1].as_str());
    }

    let allowed_origins = chromium_origins(extra_chromium_ids);
    let mut saw_allowed = false;

    for arg in args {
        if arg.starts_with("--") {
            // Allow benign browser flags such as `--parent-window=...`.
            continue;
        }
        if arg.starts_with("chrome-extension://") {
            if allowed_origins.iter().any(|o| o == arg) {
                saw_allowed = true;
                continue;
            }
            return false;
        }
        if is_allowed_caller_arg_with_ids(arg, extra_chromium_ids) {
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
                browser: None,
            }
        );
        assert_eq!(
            parse_request(&serde_json::to_vec(&hello).unwrap()).unwrap(),
            hello
        );

        // A new extension names its browser; an old one does not (above). An
        // app that does not know the field ignores it like any other.
        let named = parse_request(
            br#"{"type":"hello","extensionVersion":"1.2.3","browser":"edge","later":1}"#,
        )
        .unwrap();
        assert_eq!(
            named,
            IpcRequest::Hello {
                no_launch: false,
                extension_version: Some("1.2.3".to_string()),
                browser: Some("edge".to_string()),
            }
        );
        assert_eq!(
            parse_request(&serde_json::to_vec(&named).unwrap()).unwrap(),
            named
        );
        let odd = parse_request(br#"{"type":"hello","browser":{"name":7}}"#).unwrap();
        assert!(matches!(odd, IpcRequest::Hello { browser: None, .. }));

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
            language: Some("en".to_string()),
        };
        let ping = IpcReply::ok_ping(Some(env!("CARGO_PKG_VERSION").to_string()), Some(rules));
        let json = serde_json::to_string(&ping).unwrap();
        assert!(!json.contains("dataDir"));
        assert!(json.contains(&format!("\"version\":\"{}\"", env!("CARGO_PKG_VERSION"))));

        let rej = IpcReply::rejected(RejectReason::MinSize, "too small");
        assert!(rej.ok);
        assert!(!rej.accepted);
        assert_eq!(rej.reason, Some(RejectReason::MinSize));
        assert!(serde_json::to_string(&rej)
            .unwrap()
            .contains("\"minSize\""));
    }
}
