(() => {
"use strict";

// --- src/shared/constants.js ---
const HOST = "com.mydownloadmanager.host";
const EXTENSION_VERSION = "0.5.0";

const CAPTURE_TIMEOUT_MS = 20000;
const CAPTURE_DEADLINE_MARGIN_MS = 2000;
const MISSING_HOST_BACKOFF_MS = 5000;
const WATCHDOG_PERIOD_MINUTES = 1;

const REQUEST_CACHE_TTL_MS = 60000;
const REQUEST_CACHE_MAX_ENTRIES = 400;
const REQUEST_COMPLETED_RETENTION_MS = 5000;

const PENDING_DEDUP_TTL_MS = 30000;
const PENDING_DEDUP_MAX_ENTRIES = 500;

const BYPASS_URL_WINDOW_MS = 15000;
const BYPASS_GENERAL_WINDOW_MS = 2500;
const BYPASS_MAX_ENTRIES = 50;

const PLAYLIST_CACHE_MAX_ENTRIES = 64;
const PLAYLIST_CACHE_MAX_BYTES = 2 * 1024 * 1024;
const MAX_PLAYLIST_BYTES = 256 * 1024;
const PLAYLIST_HOLD_MS = 1500;

const MAX_TRACKS_PER_TAB = 128;
const MAX_SUBTITLE_BYTES_PER_TAB = 4 * 1024 * 1024;

const MAX_BATCH_CHUNK_BYTES = 512 * 1024 - 16 * 1024;

const SETTINGS_STORAGE_KEY = "mdmSettings";

const DEFAULT_SETTINGS = Object.freeze({
  enabled: true,
  minSizeKb: 0,
  excludedSites: [],
  allowIncognito: false,
  holdToCapture: false,
  language: "system",
  showVideoOverlay: true,
  overlayHiddenSites: [],
});

// --- src/shared/i18n.js ---
const STRINGS = Object.freeze({
  tr: {
    checking: "Denetleniyor…",
    refresh: "Yenile",
    tabsLabel: "Bölümler",
    retry: "Yeniden dene",
    help: {
      hostMissing: ["Downlark tarayıcıya kayıtlı değil", "Tarayıcı, Downlark'ın bağlantı yardımcısını bulamadı."],
      appUnavailable: ["Downlark yanıt vermiyor", "Uygulama kapalı veya meşgul olabilir."],
      forbidden: ["Bu eklentiye izin verilmiyor", "Downlark'ın tarayıcı kaydı bu eklentiyi tanımıyor."],
      other: ["Bağlantı kurulamadı", "Downlark ile iletişim kurulurken bir sorun oluştu."],
    },
    helpStepOpen: "Downlark'ı açın (kurulu değilse kurun).",
    helpStepPage: "Uygulamada Eklenti sayfasına gidin.",
    helpStepRepair: "“Bağlantıyı test et” veya “Onar” düğmesini kullanın.",
    extensionOld: (e, a) => `Eklenti eski (${e}, uygulama ${a}). Uygulamadaki Eklenti sayfasından güncelleyin.`,
    appOld: (e, a) => `Uygulama eski (${a}, eklenti ${e}). Downlark'ı güncelleyin.`,
    statuses: {
      queued: "Sırada",
      downloading: "İndiriliyor",
      paused: "Duraklatıldı",
      completed: "Tamamlandı",
      error: "Hata",
      failed: "Başarısız",
      cancelled: "İptal edildi",
      unknown: "Bilinmiyor",
    },
    downloadsOffline: "Bağlantı kurulunca indirmeler burada görünür.",
    downloadsLoading: "Yükleniyor…",
    downloadsError: "İndirme listesi alınamadı.",
    actionFailed: "İşlem yapılamadı.",
    openExecutableBlocked: "Çalıştırılabilir dosyayı Downlark içinden açın.",
    copyFailed: "Kopyalanamadı.",
    optionsError: "Ayarlar sayfası açılamadı.",
    optionsTitle: "Downlark Ayarları",
    optionsSub: "Değişiklikler hemen kaydedilir.",
    secCapture: "Yakalama",
    secGeneral: "Görünüm ve dil",
    minSizeSub: "Daha küçük dosyalar tarayıcıda kalır. 0: sınır yok.",
    invalidSize: "0 veya daha büyük bir tam sayı girin.",
    excludedSitesSub: "Bu sitelerdeki indirmeler tarayıcıda kalır.",
    invalidSite: "Geçerli bir alan adı girin (ör. ornek.com).",
    siteExists: "Bu site zaten listede.",
    noSites: "Henüz site yok.",
    hiddenSitesTitle: "Video düğmesi gizlenen siteler",
    hiddenSitesSub: "Bir siteyi kaldırırsanız düğme orada yeniden görünür.",
    settingsLoadError: "Ayarlar okunamadı. Sayfayı yenileyin.",
    syncNote: "Bağlantı yokken yapılan değişikliklerin yerini, uygulama bağlanınca uygulamadaki ayarlar alabilir.",
    diagExtVersion: "Eklenti sürümü",
    diagNote: "Uyarı",
    connected: "Bağlı",
    disconnected: "Bağlı değil",
    openApp: "Uygulamayı aç",
    tabDownloads: "İndirmeler",
    tabMedia: "Medya",
    tabBatch: "Toplu",
    tabSettings: "Ayarlar",
    captureEnabled: "İndirmeleri yakala",
    captureEnabledSub: "Uygun indirmeleri uygulamaya aktar",
    holdAlt: "Yakalamak için Alt basılı tut",
    holdAltSub: "Kapalıyken Alt basılı tutmak tarayıcıya bırakır",
    incognito: "Gizli pencerede yakala",
    incognitoSub: "Varsayılan kapalı; izole çerez deposu kullanır",
    videoOverlay: "Video üstünde indirme düğmesi",
    videoOverlaySub: "Video oynatıcının sağ üstünde hızlı Downlark butonu göster",
    activeSite: "Aktif site",
    exclude: "Hariç tut",
    unexclude: "Hariç tutmayı kaldır",
    excludedSitesTitle: "Hariç tutulan siteler",
    addSitePlaceholder: "ornek.com",
    add: "Ekle",
    remove: "Sil",
    minSizeKb: "Minimum boyut (KB)",
    language: "Dil",
    langSystem: "Sistem",
    mediaEmpty: "Bu sekmede henüz HLS, DASH, video veya ses akışı algılanmadı.",
    downloadsEmpty: "Aktif veya yakın indirme yok.",
    clear: "Temizle",
    copy: "Kopyala",
    copied: "URL kopyalandı.",
    download: "İndir",
    cached: "Önbellekli",
    subtitleCount: (n) => `${n} altyazı`,
    collectLinks: "Sayfadaki bağlantıları topla",
    sendSelected: (n) => `Gönder (${n})`,
    batchFilter: "Uzantı veya URL filtrele…",
    selectAll: "Tümü",
    catAll: "Tümü",
    catVideo: "Video",
    catAudio: "Ses",
    catArchive: "Arşiv",
    catDocument: "Belge",
    catImage: "Görsel",
    catOther: "Diğer",
    ctxDownloadLink: "Downlark ile İndir",
    ctxDownloadMedia: "Medyayı Downlark ile İndir",
    ctxDownloadSelection: "Seçili Bağlantıyı Downlark ile İndir",
    ctxCollectPage: "Sayfadaki Bağlantıları Downlark ile Topla",
    settingsSaved: "Ayarlar kaydedildi.",
    settingsSaveError: "Ayarlar kaydedilemedi.",
    mediaSent: "Medya uygulamaya gönderildi.",
    mediaSendError: "Medya gönderilemedi.",
    incognitoBlocked: "Gizli sekme yakalaması kapalı.",
    appOpening: "Uygulama açılıyor.",
    appNoReply: "Uygulama yanıt vermedi.",
    scanningPage: "Sayfa taranıyor…",
    linksFound: (n) => `${n} bağlantı bulundu.`,
    noLinksFound: "Bağlantı bulunamadı.",
    collectError: "Bu sayfada bağlantı toplanamadı.",
    sendingBatch: (n) => `${n} bağlantı gönderiliyor…`,
    batchSent: (a, s, c) => `${a}/${s} bağlantı gönderildi (${c} parça).`,
    batchError: "Toplu gönderim başarısız.",
    diagTitle: "Bağlantı tanılama",
    diagHost: "Bağlantı",
    diagLastPing: "Son ping",
    diagVersion: "Uygulama sürümü",
    diagError: "Son hata",
    diagRefresh: "Bağlantıyı test et",
    pause: "Duraklat",
    resume: "Sürdür",
    cancel: "İptal",
    open: "Aç",
    reveal: "Klasörde göster",
    never: "Henüz yok",
  },
  en: {
    checking: "Checking…",
    refresh: "Refresh",
    tabsLabel: "Sections",
    retry: "Try again",
    help: {
      hostMissing: ["Downlark is not registered with this browser", "The browser could not find Downlark's connection helper."],
      appUnavailable: ["Downlark is not responding", "The app may be closed or busy."],
      forbidden: ["This extension is not allowed", "Downlark's browser registration does not include this extension."],
      other: ["Could not connect", "Something went wrong while talking to Downlark."],
    },
    helpStepOpen: "Open Downlark (install it first if needed).",
    helpStepPage: "In the app, go to the Extension page.",
    helpStepRepair: "Use “Test connection” or “Repair”.",
    extensionOld: (e, a) => `The extension is out of date (${e}, app ${a}). Update it from the app's Extension page.`,
    appOld: (e, a) => `The app is out of date (${a}, extension ${e}). Update Downlark.`,
    statuses: {
      queued: "Queued",
      downloading: "Downloading",
      paused: "Paused",
      completed: "Completed",
      error: "Error",
      failed: "Failed",
      cancelled: "Cancelled",
      unknown: "Unknown",
    },
    downloadsOffline: "Downloads appear here once connected.",
    downloadsLoading: "Loading…",
    downloadsError: "Could not get the download list.",
    actionFailed: "The action failed.",
    openExecutableBlocked: "Open executable files from within Downlark.",
    copyFailed: "Could not copy.",
    optionsError: "Could not open the settings page.",
    optionsTitle: "Downlark Settings",
    optionsSub: "Changes are saved immediately.",
    secCapture: "Capture",
    secGeneral: "Appearance and language",
    minSizeSub: "Smaller files stay in the browser. 0: no limit.",
    invalidSize: "Enter a whole number, 0 or greater.",
    excludedSitesSub: "Downloads from these sites stay in the browser.",
    invalidSite: "Enter a valid domain (e.g. example.com).",
    siteExists: "This site is already listed.",
    noSites: "No sites yet.",
    hiddenSitesTitle: "Sites with the video button hidden",
    hiddenSitesSub: "Remove a site to show the button there again.",
    settingsLoadError: "Could not read the settings. Reload the page.",
    syncNote: "Changes made while disconnected may be replaced by the app's settings once it connects.",
    diagExtVersion: "Extension version",
    diagNote: "Warning",
    connected: "Connected",
    disconnected: "Not connected",
    openApp: "Open app",
    tabDownloads: "Downloads",
    tabMedia: "Media",
    tabBatch: "Batch",
    tabSettings: "Settings",
    captureEnabled: "Capture downloads",
    captureEnabledSub: "Send matching downloads to the desktop app",
    holdAlt: "Hold Alt to capture",
    holdAltSub: "When off, holding Alt lets the browser handle it",
    incognito: "Capture in incognito",
    incognitoSub: "Off by default; uses an isolated cookie store",
    videoOverlay: "Download button on videos",
    videoOverlaySub: "Show a quick Downlark button on the top-right of video players",
    activeSite: "Active site",
    exclude: "Exclude",
    unexclude: "Re-enable",
    excludedSitesTitle: "Excluded sites",
    addSitePlaceholder: "example.com",
    add: "Add",
    remove: "Remove",
    minSizeKb: "Minimum size (KB)",
    language: "Language",
    langSystem: "System",
    mediaEmpty: "No HLS, DASH, video, or audio stream detected on this tab yet.",
    downloadsEmpty: "No active or recent downloads.",
    clear: "Clear",
    copy: "Copy",
    copied: "URL copied.",
    download: "Download",
    cached: "Cached",
    subtitleCount: (n) => `${n} subtitle${n === 1 ? "" : "s"}`,
    collectLinks: "Collect page links",
    sendSelected: (n) => `Send (${n})`,
    batchFilter: "Filter extension or URL…",
    selectAll: "All",
    catAll: "All",
    catVideo: "Video",
    catAudio: "Audio",
    catArchive: "Archive",
    catDocument: "Docs",
    catImage: "Images",
    catOther: "Other",
    ctxDownloadLink: "Download with Downlark",
    ctxDownloadMedia: "Download Media with Downlark",
    ctxDownloadSelection: "Download Selection with Downlark",
    ctxCollectPage: "Collect Page Links with Downlark",
    settingsSaved: "Settings saved.",
    settingsSaveError: "Could not save settings.",
    mediaSent: "Media sent to desktop app.",
    mediaSendError: "Could not send media.",
    incognitoBlocked: "Incognito capture is disabled.",
    appOpening: "Opening desktop app.",
    appNoReply: "Desktop app did not respond.",
    scanningPage: "Scanning page…",
    linksFound: (n) => `${n} link${n === 1 ? "" : "s"} found.`,
    noLinksFound: "No links found.",
    collectError: "Could not collect links on this page.",
    sendingBatch: (n) => `Sending ${n} link${n === 1 ? "" : "s"}…`,
    batchSent: (a, s, c) => `Sent ${a}/${s} link(s) (${c} chunk(s)).`,
    batchError: "Batch capture failed.",
    diagTitle: "Connection diagnostics",
    diagHost: "Connection",
    diagLastPing: "Last ping",
    diagVersion: "App version",
    diagError: "Last error",
    diagRefresh: "Test connection",
    pause: "Pause",
    resume: "Resume",
    cancel: "Cancel",
    open: "Open",
    reveal: "Show in folder",
    never: "Never",
  },
});

function resolveLang(pref = "system") {
  const p = String(pref || "system").toLowerCase();
  if (p === "tr" || p === "en") return p;
  const navLang = typeof navigator !== "undefined" ? String(navigator.language || "") : "";
  if (navLang.toLowerCase().startsWith("tr")) return "tr";
  try {
    const uiLang = (globalThis.browser || globalThis.chrome)?.i18n?.getUILanguage?.() || "";
    if (String(uiLang).toLowerCase().startsWith("tr")) return "tr";
  } catch {
    // Ignore outside extension context.
  }
  return "en";
}

function getStrings(pref = "system") {
  return STRINGS[resolveLang(pref)] || STRINGS.en;
}

// --- src/shared/rules.js ---
const ACCOUNT_LOCK_SITES = new Set([
  "instagram.com",
  "threads.net",
  "facebook.com",
  "fb.com",
  "messenger.com",
  "linkedin.com",
  "netflix.com",
  "primevideo.com",
  "hotstar.com",
  "disneyplus.com",
  "hulu.com",
  "hbomax.com",
  "max.com",
  "tiktok.com",
  "x.com",
  "twitter.com",
]);

const GENERIC_MIMES = new Set([
  "application/octet-stream",
  "binary/octet-stream",
  "force-download",
  "application/force-download",
  "application/x-download",
  "application/download",
  "application/unknown",
  "octet/stream",
]);

const SCRIPT_EXTENSIONS = new Set([
  ".php",
  ".asp",
  ".aspx",
  ".jsp",
  ".cgi",
  ".pl",
  ".do",
  ".action",
  ".cfm",
  ".py",
]);

const DISPLAYABLE = new Set([
  "text/html",
  "text/plain",
  "text/css",
  "text/csv",
  "text/javascript",
  "text/xml",
  "text/markdown",
  "text/event-stream",
  "text/vtt",
  "application/javascript",
  "application/ecmascript",
  "application/json",
  "application/ld+json",
  "application/problem+json",
  "application/manifest+json",
  "application/xml",
  "application/rss+xml",
  "application/atom+xml",
  "application/pdf",
  "application/xhtml+xml",
  "application/ogg",
  "application/x-xpinstall",
  "application/x-x509-ca-cert",
  "application/pkix-cert",
  "application/font-woff",
  "application/font-woff2",
  "application/wasm",
  "application/vnd.apple.mpegurl",
  "application/x-mpegurl",
  "application/dash+xml",
  "image/png",
  "image/jpeg",
  "image/gif",
  "image/webp",
  "image/svg+xml",
  "image/avif",
  "image/apng",
  "image/bmp",
  "image/tiff",
  "image/x-icon",
  "image/vnd.microsoft.icon",
  "image/jxl",
  "image/heic",
  "audio/mpeg",
  "audio/ogg",
  "audio/flac",
  "audio/x-flac",
  "audio/wav",
  "audio/x-wav",
  "audio/wave",
  "audio/aac",
  "audio/mp4",
  "audio/webm",
  "audio/opus",
  "audio/x-m4a",
  "video/mp4",
  "video/webm",
  "video/ogg",
]);

const PLAYLIST_MIMES = new Set([
  "application/vnd.apple.mpegurl",
  "application/x-mpegurl",
  "audio/mpegurl",
  "audio/x-mpegurl",
]);

const DASH_MIMES = new Set([
  "application/dash+xml",
]);

function headerValue(headers, name) {
  const target = String(name || "").toLowerCase();
  const found = (headers || []).find((item) => item && String(item.name || "").toLowerCase() === target);
  return found ? String(found.value || "") : "";
}

function normalizeHost(input) {
  if (!input) return "";
  const raw = String(input).trim().toLowerCase();
  if (!raw) return "";
  try {
    const parsed = /^https?:\/\//i.test(raw) ? new URL(raw) : new URL("https://" + raw);
    return parsed.hostname.toLowerCase().replace(/^\.+|\.+$/g, "");
  } catch {
    return raw
      .replace(/^\*\./, "")
      .replace(/^https?:\/\//i, "")
      .split(/[/?#:]/)[0]
      .replace(/^\.+|\.+$/g, "");
  }
}

function hostMatchesDomain(host, domain) {
  const h = normalizeHost(host);
  const d = normalizeHost(domain).replace(/^\*\./, "");
  if (!h || !d) return false;
  return h === d || h.endsWith("." + d);
}

function isAccountLockUrl(url) {
  const host = normalizeHost(url);
  if (!host) return false;
  for (const locked of ACCOUNT_LOCK_SITES) {
    if (hostMatchesDomain(host, locked)) return true;
  }
  return false;
}

function isSiteExcluded(url, excludedSites) {
  if (!url || !Array.isArray(excludedSites) || excludedSites.length === 0) return false;
  const host = normalizeHost(url);
  if (!host) return false;
  for (const entry of excludedSites) {
    if (hostMatchesDomain(host, entry)) return true;
  }
  return false;
}

function sanitizeFilename(name) {
  if (!name) return null;
  let cleaned = String(name)
    .replace(/[\u0000-\u001f\u007f]/g, "")
    .replace(/\\/g, "/");
  const last = cleaned.split("/").pop() || "";
  cleaned = last.trim();
  if (!cleaned || cleaned === "." || cleaned === "..") return null;
  return cleaned;
}

function splitContentDisposition(disposition) {
  const parts = [];
  let current = "";
  let inQuotes = false;
  let escaped = false;
  const input = String(disposition || "");

  for (let i = 0; i < input.length; i += 1) {
    const ch = input[i];
    if (escaped) {
      current += ch;
      escaped = false;
      continue;
    }
    if (inQuotes && ch === "\\") {
      current += ch;
      escaped = true;
      continue;
    }
    if (ch === "\"") {
      inQuotes = !inQuotes;
      current += ch;
      continue;
    }
    if (ch === ";" && !inQuotes) {
      parts.push(current.trim());
      current = "";
      continue;
    }
    current += ch;
  }
  if (current.trim() || parts.length > 0) {
    parts.push(current.trim());
  }
  return parts;
}

function decodeBytes(bytes, charset) {
  const normalized = String(charset || "utf-8").trim().toLowerCase() || "utf-8";
  try {
    return new TextDecoder(normalized, { fatal: false }).decode(bytes);
  } catch {
    return new TextDecoder("utf-8", { fatal: false }).decode(bytes);
  }
}

function decodeBase64ToBytes(input) {
  const clean = String(input || "").replace(/\s+/g, "");
  try {
    const binary = atob(clean);
    const out = new Uint8Array(binary.length);
    for (let i = 0; i < binary.length; i += 1) {
      out[i] = binary.charCodeAt(i);
    }
    return out;
  } catch {
    return null;
  }
}

function decodeQuotedPrintableBytes(input, underscoreAsSpace) {
  const bytes = [];
  const str = String(input || "");
  for (let i = 0; i < str.length; i += 1) {
    const ch = str[i];
    if (ch === "_" && underscoreAsSpace) {
      bytes.push(0x20);
      continue;
    }
    if (ch === "=" && i + 2 < str.length && /^[0-9a-fA-F]{2}$/.test(str.slice(i + 1, i + 3))) {
      bytes.push(parseInt(str.slice(i + 1, i + 3), 16));
      i += 2;
      continue;
    }
    bytes.push(str.charCodeAt(i) & 0xff);
  }
  return new Uint8Array(bytes);
}

function decodeRfc2047(text) {
  if (!text || !text.includes("=?")) return String(text || "");
  const collapsed = String(text).replace(/\?=\s+=\?/g, "?==?");
  return collapsed.replace(/=\?([^?]+)\?([bBqQ])\?([^?]*)\?=/g, (match, charset, encoding, payload) => {
    const enc = encoding.toUpperCase();
    if (enc === "B") {
      const bytes = decodeBase64ToBytes(payload);
      return bytes ? decodeBytes(bytes, charset) : match;
    }
    const bytes = decodeQuotedPrintableBytes(payload, true);
    return decodeBytes(bytes, charset);
  });
}

function decodeRfc5987(rawValue) {
  let value = String(rawValue || "").trim();
  if (value.startsWith("\"") && value.endsWith("\"") && value.length >= 2) {
    value = value.slice(1, -1);
  }
  const firstQuote = value.indexOf("'");
  const secondQuote = firstQuote >= 0 ? value.indexOf("'", firstQuote + 1) : -1;
  if (firstQuote < 0 || secondQuote < 0) {
    return decodePercentToBytes(value, "utf-8");
  }
  const charset = value.slice(0, firstQuote) || "utf-8";
  const encoded = value.slice(secondQuote + 1);
  return decodePercentToBytes(encoded, charset);
}

function decodePercentToBytes(encoded, charset) {
  const bytes = [];
  const str = String(encoded || "");
  for (let i = 0; i < str.length; i += 1) {
    if (str[i] === "%" && i + 2 < str.length && /^[0-9a-fA-F]{2}$/.test(str.slice(i + 1, i + 3))) {
      bytes.push(parseInt(str.slice(i + 1, i + 3), 16));
      i += 2;
      continue;
    }
    const code = str.charCodeAt(i);
    if (code < 128) {
      bytes.push(code);
    } else {
      const utf8 = new TextEncoder().encode(str[i]);
      for (const b of utf8) bytes.push(b);
    }
  }
  return decodeBytes(new Uint8Array(bytes), charset);
}

function unquoteParamValue(raw) {
  const trimmed = String(raw || "").trim();
  if (trimmed.startsWith("\"") && trimmed.endsWith("\"") && trimmed.length >= 2) {
    return trimmed.slice(1, -1).replace(/\\(.)/g, "$1");
  }
  return trimmed;
}

function repairMojibake(input) {
  const s = String(input || "");
  if (!s) return s;
  let hasHigh = false;
  const bytes = new Uint8Array(s.length);
  for (let i = 0; i < s.length; i += 1) {
    const cp = s.charCodeAt(i);
    if (cp > 0xff) return s;
    if (cp >= 0x80) hasHigh = true;
    bytes[i] = cp;
  }
  if (!hasHigh) return s;
  try {
    const decoded = new TextDecoder("utf-8", { fatal: true }).decode(bytes);
    return decoded && decoded !== s ? decoded : s;
  } catch {
    return s;
  }
}

function filenameFromDisposition(disposition) {
  if (!disposition) return null;
  const parts = splitContentDisposition(disposition);
  if (parts.length <= 1) return null;

  let starValue = null;
  let plainValue = null;

  for (let i = 1; i < parts.length; i += 1) {
    const part = parts[i];
    const eq = part.indexOf("=");
    if (eq < 0) continue;
    const key = part.slice(0, eq).trim().toLowerCase();
    const rawVal = part.slice(eq + 1).trim();
    if (key === "filename*") {
      starValue = rawVal;
    } else if (key === "filename" && plainValue === null) {
      plainValue = rawVal;
    }
  }

  if (starValue !== null) {
    const decoded = sanitizeFilename(repairMojibake(decodeRfc5987(starValue)));
    if (decoded) return decoded;
  }
  if (plainValue !== null) {
    const unquoted = unquoteParamValue(plainValue);
    let decoded = repairMojibake(decodeRfc2047(unquoted));
    if (/%[0-9a-fA-F]{2}/.test(decoded)) {
      try {
        const pct = decodeURIComponent(decoded);
        if (pct !== decoded && (/[^\x00-\x7f]/.test(pct) || /%20|%28|%29/i.test(decoded))) {
          decoded = repairMojibake(pct);
        }
      } catch {
        // Leave as-is if not valid UTF-8 percent encoding; native side handles CP1254 fallback.
      }
    }
    const clean = sanitizeFilename(decoded);
    if (clean) return clean;
  }
  return null;
}

function rawFilenameFromUrl(url) {
  try {
    const path = new URL(url).pathname;
    const segments = path.split("/").filter(Boolean);
    const last = segments.pop();
    if (!last) return null;
    try {
      return sanitizeFilename(repairMojibake(decodeURIComponent(last)));
    } catch {
      return sanitizeFilename(repairMojibake(last));
    }
  } catch {
    return null;
  }
}

function filenameFromUrl(url) {
  return rawFilenameFromUrl(url) || "download.bin";
}

function extractExtension(nameOrUrl) {
  if (!nameOrUrl) return "";
  let candidate = String(nameOrUrl);
  if (/^[a-z][a-z0-9+.-]*:/i.test(candidate)) {
    candidate = rawFilenameFromUrl(candidate) || "";
  } else {
    candidate = candidate.split(/[?#]/)[0];
    candidate = sanitizeFilename(candidate) || "";
  }
  if (!candidate) return "";
  const dot = candidate.lastIndexOf(".");
  if (dot <= 0 || dot === candidate.length - 1) return "";
  const ext = candidate.slice(dot).toLowerCase();
  if (!/^\.[a-z0-9]{1,12}$/.test(ext)) return "";
  return ext;
}

function shouldCaptureHeaders(details, settings = {}) {
  if (!details || !details.url) return false;
  if (settings && settings.enabled === false) return false;
  if (String(details.method || "").toUpperCase() !== "GET") return false;
  if (!/^https?:/i.test(details.url)) return false;
  if (details.statusCode !== 200) return false;
  if (details.type !== "main_frame" && details.type !== "sub_frame") return false;

  if (details.incognito && !(settings && settings.allowIncognito)) return false;
  if (isSiteExcluded(details.url, settings && settings.excludedSites)) return false;

  const minSizeKb = Number(settings && settings.minSizeKb) || 0;
  if (minSizeKb > 0) {
    const sizeHeader = headerValue(details.responseHeaders, "content-length");
    if (sizeHeader) {
      const bytes = Number(sizeHeader);
      if (Number.isFinite(bytes) && bytes > 0 && bytes < minSizeKb * 1024) {
        return false;
      }
    }
  }

  const disposition = headerValue(details.responseHeaders, "content-disposition");
  if (/^\s*attachment\b/i.test(disposition)) return true;

  const type = headerValue(details.responseHeaders, "content-type").split(";")[0].trim().toLowerCase();
  if (!type) return false;
  if (DISPLAYABLE.has(type)) return false;

  if (GENERIC_MIMES.has(type)) {
    const filename = filenameFromDisposition(disposition) || rawFilenameFromUrl(details.url) || "";
    const ext = extractExtension(filename);
    return !ext || SCRIPT_EXTENSIONS.has(ext);
  }

  return type.startsWith("application/");
}

function normalizeTabUrlForClear(url) {
  if (!url) return "";
  try {
    const parsed = new URL(url);
    if (parsed.protocol !== "http:" && parsed.protocol !== "https:") return "";
    parsed.hash = "";
    return parsed.href;
  } catch {
    return "";
  }
}

class ClearTabFilter {
  constructor() {
    this.lastTabUrl = new Map();
  }

  shouldClear(tabId, rawUrl) {
    if (typeof tabId !== "number" || tabId < 0) return false;
    const normalized = normalizeTabUrlForClear(rawUrl);
    if (!normalized) return false;
    const prev = this.lastTabUrl.get(tabId);
    if (prev === normalized) return false;
    this.lastTabUrl.set(tabId, normalized);
    return true;
  }

  forget(tabId) {
    this.lastTabUrl.delete(tabId);
  }
}

function isPlaylistRequest(url, contentType = "") {
  const mime = String(contentType || "").split(";")[0].trim().toLowerCase();
  if (PLAYLIST_MIMES.has(mime)) return true;
  if (url && /\.m3u8(\?|#|$)/i.test(String(url))) return true;
  return false;
}

function isDashRequest(url, contentType = "") {
  const mime = String(contentType || "").split(";")[0].trim().toLowerCase();
  if (DASH_MIMES.has(mime)) return true;
  if (url && /\.mpd(\?|#|$)/i.test(String(url))) return true;
  return false;
}

function isSubtitleUrl(url, contentType = "") {
  const mime = String(contentType || "").split(";")[0].trim().toLowerCase();
  if (mime === "text/vtt" || mime === "application/x-subrip") return true;
  if (url && /\.(vtt|srt|ass|ssa)(\?|#|$)/i.test(String(url))) return true;
  return false;
}

function mediaKindFor(url, contentType = "") {
  if (isPlaylistRequest(url, contentType)) return "hls";
  if (isDashRequest(url, contentType)) return "dash";
  if (isSubtitleUrl(url, contentType)) return "subtitle";
  return "video";
}

function requestVerdict({ url, contentType = "", resourceType = "", method = "GET", statusCode = 200, contentRange = "" }) {
  if (!url || !/^https?:/i.test(url)) return false;
  if (String(method || "GET").toUpperCase() !== "GET") return false;
  if (typeof statusCode === "number" && (statusCode < 200 || statusCode >= 400)) return false;
  // Progressive MP4 players emit many 206 byte-range requests; ignore mid-file seeks.
  if (statusCode === 206 && contentRange && !/^\s*bytes\s+0-/i.test(String(contentRange))) {
    return false;
  }

  const mime = String(contentType || "").split(";")[0].trim().toLowerCase();
  if (mime.includes("iso.segment") || /\.(m4s|cmfv|cmfa)(\?|#|$)/i.test(url)) {
    return false;
  }
  if (isPlaylistRequest(url, mime) || isDashRequest(url, mime)) {
    return true;
  }
  if (resourceType === "media") {
    return !mime.startsWith("audio/");
  }
  if (mime.startsWith("video/")) {
    return true;
  }
  return false;
}

function qualityLabelFromUrl(url) {
  const s = String(url || "");
  const p = s.match(/(?:^|[^0-9])(2160|1440|1080|720|576|480|360|240|144)p(?![0-9])/i);
  if (p) return `${p[1]}p`;
  const r = s.match(/(?:^|[^0-9])(\d{3,4})x(\d{3,4})(?![0-9])/);
  if (r) return `${r[2]}p`;
  if (/\b4k\b/i.test(s)) return "2160p";
  return "";
}

const VIDEO_EXTS = new Set([".mp4", ".mkv", ".webm", ".mov", ".avi", ".flv", ".wmv", ".m4v", ".ts", ".m3u8", ".mpd"]);
const AUDIO_EXTS = new Set([".mp3", ".flac", ".wav", ".m4a", ".aac", ".ogg", ".opus", ".wma"]);
const ARCHIVE_EXTS = new Set([".zip", ".rar", ".7z", ".tar", ".gz", ".tgz", ".bz2", ".xz", ".iso", ".exe", ".msi", ".dmg", ".apk", ".deb", ".rpm"]);
const DOC_EXTS = new Set([".pdf", ".doc", ".docx", ".xls", ".xlsx", ".ppt", ".pptx", ".epub", ".txt", ".csv", ".rtf", ".srt", ".vtt"]);
const IMAGE_EXTS = new Set([".png", ".jpg", ".jpeg", ".webp", ".gif", ".avif", ".bmp", ".svg", ".tiff", ".heic", ".jxl"]);

function classifyLinkCategory(url, filename = "") {
  const ext = extractExtension(filename) || extractExtension(url);
  if (VIDEO_EXTS.has(ext)) return "video";
  if (AUDIO_EXTS.has(ext)) return "audio";
  if (ARCHIVE_EXTS.has(ext)) return "archive";
  if (DOC_EXTS.has(ext)) return "document";
  if (IMAGE_EXTS.has(ext)) return "image";
  return "other";
}

function isLikelyDownloadUrl(url, source = "", filename = "") {
  const cat = classifyLinkCategory(url, filename);
  if (cat === "video" || cat === "audio" || cat === "archive" || cat === "document") return true;
  const src = String(source || "").toLowerCase();
  if (src === "video" || src === "audio" || src === "data-download") return true;
  if (/[?&](download|attachment|file)=/i.test(String(url || ""))) return true;
  return false;
}

function isValidM3u8Body(body, maxBytes = 256 * 1024) {
  if (typeof body !== "string") return false;
  const trimmed = body.trimStart();
  if (!trimmed.startsWith("#EXTM3U")) return false;
  return new TextEncoder().encode(body).byteLength <= maxBytes;
}

function parseSrcset(srcset) {
  if (!srcset || typeof srcset !== "string") return [];
  const results = [];
  const input = srcset;
  let i = 0;
  const len = input.length;

  while (i < len) {
    while (i < len && (input[i] === "," || /\s/.test(input[i]))) i += 1;
    if (i >= len) break;

    let url = "";
    while (i < len && !/\s/.test(input[i])) {
      url += input[i];
      i += 1;
    }

    if (url.startsWith("data:")) {
      if (url.endsWith(",")) {
        let rest = "";
        while (i < len && !/\s/.test(input[i])) {
          rest += input[i];
          i += 1;
        }
        url += rest;
      }
      // Trim trailing descriptor-less comma.
      const descriptorStart = i;
      while (i < len && /\s/.test(input[i])) i += 1;
      if (i < len && input[i] !== ",") {
        while (i < len && input[i] !== ",") i += 1;
      } else {
        i = descriptorStart;
      }
      if (url.endsWith(",")) url = url.slice(0, -1);
      if (url) results.push(url);
      continue;
    }

    // Consume trailing commas only when no descriptor follows.
    while (i < len && /\s/.test(input[i])) i += 1;

    if (url.endsWith(",") && (i >= len || input[i] === "," || !/^\d+(\.\d+)?[wx]$/i.test(peekToken(input, i)))) {
      url = url.replace(/,+$/, "");
      if (url) results.push(url);
      continue;
    }

    if (i < len && input[i] !== ",") {
      const token = peekToken(input, i);
      if (/^\d+(\.\d+)?[wx]$/i.test(token)) {
        while (i < len && input[i] !== ",") i += 1;
      }
    }

    url = url.replace(/,+$/, "");
    if (url) results.push(url);
  }

  return results;
}

function peekToken(str, start) {
  let i = start;
  while (i < str.length && !/[\s,]/.test(str[i])) i += 1;
  return str.slice(start, i);
}

// --- src/background/api.js ---
const api = globalThis.browser ?? globalThis.chrome;
const IS_FIREFOX = "chromium" === "firefox";
const IS_CHROMIUM = "chromium" === "chromium";

// --- src/background/bypass.js ---
function normalizeClickUrl(url) {
  if (!url || typeof url !== "string") return "";
  try {
    const parsed = new URL(url);
    parsed.hash = "";
    return parsed.href;
  } catch {
    return url.trim();
  }
}

class BypassTracker {
  constructor({
    urlWindowMs = BYPASS_URL_WINDOW_MS,
    generalWindowMs = BYPASS_GENERAL_WINDOW_MS,
    maxEntries = BYPASS_MAX_ENTRIES,
  } = {}) {
    this.urlWindowMs = urlWindowMs;
    this.generalWindowMs = generalWindowMs;
    this.maxEntries = maxEntries;
    this.events = [];
  }

  prune(now = Date.now()) {
    const cutoff = now - this.urlWindowMs;
    while (this.events.length > 0 && this.events[0].at < cutoff) {
      this.events.shift();
    }
    while (this.events.length > this.maxEntries) {
      this.events.shift();
    }
  }

  record(evt) {
    if (!evt || typeof evt !== "object") return;
    const at = typeof evt.at === "number" ? evt.at : Date.now();
    this.events.push({
      url: evt.url ? String(evt.url) : "",
      normUrl: normalizeClickUrl(evt.url),
      tabId: typeof evt.tabId === "number" ? evt.tabId : -1,
      altKey: Boolean(evt.altKey),
      shiftKey: Boolean(evt.shiftKey),
      ctrlKey: Boolean(evt.ctrlKey),
      metaKey: Boolean(evt.metaKey),
      button: typeof evt.button === "number" ? evt.button : 0,
      at,
    });
    this.prune(at);
  }

  findMatch(url, now = Date.now(), tabId = -1) {
    this.prune(now);
    const norm = normalizeClickUrl(url);
    const tabMatches = (entry) => tabId < 0 || entry.tabId < 0 || entry.tabId === tabId;
    if (norm) {
      for (let i = this.events.length - 1; i >= 0; i -= 1) {
        const entry = this.events[i];
        if (tabMatches(entry) && entry.normUrl && entry.normUrl === norm && now - entry.at <= this.urlWindowMs) {
          return entry;
        }
      }
    }
    for (let i = this.events.length - 1; i >= 0; i -= 1) {
      const entry = this.events[i];
      if (tabMatches(entry) && now - entry.at <= this.generalWindowMs) {
        return entry;
      }
    }
    return null;
  }

  shouldBypass(url, now = Date.now(), tabId = -1) {
    const match = this.findMatch(url, now, tabId);
    return Boolean(match && match.altKey);
  }

  shouldAllowCapture(url, { holdToCapture = false, now = Date.now(), tabId = -1 } = {}) {
    if (!holdToCapture) {
      return !this.shouldBypass(url, now, tabId);
    }
    const match = this.findMatch(url, now, tabId);
    return Boolean(match && match.altKey);
  }
}

// --- src/shared/cookies.js ---
const SHARED_HOSTING_SUFFIXES = new Set([
  "github.io",
  "gitlab.io",
  "pages.dev",
  "netlify.app",
  "vercel.app",
  "web.app",
  "firebaseapp.com",
  "appspot.com",
  "amazonaws.com",
  "s3.amazonaws.com",
  "cloudfront.net",
  "azurewebsites.net",
  "blob.core.windows.net",
  "herokuapp.com",
  "glitch.me",
  "replit.app",
  "r2.dev",
  "workers.dev",
  "b-cdn.net",
  "blogspot.com",
  "wordpress.com",
  "tumblr.com",
  "notion.site",
  "myshopify.com",
  "googleusercontent.com",
]);

const MULTI_PART_TLDS = new Set([
  "co.uk",
  "org.uk",
  "ac.uk",
  "gov.uk",
  "com.tr",
  "net.tr",
  "org.tr",
  "gov.tr",
  "edu.tr",
  "gen.tr",
  "bel.tr",
  "com.au",
  "net.au",
  "org.au",
  "co.jp",
  "ne.jp",
  "or.jp",
  "com.br",
  "net.br",
  "org.br",
  "co.nz",
  "co.in",
  "net.in",
  "org.in",
  "com.mx",
  "com.ar",
  "com.cn",
  "net.cn",
  "org.cn",
  "com.tw",
  "com.hk",
  "com.sg",
  "co.kr",
  "co.za",
  "co.id",
  "com.my",
  "com.ph",
  "com.vn",
  "com.pl",
  "com.ua",
  "co.il",
  "com.eg",
  "com.sa",
  "com.ae",
  "eu.org",
  "uk.com",
]);

function parseUrlSafe(value) {
  if (!value || typeof value !== "string") return null;
  try {
    return /^https?:\/\//i.test(value) ? new URL(value) : new URL("https://" + value);
  } catch {
    return null;
  }
}

function isIpLiteral(hostname) {
  if (/^\d{1,3}(\.\d{1,3}){3}$/.test(hostname)) return true;
  if (hostname.startsWith("[") && hostname.endsWith("]")) return true;
  return false;
}

function getRegistrableSite(urlOrHost) {
  const parsed = parseUrlSafe(urlOrHost);
  if (!parsed) return "";
  const host = parsed.hostname.toLowerCase().replace(/\.+$/, "");
  if (!host) return "";
  if (host === "localhost" || isIpLiteral(host)) return host;

  const labels = host.split(".");
  if (labels.length <= 2) return host;

  const lastTwo = labels.slice(-2).join(".");
  const lastThree = labels.slice(-3).join(".");

  if (SHARED_HOSTING_SUFFIXES.has(lastThree)) {
    return labels.length >= 4 ? labels.slice(-4).join(".") : host;
  }
  if (SHARED_HOSTING_SUFFIXES.has(lastTwo)) {
    return lastThree;
  }
  if (MULTI_PART_TLDS.has(lastTwo)) {
    return lastThree;
  }
  return lastTwo;
}

function isSameSite(urlA, urlB) {
  const a = parseUrlSafe(urlA);
  const b = parseUrlSafe(urlB);
  if (!a || !b) return false;
  const bothHaveScheme = /^https?:\/\//i.test(urlA) && /^https?:\/\//i.test(urlB);
  if (bothHaveScheme && a.protocol !== b.protocol) return false;
  const siteA = getRegistrableSite(a.href);
  const siteB = getRegistrableSite(b.href);
  return Boolean(siteA && siteB && siteA === siteB);
}

function sortCookiesRfc6265(cookies) {
  if (!Array.isArray(cookies)) return [];
  return cookies
    .map((cookie, index) => ({ cookie, index }))
    .filter(({ cookie }) => cookie && typeof cookie.name === "string" && cookie.name.length > 0)
    .sort((a, b) => {
      const pathLenA = String(a.cookie.path || "/").length;
      const pathLenB = String(b.cookie.path || "/").length;
      if (pathLenB !== pathLenA) return pathLenB - pathLenA;
      const createdA = Number(a.cookie.creationDate ?? a.cookie.creationTime ?? 0);
      const createdB = Number(b.cookie.creationDate ?? b.cookie.creationTime ?? 0);
      if (createdA && createdB && createdA !== createdB) return createdA - createdB;
      return a.index - b.index;
    })
    .map(({ cookie }) => cookie);
}

function buildCookieHeader(cookies) {
  const sorted = sortCookiesRfc6265(cookies);
  return sorted.map((cookie) => `${cookie.name}=${cookie.value ?? ""}`).join("; ");
}

function parseCookieHeader(header) {
  if (!header || typeof header !== "string") return [];
  const pairs = [];
  for (const part of header.split(";")) {
    const trimmed = part.trim();
    if (!trimmed) continue;
    const eq = trimmed.indexOf("=");
    if (eq <= 0) continue;
    const name = trimmed.slice(0, eq).trim();
    const value = trimmed.slice(eq + 1);
    if (!name) continue;
    pairs.push({ name, value });
  }
  return pairs;
}

function mergeCookieHeaders(sentHeader, storeCookies) {
  const sentPairs = parseCookieHeader(sentHeader);
  const seen = new Set();
  const out = [];

  for (const pair of sentPairs) {
    if (!seen.has(pair.name)) {
      seen.add(pair.name);
    }
    out.push(`${pair.name}=${pair.value}`);
  }

  const extra = Array.isArray(storeCookies)
    ? sortCookiesRfc6265(storeCookies)
    : parseCookieHeader(storeCookies);

  for (const cookie of extra) {
    if (!cookie || !cookie.name || seen.has(cookie.name)) continue;
    seen.add(cookie.name);
    out.push(`${cookie.name}=${cookie.value ?? ""}`);
  }

  return out.join("; ");
}

function pickCookieStoreId(itemOrTab, stores) {
  const incognito = Boolean(itemOrTab && itemOrTab.incognito);
  const requestedId = itemOrTab && itemOrTab.cookieStoreId ? String(itemOrTab.cookieStoreId) : null;
  const hasStores = Array.isArray(stores) && stores.length > 0;

  if (incognito) {
    if (hasStores) {
      if (requestedId) {
        const match = stores.find((s) => s && String(s.id) === requestedId && s.incognito === true);
        if (match) return String(match.id);
      }
      const privateStore = stores.find((s) => s && s.incognito === true);
      if (privateStore) return String(privateStore.id);
      const knownPrivate = stores.find((s) => s && (s.id === "firefox-private" || s.id === "1"));
      if (knownPrivate) return String(knownPrivate.id);
      return null;
    }
    if (requestedId === "firefox-private" || requestedId === "1") {
      return requestedId;
    }
    return null;
  }

  if (hasStores) {
    if (requestedId) {
      const match = stores.find((s) => s && String(s.id) === requestedId && s.incognito !== true);
      if (match) return String(match.id);
    }
    const normalStore = stores.find((s) => s && s.incognito !== true);
    return normalStore ? String(normalStore.id) : null;
  }

  return requestedId || null;
}

function storeCookiesToAdd(storeCookies, { sentHeader = "", initiatorUrl = "", targetUrl = "" } = {}) {
  if (!Array.isArray(storeCookies) || storeCookies.length === 0) return [];
  const sentNames = new Set(parseCookieHeader(sentHeader).map((p) => p.name));
  const crossSite = Boolean(initiatorUrl && targetUrl && !isSameSite(initiatorUrl, targetUrl));

  return sortCookiesRfc6265(storeCookies).filter((cookie) => {
    if (!cookie || !cookie.name) return false;
    if (sentNames.has(cookie.name)) return false;
    if (crossSite && String(cookie.sameSite || "").toLowerCase() === "strict") {
      return false;
    }
    return true;
  });
}

// --- src/background/downloads.js ---
class PendingTracker {
  constructor({ ttlMs = PENDING_DEDUP_TTL_MS, maxEntries = PENDING_DEDUP_MAX_ENTRIES } = {}) {
    this.ttlMs = ttlMs;
    this.maxEntries = maxEntries;
    this.entries = new Map();
  }

  sweep(now = Date.now()) {
    for (const [key, entry] of this.entries) {
      if (now - entry.at > this.ttlMs) {
        this.entries.delete(key);
      }
    }
    while (this.entries.size > this.maxEntries) {
      const oldest = this.entries.keys().next().value;
      this.entries.delete(oldest);
    }
  }

  claim(url, now = Date.now()) {
    if (!url) return false;
    this.sweep(now);
    const existing = this.entries.get(url);
    if (existing && now - existing.at <= this.ttlMs) {
      return false;
    }
    this.entries.set(url, { status: "pending", at: now });
    return true;
  }

  markAccepted(url, now = Date.now()) {
    if (!url) return;
    this.entries.set(url, { status: "accepted", at: now });
  }

  release(url) {
    if (!url) return;
    const existing = this.entries.get(url);
    if (existing && existing.status === "pending") {
      this.entries.delete(url);
    }
  }

  hasAccepted(url, now = Date.now()) {
    if (!url) return false;
    const existing = this.entries.get(url);
    if (!existing) return false;
    if (now - existing.at > this.ttlMs) {
      this.entries.delete(url);
      return false;
    }
    return existing.status === "accepted";
  }

  hasAny(url, now = Date.now()) {
    if (!url) return false;
    const existing = this.entries.get(url);
    if (!existing) return false;
    if (now - existing.at > this.ttlMs) {
      this.entries.delete(url);
      return false;
    }
    return true;
  }
}

async function dropBrowserCopy(downloadsApi, itemId, knownState = null) {
  if (!downloadsApi || itemId == null) return { cancelled: false, removedFile: false, erased: false };
  let cancelled = false;
  let removedFile = false;
  let erased = false;
  let needsRemoveCheck = knownState === "complete";

  try {
    await downloadsApi.cancel(itemId);
    cancelled = true;
  } catch (err) {
    const msg = err && err.message ? String(err.message) : String(err || "");
    if (/already complete|complete|cannot cancel/i.test(msg)) {
      needsRemoveCheck = true;
    }
  }

  if (needsRemoveCheck) {
    try {
      const results = typeof downloadsApi.search === "function"
        ? await downloadsApi.search({ id: itemId })
        : [];
      const found = Array.isArray(results) && results.length > 0 ? results[0] : null;
      if (!found || found.state === "complete" || found.exists !== false) {
        if (typeof downloadsApi.removeFile === "function") {
          await downloadsApi.removeFile(itemId);
          removedFile = true;
        }
      }
    } catch {
      // File may already be deleted or moved.
    }
  }

  try {
    if (typeof downloadsApi.erase === "function") {
      await downloadsApi.erase({ id: itemId });
      erased = true;
    }
  } catch {
    // Download entry may already be erased.
  }

  return { cancelled, removedFile, erased };
}

function buildPartitionKey(initiatorUrl) {
  if (!initiatorUrl) return null;
  try {
    const parsed = new URL(initiatorUrl);
    if (parsed.protocol !== "http:" && parsed.protocol !== "https:") return null;
    const site = getRegistrableSite(parsed.href);
    return { topLevelSite: site ? `${parsed.protocol}//${site}` : parsed.origin };
  } catch {
    return null;
  }
}

async function readStoreCookies(cookiesApi, url, { storeId, partitionKey, initiatorUrl = "" }) {
  if (!cookiesApi || typeof cookiesApi.getAll !== "function" || !url) return [];
  const baseQuery = { url };
  if (storeId) baseQuery.storeId = storeId;

  const attempt = async (query) => {
    const list = await cookiesApi.getAll(query);
    return Array.isArray(list) ? list : [];
  };

  if (partitionKey) {
    try {
      const partitioned = await attempt({ ...baseQuery, partitionKey });
      if (partitioned.length > 0) {
        const unpartitioned = await attempt(baseQuery).catch(() => []);
        return [...partitioned, ...unpartitioned];
      }
    } catch {
      // Browser may not support partitionKey on getAll.
    }
  }

  try {
    return await attempt(baseQuery);
  } catch {
    // Firefox First-Party Isolation requires firstPartyDomain; scope to initiator registrable site first.
    const fpd = initiatorUrl ? getRegistrableSite(initiatorUrl) : null;
    if (fpd) {
      try {
        return await attempt({ ...baseQuery, firstPartyDomain: fpd });
      } catch {
        // Fall through only if browser rejects scoped domain.
      }
    }
    try {
      return await attempt({ ...baseQuery, firstPartyDomain: null });
    } catch {
      return [];
    }
  }
}

async function gatherCookiesForDownload({
  cookiesApi,
  url,
  finalUrl = "",
  initiatorUrl = "",
  sentHeader = "",
  incognito = false,
  cookieStoreId = null,
}) {
  const effectiveUrl = finalUrl || url;
  if (!effectiveUrl || isAccountLockUrl(effectiveUrl) || isAccountLockUrl(url)) {
    return { cookies: "", finalUrlCookies: "" };
  }

  let stores = null;
  if (cookiesApi && typeof cookiesApi.getAllCookieStores === "function") {
    try {
      stores = await cookiesApi.getAllCookieStores();
    } catch {
      stores = null;
    }
  }

  const storeId = pickCookieStoreId({ incognito, cookieStoreId }, stores);
  if (incognito && !storeId) {
    return { cookies: "", finalUrlCookies: "" };
  }

  const partitionKey = buildPartitionKey(initiatorUrl);
  const primaryStore = await readStoreCookies(cookiesApi, url, { storeId, partitionKey, initiatorUrl });
  const primaryFiltered = storeCookiesToAdd(primaryStore, {
    sentHeader,
    initiatorUrl,
    targetUrl: url,
  });
  const cookies = mergeCookieHeaders(sentHeader, primaryFiltered);

  let finalUrlCookies = "";
  if (finalUrl && finalUrl !== url) {
    if (!isAccountLockUrl(finalUrl)) {
      let originA = "";
      let originB = "";
      try {
        originA = new URL(url).origin;
        originB = new URL(finalUrl).origin;
      } catch {
        originA = "";
        originB = "";
      }
      if (originA && originB && originA !== originB) {
        const finalStore = await readStoreCookies(cookiesApi, finalUrl, { storeId, partitionKey, initiatorUrl: initiatorUrl || url });
        const finalFiltered = storeCookiesToAdd(finalStore, {
          sentHeader: "",
          initiatorUrl: initiatorUrl || url,
          targetUrl: finalUrl,
        });
        finalUrlCookies = mergeCookieHeaders("", finalFiltered);
      }
    }
  }

  return { cookies, finalUrlCookies };
}

function chunkBatchItems(items, maxBytes = MAX_BATCH_CHUNK_BYTES) {
  if (!Array.isArray(items) || items.length === 0) return [];
  const encoder = new TextEncoder();
  const overhead = encoder.encode(JSON.stringify({
    type: "captureBatch",
    requestId: "batch-000000-000000",
    items: [],
  })).byteLength;

  const chunks = [];
  let current = [];
  let currentBytes = overhead;

  for (const item of items) {
    const serializedBytes = encoder.encode(JSON.stringify(item)).byteLength + 1;
    if (serializedBytes + overhead > maxBytes) {
      continue;
    }
    if (current.length > 0 && currentBytes + serializedBytes > maxBytes) {
      chunks.push(current);
      current = [];
      currentBytes = overhead;
    }
    current.push(item);
    currentBytes += serializedBytes;
  }

  if (current.length > 0) {
    chunks.push(current);
  }
  return chunks;
}

// --- src/background/media-sniffer.js ---
const SESSION_MEDIA_KEY = "mdmSessionTabMedia";

function utf8ByteLen(text) {
  return new TextEncoder().encode(String(text || "")).byteLength;
}

function parseHlsBestQuality(body) {
  if (!body || typeof body !== "string") return "";
  let bestHeight = 0;
  const lines = body.split(/\r?\n/);
  for (const line of lines) {
    if (!line.startsWith("#EXT-X-STREAM-INF:")) continue;
    const m = line.match(/RESOLUTION=\d+x(\d+)/i);
    if (m) {
      const h = Number(m[1]);
      if (Number.isFinite(h) && h > bestHeight) bestHeight = h;
    }
  }
  return bestHeight > 0 ? `${bestHeight}p` : "";
}

class PlaylistCache {
  constructor({
    maxEntries = PLAYLIST_CACHE_MAX_ENTRIES,
    maxBytes = PLAYLIST_CACHE_MAX_BYTES,
    maxSingleBytes = MAX_PLAYLIST_BYTES,
  } = {}) {
    this.maxEntries = maxEntries;
    this.maxBytes = maxBytes;
    this.maxSingleBytes = maxSingleBytes;
    this.entries = new Map();
    this.totalBytes = 0;
  }

  static makeKey(tabId, url) {
    return `${tabId}\0${url}`;
  }

  get(tabId, url) {
    const key = PlaylistCache.makeKey(tabId, url);
    const entry = this.entries.get(key);
    if (!entry) return null;
    this.entries.delete(key);
    this.entries.set(key, entry);
    return entry.body;
  }

  set(tabId, url, body) {
    if (typeof tabId !== "number" || tabId < 0 || !url) return false;
    if (!isValidM3u8Body(body, this.maxSingleBytes)) return false;
    const size = utf8ByteLen(body);
    if (size > this.maxSingleBytes || size > this.maxBytes) return false;

    const key = PlaylistCache.makeKey(tabId, url);
    const prev = this.entries.get(key);
    if (prev) {
      this.totalBytes -= prev.size;
      this.entries.delete(key);
    }

    this.entries.set(key, { tabId, url, body, size });
    this.totalBytes += size;

    while (this.entries.size > this.maxEntries || this.totalBytes > this.maxBytes) {
      const oldestKey = this.entries.keys().next().value;
      const oldest = this.entries.get(oldestKey);
      this.entries.delete(oldestKey);
      if (oldest) this.totalBytes -= oldest.size;
    }
    return true;
  }

  clearTab(tabId) {
    for (const [key, entry] of this.entries) {
      if (entry.tabId === tabId) {
        this.totalBytes -= entry.size;
        this.entries.delete(key);
      }
    }
  }
}

class MediaSniffer {
  constructor({ holdMs = PLAYLIST_HOLD_MS, sessionStorage = null, onChange = null } = {}) {
    this.holdMs = holdMs;
    this.sessionStorage = sessionStorage;
    this.onChange = typeof onChange === "function" ? onChange : null;
    this.clearTabFilter = new ClearTabFilter();
    this.playlists = new PlaylistCache();
    this.tabs = new Map();
    this.heldTimers = new Map();
    this.persistTimer = null;
  }

  notifyChange(tabId) {
    if (this.onChange) {
      try {
        this.onChange(tabId, this.getTabMediaCount(tabId));
      } catch {
        // Ignore badge listener error.
      }
    }
    this.schedulePersist();
  }

  getTabMediaCount(tabId) {
    const bucket = this.tabs.get(tabId);
    return bucket ? bucket.media.size : 0;
  }

  schedulePersist() {
    if (!this.sessionStorage || typeof this.sessionStorage.set !== "function") return;
    if (this.persistTimer) return;
    this.persistTimer = setTimeout(() => {
      this.persistTimer = null;
      this.persistToSession().catch(() => {});
    }, 300);
  }

  async persistToSession() {
    if (!this.sessionStorage || typeof this.sessionStorage.set !== "function") return;
    const serialized = {};
    for (const [tabId, bucket] of this.tabs) {
      if (bucket.incognito || bucket.media.size === 0) continue;
      serialized[String(tabId)] = Array.from(bucket.media.values()).slice(-50).map((m) => ({
        url: m.url,
        filename: m.filename,
        mediaKind: m.mediaKind,
        contentType: m.contentType,
        fileSize: m.fileSize || null,
        qualityLabel: m.qualityLabel || "",
        hasManifest: Boolean(m.hasManifest),
        referrer: m.referrer || "",
        detectedAt: m.detectedAt,
        updatedAt: m.updatedAt,
      }));
    }
    try {
      await this.sessionStorage.set({ [SESSION_MEDIA_KEY]: serialized });
    } catch {
      // Session storage may be unavailable on older browsers.
    }
  }

  async hydrateFromSession() {
    if (!this.sessionStorage || typeof this.sessionStorage.get !== "function") return;
    try {
      const stored = await this.sessionStorage.get(SESSION_MEDIA_KEY);
      const data = stored && stored[SESSION_MEDIA_KEY];
      if (!data || typeof data !== "object") return;
      for (const [tabKey, list] of Object.entries(data)) {
        const tabId = Number(tabKey);
        if (!Number.isInteger(tabId) || tabId < 0 || !Array.isArray(list)) continue;
        const bucket = this.ensureTab(tabId);
        for (const item of list) {
          if (!item || typeof item.url !== "string" || bucket.media.has(item.url)) continue;
          bucket.media.set(item.url, {
            url: item.url,
            filename: item.filename || rawFilenameFromUrl(item.url) || "video.mp4",
            mediaKind: item.mediaKind || "video",
            contentType: item.contentType || "",
            fileSize: item.fileSize || null,
            qualityLabel: item.qualityLabel || qualityLabelFromUrl(item.url),
            hasManifest: Boolean(item.hasManifest),
            manifestBody: null,
            referrer: item.referrer || "",
            detectedAt: item.detectedAt || Date.now(),
            updatedAt: item.updatedAt || Date.now(),
          });
        }
      }
    } catch {
      // Ignore hydration errors.
    }
  }

  ensureTab(tabId, incognito = false) {
    let bucket = this.tabs.get(tabId);
    if (!bucket) {
      bucket = {
        media: new Map(),
        subtitles: new Map(),
        subtitleBytes: 0,
        incognito: Boolean(incognito),
      };
      this.tabs.set(tabId, bucket);
    } else if (incognito) {
      bucket.incognito = true;
    }
    return bucket;
  }

  onNavigation(tabId, url) {
    if (!this.clearTabFilter.shouldClear(tabId, url)) return false;
    this.clearTab(tabId);
    return true;
  }

  clearMedia(tabId) {
    const bucket = this.tabs.get(tabId);
    if (bucket) {
      bucket.media.clear();
    }
    this.playlists.clearTab(tabId);
    for (const [key, held] of this.heldTimers) {
      if (key.startsWith(`${tabId}\0`)) {
        clearTimeout(held.timer);
        this.heldTimers.delete(key);
      }
    }
    this.notifyChange(tabId);
  }

  clearTab(tabId) {
    this.tabs.delete(tabId);
    this.playlists.clearTab(tabId);
    for (const [key, held] of this.heldTimers) {
      if (key.startsWith(`${tabId}\0`)) {
        clearTimeout(held.timer);
        this.heldTimers.delete(key);
      }
    }
    this.notifyChange(tabId);
  }

  forgetTab(tabId) {
    this.clearTab(tabId);
    this.clearTabFilter.forget(tabId);
  }

  recordPlaylistBody(tabId, url, body, { requireObserved = false } = {}) {
    const key = PlaylistCache.makeKey(tabId, url);
    const held = this.heldTimers.get(key);
    const bucketExisting = this.tabs.get(tabId)?.media.get(url);
    if (requireObserved && !held && !bucketExisting) {
      // Reject forged MAIN-world mdm-hls-body events for URLs never seen by webRequest.
      return false;
    }
    if (requireObserved && this.playlists.get(tabId, url)) {
      // Never overwrite an already-captured playlist body from an untrusted MAIN-world event.
      return false;
    }
    if (!this.playlists.set(tabId, url, body)) return false;
    let heldMeta = null;
    if (held) {
      clearTimeout(held.timer);
      heldMeta = held.entry || null;
      this.heldTimers.delete(key);
    }
    const quality = parseHlsBestQuality(body) || (heldMeta && heldMeta.qualityLabel) || qualityLabelFromUrl(url);
    const bucket = this.ensureTab(tabId);
    const existing = bucket.media.get(url);
    if (existing) {
      existing.hasManifest = true;
      if (quality) existing.qualityLabel = quality;
      if (!existing.referrer && heldMeta && heldMeta.referrer) existing.referrer = heldMeta.referrer;
      if (!existing.fileSize && heldMeta && heldMeta.fileSize) existing.fileSize = heldMeta.fileSize;
      existing.updatedAt = Date.now();
    } else {
      bucket.media.set(url, {
        url,
        filename: (heldMeta && heldMeta.filename) || rawFilenameFromUrl(url) || "playlist.m3u8",
        mediaKind: "hls",
        contentType: (heldMeta && heldMeta.contentType) || "application/vnd.apple.mpegurl",
        fileSize: (heldMeta && heldMeta.fileSize) || null,
        qualityLabel: quality,
        hasManifest: true,
        manifestBody: null,
        referrer: (heldMeta && heldMeta.referrer) || "",
        detectedAt: (heldMeta && heldMeta.detectedAt) || Date.now(),
        updatedAt: Date.now(),
      });
      if (bucket.media.size > 100) {
        const oldest = bucket.media.keys().next().value;
        bucket.media.delete(oldest);
      }
    }
    this.notifyChange(tabId);
    return true;
  }

  recordPageVideo(tabId, { url, title = "", site = "video", incognito = false } = {}) {
    if (typeof tabId !== "number" || tabId < 0 || !url) return false;
    const bucket = this.ensureTab(tabId, Boolean(incognito));
    const safeTitle = String(title || site || "video").replace(/[<>:"/\\|?*\u0000-\u001f]/g, "_").trim().slice(0, 140) || "video";
    const filename = safeTitle.toLowerCase().endsWith(".mp4") ? safeTitle : `${safeTitle}.mp4`;
    const prev = bucket.media.get(url);
    const now = Date.now();
    if (prev) {
      prev.filename = filename;
      prev.qualityLabel = site.toUpperCase();
      prev.updatedAt = now;
      return true;
    }
    bucket.media.set(url, {
      url,
      filename,
      mediaKind: "ytdlp",
      contentType: "text/html",
      fileSize: null,
      qualityLabel: site.toUpperCase(),
      hasManifest: false,
      manifestBody: null,
      referrer: url,
      detectedAt: now,
      updatedAt: now,
    });
    if (bucket.media.size > 100) {
      const oldest = bucket.media.keys().next().value;
      bucket.media.delete(oldest);
    }
    this.notifyChange(tabId);
    return true;
  }

  recordSubtitle(tabId, track) {
    if (typeof tabId !== "number" || tabId < 0 || !track) return false;
    const bucket = this.ensureTab(tabId);
    const vtt = typeof track.vtt === "string" ? track.vtt : null;
    let url = null;
    if (typeof track.url === "string" && track.url.trim()) {
      const candidate = track.url.trim().slice(0, 2048);
      try {
        const parsed = new URL(candidate);
        if (parsed.protocol === "http:" || parsed.protocol === "https:") {
          url = parsed.href;
        }
      } catch {
        return false;
      }
    }
    if (!vtt && !url) return false;

    const label = String(track.label || track.lang || "Subtitle").slice(0, 256);
    const lang = String(track.lang || "").slice(0, 32);
    const bytes = utf8ByteLen(vtt || "") + utf8ByteLen(label) + utf8ByteLen(lang) + utf8ByteLen(url || "");
    const key = url || `${lang}|${label}|${vtt ? vtt.slice(0, 64) : ""}`;
    const existing = bucket.subtitles.get(key);

    if (!existing && bucket.subtitles.size >= MAX_TRACKS_PER_TAB) return false;
    const delta = existing ? bytes - existing.bytes : bytes;
    if (bucket.subtitleBytes + delta > MAX_SUBTITLE_BYTES_PER_TAB) return false;

    bucket.subtitleBytes += delta;
    bucket.subtitles.set(key, {
      label,
      lang,
      url,
      vtt,
      bytes,
    });
    return true;
  }

  observeResponse(details, { holdForBody = false } = {}) {
    if (!details || typeof details.tabId !== "number" || details.tabId < 0) return false;
    const contentType = headerValue(details.responseHeaders, "content-type");
    const sizeHeader = headerValue(details.responseHeaders, "content-length");
    const contentRange = headerValue(details.responseHeaders, "content-range");
    const fileSize = sizeHeader ? Number(sizeHeader) : null;

    if (isSubtitleUrl(details.url, contentType)) {
      this.recordSubtitle(details.tabId, {
        label: rawFilenameFromUrl(details.url) || "Subtitle",
        lang: "",
        url: details.url,
        vtt: null,
      });
      return true;
    }

    if (!requestVerdict({
      url: details.url,
      contentType,
      resourceType: details.type,
      method: details.method,
      statusCode: details.statusCode,
      contentRange,
    })) {
      return false;
    }

    const kind = mediaKindFor(details.url, contentType);
    const cachedBody = kind === "hls" ? this.playlists.get(details.tabId, details.url) : null;
    const entry = {
      url: details.url,
      filename: rawFilenameFromUrl(details.url) || (kind === "hls" ? "playlist.m3u8" : kind === "dash" ? "manifest.mpd" : "video.mp4"),
      mediaKind: kind,
      contentType: contentType.split(";")[0].trim().toLowerCase(),
      fileSize: Number.isFinite(fileSize) && fileSize > 0 ? fileSize : null,
      qualityLabel: parseHlsBestQuality(cachedBody) || qualityLabelFromUrl(details.url),
      hasManifest: Boolean(cachedBody),
      manifestBody: cachedBody || null,
      referrer: details.originUrl || details.documentUrl || details.initiator || "",
      detectedAt: Date.now(),
      updatedAt: Date.now(),
    };

    const commit = () => {
      const bucket = this.ensureTab(details.tabId, Boolean(details.incognito));
      const prev = bucket.media.get(details.url);
      if (prev) {
        if (prev.hasManifest && !entry.hasManifest) {
          entry.hasManifest = true;
        }
        if (!entry.referrer && prev.referrer) entry.referrer = prev.referrer;
        if (!entry.fileSize && prev.fileSize) entry.fileSize = prev.fileSize;
        if (!entry.qualityLabel && prev.qualityLabel) entry.qualityLabel = prev.qualityLabel;
      }
      bucket.media.set(details.url, entry);
      if (bucket.media.size > 100) {
        const oldest = bucket.media.keys().next().value;
        bucket.media.delete(oldest);
      }
      this.notifyChange(details.tabId);
    };

    if (holdForBody && kind === "hls" && !cachedBody) {
      const key = PlaylistCache.makeKey(details.tabId, details.url);
      if (!this.heldTimers.has(key)) {
        const timer = setTimeout(() => {
          this.heldTimers.delete(key);
          commit();
        }, this.holdMs);
        this.heldTimers.set(key, { timer, entry });
      }
      return true;
    }

    commit();
    return true;
  }

  attachFirefoxFilter(webRequest, details) {
    if (!webRequest || typeof webRequest.filterResponseData !== "function") return;
    if (!details || typeof details.tabId !== "number" || details.tabId < 0) return;
    if (details.statusCode != null && (details.statusCode < 200 || details.statusCode >= 300)) return;
    const contentType = headerValue(details.responseHeaders, "content-type");
    if (!isPlaylistRequest(details.url, contentType)) return;

    let filter;
    try {
      filter = webRequest.filterResponseData(details.requestId);
    } catch {
      return;
    }

    const chunks = [];
    let totalBytes = 0;
    let overflow = false;

    filter.ondata = (event) => {
      try {
        filter.write(event.data);
      } catch {
        // Ignore write error if cancelled downstream.
      }
      if (!overflow) {
        totalBytes += event.data.byteLength;
        if (totalBytes > MAX_PLAYLIST_BYTES) {
          overflow = true;
          chunks.length = 0;
        } else {
          chunks.push(new Uint8Array(event.data));
        }
      }
    };

    filter.onstop = () => {
      try {
        filter.close();
      } catch {
        // Ignore close error.
      }
      if (overflow || totalBytes === 0) return;
      const merged = new Uint8Array(totalBytes);
      let offset = 0;
      for (const chunk of chunks) {
        merged.set(chunk, offset);
        offset += chunk.byteLength;
      }
      try {
        const text = new TextDecoder("utf-8", { fatal: false }).decode(merged);
        this.recordPlaylistBody(details.tabId, details.url, text);
      } catch {
        // Ignore decode failure.
      }
    };

    filter.onerror = () => {
      chunks.length = 0;
    };
  }

  listTabMedia(tabId) {
    const bucket = this.tabs.get(tabId);
    if (!bucket) return { media: [], subtitles: [] };
    const subtitles = Array.from(bucket.subtitles.values()).map((s) => ({
      label: s.label,
      lang: s.lang,
      url: s.url,
      hasVtt: Boolean(s.vtt),
    }));
    const media = Array.from(bucket.media.values())
      .map((m) => ({
        url: m.url,
        filename: m.filename,
        mediaKind: m.mediaKind,
        contentType: m.contentType,
        fileSize: m.fileSize || null,
        qualityLabel: m.qualityLabel || "",
        hasManifest: Boolean(m.manifestBody || this.playlists.get(tabId, m.url)),
        referrer: m.referrer || "",
        subtitleCount: subtitles.length,
        detectedAt: m.detectedAt,
      }))
      .sort((a, b) => b.detectedAt - a.detectedAt);
    return { media, subtitles };
  }

  getCaptureExtras(tabId, url) {
    const bucket = this.tabs.get(tabId);
    const cachedManifest = this.playlists.get(tabId, url);
    const entry = bucket ? bucket.media.get(url) : null;
    const subtitles = bucket
      ? Array.from(bucket.subtitles.values()).map((s) => ({
        label: s.label,
        lang: s.lang,
        url: s.url || undefined,
        vtt: s.vtt || undefined,
      }))
      : [];
    return {
      manifestBody: cachedManifest || undefined,
      mediaKind: entry ? entry.mediaKind : mediaKindFor(url, ""),
      referrer: entry ? entry.referrer : "",
      subtitles,
    };
  }
}

// --- src/shared/connection.js ---
// Pure helpers that turn native-messaging results into what the pages show.

const FORBIDDEN_ERROR = /is forbidden|does not have permission|caller not allowed/i;
const HOST_MISSING_ERROR =
  /host not found|no such native application|failed to start native messaging host|invalid native messaging host name/i;
const APP_UNAVAILABLE_ERROR =
  /^(timeout|empty_reply)$|Uygulama (çalışmıyor|bağlantısı kapandı|meşgul|bulunamadı)|Uygulamaya bağlanılamadı|too many concurrent/i;

/** "forbidden" | "hostMissing" | "appUnavailable" | "other" */
function classifyConnectionError(error) {
  const text = String(error || "");
  if (FORBIDDEN_ERROR.test(text)) return "forbidden";
  if (HOST_MISSING_ERROR.test(text)) return "hostMissing";
  if (APP_UNAVAILABLE_ERROR.test(text)) return "appUnavailable";
  return "other";
}

/**
 * "connected", "checking" or one of the error kinds. Before the first ping has
 * returned (probed = false) a cached failure is not shown.
 */
function connectionState(native, probed) {
  if (native && native.connected) return "connected";
  if (!probed) return "checking";
  return classifyConnectionError(native && native.error);
}

function versionParts(version) {
  const m = /^\s*v?(\d+(?:\.\d+)*)/.exec(String(version || ""));
  return m ? m[1].split(".").map(Number) : null;
}

/** Numeric comparison that ignores suffixes: "extensionOld", "appOld" or null. */
function versionSkew(extensionVersion, appVersion) {
  const ext = versionParts(extensionVersion);
  const app = versionParts(appVersion);
  if (!ext || !app) return null;
  for (let i = 0; i < Math.max(ext.length, app.length); i += 1) {
    const diff = (ext[i] || 0) - (app[i] || 0);
    if (diff !== 0) return diff < 0 ? "extensionOld" : "appOld";
  }
  return null;
}

/** i18n key for a failed download action. */
function actionErrorKey(error) {
  return /Çalıştırılabilir/.test(String(error || "")) ? "openExecutableBlocked" : "actionFailed";
}

// --- src/background/native.js ---
const WATCHDOG_ALARM = "mdm-watchdog";
const IDLE_PORT_CLOSE_MS = 60000;

/**
 * Short id of the browser for the app's connection status, or undefined when
 * unsure. Only Firefox has runtime.getBrowserInfo.
 */
async function detectBrowser(runtime, nav) {
  try {
    if (typeof runtime?.getBrowserInfo === "function") {
      const name = String((await runtime.getBrowserInfo())?.name || "").toLowerCase();
      return name === "librewolf" || name === "waterfox" ? name : "firefox";
    }
    if (nav?.brave) return "brave";
    const ua = String(nav?.userAgent || "");
    const brands = (nav?.userAgentData?.brands || []).map((b) => b.brand);
    if (ua.includes("Vivaldi/") || brands.includes("Vivaldi")) return "vivaldi";
    if (ua.includes("Edg/") || brands.includes("Microsoft Edge")) return "edge";
    if (/\bOPR\//.test(ua)) return undefined;
    if (brands.includes("Google Chrome")) return "chrome";
    if (brands.includes("Chromium")) return "chromium";
  } catch {
    // The hello goes out without a browser name.
  }
  return undefined;
}

function createNativeClient({
  runtime,
  alarms,
  action,
  extensionVersion = EXTENSION_VERSION,
  prefix = Math.random().toString(36).slice(2, 8),
  onStatusChange = null,
  onRulesSync = null,
  navigator: nav = globalThis.navigator,
}) {
  let browserName = null;
  let port = null;
  let idleTimer = null;
  let seq = 0;
  let backoffUntil = 0;
  let connected = false;
  let lastVersion = null;
  let lastError = null;
  let lastRules = null;
  let lastSeenAt = 0;
  const pending = new Map();

  function setErrorBadge(isError) {
    if (!action) return;
    try {
      if (isError) {
        const p1 = action.setBadgeText && action.setBadgeText({ text: "!" });
        const p2 = action.setBadgeBackgroundColor && action.setBadgeBackgroundColor({ color: "#dc2626" });
        Promise.resolve(p1).catch(() => {});
        Promise.resolve(p2).catch(() => {});
      } else {
        const p1 = action.setBadgeText && action.setBadgeText({ text: "" });
        Promise.resolve(p1).catch(() => {});
      }
    } catch {
      // Badge API unavailable in some contexts.
    }
  }

  function clearIdleTimer() {
    if (idleTimer) {
      clearTimeout(idleTimer);
      idleTimer = null;
    }
  }

  function scheduleIdleClose() {
    clearIdleTimer();
    if (!port || pending.size > 0) return;
    idleTimer = setTimeout(() => {
      idleTimer = null;
      if (port && pending.size === 0) {
        const closing = port;
        port = null;
        try {
          closing.disconnect();
        } catch {
          // Ignore disconnect error.
        }
      }
    }, IDLE_PORT_CLOSE_MS);
  }

  function emitStatus() {
    if (typeof onStatusChange === "function") {
      try {
        onStatusChange(getStatus());
      } catch {
        // Ignore observer errors.
      }
    }
  }

  function getStatus() {
    return {
      connected,
      version: lastVersion,
      error: lastError,
      rules: lastRules,
      lastSeenAt,
      backoffActive: Date.now() < backoffUntil,
    };
  }

  function nextRequestId() {
    seq += 1;
    return `${prefix}-${seq}`;
  }

  function markSuccess(reply) {
    connected = true;
    lastError = null;
    lastSeenAt = Date.now();
    backoffUntil = 0;
    if (reply && typeof reply.version === "string") {
      lastVersion = reply.version;
    }
    if (reply && reply.rules && typeof reply.rules === "object") {
      lastRules = reply.rules;
      if (typeof onRulesSync === "function") {
        try {
          onRulesSync(reply.rules);
        } catch {
          // Ignore sync callback errors.
        }
      }
    }
    setErrorBadge(false);
    emitStatus();
  }

  function markFailure(reason, triggerBackoff = false) {
    connected = false;
    lastError = reason ? String(reason) : "native_error";
    if (triggerBackoff) {
      backoffUntil = Date.now() + MISSING_HOST_BACKOFF_MS;
    }
    setErrorBadge(true);
    emitStatus();
  }

  function handleReplyOutcome(reply, type) {
    if (reply && reply.ok === true) {
      markSuccess(reply);
    } else if (type === "downloadAction" && reply && classifyConnectionError(reply.error) === "other") {
      // The app refused this one action (say, a download that is gone); the link itself is fine.
    } else {
      const reason = reply && reply.error ? reply.error : "native_error";
      markFailure(reason, false);
    }
  }

  function failAllPending(reason) {
    clearIdleTimer();
    for (const [, entry] of pending) {
      clearTimeout(entry.timer);
      entry.resolve(null);
    }
    pending.clear();
    if (reason) {
      markFailure(reason, true);
    }
  }

  function handlePortMessage(reply) {
    if (!reply || typeof reply !== "object") return;
    let key = null;
    if (typeof reply.requestId === "string") {
      if (pending.has(reply.requestId)) {
        key = reply.requestId;
      }
    } else if (pending.size > 0) {
      key = pending.keys().next().value;
    }
    handleReplyOutcome(reply, key === null ? undefined : pending.get(key).type);
    if (key !== null) {
      const entry = pending.get(key);
      pending.delete(key);
      clearTimeout(entry.timer);
      entry.resolve(reply);
    }
    scheduleIdleClose();
  }

  function ensurePort() {
    clearIdleTimer();
    if (port) return port;
    if (!runtime || typeof runtime.connectNative !== "function") return null;
    try {
      const created = runtime.connectNative(HOST);
      port = created;
      created.onMessage.addListener(handlePortMessage);
      created.onDisconnect.addListener(() => {
        clearIdleTimer();
        // Firefox reports the reason on the port, Chromium in runtime.lastError.
        const errMsg = created.error?.message || runtime.lastError?.message || "disconnected";
        if (port === created) port = null;
        failAllPending(errMsg);
      });
      return created;
    } catch (err) {
      port = null;
      markFailure(err && err.message ? err.message : "connect_failed", true);
      return null;
    }
  }

  function sendOneShot(message, timeoutMs) {
    if (!runtime || typeof runtime.sendNativeMessage !== "function") {
      markFailure("no_native_api", true);
      return Promise.resolve(null);
    }
    return new Promise((resolve) => {
      let settled = false;
      const finish = (value) => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        resolve(value);
      };
      const timer = setTimeout(() => {
        markFailure("timeout", false);
        finish(null);
      }, timeoutMs);
      try {
        Promise.resolve(runtime.sendNativeMessage(HOST, message))
          .then((reply) => {
            if (reply && typeof reply === "object") {
              handleReplyOutcome(reply, message.type);
              finish(reply);
            } else {
              markFailure("empty_reply", false);
              finish(null);
            }
          })
          .catch((err) => {
            markFailure(err && err.message ? err.message : "oneshot_failed", true);
            finish(null);
          });
      } catch (err) {
        markFailure(err && err.message ? err.message : "oneshot_throw", true);
        finish(null);
      }
    });
  }

  function send(message, options = {}) {
    if (!message || typeof message !== "object") return Promise.resolve(null);
    const timeoutMs = Number(options.timeoutMs) > 0 ? Number(options.timeoutMs) : CAPTURE_TIMEOUT_MS;
    const forceProbe = Boolean(options.forceProbe);

    if (!forceProbe && Date.now() < backoffUntil) {
      return Promise.resolve(null);
    }

    const requestId = typeof message.requestId === "string" && message.requestId
      ? message.requestId
      : nextRequestId();

    const payload = { ...message, requestId };
    if (payload.type === "capture" && payload.deadlineMs == null) {
      payload.deadlineMs = Date.now() + Math.max(1000, CAPTURE_TIMEOUT_MS - CAPTURE_DEADLINE_MARGIN_MS);
    }
    if (options.noLaunch === true) {
      payload.noLaunch = true;
    }

    const activePort = ensurePort();
    if (!activePort) {
      return sendOneShot(payload, timeoutMs);
    }

    return new Promise((resolve) => {
      let settled = false;
      const finish = (value) => {
        if (settled) return;
        settled = true;
        pending.delete(requestId);
        clearTimeout(timer);
        scheduleIdleClose();
        resolve(value);
      };
      const timer = setTimeout(() => {
        markFailure("timeout", false);
        finish(null);
      }, timeoutMs);

      pending.set(requestId, { resolve: finish, timer, type: message.type });
      try {
        activePort.postMessage(payload);
      } catch (err) {
        pending.delete(requestId);
        clearTimeout(timer);
        if (port === activePort) port = null;
        markFailure(err && err.message ? err.message : "post_failed", true);
        sendOneShot(payload, timeoutMs).then(resolve);
      }
    });
  }

  async function probeHello({ forceProbe = false } = {}) {
    browserName ??= detectBrowser(runtime, nav);
    const browser = await browserName;
    return send(
      {
        type: "hello",
        noLaunch: true,
        extensionVersion,
        ...(browser ? { browser } : {}),
      },
      { timeoutMs: 5000, forceProbe }
    );
  }

  function handleAlarm(alarm) {
    if (alarm && alarm.name === WATCHDOG_ALARM) {
      probeHello({ forceProbe: true }).catch(() => {});
    }
  }

  function startWatchdog({ registerListener = true } = {}) {
    if (!alarms || typeof alarms.create !== "function") return;
    try {
      alarms.create(WATCHDOG_ALARM, { periodInMinutes: WATCHDOG_PERIOD_MINUTES });
      if (registerListener && alarms.onAlarm && typeof alarms.onAlarm.addListener === "function") {
        alarms.onAlarm.addListener(handleAlarm);
      }
    } catch {
      // Ignore alarms failure in restricted environments.
    }
  }

  function close() {
    clearIdleTimer();
    if (port) {
      try {
        port.disconnect();
      } catch {
        // Ignore disconnect error.
      }
      port = null;
    }
    failAllPending(null);
  }

  return {
    send,
    probeHello,
    handleAlarm,
    startWatchdog,
    getStatus,
    nextRequestId,
    close,
  };
}

// --- src/background/requests.js ---
function makeUrlContextKey(url, { incognito = false, cookieStoreId = null } = {}) {
  const ctx = cookieStoreId ? String(cookieStoreId) : (incognito ? "incognito" : "default");
  return `${ctx}\0${url}`;
}

class RequestCache {
  constructor({
    ttlMs = REQUEST_CACHE_TTL_MS,
    maxEntries = REQUEST_CACHE_MAX_ENTRIES,
    completedRetentionMs = REQUEST_COMPLETED_RETENTION_MS,
    shouldSkipIncognito = () => false,
  } = {}) {
    this.ttlMs = ttlMs;
    this.maxEntries = maxEntries;
    this.completedRetentionMs = completedRetentionMs;
    this.shouldSkipIncognito = shouldSkipIncognito;
    this.byRequestId = new Map();
    this.byUrl = new Map();
  }

  prune(now = Date.now()) {
    for (const [reqId, entry] of this.byRequestId) {
      if (entry.expiresAt <= now) {
        this.byRequestId.delete(reqId);
      }
    }
    while (this.byRequestId.size > this.maxEntries) {
      const oldestKey = this.byRequestId.keys().next().value;
      this.byRequestId.delete(oldestKey);
    }
    for (const [urlKey, entry] of this.byUrl) {
      if (entry.expiresAt <= now) {
        this.byUrl.delete(urlKey);
      }
    }
    while (this.byUrl.size > this.maxEntries) {
      const oldestKey = this.byUrl.keys().next().value;
      this.byUrl.delete(oldestKey);
    }
  }

  recordSendHeaders(details, now = Date.now()) {
    if (!details || !details.url) return;
    const incognito = Boolean(details.incognito);
    if (incognito && this.shouldSkipIncognito()) return;
    const cookieStoreId = details.cookieStoreId || null;
    const headers = details.requestHeaders || [];
    const reqId = details.requestId != null ? String(details.requestId) : null;
    const existing = reqId ? this.byRequestId.get(reqId) : null;

    const entry = {
      requestId: reqId,
      url: details.url,
      originalUrl: existing && existing.originalUrl ? existing.originalUrl : details.url,
      method: details.method || "GET",
      tabId: typeof details.tabId === "number" ? details.tabId : -1,
      frameId: typeof details.frameId === "number" ? details.frameId : -1,
      incognito,
      cookieStoreId,
      referer: headerValue(headers, "referer"),
      origin: headerValue(headers, "origin"),
      cookie: headerValue(headers, "cookie"),
      authorization: headerValue(headers, "authorization"),
      userAgent: headerValue(headers, "user-agent"),
      initiator: details.initiator || details.originUrl || details.documentUrl || "",
      timeStamp: now,
      expiresAt: now + this.ttlMs,
    };

    if (reqId) {
      this.byRequestId.delete(reqId);
      this.byRequestId.set(reqId, entry);
    }
    const urlKey = makeUrlContextKey(details.url, { incognito, cookieStoreId });
    this.byUrl.delete(urlKey);
    this.byUrl.set(urlKey, entry);

    if (this.byRequestId.size > this.maxEntries || this.byUrl.size > this.maxEntries) {
      this.prune(now);
    }
  }

  recordRedirect(details, now = Date.now()) {
    if (!details || details.requestId == null) return;
    const incognito = Boolean(details.incognito);
    if (incognito && this.shouldSkipIncognito()) return;
    const cookieStoreId = details.cookieStoreId || null;
    const reqId = String(details.requestId);
    const existing = this.byRequestId.get(reqId);
    const originalUrl = existing && existing.originalUrl ? existing.originalUrl : details.url;
    if (existing) {
      existing.originalUrl = originalUrl;
      existing.expiresAt = now + this.ttlMs;
      if (details.redirectUrl) {
        existing.lastRedirectUrl = details.redirectUrl;
        let crossOrigin = true;
        try {
          crossOrigin = new URL(details.url).origin !== new URL(details.redirectUrl).origin;
        } catch {
          crossOrigin = true;
        }
        // Never carry Cookie/Authorization captured for origin A over to a cross-origin redirect target.
        const carried = crossOrigin
          ? { ...existing, cookie: "", authorization: "" }
          : { ...existing };
        const urlKey = makeUrlContextKey(details.redirectUrl, {
          incognito: Boolean(existing.incognito || incognito),
          cookieStoreId: existing.cookieStoreId || cookieStoreId,
        });
        this.byUrl.set(urlKey, {
          ...carried,
          url: details.redirectUrl,
          originalUrl,
          expiresAt: now + this.ttlMs,
        });
      }
    } else if (details.redirectUrl) {
      const stub = {
        requestId: reqId,
        url: details.redirectUrl,
        originalUrl,
        method: details.method || "GET",
        tabId: typeof details.tabId === "number" ? details.tabId : -1,
        frameId: typeof details.frameId === "number" ? details.frameId : -1,
        incognito,
        cookieStoreId,
        referer: "",
        origin: "",
        cookie: "",
        authorization: "",
        userAgent: "",
        initiator: details.initiator || details.originUrl || details.documentUrl || "",
        timeStamp: now,
        expiresAt: now + this.ttlMs,
      };
      this.byRequestId.set(reqId, stub);
      const urlKey = makeUrlContextKey(details.redirectUrl, { incognito, cookieStoreId });
      this.byUrl.set(urlKey, stub);
    }
  }

  markCompleted(requestId, now = Date.now()) {
    if (requestId == null) return;
    const entry = this.byRequestId.get(String(requestId));
    if (!entry) return;
    const keepUntil = now + this.completedRetentionMs;
    if (entry.expiresAt > keepUntil) {
      entry.expiresAt = keepUntil;
    }
    const urlKey = makeUrlContextKey(entry.url, {
      incognito: entry.incognito,
      cookieStoreId: entry.cookieStoreId,
    });
    const urlEntry = this.byUrl.get(urlKey);
    if (urlEntry && urlEntry.requestId === entry.requestId && urlEntry.expiresAt > keepUntil) {
      urlEntry.expiresAt = keepUntil;
    }
  }

  getByRequestId(requestId, now = Date.now()) {
    if (requestId == null) return null;
    const entry = this.byRequestId.get(String(requestId));
    if (!entry) return null;
    if (entry.expiresAt <= now) {
      this.byRequestId.delete(String(requestId));
      return null;
    }
    return entry;
  }

  getByUrl(url, now = Date.now(), ctx = {}) {
    if (!url) return null;
    const urlKey = makeUrlContextKey(url, ctx);
    const entry = this.byUrl.get(urlKey);
    if (!entry) return null;
    if (entry.expiresAt <= now) {
      this.byUrl.delete(urlKey);
      return null;
    }
    return entry;
  }

  lookup(detailsOrUrl, now = Date.now(), ctx = null) {
    if (typeof detailsOrUrl === "string") {
      return this.getByUrl(detailsOrUrl, now, ctx || {});
    }
    if (!detailsOrUrl) return null;
    if (detailsOrUrl.requestId != null) {
      const byId = this.getByRequestId(detailsOrUrl.requestId, now);
      if (byId) return byId;
    }
    const effCtx = ctx || {
      incognito: Boolean(detailsOrUrl.incognito),
      cookieStoreId: detailsOrUrl.cookieStoreId || null,
    };
    return this.getByUrl(detailsOrUrl.finalUrl || detailsOrUrl.url, now, effCtx)
      || this.getByUrl(detailsOrUrl.url, now, effCtx);
  }
}

function attachRequestListeners(webRequest, cache, isChromium) {
  if (!webRequest || !webRequest.onSendHeaders) return;
  const extraInfoSpec = isChromium ? ["requestHeaders", "extraHeaders"] : ["requestHeaders"];
  const filter = { urls: ["http://*/*", "https://*/*"] };

  webRequest.onSendHeaders.addListener((details) => {
    cache.recordSendHeaders(details);
  }, filter, extraInfoSpec);

  if (webRequest.onBeforeRedirect) {
    webRequest.onBeforeRedirect.addListener((details) => {
      cache.recordRedirect(details);
    }, filter);
  }

  if (webRequest.onCompleted) {
    webRequest.onCompleted.addListener((details) => {
      cache.markCompleted(details.requestId);
    }, filter);
  }

  if (webRequest.onErrorOccurred) {
    webRequest.onErrorOccurred.addListener((details) => {
      cache.markCompleted(details.requestId);
    }, filter);
  }
}

// --- src/background/index.js ---
let settings = { ...DEFAULT_SETTINGS };
const requestCache = new RequestCache({
  shouldSkipIncognito: () => !settings.allowIncognito,
});
const bypassTracker = new BypassTracker();
const pendingTracker = new PendingTracker();

const ALLOWED_DOWNLOAD_ACTIONS = new Set([
  "pause",
  "resume",
  "retry",
  "cancel",
  "pause_all",
  "resume_all",
  "open",
  "reveal",
]);

function isHttpUrl(raw) {
  if (typeof raw !== "string" || !raw.trim()) return false;
  try {
    const parsed = new URL(raw);
    return parsed.protocol === "http:" || parsed.protocol === "https:";
  } catch {
    return false;
  }
}

function updateTabBadge(tabId, count) {
  if (!api.action || typeof api.action.setBadgeText !== "function") return;
  if (typeof tabId !== "number" || tabId < 0) return;
  if (nativeClient && !nativeClient.getStatus().connected && nativeClient.getStatus().error) {
    return;
  }
  try {
    const text = count > 0 ? String(count > 99 ? "99+" : count) : "";
    Promise.resolve(api.action.setBadgeText({ tabId, text })).catch(() => {});
    if (count > 0 && typeof api.action.setBadgeBackgroundColor === "function") {
      Promise.resolve(api.action.setBadgeBackgroundColor({ tabId, color: "#2563eb" })).catch(() => {});
    }
  } catch {
    // Ignore badge API errors.
  }
}

const mediaSniffer = new MediaSniffer({
  sessionStorage: api.storage && api.storage.session ? api.storage.session : null,
  onChange: updateTabBadge,
});

let nativeClient;

function sanitizeSettings(raw) {
  const input = raw && typeof raw === "object" ? raw : {};
  const excluded = Array.isArray(input.excludedSites)
    ? Array.from(new Set(input.excludedSites.map((s) => normalizeHost(s)).filter(Boolean)))
    : [];
  const minSizeKb = Number(input.minSizeKb);
  const langRaw = String(input.language || "system").toLowerCase();
  const language = langRaw === "tr" || langRaw === "en" ? langRaw : "system";
  return {
    enabled: input.enabled !== false,
    minSizeKb: Number.isFinite(minSizeKb) && minSizeKb > 0 ? Math.floor(minSizeKb) : 0,
    excludedSites: excluded,
    allowIncognito: input.allowIncognito === true,
    holdToCapture: input.holdToCapture === true,
    language,
    showVideoOverlay: input.showVideoOverlay !== false,
    overlayHiddenSites: Array.isArray(input.overlayHiddenSites)
      ? Array.from(new Set(input.overlayHiddenSites.map((s) => normalizeHost(s)).filter(Boolean)))
      : [],
  };
}

function rebuildContextMenus() {
  if (!api.contextMenus || typeof api.contextMenus.removeAll !== "function") return;
  const s = getStrings(settings.language);
  try {
    api.contextMenus.removeAll(() => {
      try {
        api.contextMenus.create({
          id: "mdm-dl-link",
          title: s.ctxDownloadLink,
          contexts: ["link"],
        });
        api.contextMenus.create({
          id: "mdm-dl-media",
          title: s.ctxDownloadMedia,
          contexts: ["image", "video", "audio"],
        });
        api.contextMenus.create({
          id: "mdm-dl-selection",
          title: s.ctxDownloadSelection,
          contexts: ["selection"],
        });
        api.contextMenus.create({
          id: "mdm-collect-page",
          title: s.ctxCollectPage,
          contexts: ["page"],
        });
      } catch {
        // Ignore duplicate/unsupported context menu errors.
      }
    });
  } catch {
    // Ignore contextMenus errors.
  }
}

async function applySyncedRules(rules) {
  if (!rules || typeof rules !== "object") return;
  const prevLang = settings.language;
  const merged = sanitizeSettings({
    ...settings,
    enabled: typeof rules.enabled === "boolean" ? rules.enabled : settings.enabled,
    minSizeKb: typeof rules.minSizeKb === "number" ? rules.minSizeKb : settings.minSizeKb,
    holdToCapture: typeof rules.holdToCapture === "boolean" ? rules.holdToCapture : settings.holdToCapture,
    allowIncognito: typeof rules.allowIncognito === "boolean" ? rules.allowIncognito : settings.allowIncognito,
    excludedSites: Array.isArray(rules.excludedSites) ? rules.excludedSites : settings.excludedSites,
    language: typeof rules.language === "string" && rules.language ? rules.language : settings.language,
  });
  settings = merged;
  try {
    if (api.storage && api.storage.local) {
      await api.storage.local.set({ [SETTINGS_STORAGE_KEY]: settings });
    }
  } catch {
    // Ignore storage write error.
  }
  if (settings.language !== prevLang) {
    rebuildContextMenus();
  }
}

nativeClient = createNativeClient({
  runtime: api.runtime,
  alarms: api.alarms,
  action: api.action,
  extensionVersion: EXTENSION_VERSION,
  onRulesSync: (rules) => {
    applySyncedRules(rules).catch(() => {});
  },
  onStatusChange: (st) => {
    if (st && st.connected && api.tabs && typeof api.tabs.query === "function") {
      api.tabs.query({ active: true, currentWindow: true }).then((tabs) => {
        const t = Array.isArray(tabs) && tabs[0] ? tabs[0] : null;
        if (t && typeof t.id === "number") {
          updateTabBadge(t.id, mediaSniffer.getTabMediaCount(t.id));
        }
      }).catch(() => {});
    }
  },
});

// Register alarm listener synchronously at top level for MV3 service worker wakeup.
if (api.alarms && api.alarms.onAlarm && typeof api.alarms.onAlarm.addListener === "function") {
  api.alarms.onAlarm.addListener((alarm) => nativeClient.handleAlarm(alarm));
}

if (api.contextMenus && api.contextMenus.onClicked && typeof api.contextMenus.onClicked.addListener === "function") {
  api.contextMenus.onClicked.addListener(async (info, tab) => {
    await startupGate;
    const tabId = tab && typeof tab.id === "number" ? tab.id : -1;
    const tabCtx = tabId >= 0 ? await resolveTabContext(tabId) : { incognito: false, cookieStoreId: null, url: "" };
    if (tabCtx.incognito && !settings.allowIncognito) return;

    if (info.menuItemId === "mdm-dl-link" && info.linkUrl) {
      await sendCapture({
        url: info.linkUrl,
        referrer: info.pageUrl || tabCtx.url || "",
        initiatorUrl: info.pageUrl || tabCtx.url || "",
        tabId,
        incognito: tabCtx.incognito,
        cookieStoreId: tabCtx.cookieStoreId,
      });
    } else if (info.menuItemId === "mdm-dl-media" && info.srcUrl) {
      await sendCapture({
        url: info.srcUrl,
        referrer: info.pageUrl || tabCtx.url || "",
        initiatorUrl: info.pageUrl || tabCtx.url || "",
        tabId,
        incognito: tabCtx.incognito,
        cookieStoreId: tabCtx.cookieStoreId,
      });
    } else if (info.menuItemId === "mdm-dl-selection" && info.selectionText) {
      const m = String(info.selectionText).match(/https?:\/\/[^\s"'<>]+/i);
      if (m) {
        await sendCapture({
          url: m[0],
          referrer: info.pageUrl || tabCtx.url || "",
          initiatorUrl: info.pageUrl || tabCtx.url || "",
          tabId,
          incognito: tabCtx.incognito,
          cookieStoreId: tabCtx.cookieStoreId,
        });
      }
    } else if (info.menuItemId === "mdm-collect-page" && api.action && typeof api.action.openPopup === "function") {
      try {
        await api.action.openPopup();
      } catch {
        // Ignore browsers that block programmatic openPopup outside strict gesture.
      }
    }
  });
}

async function loadSettings() {
  try {
    if (!api.storage || !api.storage.local) return;
    const stored = await api.storage.local.get(SETTINGS_STORAGE_KEY);
    if (stored && stored[SETTINGS_STORAGE_KEY]) {
      settings = sanitizeSettings(stored[SETTINGS_STORAGE_KEY]);
    }
  } catch {
    // Keep defaults if storage is unavailable.
  }
}

async function saveSettings(next, { pushNative = true } = {}) {
  const prevLang = settings.language;
  settings = sanitizeSettings({ ...settings, ...next });
  try {
    if (api.storage && api.storage.local) {
      await api.storage.local.set({ [SETTINGS_STORAGE_KEY]: settings });
    }
  } catch {
    // Ignore storage write error.
  }
  if (settings.language !== prevLang) {
    rebuildContextMenus();
  }
  if (pushNative) {
    nativeClient.send({
      type: "updateRules",
      enabled: settings.enabled,
      minSizeKb: settings.minSizeKb,
      holdToCapture: settings.holdToCapture,
      allowIncognito: settings.allowIncognito,
      excludedSites: settings.excludedSites,
      language: settings.language,
    }, { timeoutMs: 4000, noLaunch: true }).catch(() => {});
  }
  return settings;
}

const startupGate = Promise.all([
  loadSettings(),
  mediaSniffer.hydrateFromSession(),
]).finally(() => {
  rebuildContextMenus();
  nativeClient.startWatchdog({ registerListener: false });
});

setInterval(() => {
  pendingTracker.sweep();
  requestCache.prune();
}, PENDING_DEDUP_TTL_MS);

attachRequestListeners(api.webRequest, requestCache, IS_CHROMIUM);

if (api.webNavigation) {
  if (api.webNavigation.onCommitted) {
    api.webNavigation.onCommitted.addListener((details) => {
      if (details && details.frameId === 0) {
        mediaSniffer.onNavigation(details.tabId, details.url);
      }
    });
  }
  if (api.webNavigation.onHistoryStateUpdated) {
    api.webNavigation.onHistoryStateUpdated.addListener((details) => {
      if (details && details.frameId === 0) {
        mediaSniffer.onNavigation(details.tabId, details.url);
      }
    });
  }
}

if (api.tabs && api.tabs.onRemoved) {
  api.tabs.onRemoved.addListener((tabId) => {
    mediaSniffer.forgetTab(tabId);
  });
}

async function resolveTabContext(tabId) {
  if (!api.tabs || typeof tabId !== "number" || tabId < 0) {
    return { incognito: false, cookieStoreId: null, url: "" };
  }
  try {
    const tab = await api.tabs.get(tabId);
    return {
      incognito: Boolean(tab && tab.incognito),
      cookieStoreId: tab && tab.cookieStoreId ? tab.cookieStoreId : null,
      url: tab && tab.url ? tab.url : "",
    };
  } catch {
    return { incognito: false, cookieStoreId: null, url: "" };
  }
}

function isCrossOrigin(urlA, urlB) {
  if (!urlA || !urlB || urlA === urlB) return false;
  try {
    return new URL(urlA).origin !== new URL(urlB).origin;
  } catch {
    return true;
  }
}

async function sendCapture({
  url,
  originalUrl = "",
  finalUrl = "",
  filename = null,
  fileSize = null,
  contentType = "",
  referrer = "",
  origin = "",
  authorization = "",
  sentCookieHeader = "",
  initiatorUrl = "",
  tabId = -1,
  incognito = false,
  cookieStoreId = null,
  mediaKind = null,
  manifestBody = undefined,
  subtitles = [],
  silentAdd = undefined,
}) {
  const effectiveUrl = finalUrl || url;
  if (!effectiveUrl || !/^https?:/i.test(effectiveUrl)) return false;

  const crossOrigin = Boolean(finalUrl && finalUrl !== url && isCrossOrigin(url, finalUrl));

  const { cookies, finalUrlCookies } = await gatherCookiesForDownload({
    cookiesApi: api.cookies,
    url: url || effectiveUrl,
    finalUrl: finalUrl && finalUrl !== url ? finalUrl : "",
    initiatorUrl: initiatorUrl || referrer || "",
    sentHeader: (isAccountLockUrl(url || effectiveUrl) || isAccountLockUrl(effectiveUrl)) ? "" : sentCookieHeader,
    incognito,
    cookieStoreId,
  });

  // Never send Origin A's cookies on a cross-origin effectiveUrl.
  const effectiveCookies = crossOrigin ? (finalUrlCookies || undefined) : (cookies || undefined);
  const safeAuth = (isAccountLockUrl(effectiveUrl) || crossOrigin) ? undefined : (authorization || undefined);

  const payload = {
    type: "capture",
    url: effectiveUrl,
    originalUrl: originalUrl || (url && url !== effectiveUrl ? url : undefined),
    finalUrl: finalUrl && finalUrl !== url ? finalUrl : undefined,
    filename: filename || filenameFromUrl(effectiveUrl),
    fileSize: typeof fileSize === "number" && fileSize > 0 ? Math.floor(fileSize) : undefined,
    contentType: contentType || undefined,
    cookies: effectiveCookies,
    finalUrlCookies: crossOrigin ? undefined : (finalUrlCookies || undefined),
    referrer: referrer || undefined,
    origin: origin || undefined,
    authorization: safeAuth,
    userAgent: typeof navigator !== "undefined" ? navigator.userAgent : undefined,
    tabId: typeof tabId === "number" && tabId >= 0 ? tabId : undefined,
    incognito: Boolean(incognito),
    holdToCapture: settings.holdToCapture,
    silentAdd,
    mediaKind: mediaKind || undefined,
    manifestBody: manifestBody || undefined,
    subtitles: Array.isArray(subtitles) && subtitles.length > 0 ? subtitles : undefined,
  };

  const reply = await nativeClient.send(payload);
  return Boolean(reply && reply.ok && reply.accepted);
}

function shouldOfferDownload(url, { incognito = false, fileSize = null } = {}) {
  if (!settings.enabled) return false;
  if (!url || !/^https?:/i.test(url)) return false;
  if (incognito && !settings.allowIncognito) return false;
  if (isSiteExcluded(url, settings.excludedSites)) return false;
  if (settings.minSizeKb > 0 && typeof fileSize === "number" && fileSize > 0 && fileSize < settings.minSizeKb * 1024) {
    return false;
  }
  if (!bypassTracker.shouldAllowCapture(url, { holdToCapture: settings.holdToCapture })) {
    return false;
  }
  return true;
}

if (IS_FIREFOX && api.webRequest) {
  api.webRequest.onHeadersReceived.addListener(
    (details) => {
      if (details) {
        const ct = headerValue(details.responseHeaders, "content-type");
        if (details.incognito && !settings.allowIncognito) return;
        if (details.type !== "main_frame" || isPlaylistRequest(details.url, ct) || isDashRequest(details.url, ct)) {
          mediaSniffer.observeResponse(details, { holdForBody: false });
        }
      }
      if (!(details.incognito && !settings.allowIncognito)) {
        mediaSniffer.attachFirefoxFilter(api.webRequest, details);
      }
    },
    { urls: ["http://*/*", "https://*/*"] },
    ["responseHeaders"]
  );

  api.webRequest.onHeadersReceived.addListener(
    async (details) => {
      await startupGate;
      const tabCtx = details.tabId >= 0 ? await resolveTabContext(details.tabId) : { incognito: false, cookieStoreId: null, url: "" };
      const incognito = Boolean(details.incognito || tabCtx.incognito);
      if (!shouldCaptureHeaders({ ...details, incognito }, settings)) {
        return {};
      }
      if (!bypassTracker.shouldAllowCapture(details.url, { holdToCapture: settings.holdToCapture, tabId: details.tabId })) {
        return {};
      }
      if (!pendingTracker.claim(details.url)) {
        return {};
      }

      const cached = requestCache.lookup(details);
      const disp = headerValue(details.responseHeaders, "content-disposition");
      const contentType = headerValue(details.responseHeaders, "content-type").split(";")[0].trim().toLowerCase();
      const sizeHeader = headerValue(details.responseHeaders, "content-length");
      const fileSize = sizeHeader ? Number(sizeHeader) : null;
      const filename = filenameFromDisposition(disp) || filenameFromUrl(details.url);
      const initiatorUrl = (cached && cached.initiator) || details.originUrl || details.documentUrl || tabCtx.url || "";

      const accepted = await sendCapture({
        url: details.url,
        originalUrl: (cached && cached.originalUrl) || details.url,
        filename,
        fileSize: Number.isFinite(fileSize) && fileSize > 0 ? fileSize : null,
        contentType,
        referrer: (cached && cached.referer) || details.originUrl || details.documentUrl || "",
        origin: (cached && cached.origin) || "",
        authorization: (cached && cached.authorization) || "",
        sentCookieHeader: (cached && cached.cookie) || "",
        initiatorUrl,
        tabId: details.tabId,
        incognito,
        cookieStoreId: details.cookieStoreId || tabCtx.cookieStoreId,
      });

      if (accepted) {
        pendingTracker.markAccepted(details.url);
        return { cancel: true };
      }
      pendingTracker.release(details.url);
      return {};
    },
    { urls: ["http://*/*", "https://*/*"] },
    ["blocking", "responseHeaders"]
  );

  if (api.downloads && api.downloads.onCreated) {
    api.downloads.onCreated.addListener(async (item) => {
      await startupGate;
      if (!item || !item.url || !/^https?:/i.test(item.url)) return;
      const targetUrl = item.finalUrl || item.url;

      if (pendingTracker.hasAccepted(item.url) || pendingTracker.hasAccepted(targetUrl)) {
        await dropBrowserCopy(api.downloads, item.id, item.state);
        return;
      }

      const fileSize = item.fileSize > 0 ? item.fileSize : item.totalBytes > 0 ? item.totalBytes : null;
      if (!shouldOfferDownload(targetUrl, { incognito: Boolean(item.incognito), fileSize })) {
        return;
      }
      if (!pendingTracker.claim(targetUrl)) {
        return;
      }

      const cached = requestCache.lookup(item);
      const tabCtx = cached && cached.tabId >= 0 ? await resolveTabContext(cached.tabId) : { incognito: false, cookieStoreId: null, url: "" };
      const filename = item.filename ? item.filename.split(/[/\\]/).pop() : filenameFromUrl(targetUrl);

      const accepted = await sendCapture({
        url: item.url,
        originalUrl: (cached && cached.originalUrl) || item.url,
        finalUrl: targetUrl,
        filename,
        fileSize,
        contentType: item.mime || "",
        referrer: item.referrer || (cached && cached.referer) || "",
        origin: (cached && cached.origin) || "",
        authorization: (cached && cached.authorization) || "",
        sentCookieHeader: (cached && cached.cookie) || "",
        initiatorUrl: (cached && cached.initiator) || item.referrer || tabCtx.url || "",
        tabId: cached ? cached.tabId : -1,
        incognito: Boolean(item.incognito || tabCtx.incognito),
        cookieStoreId: item.cookieStoreId || tabCtx.cookieStoreId,
      });

      if (accepted) {
        pendingTracker.markAccepted(item.url);
        pendingTracker.markAccepted(targetUrl);
        await dropBrowserCopy(api.downloads, item.id, item.state);
      } else {
        pendingTracker.release(targetUrl);
      }
    });
  }
}

if (IS_CHROMIUM) {
  if (api.webRequest && api.webRequest.onResponseStarted) {
    api.webRequest.onResponseStarted.addListener(
      (details) => {
        if (!details) return;
        if (details.incognito && !settings.allowIncognito) return;
        const ct = headerValue(details.responseHeaders, "content-type");
        if (details.type !== "main_frame" || isPlaylistRequest(details.url, ct) || isDashRequest(details.url, ct)) {
          mediaSniffer.observeResponse(details, { holdForBody: true });
        }
      },
      { urls: ["http://*/*", "https://*/*"] },
      ["responseHeaders"]
    );
  }

  if (api.downloads && api.downloads.onDeterminingFilename) {
    api.downloads.onDeterminingFilename.addListener((item, suggest) => {
      const done = () => {
        try {
          suggest();
        } catch {
          // Ignore duplicate suggest calls.
        }
      };

      (async () => {
        await startupGate;
        if (!item || !item.url || !/^https?:/i.test(item.url)) {
          done();
          return;
        }
        const targetUrl = item.finalUrl || item.url;
        if (pendingTracker.hasAccepted(item.url) || pendingTracker.hasAccepted(targetUrl)) {
          done();
          await dropBrowserCopy(api.downloads, item.id, item.state);
          return;
        }

        const fileSize = item.fileSize > 0 ? item.fileSize : item.totalBytes > 0 ? item.totalBytes : null;
        if (!shouldOfferDownload(targetUrl, { incognito: Boolean(item.incognito), fileSize })) {
          done();
          return;
        }
        if (!pendingTracker.claim(targetUrl)) {
          done();
          return;
        }

        const cached = requestCache.lookup(item);
        const tabCtx = cached && cached.tabId >= 0 ? await resolveTabContext(cached.tabId) : { incognito: false, cookieStoreId: null, url: "" };
        const filename = item.filename ? item.filename.split(/[/\\]/).pop() : filenameFromUrl(targetUrl);

        const accepted = await sendCapture({
          url: item.url,
          originalUrl: (cached && cached.originalUrl) || item.url,
          finalUrl: targetUrl,
          filename,
          fileSize,
          contentType: item.mime || "",
          referrer: item.referrer || (cached && cached.referer) || "",
          origin: (cached && cached.origin) || "",
          authorization: (cached && cached.authorization) || "",
          sentCookieHeader: (cached && cached.cookie) || "",
          initiatorUrl: (cached && cached.initiator) || item.referrer || tabCtx.url || "",
          tabId: cached ? cached.tabId : -1,
          incognito: Boolean(item.incognito || tabCtx.incognito),
          cookieStoreId: item.cookieStoreId || tabCtx.cookieStoreId,
        });

        done();
        if (accepted) {
          pendingTracker.markAccepted(item.url);
          pendingTracker.markAccepted(targetUrl);
          await dropBrowserCopy(api.downloads, item.id, item.state);
        } else {
          pendingTracker.release(targetUrl);
        }
      })().catch(() => {
        done();
      });

      return true;
    });
  }
}

function isExtensionSender(sender) {
  if (!sender || !api.runtime) return false;
  if (api.runtime.id && sender.id && sender.id !== api.runtime.id) return false;
  try {
    const extRoot = api.runtime.getURL("");
    return typeof sender.url === "string" && sender.url.startsWith(extRoot);
  } catch {
    return false;
  }
}

async function handleMessage(msg, sender) {
  await startupGate;
  if (!msg || typeof msg !== "object" || typeof msg.type !== "string") {
    return { ok: false, error: "invalid_message" };
  }

  // Content-script messages allowed from tabs.
  if (msg.type === "mdm:bypass") {
    const tabId = sender && sender.tab ? sender.tab.id : -1;
    if (tabId < 0) return { ok: false };
    bypassTracker.record({
      url: typeof msg.url === "string" && isHttpUrl(msg.url) ? msg.url : "",
      tabId,
      altKey: msg.altKey,
      shiftKey: msg.shiftKey,
      ctrlKey: msg.ctrlKey,
      metaKey: msg.metaKey,
      button: msg.button,
    });
    return { ok: true };
  }

  if (msg.type === "mdm:hls-body") {
    const tabId = sender && sender.tab ? sender.tab.id : -1;
    if (tabId < 0 || typeof msg.url !== "string" || !isHttpUrl(msg.url)) {
      return { ok: false };
    }
    if (sender.tab && sender.tab.incognito && !settings.allowIncognito) {
      return { ok: false };
    }
    if (!isValidM3u8Body(msg.body, MAX_PLAYLIST_BYTES)) {
      return { ok: false };
    }
    const stored = mediaSniffer.recordPlaylistBody(tabId, msg.url, msg.body, { requireObserved: true });
    return { ok: stored };
  }

  if (msg.type === "mdm:subtitle") {
    const tabId = sender && sender.tab ? sender.tab.id : -1;
    if (tabId < 0) return { ok: false };
    if (sender.tab && sender.tab.incognito && !settings.allowIncognito) {
      return { ok: false };
    }
    const stored = mediaSniffer.recordSubtitle(tabId, {
      label: msg.label,
      lang: msg.lang,
      url: msg.url,
      vtt: msg.vtt,
    });
    return { ok: stored };
  }

  // Strictly scoped content-script overlay handlers (always trust sender.tab, never msg.tabId/msg.host).
  const isContentTabSender = Boolean(
    sender &&
      sender.id === api.runtime.id &&
      sender.tab &&
      typeof sender.tab.id === "number" &&
      sender.tab.id >= 0
  );
  if (isContentTabSender) {
    const tabId = sender.tab.id;
    const incognito = Boolean(sender.tab.incognito);

    if (msg.type === "mdm:registerPageVideo") {
      const url = typeof msg.url === "string" ? msg.url : "";
      if (!isHttpUrl(url)) return { ok: false };
      if (incognito && !settings.allowIncognito) return { ok: false };
      mediaSniffer.recordPageVideo(tabId, {
        url,
        title: typeof msg.title === "string" ? msg.title : "",
        site: typeof msg.site === "string" ? msg.site : "video",
        incognito,
      });
      return { ok: true };
    }

    if (msg.type === "mdm:listTabMedia") {
      const listed = mediaSniffer.listTabMedia(tabId);
      return { ok: true, ...listed };
    }

    if (msg.type === "mdm:capturePageVideo") {
      const url = typeof msg.url === "string" ? msg.url : "";
      if (!url || !isHttpUrl(url)) return { ok: false, error: "invalid_url" };
      const tabCtx = await resolveTabContext(tabId);
      if (tabCtx.incognito && !settings.allowIncognito) return { ok: false, error: "incognito_blocked" };
      const cleanTitle = String(msg.title || "video").replace(/[<>:"/\\|?*\u0000-\u001f]/g, "_").trim().slice(0, 140) || "video";
      const filename = cleanTitle.toLowerCase().endsWith(".mp4") ? cleanTitle : `${cleanTitle}.mp4`;
      const accepted = await sendCapture({
        url,
        filename,
        referrer: url,
        initiatorUrl: url,
        tabId,
        incognito: tabCtx.incognito,
        cookieStoreId: tabCtx.cookieStoreId,
        mediaKind: "ytdlp",
      });
      return { ok: accepted, accepted };
    }

    if (msg.type === "mdm:captureMedia") {
      const url = typeof msg.url === "string" ? msg.url : "";
      if (!url || !isHttpUrl(url)) return { ok: false, error: "invalid_url" };
      const tabCtx = await resolveTabContext(tabId);
      if (tabCtx.incognito && !settings.allowIncognito) {
        return { ok: false, error: "incognito_blocked" };
      }
      const extras = mediaSniffer.getCaptureExtras(tabId, url);
      const cached = requestCache.getByUrl(url, Date.now(), {
        incognito: tabCtx.incognito,
        cookieStoreId: tabCtx.cookieStoreId,
      });
      const accepted = await sendCapture({
        url,
        filename: msg.filename || filenameFromUrl(url),
        referrer: extras.referrer || (cached && cached.referer) || tabCtx.url || "",
        origin: (cached && cached.origin) || "",
        authorization: (cached && cached.authorization) || "",
        sentCookieHeader: (cached && cached.cookie) || "",
        initiatorUrl: tabCtx.url || extras.referrer || "",
        tabId,
        incognito: tabCtx.incognito,
        cookieStoreId: tabCtx.cookieStoreId,
        mediaKind: msg.mediaKind || extras.mediaKind,
        manifestBody: extras.manifestBody,
        subtitles: extras.subtitles,
      });
      return { ok: accepted, accepted };
    }

    if (msg.type === "mdm:hideOverlaySite") {
      const host = normalizeHost((sender.tab && sender.tab.url) || "");
      if (host) {
        const nextList = Array.from(new Set([...(settings.overlayHiddenSites || []), host]));
        await saveSettings({ overlayHiddenSites: nextList }, { pushNative: false });
      }
      return { ok: true };
    }

    if (msg.type === "mdm:disableOverlay") {
      await saveSettings({ showVideoOverlay: false }, { pushNative: false });
      return { ok: true };
    }
  }

  // Remaining messages are restricted to popup / extension pages.
  if (!isExtensionSender(sender)) {
    return { ok: false, error: "forbidden" };
  }

  if (msg.type === "mdm:getState") {
    const tabId = typeof msg.tabId === "number" ? msg.tabId : -1;
    const listed = tabId >= 0 ? mediaSniffer.listTabMedia(tabId) : { media: [], subtitles: [] };
    return {
      ok: true,
      settings,
      native: nativeClient.getStatus(),
      media: listed.media,
      subtitles: listed.subtitles,
    };
  }

  if (msg.type === "mdm:saveSettings") {
    const saved = await saveSettings(msg.settings || {});
    return { ok: true, settings: saved };
  }

  if (msg.type === "mdm:toggleSiteExclude") {
    const host = normalizeHost(msg.host || msg.url || "");
    if (!host) return { ok: false, error: "invalid_host" };
    const nextList = new Set(settings.excludedSites);
    let excluded = false;
    if (nextList.has(host)) {
      nextList.delete(host);
    } else {
      nextList.add(host);
      excluded = true;
    }
    const saved = await saveSettings({ excludedSites: Array.from(nextList) });
    return { ok: true, excluded, settings: saved };
  }

  if (msg.type === "mdm:listTabMedia") {
    const tabId = typeof msg.tabId === "number" ? msg.tabId : -1;
    const listed = tabId >= 0 ? mediaSniffer.listTabMedia(tabId) : { media: [], subtitles: [] };
    return { ok: true, ...listed };
  }

  if (msg.type === "mdm:clearMedia") {
    const tabId = typeof msg.tabId === "number" ? msg.tabId : -1;
    if (tabId >= 0) mediaSniffer.clearMedia(tabId);
    return { ok: true };
  }

  if (msg.type === "mdm:listDownloads") {
    const reply = await nativeClient.send({ type: "listDownloads", limit: 20 }, { timeoutMs: 4000, noLaunch: true });
    return {
      ok: Boolean(reply && reply.ok),
      downloads: reply && Array.isArray(reply.downloads) ? reply.downloads : [],
      error: reply && reply.error ? reply.error : null,
    };
  }

  if (msg.type === "mdm:downloadAction") {
    const id = typeof msg.id === "string" ? msg.id : "";
    const action = typeof msg.action === "string" ? msg.action.trim().toLowerCase() : "";
    if (!id || !ALLOWED_DOWNLOAD_ACTIONS.has(action)) return { ok: false, error: "invalid_action" };
    const reply = await nativeClient.send({ type: "downloadAction", id, action }, { timeoutMs: 4000, noLaunch: true });
    return { ok: Boolean(reply && reply.ok), error: reply && reply.error ? reply.error : null };
  }

  if (msg.type === "mdm:getDiagnostics") {
    return {
      ok: true,
      extensionVersion: EXTENSION_VERSION,
      native: nativeClient.getStatus(),
      rules: settings,
    };
  }

  if (msg.type === "mdm:captureMedia") {
    const tabId = typeof msg.tabId === "number" ? msg.tabId : (sender && sender.tab && typeof sender.tab.id === "number" ? sender.tab.id : -1);
    const url = typeof msg.url === "string" ? msg.url : "";
    if (!url || !isHttpUrl(url)) return { ok: false, error: "invalid_url" };
    const tabCtx = await resolveTabContext(tabId);
    if (tabCtx.incognito && !settings.allowIncognito) {
      return { ok: false, error: "incognito_blocked" };
    }
    const extras = mediaSniffer.getCaptureExtras(tabId, url);
    const cached = requestCache.getByUrl(url, Date.now(), {
      incognito: tabCtx.incognito,
      cookieStoreId: tabCtx.cookieStoreId,
    });
    const accepted = await sendCapture({
      url,
      filename: msg.filename || filenameFromUrl(url),
      referrer: extras.referrer || (cached && cached.referer) || tabCtx.url || "",
      origin: (cached && cached.origin) || "",
      authorization: (cached && cached.authorization) || "",
      sentCookieHeader: (cached && cached.cookie) || "",
      initiatorUrl: tabCtx.url || extras.referrer || "",
      tabId,
      incognito: tabCtx.incognito,
      cookieStoreId: tabCtx.cookieStoreId,
      mediaKind: msg.mediaKind || extras.mediaKind,
      manifestBody: extras.manifestBody,
      subtitles: extras.subtitles,
    });
    return { ok: accepted, accepted };
  }

  if (msg.type === "mdm:captureBatch") {
    const tabId = typeof msg.tabId === "number" ? msg.tabId : -1;
    const tabCtx = await resolveTabContext(tabId);
    if (tabCtx.incognito && !settings.allowIncognito) {
      return { ok: false, error: "incognito_blocked" };
    }
    const rawItems = Array.isArray(msg.items) ? msg.items : [];
    const prepared = [];
    for (const item of rawItems) {
      if (!item || typeof item.url !== "string" || !isHttpUrl(item.url)) continue;
      let cookies = "";
      if (!isAccountLockUrl(item.url)) {
        const gathered = await gatherCookiesForDownload({
          cookiesApi: api.cookies,
          url: item.url,
          initiatorUrl: item.referrer || tabCtx.url || "",
          incognito: tabCtx.incognito,
          cookieStoreId: tabCtx.cookieStoreId,
        });
        cookies = gathered.cookies || "";
      }
      prepared.push({
        url: item.url,
        filename: item.filename || filenameFromUrl(item.url),
        referrer: item.referrer || tabCtx.url || "",
        cookies: cookies || undefined,
        tabId: tabId >= 0 ? tabId : undefined,
        incognito: tabCtx.incognito,
        silentAdd: true,
      });
    }

    const chunks = chunkBatchItems(prepared, MAX_BATCH_CHUNK_BYTES);
    let sent = 0;
    let accepted = 0;
    for (const chunk of chunks) {
      sent += chunk.length;
      const reply = await nativeClient.send({
        type: "captureBatch",
        items: chunk,
      });
      if (reply && reply.ok && reply.accepted) {
        const count = typeof reply.acceptedCount === "number" ? reply.acceptedCount : chunk.length;
        accepted += count;
      }
    }
    return { ok: accepted > 0, sent, accepted, chunks: chunks.length };
  }

  if (msg.type === "mdm:ping") {
    const reply = await nativeClient.probeHello({ forceProbe: true });
    return { ok: Boolean(reply && reply.ok), native: nativeClient.getStatus(), reply };
  }

  if (msg.type === "mdm:showApp") {
    const reply = await nativeClient.send({ type: "show" }, { timeoutMs: 5000, forceProbe: true });
    return { ok: Boolean(reply && reply.ok), reply };
  }

  return { ok: false, error: "unknown_type" };
}

if (api.runtime && api.runtime.onMessage) {
  api.runtime.onMessage.addListener((msg, sender, sendResponse) => {
    handleMessage(msg, sender)
      .then((res) => sendResponse(res))
      .catch((err) => sendResponse({ ok: false, error: err && err.message ? err.message : "handler_error" }));
    return true;
  });
}
})();
