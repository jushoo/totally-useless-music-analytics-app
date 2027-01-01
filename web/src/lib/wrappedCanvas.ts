import {
  formatBpsPct,
  formatBpsPctExact,
  formatDurationCompact,
  formatHourShort,
  formatMultiplierX10,
  initials,
  isValidArtHash,
  prettySource,
  sanitizeCanvasText,
} from "./format";
import type {
  AnalyticsSummary,
  HeatmapStats,
  LoopStats,
  SkipStats,
  SourceSplitStats,
  TimeRangeKey,
  WrappedAspect,
  WrappedTheme,
} from "./types";

export interface WrappedDataBundle {
  range: TimeRangeKey;
  leaderboard: AnalyticsSummary;
  heatmap: HeatmapStats | null;
  skipStats: SkipStats | null;
  loopStats: LoopStats | null;
  sourceSplit: SourceSplitStats | null;
}

export interface WrappedRenderOptions {
  theme: WrappedTheme;
  aspect: WrappedAspect;
  isStale?: () => boolean;
}

interface Palette {
  bg: string;
  surface: string;
  surfaceAlt: string;
  border: string;
  fg: string;
  muted: string;
  subtle: string;
  barBg: string;
  barFill: string;
  segments: string[];
}

const INK_PALETTE: Palette = {
  bg: "#09090b",
  surface: "#121215",
  surfaceAlt: "#1a1a1f",
  border: "#27272a",
  fg: "#fafafa",
  muted: "#a1a1aa",
  subtle: "#71717a",
  barBg: "#27272a",
  barFill: "#fafafa",
  segments: ["#fafafa", "#b4b4bb", "#71717a", "#3f3f46"],
};

const PAPER_PALETTE: Palette = {
  bg: "#ffffff",
  surface: "#f4f4f5",
  surfaceAlt: "#ececef",
  border: "#e4e4e7",
  fg: "#09090b",
  muted: "#52525b",
  subtle: "#71717a",
  barBg: "#e4e4e7",
  barFill: "#09090b",
  segments: ["#09090b", "#52525b", "#a1a1aa", "#d4d4d8"],
};

const FONT_STACK =
  '"Geist Variable", ui-sans-serif, system-ui, -apple-system, "Segoe UI", sans-serif';

const RANGE_LABELS: Record<TimeRangeKey, string> = {
  today: "TODAY",
  "7d": "LAST 7 DAYS",
  "30d": "LAST 30 DAYS",
  all: "ALL TIME",
};

function drawRoundRect(
  ctx: CanvasRenderingContext2D,
  x: number,
  y: number,
  w: number,
  h: number,
  r: number,
) {
  const radius = Math.max(0, Math.min(r, w / 2, h / 2));
  ctx.beginPath();
  ctx.moveTo(x + radius, y);
  ctx.arcTo(x + w, y, x + w, y + h, radius);
  ctx.arcTo(x + w, y + h, x, y + h, radius);
  ctx.arcTo(x, y + h, x, y, radius);
  ctx.arcTo(x, y, x + w, y, radius);
  ctx.closePath();
}

function fitText(
  ctx: CanvasRenderingContext2D,
  raw: string,
  maxWidth: number,
): string {
  const clean = sanitizeCanvasText(raw);
  if (!clean) return "";
  if (ctx.measureText(clean).width <= maxWidth) return clean;
  const codePoints = Array.from(clean);
  const ellipsis = "…";
  let low = 0;
  let high = codePoints.length;
  while (low < high) {
    const mid = Math.ceil((low + high) / 2);
    const candidate = codePoints.slice(0, mid).join("").trimEnd() + ellipsis;
    if (ctx.measureText(candidate).width <= maxWidth) {
      low = mid;
    } else {
      high = mid - 1;
    }
  }
  return low > 0
    ? codePoints.slice(0, low).join("").trimEnd() + ellipsis
    : ellipsis;
}

function loadSameOriginArt(hash: string | null | undefined): Promise<HTMLImageElement | null> {
  if (!isValidArtHash(hash)) {
    return Promise.resolve(null);
  }
  return new Promise((resolve) => {
    const img = new Image();
    let settled = false;
    const done = (result: HTMLImageElement | null) => {
      if (settled) return;
      settled = true;
      window.clearTimeout(timer);
      resolve(result);
    };
    const timer = window.setTimeout(() => done(null), 2000);
    img.onload = () => done(img);
    img.onerror = () => done(null);
    img.src = `/art/${hash}`;
  });
}

function drawVinylMark(
  ctx: CanvasRenderingContext2D,
  cx: number,
  cy: number,
  radius: number,
  p: Palette,
) {
  ctx.save();
  ctx.fillStyle = p.fg;
  ctx.beginPath();
  ctx.arc(cx, cy, radius, 0, Math.PI * 2);
  ctx.fill();

  ctx.strokeStyle = p.bg;
  ctx.lineWidth = Math.max(2, radius * 0.14);
  ctx.beginPath();
  ctx.arc(cx, cy, radius * 0.68, 0, Math.PI * 2);
  ctx.stroke();

  ctx.beginPath();
  ctx.arc(cx, cy, radius * 0.42, -Math.PI / 2, 0);
  ctx.stroke();

  ctx.fillStyle = p.bg;
  ctx.beginPath();
  ctx.arc(cx, cy, radius * 0.18, 0, Math.PI * 2);
  ctx.fill();
  ctx.restore();
}

function drawCoverArt(
  ctx: CanvasRenderingContext2D,
  img: HTMLImageElement | null,
  title: string,
  x: number,
  y: number,
  size: number,
  radius: number,
  p: Palette,
) {
  ctx.save();
  drawRoundRect(ctx, x, y, size, size, radius);
  ctx.clip();

  if (img && img.naturalWidth > 0 && img.naturalHeight > 0) {
    const scale = Math.max(size / img.naturalWidth, size / img.naturalHeight);
    const dw = img.naturalWidth * scale;
    const dh = img.naturalHeight * scale;
    ctx.drawImage(img, x + (size - dw) / 2, y + (size - dh) / 2, dw, dh);
  } else {
    ctx.fillStyle = p.surfaceAlt;
    ctx.fillRect(x, y, size, size);
    ctx.fillStyle = p.muted;
    ctx.font = `700 ${Math.round(size * 0.34)}px ${FONT_STACK}`;
    ctx.textAlign = "center";
    ctx.textBaseline = "middle";
    ctx.fillText(sanitizeCanvasText(initials(title)) || "•", x + size / 2, y + size / 2 + 2);
  }
  ctx.restore();

  ctx.save();
  drawRoundRect(ctx, x, y, size, size, radius);
  ctx.strokeStyle = p.border;
  ctx.lineWidth = 2;
  ctx.stroke();
  ctx.restore();
}

function formatLocalDateStamp(): string {
  const d = new Date();
  const y = d.getFullYear();
  const m = String(d.getMonth() + 1).padStart(2, "0");
  const day = String(d.getDate()).padStart(2, "0");
  return `${y}-${m}-${day}`;
}

export function buildWrappedFilename(range: TimeRangeKey): string {
  const stamp = formatLocalDateStamp().replace(/-/g, "");
  return `tumaa-wrapped-${range}-${stamp}.png`;
}

export async function renderWrappedCard(
  canvas: HTMLCanvasElement,
  bundle: WrappedDataBundle,
  options: WrappedRenderOptions,
): Promise<void> {
  if (typeof document !== "undefined" && document.fonts?.ready) {
    try {
      await document.fonts.ready;
    } catch {
      // Fall back gracefully if fonts API rejects.
    }
  }

  if (options.isStale?.()) return;

  const width = 1080;
  const height = options.aspect === "story" ? 1920 : 1080;
  const isStory = options.aspect === "story";
  const p = options.theme === "ink" ? INK_PALETTE : PAPER_PALETTE;

  const topTrack = bundle.leaderboard.top_tracks[0] ?? null;
  const artImg = await loadSameOriginArt(topTrack?.art_hash);
  if (options.isStale?.()) return;

  canvas.width = width;
  canvas.height = height;
  const ctx = canvas.getContext("2d");
  if (!ctx) return;

  // Canvas background
  ctx.fillStyle = p.bg;
  ctx.fillRect(0, 0, width, height);

  const pad = isStory ? 60 : 52;
  const innerW = width - pad * 2;
  let y = isStory ? 52 : 44;

  // 1. Header bar
  drawVinylMark(ctx, pad + 26, y + 26, 26, p);
  ctx.fillStyle = p.fg;
  ctx.font = `700 ${isStory ? 34 : 28}px ${FONT_STACK}`;
  ctx.textAlign = "left";
  ctx.textBaseline = "middle";
  ctx.fillText("TUMAA", pad + 68, y + 18);

  ctx.fillStyle = p.muted;
  ctx.font = `600 ${isStory ? 18 : 15}px ${FONT_STACK}`;
  ctx.fillText("MINI WRAPPED", pad + 68, y + 44);

  // Period pill on the right
  const rangeText = RANGE_LABELS[bundle.range];
  ctx.font = `600 ${isStory ? 19 : 16}px ${FONT_STACK}`;
  const pillTextW = ctx.measureText(rangeText).width;
  const pillW = pillTextW + 38;
  const pillH = isStory ? 44 : 38;
  const pillX = width - pad - pillW;
  const pillY = y + 4;
  drawRoundRect(ctx, pillX, pillY, pillW, pillH, pillH / 2);
  ctx.fillStyle = p.surface;
  ctx.fill();
  ctx.strokeStyle = p.border;
  ctx.lineWidth = 2;
  ctx.stroke();

  ctx.fillStyle = p.fg;
  ctx.textAlign = "center";
  ctx.textBaseline = "middle";
  ctx.fillText(rangeText, pillX + pillW / 2, pillY + pillH / 2 + 1);

  y += isStory ? 82 : 74;

  // Date stamp
  ctx.textAlign = "left";
  ctx.fillStyle = p.subtle;
  ctx.font = `500 ${isStory ? 19 : 16}px ${FONT_STACK}`;
  ctx.fillText(
    bundle.heatmap?.today_date ?? formatLocalDateStamp(),
    pad,
    y,
  );
  y += isStory ? 28 : 26;

  // 2. Hero #1 Track card
  const heroH = isStory ? 232 : 168;
  const coverSize = isStory ? 176 : 124;
  drawRoundRect(ctx, pad, y, innerW, heroH, 36);
  ctx.fillStyle = p.surface;
  ctx.fill();
  ctx.strokeStyle = p.border;
  ctx.lineWidth = 2;
  ctx.stroke();

  const coverX = pad + (isStory ? 32 : 24);
  const coverY = y + (heroH - coverSize) / 2;
  drawCoverArt(
    ctx,
    artImg,
    topTrack?.label ?? "TUMAA",
    coverX,
    coverY,
    coverSize,
    isStory ? 28 : 20,
    p,
  );

  const textX = coverX + coverSize + (isStory ? 34 : 24);
  const textMaxW = width - pad - textX - 28;
  ctx.textAlign = "left";
  ctx.textBaseline = "top";
  ctx.fillStyle = p.subtle;
  ctx.font = `600 ${isStory ? 18 : 15}px ${FONT_STACK}`;
  ctx.fillText("#1 TRACK", textX, coverY + (isStory ? 12 : 4));

  ctx.fillStyle = p.fg;
  ctx.font = `700 ${isStory ? 44 : 32}px ${FONT_STACK}`;
  ctx.fillText(
    fitText(ctx, topTrack?.label ?? "Nothing played yet", textMaxW),
    textX,
    coverY + (isStory ? 46 : 28),
  );

  ctx.fillStyle = p.muted;
  ctx.font = `500 ${isStory ? 26 : 20}px ${FONT_STACK}`;
  ctx.fillText(
    fitText(ctx, topTrack?.secondary ?? "Keep listening locally", textMaxW),
    textX,
    coverY + (isStory ? 104 : 70),
  );

  const heroMeta = topTrack
    ? `${topTrack.play_count} ${topTrack.play_count === 1 ? "play" : "plays"} · ${formatDurationCompact(topTrack.total_listened_ms)}`
    : "0 plays";
  ctx.fillStyle = p.fg;
  ctx.font = `600 ${isStory ? 22 : 17}px ${FONT_STACK}`;
  ctx.fillText(fitText(ctx, heroMeta, textMaxW), textX, coverY + (isStory ? 140 : 102));

  y += heroH + (isStory ? 22 : 20);

  // 3. KPI row (4 tiles)
  const kpiGap = isStory ? 18 : 14;
  const kpiW = (innerW - kpiGap * 3) / 4;
  const kpiH = isStory ? 114 : 94;
  const skipRateLabel = bundle.skipStats
    ? formatBpsPctExact(bundle.skipStats.overall_skip_rate_bps)
    : `${bundle.leaderboard.total_skips}`;
  const kpis: { label: string; value: string }[] = [
    { label: "PLAYS", value: String(bundle.leaderboard.total_plays) },
    {
      label: "TIME",
      value: formatDurationCompact(bundle.leaderboard.total_listened_ms),
    },
    { label: "TRACKS", value: String(bundle.leaderboard.unique_tracks) },
    bundle.skipStats
      ? { label: "SKIP RATE", value: skipRateLabel }
      : { label: "SKIPS", value: skipRateLabel },
  ];

  kpis.forEach((kpi, idx) => {
    const x = pad + idx * (kpiW + kpiGap);
    drawRoundRect(ctx, x, y, kpiW, kpiH, 24);
    ctx.fillStyle = p.surface;
    ctx.fill();
    ctx.strokeStyle = p.border;
    ctx.lineWidth = 2;
    ctx.stroke();

    ctx.textAlign = "left";
    ctx.textBaseline = "top";
    ctx.fillStyle = p.subtle;
    ctx.font = `600 ${isStory ? 15 : 13}px ${FONT_STACK}`;
    ctx.fillText(kpi.label, x + 22, y + (isStory ? 24 : 18));

    ctx.fillStyle = p.fg;
    ctx.font = `700 ${isStory ? 38 : 30}px ${FONT_STACK}`;
    ctx.fillText(fitText(ctx, kpi.value, kpiW - 44), x + 22, y + (isStory ? 56 : 42));
  });

  y += kpiH + (isStory ? 22 : 20);

  // 4. Top Tracks & Top Artists
  if (isStory) {
    // Story layout: vertical stacked Top 5 Tracks + Top 3 Artists
    const tracks = bundle.leaderboard.top_tracks.slice(0, 5);
    const maxTrackPlays = Math.max(1, ...tracks.map((t) => t.play_count));
    const tracksH = 66 + Math.max(1, tracks.length) * 68 + 18;
    drawRoundRect(ctx, pad, y, innerW, tracksH, 30);
    ctx.fillStyle = p.surface;
    ctx.fill();
    ctx.strokeStyle = p.border;
    ctx.lineWidth = 2;
    ctx.stroke();

    ctx.fillStyle = p.subtle;
    ctx.font = `600 17px ${FONT_STACK}`;
    ctx.textAlign = "left";
    ctx.textBaseline = "top";
    ctx.fillText("TOP TRACKS", pad + 30, y + 24);

    let ty = y + 64;
    if (tracks.length === 0) {
      ctx.fillStyle = p.muted;
      ctx.font = `500 22px ${FONT_STACK}`;
      ctx.fillText("No tracks in this range.", pad + 30, ty + 12);
    } else {
      tracks.forEach((row, i) => {
        ctx.textAlign = "left";
        ctx.fillStyle = p.subtle;
        ctx.font = `600 20px ${FONT_STACK}`;
        ctx.fillText(String(i + 1).padStart(2, "0"), pad + 30, ty + 5);

        ctx.fillStyle = p.fg;
        ctx.font = `600 24px ${FONT_STACK}`;
        ctx.fillText(fitText(ctx, row.label, innerW - 210), pad + 78, ty);

        ctx.fillStyle = p.muted;
        ctx.font = `500 18px ${FONT_STACK}`;
        ctx.fillText(
          fitText(ctx, row.secondary ?? "Unknown artist", innerW - 210),
          pad + 78,
          ty + 28,
        );

        ctx.textAlign = "right";
        ctx.fillStyle = p.fg;
        ctx.font = `600 21px ${FONT_STACK}`;
        ctx.fillText(`${row.play_count}×`, width - pad - 30, ty + 5);

        // Hairline bar
        const barX = pad + 78;
        const barW = innerW - 108;
        const barY = ty + 54;
        drawRoundRect(ctx, barX, barY, barW, 4, 2);
        ctx.fillStyle = p.barBg;
        ctx.fill();
        const fillW = Math.max(12, (row.play_count / maxTrackPlays) * barW);
        drawRoundRect(ctx, barX, barY, fillW, 4, 2);
        ctx.fillStyle = p.barFill;
        ctx.fill();

        ty += 68;
      });
    }
    y += tracksH + 20;

    // Top 3 Artists
    const artists = bundle.leaderboard.top_artists.slice(0, 3);
    const artistsH = 66 + Math.max(1, artists.length) * 54 + 16;
    drawRoundRect(ctx, pad, y, innerW, artistsH, 30);
    ctx.fillStyle = p.surface;
    ctx.fill();
    ctx.strokeStyle = p.border;
    ctx.lineWidth = 2;
    ctx.stroke();

    ctx.textAlign = "left";
    ctx.fillStyle = p.subtle;
    ctx.font = `600 17px ${FONT_STACK}`;
    ctx.fillText("TOP ARTISTS", pad + 30, y + 24);

    let ay = y + 66;
    if (artists.length === 0) {
      ctx.fillStyle = p.muted;
      ctx.font = `500 21px ${FONT_STACK}`;
      ctx.fillText("No artists in this range.", pad + 30, ay + 6);
    } else {
      artists.forEach((row, i) => {
        ctx.textAlign = "left";
        ctx.fillStyle = p.subtle;
        ctx.font = `600 19px ${FONT_STACK}`;
        ctx.fillText(String(i + 1).padStart(2, "0"), pad + 30, ay + 4);

        ctx.fillStyle = p.fg;
        ctx.font = `600 24px ${FONT_STACK}`;
        ctx.fillText(fitText(ctx, row.label, innerW - 260), pad + 78, ay);

        ctx.textAlign = "right";
        ctx.fillStyle = p.muted;
        ctx.font = `500 20px ${FONT_STACK}`;
        ctx.fillText(
          `${row.play_count} plays · ${formatDurationCompact(row.total_listened_ms)}`,
          width - pad - 30,
          ay + 4,
        );
        ay += 54;
      });
    }
    y += artistsH + 20;
  } else {
    // Square layout: side-by-side Top 5 Tracks | Top 3 Artists
    const colGap = 20;
    const colW = (innerW - colGap) / 2;
    const cardH = 326;

    // Left: Top 5 Tracks
    drawRoundRect(ctx, pad, y, colW, cardH, 28);
    ctx.fillStyle = p.surface;
    ctx.fill();
    ctx.strokeStyle = p.border;
    ctx.lineWidth = 2;
    ctx.stroke();

    ctx.textAlign = "left";
    ctx.textBaseline = "top";
    ctx.fillStyle = p.subtle;
    ctx.font = `600 14px ${FONT_STACK}`;
    ctx.fillText("TOP TRACKS", pad + 26, y + 22);

    const tracks = bundle.leaderboard.top_tracks.slice(0, 5);
    let ty = y + 58;
    if (tracks.length === 0) {
      ctx.fillStyle = p.muted;
      ctx.font = `500 18px ${FONT_STACK}`;
      ctx.fillText("No tracks in this range.", pad + 26, ty + 6);
    } else {
      tracks.forEach((row, i) => {
        ctx.textAlign = "left";
        ctx.fillStyle = p.subtle;
        ctx.font = `600 16px ${FONT_STACK}`;
        ctx.fillText(String(i + 1).padStart(2, "0"), pad + 26, ty + 2);

        ctx.fillStyle = p.fg;
        ctx.font = `600 20px ${FONT_STACK}`;
        ctx.fillText(fitText(ctx, row.label, colW - 140), pad + 62, ty);

        ctx.textAlign = "right";
        ctx.fillStyle = p.muted;
        ctx.font = `600 17px ${FONT_STACK}`;
        ctx.fillText(`${row.play_count}×`, pad + colW - 26, ty + 2);
        ty += 52;
      });
    }

    // Right: Top 3 Artists + Standout Highlight
    const rx = pad + colW + colGap;
    drawRoundRect(ctx, rx, y, colW, cardH, 28);
    ctx.fillStyle = p.surface;
    ctx.fill();
    ctx.strokeStyle = p.border;
    ctx.lineWidth = 2;
    ctx.stroke();

    ctx.textAlign = "left";
    ctx.fillStyle = p.subtle;
    ctx.font = `600 14px ${FONT_STACK}`;
    ctx.fillText("TOP ARTISTS", rx + 26, y + 22);

    const artists = bundle.leaderboard.top_artists.slice(0, 3);
    let ay = y + 58;
    if (artists.length === 0) {
      ctx.fillStyle = p.muted;
      ctx.font = `500 18px ${FONT_STACK}`;
      ctx.fillText("No artists in this range.", rx + 26, ay + 6);
    } else {
      artists.forEach((row, i) => {
        ctx.textAlign = "left";
        ctx.fillStyle = p.subtle;
        ctx.font = `600 16px ${FONT_STACK}`;
        ctx.fillText(String(i + 1).padStart(2, "0"), rx + 26, ay + 2);

        ctx.fillStyle = p.fg;
        ctx.font = `600 20px ${FONT_STACK}`;
        ctx.fillText(fitText(ctx, row.label, colW - 140), rx + 62, ay);

        ctx.textAlign = "right";
        ctx.fillStyle = p.muted;
        ctx.font = `600 17px ${FONT_STACK}`;
        ctx.fillText(`${row.play_count}×`, rx + colW - 26, ay + 2);
        ay += 52;
      });
    }

    // Highlight pill inside right card
    const highlight = pickStandoutHighlight(bundle);
    if (highlight) {
      drawRoundRect(ctx, rx + 22, y + cardH - 96, colW - 44, 72, 20);
      ctx.fillStyle = p.surfaceAlt;
      ctx.fill();
      ctx.strokeStyle = p.border;
      ctx.lineWidth = 1.5;
      ctx.stroke();

      ctx.textAlign = "left";
      ctx.fillStyle = p.subtle;
      ctx.font = `600 12px ${FONT_STACK}`;
      ctx.fillText(highlight.tag, rx + 38, y + cardH - 80);

      ctx.fillStyle = p.fg;
      ctx.font = `600 18px ${FONT_STACK}`;
      ctx.fillText(
        fitText(ctx, highlight.label, colW - 76),
        rx + 38,
        y + cardH - 58,
      );
    }

    y += cardH + 20;
  }

  // 5. 24-Hour Clock + Source Split
  if (isStory) {
    // 24-hour clock card
    const clockH = 196;
    drawRoundRect(ctx, pad, y, innerW, clockH, 30);
    ctx.fillStyle = p.surface;
    ctx.fill();
    ctx.strokeStyle = p.border;
    ctx.lineWidth = 2;
    ctx.stroke();

    const peak = bundle.heatmap?.peak_hour;
    const chrono = bundle.heatmap?.chronotype_label ?? "Silent";
    ctx.textAlign = "left";
    ctx.textBaseline = "top";
    ctx.fillStyle = p.subtle;
    ctx.font = `600 17px ${FONT_STACK}`;
    ctx.fillText("24-HOUR CLOCK", pad + 30, y + 22);

    ctx.textAlign = "right";
    ctx.fillStyle = p.fg;
    ctx.font = `600 19px ${FONT_STACK}`;
    ctx.fillText(
      peak !== null && peak !== undefined
        ? `${formatHourShort(peak)} · ${chrono}`
        : chrono,
      width - pad - 30,
      y + 21,
    );

    drawMiniClock(ctx, bundle.heatmap, pad + 30, y + 66, innerW - 60, 102, p);
    y += clockH + 20;

    // Source split card
    const srcH = 140;
    drawRoundRect(ctx, pad, y, innerW, srcH, 30);
    ctx.fillStyle = p.surface;
    ctx.fill();
    ctx.strokeStyle = p.border;
    ctx.lineWidth = 2;
    ctx.stroke();

    ctx.textAlign = "left";
    ctx.fillStyle = p.subtle;
    ctx.font = `600 17px ${FONT_STACK}`;
    ctx.fillText("SOURCE SPLIT", pad + 30, y + 22);

    drawSourceBarAndSummary(ctx, bundle.sourceSplit, pad + 30, y + 60, innerW - 60, 22, p);
    y += srcH + 18;

    // Standout highlight (Story only)
    const highlight = pickStandoutHighlight(bundle);
    if (highlight) {
      const hlH = 78;
      drawRoundRect(ctx, pad, y, innerW, hlH, 26);
      ctx.fillStyle = p.surfaceAlt;
      ctx.fill();
      ctx.strokeStyle = p.border;
      ctx.lineWidth = 2;
      ctx.stroke();

      ctx.textAlign = "left";
      ctx.textBaseline = "middle";
      ctx.fillStyle = p.subtle;
      ctx.font = `600 15px ${FONT_STACK}`;
      ctx.fillText(highlight.tag, pad + 30, y + hlH / 2);

      ctx.textAlign = "right";
      ctx.fillStyle = p.fg;
      ctx.font = `600 21px ${FONT_STACK}`;
      ctx.fillText(
        fitText(ctx, highlight.label, innerW - 290),
        width - pad - 30,
        y + hlH / 2,
      );
    }
  } else {
    // Square bottom band: mini clock + source split side-by-side
    const bandH = 180;
    const colGap = 20;
    const colW = (innerW - colGap) / 2;

    drawRoundRect(ctx, pad, y, colW, bandH, 28);
    ctx.fillStyle = p.surface;
    ctx.fill();
    ctx.strokeStyle = p.border;
    ctx.lineWidth = 2;
    ctx.stroke();

    const peak = bundle.heatmap?.peak_hour;
    const chrono = bundle.heatmap?.chronotype_label ?? "Silent";
    ctx.textAlign = "left";
    ctx.textBaseline = "top";
    ctx.fillStyle = p.subtle;
    ctx.font = `600 14px ${FONT_STACK}`;
    ctx.fillText("24-HOUR CLOCK", pad + 26, y + 22);

    ctx.textAlign = "right";
    ctx.fillStyle = p.fg;
    ctx.font = `600 15px ${FONT_STACK}`;
    ctx.fillText(
      peak !== null && peak !== undefined
        ? `${formatHourShort(peak)} · ${chrono}`
        : chrono,
      pad + colW - 26,
      y + 21,
    );
    drawMiniClock(ctx, bundle.heatmap, pad + 26, y + 60, colW - 52, 86, p);

    const rx = pad + colW + colGap;
    drawRoundRect(ctx, rx, y, colW, bandH, 28);
    ctx.fillStyle = p.surface;
    ctx.fill();
    ctx.strokeStyle = p.border;
    ctx.lineWidth = 2;
    ctx.stroke();

    ctx.textAlign = "left";
    ctx.fillStyle = p.subtle;
    ctx.font = `600 14px ${FONT_STACK}`;
    ctx.fillText("SOURCE SPLIT", rx + 26, y + 22);
    drawSourceBarAndSummary(ctx, bundle.sourceSplit, rx + 26, y + 68, colW - 52, 22, p);
  }

  // 6. Footer stamp
  ctx.textAlign = "center";
  ctx.textBaseline = "bottom";
  ctx.fillStyle = p.subtle;
  ctx.font = `600 ${isStory ? 18 : 14}px ${FONT_STACK}`;
  ctx.fillText(
    "100% LOCAL · ZERO CLOUD · TOTALLY USELESS",
    width / 2,
    height - (isStory ? 38 : 26),
  );
}

function drawMiniClock(
  ctx: CanvasRenderingContext2D,
  heatmap: HeatmapStats | null,
  x: number,
  y: number,
  w: number,
  h: number,
  p: Palette,
) {
  const buckets = heatmap?.hourly ?? Array.from({ length: 24 }, (_, hour) => ({
    hour,
    play_count: 0,
    skip_count: 0,
    listened_ms: 0,
  }));
  const useMs = buckets.some((b) => b.listened_ms > 0);
  const vals = buckets.map((b) => (useMs ? b.listened_ms : b.play_count));
  const maxVal = Math.max(1, ...vals);
  const gap = 4;
  const barW = (w - gap * 23) / 24;
  const chartH = h - 24;

  buckets.forEach((b, i) => {
    const val = vals[i];
    const barH = val > 0 ? Math.max(8, (val / maxVal) * chartH) : 3;
    const bx = x + i * (barW + gap);
    const by = y + chartH - barH;
    const isPeak = heatmap?.peak_hour === b.hour && val > 0;
    drawRoundRect(ctx, bx, by, barW, barH, Math.min(4, barW / 2));
    ctx.fillStyle = val === 0 ? p.barBg : isPeak ? p.barFill : p.subtle;
    ctx.fill();
  });

  ctx.textBaseline = "bottom";
  ctx.fillStyle = p.subtle;
  ctx.font = `500 13px ${FONT_STACK}`;
  const ticks: [string, number, CanvasTextAlign][] = [
    ["00", x, "left"],
    ["06", x + w * 0.26, "center"],
    ["12", x + w * 0.5, "center"],
    ["18", x + w * 0.74, "center"],
    ["23", x + w, "right"],
  ];
  ticks.forEach(([label, tx, align]) => {
    ctx.textAlign = align;
    ctx.fillText(label, tx, y + h);
  });
}

function drawSourceBarAndSummary(
  ctx: CanvasRenderingContext2D,
  sourceSplit: SourceSplitStats | null,
  x: number,
  y: number,
  w: number,
  barH: number,
  p: Palette,
) {
  const sources = (sourceSplit?.sources ?? []).filter((s) => s.play_share_bps > 0);
  ctx.save();
  drawRoundRect(ctx, x, y, w, barH, barH / 2);
  ctx.fillStyle = p.barBg;
  ctx.fill();
  ctx.clip();

  let cursor = x;
  sources.slice(0, 4).forEach((row, idx) => {
    const segW = (row.play_share_bps / 10_000) * w;
    if (segW > 0) {
      ctx.fillStyle = p.segments[idx % p.segments.length];
      ctx.fillRect(cursor, y, Math.min(segW, x + w - cursor), barH);
      cursor += segW;
    }
  });
  ctx.restore();

  ctx.textAlign = "left";
  ctx.textBaseline = "top";
  ctx.fillStyle = p.muted;
  ctx.font = `500 ${barH >= 24 ? 20 : 16}px ${FONT_STACK}`;
  const summary =
    sources.length === 0
      ? "No sources yet"
      : sources
          .slice(0, 3)
          .map((s) => `${formatBpsPct(s.play_share_bps)} ${prettySource(s.source_app)}`)
          .join(" · ");
  ctx.fillText(fitText(ctx, summary, w), x, y + barH + 18);
}

function pickStandoutHighlight(
  bundle: WrappedDataBundle,
): { tag: string; label: string } | null {
  const loop = bundle.loopStats?.loop_streaks[0];
  if (loop) {
    return {
      tag: "TOP LOOP STREAK",
      label: `${loop.title} (${loop.streak_count}× back-to-back)`,
    };
  }
  const spike = bundle.loopStats?.hyperfixations[0];
  if (spike) {
    const mult =
      spike.kind === "spike" && spike.multiplier_x10 !== null
        ? `${formatMultiplierX10(spike.multiplier_x10)} baseline`
        : `${spike.recent_plays} plays this week`;
    return {
      tag: "HYPERFIXATION",
      label: `${spike.title} (${mult})`,
    };
  }
  const banger = bundle.skipStats?.certified_bangers[0];
  if (banger) {
    return {
      tag: "CERTIFIED BANGER",
      label: `${banger.title} (0 skips)`,
    };
  }
  const streakDays = bundle.heatmap?.longest_streak_days ?? 0;
  if (streakDays >= 2) {
    return {
      tag: "LONGEST STREAK",
      label: `${streakDays} consecutive days`,
    };
  }
  return null;
}
