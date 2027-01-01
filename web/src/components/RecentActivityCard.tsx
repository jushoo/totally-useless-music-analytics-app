import { For, Show } from "solid-js";

import { Badge } from "~/components/ui/badge";
import { Card } from "~/components/ui/card";
import { Skeleton } from "~/components/ui/skeleton";
import { formatDuration, formatRelative, prettySource } from "~/lib/format";
import type { RecentPlayRow } from "~/lib/types";
import { cn } from "~/lib/utils";

export interface RecentActivityCardProps {
  rows: RecentPlayRow[];
  loading: boolean;
}

export function RecentActivityCard(props: RecentActivityCardProps) {
  return (
    <Card class="gap-0 rounded-3xl border border-border bg-card px-[22px] py-5 ring-0 md:col-span-2">
      <div class="mb-3.5 flex items-baseline justify-between gap-3">
        <h2 class="m-0 text-[0.95rem] font-semibold tracking-[-0.01em]">
          Recent activity
        </h2>
        <Show when={props.rows.length > 0}>
          <span class="text-[0.76rem] text-muted-foreground tabular-nums">
            {props.rows.length} latest
          </span>
        </Show>
      </div>

      <Show
        when={!(props.loading && props.rows.length === 0)}
        fallback={
          <div class="flex flex-col gap-2">
            <Skeleton class="h-10 w-full rounded-[14px]" />
            <Skeleton class="h-10 w-full rounded-[14px]" />
            <Skeleton class="h-10 w-full rounded-[14px]" />
          </div>
        }
      >
        <Show
          when={props.rows.length > 0}
          fallback={
            <div class="rounded-2xl bg-secondary px-3 py-[22px] text-center text-[0.84rem] text-muted-foreground">
              Nothing logged in this range yet.
            </div>
          }
        >
          <ol class="m-0 flex list-none flex-col gap-1.5 p-0">
            <For each={props.rows} keyed={(row) => row.event_id}>
              {(row) => (
                <li class="grid grid-cols-[70px_minmax(0,1fr)_auto] items-center gap-3 rounded-[14px] px-2.5 py-2 transition-colors duration-150 hover:bg-secondary md:grid-cols-[74px_minmax(0,1fr)_auto_auto]">
                  <Badge
                    variant={
                      row().outcome === "played" ? "default" : "secondary"
                    }
                    class={cn(
                      "h-auto w-full justify-center rounded-full px-2.5 py-1 text-[0.74rem] font-medium capitalize",
                      row().outcome !== "played" && "text-muted-foreground",
                    )}
                  >
                    {row().outcome}
                  </Badge>

                  <div class="min-w-0 truncate text-[0.86rem]">
                    <span>{row().title}</span>
                    <Show when={row().artist}>
                      {(artist) => (
                        <span class="text-muted-foreground">
                          {` · ${artist()}`}
                        </span>
                      )}
                    </Show>
                  </div>

                  <span class="hidden whitespace-nowrap text-[0.76rem] text-muted-foreground tabular-nums md:inline">
                    {prettySource(row().source_app)}
                  </span>

                  <span class="whitespace-nowrap text-[0.76rem] text-muted-foreground tabular-nums">
                    {`${formatDuration(row().listened_ms)} · ${formatRelative(row().ended_at_unix)}`}
                  </span>
                </li>
              )}
            </For>
          </ol>
        </Show>
      </Show>
    </Card>
  );
}
