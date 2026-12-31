(() => {
  const THEME_KEY = "tumaa-theme";
  const ART_HASH_RE = /^[0-9a-f]{64}$/;

  function isValidArtHash(hash) {
    return typeof hash === "string" && ART_HASH_RE.test(hash);
  }

  const state = {
    range: "7d",
    sort: "plays",
    source: "all",
    nowPlaying: null,
    nowPlayingReceivedAt: 0,
    failedArtHash: null,
    availableSources: [],
    eventSource: null,
  };

  const els = {
    status: document.getElementById("daemon-status"),
    statusText: document.querySelector("#daemon-status .status-text"),
    refreshBtn: document.getElementById("refresh-btn"),
    themeToggle: document.getElementById("theme-toggle"),
    iconMoon: document.getElementById("theme-icon-moon"),
    iconSun: document.getElementById("theme-icon-sun"),
    npArtImg: document.getElementById("np-art-img"),
    npArtFallback: document.getElementById("np-art-fallback"),
    npSource: document.getElementById("np-source"),
    npState: document.getElementById("np-state"),
    npTitle: document.getElementById("np-title"),
    npArtist: document.getElementById("np-artist"),
    npProgressFill: document.getElementById("np-progress-fill"),
    npTime: document.getElementById("np-time"),
    statPlays: document.getElementById("stat-plays"),
    statTime: document.getElementById("stat-time"),
    statUnique: document.getElementById("stat-unique"),
    statSkips: document.getElementById("stat-skips"),
    sourceFilters: document.getElementById("source-filters"),
    topTracks: document.getElementById("top-tracks"),
    topArtists: document.getElementById("top-artists"),
    topSources: document.getElementById("top-sources"),
    skipShame: document.getElementById("skip-shame"),
    recentList: document.getElementById("recent-list"),
    tracksMeta: document.getElementById("tracks-meta"),
    artistsMeta: document.getElementById("artists-meta"),
    sourcesMeta: document.getElementById("sources-meta"),
    skipsMeta: document.getElementById("skips-meta"),
    recentMeta: document.getElementById("recent-meta"),
    notice: document.getElementById("notice"),
  };

  function applyTheme(theme) {
    const isDark = theme === "dark";
    if (isDark) {
      document.documentElement.setAttribute("data-theme", "dark");
    } else {
      document.documentElement.removeAttribute("data-theme");
    }
    els.iconMoon.toggleAttribute("hidden", isDark);
    els.iconSun.toggleAttribute("hidden", !isDark);
    try {
      localStorage.setItem(THEME_KEY, isDark ? "dark" : "light");
    } catch {
      // Ignore storage restrictions.
    }
  }

  function initTheme() {
    let saved = "light";
    try {
      const v = localStorage.getItem(THEME_KEY);
      if (v === "dark" || v === "light") saved = v;
    } catch {
      // Default to light.
    }
    applyTheme(saved);
  }

  function setStatus(mode, label) {
    els.status.classList.toggle("live", mode === "live");
    els.statusText.textContent = label;
  }

  function prettySource(raw) {
    if (!raw) return "Unknown";
    const lower = raw.toLowerCase();
    if (lower.includes("spotify")) return "Spotify";
    if (lower.includes("chrome")) return "Chrome";
    if (lower.includes("msedge") || lower.includes("edge")) return "Edge";
    if (lower.includes("firefox")) return "Firefox";
    if (lower.includes("brave")) return "Brave";
    if (lower.includes("vlc")) return "VLC";
    if (lower.includes("applemusic") || lower.includes("itunes")) return "Apple Music";
    if (lower.includes("foobar")) return "foobar2000";
    if (lower.includes("musicbee")) return "MusicBee";
    const cleaned = raw.replace(/\.exe$/i, "");
    return cleaned.length > 18 ? `${cleaned.slice(0, 17)}…` : cleaned;
  }

  function formatDuration(ms) {
    const totalSecs = Math.max(0, Math.floor((ms || 0) / 1000));
    const hours = Math.floor(totalSecs / 3600);
    const mins = Math.floor((totalSecs % 3600) / 60);
    const secs = totalSecs % 60;
    if (hours > 0) return `${hours}h ${mins}m`;
    if (mins > 0) return `${mins}m ${secs}s`;
    return `${secs}s`;
  }

  function formatDurationCompact(ms) {
    const totalSecs = Math.max(0, Math.floor((ms || 0) / 1000));
    const hours = Math.floor(totalSecs / 3600);
    const mins = Math.floor((totalSecs % 3600) / 60);
    if (hours > 0) return `${hours}h ${mins}m`;
    return `${mins}m`;
  }

  function formatClock(ms) {
    const totalSecs = Math.max(0, Math.floor((ms || 0) / 1000));
    const mins = Math.floor(totalSecs / 60);
    const secs = totalSecs % 60;
    return `${mins}:${String(secs).padStart(2, "0")}`;
  }

  function formatRelative(unixSecs) {
    const delta = Math.max(0, Math.floor(Date.now() / 1000) - unixSecs);
    if (delta < 45) return "just now";
    if (delta < 3600) return `${Math.floor(delta / 60)}m ago`;
    if (delta < 86400) return `${Math.floor(delta / 3600)}h ago`;
    return `${Math.floor(delta / 86400)}d ago`;
  }

  function initials(text) {
    const clean = (text || "").trim();
    if (!clean) return "•";
    const parts = clean.split(/\s+/).slice(0, 2);
    return parts.map((p) => p[0].toUpperCase()).join("");
  }

  function renderNowPlaying(np, pausedByDaemon) {
    state.nowPlaying = np || null;
    state.nowPlayingReceivedAt = performance.now();

    if (pausedByDaemon) {
      setStatus("paused", "Paused");
    }

    if (!np || !np.title) {
      els.npTitle.textContent = "Nothing playing";
      els.npArtist.textContent = "Play something on Spotify, YouTube, or any media app";
      els.npSource.hidden = true;
      els.npState.textContent = pausedByDaemon ? "Tracking paused" : "Idle";
      els.npState.classList.remove("inverted");
      els.npArtImg.hidden = true;
      els.npArtImg.removeAttribute("src");
      els.npArtFallback.hidden = false;
      els.npProgressFill.style.width = "0%";
      els.npTime.textContent = "0:00 / 0:00";
      return;
    }

    els.npTitle.textContent = np.title;
    const artistLine = np.album ? `${np.artist || "Unknown artist"} · ${np.album}` : np.artist || "Unknown artist";
    els.npArtist.textContent = artistLine;

    els.npSource.textContent = prettySource(np.source_app);
    els.npSource.hidden = false;

    const isPlaying = np.status === "playing";
    els.npState.textContent = isPlaying ? "Playing" : np.status === "paused" ? "Paused" : "Stopped";
    els.npState.classList.toggle("inverted", isPlaying);

    if (np.art_hash !== state.failedArtHash) {
      state.failedArtHash = null;
    }

    if (isValidArtHash(np.art_hash) && np.art_hash !== state.failedArtHash) {
      const nextSrc = `/art/${np.art_hash}`;
      if (els.npArtImg.getAttribute("src") !== nextSrc) {
        els.npArtImg.hidden = true;
        els.npArtFallback.hidden = false;
        els.npArtImg.src = nextSrc;
      }
      if (els.npArtImg.complete && els.npArtImg.naturalWidth > 0) {
        els.npArtImg.hidden = false;
        els.npArtFallback.hidden = true;
      }
    } else {
      els.npArtImg.hidden = true;
      els.npArtImg.removeAttribute("src");
      els.npArtFallback.hidden = false;
    }

    updateNowPlayingProgress();
  }

  function updateNowPlayingProgress() {
    const np = state.nowPlaying;
    if (!np) return;
    let extraMs = 0;
    if (np.status === "playing") {
      if (typeof np.updated_at_unix === "number" && np.updated_at_unix > 0) {
        extraMs = Math.max(0, Date.now() - np.updated_at_unix * 1000);
      } else {
        extraMs = Math.max(0, performance.now() - state.nowPlayingReceivedAt);
      }
    }
    const basePos = np.position_ms != null ? np.position_ms : np.listened_ms || 0;
    const dur = np.duration_ms || 0;
    const current = dur > 0 ? Math.min(dur, basePos + extraMs) : basePos + extraMs;

    if (dur > 0) {
      const pct = Math.min(100, Math.max(0, (current / dur) * 100));
      els.npProgressFill.style.width = `${pct.toFixed(1)}%`;
      els.npTime.textContent = `${formatClock(current)} / ${formatClock(dur)}`;
    } else {
      els.npProgressFill.style.width = "0%";
      els.npTime.textContent = `${formatClock(current)} / —`;
    }
  }

  function makeThumb(artHash, label, circular) {
    const box = document.createElement("div");
    box.className = circular ? "thumb circle" : "thumb";
    if (isValidArtHash(artHash)) {
      const img = document.createElement("img");
      img.src = `/art/${artHash}`;
      img.alt = "";
      img.loading = "lazy";
      img.addEventListener("error", () => {
        img.remove();
        box.textContent = initials(label);
      });
      box.appendChild(img);
    } else {
      box.textContent = initials(label);
    }
    return box;
  }

  function renderEmpty(container, text) {
    container.textContent = "";
    const li = document.createElement("li");
    li.className = "empty";
    li.textContent = text;
    container.appendChild(li);
  }

  function renderRankedList(container, rows, options) {
    if (!Array.isArray(rows) || rows.length === 0) {
      renderEmpty(container, options.empty);
      return;
    }

    container.textContent = "";
    const metricOf = (row) => {
      if (options.mode === "skips") return row.skip_count || 0;
      return state.sort === "duration" ? row.total_listened_ms || 0 : row.play_count || 0;
    };
    const maxVal = Math.max(1, ...rows.map(metricOf));

    rows.forEach((row, idx) => {
      const li = document.createElement("li");
      li.className = options.avatar ? "rank-item" : "rank-item no-avatar";

      const rank = document.createElement("span");
      rank.className = "rank-index";
      rank.textContent = String(idx + 1).padStart(2, "0");
      li.appendChild(rank);

      if (options.avatar) {
        li.appendChild(makeThumb(row.art_hash, row.label, options.avatar === "circle"));
      }

      const main = document.createElement("div");
      main.className = "rank-main";

      const title = document.createElement("div");
      title.className = "rank-title";
      title.textContent = options.formatLabel ? options.formatLabel(row.label) : row.label;
      main.appendChild(title);

      if (row.secondary) {
        const sub = document.createElement("div");
        sub.className = "rank-sub";
        sub.textContent = row.secondary;
        main.appendChild(sub);
      }

      const shareTrack = document.createElement("div");
      shareTrack.className = "share-track";
      const shareFill = document.createElement("div");
      shareFill.className = "share-fill";
      const pct = Math.max(4, (metricOf(row) / maxVal) * 100);
      shareFill.style.width = `${pct.toFixed(1)}%`;
      shareTrack.appendChild(shareFill);
      main.appendChild(shareTrack);

      li.appendChild(main);

      const metric = document.createElement("span");
      metric.className = "rank-metric";
      if (options.mode === "skips") {
        const s = row.skip_count || 0;
        metric.textContent = `${s} ${s === 1 ? "skip" : "skips"}`;
      } else if (state.sort === "duration") {
        metric.textContent = formatDuration(row.total_listened_ms || 0);
      } else {
        const p = row.play_count || 0;
        metric.textContent = `${p} ${p === 1 ? "play" : "plays"}`;
      }
      li.appendChild(metric);

      container.appendChild(li);
    });
  }

  function renderRecent(rows) {
    if (!Array.isArray(rows) || rows.length === 0) {
      renderEmpty(els.recentList, "Nothing logged in this range yet.");
      els.recentMeta.textContent = "";
      return;
    }

    els.recentList.textContent = "";
    els.recentMeta.textContent = `${rows.length} latest`;

    for (const row of rows) {
      const li = document.createElement("li");
      li.className = "recent-item";

      const badge = document.createElement("span");
      badge.className = row.outcome === "played" ? "pill soft-pill inverted recent-outcome" : "pill soft-pill recent-outcome";
      badge.textContent = row.outcome;

      const main = document.createElement("div");
      main.className = "recent-main";
      main.textContent = row.title;
      if (row.artist) {
        const sep = document.createElement("span");
        sep.className = "recent-artist";
        sep.textContent = ` · ${row.artist}`;
        main.appendChild(sep);
      }

      const src = document.createElement("span");
      src.className = "recent-source";
      src.textContent = prettySource(row.source_app);

      const when = document.createElement("span");
      when.className = "recent-when";
      when.textContent = `${formatDuration(row.listened_ms)} · ${formatRelative(row.ended_at_unix)}`;

      li.appendChild(badge);
      li.appendChild(main);
      li.appendChild(src);
      li.appendChild(when);
      els.recentList.appendChild(li);
    }
  }

  function renderSourceFilters(sources) {
    const normalized = Array.isArray(sources) ? sources : [];
    const same =
      normalized.length === state.availableSources.length &&
      normalized.every((s, i) => s === state.availableSources[i]);
    if (same && els.sourceFilters.childElementCount > 0) return;

    state.availableSources = normalized;
    els.sourceFilters.textContent = "";
    if (normalized.length <= 1) return;

    const addBtn = (value, label) => {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = state.source === value ? "source-btn active" : "source-btn";
      btn.textContent = label;
      btn.addEventListener("click", () => {
        state.source = value;
        els.sourceFilters.querySelectorAll(".source-btn").forEach((b) => {
          b.classList.toggle("active", b === btn);
        });
        refreshLeaderboard().catch(() => {});
      });
      els.sourceFilters.appendChild(btn);
    };

    addBtn("all", "All");
    for (const s of normalized) {
      addBtn(s, prettySource(s));
    }
  }

  async function refreshNowPlaying() {
    const res = await fetch("/api/now-playing", { cache: "no-store" });
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    const data = await res.json();
    renderNowPlaying(data.now_playing, Boolean(data.tracking_paused));
  }

  async function refreshLeaderboard() {
    const params = new URLSearchParams({
      range: state.range,
      rank_by: state.sort,
      limit: "10",
    });
    if (state.source && state.source !== "all") {
      params.set("source", state.source);
    }

    const res = await fetch(`/api/leaderboard?${params}`, { cache: "no-store" });
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    const data = await res.json();

    els.statPlays.textContent = String(data.total_plays || 0);
    els.statTime.textContent = formatDurationCompact(data.total_listened_ms || 0);
    els.statUnique.textContent = String(data.unique_tracks || 0);
    els.statSkips.textContent = String(data.total_skips || 0);

    els.tracksMeta.textContent = data.top_tracks?.length ? `${data.top_tracks.length}` : "";
    els.artistsMeta.textContent = data.top_artists?.length ? `${data.top_artists.length}` : "";
    els.sourcesMeta.textContent = data.top_sources?.length ? `${data.top_sources.length}` : "";
    els.skipsMeta.textContent = data.skip_shame?.length ? `${data.skip_shame.length}` : "";

    renderSourceFilters(data.available_sources);

    renderRankedList(els.topTracks, data.top_tracks, {
      avatar: "square",
      empty: "No tracks in this time range.",
    });
    renderRankedList(els.topArtists, data.top_artists, {
      avatar: "circle",
      empty: "No artists in this time range.",
    });
    renderRankedList(els.topSources, data.top_sources, {
      avatar: null,
      formatLabel: prettySource,
      empty: "No sources in this time range.",
    });
    renderRankedList(els.skipShame, data.skip_shame, {
      avatar: "square",
      mode: "skips",
      empty: "Zero skips. Suspiciously disciplined.",
    });
    renderRecent(data.recent_plays);
  }

  async function refreshAll() {
    try {
      await Promise.all([refreshNowPlaying(), refreshLeaderboard()]);
      if (state.eventSource && state.eventSource.readyState === EventSource.OPEN) {
        setStatus("live", "Live");
      } else {
        setStatus("connected", "Connected");
      }
      els.notice.textContent = "Local-only · 127.0.0.1 · Zero cloud sync";
    } catch {
      setStatus("offline", "Offline");
      els.notice.textContent = "Cannot reach local TUMAA daemon on 127.0.0.1.";
    }
  }

  function connectEvents() {
    if (typeof EventSource === "undefined") return;
    if (state.eventSource) state.eventSource.close();

    const es = new EventSource("/api/events/stream");
    state.eventSource = es;

    es.onopen = () => {
      setStatus("live", "Live");
    };

    es.onmessage = (event) => {
      try {
        const msg = JSON.parse(event.data);
        if (msg.kind === "now_playing") {
          renderNowPlaying(msg.state, false);
        } else if (msg.kind === "session_recorded") {
          refreshLeaderboard().catch(() => {});
        } else if (msg.kind === "resync") {
          refreshAll();
        }
      } catch {
        // Ignore malformed SSE payload.
      }
    };

    es.onerror = () => {
      setStatus("offline", "Reconnecting");
    };
  }

  document.querySelectorAll("[data-range]").forEach((btn) => {
    btn.addEventListener("click", () => {
      document.querySelectorAll("[data-range]").forEach((b) => b.classList.remove("active"));
      btn.classList.add("active");
      state.range = btn.dataset.range;
      refreshLeaderboard().catch(() => {});
    });
  });

  document.querySelectorAll("[data-sort]").forEach((btn) => {
    btn.addEventListener("click", () => {
      document.querySelectorAll("[data-sort]").forEach((b) => b.classList.remove("active"));
      btn.classList.add("active");
      state.sort = btn.dataset.sort;
      refreshLeaderboard().catch(() => {});
    });
  });

  els.npArtImg.addEventListener("load", () => {
    if (els.npArtImg.getAttribute("src")) {
      els.npArtImg.hidden = false;
      els.npArtFallback.hidden = true;
    }
  });

  els.npArtImg.addEventListener("error", () => {
    state.failedArtHash = state.nowPlaying?.art_hash || null;
    els.npArtImg.hidden = true;
    els.npArtImg.removeAttribute("src");
    els.npArtFallback.hidden = false;
  });

  els.refreshBtn.addEventListener("click", () => {
    refreshAll();
  });

  els.themeToggle.addEventListener("click", () => {
    const isDark = document.documentElement.getAttribute("data-theme") === "dark";
    applyTheme(isDark ? "light" : "dark");
  });

  initTheme();
  refreshAll();
  connectEvents();
  setInterval(updateNowPlayingProgress, 1000);
})();
