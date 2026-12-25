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
  rawFilenameFromUrl,
  requestVerdict,
} from "../shared/rules.js";

function utf8ByteLen(text) {
  return new TextEncoder().encode(String(text || "")).byteLength;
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
  constructor({ holdMs = PLAYLIST_HOLD_MS } = {}) {
    this.holdMs = holdMs;
    this.clearTabFilter = new ClearTabFilter();
    this.playlists = new PlaylistCache();
    this.tabs = new Map();
    this.heldTimers = new Map();
  }

  ensureTab(tabId) {
    let bucket = this.tabs.get(tabId);
    if (!bucket) {
      bucket = {
        media: new Map(),
        subtitles: new Map(),
        subtitleBytes: 0,
      };
      this.tabs.set(tabId, bucket);
    }
    return bucket;
  }

  onNavigation(tabId, url) {
    if (!this.clearTabFilter.shouldClear(tabId, url)) return false;
    this.clearTab(tabId);
    return true;
  }

  clearTab(tabId) {
    this.tabs.delete(tabId);
    this.playlists.clearTab(tabId);
    for (const [key, timer] of this.heldTimers) {
      if (key.startsWith(`${tabId}\0`)) {
        clearTimeout(timer);
        this.heldTimers.delete(key);
      }
    }
  }

  forgetTab(tabId) {
    this.clearTab(tabId);
    this.clearTabFilter.forget(tabId);
  }

  recordPlaylistBody(tabId, url, body) {
    if (!this.playlists.set(tabId, url, body)) return false;
    const key = PlaylistCache.makeKey(tabId, url);
    const held = this.heldTimers.get(key);
    if (held) {
      clearTimeout(held);
      this.heldTimers.delete(key);
    }
    const bucket = this.ensureTab(tabId);
    const existing = bucket.media.get(url);
    if (existing) {
      existing.hasManifest = true;
      existing.manifestBody = body;
      existing.updatedAt = Date.now();
    } else {
      bucket.media.set(url, {
        url,
        filename: rawFilenameFromUrl(url) || "playlist.m3u8",
        mediaKind: "hls",
        contentType: "application/vnd.apple.mpegurl",
        hasManifest: true,
        manifestBody: body,
        referrer: "",
        detectedAt: Date.now(),
        updatedAt: Date.now(),
      });
    }
    return true;
  }

  recordSubtitle(tabId, track) {
    if (typeof tabId !== "number" || tabId < 0 || !track) return false;
    const bucket = this.ensureTab(tabId);
    const vtt = typeof track.vtt === "string" ? track.vtt : null;
    const url = typeof track.url === "string" && track.url ? track.url : null;
    if (!vtt && !url) return false;

    const bytes = vtt ? utf8ByteLen(vtt) : 0;
    const key = url || `${track.lang || ""}|${track.label || ""}|${vtt ? vtt.slice(0, 64) : ""}`;
    const existing = bucket.subtitles.get(key);

    if (!existing && bucket.subtitles.size >= MAX_TRACKS_PER_TAB) return false;
    const delta = existing ? bytes - existing.bytes : bytes;
    if (bucket.subtitleBytes + delta > MAX_SUBTITLE_BYTES_PER_TAB) return false;

    bucket.subtitleBytes += delta;
    bucket.subtitles.set(key, {
      label: String(track.label || track.lang || "Altyazı"),
      lang: String(track.lang || ""),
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
    const fileSize = sizeHeader ? Number(sizeHeader) : null;

    if (isSubtitleUrl(details.url, contentType)) {
      this.recordSubtitle(details.tabId, {
        label: rawFilenameFromUrl(details.url) || "Altyazı",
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
      hasManifest: Boolean(cachedBody),
      manifestBody: cachedBody || null,
      referrer: details.originUrl || details.documentUrl || details.initiator || "",
      detectedAt: Date.now(),
      updatedAt: Date.now(),
    };

    const commit = () => {
      const bucket = this.ensureTab(details.tabId);
      const prev = bucket.media.get(details.url);
      if (prev && prev.manifestBody && !entry.manifestBody) {
        entry.manifestBody = prev.manifestBody;
        entry.hasManifest = true;
      }
      bucket.media.set(details.url, entry);
      if (bucket.media.size > 100) {
        const oldest = bucket.media.keys().next().value;
        bucket.media.delete(oldest);
      }
    };

    if (holdForBody && kind === "hls" && !cachedBody) {
      const key = PlaylistCache.makeKey(details.tabId, details.url);
      if (!this.heldTimers.has(key)) {
        const timer = setTimeout(() => {
          this.heldTimers.delete(key);
          commit();
        }, this.holdMs);
        this.heldTimers.set(key, timer);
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
      manifestBody: cachedManifest || (entry && entry.manifestBody) || undefined,
      mediaKind: entry ? entry.mediaKind : mediaKindFor(url, ""),
      referrer: entry ? entry.referrer : "",
      subtitles,
    };
  }
}
