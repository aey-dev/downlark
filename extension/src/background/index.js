import {
  DEFAULT_SETTINGS,
  EXTENSION_VERSION,
  SETTINGS_STORAGE_KEY,
  PENDING_DEDUP_TTL_MS,
  MAX_PLAYLIST_BYTES,
  MAX_BATCH_CHUNK_BYTES,
} from "../shared/constants.js";
import {
  filenameFromDisposition,
  filenameFromUrl,
  headerValue,
  isAccountLockUrl,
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
const requestCache = new RequestCache();
const bypassTracker = new BypassTracker();
const mediaSniffer = new MediaSniffer();
const pendingTracker = new PendingTracker();

const nativeClient = createNativeClient({
  runtime: api.runtime,
  alarms: api.alarms,
  action: api.action,
  extensionVersion: EXTENSION_VERSION,
});

function sanitizeSettings(raw) {
  const input = raw && typeof raw === "object" ? raw : {};
  const excluded = Array.isArray(input.excludedSites)
    ? Array.from(new Set(input.excludedSites.map((s) => normalizeHost(s)).filter(Boolean)))
    : [];
  const minSizeKb = Number(input.minSizeKb);
  return {
    enabled: input.enabled !== false,
    minSizeKb: Number.isFinite(minSizeKb) && minSizeKb > 0 ? Math.floor(minSizeKb) : 0,
    excludedSites: excluded,
    allowIncognito: input.allowIncognito === true,
    holdToCapture: input.holdToCapture === true,
  };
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

async function saveSettings(next) {
  settings = sanitizeSettings({ ...settings, ...next });
  try {
    if (api.storage && api.storage.local) {
      await api.storage.local.set({ [SETTINGS_STORAGE_KEY]: settings });
    }
  } catch {
    // Ignore storage write error.
  }
  return settings;
}

const startupGate = loadSettings().finally(() => {
  nativeClient.startWatchdog();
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

  const { cookies, finalUrlCookies } = await gatherCookiesForDownload({
    cookiesApi: api.cookies,
    url: url || effectiveUrl,
    finalUrl: finalUrl && finalUrl !== url ? finalUrl : "",
    initiatorUrl: initiatorUrl || referrer || "",
    sentHeader: isAccountLockUrl(url || effectiveUrl) ? "" : sentCookieHeader,
    incognito,
    cookieStoreId,
  });

  const payload = {
    type: "capture",
    url: effectiveUrl,
    originalUrl: originalUrl || (url && url !== effectiveUrl ? url : undefined),
    finalUrl: finalUrl && finalUrl !== url ? finalUrl : undefined,
    filename: filename || filenameFromUrl(effectiveUrl),
    fileSize: typeof fileSize === "number" && fileSize > 0 ? Math.floor(fileSize) : undefined,
    contentType: contentType || undefined,
    cookies: cookies || undefined,
    finalUrlCookies: finalUrlCookies || undefined,
    referrer: referrer || undefined,
    origin: origin || undefined,
    authorization: isAccountLockUrl(effectiveUrl) ? undefined : (authorization || undefined),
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
      if (details && details.type !== "main_frame") {
        mediaSniffer.observeResponse(details, { holdForBody: false });
      }
      mediaSniffer.attachFirefoxFilter(api.webRequest, details);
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
      if (!bypassTracker.shouldAllowCapture(details.url, { holdToCapture: settings.holdToCapture })) {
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
        mediaSniffer.observeResponse(details, { holdForBody: true });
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
  if (!sender) return false;
  if (!sender.tab) return true;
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
    bypassTracker.record({
      url: msg.url,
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
    if (tabId < 0 || typeof msg.url !== "string" || !/^https?:/i.test(msg.url)) {
      return { ok: false };
    }
    if (!isValidM3u8Body(msg.body, MAX_PLAYLIST_BYTES)) {
      return { ok: false };
    }
    const stored = mediaSniffer.recordPlaylistBody(tabId, msg.url, msg.body);
    return { ok: stored };
  }

  if (msg.type === "mdm:subtitle") {
    const tabId = sender && sender.tab ? sender.tab.id : -1;
    if (tabId < 0) return { ok: false };
    const stored = mediaSniffer.recordSubtitle(tabId, {
      label: msg.label,
      lang: msg.lang,
      url: msg.url,
      vtt: msg.vtt,
    });
    return { ok: stored };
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

  if (msg.type === "mdm:captureMedia") {
    const tabId = typeof msg.tabId === "number" ? msg.tabId : -1;
    const url = typeof msg.url === "string" ? msg.url : "";
    if (!url || !/^https?:/i.test(url)) return { ok: false, error: "invalid_url" };
    const tabCtx = await resolveTabContext(tabId);
    if (tabCtx.incognito && !settings.allowIncognito) {
      return { ok: false, error: "incognito_blocked" };
    }
    const extras = mediaSniffer.getCaptureExtras(tabId, url);
    const cached = requestCache.getByUrl(url);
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
    const prepared = rawItems
      .filter((item) => item && typeof item.url === "string" && /^https?:/i.test(item.url))
      .map((item) => ({
        url: item.url,
        filename: item.filename || filenameFromUrl(item.url),
        referrer: item.referrer || tabCtx.url || "",
        tabId: tabId >= 0 ? tabId : undefined,
        incognito: tabCtx.incognito,
        silentAdd: true,
      }));

    const chunks = chunkBatchItems(prepared, MAX_BATCH_CHUNK_BYTES);
    let sent = 0;
    let accepted = 0;
    for (const chunk of chunks) {
      sent += chunk.length;
      const reply = await nativeClient.send({
        type: "captureBatch",
        items: chunk,
      });
      if (reply && reply.ok) {
        accepted += chunk.length;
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
