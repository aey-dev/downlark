/** Host name from what a person typed (domain or URL); "" when it is not one. */
export function normalizeSiteInput(input) {
  const raw = String(input || "").trim().replace(/^\*\./, "");
  if (!raw || /\s/.test(raw)) return "";
  try {
    const url = new URL(/^https?:\/\//i.test(raw) ? raw : `https://${raw}`);
    const host = url.hostname.toLowerCase().replace(/\.+$/, "");
    return host === "localhost" || host.startsWith("[") || /^[^.]+(\.[^.]+)+$/.test(host) ? host : "";
  } catch {
    return "";
  }
}
