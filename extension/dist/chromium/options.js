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

// --- src/shared/site-input.js ---
/** Host name from what a person typed (domain or URL); "" when it is not one. */
function normalizeSiteInput(input) {
  const raw = String(input || "").trim().replace(/^\*\./, "");
  if (!raw || /\s/.test(raw)) return "";
  try {
    const url = new URL(/^https?:\/\//i.test(raw) ? raw : `https://${raw}`);
    const host = url.hostname.toLowerCase().replace(/\.+$/, "");
    return host === "localhost" || host.startsWith("[") || /^[^.]+(\.[^.]+)+$/.test(host) ? host : "";
  } catch {
    return "";
  }
}

// --- src/options/options.js ---
const byId = (id) => document.getElementById(id);
const toggles = Array.from(document.querySelectorAll("input[data-key]"));
const minSizeInput = byId("minSizeInput");
const minSizeError = byId("minSizeError");
const langSelect = byId("langSelect");
const addSiteInput = byId("addSiteInput");
const addSiteError = byId("addSiteError");
const testConnBtn = byId("testConnBtn");
const feedback = byId("feedback");

let currentSettings = { excludedSites: [], overlayHiddenSites: [], language: "system" };
let currentNative = null;
let probed = false;
let feedbackTimer = null;
let s = getStrings("system");

function say(text, kind) {
  setFeedback(feedback, text, kind);
  clearTimeout(feedbackTimer);
  if (kind !== "error") feedbackTimer = setTimeout(() => setFeedback(feedback, ""), 2500);
}

function renderSiteList(list, sites, key) {
  list.textContent = "";
  if (sites.length === 0) {
    const empty = document.createElement("li");
    empty.className = "empty";
    empty.textContent = s.noSites;
    list.appendChild(empty);
    return;
  }
  for (const site of sites) {
    const row = document.createElement("li");
    const name = document.createElement("span");
    name.textContent = site;
    const remove = document.createElement("button");
    remove.type = "button";
    remove.className = "btn-link";
    remove.textContent = s.remove;
    remove.setAttribute("aria-label", `${s.remove}: ${site}`);
    remove.addEventListener("click", () => save({ [key]: sites.filter((x) => x !== site) }));
    row.appendChild(name);
    row.appendChild(remove);
    list.appendChild(row);
  }
}

function renderSettings() {
  s = getStrings(currentSettings.language);
  applyI18n(s, resolveLang(currentSettings.language));
  document.title = s.optionsTitle;
  for (const input of toggles) {
    // These default to on or off; match the background's sanitizer.
    const onByDefault = input.dataset.key === "enabled" || input.dataset.key === "showVideoOverlay";
    const value = currentSettings[input.dataset.key];
    input.checked = onByDefault ? value !== false : value === true;
  }
  if (document.activeElement !== minSizeInput) {
    minSizeInput.value = String(Number(currentSettings.minSizeKb) || 0);
    showSizeError(false);
  }
  langSelect.value = currentSettings.language || "system";
  renderSiteList(byId("excludedList"), currentSettings.excludedSites || [], "excludedSites");
  renderSiteList(byId("hiddenList"), currentSettings.overlayHiddenSites || [], "overlayHiddenSites");
  renderDiagnostics();
}

function renderDiagnostics() {
  const native = currentNative;
  const state = connectionState(native, probed);
  let summary = s.checking;
  if (state === "connected") summary = s.connected;
  else if (state !== "checking") summary = s.help[state][0];
  const version = (native && native.version) || "";
  const skew = versionSkew(EXTENSION_VERSION, version);
  const rows = [
    [s.diagHost, summary],
    [s.diagExtVersion, EXTENSION_VERSION],
    [s.diagVersion, version || "—"],
    [s.diagLastPing, native && native.lastSeenAt ? new Date(native.lastSeenAt).toLocaleTimeString(resolveLang(currentSettings.language)) : s.never],
  ];
  if (skew) rows.push([s.diagNote, s[skew](EXTENSION_VERSION, version)]);
  // The raw message is shown only here.
  if (native && native.error) rows.push([s.diagError, native.error]);

  const list = byId("diagRows");
  list.textContent = "";
  for (const [label, value] of rows) {
    const dt = document.createElement("dt");
    dt.textContent = label;
    const dd = document.createElement("dd");
    dd.textContent = value;
    list.appendChild(dt);
    list.appendChild(dd);
  }
}

async function save(patch) {
  const res = await sendMsg({ type: "mdm:saveSettings", settings: patch });
  if (res.ok) currentSettings = res.settings;
  renderSettings();
  if (res.ok) say(s.settingsSaved, "ok");
  else say(s.settingsSaveError, "error");
}

for (const input of toggles) {
  input.addEventListener("change", () => save({ [input.dataset.key]: input.checked }));
}
langSelect.addEventListener("change", () => save({ language: langSelect.value }));

function showSizeError(invalid) {
  minSizeError.hidden = !invalid;
  minSizeInput.setAttribute("aria-invalid", invalid ? "true" : "false");
}

minSizeInput.addEventListener("change", () => {
  const raw = minSizeInput.value.trim();
  const valid = /^\d+$/.test(raw) && Number.isSafeInteger(Number(raw));
  showSizeError(!valid);
  if (valid) save({ minSizeKb: Number(raw) });
});

function showSiteError(text) {
  addSiteError.textContent = text;
  addSiteError.hidden = !text;
  addSiteInput.setAttribute("aria-invalid", text ? "true" : "false");
}

addSiteInput.addEventListener("input", () => showSiteError(""));

byId("addSiteForm").addEventListener("submit", (event) => {
  event.preventDefault();
  const host = normalizeSiteInput(addSiteInput.value);
  const sites = currentSettings.excludedSites || [];
  if (!host) {
    showSiteError(s.invalidSite);
  } else if (sites.includes(host)) {
    showSiteError(s.siteExists);
  } else {
    showSiteError("");
    addSiteInput.value = "";
    save({ excludedSites: [...sites, host] });
  }
});

async function ping() {
  const res = await sendMsg({ type: "mdm:ping" });
  probed = true;
  currentNative = res.native || { connected: false, error: res.error };
  renderDiagnostics();
}

testConnBtn.addEventListener("click", async () => {
  testConnBtn.disabled = true;
  await ping();
  testConnBtn.disabled = false;
});

async function init() {
  const state = await sendMsg({ type: "mdm:getState", tabId: -1 });
  if (state.ok) {
    currentSettings = state.settings;
    currentNative = state.native;
  }
  if (!hasVideoOverlay()) {
    byId("overlayRow").classList.add("hidden");
    byId("hiddenSection").classList.add("hidden");
  }
  renderSettings();
  if (!state.ok) say(s.settingsLoadError, "error");
  document.body.classList.remove("booting");

  // The popup, the video overlay and the app can change settings meanwhile.
  api.storage?.onChanged?.addListener((changes, area) => {
    const next = changes[SETTINGS_STORAGE_KEY]?.newValue;
    if (area !== "local" || !next) return;
    currentSettings = next;
    renderSettings();
  });

  await ping();
}

init();
})();
