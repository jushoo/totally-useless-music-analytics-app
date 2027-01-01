import { For, Show } from "solid-js";

import { Button } from "~/components/ui/button";
import { prettySource } from "~/lib/format";
import type { RankByKey, TimeRangeKey } from "~/lib/types";
import { cn } from "~/lib/utils";

export interface FilterBarProps {
  range: TimeRangeKey;
  onRangeChange: (next: TimeRangeKey) => void;
  sort: RankByKey;
  onSortChange: (next: RankByKey) => void;
  source: string;
  onSourceChange: (next: string) => void;
  availableSources: string[];
}

const RANGE_OPTIONS: { value: TimeRangeKey; label: string }[] = [
  { value: "today", label: "Today" },
  { value: "7d", label: "7D" },
  { value: "30d", label: "30D" },
  { value: "all", label: "All" },
];

const SORT_OPTIONS: { value: RankByKey; label: string }[] = [
  { value: "plays", label: "Plays" },
  { value: "duration", label: "Time" },
];

const segBtnClass = (active: boolean) =>
  cn(
    "cursor-pointer rounded-full border-none px-[13px] py-1.5 text-[0.8rem] font-medium outline-none transition-colors duration-150 focus-visible:ring-2 focus-visible:ring-ring/50",
    active
      ? "bg-foreground text-background"
      : "bg-transparent text-muted-foreground hover:text-foreground",
  );

export function FilterBar(props: FilterBarProps) {
  return (
    <section
      aria-label="Filters"
      class="mb-[18px] flex flex-wrap items-center justify-between gap-2.5"
    >
      <div
        role="group"
        aria-label="Time range"
        class="inline-flex items-center gap-0.5 rounded-full border border-border bg-secondary p-[3px]"
      >
        <For each={RANGE_OPTIONS}>
          {(opt) => (
            <button
              type="button"
              aria-pressed={props.range === opt.value ? "true" : "false"}
              class={segBtnClass(props.range === opt.value)}
              onClick={() => props.onRangeChange(opt.value)}
            >
              {opt.label}
            </button>
          )}
        </For>
      </div>

      <div class="flex flex-wrap items-center gap-2">
        <Show when={props.availableSources.length > 1}>
          <div
            role="group"
            aria-label="Source filter"
            class="inline-flex flex-wrap gap-1.5"
          >
            <Button
              type="button"
              variant={props.source === "all" ? "default" : "outline"}
              size="sm"
              aria-pressed={props.source === "all" ? "true" : "false"}
              class={cn(
                "h-auto rounded-full px-3 py-1.5 text-[0.76rem] font-medium",
                props.source !== "all" &&
                  "bg-card text-muted-foreground hover:bg-secondary hover:text-foreground",
              )}
              onClick={() => props.onSourceChange("all")}
            >
              All
            </Button>
            <For each={props.availableSources} keyed={(src) => src}>
              {(src) => (
                <Button
                  type="button"
                  variant={props.source === src() ? "default" : "outline"}
                  size="sm"
                  aria-pressed={props.source === src() ? "true" : "false"}
                  class={cn(
                    "h-auto rounded-full px-3 py-1.5 text-[0.76rem] font-medium",
                    props.source !== src() &&
                      "bg-card text-muted-foreground hover:bg-secondary hover:text-foreground",
                  )}
                  onClick={() => props.onSourceChange(src())}
                >
                  {prettySource(src())}
                </Button>
              )}
            </For>
          </div>
        </Show>

        <div
          role="group"
          aria-label="Sort by"
          class="inline-flex items-center gap-0.5 rounded-full border border-border bg-secondary p-[3px]"
        >
          <For each={SORT_OPTIONS}>
            {(opt) => (
              <button
                type="button"
                aria-pressed={props.sort === opt.value ? "true" : "false"}
                class={segBtnClass(props.sort === opt.value)}
                onClick={() => props.onSortChange(opt.value)}
              >
                {opt.label}
              </button>
            )}
          </For>
        </div>
      </div>
    </section>
  );
}
