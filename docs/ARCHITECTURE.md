# Downlark Architecture

Internal design notes. For installation and everyday use see the [README](../README.md); binding project rules are in [AGENTS.md](../AGENTS.md).

## Components

```mermaid
flowchart LR
    EXT["Firefox / Chromium MV3\nextension/"] -->|"stdio (4B LE + JSON)"| NH["mdm-native-host.exe\nnative-host/ + proto/"]
    NH -->|"Named Pipe (User SID DACL)"| IPC["IPC Server\napp/src/ipc.rs"]
    NH -.->|"Launch if closed\nCREATE_BREAKAWAY_FROM_JOB"| APP["my-download-manager.exe"]
    IPC --> QM["QueueManager\napp/src/engine/queue.rs"]
    UI["egui / eframe 0.38 (glow + Mica)\napp/src/ui/"] <-->|"mpsc + snapshot\n(SW_HIDE: 0 Hz)"| QM
    QM --> ENG["Download Engine & SegmentTable\napp/src/engine/"]
    ENG --> WR["mdm-writer Thread\n(64 MiB Semaphore + Sparse)"]
    ENG --> DB["SQLite v5 (WAL, DPAPI)\napp/src/engine/persist.rs"]
```

| Directory | Description |
|---|---|
| `app/` | `mdm_lib` + `my-download-manager` desktop app (Tokio, Reqwest, Rusqlite, `egui`/`eframe` + `glow`, `tray-icon`, `i18n`, embedded Inter fonts, `static_vcruntime`) |
| `proto/` | `mdm-proto` — shared IPC framing, DTOs, `caller_allowed`, portable mode, and expanded browser registration |
| `native-host/` | `mdm-native-host` — minimal (`serde_json` + `mdm-proto`) Native Messaging bridge (`static_vcruntime`, pipe drain) |
| `extension/` | Single source + `build.mjs` → `dist/firefox/`, `mdm-extension-firefox.xpi`, `dist/chromium/`, `dist/chromium-store/` (`node:test`) |
| `scripts/` | PowerShell install (`install-app.ps1`), uninstall (`uninstall-app.ps1`), native host (`install-native-host.ps1`), portable pack (`portable-pack.ps1`), and staged security check (`security-check.ps1`) |
| `docs/` | Store submission & signing documentation ([EXTENSION_STORES.md](EXTENSION_STORES.md)) |
| `fuzz/` | Standalone `cargo-fuzz` targets (`file_name`, `range_header`, `ipc_frame`, `hls_playlist`, `dash_manifest`, `digest_challenge`, `http_date`, `curl_parse`, `wildcard`) |

## Technology Stack

| Component | Downlark |
|---|---|
| **Desktop UI** | `egui` / `eframe 0.38` (`glow` OpenGL) + embedded **Inter v4.1** (OFL-1.1) + `egui-phosphor` + `tray-icon` |
| **Localization (`i18n`)** | Zero-bloat **System / Türkçe / English** dual-language support in both desktop app and browser extension |
| **Themes & Chrome** | System / Light / Dark modes, 5 accent presets, optional **Windows 11 Mica** (opaque fallback on Windows 10), frameless integrated titlebar |
| **Windows Integration** | `ITaskbarList3` taskbar progress overlay, adaptive taskbar-theme tray icon, AUMID fullscreen-aware toast notifications, window/sort/inspector state persistence |
| **Idle Efficiency** | Win32 `SW_HIDE` tray mode — **0 Hz** UI redraws and **0 SQLite reads** when hidden or minimized |
| **Browser Bridge** | Named Pipe (`\\.\pipe\mydownloadmanager`) + minimal `mdm-native-host` — **zero** idle TCP/HTTP ports |
| **Disk Writer** | Dedicated `mdm-writer` OS thread with random-access target writes — no final file-merge copy |
| **TLS & Networking** | `reqwest 0.12` + Windows Schannel (`native-tls`) + system/env proxy compatibility — no bundled OpenSSL/BoringSSL |
| **Persistence** | Single `rusqlite` SQLite v5 database (`WAL`, `synchronous = NORMAL`, versioned `PRAGMA user_version` migrations) + DPAPI protection for stored cookies & proxy credentials |

## Modern Native Interface
- **Dual-language (`System / Türkçe / English`)** interface with Turkish-aware case folding (`İ → i`, `I → ı`) and full **Turkish/Unicode filename integrity** (`windows-1254` / `iso-8859-9`, Latin-1 mojibake repair, ASP.NET percent-decoding, and `PYTHONUTF8=1` for `yt-dlp`) synchronized automatically with the browser extension.
- **Compact IDM-style "Download Captured" viewport:** Browser captures pop up a small theme-matched native secondary window while keeping the main app hidden in the tray — with live background pre-probing (filename & size), category/folder picker, `Download Now` / `Queue` / `Cancel`, and an optional auto-start toggle.
- **Smart In-App Self-Updater & Extension Hub:** True `SemVer` release checking with release notes preview, official GitHub HTTPS origin allowlist, `SHA256SUMS.txt` verification, safe pure-Rust ZIP extraction (`flate2`, Zip-Slip & size-limit guarded), atomic binary swap (Installed & Portable), plus 1-click signed Firefox `.xpi` and managed in-place Chromium extension updates.
- **Persistent UI state:** Saves and restores window size, maximized state, inspector drawer state, and active sort column/direction via `window_state_json`.
- **Single-row header** with vertically centered quick search (`Ctrl+F`), speed limit selector, bulk pause/resume/retry-failed/clear controls, and New Download CTA (`Ctrl+N`, global `Ctrl+V` paste, async file/URL drag-and-drop).
- **Virtualized download list** (`ScrollArea::show_rows`) with `Shift+Click` range selection, keyboard navigation (`↑`/`↓`, `Ctrl+C`, `Ctrl+,`), hover tooltips, safe delete confirmation modal (list removal keeps completed files by default; optional disk deletion checkbox), and safe quit confirmation when downloads are active.
- **Enhanced right Inspector:** Inline Queue / Category / per-download speed limit / checksum editing, live speed sparkline, **live multi-segment chunk progress bar**, on-demand **SHA-256 / SHA-1 / MD5** hash computation, MIME/ETag/Last-Modified details, localized error guidance card honoring `error_action`, expandable raw error toggle, and HTTP 401/407 auth prompt modal.
- **Scheduler v2:** Dedicated page with TR/EN labels, Mon–Sun weekday toggle chips (`days_mask`), One-Time date selector, editing of existing rules, and `sleep` / `hibernate` / `lock` / `shutdown` power actions.
- **Icon rail & pages:** `Downloads`, `Scheduler`, `Extension`, `Updates`, and `Settings`; queues and categories live in a side panel that only the Downloads page shows. Transitions come from `ui/motion.rs` (egui's own `animate_*`, 120–220 ms, no repaint once finished) and honor the Windows animation setting or the in-app System / Full / Reduced choice.
- **Settings:** `General`, `Downloads and folders` (default folder, per-category folders, extensions, and URL patterns), `Network and speed`, `Appearance`, `Tools` (optional `yt-dlp`/`ffmpeg`/`deno` with 1-click managed install), `Data and privacy`, and `About`. Valid changes are saved at once, invalid values are explained next to the field, and the page is searchable.
- **Updates page:** a single `UpdateState` drives checking, download (with cancel), verification, and restart now / later. Automatic checks are opt-in and nothing is downloaded without consent.
- **Extension page:** connection state per browser, 3-step setup, connection test with repair, and native host registration / removal. The optional `browser` field in `ping` tells browsers apart; older extensions and apps keep working without it.

## Download Engine & Integrity
- **Dynamic segmentation:** Lock-reduced `SafeZone` (`1 MiB`) splitting, `4 KiB`-aligned `req_end` split hints, adjacent open-socket `takeOverChunk`, and adaptive `4 → 64 MiB` request sizing.
- **Tail racing (`TailRacer`):** Automatically races slow final segments when speed limiting is disabled.
- **Coalescing writer & backpressure:** Dedicated `mdm-writer` thread, dual `File` handles (`seek_write` / `sync_data` separated), and global `64 MiB` `MemoryBudget` (`Semaphore`) with leak-free partial permit release.
- **Shared GCRA + per-download speed limiters:** `u128` arithmetic across active jobs, per-job speed caps, instant wake-up on live limit increases, and `when_busy` mode.
- **Disk safety & crash recovery:** NTFS `FSCTL_SET_SPARSE` (cleared only after completion and verification), FAT32/exFAT `PartAllocation`, `DeletePending` rescue (`.saved`), and `parts::OWNERS` ownership guards.
- **Silent corruption defenses:** Strictly rejects `200 OK` replies to bounded `Range` requests (including Segment `0`), validates `Content-Range` offsets and totals, supports `0`-byte files, `If-Range` validators (strong `ETag` → `Last-Modified` → canonical lowercase hex `whole_file_md5`), `64 KiB` overlap checks (`verify_overlap_64k`), explicit `gzip`/`deflate` decoding with atomic `MoveFileExW`, and HTML / challenge-page detection.
- **Authentication & headers:** HTTP `401`/`407` Basic & RFC 7616 Digest retry flow with RAM-only credentials, custom HTTP headers & `cURL -H` import, and Windows system/environment proxy support.
- **Smart retries & checksums:** Progress-reset `0 ms` reconnect, equal-jitter backoff, `Retry-After` parsing, adaptive per-host connection caps (`HostLimits`), expiring link refresh (`LinkRefresher`, `MirrorPool`), and cancelable pre-rename streaming checksums (`MD5`, `SHA-1`, `SHA-256`, `SHA-512`).

## Queues, Categories, Batching & Data Portability
- Multi-queue `pump_sync` honoring `enabled`, `max_concurrent`, per-queue speed caps, and `queue_items.position` ordering (`TOP` / `UP` / `DOWN` / `BOTTOM`).
- Automatic category routing into clean **English** subfolders (`Archives`, `Documents`, `Music`, `Programs`, `Videos`), reusing already-existing folders safely without overwriting existing files.
- Duplicate handling strategies (`rename` / `overwrite` / `skip`), `[01-10]` wildcard expansion (capped zero-pad width & same-class ASCII ranges), shell-free `cURL` import, URL list import, and secret-redacted JSON export/import (`GHSA-p4jr` filtering).

## Media Pipeline v2
- **Pure-Rust HLS `.m3u8`:** Parses master/media playlists, supports **`METHOD=AES-128` decryption via Windows CNG** (while keeping DRM `SAMPLE-AES*` strictly rejected), handles fMP4 discontinuity init-maps, and converts WebVTT subtitles to UTF-8 BOM `.srt` files automatically.
- **Pure-Rust DASH `.mpd` (XXE-blocked):** Supports duration-based `<SegmentTemplate>`, Period inheritance, `<SegmentBase>`, and rejects live (`dynamic`) and DRM (`ContentProtection`) streams.
- **Optional external tools (never bundled):** `yt-dlp` split video+audio muxing with temporary Netscape cookiefile, `--proxy`, `--js-runtimes deno`, `kill_on_drop(true)`, and version probing in Settings; interactive stream quality picker modal for `.m3u8`/`.mpd` URLs.

## Browser Extension v2 & Store-Ready Packaging
- **4-tab MV3 Popup** (matching Light/Dark `prefers-color-scheme`, zero `backdrop-filter` / `filter` for RTX VSR/HDR safety):
  1. **Downloads:** Live desktop downloads with Pause / Resume / Cancel / Open / Reveal actions.
  2. **Media:** Detected HLS/DASH/video streams with quality labels (`1080p`, `720p`, …), file size, copy URL, clear, and one-click send.
  3. **Batch:** `allFrames: true` smart link collector with category filter chips (Video / Audio / Archive / Docs / Images / Other), synced Select All, and smart pre-selection that ignores plain HTML navigation links.
  4. **Settings:** Capture toggles, min size, language (`System / TR / EN`), active site toggle, full Excluded Sites add/remove editor, and live connection diagnostics.
- **Background & Content v2:** Right-click `contextMenus` (`link`, `image`, `video`, `audio`, `page`, `selection`), per-tab media count badge, `storage.session` persistence across MV3 service worker sleep/wake, cross-origin redirect `Cookie`/`Authorization` stripping, 206 mid-file MP4 range sniff filtering, bidirectional desktop rules/language sync, open Shadow DOM `<track>` scanning, and `Alt+Enter` / deduped bypass tracking.
- **Store-ready builds:** `extension/build.mjs` reads the version dynamically from `Cargo.toml`, generates zero-dependency PNG icons (`16/32/48/128`), emits `_locales/en` & `_locales/tr`, and outputs:
  - `extension/dist/firefox` (`my-download-manager@aey-dev.github.io`, `data_collection_permissions.required = ["none"]`)
  - `extension/dist/mdm-extension-firefox.xpi` (deterministic zero-dependency ZIP via `node:zlib`)
  - `extension/dist/chromium` (sideload build with fixed RSA `"key"`: `clfbglfpfmgfdfkpkdbakicjbbhjpeen`)
  - `extension/dist/chromium-store` (Chrome Web Store / Edge Add-ons build **without** `"key"` and without the on-video hover button)
  - See [EXTENSION_STORES.md](EXTENSION_STORES.md) for AMO Unlisted signing, permission justifications, and privacy disclosures.

## Security & Privacy
- Named Pipe ACL restricted to the current user SID (`D:(A;;GA;;;<SID>)`) with `PIPE_REJECT_REMOTE_CLIENTS` and a `4 MiB` pre-allocation frame cap (`MAX_IPC_FRAME`).
- `mdm-native-host` validates browser callers via `caller_allowed`; `ping`/`hello` replies never leak file paths or `data_dir`.
- `Authorization` headers stay in RAM only (`SensitiveHeaders`); persisted cookies and `proxy_url` credentials are encrypted with **Windows DPAPI**; incognito cookies are isolated and normal cookies are scrubbed after completion/cancellation.
- `ACCOUNT_LOCK_SITES`, `SameSite=Strict` cross-site protection, cross-origin redirect cookie stripping, `sanitize_filename` (reserved Windows device names, BiDi, `MAX_PATH`, path traversal), `:Zone.Identifier` (Mark of the Web) ADS tagging, and clipboard privacy.
- **No DRM circumvention:** `SAMPLE-AES` and `ContentProtection` streams are explicitly rejected.

## Setup
`installer/downlark.iss` (Inno Setup 6) builds `Downlark-Setup-x64.exe` in the release workflow. It installs per user into the same folder as `install-app.ps1`, takes over a copy installed by that script, and keeps the data in `%APPDATA%\my-download-manager`, also when uninstalling. The app registers itself with browsers on its first start.

## Local Scripts
```powershell
# Install built binaries + register Native Messaging host + Start Menu/Desktop shortcuts + Add/Remove Programs
powershell -File scripts/install-app.ps1 -BinDir target\release

# Optional flags: -NoStartMenu, -NoDesktop, -NoNativeHost

# Build a portable package (includes LICENSE, OFL-Inter.txt, .xpi, dist/chromium, dist/firefox)
powershell -File scripts/portable-pack.ps1 -BinDir target\release

# Uninstall (stops running processes, cleans %LOCALAPPDATA% & legacy %APPDATA% manifests, StartupApproved, shortcuts)
powershell -File scripts/uninstall-app.ps1
```

## Optional External Tools

Downlark **never bundles** `yt-dlp`, `FFmpeg`, or `Deno` binaries in this repository or its release archives. Users may optionally install them on-demand from **Settings → Tools** into the app's managed `tools/` folder:

- **[yt-dlp](https://github.com/yt-dlp/yt-dlp)** (Unlicense) — downloaded from official GitHub Releases with mandatory `SHA2-256SUMS` verification.
- **[FFmpeg](https://github.com/BtbN/FFmpeg-Builds)** (GPL-3.0) — downloaded from official `BtbN/FFmpeg-Builds` GitHub Releases with `checksums.sha256` verification when published.
- **[Deno](https://github.com/denoland/deno)** (MIT) — downloaded from official `denoland/deno` GitHub Releases with `.sha256sum` verification when published.

All updater and tool downloads strictly enforce an official HTTPS GitHub origin allowlist (`github.com`, `objects.githubusercontent.com`, `release-assets.githubusercontent.com`). Downlark is intended solely for lawful downloads of content you own or have permission to access. **DRM-protected streams** (`SAMPLE-AES*`, `ContentProtection`) are explicitly rejected — no DRM circumvention code is included.
