use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, LazyLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use parking_lot::Mutex;
use tokio::sync::{oneshot, OwnedSemaphorePermit, Semaphore};

use super::filename::long_path;
use super::site::{days_from_civil, redact_url_credentials};

pub const DEFAULT_MEMORY_BUDGET: usize = 64 * 1024 * 1024;
pub const DEFAULT_WRITE_BUFFER: usize = 1024 * 1024;
pub const IDLE_FLUSH: Duration = Duration::from_millis(200);

const PART_ALLOC_STEP: u64 = 512 * 1024;
const PART_ALLOC_FORCE_INTERVAL: u64 = 8 * 1024 * 1024;
const RESCUE_COPY_BUF: usize = 4 * 1024 * 1024;
const RENAME_MAX_ATTEMPTS: u32 = 5;
const RENAME_BACKOFF_STEP_MS: u64 = 200;

/// Registry tracking which download job owns each active partial file on disk.
/// Prevents stale cleanup or concurrent jobs from deleting another job's file.
pub mod parts {
    use super::*;

    static OWNERS: LazyLock<Mutex<HashMap<PathBuf, String>>> =
        LazyLock::new(|| Mutex::new(HashMap::new()));

    fn key(path: &Path) -> PathBuf {
        #[cfg(windows)]
        {
            PathBuf::from(path.to_string_lossy().to_lowercase())
        }
        #[cfg(not(windows))]
        {
            path.to_path_buf()
        }
    }

    pub fn claim_owner(path: &Path, owner_id: &str) -> bool {
        let mut map = OWNERS.lock();
        let k = key(path);
        match map.get(&k) {
            Some(existing) if existing != owner_id => false,
            _ => {
                map.insert(k, owner_id.to_string());
                true
            }
        }
    }

    pub fn release_owner(path: &Path, owner_id: &str) {
        let mut map = OWNERS.lock();
        let k = key(path);
        if map.get(&k).map(String::as_str) == Some(owner_id) {
            map.remove(&k);
        }
    }

    pub fn is_owner(path: &Path, owner_id: &str) -> bool {
        OWNERS
            .lock()
            .get(&key(path))
            .map(String::as_str)
            == Some(owner_id)
    }

    pub fn remove_if_owned(path: &Path, owner_id: &str) -> io::Result<bool> {
        if !is_owner(path, owner_id) {
            return Ok(false);
        }
        let target = long_path(path);
        match fs::remove_file(&target) {
            Ok(()) => {
                release_owner(path, owner_id);
                Ok(true)
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                release_owner(path, owner_id);
                Ok(false)
            }
            Err(err) => Err(err),
        }
    }
}

/// Shared byte-level memory budget enforcing backpressure between network readers
/// and the dedicated disk writer thread.
pub struct MemoryBudget {
    semaphore: Arc<Semaphore>,
    total: AtomicUsize,
    pending_shrink: AtomicUsize,
}

impl MemoryBudget {
    pub fn new(total_bytes: usize) -> Arc<Self> {
        let clamped = total_bytes.clamp(1, Semaphore::MAX_PERMITS);
        Arc::new(Self {
            semaphore: Arc::new(Semaphore::new(clamped)),
            total: AtomicUsize::new(clamped),
            pending_shrink: AtomicUsize::new(0),
        })
    }

    pub async fn acquire(&self, bytes: usize) -> Result<OwnedSemaphorePermit, tokio::sync::AcquireError> {
        let cap = self.total().max(1);
        let want = bytes.max(1).min(cap).min(u32::MAX as usize) as u32;
        self.semaphore.clone().acquire_many_owned(want).await
    }

    pub fn try_acquire(&self, bytes: usize) -> Option<OwnedSemaphorePermit> {
        let cap = self.total().max(1);
        let want = bytes.max(1).min(cap).min(u32::MAX as usize) as u32;
        self.semaphore.clone().try_acquire_many_owned(want).ok()
    }

    pub fn available(&self) -> usize {
        self.semaphore.available_permits()
    }

    pub fn total(&self) -> usize {
        self.total.load(Ordering::Acquire)
    }

    pub fn is_low(&self) -> bool {
        self.available() < self.total() / 4
    }

    /// Resizes the budget live without restarting active downloads.
    pub fn resize(&self, new_bytes: usize) {
        let target = new_bytes.clamp(1, Semaphore::MAX_PERMITS);
        let old = self.total.swap(target, Ordering::AcqRel);
        if target > old {
            let mut grow = target - old;
            let pending = self.pending_shrink.load(Ordering::Acquire);
            if pending > 0 {
                let offset = pending.min(grow);
                self.pending_shrink.fetch_sub(offset, Ordering::AcqRel);
                grow -= offset;
            }
            if grow > 0 {
                self.semaphore.add_permits(grow);
            }
        } else if target < old {
            let mut shrink = old - target;
            while shrink > 0 {
                let step = shrink.min(u32::MAX as usize) as u32;
                match self.semaphore.try_acquire_many(step) {
                    Ok(permits) => {
                        permits.forget();
                        shrink -= step as usize;
                    }
                    Err(_) => {
                        let avail = self.semaphore.available_permits();
                        if avail == 0 {
                            break;
                        }
                        let take = avail.min(shrink).min(u32::MAX as usize) as u32;
                        if let Ok(permits) = self.semaphore.try_acquire_many(take) {
                            permits.forget();
                            shrink -= take as usize;
                        } else {
                            break;
                        }
                    }
                }
            }
            if shrink > 0 {
                self.pending_shrink.fetch_add(shrink, Ordering::AcqRel);
            }
        }
    }

    /// Drops a permit while absorbing any deferred shrink from [`Self::resize`].
    pub fn release_permit(&self, mut permit: OwnedSemaphorePermit) {
        let mut pending = self.pending_shrink.load(Ordering::Acquire);
        while pending > 0 {
            let num = permit.num_permits();
            let take = pending.min(num);
            match self.pending_shrink.compare_exchange_weak(
                pending,
                pending - take,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => {
                    if take == num {
                        permit.forget();
                        return;
                    }
                    if let Some(shrunk) = permit.split(take) {
                        shrunk.forget();
                    }
                    drop(permit);
                    return;
                }
                Err(actual) => pending = actual,
            }
        }
        drop(permit);
    }
}

pub struct WritePacket {
    pub seg_idx: u32,
    pub offset: u64,
    pub data: Bytes,
    pub permit: OwnedSemaphorePermit,
}

enum WriterMsg {
    Data(WritePacket),
    Checkpoint {
        sync: bool,
        reply: oneshot::Sender<Result<HashMap<u32, u64>, io::Error>>,
    },
    CheckpointSync {
        sync: bool,
        reply: mpsc::SyncSender<Result<HashMap<u32, u64>, io::Error>>,
    },
    Discard {
        reply: Option<mpsc::SyncSender<()>>,
    },
}

struct PendingRun {
    start_offset: u64,
    next_offset: u64,
    buf: Vec<u8>,
    permits: Vec<OwnedSemaphorePermit>,
}

/// Handle to a dedicated OS disk-writer thread (`mdm-writer`) backed by dual
/// file handles (one for positional writes, one for `sync_data`).
pub struct WriterHandle {
    tx: Mutex<Option<Sender<WriterMsg>>>,
    thread: Mutex<Option<JoinHandle<()>>>,
    io_poisoned: Arc<AtomicBool>,
    last_error: Arc<Mutex<Option<String>>>,
}

impl WriterHandle {
    pub fn open(
        path: &Path,
        budget: Arc<MemoryBudget>,
        write_buffer_bytes: usize,
    ) -> io::Result<Self> {
        let target = long_path(path);
        let write_file = OpenOptions::new().read(true).write(true).open(&target)?;
        // Prefer an independent kernel file object so FlushFileBuffers does not
        // serialize concurrent positional writes on NTFS.
        let sync_file = OpenOptions::new()
            .write(true)
            .open(&target)
            .or_else(|_| write_file.try_clone())?;

        let (tx, rx) = mpsc::channel::<WriterMsg>();
        let io_poisoned = Arc::new(AtomicBool::new(false));
        let last_error = Arc::new(Mutex::new(None));
        let poisoned_clone = io_poisoned.clone();
        let err_clone = last_error.clone();
        let buf_limit = write_buffer_bytes.max(4096);

        let handle = thread::Builder::new()
            .name("mdm-writer".into())
            .spawn(move || {
                writer_loop(
                    rx,
                    write_file,
                    sync_file,
                    budget,
                    buf_limit,
                    poisoned_clone,
                    err_clone,
                );
            })?;

        Ok(Self {
            tx: Mutex::new(Some(tx)),
            thread: Mutex::new(Some(handle)),
            io_poisoned,
            last_error,
        })
    }

    pub fn is_poisoned(&self) -> bool {
        self.io_poisoned.load(Ordering::Acquire)
    }

    pub fn last_error(&self) -> Option<String> {
        self.last_error.lock().clone()
    }

    pub fn enqueue(&self, packet: WritePacket) -> Result<(), io::Error> {
        if self.is_poisoned() {
            return Err(poisoned_err(&self.last_error));
        }
        let guard = self.tx.lock();
        let Some(tx) = guard.as_ref() else {
            return Err(io::Error::new(io::ErrorKind::BrokenPipe, "writer closed"));
        };
        tx.send(WriterMsg::Data(packet))
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "writer thread stopped"))
    }

    /// Flushes all pending buffers, optionally runs `sync_data()`, and returns
    /// durable end offsets (exclusive) per segment written only after success.
    pub async fn checkpoint(&self, sync: bool) -> Result<HashMap<u32, u64>, io::Error> {
        let (reply_tx, reply_rx) = oneshot::channel();
        {
            let guard = self.tx.lock();
            let Some(tx) = guard.as_ref() else {
                return Err(io::Error::new(io::ErrorKind::BrokenPipe, "writer closed"));
            };
            tx.send(WriterMsg::Checkpoint {
                sync,
                reply: reply_tx,
            })
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "writer thread stopped"))?;
        }
        reply_rx
            .await
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "writer dropped checkpoint"))?
    }

    pub fn checkpoint_blocking(&self, sync: bool) -> Result<HashMap<u32, u64>, io::Error> {
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        {
            let guard = self.tx.lock();
            let Some(tx) = guard.as_ref() else {
                return Err(io::Error::new(io::ErrorKind::BrokenPipe, "writer closed"));
            };
            tx.send(WriterMsg::CheckpointSync {
                sync,
                reply: reply_tx,
            })
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "writer thread stopped"))?;
        }
        reply_rx
            .recv()
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "writer dropped checkpoint"))?
    }

    /// Drops pending buffers without writing or fsyncing and joins the writer
    /// thread so Windows releases all file handles immediately for deletion.
    pub fn discard(&self) {
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        let maybe_tx = self.tx.lock().take();
        if let Some(tx) = maybe_tx {
            let _ = tx.send(WriterMsg::Discard {
                reply: Some(reply_tx),
            });
            drop(tx);
            let _ = reply_rx.recv_timeout(Duration::from_secs(2));
        }
        if let Some(handle) = self.thread.lock().take() {
            let _ = handle.join();
        }
    }

    /// Gracefully closes the writer thread after flushing remaining buffers.
    pub fn finish(&self, sync: bool) -> Result<HashMap<u32, u64>, io::Error> {
        let result = self.checkpoint_blocking(sync);
        self.tx.lock().take();
        if let Some(handle) = self.thread.lock().take() {
            let _ = handle.join();
        }
        result
    }
}

impl Drop for WriterHandle {
    fn drop(&mut self) {
        self.tx.lock().take();
        if let Some(handle) = self.thread.lock().take() {
            let _ = handle.join();
        }
    }
}

fn poisoned_err(last_error: &Arc<Mutex<Option<String>>>) -> io::Error {
    let msg = last_error
        .lock()
        .clone()
        .unwrap_or_else(|| "writer poisoned by prior I/O error".into());
    io::Error::other(msg)
}

fn writer_loop(
    rx: mpsc::Receiver<WriterMsg>,
    mut write_file: File,
    sync_file: File,
    budget: Arc<MemoryBudget>,
    buf_limit: usize,
    io_poisoned: Arc<AtomicBool>,
    last_error: Arc<Mutex<Option<String>>>,
) {
    let mut pending: HashMap<u32, PendingRun> = HashMap::new();
    let mut written_end: HashMap<u32, u64> = HashMap::new();
    let mut durable_end: HashMap<u32, u64> = HashMap::new();

    let record_poison = |err: &io::Error| {
        io_poisoned.store(true, Ordering::Release);
        let mut guard = last_error.lock();
        if guard.is_none() {
            *guard = Some(err.to_string());
        }
    };

    let flush_run = |seg_idx: u32,
                     run: PendingRun,
                     wf: &mut File,
                     we: &mut HashMap<u32, u64>|
     -> io::Result<()> {
        let res = if io_poisoned.load(Ordering::Acquire) {
            Err(poisoned_err(&last_error))
        } else if !run.buf.is_empty() {
            write_all_at(wf, run.start_offset, &run.buf)
        } else {
            Ok(())
        };
        for p in run.permits {
            budget.release_permit(p);
        }
        match res {
            Ok(()) => {
                let entry = we.entry(seg_idx).or_insert(0);
                if run.next_offset > *entry {
                    *entry = run.next_offset;
                }
                Ok(())
            }
            Err(err) => {
                record_poison(&err);
                Err(err)
            }
        }
    };

    let flush_all = |pending_map: &mut HashMap<u32, PendingRun>,
                     wf: &mut File,
                     we: &mut HashMap<u32, u64>|
     -> io::Result<()> {
        let items: Vec<(u32, PendingRun)> = pending_map.drain().collect();
        let mut first_err: Option<io::Error> = None;
        for (seg_idx, run) in items {
            if let Err(err) = flush_run(seg_idx, run, wf, we) {
                if first_err.is_none() {
                    first_err = Some(err);
                }
            }
        }
        match first_err {
            Some(err) => Err(err),
            None => Ok(()),
        }
    };

    let discard_all = |pending_map: &mut HashMap<u32, PendingRun>| {
        for (_, run) in pending_map.drain() {
            for p in run.permits {
                budget.release_permit(p);
            }
        }
    };

    let run_checkpoint = |sync: bool,
                          pending_map: &mut HashMap<u32, PendingRun>,
                          wf: &mut File,
                          we: &mut HashMap<u32, u64>,
                          de: &mut HashMap<u32, u64>|
     -> io::Result<HashMap<u32, u64>> {
        if io_poisoned.load(Ordering::Acquire) {
            discard_all(pending_map);
            return Err(poisoned_err(&last_error));
        }
        flush_all(pending_map, wf, we)?;
        if sync {
            if let Err(err) = sync_file.sync_data() {
                record_poison(&err);
                return Err(err);
            }
            for (&seg_idx, &off) in we.iter() {
                let entry = de.entry(seg_idx).or_insert(0);
                if off > *entry {
                    *entry = off;
                }
            }
        } else {
            return Ok(we.clone());
        }
        Ok(de.clone())
    };

    loop {
        match rx.recv_timeout(IDLE_FLUSH) {
            Ok(WriterMsg::Data(pkt)) => {
                if io_poisoned.load(Ordering::Acquire) {
                    budget.release_permit(pkt.permit);
                    discard_all(&mut pending);
                    continue;
                }
                if pkt.data.is_empty() {
                    budget.release_permit(pkt.permit);
                    continue;
                }

                let need_flush_existing = pending
                    .get(&pkt.seg_idx)
                    .map(|r| r.next_offset != pkt.offset)
                    .unwrap_or(false);
                if need_flush_existing {
                    if let Some(old_run) = pending.remove(&pkt.seg_idx) {
                        if flush_run(pkt.seg_idx, old_run, &mut write_file, &mut written_end).is_err()
                        {
                            budget.release_permit(pkt.permit);
                            discard_all(&mut pending);
                            continue;
                        }
                    }
                }

                let run = pending.entry(pkt.seg_idx).or_insert_with(|| PendingRun {
                    start_offset: pkt.offset,
                    next_offset: pkt.offset,
                    buf: Vec::with_capacity(pkt.data.len().min(buf_limit)),
                    permits: Vec::new(),
                });
                run.buf.extend_from_slice(&pkt.data);
                run.next_offset = run.next_offset.saturating_add(pkt.data.len() as u64);
                run.permits.push(pkt.permit);

                if run.buf.len() >= buf_limit {
                    if let Some(full) = pending.remove(&pkt.seg_idx) {
                        let _ = flush_run(pkt.seg_idx, full, &mut write_file, &mut written_end);
                    }
                }
                if budget.is_low() && !pending.is_empty() {
                    let _ = flush_all(&mut pending, &mut write_file, &mut written_end);
                }
            }
            Ok(WriterMsg::Checkpoint { sync, reply }) => {
                let res = run_checkpoint(
                    sync,
                    &mut pending,
                    &mut write_file,
                    &mut written_end,
                    &mut durable_end,
                );
                let _ = reply.send(res);
            }
            Ok(WriterMsg::CheckpointSync { sync, reply }) => {
                let res = run_checkpoint(
                    sync,
                    &mut pending,
                    &mut write_file,
                    &mut written_end,
                    &mut durable_end,
                );
                let _ = reply.send(res);
            }
            Ok(WriterMsg::Discard { reply }) => {
                discard_all(&mut pending);
                if let Some(r) = reply {
                    let _ = r.send(());
                }
                break;
            }
            Err(RecvTimeoutError::Timeout) => {
                if !pending.is_empty() {
                    let _ = flush_all(&mut pending, &mut write_file, &mut written_end);
                }
            }
            Err(RecvTimeoutError::Disconnected) => {
                if !io_poisoned.load(Ordering::Acquire) && !pending.is_empty() {
                    let _ = flush_all(&mut pending, &mut write_file, &mut written_end);
                } else {
                    discard_all(&mut pending);
                }
                break;
            }
        }
    }
}

fn write_all_at(file: &mut File, mut offset: u64, mut data: &[u8]) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileExt;
        while !data.is_empty() {
            let n = file.seek_write(data, offset)?;
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::WriteZero,
                    "failed to write whole buffer",
                ));
            }
            data = &data[n..];
            offset = offset.saturating_add(n as u64);
        }
        Ok(())
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileExt;
        while !data.is_empty() {
            let n = file.write_at(data, offset)?;
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::WriteZero,
                    "failed to write whole buffer",
                ));
            }
            data = &data[n..];
            offset = offset.saturating_add(n as u64);
        }
        Ok(())
    }
    #[cfg(not(any(windows, unix)))]
    {
        file.seek(SeekFrom::Start(offset))?;
        file.write_all(data)
    }
}

/// Marks a file sparse on NTFS (`FSCTL_SET_SPARSE`).
/// Never clear the sparse flag on pause or cancel!
pub fn set_sparse(file: &File) -> io::Result<()> {
    #[cfg(windows)]
    {
        set_sparse_flag(file, true)
    }
    #[cfg(not(windows))]
    {
        let _ = file;
        Ok(())
    }
}

/// Clears the NTFS sparse flag after a download finishes and is verified.
pub fn clear_sparse_and_finish(file: &File) -> io::Result<()> {
    #[cfg(windows)]
    {
        set_sparse_flag(file, false)
    }
    #[cfg(not(windows))]
    {
        let _ = file;
        Ok(())
    }
}

#[cfg(windows)]
fn set_sparse_flag(file: &File, sparse: bool) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::IO::DeviceIoControl;
    use windows::Win32::System::Ioctl::{FILE_SET_SPARSE_BUFFER, FSCTL_SET_SPARSE};

    let buf = FILE_SET_SPARSE_BUFFER { SetSparse: sparse };
    let mut returned: u32 = 0;
    unsafe {
        DeviceIoControl(
            HANDLE(file.as_raw_handle()),
            FSCTL_SET_SPARSE,
            Some(&buf as *const FILE_SET_SPARSE_BUFFER as *const core::ffi::c_void),
            std::mem::size_of::<FILE_SET_SPARSE_BUFFER>() as u32,
            None,
            0,
            Some(&mut returned),
            None,
        )
    }
    .map_err(win_err_to_io)
}

#[cfg(windows)]
fn wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn win_err_to_io(err: windows::core::Error) -> io::Error {
    let code = err.code().0 as u32;
    let win32 = if (code & 0xFFFF_0000) == 0x8007_0000 {
        code & 0xFFFF
    } else {
        code
    };
    io::Error::from_raw_os_error(win32 as i32)
}

#[cfg(windows)]
fn volume_root_for_path(path: &Path) -> Option<String> {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().ok()?.join(path)
    };
    let raw = abs.to_string_lossy();
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    if let Some(unc) = stripped.strip_prefix(r"UNC\") {
        let mut parts = unc.splitn(3, '\\');
        let server = parts.next()?;
        let share = parts.next()?;
        return Some(format!(r"\\{server}\{share}\"));
    }
    if let Some(unc) = stripped.strip_prefix(r"\\") {
        let mut parts = unc.splitn(3, '\\');
        let server = parts.next()?;
        let share = parts.next()?;
        return Some(format!(r"\\{server}\{share}\"));
    }
    let bytes = stripped.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Some(format!(r"{}:\", bytes[0] as char));
    }
    None
}

/// Detects FAT/exFAT filesystems that zero-fill sparse holes synchronously.
pub fn is_gap_filling_fs(dir: &Path) -> bool {
    #[cfg(windows)]
    {
        use windows::core::PCWSTR;
        use windows::Win32::Storage::FileSystem::GetVolumeInformationW;

        let Some(root) = volume_root_for_path(dir) else {
            return false;
        };
        let root_w = wide_null(&root);
        let mut fs_name = [0u16; 32];
        let ok = unsafe {
            GetVolumeInformationW(
                PCWSTR::from_raw(root_w.as_ptr()),
                None,
                None,
                None,
                None,
                Some(&mut fs_name),
            )
        };
        if ok.is_err() {
            return false;
        }
        let end = fs_name.iter().position(|&c| c == 0).unwrap_or(fs_name.len());
        let name = String::from_utf16_lossy(&fs_name[..end]).to_ascii_uppercase();
        name.starts_with("FAT") || name == "EXFAT"
    }
    #[cfg(not(windows))]
    {
        let _ = dir;
        false
    }
}

/// Allocates or extends a download target file without truncating existing data
/// on resume. Uses sparse allocation on NTFS and resumable 512 KiB chunked
/// allocation on FAT32/exFAT.
pub fn allocate_file(
    path: &Path,
    size: u64,
    cancel: &AtomicBool,
    on_alloc_progress: impl Fn(u64, u64),
) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(long_path(parent))?;
    }
    let target = long_path(path);
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&target)?;

    if size == 0 {
        return Ok(());
    }

    let current_len = file.metadata()?.len();
    if current_len >= size {
        on_alloc_progress(size, size);
        return Ok(());
    }

    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    if !is_gap_filling_fs(parent) {
        let _ = set_sparse(&file);
        file.set_len(size)?;
        on_alloc_progress(size, size);
        return Ok(());
    }

    // FAT32 / exFAT resumable chunked allocation to avoid stalling the OS.
    let mut pos = current_len;
    let mut since_force = 0u64;
    let force_enabled = size >= PART_ALLOC_FORCE_INTERVAL;
    while pos < size {
        if cancel.load(Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "allocation cancelled",
            ));
        }
        let next = pos.saturating_add(PART_ALLOC_STEP).min(size);
        let delta = next - pos;
        file.set_len(next)?;
        pos = next;
        since_force = since_force.saturating_add(delta);
        if force_enabled && since_force >= PART_ALLOC_FORCE_INTERVAL {
            let _ = file.sync_data();
            since_force = 0;
        }
        on_alloc_progress(pos, size);
    }
    let _ = file.sync_data();
    Ok(())
}

/// Returns available disk space in bytes for `dir`, or `None` if unsupported.
pub fn available_disk_space(dir: &Path) -> Option<u64> {
    #[cfg(windows)]
    {
        use windows::core::PCWSTR;
        use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

        let target = long_path(dir);
        let dir_w = wide_null(&target.to_string_lossy());
        let mut avail: u64 = 0;
        unsafe {
            GetDiskFreeSpaceExW(
                PCWSTR::from_raw(dir_w.as_ptr()),
                Some(&mut avail),
                None,
                None,
            )
        }
        .ok()?;
        Some(avail)
    }
    #[cfg(not(windows))]
    {
        let _ = dir;
        None
    }
}

/// Returns true if `path` resides on a removable drive (`DRIVE_REMOVABLE`).
pub fn is_removable_drive(path: &Path) -> bool {
    #[cfg(windows)]
    {
        use windows::core::PCWSTR;
        use windows::Win32::Storage::FileSystem::GetDriveTypeW;

        const DRIVE_REMOVABLE: u32 = 2;
        let Some(root) = volume_root_for_path(path) else {
            return false;
        };
        let root_w = wide_null(&root);
        unsafe { GetDriveTypeW(PCWSTR::from_raw(root_w.as_ptr())) == DRIVE_REMOVABLE }
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        false
    }
}

/// Checks whether an open file handle has been marked delete-pending on NTFS.
pub fn is_delete_pending(file: &File) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::Storage::FileSystem::{
            FileStandardInfo, GetFileInformationByHandleEx, FILE_STANDARD_INFO,
        };

        let mut info = FILE_STANDARD_INFO {
            AllocationSize: 0,
            EndOfFile: 0,
            NumberOfLinks: 0,
            DeletePending: false,
            Directory: false,
        };
        let res = unsafe {
            GetFileInformationByHandleEx(
                HANDLE(file.as_raw_handle()),
                FileStandardInfo,
                &mut info as *mut FILE_STANDARD_INFO as *mut core::ffi::c_void,
                std::mem::size_of::<FILE_STANDARD_INFO>() as u32,
            )
        };
        res.is_ok() && info.DeletePending
    }
    #[cfg(not(windows))]
    {
        let _ = file;
        false
    }
}

/// Rescues a delete-pending open file by copying its contents in 4 MiB chunks
/// to `<target>.saved` and renaming atomically without overwriting `target`.
pub fn rescue_deleted_file(file: &File, target: &Path) -> io::Result<PathBuf> {
    let mut reader = file.try_clone()?;
    reader.seek(SeekFrom::Start(0))?;

    let saved = PathBuf::from(format!("{}.saved", target.to_string_lossy()));
    let saved_long = long_path(&saved);
    let mut dst = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&saved_long)?;

    let mut buf = vec![0u8; RESCUE_COPY_BUF];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        dst.write_all(&buf[..n])?;
    }
    dst.sync_data()?;
    drop(dst);

    if !long_path(target).exists() {
        let _ = rename_no_replace(&saved, target);
        if long_path(target).exists() {
            return Ok(target.to_path_buf());
        }
    }
    Ok(saved)
}

/// Renames `from` to `to` without replacing an existing file.
/// On Windows uses `MoveFileExW(MOVEFILE_WRITE_THROUGH)` with extended path
/// support and retries on `ERROR_SHARING_VIOLATION` (5 × `200ms * attempt`).
pub fn rename_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        use windows::core::PCWSTR;
        use windows::Win32::Foundation::ERROR_SHARING_VIOLATION;
        use windows::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_WRITE_THROUGH};

        let from_w = wide_null(&long_path(from).to_string_lossy());
        let to_w = wide_null(&long_path(to).to_string_lossy());

        for attempt in 1..=RENAME_MAX_ATTEMPTS {
            let res = unsafe {
                MoveFileExW(
                    PCWSTR::from_raw(from_w.as_ptr()),
                    PCWSTR::from_raw(to_w.as_ptr()),
                    MOVEFILE_WRITE_THROUGH,
                )
            };
            match res {
                Ok(()) => return Ok(()),
                Err(err) => {
                    let io_err = win_err_to_io(err);
                    if io_err.raw_os_error() == Some(ERROR_SHARING_VIOLATION.0 as i32)
                        && attempt < RENAME_MAX_ATTEMPTS
                    {
                        thread::sleep(Duration::from_millis(
                            RENAME_BACKOFF_STEP_MS * attempt as u64,
                        ));
                        continue;
                    }
                    return Err(io_err);
                }
            }
        }
        Err(io::Error::other("rename exhausted retries"))
    }
    #[cfg(not(windows))]
    {
        fs::hard_link(from, to)?;
        fs::remove_file(from)?;
        Ok(())
    }
}

fn sanitize_ads_url(raw: &str) -> Option<String> {
    let redacted = redact_url_credentials(raw);
    let parsed = url::Url::parse(&redacted).ok()?;
    match parsed.scheme() {
        "http" | "https" | "ftp" | "ftps" => Some(redacted),
        _ => None,
    }
}

/// Writes the NTFS Mark-of-the-Web `:Zone.Identifier` alternate data stream
/// (`ZoneId=3`). Only `http`/`https`/`ftp`/`ftps` URLs are recorded, with
/// credentials and CR/LF stripped.
pub fn write_zone_identifier(
    path: &Path,
    host_url: &str,
    referrer_url: Option<&str>,
) -> io::Result<()> {
    #[cfg(windows)]
    {
        let mut content = String::from("[ZoneTransfer]\r\nZoneId=3\r\n");
        if let Some(ref_url) = referrer_url.and_then(sanitize_ads_url) {
            content.push_str("ReferrerUrl=");
            content.push_str(&ref_url);
            content.push_str("\r\n");
        }
        if let Some(host) = sanitize_ads_url(host_url) {
            content.push_str("HostUrl=");
            content.push_str(&host);
            content.push_str("\r\n");
        }
        let ads_path = format!("{}:Zone.Identifier", long_path(path).to_string_lossy());
        let mut file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&ads_path)?;
        file.write_all(content.as_bytes())?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (path, host_url, referrer_url);
        Ok(())
    }
}

/// Parses an HTTP-date / RFC 2822 timestamp string into Unix epoch seconds.
pub fn parse_http_date(value: &str) -> Option<i64> {
    let cleaned = value.trim();
    let without_dow = match cleaned.split_once(',') {
        Some((_, rest)) => rest.trim(),
        None => cleaned,
    };
    let tokens: Vec<&str> = without_dow.split_whitespace().collect();

    // Format 1: IMF-fixdate / RFC 2822: "06 Nov 1994 08:49:37 GMT" or "+0000"
    // Format 2: RFC 850: "06-Nov-94 08:49:37 GMT"
    // Format 3: asctime: "Sun Nov  6 08:49:37 1994" (without_dow may still have "Sun")
    let (day, month, year, hms, tz_offset) = if tokens.len() >= 4 && tokens[0].contains('-') {
        let mut dp = tokens[0].split('-');
        let d: u32 = dp.next()?.parse().ok()?;
        let m = parse_month(dp.next()?)?;
        let y_raw: i64 = dp.next()?.parse().ok()?;
        let y = if y_raw < 100 {
            if y_raw >= 70 { 1900 + y_raw } else { 2000 + y_raw }
        } else {
            y_raw
        };
        let tz = tokens.get(2).and_then(|t| parse_tz_offset(t)).unwrap_or(0);
        (d, m, y, tokens[1], tz)
    } else if tokens.len() >= 4 && tokens[1].chars().all(|c| c.is_ascii_alphabetic()) {
        let d: u32 = tokens[0].parse().ok()?;
        let m = parse_month(tokens[1])?;
        let y_raw: i64 = tokens[2].parse().ok()?;
        let y = if y_raw < 100 {
            if y_raw >= 70 { 1900 + y_raw } else { 2000 + y_raw }
        } else {
            y_raw
        };
        let tz = tokens.get(4).and_then(|t| parse_tz_offset(t)).unwrap_or(0);
        (d, m, y, tokens[3], tz)
    } else if tokens.len() >= 5 {
        // asctime: "Sun Nov 6 08:49:37 1994"
        let m = parse_month(tokens[1])?;
        let d: u32 = tokens[2].parse().ok()?;
        let y: i64 = tokens[4].parse().ok()?;
        (d, m, y, tokens[3], 0)
    } else {
        return None;
    };

    let mut tp = hms.split(':');
    let hour: i64 = tp.next()?.parse().ok()?;
    let min: i64 = tp.next()?.parse().ok()?;
    let sec: i64 = tp.next()?.parse().ok()?;
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || min > 59
        || sec > 59
    {
        return None;
    }
    let days = days_from_civil(year, month, day);
    Some(days * 86_400 + hour * 3_600 + min * 60 + sec - tz_offset)
}

fn parse_month(s: &str) -> Option<u32> {
    match s.to_ascii_lowercase().as_str() {
        "jan" => Some(1),
        "feb" => Some(2),
        "mar" => Some(3),
        "apr" => Some(4),
        "may" => Some(5),
        "jun" => Some(6),
        "jul" => Some(7),
        "aug" => Some(8),
        "sep" => Some(9),
        "oct" => Some(10),
        "nov" => Some(11),
        "dec" => Some(12),
        _ => None,
    }
}

fn parse_tz_offset(s: &str) -> Option<i64> {
    let t = s.trim();
    if t.eq_ignore_ascii_case("GMT") || t.eq_ignore_ascii_case("UTC") || t == "Z" {
        return Some(0);
    }
    if t.len() == 5 && t.is_ascii() && (t.starts_with('+') || t.starts_with('-')) {
        let sign: i64 = if t.starts_with('+') { 1 } else { -1 };
        let hours: i64 = t.get(1..3)?.parse().ok()?;
        let mins: i64 = t.get(3..5)?.parse().ok()?;
        return Some(sign * (hours * 3_600 + mins * 60));
    }
    None
}

/// Applies the server `Last-Modified` header timestamp to the downloaded file.
pub fn apply_server_timestamp(path: &Path, last_modified: &str) -> io::Result<()> {
    let unix_secs = parse_http_date(last_modified).ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidData, "invalid HTTP date")
    })?;
    let sys_time = if unix_secs >= 0 {
        UNIX_EPOCH + Duration::from_secs(unix_secs as u64)
    } else {
        UNIX_EPOCH
            .checked_sub(Duration::from_secs(unix_secs.unsigned_abs()))
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "timestamp out of range"))?
    };

    let target = long_path(path);
    let file = OpenOptions::new().write(true).open(&target)?;

    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::Foundation::{FILETIME, HANDLE};
        use windows::Win32::Storage::FileSystem::SetFileTime;

        const WINDOWS_TICK_OFFSET: i128 = 116_444_736_000_000_000;
        let ticks = (unix_secs as i128) * 10_000_000 + WINDOWS_TICK_OFFSET;
        if ticks >= 0 && ticks <= u64::MAX as i128 {
            let t = ticks as u64;
            let ft = FILETIME {
                dwLowDateTime: t as u32,
                dwHighDateTime: (t >> 32) as u32,
            };
            unsafe {
                let _ = SetFileTime(HANDLE(file.as_raw_handle()), Some(&ft), None, Some(&ft));
            }
            return Ok(());
        }
    }

    let _ = sys_time.duration_since(SystemTime::UNIX_EPOCH);
    file.set_modified(sys_time)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn writer_coalesces_checkpoints_and_discards() {
        let tmp = tempfile::tempdir().unwrap();
        let file_path = tmp.path().join("out.bin");
        let cancel = AtomicBool::new(false);
        allocate_file(&file_path, 4096, &cancel, |_, _| {}).unwrap();

        let budget = MemoryBudget::new(DEFAULT_MEMORY_BUDGET);
        let writer = WriterHandle::open(&file_path, budget.clone(), 64 * 1024).unwrap();

        let p1 = budget.acquire(5).await.unwrap();
        writer
            .enqueue(WritePacket {
                seg_idx: 0,
                offset: 0,
                data: Bytes::from_static(b"hello"),
                permit: p1,
            })
            .unwrap();
        let p2 = budget.acquire(6).await.unwrap();
        writer
            .enqueue(WritePacket {
                seg_idx: 0,
                offset: 5,
                data: Bytes::from_static(b" world"),
                permit: p2,
            })
            .unwrap();

        let durable = writer.checkpoint(true).await.unwrap();
        assert_eq!(durable.get(&0), Some(&11));
        writer.discard();

        let mut content = vec![0u8; 11];
        let mut f = File::open(&file_path).unwrap();
        f.read_exact(&mut content).unwrap();
        assert_eq!(&content, b"hello world");
    }

    #[test]
    fn owners_registry_protects_other_jobs() {
        let p = Path::new(r"C:\Temp\sample.part");
        assert!(parts::claim_owner(p, "job-a"));
        assert!(!parts::claim_owner(p, "job-b"));
        assert!(parts::is_owner(p, "job-a"));
        assert!(!parts::remove_if_owned(p, "job-b").unwrap());
        parts::release_owner(p, "job-a");
        assert!(!parts::is_owner(p, "job-a"));
    }

    #[test]
    fn rename_no_replace_and_http_date() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("a.part");
        let dst = tmp.path().join("a.bin");
        fs::write(&src, b"abc").unwrap();
        rename_no_replace(&src, &dst).unwrap();
        assert!(!src.exists());
        assert_eq!(fs::read(&dst).unwrap(), b"abc");

        let ts = parse_http_date("Sun, 06 Nov 1994 08:49:37 GMT").unwrap();
        assert_eq!(ts, 784_111_777);
        apply_server_timestamp(&dst, "Sun, 06 Nov 1994 08:49:37 GMT").unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn zone_identifier_writes_ads_and_strips_creds() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("dl.bin");
        fs::write(&file, b"ok").unwrap();
        if write_zone_identifier(
            &file,
            "https://user:pass@example.com/file.bin\r\nEvil=1",
            Some("https://ref.example.com/page"),
        )
        .is_ok()
        {
            let ads_path = format!("{}:Zone.Identifier", file.to_string_lossy());
            let body = fs::read_to_string(ads_path).unwrap();
            assert!(body.contains("ZoneId=3"));
            assert!(!body.contains("user:pass"));
            assert!(!body.contains("\r\nEvil=1"));
        }
    }

    #[test]
    fn poisoned_writer_never_reports_durable() {
        let tmp = tempfile::tempdir().unwrap();
        let file_path = tmp.path().join("poison.bin");
        fs::write(&file_path, b"0123").unwrap();
        let budget = MemoryBudget::new(1024 * 1024);
        let writer = WriterHandle::open(&file_path, budget.clone(), 4096).unwrap();
        writer.io_poisoned.store(true, Ordering::Release);
        *writer.last_error.lock() = Some("simulated disk full".into());
        assert!(writer.is_poisoned());
        assert!(writer.checkpoint_blocking(true).is_err());
        writer.discard();
    }
}
