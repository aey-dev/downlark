//! Resumable downloading of the separate video + audio direct streams resolved by `yt-dlp`.
//!
//! Unlike HLS/DASH segments, each stream here is one large file, so its `.part` survives pause,
//! stop and stream errors. A small `.part.meta` sidecar identifies what the bytes belong to.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncSeekExt, AsyncWriteExt};

use super::*;

const WORK_DIR_SUFFIX: &str = ".mdm-ytdlp";
const OWNER_FILE: &str = "owner";
const OVERLAP: u64 = 64 * 1024;

/// One direct stream as resolved by `yt-dlp`.
#[derive(Debug, Clone, Default)]
pub struct YtStream {
    pub url: String,
    pub format_id: String,
    /// `filesize`, or `filesize_approx` when `exact_size` is false.
    pub size: Option<u64>,
    pub exact_size: bool,
}

pub struct SplitOutcome {
    /// Completed stream files, video first; shorter than two when the job was stopped.
    pub files: Vec<PathBuf>,
    pub downloaded: u64,
}

/// Sidecar stored next to a stream file. Written once per response, never per chunk.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct PartMeta {
    format_id: String,
    /// Size confirmed by the server (`Content-Length` / `Content-Range`).
    total: Option<u64>,
    etag: Option<String>,
    last_modified: Option<String>,
}

impl PartMeta {
    fn matches(&self, stream: &YtStream) -> bool {
        self.format_id == stream.format_id
            && match (stream.exact_size, stream.size, self.total) {
                (true, Some(fresh), Some(known)) => fresh == known,
                _ => true,
            }
    }
}

pub fn work_dir_for(dest: &Path) -> PathBuf {
    let output = ensure_media_output_path(dest, "mp4");
    PathBuf::from(format!("{}{WORK_DIR_SUFFIX}", output.to_string_lossy()))
}

fn owner_of(work_dir: &Path) -> Option<String> {
    std::fs::read_to_string(filename::long_path(&work_dir.join(OWNER_FILE))).ok()
}

/// True when `dest` already holds unfinished split-stream data belonging to `id`.
pub fn is_continuation(dest: &Path, id: &str, downloaded: u64) -> bool {
    let dir = work_dir_for(dest);
    match owner_of(&dir) {
        Some(owner) => owner == id,
        // Work directory left by a version that did not record an owner.
        None => downloaded > 0 && filename::long_path(&dir).is_dir(),
    }
}

/// Picks a destination for a new job whose path and work directory no other job is using.
/// `split` additionally reserves the work directory for `id`.
pub fn reserve_dest(dir: &Path, name: &str, id: &str, split: bool) -> std::io::Result<PathBuf> {
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) => (s, format!(".{e}")),
        None => (name, String::new()),
    };
    std::fs::create_dir_all(filename::long_path(dir))?;
    for i in 0..1000 {
        let candidate = if i == 0 {
            unique_path(dir, name)
        } else {
            unique_path(dir, &format!("{stem} ({i}){ext}"))
        };
        let work = work_dir_for(&candidate);
        if split {
            match std::fs::create_dir(filename::long_path(&work)) {
                Ok(()) => {
                    std::fs::write(filename::long_path(&work.join(OWNER_FILE)), id)?;
                    return Ok(candidate);
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    if owner_of(&work).as_deref() == Some(id) {
                        return Ok(candidate);
                    }
                }
                Err(e) => return Err(e),
            }
        } else if !filename::long_path(&work).exists() || owner_of(&work).as_deref() == Some(id) {
            return Ok(candidate);
        }
    }
    Err(std::io::Error::other("Boş hedef dosya adı bulunamadı"))
}

/// Removes the temporary stream directory of an unfinished job. Never touches the output file.
pub fn remove_work_dir(dest: &Path, id: &str) {
    let dir = work_dir_for(dest);
    if owner_of(&dir).is_none_or(|owner| owner == id) {
        let _ = std::fs::remove_dir_all(filename::long_path(&dir));
    }
}

fn file_len(path: &Path) -> Option<u64> {
    std::fs::metadata(filename::long_path(path))
        .ok()
        .filter(|m| m.is_file())
        .map(|m| m.len())
}

fn meta_path(part: &Path) -> PathBuf {
    PathBuf::from(format!("{}.meta", part.to_string_lossy()))
}

fn load_meta(part: &Path) -> Option<PartMeta> {
    let raw = std::fs::read(filename::long_path(&meta_path(part))).ok()?;
    serde_json::from_slice(&raw).ok()
}

fn save_meta(part: &Path, meta: &PartMeta) -> std::io::Result<()> {
    let raw = serde_json::to_vec(meta).map_err(std::io::Error::other)?;
    std::fs::write(filename::long_path(&meta_path(part)), raw)
}

fn discard(part: &Path) -> std::io::Result<()> {
    for p in [part.to_path_buf(), meta_path(part)] {
        match std::fs::remove_file(filename::long_path(&p)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    Ok(())
}

struct Ctx<'a> {
    client: &'a Client,
    origin_url: &'a str,
    headers: &'a HeaderMap,
    control: &'a Arc<JobControl>,
    limiters: &'a [Arc<GcraLimiter>],
    read_timeout: Duration,
    record: &'a DownloadRecord,
    store: &'a Arc<Mutex<Store>>,
    on_progress: &'a Arc<dyn Fn(DownloadView) + Send + Sync>,
}

struct Progress {
    /// Current length of each stream file on disk.
    done: [u64; 2],
    totals: [Option<u64>; 2],
    saved_total: Option<Option<u64>>,
    speed: SpeedMeter,
    shown: ShownSpeed,
    last_emit: Instant,
    last_db: Instant,
}

impl Progress {
    fn downloaded(&self) -> u64 {
        self.done[0].saturating_add(self.done[1])
    }

    fn total(&self) -> Option<u64> {
        let sum = self.totals[0]?.saturating_add(self.totals[1]?);
        // An underestimate is worse than no total at all.
        (sum >= self.downloaded()).then_some(sum)
    }

    fn emit(&mut self, ctx: &Ctx<'_>) {
        self.last_emit = Instant::now();
        let now = Instant::now();
        let speed = self.shown.update(self.speed.rate(now), now);
        emit_live(
            ctx.record,
            self.downloaded(),
            self.total(),
            "downloading",
            speed,
            ctx.on_progress,
        );
    }

    /// Persists the byte count, plus the total whenever it changes.
    async fn checkpoint(&mut self, ctx: &Ctx<'_>) {
        self.last_db = Instant::now();
        let total = self.total();
        let total_changed = self.saved_total != Some(total);
        self.saved_total = Some(total);
        let downloaded = self.downloaded();
        let store = ctx.store.clone();
        let id = ctx.record.id.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let db = store.lock();
            if total_changed {
                let _ = db.set_total_and_downloaded(&id, total, downloaded);
            } else {
                let _ = db.set_downloaded(&id, downloaded);
            }
        })
        .await;
    }
}

/// Downloads (or resumes) the video and audio streams into `work_dir`.
///
/// Returns early with a partial `files` list when the job is paused or cancelled; the `.part`
/// files stay on disk and cancellation cleanup is left to the caller.
#[allow(clippy::too_many_arguments)]
pub async fn download_split_streams(
    client: &Client,
    video: &YtStream,
    audio: &YtStream,
    work_dir: &Path,
    headers: &HeaderMap,
    control: &Arc<JobControl>,
    limiters: &[Arc<GcraLimiter>],
    read_timeout: Duration,
    record: &DownloadRecord,
    store: &Arc<Mutex<Store>>,
    on_progress: &Arc<dyn Fn(DownloadView) + Send + Sync>,
) -> Result<SplitOutcome, EngineError> {
    std::fs::create_dir_all(filename::long_path(work_dir))?;
    match owner_of(work_dir) {
        Some(owner) if owner != record.id => {
            if store.lock().get_download(&owner)?.is_some() {
                return Err(EngineError::Message(
                    "Hedef dosya başka bir indirme tarafından kullanılıyor".into(),
                ));
            }
            std::fs::remove_dir_all(filename::long_path(work_dir))?;
            std::fs::create_dir_all(filename::long_path(work_dir))?;
        }
        _ => {}
    }
    std::fs::write(filename::long_path(&work_dir.join(OWNER_FILE)), &record.id)?;

    let ctx = Ctx {
        client,
        origin_url: &record.url,
        headers,
        control,
        limiters,
        read_timeout,
        record,
        store,
        on_progress,
    };
    let streams = [video, audio];
    let finals = [work_dir.join("yv_000000.ts"), work_dir.join("ya_000000.ts")];
    let parts = [
        work_dir.join("yv_000000.ts.part"),
        work_dir.join("ya_000000.ts.part"),
    ];

    let mut progress = Progress {
        done: [0; 2],
        totals: [video.size, audio.size],
        saved_total: None,
        speed: SpeedMeter::new(),
        shown: ShownSpeed::new(),
        last_emit: Instant::now(),
        last_db: Instant::now(),
    };

    // Drop leftovers that belong to another format before counting anything.
    for i in 0..2 {
        let meta = load_meta(&parts[i]).filter(|m| m.matches(streams[i]));
        let finished = file_len(&finals[i]);
        let usable = meta.as_ref().is_some_and(|m| {
            finished.is_none_or(|len| m.total.is_none_or(|total| total == len))
        });
        if !usable {
            discard(&parts[i])?;
            let _ = std::fs::remove_file(filename::long_path(&finals[i]));
        }
        progress.done[i] = file_len(&finals[i])
            .or_else(|| file_len(&parts[i]))
            .unwrap_or(0);
        if let Some(total) = meta.filter(|_| usable).and_then(|m| m.total) {
            progress.totals[i] = Some(total);
        }
    }
    progress.checkpoint(&ctx).await;
    progress.emit(&ctx);

    let mut files = Vec::with_capacity(2);
    for i in 0..2 {
        if control.stopped() {
            break;
        }
        if file_len(&finals[i]).is_none() {
            let result =
                download_stream(&ctx, streams[i], &parts[i], i, &mut progress).await;
            progress.checkpoint(&ctx).await;
            if !result? {
                break;
            }
            std::fs::rename(
                filename::long_path(&parts[i]),
                filename::long_path(&finals[i]),
            )?;
            // The sidecar stays, so a completed stream can be validated on a later resume.
        }
        files.push(finals[i].clone());
    }

    Ok(SplitOutcome {
        files,
        downloaded: progress.downloaded(),
    })
}

/// Fills `part` with the whole stream. `Ok(false)` means the job was stopped.
async fn download_stream(
    ctx: &Ctx<'_>,
    stream: &YtStream,
    part: &Path,
    slot: usize,
    progress: &mut Progress,
) -> Result<bool, EngineError> {
    if site::is_ssrf_redirect_blocked(ctx.origin_url, &stream.url) {
        return Err(EngineError::Message(
            "Güvenlik nedeniyle medya segment adresi engellendi".into(),
        ));
    }
    let mut retry = RetryPolicy::new();
    // High-water mark: restarting from zero must not count as progress.
    let mut best = file_len(part).unwrap_or(0);

    /// Waits before the next attempt; returns `$err` once the retry budget is spent.
    macro_rules! retry_or {
        ($progressed:expr, $retry_after:expr, $err:expr) => {
            match retry.next_delay($progressed, $retry_after) {
                RetryOutcome::Delay(d) => {
                    tokio::select! {
                        _ = ctx.control.notify.notified() => return Ok(false),
                        _ = tokio::time::sleep(d) => continue,
                    }
                }
                _ => return Err($err),
            }
        };
    }

    loop {
        if ctx.control.stopped() {
            return Ok(false);
        }
        let mut have = file_len(part).unwrap_or(0);
        let mut meta = load_meta(part).filter(|m| m.matches(stream));
        if meta.is_none() {
            discard(part)?;
            have = 0;
        }
        progress.done[slot] = have;

        let validator = meta.as_ref().and_then(|m| {
            m.etag
                .clone()
                .or_else(|| m.last_modified.clone())
        });
        // Without a validator, re-fetch the tail and compare it with what is on disk.
        let overlap = if validator.is_none() {
            have.min(OVERLAP)
        } else {
            0
        };
        let start = have - overlap;

        let mut headers = ctx.headers.clone();
        if !site::cookies_may_go(ctx.origin_url, &stream.url) {
            headers.remove(COOKIE);
            headers.remove(reqwest::header::AUTHORIZATION);
        }
        if have > 0 {
            if let Ok(v) = HeaderValue::from_str(&format!("bytes={start}-")) {
                headers.insert(RANGE, v);
            }
            if let Some(v) = validator.as_deref().and_then(|v| HeaderValue::from_str(v).ok()) {
                headers.insert(reqwest::header::IF_RANGE, v);
            }
        }

        let response = tokio::select! {
            _ = ctx.control.notify.notified() => return Ok(false),
            r = tokio::time::timeout(ctx.read_timeout, ctx.client.get(&stream.url).headers(headers).send()) => r
        };
        let response = match response {
            Ok(Ok(r)) => r,
            Ok(Err(e)) => retry_or!(false, None, EngineError::from(e)),
            Err(_) => retry_or!(
                false,
                None,
                EngineError::Message("Medya akışı zaman aşımına uğradı".into())
            ),
        };

        let status = response.status().as_u16();
        let text_header = |name: reqwest::header::HeaderName| {
            response
                .headers()
                .get(name)
                .and_then(|v| v.to_str().ok())
                .map(str::to_string)
        };
        let etag = text_header(reqwest::header::ETAG)
            .as_deref()
            .and_then(probe::extract_strong_etag);
        let last_modified = text_header(reqwest::header::LAST_MODIFIED);
        let known_total = meta
            .as_ref()
            .and_then(|m| m.total)
            .or_else(|| stream.size.filter(|_| stream.exact_size));

        let (write_at, verify, server_total) = match status {
            200 => {
                // The server ignored Range (or the validator no longer matches): never append.
                meta = None;
                (0, 0, response.content_length())
            }
            206 if have > 0 => {
                let range = probe::parse_content_range(response.headers());
                let consistent = range.as_ref().is_some_and(|r| {
                    r.start == start
                        && r.total.is_none_or(|t| known_total.is_none_or(|k| k == t))
                }) && !matches!(
                    (meta.as_ref().and_then(|m| m.etag.as_deref()), etag.as_deref()),
                    (Some(old), Some(new)) if old != new
                );
                if !consistent {
                    discard(part)?;
                    retry_or!(
                        false,
                        None,
                        EngineError::Message("Geçersiz Content-Range yanıtı".into())
                    );
                }
                (have, overlap, range.and_then(|r| r.total).or(known_total))
            }
            416 if have > 0 => {
                let total = probe::parse_content_range_unsatisfied_total(response.headers())
                    .or(known_total);
                if total == Some(have) {
                    progress.totals[slot] = total;
                    return Ok(true);
                }
                discard(part)?;
                retry_or!(false, None, EngineError::Message("HTTP 416".into()));
            }
            429 | 500 | 502 | 503 | 504 => {
                let retry_after =
                    parse_retry_after(response.headers(), std::time::SystemTime::now());
                retry_or!(
                    false,
                    retry_after,
                    EngineError::Message(format!("Medya akışı HTTP {status}"))
                );
            }
            _ => {
                return Err(EngineError::Message(format!("Medya akışı HTTP {status}")));
            }
        };

        let expected = server_total.or(known_total);
        let mut file = tokio::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(filename::long_path(part))
            .await?;
        file.set_len(write_at).await?;
        file.seek(std::io::SeekFrom::Start(write_at)).await?;
        let new_meta = match meta {
            Some(old) => PartMeta {
                total: server_total.or(old.total),
                ..old
            },
            None => PartMeta {
                format_id: stream.format_id.clone(),
                total: server_total,
                etag,
                last_modified,
            },
        };
        save_meta(part, &new_meta)?;

        progress.done[slot] = write_at;
        if expected.is_some() {
            progress.totals[slot] = expected;
        }
        progress.checkpoint(ctx).await;
        progress.emit(ctx);

        let mut head: Vec<u8> = Vec::new();
        let mut verified = verify == 0;
        let mut mismatch = false;
        let mut failure: Option<EngineError> = None;
        let mut stopped = false;
        let mut body = response.bytes_stream();
        loop {
            if ctx.control.stopped() {
                stopped = true;
                break;
            }
            let next = tokio::select! {
                _ = ctx.control.notify.notified() => {
                    stopped = true;
                    break;
                }
                item = tokio::time::timeout(ctx.read_timeout, body.next()) => item
            };
            let chunk = match next {
                Ok(Some(Ok(chunk))) => chunk,
                Ok(Some(Err(e))) => {
                    failure = Some(EngineError::from(e));
                    break;
                }
                Ok(None) => break,
                Err(_) => {
                    failure = Some(EngineError::Message("Medya akışı okuma zaman aşımı".into()));
                    break;
                }
            };
            if !ctx.limiters.is_empty() {
                acquire_chain(ctx.limiters, chunk.len()).await;
            }
            progress.speed.record(chunk.len() as u64);
            let mut data: &[u8] = &chunk;
            if !verified {
                let take = data.len().min(verify as usize - head.len());
                head.extend_from_slice(&data[..take]);
                data = &data[take..];
                if head.len() < verify as usize {
                    continue;
                }
                if !verify_overlap_64k(part, start, &head)? {
                    mismatch = true;
                    break;
                }
                verified = true;
            }
            if let Err(e) = file.write_all(data).await {
                failure = Some(EngineError::from(e));
                break;
            }
            progress.done[slot] = progress.done[slot].saturating_add(data.len() as u64);
            if progress.last_emit.elapsed() >= PROGRESS_EMIT_INTERVAL {
                progress.emit(ctx);
            }
            if progress.last_db.elapsed() >= CHECKPOINT_INTERVAL {
                progress.checkpoint(ctx).await;
            }
        }
        // Keep whatever arrived: flush before the handle goes away.
        let flushed = file.flush().await;
        drop(file);
        flushed?;
        let len = file_len(part).unwrap_or(0);
        progress.done[slot] = len;

        if stopped {
            return Ok(false);
        }
        if mismatch {
            discard(part)?;
            retry_or!(
                false,
                None,
                EngineError::Message("Sunucudaki dosya değişti (örtüşme uyuşmazlığı)".into())
            );
        }
        if expected.is_some_and(|total| len > total) {
            discard(part)?;
            retry_or!(
                false,
                None,
                EngineError::Message("Medya akışı beklenenden uzun".into())
            );
        }
        let complete = verified
            && match expected {
                Some(total) => len == total,
                None => failure.is_none(),
            };
        if complete {
            progress.totals[slot] = Some(len);
            return Ok(true);
        }
        let progressed = len > best;
        best = best.max(len);
        retry_or!(
            progressed,
            None,
            failure.unwrap_or_else(|| EngineError::Message("Medya akışı eksik bitti".into()))
        );
    }
}
