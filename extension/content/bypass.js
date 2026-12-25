(() => {
  "use strict";
  const runtime = (globalThis.browser || globalThis.chrome)?.runtime;
  if (!runtime || typeof runtime.sendMessage !== "function") return;

  function findLinkFromEvent(event) {
    const path = typeof event.composedPath === "function" ? event.composedPath() : [];
    for (const node of path) {
      if (!node || node.nodeType !== 1) continue;
      const tag = node.tagName;
      if ((tag === "A" || tag === "AREA") && node.href) {
        return node.href;
      }
    }
    let cur = event.target;
    while (cur && cur.nodeType === 1) {
      if ((cur.tagName === "A" || cur.tagName === "AREA") && cur.href) {
        return cur.href;
      }
      cur = cur.parentElement;
    }
    return "";
  }

  function report(event) {
    const url = findLinkFromEvent(event);
    if (!url && !event.altKey) return;
    if (url && !/^https?:/i.test(url)) return;
    try {
      const p = runtime.sendMessage({
        type: "mdm:bypass",
        url: url || "",
        altKey: Boolean(event.altKey),
        shiftKey: Boolean(event.shiftKey),
        ctrlKey: Boolean(event.ctrlKey),
        metaKey: Boolean(event.metaKey),
        button: typeof event.button === "number" ? event.button : 0,
      });
      if (p && typeof p.catch === "function") p.catch(() => {});
    } catch {
      // Extension context may be invalidated during reload.
    }
  }

  const opts = { capture: true, passive: true };
  window.addEventListener("mousedown", report, opts);
  window.addEventListener("click", report, opts);
  window.addEventListener("auxclick", report, opts);
})();
