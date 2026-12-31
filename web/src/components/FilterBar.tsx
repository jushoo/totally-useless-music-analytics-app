import { For, Show } from "solid-js";

import { Button } from "~/components/ui/button";
import { Tabs, TabsList, TabsTrigger } from "~/components/ui/tabs";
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

const segTriggerClass =
  "h-auto rounded-full border-none px-[13px] py-1.5 text-[0.8rem] font-medium text-muted-foreground shadow-none hover:text-foreground data-[selected]:bg-foreground data-[selected]:text-background data-[selected]:shadow-none dark:data-[selected]:bg-foreground dark:data-[selected]:text-background after:hidden";

export function FilterBar(props: FilterBarProps) {
  return (
    <section
      aria-label="Filters"
      class="mb-[18px] flex flex-wrap items-center justify-between gap-2.5"
    >
      <Tabs
        value={props.range}
        onValueChange={(value) => {
          if (value) props.onRangeChange(value as TimeRangeKey);
        }}
        class="gap-0"
      >
        <TabsList
          aria-label="Time range"
          class="h-auto gap-0.5 rounded-full border border-border bg-secondary p-[3px]"
        >
          <For each={RANGE_OPTIONS}>
            {(opt) => (
              <TabsTrigger value={opt.value} class={segTriggerClass}>
                {opt.label}
              </TabsTrigger>
            )}
          </For>
        </TabsList>
      </Tabs>

      <div class="flex flex-wrap items-center gap-2">
        <Show when={props.availableSources.length > 1}>
          <div role="group" aria-label="Source filter" class="inline-flex flex-wrap gap-1.5">
            <Button
              type="button"
              variant={props.source === "all" ? "default" : "outline"}
              size="sm"
              class={cn(
                "h-auto rounded-full px-3 py-1.5 text-[0.76rem] font-medium",
                props.source !== "all" &&
                  "bg-card text-muted-foreground hover:bg-secondary hover:text-foreground",
              )}
              onClick={() => props.onSourceChange("all")}
            >
              All
            </Button>
            <For each={props.availableSources}>
              {(src) => (
                <Button
                  type="button"
                  variant={props.source === src ? "default" : "outline"}
                  size="sm"
                  class={cn(
                    "h-auto rounded-full px-3 py-1.5 text-[0.76rem] font-medium",
                    props.source !== src &&
                      "bg-card text-muted-foreground hover:bg-secondary hover:text-foreground",
                  )}
                  onClick={() => props.onSourceChange(src)}
                >
                  {prettySource(src)}
                </Button>
              )}
            </For>
          </div>
        </Show>

        <Tabs
          value={props.sort}
          onValueChange={(value) => {
            if (value) props.onSortChange(value as RankByKey);
          }}
          class="gap-0"
        >
          <TabsList
            aria-label="Sort by"
            class="h-auto gap-0.5 rounded-full border border-border bg-secondary p-[3px]"
          >
            <For each={SORT_OPTIONS}>
              {(opt) => (
                <TabsTrigger value={opt.value} class={segTriggerClass}>
                  {opt.label}
                </TabsTrigger>
              )}
            </For>
          </TabsList>
        </Tabs>
      </div>
    </section>
  );
}
