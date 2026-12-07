// Popup logic. No dependencies: talks to the Rust core through the Tauri global.
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const CHART_SECONDS = 24 * 3600; // keep in step with history.rs
const CHART_W = 300;
const CHART_H = 44;
let snapshot = null;
let lastHeight = 0;

const $ = (id) => document.getElementById(id);

function formatDuration(seconds) {
  if (seconds <= 0) return "now";
  const d = Math.floor(seconds / 86400);
  const h = Math.floor((seconds % 86400) / 3600);
  const m = Math.floor((seconds % 3600) / 60);
  if (d > 0) return `${d}d ${h}h`;
  if (h > 0) return `${h}h ${m}m`;
  if (m > 0) return `${m}m`;
  return "under a minute";
}

function el(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

function levelOf(pct, thresholds) {
  return pct >= thresholds.crit ? "crit" : pct >= thresholds.warn ? "warn" : "ok";
}

function resetText(limit, now) {
  if (!limit.resets_at) return "";
  const left = limit.resets_at - now;
  return left > 0 ? `resets in ${formatDuration(left)}` : "window has reset";
}

// Fraction of the limit's window that has already passed, or null if unknown.
function elapsedFraction(limit, now) {
  if (!limit.resets_at || !limit.window_secs) return null;
  const left = limit.resets_at - now;
  if (left <= 0 || left > limit.window_secs) return null;
  return 1 - left / limit.window_secs;
}

function renderTrack(track, limit, now) {
  const pct = Math.max(0, Math.min(100, limit.used_pct));
  track.querySelector(".fill").style.width = `${pct}%`;
  const elapsed = elapsedFraction(limit, now);
  track.classList.toggle("has-pace", elapsed !== null);
  if (elapsed !== null) track.querySelector(".pace").style.left = `${elapsed * 100}%`;
}

// A plain-language reading of usage against time. Straight-line estimate only.
function verdictFor(limit, now) {
  const elapsed = elapsedFraction(limit, now);
  const used = limit.used_pct;
  if (elapsed === null) return { text: "", hot: false };
  if (used >= 100) return { text: `Limit reached. It ${resetText(limit, now)}.`, hot: true };
  if (used < 0.5) return { text: "Nothing used in this window yet.", hot: false };
  if (elapsed < 0.04) return { text: "This window has only just started.", hot: false };

  const left = limit.resets_at - now;
  const elapsedSeconds = limit.window_secs * elapsed;
  const secondsToLimit = ((100 - used) / used) * elapsedSeconds;
  if (secondsToLimit < left) {
    return {
      text: `At this pace you reach the limit in ${formatDuration(secondsToLimit)}, ${formatDuration(left - secondsToLimit)} before it resets.`,
      hot: true,
    };
  }
  const projected = Math.round(used / elapsed);
  return { text: `At this pace you finish the window at about ${projected}%.`, hot: false };
}

// Usage holds its value between readings, so the trend is drawn as steps.
function renderTrend(history, now) {
  const trend = $("trend");
  const points = (history || []).filter((p) => p[0] >= now - CHART_SECONDS);
  const hasData = points.length >= 1;
  trend.classList.toggle("no-data", !hasData);
  $("trend-empty").hidden = hasData;
  $("trend-peak").textContent = "";
  if (!hasData) {
    $("trend-title").textContent = "Last 24 hours";
    return;
  }

  // Until a full day has been recorded, zoom the time axis to what exists
  // (at least an hour) so a new install shows a readable line straight away.
  const span = Math.min(CHART_SECONDS, Math.max(3600, now - points[0][0]));
  const hours = Math.round(span / 3600);
  $("trend-title").textContent = hours >= 24 ? "Last 24 hours" : hours <= 1 ? "Last hour" : `Last ${hours} hours`;

  const peak = Math.max(...points.map((p) => p[1]));
  const top = Math.min(100, Math.max(20, peak * 1.25));
  const x = (t) => ((t - (now - span)) / span) * CHART_W;
  const y = (pct) => CHART_H - 1 - (Math.min(pct, top) / top) * (CHART_H - 3);

  let line = `M${x(points[0][0]).toFixed(1)},${y(points[0][1]).toFixed(1)}`;
  for (let i = 1; i < points.length; i++) {
    line += ` H${x(points[i][0]).toFixed(1)} V${y(points[i][1]).toFixed(1)}`;
  }
  line += ` H${CHART_W}`;
  const chart = $("chart");
  chart.querySelector(".line").setAttribute("d", line);
  chart
    .querySelector(".area")
    .setAttribute("d", `${line} V${CHART_H} H${x(points[0][0]).toFixed(1)} Z`);
  $("trend-peak").textContent = `peak ${Math.round(peak)}%`;
}

function createRow(key) {
  const row = el("div", "row");
  row.dataset.key = key;
  const head = el("div", "row-head");
  head.append(el("span", "row-label"), el("span", "row-reset"), el("span", "row-pct"));
  const track = el("div", "track");
  track.append(el("div", "fill"), el("i", "pace"));
  row.append(head, track);
  return row;
}

// Rebuild rows only when the set of limits changes, so value changes animate.
function renderOthers(limits, thresholds, now) {
  const host = $("others");
  const wanted = limits.map((l) => l.key).join("|");
  if (host.dataset.keys !== wanted) {
    host.replaceChildren(...limits.map((l) => createRow(l.key)));
    host.dataset.keys = wanted;
  }
  [...host.children].forEach((row, i) => {
    const limit = limits[i];
    row.className = "row " + levelOf(limit.used_pct, thresholds);
    row.querySelector(".row-label").textContent = limit.label;
    row.querySelector(".row-reset").textContent = resetText(limit, now);
    row.querySelector(".row-pct").textContent = `${Math.round(limit.used_pct)}%`;
    renderTrack(row.querySelector(".track"), limit, now);
  });
}

// Tell the window how tall the content is, so it always fits exactly.
function fitWindow() {
  // A timer, not requestAnimationFrame: frames do not run while the window is hidden.
  setTimeout(() => {
    const height = Math.ceil($("root").getBoundingClientRect().height);
    if (height && height !== lastHeight) {
      lastHeight = height;
      invoke("fit_popup", { height });
    }
  }, 0);
}
window.addEventListener("focus", fitWindow);

function render() {
  const root = $("root");
  const message = $("message");
  const s = snapshot;
  const now = Date.now() / 1000;
  const thresholds = (s && s.thresholds) || { warn: 70, crit: 90 };
  const limits = (s && s.limits) || [];
  const empty = limits.length === 0;

  $("setup").hidden = !(s && s.hook_installed === false);

  if (empty) {
    const connected = s && s.hook_installed;
    root.className = "empty";
    $("hero-pct").textContent = "--";
    $("hero-label").textContent = "5-hour";
    $("hero-reset").textContent = "";
    renderOthers([], thresholds, now);
    message.hidden = false;
    message.textContent =
      (s && s.error) ||
      (connected
        ? "Connected. Send any message in Claude Code and your usage will appear here."
        : "Connect once so Claude Code can share your usage with this widget.");
    $("age").textContent = connected ? "waiting" : "not connected";
    $("status").className = "status";
    fitWindow();
    return;
  }

  const hero = limits[0];
  root.className = levelOf(hero.used_pct, thresholds);
  $("hero-pct").textContent = Math.round(hero.used_pct);
  $("hero-label").textContent = hero.label;
  $("hero-reset").textContent = resetText(hero, now);
  renderTrack($("hero-track"), hero, now);
  const verdict = verdictFor(hero, now);
  $("verdict").textContent = verdict.text;
  $("verdict").className = "verdict" + (verdict.hot ? " hot" : "");

  renderTrend(s.history, now);
  renderOthers(limits.slice(1), thresholds, now);

  message.hidden = !s.error;
  message.textContent = s.error || "";

  const seconds = now - s.updated_at;
  $("age").textContent = seconds < 60 ? "just now" : `${formatDuration(seconds)} ago`;
  $("status").className = "status " + (s.stale ? "stale" : "live");
  fitWindow();
}

async function refresh() {
  try {
    snapshot = await invoke("get_usage");
  } catch (e) {
    snapshot = { error: String(e) };
  }
  render();
}

listen("usage-updated", (event) => {
  snapshot = event.payload;
  render();
});

// Keep countdowns, pace and the data age current while the popup is open.
setInterval(render, 30000);
document.addEventListener("keydown", (e) => {
  if (e.key === "Escape") invoke("hide_popup");
});
document.addEventListener("contextmenu", (e) => e.preventDefault());
$("setup").addEventListener("click", async (e) => {
  e.target.disabled = true;
  try {
    snapshot = await invoke("setup_hook");
  } catch (err) {
    snapshot = { error: String(err) };
  }
  e.target.disabled = false;
  render();
});
refresh();
