![Downlark: segmented downloads with live progress](docs/images/demo.gif)

# Downlark

A fast, native, segmented download manager for Windows, written in Rust.

[![Release](https://img.shields.io/github/v/release/aey-dev/downlark?include_prereleases)](https://github.com/aey-dev/downlark/releases/latest)
[![CI](https://github.com/aey-dev/downlark/actions/workflows/ci.yml/badge.svg)](https://github.com/aey-dev/downlark/actions/workflows/ci.yml)
[![License: GPL-3.0-or-later](https://img.shields.io/badge/License-GPL--3.0--or--later-blue.svg)](LICENSE)
[![Platform: Windows x64](https://img.shields.io/badge/Platform-Windows%20x64-0078D6.svg)](#installation)

## [Download Downlark for Windows](https://github.com/aey-dev/downlark/releases/latest/download/Downlark-Setup-x64.exe)

Downlark was formerly My Download Manager, so the executable is still `my-download-manager.exe`. It is currently in beta.

## Why Downlark

- **Native and quiet:** no WebView2, Electron, Node runtime, or JVM. When hidden or minimized, it does no UI redraws and no database reads.
- **Guards against corrupted files:** range responses are validated, a server that ignores a range request is rejected, and checksums can be verified.
- **Browser integration without a localhost port:** the extension talks to the app through Native Messaging and a per-user Named Pipe.
- **Streaming media:** built-in HLS and DASH downloads, plus optional `yt-dlp` support.
- **Resumes where it left off:** after network drops and app restarts.
- **Turkish and English:** in both the app and the browser extension.

## Installation

| File | Use it for |
| --- | --- |
| [Downlark-Setup-x64.exe](https://github.com/aey-dev/downlark/releases/latest/download/Downlark-Setup-x64.exe) | **Recommended.** No administrator rights needed. Run it over an existing installation to upgrade; settings and the download list are kept. |
| [Downlark-Portable-x64.zip](https://github.com/aey-dev/downlark/releases/latest/download/Downlark-Portable-x64.zip) | No installation: extract and run `my-download-manager.exe`. |
| [Downlark-Extension-Firefox-signed.xpi](https://github.com/aey-dev/downlark/releases/latest/download/Downlark-Extension-Firefox-signed.xpi) | Browser extension for Firefox. |
| [Downlark-Extension-Chromium.zip](https://github.com/aey-dev/downlark/releases/latest/download/Downlark-Extension-Chromium.zip) | Browser extension for Chrome, Edge, Brave, and Vivaldi. |

The release also contains `Downlark-Update-x64.zip`, which is only used by the in-app updater (you never need to download it yourself), and `SHA256SUMS.txt`.

**Portable mode:** while `portable.txt` is present, settings and the database stay in `.\data\`. To leave no traces on the host PC, the portable version does not register with browsers automatically. Use **Settings → Browser → Register / Repair Native Host** to opt in, and **Unregister / Clean** before unplugging.

## Browser extension

The extension needs the desktop app, so install that first.

**Firefox, LibreWolf, Waterfox (128+):** download the signed `.xpi` and drag it into a Firefox window. It is signed by Mozilla and stays installed.

**Chrome, Edge, Brave, Vivaldi (116+):**

1. Extract `Downlark-Extension-Chromium.zip` into a folder you will keep.
2. Open `chrome://extensions` (or `edge://extensions`) and enable **Developer mode**.
3. Click **Load unpacked** and select the folder.

If the popup does not show **Connected**, open **Settings → Browser → Register / Repair Native Host** in the app.

Once connected, you can:

- let Downlark capture browser downloads automatically (hold **Alt** while clicking to leave one to the browser),
- send detected video and audio streams from the **Media** tab,
- collect and queue all links on a page from the **Batch** tab,
- right-click a link, image, video, or selection and choose **Download with Downlark**.

## Optional tools and legal notice

`yt-dlp`, `FFmpeg`, and `Deno` are never bundled. You can install them on demand from **Settings → Tools & Data**; they are downloaded from their official GitHub releases.

Use Downlark only for content you own or have permission to download. DRM-protected streams are rejected, and Downlark contains no DRM circumvention code.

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
