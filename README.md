![Downlark: segmented downloads with live progress](docs/images/demo.gif)

# Downlark

Downlark was formerly My Download Manager (MDM).

A fast, lightweight, secure, segmented download manager for Windows built in pure Rust with **`egui` (`eframe` + `glow`)** — no WebView2, Electron, Tauri, Node runtime, or JVM.

[![CI](https://github.com/aey-dev/downlark/actions/workflows/ci.yml/badge.svg)](https://github.com/aey-dev/downlark/actions/workflows/ci.yml)
[![Release](https://github.com/aey-dev/downlark/actions/workflows/release.yml/badge.svg)](https://github.com/aey-dev/downlark/actions/workflows/release.yml)
[![License: GPL-3.0-or-later](https://img.shields.io/badge/License-GPL--3.0--or--later-blue.svg)](LICENSE)
[![Platform: Windows x64](https://img.shields.io/badge/Platform-Windows%20x64-0078D6.svg)](#installation)
[![Status: Beta](https://img.shields.io/badge/Status-Beta-orange.svg)](#roadmap)

> [!NOTE]
> **v0.4.1-beta:** Downlark is under active development. The download engine, SQLite v5 persistence, IPC security boundary, media pipeline v2, Turkish/Unicode filename integrity, compact IDM-style capture dialog, SHA-256 verified self-updater, smart extension hub, on-video hover button, and release pipeline are covered by automated tests (140+ Rust tests + 42 Node extension tests + security audit).

---

## Why Downlark?

Most modern download managers ship Electron/WebView2, Node.js, or JVM/Swing runtimes—burning hundreds of megabytes of RAM at idle and opening localhost HTTP ports. Downlark stays fully native:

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

---

## Key Features

### Modern Native Interface (`v0.4.1-beta`)
- **Dual-language (`System / Türkçe / English`)** interface with Turkish-aware case folding (`İ → i`, `I → ı`) and full **Turkish/Unicode filename integrity** (`windows-1254` / `iso-8859-9`, Latin-1 mojibake repair, ASP.NET percent-decoding, and `PYTHONUTF8=1` for `yt-dlp`) synchronized automatically with the browser extension.
- **Compact IDM-style "Download Captured" viewport:** Browser captures pop up a small theme-matched native secondary window while keeping the main app hidden in the tray — with live background pre-probing (filename & size), category/folder picker, `Download Now` / `Queue` / `Cancel`, and an optional auto-start toggle.
- **Smart In-App Self-Updater & Extension Hub:** True `SemVer` release checking with release notes preview, official GitHub HTTPS origin allowlist, `SHA256SUMS.txt` verification, safe pure-Rust ZIP extraction (`flate2`, Zip-Slip & size-limit guarded), atomic binary swap (Installed & Portable), plus 1-click signed Firefox `.xpi` and managed in-place Chromium extension updates.
- **Persistent UI state:** Saves and restores window size, maximized state, inspector drawer state, and active sort column/direction via `window_state_json`.
- **Single-row header** with vertically centered quick search (`Ctrl+F`), speed limit selector, bulk pause/resume/retry-failed/clear controls, and New Download CTA (`Ctrl+N`, global `Ctrl+V` paste, async file/URL drag-and-drop).
- **Virtualized download list** (`ScrollArea::show_rows`) with `Shift+Click` range selection, keyboard navigation (`↑`/`↓`, `Ctrl+C`, `Ctrl+,`), hover tooltips, safe delete confirmation modal (list removal keeps completed files by default; optional disk deletion checkbox), and safe quit confirmation when downloads are active.
- **Enhanced right Inspector:** Inline Queue / Category / per-download speed limit / checksum editing, live speed sparkline, **live multi-segment chunk progress bar**, on-demand **SHA-256 / SHA-1 / MD5** hash computation, MIME/ETag/Last-Modified details, localized error guidance card honoring `error_action`, expandable raw error toggle, and HTTP 401/407 auth prompt modal.
- **Scheduler v2:** Dedicated page with TR/EN labels, Mon–Sun weekday toggle chips (`days_mask`), One-Time date selector, editing of existing rules, and `sleep` / `hibernate` / `lock` / `shutdown` power actions.
- **7-Tab Settings & Diagnostics:** `General`, **`Folders & Categories`** (default folder + inline per-category download folders, extensions, and URL patterns), `Appearance`, `Network & Speed` (custom User-Agent, proxy with automatic loopback exemption for `127.0.0.1`/`localhost`/`::1`), **`Browser` Extension Hub** (live version comparison, 1-click Firefox `.xpi` & Chromium managed updates, compact capture toggle, Register/Repair & Unregister/Clean, Portable mode zero-trace tip), **`Tools & Data`** (clear optional `yt-dlp`/`ffmpeg`/`deno` role cards with 1-click managed install, collapsible custom paths, `host_limits` reset, DB Optimize, Diagnostics Log Viewer), and **`About`** (`v0.4.1`, Portable/Installed badge, release notes, and 1-click SHA-256 verified self-updater).

### Download Engine & Integrity
- **Dynamic segmentation:** Lock-reduced `SafeZone` (`1 MiB`) splitting, `4 KiB`-aligned `req_end` split hints, adjacent open-socket `takeOverChunk`, and adaptive `4 → 64 MiB` request sizing.
- **Tail racing (`TailRacer`):** Automatically races slow final segments when speed limiting is disabled.
- **Coalescing writer & backpressure:** Dedicated `mdm-writer` thread, dual `File` handles (`seek_write` / `sync_data` separated), and global `64 MiB` `MemoryBudget` (`Semaphore`) with leak-free partial permit release.
- **Shared GCRA + per-download speed limiters:** `u128` arithmetic across active jobs, per-job speed caps, instant wake-up on live limit increases, and `when_busy` mode.
- **Disk safety & crash recovery:** NTFS `FSCTL_SET_SPARSE` (cleared only after completion and verification), FAT32/exFAT `PartAllocation`, `DeletePending` rescue (`.saved`), and `parts::OWNERS` ownership guards.
- **Silent corruption defenses:** Strictly rejects `200 OK` replies to bounded `Range` requests (including Segment `0`), validates `Content-Range` offsets and totals, supports `0`-byte files, `If-Range` validators (strong `ETag` → `Last-Modified` → canonical lowercase hex `whole_file_md5`), `64 KiB` overlap checks (`verify_overlap_64k`), explicit `gzip`/`deflate` decoding with atomic `MoveFileExW`, and HTML / challenge-page detection.
- **Authentication & headers:** HTTP `401`/`407` Basic & RFC 7616 Digest retry flow with RAM-only credentials, custom HTTP headers & `cURL -H` import, and Windows system/environment proxy support.
- **Smart retries & checksums:** Progress-reset `0 ms` reconnect, equal-jitter backoff, `Retry-After` parsing, adaptive per-host connection caps (`HostLimits`), expiring link refresh (`LinkRefresher`, `MirrorPool`), and cancelable pre-rename streaming checksums (`MD5`, `SHA-1`, `SHA-256`, `SHA-512`).

### Queues, Categories, Batching & Data Portability
- Multi-queue `pump_sync` honoring `enabled`, `max_concurrent`, per-queue speed caps, and `queue_items.position` ordering (`TOP` / `UP` / `DOWN` / `BOTTOM`).
- Automatic category routing into clean **English** subfolders (`Archives`, `Documents`, `Music`, `Programs`, `Videos`), reusing already-existing folders safely without overwriting existing files.
- Duplicate handling strategies (`rename` / `overwrite` / `skip`), `[01-10]` wildcard expansion (capped zero-pad width & same-class ASCII ranges), shell-free `cURL` import, URL list import, and secret-redacted JSON export/import (`GHSA-p4jr` filtering).

### Media Pipeline v2
- **Pure-Rust HLS `.m3u8`:** Parses master/media playlists, supports **`METHOD=AES-128` decryption via Windows CNG** (while keeping DRM `SAMPLE-AES*` strictly rejected), handles fMP4 discontinuity init-maps, and converts WebVTT subtitles to UTF-8 BOM `.srt` files automatically.
- **Pure-Rust DASH `.mpd` (XXE-blocked):** Supports duration-based `<SegmentTemplate>`, Period inheritance, `<SegmentBase>`, and rejects live (`dynamic`) and DRM (`ContentProtection`) streams.
- **Optional external tools (never bundled):** `yt-dlp` split video+audio muxing with temporary Netscape cookiefile, `--proxy`, `--js-runtimes deno`, `kill_on_drop(true)`, and version probing in Settings; interactive stream quality picker modal for `.m3u8`/`.mpd` URLs.

### Browser Extension v2 & Store-Ready Packaging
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
  - `extension/dist/chromium-store` (Chrome Web Store / Edge Add-ons build **without** `"key"`)
  - See [docs/EXTENSION_STORES.md](docs/EXTENSION_STORES.md) for AMO Unlisted signing, permission justifications, and privacy disclosures.

### Security & Privacy
- Named Pipe ACL restricted to the current user SID (`D:(A;;GA;;;<SID>)`) with `PIPE_REJECT_REMOTE_CLIENTS` and a `4 MiB` pre-allocation frame cap (`MAX_IPC_FRAME`).
- `mdm-native-host` validates browser callers via `caller_allowed`; `ping`/`hello` replies never leak file paths or `data_dir`.
- `Authorization` headers stay in RAM only (`SensitiveHeaders`); persisted cookies and `proxy_url` credentials are encrypted with **Windows DPAPI**; incognito cookies are isolated and normal cookies are scrubbed after completion/cancellation.
- `ACCOUNT_LOCK_SITES`, `SameSite=Strict` cross-site protection, cross-origin redirect cookie stripping, `sanitize_filename` (reserved Windows device names, BiDi, `MAX_PATH`, path traversal), `:Zone.Identifier` (Mark of the Web) ADS tagging, and clipboard privacy.
- **No DRM circumvention:** `SAMPLE-AES` and `ContentProtection` streams are explicitly rejected.

---

## Architecture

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
| `docs/` | Store submission & signing documentation ([EXTENSION_STORES.md](docs/EXTENSION_STORES.md)) |
| `fuzz/` | Standalone `cargo-fuzz` targets (`file_name`, `range_header`, `ipc_frame`, `hls_playlist`, `dash_manifest`, `digest_challenge`, `http_date`, `curl_parse`, `wildcard`) |

---

## Installation

### 1. Prebuilt Portable Release (Recommended)
Download `mdm-portable-windows-x64.zip` from [GitHub Releases](https://github.com/aey-dev/downlark/releases), extract it, and run `my-download-manager.exe`.
- While `portable.txt` is present, all settings, database, and optional manifests stay inside `.\data\`.
- To leave **zero traces** on host PCs, portable mode does **not** automatically register browser native messaging. Open **Settings → Browser → Register / Repair Native Host** to opt in, and click **Unregister / Clean** before unplugging.

### 2. Local User-Profile Install Script
```powershell
# Install built binaries + register Native Messaging host + Start Menu/Desktop shortcuts + Add/Remove Programs
powershell -File scripts/install-app.ps1 -BinDir target\release

# Optional flags: -NoStartMenu, -NoDesktop, -NoNativeHost

# Build a portable package (includes LICENSE, OFL-Inter.txt, .xpi, dist/chromium, dist/firefox)
powershell -File scripts/portable-pack.ps1 -BinDir target\release

# Uninstall (stops running processes, cleans %LOCALAPPDATA% & legacy %APPDATA% manifests, StartupApproved, shortcuts)
powershell -File scripts/uninstall-app.ps1
```

### 3. Build from Source
**Requirements:** Windows x64, Rust `stable` (`x86_64-pc-windows-msvc` + Visual Studio C++ Build Tools), Node.js 22+ (for the browser extension).

```powershell
cargo build --workspace --release
node extension/build.mjs
```

---

## Browser Extension Setup

- **Firefox / LibreWolf / Waterfox (128+ — Signed & Permanent):** Download **`mdm-extension-firefox-signed.xpi`** from [GitHub Releases](https://github.com/aey-dev/downlark/releases) and drag & drop it into a normal Firefox window. It is **signed by Mozilla (AMO Unlisted)** and installs permanently with no warnings. *(The unsigned `mdm-extension-firefox.xpi` or `extension/dist/firefox/manifest.json` via `about:debugging` is only for local development/testing.)* Extension ID: `my-download-manager@aey-dev.github.io` (legacy `my-download-manager@local` is also accepted by `mdm-native-host`).
- **Chrome / Edge / Brave / Vivaldi / Chromium (116+):** Download and extract `mdm-extension-chromium.zip` (or use `extension/dist/chromium` locally), open `chrome://extensions` (`edge://extensions`), enable **Developer mode**, and click **Load unpacked**. No signing is required — it stays installed permanently. Deterministic RSA-2048 ID: `clfbglfpfmgfdfkpkdbakicjbbhjpeen`.
- **Portable mode note:** Open **Settings → Browser → Register / Repair Native Host** in the desktop app to opt in to browser integration; click **Unregister / Clean** before unplugging.
- **Store packaging:** `mdm-extension-chromium-store.zip` omits `"key"` for optional future publication on Edge Add-ons (free) or Chrome Web Store — see [docs/EXTENSION_STORES.md](docs/EXTENSION_STORES.md) for AMO Unlisted signing, permission justifications, and privacy disclosures.

### How to Use the Extension

Once installed and connected (green **Connected · v0.4.1** pill in the popup header), click the Downlark toolbar icon:

1. **Downloads tab:** View live and recent desktop downloads with progress bars and one-click **Pause / Resume / Cancel / Open / Show in folder** controls without leaving your browser.
2. **Media tab:** Automatically lists detected HLS (`.m3u8`), DASH (`.mpd`), and video streams for the active tab — the toolbar icon shows a numeric blue **media badge** when streams are found. View quality tags (`1080p`, `720p`, …), file sizes, attached subtitle counts, copy stream URLs, clear the list, or send straight to Downlark.
3. **Batch tab (Smart Link Collector):** Click **Collect page links** to scan the page and embedded iframes (`allFrames: true`). Filter by keyword or **category chips** (`Video`, `Audio`, `Archive`, `Docs`, `Images`, `Other`). Plain HTML navigation links are left unchecked by default; toggle **All** (synced with the current filter) and click **Send** to queue them in bulk.
4. **Settings tab:**
   - **Capture downloads:** Toggle automatic browser download interception on/off.
   - **Hold Alt to capture:** When *off* (default), holding **Alt** while clicking a link (or pressing **Alt+Enter**) bypasses Downlark so the browser downloads it directly. When *on*, Downlark only captures while **Alt** is held.
   - **Capture in incognito:** Off by default; uses an isolated cookie store and never falls back to normal cookies.
   - **Language:** `System / Türkçe / English` — synced bidirectionally with the desktop app and right-click menus.
   - **Minimum size (KB):** Skip small files below this threshold.
   - **Excluded sites:** Exclude/re-enable the active site with one click, or add/remove domains in the full editor list.
   - **Connection Diagnostics:** Shows Native Host status, version, last ping time, last error, and a **Test connection** button.

**Right-click context menus:** Right-click any **link**, **image / video / audio**, **selected URL text**, or **page** to choose *Download with Downlark*, *Download Media with Downlark*, *Download Selection with Downlark*, or *Collect Page Links with Downlark*.

---

## CLI Flags

| Flag | Description |
|---|---|
| `--help`, `-h` | Prints CLI usage and exits |
| `--version`, `-V` | Prints application version (`0.4.1`) and exits |
| `--background` | Starts hidden in the system tray |
| `--add <URL>` | Sends a download URL to the running instance (or starts and queues it) |
| `--headless` | Downloads the `--add` URL without opening a UI window and exits |
| `-o <FILENAME>` | Sets output filename for `--add` |
| `-d <DIR>` | Sets destination directory for `--add` |
| `--queue <ID>` | Targets a specific queue ID for `--add` |
| `-H "Name: Value"` | Adds a custom HTTP header for `--add` (repeatable) |
| `--proxy <URL>` | Overrides proxy URL in `--headless` mode |
| `--import <FILE.json>` | Imports a download list with `GHSA-p4jr` sanitization (requires app not running) |
| `--export <FILE.json>` | Exports the download list (secrets redacted) to JSON (requires app not running) |

---

## Verification & SmartScreen Note

All release binaries are built directly in **GitHub Actions** without UPX/packers and ship with `SHA256SUMS.txt` plus cryptographic build provenance attestations:

```powershell
# Verify SHA-256 checksum
Get-FileHash .\mdm-portable-windows-x64.zip -Algorithm SHA256

# Verify GitHub build provenance attestation
gh attestation verify .\my-download-manager-windows-x64.exe --repo aey-dev/downlark
```

Unsigned open-source Windows binaries may trigger an initial Windows SmartScreen prompt on first launch.

---

## Development & Contributing

Repository architecture, security, and verification rules are documented in [AGENTS.md](AGENTS.md). Before submitting changes, all checks below must pass:

```powershell
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy --workspace --all-targets --features media -- -D warnings
cargo test --workspace
cargo test --package my-download-manager --features media
node extension/build.mjs
node --test extension/tests/extension.test.mjs
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/security-check.ps1
```

### Roadmap
- [x] M1–M3: Dynamic segment engine, `mdm-writer` + sparse writes, IPC security, Firefox/Chromium MV3, GCRA speed limiter
- [x] M4–M5: Multi-queue/category management, scheduler, checksums, `cURL`/wildcards, HLS/DASH parsers, live media wiring
- [x] UI Redesign: `egui` (`eframe 0.38` + `glow`), embedded Inter v4.1 + isolated Phosphor icons, System/Light/Dark + 5 accent presets + Windows 11 Mica, frameless chrome, right Inspector with live speed & segment charts, matching Light/Dark extension popup
- [x] **v0.3.0-beta:** Dual-language TR/EN (`i18n`), HLS `METHOD=AES-128` (Windows CNG), DASH duration-based `<SegmentTemplate>` & `<SegmentBase>`, `yt-dlp` split muxing + Deno + `--proxy`, stream quality picker, DPAPI cookie/proxy protection, HTTP 401/407 Basic/Digest Auth modal, system proxy support, per-download speed limits, `ITaskbarList3` progress & adaptive tray icon, Extension v2 (4-tab popup, context menus, media badge, `storage.session`, `.xpi`, `chromium-store`), portable zero-trace opt-in registration, expanded browser registry keys, Diagnostics Log Viewer, and optional GitHub Releases update checker
- [x] **v0.3.5-beta:** Full Turkish/Unicode filename integrity (`windows-1254`/`iso-8859-9`, mojibake repair, `PYTHONUTF8=1`), dedicated **Folders & Categories** settings tab, vertically centered search bar, compact IDM-style **Download Captured** secondary native window, SHA-256 verified **in-app self-updater** (Installed & Portable) with official GitHub HTTPS origin allowlist, **Smart Extension Hub** (1-click Firefox `.xpi` & Chromium managed updates), clear optional media tool cards with 1-click `yt-dlp`/`ffmpeg`/`deno` managed installation, YouTube/video page detection + Shadow DOM on-video hover button (RTX VSR/HDR safe), and automatic loopback proxy exemption
- [x] **v0.3.6-beta:** Resumable YouTube / `yt-dlp` video and audio streams with a combined total size, self-updater that replaces a running native host and rolls back on failure, signed-only Firefox `.xpi` installs, and a header layout that adapts to narrow windows
- [x] **v0.4.0-beta:** Renamed to Downlark (internal identifiers unchanged), and the installer now registers the same notification identity (AUMID) that the app uses
- [x] **v0.4.1-beta:** Capture window that turns into a small progress window, automatic retry after network drops, downloads that continue after an app restart, safer resume checks, and per-download speed limits in the list
- [ ] Beta field testing: live Firefox (Private / Containers), Chromium MV3, and external `ffmpeg`/`yt-dlp`/`deno` workflows
- [ ] Planned: `MirrorPool` UI, `mdm://` protocol handler, and store publication on AMO / Chrome Web Store / Edge Add-ons

---

## Optional External Tools & Legal Notice

Downlark **never bundles** `yt-dlp`, `FFmpeg`, or `Deno` binaries in this repository or its release archives. Users may optionally install them on-demand from **Settings → Tools & Data** into the app's managed `tools/` folder:

- **[yt-dlp](https://github.com/yt-dlp/yt-dlp)** (Unlicense) — downloaded from official GitHub Releases with mandatory `SHA2-256SUMS` verification.
- **[FFmpeg](https://github.com/BtbN/FFmpeg-Builds)** (GPL-3.0) — downloaded from official `BtbN/FFmpeg-Builds` GitHub Releases with `checksums.sha256` verification when published.
- **[Deno](https://github.com/denoland/deno)** (MIT) — downloaded from official `denoland/deno` GitHub Releases with `.sha256sum` verification when published.

All updater and tool downloads strictly enforce an official HTTPS GitHub origin allowlist (`github.com`, `objects.githubusercontent.com`, `release-assets.githubusercontent.com`). Downlark is intended solely for lawful downloads of content you own or have permission to access. **DRM-protected streams** (`SAMPLE-AES*`, `ContentProtection`) are explicitly rejected — no DRM circumvention code is included.

---

## License

Copyright (C) 2026 aey-dev

This project is licensed under the **GNU General Public License v3.0 or later (`GPL-3.0-or-later`)** — see [LICENSE](LICENSE) for details. Bundled **Inter** static font files in `app/assets/fonts/` are licensed under the **SIL Open Font License 1.1** ([OFL-Inter.txt](app/assets/fonts/OFL-Inter.txt)).
