(() => {
  "use strict";
  const api = globalThis.browser ?? globalThis.chrome;

  const statusText = document.getElementById("statusText");
  const showAppBtn = document.getElementById("showAppBtn");
  const enabledToggle = document.getElementById("enabledToggle");
  const holdToggle = document.getElementById("holdToggle");
  const incognitoToggle = document.getElementById("incognitoToggle");
  const activeHostEl = document.getElementById("activeHost");
  const excludeSiteBtn = document.getElementById("excludeSiteBtn");
  const sizeForm = document.getElementById("sizeForm");
  const minSizeInput = document.getElementById("minSizeInput");
  const mediaCount = document.getElementById("mediaCount");
  const mediaList = document.getElementById("mediaList");
  const collectBtn = document.getElementById("collectBtn");
  const sendBatchBtn = document.getElementById("sendBatchBtn");
  const batchCount = document.getElementById("batchCount");
  const batchTools = document.getElementById("batchTools");
  const batchFilter = document.getElementById("batchFilter");
  const selectAllBatch = document.getElementById("selectAllBatch");
  const batchList = document.getElementById("batchList");
  const feedback = document.getElementById("feedback");

  let activeTab = null;
  let activeHost = "";
  let currentSettings = {
    enabled: true,
    minSizeKb: 0,
    excludedSites: [],
    allowIncognito: false,
    holdToCapture: false,
  };
  let collectedItems = [];
  let selectedUrls = new Set();

  function setFeedback(text, isError = false) {
    feedback.textContent = text || "";
    feedback.style.color = isError ? "#fca5a5" : "#98a2b3";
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

  function renderStatus(native) {
    if (native && native.connected) {
      statusText.className = "status-pill status-ok";
      statusText.textContent = native.version ? `Bağlı · v${native.version}` : "Bağlı";
    } else {
      statusText.className = "status-pill status-off";
      statusText.textContent = "Uygulamaya bağlı değil";
    }
  }

  function renderSettings(settings) {
    currentSettings = settings || currentSettings;
    enabledToggle.checked = currentSettings.enabled !== false;
    holdToggle.checked = currentSettings.holdToCapture === true;
    incognitoToggle.checked = currentSettings.allowIncognito === true;
    minSizeInput.value = String(Number(currentSettings.minSizeKb) || 0);

    if (activeHost) {
      const excluded = hostExcluded(activeHost, currentSettings.excludedSites);
      excludeSiteBtn.disabled = false;
      excludeSiteBtn.textContent = excluded ? "Hariç tutmayı kaldır" : "Hariç tut";
      excludeSiteBtn.classList.toggle("is-excluded", excluded);
    } else {
      excludeSiteBtn.disabled = true;
      excludeSiteBtn.textContent = "Hariç tut";
      excludeSiteBtn.classList.remove("is-excluded");
    }
  }

  function renderMedia(items) {
    const list = Array.isArray(items) ? items : [];
    mediaCount.textContent = String(list.length);
    mediaList.textContent = "";

    if (list.length === 0) {
      const p = document.createElement("p");
      p.className = "empty";
      p.textContent = "Bu sekmede henüz HLS, DASH veya video akışı algılanmadı.";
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

      if (item.hasManifest) {
        const m = document.createElement("span");
        m.textContent = "Önbellekli";
        meta.appendChild(m);
      }
      if (item.subtitleCount > 0) {
        const s = document.createElement("span");
        s.textContent = `${item.subtitleCount} altyazı`;
        meta.appendChild(s);
      }

      info.appendChild(title);
      info.appendChild(meta);

      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "btn-secondary";
      btn.textContent = "İndir";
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
          setFeedback("Medya uygulamaya gönderildi.");
        } else {
          setFeedback(res && res.error === "incognito_blocked" ? "Gizli sekme yakalaması kapalı." : "Medya gönderilemedi.", true);
        }
      });

      row.appendChild(info);
      row.appendChild(btn);
      mediaList.appendChild(row);
    }
  }

  function filteredBatchItems() {
    const q = (batchFilter.value || "").trim().toLowerCase();
    if (!q) return collectedItems;
    return collectedItems.filter(
      (item) => item.url.toLowerCase().includes(q) || (item.filename || "").toLowerCase().includes(q)
    );
  }

  function renderBatch() {
    const visible = filteredBatchItems();
    batchCount.textContent = String(visible.length);
    batchList.textContent = "";

    const hasItems = collectedItems.length > 0;
    batchCount.classList.toggle("hidden", !hasItems);
    sendBatchBtn.classList.toggle("hidden", !hasItems);
    batchTools.classList.toggle("hidden", !hasItems);
    batchList.classList.toggle("hidden", !hasItems);
    sendBatchBtn.textContent = `Gönder (${selectedUrls.size})`;
    sendBatchBtn.disabled = selectedUrls.size === 0;

    if (!hasItems) return;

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
        sendBatchBtn.textContent = `Gönder (${selectedUrls.size})`;
        sendBatchBtn.disabled = selectedUrls.size === 0;
      });

      const name = document.createElement("span");
      name.title = item.url;
      name.textContent = item.filename || item.url;

      row.appendChild(cb);
      row.appendChild(name);
      fragment.appendChild(row);
    }
    batchList.appendChild(fragment);
  }

  async function savePatch(patch) {
    const res = await sendMsg({ type: "mdm:saveSettings", settings: patch });
    if (res && res.ok) {
      renderSettings(res.settings);
      setFeedback("Ayarlar kaydedildi.");
    } else {
      setFeedback("Ayarlar kaydedilemedi.", true);
    }
  }

  enabledToggle.addEventListener("change", () => savePatch({ enabled: enabledToggle.checked }));
  holdToggle.addEventListener("change", () => savePatch({ holdToCapture: holdToggle.checked }));
  incognitoToggle.addEventListener("change", () => savePatch({ allowIncognito: incognitoToggle.checked }));

  sizeForm.addEventListener("submit", (event) => {
    event.preventDefault();
    const kb = Math.max(0, Math.floor(Number(minSizeInput.value) || 0));
    minSizeInput.value = String(kb);
    savePatch({ minSizeKb: kb });
  });

  excludeSiteBtn.addEventListener("click", async () => {
    if (!activeHost) return;
    const res = await sendMsg({ type: "mdm:toggleSiteExclude", host: activeHost });
    if (res && res.ok) {
      renderSettings(res.settings);
      setFeedback(res.excluded ? `${activeHost} hariç tutuldu.` : `${activeHost} yeniden etkin.`);
    }
  });

  showAppBtn.addEventListener("click", async () => {
    const res = await sendMsg({ type: "mdm:showApp" });
    if (res && res.ok) {
      setFeedback("Uygulama açılıyor.");
    } else {
      setFeedback("Uygulama yanıt vermedi.", true);
    }
  });

  collectBtn.addEventListener("click", async () => {
    if (!activeTab || activeTab.id == null) return;
    collectBtn.disabled = true;
    setFeedback("Sayfa taranıyor…");
    try {
      const results = await api.scripting.executeScript({
        target: { tabId: activeTab.id },
        files: ["content/collector.js"],
      });
      const items = Array.isArray(results) && results[0] && Array.isArray(results[0].result)
        ? results[0].result
        : [];
      collectedItems = items;
      selectedUrls = new Set(items.map((item) => item.url));
      selectAllBatch.checked = true;
      renderBatch();
      setFeedback(items.length > 0 ? `${items.length} bağlantı bulundu.` : "Bağlantı bulunamadı.");
    } catch {
      setFeedback("Bu sayfada bağlantı toplanamadı.", true);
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
    setFeedback(`${toSend.length} bağlantı gönderiliyor…`);
    const res = await sendMsg({
      type: "mdm:captureBatch",
      tabId: activeTab ? activeTab.id : -1,
      items: toSend,
    });
    sendBatchBtn.disabled = selectedUrls.size === 0;
    if (res && res.ok) {
      setFeedback(`${res.accepted}/${res.sent} bağlantı gönderildi (${res.chunks} parça).`);
    } else {
      setFeedback(res && res.error === "incognito_blocked" ? "Gizli sekme yakalaması kapalı." : "Toplu gönderim başarısız.", true);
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
    }

    const ping = await sendMsg({ type: "mdm:ping" });
    if (ping && ping.native) {
      renderStatus(ping.native);
    }
  }

  init();
})();
