(() => {
  "use strict";
  const DEBOUNCE_MS = 1000;
  const MAX_TRACKS = 128;
  const MAX_BYTES = 4 * 1024 * 1024;

  const runtime = (globalThis.browser || globalThis.chrome)?.runtime;
  if (!runtime || typeof runtime.sendMessage !== "function") return;

  const encoder = new TextEncoder();
  const observedTracks = new WeakSet();
  const observedMedia = new WeakSet();
  const sentKeys = new Set();
  const timers = new Map();
  let totalBytes = 0;
  let totalTracks = 0;

  function formatTime(seconds) {
    const safe = Math.max(0, Number(seconds) || 0);
    const hrs = Math.floor(safe / 3600);
    const mins = Math.floor((safe % 3600) / 60);
    const secs = Math.floor(safe % 60);
    const ms = Math.floor((safe - Math.floor(safe)) * 1000);
    return `${String(hrs).padStart(2, "0")}:${String(mins).padStart(2, "0")}:${String(secs).padStart(2, "0")}.${String(ms).padStart(3, "0")}`;
  }

  function cuesToVtt(cues) {
    if (!cues || cues.length === 0) return "";
    const lines = ["WEBVTT", ""];
    for (let i = 0; i < cues.length; i += 1) {
      const cue = cues[i];
      if (!cue || typeof cue.text !== "string") continue;
      lines.push(`${formatTime(cue.startTime)} --> ${formatTime(cue.endTime)}`);
      lines.push(cue.text);
      lines.push("");
    }
    return lines.length > 2 ? lines.join("\n") : "";
  }

  function emitTrack(el) {
    if (!el || totalTracks >= MAX_TRACKS) return;
    const textTrack = el.track;
    const url = el.src && /^https?:/i.test(el.src) ? el.src : "";
    const label = el.label || (textTrack && textTrack.label) || el.srclang || "Altyazı";
    const lang = el.srclang || (textTrack && textTrack.language) || "";
    const vtt = textTrack && textTrack.cues && textTrack.cues.length > 0 ? cuesToVtt(textTrack.cues) : "";
    if (!vtt && !url) return;

    const bytes = vtt ? encoder.encode(vtt).byteLength : 0;
    const key = `${url}|${lang}|${label}|${bytes}`;
    if (sentKeys.has(key)) return;
    if (totalBytes + bytes > MAX_BYTES) return;

    sentKeys.add(key);
    totalBytes += bytes;
    totalTracks += 1;

    try {
      const p = runtime.sendMessage({
        type: "mdm:subtitle",
        label,
        lang,
        url: url || undefined,
        vtt: vtt || undefined,
      });
      if (p && typeof p.catch === "function") p.catch(() => {});
    } catch {
      // Ignore invalidated extension context.
    }
  }

  function scheduleTrack(el) {
    if (!el) return;
    const existing = timers.get(el);
    if (existing) clearTimeout(existing);
    const timer = setTimeout(() => {
      timers.delete(el);
      emitTrack(el);
    }, DEBOUNCE_MS);
    timers.set(el, timer);
  }

  function watchTrack(el) {
    if (!el || observedTracks.has(el)) return;
    observedTracks.add(el);
    el.addEventListener("load", () => scheduleTrack(el), { passive: true });
    el.addEventListener("loadedmetadata", () => scheduleTrack(el), { passive: true });
    const parent = el.parentElement;
    if (parent && (parent.tagName === "VIDEO" || parent.tagName === "AUDIO") && !observedMedia.has(parent)) {
      observedMedia.add(parent);
      parent.addEventListener("play", () => {
        const tracks = parent.querySelectorAll("track");
        for (const t of tracks) scheduleTrack(t);
      }, { passive: true });
    }
    if (el.readyState === 2 || (el.track && el.track.cues && el.track.cues.length > 0)) {
      scheduleTrack(el);
    }
  }

  function scan(root) {
    if (!root || typeof root.querySelectorAll !== "function") return;
    const tracks = root.querySelectorAll("track");
    for (const track of tracks) watchTrack(track);
    const elements = root.querySelectorAll("*");
    for (const el of elements) {
      if (el.shadowRoot) {
        scan(el.shadowRoot);
      }
    }
  }

  scan(document);

  const observer = new MutationObserver((mutations) => {
    for (const mutation of mutations) {
      for (const node of mutation.addedNodes) {
        if (!node || node.nodeType !== 1) continue;
        if (node.tagName === "TRACK") {
          watchTrack(node);
        } else {
          scan(node);
        }
      }
    }
  });

  if (document.documentElement) {
    observer.observe(document.documentElement, { childList: true, subtree: true });
  }
})();
