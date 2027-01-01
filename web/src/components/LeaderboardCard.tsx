import { createMemo, createSignal, For, Show } from "solid-js";

import { Button } from "~/components/ui/button";
import { Card } from "~/components/ui/card";
import { Skeleton } from "~/components/ui/skeleton";
import { formatDuration, initials, isValidArtHash } from "~/lib/format";
import type {
  LeaderboardRow,
  MergeSourceTrack,
  RankByKey,
} from "~/lib/types";
import { cn } from "~/lib/utils";

export interface LeaderboardCardProps {
  title: string;
  rows: LeaderboardRow[];
  loading: boolean;
  sort: RankByKey;
  mode?: "default" | "skips";
  avatar?: "square" | "circle" | null;
  formatLabel?: (raw: string) => string;
  emptyText: string;
  onMergeTrack?: (track: MergeSourceTrack) => void;
  onHideTrack?: (trackId: number, label: string) => void;
}

function RowThumb(props: {
  artHash: string | null;
  label: string;
  circular: boolean;
}) {
  const [failedHash, setFailedHash] = createSignal<string | null>(null);

  return (
    <div
      class={cn(
        "grid size-9 shrink-0 place-items-center overflow-hidden border border-border bg-secondary text-[0.74rem] font-semibold text-muted-foreground",
        props.circular ? "rounded-full" : "rounded-[14px]",
      )}
    >
      <Show
        when={
          isValidArtHash(props.artHash) && failedHash() !== props.artHash
        }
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

export function LeaderboardCard(props: LeaderboardCardProps) {
  const hasActions = () => Boolean(props.onMergeTrack || props.onHideTrack);

  const metricOf = (row: LeaderboardRow): number => {
    if (props.mode === "skips") return row.skip_count || 0;
    return props.sort === "duration"
      ? row.total_listened_ms || 0
      : row.play_count || 0;
  };

  const maxVal = createMemo(() =>
    Math.max(1, ...props.rows.map((row) => metricOf(row))),
  );

  const metricLabel = (row: LeaderboardRow): string => {
    if (props.mode === "skips") {
      const s = row.skip_count || 0;
      return `${s} ${s === 1 ? "skip" : "skips"}`;
    }
    if (props.sort === "duration") {
      return formatDuration(row.total_listened_ms || 0);
    }
    const p = row.play_count || 0;
    return `${p} ${p === 1 ? "play" : "plays"}`;
  };

  return (
    <Card class="gap-0 rounded-3xl border border-border bg-card px-[22px] py-5 ring-0">
      <div class="mb-3.5 flex items-baseline justify-between gap-3">
        <h2 class="m-0 text-[0.95rem] font-semibold tracking-[-0.01em]">
          {props.title}
        </h2>
        <Show when={props.rows.length > 0}>
          <span class="text-[0.76rem] text-muted-foreground tabular-nums">
            {props.rows.length}
          </span>
        </Show>
      </div>

      <Show
        when={!(props.loading && props.rows.length === 0)}
        fallback={
          <div class="flex flex-col gap-2">
            <Skeleton class="h-12 w-full rounded-2xl" />
            <Skeleton class="h-12 w-full rounded-2xl" />
            <Skeleton class="h-12 w-full rounded-2xl" />
          </div>
        }
      >
        <Show
          when={props.rows.length > 0}
          fallback={
            <div class="rounded-2xl bg-secondary px-3 py-[22px] text-center text-[0.84rem] text-muted-foreground">
              {props.emptyText}
            </div>
          }
        >
          <ol class="m-0 flex list-none flex-col gap-1.5 p-0">
            <For each={props.rows} keyed={(row) => row.track_id ?? row.label}>
              {(row, index) => {
                const pct = () =>
                  Math.max(4, (metricOf(row()) / maxVal()) * 100);
                const label = () =>
                  props.formatLabel
                    ? props.formatLabel(row().label)
                    : row().label;
                const showRowActions = () =>
                  hasActions() && row().track_id !== null;

                return (
                  <li
                    class={cn(
                      "group/row grid items-center gap-2.5 rounded-2xl px-2.5 py-2 transition-colors duration-150 hover:bg-secondary",
                      props.avatar
                        ? "grid-cols-[22px_auto_minmax(0,1fr)_auto]"
                        : "grid-cols-[22px_minmax(0,1fr)_auto]",
                    )}
                  >
                    <span class="text-center text-[0.75rem] text-muted-foreground tabular-nums">
                      {String(index() + 1).padStart(2, "0")}
                    </span>

                    <Show when={props.avatar}>
                      <RowThumb
                        artHash={row().art_hash}
                        label={row().label}
                        circular={props.avatar === "circle"}
                      />
                    </Show>

                    <div class="flex min-w-0 flex-col gap-1">
                      <div class="truncate text-[0.88rem] font-medium">
                        {label()}
                      </div>
                      <Show when={row().secondary}>
                        {(sec) => (
                          <div class="truncate text-[0.76rem] text-muted-foreground">
                            {sec()}
                          </div>
                        )}
                      </Show>
                      <div class="h-[3px] w-full overflow-hidden rounded-full bg-[var(--bar-bg)]">
                        <div
                          class="h-full rounded-full bg-[var(--bar-fill)]"
                          style={{ width: `${pct().toFixed(1)}%` }}
                        />
                      </div>
                    </div>

                    <div class="flex shrink-0 items-center gap-1.5">
                      <Show when={showRowActions()}>
                        <div class="flex items-center gap-1 opacity-100 transition-opacity duration-150 md:opacity-0 md:group-hover/row:opacity-100 md:group-focus-within/row:opacity-100">
                          <Show when={props.onMergeTrack}>
                            {(onMerge) => (
                              <Button
                                type="button"
                                variant="outline"
                                size="xs"
                                class="h-6 rounded-full bg-card px-2 text-[0.7rem] font-medium text-muted-foreground hover:bg-background hover:text-foreground"
                                aria-label={`Merge ${row().label} into another track`}
                                title={`Merge "${row().label}" into another track`}
                                onClick={() =>
                                  onMerge()({
                                    id: row().track_id!,
                                    title: row().label,
                                    artist: row().secondary || "",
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
                                aria-label={`Hide ${row().label} from leaderboards`}
                                title={`Hide "${row().label}" from leaderboards`}
                                onClick={() =>
                                  onHide()(row().track_id!, row().label)
                                }
                              >
                                Hide
                              </Button>
                            )}
                          </Show>
                        </div>
                      </Show>

                      <span class="whitespace-nowrap rounded-full bg-secondary px-2.5 py-1 text-[0.8rem] font-medium text-foreground tabular-nums">
                        {metricLabel(row())}
                      </span>
                    </div>
                  </li>
                );
              }}
            </For>
          </ol>
        </Show>
      </Show>
    </Card>
  );
}
