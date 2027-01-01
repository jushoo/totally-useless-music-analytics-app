import { createEffect, createMemo, createSignal, onSettled } from "solid-js";

import { FilterBar } from "~/components/FilterBar";
import { Header } from "~/components/Header";
import { HyperfixationCard } from "~/components/HyperfixationCard";
import { LeaderboardCard } from "~/components/LeaderboardCard";
import { ListeningRhythmCard } from "~/components/ListeningRhythmCard";
import { ManageModal } from "~/components/ManageModal";
import { MergeModal } from "~/components/MergeModal";
import { NowPlayingCard } from "~/components/NowPlayingCard";
import { RecentActivityCard } from "~/components/RecentActivityCard";
import { SkipAnalyticsCard } from "~/components/SkipAnalyticsCard";
import { SourceSplitCard } from "~/components/SourceSplitCard";
import { StatsStrip } from "~/components/StatsStrip";
import { Toast, type ToastState } from "~/components/Toast";
import { WrappedModal } from "~/components/WrappedModal";
import {
  connectEventStream,
  fetchHeatmapStats,
  fetchLeaderboard,
  fetchLoopStats,
  fetchNowPlaying,
  fetchSkipStats,
  fetchSourceSplit,
  setTrackIgnored,
  setTrackingPaused as postTrackingPaused,
} from "~/lib/api";
import type {
  AnalyticsSummary,
  ConnectionMode,
  HeatmapStats,
  LoopStats,
  ManageTabKey,
  MergeSourceTrack,
  NowPlayingState,
  RankByKey,
  SkipStats,
  SourceSplitStats,
  TimeRangeKey,
} from "~/lib/types";

const DEFAULT_NOTICE = "Local-only · 127.0.0.1 · Zero cloud sync";
const OFFLINE_NOTICE = "Cannot reach local TUMAA daemon on 127.0.0.1.";
const SSE_REFRESH_DEBOUNCE_MS = 150;

export function App() {
  const [range, setRange] = createSignal<TimeRangeKey>("7d");
  const [sort, setSort] = createSignal<RankByKey>("plays");
  const [source, setSource] = createSignal<string>("all");

  const [nowPlaying, setNowPlaying] = createSignal<NowPlayingState | null>(
    null,
  );
  const [receivedAtPerfMs, setReceivedAtPerfMs] = createSignal<number>(
    performance.now(),
  );
  const [trackingPaused, setTrackingPaused] = createSignal<boolean>(false);
  const [pauseBusy, setPauseBusy] = createSignal<boolean>(false);

  const [leaderboard, setLeaderboard] = createSignal<AnalyticsSummary | null>(
    null,
  );
  const [heatmap, setHeatmap] = createSignal<HeatmapStats | null>(null);
  const [skipStats, setSkipStats] = createSignal<SkipStats | null>(null);
  const [loopStats, setLoopStats] = createSignal<LoopStats | null>(null);
  const [sourceSplit, setSourceSplit] = createSignal<SourceSplitStats | null>(
    null,
  );

  const [isLoading, setIsLoading] = createSignal<boolean>(true);
  const [sseOpen, setSseOpen] = createSignal<boolean>(false);
  const [connPhase, setConnPhase] = createSignal<
    "connecting" | "online" | "reconnecting" | "offline"
  >("connecting");
  const [notice, setNotice] = createSignal<string>(DEFAULT_NOTICE);

  const [wrappedOpen, setWrappedOpen] = createSignal<boolean>(false);
  const [manageOpen, setManageOpen] = createSignal<boolean>(false);
  const [manageTab, setManageTab] = createSignal<ManageTabKey>("sources");
  const [mergeSource, setMergeSource] = createSignal<MergeSourceTrack | null>(
    null,
  );
  const [libraryVersion, setLibraryVersion] = createSignal<number>(0);

  const [toast, setToast] = createSignal<ToastState | null>(null);
  let nextToastId = 0;

  const [tickNowMs, setTickNowMs] = createSignal<number>(Date.now());
  const [tickPerfMs, setTickPerfMs] = createSignal<number>(performance.now());

  let analyticsReqId = 0;
  let nowPlayingReqId = 0;
  let needsResyncOnOpen = false;
  let sseDebounceTimer: number | undefined;

  const statusInfo = createMemo<{ mode: ConnectionMode; label: string }>(() => {
    const phase = connPhase();
    if (trackingPaused()) {
      return phase === "offline"
        ? { mode: "offline", label: "Offline" }
        : { mode: "paused", label: "Paused" };
    }
    if (sseOpen()) {
      return { mode: "live", label: "Live" };
    }
    if (phase === "reconnecting") {
      return { mode: "offline", label: "Reconnecting" };
    }
    if (phase === "online") {
      return { mode: "connected", label: "Connected" };
    }
    if (phase === "connecting") {
      return { mode: "connecting", label: "Connecting" };
    }
    return { mode: "offline", label: "Offline" };
  });

  const showToast = (
    message: string,
    actionLabel?: string,
    onAction?: () => void | Promise<void>,
  ) => {
    setToast({
      id: ++nextToastId,
      message,
      actionLabel,
      onAction,
      durationMs: actionLabel ? 6000 : 3200,
    });
  };

  const refreshNowPlaying = async () => {
    const reqId = ++nowPlayingReqId;
    const data = await fetchNowPlaying();
    if (reqId !== nowPlayingReqId) return;
    setNowPlaying(data.now_playing ?? null);
    setReceivedAtPerfMs(performance.now());
    setTrackingPaused(Boolean(data.tracking_paused));
  };

  const refreshAnalytics = async (
    nextRange = range(),
    nextSort = sort(),
    nextSource = source(),
  ) => {
    const reqId = ++analyticsReqId;
    const [lbRes, hmRes, skipsRes, loopsRes, splitRes] =
      await Promise.allSettled([
        fetchLeaderboard({
          range: nextRange,
          sort: nextSort,
          source: nextSource,
          limit: 10,
        }),
        fetchHeatmapStats({
          range: nextRange,
          source: nextSource,
          days: 365,
        }),
        fetchSkipStats({
          range: nextRange,
          sort: nextSort,
          source: nextSource,
          limit: 10,
        }),
        fetchLoopStats({
          range: nextRange,
          source: nextSource,
          limit: 8,
        }),
        fetchSourceSplit({
          range: nextRange,
          sort: nextSort,
          limit: 20,
        }),
      ]);
    if (reqId !== analyticsReqId) return;

    if (lbRes.status === "fulfilled") {
      const lb = lbRes.value;
      const sources = Array.isArray(lb.available_sources)
        ? lb.available_sources
        : [];
      if (nextSource !== "all" && !sources.includes(nextSource)) {
        setSource("all");
        return;
      }
      setLeaderboard(lb);
    }
    if (hmRes.status === "fulfilled") setHeatmap(hmRes.value);
    if (skipsRes.status === "fulfilled") setSkipStats(skipsRes.value);
    if (loopsRes.status === "fulfilled") setLoopStats(loopsRes.value);
    if (splitRes.status === "fulfilled") setSourceSplit(splitRes.value);

    const allFailed = [lbRes, hmRes, skipsRes, loopsRes, splitRes].every(
      (r) => r.status === "rejected",
    );
    if (allFailed) {
      throw new Error("Failed to load analytics");
    }
  };

  const scheduleAnalyticsRefresh = () => {
    if (sseDebounceTimer !== undefined) {
      window.clearTimeout(sseDebounceTimer);
    }
    sseDebounceTimer = window.setTimeout(() => {
      sseDebounceTimer = undefined;
      refreshAnalytics().catch(() => {});
    }, SSE_REFRESH_DEBOUNCE_MS);
  };

  const refreshAll = async () => {
    try {
      await Promise.all([refreshNowPlaying(), refreshAnalytics()]);
      needsResyncOnOpen = false;
      setConnPhase("online");
      setNotice(DEFAULT_NOTICE);
    } catch {
      needsResyncOnOpen = true;
      setConnPhase("offline");
      setNotice(OFFLINE_NOTICE);
    } finally {
      setIsLoading(false);
    }
  };

  const handleTogglePause = async () => {
    const nextPaused = !trackingPaused();
    setPauseBusy(true);
    try {
      const data = await postTrackingPaused(nextPaused);
      setTrackingPaused(Boolean(data.tracking_paused));
      showToast(data.tracking_paused ? "Tracking paused" : "Tracking resumed");
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      showToast(`Failed to toggle tracking: ${msg}`);
    } finally {
      setPauseBusy(false);
    }
  };

  const hideTrackWithUndo = async (trackId: number, label: string) => {
    try {
      await setTrackIgnored(trackId, true);
      await refreshAnalytics();
      showToast(`Hidden "${label}" from leaderboards`, "Undo", async () => {
        try {
          await setTrackIgnored(trackId, false);
          await refreshAnalytics();
          showToast(`Restored "${label}"`);
        } catch (err) {
          const msg = err instanceof Error ? err.message : String(err);
          showToast(`Restore failed: ${msg}`);
        }
      });
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      showToast(`Hide failed: ${msg}`);
    }
  };

  createEffect(
    () => [range(), sort(), source()] as const,
    ([nextRange, nextSort, nextSource]) => {
      refreshAnalytics(nextRange, nextSort, nextSource).catch(() => {});
    },
    { defer: true },
  );

  onSettled(() => {
    void refreshAll();

    const closeStream = connectEventStream({
      onOpen: () => {
        const shouldResync = needsResyncOnOpen;
        setSseOpen(true);
        setConnPhase("online");
        if (shouldResync) {
          void refreshAll();
        }
      },
      onEvent: (msg) => {
        if (msg.kind === "now_playing") {
          nowPlayingReqId++;
          setNowPlaying(msg.state ?? null);
          setReceivedAtPerfMs(performance.now());
        } else if (msg.kind === "tracking_state") {
          nowPlayingReqId++;
          setTrackingPaused(Boolean(msg.paused));
        } else if (msg.kind === "session_recorded") {
          scheduleAnalyticsRefresh();
        } else if (msg.kind === "library_changed") {
          scheduleAnalyticsRefresh();
          setLibraryVersion((v) => v + 1);
        } else if (msg.kind === "resync") {
          void refreshAll();
        }
      },
      onError: () => {
        needsResyncOnOpen = true;
        setSseOpen(false);
        setConnPhase("reconnecting");
      },
    });

    const intervalId = window.setInterval(() => {
      setTickNowMs(Date.now());
      setTickPerfMs(performance.now());
    }, 1000);

    return () => {
      closeStream();
      window.clearInterval(intervalId);
      if (sseDebounceTimer !== undefined) {
        window.clearTimeout(sseDebounceTimer);
      }
    };
  });

  return (
    <div class="mx-auto max-w-[1040px] px-5 pt-7 pb-11">
      <Header
        statusMode={statusInfo().mode}
        statusLabel={statusInfo().label}
        trackingPaused={trackingPaused()}
        pauseBusy={pauseBusy()}
        onTogglePause={() => {
          void handleTogglePause();
        }}
        onOpenWrapped={() => setWrappedOpen(true)}
        onOpenManage={() => setManageOpen(true)}
        onRefresh={() => {
          void refreshAll();
        }}
      />

      <NowPlayingCard
        nowPlaying={nowPlaying()}
        receivedAtPerfMs={receivedAtPerfMs()}
        trackingPaused={trackingPaused()}
        tickNowMs={tickNowMs()}
        tickPerfMs={tickPerfMs()}
      />

      <StatsStrip data={leaderboard()} loading={isLoading()} />

      <FilterBar
        range={range()}
        onRangeChange={setRange}
        sort={sort()}
        onSortChange={setSort}
        source={source()}
        onSourceChange={setSource}
        availableSources={leaderboard()?.available_sources ?? []}
      />

      <main class="grid grid-cols-1 gap-3.5 md:grid-cols-2">
        <LeaderboardCard
          title="Top tracks"
          rows={leaderboard()?.top_tracks ?? []}
          loading={isLoading()}
          sort={sort()}
          avatar="square"
          emptyText="No tracks in this time range."
          onMergeTrack={setMergeSource}
          onHideTrack={(id, label) => {
            void hideTrackWithUndo(id, label);
          }}
        />

        <LeaderboardCard
          title="Top artists"
          rows={leaderboard()?.top_artists ?? []}
          loading={isLoading()}
          sort={sort()}
          avatar="circle"
          emptyText="No artists in this time range."
        />

        <ListeningRhythmCard data={heatmap()} loading={isLoading()} />

        <SkipAnalyticsCard
          data={skipStats()}
          loading={isLoading()}
          sort={sort()}
          onMergeTrack={setMergeSource}
          onHideTrack={(id, label) => {
            void hideTrackWithUndo(id, label);
          }}
        />

        <HyperfixationCard
          data={loopStats()}
          loading={isLoading()}
          onMergeTrack={setMergeSource}
          onHideTrack={(id, label) => {
            void hideTrackWithUndo(id, label);
          }}
        />

        <SourceSplitCard
          data={sourceSplit()}
          loading={isLoading()}
          sort={sort()}
          activeSource={source()}
          onSelectSource={setSource}
        />

        <RecentActivityCard
          rows={leaderboard()?.recent_plays ?? []}
          loading={isLoading()}
        />
      </main>

      <footer class="mt-6 text-center text-[0.76rem] text-muted-foreground">
        <span>{notice()}</span>
      </footer>

      <WrappedModal
        open={wrappedOpen()}
        initialRange={range()}
        onClose={() => setWrappedOpen(false)}
        onNotify={(msg) => showToast(msg)}
      />

      <ManageModal
        open={manageOpen()}
        tab={manageTab()}
        availableSources={leaderboard()?.available_sources ?? []}
        libraryVersion={libraryVersion()}
        onTabChange={setManageTab}
        onClose={() => setManageOpen(false)}
        onLibraryChanged={refreshAnalytics}
        onNotify={(msg) => showToast(msg)}
      />

      <MergeModal
        source={mergeSource()}
        onClose={() => setMergeSource(null)}
        onMerged={async (srcTitle, targetTitle) => {
          await refreshAnalytics();
          showToast(`Merged "${srcTitle}" into "${targetTitle}"`);
        }}
        onNotify={(msg) => showToast(msg)}
      />

      <Toast toast={toast()} onDismiss={() => setToast(null)} />
    </div>
  );
}
