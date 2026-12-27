(() => {
"use strict";

// --- src/shared/rules.js ---
const ACCOUNT_LOCK_SITES = new Set([
  "instagram.com",
  "threads.net",
  "facebook.com",
  "fb.com",
  "messenger.com",
  "linkedin.com",
  "netflix.com",
  "primevideo.com",
  "hotstar.com",
  "disneyplus.com",
  "hulu.com",
  "hbomax.com",
  "max.com",
  "tiktok.com",
  "x.com",
  "twitter.com",
]);

const GENERIC_MIMES = new Set([
  "application/octet-stream",
  "binary/octet-stream",
  "force-download",
  "application/force-download",
  "application/x-download",
  "application/download",
  "application/unknown",
  "octet/stream",
]);

const SCRIPT_EXTENSIONS = new Set([
  ".php",
  ".asp",
  ".aspx",
  ".jsp",
  ".cgi",
  ".pl",
  ".do",
  ".action",
  ".cfm",
  ".py",
]);

const DISPLAYABLE = new Set([
  "text/html",
  "text/plain",
  "text/css",
  "text/csv",
  "text/javascript",
  "text/xml",
  "text/markdown",
  "text/event-stream",
  "text/vtt",
  "application/javascript",
  "application/ecmascript",
  "application/json",
  "application/ld+json",
  "application/problem+json",
  "application/manifest+json",
  "application/xml",
  "application/rss+xml",
  "application/atom+xml",
  "application/pdf",
  "application/xhtml+xml",
  "application/ogg",
  "application/x-xpinstall",
  "application/x-x509-ca-cert",
  "application/pkix-cert",
  "application/font-woff",
  "application/font-woff2",
  "application/wasm",
  "application/vnd.apple.mpegurl",
  "application/x-mpegurl",
  "application/dash+xml",
  "image/png",
  "image/jpeg",
  "image/gif",
  "image/webp",
  "image/svg+xml",
  "image/avif",
  "image/apng",
  "image/bmp",
  "image/tiff",
  "image/x-icon",
  "image/vnd.microsoft.icon",
  "image/jxl",
  "image/heic",
  "audio/mpeg",
  "audio/ogg",
  "audio/flac",
  "audio/x-flac",
  "audio/wav",
  "audio/x-wav",
  "audio/wave",
  "audio/aac",
  "audio/mp4",
  "audio/webm",
  "audio/opus",
  "audio/x-m4a",
  "video/mp4",
  "video/webm",
  "video/ogg",
]);

const PLAYLIST_MIMES = new Set([
  "application/vnd.apple.mpegurl",
  "application/x-mpegurl",
  "audio/mpegurl",
  "audio/x-mpegurl",
]);

const DASH_MIMES = new Set([
  "application/dash+xml",
]);

function headerValue(headers, name) {
  const target = String(name || "").toLowerCase();
  const found = (headers || []).find((item) => item && String(item.name || "").toLowerCase() === target);
  return found ? String(found.value || "") : "";
}

function normalizeHost(input) {
  if (!input) return "";
  const raw = String(input).trim().toLowerCase();
  if (!raw) return "";
  try {
    const parsed = /^https?:\/\//i.test(raw) ? new URL(raw) : new URL("https://" + raw);
    return parsed.hostname.toLowerCase().replace(/^\.+|\.+$/g, "");
  } catch {
    return raw
      .replace(/^\*\./, "")
      .replace(/^https?:\/\//i, "")
      .split(/[/?#:]/)[0]
      .replace(/^\.+|\.+$/g, "");
  }
}

function hostMatchesDomain(host, domain) {
  const h = normalizeHost(host);
  const d = normalizeHost(domain).replace(/^\*\./, "");
  if (!h || !d) return false;
  return h === d || h.endsWith("." + d);
}

function isAccountLockUrl(url) {
  const host = normalizeHost(url);
  if (!host) return false;
  for (const locked of ACCOUNT_LOCK_SITES) {
    if (hostMatchesDomain(host, locked)) return true;
  }
  return false;
}

function isSiteExcluded(url, excludedSites) {
  if (!url || !Array.isArray(excludedSites) || excludedSites.length === 0) return false;
  const host = normalizeHost(url);
  if (!host) return false;
  for (const entry of excludedSites) {
    if (hostMatchesDomain(host, entry)) return true;
  }
  return false;
}

function sanitizeFilename(name) {
  if (!name) return null;
  let cleaned = String(name)
    .replace(/[\u0000-\u001f\u007f]/g, "")
    .replace(/\\/g, "/");
  const last = cleaned.split("/").pop() || "";
  cleaned = last.trim();
  if (!cleaned || cleaned === "." || cleaned === "..") return null;
  return cleaned;
}

function splitContentDisposition(disposition) {
  const parts = [];
  let current = "";
  let inQuotes = false;
  let escaped = false;
  const input = String(disposition || "");

  for (let i = 0; i < input.length; i += 1) {
    const ch = input[i];
    if (escaped) {
      current += ch;
      escaped = false;
      continue;
    }
    if (inQuotes && ch === "\\") {
      current += ch;
      escaped = true;
      continue;
    }
    if (ch === "\"") {
      inQuotes = !inQuotes;
      current += ch;
      continue;
    }
    if (ch === ";" && !inQuotes) {
      parts.push(current.trim());
      current = "";
      continue;
    }
    current += ch;
  }
  if (current.trim() || parts.length > 0) {
    parts.push(current.trim());
  }
  return parts;
}

function decodeBytes(bytes, charset) {
  const normalized = String(charset || "utf-8").trim().toLowerCase() || "utf-8";
  try {
    return new TextDecoder(normalized, { fatal: false }).decode(bytes);
  } catch {
    return new TextDecoder("utf-8", { fatal: false }).decode(bytes);
  }
}

function decodeBase64ToBytes(input) {
  const clean = String(input || "").replace(/\s+/g, "");
  try {
    const binary = atob(clean);
    const out = new Uint8Array(binary.length);
    for (let i = 0; i < binary.length; i += 1) {
      out[i] = binary.charCodeAt(i);
    }
    return out;
  } catch {
    return null;
  }
}

function decodeQuotedPrintableBytes(input, underscoreAsSpace) {
  const bytes = [];
  const str = String(input || "");
  for (let i = 0; i < str.length; i += 1) {
    const ch = str[i];
    if (ch === "_" && underscoreAsSpace) {
      bytes.push(0x20);
      continue;
    }
    if (ch === "=" && i + 2 < str.length && /^[0-9a-fA-F]{2}$/.test(str.slice(i + 1, i + 3))) {
      bytes.push(parseInt(str.slice(i + 1, i + 3), 16));
      i += 2;
      continue;
    }
    bytes.push(str.charCodeAt(i) & 0xff);
  }
  return new Uint8Array(bytes);
}

function decodeRfc2047(text) {
  if (!text || !text.includes("=?")) return String(text || "");
  const collapsed = String(text).replace(/\?=\s+=\?/g, "?==?");
  return collapsed.replace(/=\?([^?]+)\?([bBqQ])\?([^?]*)\?=/g, (match, charset, encoding, payload) => {
    const enc = encoding.toUpperCase();
    if (enc === "B") {
      const bytes = decodeBase64ToBytes(payload);
      return bytes ? decodeBytes(bytes, charset) : match;
    }
    const bytes = decodeQuotedPrintableBytes(payload, true);
    return decodeBytes(bytes, charset);
  });
}

function decodeRfc5987(rawValue) {
  let value = String(rawValue || "").trim();
  if (value.startsWith("\"") && value.endsWith("\"") && value.length >= 2) {
    value = value.slice(1, -1);
  }
  const firstQuote = value.indexOf("'");
  const secondQuote = firstQuote >= 0 ? value.indexOf("'", firstQuote + 1) : -1;
  if (firstQuote < 0 || secondQuote < 0) {
    return decodePercentToBytes(value, "utf-8");
  }
  const charset = value.slice(0, firstQuote) || "utf-8";
  const encoded = value.slice(secondQuote + 1);
  return decodePercentToBytes(encoded, charset);
}

function decodePercentToBytes(encoded, charset) {
  const bytes = [];
  const str = String(encoded || "");
  for (let i = 0; i < str.length; i += 1) {
    if (str[i] === "%" && i + 2 < str.length && /^[0-9a-fA-F]{2}$/.test(str.slice(i + 1, i + 3))) {
      bytes.push(parseInt(str.slice(i + 1, i + 3), 16));
      i += 2;
      continue;
    }
    const code = str.charCodeAt(i);
    if (code < 128) {
      bytes.push(code);
    } else {
      const utf8 = new TextEncoder().encode(str[i]);
      for (const b of utf8) bytes.push(b);
    }
  }
  return decodeBytes(new Uint8Array(bytes), charset);
}

function unquoteParamValue(raw) {
  const trimmed = String(raw || "").trim();
  if (trimmed.startsWith("\"") && trimmed.endsWith("\"") && trimmed.length >= 2) {
    return trimmed.slice(1, -1).replace(/\\(.)/g, "$1");
  }
  return trimmed;
}

function repairMojibake(input) {
  const s = String(input || "");
  if (!s) return s;
  let hasHigh = false;
  const bytes = new Uint8Array(s.length);
  for (let i = 0; i < s.length; i += 1) {
    const cp = s.charCodeAt(i);
    if (cp > 0xff) return s;
    if (cp >= 0x80) hasHigh = true;
    bytes[i] = cp;
  }
  if (!hasHigh) return s;
  try {
    const decoded = new TextDecoder("utf-8", { fatal: true }).decode(bytes);
    return decoded && decoded !== s ? decoded : s;
  } catch {
    return s;
  }
}

function filenameFromDisposition(disposition) {
  if (!disposition) return null;
  const parts = splitContentDisposition(disposition);
  if (parts.length <= 1) return null;

  let starValue = null;
  let plainValue = null;

  for (let i = 1; i < parts.length; i += 1) {
    const part = parts[i];
    const eq = part.indexOf("=");
    if (eq < 0) continue;
    const key = part.slice(0, eq).trim().toLowerCase();
    const rawVal = part.slice(eq + 1).trim();
    if (key === "filename*") {
      starValue = rawVal;
    } else if (key === "filename" && plainValue === null) {
      plainValue = rawVal;
    }
  }

  if (starValue !== null) {
    const decoded = sanitizeFilename(repairMojibake(decodeRfc5987(starValue)));
    if (decoded) return decoded;
  }
  if (plainValue !== null) {
    const unquoted = unquoteParamValue(plainValue);
    let decoded = repairMojibake(decodeRfc2047(unquoted));
    if (/%[0-9a-fA-F]{2}/.test(decoded)) {
      try {
        const pct = decodeURIComponent(decoded);
        if (pct !== decoded && (/[^\x00-\x7f]/.test(pct) || /%20|%28|%29/i.test(decoded))) {
          decoded = repairMojibake(pct);
        }
      } catch {
        // Leave as-is if not valid UTF-8 percent encoding; native side handles CP1254 fallback.
      }
    }
    const clean = sanitizeFilename(decoded);
    if (clean) return clean;
  }
  return null;
}

function rawFilenameFromUrl(url) {
  try {
    const path = new URL(url).pathname;
    const segments = path.split("/").filter(Boolean);
    const last = segments.pop();
    if (!last) return null;
    try {
      return sanitizeFilename(repairMojibake(decodeURIComponent(last)));
    } catch {
      return sanitizeFilename(repairMojibake(last));
    }
  } catch {
    return null;
  }
}

function filenameFromUrl(url) {
  return rawFilenameFromUrl(url) || "download.bin";
}

function extractExtension(nameOrUrl) {
  if (!nameOrUrl) return "";
  let candidate = String(nameOrUrl);
  if (/^[a-z][a-z0-9+.-]*:/i.test(candidate)) {
    candidate = rawFilenameFromUrl(candidate) || "";
  } else {
    candidate = candidate.split(/[?#]/)[0];
    candidate = sanitizeFilename(candidate) || "";
  }
  if (!candidate) return "";
  const dot = candidate.lastIndexOf(".");
  if (dot <= 0 || dot === candidate.length - 1) return "";
  const ext = candidate.slice(dot).toLowerCase();
  if (!/^\.[a-z0-9]{1,12}$/.test(ext)) return "";
  return ext;
}

function shouldCaptureHeaders(details, settings = {}) {
  if (!details || !details.url) return false;
  if (settings && settings.enabled === false) return false;
  if (String(details.method || "").toUpperCase() !== "GET") return false;
  if (!/^https?:/i.test(details.url)) return false;
  if (details.statusCode !== 200) return false;
  if (details.type !== "main_frame" && details.type !== "sub_frame") return false;

  if (details.incognito && !(settings && settings.allowIncognito)) return false;
  if (isSiteExcluded(details.url, settings && settings.excludedSites)) return false;

  const minSizeKb = Number(settings && settings.minSizeKb) || 0;
  if (minSizeKb > 0) {
    const sizeHeader = headerValue(details.responseHeaders, "content-length");
    if (sizeHeader) {
      const bytes = Number(sizeHeader);
      if (Number.isFinite(bytes) && bytes > 0 && bytes < minSizeKb * 1024) {
        return false;
      }
    }
  }

  const disposition = headerValue(details.responseHeaders, "content-disposition");
  if (/^\s*attachment\b/i.test(disposition)) return true;

  const type = headerValue(details.responseHeaders, "content-type").split(";")[0].trim().toLowerCase();
  if (!type) return false;
  if (DISPLAYABLE.has(type)) return false;

  if (GENERIC_MIMES.has(type)) {
    const filename = filenameFromDisposition(disposition) || rawFilenameFromUrl(details.url) || "";
    const ext = extractExtension(filename);
    return !ext || SCRIPT_EXTENSIONS.has(ext);
  }

  return type.startsWith("application/");
}

function normalizeTabUrlForClear(url) {
  if (!url) return "";
  try {
    const parsed = new URL(url);
    if (parsed.protocol !== "http:" && parsed.protocol !== "https:") return "";
    parsed.hash = "";
    return parsed.href;
  } catch {
    return "";
  }
}

class ClearTabFilter {
  constructor() {
    this.lastTabUrl = new Map();
  }

  shouldClear(tabId, rawUrl) {
    if (typeof tabId !== "number" || tabId < 0) return false;
    const normalized = normalizeTabUrlForClear(rawUrl);
    if (!normalized) return false;
    const prev = this.lastTabUrl.get(tabId);
    if (prev === normalized) return false;
    this.lastTabUrl.set(tabId, normalized);
    return true;
  }

  forget(tabId) {
    this.lastTabUrl.delete(tabId);
  }
}

function isPlaylistRequest(url, contentType = "") {
  const mime = String(contentType || "").split(";")[0].trim().toLowerCase();
  if (PLAYLIST_MIMES.has(mime)) return true;
  if (url && /\.m3u8(\?|#|$)/i.test(String(url))) return true;
  return false;
}

function isDashRequest(url, contentType = "") {
  const mime = String(contentType || "").split(";")[0].trim().toLowerCase();
  if (DASH_MIMES.has(mime)) return true;
  if (url && /\.mpd(\?|#|$)/i.test(String(url))) return true;
  return false;
}

function isSubtitleUrl(url, contentType = "") {
  const mime = String(contentType || "").split(";")[0].trim().toLowerCase();
  if (mime === "text/vtt" || mime === "application/x-subrip") return true;
  if (url && /\.(vtt|srt|ass|ssa)(\?|#|$)/i.test(String(url))) return true;
  return false;
}

function mediaKindFor(url, contentType = "") {
  if (isPlaylistRequest(url, contentType)) return "hls";
  if (isDashRequest(url, contentType)) return "dash";
  if (isSubtitleUrl(url, contentType)) return "subtitle";
  return "video";
}

function requestVerdict({ url, contentType = "", resourceType = "", method = "GET", statusCode = 200, contentRange = "" }) {
  if (!url || !/^https?:/i.test(url)) return false;
  if (String(method || "GET").toUpperCase() !== "GET") return false;
  if (typeof statusCode === "number" && (statusCode < 200 || statusCode >= 400)) return false;
  // Progressive MP4 players emit many 206 byte-range requests; ignore mid-file seeks.
  if (statusCode === 206 && contentRange && !/^\s*bytes\s+0-/i.test(String(contentRange))) {
    return false;
  }

  const mime = String(contentType || "").split(";")[0].trim().toLowerCase();
  if (mime.includes("iso.segment") || /\.(m4s|cmfv|cmfa)(\?|#|$)/i.test(url)) {
    return false;
  }
  if (isPlaylistRequest(url, mime) || isDashRequest(url, mime)) {
    return true;
  }
  if (resourceType === "media") {
    return !mime.startsWith("audio/");
  }
  if (mime.startsWith("video/")) {
    return true;
  }
  return false;
}

function qualityLabelFromUrl(url) {
  const s = String(url || "");
  const p = s.match(/(?:^|[^0-9])(2160|1440|1080|720|576|480|360|240|144)p(?![0-9])/i);
  if (p) return `${p[1]}p`;
  const r = s.match(/(?:^|[^0-9])(\d{3,4})x(\d{3,4})(?![0-9])/);
  if (r) return `${r[2]}p`;
  if (/\b4k\b/i.test(s)) return "2160p";
  return "";
}

const VIDEO_EXTS = new Set([".mp4", ".mkv", ".webm", ".mov", ".avi", ".flv", ".wmv", ".m4v", ".ts", ".m3u8", ".mpd"]);
const AUDIO_EXTS = new Set([".mp3", ".flac", ".wav", ".m4a", ".aac", ".ogg", ".opus", ".wma"]);
const ARCHIVE_EXTS = new Set([".zip", ".rar", ".7z", ".tar", ".gz", ".tgz", ".bz2", ".xz", ".iso", ".exe", ".msi", ".dmg", ".apk", ".deb", ".rpm"]);
const DOC_EXTS = new Set([".pdf", ".doc", ".docx", ".xls", ".xlsx", ".ppt", ".pptx", ".epub", ".txt", ".csv", ".rtf", ".srt", ".vtt"]);
const IMAGE_EXTS = new Set([".png", ".jpg", ".jpeg", ".webp", ".gif", ".avif", ".bmp", ".svg", ".tiff", ".heic", ".jxl"]);

function classifyLinkCategory(url, filename = "") {
  const ext = extractExtension(filename) || extractExtension(url);
  if (VIDEO_EXTS.has(ext)) return "video";
  if (AUDIO_EXTS.has(ext)) return "audio";
  if (ARCHIVE_EXTS.has(ext)) return "archive";
  if (DOC_EXTS.has(ext)) return "document";
  if (IMAGE_EXTS.has(ext)) return "image";
  return "other";
}

function isLikelyDownloadUrl(url, source = "", filename = "") {
  const cat = classifyLinkCategory(url, filename);
  if (cat === "video" || cat === "audio" || cat === "archive" || cat === "document") return true;
  const src = String(source || "").toLowerCase();
  if (src === "video" || src === "audio" || src === "data-download") return true;
  if (/[?&](download|attachment|file)=/i.test(String(url || ""))) return true;
  return false;
}

function isValidM3u8Body(body, maxBytes = 256 * 1024) {
  if (typeof body !== "string") return false;
  const trimmed = body.trimStart();
  if (!trimmed.startsWith("#EXTM3U")) return false;
  return new TextEncoder().encode(body).byteLength <= maxBytes;
}

function parseSrcset(srcset) {
  if (!srcset || typeof srcset !== "string") return [];
  const results = [];
  const input = srcset;
  let i = 0;
  const len = input.length;

  while (i < len) {
    while (i < len && (input[i] === "," || /\s/.test(input[i]))) i += 1;
    if (i >= len) break;

    let url = "";
    while (i < len && !/\s/.test(input[i])) {
      url += input[i];
      i += 1;
    }

    if (url.startsWith("data:")) {
      if (url.endsWith(",")) {
        let rest = "";
        while (i < len && !/\s/.test(input[i])) {
          rest += input[i];
          i += 1;
        }
        url += rest;
      }
      // Trim trailing descriptor-less comma.
      const descriptorStart = i;
      while (i < len && /\s/.test(input[i])) i += 1;
      if (i < len && input[i] !== ",") {
        while (i < len && input[i] !== ",") i += 1;
      } else {
        i = descriptorStart;
      }
      if (url.endsWith(",")) url = url.slice(0, -1);
      if (url) results.push(url);
      continue;
    }

    // Consume trailing commas only when no descriptor follows.
    while (i < len && /\s/.test(input[i])) i += 1;

    if (url.endsWith(",") && (i >= len || input[i] === "," || !/^\d+(\.\d+)?[wx]$/i.test(peekToken(input, i)))) {
      url = url.replace(/,+$/, "");
      if (url) results.push(url);
      continue;
    }

    if (i < len && input[i] !== ",") {
      const token = peekToken(input, i);
      if (/^\d+(\.\d+)?[wx]$/i.test(token)) {
        while (i < len && input[i] !== ",") i += 1;
      }
    }

    url = url.replace(/,+$/, "");
    if (url) results.push(url);
  }

  return results;
}

function peekToken(str, start) {
  let i = start;
  while (i < str.length && !/[\s,]/.test(str[i])) i += 1;
  return str.slice(start, i);
}

// --- src/content/collector.js ---
const YIELD_MS = 8;
const LAZY_ATTRS = ["data-src", "data-full", "data-original", "data-url", "data-href", "data-download", "data-lazy-src"];
const QUERY_KEYS = ["file", "download", "url", "media", "src"];
const CSS_URL_RE = /url\(\s*(['"]?)([^'")]+)\1\s*\)/gi;

function yieldFrame() {
  return new Promise((resolve) => {
    if (typeof MessageChannel === "function") {
      const ch = new MessageChannel();
      ch.port1.onmessage = () => resolve();
      ch.port2.postMessage(null);
    } else {
      setTimeout(resolve, 0);
    }
  });
}

function getShadowRootSafe(el) {
  try {
    if (el.openOrClosedShadowRoot) return el.openOrClosedShadowRoot;
  } catch {
    // Ignore restricted shadow root.
  }
  try {
    const extDom = (globalThis.browser || globalThis.chrome)?.dom;
    if (extDom && typeof extDom.openOrClosedShadowRoot === "function") {
      const sr = extDom.openOrClosedShadowRoot(el);
      if (sr) return sr;
    }
  } catch {
    // Ignore.
  }
  return el.shadowRoot || null;
}

function resolveHttpUrl(raw) {
  if (!raw || typeof raw !== "string") return "";
  const trimmed = raw.trim();
  if (!trimmed || trimmed.startsWith("data:") || trimmed.startsWith("blob:") || trimmed.startsWith("javascript:")) {
    return "";
  }
  try {
    const parsed = new URL(trimmed, location.href);
    if (parsed.protocol !== "http:" && parsed.protocol !== "https:") return "";
    return parsed.href;
  } catch {
    return "";
  }
}

const MAX_COLLECTED_ITEMS = 5000;
const MAX_QUERY_DEPTH = 2;

async function collectPageLinks() {
  const seen = new Set();
  const items = [];
  const roots = [document.body || document.documentElement];
  let sliceStart = performance.now();

  const add = (rawUrl, source, label = "", depth = 0) => {
    if (items.length >= MAX_COLLECTED_ITEMS) return;
    const url = resolveHttpUrl(rawUrl);
    if (!url || seen.has(url)) return;
    seen.add(url);
    const filename = label ? String(label).trim() : (rawFilenameFromUrl(url) || "download.bin");
    const category = classifyLinkCategory(url, filename);
    const preselect = isLikelyDownloadUrl(url, source, filename);
    items.push({
      url,
      filename,
      source,
      category,
      preselect,
      referrer: location.href,
    });
    if (depth >= MAX_QUERY_DEPTH || items.length >= MAX_COLLECTED_ITEMS) return;
    try {
      const parsed = new URL(url);
      for (const key of QUERY_KEYS) {
        const param = parsed.searchParams.get(key);
        if (param && /^https?:\/\//i.test(param)) {
          add(param, `${source}:query`, "", depth + 1);
        }
      }
    } catch {
      // Ignore query parse error.
    }
  };

  while (roots.length > 0) {
    const root = roots.shift();
    if (!root) continue;

    const walker = document.createTreeWalker(root, NodeFilter.SHOW_ELEMENT);
    let node = walker.currentNode;

    while (node) {
      if (node.nodeType === 1) {
        const el = node;
        const tag = el.tagName;

        if (tag === "A" || tag === "AREA") {
          const href = el.getAttribute("href");
          const downloadAttr = el.getAttribute("download");
          if (href) add(href, tag.toLowerCase(), downloadAttr || "");
        } else if (tag === "IMG" || tag === "SOURCE") {
          const src = el.getAttribute("src");
          if (src) add(src, tag.toLowerCase());
          const srcset = el.getAttribute("srcset");
          if (srcset) {
            for (const candidate of parseSrcset(srcset)) {
              add(candidate, `${tag.toLowerCase()}:srcset`);
            }
          }
        } else if (tag === "VIDEO" || tag === "AUDIO" || tag === "IFRAME") {
          const src = el.getAttribute("src");
          if (src) add(src, tag.toLowerCase());
          const poster = tag === "VIDEO" ? el.getAttribute("poster") : null;
          if (poster) add(poster, "video:poster");
        }

        for (const attr of LAZY_ATTRS) {
          const val = el.getAttribute(attr);
          if (val) add(val, attr);
        }

        const style = el.getAttribute("style");
        if (style && style.includes("url(")) {
          CSS_URL_RE.lastIndex = 0;
          let match;
          while ((match = CSS_URL_RE.exec(style)) !== null) {
            add(match[2], "css:url");
          }
        }

        const sr = getShadowRootSafe(el);
        if (sr) roots.push(sr);
      }

      if (items.length >= MAX_COLLECTED_ITEMS) {
        roots.length = 0;
        break;
      }

      if (performance.now() - sliceStart >= YIELD_MS) {
        await yieldFrame();
        sliceStart = performance.now();
      }

      node = walker.nextNode();
    }
  }

  return items;
}

return collectPageLinks();
})();
