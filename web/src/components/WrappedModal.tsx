import { createEffect, createSignal, For, Show } from "solid-js";

import { CopyIcon, DownloadIcon } from "~/components/icons";
import { Button } from "~/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "~/components/ui/dialog";
import {
  fetchHeatmapStats,
  fetchLeaderboard,
  fetchLoopStats,
  fetchSkipStats,
  fetchSourceSplit,
} from "~/lib/api";
import { theme } from "~/lib/theme";
import type {
  TimeRangeKey,
  WrappedAspect,
  WrappedTheme,
} from "~/lib/types";
import { cn } from "~/lib/utils";
import {
  buildWrappedFilename,
  renderWrappedCard,
  type WrappedDataBundle,
} from "~/lib/wrappedCanvas";

export interface WrappedModalProps {
  open: boolean;
  initialRange: TimeRangeKey;
  onClose: () => void;
  onNotify: (message: string) => void;
}

const RANGE_OPTIONS: { value: TimeRangeKey; label: string }[] = [
  { value: "today", label: "Today" },
  { value: "7d", label: "7D" },
  { value: "30d", label: "30D" },
  { value: "all", label: "All" },
];

const THEME_OPTIONS: { value: WrappedTheme; label: string }[] = [
  { value: "ink", label: "Ink" },
  { value: "paper", label: "Paper" },
];

const ASPECT_OPTIONS: { value: WrappedAspect; label: string }[] = [
  { value: "story", label: "Story 9:16" },
  { value: "square", label: "Square 1:1" },
];

const segBtnClass = (active: boolean) =>
  cn(
    "cursor-pointer rounded-full border-none px-3 py-1.5 text-[0.76rem] font-medium outline-none transition-colors duration-150 focus-visible:ring-2 focus-visible:ring-ring/50",
    active
      ? "bg-foreground text-background"
      : "bg-transparent text-muted-foreground hover:text-foreground",
  );

export function WrappedModal(props: WrappedModalProps) {
  const [range, setRange] = createSignal<TimeRangeKey>(props.initialRange);
  const [cardTheme, setCardTheme] = createSignal<WrappedTheme>(
    theme() === "dark" ? "ink" : "paper",
  );
  const [aspect, setAspect] = createSignal<WrappedAspect>("story");
  const [bundle, setBundle] = createSignal<WrappedDataBundle | null>(null);
  const [loading, setLoading] = createSignal(false);
  const [rendering, setRendering] = createSignal(false);
  const [exporting, setExporting] = createSignal(false);

  const [canvasEl, setCanvasEl] = createSignal<HTMLCanvasElement | null>(null);
  let dataReqId = 0;
  let renderReqId = 0;
  let wasOpen = false;

  const loadBundle = async (targetRange: TimeRangeKey) => {
    const id = ++dataReqId;
    setLoading(true);
    try {
      const [leaderboard, heatmap, skipStats, loopStats, sourceSplit] =
        await Promise.all([
          fetchLeaderboard({
            range: targetRange,
            sort: "plays",
            source: "all",
            limit: 10,
          }),
          fetchHeatmapStats({ range: targetRange, source: "all", days: 365 }),
          fetchSkipStats({
            range: targetRange,
            sort: "plays",
            source: "all",
            limit: 10,
          }),
          fetchLoopStats({ range: targetRange, source: "all", limit: 8 }),
          fetchSourceSplit({ range: targetRange, sort: "plays", limit: 12 }),
        ]);
      if (id !== dataReqId) return;
      setBundle({
        range: targetRange,
        leaderboard,
        heatmap,
        skipStats,
        loopStats,
        sourceSplit,
      });
    } catch (err) {
      if (id === dataReqId) {
        const msg = err instanceof Error ? err.message : String(err);
        props.onNotify(`Failed to load Wrapped data: ${msg}`);
      }
    } finally {
      if (id === dataReqId) {
        setLoading(false);
      }
    }
  };

  createEffect(
    () => [props.open, range()] as const,
    ([open, currentRange]) => {
      if (!open) {
        wasOpen = false;
        dataReqId++;
        renderReqId++;
        setLoading(false);
        setRendering(false);
        return;
      }
      if (!wasOpen) {
        wasOpen = true;
        setCardTheme(theme() === "dark" ? "ink" : "paper");
        if (currentRange !== props.initialRange) {
          setBundle(null);
          setRange(props.initialRange);
          return;
        }
      }
      setBundle(null);
      void loadBundle(currentRange);
    },
  );

  createEffect(
    () => [props.open, bundle(), cardTheme(), aspect(), canvasEl()] as const,
    ([open, data, currentTheme, currentAspect, canvas]) => {
      if (!open || !data || !canvas) return;
      const id = ++renderReqId;
      setRendering(true);
      renderWrappedCard(canvas, data, {
        theme: currentTheme,
        aspect: currentAspect,
        isStale: () => id !== renderReqId,
      })
        .catch(() => {
          if (id === renderReqId) {
            props.onNotify("Failed to render Mini Wrapped card");
          }
        })
        .finally(() => {
          if (id === renderReqId) {
            setRendering(false);
          }
        });
    },
  );

  const canvasToPngBlob = (): Promise<Blob> =>
    new Promise((resolve, reject) => {
      const canvas = canvasEl();
      if (!canvas) {
        reject(new Error("Canvas not ready"));
        return;
      }
      canvas.toBlob((blob) => {
        if (blob) {
          resolve(blob);
        } else {
          reject(new Error("Could not encode PNG"));
        }
      }, "image/png");
    });

  const handleDownload = async () => {
    setExporting(true);
    try {
      const blob = await canvasToPngBlob();
      const url = URL.createObjectURL(blob);
      try {
        const a = document.createElement("a");
        a.href = url;
        a.download = buildWrappedFilename(bundle()?.range ?? range());
        document.body.appendChild(a);
        a.click();
        a.remove();
      } finally {
        window.setTimeout(() => URL.revokeObjectURL(url), 1000);
      }
      props.onNotify("Downloaded Mini Wrapped PNG");
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      props.onNotify(`Download failed: ${msg}`);
    } finally {
      setExporting(false);
    }
  };

  const handleCopy = async () => {
    if (
      typeof ClipboardItem === "undefined" ||
      !navigator.clipboard?.write
    ) {
      props.onNotify("Clipboard image copy isn't supported in this browser");
      return;
    }
    setExporting(true);
    try {
      const blob = await canvasToPngBlob();
      await navigator.clipboard.write([
        new ClipboardItem({ "image/png": blob }),
      ]);
      props.onNotify("Copied Mini Wrapped PNG to clipboard");
    } catch {
      props.onNotify("Clipboard copy failed — use Download PNG instead");
    } finally {
      setExporting(false);
    }
  };

  const busy = () => loading() || rendering() || exporting() || !bundle();

  return (
    <Dialog
      open={props.open}
      onOpenChange={(open) => {
        if (!open) props.onClose();
      }}
    >
      <DialogContent class="max-h-[90vh] gap-4 overflow-y-auto rounded-3xl border border-border bg-card p-6 ring-0 sm:max-w-[660px]">
        <DialogHeader class="gap-1">
          <DialogTitle class="text-[1.05rem] font-semibold">
            Mini Wrapped
          </DialogTitle>
          <DialogDescription class="text-[0.82rem] text-muted-foreground">
            Generated 100% locally on your machine with Canvas 2D. Zero uploads.
          </DialogDescription>
        </DialogHeader>

        {/* Controls */}
        <div class="flex flex-wrap items-center gap-2">
          <div
            role="group"
            aria-label="Wrapped time range"
            class="inline-flex items-center gap-0.5 rounded-full border border-border bg-secondary p-[3px]"
          >
            <For each={RANGE_OPTIONS}>
              {(opt) => (
                <button
                  type="button"
                  aria-pressed={range() === opt.value ? "true" : "false"}
                  class={segBtnClass(range() === opt.value)}
                  onClick={() => setRange(opt.value)}
                >
                  {opt.label}
                </button>
              )}
            </For>
          </div>

          <div
            role="group"
            aria-label="Wrapped card theme"
            class="inline-flex items-center gap-0.5 rounded-full border border-border bg-secondary p-[3px]"
          >
            <For each={THEME_OPTIONS}>
              {(opt) => (
                <button
                  type="button"
                  aria-pressed={cardTheme() === opt.value ? "true" : "false"}
                  class={segBtnClass(cardTheme() === opt.value)}
                  onClick={() => setCardTheme(opt.value)}
                >
                  {opt.label}
                </button>
              )}
            </For>
          </div>

          <div
            role="group"
            aria-label="Wrapped card aspect ratio"
            class="inline-flex items-center gap-0.5 rounded-full border border-border bg-secondary p-[3px]"
          >
            <For each={ASPECT_OPTIONS}>
              {(opt) => (
                <button
                  type="button"
                  aria-pressed={aspect() === opt.value ? "true" : "false"}
                  class={segBtnClass(aspect() === opt.value)}
                  onClick={() => setAspect(opt.value)}
                >
                  {opt.label}
                </button>
              )}
            </For>
          </div>
        </div>

        {/* Live Canvas Preview */}
        <div class="relative flex min-h-[260px] items-center justify-center rounded-2xl border border-border bg-secondary/40 p-4">
          <canvas
            ref={(el) => {
              setCanvasEl(el);
            }}
            aria-label="Mini Wrapped preview card"
            class={cn(
              "max-h-[54vh] w-auto max-w-full rounded-2xl border border-border shadow-sm",
              !bundle() && "opacity-0",
            )}
          />
          <Show when={loading() && !bundle()}>
            <span class="absolute text-[0.84rem] text-muted-foreground">
              Building card...
            </span>
          </Show>
        </div>

        {/* Actions */}
        <div class="flex flex-wrap items-center justify-end gap-2">
          <Button
            type="button"
            variant="outline"
            size="sm"
            class="h-9 gap-1.5 rounded-full bg-card px-4 text-[0.8rem] font-medium hover:bg-secondary"
            disabled={busy()}
            onClick={() => {
              void handleCopy();
            }}
          >
            <CopyIcon />
            <span>Copy PNG</span>
          </Button>

          <Button
            type="button"
            variant="default"
            size="sm"
            class="h-9 gap-1.5 rounded-full px-4 text-[0.8rem] font-medium"
            disabled={busy()}
            onClick={() => {
              void handleDownload();
            }}
          >
            <DownloadIcon />
            <span>Download PNG</span>
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  );
}
