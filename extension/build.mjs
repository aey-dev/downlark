import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import vm from "node:vm";
import zlib from "node:zlib";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(__dirname, "..");
const SRC_DIR = path.join(__dirname, "src");
const DIST_FIREFOX = path.join(__dirname, "dist", "firefox");
const DIST_CHROMIUM = path.join(__dirname, "dist", "chromium");
const DIST_CHROMIUM_STORE = path.join(__dirname, "dist", "chromium-store");
const DIST_FIREFOX_XPI = path.join(__dirname, "dist", "mdm-extension-firefox.xpi");

// Fixed 2048-bit RSA SubjectPublicKeyInfo (DER, base64). Private key was discarded.
export const CHROMIUM_PUBLIC_KEY_B64 =
  "MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEArLbLNDWT9cv+jws3LKEqmSzaPcE4slSZgsFKV4AtneoEdg9eDQ7/dgM6HFLIJ9G1YFus5I+Va3rEsNxrkCKs6ut+wOLMe/rJI1aHFlSqBhUeSX1TNIVRgkaDo4Tq9OG1fRisBWM+PNbXjXqrKiJNkXHOdV5OwzixlCUJBhnDxliU58QTWj3scM/kD6Qv4/psOgwnkPSQ8j4xEwGscvhsmv0gfIszafEFgYP5S3L2IL3pm+6hk3zsKIUk0rgpaqoSuYCsCdqNtEqKW2fva8YNIPHqFkzStUF/ULRPikAjp3U7UNUm+iMqzczddmme3VRlxII4dB8emNig8UZZJ4tBywIDAQAB";

export const EXPECTED_CHROMIUM_EXTENSION_ID = "clfbglfpfmgfdfkpkdbakicjbbhjpeen";
export const FIREFOX_EXTENSION_ID = "my-download-manager@aey-dev.github.io";

function readWorkspaceVersion() {
  const cargoPath = path.join(REPO_ROOT, "Cargo.toml");
  const text = fs.readFileSync(cargoPath, "utf8");
  const m = text.match(/\[workspace\.package\][\s\S]*?^version\s*=\s*"([^"]+)"/m);
  if (!m) {
    throw new Error("Could not read version from [workspace.package] in Cargo.toml");
  }
  return m[1];
}

export const EXTENSION_VERSION = readWorkspaceVersion();

export function computeChromiumExtensionId(spkiBase64) {
  const der = Buffer.from(spkiBase64, "base64");
  const digest = crypto.createHash("sha256").update(der).digest();
  let id = "";
  for (let i = 0; i < 16; i += 1) {
    const byte = digest[i];
    id += String.fromCharCode(97 + (byte >> 4));
    id += String.fromCharCode(97 + (byte & 0x0f));
  }
  return id;
}

function stripEsmSyntax(source) {
  let code = source.replace(/\r\n/g, "\n");
  code = code.replace(/^[ \t]*import\s+(?:[\s\S]*?\s+from\s+)?["'][^"']+["'];?[ \t]*\n?/gm, "");
  code = code.replace(/^[ \t]*export\s+(?=(?:async\s+)?(?:function|class|const|let|var)\b)/gm, "");
  code = code.replace(/^[ \t]*export\s+default\s+/gm, "");
  code = code.replace(/^[ \t]*export\s*\{[^}]*\};?[ \t]*\n?/gm, "");
  return code;
}

function resolveDependencies(entryFile, visited = new Set(), order = []) {
  const resolved = path.resolve(entryFile);
  if (visited.has(resolved)) return order;
  visited.add(resolved);

  const source = fs.readFileSync(resolved, "utf8");
  const importRe = /^\s*import\s+(?:[\s\S]*?\s+from\s+)?["'](\.[^"']+)["'];?\s*$/gm;
  let match;
  while ((match = importRe.exec(source)) !== null) {
    const depPath = path.resolve(path.dirname(resolved), match[1]);
    resolveDependencies(depPath, visited, order);
  }
  order.push(resolved);
  return order;
}

function bundleIife(entryFile, { target, footer = "" } = {}) {
  const files = resolveDependencies(entryFile);
  const parts = files.map((file) => {
    const rel = path.relative(__dirname, file).replace(/\\/g, "/");
    const raw = fs.readFileSync(file, "utf8");
    let stripped = stripEsmSyntax(raw);
    if (target) {
      stripped = stripped.replaceAll("__TARGET__", JSON.stringify(target));
    }
    return `// --- ${rel} ---\n${stripped.trim()}\n`;
  });

  const body = parts.join("\n");
  const output = `(() => {\n"use strict";\n\n${body}${footer ? `\n${footer}\n` : ""}})();\n`;
  if (/^\s*(import|export)\s/m.test(output)) {
    throw new Error(`Bundled output for ${entryFile} still contains import/export syntax`);
  }
  new vm.Script(output, { filename: entryFile });
  return output;
}

function writeFileEnsureDir(filePath, content) {
  fs.mkdirSync(path.dirname(filePath), { recursive: true });
  fs.writeFileSync(filePath, content, typeof content === "string" ? "utf8" : undefined);
}

function copyFileEnsureDir(srcPath, dstPath) {
  fs.mkdirSync(path.dirname(dstPath), { recursive: true });
  const isText = /\.(js|html|css|json)$/i.test(dstPath);
  if (isText) {
    const normalized = fs.readFileSync(srcPath, "utf8").replace(/\r\n/g, "\n");
    fs.writeFileSync(dstPath, normalized, "utf8");
    if (dstPath.endsWith(".js")) {
      new vm.Script(normalized, { filename: dstPath });
    }
  } else {
    const content = fs.readFileSync(srcPath);
    fs.writeFileSync(dstPath, content);
  }
}

function cleanDir(dirPath) {
  fs.rmSync(dirPath, { recursive: true, force: true });
  fs.mkdirSync(dirPath, { recursive: true });
}

// --- Zero-dependency PNG icon renderer (matches MDM blue rounded-square download badge) ---
function crc32(buf) {
  let c = 0xffffffff;
  for (let i = 0; i < buf.length; i += 1) {
    c ^= buf[i];
    for (let k = 0; k < 8; k += 1) {
      c = (c >>> 1) ^ (c & 1 ? 0xedb88320 : 0);
    }
  }
  return (c ^ 0xffffffff) >>> 0;
}

function pngChunk(type, data) {
  const len = Buffer.alloc(4);
  len.writeUInt32BE(data.length, 0);
  const typeBuf = Buffer.from(type, "ascii");
  const crcBuf = Buffer.alloc(4);
  crcBuf.writeUInt32BE(crc32(Buffer.concat([typeBuf, data])), 0);
  return Buffer.concat([len, typeBuf, data, crcBuf]);
}

function renderBrandIconPng(size) {
  const raw = Buffer.alloc(size * (1 + size * 4));
  const r = size * 0.24;
  const cx = size * 0.5;
  const cy = size * 0.5;

  for (let y = 0; y < size; y += 1) {
    const rowOff = y * (1 + size * 4);
    raw[rowOff] = 0;
    for (let x = 0; x < size; x += 1) {
      const px = x + 0.5;
      const py = y + 0.5;
      // Signed distance to rounded rect
      const dx = Math.max(Math.abs(px - cx) - (size * 0.5 - r), 0);
      const dy = Math.max(Math.abs(py - cy) - (size * 0.5 - r), 0);
      const dist = Math.hypot(dx, dy) - r;
      const alpha = Math.max(0, Math.min(1, 0.5 - dist));
      const off = rowOff + 1 + x * 4;
      if (alpha <= 0) {
        raw[off] = 0;
        raw[off + 1] = 0;
        raw[off + 2] = 0;
        raw[off + 3] = 0;
        continue;
      }
      // Subtle vertical blue gradient (#3b82f6 -> #1d4ed8)
      const t = py / size;
      let R = Math.round(59 + (29 - 59) * t);
      let G = Math.round(130 + (78 - 130) * t);
      let B = Math.round(246 + (216 - 246) * t);

      // White down arrow glyph
      const nx = (px - cx) / size;
      const ny = (py - cy) / size;
      const inStem = Math.abs(nx) <= 0.085 && ny >= -0.28 && ny <= 0.08;
      const inHead = ny >= 0.0 && ny <= 0.24 && Math.abs(nx) <= (0.25 - (ny - 0.0) * 1.05);
      const inTray = Math.abs(nx) <= 0.28 && ny >= 0.25 && ny <= 0.33;
      if (inStem || inHead || inTray) {
        R = 255;
        G = 255;
        B = 255;
      }
      raw[off] = R;
      raw[off + 1] = G;
      raw[off + 2] = B;
      raw[off + 3] = Math.round(alpha * 255);
    }
  }

  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(size, 0);
  ihdr.writeUInt32BE(size, 4);
  ihdr[8] = 8; // bit depth
  ihdr[9] = 6; // RGBA
  ihdr[10] = 0;
  ihdr[11] = 0;
  ihdr[12] = 0;

  return Buffer.concat([
    Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]),
    pngChunk("IHDR", ihdr),
    pngChunk("IDAT", zlib.deflateSync(raw)),
    pngChunk("IEND", Buffer.alloc(0)),
  ]);
}

function writeIcons(outDir) {
  const sizes = [16, 32, 48, 128];
  const app32 = path.join(REPO_ROOT, "app", "icons", "32x32.png");
  for (const s of sizes) {
    const dst = path.join(outDir, "icons", `icon-${s}.png`);
    if (s === 32 && fs.existsSync(app32)) {
      copyFileEnsureDir(app32, dst);
    } else {
      writeFileEnsureDir(dst, renderBrandIconPng(s));
    }
  }
}

function writeLocales(outDir) {
  const en = {
    extName: { message: "My Download Manager" },
    extDesc: { message: "Send downloads, media streams, and batch links to My Download Manager." },
  };
  const tr = {
    extName: { message: "My Download Manager" },
    extDesc: { message: "İndirmeleri, medya akışlarını ve toplu bağlantıları My Download Manager uygulamasına aktarır." },
  };
  writeFileEnsureDir(path.join(outDir, "_locales", "en", "messages.json"), JSON.stringify(en, null, 2) + "\n");
  writeFileEnsureDir(path.join(outDir, "_locales", "tr", "messages.json"), JSON.stringify(tr, null, 2) + "\n");
}

function iconsMap() {
  return {
    "16": "icons/icon-16.png",
    "32": "icons/icon-32.png",
    "48": "icons/icon-48.png",
    "128": "icons/icon-128.png",
  };
}

function firefoxManifest() {
  return {
    manifest_version: 3,
    name: "__MSG_extName__",
    version: EXTENSION_VERSION,
    default_locale: "en",
    description: "__MSG_extDesc__",
    icons: iconsMap(),
    browser_specific_settings: {
      gecko: {
        id: FIREFOX_EXTENSION_ID,
        strict_min_version: "128.0",
        data_collection_permissions: {
          required: ["none"],
        },
      },
    },
    permissions: [
      "downloads",
      "nativeMessaging",
      "cookies",
      "webRequest",
      "webRequestBlocking",
      "webNavigation",
      "storage",
      "alarms",
      "tabs",
      "scripting",
      "contextMenus",
    ],
    host_permissions: ["http://*/*", "https://*/*"],
    background: {
      scripts: ["background.js"],
    },
    content_scripts: [
      {
        matches: ["http://*/*", "https://*/*"],
        js: ["content/bypass.js"],
        run_at: "document_start",
        all_frames: true,
      },
      {
        matches: ["http://*/*", "https://*/*"],
        js: ["content/track-watcher.js"],
        run_at: "document_idle",
        all_frames: true,
      },
      {
        matches: ["http://*/*", "https://*/*"],
        js: ["content/video-overlay.js"],
        run_at: "document_idle",
        all_frames: false,
      },
    ],
    content_security_policy: {
      extension_pages: "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; connect-src 'none'; object-src 'none'; base-uri 'none'; form-action 'none';",
    },
    action: {
      default_title: "My Download Manager",
      default_popup: "popup.html",
      default_icon: iconsMap(),
    },
  };
}

function chromiumManifest({ includeKey = true } = {}) {
  const m = {
    manifest_version: 3,
    name: "__MSG_extName__",
    version: EXTENSION_VERSION,
    default_locale: "en",
    description: "__MSG_extDesc__",
    icons: iconsMap(),
    minimum_chrome_version: "116",
    permissions: [
      "downloads",
      "nativeMessaging",
      "cookies",
      "webRequest",
      "webNavigation",
      "storage",
      "alarms",
      "tabs",
      "scripting",
      "contextMenus",
    ],
    host_permissions: ["http://*/*", "https://*/*"],
    background: {
      service_worker: "background.js",
    },
    content_scripts: [
      {
        matches: ["http://*/*", "https://*/*"],
        js: ["content/bypass.js"],
        run_at: "document_start",
        all_frames: true,
      },
      {
        matches: ["http://*/*", "https://*/*"],
        js: ["content/hls-hook.js"],
        run_at: "document_start",
        all_frames: true,
        world: "MAIN",
      },
      {
        matches: ["http://*/*", "https://*/*"],
        js: ["content/hls-relay.js"],
        run_at: "document_start",
        all_frames: true,
      },
      {
        matches: ["http://*/*", "https://*/*"],
        js: ["content/track-watcher.js"],
        run_at: "document_idle",
        all_frames: true,
      },
      {
        matches: ["http://*/*", "https://*/*"],
        js: ["content/video-overlay.js"],
        run_at: "document_idle",
        all_frames: false,
      },
    ],
    content_security_policy: {
      extension_pages: "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; connect-src 'none'; object-src 'none'; base-uri 'none'; form-action 'none';",
    },
    action: {
      default_title: "My Download Manager",
      default_popup: "popup.html",
      default_icon: iconsMap(),
    },
  };
  if (includeKey) {
    m.key = CHROMIUM_PUBLIC_KEY_B64;
  }
  return m;
}

function buildTarget(target, outDir, manifest) {
  cleanDir(outDir);

  writeFileEnsureDir(
    path.join(outDir, "manifest.json"),
    JSON.stringify(manifest, null, 2) + "\n"
  );

  const backgroundBundle = bundleIife(path.join(SRC_DIR, "background", "index.js"), {
    target,
  });
  writeFileEnsureDir(path.join(outDir, "background.js"), backgroundBundle);

  const collectorBundle = bundleIife(path.join(SRC_DIR, "content", "collector.js"), {
    target,
    footer: "return collectPageLinks();",
  });
  writeFileEnsureDir(path.join(outDir, "content", "collector.js"), collectorBundle);

  const popupBundle = bundleIife(path.join(SRC_DIR, "popup", "popup.js"), {
    target,
  });
  writeFileEnsureDir(path.join(outDir, "popup.js"), popupBundle);

  copyFileEnsureDir(path.join(SRC_DIR, "content", "bypass.js"), path.join(outDir, "content", "bypass.js"));
  copyFileEnsureDir(path.join(SRC_DIR, "content", "track-watcher.js"), path.join(outDir, "content", "track-watcher.js"));
  copyFileEnsureDir(path.join(SRC_DIR, "content", "video-overlay.js"), path.join(outDir, "content", "video-overlay.js"));

  if (target === "chromium") {
    copyFileEnsureDir(path.join(SRC_DIR, "content", "hls-hook.js"), path.join(outDir, "content", "hls-hook.js"));
    copyFileEnsureDir(path.join(SRC_DIR, "content", "hls-relay.js"), path.join(outDir, "content", "hls-relay.js"));
  }

  copyFileEnsureDir(path.join(SRC_DIR, "popup", "popup.html"), path.join(outDir, "popup.html"));
  copyFileEnsureDir(path.join(SRC_DIR, "popup", "popup.css"), path.join(outDir, "popup.css"));

  writeIcons(outDir);
  writeLocales(outDir);
}

// --- Zero-dependency deterministic ZIP/XPI writer (node:zlib) ---
function listFilesRecursive(dir, base = dir) {
  const out = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      out.push(...listFilesRecursive(full, base));
    } else {
      out.push({
        full,
        rel: path.relative(base, full).replace(/\\/g, "/"),
      });
    }
  }
  return out.sort((a, b) => a.rel.localeCompare(b.rel));
}

function writeZipFromDir(srcDir, outZipPath) {
  const files = listFilesRecursive(srcDir);
  const localParts = [];
  const centralParts = [];
  let offset = 0;

  for (const f of files) {
    const nameBuf = Buffer.from(f.rel, "utf8");
    const raw = fs.readFileSync(f.full);
    const compressed = zlib.deflateRawSync(raw, { level: 9 });
    const crc = crc32(raw);

    const lfh = Buffer.alloc(30);
    lfh.writeUInt32LE(0x04034b50, 0);
    lfh.writeUInt16LE(20, 4);
    lfh.writeUInt16LE(0, 6);
    lfh.writeUInt16LE(8, 8); // deflate
    lfh.writeUInt16LE(0, 10);
    lfh.writeUInt16LE(0x0021, 12); // deterministic date
    lfh.writeUInt32LE(crc, 14);
    lfh.writeUInt32LE(compressed.length, 18);
    lfh.writeUInt32LE(raw.length, 22);
    lfh.writeUInt16LE(nameBuf.length, 26);
    lfh.writeUInt16LE(0, 28);
    localParts.push(lfh, nameBuf, compressed);

    const cdh = Buffer.alloc(46);
    cdh.writeUInt32LE(0x02014b50, 0);
    cdh.writeUInt16LE(20, 4);
    cdh.writeUInt16LE(20, 6);
    cdh.writeUInt16LE(0, 8);
    cdh.writeUInt16LE(8, 10);
    cdh.writeUInt16LE(0, 12);
    cdh.writeUInt16LE(0x0021, 14);
    cdh.writeUInt32LE(crc, 16);
    cdh.writeUInt32LE(compressed.length, 20);
    cdh.writeUInt32LE(raw.length, 24);
    cdh.writeUInt16LE(nameBuf.length, 28);
    cdh.writeUInt16LE(0, 30);
    cdh.writeUInt16LE(0, 32);
    cdh.writeUInt16LE(0, 34);
    cdh.writeUInt16LE(0, 36);
    cdh.writeUInt32LE(0, 38);
    cdh.writeUInt32LE(offset, 42);
    centralParts.push(cdh, nameBuf);

    offset += lfh.length + nameBuf.length + compressed.length;
  }

  const centralBuf = Buffer.concat(centralParts);
  const eocd = Buffer.alloc(22);
  eocd.writeUInt32LE(0x06054b50, 0);
  eocd.writeUInt16LE(0, 4);
  eocd.writeUInt16LE(0, 6);
  eocd.writeUInt16LE(files.length, 8);
  eocd.writeUInt16LE(files.length, 10);
  eocd.writeUInt32LE(centralBuf.length, 12);
  eocd.writeUInt32LE(offset, 16);
  eocd.writeUInt16LE(0, 20);

  writeFileEnsureDir(outZipPath, Buffer.concat([...localParts, centralBuf, eocd]));
}

function copyFirefoxToRoot() {
  for (const f of listFilesRecursive(DIST_FIREFOX)) {
    copyFileEnsureDir(f.full, path.join(__dirname, f.rel));
  }
}

function verifyConstantsVersionSync(expectedVersion) {
  const constsPath = path.join(SRC_DIR, "shared", "constants.js");
  const text = fs.readFileSync(constsPath, "utf8");
  const m = text.match(/EXTENSION_VERSION\s*=\s*"([^"]+)"/);
  if (!m) {
    throw new Error("Could not read EXTENSION_VERSION from extension/src/shared/constants.js");
  }
  const actual = m[1];
  if (actual !== expectedVersion) {
    throw new Error(
      `Version mismatch: Cargo.toml=${expectedVersion} constants.js=${actual} — update extension/src/shared/constants.js before building.`
    );
  }
}

export function buildAll() {
  verifyConstantsVersionSync(EXTENSION_VERSION);
  const derivedId = computeChromiumExtensionId(CHROMIUM_PUBLIC_KEY_B64);
  if (derivedId !== EXPECTED_CHROMIUM_EXTENSION_ID) {
    throw new Error(`Chromium extension ID mismatch: derived=${derivedId} expected=${EXPECTED_CHROMIUM_EXTENSION_ID}`);
  }

  buildTarget("firefox", DIST_FIREFOX, firefoxManifest());
  buildTarget("chromium", DIST_CHROMIUM, chromiumManifest({ includeKey: true }));
  buildTarget("chromium", DIST_CHROMIUM_STORE, chromiumManifest({ includeKey: false }));
  writeZipFromDir(DIST_FIREFOX, DIST_FIREFOX_XPI);
  copyFirefoxToRoot();

  return {
    chromiumExtensionId: derivedId,
    firefoxExtensionId: FIREFOX_EXTENSION_ID,
    distFirefox: DIST_FIREFOX,
    distFirefoxXpi: DIST_FIREFOX_XPI,
    distChromium: DIST_CHROMIUM,
    distChromiumStore: DIST_CHROMIUM_STORE,
  };
}

const isMain = process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url);
if (isMain) {
  const result = buildAll();
  console.log(
    `Built extension v${EXTENSION_VERSION}: firefox=${result.firefoxExtensionId} chromium=${result.chromiumExtensionId}`
  );
}
