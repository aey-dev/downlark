(() => {
"use strict";

// --- src/shared/i18n.js ---
const STRINGS = Object.freeze({
  tr: {
    connected: "Bağlı",
    disconnected: "Uygulamaya bağlı değil",
    openApp: "Aç",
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
    videoOverlay: "Video üstü hover indirme butonu",
    videoOverlaySub: "Video oynatıcının sağ üstünde hızlı Downlark butonu göster",
    activeSite: "Aktif site",
    exclude: "Hariç tut",
    unexclude: "Hariç tutmayı kaldır",
    excludedSitesTitle: "Hariç tutulan siteler",
    addSitePlaceholder: "ornek.com",
    add: "Ekle",
    remove: "Sil",
    minSizeKb: "Minimum boyut (KB)",
    save: "Kaydet",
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
    diagTitle: "Bağlantı Tanılama",
    diagHost: "Native Host",
    diagLastPing: "Son ping",
    diagVersion: "Sürüm",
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
    connected: "Connected",
    disconnected: "Desktop app not connected",
    openApp: "Open",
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
    videoOverlay: "On-video hover download button",
    videoOverlaySub: "Show a quick Downlark button on the top-right of video players",
    activeSite: "Active site",
    exclude: "Exclude",
    unexclude: "Re-enable",
    excludedSitesTitle: "Excluded sites",
    addSitePlaceholder: "example.com",
    add: "Add",
    remove: "Remove",
    minSizeKb: "Minimum size (KB)",
    save: "Save",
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
    diagTitle: "Connection Diagnostics",
    diagHost: "Native Host",
    diagLastPing: "Last ping",
    diagVersion: "Version",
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

// --- src/popup/popup.js ---
const api = globalThis.browser ?? globalThis.chrome;

const statusText = document.getElementById("statusText");
const showAppBtn = document.getElementById("showAppBtn");
const tabButtons = Array.from(document.querySelectorAll(".tab-btn"));
const tabPanels = Array.from(document.querySelectorAll(".tab-panel"));
const refreshDownloadsBtn = document.getElementById("refreshDownloadsBtn");
const downloadsList = document.getElementById("downloadsList");
const clearMediaBtn = document.getElementById("clearMediaBtn");
const mediaCount = document.getElementById("mediaCount");
const mediaList = document.getElementById("mediaList");
const collectBtn = document.getElementById("collectBtn");
const sendBatchBtn = document.getElementById("sendBatchBtn");
const batchCount = document.getElementById("batchCount");
const batchCats = document.getElementById("batchCats");
const batchTools = document.getElementById("batchTools");
const batchFilter = document.getElementById("batchFilter");
const selectAllBatch = document.getElementById("selectAllBatch");
const batchList = document.getElementById("batchList");
const enabledToggle = document.getElementById("enabledToggle");
const holdToggle = document.getElementById("holdToggle");
const incognitoToggle = document.getElementById("incognitoToggle");
const overlayToggle = document.getElementById("overlayToggle");
const langSelect = document.getElementById("langSelect");

// Store builds ship without the on-video overlay, so its setting is hidden there.
// Firefox may report absolute script URLs, hence endsWith.
const hasVideoOverlay = api.runtime
  .getManifest()
  .content_scripts.some((cs) => cs.js.some((js) => js.endsWith("content/video-overlay.js")));
if (!hasVideoOverlay) overlayToggle?.closest("label")?.classList.add("hidden");
const activeHostEl = document.getElementById("activeHost");
const excludeSiteBtn = document.getElementById("excludeSiteBtn");
const sizeForm = document.getElementById("sizeForm");
const minSizeInput = document.getElementById("minSizeInput");
const addSiteForm = document.getElementById("addSiteForm");
const addSiteInput = document.getElementById("addSiteInput");
const excludedList = document.getElementById("excludedList");
const testConnBtn = document.getElementById("testConnBtn");
const diagRows = document.getElementById("diagRows");
const feedback = document.getElementById("feedback");

let activeTab = null;
let activeHost = "";
let activeCategory = "all";
let currentNative = null;
let currentSettings = {
  enabled: true,
  minSizeKb: 0,
  excludedSites: [],
  allowIncognito: false,
  holdToCapture: false,
  language: "system",
};
let collectedItems = [];
let selectedUrls = new Set();
let s = getStrings("system");

function setFeedback(text, kind = "info") {
  feedback.textContent = text || "";
  feedback.classList.remove("is-error", "is-ok");
  if (kind === "error") feedback.classList.add("is-error");
  else if (kind === "ok") feedback.classList.add("is-ok");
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

async function sendMsg(msg) {
  try {
    return await api.runtime.sendMessage(msg);
  } catch (err) {
    return { ok: false, error: err && err.message ? err.message : "send_failed" };
  }
}

function applyLocale() {
  s = getStrings(currentSettings.language);
  showAppBtn.textContent = s.openApp;
  document.getElementById("tabBtnDownloads").textContent = s.tabDownloads;
  const tabMedia = document.getElementById("tabBtnMedia");
  tabMedia.textContent = s.tabMedia + " ";
  tabMedia.appendChild(mediaCount);
  document.getElementById("tabBtnBatch").textContent = s.tabBatch;
  document.getElementById("tabBtnSettings").textContent = s.tabSettings;
  document.getElementById("lblDownloadsTitle").textContent = s.tabDownloads;
  document.getElementById("lblMediaTitle").textContent = s.tabMedia;
  clearMediaBtn.textContent = s.clear;
  document.getElementById("lblBatchTitle").textContent = s.tabBatch;
  collectBtn.textContent = s.collectLinks;
  batchFilter.placeholder = s.batchFilter;
  document.getElementById("lblSelectAll").textContent = s.selectAll;
  document.getElementById("lblCaptureEnabled").textContent = s.captureEnabled;
  document.getElementById("lblCaptureEnabledSub").textContent = s.captureEnabledSub;
  document.getElementById("lblHoldAlt").textContent = s.holdAlt;
  document.getElementById("lblHoldAltSub").textContent = s.holdAltSub;
  document.getElementById("lblIncognito").textContent = s.incognito;
  document.getElementById("lblIncognitoSub").textContent = s.incognitoSub;
  document.getElementById("lblVideoOverlay").textContent = s.videoOverlay;
  document.getElementById("lblVideoOverlaySub").textContent = s.videoOverlaySub;
  document.getElementById("lblLanguage").textContent = s.language;
  document.getElementById("optLangSystem").textContent = s.langSystem;
  document.getElementById("lblMinSize").textContent = s.minSizeKb;
  document.getElementById("btnSaveSize").textContent = s.save;
  document.getElementById("lblActiveSite").textContent = s.activeSite;
  document.getElementById("lblExcludedTitle").textContent = s.excludedSitesTitle;
  addSiteInput.placeholder = s.addSitePlaceholder;
  document.getElementById("btnAddSite").textContent = s.add;
  document.getElementById("lblDiagTitle").textContent = s.diagTitle;
  testConnBtn.textContent = s.diagRefresh;
}

function switchTab(name) {
  for (const btn of tabButtons) {
    const active = btn.dataset.tab === name;
    btn.classList.toggle("is-active", active);
    btn.setAttribute("aria-selected", active ? "true" : "false");
  }
  for (const panel of tabPanels) {
    panel.classList.toggle("hidden", panel.dataset.panel !== name);
  }
  if (name === "downloads") loadDownloads();
  if (name === "settings") renderDiagnostics(currentNative);
}

for (const btn of tabButtons) {
  btn.addEventListener("click", () => switchTab(btn.dataset.tab));
}

function renderStatus(native) {
  currentNative = native || null;
  if (native && native.connected) {
    statusText.className = "status-pill status-ok";
    statusText.textContent = native.version ? `${s.connected} · v${native.version}` : s.connected;
  } else {
    statusText.className = "status-pill status-off";
    statusText.textContent = s.disconnected;
  }
  renderDiagnostics(native);
}

function renderDiagnostics(native) {
  diagRows.textContent = "";
  const rows = [
    [s.diagHost, native && native.connected ? s.connected : s.disconnected],
    [s.diagVersion, (native && native.version) || "—"],
    [s.diagLastPing, native && native.lastSeenAt ? new Date(native.lastSeenAt).toLocaleTimeString() : s.never],
  ];
  if (native && native.error) {
    rows.push([s.diagError, native.error]);
  }
  for (const [k, v] of rows) {
    const div = document.createElement("div");
    div.className = "diag-row";
    const span = document.createElement("span");
    span.textContent = k;
    const strong = document.createElement("strong");
    strong.textContent = v;
    div.appendChild(span);
    div.appendChild(strong);
    diagRows.appendChild(div);
  }
}

function renderExcludedList() {
  excludedList.textContent = "";
  const list = Array.isArray(currentSettings.excludedSites) ? currentSettings.excludedSites : [];
  for (const site of list) {
    const row = document.createElement("div");
    row.className = "excluded-row";
    const name = document.createElement("span");
    name.textContent = site;
    const rm = document.createElement("button");
    rm.type = "button";
    rm.className = "btn-link";
    rm.textContent = s.remove;
    rm.addEventListener("click", () => {
      const next = list.filter((x) => x !== site);
      savePatch({ excludedSites: next });
    });
    row.appendChild(name);
    row.appendChild(rm);
    excludedList.appendChild(row);
  }
}

function renderSettings(settings) {
  currentSettings = settings || currentSettings;
  applyLocale();
  enabledToggle.checked = currentSettings.enabled !== false;
  holdToggle.checked = currentSettings.holdToCapture === true;
  incognitoToggle.checked = currentSettings.allowIncognito === true;
  if (overlayToggle) overlayToggle.checked = currentSettings.showVideoOverlay !== false;
  langSelect.value = currentSettings.language || "system";
  minSizeInput.value = String(Number(currentSettings.minSizeKb) || 0);

  if (activeHost) {
    const excluded = hostExcluded(activeHost, currentSettings.excludedSites);
    excludeSiteBtn.disabled = false;
    excludeSiteBtn.textContent = excluded ? s.unexclude : s.exclude;
    excludeSiteBtn.classList.toggle("is-excluded", excluded);
  } else {
    excludeSiteBtn.disabled = true;
    excludeSiteBtn.textContent = s.exclude;
    excludeSiteBtn.classList.remove("is-excluded");
  }
  renderExcludedList();
}

function renderDownloads(items) {
  const list = Array.isArray(items) ? items : [];
  downloadsList.textContent = "";
  if (list.length === 0) {
    const p = document.createElement("p");
    p.className = "empty";
    p.textContent = s.downloadsEmpty;
    downloadsList.appendChild(p);
    return;
  }

  for (const d of list) {
    const row = document.createElement("div");
    row.className = "dl-item";

    const top = document.createElement("div");
    top.className = "dl-top";
    const title = document.createElement("div");
    title.className = "media-title";
    title.title = d.filename || d.id;
    title.textContent = d.filename || d.id;
    const tag = document.createElement("span");
    tag.className = "kind-tag";
    tag.textContent = d.status || "";
    top.appendChild(title);
    top.appendChild(tag);
    row.appendChild(top);

    const total = Number(d.totalSize) || 0;
    const done = Number(d.downloaded) || 0;
    const pct = total > 0 ? Math.min(100, Math.round((done / total) * 100)) : 0;
    if (d.status !== "completed" && total > 0) {
      const track = document.createElement("div");
      track.className = "progress-track";
      const fill = document.createElement("div");
      fill.className = "progress-fill";
      fill.style.width = `${pct}%`;
      track.appendChild(fill);
      row.appendChild(track);
    }

    const meta = document.createElement("div");
    meta.className = "media-meta";
    const parts = [];
    if (total > 0) parts.push(`${formatBytes(done)} / ${formatBytes(total)} (${pct}%)`);
    else if (done > 0) parts.push(formatBytes(done));
    if (Number(d.speedBps) > 0) parts.push(`${formatBytes(d.speedBps)}/s`);
    meta.textContent = parts.join(" · ");
    row.appendChild(meta);

    const actions = document.createElement("div");
    actions.className = "dl-actions";
    const addAct = (label, action) => {
      const b = document.createElement("button");
      b.type = "button";
      b.className = "btn-secondary btn-mini";
      b.textContent = label;
      b.addEventListener("click", async () => {
        await sendMsg({ type: "mdm:downloadAction", id: d.id, action });
        setTimeout(loadDownloads, 150);
      });
      actions.appendChild(b);
    };

    if (d.status === "downloading" || d.status === "queued") {
      addAct(s.pause, "pause");
      addAct(s.cancel, "cancel");
    } else if (d.status === "paused" || d.status === "error") {
      addAct(s.resume, "resume");
    } else if (d.status === "completed") {
      addAct(s.open, "open");
      addAct(s.reveal, "reveal");
    }
    row.appendChild(actions);
    downloadsList.appendChild(row);
  }
}

async function loadDownloads() {
  const res = await sendMsg({ type: "mdm:listDownloads" });
  if (res && res.ok) {
    renderDownloads(res.downloads);
  } else {
    renderDownloads([]);
  }
}

function renderMedia(items) {
  const list = Array.isArray(items) ? items : [];
  mediaCount.textContent = String(list.length);
  mediaList.textContent = "";

  if (list.length === 0) {
    const p = document.createElement("p");
    p.className = "empty";
    p.textContent = s.mediaEmpty;
    mediaList.appendChild(p);
    return;
  }

  for (const item of list) {
    const row = document.createElement("div");
    row.className = "media-item";

    const info = document.createElement("div");
    info.className = "media-info";

    const title = document.createElement("div");
    title.className = "media-title";
    title.title = item.url;
    title.textContent = item.filename || item.url;

    const meta = document.createElement("div");
    meta.className = "media-meta";

    const tag = document.createElement("span");
    tag.className = `kind-tag ${item.mediaKind || "video"}`;
    tag.textContent = (item.mediaKind || "video").toUpperCase();
    meta.appendChild(tag);

    if (item.qualityLabel) {
      const q = document.createElement("span");
      q.className = "kind-tag";
      q.textContent = item.qualityLabel;
      meta.appendChild(q);
    }
    if (item.fileSize) {
      const sz = document.createElement("span");
      sz.textContent = formatBytes(item.fileSize);
      meta.appendChild(sz);
    }
    if (item.hasManifest) {
      const m = document.createElement("span");
      m.textContent = s.cached;
      meta.appendChild(m);
    }
    if (item.subtitleCount > 0) {
      const sub = document.createElement("span");
      sub.textContent = s.subtitleCount(item.subtitleCount);
      meta.appendChild(sub);
    }

    info.appendChild(title);
    info.appendChild(meta);

    const acts = document.createElement("div");
    acts.className = "media-actions";

    const copyBtn = document.createElement("button");
    copyBtn.type = "button";
    copyBtn.className = "btn-secondary btn-mini";
    copyBtn.textContent = s.copy;
    copyBtn.addEventListener("click", async () => {
      try {
        await navigator.clipboard.writeText(item.url);
        setFeedback(s.copied, "ok");
      } catch {
        setFeedback(item.url);
      }
    });

    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "btn-primary btn-mini";
    btn.textContent = s.download;
    btn.addEventListener("click", async () => {
      btn.disabled = true;
      const res = await sendMsg({
        type: "mdm:captureMedia",
        tabId: activeTab ? activeTab.id : -1,
        url: item.url,
        filename: item.filename,
        mediaKind: item.mediaKind,
      });
      btn.disabled = false;
      if (res && res.ok) {
        setFeedback(s.mediaSent, "ok");
      } else {
        setFeedback(res && res.error === "incognito_blocked" ? s.incognitoBlocked : s.mediaSendError, "error");
      }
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

function renderBatchCategoryChips() {
  const defs = [
    ["all", s.catAll],
    ["video", s.catVideo],
    ["audio", s.catAudio],
    ["archive", s.catArchive],
    ["document", s.catDocument],
    ["image", s.catImage],
    ["other", s.catOther],
  ];
  batchCats.textContent = "";
  for (const [key, label] of defs) {
    const count = key === "all"
      ? collectedItems.length
      : collectedItems.filter((i) => (i.category || "other") === key).length;
    if (key !== "all" && count === 0) continue;
    const chip = document.createElement("button");
    chip.type = "button";
    chip.className = `cat-chip${activeCategory === key ? " is-active" : ""}`;
    chip.textContent = `${label} (${count})`;
    chip.addEventListener("click", () => {
      activeCategory = key;
      renderBatch();
    });
    batchCats.appendChild(chip);
  }
}

function syncSelectAllCheckbox(visible) {
  if (visible.length === 0) {
    selectAllBatch.checked = false;
    selectAllBatch.indeterminate = false;
    return;
  }
  const checkedCount = visible.filter((i) => selectedUrls.has(i.url)).length;
  selectAllBatch.checked = checkedCount === visible.length;
  selectAllBatch.indeterminate = checkedCount > 0 && checkedCount < visible.length;
}

function renderBatch() {
  const visible = filteredBatchItems();
  batchCount.textContent = String(visible.length);
  batchList.textContent = "";

  const hasItems = collectedItems.length > 0;
  batchCount.classList.toggle("hidden", !hasItems);
  sendBatchBtn.classList.toggle("hidden", !hasItems);
  batchCats.classList.toggle("hidden", !hasItems);
  batchTools.classList.toggle("hidden", !hasItems);
  batchList.classList.toggle("hidden", !hasItems);
  sendBatchBtn.textContent = s.sendSelected(selectedUrls.size);
  sendBatchBtn.disabled = selectedUrls.size === 0;

  if (!hasItems) return;
  renderBatchCategoryChips();
  syncSelectAllCheckbox(visible);

  const fragment = document.createDocumentFragment();
  for (const item of visible.slice(0, 250)) {
    const row = document.createElement("label");
    row.className = "batch-item";

    const cb = document.createElement("input");
    cb.type = "checkbox";
    cb.checked = selectedUrls.has(item.url);
    cb.addEventListener("change", () => {
      if (cb.checked) selectedUrls.add(item.url);
      else selectedUrls.delete(item.url);
      sendBatchBtn.textContent = s.sendSelected(selectedUrls.size);
      sendBatchBtn.disabled = selectedUrls.size === 0;
      syncSelectAllCheckbox(visible);
    });

    const name = document.createElement("span");
    name.title = item.url;
    name.textContent = item.filename || item.url;

    const cat = document.createElement("small");
    cat.className = "muted";
    cat.textContent = item.category || "other";

    row.appendChild(cb);
    row.appendChild(name);
    row.appendChild(cat);
    fragment.appendChild(row);
  }
  batchList.appendChild(fragment);
}

async function savePatch(patch) {
  const res = await sendMsg({ type: "mdm:saveSettings", settings: patch });
  if (res && res.ok) {
    renderSettings(res.settings);
    setFeedback(s.settingsSaved, "ok");
  } else {
    setFeedback(s.settingsSaveError, "error");
  }
}

enabledToggle.addEventListener("change", () => savePatch({ enabled: enabledToggle.checked }));
holdToggle.addEventListener("change", () => savePatch({ holdToCapture: holdToggle.checked }));
incognitoToggle.addEventListener("change", () => savePatch({ allowIncognito: incognitoToggle.checked }));
if (overlayToggle) overlayToggle.addEventListener("change", () => savePatch({ showVideoOverlay: overlayToggle.checked }));
langSelect.addEventListener("change", () => savePatch({ language: langSelect.value }));

sizeForm.addEventListener("submit", (event) => {
  event.preventDefault();
  const kb = Math.max(0, Math.floor(Number(minSizeInput.value) || 0));
  minSizeInput.value = String(kb);
  savePatch({ minSizeKb: kb });
});

addSiteForm.addEventListener("submit", (event) => {
  event.preventDefault();
  const raw = addSiteInput.value.trim();
  if (!raw) return;
  const host = hostFromUrl(/^https?:\/\//i.test(raw) ? raw : `https://${raw}`);
  if (!host) return;
  const next = Array.from(new Set([...(currentSettings.excludedSites || []), host]));
  addSiteInput.value = "";
  savePatch({ excludedSites: next });
});

excludeSiteBtn.addEventListener("click", async () => {
  if (!activeHost) return;
  const res = await sendMsg({ type: "mdm:toggleSiteExclude", host: activeHost });
  if (res && res.ok) {
    renderSettings(res.settings);
    setFeedback(s.settingsSaved, "ok");
  }
});

showAppBtn.addEventListener("click", async () => {
  const res = await sendMsg({ type: "mdm:showApp" });
  if (res && res.ok) setFeedback(s.appOpening, "ok");
  else setFeedback(s.appNoReply, "error");
});

refreshDownloadsBtn.addEventListener("click", () => loadDownloads());

clearMediaBtn.addEventListener("click", async () => {
  if (!activeTab || typeof activeTab.id !== "number") return;
  await sendMsg({ type: "mdm:clearMedia", tabId: activeTab.id });
  renderMedia([]);
});

testConnBtn.addEventListener("click", async () => {
  const ping = await sendMsg({ type: "mdm:ping" });
  if (ping && ping.native) renderStatus(ping.native);
});

collectBtn.addEventListener("click", async () => {
  if (!activeTab || activeTab.id == null) return;
  collectBtn.disabled = true;
  setFeedback(s.scanningPage);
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
    setFeedback(merged.length > 0 ? s.linksFound(merged.length) : s.noLinksFound, merged.length > 0 ? "ok" : "info");
  } catch {
    setFeedback(s.collectError, "error");
  } finally {
    collectBtn.disabled = false;
  }
});

batchFilter.addEventListener("input", renderBatch);

selectAllBatch.addEventListener("change", () => {
  const visible = filteredBatchItems();
  for (const item of visible) {
    if (selectAllBatch.checked) selectedUrls.add(item.url);
    else selectedUrls.delete(item.url);
  }
  renderBatch();
});

sendBatchBtn.addEventListener("click", async () => {
  const toSend = collectedItems.filter((item) => selectedUrls.has(item.url));
  if (toSend.length === 0) return;
  sendBatchBtn.disabled = true;
  setFeedback(s.sendingBatch(toSend.length));
  const res = await sendMsg({
    type: "mdm:captureBatch",
    tabId: activeTab ? activeTab.id : -1,
    items: toSend,
  });
  sendBatchBtn.disabled = selectedUrls.size === 0;
  if (res && res.ok) {
    setFeedback(s.batchSent(res.accepted, res.sent, res.chunks), "ok");
  } else {
    setFeedback(res && res.error === "incognito_blocked" ? s.incognitoBlocked : s.batchError, "error");
  }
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
  if (state && state.ok) {
    renderSettings(state.settings);
    renderStatus(state.native);
    renderMedia(state.media);
  } else {
    applyLocale();
  }

  await loadDownloads();

  const ping = await sendMsg({ type: "mdm:ping" });
  if (ping && ping.native) {
    renderStatus(ping.native);
  }
}

init();
})();
