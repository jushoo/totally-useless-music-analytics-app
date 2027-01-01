import { createMemo, createSignal, For, Show } from "solid-js";

import { Badge } from "~/components/ui/badge";
import { Card } from "~/components/ui/card";
import { Separator } from "~/components/ui/separator";
import { Skeleton } from "~/components/ui/skeleton";
import { formatDuration, formatHour24, formatHourShort } from "~/lib/format";
import type { DailyActivityBucket, HeatmapStats, HourlyBucket } from "~/lib/types";
import { cn } from "~/lib/utils";

export interface ListeningRhythmCardProps {
  data: HeatmapStats | null;
  loading: boolean;
}

interface GridCell {
  date: string;
  weekday: number;
  weekIndex: number;
  inWindow: boolean;
  bucket: DailyActivityBucket | null;
}

interface MonthLabel {
  label: string;
  weekIndex: number;
}

const MONTH_NAMES = [
  "Jan",
  "Feb",
  "Mar",
  "Apr",
  "May",
  "Jun",
  "Jul",
  "Aug",
  "Sep",
  "Oct",
  "Nov",
  "Dec",
];

const WEEKDAY_LABELS: { row: number; label: string }[] = [
  { row: 1, label: "Mon" },
  { row: 3, label: "Wed" },
  { row: 5, label: "Fri" },
];

const INTENSITY_CLASSES = [
  "bg-secondary ring-1 ring-inset ring-border/45",
  "bg-foreground/20",
  "bg-foreground/45",
  "bg-foreground/70",
  "bg-foreground",
] as const;

function parseYmdUtc(ymd: string): Date | null {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(ymd);
  if (!m) return null;
  const y = Number(m[1]);
  const mo = Number(m[2]);
  const d = Number(m[3]);
  if (!Number.isInteger(y) || !Number.isInteger(mo) || !Number.isInteger(d)) {
    return null;
  }
  return new Date(Date.UTC(y, mo - 1, d));
}

function formatYmdUtc(dt: Date): string {
  const y = dt.getUTCFullYear();
  const m = String(dt.getUTCMonth() + 1).padStart(2, "0");
  const d = String(dt.getUTCDate()).padStart(2, "0");
  return `${y}-${m}-${d}`;
}

export function ListeningRhythmCard(props: ListeningRhythmCardProps) {
  const [hoveredDay, setHoveredDay] = createSignal<GridCell | null>(null);
  const [hoveredHour, setHoveredHour] = createSignal<HourlyBucket | null>(null);

  const heatmapGrid = createMemo<{
    weeks: number;
    cells: GridCell[];
    months: MonthLabel[];
  }>(() => {
    const stats = props.data;
    if (!stats || !stats.today_date) {
      return { weeks: 0, cells: [], months: [] };
    }
    const endDate = parseYmdUtc(stats.today_date);
    if (!endDate) {
      return { weeks: 0, cells: [], months: [] };
    }
    const daysWindow = Math.max(7, Math.min(365, stats.days_window || 365));
    const bucketMap = new Map<string, DailyActivityBucket>();
    for (const b of stats.daily || []) {
      bucketMap.set(b.date, b);
    }

    const startDate = new Date(endDate.getTime());
    startDate.setUTCDate(startDate.getUTCDate() - (daysWindow - 1));

    // Align grid start back to Sunday (0) so weeks line up vertically.
    const gridStart = new Date(startDate.getTime());
    gridStart.setUTCDate(gridStart.getUTCDate() - gridStart.getUTCDay());

    const totalDays =
      Math.round((endDate.getTime() - gridStart.getTime()) / 86_400_000) + 1;
    const weeks = Math.ceil(totalDays / 7);

    const cells: GridCell[] = [];
    const months: MonthLabel[] = [];
    let lastMonth = -1;

    for (let i = 0; i < totalDays; i++) {
      const cur = new Date(gridStart.getTime());
      cur.setUTCDate(cur.getUTCDate() + i);
      const dateStr = formatYmdUtc(cur);
      const weekIndex = Math.floor(i / 7);
      const weekday = cur.getUTCDay();
      const inWindow = cur.getTime() >= startDate.getTime();
      const bucket = inWindow ? (bucketMap.get(dateStr) ?? null) : null;

      if (inWindow) {
        const month = cur.getUTCMonth();
        if (month !== lastMonth) {
          const prevLabel = months[months.length - 1];
          if (!prevLabel) {
            if (weeks - weekIndex >= 2) {
              months.push({ label: MONTH_NAMES[month], weekIndex });
            }
          } else if (weekIndex - prevLabel.weekIndex < 3) {
            // Avoid overlapping stub month label right at the left edge.
            if (prevLabel.weekIndex === 0 && weeks - weekIndex >= 2) {
              months[months.length - 1] = {
                label: MONTH_NAMES[month],
                weekIndex,
              };
            }
          } else if (weeks - weekIndex >= 2) {
            months.push({ label: MONTH_NAMES[month], weekIndex });
          }
          lastMonth = month;
        }
      }

      cells.push({
        date: dateStr,
        weekday,
        weekIndex,
        inWindow,
        bucket,
      });
    }

    return { weeks, cells, months };
  });

  const maxHourMs = createMemo(() => {
    const hrs = props.data?.hourly ?? [];
    return Math.max(1, ...hrs.map((h) => h.listened_ms || 0));
  });

  const maxHourPlays = createMemo(() => {
    const hrs = props.data?.hourly ?? [];
    return Math.max(1, ...hrs.map((h) => h.play_count || 0));
  });

  const useHourDuration = createMemo(() =>
    (props.data?.hourly ?? []).some((h) => h.listened_ms > 0),
  );

  const dayReadout = () => {
    const cell = hoveredDay();
    if (!cell) {
      const active = props.data?.active_days ?? 0;
      return `${active} active ${active === 1 ? "day" : "days"} in the last ${props.data?.days_window ?? 365} days`;
    }
    const b = cell.bucket;
    if (!b || (b.play_count === 0 && b.listened_ms === 0 && b.skip_count === 0)) {
      return `${cell.date} · No plays recorded`;
    }
    return `${cell.date} · ${b.play_count} ${b.play_count === 1 ? "play" : "plays"} · ${formatDuration(b.listened_ms)}${b.skip_count > 0 ? ` · ${b.skip_count} ${b.skip_count === 1 ? "skip" : "skips"}` : ""}`;
  };

  const hourReadout = () => {
    const hr = hoveredHour();
    if (!hr) {
      const peak = props.data?.peak_hour;
      if (peak === null || peak === undefined) {
        return "No hourly activity in this time range";
      }
      return `Peak hour: ${formatHourShort(peak)} (${formatHour24(peak)}) · ${props.data?.chronotype_label ?? ""}`;
    }
    if (hr.play_count === 0 && hr.listened_ms === 0 && hr.skip_count === 0) {
      return `${formatHour24(hr.hour)} · Quiet hour`;
    }
    return `${formatHourShort(hr.hour)} · ${hr.play_count} ${hr.play_count === 1 ? "play" : "plays"} · ${formatDuration(hr.listened_ms)}`;
  };

  const showSkeleton = () => props.loading && !props.data;

  return (
    <Card class="gap-4 rounded-3xl border border-border bg-card px-[22px] py-5 ring-0 md:col-span-2">
      <div class="flex flex-wrap items-center justify-between gap-2.5">
        <div class="flex items-baseline gap-2.5">
          <h2 class="m-0 text-[0.95rem] font-semibold tracking-[-0.01em]">
            Listening rhythm
          </h2>
          <span class="text-[0.76rem] text-muted-foreground">Local time</span>
        </div>

        <Show when={props.data}>
          {(stats) => (
            <div class="flex flex-wrap items-center gap-1.5">
              <Badge
                variant="secondary"
                class="h-auto rounded-full px-2.5 py-1 text-[0.74rem] font-medium tabular-nums"
              >
                {`Streak: ${stats().current_streak_days}d`}
              </Badge>
              <Badge
                variant="outline"
                class="h-auto rounded-full bg-card px-2.5 py-1 text-[0.74rem] font-medium text-muted-foreground tabular-nums"
              >
                {`Best: ${stats().longest_streak_days}d`}
              </Badge>
              <Badge
                variant="outline"
                class="h-auto rounded-full bg-card px-2.5 py-1 text-[0.74rem] font-medium"
              >
                {stats().peak_hour !== null && stats().peak_hour !== undefined
                  ? `${formatHourShort(stats().peak_hour!)} · ${stats().chronotype_label}`
                  : stats().chronotype_label}
              </Badge>
            </div>
          )}
        </Show>
      </div>

      <Show
        when={!showSkeleton()}
        fallback={
          <div class="flex flex-col gap-3">
            <Skeleton class="h-[112px] w-full rounded-2xl" />
            <Skeleton class="h-[76px] w-full rounded-2xl" />
          </div>
        }
      >
        {/* Daily Activity Heatmap */}
        <div class="flex flex-col gap-2">
          <div class="flex flex-wrap items-center justify-between gap-2 text-[0.75rem] text-muted-foreground">
            <span class="tabular-nums">{dayReadout()}</span>
            <div class="flex items-center gap-1.5" aria-hidden="true">
              <span>Less</span>
              <For each={[0, 1, 2, 3, 4]}>
                {(lvl) => (
                  <span
                    class={cn(
                      "inline-block size-[10px] rounded-[3px]",
                      INTENSITY_CLASSES[lvl],
                    )}
                  />
                )}
              </For>
              <span>More</span>
            </div>
          </div>

          <div
            class="overflow-x-auto pb-1"
            onMouseLeave={() => setHoveredDay(null)}
          >
            <div class="inline-grid grid-cols-[26px_auto] gap-x-2 gap-y-1">
              {/* Month labels row */}
              <div />
              <div
                class="relative h-4"
                style={{
                  width: `${Math.max(1, heatmapGrid().weeks) * 14 - 3}px`,
                }}
              >
                <For each={heatmapGrid().months}>
                  {(m) => (
                    <span
                      class="absolute top-0 text-[0.68rem] leading-none text-muted-foreground"
                      style={{ left: `${m.weekIndex * 14}px` }}
                    >
                      {m.label}
                    </span>
                  )}
                </For>
              </div>

              {/* Weekday labels column */}
              <div class="relative h-[95px]">
                <For each={WEEKDAY_LABELS}>
                  {(w) => (
                    <span
                      class="absolute left-0 text-[0.66rem] leading-[11px] text-muted-foreground"
                      style={{ top: `${w.row * 14}px` }}
                    >
                      {w.label}
                    </span>
                  )}
                </For>
              </div>

              {/* Heatmap cells grid */}
              <div
                role="group"
                aria-label="Daily listening activity heatmap"
                class="grid grid-flow-col grid-rows-7 gap-[3px]"
              >
                <For each={heatmapGrid().cells}>
                  {(cell) => {
                    const rawIntensity = cell.bucket?.intensity ?? 0;
                    const intensity = Number.isFinite(rawIntensity)
                      ? Math.max(0, Math.min(4, Math.trunc(rawIntensity)))
                      : 0;
                    const isLastCell =
                      cell.date === props.data?.today_date;
                    const label = cell.bucket
                      ? `${cell.date}: ${cell.bucket.play_count} plays, ${formatDuration(cell.bucket.listened_ms)}`
                      : `${cell.date}: no plays`;

                    return (
                      <Show
                        when={cell.inWindow}
                        fallback={
                          <span
                            aria-hidden="true"
                            class="size-[11px] rounded-[3px] opacity-0"
                          />
                        }
                      >
                        <button
                          type="button"
                          tabindex={isLastCell ? 0 : -1}
                          aria-label={label}
                          title={label}
                          class={cn(
                            "size-[11px] cursor-pointer rounded-[3px] border-none p-0 outline-none transition-transform duration-100 hover:scale-125 focus-visible:ring-2 focus-visible:ring-ring",
                            INTENSITY_CLASSES[intensity],
                          )}
                          onMouseEnter={() => setHoveredDay(cell)}
                          onFocus={() => setHoveredDay(cell)}
                          onBlur={() => setHoveredDay(null)}
                        />
                      </Show>
                    );
                  }}
                </For>
              </div>
            </div>
          </div>
        </div>

        <Separator />

        {/* 24-Hour Clock Distribution */}
        <div
          class="flex flex-col gap-2"
          onMouseLeave={() => setHoveredHour(null)}
        >
          <div class="flex flex-wrap items-center justify-between gap-2 text-[0.75rem]">
            <span class="font-medium text-foreground">24-hour clock</span>
            <span class="text-muted-foreground tabular-nums">
              {hourReadout()}
            </span>
          </div>

          <div
            role="group"
            aria-label="Hourly listening distribution"
            class="grid h-[74px] grid-cols-24 items-end gap-[3px] rounded-2xl bg-secondary/50 px-2.5 pt-2.5 pb-1.5"
          >
            <For each={props.data?.hourly ?? []}>
              {(bucket) => {
                const value = () =>
                  useHourDuration() ? bucket.listened_ms : bucket.play_count;
                const maxVal = () =>
                  useHourDuration() ? maxHourMs() : maxHourPlays();
                const heightPct = () =>
                  value() > 0 ? Math.max(10, (value() / maxVal()) * 100) : 4;
                const isPeak = () =>
                  props.data?.peak_hour !== null &&
                  props.data?.peak_hour === bucket.hour &&
                  value() > 0;
                const aria = `${formatHourShort(bucket.hour)}: ${bucket.play_count} plays, ${formatDuration(bucket.listened_ms)}`;

                return (
                  <button
                    type="button"
                    aria-label={aria}
                    title={aria}
                    class="group/bar flex h-full cursor-pointer items-end justify-center border-none bg-transparent p-0 outline-none focus-visible:ring-1 focus-visible:ring-ring"
                    onMouseEnter={() => setHoveredHour(bucket)}
                    onFocus={() => setHoveredHour(bucket)}
                    onBlur={() => setHoveredHour(null)}
                  >
                    <span
                      class={cn(
                        "block w-full rounded-t-[4px] rounded-b-[2px] transition-colors duration-150",
                        value() === 0
                          ? "bg-border"
                          : isPeak()
                            ? "bg-foreground"
                            : "bg-foreground/35 group-hover/bar:bg-foreground/75",
                      )}
                      style={{ height: `${heightPct().toFixed(1)}%` }}
                    />
                  </button>
                );
              }}
            </For>
          </div>

          <div class="flex items-center justify-between px-1 text-[0.68rem] text-muted-foreground tabular-nums">
            <span>00</span>
            <span>06</span>
            <span>12</span>
            <span>18</span>
            <span>23</span>
          </div>
        </div>
      </Show>
    </Card>
  );
}
