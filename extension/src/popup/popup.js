import { EXTENSION_VERSION, SETTINGS_STORAGE_KEY } from "../shared/constants.js";
import { actionErrorKey, connectionState, versionSkew } from "../shared/connection.js";
import { getStrings, resolveLang } from "../shared/i18n.js";
import { api, applyI18n, hasVideoOverlay, sendMsg, setFeedback } from "../shared/page.js";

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
