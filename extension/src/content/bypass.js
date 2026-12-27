(() => {
  "use strict";
  const runtime = (globalThis.browser || globalThis.chrome)?.runtime;
  if (!runtime || typeof runtime.sendMessage !== "function") return;

  let lastSentKey = "";
  let lastSentAt = 0;
  let altDown = false;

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

  function sendBypass(url, mods, button = 0) {
    if (!url && !mods.altKey) return;
    if (url && !/^https?:/i.test(url)) return;
    const now = Date.now();
    const key = `${url}|${mods.altKey ? 1 : 0}|${mods.ctrlKey ? 1 : 0}|${mods.shiftKey ? 1 : 0}|${button}`;
    if (key === lastSentKey && now - lastSentAt < 250) return;
    lastSentKey = key;
    lastSentAt = now;

    try {
      const p = runtime.sendMessage({
        type: "mdm:bypass",
        url: url || "",
        altKey: Boolean(mods.altKey),
        shiftKey: Boolean(mods.shiftKey),
        ctrlKey: Boolean(mods.ctrlKey),
        metaKey: Boolean(mods.metaKey),
        button: typeof button === "number" ? button : 0,
      });
      if (p && typeof p.catch === "function") p.catch(() => {});
    } catch {
      // Extension context may be invalidated during reload.
    }
  }

  function report(event) {
    if (!event || !event.isTrusted) return;
    const url = findLinkFromEvent(event);
    altDown = Boolean(event.altKey);
    sendBypass(url, {
      altKey: event.altKey,
      shiftKey: event.shiftKey,
      ctrlKey: event.ctrlKey,
      metaKey: event.metaKey,
    }, event.button);
  }

  function onKeyDown(event) {
    if (!event || !event.isTrusted) return;
    if (event.key === "Alt") {
      altDown = true;
      return;
    }
    if (event.key === "Enter" && (event.altKey || altDown)) {
      const active = document.activeElement;
      const url = active && (active.tagName === "A" || active.tagName === "AREA") && active.href ? active.href : "";
      if (url) {
        sendBypass(url, {
          altKey: true,
          shiftKey: event.shiftKey,
          ctrlKey: event.ctrlKey,
          metaKey: event.metaKey,
        }, 0);
      }
    }
  }

  function clearStaleAlt(event) {
    if (!event || event.type !== "keyup" || event.key === "Alt") {
      altDown = false;
    }
  }

  const opts = { capture: true, passive: true };
  window.addEventListener("mousedown", report, opts);
  window.addEventListener("click", report, opts);
  window.addEventListener("auxclick", report, opts);
  window.addEventListener("keydown", onKeyDown, opts);
  window.addEventListener("keyup", clearStaleAlt, opts);
  window.addEventListener("blur", clearStaleAlt, opts);
  document.addEventListener("visibilitychange", () => {
    if (document.hidden) altDown = false;
  }, opts);
})();
