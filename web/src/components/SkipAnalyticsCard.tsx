import { createMemo, createSignal, For, Show } from "solid-js";

import { Button } from "~/components/ui/button";
import { Card } from "~/components/ui/card";
import { Skeleton } from "~/components/ui/skeleton";
import {
  formatBpsPctExact,
  formatDuration,
  initials,
  isValidArtHash,
} from "~/lib/format";
import type { MergeSourceTrack, RankByKey, SkipStats } from "~/lib/types";
import { cn } from "~/lib/utils";

export interface SkipAnalyticsCardProps {
  data: SkipStats | null;
  loading: boolean;
  sort: RankByKey;
  onMergeTrack?: (track: MergeSourceTrack) => void;
  onHideTrack?: (trackId: number, label: string) => void;
}

type SkipTab = "shame" | "bangers";

const segBtnClass = (active: boolean) =>
  cn(
    "cursor-pointer rounded-full border-none px-2.5 py-1 text-[0.73rem] font-medium outline-none transition-colors duration-150 focus-visible:ring-2 focus-visible:ring-ring/50",
    active
      ? "bg-foreground text-background"
      : "bg-transparent text-muted-foreground hover:text-foreground",
  );

function Thumb(props: { artHash: string | null; label: string }) {
  const [failedHash, setFailedHash] = createSignal<string | null>(null);
  return (
    <div class="grid size-9 shrink-0 place-items-center overflow-hidden rounded-[14px] border border-border bg-secondary text-[0.74rem] font-semibold text-muted-foreground">
      <Show
        when={isValidArtHash(props.artHash) && failedHash() !== props.artHash}
        fallback={<span>{initials(props.label)}</span>}
      >
        <img
          src={`/art/${props.artHash}`}
          alt=""
          loading="lazy"
          class="block size-full object-cover"
          onError={() => setFailedHash(props.artHash)}
        />
      </Show>
    </div>
  );
}

export function SkipAnalyticsCard(props: SkipAnalyticsCardProps) {
  const [tab, setTab] = createSignal<SkipTab>("shame");

  const maxShameSkips = createMemo(() =>
    Math.max(
      1,
      ...(props.data?.hall_of_shame ?? []).map((row) => row.skip_count || 0),
    ),
  );

  const maxBangerVal = createMemo(() =>
    Math.max(
      1,
      ...(props.data?.certified_bangers ?? []).map((row) =>
        props.sort === "duration" ? row.total_listened_ms : row.play_count,
      ),
    ),
  );

  const summaryLine = () => {
    const d = props.data;
    if (!d || d.total_plays + d.total_skips + d.total_partials === 0) {
      return "No playback outcomes in this range yet.";
    }
    const skipPct = formatBpsPctExact(d.overall_skip_rate_bps);
    if (d.total_skips === 0) {
      return "0% skip rate · Perfect patience";
    }
    return `${skipPct} skip rate · avg ${formatDuration(d.avg_skip_ms)} before skip`;
  };

  const showSkeleton = () => props.loading && !props.data;

  return (
    <Card class="gap-0 rounded-3xl border border-border bg-card px-[22px] py-5 ring-0">
      <div class="mb-2 flex flex-wrap items-center justify-between gap-2">
        <h2 class="m-0 text-[0.95rem] font-semibold tracking-[-0.01em]">
          Skips vs. bangers
        </h2>

        <div
          role="group"
          aria-label="Skip analytics view"
          class="inline-flex items-center gap-0.5 rounded-full border border-border bg-secondary p-[3px]"
        >
          <button
            type="button"
            aria-pressed={tab() === "shame" ? "true" : "false"}
            class={segBtnClass(tab() === "shame")}
            onClick={() => setTab("shame")}
          >
            Hall of Shame
          </button>
          <button
            type="button"
            aria-pressed={tab() === "bangers" ? "true" : "false"}
            class={segBtnClass(tab() === "bangers")}
            onClick={() => setTab("bangers")}
          >
            Zero-Skip
          </button>
        </div>
      </div>

      <p class="m-0 mb-3 text-[0.75rem] text-muted-foreground tabular-nums">
        {summaryLine()}
      </p>

      <Show
        when={!showSkeleton()}
        fallback={
          <div class="flex flex-col gap-2">
            <Skeleton class="h-12 w-full rounded-2xl" />
            <Skeleton class="h-12 w-full rounded-2xl" />
            <Skeleton class="h-12 w-full rounded-2xl" />
          </div>
        }
      >
        <Show
          when={tab() === "shame"}
          fallback={
            <Show
              when={(props.data?.certified_bangers ?? []).length > 0}
              fallback={
                <div class="rounded-2xl bg-secondary px-3 py-[22px] text-center text-[0.84rem] text-muted-foreground">
                  {`Play a track ${props.data?.min_banger_plays ?? 3}+ times with zero skips to certify a banger.`}
                </div>
              }
            >
              <ol class="m-0 flex list-none flex-col gap-1.5 p-0">
                <For
                  each={props.data?.certified_bangers ?? []}
                  keyed={(row) => row.track_id}
                >
                  {(row, index) => {
                    const metricVal = () =>
                      props.sort === "duration"
                        ? row().total_listened_ms
                        : row().play_count;
                    const pct = () =>
                      Math.max(4, (metricVal() / maxBangerVal()) * 100);
                    const badgeText = () =>
                      props.sort === "duration"
                        ? formatDuration(row().total_listened_ms)
                        : `${row().play_count} ${row().play_count === 1 ? "play" : "plays"}`;

                    return (
                      <li class="group/row grid grid-cols-[22px_auto_minmax(0,1fr)_auto] items-center gap-2.5 rounded-2xl px-2.5 py-2 transition-colors duration-150 hover:bg-secondary">
                        <span class="text-center text-[0.75rem] text-muted-foreground tabular-nums">
                          {String(index() + 1).padStart(2, "0")}
                        </span>
                        <Thumb artHash={row().art_hash} label={row().title} />
                        <div class="flex min-w-0 flex-col gap-1">
                          <div class="truncate text-[0.88rem] font-medium">
                            {row().title}
                          </div>
                          <div class="truncate text-[0.75rem] text-muted-foreground">
                            {`${row().artist || "Unknown artist"} · 0 skips`}
                          </div>
                          <div class="h-[3px] w-full overflow-hidden rounded-full bg-[var(--bar-bg)]">
                            <div
                              class="h-full rounded-full bg-[var(--bar-fill)]"
                              style={{ width: `${pct().toFixed(1)}%` }}
                            />
                          </div>
                        </div>

                        <div class="flex shrink-0 items-center gap-1.5">
                          <div class="flex items-center gap-1 opacity-100 transition-opacity duration-150 md:opacity-0 md:group-hover/row:opacity-100 md:group-focus-within/row:opacity-100">
                            <Show when={props.onMergeTrack}>
                              {(onMerge) => (
                                <Button
                                  type="button"
                                  variant="outline"
                                  size="xs"
                                  class="h-6 rounded-full bg-card px-2 text-[0.7rem] font-medium text-muted-foreground hover:bg-background hover:text-foreground"
                                  aria-label={`Merge ${row().title} into another track`}
                                  onClick={() =>
                                    onMerge()({
                                      id: row().track_id,
                                      title: row().title,
                                      artist: row().artist || "",
                                    })
                                  }
                                >
                                  Merge
                                </Button>
                              )}
                            </Show>
                            <Show when={props.onHideTrack}>
                              {(onHide) => (
                                <Button
                                  type="button"
                                  variant="outline"
                                  size="xs"
                                  class="h-6 rounded-full bg-card px-2 text-[0.7rem] font-medium text-muted-foreground hover:bg-background hover:text-foreground"
                                  aria-label={`Hide ${row().title} from leaderboards`}
                                  onClick={() =>
                                    onHide()(row().track_id, row().title)
                                  }
                                >
                                  Hide
                                </Button>
                              )}
                            </Show>
                          </div>

                          <span class="whitespace-nowrap rounded-full bg-secondary px-2.5 py-1 text-[0.78rem] font-medium text-foreground tabular-nums">
                            {badgeText()}
                          </span>
                        </div>
                      </li>
                    );
                  }}
                </For>
              </ol>
            </Show>
          }
        >
          <Show
            when={(props.data?.hall_of_shame ?? []).length > 0}
            fallback={
              <div class="rounded-2xl bg-secondary px-3 py-[22px] text-center text-[0.84rem] text-muted-foreground">
                Zero skips. Suspiciously disciplined.
              </div>
            }
          >
            <ol class="m-0 flex list-none flex-col gap-1.5 p-0">
              <For
                each={props.data?.hall_of_shame ?? []}
                keyed={(row) => row.track_id}
              >
                {(row, index) => {
                  const pct = () =>
                    Math.max(4, (row().skip_count / maxShameSkips()) * 100);

                  return (
                    <li class="group/row grid grid-cols-[22px_auto_minmax(0,1fr)_auto] items-center gap-2.5 rounded-2xl px-2.5 py-2 transition-colors duration-150 hover:bg-secondary">
                      <span class="text-center text-[0.75rem] text-muted-foreground tabular-nums">
                        {String(index() + 1).padStart(2, "0")}
                      </span>
                      <Thumb artHash={row().art_hash} label={row().title} />
                      <div class="flex min-w-0 flex-col gap-1">
                        <div class="truncate text-[0.88rem] font-medium">
                          {row().title}
                        </div>
                        <div class="truncate text-[0.75rem] text-muted-foreground tabular-nums">
                          {`${row().artist || "Unknown artist"} · avg ${formatDuration(row().avg_skip_ms)}`}
                        </div>
                        <div class="h-[3px] w-full overflow-hidden rounded-full bg-[var(--bar-bg)]">
                          <div
                            class="h-full rounded-full bg-[var(--bar-fill)]"
                            style={{ width: `${pct().toFixed(1)}%` }}
                          />
                        </div>
                      </div>

                      <div class="flex shrink-0 items-center gap-1.5">
                        <div class="flex items-center gap-1 opacity-100 transition-opacity duration-150 md:opacity-0 md:group-hover/row:opacity-100 md:group-focus-within/row:opacity-100">
                          <Show when={props.onMergeTrack}>
                            {(onMerge) => (
                              <Button
                                type="button"
                                variant="outline"
                                size="xs"
                                class="h-6 rounded-full bg-card px-2 text-[0.7rem] font-medium text-muted-foreground hover:bg-background hover:text-foreground"
                                aria-label={`Merge ${row().title} into another track`}
                                onClick={() =>
                                  onMerge()({
                                    id: row().track_id,
                                    title: row().title,
                                    artist: row().artist || "",
                                  })
                                }
                              >
                                Merge
                              </Button>
                            )}
                          </Show>
                          <Show when={props.onHideTrack}>
                            {(onHide) => (
                              <Button
                                type="button"
                                variant="outline"
                                size="xs"
                                class="h-6 rounded-full bg-card px-2 text-[0.7rem] font-medium text-muted-foreground hover:bg-background hover:text-foreground"
                                aria-label={`Hide ${row().title} from leaderboards`}
                                onClick={() =>
                                  onHide()(row().track_id, row().title)
                                }
                              >
                                Hide
                              </Button>
                            )}
                          </Show>
                        </div>

                        <span class="whitespace-nowrap rounded-full bg-secondary px-2.5 py-1 text-[0.76rem] font-medium text-foreground tabular-nums">
                          {`${row().skip_count} · ${formatBpsPctExact(row().skip_rate_bps)}`}
                        </span>
                      </div>
                    </li>
                  );
                }}
              </For>
            </ol>
          </Show>
        </Show>
      </Show>
    </Card>
  );
}
