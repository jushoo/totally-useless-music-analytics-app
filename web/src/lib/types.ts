export type PlaybackStatus = "playing" | "paused" | "stopped" | "unknown";

export type PlayOutcome = "played" | "skipped" | "partial";

export type TimeRangeKey = "today" | "7d" | "30d" | "all";

export type RankByKey = "plays" | "duration";

export type ManageTabKey = "sources" | "hygiene" | "export";

export type SourceRuleMode = "track" | "filter" | "ignore";

export type ConnectionMode =
  | "connecting"
  | "live"
  | "connected"
  | "paused"
  | "offline";

export interface HealthResponse {
  status: string;
  version: string;
  schema_version: number;
  uptime_secs: number;
  tracking_paused: boolean;
  events_logged: number;
  tracks_count: number;
}

export interface NowPlayingState {
  source_app: string;
  title: string;
  artist: string;
  album: string | null;
  status: PlaybackStatus;
  duration_ms: number | null;
  position_ms: number | null;
  listened_ms: number;
  art_hash: string | null;
  updated_at_unix: number;
}

export interface NowPlayingResponse {
  now_playing: NowPlayingState | null;
  tracking_paused: boolean;
}

export interface PauseResponse {
  tracking_paused: boolean;
}

export interface CanonicalTrack {
  id: number;
  canonical_key: string;
  title: string;
  artist: string;
  album: string | null;
  art_hash: string | null;
  is_ignored: boolean;
  merged_into_track_id: number | null;
}

export interface MergedTrackRow {
  source_id: number;
  source_title: string;
  source_artist: string;
  target_id: number;
  target_title: string;
  target_artist: string;
}

export interface SourceRule {
  source_app: string;
  mode: SourceRuleMode;
  max_duration_secs: number | null;
  min_duration_secs: number | null;
}

export interface MergeSourceTrack {
  id: number;
  title: string;
  artist: string;
}

export type LiveEvent =
  | {
      kind: "now_playing";
      state: NowPlayingState | null;
    }
  | {
      kind: "session_recorded";
      event_id: number;
      track_id: number;
      title: string;
      artist: string;
      outcome: PlayOutcome;
      listened_ms: number;
    }
  | {
      kind: "library_changed";
    }
  | {
      kind: "tracking_state";
      paused: boolean;
    }
  | {
      kind: "resync";
    };

export interface LeaderboardRow {
  track_id: number | null;
  label: string;
  secondary: string | null;
  play_count: number;
  skip_count: number;
  total_listened_ms: number;
  art_hash: string | null;
}

export interface RecentPlayRow {
  event_id: number;
  track_id: number;
  title: string;
  artist: string;
  source_app: string;
  outcome: PlayOutcome;
  listened_ms: number;
  ended_at_unix: number;
  art_hash: string | null;
}

export interface AnalyticsSummary {
  total_plays: number;
  total_skips: number;
  total_listened_ms: number;
  unique_tracks: number;
  available_sources: string[];
  top_tracks: LeaderboardRow[];
  top_artists: LeaderboardRow[];
  top_sources: LeaderboardRow[];
  skip_shame: LeaderboardRow[];
  recent_plays: RecentPlayRow[];
}

export interface DailyActivityBucket {
  date: string;
  play_count: number;
  skip_count: number;
  listened_ms: number;
  intensity: number;
}

export interface HourlyBucket {
  hour: number;
  play_count: number;
  skip_count: number;
  listened_ms: number;
}

export interface HeatmapStats {
  days_window: number;
  today_date: string;
  active_days: number;
  current_streak_days: number;
  longest_streak_days: number;
  peak_hour: number | null;
  chronotype_label: string;
  daily: DailyActivityBucket[];
  hourly: HourlyBucket[];
}

export interface SkipTrackRow {
  track_id: number;
  title: string;
  artist: string;
  art_hash: string | null;
  play_count: number;
  skip_count: number;
  partial_count: number;
  total_listened_ms: number;
  avg_skip_ms: number;
  skip_rate_bps: number;
}

export interface BangerTrackRow {
  track_id: number;
  title: string;
  artist: string;
  art_hash: string | null;
  play_count: number;
  total_listened_ms: number;
}

export interface SkipStats {
  total_plays: number;
  total_skips: number;
  total_partials: number;
  overall_skip_rate_bps: number;
  avg_skip_ms: number;
  min_banger_plays: number;
  hall_of_shame: SkipTrackRow[];
  certified_bangers: BangerTrackRow[];
}

export type HyperfixationKind = "spike" | "new_obsession";

export interface HyperfixationRow {
  track_id: number;
  title: string;
  artist: string;
  art_hash: string | null;
  kind: HyperfixationKind;
  recent_plays: number;
  baseline_plays: number;
  recent_listened_ms: number;
  multiplier_x10: number | null;
}

export interface LoopStreakRow {
  track_id: number;
  title: string;
  artist: string;
  art_hash: string | null;
  streak_count: number;
  total_listened_ms: number;
  started_at_unix: number;
  ended_at_unix: number;
}

export interface LoopStats {
  baseline_days_available: number;
  hyperfixations: HyperfixationRow[];
  loop_streaks: LoopStreakRow[];
}

export interface SourceShareRow {
  source_app: string;
  play_count: number;
  skip_count: number;
  total_listened_ms: number;
  play_share_bps: number;
  duration_share_bps: number;
}

export interface SourceSplitStats {
  total_plays: number;
  total_listened_ms: number;
  sources: SourceShareRow[];
}

export type WrappedTheme = "ink" | "paper";

export type WrappedAspect = "story" | "square";
