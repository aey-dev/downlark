const SHARED_HOSTING_SUFFIXES = new Set([
  "github.io",
  "gitlab.io",
  "pages.dev",
  "netlify.app",
  "vercel.app",
  "web.app",
  "firebaseapp.com",
  "appspot.com",
  "amazonaws.com",
  "s3.amazonaws.com",
  "cloudfront.net",
  "azurewebsites.net",
  "blob.core.windows.net",
  "herokuapp.com",
  "glitch.me",
  "replit.app",
  "r2.dev",
  "workers.dev",
  "b-cdn.net",
  "blogspot.com",
  "wordpress.com",
  "tumblr.com",
  "notion.site",
  "myshopify.com",
  "googleusercontent.com",
]);

const MULTI_PART_TLDS = new Set([
  "co.uk",
  "org.uk",
  "ac.uk",
  "gov.uk",
  "com.tr",
  "net.tr",
  "org.tr",
  "gov.tr",
  "edu.tr",
  "gen.tr",
  "bel.tr",
  "com.au",
  "net.au",
  "org.au",
  "co.jp",
  "ne.jp",
  "or.jp",
  "com.br",
  "net.br",
  "org.br",
  "co.nz",
  "co.in",
  "net.in",
  "org.in",
  "com.mx",
  "com.ar",
  "com.cn",
  "net.cn",
  "org.cn",
  "com.tw",
  "com.hk",
  "com.sg",
  "co.kr",
  "co.za",
  "co.id",
  "com.my",
  "com.ph",
  "com.vn",
  "com.pl",
  "com.ua",
  "co.il",
  "com.eg",
  "com.sa",
  "com.ae",
  "eu.org",
  "uk.com",
]);

function parseUrlSafe(value) {
  if (!value || typeof value !== "string") return null;
  try {
    return /^https?:\/\//i.test(value) ? new URL(value) : new URL("https://" + value);
  } catch {
    return null;
  }
}

function isIpLiteral(hostname) {
  if (/^\d{1,3}(\.\d{1,3}){3}$/.test(hostname)) return true;
  if (hostname.startsWith("[") && hostname.endsWith("]")) return true;
  return false;
}

export function getRegistrableSite(urlOrHost) {
  const parsed = parseUrlSafe(urlOrHost);
  if (!parsed) return "";
  const host = parsed.hostname.toLowerCase().replace(/\.+$/, "");
  if (!host) return "";
  if (host === "localhost" || isIpLiteral(host)) return host;

  const labels = host.split(".");
  if (labels.length <= 2) return host;

  const lastTwo = labels.slice(-2).join(".");
  const lastThree = labels.slice(-3).join(".");

  if (SHARED_HOSTING_SUFFIXES.has(lastThree)) {
    return labels.length >= 4 ? labels.slice(-4).join(".") : host;
  }
  if (SHARED_HOSTING_SUFFIXES.has(lastTwo)) {
    return lastThree;
  }
  if (MULTI_PART_TLDS.has(lastTwo)) {
    return lastThree;
  }
  return lastTwo;
}

export function isSameSite(urlA, urlB) {
  const a = parseUrlSafe(urlA);
  const b = parseUrlSafe(urlB);
  if (!a || !b) return false;
  const bothHaveScheme = /^https?:\/\//i.test(urlA) && /^https?:\/\//i.test(urlB);
  if (bothHaveScheme && a.protocol !== b.protocol) return false;
  const siteA = getRegistrableSite(a.href);
  const siteB = getRegistrableSite(b.href);
  return Boolean(siteA && siteB && siteA === siteB);
}

export function sortCookiesRfc6265(cookies) {
  if (!Array.isArray(cookies)) return [];
  return cookies
    .map((cookie, index) => ({ cookie, index }))
    .filter(({ cookie }) => cookie && typeof cookie.name === "string" && cookie.name.length > 0)
    .sort((a, b) => {
      const pathLenA = String(a.cookie.path || "/").length;
      const pathLenB = String(b.cookie.path || "/").length;
      if (pathLenB !== pathLenA) return pathLenB - pathLenA;
      const createdA = Number(a.cookie.creationDate ?? a.cookie.creationTime ?? 0);
      const createdB = Number(b.cookie.creationDate ?? b.cookie.creationTime ?? 0);
      if (createdA && createdB && createdA !== createdB) return createdA - createdB;
      return a.index - b.index;
    })
    .map(({ cookie }) => cookie);
}

export function buildCookieHeader(cookies) {
  const sorted = sortCookiesRfc6265(cookies);
  return sorted.map((cookie) => `${cookie.name}=${cookie.value ?? ""}`).join("; ");
}

export function parseCookieHeader(header) {
  if (!header || typeof header !== "string") return [];
  const pairs = [];
  for (const part of header.split(";")) {
    const trimmed = part.trim();
    if (!trimmed) continue;
    const eq = trimmed.indexOf("=");
    if (eq <= 0) continue;
    const name = trimmed.slice(0, eq).trim();
    const value = trimmed.slice(eq + 1);
    if (!name) continue;
    pairs.push({ name, value });
  }
  return pairs;
}

export function mergeCookieHeaders(sentHeader, storeCookies) {
  const sentPairs = parseCookieHeader(sentHeader);
  const seen = new Set();
  const out = [];

  for (const pair of sentPairs) {
    if (!seen.has(pair.name)) {
      seen.add(pair.name);
    }
    out.push(`${pair.name}=${pair.value}`);
  }

  const extra = Array.isArray(storeCookies)
    ? sortCookiesRfc6265(storeCookies)
    : parseCookieHeader(storeCookies);

  for (const cookie of extra) {
    if (!cookie || !cookie.name || seen.has(cookie.name)) continue;
    seen.add(cookie.name);
    out.push(`${cookie.name}=${cookie.value ?? ""}`);
  }

  return out.join("; ");
}

export function pickCookieStoreId(itemOrTab, stores) {
  const incognito = Boolean(itemOrTab && itemOrTab.incognito);
  const requestedId = itemOrTab && itemOrTab.cookieStoreId ? String(itemOrTab.cookieStoreId) : null;
  const hasStores = Array.isArray(stores) && stores.length > 0;

  if (incognito) {
    if (hasStores) {
      if (requestedId) {
        const match = stores.find((s) => s && String(s.id) === requestedId && s.incognito === true);
        if (match) return String(match.id);
      }
      const privateStore = stores.find((s) => s && s.incognito === true);
      if (privateStore) return String(privateStore.id);
      const knownPrivate = stores.find((s) => s && (s.id === "firefox-private" || s.id === "1"));
      if (knownPrivate) return String(knownPrivate.id);
      return null;
    }
    if (requestedId === "firefox-private" || requestedId === "1") {
      return requestedId;
    }
    return null;
  }

  if (hasStores) {
    if (requestedId) {
      const match = stores.find((s) => s && String(s.id) === requestedId && s.incognito !== true);
      if (match) return String(match.id);
    }
    const normalStore = stores.find((s) => s && s.incognito !== true);
    return normalStore ? String(normalStore.id) : null;
  }

  return requestedId || null;
}

export function storeCookiesToAdd(storeCookies, { sentHeader = "", initiatorUrl = "", targetUrl = "" } = {}) {
  if (!Array.isArray(storeCookies) || storeCookies.length === 0) return [];
  const sentNames = new Set(parseCookieHeader(sentHeader).map((p) => p.name));
  const crossSite = Boolean(initiatorUrl && targetUrl && !isSameSite(initiatorUrl, targetUrl));

  return sortCookiesRfc6265(storeCookies).filter((cookie) => {
    if (!cookie || !cookie.name) return false;
    if (sentNames.has(cookie.name)) return false;
    if (crossSite && String(cookie.sameSite || "").toLowerCase() === "strict") {
      return false;
    }
    return true;
  });
}
