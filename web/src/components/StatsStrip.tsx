import { For, Show } from "solid-js";

import { Skeleton } from "~/components/ui/skeleton";
import { formatDurationCompact } from "~/lib/format";
import type { AnalyticsSummary } from "~/lib/types";

export interface StatsStripProps {
  data: AnalyticsSummary | null;
  loading: boolean;
}

interface StatItem {
  label: string;
  value: string;
}

export function StatsStrip(props: StatsStripProps) {
  const items = (): StatItem[] => [
    { label: "Plays", value: String(props.data?.total_plays ?? 0) },
    {
      label: "Listening time",
      value: formatDurationCompact(props.data?.total_listened_ms ?? 0),
    },
    { label: "Unique tracks", value: String(props.data?.unique_tracks ?? 0) },
    { label: "Skips", value: String(props.data?.total_skips ?? 0) },
  ];

  return (
    <section
      aria-label="Summary metrics"
      class="mb-[18px] grid grid-cols-2 gap-2.5 md:grid-cols-4"
    >
      <For each={items()}>
        {(item) => (
          <div class="flex flex-col gap-0.5 rounded-[20px] border border-border bg-secondary px-4 py-3">
            <span class="text-[0.74rem] text-muted-foreground">
              {item.label}
            </span>
            <Show
              when={!(props.loading && !props.data)}
              fallback={<Skeleton class="mt-0.5 h-6 w-14 rounded-full" />}
            >
              <span class="text-[1.25rem] font-semibold tracking-[-0.02em] tabular-nums">
                {item.value}
              </span>
            </Show>
          </div>
        )}
      </For>
    </section>
  );
}
