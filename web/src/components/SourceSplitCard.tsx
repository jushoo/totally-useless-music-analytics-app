import { For, Show } from "solid-js";

import { Card } from "~/components/ui/card";
import { Skeleton } from "~/components/ui/skeleton";
import { formatBpsPct, formatDuration, prettySource } from "~/lib/format";
import type { RankByKey, SourceShareRow, SourceSplitStats } from "~/lib/types";
import { cn } from "~/lib/utils";

export interface SourceSplitCardProps {
  data: SourceSplitStats | null;
  loading: boolean;
  sort: RankByKey;
  activeSource: string;
  onSelectSource: (sourceApp: string) => void;
}

const SEGMENT_CLASSES = [
  "bg-foreground",
  "bg-foreground/65",
  "bg-foreground/40",
  "bg-foreground/25 source-bar-hatch",
  "bg-foreground/55 source-bar-hatch",
] as const;

function shareBpsOf(row: SourceShareRow, sort: RankByKey): number {
  return sort === "duration" ? row.duration_share_bps : row.play_share_bps;
}

function segmentClass(index: number): string {
  return SEGMENT_CLASSES[index % SEGMENT_CLASSES.length];
}

export function SourceSplitCard(props: SourceSplitCardProps) {
  const showSkeleton = () => props.loading && !props.data;
  const sources = () => props.data?.sources ?? [];

  const handleClick = (sourceApp: string) => {
    props.onSelectSource(
      props.activeSource === sourceApp ? "all" : sourceApp,
    );
  };

  return (
    <Card class="gap-3.5 rounded-3xl border border-border bg-card px-[22px] py-5 ring-0 md:col-span-2">
      <div class="flex flex-wrap items-baseline justify-between gap-3">
        <div class="flex items-baseline gap-2.5">
          <h2 class="m-0 text-[0.95rem] font-semibold tracking-[-0.01em]">
            Source split
          </h2>
          <span class="text-[0.76rem] text-muted-foreground">
            {props.sort === "duration" ? "By listening time" : "By plays"}
          </span>
        </div>

        <Show when={sources().length > 0}>
          <span class="text-[0.76rem] text-muted-foreground tabular-nums">
            {`${sources().length} ${sources().length === 1 ? "app" : "apps"}`}
          </span>
        </Show>
      </div>

      <Show
        when={!showSkeleton()}
        fallback={
          <div class="flex flex-col gap-3">
            <Skeleton class="h-3.5 w-full rounded-full" />
            <div class="grid grid-cols-1 gap-2 sm:grid-cols-3">
              <Skeleton class="h-12 w-full rounded-2xl" />
              <Skeleton class="h-12 w-full rounded-2xl" />
              <Skeleton class="h-12 w-full rounded-2xl" />
            </div>
          </div>
        }
      >
        <Show
          when={sources().length > 0}
          fallback={
            <div class="rounded-2xl bg-secondary px-3 py-[22px] text-center text-[0.84rem] text-muted-foreground">
              No sources in this time range.
            </div>
          }
        >
          {/* Stacked monochrome pill bar */}
          <div
            role="img"
            aria-label={sources()
              .map(
                (s) =>
                  `${prettySource(s.source_app)} ${formatBpsPct(shareBpsOf(s, props.sort))}`,
              )
              .join(", ")}
            class="flex h-3.5 w-full overflow-hidden rounded-full border border-border bg-secondary"
          >
            <For each={sources()} keyed={(s) => s.source_app}>
              {(row, index) => {
                const bps = () => shareBpsOf(row(), props.sort);
                const pct = () => bps() / 100;
                const isSelected = () =>
                  props.activeSource === row().source_app;

                return (
                  <Show when={bps() > 0}>
                    <div
                      title={`${prettySource(row().source_app)} · ${formatBpsPct(bps())}`}
                      class={cn(
                        "h-full transition-opacity duration-150",
                        segmentClass(index()),
                        props.activeSource !== "all" &&
                          !isSelected() &&
                          "opacity-30",
                        index() > 0 && "border-l border-background/60",
                      )}
                      style={{ width: `${pct().toFixed(2)}%` }}
                    />
                  </Show>
                );
              }}
            </For>
          </div>

          {/* Interactive breakdown grid */}
          <div class="grid grid-cols-1 gap-2 sm:grid-cols-2 md:grid-cols-3">
            <For each={sources()} keyed={(s) => s.source_app}>
              {(row, index) => {
                const bps = () => shareBpsOf(row(), props.sort);
                const isSelected = () =>
                  props.activeSource === row().source_app;

                return (
                  <button
                    type="button"
                    aria-pressed={isSelected() ? "true" : "false"}
                    title={
                      isSelected()
                        ? `Clear ${prettySource(row().source_app)} filter`
                        : `Filter dashboard by ${prettySource(row().source_app)}`
                    }
                    class={cn(
                      "flex cursor-pointer items-center justify-between gap-2.5 rounded-2xl border px-3 py-2.5 text-left transition-colors duration-150 outline-none focus-visible:ring-2 focus-visible:ring-ring/50",
                      isSelected()
                        ? "border-foreground bg-secondary ring-1 ring-foreground"
                        : "border-border bg-secondary/40 hover:bg-secondary",
                    )}
                    onClick={() => handleClick(row().source_app)}
                  >
                    <div class="flex min-w-0 items-center gap-2.5">
                      <span
                        aria-hidden="true"
                        class={cn(
                          "size-3 shrink-0 rounded-full border border-border",
                          segmentClass(index()),
                        )}
                      />
                      <div class="min-w-0">
                        <div class="truncate text-[0.86rem] font-medium text-foreground">
                          {prettySource(row().source_app)}
                        </div>
                        <div class="truncate text-[0.73rem] text-muted-foreground tabular-nums">
                          {`${row().play_count} ${row().play_count === 1 ? "play" : "plays"} · ${formatDuration(row().total_listened_ms)}`}
                        </div>
                      </div>
                    </div>

                    <span class="shrink-0 rounded-full bg-card px-2.5 py-0.5 text-[0.78rem] font-semibold text-foreground tabular-nums">
                      {formatBpsPct(bps())}
                    </span>
                  </button>
                );
              }}
            </For>
          </div>
        </Show>
      </Show>
    </Card>
  );
}
