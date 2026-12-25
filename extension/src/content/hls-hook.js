(() => {
  "use strict";
  const MAX_BYTES = 256 * 1024;
  const EVENT_NAME = "mdm-hls-body";

  const nativeFetch = window.fetch ? window.fetch.bind(window) : null;
  const NativeXHR = window.XMLHttpRequest;
  const nativeXhrOpen = NativeXHR && NativeXHR.prototype.open;
  const nativeXhrSend = NativeXHR && NativeXHR.prototype.send;
  const nativeGetHeader = NativeXHR && NativeXHR.prototype.getResponseHeader;
  const NativeCustomEvent = window.CustomEvent;
  const NativeTextDecoder = window.TextDecoder;
  const NativeURL = window.URL;
  const nativeDispatchEvent = EventTarget.prototype.dispatchEvent;
  const nativeResClone = window.Response && window.Response.prototype.clone;
  const nativeResArrayBuffer = window.Response && window.Response.prototype.arrayBuffer;
  const nativeHeadersGet = window.Headers && window.Headers.prototype.get;
  const nativeAddEventListener = EventTarget.prototype.addEventListener;
  const nativeStringTrimStart = String.prototype.trimStart;
  const nativeStringStartsWith = String.prototype.startsWith;

  const decoder = NativeTextDecoder ? new NativeTextDecoder("utf-8", { fatal: false }) : null;

  function looksLikePlaylist(url, contentType) {
    const ct = typeof contentType === "string" ? contentType.toLowerCase() : "";
    if (ct.includes("mpegurl")) return true;
    if (typeof url === "string" && /\.m3u8(\?|#|$)/i.test(url)) return true;
    return false;
  }

  function resolveUrl(raw) {
    try {
      return new NativeURL(String(raw || ""), location.href).href;
    } catch {
      return "";
    }
  }

  function emit(url, text) {
    if (!url || typeof text !== "string" || !decoder) return;
    if (text.length === 0 || text.length > MAX_BYTES) return;
    const trimmed = nativeStringTrimStart.call(text);
    if (!nativeStringStartsWith.call(trimmed, "#EXTM3U")) return;
    try {
      const evt = new NativeCustomEvent(EVENT_NAME, {
        detail: { url, body: text },
      });
      nativeDispatchEvent.call(window, evt);
    } catch {
      // Never break page script execution.
    }
  }

  function emitBuffer(url, buf) {
    if (!buf || !decoder) return;
    const byteLength = buf.byteLength || 0;
    if (byteLength === 0 || byteLength > MAX_BYTES) return;
    try {
      emit(url, decoder.decode(new Uint8Array(buf)));
    } catch {
      // Ignore decode error.
    }
  }

  if (nativeFetch && nativeResClone && nativeResArrayBuffer) {
    const patchedFetch = function fetch(input, init) {
      const promise = nativeFetch(input, init);
      promise.then((response) => {
        try {
          if (!response || response.status < 200 || response.status >= 300) return;
          const url = resolveUrl(response.url || (typeof input === "string" ? input : input && input.url));
          const ct = response.headers && nativeHeadersGet
            ? nativeHeadersGet.call(response.headers, "content-type")
            : "";
          if (!looksLikePlaylist(url, ct)) return;
          const clRaw = response.headers && nativeHeadersGet
            ? nativeHeadersGet.call(response.headers, "content-length")
            : "";
          if (clRaw) {
            const cl = Number(clRaw);
            if (Number.isFinite(cl) && cl > MAX_BYTES) return;
          }
          const cloned = nativeResClone.call(response);
          nativeResArrayBuffer.call(cloned).then((buf) => emitBuffer(url, buf)).catch(() => {});
        } catch {
          // Ignore inspection failures.
        }
      }).catch(() => {});
      return promise;
    };
    try {
      Object.defineProperty(window, "fetch", { value: patchedFetch, configurable: true, writable: true });
    } catch {
      window.fetch = patchedFetch;
    }
  }

  if (NativeXHR && nativeXhrOpen && nativeXhrSend && nativeAddEventListener) {
    const xhrUrls = new WeakMap();

    NativeXHR.prototype.open = function open(method, url) {
      try {
        xhrUrls.set(this, resolveUrl(url));
      } catch {
        // Ignore.
      }
      return nativeXhrOpen.apply(this, arguments);
    };

    NativeXHR.prototype.send = function send() {
      try {
        const xhr = this;
        nativeAddEventListener.call(xhr, "load", () => {
          try {
            if (xhr.status < 200 || xhr.status >= 300) return;
            const url = resolveUrl(xhr.responseURL || xhrUrls.get(xhr));
            const ct = nativeGetHeader ? nativeGetHeader.call(xhr, "content-type") : "";
            if (!looksLikePlaylist(url, ct)) return;
            const rt = xhr.responseType;
            if (rt === "" || rt === "text") {
              emit(url, xhr.responseText);
            } else if (rt === "arraybuffer" && xhr.response) {
              emitBuffer(url, xhr.response);
            }
          } catch {
            // Ignore inspection failures.
          }
        }, { once: true });
      } catch {
        // Ignore.
      }
      return nativeXhrSend.apply(this, arguments);
    };
  }
})();
