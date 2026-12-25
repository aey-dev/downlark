export const api = globalThis.browser ?? globalThis.chrome;
export const IS_FIREFOX = __TARGET__ === "firefox";
export const IS_CHROMIUM = __TARGET__ === "chromium";
