import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import vm from "node:vm";
import { describe, it } from "node:test";
import { fileURLToPath } from "node:url";

import {
  ACCOUNT_LOCK_SITES,
  ClearTabFilter,
  DISPLAYABLE,
  GENERIC_MIMES,
  decodeRfc2047,
  decodeRfc5987,
  filenameFromDisposition,
  filenameFromUrl,
  isAccountLockUrl,
  isValidM3u8Body,
  parseSrcset,
  requestVerdict,
  shouldCaptureHeaders,
} from "../src/shared/rules.js";

import {
  buildCookieHeader,
  getRegistrableSite,
  isSameSite,
  mergeCookieHeaders,
  pickCookieStoreId,
  storeCookiesToAdd,
} from "../src/shared/cookies.js";

import { BypassTracker } from "../src/background/bypass.js";
import {
  PendingTracker,
  chunkBatchItems,
  dropBrowserCopy,
  gatherCookiesForDownload,
} from "../src/background/downloads.js";
import { MediaSniffer, PlaylistCache } from "../src/background/media-sniffer.js";
import { createNativeClient, detectBrowser } from "../src/background/native.js";
import { RequestCache } from "../src/background/requests.js";
import {
  CHROMIUM_PUBLIC_KEY_B64,
  EXPECTED_CHROMIUM_EXTENSION_ID,
  FIREFOX_EXTENSION_ID,
  computeChromiumExtensionId,
} from "../build.mjs";
import { actionErrorKey, classifyConnectionError, connectionState, versionSkew } from "../src/shared/connection.js";
import { getStrings } from "../src/shared/i18n.js";
import { normalizeSiteInput } from "../src/shared/site-input.js";

const EXT_DIR = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");

describe("rules: shouldCaptureHeaders", () => {
  const baseDetails = {
    method: "GET",
    url: "https://cdn.example.com/files/archive.zip",
    statusCode: 200,
    type: "main_frame",
    responseHeaders: [
      { name: "Content-Type", value: "application/zip" },
      { name: "Content-Disposition", value: 'attachment; filename="archive.zip"' },
    ],
  };

  it("captures valid 200 main_frame/sub_frame attachments", () => {
    assert.equal(shouldCaptureHeaders(baseDetails, { enabled: true }), true);
    assert.equal(shouldCaptureHeaders({ ...baseDetails, type: "sub_frame" }, { enabled: true }), true);
  });

  it("rejects non-200 status codes (404, 302, 206, missing)", () => {
    assert.equal(shouldCaptureHeaders({ ...baseDetails, statusCode: 404 }, {}), false);
    assert.equal(shouldCaptureHeaders({ ...baseDetails, statusCode: 302 }, {}), false);
    assert.equal(shouldCaptureHeaders({ ...baseDetails, statusCode: 206 }, {}), false);
    assert.equal(shouldCaptureHeaders({ ...baseDetails, statusCode: undefined }, {}), false);
  });

  it("rejects resource type other and non-GET / non-http(s)", () => {
    assert.equal(shouldCaptureHeaders({ ...baseDetails, type: "other" }, {}), false);
    assert.equal(shouldCaptureHeaders({ ...baseDetails, type: "xmlhttprequest" }, {}), false);
    assert.equal(shouldCaptureHeaders({ ...baseDetails, method: "POST" }, {}), false);
    assert.equal(shouldCaptureHeaders({ ...baseDetails, url: "blob:https://example.com/1" }, {}), false);
  });

  it("does not match inline disposition containing attachment in filename", () => {
    const details = {
      ...baseDetails,
      responseHeaders: [
        { name: "Content-Type", value: "text/html" },
        { name: "Content-Disposition", value: 'inline; filename="attachment.zip"' },
      ],
    };
    assert.equal(shouldCaptureHeaders(details, {}), false);
  });

  it("applies GENERIC_MIMES rule (#137): rejects .blend, captures .php and extensionless", () => {
    for (const mime of ["application/octet-stream", "binary/octet-stream", "force-download", "application/force-download"]) {
      assert.equal(GENERIC_MIMES.has(mime), true);
      assert.equal(
        shouldCaptureHeaders({
          method: "GET",
          url: "https://example.com/models/scene.blend",
          statusCode: 200,
          type: "main_frame",
          responseHeaders: [{ name: "Content-Type", value: mime }],
        }, {}),
        false,
        `expected ${mime} + .blend to be false`
      );
      assert.equal(
        shouldCaptureHeaders({
          method: "GET",
          url: "https://example.com/download.php?id=99",
          statusCode: 200,
          type: "main_frame",
          responseHeaders: [{ name: "Content-Type", value: mime }],
        }, {}),
        true,
        `expected ${mime} + .php to be true`
      );
      assert.equal(
        shouldCaptureHeaders({
          method: "GET",
          url: "https://example.com/dl/99123",
          statusCode: 200,
          type: "main_frame",
          responseHeaders: [{ name: "Content-Type", value: mime }],
        }, {}),
        true,
        `expected ${mime} + extensionless to be true`
      );
    }
  });

  it("expands DISPLAYABLE set and respects excludedSites, incognito, enabled, minSizeKb", () => {
    for (const mime of ["image/avif", "audio/flac", "audio/wav", "text/csv", "application/ogg", "application/x-xpinstall", "application/x-x509-ca-cert"]) {
      assert.equal(DISPLAYABLE.has(mime), true, `missing ${mime}`);
    }
    assert.equal(shouldCaptureHeaders({ ...baseDetails, incognito: true }, {}), false);
    assert.equal(shouldCaptureHeaders({ ...baseDetails, incognito: true }, { allowIncognito: true }), true);
    assert.equal(shouldCaptureHeaders(baseDetails, { enabled: false }), false);
    assert.equal(shouldCaptureHeaders(baseDetails, { excludedSites: ["example.com"] }), false);
    assert.equal(shouldCaptureHeaders({
      ...baseDetails,
      responseHeaders: [...baseDetails.responseHeaders, { name: "Content-Length", value: "512" }],
    }, { minSizeKb: 10 }), false);
  });
});

describe("rules: Content-Disposition & URL filename parsing", () => {
  it("parses quoted filenames containing semicolons without splitting", () => {
    assert.equal(filenameFromDisposition('attachment; filename="a;b.zip"'), "a;b.zip");
    assert.equal(filenameFromDisposition('attachment; filename="report;v2;final.pdf"; size=123'), "report;v2;final.pdf");
    assert.equal(filenameFromDisposition('attachment; filename="quote\\"here;ok.txt"'), 'quote"here;ok.txt');
  });

  it("decodes RFC 5987 filename* with priority over filename", () => {
    assert.equal(
      filenameFromDisposition("attachment; filename=\"fallback.pdf\"; filename*=UTF-8''%C3%B6zet%20dosya%20+%20ek.pdf"),
      "özet dosya + ek.pdf"
    );
    assert.equal(decodeRfc5987("UTF-8'tr'g%C3%B6rsel%201.png"), "görsel 1.png");
  });

  it("decodes RFC 2047 B and Q encoded-words", () => {
    const bEncoded = "=?UTF-8?B?w7Z6ZXQgZG9zeWEuemlw?=";
    assert.equal(decodeRfc2047(bEncoded), "özet dosya.zip");
    assert.equal(filenameFromDisposition(`attachment; filename="${bEncoded}"`), "özet dosya.zip");

    const qEncoded = "=?UTF-8?Q?rapor_=C3=A7al=C4=B1=C5=9Fmas=C4=B1.pdf?=";
    assert.equal(decodeRfc2047(qEncoded), "rapor çalışması.pdf");
    assert.equal(filenameFromDisposition(`attachment; filename="${qEncoded}"`), "rapor çalışması.pdf");
  });

  it("preserves + characters in URL filename fallback", () => {
    assert.equal(filenameFromUrl("https://example.com/files/c++_guide+v2%20final.pdf"), "c++_guide+v2 final.pdf");
    assert.equal(filenameFromUrl("https://example.com/"), "download.bin");
  });

  it("strips path traversal segments from disposition filenames", () => {
    assert.equal(filenameFromDisposition('attachment; filename="../../etc/passwd"'), "passwd");
  });
});

describe("rules: ACCOUNT_LOCK_SITES, ClearTabFilter, requestVerdict, parseSrcset", () => {
  it("matches ACCOUNT_LOCK_SITES and subdomains", () => {
    for (const host of ["instagram.com", "threads.net", "facebook.com", "linkedin.com", "netflix.com", "primevideo.com", "hotstar.com"]) {
      assert.equal(ACCOUNT_LOCK_SITES.has(host), true);
      assert.equal(isAccountLockUrl(`https://www.${host}/video/123`), true);
    }
    assert.equal(isAccountLockUrl("https://notinstagram.com/file.zip"), false);
    assert.equal(isAccountLockUrl("https://github.com/org/repo"), false);
  });

  it("ClearTabFilter ignores repeated loads and #fragment changes", () => {
    const filter = new ClearTabFilter();
    assert.equal(filter.shouldClear(1, "https://example.com/watch?v=1#top"), true);
    assert.equal(filter.shouldClear(1, "https://example.com/watch?v=1#comments"), false);
    assert.equal(filter.shouldClear(1, "https://example.com/watch?v=1"), false);
    assert.equal(filter.shouldClear(1, "https://example.com/watch?v=2"), true);
    assert.equal(filter.shouldClear(-1, "https://example.com/"), false);
  });

  it("requestVerdict handles iso.segment, media non-audio, audio, HLS, DASH", () => {
    assert.equal(requestVerdict({ url: "https://cdn.test/seg1.m4s", contentType: "video/iso.segment", resourceType: "xmlhttprequest" }), false);
    assert.equal(requestVerdict({ url: "https://cdn.test/init.mp4", contentType: "video/iso.segment", resourceType: "media" }), false);
    assert.equal(requestVerdict({ url: "https://cdn.test/song.mp3", contentType: "audio/mpeg", resourceType: "media" }), false);
    assert.equal(requestVerdict({ url: "https://cdn.test/clip.mp4", contentType: "video/mp4", resourceType: "media" }), true);
    assert.equal(requestVerdict({ url: "https://cdn.test/master.m3u8", contentType: "application/vnd.apple.mpegurl", resourceType: "xmlhttprequest" }), true);
    assert.equal(requestVerdict({ url: "https://cdn.test/manifest.mpd", contentType: "application/dash+xml", resourceType: "xmlhttprequest" }), true);
  });

  it("parseSrcset handles commas inside CDN URLs and data URIs", () => {
    const parsed = parseSrcset(
      "https://res.cloudinary.com/demo/image/upload/w_400,h_300,c_fill/sample.jpg 1x, https://res.cloudinary.com/demo/image/upload/w_800,h_600,c_fill/sample.jpg 2x"
    );
    assert.deepEqual(parsed, [
      "https://res.cloudinary.com/demo/image/upload/w_400,h_300,c_fill/sample.jpg",
      "https://res.cloudinary.com/demo/image/upload/w_800,h_600,c_fill/sample.jpg",
    ]);

    const withWidth = parseSrcset("https://img.example.com/a,b,c.webp 480w, https://img.example.com/d,e.webp 960w");
    assert.deepEqual(withWidth, [
      "https://img.example.com/a,b,c.webp",
      "https://img.example.com/d,e.webp",
    ]);
  });
});

describe("cookies: RFC 6265, CHIPS merge, incognito isolation, SameSite=Strict", () => {
  it("builds cookie header longest-path-first (RFC 6265 §5.4)", () => {
    const header = buildCookieHeader([
      { name: "root", value: "1", path: "/" },
      { name: "deep", value: "2", path: "/app/files/dl" },
      { name: "mid", value: "3", path: "/app" },
    ]);
    assert.equal(header, "deep=2; mid=3; root=1");
  });

  it("mergeCookieHeaders prioritizes sent header over store cookies", () => {
    const merged = mergeCookieHeaders(
      "sid=partitioned_val; theme=dark",
      [
        { name: "sid", value: "unpartitioned_val", path: "/" },
        { name: "lang", value: "tr", path: "/dl" },
        { name: "base", value: "ok", path: "/" },
      ]
    );
    assert.equal(merged, "sid=partitioned_val; theme=dark; lang=tr; base=ok");
  });

  it("pickCookieStoreId enforces strict incognito isolation (GHSA-gxhj)", () => {
    const ffStores = [
      { id: "firefox-default", incognito: false },
      { id: "firefox-private", incognito: true },
    ];
    assert.equal(pickCookieStoreId({ incognito: true }, ffStores), "firefox-private");
    assert.equal(pickCookieStoreId({ incognito: false }, ffStores), "firefox-default");

    const chromeStores = [
      { id: "0", incognito: false },
      { id: "1", incognito: true },
    ];
    assert.equal(pickCookieStoreId({ incognito: true }, chromeStores), "1");
    assert.equal(pickCookieStoreId({ incognito: false }, chromeStores), "0");

    // Missing private store MUST return null, NEVER fall back to normal store!
    assert.equal(pickCookieStoreId({ incognito: true }, [{ id: "0", incognito: false }]), null);
    assert.equal(pickCookieStoreId({ incognito: true }, [{ id: "firefox-default", incognito: false }]), null);
    assert.equal(pickCookieStoreId({ incognito: true }, []), null);
    assert.equal(pickCookieStoreId({ incognito: true, cookieStoreId: "0" }, [{ id: "0", incognito: false }]), null);
  });

  it("isSameSite respects shared hosting and 2-level ccTLDs", () => {
    assert.equal(getRegistrableSite("https://alice.github.io/page"), "alice.github.io");
    assert.equal(getRegistrableSite("https://bob.github.io/file"), "bob.github.io");
    assert.equal(isSameSite("https://alice.github.io/a", "https://bob.github.io/b"), false);
    assert.equal(isSameSite("https://site.co.uk/a", "https://cdn.site.co.uk/b"), true);
    assert.equal(isSameSite("https://a.com.tr/x", "https://b.com.tr/y"), false);
    assert.equal(isSameSite("http://example.com/a", "https://example.com/b"), false);
  });

  it("storeCookiesToAdd drops SameSite=Strict on cross-site initiated downloads (GHSA-v77r)", () => {
    const store = [
      { name: "strict_tok", value: "s", sameSite: "strict", path: "/" },
      { name: "lax_tok", value: "l", sameSite: "lax", path: "/" },
      { name: "none_tok", value: "n", sameSite: "no_restriction", path: "/" },
    ];
    const cross = storeCookiesToAdd(store, {
      sentHeader: "none_tok=sent",
      initiatorUrl: "https://evil.example.org/click",
      targetUrl: "https://bank.example.com/export.csv",
    });
    assert.deepEqual(cross.map((c) => c.name), ["lax_tok"]);

    const same = storeCookiesToAdd(store, {
      sentHeader: "",
      initiatorUrl: "https://app.example.com/dashboard",
      targetUrl: "https://cdn.example.com/export.csv",
    });
    assert.deepEqual(same.map((c) => c.name), ["strict_tok", "lax_tok", "none_tok"]);
  });

  it("gatherCookiesForDownload strips cookies on ACCOUNT_LOCK_SITES without calling getAll", async () => {
    let called = false;
    const cookiesApi = {
      async getAllCookieStores() {
        called = true;
        return [];
      },
      async getAll() {
        called = true;
        return [{ name: "session", value: "secret" }];
      },
    };
    const res = await gatherCookiesForDownload({
      cookiesApi,
      url: "https://www.instagram.com/reel/abc",
      sentHeader: "sessionid=secret",
      incognito: false,
    });
    assert.deepEqual(res, { cookies: "", finalUrlCookies: "" });
    assert.equal(called, false);
  });

  it("gatherCookiesForDownload supports Firefox FPI scoped firstPartyDomain fallback", async () => {
    const seenQueries = [];
    const cookiesApi = {
      async getAllCookieStores() {
        return [{ id: "firefox-default", incognito: false }];
      },
      async getAll(query) {
        seenQueries.push(query);
        if (!("firstPartyDomain" in query)) {
          throw new Error("firstPartyDomain required");
        }
        return [{ name: "auth", value: "fpi_ok", path: "/" }];
      },
    };
    const res = await gatherCookiesForDownload({
      cookiesApi,
      url: "https://files.example.com/a.zip",
      initiatorUrl: "https://files.example.com/page",
    });
    assert.equal(res.cookies, "auth=fpi_ok");
    assert.equal(seenQueries.some((q) => q.firstPartyDomain === "example.com"), true);
    assert.equal(seenQueries.some((q) => q.firstPartyDomain === null), false);
  });
});

describe("background: BypassTracker, PendingTracker, RequestCache, MediaSniffer, dropBrowserCopy", () => {
  it("BypassTracker honors 15s URL window, 2.5s general window, max 50, and holdToCapture", () => {
    const bt = new BypassTracker();
    bt.record({ url: "https://example.com/a.zip", altKey: true, at: 10000 });
    assert.equal(bt.shouldBypass("https://other.com/b.zip", 12000), true);
    assert.equal(bt.shouldBypass("https://other.com/b.zip", 13000), false);
    assert.equal(bt.shouldBypass("https://example.com/a.zip", 24000), true);
    assert.equal(bt.shouldAllowCapture("https://other.com/c.zip", { holdToCapture: true, now: 20000 }), false);
    assert.equal(bt.shouldAllowCapture("https://example.com/a.zip", { holdToCapture: true, now: 20000 }), true);
    assert.equal(bt.shouldBypass("https://example.com/a.zip", 26000), false);

    for (let i = 0; i < 80; i += 1) {
      bt.record({ url: `https://example.com/${i}`, altKey: false, at: 30000 + i });
    }
    assert.equal(bt.events.length, 50);
  });

  it("dropBrowserCopy falls back to search + removeFile + erase on 'already complete' (#371)", async () => {
    const ops = [];
    const downloadsApi = {
      async cancel(id) {
        ops.push(["cancel", id]);
        throw new Error("Download already complete");
      },
      async search(query) {
        ops.push(["search", query]);
        return [{ id: query.id, state: "complete", exists: true }];
      },
      async removeFile(id) {
        ops.push(["removeFile", id]);
      },
      async erase(query) {
        ops.push(["erase", query]);
      },
    };
    const res = await dropBrowserCopy(downloadsApi, 42);
    assert.deepEqual(res, { cancelled: false, removedFile: true, erased: true });
    assert.deepEqual(ops, [
      ["cancel", 42],
      ["search", { id: 42 }],
      ["removeFile", 42],
      ["erase", { id: 42 }],
    ]);
  });

  it("PendingTracker claims before send, deduplicates, and sweeps expired entries", () => {
    const pt = new PendingTracker({ ttlMs: 1000, maxEntries: 3 });
    assert.equal(pt.claim("https://a.com/1", 100), true);
    assert.equal(pt.claim("https://a.com/1", 200), false);
    pt.markAccepted("https://a.com/1", 200);
    assert.equal(pt.hasAccepted("https://a.com/1", 500), true);
    assert.equal(pt.hasAccepted("https://a.com/1", 1500), false);
  });

  it("RequestCache enforces TTL, max entries, and +5s completed retention", () => {
    const rc = new RequestCache({ ttlMs: 60000, maxEntries: 2, completedRetentionMs: 5000 });
    rc.recordSendHeaders({
      requestId: "r1",
      url: "https://ex.com/1",
      method: "GET",
      tabId: 1,
      frameId: 0,
      requestHeaders: [{ name: "Cookie", value: "a=1" }, { name: "Referer", value: "https://ex.com/" }],
    }, 1000);
    rc.markCompleted("r1", 2000);
    assert.equal(rc.getByRequestId("r1", 6999)?.cookie, "a=1");
    assert.equal(rc.getByRequestId("r1", 7001), null);

    rc.recordSendHeaders({ requestId: "r2", url: "https://ex.com/2", requestHeaders: [] }, 8000);
    rc.recordSendHeaders({ requestId: "r3", url: "https://ex.com/3", requestHeaders: [] }, 8001);
    rc.recordSendHeaders({ requestId: "r4", url: "https://ex.com/4", requestHeaders: [] }, 8002);
    assert.equal(rc.byRequestId.size, 2);
  });

  it("PlaylistCache enforces #EXTM3U, 256 KiB single cap, 64 entry LRU, and 2 MiB cap", () => {
    assert.equal(isValidM3u8Body("#EXTM3U\n#EXT-X-VERSION:3\n"), true);
    assert.equal(isValidM3u8Body("not a playlist"), false);

    const cache = new PlaylistCache();
    assert.equal(cache.set(1, "https://cdn/bad.m3u8", "<html></html>"), false);
    assert.equal(cache.set(1, "https://cdn/huge.m3u8", "#EXTM3U\n" + "a".repeat(256 * 1024)), false);

    for (let i = 0; i < 70; i += 1) {
      assert.equal(cache.set(1, `https://cdn/${i}.m3u8`, `#EXTM3U\n#ID:${i}\n`), true);
    }
    assert.equal(cache.entries.size, 64);
    assert.equal(cache.get(1, "https://cdn/0.m3u8"), null);
    assert.ok(cache.get(1, "https://cdn/69.m3u8"));
  });

  it("MediaSniffer clears only on real URL change, not #fragment change, and supports Firefox filterResponseData tee", () => {
    const sniffer = new MediaSniffer();
    assert.equal(sniffer.onNavigation(7, "https://video.test/watch#t=10"), true);
    sniffer.observeResponse({
      tabId: 7,
      url: "https://cdn.test/master.m3u8",
      type: "xmlhttprequest",
      method: "GET",
      statusCode: 200,
      responseHeaders: [{ name: "Content-Type", value: "application/vnd.apple.mpegurl" }],
    });
    assert.equal(sniffer.listTabMedia(7).media.length, 1);

    assert.equal(sniffer.onNavigation(7, "https://video.test/watch#t=25"), false);
    assert.equal(sniffer.listTabMedia(7).media.length, 1);

    const written = [];
    const fakeFilter = {
      write(chunk) { written.push(chunk); },
      close() {},
      ondata: null,
      onstop: null,
      onerror: null,
    };
    sniffer.attachFirefoxFilter(
      { filterResponseData: () => fakeFilter },
      {
        requestId: "fx-1",
        tabId: 7,
        url: "https://cdn.test/tee.m3u8",
        statusCode: 200,
        responseHeaders: [{ name: "Content-Type", value: "application/x-mpegurl" }],
      }
    );
    const body = "#EXTM3U\n#EXT-X-VERSION:3\nstream.ts\n";
    const bytes = new TextEncoder().encode(body);
    fakeFilter.ondata({ data: bytes.buffer });
    fakeFilter.onstop();
    assert.equal(written.length, 1);
    assert.equal(sniffer.getCaptureExtras(7, "https://cdn.test/tee.m3u8").manifestBody, body);

    assert.equal(sniffer.onNavigation(7, "https://video.test/other"), true);
    assert.equal(sniffer.listTabMedia(7).media.length, 0);
  });

  it("chunkBatchItems keeps every chunk under 512 KiB", () => {
    const items = Array.from({ length: 1200 }, (_, i) => ({
      url: `https://example.com/files/item-${i}-` + "x".repeat(600),
      filename: `item-${i}.bin`,
    }));
    const chunks = chunkBatchItems(items);
    assert.ok(chunks.length > 1);
    let total = 0;
    for (const chunk of chunks) {
      total += chunk.length;
      const bytes = new TextEncoder().encode(JSON.stringify({ type: "captureBatch", requestId: "batch-1", items: chunk })).byteLength;
      assert.ok(bytes < 512 * 1024, `chunk exceeded 512 KiB: ${bytes}`);
    }
    assert.equal(total, items.length);
  });

  it("native client sets deadlineMs, requestId, backoff, and red ! badge on disconnect", async () => {
    const badge = { text: "", color: "" };
    const sent = [];
    let disconnectCb = null;
    const mockRuntime = {
      lastError: { message: "Specified native messaging host not found." },
      connectNative() {
        return {
          onMessage: { addListener() {} },
          onDisconnect: { addListener(fn) { disconnectCb = fn; } },
          postMessage(msg) {
            sent.push(msg);
            disconnectCb();
          },
          disconnect() {},
        };
      },
      sendNativeMessage() {
        return Promise.reject(new Error("missing"));
      },
    };
    const mockAction = {
      setBadgeText({ text }) { badge.text = text; },
      setBadgeBackgroundColor({ color }) { badge.color = color; },
    };

    const client = createNativeClient({ runtime: mockRuntime, action: mockAction });
    const before = Date.now();
    const reply = await client.send({ type: "capture", url: "https://example.com/a.zip" });
    assert.equal(reply, null);
    assert.equal(badge.text, "!");
    assert.equal(badge.color, "#dc2626");
    assert.ok(sent[0].requestId);
    assert.ok(sent[0].deadlineMs >= before + 17000 && sent[0].deadlineMs <= Date.now() + 19000);
    assert.equal(client.getStatus().backoffActive, true);

    // During backoff window, non-forced calls should not spawn a new port.
    const countBefore = sent.length;
    const second = await client.send({ type: "capture", url: "https://example.com/b.zip" });
    assert.equal(second, null);
    assert.equal(sent.length, countBefore);
  });

  it("native client correlates out-of-order requestIds and ignores stale requestIds", async () => {
    let onMessageCb = null;
    const sent = [];
    const mockRuntime = {
      connectNative() {
        return {
          onMessage: { addListener(fn) { onMessageCb = fn; } },
          onDisconnect: { addListener() {} },
          postMessage(msg) { sent.push(msg); },
          disconnect() {},
        };
      },
    };
    const client = createNativeClient({ runtime: mockRuntime, prefix: "t" });
    const p1 = client.send({ type: "ping" });
    const p2 = client.send({ type: "ping" });
    // Stale reply must not settle either request.
    onMessageCb({ requestId: "t-999", ok: true, accepted: false });
    // Out-of-order replies settle the matching requests.
    onMessageCb({ requestId: sent[1].requestId, ok: true, accepted: false, version: "2" });
    onMessageCb({ requestId: sent[0].requestId, ok: true, accepted: false, version: "1" });
    const [r1, r2] = await Promise.all([p1, p2]);
    assert.equal(r1.version, "1");
    assert.equal(r2.version, "2");
  });

  it("native client falls back to sendNativeMessage when connectNative throws", async () => {
    let oneShotCalled = 0;
    const mockRuntime = {
      connectNative() { throw new Error("no port"); },
      async sendNativeMessage(_host, msg) {
        oneShotCalled += 1;
        return { requestId: msg.requestId, ok: true, accepted: true, version: "0.2.0" };
      },
    };
    const client = createNativeClient({ runtime: mockRuntime });
    const reply = await client.send({ type: "hello", noLaunch: true }, { forceProbe: true });
    assert.equal(oneShotCalled, 1);
    assert.equal(reply.ok, true);
    assert.equal(client.getStatus().connected, true);
  });

  it("keeps the connection when the app refuses one download action", async () => {
    let onMessageCb = null;
    let error = "";
    const client = createNativeClient({
      runtime: {
        connectNative() {
          return {
            onMessage: { addListener(cb) { onMessageCb = cb; } },
            onDisconnect: { addListener() {} },
            postMessage(msg) {
              const ok = msg.type === "hello";
              queueMicrotask(() => onMessageCb({ requestId: msg.requestId, ok, ...(ok ? {} : { error }) }));
            },
            disconnect() {},
          };
        },
      },
    });
    await client.probeHello({ forceProbe: true });
    error = "İndirme bulunamadı";
    assert.equal((await client.send({ type: "downloadAction" })).ok, false);
    assert.equal(client.getStatus().connected, true);
    error = "Uygulama çalışmıyor";
    await client.send({ type: "downloadAction" });
    assert.equal(client.getStatus().connected, false);
    client.close();
  });

  it("names the browser in hello, and omits the field when unsure", async () => {
    const brands = (...names) => ({ userAgentData: { brands: names.map((brand) => ({ brand })) } });
    const firefox = (name) => ({ async getBrowserInfo() { return { name }; } });
    assert.equal(await detectBrowser(firefox("Firefox"), {}), "firefox");
    assert.equal(await detectBrowser(firefox("LibreWolf"), {}), "librewolf");
    assert.equal(await detectBrowser({}, { brave: {}, ...brands("Chromium") }), "brave");
    assert.equal(await detectBrowser({}, brands("Chromium", "Microsoft Edge")), "edge");
    assert.equal(await detectBrowser({}, brands("Chromium", "Google Chrome")), "chrome");
    assert.equal(await detectBrowser({}, { userAgent: "Chrome/1 Vivaldi/7", ...brands("Google Chrome") }), "vivaldi");
    assert.equal(await detectBrowser({}, brands("Chromium")), "chromium");
    assert.equal(await detectBrowser({}, { userAgent: "Chrome/1 OPR/9" }), undefined);
    assert.equal(await detectBrowser({}, undefined), undefined);

    for (const [nav, expected] of [[brands("Google Chrome"), "chrome"], [{}, undefined]]) {
      let sent = null;
      const client = createNativeClient({
        navigator: nav,
        runtime: {
          connectNative() { throw new Error("no port"); },
          async sendNativeMessage(_host, msg) {
            sent = msg;
            return { requestId: msg.requestId, ok: true };
          },
        },
      });
      await client.probeHello({ forceProbe: true });
      assert.equal(sent.type, "hello");
      assert.equal(sent.browser, expected);
      assert.equal("browser" in sent, expected !== undefined);
    }
  });
});

describe("build artifacts: dist/firefox, dist/chromium, root mirror, CSS rules", () => {
  it("computes expected Chromium extension ID from hardcoded RSA SPKI key", () => {
    assert.equal(computeChromiumExtensionId(CHROMIUM_PUBLIC_KEY_B64), EXPECTED_CHROMIUM_EXTENSION_ID);
    assert.match(EXPECTED_CHROMIUM_EXTENSION_ID, /^[a-p]{32}$/);
  });

  it("validates dist/firefox manifest and scripts", () => {
    const ffDir = path.join(EXT_DIR, "dist", "firefox");
    const manifest = JSON.parse(fs.readFileSync(path.join(ffDir, "manifest.json"), "utf8"));
    assert.equal(manifest.manifest_version, 3);
    assert.equal(manifest.browser_specific_settings.gecko.id, FIREFOX_EXTENSION_ID);
    assert.equal(manifest.browser_specific_settings.gecko.strict_min_version, "128.0");
    assert.ok(Array.isArray(manifest.background.scripts));
    assert.ok(manifest.permissions.includes("webRequestBlocking"));
    assert.equal(manifest.action.default_popup, "popup.html");

    for (const rel of ["background.js", "popup.js", "content/bypass.js", "content/track-watcher.js", "content/collector.js"]) {
      const code = fs.readFileSync(path.join(ffDir, rel), "utf8");
      new vm.Script(code, { filename: rel });
      assert.equal(/^\s*(import|export)\s/m.test(code), false, `${rel} contains ESM import/export`);
    }
  });

  it("validates dist/chromium manifest, key, MAIN world hls-hook, and scripts", () => {
    const crDir = path.join(EXT_DIR, "dist", "chromium");
    const manifest = JSON.parse(fs.readFileSync(path.join(crDir, "manifest.json"), "utf8"));
    assert.equal(manifest.manifest_version, 3);
    assert.equal(manifest.key, CHROMIUM_PUBLIC_KEY_B64);
    assert.equal(manifest.minimum_chrome_version, "116");
    assert.equal(manifest.background.service_worker, "background.js");
    assert.equal(manifest.permissions.includes("webRequestBlocking"), false);
    const hlsHook = manifest.content_scripts.find((cs) => cs.js.includes("content/hls-hook.js"));
    assert.ok(hlsHook);
    assert.equal(hlsHook.world, "MAIN");
    assert.equal(hlsHook.run_at, "document_start");

    for (const rel of ["background.js", "popup.js", "content/bypass.js", "content/hls-hook.js", "content/hls-relay.js", "content/track-watcher.js", "content/collector.js"]) {
      const code = fs.readFileSync(path.join(crDir, rel), "utf8");
      new vm.Script(code, { filename: rel });
      assert.equal(/^\s*(import|export)\s/m.test(code), false, `${rel} contains ESM import/export`);
    }
  });

  it("copies Firefox build to extension root and forbids backdrop-filter/filter in page CSS (#369)", () => {
    for (const rel of ["manifest.json", "background.js", "popup.html", "popup.css", "popup.js", "options.html", "options.css", "options.js", "theme.css", "content/bypass.js", "content/track-watcher.js", "content/collector.js"]) {
      const built = fs.readFileSync(path.join(EXT_DIR, "dist", "firefox", rel));
      const root = fs.readFileSync(path.join(EXT_DIR, rel));
      assert.deepEqual(root, built, `root ${rel} differs from dist/firefox/${rel}`);
    }
    for (const name of ["popup.css", "options.css", "theme.css"]) {
      const css = fs.readFileSync(path.join(EXT_DIR, name), "utf8");
      assert.equal(/\bbackdrop-filter\s*:/i.test(css), false, `${name} must not use backdrop-filter`);
      assert.equal(/(^|[;\s{])filter\s*:/i.test(css), false, `${name} must not use filter`);
    }
  });

  it("emits .xpi, chromium-store without key, icons, and _locales", () => {
    const xpiPath = path.join(EXT_DIR, "dist", "mdm-extension-firefox.xpi");
    assert.ok(fs.existsSync(xpiPath), "mdm-extension-firefox.xpi missing");
    assert.ok(fs.statSync(xpiPath).size > 1000, ".xpi looks unexpectedly small");

    const storeManifest = JSON.parse(
      fs.readFileSync(path.join(EXT_DIR, "dist", "chromium-store", "manifest.json"), "utf8")
    );
    assert.equal("key" in storeManifest, false, "chromium-store manifest must omit key");
    assert.equal(storeManifest.default_locale, "en");

    const overlay = "content/video-overlay.js";
    for (const [target, expected] of [["firefox", true], ["chromium", true], ["chromium-store", false]]) {
      const dir = path.join(EXT_DIR, "dist", target);
      const manifest = JSON.parse(fs.readFileSync(path.join(dir, "manifest.json"), "utf8"));
      assert.equal(manifest.content_scripts.some((cs) => cs.js.includes(overlay)), expected, `${target} manifest overlay`);
      assert.equal(fs.existsSync(path.join(dir, overlay)), expected, `${target} overlay file`);
    }
    assert.ok(fs.existsSync(path.join(EXT_DIR, "dist", "chromium-store", "icons", "icon-128.png")));
    assert.ok(fs.existsSync(path.join(EXT_DIR, "dist", "chromium-store", "_locales", "tr", "messages.json")));
    assert.ok(fs.existsSync(path.join(EXT_DIR, "dist", "chromium-store", "_locales", "en", "messages.json")));
  });
});

describe("v0.3.0 helpers: i18n, 206 MP4 rule, link classification, cross-origin redirect strip", () => {
  it("resolves TR/EN strings cleanly", async () => {
    const { resolveLang } = await import("../src/shared/i18n.js");
    assert.equal(resolveLang("tr"), "tr");
    assert.equal(resolveLang("en"), "en");
    assert.equal(getStrings("tr").tabSettings, "Ayarlar");
    assert.equal(getStrings("en").tabSettings, "Settings");
  });

  it("ignores mid-file 206 MP4 range seeks and classifies links", async () => {
    const rules = await import("../src/shared/rules.js");
    assert.equal(
      rules.requestVerdict({
        url: "https://cdn.test/video.mp4",
        contentType: "video/mp4",
        resourceType: "media",
        statusCode: 206,
        contentRange: "bytes 1048576-2097151/10000000",
      }),
      false
    );
    assert.equal(
      rules.requestVerdict({
        url: "https://cdn.test/video.mp4",
        contentType: "video/mp4",
        resourceType: "media",
        statusCode: 206,
        contentRange: "bytes 0-1048575/10000000",
      }),
      true
    );
    assert.equal(rules.classifyLinkCategory("https://ex.test/movie.mkv"), "video");
    assert.equal(rules.classifyLinkCategory("https://ex.test/archive.zip"), "archive");
    assert.equal(rules.isLikelyDownloadUrl("https://ex.test/about", "a"), false);
    assert.equal(rules.isLikelyDownloadUrl("https://ex.test/setup.exe", "a"), true);
    assert.equal(rules.qualityLabelFromUrl("https://cdn.test/stream_1080p.m3u8"), "1080p");
  });

  it("strips Cookie and Authorization on cross-origin redirect in RequestCache", () => {
    const cache = new RequestCache();
    cache.recordSendHeaders({
      requestId: "r-xorigin",
      url: "https://a.example/download",
      requestHeaders: [
        { name: "Cookie", value: "sid=secret" },
        { name: "Authorization", value: "Bearer tok" },
      ],
    });
    cache.recordRedirect({
      requestId: "r-xorigin",
      url: "https://a.example/download",
      redirectUrl: "https://b.cdn.example/file.bin",
    });
    const entry = cache.getByUrl("https://b.cdn.example/file.bin");
    assert.ok(entry);
    assert.equal(entry.cookie, "");
    assert.equal(entry.authorization, "");
  });

  it("isolates RequestCache by incognito/cookieStoreId and blocks spoofed HLS/subtitle inputs", () => {
    const cache = new RequestCache({ shouldSkipIncognito: () => true });
    cache.recordSendHeaders({
      requestId: "r-norm",
      url: "https://same.example/file.zip",
      incognito: false,
      cookieStoreId: "firefox-default",
      requestHeaders: [{ name: "Cookie", value: "sid=normal" }],
    });
    // Incognito skipped when allowIncognito is false.
    cache.recordSendHeaders({
      requestId: "r-incog",
      url: "https://same.example/file.zip",
      incognito: true,
      cookieStoreId: "firefox-private",
      requestHeaders: [{ name: "Cookie", value: "sid=private" }],
    });
    assert.equal(cache.getByUrl("https://same.example/file.zip", Date.now(), { incognito: true, cookieStoreId: "firefox-private" }), null);
    assert.equal(cache.getByUrl("https://same.example/file.zip", Date.now(), { incognito: false, cookieStoreId: "firefox-container-2" }), null);
    assert.equal(cache.getByUrl("https://same.example/file.zip", Date.now(), { incognito: false, cookieStoreId: "firefox-default" })?.cookie, "sid=normal");

    const sniffer = new MediaSniffer();
    assert.equal(sniffer.recordPlaylistBody(1, "https://evil.example/forged.m3u8", "#EXTM3U\nhttp://127.0.0.1/\n", { requireObserved: true }), false);
    assert.equal(sniffer.recordSubtitle(1, { label: "bad", lang: "en", url: "javascript:alert(1)" }), false);
  });

  it("repairs Turkish mojibake and percent-encoded filenames and registers page videos", () => {
    const trBytes = Buffer.from("kış_raporu.pdf", "utf8");
    const mojibake = Array.from(trBytes, (b) => String.fromCharCode(b)).join("");
    assert.equal(
      filenameFromDisposition(`attachment; filename="${mojibake}"`),
      "kış_raporu.pdf"
    );
    assert.equal(
      filenameFromDisposition(`attachment; filename="k%C4%B1%C5%9F_raporu.pdf"`),
      "kış_raporu.pdf"
    );

    const sniffer = new MediaSniffer();
    assert.equal(
      sniffer.recordPageVideo(7, {
        url: "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
        title: "Türkçe Video Başlığı: Örnek!",
        site: "youtube",
      }),
      true
    );
    const listed = sniffer.listTabMedia(7);
    assert.equal(listed.media.length, 1);
    assert.equal(listed.media[0].mediaKind, "ytdlp");
    assert.equal(listed.media[0].filename, "Türkçe Video Başlığı_ Örnek!.mp4");

    const overlayCss = fs.readFileSync(path.join(EXT_DIR, "src", "content", "video-overlay.js"), "utf8");
    assert.equal(/backdrop-filter\s*:/i.test(overlayCss), false);
    assert.equal(/\bfilter\s*:/i.test(overlayCss), false);
  });
});

describe("pages: connection states, versions, site input, translations, options", () => {
  it("maps native messaging errors to a cause", () => {
    const cases = {
      hostMissing: [
        "Specified native messaging host not found.",
        "No such native application com.mydownloadmanager.host",
        "Failed to start native messaging host.",
        "Invalid native messaging host name specified.",
      ],
      forbidden: [
        "Access to the specified native messaging host is forbidden.",
        "This extension does not have permission to use native application com.mydownloadmanager.host",
      ],
      appUnavailable: [
        "timeout",
        "empty_reply",
        "Uygulama çalışmıyor",
        "Uygulama bağlantısı kapandı",
        "Uygulama meşgul",
        "Uygulama bulunamadı",
        "Uygulamaya bağlanılamadı",
        "Too many concurrent requests",
      ],
      other: [
        "disconnected",
        "connect_failed",
        "no_native_api",
        "oneshot_failed",
        "oneshot_throw",
        "post_failed",
        "native_error",
        "Native host has exited.",
        "Error when communicating with the native messaging host.",
        "An unexpected error occurred",
        "something new",
        "",
        null,
      ],
    };
    for (const [kind, errors] of Object.entries(cases)) {
      for (const error of errors) assert.equal(classifyConnectionError(error), kind, String(error));
    }
  });

  it("does not show a cached failure before the first ping", () => {
    const down = { connected: false, error: "timeout" };
    assert.equal(connectionState(down, false), "checking");
    assert.equal(connectionState(down, true), "appUnavailable");
    assert.equal(connectionState({ connected: true }, false), "connected");
  });

  it("compares versions numerically and ignores suffixes", () => {
    assert.equal(versionSkew("0.9.0", "0.10.0"), "extensionOld");
    assert.equal(versionSkew("0.10.0", "0.9.9"), "appOld");
    assert.equal(versionSkew("0.4.3", "0.4.3-beta"), null);
    assert.equal(versionSkew("0.4.3", "v0.4.3-beta.2"), null);
    assert.equal(versionSkew("0.4", "0.4.0"), null);
    assert.equal(versionSkew("0.4.3", null), null);
  });

  it("names the failed action", () => {
    assert.equal(actionErrorKey("Çalıştırılabilir dosyalar uygulama içinden onaylanarak açılmalıdır"), "openExecutableBlocked");
    assert.equal(actionErrorKey("boom"), "actionFailed");
  });

  it("accepts domains and URLs as excluded sites and rejects the rest", () => {
    assert.equal(normalizeSiteInput(" https://Example.com/a?b "), "example.com");
    assert.equal(normalizeSiteInput("*.cdn.example.com"), "cdn.example.com");
    assert.equal(normalizeSiteInput("localhost:8080"), "localhost");
    for (const bad of ["", "abc", "a b.com", "..", "http://"]) assert.equal(normalizeSiteInput(bad), "", bad);
  });

  it("has the same translation keys in both languages and every key the pages use", () => {
    const shape = (value) =>
      value && typeof value === "object" && !Array.isArray(value)
        ? Object.fromEntries(Object.keys(value).sort().map((key) => [key, shape(value[key])]))
        : typeof value;
    const tr = getStrings("tr");
    assert.deepEqual(shape(tr), shape(getStrings("en")));
    for (const status of ["queued", "downloading", "paused", "completed", "error", "cancelled", "failed"]) {
      assert.ok(tr.statuses[status], status);
    }
    for (const page of ["popup", "options"]) {
      const html = fs.readFileSync(path.join(EXT_DIR, "src", page, `${page}.html`), "utf8");
      const code = fs.readFileSync(path.join(EXT_DIR, "src", page, `${page}.js`), "utf8");
      const used = [
        ...html.matchAll(/data-i18n(?:-label|-placeholder)?="([^"]+)"/g),
        ...code.matchAll(/\bs\.([A-Za-z]+)/g),
      ].map((m) => m[1]);
      for (const key of used) assert.ok(key in tr, `${page}: missing string ${key}`);
    }
  });

  it("declares the options page in every build", () => {
    for (const target of ["firefox", "chromium", "chromium-store"]) {
      const dir = path.join(EXT_DIR, "dist", target);
      const manifest = JSON.parse(fs.readFileSync(path.join(dir, "manifest.json"), "utf8"));
      assert.deepEqual(manifest.options_ui, { page: "options.html", open_in_tab: true });
      for (const rel of ["options.html", "options.css", "options.js", "theme.css"]) {
        assert.ok(fs.existsSync(path.join(dir, rel)), `${target}/${rel}`);
      }
      new vm.Script(fs.readFileSync(path.join(dir, "options.js"), "utf8"));
    }
  });

  it("takes the disconnect reason from the port (Firefox)", async () => {
    let port;
    const runtime = {
      connectNative() {
        let onDisconnect;
        port = {
          onMessage: { addListener() {} },
          onDisconnect: { addListener(fn) { onDisconnect = fn; } },
          postMessage() {
            port.error = { message: "No such native application com.mydownloadmanager.host" };
            onDisconnect(port);
          },
          disconnect() {},
        };
        return port;
      },
    };
    const client = createNativeClient({ runtime });
    await client.send({ type: "hello" }, { forceProbe: true });
    assert.equal(classifyConnectionError(client.getStatus().error), "hostMissing");
    client.close();
  });
});
