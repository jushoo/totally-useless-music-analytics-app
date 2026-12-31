const ART_HASH_RE = /^[0-9a-f]{64}$/;

export function isValidArtHash(hash: string | null | undefined): hash is string {
  return typeof hash === "string" && ART_HASH_RE.test(hash);
}

export function prettySource(raw: string | null | undefined): string {
  if (!raw) return "Unknown";
  const lower = raw.toLowerCase();
  if (lower.includes("spotify")) return "Spotify";
  if (lower.includes("chrome")) return "Chrome";
  if (lower.includes("msedge") || lower.includes("edge")) return "Edge";
  if (lower.includes("firefox")) return "Firefox";
  if (lower.includes("brave")) return "Brave";
  if (lower.includes("vlc")) return "VLC";
  if (lower.includes("applemusic") || lower.includes("itunes"))
    return "Apple Music";
  if (lower.includes("foobar")) return "foobar2000";
  if (lower.includes("musicbee")) return "MusicBee";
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
  return parts.map((p) => p[0].toUpperCase()).join("");
}
