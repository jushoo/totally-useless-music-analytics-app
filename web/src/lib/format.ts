const ART_HASH_RE = /^[0-9a-f]{64}$/;

export function isValidArtHash(hash: string | null | undefined): hash is string {
  return typeof hash === "string" && ART_HASH_RE.test(hash);
}

export function prettySource(raw: string | null | undefined): string {
  if (!raw) return "Unknown";
  const lower = raw.toLowerCase();
  const base = lower.replace(/\.exe$/i, "");
  if (base === "spotify" || lower.includes("spotifyab.spotifymusic") || lower.endsWith("\\spotify.exe"))
    return "Spotify";
  if (base === "chrome" || base === "google chrome" || lower.endsWith("\\chrome.exe"))
    return "Chrome";
  if (base === "msedge" || base === "edge" || lower.endsWith("\\msedge.exe") || lower.includes("microsoftedge"))
    return "Edge";
  if (base === "firefox" || lower.endsWith("\\firefox.exe") || lower.includes("mozilla.firefox"))
    return "Firefox";
  if (base === "brave" || lower.endsWith("\\brave.exe")) return "Brave";
  if (base === "vlc" || lower.endsWith("\\vlc.exe")) return "VLC";
  if (base === "applemusic" || base === "itunes" || lower.includes("appleinc.applemusicwin"))
    return "Apple Music";
  if (base === "foobar2000" || lower.endsWith("\\foobar2000.exe"))
    return "foobar2000";
  if (base === "musicbee" || lower.endsWith("\\musicbee.exe"))
    return "MusicBee";
  const cleaned = raw.replace(/\.exe$/i, "");
  return cleaned.length > 18 ? `${cleaned.slice(0, 17)}…` : cleaned;
}

export function formatDuration(ms: number | null | undefined): string {
  const totalSecs = Math.max(0, Math.floor((ms || 0) / 1000));
  const hours = Math.floor(totalSecs / 3600);
  const mins = Math.floor((totalSecs % 3600) / 60);
  const secs = totalSecs % 60;
  if (hours > 0) return `${hours}h ${mins}m`;
  if (mins > 0) return `${mins}m ${secs}s`;
  return `${secs}s`;
}

export function formatDurationCompact(ms: number | null | undefined): string {
  const totalSecs = Math.max(0, Math.floor((ms || 0) / 1000));
  const hours = Math.floor(totalSecs / 3600);
  const mins = Math.floor((totalSecs % 3600) / 60);
  if (hours > 0) return `${hours}h ${mins}m`;
  return `${mins}m`;
}

export function formatClock(ms: number | null | undefined): string {
  const totalSecs = Math.max(0, Math.floor((ms || 0) / 1000));
  const mins = Math.floor(totalSecs / 60);
  const secs = totalSecs % 60;
  return `${mins}:${String(secs).padStart(2, "0")}`;
}

export function formatRelative(unixSecs: number): string {
  const delta = Math.max(0, Math.floor(Date.now() / 1000) - unixSecs);
  if (delta < 45) return "just now";
  if (delta < 3600) return `${Math.floor(delta / 60)}m ago`;
  if (delta < 86400) return `${Math.floor(delta / 3600)}h ago`;
  return `${Math.floor(delta / 86400)}d ago`;
}

export function initials(text: string | null | undefined): string {
  const clean = (text || "").trim();
  if (!clean) return "•";
  const parts = clean.split(/\s+/).slice(0, 2);
  return parts
    .map((p) => (Array.from(p)[0] ?? "").toUpperCase())
    .join("");
}

export function formatBpsPct(bps: number | null | undefined): string {
  const clamped = Math.max(0, Math.min(10000, Math.round(bps || 0)));
  const pct = clamped / 100;
  if (clamped % 100 === 0 || pct >= 10) {
    return `${Math.round(pct)}%`;
  }
  return `${pct.toFixed(1)}%`;
}

export function formatBpsPctExact(bps: number | null | undefined): string {
  const clamped = Math.max(0, Math.min(10000, Math.round(bps || 0)));
  const pct = clamped / 100;
  return clamped % 100 === 0 ? `${Math.round(pct)}%` : `${pct.toFixed(1)}%`;
}

export function formatHourShort(hour: number): string {
  const h = ((Math.floor(hour) % 24) + 24) % 24;
  if (h === 0) return "12 AM";
  if (h < 12) return `${h} AM`;
  if (h === 12) return "12 PM";
  return `${h - 12} PM`;
}

export function formatHour24(hour: number): string {
  const h = ((Math.floor(hour) % 24) + 24) % 24;
  return `${String(h).padStart(2, "0")}:00`;
}

export function formatMultiplierX10(x10: number | null | undefined): string {
  const val = Math.max(0, Math.round(x10 || 0)) / 10;
  return Number.isInteger(val) ? `${val.toFixed(0)}×` : `${val.toFixed(1)}×`;
}

const CANVAS_CONTROL_BIDI_RE =
  /[\u0000-\u001F\u007F-\u009F\u061C\u200B-\u200F\u2028-\u202E\u2060-\u2064\u2066-\u2069\uFEFF]/g;

export function sanitizeCanvasText(raw: string | null | undefined): string {
  if (!raw) return "";
  return raw.replace(CANVAS_CONTROL_BIDI_RE, " ").replace(/\s+/g, " ").trim();
}
