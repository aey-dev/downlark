# My Download Manager (MDM)

A fast, lightweight, secure, segmented download manager for Windows built in pure Rust with **`egui` (`eframe` + `glow`)** — no WebView2, Electron, Tauri, Node runtime, or JVM.

[![CI](https://github.com/aey-dev/mdm/actions/workflows/ci.yml/badge.svg)](https://github.com/aey-dev/mdm/actions/workflows/ci.yml)
[![Release](https://github.com/aey-dev/mdm/actions/workflows/release.yml/badge.svg)](https://github.com/aey-dev/mdm/actions/workflows/release.yml)
[![License: GPL-3.0-or-later](https://img.shields.io/badge/License-GPL--3.0--or--later-blue.svg)](LICENSE)
[![Platform: Windows x64](https://img.shields.io/badge/Platform-Windows%20x64-0078D6.svg)](#installation)
[![Status: Beta](https://img.shields.io/badge/Status-Beta-orange.svg)](#roadmap)

> [!NOTE]
> **Beta Release:** MDM is under active development. The core download engine, IPC security boundary, browser extensions, and release pipeline are covered by automated tests, and the project welcomes real-world feedback and contributions.

---

## Why My Download Manager?

Most modern download managers ship Electron/WebView2, Node.js, or JVM/Swing runtimes—burning hundreds of megabytes of RAM at idle and opening localhost HTTP ports. MDM stays fully native:

| Component | My Download Manager |
|---|---|
| **Desktop UI** | `egui` / `eframe 0.38` (`glow` OpenGL) + embedded **Inter v4.1** (OFL-1.1) + `egui-phosphor` + `tray-icon` |
| **Themes & Chrome** | System / Light / Dark modes, 5 accent presets, optional **Windows 11 Mica** (opaque fallback on Windows 10), frameless integrated titlebar |
| **Idle Efficiency** | Win32 `SW_HIDE` tray mode — **0 Hz** UI redraws and **0 SQLite reads** when hidden or minimized |
| **Browser Bridge** | Named Pipe (`\\.\pipe\mydownloadmanager`) + minimal `mdm-native-host` — **zero** idle TCP/HTTP ports |
| **Disk Writer** | Dedicated `mdm-writer` OS thread with random-access target writes — no final file-merge copy |
| **TLS & Networking** | `reqwest 0.12` + Windows Schannel (`native-tls`) — no bundled OpenSSL/BoringSSL |
| **Persistence** | Single `rusqlite` SQLite database (`WAL`, `synchronous = NORMAL`, versioned `PRAGMA user_version` migrations) |

---

## Key Features

### Modern Native Interface
- Clean, calm, neutral-first layout with embedded **Inter** typography and isolated **Phosphor** icons.
- Single-row header with quick search (`Ctrl+F`), speed limit selector, bulk pause/resume/clear controls, and `+ Yeni İndirme` CTA (`Ctrl+N`, global `Ctrl+V` paste, and URL/file drag-and-drop).
- Card-based download rows with file-type icon badges, inline context-aware quick actions, right-click menus, multi-select floating batch action bar, and clean progress display.
- Collapsible right **Inspector** panel with live speed sparkline, **live multi-segment chunk progress bar**, error guidance with one-click recovery actions, checksum verification, and link refresh.
- Dedicated **Scheduler** page, inline `+` **Queue** and **Category** managers, and tabbed **Settings** (`General`, `Appearance`, `Network & Speed`, `Browser`, `Tools & Data`, `About`).
- Matching **Light / Dark** (`prefers-color-scheme`) MV3 browser extension popup with zero `backdrop-filter` blur overhead.

### Download Engine & Integrity
- **Dynamic segmentation:** Lock-reduced `SafeZone` (`1 MiB`) splitting, `4 KiB`-aligned `req_end` split hints, adjacent open-socket `takeOverChunk`, and adaptive `4 → 64 MiB` request sizing.
- **Tail racing (`TailRacer`):** Automatically races slow final segments when speed limiting is disabled.
- **Coalescing writer & backpressure:** Dedicated `mdm-writer` thread, dual `File` handles (`seek_write` / `sync_data` separated), and global `64 MiB` `MemoryBudget` (`Semaphore`).
- **Shared GCRA speed limiter:** `u128` arithmetic across all active jobs, instant wake-up on live limit increases, and `EnabledWhenBusy` mode.
- **Disk safety & crash recovery:** NTFS `FSCTL_SET_SPARSE` (cleared only after completion and verification), FAT32/exFAT `PartAllocation`, `DeletePending` rescue (`.saved`), and `parts::OWNERS` ownership guards.
- **Silent corruption defenses:** Rejects `200 OK` replies to bounded `Range` requests, validates `Content-Range` offsets and totals, supports `0`-byte files, `If-Range` validators (strong `ETag` → `Last-Modified`), `whole_file_md5`, `64 KiB` overlap checks (`verify_overlap_64k`), explicit `gzip`/`deflate` decoding, and HTML / challenge-page detection.
- **Smart retries & checksums:** Progress-reset `0 ms` reconnect, equal-jitter backoff, `Retry-After` parsing, adaptive per-host connection caps (`HostLimits`), expiring link refresh (`LinkRefresher`, `MirrorPool`), and cancelable pre-rename streaming checksums (`MD5`, `SHA-1`, `SHA-256`, `SHA-512`).

### Queues, Categories, Scheduler & Batching
- Multi-queue management with per-queue concurrency and speed caps plus `TOP` / `UP` / `DOWN` / `BOTTOM` ordering.
- Automatic category routing into clean **English** subfolders (`Archives`, `Documents`, `Music`, `Programs`, `Videos`), reusing already-existing folders safely without overwriting existing files.
- `0 Hz` (`sleep_until`) scheduler supporting `ONE_TIME` and `WEEKLY` rules, midnight wrap, 30-minute catch-up, and `sleep` / `hibernate` / `lock` / `shutdown` power actions with countdown cancel.
- `[01-10]` wildcard expansion, shell-free `cURL` import, URL list import, and sanitized JSON export/import (`GHSA-p4jr` filtering).

### Browser Extension & Media
- **Dual MV3 build:** Single zero-dependency source (`extension/build.mjs`) targeting **Firefox 128+** (`webRequestBlocking` + non-blocking `filterResponseData` tee) and **Chromium / Edge / Brave 116+** (`onDeterminingFilename` + `MAIN` world `hls-hook.js`).
- Pure-Rust HLS `.m3u8` and DASH `.mpd` parsers (XXE-blocked), WebVTT → UTF-8 BOM `.srt` conversion, and optional on-demand (not bundled) `yt-dlp` / `ffmpeg` integration.

### Security & Privacy
- Named Pipe ACL restricted to the current user SID (`D:(A;;GA;;;<SID>)`) with `PIPE_REJECT_REMOTE_CLIENTS` and a `4 MiB` pre-allocation frame cap (`MAX_IPC_FRAME`).
- `mdm-native-host` validates browser callers via `caller_allowed`; `ping`/`hello` replies never leak file paths or `data_dir`.
- `Authorization` headers stay in RAM only (`SensitiveHeaders`); incognito cookies are isolated and normal cookies are scrubbed after completion/cancellation.
- `ACCOUNT_LOCK_SITES`, `SameSite=Strict` cross-site protection, `sanitize_filename` (reserved Windows device names, BiDi, `MAX_PATH`, path traversal), `:Zone.Identifier` (Mark of the Web) ADS tagging, and clipboard privacy (`ExcludeClipboardContentFromMonitorProcessing`).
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
    ENG --> DB["SQLite (WAL, NORMAL)\napp/src/engine/persist.rs"]
```

| Directory | Description |
|---|---|
| `app/` | `mdm_lib` + `my-download-manager` desktop app (Tokio, Reqwest, Rusqlite, `egui`/`eframe` + `glow`, `tray-icon`, embedded Inter fonts) |
| `proto/` | `mdm-proto` — shared IPC framing, DTOs, `caller_allowed`, portable mode, and browser registration |
| `native-host/` | `mdm-native-host` — minimal (`serde_json` + `mdm-proto`) Native Messaging bridge (`static_vcruntime`) |
| `extension/` | Single source + `build.mjs` → `dist/firefox/` and `dist/chromium/` MV3 bundles (`node:test`) |
| `scripts/` | PowerShell install (`install-app.ps1`), portable packaging (`portable-pack.ps1`), uninstall, and security check helpers |
| `fuzz/` | Standalone `cargo-fuzz` targets (`file_name`, `range_header`, `ipc_frame`, `hls_playlist`, `dash_manifest`) |

---

## Installation

### 1. Prebuilt Portable Release (Recommended)
Download `mdm-portable-windows-x64.zip` from [GitHub Releases](https://github.com/aey-dev/mdm/releases), extract it, and run `my-download-manager.exe`. When `portable.txt` is present, all settings and the database are stored in `.\data\`.

### 2. Local User-Profile Install Script
```powershell
# Install built binaries + register Native Messaging host + desktop shortcut
powershell -File scripts/install-app.ps1 -BinDir target\release

# Build a portable zip package
powershell -File scripts/portable-pack.ps1 -BinDir target\release

# Uninstall (prompts before removing user data)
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

- **Firefox (128+):** `about:debugging` → **This Firefox** → **Load Temporary Add-on** → `extension/dist/firefox/manifest.json` (or `mdm-extension-firefox.zip` from Releases). ID: `my-download-manager@local`.
- **Chrome / Edge / Brave / Chromium (116+):** `chrome://extensions` → **Developer mode** → **Load unpacked** → `extension/dist/chromium` (or extracted `mdm-extension-chromium.zip`). Deterministic RSA-2048 ID: `clfbglfpfmgfdfkpkdbakicjbbhjpeen`.

---

## CLI Flags

| Flag | Description |
|---|---|
| `--background` | Starts hidden in the system tray |
| `--add <URL>` | Sends a download URL to the running instance (or starts and queues it) |
| `--headless` | Downloads the `--add` URL without opening a UI window and exits |
| `--import <FILE.json>` | Imports a download list with `GHSA-p4jr` sanitization |
| `--export <FILE.json>` | Exports the download list to JSON |

---

## Verification & SmartScreen Note

All release binaries are built directly in **GitHub Actions** without UPX/packers and ship with `SHA256SUMS.txt` plus cryptographic build provenance attestations:

```powershell
# Verify SHA-256 checksum
Get-FileHash .\mdm-portable-windows-x64.zip -Algorithm SHA256

# Verify GitHub build provenance attestation
gh attestation verify .\my-download-manager-windows-x64.exe --repo aey-dev/mdm
```

Unsigned open-source Windows binaries may trigger an initial Windows SmartScreen prompt on first launch.

---

## Development & Contributing

Repository architecture, security, and verification rules are documented in [AGENTS.md](AGENTS.md). Before submitting changes, all checks below must pass:

```powershell
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo test --package my-download-manager --features media
node extension/build.mjs
node --test extension/tests/extension.test.mjs
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/security-check.ps1
```

### Roadmap
- [x] M1–M3: Dynamic segment engine, `mdm-writer` + sparse writes, IPC security, Firefox/Chromium MV3, GCRA speed limiter
- [x] M4–M5: Multi-queue/category management, scheduler, checksums, `cURL`/wildcards, HLS/DASH parsers, live media wiring
- [x] UI Redesign: `egui` (`eframe 0.38` + `glow`), embedded Inter v4.1 + isolated Phosphor icons, System/Light/Dark + 5 accent presets + Windows 11 Mica, frameless chrome, right Inspector with live speed & segment charts, matching Light/Dark extension popup, and English default category subfolders (`Archives`, `Documents`, `Music`, `Programs`, `Videos`)
- [ ] Beta field testing: live Firefox (Private / Containers), Chromium MV3, and external `ffmpeg`/`yt-dlp` workflows
- [ ] Planned: runtime `METHOD=AES-128` HLS decryption and optional signed update checks

---

## License

Copyright (C) 2026 aey-dev

This project is licensed under the **GNU General Public License v3.0 or later (`GPL-3.0-or-later`)** — see [LICENSE](LICENSE) for details. Bundled **Inter** static font files in `app/assets/fonts/` are licensed under the **SIL Open Font License 1.1** ([OFL-Inter.txt](app/assets/fonts/OFL-Inter.txt)).
