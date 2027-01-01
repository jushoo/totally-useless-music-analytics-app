import { createEffect, createSignal, For, Show } from "solid-js";

import { Button } from "~/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "~/components/ui/dialog";
import { Input } from "~/components/ui/input";
import { listActiveTracks, mergeTracks } from "~/lib/api";
import type { CanonicalTrack, MergeSourceTrack } from "~/lib/types";

export interface MergeModalProps {
  source: MergeSourceTrack | null;
  onClose: () => void;
  onMerged: (sourceTitle: string, targetTitle: string) => Promise<void> | void;
  onNotify: (message: string) => void;
}

export function MergeModal(props: MergeModalProps) {
  const [query, setQuery] = createSignal("");
  const [candidates, setCandidates] = createSignal<CanonicalTrack[]>([]);
  const [loading, setLoading] = createSignal(false);
  const [busyId, setBusyId] = createSignal<number | null>(null);

  let reqId = 0;
  let lastSourceId: number | null = null;

  const loadCandidates = async (
    sourceId: number,
    searchQuery: string,
  ): Promise<void> => {
    const id = ++reqId;
    setLoading(true);
    try {
      const tracks = await listActiveTracks(searchQuery, 150);
      if (id !== reqId || props.source?.id !== sourceId) return;
      setCandidates(
        (Array.isArray(tracks) ? tracks : []).filter((t) => t.id !== sourceId),
      );
    } catch (err) {
      if (id === reqId) {
        setCandidates([]);
        const msg = err instanceof Error ? err.message : String(err);
        props.onNotify(`Failed to search tracks: ${msg}`);
      }
    } finally {
      if (id === reqId) {
        setLoading(false);
      }
    }
  };

  createEffect(
    () => [props.source?.id ?? null, query()] as const,
    ([sourceId, q]) => {
      if (sourceId === null) {
        lastSourceId = null;
        reqId++;
        setQuery("");
        setCandidates([]);
        setBusyId(null);
        setLoading(false);
        return;
      }

      if (sourceId !== lastSourceId) {
        lastSourceId = sourceId;
        setQuery("");
        setBusyId(null);
        void loadCandidates(sourceId, "");
        return;
      }

      const timer = window.setTimeout(() => {
        void loadCandidates(sourceId, q);
      }, 150);
      return () => {
        window.clearTimeout(timer);
      };
    },
  );

  const sourceLabel = () => {
    const s = props.source;
    if (!s) return "";
    return s.artist ? `${s.title} · ${s.artist}` : s.title;
  };

  const handlePick = async (target: CanonicalTrack) => {
    const currentSource = props.source;
    if (!currentSource) return;
    setBusyId(target.id);
    try {
      await mergeTracks(currentSource.id, target.id);
      props.onClose();
      await props.onMerged(currentSource.title, target.title);
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      props.onNotify(`Merge failed: ${msg}`);
      setBusyId(null);
    }
  };

  return (
    <Dialog
      open={props.source !== null}
      onOpenChange={(open) => {
        if (!open) props.onClose();
      }}
    >
      <DialogContent class="gap-4 rounded-3xl border border-border bg-card p-6 ring-0 sm:max-w-[460px]">
        <DialogHeader class="gap-1.5">
          <DialogTitle class="text-[1.05rem] font-semibold">
            Merge track
          </DialogTitle>
          <DialogDescription class="text-[0.83rem] leading-relaxed text-muted-foreground">
            Merge{" "}
            <strong class="font-semibold text-foreground">
              {sourceLabel()}
            </strong>{" "}
            into another track. Raw listening events stay untouched and you can
            unmerge anytime.
          </DialogDescription>
        </DialogHeader>

        <Input
          type="search"
          value={query()}
          placeholder="Search target tracks..."
          aria-label="Search target tracks"
          class="h-9 rounded-full bg-background px-3.5 text-[0.84rem]"
          onValueChange={(next) => setQuery(next)}
        />

        <ul class="m-0 flex max-h-[280px] list-none flex-col gap-1.5 overflow-y-auto p-0">
          <Show
            when={candidates().length > 0}
            fallback={
              <li class="rounded-2xl bg-secondary px-3 py-5 text-center text-[0.82rem] text-muted-foreground">
                {loading() ? "Searching..." : "No matching target tracks."}
              </li>
            }
          >
            <For each={candidates()} keyed={(t) => t.id}>
              {(target) => (
                <li class="flex items-center justify-between gap-3 rounded-2xl border border-border bg-secondary/50 px-3 py-2.5">
                  <div class="min-w-0 flex-1">
                    <div class="truncate text-[0.86rem] font-medium">
                      {target().title}
                    </div>
                    <div class="truncate text-[0.75rem] text-muted-foreground">
                      {target().artist || "Unknown artist"}
                    </div>
                  </div>
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    class="h-8 shrink-0 rounded-full bg-card px-3 text-[0.78rem] font-medium hover:bg-secondary"
                    disabled={busyId() !== null}
                    onClick={() => {
                      void handlePick(target());
                    }}
                  >
                    Merge here
                  </Button>
                </li>
              )}
            </For>
          </Show>
        </ul>

        <DialogFooter class="-mx-6 -mb-6 rounded-b-3xl border-t border-border bg-secondary/50 px-6 py-3.5">
          <Button
            type="button"
            variant="outline"
            size="sm"
            class="h-8 rounded-full bg-card px-4 text-[0.8rem] font-medium hover:bg-secondary"
            onClick={props.onClose}
          >
            Cancel
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
