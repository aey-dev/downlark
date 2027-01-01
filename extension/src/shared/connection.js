// Pure helpers that turn native-messaging results into what the pages show.

const FORBIDDEN_ERROR = /is forbidden|does not have permission|caller not allowed/i;
const HOST_MISSING_ERROR =
  /host not found|no such native application|failed to start native messaging host|invalid native messaging host name/i;
const APP_UNAVAILABLE_ERROR =
  /^(timeout|empty_reply)$|Uygulama (çalışmıyor|bağlantısı kapandı|meşgul|bulunamadı)|Uygulamaya bağlanılamadı|too many concurrent/i;

/** "forbidden" | "hostMissing" | "appUnavailable" | "other" */
export function classifyConnectionError(error) {
  const text = String(error || "");
  if (FORBIDDEN_ERROR.test(text)) return "forbidden";
  if (HOST_MISSING_ERROR.test(text)) return "hostMissing";
  if (APP_UNAVAILABLE_ERROR.test(text)) return "appUnavailable";
  return "other";
}

/**
 * "connected", "checking" or one of the error kinds. Before the first ping has
 * returned (probed = false) a cached failure is not shown.
 */
export function connectionState(native, probed) {
  if (native && native.connected) return "connected";
  if (!probed) return "checking";
  return classifyConnectionError(native && native.error);
}

function versionParts(version) {
  const m = /^\s*v?(\d+(?:\.\d+)*)/.exec(String(version || ""));
  return m ? m[1].split(".").map(Number) : null;
}

/** Numeric comparison that ignores suffixes: "extensionOld", "appOld" or null. */
export function versionSkew(extensionVersion, appVersion) {
  const ext = versionParts(extensionVersion);
  const app = versionParts(appVersion);
  if (!ext || !app) return null;
  for (let i = 0; i < Math.max(ext.length, app.length); i += 1) {
    const diff = (ext[i] || 0) - (app[i] || 0);
    if (diff !== 0) return diff < 0 ? "extensionOld" : "appOld";
  }
  return null;
}

/** i18n key for a failed download action. */
export function actionErrorKey(error) {
  return /Çalıştırılabilir/.test(String(error || "")) ? "openExecutableBlocked" : "actionFailed";
}
