(() => {
  const state = {
    range: "today",
    sort: "plays",
  };

  const els = {
    status: document.getElementById("daemon-status"),
    statusText: document.querySelector("#daemon-status .status-text"),
    npTitle: document.getElementById("np-title"),
    npArtist: document.getElementById("np-artist"),
    npSource: document.getElementById("np-source"),
    topTracks: document.getElementById("top-tracks"),
    topArtists: document.getElementById("top-artists"),
    topSources: document.getElementById("top-sources"),
    skipShame: document.getElementById("skip-shame"),
    notice: document.getElementById("notice"),
  };

  function setStatus(online, label) {
    els.status.classList.toggle("status-online", online);
    els.status.classList.toggle("status-offline", !online);
    els.statusText.textContent = label;
  }

  function renderList(container, rows, emptyMessage) {
    container.textContent = "";
    if (!Array.isArray(rows) || rows.length === 0) {
      const li = document.createElement("li");
      li.className = "empty";
      li.textContent = emptyMessage;
      container.appendChild(li);
      return;
    }

    for (const row of rows) {
      const li = document.createElement("li");
      const label = document.createElement("span");
      label.textContent = row.secondary ? `${row.label} — ${row.secondary}` : row.label;

      const value = document.createElement("span");
      value.className = "rank-value";
      value.textContent =
        state.sort === "duration"
          ? formatDuration(row.total_listened_ms || 0)
          : `${row.play_count || 0} plays`;

      li.appendChild(label);
      li.appendChild(value);
      container.appendChild(li);
    }
  }

  function formatDuration(ms) {
    const totalSecs = Math.floor(ms / 1000);
    const mins = Math.floor(totalSecs / 60);
    const secs = totalSecs % 60;
    if (mins >= 60) {
      const hours = Math.floor(mins / 60);
      return `${hours}h ${mins % 60}m`;
    }
    return `${mins}m ${secs}s`;
  }

  async function refreshNowPlaying() {
    const res = await fetch("/api/now-playing", { cache: "no-store" });
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    const data = await res.json();
    if (!data || !data.title) {
      els.npTitle.textContent = "Nothing playing";
      els.npArtist.textContent = "Waiting for an active media session";
      els.npSource.textContent = "—";
      return;
    }
    els.npTitle.textContent = data.title;
    els.npArtist.textContent = data.artist || "Unknown artist";
    els.npSource.textContent = data.source_app || "Unknown source";
  }

  async function refreshLeaderboard() {
    const params = new URLSearchParams({
      range: state.range,
      rank_by: state.sort,
    });
    const res = await fetch(`/api/leaderboard?${params}`, { cache: "no-store" });
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    const data = await res.json();
    renderList(els.topTracks, data.top_tracks, "No tracks in this time range.");
    renderList(els.topArtists, data.top_artists, "No artists in this time range.");
    renderList(els.topSources, data.top_sources, "No sources in this time range.");
    renderList(els.skipShame, data.skip_shame, "No skips recorded in this range.");
  }

  async function refreshAll() {
    try {
      await Promise.all([refreshNowPlaying(), refreshLeaderboard()]);
      setStatus(true, "Connected");
      els.notice.textContent = "100% local · Bound to 127.0.0.1 · Live API connected";
    } catch {
      setStatus(false, "Scaffold mode");
      els.notice.textContent =
        "Dashboard scaffold loaded — local HTTP API is not wired yet (planned in Phase 2).";
    }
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

  refreshAll();
})();
