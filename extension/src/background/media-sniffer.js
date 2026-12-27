import {
  PLAYLIST_CACHE_MAX_ENTRIES,
  PLAYLIST_CACHE_MAX_BYTES,
  MAX_PLAYLIST_BYTES,
  PLAYLIST_HOLD_MS,
  MAX_TRACKS_PER_TAB,
  MAX_SUBTITLE_BYTES_PER_TAB,
} from "../shared/constants.js";
import {
  ClearTabFilter,
  headerValue,
  isPlaylistRequest,
  isSubtitleUrl,
  isValidM3u8Body,
  mediaKindFor,
  qualityLabelFromUrl,
  rawFilenameFromUrl,
  requestVerdict,
} from "../shared/rules.js";

const SESSION_MEDIA_KEY = "mdmSessionTabMedia";

function utf8ByteLen(text) {
  return new TextEncoder().encode(String(text || "")).byteLength;
}

function parseHlsBestQuality(body) {
  if (!body || typeof body !== "string") return "";
  let bestHeight = 0;
  const lines = body.split(/\r?\n/);
  for (const line of lines) {
    if (!line.startsWith("#EXT-X-STREAM-INF:")) continue;
    const m = line.match(/RESOLUTION=\d+x(\d+)/i);
    if (m) {
      const h = Number(m[1]);
      if (Number.isFinite(h) && h > bestHeight) bestHeight = h;
    }
  }
  return bestHeight > 0 ? `${bestHeight}p` : "";
}

export class PlaylistCache {
  constructor({
    maxEntries = PLAYLIST_CACHE_MAX_ENTRIES,
    maxBytes = PLAYLIST_CACHE_MAX_BYTES,
    maxSingleBytes = MAX_PLAYLIST_BYTES,
  } = {}) {
    this.maxEntries = maxEntries;
    this.maxBytes = maxBytes;
    this.maxSingleBytes = maxSingleBytes;
    this.entries = new Map();
    this.totalBytes = 0;
  }

  static makeKey(tabId, url) {
    return `${tabId}\0${url}`;
  }

  get(tabId, url) {
    const key = PlaylistCache.makeKey(tabId, url);
    const entry = this.entries.get(key);
    if (!entry) return null;
    this.entries.delete(key);
    this.entries.set(key, entry);
    return entry.body;
  }

  set(tabId, url, body) {
    if (typeof tabId !== "number" || tabId < 0 || !url) return false;
    if (!isValidM3u8Body(body, this.maxSingleBytes)) return false;
    const size = utf8ByteLen(body);
    if (size > this.maxSingleBytes || size > this.maxBytes) return false;

    const key = PlaylistCache.makeKey(tabId, url);
    const prev = this.entries.get(key);
    if (prev) {
      this.totalBytes -= prev.size;
      this.entries.delete(key);
    }

    this.entries.set(key, { tabId, url, body, size });
    this.totalBytes += size;

    while (this.entries.size > this.maxEntries || this.totalBytes > this.maxBytes) {
      const oldestKey = this.entries.keys().next().value;
      const oldest = this.entries.get(oldestKey);
      this.entries.delete(oldestKey);
      if (oldest) this.totalBytes -= oldest.size;
    }
    return true;
  }

  clearTab(tabId) {
    for (const [key, entry] of this.entries) {
      if (entry.tabId === tabId) {
        this.totalBytes -= entry.size;
        this.entries.delete(key);
      }
    }
  }
}

export class MediaSniffer {
  constructor({ holdMs = PLAYLIST_HOLD_MS, sessionStorage = null, onChange = null } = {}) {
    this.holdMs = holdMs;
    this.sessionStorage = sessionStorage;
    this.onChange = typeof onChange === "function" ? onChange : null;
    this.clearTabFilter = new ClearTabFilter();
    this.playlists = new PlaylistCache();
    this.tabs = new Map();
    this.heldTimers = new Map();
    this.persistTimer = null;
  }

  notifyChange(tabId) {
    if (this.onChange) {
      try {
        this.onChange(tabId, this.getTabMediaCount(tabId));
      } catch {
        // Ignore badge listener error.
      }
    }
    this.schedulePersist();
  }

  getTabMediaCount(tabId) {
    const bucket = this.tabs.get(tabId);
    return bucket ? bucket.media.size : 0;
  }

  schedulePersist() {
    if (!this.sessionStorage || typeof this.sessionStorage.set !== "function") return;
    if (this.persistTimer) return;
    this.persistTimer = setTimeout(() => {
      this.persistTimer = null;
      this.persistToSession().catch(() => {});
    }, 300);
  }

  async persistToSession() {
    if (!this.sessionStorage || typeof this.sessionStorage.set !== "function") return;
    const serialized = {};
    for (const [tabId, bucket] of this.tabs) {
      if (bucket.incognito || bucket.media.size === 0) continue;
      serialized[String(tabId)] = Array.from(bucket.media.values()).slice(-50).map((m) => ({
        url: m.url,
        filename: m.filename,
        mediaKind: m.mediaKind,
        contentType: m.contentType,
        fileSize: m.fileSize || null,
        qualityLabel: m.qualityLabel || "",
        hasManifest: Boolean(m.hasManifest),
        referrer: m.referrer || "",
        detectedAt: m.detectedAt,
        updatedAt: m.updatedAt,
      }));
    }
    try {
      await this.sessionStorage.set({ [SESSION_MEDIA_KEY]: serialized });
    } catch {
      // Session storage may be unavailable on older browsers.
    }
  }

  async hydrateFromSession() {
    if (!this.sessionStorage || typeof this.sessionStorage.get !== "function") return;
    try {
      const stored = await this.sessionStorage.get(SESSION_MEDIA_KEY);
      const data = stored && stored[SESSION_MEDIA_KEY];
      if (!data || typeof data !== "object") return;
      for (const [tabKey, list] of Object.entries(data)) {
        const tabId = Number(tabKey);
        if (!Number.isInteger(tabId) || tabId < 0 || !Array.isArray(list)) continue;
        const bucket = this.ensureTab(tabId);
        for (const item of list) {
          if (!item || typeof item.url !== "string" || bucket.media.has(item.url)) continue;
          bucket.media.set(item.url, {
            url: item.url,
            filename: item.filename || rawFilenameFromUrl(item.url) || "video.mp4",
            mediaKind: item.mediaKind || "video",
            contentType: item.contentType || "",
            fileSize: item.fileSize || null,
            qualityLabel: item.qualityLabel || qualityLabelFromUrl(item.url),
            hasManifest: Boolean(item.hasManifest),
            manifestBody: null,
            referrer: item.referrer || "",
            detectedAt: item.detectedAt || Date.now(),
            updatedAt: item.updatedAt || Date.now(),
          });
        }
      }
    } catch {
      // Ignore hydration errors.
    }
  }

  ensureTab(tabId, incognito = false) {
    let bucket = this.tabs.get(tabId);
    if (!bucket) {
      bucket = {
        media: new Map(),
        subtitles: new Map(),
        subtitleBytes: 0,
        incognito: Boolean(incognito),
      };
      this.tabs.set(tabId, bucket);
    } else if (incognito) {
      bucket.incognito = true;
    }
    return bucket;
  }

  onNavigation(tabId, url) {
    if (!this.clearTabFilter.shouldClear(tabId, url)) return false;
    this.clearTab(tabId);
    return true;
  }

  clearMedia(tabId) {
    const bucket = this.tabs.get(tabId);
    if (bucket) {
      bucket.media.clear();
    }
    this.playlists.clearTab(tabId);
    for (const [key, held] of this.heldTimers) {
      if (key.startsWith(`${tabId}\0`)) {
        clearTimeout(held.timer);
        this.heldTimers.delete(key);
      }
    }
    this.notifyChange(tabId);
  }

  clearTab(tabId) {
    this.tabs.delete(tabId);
    this.playlists.clearTab(tabId);
    for (const [key, held] of this.heldTimers) {
      if (key.startsWith(`${tabId}\0`)) {
        clearTimeout(held.timer);
        this.heldTimers.delete(key);
      }
    }
    this.notifyChange(tabId);
  }

  forgetTab(tabId) {
    this.clearTab(tabId);
    this.clearTabFilter.forget(tabId);
  }

  recordPlaylistBody(tabId, url, body, { requireObserved = false } = {}) {
    const key = PlaylistCache.makeKey(tabId, url);
    const held = this.heldTimers.get(key);
    const bucketExisting = this.tabs.get(tabId)?.media.get(url);
    if (requireObserved && !held && !bucketExisting) {
      // Reject forged MAIN-world mdm-hls-body events for URLs never seen by webRequest.
      return false;
    }
    if (requireObserved && this.playlists.get(tabId, url)) {
      // Never overwrite an already-captured playlist body from an untrusted MAIN-world event.
      return false;
    }
    if (!this.playlists.set(tabId, url, body)) return false;
    let heldMeta = null;
    if (held) {
      clearTimeout(held.timer);
      heldMeta = held.entry || null;
      this.heldTimers.delete(key);
    }
    const quality = parseHlsBestQuality(body) || (heldMeta && heldMeta.qualityLabel) || qualityLabelFromUrl(url);
    const bucket = this.ensureTab(tabId);
    const existing = bucket.media.get(url);
    if (existing) {
      existing.hasManifest = true;
      if (quality) existing.qualityLabel = quality;
      if (!existing.referrer && heldMeta && heldMeta.referrer) existing.referrer = heldMeta.referrer;
      if (!existing.fileSize && heldMeta && heldMeta.fileSize) existing.fileSize = heldMeta.fileSize;
      existing.updatedAt = Date.now();
    } else {
      bucket.media.set(url, {
        url,
        filename: (heldMeta && heldMeta.filename) || rawFilenameFromUrl(url) || "playlist.m3u8",
        mediaKind: "hls",
        contentType: (heldMeta && heldMeta.contentType) || "application/vnd.apple.mpegurl",
        fileSize: (heldMeta && heldMeta.fileSize) || null,
        qualityLabel: quality,
        hasManifest: true,
        manifestBody: null,
        referrer: (heldMeta && heldMeta.referrer) || "",
        detectedAt: (heldMeta && heldMeta.detectedAt) || Date.now(),
        updatedAt: Date.now(),
      });
      if (bucket.media.size > 100) {
        const oldest = bucket.media.keys().next().value;
        bucket.media.delete(oldest);
      }
    }
    this.notifyChange(tabId);
    return true;
  }

  recordPageVideo(tabId, { url, title = "", site = "video", incognito = false } = {}) {
    if (typeof tabId !== "number" || tabId < 0 || !url) return false;
    const bucket = this.ensureTab(tabId, Boolean(incognito));
    const safeTitle = String(title || site || "video").replace(/[<>:"/\\|?*\u0000-\u001f]/g, "_").trim().slice(0, 140) || "video";
    const filename = safeTitle.toLowerCase().endsWith(".mp4") ? safeTitle : `${safeTitle}.mp4`;
    const prev = bucket.media.get(url);
    const now = Date.now();
    if (prev) {
      prev.filename = filename;
      prev.qualityLabel = site.toUpperCase();
      prev.updatedAt = now;
      return true;
    }
    bucket.media.set(url, {
      url,
      filename,
      mediaKind: "ytdlp",
      contentType: "text/html",
      fileSize: null,
      qualityLabel: site.toUpperCase(),
      hasManifest: false,
      manifestBody: null,
      referrer: url,
      detectedAt: now,
      updatedAt: now,
    });
    if (bucket.media.size > 100) {
      const oldest = bucket.media.keys().next().value;
      bucket.media.delete(oldest);
    }
    this.notifyChange(tabId);
    return true;
  }

  recordSubtitle(tabId, track) {
    if (typeof tabId !== "number" || tabId < 0 || !track) return false;
    const bucket = this.ensureTab(tabId);
    const vtt = typeof track.vtt === "string" ? track.vtt : null;
    let url = null;
    if (typeof track.url === "string" && track.url.trim()) {
      const candidate = track.url.trim().slice(0, 2048);
      try {
        const parsed = new URL(candidate);
        if (parsed.protocol === "http:" || parsed.protocol === "https:") {
          url = parsed.href;
        }
      } catch {
        return false;
      }
    }
    if (!vtt && !url) return false;

    const label = String(track.label || track.lang || "Subtitle").slice(0, 256);
    const lang = String(track.lang || "").slice(0, 32);
    const bytes = utf8ByteLen(vtt || "") + utf8ByteLen(label) + utf8ByteLen(lang) + utf8ByteLen(url || "");
    const key = url || `${lang}|${label}|${vtt ? vtt.slice(0, 64) : ""}`;
    const existing = bucket.subtitles.get(key);

    if (!existing && bucket.subtitles.size >= MAX_TRACKS_PER_TAB) return false;
    const delta = existing ? bytes - existing.bytes : bytes;
    if (bucket.subtitleBytes + delta > MAX_SUBTITLE_BYTES_PER_TAB) return false;

    bucket.subtitleBytes += delta;
    bucket.subtitles.set(key, {
      label,
      lang,
      url,
      vtt,
      bytes,
    });
    return true;
  }

  observeResponse(details, { holdForBody = false } = {}) {
    if (!details || typeof details.tabId !== "number" || details.tabId < 0) return false;
    const contentType = headerValue(details.responseHeaders, "content-type");
    const sizeHeader = headerValue(details.responseHeaders, "content-length");
    const contentRange = headerValue(details.responseHeaders, "content-range");
    const fileSize = sizeHeader ? Number(sizeHeader) : null;

    if (isSubtitleUrl(details.url, contentType)) {
      this.recordSubtitle(details.tabId, {
        label: rawFilenameFromUrl(details.url) || "Subtitle",
        lang: "",
        url: details.url,
        vtt: null,
      });
      return true;
    }

    if (!requestVerdict({
      url: details.url,
      contentType,
      resourceType: details.type,
      method: details.method,
      statusCode: details.statusCode,
      contentRange,
    })) {
      return false;
    }

    const kind = mediaKindFor(details.url, contentType);
    const cachedBody = kind === "hls" ? this.playlists.get(details.tabId, details.url) : null;
    const entry = {
      url: details.url,
      filename: rawFilenameFromUrl(details.url) || (kind === "hls" ? "playlist.m3u8" : kind === "dash" ? "manifest.mpd" : "video.mp4"),
      mediaKind: kind,
      contentType: contentType.split(";")[0].trim().toLowerCase(),
      fileSize: Number.isFinite(fileSize) && fileSize > 0 ? fileSize : null,
      qualityLabel: parseHlsBestQuality(cachedBody) || qualityLabelFromUrl(details.url),
      hasManifest: Boolean(cachedBody),
      manifestBody: cachedBody || null,
      referrer: details.originUrl || details.documentUrl || details.initiator || "",
      detectedAt: Date.now(),
      updatedAt: Date.now(),
    };

    const commit = () => {
      const bucket = this.ensureTab(details.tabId, Boolean(details.incognito));
      const prev = bucket.media.get(details.url);
      if (prev) {
        if (prev.hasManifest && !entry.hasManifest) {
          entry.hasManifest = true;
        }
        if (!entry.referrer && prev.referrer) entry.referrer = prev.referrer;
        if (!entry.fileSize && prev.fileSize) entry.fileSize = prev.fileSize;
        if (!entry.qualityLabel && prev.qualityLabel) entry.qualityLabel = prev.qualityLabel;
      }
      bucket.media.set(details.url, entry);
      if (bucket.media.size > 100) {
        const oldest = bucket.media.keys().next().value;
        bucket.media.delete(oldest);
      }
      this.notifyChange(details.tabId);
    };

    if (holdForBody && kind === "hls" && !cachedBody) {
      const key = PlaylistCache.makeKey(details.tabId, details.url);
      if (!this.heldTimers.has(key)) {
        const timer = setTimeout(() => {
          this.heldTimers.delete(key);
          commit();
        }, this.holdMs);
        this.heldTimers.set(key, { timer, entry });
      }
      return true;
    }

    commit();
    return true;
  }

  attachFirefoxFilter(webRequest, details) {
    if (!webRequest || typeof webRequest.filterResponseData !== "function") return;
    if (!details || typeof details.tabId !== "number" || details.tabId < 0) return;
    if (details.statusCode != null && (details.statusCode < 200 || details.statusCode >= 300)) return;
    const contentType = headerValue(details.responseHeaders, "content-type");
    if (!isPlaylistRequest(details.url, contentType)) return;

    let filter;
    try {
      filter = webRequest.filterResponseData(details.requestId);
    } catch {
      return;
    }

    const chunks = [];
    let totalBytes = 0;
    let overflow = false;

    filter.ondata = (event) => {
      try {
        filter.write(event.data);
      } catch {
        // Ignore write error if cancelled downstream.
      }
      if (!overflow) {
        totalBytes += event.data.byteLength;
        if (totalBytes > MAX_PLAYLIST_BYTES) {
          overflow = true;
          chunks.length = 0;
        } else {
          chunks.push(new Uint8Array(event.data));
        }
      }
    };

    filter.onstop = () => {
      try {
        filter.close();
      } catch {
        // Ignore close error.
      }
      if (overflow || totalBytes === 0) return;
      const merged = new Uint8Array(totalBytes);
      let offset = 0;
      for (const chunk of chunks) {
        merged.set(chunk, offset);
        offset += chunk.byteLength;
      }
      try {
        const text = new TextDecoder("utf-8", { fatal: false }).decode(merged);
        this.recordPlaylistBody(details.tabId, details.url, text);
      } catch {
        // Ignore decode failure.
      }
    };

    filter.onerror = () => {
      chunks.length = 0;
    };
  }

  listTabMedia(tabId) {
    const bucket = this.tabs.get(tabId);
    if (!bucket) return { media: [], subtitles: [] };
    const subtitles = Array.from(bucket.subtitles.values()).map((s) => ({
      label: s.label,
      lang: s.lang,
      url: s.url,
      hasVtt: Boolean(s.vtt),
    }));
    const media = Array.from(bucket.media.values())
      .map((m) => ({
        url: m.url,
        filename: m.filename,
        mediaKind: m.mediaKind,
        contentType: m.contentType,
        fileSize: m.fileSize || null,
        qualityLabel: m.qualityLabel || "",
        hasManifest: Boolean(m.manifestBody || this.playlists.get(tabId, m.url)),
        referrer: m.referrer || "",
        subtitleCount: subtitles.length,
        detectedAt: m.detectedAt,
      }))
      .sort((a, b) => b.detectedAt - a.detectedAt);
    return { media, subtitles };
  }

  getCaptureExtras(tabId, url) {
    const bucket = this.tabs.get(tabId);
    const cachedManifest = this.playlists.get(tabId, url);
    const entry = bucket ? bucket.media.get(url) : null;
    const subtitles = bucket
      ? Array.from(bucket.subtitles.values()).map((s) => ({
        label: s.label,
        lang: s.lang,
        url: s.url || undefined,
        vtt: s.vtt || undefined,
      }))
      : [];
    return {
      manifestBody: cachedManifest || undefined,
      mediaKind: entry ? entry.mediaKind : mediaKindFor(url, ""),
      referrer: entry ? entry.referrer : "",
      subtitles,
    };
  }
}
