export const HOST = "com.mydownloadmanager.host";
export const EXTENSION_VERSION = "0.3.5";

export const CAPTURE_TIMEOUT_MS = 20000;
export const CAPTURE_DEADLINE_MARGIN_MS = 2000;
export const MISSING_HOST_BACKOFF_MS = 5000;
export const WATCHDOG_PERIOD_MINUTES = 1;

export const REQUEST_CACHE_TTL_MS = 60000;
export const REQUEST_CACHE_MAX_ENTRIES = 400;
export const REQUEST_COMPLETED_RETENTION_MS = 5000;

export const PENDING_DEDUP_TTL_MS = 30000;
export const PENDING_DEDUP_MAX_ENTRIES = 500;

export const BYPASS_URL_WINDOW_MS = 15000;
export const BYPASS_GENERAL_WINDOW_MS = 2500;
export const BYPASS_MAX_ENTRIES = 50;

export const PLAYLIST_CACHE_MAX_ENTRIES = 64;
export const PLAYLIST_CACHE_MAX_BYTES = 2 * 1024 * 1024;
export const MAX_PLAYLIST_BYTES = 256 * 1024;
export const PLAYLIST_HOLD_MS = 1500;

export const MAX_TRACKS_PER_TAB = 128;
export const MAX_SUBTITLE_BYTES_PER_TAB = 4 * 1024 * 1024;

export const MAX_BATCH_CHUNK_BYTES = 512 * 1024 - 16 * 1024;

export const SETTINGS_STORAGE_KEY = "mdmSettings";

export const DEFAULT_SETTINGS = Object.freeze({
  enabled: true,
  minSizeKb: 0,
  excludedSites: [],
  allowIncognito: false,
  holdToCapture: false,
  language: "system",
  showVideoOverlay: true,
  overlayHiddenSites: [],
});
