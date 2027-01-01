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

// --- src/shared/page.js ---
// Small helpers shared by the popup and the options page.

const api = globalThis.browser ?? globalThis.chrome;

async function sendMsg(msg) {
  try {
    return (await api.runtime.sendMessage(msg)) || { ok: false, error: "empty_reply" };
  } catch (err) {
    return { ok: false, error: err && err.message ? err.message : "send_failed" };
  }
}

// Store builds ship without the on-video overlay, so its settings are hidden there.
// Firefox may report absolute script URLs, hence endsWith.
function hasVideoOverlay() {
  return api.runtime
    .getManifest()
    .content_scripts.some((cs) => cs.js.some((js) => js.endsWith("content/video-overlay.js")));
}

function applyI18n(s, lang) {
  document.documentElement.lang = lang;
  for (const el of document.querySelectorAll("[data-i18n]")) {
    el.textContent = s[el.dataset.i18n];
  }
  for (const el of document.querySelectorAll("[data-i18n-label]")) {
    el.setAttribute("aria-label", s[el.dataset.i18nLabel]);
    el.title = s[el.dataset.i18nLabel];
  }
  for (const el of document.querySelectorAll("[data-i18n-placeholder]")) {
    el.placeholder = s[el.dataset.i18nPlaceholder];
  }
}

function setFeedback(el, text, kind = "info") {
  el.textContent = text || "";
  el.classList.toggle("is-error", kind === "error");
  el.classList.toggle("is-ok", kind === "ok");
}

// --- src/popup/popup.js ---
const RETRY_DELAYS_MS = [3000, 6000, 12000, 30000];

const byId = (id) => document.getElementById(id);
const statusText = byId("statusText");
const versionNote = byId("versionNote");
const helpCard = byId("helpCard");
const helpOpenBtn = byId("helpOpenBtn");
const retryBtn = byId("retryBtn");
const tabButtons = Array.from(document.querySelectorAll(".tab-btn"));
const downloadsList = byId("downloadsList");
const mediaCount = byId("mediaCount");
const mediaList = byId("mediaList");
const collectBtn = byId("collectBtn");
const sendBatchBtn = byId("sendBatchBtn");
const batchCount = byId("batchCount");
const batchCats = byId("batchCats");
const batchTools = byId("batchTools");
const batchFilter = byId("batchFilter");
const selectAllBatch = byId("selectAllBatch");
const batchList = byId("batchList");
const enabledToggle = byId("enabledToggle");
const activeHostEl = byId("activeHost");
const excludeSiteBtn = byId("excludeSiteBtn");
const feedback = byId("feedback");

let activeTab = null;
let activeHost = "";
let activeCategory = "all";
let currentNative = null;
let probed = false;
let currentSettings = { enabled: true, excludedSites: [], language: "system" };
let currentMedia = [];
let currentDownloads = null; // null until the app has answered once
let downloadsFailed = false;
let collectedItems = [];
let selectedUrls = new Set();
let retryTimer = null;
let retryCount = 0;
let s = getStrings("system");

const say = (text, kind) => setFeedback(feedback, text, kind);

function element(tag, className, text) {
  const el = document.createElement(tag);
  if (className) el.className = className;
  if (text !== undefined) el.textContent = text;
  return el;
}

function button(className, text, onClick) {
  const el = element("button", className, text);
  el.type = "button";
  el.addEventListener("click", onClick);
  return el;
}

function formatBytes(bytes) {
  const n = Number(bytes);
  if (!Number.isFinite(n) || n <= 0) return "";
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
  if (n < 1024 * 1024 * 1024) return `${(n / (1024 * 1024)).toFixed(1)} MB`;
  return `${(n / (1024 * 1024 * 1024)).toFixed(2)} GB`;
}

function hostFromUrl(url) {
  try {
    const parsed = new URL(url);
    if (parsed.protocol !== "http:" && parsed.protocol !== "https:") return "";
    return parsed.hostname.toLowerCase();
  } catch {
    return "";
  }
}

function hostExcluded(host, list) {
  if (!host || !Array.isArray(list)) return false;
  return list.some((entry) => host === entry || host.endsWith("." + entry));
}

function renderAll() {
  s = getStrings(currentSettings.language);
  applyI18n(s, resolveLang(currentSettings.language));
  renderSettings();
  renderStatus();
  renderDownloads();
  renderMedia();
  renderBatch();
}

function switchTab(name) {
  for (const btn of tabButtons) {
    const active = btn.dataset.tab === name;
    btn.setAttribute("aria-selected", active ? "true" : "false");
    btn.tabIndex = active ? 0 : -1;
    byId(btn.getAttribute("aria-controls")).classList.toggle("hidden", !active);
  }
  say("");
  if (name === "downloads" && currentNative && currentNative.connected) loadDownloads();
}

tabButtons.forEach((btn, index) => {
  btn.addEventListener("click", () => switchTab(btn.dataset.tab));
  btn.addEventListener("keydown", (event) => {
    const last = tabButtons.length - 1;
    const target = {
      ArrowRight: index === last ? 0 : index + 1,
      ArrowLeft: index === 0 ? last : index - 1,
      Home: 0,
      End: last,
    }[event.key];
    if (target === undefined) return;
    event.preventDefault();
    switchTab(tabButtons[target].dataset.tab);
    tabButtons[target].focus();
  });
});

function renderStatus() {
  const state = connectionState(currentNative, probed);
  const connected = state === "connected";
  const offline = !connected && state !== "checking";

  statusText.className = `status-pill${connected ? " status-ok" : offline ? " status-off" : ""}`;
  statusText.textContent = connected ? s.connected : offline ? s.disconnected : s.checking;

  helpCard.classList.toggle("hidden", !offline);
  document.body.classList.toggle("offline", offline);
  if (offline) {
    const [title, body] = s.help[state];
    byId("helpTitle").textContent = title;
    byId("helpBody").textContent = body;
    // Opening the app goes through the native host, so it needs a working one.
    helpOpenBtn.classList.toggle("hidden", state !== "appUnavailable");
  }

  const skew = connected ? versionSkew(EXTENSION_VERSION, currentNative.version) : null;
  versionNote.classList.toggle("hidden", !skew);
  versionNote.textContent = skew ? s[skew](EXTENSION_VERSION, currentNative.version) : "";
}

// Records what the background knows; while disconnected it asks again, ever more slowly.
async function applyNative(native) {
  const wasConnected = Boolean(currentNative && currentNative.connected);
  currentNative = native || null;
  renderStatus();
  const connected = Boolean(currentNative && currentNative.connected);
  clearTimeout(retryTimer);
  if (connected) {
    retryCount = 0;
    if (!wasConnected || currentDownloads === null) await loadDownloads();
  } else if (probed) {
    renderDownloads();
    const delay = RETRY_DELAYS_MS[Math.min(retryCount, RETRY_DELAYS_MS.length - 1)];
    retryCount += 1;
    retryTimer = setTimeout(ping, delay);
  }
}

async function ping() {
  const res = await sendMsg({ type: "mdm:ping" });
  probed = true;
  await applyNative(res.native || { connected: false, error: res.error });
}

function renderSettings() {
  enabledToggle.checked = currentSettings.enabled !== false;
  const excluded = hostExcluded(activeHost, currentSettings.excludedSites);
  excludeSiteBtn.disabled = !activeHost;
  excludeSiteBtn.textContent = excluded ? s.unexclude : s.exclude;
  excludeSiteBtn.classList.toggle("is-excluded", excluded);
}

const STATUS_TONE = {
  downloading: "is-active",
  completed: "is-done",
  error: "is-error",
  failed: "is-error",
};

async function runDownloadAction(id, action) {
  const res = await sendMsg({ type: "mdm:downloadAction", id, action });
  if (res.ok) say("");
  else say(s[actionErrorKey(res.error)], "error");
  setTimeout(loadDownloads, 150);
}

function renderDownloads() {
  downloadsList.textContent = "";
  const connected = Boolean(currentNative && currentNative.connected);
  let note = "";
  if (probed && !connected) note = s.downloadsOffline;
  else if (downloadsFailed) note = s.downloadsError;
  else if (currentDownloads === null) note = s.downloadsLoading;
  else if (currentDownloads.length === 0) note = s.downloadsEmpty;
  if (note) {
    downloadsList.appendChild(element("p", "empty", note));
    return;
  }

  for (const d of currentDownloads) {
    const row = element("div", "dl-item");

    const top = element("div", "dl-top");
    const title = element("div", "media-title", d.filename || d.id);
    title.title = d.filename || d.id;
    top.appendChild(title);
    top.appendChild(element("span", `kind-tag ${STATUS_TONE[d.status] || ""}`, s.statuses[d.status] || s.statuses.unknown));
    row.appendChild(top);

    const total = Number(d.totalSize) || 0;
    const done = Number(d.downloaded) || 0;
    const pct = total > 0 ? Math.min(100, Math.round((done / total) * 100)) : 0;
    if (d.status !== "completed" && total > 0) {
      const track = element("div", "progress-track");
      const fill = element("div", "progress-fill");
      fill.style.width = `${pct}%`;
      track.appendChild(fill);
      row.appendChild(track);
    }

    // The app sends this already translated into its own language.
    if (d.error && (d.status === "error" || d.status === "failed")) {
      row.appendChild(element("p", "dl-error", d.error));
    }

    const parts = [];
    if (d.status === "completed") parts.push(formatBytes(total || done));
    else if (total > 0) parts.push(`${formatBytes(done) || "0 B"} / ${formatBytes(total)} (${pct}%)`);
    else if (done > 0) parts.push(formatBytes(done));
    if (d.status === "downloading" && Number(d.speedBps) > 0) parts.push(`${formatBytes(d.speedBps)}/s`);

    const bottom = element("div", "dl-bottom");
    bottom.appendChild(element("div", "media-meta", parts.filter(Boolean).join(" · ")));
    const actions = element("div", "dl-actions");
    const addAct = (label, action) => {
      actions.appendChild(button("btn-secondary btn-mini", label, () => runDownloadAction(d.id, action)));
    };
    if (d.status === "downloading" || d.status === "queued") {
      addAct(s.pause, "pause");
      addAct(s.cancel, "cancel");
    } else if (d.status === "paused" || d.status === "error" || d.status === "failed") {
      addAct(s.resume, "resume");
    } else if (d.status === "completed") {
      addAct(s.open, "open");
      addAct(s.reveal, "reveal");
    }
    bottom.appendChild(actions);
    row.appendChild(bottom);
    downloadsList.appendChild(row);
  }
}

async function loadDownloads() {
  const res = await sendMsg({ type: "mdm:listDownloads" });
  downloadsFailed = !res.ok;
  if (res.ok) currentDownloads = res.downloads || [];
  renderDownloads();
  // A failed request may mean the app has gone away.
  if (!res.ok && currentNative && currentNative.connected) {
    const state = await sendMsg({ type: "mdm:getState", tabId: -1 });
    if (state.ok && state.native && !state.native.connected) await applyNative(state.native);
  }
}

function renderMedia() {
  const list = Array.isArray(currentMedia) ? currentMedia : [];
  mediaCount.textContent = String(list.length);
  mediaCount.classList.toggle("hidden", list.length === 0);
  mediaList.textContent = "";

  if (list.length === 0) {
    mediaList.appendChild(element("p", "empty", s.mediaEmpty));
    return;
  }

  for (const item of list) {
    const row = element("div", "media-item");
    const info = element("div", "media-info");
    const title = element("div", "media-title", item.filename || item.url);
    title.title = item.url;

    const meta = element("div", "media-meta");
    const kind = item.mediaKind || "video";
    const kindLabel = { hls: "HLS", dash: "DASH", audio: s.catAudio }[kind] || s.catVideo;
    meta.appendChild(element("span", "kind-tag", kindLabel));
    if (item.qualityLabel) meta.appendChild(element("span", "kind-tag", item.qualityLabel));
    if (item.fileSize) meta.appendChild(element("span", "", formatBytes(item.fileSize)));
    if (item.hasManifest) meta.appendChild(element("span", "", s.cached));
    if (item.subtitleCount > 0) meta.appendChild(element("span", "", s.subtitleCount(item.subtitleCount)));
    info.appendChild(title);
    info.appendChild(meta);

    const acts = element("div", "media-actions");
    const copyBtn = button("btn-secondary btn-mini", s.copy, async () => {
      try {
        await navigator.clipboard.writeText(item.url);
        say(s.copied, "ok");
      } catch {
        say(s.copyFailed, "error");
      }
    });
    const btn = button("btn-primary btn-mini", s.download, async () => {
      btn.disabled = true;
      const res = await sendMsg({
        type: "mdm:captureMedia",
        tabId: activeTab ? activeTab.id : -1,
        url: item.url,
        filename: item.filename,
        mediaKind: item.mediaKind,
      });
      btn.disabled = false;
      if (res.ok) say(s.mediaSent, "ok");
      else say(res.error === "incognito_blocked" ? s.incognitoBlocked : s.mediaSendError, "error");
    });

    acts.appendChild(copyBtn);
    acts.appendChild(btn);
    row.appendChild(info);
    row.appendChild(acts);
    mediaList.appendChild(row);
  }
}

function filteredBatchItems() {
  const q = (batchFilter.value || "").trim().toLowerCase();
  return collectedItems.filter((item) => {
    if (activeCategory !== "all" && (item.category || "other") !== activeCategory) return false;
    if (!q) return true;
    return item.url.toLowerCase().includes(q) || (item.filename || "").toLowerCase().includes(q);
  });
}

function categoryLabels() {
  return {
    all: s.catAll,
    video: s.catVideo,
    audio: s.catAudio,
    archive: s.catArchive,
    document: s.catDocument,
    image: s.catImage,
    other: s.catOther,
  };
}

function renderBatchCategoryChips() {
  batchCats.textContent = "";
  for (const [key, label] of Object.entries(categoryLabels())) {
    const count = key === "all"
      ? collectedItems.length
      : collectedItems.filter((i) => (i.category || "other") === key).length;
    if (key !== "all" && count === 0) continue;
    const chip = button("cat-chip", `${label} (${count})`, () => {
      activeCategory = key;
      renderBatch();
    });
    chip.setAttribute("aria-pressed", activeCategory === key ? "true" : "false");
    batchCats.appendChild(chip);
  }
}

function syncSelection(visible) {
  sendBatchBtn.textContent = s.sendSelected(selectedUrls.size);
  sendBatchBtn.disabled = selectedUrls.size === 0;
  const checkedCount = visible.filter((i) => selectedUrls.has(i.url)).length;
  selectAllBatch.checked = visible.length > 0 && checkedCount === visible.length;
  selectAllBatch.indeterminate = checkedCount > 0 && checkedCount < visible.length;
}

function renderBatch() {
  const visible = filteredBatchItems();
  batchCount.textContent = String(visible.length);
  batchList.textContent = "";

  const hasItems = collectedItems.length > 0;
  for (const el of [batchCount, sendBatchBtn, batchCats, batchTools, batchList]) {
    el.classList.toggle("hidden", !hasItems);
  }
  if (!hasItems) return;
  renderBatchCategoryChips();
  syncSelection(visible);

  const labels = categoryLabels();
  const fragment = document.createDocumentFragment();
  for (const item of visible.slice(0, 250)) {
    const row = element("label", "batch-item");
    const cb = document.createElement("input");
    cb.type = "checkbox";
    cb.checked = selectedUrls.has(item.url);
    cb.addEventListener("change", () => {
      if (cb.checked) selectedUrls.add(item.url);
      else selectedUrls.delete(item.url);
      syncSelection(visible);
    });
    const name = element("span", "", item.filename || item.url);
    name.title = item.url;
    row.appendChild(cb);
    row.appendChild(name);
    row.appendChild(element("small", "muted", labels[item.category] || labels.other));
    fragment.appendChild(row);
  }
  batchList.appendChild(fragment);
}

function applySaved(res) {
  if (res.ok) {
    currentSettings = res.settings;
    renderAll();
    say(s.settingsSaved, "ok");
  } else {
    renderSettings();
    say(s.settingsSaveError, "error");
  }
}

enabledToggle.addEventListener("change", async () => {
  applySaved(await sendMsg({ type: "mdm:saveSettings", settings: { enabled: enabledToggle.checked } }));
});

excludeSiteBtn.addEventListener("click", async () => {
  if (!activeHost) return;
  applySaved(await sendMsg({ type: "mdm:toggleSiteExclude", host: activeHost }));
});

async function showApp() {
  const res = await sendMsg({ type: "mdm:showApp" });
  if (res.ok) say(s.appOpening, "ok");
  else say(s.appNoReply, "error");
  await ping();
}

byId("showAppBtn").addEventListener("click", showApp);
helpOpenBtn.addEventListener("click", showApp);

retryBtn.addEventListener("click", async () => {
  retryBtn.disabled = true;
  say("");
  await ping();
  retryBtn.disabled = false;
});

byId("openOptionsBtn").addEventListener("click", async () => {
  try {
    await api.runtime.openOptionsPage();
    window.close();
  } catch {
    say(s.optionsError, "error");
  }
});

byId("refreshDownloadsBtn").addEventListener("click", () => (currentNative?.connected ? loadDownloads() : ping()));

byId("clearMediaBtn").addEventListener("click", async () => {
  if (!activeTab || typeof activeTab.id !== "number") return;
  const res = await sendMsg({ type: "mdm:clearMedia", tabId: activeTab.id });
  if (!res.ok) {
    say(s.actionFailed, "error");
    return;
  }
  currentMedia = [];
  renderMedia();
});

collectBtn.addEventListener("click", async () => {
  if (!activeTab || activeTab.id == null) return;
  collectBtn.disabled = true;
  say(s.scanningPage);
  try {
    const results = await api.scripting.executeScript({
      target: { tabId: activeTab.id, allFrames: true },
      files: ["content/collector.js"],
    });
    const seen = new Set();
    const merged = [];
    if (Array.isArray(results)) {
      for (const frame of results) {
        if (!frame || !Array.isArray(frame.result)) continue;
        for (const item of frame.result) {
          if (!item || !item.url || seen.has(item.url)) continue;
          seen.add(item.url);
          merged.push(item);
        }
      }
    }
    collectedItems = merged;
    selectedUrls = new Set(merged.filter((item) => item.preselect).map((item) => item.url));
    activeCategory = "all";
    renderBatch();
    say(merged.length > 0 ? s.linksFound(merged.length) : s.noLinksFound, merged.length > 0 ? "ok" : "info");
  } catch {
    say(s.collectError, "error");
  } finally {
    collectBtn.disabled = false;
  }
});

batchFilter.addEventListener("input", renderBatch);

selectAllBatch.addEventListener("change", () => {
  for (const item of filteredBatchItems()) {
    if (selectAllBatch.checked) selectedUrls.add(item.url);
    else selectedUrls.delete(item.url);
  }
  renderBatch();
});

sendBatchBtn.addEventListener("click", async () => {
  const toSend = collectedItems.filter((item) => selectedUrls.has(item.url));
  if (toSend.length === 0) return;
  sendBatchBtn.disabled = true;
  say(s.sendingBatch(toSend.length));
  const res = await sendMsg({
    type: "mdm:captureBatch",
    tabId: activeTab ? activeTab.id : -1,
    items: toSend,
  });
  sendBatchBtn.disabled = selectedUrls.size === 0;
  if (res.ok) say(s.batchSent(res.accepted, res.sent, res.chunks), "ok");
  else say(res.error === "incognito_blocked" ? s.incognitoBlocked : s.batchError, "error");
});

async function init() {
  try {
    const tabs = await api.tabs.query({ active: true, currentWindow: true });
    activeTab = Array.isArray(tabs) && tabs[0] ? tabs[0] : null;
  } catch {
    activeTab = null;
  }
  activeHost = activeTab && activeTab.url ? hostFromUrl(activeTab.url) : "";
  activeHostEl.textContent = activeHost || "—";

  const state = await sendMsg({
    type: "mdm:getState",
    tabId: activeTab && typeof activeTab.id === "number" ? activeTab.id : -1,
  });
  if (state.ok) {
    currentSettings = state.settings;
    currentNative = state.native;
    currentMedia = state.media;
  }
  renderAll();
  document.body.classList.remove("booting");

  // The ping also brings the app's settings; follow them.
  api.storage?.onChanged?.addListener((changes, area) => {
    const next = changes[SETTINGS_STORAGE_KEY]?.newValue;
    if (area !== "local" || !next) return;
    const languageChanged = next.language !== currentSettings.language;
    currentSettings = next;
    if (languageChanged) renderAll();
    else renderSettings();
  });

  if (currentNative && currentNative.connected) loadDownloads();
  await ping();
}

init();
})();
