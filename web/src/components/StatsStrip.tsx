import { Show } from "solid-js";

import { Skeleton } from "~/components/ui/skeleton";
import { formatDurationCompact } from "~/lib/format";
import type { AnalyticsSummary } from "~/lib/types";

export interface StatsStripProps {
  data: AnalyticsSummary | null;
  loading: boolean;
}

function StatTile(props: { label: string; value: string; loading: boolean }) {
  return (
    <div class="flex flex-col gap-0.5 rounded-[20px] border border-border bg-secondary px-4 py-3">
      <span class="text-[0.74rem] text-muted-foreground">{props.label}</span>
      <Show
        when={!props.loading}
        fallback={<Skeleton class="mt-0.5 h-6 w-14 rounded-full" />}
      >
        <span class="text-[1.25rem] font-semibold tracking-[-0.02em] tabular-nums">
          {props.value}
        </span>
      </Show>
    </div>
  );
}

export function StatsStrip(props: StatsStripProps) {
  const showSkeleton = () => props.loading && !props.data;

  return (
    <section
      aria-label="Summary metrics"
      class="mb-[18px] grid grid-cols-2 gap-2.5 md:grid-cols-4"
    >
      <StatTile
        label="Plays"
        value={String(props.data?.total_plays ?? 0)}
        loading={showSkeleton()}
      />
      <StatTile
        label="Listening time"
        value={formatDurationCompact(props.data?.total_listened_ms ?? 0)}
        loading={showSkeleton()}
      />
      <StatTile
        label="Unique tracks"
        value={String(props.data?.unique_tracks ?? 0)}
        loading={showSkeleton()}
      />
      <StatTile
        label="Skips"
        value={String(props.data?.total_skips ?? 0)}
        loading={showSkeleton()}
      />
    </section>
  );
}
