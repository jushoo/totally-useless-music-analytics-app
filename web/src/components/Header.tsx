import { Show } from "solid-js";

import { Badge } from "~/components/ui/badge";
import { Button } from "~/components/ui/button";
import {
  MoonIcon,
  RefreshIcon,
  SunIcon,
  VinylLogoIcon,
  WrappedCardIcon,
} from "~/components/icons";
import { theme, toggleTheme } from "~/lib/theme";
import type { ConnectionMode } from "~/lib/types";
import { cn } from "~/lib/utils";

export interface HeaderProps {
  statusMode: ConnectionMode;
  statusLabel: string;
  trackingPaused: boolean;
  pauseBusy: boolean;
  onTogglePause: () => void;
  onOpenWrapped: () => void;
  onOpenManage: () => void;
  onRefresh: () => void;
}

export function Header(props: HeaderProps) {
  const isLive = () => props.statusMode === "live";

  return (
    <header class="mb-6 flex flex-wrap items-center justify-between gap-3">
      <div class="flex items-center gap-2.5">
        <div class="grid size-[34px] place-items-center rounded-full bg-foreground text-background">
          <VinylLogoIcon />
        </div>
        <span class="text-[1.05rem] font-bold tracking-[0.08em]">TUMAA</span>
      </div>

      <div class="flex flex-wrap items-center gap-2">
        <Badge
          variant="outline"
          class={cn(
            "h-[34px] gap-1.5 rounded-full bg-card px-3 text-[0.8rem] font-medium text-foreground",
          )}
        >
          <span
            aria-hidden="true"
            class={cn(
              "size-[7px] rounded-full",
              isLive() ? "status-dot-live bg-foreground" : "bg-muted-foreground",
            )}
          />
          <span>{props.statusLabel}</span>
        </Badge>

        <Button
          variant={props.trackingPaused ? "default" : "outline"}
          size="sm"
          class={cn(
            "h-[34px] rounded-full px-3.5 text-[0.8rem] font-medium",
            !props.trackingPaused && "bg-card hover:bg-secondary",
          )}
          type="button"
          aria-pressed={props.trackingPaused ? "true" : "false"}
          disabled={props.pauseBusy}
          onClick={props.onTogglePause}
        >
          {props.trackingPaused ? "Resume" : "Pause"}
        </Button>

        <Button
          variant="outline"
          size="sm"
          class="h-[34px] gap-1.5 rounded-full bg-card px-3.5 text-[0.8rem] font-medium hover:bg-secondary"
          type="button"
          onClick={props.onOpenWrapped}
        >
          <WrappedCardIcon />
          <span>Wrapped</span>
        </Button>

        <Button
          variant="outline"
          size="sm"
          class="h-[34px] rounded-full bg-card px-3.5 text-[0.8rem] font-medium hover:bg-secondary"
          type="button"
          onClick={props.onOpenManage}
        >
          Manage
        </Button>

        <Button
          variant="outline"
          size="icon"
          class="size-[34px] rounded-full bg-card hover:bg-secondary"
          type="button"
          title="Refresh"
          aria-label="Refresh analytics"
          onClick={props.onRefresh}
        >
          <RefreshIcon />
        </Button>

        <Button
          variant="outline"
          size="icon"
          class="size-[34px] rounded-full bg-card hover:bg-secondary"
          type="button"
          title="Toggle theme"
          aria-label="Toggle light and dark theme"
          onClick={toggleTheme}
        >
          <Show when={theme() === "dark"} fallback={<MoonIcon />}>
            <SunIcon />
          </Show>
        </Button>
      </div>
    </header>
  );
}
