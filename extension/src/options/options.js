import { EXTENSION_VERSION, SETTINGS_STORAGE_KEY } from "../shared/constants.js";
import { connectionState, versionSkew } from "../shared/connection.js";
import { getStrings, resolveLang } from "../shared/i18n.js";
import { api, applyI18n, hasVideoOverlay, sendMsg, setFeedback } from "../shared/page.js";
import { normalizeSiteInput } from "../shared/site-input.js";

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
