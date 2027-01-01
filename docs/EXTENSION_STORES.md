# Browser Extension Store & Signing Guide

Downlark builds three ready-to-distribute Manifest V3 bundles via:

```bash
node extension/build.mjs
```

| Artifact | Purpose | Notes |
| --- | --- | --- |
| `extension/dist/firefox` | Unpacked Firefox build | ID: `my-download-manager@aey-dev.github.io`, `data_collection_permissions.required = ["none"]` |
| `extension/dist/mdm-extension-firefox.xpi` | Firefox package | Deterministic ZIP built with `node:zlib` |
| `extension/dist/chromium` | Unpacked Chromium sideload build | Includes fixed RSA `"key"` (`clfbglfpfmgfdfkpkdbakicjbbhjpeen`) |
| `extension/dist/chromium-store` | Chrome Web Store / Edge Add-ons upload | Omits `"key"` (assigned by store) and the on-video hover button |

## Firefox (Mozilla Add-ons / Unlisted Signing)

1. Create an API key pair on Mozilla Add-ons Developer Hub.
2. In GitHub Actions secrets, optionally configure `WEB_EXT_API_KEY` and `WEB_EXT_API_SECRET`.
3. Sign with `web-ext sign --channel=unlisted --source-dir=extension/dist/firefox --artifacts-dir=extension/dist/signed`.
4. The manifest declares `browser_specific_settings.gecko.data_collection_permissions: { required: ["none"] }`.

## Chrome Web Store & Microsoft Edge Add-ons

### Store package

The upload package is not attached to the GitHub Release. Download the `store-package` artifact from the release workflow run (Actions tab), or zip the contents of `extension/dist/chromium-store/` after a local build.

The store build differs from the other builds in one feature: it does not include `content/video-overlay.js` (the hover button on video players), neither in the manifest nor in the files, and the popup hides the related setting. The Firefox and sideload Chromium builds keep it.

### Accounts

- **Microsoft Edge Add-ons:** registration is free.
- **Chrome Web Store:** registration requires a one-time fee.

### Publishing order

The store assigns its own 32-character extension ID, which the native host must allow.

1. Get the ID from the store dashboard after uploading a draft.
2. Test it by adding it to **Extension → Technical details → Extra allowed Chromium extension IDs** in the desktop app.
3. Add it to the `mdm_proto` constants.
4. Release the app with that change **before** publishing the store listing, so store users can connect without manual setup.

### Listing description

State that the desktop app is required in the first lines of the description.

**English**

> Requires the free Downlark desktop app for Windows. This extension sends your browser downloads, detected media streams, and collected links to Downlark. It communicates only with the app on your computer: no analytics, ads, or external servers.

**Türkçe**

> Windows için ücretsiz Downlark masaüstü uygulaması gerekir. Bu eklenti tarayıcı indirmelerinizi, algılanan medya akışlarını ve topladığınız bağlantıları Downlark uygulamasına gönderir. Yalnızca bilgisayarınızdaki uygulamayla iletişim kurar: analiz, reklam veya harici sunucu yoktur.

### Permission Justifications

- **`downloads`**: Intercept browser downloads and remove duplicate browser copies after Downlark confirms acceptance.
- **`nativeMessaging`**: Communicate locally with `mdm-native-host` over the OS native messaging channel (no HTTP/TCP server).
- **`cookies`**: Attach scoped cookies only for the matching download origin so authenticated downloads succeed; cross-origin redirects and `ACCOUNT_LOCK_SITES` are strictly excluded.
- **`webRequest` / `webRequestBlocking` (Firefox)**: Observe headers for media streams and intercept downloads before the browser writes duplicate temp files.
- **`webNavigation`**: Clear per-tab detected media lists on top-level navigation.
- **`storage`**: Store user preferences (`enabled`, `minSizeKb`, `excludedSites`, `language`) locally and keep ephemeral tab media metadata in `storage.session`.
- **`alarms`**: Periodically probe the native host connection status.
- **`tabs`**: Resolve active tab URL/incognito context for the popup and per-tab media badge.
- **`scripting`**: Run `content/collector.js` only when the user clicks "Collect page links".
- **`contextMenus`**: Provide "Download with Downlark" right-click actions for links, media, and selected URLs.

### Privacy Disclosure

- No analytics, telemetry, ads, or external servers are contacted by the extension.
- All communication stays strictly between the browser and the local `Downlark` desktop app via Native Messaging.
- Incognito/private window capture is **off by default** and never falls back to the normal cookie store.
