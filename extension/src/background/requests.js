import {
  REQUEST_CACHE_TTL_MS,
  REQUEST_CACHE_MAX_ENTRIES,
  REQUEST_COMPLETED_RETENTION_MS,
} from "../shared/constants.js";
import { headerValue } from "../shared/rules.js";

function makeUrlContextKey(url, { incognito = false, cookieStoreId = null } = {}) {
  const ctx = cookieStoreId ? String(cookieStoreId) : (incognito ? "incognito" : "default");
  return `${ctx}\0${url}`;
}

export class RequestCache {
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

export function attachRequestListeners(webRequest, cache, isChromium) {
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
