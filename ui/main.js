// Popup logic. No dependencies: talks to the Rust core through the Tauri global.
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const CHART_SECONDS = 24 * 3600; // keep in step with history.rs
const CHART_W = 300;
const CHART_H = 44;
const DAY_NAMES = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
let snapshot = null;
let system = []; // this computer's readings, for those switched on
let view = "now";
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

function thresholds() {
  return (snapshot && snapshot.thresholds) || { warn: 70, crit: 90 };
}

function levelOf(pct, t = thresholds()) {
  return pct >= t.crit ? "crit" : pct >= t.warn ? "warn" : "ok";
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

// A plain-language reading of the forecast worked out by the core.
function verdictFor(limit, now) {
  if (limit.used_pct >= 100) return { text: `Limit reached. It ${resetText(limit, now)}.`, hot: true };
  const f = limit.forecast;
  if (!f) {
    return { text: limit.used_pct < 0.5 ? "Nothing used in this window yet." : "", hot: false };
  }
  if (f.idle) return { text: `No recent use. Holding at ${Math.round(limit.used_pct)}%.`, hot: false };
  const pace = f.basis === "recent" ? "At your recent pace" : "At this window's average pace";
  const left = limit.resets_at - now;
  if (f.hits_before_reset && f.secs_to_limit !== null) {
    return {
      text: `${pace} you reach the limit in ${formatDuration(f.secs_to_limit)}, ${formatDuration(left - f.secs_to_limit)} before it resets.`,
      hot: true,
    };
  }
  return { text: `${pace} you finish the window at about ${Math.round(f.projected_pct)}%.`, hot: false };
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
  const row = el("div", "row-limit");
  row.dataset.key = key;
  const head = el("div", "row-head");
  head.append(el("span", "row-label"), el("span", "row-reset"), el("span", "row-pct"));
  const track = el("div", "track");
  track.append(el("div", "fill"), el("i", "pace"));
  row.append(head, track);
  return row;
}

function capitalise(word) {
  return word ? word[0].toUpperCase() + word.slice(1) : "";
}

// Heading over the ChatGPT limits: the plan and how old Codex's reading is.
function createProviderHead() {
  const head = el("div", "provider-head");
  head.append(el("span", "provider-name"), el("span", "hint"));
  return head;
}

function renderProviderHead(head, info, now) {
  if (!head || !info) return;
  head.querySelector(".provider-name").textContent = info.plan ? `ChatGPT ${capitalise(info.plan)}` : "ChatGPT";
  const age = now - info.updated_at;
  head.querySelector(".hint").textContent = `from Codex, ${age < 60 ? "just now" : formatDuration(age) + " ago"}`;
  head.title = "Read from Codex's local logs. Updates each time you use Codex.";
}

// Rebuild rows only when the set of limits changes, so value changes animate.
// `before` is the provider of the limit shown above these (the headline).
function renderOthers(limits, now, before) {
  const host = $("others");
  const wanted = (before || "") + ":" + limits.map((l) => l.key).join("|");
  if (host.dataset.keys !== wanted) {
    const nodes = [];
    limits.forEach((l, i) => {
      const prev = i === 0 ? before : limits[i - 1].provider;
      if (l.provider === "chatgpt" && prev !== "chatgpt") nodes.push(createProviderHead());
      nodes.push(createRow(l.key));
    });
    host.replaceChildren(...nodes);
    host.dataset.keys = wanted;
  }
  renderProviderHead(host.querySelector(".provider-head"), snapshot && snapshot.chatgpt, now);
  [...host.querySelectorAll(".row-limit")].forEach((row, i) => {
    const limit = limits[i];
    row.className = "row-limit " + levelOf(limit.used_pct);
    row.querySelector(".row-label").textContent = limit.label;
    row.querySelector(".row-reset").textContent = resetText(limit, now);
    row.querySelector(".row-pct").textContent = `${Math.round(limit.used_pct)}%`;
    renderTrack(row.querySelector(".track"), limit, now);
  });
}

// ---- This computer ----

const SYSTEM_LABELS = { cpu: "CPU", gpu: "GPU", memory: "Memory", network: "Internet" };

function formatSpeed(bytesPerSec) {
  const kb = bytesPerSec / 1000;
  if (kb < 1000) return `${Math.round(kb)} KB/s`;
  const mb = kb / 1000;
  return `${mb < 100 ? mb.toFixed(1) : Math.round(mb)} MB/s`;
}

// What one reading shows: a percentage with a bar, or two speeds.
function systemParts(r) {
  if (r.key === "network") {
    return { sub: "", value: r.speed ? `↓ ${formatSpeed(r.speed.down)}   ↑ ${formatSpeed(r.speed.up)}` : "--" };
  }
  if (r.key === "memory") {
    if (r.total === null) return { sub: "", value: "--", pct: 0 };
    const gb = (bytes) => (bytes / 2 ** 30).toFixed(1);
    const pct = (r.used / r.total) * 100;
    return { sub: `${gb(r.used)} of ${gb(r.total)} GB`, value: `${Math.round(pct)}%`, pct };
  }
  return { sub: "", value: r.pct === null ? "--" : `${Math.round(r.pct)}%`, pct: r.pct || 0 };
}

function createSystemRow(key) {
  const row = createRow(key);
  row.classList.add("system");
  row.querySelector(".row-label").textContent = SYSTEM_LABELS[key];
  if (key === "network") row.querySelector(".track").remove();
  return row;
}

function renderSystem() {
  const host = $("system");
  const wanted = system.map((r) => r.key).join("|");
  if ((host.dataset.keys || "") !== wanted) {
    const head = el("div", "provider-head");
    head.append(el("span", "provider-name", "This computer"));
    host.replaceChildren(...(system.length ? [head, ...system.map((r) => createSystemRow(r.key))] : []));
    host.dataset.keys = wanted;
    fitWindow();
  }
  [...host.querySelectorAll(".row-limit")].forEach((row, i) => {
    const parts = systemParts(system[i]);
    row.querySelector(".row-reset").textContent = parts.sub;
    row.querySelector(".row-pct").textContent = parts.value;
    const fill = row.querySelector(".fill");
    if (fill) fill.style.width = `${parts.pct}%`;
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

function renderNow() {
  const root = $("root");
  const message = $("message");
  const s = snapshot;
  const now = Date.now() / 1000;
  const limits = (s && s.limits) || [];
  const empty = limits.length === 0;
  $("title").textContent = s && s.chatgpt ? "Claude & ChatGPT usage" : "Claude usage";

  $("setup").hidden = !(s && s.hook_installed === false);

  if (empty) {
    const connected = s && s.hook_installed;
    root.className = "empty";
    showView("now");
    $("hero-pct").textContent = "--";
    $("hero-label").textContent = "5-hour";
    $("hero-reset").textContent = "";
    renderOthers([], now);
    message.hidden = false;
    message.textContent =
      (s && s.error) ||
      (connected
        ? "Connected. Send any message in Claude Code and your usage will appear here."
        : "Connect once so Claude Code can share your usage with this widget.");
    $("age").textContent = connected ? "waiting" : "not connected";
    $("status").className = "status";
    return;
  }

  const hero = limits[0];
  root.className = levelOf(hero.used_pct);
  $("hero-pct").textContent = Math.round(hero.used_pct);
  $("hero-label").textContent = hero.label;
  $("hero-reset").textContent = resetText(hero, now);
  renderTrack($("hero-track"), hero, now);
  const verdict = verdictFor(hero, now);
  $("verdict").textContent = verdict.text;
  $("verdict").className = "verdict" + (verdict.hot ? " hot" : "");

  renderTrend(s.history, now);
  renderOthers(limits.slice(1), now, hero.provider);

  message.hidden = !s.error;
  message.textContent = s.error || "";

  // The header tracks Claude's feed; with only ChatGPT figures, track those.
  const chatgptOnly = hero.provider === "chatgpt" && s.chatgpt;
  const seconds = now - (chatgptOnly ? s.chatgpt.updated_at : s.updated_at);
  $("age").textContent = seconds < 60 ? "just now" : `${formatDuration(seconds)} ago`;
  $("status").className = "status " + ((chatgptOnly ? s.chatgpt.stale : s.stale) ? "stale" : "live");
}

// ---- Week ----

// Points of the 5-hour limit used in each local hour of the last 7 days.
function hourlyUse(points, now) {
  const today = new Date(now * 1000);
  today.setHours(0, 0, 0, 0);
  const firstDay = new Date(today);
  firstDay.setDate(today.getDate() - 6);
  const grid = Array.from({ length: 7 }, () => new Array(24).fill(0));
  for (let i = 1; i < points.length; i++) {
    const used = points[i][1] - points[i - 1][1];
    if (used <= 0) continue; // a drop is the window resetting, not use
    const when = new Date(points[i][0] * 1000);
    const day = Math.round((new Date(when).setHours(0, 0, 0, 0) - firstDay.getTime()) / 86400000);
    if (day >= 0 && day < 7) grid[day][when.getHours()] += used;
  }
  return { grid, firstDay };
}

function fact(key, value, hot) {
  const row = el("div", "fact");
  row.append(el("span", "k", key), el("span", "v" + (hot ? " hot" : ""), value));
  return row;
}

function formatWhen(epochSeconds) {
  const d = new Date(epochSeconds * 1000);
  const time = d.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
  return `${DAY_NAMES[d.getDay()]} ${time}`;
}

async function renderWeek() {
  const data = await invoke("get_week");
  const { grid, firstDay } = hourlyUse(data.points, data.now);
  const max = Math.max(...grid.flat());
  const heat = $("heat");
  const rows = [];
  grid.forEach((hours, i) => {
    const day = new Date(firstDay);
    day.setDate(firstDay.getDate() + i);
    const cells = el("div", "cells");
    hours.forEach((used, hour) => {
      const cell = el("div", "cell" + (used > 0 ? " on" : ""));
      if (used > 0) {
        cell.style.opacity = (0.3 + 0.7 * (used / max)).toFixed(2);
        cell.title = `${DAY_NAMES[day.getDay()]} ${hour}:00, ${used.toFixed(1)} points of the 5-hour limit`;
      }
      cells.append(cell);
    });
    rows.push(el("div", "day", i === 6 ? "Today" : DAY_NAMES[day.getDay()]), cells);
  });
  heat.replaceChildren(...rows);
  $("week-empty").hidden = max > 0;

  const facts = [];
  if (max > 0) {
    let best = { used: 0, day: 0, hour: 0 };
    grid.forEach((hours, d) => hours.forEach((used, h) => used > best.used && (best = { used, day: d, hour: h })));
    const day = new Date(firstDay);
    day.setDate(firstDay.getDate() + best.day);
    const hourLabel = new Date(2000, 0, 1, best.hour).toLocaleTimeString([], { hour: "numeric" });
    facts.push(fact("Busiest hour", `${DAY_NAMES[day.getDay()]} around ${hourLabel}`));
  }
  weeklyFacts(facts, data.weekly, "7-day limit", data.now);
  if (data.chatgpt_weekly) {
    if (facts.length) facts.push(el("div", "subhead", "ChatGPT"));
    weeklyFacts(facts, data.chatgpt_weekly, "ChatGPT 7-day limit", data.now);
  }
  $("week-facts").replaceChildren(...facts);
}

// Where a weekly limit stands, where it is heading, and a daily budget.
function weeklyFacts(facts, weekly, name, now) {
  if (!weekly) return;
  facts.push(fact(name, `${Math.round(weekly.used_pct)}%, ${resetText(weekly, now)}`));
  const left = weekly.resets_at ? weekly.resets_at - now : 0;
  const f = weekly.forecast;
  if (f && f.hits_before_reset && f.secs_to_limit !== null && weekly.used_pct < 100) {
    facts.push(fact("At your recent pace", `runs out ${formatWhen(now + f.secs_to_limit)}`, true));
  } else if (f && !f.idle) {
    facts.push(fact("At your recent pace", `about ${Math.round(f.projected_pct)}% at reset`));
  }
  if (left > 3600 && weekly.used_pct < 100) {
    const perDay = (100 - weekly.used_pct) / (left / 86400);
    facts.push(fact("Budget to last the week", `${perDay >= 100 ? "no limit" : Math.round(perDay) + "% a day"}`));
  }
}

// ---- Sessions ----

function item(name, sub, value, pct, level) {
  const node = el("div", "item" + (level ? " " + level : ""));
  const head = el("div", "item-head");
  head.append(el("span", "item-name", name), el("span", "item-sub", sub), el("span", "item-val", value));
  const track = el("div", "track");
  const fill = el("div", "fill");
  fill.style.width = `${Math.max(0, Math.min(100, pct))}%`;
  track.append(fill);
  node.append(head, track);
  return node;
}

async function renderSessions() {
  const data = await invoke("get_sessions");
  $("sessions-off").hidden = data.enabled;
  $("sessions-on").hidden = !data.enabled;
  if (!data.enabled) return;

  const list = data.sessions.map((s) => {
    const context = s.context_pct === null ? null : Math.round(s.context_pct);
    const parts = [s.model, `${formatDuration(data.now - s.updated_at)} ago`];
    if (s.cost_usd !== null) parts.push(`$${s.cost_usd.toFixed(2)}`);
    const level = context === null ? "" : context >= 90 ? "crit" : context >= 80 ? "warn" : "";
    return item(s.project, parts.join(" · "), context === null ? "--" : `${context}%`, context || 0, level);
  });
  $("session-list").replaceChildren(
    ...(list.length ? list : [el("p", "note", "No sessions in the last 12 hours.")])
  );

  const b = data.breakdown;
  const rows = [];
  if (b.by_project.length) {
    rows.push(el("div", "subhead", "By project"));
    b.by_project.forEach((r) => rows.push(item(r.name, "", `${Math.round(r.share)}%`, r.share)));
    rows.push(el("div", "subhead", "By model"));
    b.by_model.forEach((r) => rows.push(item(r.name, "", `${Math.round(r.share)}%`, r.share)));
  } else {
    rows.push(el("p", "note", "Fills in as you use Claude Code. Shares are of your 5-hour limit use."));
  }
  $("breakdown").replaceChildren(...rows);
}

$("sessions-enable").addEventListener("click", async () => {
  const current = await invoke("get_settings");
  await saveSettings({ ...current, session_details: true });
  render();
});

// ---- Settings ----

function fillSettings(values) {
  document.querySelectorAll("#view-settings [data-key]").forEach((input) => {
    const value = values[input.dataset.key];
    if (input.type === "checkbox") input.checked = !!value;
    else if (document.activeElement !== input) input.value = value;
  });
  $("gpu-row").hidden = !values.gpu_available;
  $("chatgpt-status").textContent = values.chatgpt_status || "";
  $("chatgpt-status").hidden = !values.chatgpt_status;
}

function readSettings() {
  const values = {};
  document.querySelectorAll("#view-settings [data-key]").forEach((input) => {
    values[input.dataset.key] =
      input.type === "checkbox" ? input.checked : input.type === "number" ? Number(input.value) : input.value;
  });
  return values;
}

async function saveSettings(values) {
  const error = $("settings-error");
  try {
    fillSettings(await invoke("save_settings", { view: values }));
    error.hidden = true;
  } catch (e) {
    error.textContent = String(e);
    error.hidden = false;
    fillSettings(await invoke("get_settings"));
  }
  fitWindow();
}

async function renderSettings() {
  fillSettings(await invoke("get_settings"));
}

document.querySelectorAll("#view-settings [data-key]").forEach((input) => {
  input.addEventListener("change", () => saveSettings(readSettings()));
});

// ---- Views ----

function showView(name) {
  view = name;
  document.querySelectorAll(".view").forEach((v) => (v.hidden = v.id !== `view-${name}`));
  document.querySelectorAll("#tabs button").forEach((b) => b.classList.toggle("active", b.dataset.view === name));
}

async function render() {
  renderNow();
  try {
    if (view === "week") await renderWeek();
    if (view === "sessions") await renderSessions();
    if (view === "settings") await renderSettings();
  } catch (e) {
    console.error(e);
  }
  fitWindow();
}

$("tabs").addEventListener("click", (e) => {
  const name = e.target.dataset && e.target.dataset.view;
  if (!name) return;
  showView(name);
  render();
});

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
listen("system-updated", (event) => {
  system = event.payload;
  renderSystem();
});
listen("refit", () => {
  lastHeight = 0;
  fitWindow();
});
listen("open-settings", () => {
  showView("settings");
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
invoke("get_system").then((readings) => {
  system = readings;
  renderSystem();
});
