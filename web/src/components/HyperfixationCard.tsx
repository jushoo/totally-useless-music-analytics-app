import { createMemo, createSignal, For, Show } from "solid-js";

import { Button } from "~/components/ui/button";
import { Card } from "~/components/ui/card";
import { Skeleton } from "~/components/ui/skeleton";
import {
  formatDuration,
  formatMultiplierX10,
  formatRelative,
  initials,
  isValidArtHash,
} from "~/lib/format";
import type { LoopStats, MergeSourceTrack } from "~/lib/types";
import { cn } from "~/lib/utils";

export interface HyperfixationCardProps {
  data: LoopStats | null;
  loading: boolean;
  onMergeTrack?: (track: MergeSourceTrack) => void;
  onHideTrack?: (trackId: number, label: string) => void;
}

type LoopTab = "spikes" | "loops";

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

export function HyperfixationCard(props: HyperfixationCardProps) {
  const [tab, setTab] = createSignal<LoopTab>("spikes");

  const maxSpikePlays = createMemo(() =>
    Math.max(
      1,
      ...(props.data?.hyperfixations ?? []).map((row) => row.recent_plays || 0),
    ),
  );

  const maxStreak = createMemo(() =>
    Math.max(
      1,
      ...(props.data?.loop_streaks ?? []).map((row) => row.streak_count || 0),
    ),
  );

  const subtitle = () => {
    const days = props.data?.baseline_days_available ?? 0;
    if (tab() === "loops") {
      return "Back-to-back plays with <= 5m gap";
    }
    if (days === 0) {
      return "Building 28-day baseline · showing new obsessions";
    }
    return `Last 7d vs prior ${days}d baseline`;
  };

  const showSkeleton = () => props.loading && !props.data;

  return (
    <Card class="gap-0 rounded-3xl border border-border bg-card px-[22px] py-5 ring-0">
      <div class="mb-2 flex flex-wrap items-center justify-between gap-2">
        <h2 class="m-0 text-[0.95rem] font-semibold tracking-[-0.01em]">
          Hyperfixations
        </h2>

        <div
          role="group"
          aria-label="Hyperfixation view"
          class="inline-flex items-center gap-0.5 rounded-full border border-border bg-secondary p-[3px]"
        >
          <button
            type="button"
            aria-pressed={tab() === "spikes" ? "true" : "false"}
            class={segBtnClass(tab() === "spikes")}
            onClick={() => setTab("spikes")}
          >
            Spikes
          </button>
          <button
            type="button"
            aria-pressed={tab() === "loops" ? "true" : "false"}
            class={segBtnClass(tab() === "loops")}
            onClick={() => setTab("loops")}
          >
            Repeat Loops
          </button>
        </div>
      </div>

      <p class="m-0 mb-3 text-[0.75rem] text-muted-foreground tabular-nums">
        {subtitle()}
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
          when={tab() === "spikes"}
          fallback={
            <Show
              when={(props.data?.loop_streaks ?? []).length > 0}
              fallback={
                <div class="rounded-2xl bg-secondary px-3 py-[22px] text-center text-[0.84rem] text-muted-foreground">
                  No repeat loops detected in this range.
                </div>
              }
            >
              <ol class="m-0 flex list-none flex-col gap-1.5 p-0">
                <For
                  each={props.data?.loop_streaks ?? []}
                  keyed={(row) => `${row.track_id}-${row.started_at_unix}`}
                >
                  {(row, index) => {
                    const pct = () =>
                      Math.max(4, (row().streak_count / maxStreak()) * 100);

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
                            {`${formatDuration(row().total_listened_ms)} · ${formatRelative(row().ended_at_unix)}`}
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
                            {`${row().streak_count}× in a row`}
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
            when={(props.data?.hyperfixations ?? []).length > 0}
            fallback={
              <div class="rounded-2xl bg-secondary px-3 py-[22px] text-center text-[0.84rem] text-muted-foreground">
                No hyperfixations this week. Suspiciously balanced.
              </div>
            }
          >
            <ol class="m-0 flex list-none flex-col gap-1.5 p-0">
              <For
                each={props.data?.hyperfixations ?? []}
                keyed={(row) => row.track_id}
              >
                {(row, index) => {
                  const pct = () =>
                    Math.max(4, (row().recent_plays / maxSpikePlays()) * 100);
                  const badge = () =>
                    row().kind === "spike" && row().multiplier_x10 !== null
                      ? formatMultiplierX10(row().multiplier_x10)
                      : "New";
                  const detail = () => {
                    if (row().kind === "spike") {
                      const baseDays = Math.max(
                        1,
                        props.data?.baseline_days_available || 28,
                      );
                      const weeklyRate = (row().baseline_plays * 7) / baseDays;
                      const weeklyAvg = Number.isInteger(weeklyRate)
                        ? String(weeklyRate)
                        : weeklyRate.toFixed(1);
                      return `${row().recent_plays} plays this week vs ${weeklyAvg}/wk avg`;
                    }
                    return `${row().recent_plays} plays this week · new obsession`;
                  };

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
                          {detail()}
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
                          {badge()}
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
