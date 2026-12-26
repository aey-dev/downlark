# Browser Extension Store & Signing Guide

My Download Manager builds three ready-to-distribute Manifest V3 bundles via:

```bash
node extension/build.mjs
```

| Artifact | Purpose | Notes |
| --- | --- | --- |
| `extension/dist/firefox` | Unpacked Firefox build | ID: `my-download-manager@aey-dev.github.io`, `data_collection_permissions.required = ["none"]` |
| `extension/dist/mdm-extension-firefox.xpi` | Firefox package | Deterministic ZIP built with `node:zlib` |
| `extension/dist/chromium` | Unpacked Chromium sideload build | Includes fixed RSA `"key"` (`clfbglfpfmgfdfkpkdbakicjbbhjpeen`) |
| `extension/dist/chromium-store` | Chrome Web Store / Edge Add-ons upload | Omits `"key"` (assigned by store) |

## Firefox (Mozilla Add-ons / Unlisted Signing)

1. Create an API key pair on Mozilla Add-ons Developer Hub.
2. In GitHub Actions secrets, optionally configure `WEB_EXT_API_KEY` and `WEB_EXT_API_SECRET`.
3. Sign with `web-ext sign --channel=unlisted --source-dir=extension/dist/firefox --artifacts-dir=extension/dist/signed`.
4. The manifest declares `browser_specific_settings.gecko.data_collection_permissions: { required: ["none"] }`.

## Chrome Web Store & Microsoft Edge Add-ons

Upload a ZIP of `extension/dist/chromium-store/`. After publishing, copy the store-assigned 32-character Extension ID into `Settings -> Browser -> Extra Chromium IDs` or register it via `mdm-proto`.

### Permission Justifications

- **`downloads`**: Intercept browser downloads and remove duplicate browser copies after MDM confirms acceptance.
- **`nativeMessaging`**: Communicate locally with `mdm-native-host` over the OS native messaging channel (no HTTP/TCP server).
- **`cookies`**: Attach scoped cookies only for the matching download origin so authenticated downloads succeed; cross-origin redirects and `ACCOUNT_LOCK_SITES` are strictly excluded.
- **`webRequest` / `webRequestBlocking` (Firefox)**: Observe headers for media streams and intercept downloads before the browser writes duplicate temp files.
- **`webNavigation`**: Clear per-tab detected media lists on top-level navigation.
- **`storage`**: Store user preferences (`enabled`, `minSizeKb`, `excludedSites`, `language`) locally and keep ephemeral tab media metadata in `storage.session`.
- **`alarms`**: Periodically probe the native host connection status.
- **`tabs`**: Resolve active tab URL/incognito context for the popup and per-tab media badge.
- **`scripting`**: Run `content/collector.js` only when the user clicks "Collect page links".
- **`contextMenus`**: Provide "Download with MDM" right-click actions for links, media, and selected URLs.

### Privacy Disclosure

- No analytics, telemetry, ads, or external servers are contacted by the extension.
- All communication stays strictly between the browser and the local `My Download Manager` desktop app via Native Messaging.
- Incognito/private window capture is **off by default** and never falls back to the normal cookie store.
