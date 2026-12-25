import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import vm from "node:vm";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const SRC_DIR = path.join(__dirname, "src");
const DIST_FIREFOX = path.join(__dirname, "dist", "firefox");
const DIST_CHROMIUM = path.join(__dirname, "dist", "chromium");

// Fixed 2048-bit RSA SubjectPublicKeyInfo (DER, base64). Private key was discarded.
export const CHROMIUM_PUBLIC_KEY_B64 =
  "MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEArLbLNDWT9cv+jws3LKEqmSzaPcE4slSZgsFKV4AtneoEdg9eDQ7/dgM6HFLIJ9G1YFus5I+Va3rEsNxrkCKs6ut+wOLMe/rJI1aHFlSqBhUeSX1TNIVRgkaDo4Tq9OG1fRisBWM+PNbXjXqrKiJNkXHOdV5OwzixlCUJBhnDxliU58QTWj3scM/kD6Qv4/psOgwnkPSQ8j4xEwGscvhsmv0gfIszafEFgYP5S3L2IL3pm+6hk3zsKIUk0rgpaqoSuYCsCdqNtEqKW2fva8YNIPHqFkzStUF/ULRPikAjp3U7UNUm+iMqzczddmme3VRlxII4dB8emNig8UZZJ4tBywIDAQAB";

export const EXPECTED_CHROMIUM_EXTENSION_ID = "clfbglfpfmgfdfkpkdbakicjbbhjpeen";
export const FIREFOX_EXTENSION_ID = "my-download-manager@local";
export const EXTENSION_VERSION = "0.2.0";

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
  // Remove single-line and multi-line static import declarations targeting local modules.
  let code = source.replace(/^\s*import\s+(?:[\s\S]*?\s+from\s+)?["'][^"']+["'];?\s*$/gm, "");
  // Strip export keyword from declarations.
  code = code.replace(/^\s*export\s+(?=(?:async\s+)?(?:function|class|const|let|var)\b)/gm, "");
  code = code.replace(/^\s*export\s+default\s+/gm, "");
  code = code.replace(/^\s*export\s*\{[^}]*\};?\s*$/gm, "");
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
  // Verify classic script syntax (not module).
  new vm.Script(output, { filename: entryFile });
  return output;
}

function writeFileEnsureDir(filePath, content) {
  fs.mkdirSync(path.dirname(filePath), { recursive: true });
  fs.writeFileSync(filePath, content, "utf8");
}

function copyFileEnsureDir(srcPath, dstPath) {
  fs.mkdirSync(path.dirname(dstPath), { recursive: true });
  const content = fs.readFileSync(srcPath);
  fs.writeFileSync(dstPath, content);
  if (dstPath.endsWith(".js")) {
    new vm.Script(content.toString("utf8"), { filename: dstPath });
  }
}

function cleanDir(dirPath) {
  fs.rmSync(dirPath, { recursive: true, force: true });
  fs.mkdirSync(dirPath, { recursive: true });
}

function firefoxManifest() {
  return {
    manifest_version: 3,
    name: "My Download Manager",
    version: EXTENSION_VERSION,
    description: "Firefox indirmelerini ve medya akışlarını My Download Manager uygulamasına aktarır.",
    browser_specific_settings: {
      gecko: {
        id: FIREFOX_EXTENSION_ID,
        strict_min_version: "128.0",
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
    ],
    action: {
      default_title: "My Download Manager",
      default_popup: "popup.html",
    },
  };
}

function chromiumManifest() {
  return {
    manifest_version: 3,
    name: "My Download Manager",
    version: EXTENSION_VERSION,
    description: "Chromium indirmelerini ve medya akışlarını My Download Manager uygulamasına aktarır.",
    key: CHROMIUM_PUBLIC_KEY_B64,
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
    ],
    action: {
      default_title: "My Download Manager",
      default_popup: "popup.html",
    },
  };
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

  copyFileEnsureDir(path.join(SRC_DIR, "content", "bypass.js"), path.join(outDir, "content", "bypass.js"));
  copyFileEnsureDir(path.join(SRC_DIR, "content", "track-watcher.js"), path.join(outDir, "content", "track-watcher.js"));

  if (target === "chromium") {
    copyFileEnsureDir(path.join(SRC_DIR, "content", "hls-hook.js"), path.join(outDir, "content", "hls-hook.js"));
    copyFileEnsureDir(path.join(SRC_DIR, "content", "hls-relay.js"), path.join(outDir, "content", "hls-relay.js"));
  }

  copyFileEnsureDir(path.join(SRC_DIR, "popup", "popup.html"), path.join(outDir, "popup.html"));
  copyFileEnsureDir(path.join(SRC_DIR, "popup", "popup.css"), path.join(outDir, "popup.css"));
  copyFileEnsureDir(path.join(SRC_DIR, "popup", "popup.js"), path.join(outDir, "popup.js"));
}

function copyFirefoxToRoot() {
  const files = [
    "manifest.json",
    "background.js",
    "popup.html",
    "popup.css",
    "popup.js",
    path.join("content", "bypass.js"),
    path.join("content", "track-watcher.js"),
    path.join("content", "collector.js"),
  ];
  for (const rel of files) {
    copyFileEnsureDir(path.join(DIST_FIREFOX, rel), path.join(__dirname, rel));
  }
}

export function buildAll() {
  const derivedId = computeChromiumExtensionId(CHROMIUM_PUBLIC_KEY_B64);
  if (derivedId !== EXPECTED_CHROMIUM_EXTENSION_ID) {
    throw new Error(`Chromium extension ID mismatch: derived=${derivedId} expected=${EXPECTED_CHROMIUM_EXTENSION_ID}`);
  }

  buildTarget("firefox", DIST_FIREFOX, firefoxManifest());
  buildTarget("chromium", DIST_CHROMIUM, chromiumManifest());
  copyFirefoxToRoot();

  return {
    chromiumExtensionId: derivedId,
    firefoxExtensionId: FIREFOX_EXTENSION_ID,
    distFirefox: DIST_FIREFOX,
    distChromium: DIST_CHROMIUM,
  };
}

const isMain = process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url);
if (isMain) {
  const result = buildAll();
  console.log(
    `Built extension v${EXTENSION_VERSION}: firefox=${result.firefoxExtensionId} chromium=${result.chromiumExtensionId}`
  );
}
