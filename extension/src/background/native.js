import {
  HOST,
  EXTENSION_VERSION,
  CAPTURE_TIMEOUT_MS,
  CAPTURE_DEADLINE_MARGIN_MS,
  MISSING_HOST_BACKOFF_MS,
  WATCHDOG_PERIOD_MINUTES,
} from "../shared/constants.js";

const WATCHDOG_ALARM = "mdm-watchdog";

export function createNativeClient({
  runtime,
  alarms,
  action,
  extensionVersion = EXTENSION_VERSION,
  prefix = Math.random().toString(36).slice(2, 8),
  onStatusChange = null,
}) {
  let port = null;
  let seq = 0;
  let backoffUntil = 0;
  let connected = false;
  let lastVersion = null;
  let lastError = null;
  let lastRules = null;
  let lastSeenAt = 0;
  const pending = new Map();

  function setBadge(isError) {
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
    }
    setBadge(false);
    emitStatus();
  }

  function markFailure(reason, triggerBackoff = false) {
    connected = false;
    lastError = reason ? String(reason) : "native_error";
    if (triggerBackoff) {
      backoffUntil = Date.now() + MISSING_HOST_BACKOFF_MS;
    }
    setBadge(true);
    emitStatus();
  }

  function failAllPending(reason) {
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
    markSuccess(reply);
    if (key !== null) {
      const entry = pending.get(key);
      pending.delete(key);
      clearTimeout(entry.timer);
      entry.resolve(reply);
    }
  }

  function ensurePort() {
    if (port) return port;
    if (!runtime || typeof runtime.connectNative !== "function") return null;
    try {
      const created = runtime.connectNative(HOST);
      port = created;
      created.onMessage.addListener(handlePortMessage);
      created.onDisconnect.addListener(() => {
        const errMsg = (runtime.lastError && runtime.lastError.message) || "disconnected";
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
              markSuccess(reply);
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
        resolve(value);
      };
      const timer = setTimeout(() => {
        markFailure("timeout", false);
        finish(null);
      }, timeoutMs);

      pending.set(requestId, { resolve: finish, timer });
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

  function probeHello({ forceProbe = false } = {}) {
    return send(
      {
        type: "hello",
        noLaunch: true,
        extensionVersion,
      },
      { timeoutMs: 5000, forceProbe }
    );
  }

  function startWatchdog() {
    if (!alarms || typeof alarms.create !== "function" || !alarms.onAlarm) return;
    try {
      alarms.create(WATCHDOG_ALARM, { periodInMinutes: WATCHDOG_PERIOD_MINUTES });
      alarms.onAlarm.addListener((alarm) => {
        if (alarm && alarm.name === WATCHDOG_ALARM) {
          probeHello({ forceProbe: true }).catch(() => {});
        }
      });
    } catch {
      // Ignore alarms failure in restricted environments.
    }
  }

  function close() {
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
    startWatchdog,
    getStatus,
    nextRequestId,
    close,
  };
}
