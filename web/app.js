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
    trackingPaused: false,
    connected: false,
    sseOpen: false,
    manageTab: "sources",
    mergeSource: null,
    mergeSearchTimer: null,
    toastTimer: null,
    toastActionHandler: null,
    toastDurationMs: 0,
    toastHovered: false,
    leaderboardReqId: 0,
    mergeReqId: 0,
    lastFocused: null,
  };

  const els = {
    status: document.getElementById("daemon-status"),
    statusText: document.querySelector("#daemon-status .status-text"),
    pauseToggleBtn: document.getElementById("pause-toggle-btn"),
    manageBtn: document.getElementById("manage-btn"),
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
    manageModal: document.getElementById("manage-modal"),
    manageCloseBtn: document.getElementById("manage-close-btn"),
    manageTabSources: document.getElementById("manage-tab-sources"),
    manageTabHygiene: document.getElementById("manage-tab-hygiene"),
    manageTabExport: document.getElementById("manage-tab-export"),
    rulesList: document.getElementById("rules-list"),
    addRuleForm: document.getElementById("add-rule-form"),
    addRuleApp: document.getElementById("add-rule-app"),
    addRuleSubmit: document.getElementById("add-rule-submit"),
    ignoredTracksList: document.getElementById("ignored-tracks-list"),
    mergedTracksList: document.getElementById("merged-tracks-list"),
    exportEventsCount: document.getElementById("export-events-count"),
    exportTracksCount: document.getElementById("export-tracks-count"),
    mergeModal: document.getElementById("merge-modal"),
    mergeCloseBtn: document.getElementById("merge-close-btn"),
    mergeCancelBtn: document.getElementById("merge-cancel-btn"),
    mergeSourceLabel: document.getElementById("merge-source-label"),
    mergeSearchInput: document.getElementById("merge-search-input"),
    mergeCandidates: document.getElementById("merge-candidates"),
    toast: document.getElementById("toast"),
    toastMessage: document.getElementById("toast-message"),
    toastAction: document.getElementById("toast-action"),
  };

  async function apiJson(method, url, body) {
    const headers = { "X-Tumaa-Request": "1" };
    const init = { method, headers, cache: "no-store" };
    if (body !== undefined) {
      headers["Content-Type"] = "application/json";
      init.body = JSON.stringify(body);
    }
    const res = await fetch(url, init);
    if (!res.ok) {
      const text = await res.text().catch(() => "");
      throw new Error(text.trim() || `HTTP ${res.status}`);
    }
    const ct = res.headers.get("content-type") || "";
    if (ct.includes("application/json")) {
      return res.json();
    }
    return null;
  }

  function scheduleToastDismiss() {
    if (state.toastTimer) {
      clearTimeout(state.toastTimer);
      state.toastTimer = null;
    }
    if (state.toastHovered || els.toast.hidden) return;
    state.toastTimer = setTimeout(() => {
      els.toast.hidden = true;
      state.toastActionHandler = null;
      state.toastTimer = null;
    }, state.toastDurationMs);
  }

  function showToast(message, actionLabel, onAction) {
    if (state.toastTimer) {
      clearTimeout(state.toastTimer);
      state.toastTimer = null;
    }
    els.toastMessage.textContent = message;
    if (actionLabel && typeof onAction === "function") {
      state.toastActionHandler = onAction;
      els.toastAction.textContent = actionLabel;
      els.toastAction.hidden = false;
      state.toastDurationMs = 6000;
    } else {
      state.toastActionHandler = null;
      els.toastAction.hidden = true;
      state.toastDurationMs = 3200;
    }
    els.toast.hidden = false;
    scheduleToastDismiss();
  }

  function activeModal() {
    if (!els.mergeModal.hidden) return els.mergeModal;
    if (!els.manageModal.hidden) return els.manageModal;
    return null;
  }

  function trapFocus(ev, modal) {
    if (ev.key !== "Tab" || !modal) return;
    const focusables = Array.from(
      modal.querySelectorAll('a[href], button:not([disabled]), input:not([disabled]), [tabindex]:not([tabindex="-1"])')
    ).filter((el) => el.offsetParent !== null);
    if (focusables.length === 0) return;
    const first = focusables[0];
    const last = focusables[focusables.length - 1];
    if (ev.shiftKey && document.activeElement === first) {
      ev.preventDefault();
      last.focus();
    } else if (!ev.shiftKey && document.activeElement === last) {
      ev.preventDefault();
      first.focus();
    }
  }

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

  function updateStatusUi() {
    els.pauseToggleBtn.textContent = state.trackingPaused ? "Resume" : "Pause";
    els.pauseToggleBtn.classList.toggle("is-active", state.trackingPaused);
    els.pauseToggleBtn.setAttribute("aria-pressed", String(state.trackingPaused));

    if (!state.connected) {
      setStatus("offline", state.eventSource ? "Reconnecting" : "Offline");
    } else if (state.trackingPaused) {
      setStatus("paused", "Paused");
    } else if (state.sseOpen) {
      setStatus("live", "Live");
    } else {
      setStatus("connected", "Connected");
    }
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
    if (typeof pausedByDaemon === "boolean") {
      state.trackingPaused = pausedByDaemon;
      updateStatusUi();
    }

    if (!np || !np.title) {
      els.npTitle.textContent = "Nothing playing";
      els.npArtist.textContent = "Play something on Spotify, YouTube, or any media app";
      els.npSource.hidden = true;
      els.npState.textContent = state.trackingPaused ? "Tracking paused" : "Idle";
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
      extraMs = Math.max(0, performance.now() - state.nowPlayingReceivedAt);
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
      const hasActions = Boolean(options.trackActions && row.track_id != null);
      const li = document.createElement("li");
      if (hasActions) {
        li.className = "rank-item has-actions";
      } else {
        li.className = options.avatar ? "rank-item" : "rank-item no-avatar";
      }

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

      if (hasActions) {
        const actions = document.createElement("div");
        actions.className = "row-actions";

        const mergeBtn = document.createElement("button");
        mergeBtn.type = "button";
        mergeBtn.className = "row-action-btn";
        mergeBtn.textContent = "Merge";
        mergeBtn.setAttribute("aria-label", `Merge ${row.label} into another track`);
        mergeBtn.title = `Merge "${row.label}" into another track`;
        mergeBtn.addEventListener("click", () => {
          openMergeModal({
            id: row.track_id,
            title: row.label,
            artist: row.secondary || "",
          });
        });

        const hideBtn = document.createElement("button");
        hideBtn.type = "button";
        hideBtn.className = "row-action-btn";
        hideBtn.textContent = "Hide";
        hideBtn.setAttribute("aria-label", `Hide ${row.label} from leaderboards`);
        hideBtn.title = `Hide "${row.label}" from leaderboards`;
        hideBtn.addEventListener("click", () => {
          hideTrackWithUndo(row.track_id, row.label);
        });

        actions.appendChild(mergeBtn);
        actions.appendChild(hideBtn);
        li.appendChild(actions);
      }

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
    if (state.source !== "all" && !normalized.includes(state.source)) {
      state.source = "all";
      state.availableSources = normalized;
      refreshLeaderboard().catch(() => {});
    }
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
      const active = state.source === value;
      btn.className = active ? "source-btn active" : "source-btn";
      btn.setAttribute("aria-pressed", String(active));
      btn.textContent = label;
      btn.addEventListener("click", () => {
        state.source = value;
        els.sourceFilters.querySelectorAll(".source-btn").forEach((b) => {
          const isAct = b === btn;
          b.classList.toggle("active", isAct);
          b.setAttribute("aria-pressed", String(isAct));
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

  async function hideTrackWithUndo(trackId, label) {
    try {
      await apiJson("POST", `/api/tracks/${trackId}/ignore`, { ignored: true });
      await refreshLeaderboard();
      showToast(`Hidden "${label}" from leaderboards`, "Undo", async () => {
        try {
          await apiJson("POST", `/api/tracks/${trackId}/ignore`, { ignored: false });
          await refreshLeaderboard();
          showToast(`Restored "${label}"`);
        } catch (err) {
          showToast(`Restore failed: ${err.message}`);
        }
      });
    } catch (err) {
      showToast(`Hide failed: ${err.message}`);
    }
  }

  function openMergeModal(sourceTrack) {
    state.lastFocused = document.activeElement;
    state.mergeSource = sourceTrack;
    const label = sourceTrack.artist ? `${sourceTrack.title} · ${sourceTrack.artist}` : sourceTrack.title;
    els.mergeSourceLabel.textContent = label;
    els.mergeSearchInput.value = "";
    els.mergeModal.hidden = false;
    loadMergeCandidates("").catch(() => {});
    setTimeout(() => els.mergeSearchInput.focus(), 0);
  }

  function closeMergeModal() {
    if (state.mergeSearchTimer) {
      clearTimeout(state.mergeSearchTimer);
      state.mergeSearchTimer = null;
    }
    els.mergeModal.hidden = true;
    state.mergeSource = null;
    if (state.lastFocused && typeof state.lastFocused.focus === "function") {
      state.lastFocused.focus();
      state.lastFocused = null;
    }
  }

  async function loadMergeCandidates(query) {
    const source = state.mergeSource;
    if (!source) return;
    const reqId = ++state.mergeReqId;
    const params = new URLSearchParams({ limit: "150" });
    if (query.trim()) params.set("q", query.trim());
    const res = await fetch(`/api/tracks?${params}`, { cache: "no-store" });
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    const tracks = await res.json();
    if (reqId !== state.mergeReqId || !state.mergeSource) return;
    const candidates = (Array.isArray(tracks) ? tracks : []).filter(
      (t) => state.mergeSource && t.id !== state.mergeSource.id
    );

    els.mergeCandidates.textContent = "";
    if (candidates.length === 0) {
      renderEmpty(els.mergeCandidates, "No matching target tracks.");
      return;
    }

    for (const target of candidates) {
      const li = document.createElement("li");
      li.className = "merge-option";

      const info = document.createElement("div");
      info.className = "hygiene-row-main";
      const tTitle = document.createElement("div");
      tTitle.className = "hygiene-row-title";
      tTitle.textContent = target.title;
      const tSub = document.createElement("div");
      tSub.className = "hygiene-row-sub";
      tSub.textContent = target.artist || "Unknown artist";
      info.appendChild(tTitle);
      info.appendChild(tSub);

      const pickBtn = document.createElement("button");
      pickBtn.type = "button";
      pickBtn.className = "pill action-pill";
      pickBtn.textContent = "Merge here";
      pickBtn.addEventListener("click", async () => {
        const currentSource = state.mergeSource;
        if (!currentSource) return;
        pickBtn.disabled = true;
        try {
          await apiJson("POST", "/api/tracks/merge", {
            source_track_id: currentSource.id,
            target_track_id: target.id,
          });
          if (!els.mergeModal.hidden) closeMergeModal();
          await refreshLeaderboard();
          showToast(`Merged "${currentSource.title}" into "${target.title}"`);
        } catch (err) {
          pickBtn.disabled = false;
          showToast(`Merge failed: ${err.message}`);
        }
      });

      li.appendChild(info);
      li.appendChild(pickBtn);
      els.mergeCandidates.appendChild(li);
    }
  }

  function openManageModal(tab) {
    state.lastFocused = document.activeElement;
    els.manageModal.hidden = false;
    switchManageTab(tab || state.manageTab || "sources");
    setTimeout(() => els.manageCloseBtn.focus(), 0);
  }

  function closeManageModal() {
    els.manageModal.hidden = true;
    if (state.lastFocused && typeof state.lastFocused.focus === "function") {
      state.lastFocused.focus();
      state.lastFocused = null;
    }
  }

  function switchManageTab(tab) {
    state.manageTab = tab;
    document.querySelectorAll("[data-manage-tab]").forEach((btn) => {
      const active = btn.dataset.manageTab === tab;
      btn.classList.toggle("active", active);
      btn.setAttribute("aria-selected", String(active));
      btn.setAttribute("tabindex", active ? "0" : "-1");
    });
    els.manageTabSources.hidden = tab !== "sources";
    els.manageTabHygiene.hidden = tab !== "hygiene";
    els.manageTabExport.hidden = tab !== "export";
    refreshActiveManageTab();
  }

  function refreshActiveManageTab(fromSse) {
    if (els.manageModal.hidden) return;
    if (state.manageTab === "sources") {
      if (fromSse && els.rulesList.contains(document.activeElement)) return;
      loadRulesTab().catch((err) => showToast(`Failed to load rules: ${err.message}`));
    } else if (state.manageTab === "hygiene") {
      loadHygieneTab().catch((err) => showToast(`Failed to load tracks: ${err.message}`));
    } else if (state.manageTab === "export") {
      loadExportTab().catch((err) => showToast(`Failed to load stats: ${err.message}`));
    }
  }

  function createRuleCard(sourceApp, existingRule) {
    const card = document.createElement("div");
    card.className = "rule-card";

    const top = document.createElement("div");
    top.className = "rule-top";
    const appInfo = document.createElement("div");
    appInfo.className = "rule-app-info";
    const appName = document.createElement("span");
    appName.className = "rule-app-name";
    appName.textContent = prettySource(sourceApp);
    const appRaw = document.createElement("span");
    appRaw.className = "rule-app-raw";
    appRaw.textContent = sourceApp;
    appInfo.appendChild(appName);
    appInfo.appendChild(appRaw);

    let selectedMode = existingRule ? existingRule.mode : "track";
    const seg = document.createElement("div");
    seg.className = "segmented";
    const modeButtons = [];
    for (const [val, label] of [
      ["track", "Track"],
      ["filter", "Filter"],
      ["ignore", "Ignore"],
    ]) {
      const b = document.createElement("button");
      b.type = "button";
      b.className = selectedMode === val ? "seg-btn active" : "seg-btn";
      b.setAttribute("aria-pressed", String(selectedMode === val));
      b.textContent = label;
      b.addEventListener("click", () => {
        selectedMode = val;
        modeButtons.forEach((btn) => {
          const isAct = btn === b;
          btn.classList.toggle("active", isAct);
          btn.setAttribute("aria-pressed", String(isAct));
        });
        boundsWrap.hidden = val !== "filter";
      });
      modeButtons.push(b);
      seg.appendChild(b);
    }

    top.appendChild(appInfo);
    top.appendChild(seg);
    card.appendChild(top);

    const controls = document.createElement("div");
    controls.className = "rule-controls";

    const boundsWrap = document.createElement("div");
    boundsWrap.className = "rule-bounds";
    boundsWrap.hidden = selectedMode !== "filter";

    const minLabel = document.createElement("span");
    minLabel.textContent = "Min s";
    const minInput = document.createElement("input");
    minInput.type = "number";
    minInput.min = "0";
    minInput.max = "86400";
    minInput.placeholder = "0";
    minInput.setAttribute("aria-label", `${prettySource(sourceApp)} minimum duration in seconds`);
    minInput.className = "text-input num-input";
    if (existingRule && existingRule.min_duration_secs != null) {
      minInput.value = String(existingRule.min_duration_secs);
    }

    const maxLabel = document.createElement("span");
    maxLabel.textContent = "Max s";
    const maxInput = document.createElement("input");
    maxInput.type = "number";
    maxInput.min = "1";
    maxInput.max = "86400";
    maxInput.placeholder = "900";
    maxInput.setAttribute("aria-label", `${prettySource(sourceApp)} maximum duration in seconds`);
    maxInput.className = "text-input num-input";
    if (existingRule && existingRule.max_duration_secs != null) {
      maxInput.value = String(existingRule.max_duration_secs);
    }

    boundsWrap.appendChild(minLabel);
    boundsWrap.appendChild(minInput);
    boundsWrap.appendChild(maxLabel);
    boundsWrap.appendChild(maxInput);

    const btns = document.createElement("div");
    btns.className = "rule-btns";

    const saveBtn = document.createElement("button");
    saveBtn.type = "button";
    saveBtn.className = "pill action-pill";
    saveBtn.textContent = "Save";
    saveBtn.addEventListener("click", async () => {
      const payload = {
        source_app: sourceApp,
        mode: selectedMode,
        min_duration_secs: null,
        max_duration_secs: null,
      };
      if (selectedMode === "filter") {
        if (minInput.value.trim() !== "") {
          const v = Number(minInput.value.trim());
          if (!Number.isInteger(v) || v < 0 || v > 86400) {
            showToast("Min seconds must be an integer between 0 and 86400");
            return;
          }
          payload.min_duration_secs = v;
        }
        if (maxInput.value.trim() !== "") {
          const v = Number(maxInput.value.trim());
          if (!Number.isInteger(v) || v < 1 || v > 86400) {
            showToast("Max seconds must be an integer between 1 and 86400");
            return;
          }
          payload.max_duration_secs = v;
        }
        if (
          payload.min_duration_secs != null &&
          payload.max_duration_secs != null &&
          payload.max_duration_secs < payload.min_duration_secs
        ) {
          showToast("Max seconds must be >= min seconds");
          return;
        }
      }

      saveBtn.disabled = true;
      try {
        await apiJson("PUT", "/api/rules", payload);
        showToast(`Saved rule for ${prettySource(sourceApp)}`);
        await loadRulesTab();
      } catch (err) {
        showToast(`Save failed: ${err.message}`);
      } finally {
        saveBtn.disabled = false;
      }
    });
    btns.appendChild(saveBtn);

    if (existingRule) {
      const resetBtn = document.createElement("button");
      resetBtn.type = "button";
      resetBtn.className = "pill action-pill";
      resetBtn.textContent = "Reset";
      resetBtn.addEventListener("click", async () => {
        resetBtn.disabled = true;
        try {
          await apiJson("DELETE", `/api/rules?source_app=${encodeURIComponent(sourceApp)}`);
          showToast(`Reset rule for ${prettySource(sourceApp)}`);
          await loadRulesTab();
        } catch (err) {
          showToast(`Reset failed: ${err.message}`);
          resetBtn.disabled = false;
        }
      });
      btns.appendChild(resetBtn);
    }

    controls.appendChild(boundsWrap);
    controls.appendChild(btns);
    card.appendChild(controls);
    return card;
  }

  async function loadRulesTab() {
    const res = await fetch("/api/rules", { cache: "no-store" });
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    const rules = await res.json();
    const byApp = new Map();
    for (const r of Array.isArray(rules) ? rules : []) {
      byApp.set(r.source_app, r);
    }
    const allApps = new Set([...state.availableSources, ...byApp.keys()]);
    const sorted = Array.from(allApps).sort((a, b) => a.toLowerCase().localeCompare(b.toLowerCase()));

    els.rulesList.textContent = "";
    if (sorted.length === 0) {
      const empty = document.createElement("div");
      empty.className = "empty";
      empty.textContent = "No apps seen yet. Add a rule below or play something first.";
      els.rulesList.appendChild(empty);
      return;
    }

    for (const app of sorted) {
      els.rulesList.appendChild(createRuleCard(app, byApp.get(app) || null));
    }
  }

  async function loadHygieneTab() {
    const [ignoredRes, mergedRes] = await Promise.all([
      fetch("/api/tracks/ignored", { cache: "no-store" }),
      fetch("/api/tracks/merged", { cache: "no-store" }),
    ]);
    if (!ignoredRes.ok || !mergedRes.ok) throw new Error("Failed to load library lists");
    const ignored = await ignoredRes.json();
    const merged = await mergedRes.json();

    els.ignoredTracksList.textContent = "";
    if (!Array.isArray(ignored) || ignored.length === 0) {
      renderEmpty(els.ignoredTracksList, "No hidden tracks.");
    } else {
      for (const track of ignored) {
        const li = document.createElement("li");
        li.className = "hygiene-row";
        const main = document.createElement("div");
        main.className = "hygiene-row-main";
        const title = document.createElement("span");
        title.className = "hygiene-row-title";
        title.textContent = track.title;
        const sub = document.createElement("span");
        sub.className = "hygiene-row-sub";
        sub.textContent = track.artist || "Unknown artist";
        main.appendChild(title);
        main.appendChild(sub);

        const restoreBtn = document.createElement("button");
        restoreBtn.type = "button";
        restoreBtn.className = "pill action-pill";
        restoreBtn.textContent = "Restore";
        restoreBtn.addEventListener("click", async () => {
          restoreBtn.disabled = true;
          try {
            await apiJson("POST", `/api/tracks/${track.id}/ignore`, { ignored: false });
            showToast(`Restored "${track.title}"`);
            await Promise.all([loadHygieneTab(), refreshLeaderboard()]);
          } catch (err) {
            showToast(`Restore failed: ${err.message}`);
            restoreBtn.disabled = false;
          }
        });

        li.appendChild(main);
        li.appendChild(restoreBtn);
        els.ignoredTracksList.appendChild(li);
      }
    }

    els.mergedTracksList.textContent = "";
    if (!Array.isArray(merged) || merged.length === 0) {
      renderEmpty(els.mergedTracksList, "No merged tracks.");
    } else {
      for (const pair of merged) {
        const li = document.createElement("li");
        li.className = "hygiene-row";
        const main = document.createElement("div");
        main.className = "hygiene-row-main";
        const title = document.createElement("span");
        title.className = "hygiene-row-title";
        title.textContent = `${pair.source_title} -> ${pair.target_title}`;
        const sub = document.createElement("span");
        sub.className = "hygiene-row-sub";
        sub.textContent = `${pair.source_artist || "Unknown"} into ${pair.target_artist || "Unknown"}`;
        main.appendChild(title);
        main.appendChild(sub);

        const unmergeBtn = document.createElement("button");
        unmergeBtn.type = "button";
        unmergeBtn.className = "pill action-pill";
        unmergeBtn.textContent = "Unmerge";
        unmergeBtn.addEventListener("click", async () => {
          unmergeBtn.disabled = true;
          try {
            await apiJson("POST", `/api/tracks/${pair.source_id}/unmerge`);
            showToast(`Unmerged "${pair.source_title}"`);
            await Promise.all([loadHygieneTab(), refreshLeaderboard()]);
          } catch (err) {
            showToast(`Unmerge failed: ${err.message}`);
            unmergeBtn.disabled = false;
          }
        });

        li.appendChild(main);
        li.appendChild(unmergeBtn);
        els.mergedTracksList.appendChild(li);
      }
    }
  }

  async function loadExportTab() {
    const res = await fetch("/api/health", { cache: "no-store" });
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    const data = await res.json();
    els.exportEventsCount.textContent = String(data.events_logged || 0);
    els.exportTracksCount.textContent = String(data.tracks_count || 0);
  }

  async function refreshNowPlaying() {
    const res = await fetch("/api/now-playing", { cache: "no-store" });
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    const data = await res.json();
    renderNowPlaying(data.now_playing, Boolean(data.tracking_paused));
  }

  async function refreshLeaderboard() {
    const reqId = ++state.leaderboardReqId;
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
    if (reqId !== state.leaderboardReqId) return;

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
      trackActions: true,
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
      trackActions: true,
      empty: "Zero skips. Suspiciously disciplined.",
    });
    renderRecent(data.recent_plays);
  }

  async function refreshAll() {
    try {
      await Promise.all([refreshNowPlaying(), refreshLeaderboard()]);
      state.connected = true;
      updateStatusUi();
      els.notice.textContent = "Local-only · 127.0.0.1 · Zero cloud sync";
    } catch {
      state.connected = false;
      updateStatusUi();
      els.notice.textContent = "Cannot reach local TUMAA daemon on 127.0.0.1.";
    }
  }

  function connectEvents() {
    if (typeof EventSource === "undefined") return;
    if (state.eventSource) state.eventSource.close();

    const es = new EventSource("/api/events/stream");
    state.eventSource = es;

    es.onopen = () => {
      state.connected = true;
      state.sseOpen = true;
      updateStatusUi();
    };

    es.onmessage = (event) => {
      try {
        const msg = JSON.parse(event.data);
        if (msg.kind === "now_playing") {
          renderNowPlaying(msg.state);
        } else if (msg.kind === "session_recorded") {
          refreshLeaderboard().catch(() => {});
        } else if (msg.kind === "library_changed") {
          refreshLeaderboard().catch(() => {});
          refreshActiveManageTab(true);
        } else if (msg.kind === "tracking_state") {
          state.trackingPaused = Boolean(msg.paused);
          updateStatusUi();
          if (!state.nowPlaying) {
            els.npState.textContent = state.trackingPaused ? "Tracking paused" : "Idle";
          }
        } else if (msg.kind === "resync") {
          refreshAll();
        }
      } catch {
        // Ignore malformed SSE payload.
      }
    };

    es.onerror = () => {
      state.sseOpen = false;
      updateStatusUi();
      if (state.connected && !state.trackingPaused) {
        setStatus("offline", "Reconnecting");
      }
    };
  }

  document.querySelectorAll("[data-range]").forEach((btn) => {
    btn.addEventListener("click", () => {
      document.querySelectorAll("[data-range]").forEach((b) => {
        const isAct = b === btn;
        b.classList.toggle("active", isAct);
        b.setAttribute("aria-pressed", String(isAct));
      });
      state.range = btn.dataset.range;
      refreshLeaderboard().catch(() => {});
    });
  });

  document.querySelectorAll("[data-sort]").forEach((btn) => {
    btn.addEventListener("click", () => {
      document.querySelectorAll("[data-sort]").forEach((b) => {
        const isAct = b === btn;
        b.classList.toggle("active", isAct);
        b.setAttribute("aria-pressed", String(isAct));
      });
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

  els.pauseToggleBtn.addEventListener("click", async () => {
    const nextPaused = !state.trackingPaused;
    els.pauseToggleBtn.disabled = true;
    try {
      const data = await apiJson("POST", "/api/control/pause", { paused: nextPaused });
      state.trackingPaused = Boolean(data.tracking_paused);
      updateStatusUi();
      showToast(state.trackingPaused ? "Tracking paused" : "Tracking resumed");
    } catch (err) {
      showToast(`Failed to toggle tracking: ${err.message}`);
    } finally {
      els.pauseToggleBtn.disabled = false;
    }
  });

  els.manageBtn.addEventListener("click", () => openManageModal(state.manageTab));
  els.manageCloseBtn.addEventListener("click", closeManageModal);
  els.manageModal.addEventListener("click", (ev) => {
    if (ev.target === els.manageModal) closeManageModal();
  });

  const manageTabButtons = Array.from(document.querySelectorAll("[data-manage-tab]"));
  manageTabButtons.forEach((btn, idx) => {
    btn.addEventListener("click", () => switchManageTab(btn.dataset.manageTab));
    btn.addEventListener("keydown", (ev) => {
      if (ev.key !== "ArrowLeft" && ev.key !== "ArrowRight") return;
      ev.preventDefault();
      const step = ev.key === "ArrowRight" ? 1 : -1;
      const next = manageTabButtons[(idx + step + manageTabButtons.length) % manageTabButtons.length];
      switchManageTab(next.dataset.manageTab);
      next.focus();
    });
  });

  els.addRuleForm.addEventListener("submit", async (ev) => {
    ev.preventDefault();
    const app = els.addRuleApp.value.trim();
    if (!app) return;
    els.addRuleSubmit.disabled = true;
    try {
      await apiJson("PUT", "/api/rules", {
        source_app: app,
        mode: "ignore",
        min_duration_secs: null,
        max_duration_secs: null,
      });
      els.addRuleApp.value = "";
      showToast(`Added rule for ${prettySource(app)}`);
      await loadRulesTab();
    } catch (err) {
      showToast(`Add rule failed: ${err.message}`);
    } finally {
      els.addRuleSubmit.disabled = false;
    }
  });

  els.mergeCloseBtn.addEventListener("click", closeMergeModal);
  els.mergeCancelBtn.addEventListener("click", closeMergeModal);
  els.mergeModal.addEventListener("click", (ev) => {
    if (ev.target === els.mergeModal) closeMergeModal();
  });

  els.mergeSearchInput.addEventListener("input", () => {
    if (state.mergeSearchTimer) clearTimeout(state.mergeSearchTimer);
    const val = els.mergeSearchInput.value;
    state.mergeSearchTimer = setTimeout(() => {
      loadMergeCandidates(val).catch(() => {});
    }, 150);
  });

  els.toast.addEventListener("mouseenter", () => {
    state.toastHovered = true;
    if (state.toastTimer) {
      clearTimeout(state.toastTimer);
      state.toastTimer = null;
    }
  });
  els.toast.addEventListener("mouseleave", () => {
    state.toastHovered = false;
    scheduleToastDismiss();
  });
  els.toast.addEventListener("focusin", () => {
    state.toastHovered = true;
    if (state.toastTimer) {
      clearTimeout(state.toastTimer);
      state.toastTimer = null;
    }
  });
  els.toast.addEventListener("focusout", () => {
    state.toastHovered = false;
    scheduleToastDismiss();
  });

  els.toastAction.addEventListener("click", () => {
    const fn = state.toastActionHandler;
    state.toastActionHandler = null;
    if (state.toastTimer) {
      clearTimeout(state.toastTimer);
      state.toastTimer = null;
    }
    els.toast.hidden = true;
    if (fn) fn();
  });

  document.addEventListener("keydown", (ev) => {
    const open = activeModal();
    if (!open) return;
    if (ev.key === "Escape") {
      if (open === els.mergeModal) {
        closeMergeModal();
      } else {
        closeManageModal();
      }
      return;
    }
    trapFocus(ev, open);
  });

  initTheme();
  refreshAll();
  connectEvents();
  setInterval(updateNowPlayingProgress, 1000);
})();
