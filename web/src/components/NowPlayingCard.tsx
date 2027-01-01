import { createEffect, createMemo, createSignal, Show } from "solid-js";

import { MusicNoteIcon } from "~/components/icons";
import { Badge } from "~/components/ui/badge";
import { Card } from "~/components/ui/card";
import { Progress } from "~/components/ui/progress";
import { formatClock, isValidArtHash, prettySource } from "~/lib/format";
import type { NowPlayingState } from "~/lib/types";
import { cn } from "~/lib/utils";

export interface NowPlayingCardProps {
  nowPlaying: NowPlayingState | null;
  receivedAtPerfMs: number;
  trackingPaused: boolean;
  tickNowMs: number;
  tickPerfMs: number;
}

export function NowPlayingCard(props: NowPlayingCardProps) {
  const [failedArtHash, setFailedArtHash] = createSignal<string | null>(null);
  const [loadedSrc, setLoadedSrc] = createSignal<string | null>(null);

  createEffect(
    () => props.nowPlaying?.art_hash ?? null,
    (nextHash) => {
      if (nextHash !== failedArtHash()) {
        setFailedArtHash(null);
      }
      if (!nextHash) {
        setLoadedSrc(null);
      }
    },
  );

  const hasTrack = () => Boolean(props.nowPlaying?.title);

  const artSrc = createMemo(() => {
    if (!hasTrack()) return null;
    const hash = props.nowPlaying?.art_hash;
    if (!isValidArtHash(hash) || hash === failedArtHash()) return null;
    return `/art/${hash}`;
  });

  const isPlaying = () => props.nowPlaying?.status === "playing";

  const stateLabel = () => {
    const np = props.nowPlaying;
    if (!np || !np.title) {
      return props.trackingPaused ? "Tracking paused" : "Idle";
    }
    if (np.status === "playing") return "Playing";
    if (np.status === "paused") return "Paused";
    return "Stopped";
  };

  const artistLine = () => {
    const np = props.nowPlaying;
    if (!np || !np.title) {
      return "Play something on Spotify, YouTube, or any media app";
    }
    const artist = np.artist || "Unknown artist";
    return np.album ? `${artist} · ${np.album}` : artist;
  };

  const progress = createMemo(() => {
    const np = props.nowPlaying;
    if (!np || !np.title) {
      return { pct: 0, text: "0:00 / 0:00" };
    }

    let extraMs = 0;
    if (np.status === "playing") {
      if (typeof np.updated_at_unix === "number" && np.updated_at_unix > 0) {
        extraMs = Math.max(0, props.tickNowMs - np.updated_at_unix * 1000);
      } else {
        extraMs = Math.max(0, props.tickPerfMs - props.receivedAtPerfMs);
      }
    }

    const basePos =
      np.position_ms != null ? np.position_ms : np.listened_ms || 0;
    const dur = np.duration_ms || 0;
    const current =
      dur > 0 ? Math.min(dur, basePos + extraMs) : basePos + extraMs;

    if (dur > 0) {
      const pct = Math.min(100, Math.max(0, (current / dur) * 100));
      return {
        pct,
        text: `${formatClock(current)} / ${formatClock(dur)}`,
      };
    }

    return {
      pct: 0,
      text: `${formatClock(current)} / —`,
    };
  });

  return (
    <Card
      aria-label="Now playing"
      class="mb-3.5 flex flex-col items-start gap-5 rounded-3xl border border-border bg-card px-[22px] py-5 ring-0 sm:flex-row sm:items-center"
    >
      <div class="relative grid size-[84px] shrink-0 place-items-center overflow-hidden rounded-[18px] border border-border bg-secondary">
        <Show
          when={artSrc()}
          fallback={
            <div class="grid place-items-center text-muted-foreground">
              <MusicNoteIcon />
            </div>
          }
        >
          {(src) => (
            <>
              <img
                src={src()}
                alt=""
                class={cn(
                  "block size-full object-cover",
                  loadedSrc() !== src() && "opacity-0",
                )}
                onLoad={() => setLoadedSrc(src())}
                onError={() => {
                  setFailedArtHash(props.nowPlaying?.art_hash ?? null);
                  setLoadedSrc(null);
                }}
              />
              <Show when={loadedSrc() !== src()}>
                <div class="pointer-events-none absolute inset-0 grid place-items-center text-muted-foreground">
                  <MusicNoteIcon />
                </div>
              </Show>
            </>
          )}
        </Show>
      </div>

      <div class="min-w-0 w-full flex-1">
        <div class="mb-1 flex items-center justify-between gap-2.5">
          <span class="text-[0.72rem] font-semibold tracking-[0.08em] text-muted-foreground uppercase">
            Now playing
          </span>
          <div class="flex items-center gap-1.5">
            <Show when={hasTrack() && props.nowPlaying?.source_app}>
              {(sourceApp) => (
                <Badge
                  variant="secondary"
                  class="h-auto rounded-full px-2.5 py-1 text-[0.74rem] font-medium text-muted-foreground"
                >
                  {prettySource(sourceApp())}
                </Badge>
              )}
            </Show>
            <Badge
              variant={isPlaying() ? "default" : "secondary"}
              class={cn(
                "h-auto rounded-full px-2.5 py-1 text-[0.74rem] font-medium",
                !isPlaying() && "text-muted-foreground",
              )}
            >
              {stateLabel()}
            </Badge>
          </div>
        </div>

        <div class="truncate text-[1.35rem] font-semibold tracking-[-0.02em]">
          {hasTrack() ? props.nowPlaying!.title : "Nothing playing"}
        </div>
        <div class="mb-3 truncate text-[0.92rem] text-muted-foreground">
          {artistLine()}
        </div>

        <div class="flex items-center gap-3">
          <Progress
            value={progress().pct}
            max={100}
            aria-label="Playback progress"
            class="flex-1 [&_[data-slot=progress-track]]:h-[5px] [&_[data-slot=progress-track]]:bg-[var(--bar-bg)] [&_[data-slot=progress-indicator]]:bg-[var(--bar-fill)] [&_[data-slot=progress-indicator]]:transition-[width] [&_[data-slot=progress-indicator]]:duration-[280ms] [&_[data-slot=progress-indicator]]:ease-linear"
          />
          <span class="whitespace-nowrap text-[0.75rem] text-muted-foreground tabular-nums">
            {progress().text}
          </span>
        </div>
      </div>
    </Card>
  );
}
