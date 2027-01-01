<div align="center">

<img src="app/icons/128x128.png" width="96" alt="Downlark logo">

# Downlark

**A fast, native download manager for Windows, written in Rust.**<br>
Segmented downloads, browser capture, streaming video, queues and schedules, in a setup file under 7 MB.

[![Release](https://img.shields.io/github/v/release/aey-dev/downlark?include_prereleases)](https://github.com/aey-dev/downlark/releases/latest)
[![CI](https://github.com/aey-dev/downlark/actions/workflows/ci.yml/badge.svg)](https://github.com/aey-dev/downlark/actions/workflows/ci.yml)
[![License: GPL-3.0-or-later](https://img.shields.io/badge/License-GPL--3.0--or--later-blue.svg)](LICENSE)
[![Platform: Windows x64](https://img.shields.io/badge/Platform-Windows%20x64-0078D6.svg)](#installation)

### [⬇ Download for Windows](https://github.com/aey-dev/downlark/releases/latest/download/Downlark-Setup-x64.exe)

## [Official Website](https://downlark.aeydevstudio.me/)

[Features](#features) · [Installation](#installation) · [Browser extension](#browser-extension) · [Command line](#command-line) · [Building](#building-and-contributing)

<img src="docs/images/demo.gif" alt="Adding a download in Downlark and watching its segments fill in the inspector">

</div>

Downlark was formerly My Download Manager, so the executable is still `my-download-manager.exe`. It is currently in beta.

## Why Downlark

| | |
| --- | --- |
| ⚡ **Fast** | Up to 16 connections per file, split dynamically while the download runs. |
| 🪶 **Native and quiet** | No WebView2, Electron, Node runtime, or JVM. Hidden in the tray, it does no UI redraws and no database reads. |
| 🛡️ **Guards against corrupted files** | Every range response is validated, and checksums can be verified before the file gets its final name. |
| 🌐 **Works with your browser** | Firefox and Chromium extensions that need no open localhost port. |
| 🎬 **Streaming media** | Built-in HLS and DASH downloads, plus optional `yt-dlp` support. |
| ⏯️ **Resumes** | Continues after network drops and app restarts. |
| 🌍 **Turkish and English** | In both the app and the browser extension. |

## Features

[Downloads](#fast-segmented-downloads) · [Adding](#add-downloads-your-way) · [Browser](#browser-capture) · [Media](#video-and-audio-streams) · [Queues and scheduler](#queues-categories-and-scheduler) · [Integrity](#file-integrity) · [Privacy](#privacy-and-security) · [Interface](#an-interface-that-feels-at-home) · [Tools](#tools-and-updates)

### Fast, segmented downloads

<img src="docs/images/inspector.png" alt="Inspector showing live speed and the segments of an active download">

- **Dynamic segmentation:** when a connection finishes, it takes over part of the remaining work from a slower one.
- **Tail racing:** a slow final segment is raced by a second connection, so downloads do not get stuck at 99%.
- **No merge step:** segments are written straight to their place in the target file.
- **Speed limits:** globally, per queue, per download, or only while you are using the PC.
- **Smart retries:** backoff, `Retry-After` support, and automatic per-host connection limits.
- **Expired links:** give a download a fresh URL and continue instead of starting over.
- **Inspector:** live speed graph, segment map, server details, checksums, and per-download settings in one panel.

### Add downloads your way

<img src="docs/images/new-download.png" alt="New Download dialog">

- Paste with **Ctrl+V**, drop a link file on the window, or turn on clipboard watching.
- Add many at once: a list of URLs, or ranges such as `file[01-10].zip`.
- Paste a `cURL` command, including its headers.
- Set the file name, folder, queue, category, priority, connections, speed limit, expected checksum, referrer, cookies, and headers for each download.
- Sign in to servers that use HTTP Basic or Digest authentication, and use HTTP or SOCKS proxies.
- Choose what happens to duplicates: rename, overwrite, or skip.

### Browser capture

<p align="center">
  <img src="docs/images/ext-video-menu.png" width="820" alt="Download button over a web video, with its list of detected streams">
</p>

<table>
  <tr>
    <td width="33%" valign="top"><img src="docs/images/ext-downloads.png" alt="Extension popup: running and paused downloads"></td>
    <td width="33%" valign="top"><img src="docs/images/ext-media.png" alt="Extension popup: media found on the page"></td>
    <td width="33%" valign="top"><img src="docs/images/ext-batch.png" alt="Extension popup: links collected from the page"></td>
  </tr>
  <tr>
    <td align="center"><b>Downloads</b><br>Follow, pause and resume</td>
    <td align="center"><b>Media</b><br>Streams found on the page</td>
    <td align="center"><b>Batch</b><br>Collect, filter and send links</td>
  </tr>
</table>

<table>
  <tr>
    <td width="50%" valign="top"><img src="docs/images/capture-prompt.png" alt="Small window asking where to save a download captured from the browser"></td>
    <td width="50%" valign="top"><img src="docs/images/progress-window.png" alt="Compact progress window with speed, remaining time and segments"></td>
  </tr>
</table>

- **Automatic capture:** downloads started in the browser open in a small Downlark window, where you pick the folder and category, then start or queue. Hold **Alt** while clicking to leave one to the browser.
- **Popup:** follow and control desktop downloads, send detected media, and collect all links on a page.
- **Video button:** hover over a video on a page to download it. It can be turned off for one site or everywhere.
- **Context menu:** right-click a link, image, video, audio, page, or selected text and choose **Download with Downlark**.
- **Capture rules:** a minimum file size and a list of excluded sites, on the extension's own settings page.

### Video and audio streams

- **HLS (`.m3u8`)** with quality selection, AES-128 streams, and WebVTT subtitles converted to `.srt`.
- **DASH (`.mpd`)** for on-demand streams.
- **Video pages** through optional `yt-dlp`, with a quality picker and interrupted downloads that resume.
- DRM-protected streams are rejected. Downlark contains no DRM circumvention code.

### Queues, categories, and scheduler

<table>
<tr>
<td width="50%"><img src="docs/images/scheduler.png" alt="Scheduler with recurring queue rules"></td>
<td width="50%"><img src="docs/images/settings-categories.png" alt="Folder, extension and URL rules for each category"></td>
</tr>
</table>

- **Queues:** each with its own number of parallel downloads and speed limit, and items you can reorder.
- **Categories:** files are sorted into folders by extension or URL pattern, and you can add your own.
- **Scheduler:** start and stop a queue on chosen weekdays or on one date.
- **When finished:** sleep, hibernate, lock, or shut down the PC. You can also run your own command after each download.

### File integrity

- A server that ignores a range request is rejected instead of silently corrupting the file.
- Resumed downloads are checked against `ETag`, `Last-Modified`, or a 64 KiB overlap, so a file that changed on the server is not stitched together.
- Expected `MD5`, `SHA-1`, `SHA-256`, and `SHA-512` checksums are verified before the finished file replaces anything.
- Login and error pages are detected instead of being saved under your file's name.
- Removing a completed download from the list keeps the file, unless you choose to delete it too.

### Privacy and security

- **No open port:** the extension talks to the app through Native Messaging and a Named Pipe that only your Windows user can open.
- **Protected secrets:** login details stay in memory only. Stored cookies and proxy credentials are encrypted with Windows DPAPI.
- **Mark of the Web:** finished files are tagged, so Windows can apply its usual protection. An optional Microsoft Defender scan can run after each download.
- **Clean exports:** exported download lists have secrets removed.

### An interface that feels at home

<table>
<tr>
<td width="50%"><img src="docs/images/main-dark.png" alt="Download list in the dark theme"></td>
<td width="50%"><img src="docs/images/main-light.png" alt="Download list in the light theme"></td>
</tr>
</table>

<p align="center">
  <img src="docs/images/settings-appearance.png" width="820" alt="Appearance settings with themes, accent colors and the Mica effect">
</p>

- **Everything one click away:** downloads, scheduler, extension, updates, and settings sit on a slim icon rail.
- **Motion with a purpose:** short transitions that stop when they are done. They follow the Windows animation setting, or you can reduce them yourself.
- **Errors that explain themselves:** a failed download shows the reason and the next step on its row.
- System, light, and dark themes, five accent colors, and optional Mica on Windows 11.
- Search, status filters, sorting, and multi-selection, with a list that stays smooth when it gets long.
- Taskbar progress, tray icon, and notifications.
- Turkish and other non-English file names are repaired when a server sends them garbled.

<details>
<summary><b>Keyboard shortcuts</b></summary>

| Shortcut | Action |
| --- | --- |
| <kbd>Ctrl</kbd>+<kbd>N</kbd> | New download |
| <kbd>Ctrl</kbd>+<kbd>V</kbd> | New download from the copied link |
| <kbd>Ctrl</kbd>+<kbd>F</kbd> | Search |
| <kbd>Ctrl</kbd>+<kbd>C</kbd> | Copy the selected download's URL |
| <kbd>Ctrl</kbd>+<kbd>A</kbd> | Select all |
| <kbd>Ctrl</kbd>+<kbd>,</kbd> | Settings |
| <kbd>Space</kbd> | Pause or resume |
| <kbd>Enter</kbd> | Open a completed file |
| <kbd>Delete</kbd> | Remove |
| <kbd>↑</kbd> <kbd>↓</kbd> | Move the selection |
| <kbd>Shift</kbd>+click | Select a range |

</details>

### Tools and updates

<img src="docs/images/settings-tools.png" alt="Tools settings with one-click tool installation">

<table>
<tr>
<td width="50%"><img src="docs/images/updates.png" alt="Updates page with a new version and its release notes"></td>
<td width="50%"><img src="docs/images/extension.png" alt="Extension page with the connection state of each browser"></td>
</tr>
</table>

- **In-app updates** on their own page: release notes, download progress you can cancel, and a restart when it suits you. Files are verified with SHA-256 before they are installed, and automatic checks are off until you turn them on.
- **One-click tools:** `yt-dlp`, `FFmpeg`, and `Deno` are never bundled. If you want them, install them from **Settings → Tools**; they come from their official GitHub releases.
- **Extension page:** three setup steps for each browser, a connection test, and a repair button.
- **Import and export** of your download list, a diagnostics log, and database maintenance.
- **Portable mode** and a [command line](#command-line) with headless downloads.

## Installation

| File | Use it for |
| --- | --- |
| [Downlark-Setup-x64.exe](https://github.com/aey-dev/downlark/releases/latest/download/Downlark-Setup-x64.exe) | **Recommended.** No administrator rights needed. Run it over an existing installation to upgrade; settings and the download list are kept. |
| [Downlark-Portable-x64.zip](https://github.com/aey-dev/downlark/releases/latest/download/Downlark-Portable-x64.zip) | No installation: extract and run `my-download-manager.exe`. |
| [Downlark-Extension-Firefox-signed.xpi](https://github.com/aey-dev/downlark/releases/latest/download/Downlark-Extension-Firefox-signed.xpi) | Browser extension for Firefox. |
| [Downlark-Extension-Chromium.zip](https://github.com/aey-dev/downlark/releases/latest/download/Downlark-Extension-Chromium.zip) | Browser extension for Chrome, Edge, Brave, and Vivaldi. |

The release also contains `Downlark-Update-x64.zip`, which is only used by the in-app updater (you never need to download it yourself), and `SHA256SUMS.txt`.

**Portable mode:** while `portable.txt` is present, settings and the database stay in `.\data\`. To leave no traces on the host PC, the portable version does not register with browsers automatically. Open the **Extension** page and choose **Register on this computer** to opt in, and **Remove registrations** before unplugging.

## Browser extension

The extension needs the desktop app, so install that first.

**Firefox, LibreWolf, Waterfox (128+):** download the signed `.xpi` and drag it into a Firefox window. It is signed by Mozilla and stays installed.

**Chrome, Edge, Brave, Vivaldi (116+):**

1. Extract `Downlark-Extension-Chromium.zip` into a folder you will keep.
2. Open `chrome://extensions` (or `edge://extensions`) and enable **Developer mode**.
3. Click **Load unpacked** and select the folder.

If the popup does not show **Connected**, open the **Extension** page in the app and choose **Test connection**. It checks the registration and repairs it if needed.

See [Browser capture](#browser-capture) for what it can do.

## Legal notice

Use Downlark only for content you own or have permission to download.

## Verification and SmartScreen

Release binaries are built in GitHub Actions, are not packed or compressed with UPX, and come with `SHA256SUMS.txt` and build provenance attestations:

```powershell
# Compare the result with the matching line in SHA256SUMS.txt
Get-FileHash .\Downlark-Setup-x64.exe -Algorithm SHA256

# Verify that the file was built by this repository
gh attestation verify .\Downlark-Setup-x64.exe --repo aey-dev/downlark
```

The binaries are not code-signed, so Windows SmartScreen may show a warning on first launch.

## Command line

| Flag | Description |
| --- | --- |
| `--help`, `-h` | Print usage and exit |
| `--version`, `-V` | Print the application version and exit |
| `--background` | Start hidden in the system tray |
| `--add <URL>` | Send a URL to the running instance (or start and queue it) |
| `--headless` | Download the `--add` URL without opening a window, then exit |
| `-o <FILENAME>` | Set the output file name for `--add` |
| `-d <DIR>` | Set the destination folder for `--add` |
| `--queue <ID>` | Choose the queue for `--add` |
| `-H "Name: Value"` | Add a custom HTTP header for `--add` (repeatable) |
| `--proxy <URL>` | Override the proxy in `--headless` mode |
| `--import <FILE.json>` | Import a sanitized download list (the app must not be running) |
| `--export <FILE.json>` | Export the download list with secrets redacted (the app must not be running) |

## Building and contributing

You need Windows x64, stable Rust (`x86_64-pc-windows-msvc` with the Visual Studio C++ Build Tools), and Node.js 22+ for the extension.

```powershell
cargo build --workspace --release
node extension/build.mjs
```

Before submitting a change, all of these must pass:

```powershell
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy --workspace --all-targets --features media -- -D warnings
cargo test --workspace
cargo test --package my-download-manager --features media
node extension/build.mjs
node --test extension/tests/extension.test.mjs
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/security-check.ps1
```

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for the design, [docs/EXTENSION_STORES.md](docs/EXTENSION_STORES.md) for extension signing and store publishing, and [AGENTS.md](AGENTS.md) for project rules.

## Roadmap

- Real-world beta testing in Firefox and Chromium, including the optional media tools
- A user interface for mirror downloads
- An `mdm://` protocol handler
- Publishing the extension on AMO, Edge Add-ons, and the Chrome Web Store

## License

Copyright (C) 2026 aey-dev. Licensed under [`GPL-3.0-or-later`](LICENSE). The bundled Inter fonts are licensed under the [SIL Open Font License 1.1](app/assets/fonts/OFL-Inter.txt).
