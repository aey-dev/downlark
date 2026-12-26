(() => {
  "use strict";
  const MAX_BYTES = 256 * 1024;
  const runtime = (globalThis.browser || globalThis.chrome)?.runtime;
  if (!runtime || typeof runtime.sendMessage !== "function") return;

  const encoder = new TextEncoder();

  window.addEventListener("mdm-hls-body", (event) => {
    const detail = event && event.detail;
    if (!detail || typeof detail.url !== "string" || typeof detail.body !== "string") return;
    if (!/^https?:/i.test(detail.url)) return;
    if (!detail.body.trimStart().startsWith("#EXTM3U")) return;
    if (encoder.encode(detail.body).byteLength > MAX_BYTES) return;
    try {
      const p = runtime.sendMessage({
        type: "mdm:hls-body",
        url: detail.url,
        body: detail.body,
      });
      if (p && typeof p.catch === "function") p.catch(() => {});
    } catch {
      // Ignore invalidated extension context.
    }
  });
})();
