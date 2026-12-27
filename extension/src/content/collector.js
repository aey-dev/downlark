import { classifyLinkCategory, isLikelyDownloadUrl, parseSrcset, rawFilenameFromUrl } from "../shared/rules.js";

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

export async function collectPageLinks() {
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
