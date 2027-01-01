// Small helpers shared by the popup and the options page.

export const api = globalThis.browser ?? globalThis.chrome;

export async function sendMsg(msg) {
  try {
    return (await api.runtime.sendMessage(msg)) || { ok: false, error: "empty_reply" };
  } catch (err) {
    return { ok: false, error: err && err.message ? err.message : "send_failed" };
  }
}

// Store builds ship without the on-video overlay, so its settings are hidden there.
// Firefox may report absolute script URLs, hence endsWith.
export function hasVideoOverlay() {
  return api.runtime
    .getManifest()
    .content_scripts.some((cs) => cs.js.some((js) => js.endsWith("content/video-overlay.js")));
}

export function applyI18n(s, lang) {
  document.documentElement.lang = lang;
  for (const el of document.querySelectorAll("[data-i18n]")) {
    el.textContent = s[el.dataset.i18n];
  }
  for (const el of document.querySelectorAll("[data-i18n-label]")) {
    el.setAttribute("aria-label", s[el.dataset.i18nLabel]);
    el.title = s[el.dataset.i18nLabel];
  }
  for (const el of document.querySelectorAll("[data-i18n-placeholder]")) {
    el.placeholder = s[el.dataset.i18nPlaceholder];
  }
}

export function setFeedback(el, text, kind = "info") {
  el.textContent = text || "";
  el.classList.toggle("is-error", kind === "error");
  el.classList.toggle("is-ok", kind === "ok");
}
