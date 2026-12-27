(() => {
  "use strict";

  const extApi = globalThis.browser || globalThis.chrome;
  if (!extApi || !extApi.runtime || !extApi.storage) return;

  const SETTINGS_KEY = "mdmSettings";
  const MIN_W = 240;
  const MIN_H = 140;
  const HIDE_DELAY_MS = 2500;

  let settings = {
    showVideoOverlay: true,
    overlayHiddenSites: [],
    language: "system",
  };
  let lastRegisteredUrl = "";
  let lastRegisteredTitle = "";
  let activeHostEl = null;
  let activeVideo = null;
  let shadowRoot = null;
  let pillBtn = null;
  let menuEl = null;
  let menuOpen = false;
  let hideTimer = null;

  function isTr() {
    const l = String(settings.language || "system").toLowerCase();
    if (l === "tr") return true;
    if (l === "en") return false;
    return String(navigator.language || "").toLowerCase().startsWith("tr");
  }

  function currentHost() {
    return String(location.hostname || "").toLowerCase().replace(/^\.+|\.+$/g, "");
  }

  function isHiddenOnThisSite() {
    if (settings.showVideoOverlay === false) return true;
    const h = currentHost();
    if (!h) return true;
    const list = Array.isArray(settings.overlayHiddenSites) ? settings.overlayHiddenSites : [];
    return list.some((entry) => {
      const d = String(entry || "").toLowerCase().replace(/^\*\./, "").replace(/^\.+|\.+$/g, "");
      return d && (h === d || h.endsWith("." + d));
    });
  }

  function detectSupportedVideoSite(rawUrl) {
    try {
      const u = new URL(rawUrl);
      const h = u.hostname.toLowerCase();
      if (h === "youtu.be" && u.pathname.length > 1) return "youtube";
      if ((h === "youtube.com" || h.endsWith(".youtube.com")) &&
          (u.pathname === "/watch" && u.searchParams.has("v") || u.pathname.startsWith("/shorts/") || u.pathname.startsWith("/embed/"))) {
        return "youtube";
      }
      if ((h === "vimeo.com" || h.endsWith(".vimeo.com")) && /^\/\d+/.test(u.pathname)) return "vimeo";
      if ((h === "twitch.tv" || h.endsWith(".twitch.tv")) && (/^\/videos\/\d+/.test(u.pathname) || /\/clip\//.test(u.pathname))) {
        return "twitch";
      }
      if ((h === "dailymotion.com" || h.endsWith(".dailymotion.com")) && u.pathname.startsWith("/video/")) {
        return "dailymotion";
      }
    } catch {
      // ignore
    }
    return null;
  }

  function cleanPageTitle() {
    let t = String(document.title || "").trim();
    t = t.replace(/\s*-\s*YouTube$/i, "").replace(/^\(\d+\)\s*/, "").trim();
    return t || "video";
  }

  function registerPageVideoIfNeeded() {
    const site = detectSupportedVideoSite(location.href);
    if (!site) return;
    const title = cleanPageTitle();
    if (location.href === lastRegisteredUrl && title === lastRegisteredTitle) return;
    lastRegisteredUrl = location.href;
    lastRegisteredTitle = title;
    sendMsg({
      type: "mdm:registerPageVideo",
      url: location.href,
      title,
      site,
    });
  }

  function ensureOverlayUi() {
    if (activeHostEl) return;
    activeHostEl = document.createElement("div");
    activeHostEl.setAttribute("data-mdm-overlay", "1");
    activeHostEl.style.cssText =
      "position:fixed;z-index:2147483646;top:0;left:0;pointer-events:none;opacity:0;transition:opacity 160ms ease;";
    shadowRoot = activeHostEl.attachShadow({ mode: "closed" });

    // Strict RTX VSR / HDR guardrail: NO backdrop-filter and NO filter CSS anywhere.
    const style = document.createElement("style");
    style.textContent = `
      :host { all: initial; }
      .wrap {
        position: relative;
        font-family: "Segoe UI", system-ui, -apple-system, sans-serif;
        font-size: 12px;
        color: #f8fafc;
        pointer-events: auto;
      }
      .pill {
        display: inline-flex;
        align-items: center;
        gap: 6px;
        padding: 5px 10px;
        border-radius: 999px;
        border: 1px solid rgba(255,255,255,0.22);
        background: rgba(17,24,39,0.92);
        color: #ffffff;
        font-weight: 600;
        font-size: 12px;
        line-height: 1;
        cursor: pointer;
        box-shadow: 0 4px 14px rgba(0,0,0,0.38);
      }
      .pill:hover { background: rgba(37,99,235,0.96); border-color: rgba(147,197,253,0.7); }
      .dot {
        width: 8px; height: 8px; border-radius: 999px;
        background: #3b82f6;
        display: inline-block;
      }
      .menu {
        position: absolute;
        top: calc(100% + 6px);
        right: 0;
        width: 280px;
        max-height: 300px;
        overflow-y: auto;
        border-radius: 10px;
        border: 1px solid rgba(255,255,255,0.16);
        background: rgba(15,23,42,0.97);
        box-shadow: 0 10px 28px rgba(0,0,0,0.48);
        padding: 6px;
        display: none;
      }
      .menu.open { display: block; }
      .head {
        font-size: 11px;
        font-weight: 600;
        color: #94a3b8;
        padding: 4px 8px 6px;
        border-bottom: 1px solid rgba(255,255,255,0.08);
        margin-bottom: 4px;
      }
      .item {
        width: 100%;
        text-align: left;
        display: flex;
        flex-direction: column;
        gap: 2px;
        border: 0;
        border-radius: 7px;
        padding: 7px 8px;
        background: transparent;
        color: #f1f5f9;
        cursor: pointer;
        font-size: 12px;
      }
      .item:hover { background: rgba(37,99,235,0.35); }
      .item small { color: #93c5fd; font-size: 10.5px; }
      .empty {
        padding: 8px;
        color: #94a3b8;
        font-size: 11.5px;
      }
      .footer {
        display: flex;
        gap: 6px;
        margin-top: 6px;
        padding-top: 6px;
        border-top: 1px solid rgba(255,255,255,0.08);
      }
      .fbtn {
        flex: 1;
        border: 1px solid rgba(255,255,255,0.12);
        border-radius: 6px;
        padding: 5px 6px;
        background: rgba(30,41,59,0.9);
        color: #cbd5e1;
        font-size: 10.5px;
        cursor: pointer;
      }
      .fbtn:hover { background: rgba(51,65,85,0.95); color: #fff; }
    `;

    const wrap = document.createElement("div");
    wrap.className = "wrap";

    pillBtn = document.createElement("button");
    pillBtn.type = "button";
    pillBtn.className = "pill";
    const dot = document.createElement("span");
    dot.className = "dot";
    const label = document.createElement("span");
    label.textContent = "Downlark";
    pillBtn.append(dot, label);

    menuEl = document.createElement("div");
    menuEl.className = "menu";

    pillBtn.addEventListener("click", (ev) => {
      ev.stopPropagation();
      ev.preventDefault();
      if (menuOpen) {
        closeMenu();
      } else {
        openMenu();
      }
    });

    wrap.addEventListener("mouseenter", () => {
      if (hideTimer) {
        clearTimeout(hideTimer);
        hideTimer = null;
      }
      if (activeHostEl) activeHostEl.style.opacity = "1";
    });
    wrap.addEventListener("mouseleave", () => {
      if (!menuOpen) scheduleHide();
    });

    wrap.append(pillBtn, menuEl);
    shadowRoot.append(style, wrap);
    (document.documentElement || document.body).appendChild(activeHostEl);
  }

  function closeMenu() {
    menuOpen = false;
    if (menuEl) menuEl.classList.remove("open");
    scheduleHide();
  }

  function scheduleHide() {
    if (hideTimer) clearTimeout(hideTimer);
    hideTimer = setTimeout(() => {
      if (!menuOpen && activeHostEl) {
        activeHostEl.style.opacity = "0";
      }
    }, HIDE_DELAY_MS);
  }

  function positionOverlay(video) {
    if (!activeHostEl || !video) return;
    const rect = video.getBoundingClientRect();
    if (rect.width < MIN_W || rect.height < MIN_H || rect.bottom < 0 || rect.top > window.innerHeight) {
      activeHostEl.style.opacity = "0";
      return;
    }
    const top = Math.max(8, rect.top + 10);
    const left = Math.max(8, Math.min(window.innerWidth - 120, rect.right - 108));
    activeHostEl.style.top = `${Math.round(top)}px`;
    activeHostEl.style.left = `${Math.round(left)}px`;
  }

  function sendMsg(payload) {
    return new Promise((resolve) => {
      try {
        if (globalThis.browser && globalThis.browser.runtime && typeof globalThis.browser.runtime.sendMessage === "function") {
          Promise.resolve(globalThis.browser.runtime.sendMessage(payload))
            .then(resolve)
            .catch((err) => resolve({ ok: false, error: err && err.message ? err.message : "send_failed" }));
          return;
        }
        const maybePromise = extApi.runtime.sendMessage(payload);
        if (maybePromise && typeof maybePromise.then === "function") {
          maybePromise
            .then(resolve)
            .catch((err) => resolve({ ok: false, error: err && err.message ? err.message : "send_failed" }));
          return;
        }
        extApi.runtime.sendMessage(payload, (cbRes) => resolve(cbRes || null));
      } catch (err) {
        resolve({ ok: false, error: err && err.message ? err.message : "send_failed" });
      }
    });
  }

  function showMenuNotice(text, isError = false) {
    if (!menuEl) return;
    menuEl.textContent = "";
    const box = document.createElement("div");
    box.className = "empty";
    box.style.color = isError ? "#fca5a5" : "#86efac";
    box.style.fontWeight = "600";
    box.textContent = text;
    menuEl.appendChild(box);
  }

  async function sendCaptureWithFeedback(payload) {
    const tr = isTr();
    showMenuNotice(tr ? "Downlark'a gönderiliyor…" : "Sending to Downlark…", false);
    const res = await sendMsg(payload);
    if (res && res.ok) {
      showMenuNotice(tr ? "Downlark'a gönderildi ✓" : "Sent to Downlark ✓", false);
      setTimeout(() => closeMenu(), 900);
    } else {
      const reason = res && res.error ? String(res.error) : "";
      const msg = reason === "incognito_blocked"
        ? (tr ? "Gizli sekme yakalaması kapalı." : "Incognito capture is disabled.")
        : reason
          ? (tr ? `Gönderilemedi: ${reason}` : `Failed: ${reason}`)
          : (tr ? "Downlark uygulamasına ulaşılamadı." : "Could not reach Downlark desktop app.");
      showMenuNotice(msg, true);
      setTimeout(() => {
        if (menuOpen) closeMenu();
      }, 2500);
    }
  }

  async function openMenu() {
    if (!menuEl) return;
    menuOpen = true;
    menuEl.classList.add("open");
    menuEl.textContent = "";

    const tr = isTr();
    const head = document.createElement("div");
    head.className = "head";
    head.textContent = tr ? "Downlark ile İndir" : "Download with Downlark";
    menuEl.appendChild(head);

    let added = 0;
    const site = detectSupportedVideoSite(location.href);
    if (site) {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "item";
      const strong = document.createElement("span");
      strong.textContent = cleanPageTitle().slice(0, 56);
      const sub = document.createElement("small");
      sub.textContent = tr ? `${site.toUpperCase()} · Kalite seç / indir` : `${site.toUpperCase()} · Select quality / download`;
      btn.append(strong, sub);
      btn.addEventListener("click", async (ev) => {
        ev.stopPropagation();
        await sendCaptureWithFeedback({
          type: "mdm:capturePageVideo",
          url: location.href,
          title: cleanPageTitle(),
          site,
        });
      });
      menuEl.appendChild(btn);
      added += 1;
    }

    const listed = await sendMsg({ type: "mdm:listTabMedia" });
    const mediaItems = listed && Array.isArray(listed.media) ? listed.media : [];
    for (const m of mediaItems) {
      if (site && m.url === location.href) continue;
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "item";
      const nameSpan = document.createElement("span");
      nameSpan.textContent = String(m.filename || m.mediaKind || "video").slice(0, 48);
      const meta = document.createElement("small");
      const parts = [String(m.mediaKind || "video").toUpperCase()];
      if (m.qualityLabel) parts.push(m.qualityLabel);
      if (m.fileSize && m.fileSize > 0) {
        parts.push(`${(m.fileSize / (1024 * 1024)).toFixed(1)} MB`);
      }
      meta.textContent = parts.join(" · ");
      btn.append(nameSpan, meta);
      btn.addEventListener("click", async (ev) => {
        ev.stopPropagation();
        await sendCaptureWithFeedback({
          type: "mdm:captureMedia",
          url: m.url,
          filename: m.filename,
          mediaKind: m.mediaKind,
        });
      });
      menuEl.appendChild(btn);
      added += 1;
    }

    if (added === 0 && activeVideo && activeVideo.currentSrc && /^https?:/i.test(activeVideo.currentSrc)) {
      const src = activeVideo.currentSrc;
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "item";
      const nameSpan = document.createElement("span");
      nameSpan.textContent = cleanPageTitle().slice(0, 48);
      const meta = document.createElement("small");
      meta.textContent = "HTML5 VIDEO";
      btn.append(nameSpan, meta);
      btn.addEventListener("click", async (ev) => {
        ev.stopPropagation();
        await sendCaptureWithFeedback({
          type: "mdm:captureMedia",
          url: src,
          filename: `${cleanPageTitle()}.mp4`,
          mediaKind: "video",
        });
      });
      menuEl.appendChild(btn);
      added += 1;
    }

    if (added === 0) {
      const empty = document.createElement("div");
      empty.className = "empty";
      empty.textContent = tr ? "Henüz akış yakalanmadı." : "No stream detected yet.";
      menuEl.appendChild(empty);
    }

    const footer = document.createElement("div");
    footer.className = "footer";
    const hideSite = document.createElement("button");
    hideSite.type = "button";
    hideSite.className = "fbtn";
    hideSite.textContent = tr ? "Bu sitede gizle" : "Hide on site";
    hideSite.addEventListener("click", async (ev) => {
      ev.stopPropagation();
      await sendMsg({ type: "mdm:hideOverlaySite", host: currentHost() });
      removeOverlay();
    });
    const disableAll = document.createElement("button");
    disableAll.type = "button";
    disableAll.className = "fbtn";
    disableAll.textContent = tr ? "Butonu kapat" : "Turn off";
    disableAll.addEventListener("click", async (ev) => {
      ev.stopPropagation();
      await sendMsg({ type: "mdm:disableOverlay" });
      removeOverlay();
    });
    footer.append(hideSite, disableAll);
    menuEl.appendChild(footer);
  }

  function removeOverlay() {
    menuOpen = false;
    if (hideTimer) {
      clearTimeout(hideTimer);
      hideTimer = null;
    }
    if (activeHostEl) {
      activeHostEl.remove();
      activeHostEl = null;
      shadowRoot = null;
      pillBtn = null;
      menuEl = null;
    }
  }

  function showForVideo(video) {
    if (isHiddenOnThisSite()) {
      removeOverlay();
      return;
    }
    const rect = video.getBoundingClientRect();
    if (rect.width < MIN_W || rect.height < MIN_H) return;
    activeVideo = video;
    ensureOverlayUi();
    positionOverlay(video);
    if (activeHostEl) activeHostEl.style.opacity = "1";
    scheduleHide();
  }

  function onPointerMove(ev) {
    if (isHiddenOnThisSite()) return;
    if (menuOpen) return;
    const x = ev.clientX;
    const y = ev.clientY;
    const videos = document.querySelectorAll("video");
    for (const v of videos) {
      const r = v.getBoundingClientRect();
      if (r.width < MIN_W || r.height < MIN_H) continue;
      if (x >= r.left && x <= r.right && y >= r.top && y <= r.bottom) {
        showForVideo(v);
        return;
      }
    }
  }

  async function init() {
    try {
      const stored = await extApi.storage.local.get(SETTINGS_KEY);
      if (stored && stored[SETTINGS_KEY]) {
        settings = { ...settings, ...stored[SETTINGS_KEY] };
      }
    } catch {
      // ignore
    }

    if (extApi.storage.onChanged) {
      extApi.storage.onChanged.addListener((changes, area) => {
        if (area === "local" && changes[SETTINGS_KEY] && changes[SETTINGS_KEY].newValue) {
          settings = { ...settings, ...changes[SETTINGS_KEY].newValue };
          if (isHiddenOnThisSite()) removeOverlay();
        }
      });
    }

    registerPageVideoIfNeeded();
    window.addEventListener("yt-navigate-finish", () => setTimeout(registerPageVideoIfNeeded, 600), true);
    window.addEventListener("popstate", () => setTimeout(registerPageVideoIfNeeded, 600), true);
    setInterval(registerPageVideoIfNeeded, 3000);

    document.addEventListener("mousemove", onPointerMove, { passive: true });
    document.addEventListener("click", (ev) => {
      if (menuOpen && activeHostEl && ev.target !== activeHostEl) {
        closeMenu();
      }
    }, true);
    window.addEventListener("scroll", () => {
      if (activeVideo && activeHostEl && activeHostEl.style.opacity === "1") {
        positionOverlay(activeVideo);
      }
    }, { passive: true });
  }

  init();
})();
