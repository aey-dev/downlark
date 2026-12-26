import {
  REQUEST_CACHE_TTL_MS,
  REQUEST_CACHE_MAX_ENTRIES,
  REQUEST_COMPLETED_RETENTION_MS,
} from "../shared/constants.js";
import { headerValue } from "../shared/rules.js";

export class RequestCache {
  constructor({
    ttlMs = REQUEST_CACHE_TTL_MS,
    maxEntries = REQUEST_CACHE_MAX_ENTRIES,
    completedRetentionMs = REQUEST_COMPLETED_RETENTION_MS,
  } = {}) {
    this.ttlMs = ttlMs;
    this.maxEntries = maxEntries;
    this.completedRetentionMs = completedRetentionMs;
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
    this.byUrl.delete(details.url);
    this.byUrl.set(details.url, entry);

    if (this.byRequestId.size > this.maxEntries || this.byUrl.size > this.maxEntries) {
      this.prune(now);
    }
  }

  recordRedirect(details, now = Date.now()) {
    if (!details || details.requestId == null) return;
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
        this.byUrl.set(details.redirectUrl, {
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
      this.byUrl.set(details.redirectUrl, stub);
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
    const urlEntry = this.byUrl.get(entry.url);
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

  getByUrl(url, now = Date.now()) {
    if (!url) return null;
    const entry = this.byUrl.get(url);
    if (!entry) return null;
    if (entry.expiresAt <= now) {
      this.byUrl.delete(url);
      return null;
    }
    return entry;
  }

  lookup(detailsOrUrl, now = Date.now()) {
    if (typeof detailsOrUrl === "string") {
      return this.getByUrl(detailsOrUrl, now);
    }
    if (!detailsOrUrl) return null;
    if (detailsOrUrl.requestId != null) {
      const byId = this.getByRequestId(detailsOrUrl.requestId, now);
      if (byId) return byId;
    }
    return this.getByUrl(detailsOrUrl.finalUrl || detailsOrUrl.url, now)
      || this.getByUrl(detailsOrUrl.url, now);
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
