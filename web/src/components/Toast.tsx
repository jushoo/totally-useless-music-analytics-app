import { createEffect, createSignal, Show } from "solid-js";

import { Button } from "~/components/ui/button";

export interface ToastState {
  id: number;
  message: string;
  actionLabel?: string;
  onAction?: () => void | Promise<void>;
  durationMs: number;
}

export interface ToastProps {
  toast: ToastState | null;
  onDismiss: () => void;
}

export function Toast(props: ToastProps) {
  const [paused, setPaused] = createSignal(false);

  createEffect(
    () => [props.toast?.id ?? null, paused()] as const,
    ([id, isPaused]) => {
      const current = props.toast;
      if (id === null || !current || isPaused) return;
      const timer = window.setTimeout(() => {
        props.onDismiss();
      }, current.durationMs);
      return () => {
        window.clearTimeout(timer);
      };
    },
  );

  return (
    <Show when={props.toast}>
      {(current) => (
        <div
          role="status"
          aria-live="polite"
          class="fixed bottom-5 left-1/2 z-[60] flex max-w-[calc(100vw-2rem)] -translate-x-1/2 items-center gap-3 rounded-full border border-border bg-foreground px-4 py-2 text-[0.82rem] font-medium text-background shadow-lg"
          onMouseEnter={() => setPaused(true)}
          onMouseLeave={() => setPaused(false)}
          onFocusIn={() => setPaused(true)}
          onFocusOut={() => setPaused(false)}
        >
          <span class="truncate">{current().message}</span>
          <Show when={current().actionLabel && current().onAction}>
            <Button
              type="button"
              variant="secondary"
              size="xs"
              class="h-6 rounded-full bg-background px-2.5 text-[0.74rem] font-semibold text-foreground hover:bg-background/90"
              onClick={() => {
                const action = current().onAction;
                props.onDismiss();
                if (action) {
                  void action();
                }
              }}
            >
              {current().actionLabel}
            </Button>
          </Show>
        </div>
      )}
    </Show>
  );
}
