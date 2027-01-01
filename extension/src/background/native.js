import {
  HOST,
  EXTENSION_VERSION,
  CAPTURE_TIMEOUT_MS,
  CAPTURE_DEADLINE_MARGIN_MS,
  MISSING_HOST_BACKOFF_MS,
  WATCHDOG_PERIOD_MINUTES,
} from "../shared/constants.js";
import { classifyConnectionError } from "../shared/connection.js";

const WATCHDOG_ALARM = "mdm-watchdog";
const IDLE_PORT_CLOSE_MS = 60000;

/**
 * Short id of the browser for the app's connection status, or undefined when
 * unsure. Only Firefox has runtime.getBrowserInfo.
 */
export async function detectBrowser(runtime, nav) {
  try {
    if (typeof runtime?.getBrowserInfo === "function") {
      const name = String((await runtime.getBrowserInfo())?.name || "").toLowerCase();
      return name === "librewolf" || name === "waterfox" ? name : "firefox";
    }
    if (nav?.brave) return "brave";
    const ua = String(nav?.userAgent || "");
    const brands = (nav?.userAgentData?.brands || []).map((b) => b.brand);
    if (ua.includes("Vivaldi/") || brands.includes("Vivaldi")) return "vivaldi";
    if (ua.includes("Edg/") || brands.includes("Microsoft Edge")) return "edge";
    if (/\bOPR\//.test(ua)) return undefined;
    if (brands.includes("Google Chrome")) return "chrome";
    if (brands.includes("Chromium")) return "chromium";
  } catch {
    // The hello goes out without a browser name.
  }
  return undefined;
}

export function createNativeClient({
  runtime,
  alarms,
  action,
  extensionVersion = EXTENSION_VERSION,
  prefix = Math.random().toString(36).slice(2, 8),
  onStatusChange = null,
  onRulesSync = null,
  navigator: nav = globalThis.navigator,
}) {
  let browserName = null;
  let port = null;
  let idleTimer = null;
  let seq = 0;
  let backoffUntil = 0;
  let connected = false;
  let lastVersion = null;
  let lastError = null;
  let lastRules = null;
  let lastSeenAt = 0;
  const pending = new Map();

  function setErrorBadge(isError) {
    if (!action) return;
    try {
      if (isError) {
        const p1 = action.setBadgeText && action.setBadgeText({ text: "!" });
        const p2 = action.setBadgeBackgroundColor && action.setBadgeBackgroundColor({ color: "#dc2626" });
        Promise.resolve(p1).catch(() => {});
        Promise.resolve(p2).catch(() => {});
      } else {
        const p1 = action.setBadgeText && action.setBadgeText({ text: "" });
        Promise.resolve(p1).catch(() => {});
      }
    } catch {
      // Badge API unavailable in some contexts.
    }
  }

  function clearIdleTimer() {
    if (idleTimer) {
      clearTimeout(idleTimer);
      idleTimer = null;
    }
  }

  function scheduleIdleClose() {
    clearIdleTimer();
    if (!port || pending.size > 0) return;
    idleTimer = setTimeout(() => {
      idleTimer = null;
      if (port && pending.size === 0) {
        const closing = port;
        port = null;
        try {
          closing.disconnect();
        } catch {
          // Ignore disconnect error.
        }
      }
    }, IDLE_PORT_CLOSE_MS);
  }

  function emitStatus() {
    if (typeof onStatusChange === "function") {
      try {
        onStatusChange(getStatus());
      } catch {
        // Ignore observer errors.
      }
    }
  }

  function getStatus() {
    return {
      connected,
      version: lastVersion,
      error: lastError,
      rules: lastRules,
      lastSeenAt,
      backoffActive: Date.now() < backoffUntil,
    };
  }

  function nextRequestId() {
    seq += 1;
    return `${prefix}-${seq}`;
  }

  function markSuccess(reply) {
    connected = true;
    lastError = null;
    lastSeenAt = Date.now();
    backoffUntil = 0;
    if (reply && typeof reply.version === "string") {
      lastVersion = reply.version;
    }
    if (reply && reply.rules && typeof reply.rules === "object") {
      lastRules = reply.rules;
      if (typeof onRulesSync === "function") {
        try {
          onRulesSync(reply.rules);
        } catch {
          // Ignore sync callback errors.
        }
      }
    }
    setErrorBadge(false);
    emitStatus();
  }

  function markFailure(reason, triggerBackoff = false) {
    connected = false;
    lastError = reason ? String(reason) : "native_error";
    if (triggerBackoff) {
      backoffUntil = Date.now() + MISSING_HOST_BACKOFF_MS;
    }
    setErrorBadge(true);
    emitStatus();
  }

  function handleReplyOutcome(reply, type) {
    if (reply && reply.ok === true) {
      markSuccess(reply);
    } else if (type === "downloadAction" && reply && classifyConnectionError(reply.error) === "other") {
      // The app refused this one action (say, a download that is gone); the link itself is fine.
    } else {
      const reason = reply && reply.error ? reply.error : "native_error";
      markFailure(reason, false);
    }
  }

  function failAllPending(reason) {
    clearIdleTimer();
    for (const [, entry] of pending) {
      clearTimeout(entry.timer);
      entry.resolve(null);
    }
    pending.clear();
    if (reason) {
      markFailure(reason, true);
    }
  }

  function handlePortMessage(reply) {
    if (!reply || typeof reply !== "object") return;
    let key = null;
    if (typeof reply.requestId === "string") {
      if (pending.has(reply.requestId)) {
        key = reply.requestId;
      }
    } else if (pending.size > 0) {
      key = pending.keys().next().value;
    }
    handleReplyOutcome(reply, key === null ? undefined : pending.get(key).type);
    if (key !== null) {
      const entry = pending.get(key);
      pending.delete(key);
      clearTimeout(entry.timer);
      entry.resolve(reply);
    }
    scheduleIdleClose();
  }

  function ensurePort() {
    clearIdleTimer();
    if (port) return port;
    if (!runtime || typeof runtime.connectNative !== "function") return null;
    try {
      const created = runtime.connectNative(HOST);
      port = created;
      created.onMessage.addListener(handlePortMessage);
      created.onDisconnect.addListener(() => {
        clearIdleTimer();
        // Firefox reports the reason on the port, Chromium in runtime.lastError.
        const errMsg = created.error?.message || runtime.lastError?.message || "disconnected";
        if (port === created) port = null;
        failAllPending(errMsg);
      });
      return created;
    } catch (err) {
      port = null;
      markFailure(err && err.message ? err.message : "connect_failed", true);
      return null;
    }
  }

  function sendOneShot(message, timeoutMs) {
    if (!runtime || typeof runtime.sendNativeMessage !== "function") {
      markFailure("no_native_api", true);
      return Promise.resolve(null);
    }
    return new Promise((resolve) => {
      let settled = false;
      const finish = (value) => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        resolve(value);
      };
      const timer = setTimeout(() => {
        markFailure("timeout", false);
        finish(null);
      }, timeoutMs);
      try {
        Promise.resolve(runtime.sendNativeMessage(HOST, message))
          .then((reply) => {
            if (reply && typeof reply === "object") {
              handleReplyOutcome(reply, message.type);
              finish(reply);
            } else {
              markFailure("empty_reply", false);
              finish(null);
            }
          })
          .catch((err) => {
            markFailure(err && err.message ? err.message : "oneshot_failed", true);
            finish(null);
          });
      } catch (err) {
        markFailure(err && err.message ? err.message : "oneshot_throw", true);
        finish(null);
      }
    });
  }

  function send(message, options = {}) {
    if (!message || typeof message !== "object") return Promise.resolve(null);
    const timeoutMs = Number(options.timeoutMs) > 0 ? Number(options.timeoutMs) : CAPTURE_TIMEOUT_MS;
    const forceProbe = Boolean(options.forceProbe);

    if (!forceProbe && Date.now() < backoffUntil) {
      return Promise.resolve(null);
    }

    const requestId = typeof message.requestId === "string" && message.requestId
      ? message.requestId
      : nextRequestId();

    const payload = { ...message, requestId };
    if (payload.type === "capture" && payload.deadlineMs == null) {
      payload.deadlineMs = Date.now() + Math.max(1000, CAPTURE_TIMEOUT_MS - CAPTURE_DEADLINE_MARGIN_MS);
    }
    if (options.noLaunch === true) {
      payload.noLaunch = true;
    }

    const activePort = ensurePort();
    if (!activePort) {
      return sendOneShot(payload, timeoutMs);
    }

    return new Promise((resolve) => {
      let settled = false;
      const finish = (value) => {
        if (settled) return;
        settled = true;
        pending.delete(requestId);
        clearTimeout(timer);
        scheduleIdleClose();
        resolve(value);
      };
      const timer = setTimeout(() => {
        markFailure("timeout", false);
        finish(null);
      }, timeoutMs);

      pending.set(requestId, { resolve: finish, timer, type: message.type });
      try {
        activePort.postMessage(payload);
      } catch (err) {
        pending.delete(requestId);
        clearTimeout(timer);
        if (port === activePort) port = null;
        markFailure(err && err.message ? err.message : "post_failed", true);
        sendOneShot(payload, timeoutMs).then(resolve);
      }
    });
  }

  async function probeHello({ forceProbe = false } = {}) {
    browserName ??= detectBrowser(runtime, nav);
    const browser = await browserName;
    return send(
      {
        type: "hello",
        noLaunch: true,
        extensionVersion,
        ...(browser ? { browser } : {}),
      },
      { timeoutMs: 5000, forceProbe }
    );
  }

  function handleAlarm(alarm) {
    if (alarm && alarm.name === WATCHDOG_ALARM) {
      probeHello({ forceProbe: true }).catch(() => {});
    }
  }

  function startWatchdog({ registerListener = true } = {}) {
    if (!alarms || typeof alarms.create !== "function") return;
    try {
      alarms.create(WATCHDOG_ALARM, { periodInMinutes: WATCHDOG_PERIOD_MINUTES });
      if (registerListener && alarms.onAlarm && typeof alarms.onAlarm.addListener === "function") {
        alarms.onAlarm.addListener(handleAlarm);
      }
    } catch {
      // Ignore alarms failure in restricted environments.
    }
  }

  function close() {
    clearIdleTimer();
    if (port) {
      try {
        port.disconnect();
      } catch {
        // Ignore disconnect error.
      }
      port = null;
    }
    failAllPending(null);
  }

  return {
    send,
    probeHello,
    handleAlarm,
    startWatchdog,
    getStatus,
    nextRequestId,
    close,
  };
}
