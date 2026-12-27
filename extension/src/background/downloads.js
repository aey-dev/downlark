import {
  PENDING_DEDUP_TTL_MS,
  PENDING_DEDUP_MAX_ENTRIES,
  MAX_BATCH_CHUNK_BYTES,
} from "../shared/constants.js";
import { isAccountLockUrl } from "../shared/rules.js";
import {
  getRegistrableSite,
  mergeCookieHeaders,
  pickCookieStoreId,
  storeCookiesToAdd,
} from "../shared/cookies.js";

export class PendingTracker {
  constructor({ ttlMs = PENDING_DEDUP_TTL_MS, maxEntries = PENDING_DEDUP_MAX_ENTRIES } = {}) {
    this.ttlMs = ttlMs;
    this.maxEntries = maxEntries;
    this.entries = new Map();
  }

  sweep(now = Date.now()) {
    for (const [key, entry] of this.entries) {
      if (now - entry.at > this.ttlMs) {
        this.entries.delete(key);
      }
    }
    while (this.entries.size > this.maxEntries) {
      const oldest = this.entries.keys().next().value;
      this.entries.delete(oldest);
    }
  }

  claim(url, now = Date.now()) {
    if (!url) return false;
    this.sweep(now);
    const existing = this.entries.get(url);
    if (existing && now - existing.at <= this.ttlMs) {
      return false;
    }
    this.entries.set(url, { status: "pending", at: now });
    return true;
  }

  markAccepted(url, now = Date.now()) {
    if (!url) return;
    this.entries.set(url, { status: "accepted", at: now });
  }

  release(url) {
    if (!url) return;
    const existing = this.entries.get(url);
    if (existing && existing.status === "pending") {
      this.entries.delete(url);
    }
  }

  hasAccepted(url, now = Date.now()) {
    if (!url) return false;
    const existing = this.entries.get(url);
    if (!existing) return false;
    if (now - existing.at > this.ttlMs) {
      this.entries.delete(url);
      return false;
    }
    return existing.status === "accepted";
  }

  hasAny(url, now = Date.now()) {
    if (!url) return false;
    const existing = this.entries.get(url);
    if (!existing) return false;
    if (now - existing.at > this.ttlMs) {
      this.entries.delete(url);
      return false;
    }
    return true;
  }
}

export async function dropBrowserCopy(downloadsApi, itemId, knownState = null) {
  if (!downloadsApi || itemId == null) return { cancelled: false, removedFile: false, erased: false };
  let cancelled = false;
  let removedFile = false;
  let erased = false;
  let needsRemoveCheck = knownState === "complete";

  try {
    await downloadsApi.cancel(itemId);
    cancelled = true;
  } catch (err) {
    const msg = err && err.message ? String(err.message) : String(err || "");
    if (/already complete|complete|cannot cancel/i.test(msg)) {
      needsRemoveCheck = true;
    }
  }

  if (needsRemoveCheck) {
    try {
      const results = typeof downloadsApi.search === "function"
        ? await downloadsApi.search({ id: itemId })
        : [];
      const found = Array.isArray(results) && results.length > 0 ? results[0] : null;
      if (!found || found.state === "complete" || found.exists !== false) {
        if (typeof downloadsApi.removeFile === "function") {
          await downloadsApi.removeFile(itemId);
          removedFile = true;
        }
      }
    } catch {
      // File may already be deleted or moved.
    }
  }

  try {
    if (typeof downloadsApi.erase === "function") {
      await downloadsApi.erase({ id: itemId });
      erased = true;
    }
  } catch {
    // Download entry may already be erased.
  }

  return { cancelled, removedFile, erased };
}

function buildPartitionKey(initiatorUrl) {
  if (!initiatorUrl) return null;
  try {
    const parsed = new URL(initiatorUrl);
    if (parsed.protocol !== "http:" && parsed.protocol !== "https:") return null;
    const site = getRegistrableSite(parsed.href);
    return { topLevelSite: site ? `${parsed.protocol}//${site}` : parsed.origin };
  } catch {
    return null;
  }
}

async function readStoreCookies(cookiesApi, url, { storeId, partitionKey, initiatorUrl = "" }) {
  if (!cookiesApi || typeof cookiesApi.getAll !== "function" || !url) return [];
  const baseQuery = { url };
  if (storeId) baseQuery.storeId = storeId;

  const attempt = async (query) => {
    const list = await cookiesApi.getAll(query);
    return Array.isArray(list) ? list : [];
  };

  if (partitionKey) {
    try {
      const partitioned = await attempt({ ...baseQuery, partitionKey });
      if (partitioned.length > 0) {
        const unpartitioned = await attempt(baseQuery).catch(() => []);
        return [...partitioned, ...unpartitioned];
      }
    } catch {
      // Browser may not support partitionKey on getAll.
    }
  }

  try {
    return await attempt(baseQuery);
  } catch {
    // Firefox First-Party Isolation requires firstPartyDomain; scope to initiator registrable site first.
    const fpd = initiatorUrl ? getRegistrableSite(initiatorUrl) : null;
    if (fpd) {
      try {
        return await attempt({ ...baseQuery, firstPartyDomain: fpd });
      } catch {
        // Fall through only if browser rejects scoped domain.
      }
    }
    try {
      return await attempt({ ...baseQuery, firstPartyDomain: null });
    } catch {
      return [];
    }
  }
}

export async function gatherCookiesForDownload({
  cookiesApi,
  url,
  finalUrl = "",
  initiatorUrl = "",
  sentHeader = "",
  incognito = false,
  cookieStoreId = null,
}) {
  const effectiveUrl = finalUrl || url;
  if (!effectiveUrl || isAccountLockUrl(effectiveUrl) || isAccountLockUrl(url)) {
    return { cookies: "", finalUrlCookies: "" };
  }

  let stores = null;
  if (cookiesApi && typeof cookiesApi.getAllCookieStores === "function") {
    try {
      stores = await cookiesApi.getAllCookieStores();
    } catch {
      stores = null;
    }
  }

  const storeId = pickCookieStoreId({ incognito, cookieStoreId }, stores);
  if (incognito && !storeId) {
    return { cookies: "", finalUrlCookies: "" };
  }

  const partitionKey = buildPartitionKey(initiatorUrl);
  const primaryStore = await readStoreCookies(cookiesApi, url, { storeId, partitionKey, initiatorUrl });
  const primaryFiltered = storeCookiesToAdd(primaryStore, {
    sentHeader,
    initiatorUrl,
    targetUrl: url,
  });
  const cookies = mergeCookieHeaders(sentHeader, primaryFiltered);

  let finalUrlCookies = "";
  if (finalUrl && finalUrl !== url) {
    if (!isAccountLockUrl(finalUrl)) {
      let originA = "";
      let originB = "";
      try {
        originA = new URL(url).origin;
        originB = new URL(finalUrl).origin;
      } catch {
        originA = "";
        originB = "";
      }
      if (originA && originB && originA !== originB) {
        const finalStore = await readStoreCookies(cookiesApi, finalUrl, { storeId, partitionKey, initiatorUrl: initiatorUrl || url });
        const finalFiltered = storeCookiesToAdd(finalStore, {
          sentHeader: "",
          initiatorUrl: initiatorUrl || url,
          targetUrl: finalUrl,
        });
        finalUrlCookies = mergeCookieHeaders("", finalFiltered);
      }
    }
  }

  return { cookies, finalUrlCookies };
}

export function chunkBatchItems(items, maxBytes = MAX_BATCH_CHUNK_BYTES) {
  if (!Array.isArray(items) || items.length === 0) return [];
  const encoder = new TextEncoder();
  const overhead = encoder.encode(JSON.stringify({
    type: "captureBatch",
    requestId: "batch-000000-000000",
    items: [],
  })).byteLength;

  const chunks = [];
  let current = [];
  let currentBytes = overhead;

  for (const item of items) {
    const serializedBytes = encoder.encode(JSON.stringify(item)).byteLength + 1;
    if (serializedBytes + overhead > maxBytes) {
      continue;
    }
    if (current.length > 0 && currentBytes + serializedBytes > maxBytes) {
      chunks.push(current);
      current = [];
      currentBytes = overhead;
    }
    current.push(item);
    currentBytes += serializedBytes;
  }

  if (current.length > 0) {
    chunks.push(current);
  }
  return chunks;
}
