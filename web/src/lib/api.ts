import type {
  AnalyticsSummary,
  CanonicalTrack,
  HealthResponse,
  LiveEvent,
  MergedTrackRow,
  NowPlayingResponse,
  PauseResponse,
  RankByKey,
  SourceRule,
  TimeRangeKey,
} from "./types";

export async function apiJson<T>(
  method: "POST" | "PUT" | "DELETE",
  url: string,
  body?: unknown,
): Promise<T> {
  const headers: Record<string, string> = {
    "X-Tumaa-Request": "1",
  };
  const init: RequestInit = {
    method,
    headers,
    cache: "no-store",
  };
  if (body !== undefined) {
    headers["Content-Type"] = "application/json";
    init.body = JSON.stringify(body);
  }
  const res = await fetch(url, init);
  if (!res.ok) {
    const text = await res.text().catch(() => "");
    throw new Error(text.trim() || `HTTP ${res.status}`);
  }
  const ct = res.headers.get("content-type") || "";
  if (ct.includes("application/json")) {
    return (await res.json()) as T;
  }
  return null as T;
}

export async function fetchHealth(): Promise<HealthResponse> {
  const res = await fetch("/api/health", { cache: "no-store" });
  if (!res.ok) throw new Error(`HTTP ${res.status}`);
  return (await res.json()) as HealthResponse;
}

export async function fetchNowPlaying(): Promise<NowPlayingResponse> {
  const res = await fetch("/api/now-playing", { cache: "no-store" });
  if (!res.ok) throw new Error(`HTTP ${res.status}`);
  return (await res.json()) as NowPlayingResponse;
}

export interface FetchLeaderboardOptions {
  range: TimeRangeKey;
  sort: RankByKey;
  source: string;
  limit?: number;
}

export async function fetchLeaderboard(
  opts: FetchLeaderboardOptions,
): Promise<AnalyticsSummary> {
  const params = new URLSearchParams({
    range: opts.range,
    rank_by: opts.sort,
    limit: String(opts.limit ?? 10),
  });
  if (opts.source && opts.source !== "all") {
    params.set("source", opts.source);
  }
  const res = await fetch(`/api/leaderboard?${params}`, { cache: "no-store" });
  if (!res.ok) throw new Error(`HTTP ${res.status}`);
  return (await res.json()) as AnalyticsSummary;
}

export async function setTrackingPaused(
  paused: boolean,
): Promise<PauseResponse> {
  return apiJson<PauseResponse>("POST", "/api/control/pause", { paused });
}

export async function listActiveTracks(
  query: string,
  limit = 150,
): Promise<CanonicalTrack[]> {
  const params = new URLSearchParams({ limit: String(limit) });
  if (query.trim()) {
    params.set("q", query.trim());
  }
  const res = await fetch(`/api/tracks?${params}`, { cache: "no-store" });
  if (!res.ok) throw new Error(`HTTP ${res.status}`);
  return (await res.json()) as CanonicalTrack[];
}

export async function setTrackIgnored(
  trackId: number,
  ignored: boolean,
): Promise<CanonicalTrack> {
  return apiJson<CanonicalTrack>("POST", `/api/tracks/${trackId}/ignore`, {
    ignored,
  });
}

export async function listIgnoredTracks(): Promise<CanonicalTrack[]> {
  const res = await fetch("/api/tracks/ignored", { cache: "no-store" });
  if (!res.ok) throw new Error(`HTTP ${res.status}`);
  return (await res.json()) as CanonicalTrack[];
}

export async function mergeTracks(
  sourceTrackId: number,
  targetTrackId: number,
): Promise<{ ok: boolean }> {
  return apiJson<{ ok: boolean }>("POST", "/api/tracks/merge", {
    source_track_id: sourceTrackId,
    target_track_id: targetTrackId,
  });
}

export async function unmergeTrack(trackId: number): Promise<{ ok: boolean }> {
  return apiJson<{ ok: boolean }>("POST", `/api/tracks/${trackId}/unmerge`);
}

export async function listMergedTracks(): Promise<MergedTrackRow[]> {
  const res = await fetch("/api/tracks/merged", { cache: "no-store" });
  if (!res.ok) throw new Error(`HTTP ${res.status}`);
  return (await res.json()) as MergedTrackRow[];
}

export async function listSourceRules(): Promise<SourceRule[]> {
  const res = await fetch("/api/rules", { cache: "no-store" });
  if (!res.ok) throw new Error(`HTTP ${res.status}`);
  return (await res.json()) as SourceRule[];
}

export async function upsertSourceRule(rule: SourceRule): Promise<SourceRule> {
  return apiJson<SourceRule>("PUT", "/api/rules", rule);
}

export async function deleteSourceRule(
  sourceApp: string,
): Promise<{ ok: boolean }> {
  return apiJson<{ ok: boolean }>(
    "DELETE",
    `/api/rules?source_app=${encodeURIComponent(sourceApp)}`,
  );
}

export interface EventStreamHandlers {
  onOpen: () => void;
  onEvent: (event: LiveEvent) => void;
  onError: () => void;
}

export function connectEventStream(handlers: EventStreamHandlers): () => void {
  if (typeof EventSource === "undefined") {
    return () => {};
  }

  const es = new EventSource("/api/events/stream");

  es.onopen = () => {
    handlers.onOpen();
  };

  es.onmessage = (event) => {
    try {
      const msg = JSON.parse(event.data) as LiveEvent;
      handlers.onEvent(msg);
    } catch {
      // Ignore malformed SSE payload.
    }
  };

  es.onerror = () => {
    handlers.onError();
  };

  return () => {
    es.close();
  };
}
