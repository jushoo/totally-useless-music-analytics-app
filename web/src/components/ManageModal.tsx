import { createEffect, createMemo, createSignal, For, Show } from "solid-js";

import { Button } from "~/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
} from "~/components/ui/dialog";
import { Input } from "~/components/ui/input";
import { Separator } from "~/components/ui/separator";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "~/components/ui/tabs";
import {
  deleteSourceRule,
  fetchHealth,
  listIgnoredTracks,
  listMergedTracks,
  listSourceRules,
  setTrackIgnored,
  unmergeTrack,
  upsertSourceRule,
} from "~/lib/api";
import { prettySource } from "~/lib/format";
import type {
  CanonicalTrack,
  ManageTabKey,
  MergedTrackRow,
  SourceRule,
  SourceRuleMode,
} from "~/lib/types";
import { cn } from "~/lib/utils";

export interface ManageModalProps {
  open: boolean;
  tab: ManageTabKey;
  availableSources: string[];
  libraryVersion: number;
  onTabChange: (tab: ManageTabKey) => void;
  onClose: () => void;
  onLibraryChanged: () => Promise<void> | void;
  onNotify: (message: string) => void;
}

const tabTriggerClass =
  "h-auto rounded-full border-none px-3 py-1.5 text-[0.78rem] font-medium text-muted-foreground shadow-none hover:text-foreground data-[selected]:bg-foreground data-[selected]:text-background data-[selected]:shadow-none dark:data-[selected]:bg-foreground dark:data-[selected]:text-background after:hidden";

const modeBtnClass = (active: boolean) =>
  cn(
    "cursor-pointer rounded-full border-none px-3 py-1.5 text-[0.78rem] font-medium outline-none transition-colors duration-150 focus-visible:ring-2 focus-visible:ring-ring/50",
    active
      ? "bg-foreground text-background"
      : "bg-transparent text-muted-foreground hover:text-foreground",
  );

const MODE_OPTIONS: { value: SourceRuleMode; label: string }[] = [
  { value: "track", label: "Track" },
  { value: "filter", label: "Filter" },
  { value: "ignore", label: "Ignore" },
];

function RuleCard(props: {
  sourceApp: string;
  existingRule: SourceRule | null;
  onSaved: () => Promise<void>;
  onNotify: (message: string) => void;
}) {
  const [mode, setMode] = createSignal<SourceRuleMode>("track");
  const [minText, setMinText] = createSignal("");
  const [maxText, setMaxText] = createSignal("");
  const [busy, setBusy] = createSignal(false);

  const ruleKey = createMemo(() => {
    const r = props.existingRule;
    return r
      ? `${r.mode}|${r.min_duration_secs ?? ""}|${r.max_duration_secs ?? ""}`
      : "default";
  });

  createEffect(ruleKey, () => {
    const rule = props.existingRule;
    setMode(rule?.mode ?? "track");
    setMinText(
      rule?.min_duration_secs != null ? String(rule.min_duration_secs) : "",
    );
    setMaxText(
      rule?.max_duration_secs != null ? String(rule.max_duration_secs) : "",
    );
  });

  const handleSave = async () => {
    const payload: SourceRule = {
      source_app: props.sourceApp,
      mode: mode(),
      min_duration_secs: null,
      max_duration_secs: null,
    };

    if (mode() === "filter") {
      if (minText().trim() !== "") {
        const v = Number(minText().trim());
        if (!Number.isInteger(v) || v < 0 || v > 86400) {
          props.onNotify("Min seconds must be an integer between 0 and 86400");
          return;
        }
        payload.min_duration_secs = v;
      }
      if (maxText().trim() !== "") {
        const v = Number(maxText().trim());
        if (!Number.isInteger(v) || v < 1 || v > 86400) {
          props.onNotify("Max seconds must be an integer between 1 and 86400");
          return;
        }
        payload.max_duration_secs = v;
      }
      if (
        payload.min_duration_secs !== null &&
        payload.max_duration_secs !== null &&
        payload.max_duration_secs < payload.min_duration_secs
      ) {
        props.onNotify("Max seconds must be >= min seconds");
        return;
      }
    }

    setBusy(true);
    try {
      await upsertSourceRule(payload);
      props.onNotify(`Saved rule for ${prettySource(props.sourceApp)}`);
      await props.onSaved();
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      props.onNotify(`Save failed: ${msg}`);
    } finally {
      setBusy(false);
    }
  };

  const handleReset = async () => {
    setBusy(true);
    try {
      await deleteSourceRule(props.sourceApp);
      props.onNotify(`Reset rule for ${prettySource(props.sourceApp)}`);
      await props.onSaved();
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      props.onNotify(`Reset failed: ${msg}`);
    } finally {
      setBusy(false);
    }
  };

  return (
    <div class="flex flex-col gap-3 rounded-2xl border border-border bg-secondary/40 p-3.5">
      <div class="flex flex-wrap items-center justify-between gap-2.5">
        <div class="flex min-w-0 flex-col">
          <span class="truncate text-[0.88rem] font-semibold">
            {prettySource(props.sourceApp)}
          </span>
          <span class="truncate text-[0.72rem] text-muted-foreground">
            {props.sourceApp}
          </span>
        </div>

        <div
          role="group"
          aria-label={`Tracking mode for ${prettySource(props.sourceApp)}`}
          class="inline-flex items-center gap-0.5 rounded-full border border-border bg-secondary p-[3px]"
        >
          <For each={MODE_OPTIONS}>
            {(opt) => (
              <button
                type="button"
                aria-pressed={mode() === opt.value ? "true" : "false"}
                class={modeBtnClass(mode() === opt.value)}
                onClick={() => setMode(opt.value)}
              >
                {opt.label}
              </button>
            )}
          </For>
        </div>
      </div>

      <div class="flex flex-wrap items-center justify-between gap-2.5">
        <Show when={mode() === "filter"} fallback={<div />}>
          <div class="flex flex-wrap items-center gap-2 text-[0.76rem] text-muted-foreground">
            <span>Min s</span>
            <Input
              type="number"
              min="0"
              max="86400"
              placeholder="0"
              value={minText()}
              aria-label={`${prettySource(props.sourceApp)} minimum duration in seconds`}
              class="h-8 w-[84px] rounded-full bg-background px-3 text-[0.8rem] tabular-nums"
              onValueChange={(next) => setMinText(next)}
            />
            <span>Max s</span>
            <Input
              type="number"
              min="1"
              max="86400"
              placeholder="900"
              value={maxText()}
              aria-label={`${prettySource(props.sourceApp)} maximum duration in seconds`}
              class="h-8 w-[84px] rounded-full bg-background px-3 text-[0.8rem] tabular-nums"
              onValueChange={(next) => setMaxText(next)}
            />
          </div>
        </Show>

        <div class="flex items-center gap-1.5">
          <Button
            type="button"
            variant="outline"
            size="sm"
            class="h-8 rounded-full bg-card px-3.5 text-[0.78rem] font-medium hover:bg-secondary"
            disabled={busy()}
            onClick={() => {
              void handleSave();
            }}
          >
            Save
          </Button>
          <Show when={props.existingRule}>
            <Button
              type="button"
              variant="outline"
              size="sm"
              class="h-8 rounded-full bg-card px-3.5 text-[0.78rem] font-medium text-muted-foreground hover:bg-secondary hover:text-foreground"
              disabled={busy()}
              onClick={() => {
                void handleReset();
              }}
            >
              Reset
            </Button>
          </Show>
        </div>
      </div>
    </div>
  );
}

export function ManageModal(props: ManageModalProps) {
  const [rulesByApp, setRulesByApp] = createSignal<Map<string, SourceRule>>(
    new Map(),
  );
  const [newRuleApp, setNewRuleApp] = createSignal("");
  const [addingRule, setAddingRule] = createSignal(false);

  const [ignoredTracks, setIgnoredTracks] = createSignal<CanonicalTrack[]>([]);
  const [mergedTracks, setMergedTracks] = createSignal<MergedTrackRow[]>([]);
  const [hygieneBusy, setHygieneBusy] = createSignal(false);

  const [eventsCount, setEventsCount] = createSignal(0);
  const [tracksCount, setTracksCount] = createSignal(0);

  let rulesListEl: HTMLDivElement | undefined;
  let lastLibraryVersion: number | undefined;
  let rulesReqId = 0;
  let hygieneReqId = 0;
  let exportReqId = 0;

  const ruleApps = createMemo(() => {
    const allApps = new Set([
      ...props.availableSources,
      ...rulesByApp().keys(),
    ]);
    return Array.from(allApps).sort((a, b) =>
      a.toLowerCase().localeCompare(b.toLowerCase()),
    );
  });

  const loadRules = async () => {
    const reqId = ++rulesReqId;
    const rules = await listSourceRules();
    if (reqId !== rulesReqId) return;
    const map = new Map<string, SourceRule>();
    for (const r of Array.isArray(rules) ? rules : []) {
      map.set(r.source_app, r);
    }
    setRulesByApp(map);
  };

  const loadHygiene = async () => {
    const reqId = ++hygieneReqId;
    const [ignored, merged] = await Promise.all([
      listIgnoredTracks(),
      listMergedTracks(),
    ]);
    if (reqId !== hygieneReqId) return;
    setIgnoredTracks(Array.isArray(ignored) ? ignored : []);
    setMergedTracks(Array.isArray(merged) ? merged : []);
  };

  const loadExportStats = async () => {
    const reqId = ++exportReqId;
    const data = await fetchHealth();
    if (reqId !== exportReqId) return;
    setEventsCount(data.events_logged || 0);
    setTracksCount(data.tracks_count || 0);
  };

  const refreshActiveTab = (fromSse: boolean) => {
    if (!props.open) return;
    if (props.tab === "sources") {
      if (
        fromSse &&
        rulesListEl &&
        document.activeElement &&
        rulesListEl.contains(document.activeElement)
      ) {
        return;
      }
      loadRules().catch((err) => {
        const msg = err instanceof Error ? err.message : String(err);
        props.onNotify(`Failed to load rules: ${msg}`);
      });
    } else if (props.tab === "hygiene") {
      loadHygiene().catch((err) => {
        const msg = err instanceof Error ? err.message : String(err);
        props.onNotify(`Failed to load tracks: ${msg}`);
      });
    } else if (props.tab === "export") {
      loadExportStats().catch((err) => {
        const msg = err instanceof Error ? err.message : String(err);
        props.onNotify(`Failed to load stats: ${msg}`);
      });
    }
  };

  createEffect(
    () => [props.open, props.tab, props.libraryVersion] as const,
    ([open, _tab, libVer]) => {
      const fromSse =
        lastLibraryVersion !== undefined && libVer !== lastLibraryVersion;
      lastLibraryVersion = libVer;
      if (open) {
        refreshActiveTab(fromSse);
      }
    },
  );

  const handleAddRule = async (ev: SubmitEvent) => {
    ev.preventDefault();
    const app = newRuleApp().trim();
    if (!app) return;
    setAddingRule(true);
    try {
      await upsertSourceRule({
        source_app: app,
        mode: "ignore",
        min_duration_secs: null,
        max_duration_secs: null,
      });
      setNewRuleApp("");
      props.onNotify(`Added rule for ${prettySource(app)}`);
      await loadRules();
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      props.onNotify(`Add rule failed: ${msg}`);
    } finally {
      setAddingRule(false);
    }
  };

  const handleRestore = async (track: CanonicalTrack) => {
    setHygieneBusy(true);
    try {
      await setTrackIgnored(track.id, false);
      props.onNotify(`Restored "${track.title}"`);
      await Promise.all([loadHygiene(), props.onLibraryChanged()]);
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      props.onNotify(`Restore failed: ${msg}`);
    } finally {
      setHygieneBusy(false);
    }
  };

  const handleUnmerge = async (pair: MergedTrackRow) => {
    setHygieneBusy(true);
    try {
      await unmergeTrack(pair.source_id);
      props.onNotify(`Unmerged "${pair.source_title}"`);
      await Promise.all([loadHygiene(), props.onLibraryChanged()]);
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      props.onNotify(`Unmerge failed: ${msg}`);
    } finally {
      setHygieneBusy(false);
    }
  };

  return (
    <Dialog
      open={props.open}
      onOpenChange={(open) => {
        if (!open) props.onClose();
      }}
    >
      <DialogContent class="max-h-[85vh] gap-4 overflow-y-auto rounded-3xl border border-border bg-card p-6 ring-0 sm:max-w-[600px]">
        <DialogHeader>
          <DialogTitle class="text-[1.05rem] font-semibold">
            Manage library
          </DialogTitle>
        </DialogHeader>

        <Tabs
          value={props.tab}
          onValueChange={(val) => {
            if (val) props.onTabChange(val as ManageTabKey);
          }}
          class="gap-4"
        >
          <TabsList
            aria-label="Manage sections"
            class="h-auto w-fit gap-0.5 rounded-full border border-border bg-secondary p-[3px]"
          >
            <TabsTrigger value="sources" class={tabTriggerClass}>
              Sources
            </TabsTrigger>
            <TabsTrigger value="hygiene" class={tabTriggerClass}>
              Hidden &amp; Merged
            </TabsTrigger>
            <TabsTrigger value="export" class={tabTriggerClass}>
              Data &amp; Export
            </TabsTrigger>
          </TabsList>

          <TabsContent value="sources" class="flex flex-col gap-3">
            <p class="m-0 text-[0.82rem] leading-relaxed text-muted-foreground">
              Control how each media app is tracked. Filter mode drops items
              outside optional min/max duration bounds (in seconds).
            </p>

            <div
              ref={(el) => {
                rulesListEl = el;
              }}
              class="flex max-h-[320px] flex-col gap-2.5 overflow-y-auto pr-0.5"
            >
              <Show
                when={ruleApps().length > 0}
                fallback={
                  <div class="rounded-2xl bg-secondary px-3 py-5 text-center text-[0.82rem] text-muted-foreground">
                    No apps seen yet. Add a rule below or play something first.
                  </div>
                }
              >
                <For each={ruleApps()} keyed={(app) => app}>
                  {(app) => (
                    <RuleCard
                      sourceApp={app()}
                      existingRule={rulesByApp().get(app()) ?? null}
                      onSaved={loadRules}
                      onNotify={props.onNotify}
                    />
                  )}
                </For>
              </Show>
            </div>

            <Separator />

            <form
              class="flex items-center gap-2"
              onSubmit={(ev) => {
                void handleAddRule(ev);
              }}
            >
              <Input
                type="text"
                maxlength={256}
                value={newRuleApp()}
                placeholder="Add app ID (e.g. Chrome, vlc.exe)"
                aria-label="App ID"
                class="h-9 flex-1 rounded-full bg-background px-3.5 text-[0.84rem]"
                onValueChange={(next) => setNewRuleApp(next)}
              />
              <Button
                type="submit"
                variant="outline"
                size="sm"
                class="h-9 shrink-0 rounded-full bg-card px-4 text-[0.8rem] font-medium hover:bg-secondary"
                disabled={addingRule()}
              >
                Add rule
              </Button>
            </form>
          </TabsContent>

          <TabsContent value="hygiene" class="flex flex-col gap-4">
            <div class="flex flex-col gap-2">
              <h3 class="m-0 text-[0.82rem] font-semibold tracking-[0.04em] text-muted-foreground uppercase">
                Hidden tracks
              </h3>
              <ul class="m-0 flex max-h-[180px] list-none flex-col gap-1.5 overflow-y-auto p-0">
                <Show
                  when={ignoredTracks().length > 0}
                  fallback={
                    <li class="rounded-2xl bg-secondary px-3 py-4 text-center text-[0.82rem] text-muted-foreground">
                      No hidden tracks.
                    </li>
                  }
                >
                  <For each={ignoredTracks()} keyed={(t) => t.id}>
                    {(track) => (
                      <li class="flex items-center justify-between gap-3 rounded-2xl border border-border bg-secondary/40 px-3 py-2.5">
                        <div class="min-w-0 flex-1">
                          <div class="truncate text-[0.86rem] font-medium">
                            {track().title}
                          </div>
                          <div class="truncate text-[0.75rem] text-muted-foreground">
                            {track().artist || "Unknown artist"}
                          </div>
                        </div>
                        <Button
                          type="button"
                          variant="outline"
                          size="sm"
                          class="h-8 shrink-0 rounded-full bg-card px-3 text-[0.78rem] font-medium hover:bg-secondary"
                          disabled={hygieneBusy()}
                          onClick={() => {
                            void handleRestore(track());
                          }}
                        >
                          Restore
                        </Button>
                      </li>
                    )}
                  </For>
                </Show>
              </ul>
            </div>

            <div class="flex flex-col gap-2">
              <h3 class="m-0 text-[0.82rem] font-semibold tracking-[0.04em] text-muted-foreground uppercase">
                Merged tracks
              </h3>
              <ul class="m-0 flex max-h-[180px] list-none flex-col gap-1.5 overflow-y-auto p-0">
                <Show
                  when={mergedTracks().length > 0}
                  fallback={
                    <li class="rounded-2xl bg-secondary px-3 py-4 text-center text-[0.82rem] text-muted-foreground">
                      No merged tracks.
                    </li>
                  }
                >
                  <For each={mergedTracks()} keyed={(p) => p.source_id}>
                    {(pair) => (
                      <li class="flex items-center justify-between gap-3 rounded-2xl border border-border bg-secondary/40 px-3 py-2.5">
                        <div class="min-w-0 flex-1">
                          <div class="truncate text-[0.86rem] font-medium">
                            {`${pair().source_title} -> ${pair().target_title}`}
                          </div>
                          <div class="truncate text-[0.75rem] text-muted-foreground">
                            {`${pair().source_artist || "Unknown"} into ${pair().target_artist || "Unknown"}`}
                          </div>
                        </div>
                        <Button
                          type="button"
                          variant="outline"
                          size="sm"
                          class="h-8 shrink-0 rounded-full bg-card px-3 text-[0.78rem] font-medium hover:bg-secondary"
                          disabled={hygieneBusy()}
                          onClick={() => {
                            void handleUnmerge(pair());
                          }}
                        >
                          Unmerge
                        </Button>
                      </li>
                    )}
                  </For>
                </Show>
              </ul>
            </div>
          </TabsContent>

          <TabsContent value="export" class="flex flex-col gap-4">
            <div class="grid grid-cols-2 gap-2.5">
              <div class="flex flex-col gap-0.5 rounded-[20px] border border-border bg-secondary px-4 py-3">
                <span class="text-[0.74rem] text-muted-foreground">
                  Logged events
                </span>
                <span class="text-[1.25rem] font-semibold tracking-[-0.02em] tabular-nums">
                  {String(eventsCount())}
                </span>
              </div>
              <div class="flex flex-col gap-0.5 rounded-[20px] border border-border bg-secondary px-4 py-3">
                <span class="text-[0.74rem] text-muted-foreground">
                  Active tracks
                </span>
                <span class="text-[1.25rem] font-semibold tracking-[-0.02em] tabular-nums">
                  {String(tracksCount())}
                </span>
              </div>
            </div>

            <p class="m-0 text-[0.82rem] leading-relaxed text-muted-foreground">
              Download a complete point-in-time snapshot of your local SQLite
              history. CSV exports neutralize spreadsheet formulas
              automatically.
            </p>

            <div class="flex flex-wrap items-center gap-2">
              <a
                href="/api/export?format=json"
                download
                class="inline-flex h-9 items-center justify-center rounded-full bg-foreground px-4 text-[0.82rem] font-medium text-background no-underline transition-colors hover:bg-foreground/90"
              >
                Export JSON
              </a>
              <a
                href="/api/export?format=csv"
                download
                class="inline-flex h-9 items-center justify-center rounded-full border border-border bg-card px-4 text-[0.82rem] font-medium text-foreground no-underline transition-colors hover:bg-secondary"
              >
                Export CSV
              </a>
            </div>
          </TabsContent>
        </Tabs>
      </DialogContent>
    </Dialog>
  );
}
