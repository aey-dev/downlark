import {
  DEFAULT_SETTINGS,
  EXTENSION_VERSION,
  SETTINGS_STORAGE_KEY,
  PENDING_DEDUP_TTL_MS,
  MAX_PLAYLIST_BYTES,
  MAX_BATCH_CHUNK_BYTES,
} from "../shared/constants.js";
import { getStrings } from "../shared/i18n.js";
import {
  filenameFromDisposition,
  filenameFromUrl,
  headerValue,
  isAccountLockUrl,
  isDashRequest,
  isPlaylistRequest,
  isSiteExcluded,
  isValidM3u8Body,
  normalizeHost,
  shouldCaptureHeaders,
} from "../shared/rules.js";
import { api, IS_CHROMIUM, IS_FIREFOX } from "./api.js";
import { BypassTracker } from "./bypass.js";
import {
  PendingTracker,
  chunkBatchItems,
  dropBrowserCopy,
  gatherCookiesForDownload,
} from "./downloads.js";
import { MediaSniffer } from "./media-sniffer.js";
import { createNativeClient } from "./native.js";
import { RequestCache, attachRequestListeners } from "./requests.js";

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
