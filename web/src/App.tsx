import { createEffect, createMemo, createSignal, onSettled } from "solid-js";

import { FilterBar } from "~/components/FilterBar";
import { Header } from "~/components/Header";
import { LeaderboardCard } from "~/components/LeaderboardCard";
import { ManageModal } from "~/components/ManageModal";
import { MergeModal } from "~/components/MergeModal";
import { NowPlayingCard } from "~/components/NowPlayingCard";
import { RecentActivityCard } from "~/components/RecentActivityCard";
import { StatsStrip } from "~/components/StatsStrip";
import { Toast, type ToastState } from "~/components/Toast";
import {
  connectEventStream,
  fetchLeaderboard,
  fetchNowPlaying,
  setTrackIgnored,
  setTrackingPaused as postTrackingPaused,
} from "~/lib/api";
import { prettySource } from "~/lib/format";
import type {
  AnalyticsSummary,
  ConnectionMode,
  ManageTabKey,
  MergeSourceTrack,
  NowPlayingState,
  RankByKey,
  TimeRangeKey,
} from "~/lib/types";

const DEFAULT_NOTICE = "Local-only · 127.0.0.1 · Zero cloud sync";
const OFFLINE_NOTICE = "Cannot reach local TUMAA daemon on 127.0.0.1.";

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
  const [isLoading, setIsLoading] = createSignal<boolean>(true);
  const [sseOpen, setSseOpen] = createSignal<boolean>(false);
  const [connPhase, setConnPhase] = createSignal<
    "connecting" | "online" | "reconnecting" | "offline"
  >("connecting");
  const [notice, setNotice] = createSignal<string>(DEFAULT_NOTICE);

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

  let leaderboardReqId = 0;
  let needsResyncOnOpen = false;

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
    const data = await fetchNowPlaying();
    setNowPlaying(data.now_playing ?? null);
    setReceivedAtPerfMs(performance.now());
    setTrackingPaused(Boolean(data.tracking_paused));
  };

  const refreshLeaderboard = async (
    nextRange = range(),
    nextSort = sort(),
    nextSource = source(),
  ) => {
    const reqId = ++leaderboardReqId;
    const data = await fetchLeaderboard({
      range: nextRange,
      sort: nextSort,
      source: nextSource,
      limit: 10,
    });
    if (reqId !== leaderboardReqId) return;

    const sources = Array.isArray(data.available_sources)
      ? data.available_sources
      : [];
    if (nextSource !== "all" && !sources.includes(nextSource)) {
      setSource("all");
      return;
    }
    setLeaderboard(data);
  };

  const refreshAll = async () => {
    try {
      await Promise.all([refreshNowPlaying(), refreshLeaderboard()]);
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
      await refreshLeaderboard();
      showToast(`Hidden "${label}" from leaderboards`, "Undo", async () => {
        try {
          await setTrackIgnored(trackId, false);
          await refreshLeaderboard();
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
      refreshLeaderboard(nextRange, nextSort, nextSource).catch(() => {});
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
          setNowPlaying(msg.state ?? null);
          setReceivedAtPerfMs(performance.now());
        } else if (msg.kind === "tracking_state") {
          setTrackingPaused(Boolean(msg.paused));
        } else if (msg.kind === "session_recorded") {
          refreshLeaderboard().catch(() => {});
        } else if (msg.kind === "library_changed") {
          refreshLeaderboard().catch(() => {});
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

        <LeaderboardCard
          title="Top sources"
          rows={leaderboard()?.top_sources ?? []}
          loading={isLoading()}
          sort={sort()}
          avatar={null}
          formatLabel={prettySource}
          emptyText="No sources in this time range."
        />

        <LeaderboardCard
          title="Skip hall of shame"
          rows={leaderboard()?.skip_shame ?? []}
          loading={isLoading()}
          sort={sort()}
          mode="skips"
          avatar="square"
          emptyText="Zero skips. Suspiciously disciplined."
          onMergeTrack={setMergeSource}
          onHideTrack={(id, label) => {
            void hideTrackWithUndo(id, label);
          }}
        />

        <RecentActivityCard
          rows={leaderboard()?.recent_plays ?? []}
          loading={isLoading()}
        />
      </main>

      <footer class="mt-6 text-center text-[0.76rem] text-muted-foreground">
        <span>{notice()}</span>
      </footer>

      <ManageModal
        open={manageOpen()}
        tab={manageTab()}
        availableSources={leaderboard()?.available_sources ?? []}
        libraryVersion={libraryVersion()}
        onTabChange={setManageTab}
        onClose={() => setManageOpen(false)}
        onLibraryChanged={refreshLeaderboard}
        onNotify={(msg) => showToast(msg)}
      />

      <MergeModal
        source={mergeSource()}
        onClose={() => setMergeSource(null)}
        onMerged={async (srcTitle, targetTitle) => {
          await refreshLeaderboard();
          showToast(`Merged "${srcTitle}" into "${targetTitle}"`);
        }}
        onNotify={(msg) => showToast(msg)}
      />

      <Toast toast={toast()} onDismiss={() => setToast(null)} />
    </div>
  );
}
