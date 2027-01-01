use std::collections::BTreeMap;
use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::{DownloadView, EngineError, Settings};

const SCHEMA_VERSION: i32 = 5;

const DOWNLOAD_COLS: &str = "id, url, final_url, filename, dest_path, total_size, downloaded, status, error, \
    connections, accept_ranges, etag, last_modified, cookies, referrer, user_agent, \
    created_at, updated_at, category_id, queue_id, expected_checksum, source_url, \
    min_speed_note, priority, server_mtime, content_encoding, content_type, \
    speed_limit_bps, custom_headers_json, whole_file_md5, completed_at, media_meta_json, \
    subtitles_json, cookies_encrypted";

fn protect_secret(plaintext: &str) -> (String, bool) {
    #[cfg(windows)]
    {
        use base64::Engine as _;
        if let Some(enc) = super::auth::dpapi_protect(plaintext.as_bytes()) {
            return (
                format!("dpapi:{}", base64::engine::general_purpose::STANDARD.encode(enc)),
                true,
            );
        }
        eprintln!("warning: DPAPI protection failed; secret will not be persisted in plaintext");
        (String::new(), false)
    }
    #[cfg(not(windows))]
    (plaintext.to_string(), false)
}

fn unprotect_secret(stored: &str) -> String {
    #[cfg(windows)]
    {
        use base64::Engine as _;
        if let Some(b64) = stored.strip_prefix("dpapi:") {
            if let Ok(raw) = base64::engine::general_purpose::STANDARD.decode(b64) {
                if let Some(plain) = super::auth::dpapi_unprotect(&raw) {
                    if let Ok(text) = String::from_utf8(plain) {
                        return text;
                    }
                }
            }
            // Never return raw "dpapi:..." ciphertext to callers (e.g. outbound Cookie headers).
            return String::new();
        }
    }
    stored.to_string()
}

pub fn redact_proxy_url_credentials(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Ok(mut parsed) = url::Url::parse(trimmed) {
        if !parsed.username().is_empty() || parsed.password().is_some() {
            let _ = parsed.set_username("");
            let _ = parsed.set_password(None);
            return parsed.to_string();
        }
    }
    if let Some((scheme, rest)) = trimmed.split_once("://") {
        if let Some((_, host)) = rest.rsplit_once('@') {
            return format!("{scheme}://{host}");
        }
    }
    trimmed.to_string()
}

fn proxy_has_credentials(raw: &str) -> bool {
    let trimmed = raw.trim();
    if let Ok(parsed) = url::Url::parse(trimmed) {
        return !parsed.username().is_empty() || parsed.password().is_some();
    }
    trimmed
        .split_once("://")
        .is_some_and(|(_, rest)| rest.contains('@'))
}

const RESUME_ON_START_KEY: &str = "resume_on_start";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadRecord {
    pub id: String,
    pub url: String,
    pub final_url: String,
    pub filename: String,
    pub dest_path: String,
    pub total_size: Option<u64>,
    pub downloaded: u64,
    pub status: String,
    pub error: Option<String>,
    pub connections: u32,
    pub accept_ranges: bool,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub cookies: Option<String>,
    pub referrer: Option<String>,
    pub user_agent: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    #[serde(default)]
    pub category_id: Option<String>,
    #[serde(default)]
    pub queue_id: Option<String>,
    #[serde(default)]
    pub expected_checksum: Option<String>,
    #[serde(default)]
    pub source_url: Option<String>,
    #[serde(default)]
    pub min_speed_note: Option<String>,
    #[serde(default)]
    pub priority: i32,
    #[serde(default)]
    pub server_mtime: Option<String>,
    #[serde(default)]
    pub content_encoding: Option<String>,
    #[serde(default)]
    pub content_type: Option<String>,
    #[serde(default)]
    pub speed_limit_bps: u64,
    #[serde(default)]
    pub custom_headers_json: Option<String>,
    #[serde(default)]
    pub whole_file_md5: Option<String>,
    #[serde(default)]
    pub completed_at: Option<i64>,
    #[serde(default)]
    pub media_meta_json: Option<String>,
    #[serde(default)]
    pub subtitles_json: Option<String>,
}

impl DownloadRecord {
    pub fn to_view(&self, speed_bps: u64, eta_secs: Option<u64>) -> DownloadView {
        let guidance = self.error.as_deref().map(super::errors::describe_error_text);
        DownloadView {
            id: self.id.clone(),
            url: self.url.clone(),
            filename: self.filename.clone(),
            dest_path: self.dest_path.clone(),
            total_size: self.total_size,
            downloaded: self.downloaded,
            status: self.status.clone(),
            error: self.error.clone(),
            connections: self.connections,
            speed_bps,
            eta_secs,
            created_at: self.created_at,
            queue_id: self.queue_id.clone(),
            category_id: self.category_id.clone(),
            expected_checksum: self.expected_checksum.clone(),
            error_title: guidance.as_ref().map(|g| g.title.clone()),
            error_solution: guidance.as_ref().map(|g| g.solution.clone()),
            error_action: guidance
                .as_ref()
                .map(|g| super::error_action_label(g.action).to_string()),
            priority: self.priority,
            total_speed_ready: speed_bps > 0,
            auto_retry: false,
            speed_limit_bps: self.speed_limit_bps,
            final_url: self.final_url.clone(),
            source_url: self.source_url.clone(),
            content_type: self.content_type.clone(),
            accept_ranges: self.accept_ranges,
            etag: self.etag.clone(),
            last_modified: self.last_modified.clone(),
            completed_at: self.completed_at,
            media_meta_json: self.media_meta_json.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SegmentRecord {
    pub download_id: String,
    pub idx: u32,
    pub start_byte: u64,
    pub end_byte: u64,
    pub downloaded: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueueRecord {
    pub id: String,
    pub name: String,
    pub max_concurrent: u32,
    pub speed_limit_bps: u64,
    pub enabled: bool,
    pub stop_on_complete: bool,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueueItemRecord {
    pub queue_id: String,
    pub download_id: String,
    pub position: i64,
    /// `'pending' | 'trimmed' | 'canceled' | 'done'`
    pub state: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CategoryRecord {
    pub id: String,
    pub name: String,
    pub folder: String,
    pub extensions: String,
    pub url_patterns: String,
    pub priority: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostLimitRecord {
    pub host: String,
    pub max_connections: u32,
    pub few_requests: bool,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCacheRecord {
    pub name: String,
    pub path: String,
    pub origin: String,
    pub size: u64,
    pub mtime: i64,
    pub version: String,
    pub is_custom: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScheduleRecord {
    pub id: String,
    pub queue_id: String,
    pub kind: String,
    pub start_hm: Option<String>,
    pub stop_hm: Option<String>,
    pub days_mask: i32,
    pub one_time_ts: Option<i64>,
    pub power_action: Option<String>,
    pub enabled: bool,
    pub stop_pending: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportedDownloadRecord {
    pub id: String,
    pub url: String,
    #[serde(default)]
    pub final_url: String,
    pub filename: String,
    pub dest_path: String,
    #[serde(default)]
    pub total_size: Option<u64>,
    #[serde(default)]
    pub downloaded: u64,
    pub status: String,
    #[serde(default)]
    pub connections: u32,
    #[serde(default)]
    pub queue_id: Option<String>,
    #[serde(default)]
    pub category_id: Option<String>,
    #[serde(default)]
    pub expected_checksum: Option<String>,
    #[serde(default)]
    pub priority: i32,
    #[serde(default)]
    pub speed_limit_bps: u64,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub completed_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SnapshotPayload {
    #[serde(default)]
    queues: Vec<QueueRecord>,
    #[serde(default)]
    categories: Vec<CategoryRecord>,
    #[serde(default)]
    settings: BTreeMap<String, String>,
    #[serde(default)]
    schedules: Vec<ScheduleRecord>,
    #[serde(default)]
    downloads: Vec<ExportedDownloadRecord>,
}

/// Safely converts `u64` to SQLite signed `INTEGER` without silent wraparound.
pub fn to_i64(value: u64) -> Result<i64, EngineError> {
    i64::try_from(value).map_err(|_| {
        EngineError::Message(format!("SQLite INTEGER sınırını aşan değer: {value}"))
    })
}

/// Safely converts SQLite signed `INTEGER` to `u64`, rejecting negative values.
pub fn from_i64(value: i64) -> Result<u64, EngineError> {
    u64::try_from(value).map_err(|_| {
        EngineError::Message(format!("Negatif SQLite INTEGER değeri geçersiz: {value}"))
    })
}

fn from_i64_sql(value: i64) -> rusqlite::Result<u64> {
    u64::try_from(value).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(
            0,
            rusqlite::types::Type::Integer,
            Box::new(e),
        )
    })
}

pub struct Store {
    conn: Connection,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self, EngineError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut conn = Connection::open(path)?;
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA foreign_keys = ON;
            PRAGMA busy_timeout = 5000;
            PRAGMA cache_size = -2000;
            CREATE TABLE IF NOT EXISTS downloads (
                id TEXT PRIMARY KEY,
                url TEXT NOT NULL,
                final_url TEXT NOT NULL,
                filename TEXT NOT NULL,
                dest_path TEXT NOT NULL,
                total_size INTEGER,
                downloaded INTEGER NOT NULL DEFAULT 0,
                status TEXT NOT NULL,
                error TEXT,
                connections INTEGER NOT NULL,
                accept_ranges INTEGER NOT NULL DEFAULT 0,
                etag TEXT,
                last_modified TEXT,
                cookies TEXT,
                referrer TEXT,
                user_agent TEXT,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS segments (
                download_id TEXT NOT NULL,
                idx INTEGER NOT NULL,
                start_byte INTEGER NOT NULL,
                end_byte INTEGER NOT NULL,
                downloaded INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (download_id, idx),
                FOREIGN KEY (download_id) REFERENCES downloads(id) ON DELETE CASCADE
            );
            CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            ",
        )?;

        migrate(&mut conn)?;
        Ok(Self { conn })
    }

    /// Truncates the WAL file cleanly on application shutdown.
    pub fn wal_checkpoint_truncate(&self) -> Result<(), EngineError> {
        self.conn
            .execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
        Ok(())
    }

    /// Runs `PRAGMA optimize`, WAL checkpoint truncate, and returns `integrity_check` result.
    pub fn maintain_db(&self) -> Result<String, EngineError> {
        self.conn.execute_batch(
            "PRAGMA optimize; PRAGMA wal_checkpoint(TRUNCATE);",
        )?;
        let res: String = self
            .conn
            .query_row("PRAGMA integrity_check(1)", [], |r| r.get(0))?;
        Ok(res)
    }

    pub fn schema_version(&self) -> Result<i32, EngineError> {
        let v: i32 = self
            .conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))?;
        Ok(v)
    }

    pub fn insert_download(&self, record: &DownloadRecord) -> Result<(), EngineError> {
        let total_size = record.total_size.map(to_i64).transpose()?;
        let downloaded = to_i64(record.downloaded)?;
        let (stored_cookies, cookies_enc) = match record.cookies.as_deref() {
            Some(c) if !c.is_empty() => {
                let (val, enc) = protect_secret(c);
                (Some(val), enc)
            }
            _ => (None, false),
        };
        self.conn.execute(
            "INSERT INTO downloads (
                id, url, final_url, filename, dest_path, total_size, downloaded, status, error,
                connections, accept_ranges, etag, last_modified, cookies, referrer, user_agent,
                created_at, updated_at, category_id, queue_id, expected_checksum, source_url,
                min_speed_note, priority, server_mtime, content_encoding, content_type,
                speed_limit_bps, custom_headers_json, whole_file_md5, completed_at, media_meta_json,
                subtitles_json, cookies_encrypted
            ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9,
                ?10, ?11, ?12, ?13, ?14, ?15, ?16,
                ?17, ?18, ?19, ?20, ?21, ?22,
                ?23, ?24, ?25, ?26, ?27,
                ?28, ?29, ?30, ?31, ?32,
                ?33, ?34
            )",
            params![
                record.id,
                record.url,
                record.final_url,
                record.filename,
                record.dest_path,
                total_size,
                downloaded,
                record.status,
                record.error,
                record.connections as i64,
                record.accept_ranges as i64,
                record.etag,
                record.last_modified,
                stored_cookies,
                record.referrer,
                record.user_agent,
                record.created_at,
                record.updated_at,
                record.category_id,
                record.queue_id,
                record.expected_checksum,
                record.source_url,
                record.min_speed_note,
                record.priority,
                record.server_mtime,
                record.content_encoding,
                record.content_type,
                to_i64(record.speed_limit_bps)?,
                record.custom_headers_json,
                record.whole_file_md5,
                record.completed_at,
                record.media_meta_json,
                record.subtitles_json,
                cookies_enc as i64
            ],
        )?;
        Ok(())
    }

    pub fn get_download(&self, id: &str) -> Result<Option<DownloadRecord>, EngineError> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {DOWNLOAD_COLS} FROM downloads WHERE id = ?1"
        ))?;
        let row = stmt.query_row(params![id], map_download).optional()?;
        Ok(row)
    }

    pub fn list_downloads(&self) -> Result<Vec<DownloadRecord>, EngineError> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {DOWNLOAD_COLS} FROM downloads ORDER BY created_at DESC"
        ))?;
        let rows = stmt.query_map([], map_download)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// Indexed duplicate lookup matching exact URL, filename+size, or strong ETag.
    pub fn find_duplicates(
        &self,
        url: &str,
        filename: &str,
        total_size: Option<u64>,
        etag: Option<&str>,
    ) -> Result<Vec<DownloadRecord>, EngineError> {
        let size_i64 = total_size.map(to_i64).transpose()?;
        let etag_clean = etag.map(str::trim).filter(|s| !s.is_empty());
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {DOWNLOAD_COLS} FROM downloads
             WHERE url = ?1
                OR (?3 IS NOT NULL AND filename = ?2 AND total_size = ?3)
                OR (?4 IS NOT NULL AND etag = ?4)
             ORDER BY created_at DESC"
        ))?;
        let rows = stmt.query_map(params![url, filename, size_i64, etag_clean], map_download)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn set_status(
        &self,
        id: &str,
        status: &str,
        error: Option<String>,
    ) -> Result<(), EngineError> {
        self.conn.execute(
            "UPDATE downloads SET status = ?1, error = ?2, updated_at = ?3 WHERE id = ?4",
            params![status, error, chrono::Utc::now().timestamp(), id],
        )?;
        Ok(())
    }

    pub fn set_downloaded(&self, id: &str, downloaded: u64) -> Result<(), EngineError> {
        self.conn.execute(
            "UPDATE downloads SET downloaded = ?1, updated_at = ?2 WHERE id = ?3",
            params![to_i64(downloaded)?, chrono::Utc::now().timestamp(), id],
        )?;
        Ok(())
    }

    pub fn set_total_and_downloaded(
        &self,
        id: &str,
        total: Option<u64>,
        downloaded: u64,
    ) -> Result<(), EngineError> {
        self.conn.execute(
            "UPDATE downloads SET total_size = ?1, downloaded = ?2, updated_at = ?3 WHERE id = ?4",
            params![
                total.map(to_i64).transpose()?,
                to_i64(downloaded)?,
                chrono::Utc::now().timestamp(),
                id
            ],
        )?;
        Ok(())
    }

    pub fn update_filename_and_dest(
        &self,
        id: &str,
        filename: &str,
        dest_path: &str,
    ) -> Result<(), EngineError> {
        self.conn.execute(
            "UPDATE downloads SET filename = ?1, dest_path = ?2, updated_at = ?3 WHERE id = ?4",
            params![filename, dest_path, chrono::Utc::now().timestamp(), id],
        )?;
        Ok(())
    }

    pub fn update_probe(
        &self,
        id: &str,
        probe: &super::probe::ProbeResult,
    ) -> Result<(), EngineError> {
        let size_i64 = probe.size.map(to_i64).transpose()?;
        self.conn.execute(
            "UPDATE downloads
             SET final_url = ?1,
                 total_size = ?2,
                 accept_ranges = ?3,
                 etag = ?4,
                 last_modified = ?5,
                 filename = COALESCE(?6, filename),
                 content_type = ?7,
                 content_encoding = ?8,
                 server_mtime = ?5,
                 updated_at = ?9
             WHERE id = ?10",
            params![
                probe.final_url,
                size_i64,
                probe.accept_ranges as i64,
                probe.etag,
                probe.last_modified,
                probe.filename,
                probe.content_type,
                probe.content_encoding,
                chrono::Utc::now().timestamp(),
                id
            ],
        )?;
        Ok(())
    }

    /// Updates probe metadata together with recalculated connection count and
    /// optional resolved filename.
    pub fn update_probe_full(
        &self,
        id: &str,
        probe: &super::probe::ProbeResult,
        connections: u32,
        filename: Option<&str>,
    ) -> Result<(), EngineError> {
        let size_i64 = probe.size.map(to_i64).transpose()?;
        self.conn.execute(
            "UPDATE downloads
             SET final_url = ?1,
                 total_size = ?2,
                 accept_ranges = ?3,
                 etag = ?4,
                 last_modified = ?5,
                 connections = ?6,
                 filename = COALESCE(?7, filename),
                 content_type = ?8,
                 content_encoding = ?9,
                 server_mtime = ?5,
                 updated_at = ?10
             WHERE id = ?11",
            params![
                probe.final_url,
                size_i64,
                probe.accept_ranges as i64,
                probe.etag,
                probe.last_modified,
                connections as i64,
                filename.or(probe.filename.as_deref()),
                probe.content_type,
                probe.content_encoding,
                chrono::Utc::now().timestamp(),
                id
            ],
        )?;
        Ok(())
    }

    /// Clears persisted cookies for a download after completion or cancellation.
    pub fn clear_cookies_for_download(&self, id: &str) -> Result<(), EngineError> {
        self.conn.execute(
            "UPDATE downloads SET cookies = NULL, cookies_encrypted = 0, updated_at = ?1 WHERE id = ?2",
            params![chrono::Utc::now().timestamp(), id],
        )?;
        Ok(())
    }

    pub fn set_completed_at(&self, id: &str, ts: Option<i64>) -> Result<(), EngineError> {
        self.conn.execute(
            "UPDATE downloads SET completed_at = ?1, updated_at = ?2 WHERE id = ?3",
            params![ts, chrono::Utc::now().timestamp(), id],
        )?;
        Ok(())
    }

    pub fn update_whole_file_md5(&self, id: &str, md5: Option<&str>) -> Result<(), EngineError> {
        self.conn.execute(
            "UPDATE downloads SET whole_file_md5 = ?1, updated_at = ?2 WHERE id = ?3",
            params![md5, chrono::Utc::now().timestamp(), id],
        )?;
        Ok(())
    }

    pub fn update_download_media_meta(
        &self,
        id: &str,
        media_meta_json: Option<&str>,
        subtitles_json: Option<&str>,
    ) -> Result<(), EngineError> {
        self.conn.execute(
            "UPDATE downloads SET media_meta_json = ?1, subtitles_json = ?2, updated_at = ?3 WHERE id = ?4",
            params![media_meta_json, subtitles_json, chrono::Utc::now().timestamp(), id],
        )?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_download_metadata(
        &self,
        id: &str,
        queue_id: Option<&str>,
        category_id: Option<&str>,
        priority: i32,
        connections: u32,
        speed_limit_bps: u64,
        expected_checksum: Option<&str>,
    ) -> Result<(), EngineError> {
        self.conn.execute(
            "UPDATE downloads
             SET queue_id = ?1,
                 category_id = ?2,
                 priority = ?3,
                 connections = ?4,
                 speed_limit_bps = ?5,
                 expected_checksum = ?6,
                 updated_at = ?7
             WHERE id = ?8",
            params![
                queue_id,
                category_id,
                priority,
                connections.clamp(1, 16) as i64,
                to_i64(speed_limit_bps)?,
                expected_checksum,
                chrono::Utc::now().timestamp(),
                id
            ],
        )?;
        Ok(())
    }

    pub fn update_refresh_credentials(
        &self,
        id: &str,
        final_url: &str,
        cookies: Option<&str>,
        referrer: Option<&str>,
        etag: Option<&str>,
        last_modified: Option<&str>,
    ) -> Result<(), EngineError> {
        let (stored_cookies, enc) = match cookies {
            Some(c) if !c.is_empty() => {
                let (v, e) = protect_secret(c);
                (Some(v), e)
            }
            _ => (None, false),
        };
        self.conn.execute(
            "UPDATE downloads
             SET final_url = ?1,
                 cookies = COALESCE(?2, cookies),
                 cookies_encrypted = CASE WHEN ?2 IS NOT NULL THEN ?3 ELSE cookies_encrypted END,
                 referrer = COALESCE(?4, referrer),
                 etag = ?5,
                 last_modified = ?6,
                 updated_at = ?7
             WHERE id = ?8",
            params![
                final_url,
                stored_cookies,
                enc as i64,
                referrer,
                etag,
                last_modified,
                chrono::Utc::now().timestamp(),
                id
            ],
        )?;
        Ok(())
    }

    /// Replaces all segments for a download atomically inside a transaction.
    pub fn replace_segments(
        &self,
        download_id: &str,
        segments: &[SegmentRecord],
    ) -> Result<(), EngineError> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "DELETE FROM segments WHERE download_id = ?1",
            params![download_id],
        )?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO segments (download_id, idx, start_byte, end_byte, downloaded)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for segment in segments {
                stmt.execute(params![
                    segment.download_id,
                    segment.idx as i64,
                    to_i64(segment.start_byte)?,
                    to_i64(segment.end_byte)?,
                    to_i64(segment.downloaded)?
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Persists durable progress for one or more dirty downloads in a single
    /// SQLite transaction (used by 2-5 s checkpointing).
    pub fn batch_upsert_progress(
        &self,
        updates: &[(String, u64, Vec<SegmentRecord>)],
    ) -> Result<(), EngineError> {
        if updates.is_empty() {
            return Ok(());
        }
        let now = chrono::Utc::now().timestamp();
        let tx = self.conn.unchecked_transaction()?;
        {
            let mut del_stmt = tx.prepare("DELETE FROM segments WHERE download_id = ?1")?;
            let mut ins_stmt = tx.prepare(
                "INSERT INTO segments (download_id, idx, start_byte, end_byte, downloaded)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            let mut dl_stmt =
                tx.prepare("UPDATE downloads SET downloaded = ?1, updated_at = ?2 WHERE id = ?3")?;

            for (download_id, total_downloaded, segs) in updates {
                del_stmt.execute(params![download_id])?;
                for seg in segs {
                    ins_stmt.execute(params![
                        download_id,
                        seg.idx as i64,
                        to_i64(seg.start_byte)?,
                        to_i64(seg.end_byte)?,
                        to_i64(seg.downloaded)?
                    ])?;
                }
                dl_stmt.execute(params![to_i64(*total_downloaded)?, now, download_id])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn segments(&self, download_id: &str) -> Result<Vec<SegmentRecord>, EngineError> {
        let mut stmt = self.conn.prepare(
            "SELECT download_id, idx, start_byte, end_byte, downloaded
             FROM segments WHERE download_id = ?1 ORDER BY idx",
        )?;
        let rows = stmt.query_map(params![download_id], |row| {
            Ok(SegmentRecord {
                download_id: row.get(0)?,
                idx: row.get::<_, i64>(1)? as u32,
                start_byte: from_i64_sql(row.get::<_, i64>(2)?)?,
                end_byte: from_i64_sql(row.get::<_, i64>(3)?)?,
                downloaded: from_i64_sql(row.get::<_, i64>(4)?)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn segment(
        &self,
        download_id: &str,
        idx: u32,
    ) -> Result<Option<SegmentRecord>, EngineError> {
        let mut stmt = self.conn.prepare(
            "SELECT download_id, idx, start_byte, end_byte, downloaded
             FROM segments WHERE download_id = ?1 AND idx = ?2",
        )?;
        let row = stmt
            .query_row(params![download_id, idx as i64], |row| {
                Ok(SegmentRecord {
                    download_id: row.get(0)?,
                    idx: row.get::<_, i64>(1)? as u32,
                    start_byte: from_i64_sql(row.get::<_, i64>(2)?)?,
                    end_byte: from_i64_sql(row.get::<_, i64>(3)?)?,
                    downloaded: from_i64_sql(row.get::<_, i64>(4)?)?,
                })
            })
            .optional()?;
        Ok(row)
    }

    pub fn update_segment(
        &self,
        download_id: &str,
        idx: u32,
        downloaded: u64,
    ) -> Result<(), EngineError> {
        self.conn.execute(
            "UPDATE segments SET downloaded = ?1 WHERE download_id = ?2 AND idx = ?3",
            params![to_i64(downloaded)?, download_id, idx as i64],
        )?;
        Ok(())
    }

    pub fn recompute_downloaded(&self, download_id: &str) -> Result<u64, EngineError> {
        let total: i64 = self.conn.query_row(
            "SELECT COALESCE(SUM(downloaded), 0) FROM segments WHERE download_id = ?1",
            params![download_id],
            |row| row.get(0),
        )?;
        let value = from_i64(total)?;
        self.set_downloaded(download_id, value)?;
        Ok(value)
    }

    pub fn queued_ids(&self) -> Result<Vec<String>, EngineError> {
        let mut stmt = self.conn.prepare(
            "SELECT d.id FROM downloads d
             LEFT JOIN queue_items qi
               ON qi.download_id = d.id AND qi.queue_id = COALESCE(d.queue_id, 'default')
             WHERE d.status = 'queued'
             ORDER BY COALESCE(qi.position, 9223372036854775807) ASC,
                      d.priority DESC,
                      d.created_at ASC",
        )?;
        let rows = stmt.query_map([], |row| row.get(0))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn queued_records_for_queue(&self, queue_id: &str) -> Result<Vec<String>, EngineError> {
        let mut stmt = self.conn.prepare(
            "SELECT d.id FROM downloads d
             LEFT JOIN queue_items qi
               ON qi.download_id = d.id AND qi.queue_id = ?1
             WHERE d.status = 'queued' AND COALESCE(d.queue_id, 'default') = ?1
             ORDER BY COALESCE(qi.position, 9223372036854775807) ASC,
                      d.priority DESC,
                      d.created_at ASC",
        )?;
        let rows = stmt.query_map(params![queue_id], |row| row.get(0))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn ids_with_status(&self, status: &str) -> Result<Vec<String>, EngineError> {
        let mut stmt = self
            .conn
            .prepare("SELECT id FROM downloads WHERE status = ?1 ORDER BY priority DESC, created_at ASC")?;
        let rows = stmt.query_map(params![status], |row| row.get(0))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn ids_with_statuses(&self, statuses: &[&str]) -> Result<Vec<String>, EngineError> {
        let mut out = Vec::new();
        for status in statuses {
            out.extend(self.ids_with_status(status)?);
        }
        Ok(out)
    }

    pub fn delete_by_status(&self, status: &str) -> Result<u32, EngineError> {
        let changed = self
            .conn
            .execute("DELETE FROM downloads WHERE status = ?1", params![status])?;
        Ok(changed as u32)
    }

    pub fn count_status(&self, status: &str) -> Result<u32, EngineError> {
        let count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM downloads WHERE status = ?1",
            params![status],
            |row| row.get(0),
        )?;
        Ok(count.max(0) as u32)
    }

    /// Downloads left running by a crash are paused and remembered for the next app start.
    pub fn mark_interrupted_as_paused(&self) -> Result<(), EngineError> {
        self.remember_for_next_start(&self.ids_with_status("downloading")?)?;
        self.conn.execute(
            "UPDATE downloads SET status = 'paused', updated_at = ?1 WHERE status = 'downloading'",
            params![chrono::Utc::now().timestamp()],
        )?;
        Ok(())
    }

    /// Remembers downloads that were stopped by the app closing, not by the user.
    pub fn remember_for_next_start(&self, ids: &[String]) -> Result<(), EngineError> {
        if ids.is_empty() {
            return Ok(());
        }
        let mut all = self.remembered_for_next_start()?;
        all.extend(ids.iter().cloned());
        all.sort();
        all.dedup();
        self.save_setting_raw(RESUME_ON_START_KEY, &all.join(","))
    }

    fn remembered_for_next_start(&self) -> Result<Vec<String>, EngineError> {
        let raw = self.load_setting_raw(RESUME_ON_START_KEY)?.unwrap_or_default();
        Ok(raw.split(',').filter(|s| !s.is_empty()).map(str::to_string).collect())
    }

    /// Queues the remembered downloads again and forgets the list.
    pub fn queue_interrupted(&self) -> Result<(), EngineError> {
        let ids = self.remembered_for_next_start()?;
        if ids.is_empty() {
            return Ok(());
        }
        for id in ids {
            if let Some(rec) = self.get_download(&id)? {
                if matches!(rec.status.as_str(), "paused" | "error") {
                    self.set_status(&id, "queued", None)?;
                }
            }
        }
        self.save_setting_raw(RESUME_ON_START_KEY, "")
    }

    pub fn delete_download(&self, id: &str) -> Result<(), EngineError> {
        self.conn
            .execute("DELETE FROM downloads WHERE id = ?1", params![id])?;
        Ok(())
    }

    // ---- Settings ----

    pub fn load_setting_raw(&self, key: &str) -> Result<Option<String>, EngineError> {
        let val = self
            .conn
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                params![key],
                |row| row.get(0),
            )
            .optional()?;
        Ok(val)
    }

    pub fn save_setting_raw(&self, key: &str, value: &str) -> Result<(), EngineError> {
        self.conn.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn load_all_settings_map(&self) -> Result<BTreeMap<String, String>, EngineError> {
        let mut map = BTreeMap::new();
        let mut stmt = self.conn.prepare("SELECT key, value FROM settings")?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (k, v) = row?;
            map.insert(k, v);
        }
        Ok(map)
    }

    pub fn save_settings_map(&self, pairs: &[(&str, &str)]) -> Result<(), EngineError> {
        let tx = self.conn.unchecked_transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            )?;
            for (key, value) in pairs {
                stmt.execute(params![key, value])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn load_settings(&self) -> Result<Settings, EngineError> {
        let mut map = self.load_all_settings_map()?;
        if let Some(proxy) = map.get_mut("proxy_url") {
            *proxy = unprotect_secret(proxy);
        }
        Ok(Settings::from_map(&map))
    }

    pub fn save_settings(&self, settings: &Settings) -> Result<(), EngineError> {
        let mut owned = settings.to_map();
        if let Some((_, proxy)) = owned.iter_mut().find(|(k, _)| *k == "proxy_url") {
            if !proxy.is_empty() && proxy_has_credentials(proxy) {
                let (enc, _) = protect_secret(proxy);
                *proxy = enc;
            }
        }
        let refs: Vec<(&str, &str)> = owned.iter().map(|(k, v)| (*k, v.as_str())).collect();
        self.save_settings_map(&refs)
    }

    // ---- Queues ----

    pub fn list_queues(&self) -> Result<Vec<QueueRecord>, EngineError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, max_concurrent, speed_limit_bps, enabled, stop_on_complete, created_at
             FROM queues ORDER BY created_at ASC, id ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(QueueRecord {
                id: row.get(0)?,
                name: row.get(1)?,
                max_concurrent: row.get::<_, i64>(2)?.max(1) as u32,
                speed_limit_bps: from_i64_sql(row.get::<_, i64>(3)?)?,
                enabled: row.get::<_, i64>(4)? != 0,
                stop_on_complete: row.get::<_, i64>(5)? != 0,
                created_at: row.get(6)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn upsert_queue(&self, queue: &QueueRecord) -> Result<(), EngineError> {
        self.conn.execute(
            "INSERT INTO queues (id, name, max_concurrent, speed_limit_bps, enabled, stop_on_complete, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                max_concurrent = excluded.max_concurrent,
                speed_limit_bps = excluded.speed_limit_bps,
                enabled = excluded.enabled,
                stop_on_complete = excluded.stop_on_complete",
            params![
                queue.id,
                queue.name,
                queue.max_concurrent as i64,
                to_i64(queue.speed_limit_bps)?,
                queue.enabled as i64,
                queue.stop_on_complete as i64,
                queue.created_at
            ],
        )?;
        Ok(())
    }

    pub fn delete_queue(&self, id: &str) -> Result<(), EngineError> {
        self.conn
            .execute("DELETE FROM queues WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn upsert_queue_item(&self, item: &QueueItemRecord) -> Result<(), EngineError> {
        self.conn.execute(
            "INSERT INTO queue_items (queue_id, download_id, position, state)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(queue_id, download_id) DO UPDATE SET
                position = excluded.position,
                state = excluded.state",
            params![item.queue_id, item.download_id, item.position, item.state],
        )?;
        Ok(())
    }

    pub fn list_queue_items(&self, queue_id: &str) -> Result<Vec<QueueItemRecord>, EngineError> {
        let mut stmt = self.conn.prepare(
            "SELECT queue_id, download_id, position, state
             FROM queue_items WHERE queue_id = ?1 ORDER BY position ASC",
        )?;
        let rows = stmt.query_map(params![queue_id], |row| {
            Ok(QueueItemRecord {
                queue_id: row.get(0)?,
                download_id: row.get(1)?,
                position: row.get(2)?,
                state: row.get(3)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn reorder_queue_items(
        &self,
        queue_id: &str,
        ordered_download_ids: &[String],
    ) -> Result<(), EngineError> {
        let tx = self.conn.unchecked_transaction()?;
        {
            let mut stmt = tx.prepare(
                "UPDATE queue_items SET position = ?1 WHERE queue_id = ?2 AND download_id = ?3",
            )?;
            for (pos, dl_id) in ordered_download_ids.iter().enumerate() {
                stmt.execute(params![pos as i64, queue_id, dl_id])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn set_queue_item_state(
        &self,
        queue_id: &str,
        download_id: &str,
        state: &str,
    ) -> Result<(), EngineError> {
        self.conn.execute(
            "UPDATE queue_items SET state = ?1 WHERE queue_id = ?2 AND download_id = ?3",
            params![state, queue_id, download_id],
        )?;
        Ok(())
    }

    // ---- Categories ----

    pub fn list_categories(&self) -> Result<Vec<CategoryRecord>, EngineError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, folder, extensions, url_patterns, priority
             FROM categories ORDER BY priority DESC, name ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(CategoryRecord {
                id: row.get(0)?,
                name: row.get(1)?,
                folder: row.get(2)?,
                extensions: row.get(3)?,
                url_patterns: row.get(4)?,
                priority: row.get(5)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn upsert_category(&self, cat: &CategoryRecord) -> Result<(), EngineError> {
        self.conn.execute(
            "INSERT INTO categories (id, name, folder, extensions, url_patterns, priority)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                folder = excluded.folder,
                extensions = excluded.extensions,
                url_patterns = excluded.url_patterns,
                priority = excluded.priority",
            params![
                cat.id,
                cat.name,
                cat.folder,
                cat.extensions,
                cat.url_patterns,
                cat.priority
            ],
        )?;
        Ok(())
    }

    pub fn delete_category(&self, id: &str) -> Result<(), EngineError> {
        self.conn
            .execute("DELETE FROM categories WHERE id = ?1", params![id])?;
        Ok(())
    }

    // ---- Host limits ----

    pub fn upsert_host_limit(&self, rec: &HostLimitRecord) -> Result<(), EngineError> {
        self.conn.execute(
            "INSERT INTO host_limits (host, max_connections, few_requests, updated_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(host) DO UPDATE SET
                max_connections = excluded.max_connections,
                few_requests = excluded.few_requests,
                updated_at = excluded.updated_at",
            params![
                rec.host,
                rec.max_connections as i64,
                rec.few_requests as i64,
                rec.updated_at
            ],
        )?;
        Ok(())
    }

    pub fn get_host_limit(&self, host: &str) -> Result<Option<HostLimitRecord>, EngineError> {
        let mut stmt = self.conn.prepare(
            "SELECT host, max_connections, few_requests, updated_at
             FROM host_limits WHERE host = ?1",
        )?;
        let row = stmt
            .query_row(params![host], |row| {
                Ok(HostLimitRecord {
                    host: row.get(0)?,
                    max_connections: row.get::<_, i64>(1)?.max(1) as u32,
                    few_requests: row.get::<_, i64>(2)? != 0,
                    updated_at: row.get(3)?,
                })
            })
            .optional()?;
        Ok(row)
    }

    pub fn list_host_limits(&self) -> Result<Vec<HostLimitRecord>, EngineError> {
        let mut stmt = self.conn.prepare(
            "SELECT host, max_connections, few_requests, updated_at
             FROM host_limits ORDER BY updated_at DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(HostLimitRecord {
                host: row.get(0)?,
                max_connections: row.get::<_, i64>(1)?.max(1) as u32,
                few_requests: row.get::<_, i64>(2)? != 0,
                updated_at: row.get(3)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn delete_host_limit(&self, host: &str) -> Result<(), EngineError> {
        self.conn
            .execute("DELETE FROM host_limits WHERE host = ?1", params![host])?;
        Ok(())
    }

    pub fn clear_host_limits(&self) -> Result<(), EngineError> {
        self.conn.execute("DELETE FROM host_limits", [])?;
        Ok(())
    }

    // ---- Tool cache ----

    pub fn upsert_tool_cache(&self, rec: &ToolCacheRecord) -> Result<(), EngineError> {
        self.conn.execute(
            "INSERT INTO tool_cache (name, path, origin, size, mtime, version, is_custom)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(name) DO UPDATE SET
                path = excluded.path,
                origin = excluded.origin,
                size = excluded.size,
                mtime = excluded.mtime,
                version = excluded.version,
                is_custom = excluded.is_custom",
            params![
                rec.name,
                rec.path,
                rec.origin,
                to_i64(rec.size)?,
                rec.mtime,
                rec.version,
                rec.is_custom as i64
            ],
        )?;
        Ok(())
    }

    pub fn get_tool_cache(&self, name: &str) -> Result<Option<ToolCacheRecord>, EngineError> {
        let mut stmt = self.conn.prepare(
            "SELECT name, path, origin, size, mtime, version, is_custom
             FROM tool_cache WHERE name = ?1",
        )?;
        let row = stmt
            .query_row(params![name], |row| {
                Ok(ToolCacheRecord {
                    name: row.get(0)?,
                    path: row.get(1)?,
                    origin: row.get(2)?,
                    size: from_i64_sql(row.get::<_, i64>(3)?)?,
                    mtime: row.get(4)?,
                    version: row.get(5)?,
                    is_custom: row.get::<_, i64>(6)? != 0,
                })
            })
            .optional()?;
        Ok(row)
    }

    // ---- Schedules ----

    pub fn upsert_schedule(&self, rec: &ScheduleRecord) -> Result<(), EngineError> {
        self.conn.execute(
            "INSERT INTO schedules (
                id, queue_id, kind, start_hm, stop_hm, days_mask, one_time_ts,
                power_action, enabled, stop_pending
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(id) DO UPDATE SET
                queue_id = excluded.queue_id,
                kind = excluded.kind,
                start_hm = excluded.start_hm,
                stop_hm = excluded.stop_hm,
                days_mask = excluded.days_mask,
                one_time_ts = excluded.one_time_ts,
                power_action = excluded.power_action,
                enabled = excluded.enabled,
                stop_pending = excluded.stop_pending",
            params![
                rec.id,
                rec.queue_id,
                rec.kind,
                rec.start_hm,
                rec.stop_hm,
                rec.days_mask,
                rec.one_time_ts,
                rec.power_action,
                rec.enabled as i64,
                rec.stop_pending as i64
            ],
        )?;
        Ok(())
    }

    pub fn list_schedules(&self) -> Result<Vec<ScheduleRecord>, EngineError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, queue_id, kind, start_hm, stop_hm, days_mask, one_time_ts,
                    power_action, enabled, stop_pending
             FROM schedules ORDER BY id ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(ScheduleRecord {
                id: row.get(0)?,
                queue_id: row.get(1)?,
                kind: row.get(2)?,
                start_hm: row.get(3)?,
                stop_hm: row.get(4)?,
                days_mask: row.get(5)?,
                one_time_ts: row.get(6)?,
                power_action: row.get(7)?,
                enabled: row.get::<_, i64>(8)? != 0,
                stop_pending: row.get::<_, i64>(9)? != 0,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn delete_schedule(&self, id: &str) -> Result<(), EngineError> {
        self.conn
            .execute("DELETE FROM schedules WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn set_schedule_stop_pending(
        &self,
        id: &str,
        stop_pending: bool,
    ) -> Result<(), EngineError> {
        self.conn.execute(
            "UPDATE schedules SET stop_pending = ?1 WHERE id = ?2",
            params![stop_pending as i64, id],
        )?;
        Ok(())
    }

    pub fn set_schedule_enabled(&self, id: &str, enabled: bool) -> Result<(), EngineError> {
        self.conn.execute(
            "UPDATE schedules SET enabled = ?1 WHERE id = ?2",
            params![enabled as i64, id],
        )?;
        Ok(())
    }

    // ---- JSON Snapshot Export / Import (never exports cookies/credentials) ----

    pub fn export_snapshot_json(&self) -> Result<String, EngineError> {
        let mut settings = self.load_all_settings_map()?;
        if let Some(proxy) = settings.get_mut("proxy_url") {
            let plain = unprotect_secret(proxy);
            *proxy = redact_proxy_url_credentials(&plain);
        }
        let downloads = self
            .list_downloads()?
            .into_iter()
            .map(|d| ExportedDownloadRecord {
                id: d.id,
                url: d.url,
                final_url: d.final_url,
                filename: d.filename,
                dest_path: d.dest_path,
                total_size: d.total_size,
                downloaded: d.downloaded,
                status: if d.status == "downloading" {
                    "paused".into()
                } else {
                    d.status
                },
                connections: d.connections,
                queue_id: d.queue_id,
                category_id: d.category_id,
                expected_checksum: d.expected_checksum,
                priority: d.priority,
                speed_limit_bps: d.speed_limit_bps,
                created_at: d.created_at,
                completed_at: d.completed_at,
            })
            .collect();
        let payload = SnapshotPayload {
            queues: self.list_queues()?,
            categories: self.list_categories()?,
            settings,
            schedules: self.list_schedules()?,
            downloads,
        };
        serde_json::to_string_pretty(&payload)
            .map_err(|e| EngineError::Message(format!("JSON dışa aktarma hatası: {e}")))
    }

    pub fn import_snapshot_json(&self, json: &str) -> Result<usize, EngineError> {
        let payload: SnapshotPayload = serde_json::from_str(json)
            .map_err(|e| EngineError::Message(format!("JSON içe aktarma hatası: {e}")))?;
        let mut imported = 0usize;
        let tx = self.conn.unchecked_transaction()?;
        for q in &payload.queues {
            tx.execute(
                "INSERT INTO queues (id, name, max_concurrent, speed_limit_bps, enabled, stop_on_complete, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(id) DO UPDATE SET
                    name = excluded.name,
                    max_concurrent = excluded.max_concurrent,
                    speed_limit_bps = excluded.speed_limit_bps,
                    enabled = excluded.enabled,
                    stop_on_complete = excluded.stop_on_complete",
                params![
                    q.id,
                    q.name,
                    q.max_concurrent as i64,
                    to_i64(q.speed_limit_bps)?,
                    q.enabled as i64,
                    q.stop_on_complete as i64,
                    q.created_at
                ],
            )?;
            imported += 1;
        }
        for c in &payload.categories {
            let folder_trim = c.folder.trim();
            if folder_trim.starts_with(r"\\")
                || Path::new(folder_trim)
                    .components()
                    .any(|comp| matches!(comp, std::path::Component::ParentDir))
            {
                continue;
            }
            tx.execute(
                "INSERT INTO categories (id, name, folder, extensions, url_patterns, priority)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(id) DO UPDATE SET
                    name = excluded.name,
                    folder = excluded.folder,
                    extensions = excluded.extensions,
                    url_patterns = excluded.url_patterns,
                    priority = excluded.priority",
                params![c.id, c.name, c.folder, c.extensions, c.url_patterns, c.priority],
            )?;
            imported += 1;
        }
        for (k, v) in &payload.settings {
            if is_safe_import_setting_key(k) {
                let sanitized = if k.eq_ignore_ascii_case("proxy_url") {
                    redact_proxy_url_credentials(v)
                } else {
                    v.clone()
                };
                tx.execute(
                    "INSERT INTO settings (key, value) VALUES (?1, ?2)
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    params![k, sanitized],
                )?;
                imported += 1;
            }
        }
        for s in &payload.schedules {
            tx.execute(
                "INSERT INTO schedules (
                    id, queue_id, kind, start_hm, stop_hm, days_mask, one_time_ts,
                    power_action, enabled, stop_pending
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                 ON CONFLICT(id) DO UPDATE SET
                    queue_id = excluded.queue_id,
                    kind = excluded.kind,
                    start_hm = excluded.start_hm,
                    stop_hm = excluded.stop_hm,
                    days_mask = excluded.days_mask,
                    one_time_ts = excluded.one_time_ts,
                    power_action = excluded.power_action,
                    enabled = excluded.enabled,
                    stop_pending = excluded.stop_pending",
                params![
                    s.id,
                    s.queue_id,
                    s.kind,
                    s.start_hm,
                    s.stop_hm,
                    s.days_mask,
                    s.one_time_ts,
                    s.power_action,
                    s.enabled as i64,
                    s.stop_pending as i64
                ],
            )?;
            imported += 1;
        }
        let now = chrono::Utc::now().timestamp();
        for d in &payload.downloads {
            let lower_url = d.url.trim().to_ascii_lowercase();
            if !(lower_url.starts_with("http://") || lower_url.starts_with("https://")) {
                continue;
            }
            let dest_trim = d.dest_path.trim();
            if dest_trim.starts_with(r"\\")
                || Path::new(dest_trim)
                    .components()
                    .any(|comp| matches!(comp, std::path::Component::ParentDir))
            {
                continue;
            }
            let safe_status = match d.status.as_str() {
                "completed" | "failed" | "queued" | "cancelled" | "paused" => d.status.as_str(),
                _ => "paused",
            };
            let lower_final = d.final_url.trim().to_ascii_lowercase();
            let final_url = if lower_final.starts_with("http://") || lower_final.starts_with("https://") {
                &d.final_url
            } else {
                &d.url
            };
            let safe_filename = super::filename::sanitize_filename(&d.filename);
            tx.execute(
                "INSERT OR IGNORE INTO downloads (
                    id, url, final_url, filename, dest_path, total_size, downloaded, status,
                    error, connections, accept_ranges, created_at, updated_at,
                    category_id, queue_id, expected_checksum, priority, speed_limit_bps, completed_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, NULL, ?9, 0, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
                params![
                    d.id,
                    d.url,
                    final_url,
                    safe_filename,
                    d.dest_path,
                    d.total_size.map(to_i64).transpose()?,
                    to_i64(d.downloaded)?,
                    safe_status,
                    d.connections.clamp(1, 16) as i64,
                    if d.created_at > 0 { d.created_at } else { now },
                    now,
                    d.category_id,
                    d.queue_id.as_deref().or(Some("default")),
                    d.expected_checksum,
                    d.priority,
                    to_i64(d.speed_limit_bps)?,
                    d.completed_at
                ],
            )?;
            imported += 1;
        }
        tx.commit()?;
        Ok(imported)
    }
}

fn is_safe_import_setting_key(key: &str) -> bool {
    matches!(
        key.to_ascii_lowercase().as_str(),
        "connections"
            | "max_concurrent"
            | "notify_on_complete"
            | "speed_limit_bps"
            | "speed_limit_mode"
            | "http1_only"
            | "read_timeout_secs"
            | "memory_budget_mb"
            | "min_capture_size_kb"
            | "capture_enabled"
            | "hold_to_capture"
            | "excluded_sites"
            | "keep_awake"
            | "apply_server_timestamp"
            | "defender_scan_on_complete"
            | "duplicate_strategy"
            | "theme_mode"
            | "accent_color"
            | "mica_enabled"
            | "language"
            | "user_agent"
            | "check_updates_on_start"
            | "update_check_mode"
            | "update_skipped_tag"
            | "confirm_browser_capture"
            | "ui_motion"
            | "window_state_json"
    )
}

fn table_has_column(conn: &Connection, table: &str, column: &str) -> Result<bool, EngineError> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let rows = stmt.query_map([], |row| row.get::<_, String>(1))?;
    for row in rows {
        if row?.eq_ignore_ascii_case(column) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn add_column_if_missing(
    conn: &Connection,
    table: &str,
    column: &str,
    definition: &str,
) -> Result<(), EngineError> {
    if !table_has_column(conn, table, column)? {
        conn.execute(
            &format!("ALTER TABLE {table} ADD COLUMN {column} {definition}"),
            [],
        )?;
    }
    Ok(())
}

fn migrate(conn: &mut Connection) -> Result<(), EngineError> {
    let current: i32 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if current >= SCHEMA_VERSION {
        return Ok(());
    }

    if current < 1 {
        let tx = conn.transaction()?;
        add_column_if_missing(&tx, "downloads", "category_id", "TEXT")?;
        add_column_if_missing(&tx, "downloads", "queue_id", "TEXT")?;
        add_column_if_missing(&tx, "downloads", "expected_checksum", "TEXT")?;
        add_column_if_missing(&tx, "downloads", "source_url", "TEXT")?;
        add_column_if_missing(&tx, "downloads", "min_speed_note", "TEXT")?;
        add_column_if_missing(&tx, "downloads", "priority", "INTEGER NOT NULL DEFAULT 0")?;
        add_column_if_missing(&tx, "downloads", "server_mtime", "TEXT")?;
        add_column_if_missing(&tx, "downloads", "content_encoding", "TEXT")?;
        add_column_if_missing(&tx, "downloads", "content_type", "TEXT")?;
        tx.execute_batch(
            "
            CREATE INDEX IF NOT EXISTS idx_downloads_status_created
                ON downloads(status, created_at);
            CREATE INDEX IF NOT EXISTS idx_downloads_url
                ON downloads(url);
            CREATE INDEX IF NOT EXISTS idx_downloads_filename_size
                ON downloads(filename, total_size);
            CREATE INDEX IF NOT EXISTS idx_downloads_etag
                ON downloads(etag);
            PRAGMA user_version = 1;
            ",
        )?;
        tx.commit()?;
    }

    if current < 2 {
        let now = chrono::Utc::now().timestamp();
        let tx = conn.transaction()?;
        tx.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS queues (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                max_concurrent INTEGER NOT NULL DEFAULT 3,
                speed_limit_bps INTEGER NOT NULL DEFAULT 0,
                enabled INTEGER NOT NULL DEFAULT 1,
                stop_on_complete INTEGER NOT NULL DEFAULT 0,
                created_at INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS queue_items (
                queue_id TEXT NOT NULL,
                download_id TEXT NOT NULL,
                position INTEGER NOT NULL,
                state TEXT NOT NULL DEFAULT 'pending'
                    CHECK (state IN ('pending', 'trimmed', 'canceled', 'done')),
                PRIMARY KEY (queue_id, download_id),
                FOREIGN KEY (queue_id) REFERENCES queues(id) ON DELETE CASCADE,
                FOREIGN KEY (download_id) REFERENCES downloads(id) ON DELETE CASCADE
            );
            CREATE TABLE IF NOT EXISTS categories (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                folder TEXT NOT NULL,
                extensions TEXT NOT NULL DEFAULT '',
                url_patterns TEXT NOT NULL DEFAULT '',
                priority INTEGER NOT NULL DEFAULT 0
            );
            ",
        )?;
        tx.execute(
            "INSERT OR IGNORE INTO queues (id, name, max_concurrent, speed_limit_bps, enabled, stop_on_complete, created_at)
             VALUES ('default', 'Genel', 3, 0, 1, 0, ?1)",
            params![now],
        )?;
        let defaults = [
            ("videos", "Videolar", "Videos", "mp4,mkv,webm,avi,mov,flv,wmv,m4v,ts", "", 10),
            ("music", "Müzik", "Music", "mp3,flac,wav,aac,m4a,ogg,opus,wma", "", 10),
            ("documents", "Belgeler", "Documents", "pdf,doc,docx,xls,xlsx,ppt,pptx,txt,csv,epub,rtf", "", 10),
            ("archives", "Arşivler", "Archives", "zip,rar,7z,tar,gz,bz2,xz,zst,iso", "", 10),
            ("programs", "Programlar", "Programs", "exe,msi,msix,appx,dmg,pkg,deb,rpm,appimage", "", 10),
        ];
        for (id, name, folder, exts, patterns, prio) in defaults {
            tx.execute(
                "INSERT OR IGNORE INTO categories (id, name, folder, extensions, url_patterns, priority)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![id, name, folder, exts, patterns, prio],
            )?;
        }
        tx.execute_batch("PRAGMA user_version = 2;")?;
        tx.commit()?;
    }

    if current < 3 {
        let tx = conn.transaction()?;
        tx.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS host_limits (
                host TEXT PRIMARY KEY,
                max_connections INTEGER NOT NULL,
                few_requests INTEGER NOT NULL DEFAULT 0,
                updated_at INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS tool_cache (
                name TEXT PRIMARY KEY,
                path TEXT NOT NULL,
                origin TEXT NOT NULL,
                size INTEGER NOT NULL,
                mtime INTEGER NOT NULL,
                version TEXT NOT NULL,
                is_custom INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE IF NOT EXISTS schedules (
                id TEXT PRIMARY KEY,
                queue_id TEXT NOT NULL,
                kind TEXT NOT NULL,
                start_hm TEXT,
                stop_hm TEXT,
                days_mask INTEGER NOT NULL DEFAULT 127,
                one_time_ts INTEGER,
                power_action TEXT,
                enabled INTEGER NOT NULL DEFAULT 1,
                stop_pending INTEGER NOT NULL DEFAULT 0,
                FOREIGN KEY (queue_id) REFERENCES queues(id) ON DELETE CASCADE
            );
            PRAGMA user_version = 3;
            ",
        )?;
        tx.commit()?;
    }

    if current < 4 {
        let tx = conn.transaction()?;
        let updates = [
            ("videos", "Videolar", "Videos"),
            ("music", "Müzik", "Music"),
            ("documents", "Belgeler", "Documents"),
            ("archives", "Arşivler", "Archives"),
            ("programs", "Programlar", "Programs"),
        ];
        for (id, old_folder, new_folder) in updates {
            tx.execute(
                "UPDATE categories SET folder = ?1 WHERE id = ?2 AND folder = ?3",
                params![new_folder, id, old_folder],
            )?;
        }
        tx.execute_batch("PRAGMA user_version = 4;")?;
        tx.commit()?;
    }

    if current < 5 {
        let tx = conn.transaction()?;
        add_column_if_missing(&tx, "downloads", "speed_limit_bps", "INTEGER NOT NULL DEFAULT 0")?;
        add_column_if_missing(&tx, "downloads", "custom_headers_json", "TEXT")?;
        add_column_if_missing(&tx, "downloads", "whole_file_md5", "TEXT")?;
        add_column_if_missing(&tx, "downloads", "completed_at", "INTEGER")?;
        add_column_if_missing(&tx, "downloads", "media_meta_json", "TEXT")?;
        add_column_if_missing(&tx, "downloads", "subtitles_json", "TEXT")?;
        add_column_if_missing(&tx, "downloads", "cookies_encrypted", "INTEGER NOT NULL DEFAULT 0")?;
        tx.execute_batch("PRAGMA user_version = 5;")?;
        tx.commit()?;
    }

    Ok(())
}

fn map_download(row: &rusqlite::Row<'_>) -> rusqlite::Result<DownloadRecord> {
    let total_size = match row.get::<_, Option<i64>>(5)? {
        Some(v) => Some(from_i64_sql(v)?),
        None => None,
    };
    let raw_cookies: Option<String> = row.get(13)?;
    let cookies_encrypted = row.get::<_, i64>(33).unwrap_or(0) != 0;
    let cookies = raw_cookies.map(|c| {
        if cookies_encrypted || c.starts_with("dpapi:") {
            unprotect_secret(&c)
        } else {
            c
        }
    });
    Ok(DownloadRecord {
        id: row.get(0)?,
        url: row.get(1)?,
        final_url: row.get(2)?,
        filename: row.get(3)?,
        dest_path: row.get(4)?,
        total_size,
        downloaded: from_i64_sql(row.get::<_, i64>(6)?)?,
        status: row.get(7)?,
        error: row.get(8)?,
        connections: row.get::<_, i64>(9)?.max(1) as u32,
        accept_ranges: row.get::<_, i64>(10)? != 0,
        etag: row.get(11)?,
        last_modified: row.get(12)?,
        cookies,
        referrer: row.get(14)?,
        user_agent: row.get(15)?,
        created_at: row.get(16)?,
        updated_at: row.get(17)?,
        category_id: row.get(18)?,
        queue_id: row.get(19)?,
        expected_checksum: row.get(20)?,
        source_url: row.get(21)?,
        min_speed_note: row.get(22)?,
        priority: row.get(23)?,
        server_mtime: row.get(24)?,
        content_encoding: row.get(25)?,
        content_type: row.get(26)?,
        speed_limit_bps: from_i64_sql(row.get::<_, i64>(27).unwrap_or(0))?,
        custom_headers_json: row.get(28)?,
        whole_file_md5: row.get(29)?,
        completed_at: row.get(30)?,
        media_meta_json: row.get(31)?,
        subtitles_json: row.get(32)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_record(id: &str, url: &str, filename: &str, size: Option<u64>) -> DownloadRecord {
        DownloadRecord {
            id: id.into(),
            url: url.into(),
            final_url: url.into(),
            filename: filename.into(),
            dest_path: format!("C:\\Downloads\\{filename}"),
            total_size: size,
            downloaded: 0,
            status: "queued".into(),
            error: None,
            connections: 8,
            accept_ranges: true,
            etag: Some("\"et1\"".into()),
            last_modified: None,
            cookies: Some("sid=secret".into()),
            referrer: None,
            user_agent: None,
            created_at: 100,
            updated_at: 100,
            category_id: None,
            queue_id: Some("default".into()),
            expected_checksum: None,
            source_url: None,
            min_speed_note: None,
            priority: 0,
            server_mtime: None,
            content_encoding: None,
            content_type: None,
            speed_limit_bps: 0,
            custom_headers_json: None,
            whole_file_md5: None,
            completed_at: None,
            media_meta_json: None,
            subtitles_json: None,
        }
    }

    #[test]
    fn migrates_legacy_v0_schema_and_seeds_defaults() {
        let tmp = tempfile::tempdir().unwrap();
        let db_path = tmp.path().join("legacy.db");
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(
                "
                CREATE TABLE downloads (
                    id TEXT PRIMARY KEY,
                    url TEXT NOT NULL,
                    final_url TEXT NOT NULL,
                    filename TEXT NOT NULL,
                    dest_path TEXT NOT NULL,
                    total_size INTEGER,
                    downloaded INTEGER NOT NULL DEFAULT 0,
                    status TEXT NOT NULL,
                    error TEXT,
                    connections INTEGER NOT NULL,
                    accept_ranges INTEGER NOT NULL DEFAULT 0,
                    etag TEXT,
                    last_modified TEXT,
                    cookies TEXT,
                    referrer TEXT,
                    user_agent TEXT,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                INSERT INTO downloads VALUES (
                    'old1', 'https://example.com/a.zip', 'https://example.com/a.zip',
                    'a.zip', 'C:\\a.zip', 1024, 512, 'paused', NULL,
                    4, 1, '\"old\"', NULL, 'c=1', NULL, NULL, 10, 20
                );
                ",
            )
            .unwrap();
        }

        let store = Store::open(&db_path).unwrap();
        assert_eq!(store.schema_version().unwrap(), SCHEMA_VERSION);
        let old = store.get_download("old1").unwrap().unwrap();
        assert_eq!(old.downloaded, 512);
        assert_eq!(old.priority, 0);
        assert!(store.list_queues().unwrap().iter().any(|q| q.name == "Genel"));
        assert!(store.list_categories().unwrap().len() >= 5);
        store.wal_checkpoint_truncate().unwrap();
    }

    #[test]
    fn safe_u64_i64_conversion_rejects_overflow_and_negative() {
        assert_eq!(to_i64(42).unwrap(), 42);
        assert!(to_i64(u64::MAX).is_err());
        assert_eq!(from_i64(42).unwrap(), 42);
        assert!(from_i64(-1).is_err());
    }

    #[test]
    fn batch_progress_cookie_clear_duplicates_and_rollback() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::open(&tmp.path().join("app.db")).unwrap();

        let rec = sample_record("d1", "https://example.com/f.bin", "f.bin", Some(1000));
        store.insert_download(&rec).unwrap();

        // Batch upsert progress commits in one transaction.
        let segs = vec![SegmentRecord {
            download_id: "d1".into(),
            idx: 0,
            start_byte: 0,
            end_byte: 999,
            downloaded: 250,
        }];
        store
            .batch_upsert_progress(&[("d1".into(), 250, segs)])
            .unwrap();
        assert_eq!(store.get_download("d1").unwrap().unwrap().downloaded, 250);
        assert_eq!(store.segments("d1").unwrap()[0].downloaded, 250);

        // Overflow in second segment rolls back replace_segments atomically.
        let bad = vec![
            SegmentRecord {
                download_id: "d1".into(),
                idx: 0,
                start_byte: 0,
                end_byte: 499,
                downloaded: 10,
            },
            SegmentRecord {
                download_id: "d1".into(),
                idx: 1,
                start_byte: 500,
                end_byte: u64::MAX,
                downloaded: 0,
            },
        ];
        assert!(store.replace_segments("d1", &bad).is_err());
        assert_eq!(store.segments("d1").unwrap()[0].downloaded, 250);

        // Duplicate detection & cookie clearing.
        let dups = store
            .find_duplicates("https://other.example/x", "f.bin", Some(1000), None)
            .unwrap();
        assert_eq!(dups.len(), 1);
        store.clear_cookies_for_download("d1").unwrap();
        assert!(store.get_download("d1").unwrap().unwrap().cookies.is_none());

        // Queue items reorder & JSON snapshot strips unsafe keys.
        store
            .upsert_queue_item(&QueueItemRecord {
                queue_id: "default".into(),
                download_id: "d1".into(),
                position: 0,
                state: "pending".into(),
            })
            .unwrap();
        store
            .reorder_queue_items("default", &["d1".into()])
            .unwrap();
        assert_eq!(store.list_queue_items("default").unwrap().len(), 1);

        store.save_setting_raw("custom_command", "evil.exe").unwrap();
        store.save_setting_raw("download_dir", "C:\\DL").unwrap();
        store.save_setting_raw("theme_mode", "dark").unwrap();
        let snap = store.export_snapshot_json().unwrap();
        let store2 = Store::open(&tmp.path().join("app2.db")).unwrap();
        store2.import_snapshot_json(&snap).unwrap();
        assert!(store2.load_setting_raw("custom_command").unwrap().is_none());
        assert!(store2.load_setting_raw("download_dir").unwrap().is_none());
        assert_eq!(
            store2.load_setting_raw("theme_mode").unwrap().as_deref(),
            Some("dark")
        );
    }

    #[test]
    fn migrates_v3_turkish_category_folders_to_english_preserving_custom() {
        let tmp = tempfile::tempdir().unwrap();
        let db_path = tmp.path().join("v3.sqlite");
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(
                "
                CREATE TABLE downloads (
                    id TEXT PRIMARY KEY,
                    url TEXT NOT NULL,
                    final_url TEXT NOT NULL,
                    filename TEXT NOT NULL,
                    dest_path TEXT NOT NULL,
                    total_size INTEGER,
                    downloaded INTEGER NOT NULL DEFAULT 0,
                    status TEXT NOT NULL,
                    error TEXT,
                    connections INTEGER NOT NULL,
                    accept_ranges INTEGER NOT NULL DEFAULT 0,
                    etag TEXT,
                    last_modified TEXT,
                    cookies TEXT,
                    referrer TEXT,
                    user_agent TEXT,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL,
                    category_id TEXT,
                    queue_id TEXT,
                    expected_checksum TEXT,
                    source_url TEXT,
                    min_speed_note TEXT,
                    priority INTEGER NOT NULL DEFAULT 0,
                    server_mtime TEXT,
                    content_encoding TEXT,
                    content_type TEXT
                );
                CREATE TABLE segments (
                    download_id TEXT NOT NULL,
                    idx INTEGER NOT NULL,
                    start_byte INTEGER NOT NULL,
                    end_byte INTEGER NOT NULL,
                    downloaded INTEGER NOT NULL DEFAULT 0,
                    PRIMARY KEY (download_id, idx)
                );
                CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                CREATE TABLE queues (
                    id TEXT PRIMARY KEY,
                    name TEXT NOT NULL,
                    max_concurrent INTEGER NOT NULL DEFAULT 3,
                    speed_limit_bps INTEGER NOT NULL DEFAULT 0,
                    enabled INTEGER NOT NULL DEFAULT 1,
                    stop_on_complete INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL
                );
                CREATE TABLE categories (
                    id TEXT PRIMARY KEY,
                    name TEXT NOT NULL,
                    folder TEXT NOT NULL,
                    extensions TEXT NOT NULL DEFAULT '',
                    url_patterns TEXT NOT NULL DEFAULT '',
                    priority INTEGER NOT NULL DEFAULT 0
                );
                INSERT INTO categories VALUES ('videos', 'Videolar', 'Videolar', 'mp4', '', 10);
                INSERT INTO categories VALUES ('music', 'Müzik', 'Müzik', 'mp3', '', 10);
                INSERT INTO categories VALUES ('documents', 'Belgeler', 'Belgeler', 'pdf', '', 10);
                INSERT INTO categories VALUES ('archives', 'Arşivler', 'Arşivler', 'zip', '', 10);
                INSERT INTO categories VALUES ('programs', 'Programlar', 'MyApps', 'exe', '', 10);
                PRAGMA user_version = 3;
                ",
            )
            .unwrap();
        }

        let store = Store::open(&db_path).unwrap();
        assert_eq!(store.schema_version().unwrap(), SCHEMA_VERSION);
        let cats = store.list_categories().unwrap();
        let find = |id: &str| cats.iter().find(|c| c.id == id).unwrap();
        assert_eq!(find("videos").name, "Videolar");
        assert_eq!(find("videos").folder, "Videos");
        assert_eq!(find("music").folder, "Music");
        assert_eq!(find("documents").folder, "Documents");
        assert_eq!(find("archives").name, "Arşivler");
        assert_eq!(find("archives").folder, "Archives");
        assert_eq!(find("programs").folder, "MyApps");
    }
}
