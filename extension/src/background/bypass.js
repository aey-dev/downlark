import {
  BYPASS_URL_WINDOW_MS,
  BYPASS_GENERAL_WINDOW_MS,
  BYPASS_MAX_ENTRIES,
} from "../shared/constants.js";

function normalizeClickUrl(url) {
  if (!url || typeof url !== "string") return "";
  try {
    const parsed = new URL(url);
    parsed.hash = "";
    return parsed.href;
  } catch {
    return url.trim();
  }
}

export class BypassTracker {
  constructor({
    urlWindowMs = BYPASS_URL_WINDOW_MS,
    generalWindowMs = BYPASS_GENERAL_WINDOW_MS,
    maxEntries = BYPASS_MAX_ENTRIES,
  } = {}) {
    this.urlWindowMs = urlWindowMs;
    this.generalWindowMs = generalWindowMs;
    this.maxEntries = maxEntries;
    this.events = [];
  }

  prune(now = Date.now()) {
    const cutoff = now - this.urlWindowMs;
    while (this.events.length > 0 && this.events[0].at < cutoff) {
      this.events.shift();
    }
    while (this.events.length > this.maxEntries) {
      this.events.shift();
    }
  }

  record(evt) {
    if (!evt || typeof evt !== "object") return;
    const at = typeof evt.at === "number" ? evt.at : Date.now();
    this.events.push({
      url: evt.url ? String(evt.url) : "",
      normUrl: normalizeClickUrl(evt.url),
      tabId: typeof evt.tabId === "number" ? evt.tabId : -1,
      altKey: Boolean(evt.altKey),
      shiftKey: Boolean(evt.shiftKey),
      ctrlKey: Boolean(evt.ctrlKey),
      metaKey: Boolean(evt.metaKey),
      button: typeof evt.button === "number" ? evt.button : 0,
      at,
    });
    this.prune(at);
  }

  findMatch(url, now = Date.now(), tabId = -1) {
    this.prune(now);
    const norm = normalizeClickUrl(url);
    const tabMatches = (entry) => tabId < 0 || entry.tabId < 0 || entry.tabId === tabId;
    if (norm) {
      for (let i = this.events.length - 1; i >= 0; i -= 1) {
        const entry = this.events[i];
        if (tabMatches(entry) && entry.normUrl && entry.normUrl === norm && now - entry.at <= this.urlWindowMs) {
          return entry;
        }
      }
    }
    for (let i = this.events.length - 1; i >= 0; i -= 1) {
      const entry = this.events[i];
      if (tabMatches(entry) && now - entry.at <= this.generalWindowMs) {
        return entry;
      }
    }
    return null;
  }

  shouldBypass(url, now = Date.now(), tabId = -1) {
    const match = this.findMatch(url, now, tabId);
    return Boolean(match && match.altKey);
  }

  shouldAllowCapture(url, { holdToCapture = false, now = Date.now(), tabId = -1 } = {}) {
    if (!holdToCapture) {
      return !this.shouldBypass(url, now, tabId);
    }
    const match = this.findMatch(url, now, tabId);
    return Boolean(match && match.altKey);
  }
}
