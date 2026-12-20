// Mini window: one cell per limit, then one per reading about this computer.
// No dependencies.
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const SYSTEM_LABELS = { cpu: "CPU", gpu: "GPU", memory: "RAM" };
const MAX_CELLS = 5; // keep in step with the window width set in app.rs
const PLACEHOLDERS = [
  { key: "five_hour", short: "5h" },
  { key: "seven_day", short: "7d" },
];

function el(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

function createCell(key) {
  const cell = el("div", "cell");
  cell.dataset.key = key;
  const bar = el("div", "bar");
  bar.append(el("div", "fill"));
  cell.append(el("span", "label"), el("span", "pct", "--"), bar);
  return cell;
}

function syncCells(strip, items, createCell) {
  const wanted = items.map((i) => i.key).join("|");
  if (strip.dataset.keys !== wanted) {
    strip.replaceChildren(...items.map((i) => createCell(i.key)));
    strip.dataset.keys = wanted;
  }
  return [...strip.children];
}

function renderCell(cell, limit, thresholds) {
  const pctEl = cell.querySelector(".pct");
  const fill = cell.querySelector(".fill");
  cell.querySelector(".label").textContent = limit.short;
  if (limit.used_pct === undefined) {
    cell.className = "cell";
    pctEl.textContent = "--";
    fill.style.width = "0";
    return;
  }
  const pct = Math.max(0, Math.min(100, limit.used_pct));
  cell.className = "cell " + (pct >= thresholds.crit ? "crit" : pct >= thresholds.warn ? "warn" : "ok");
  pctEl.textContent = `${Math.round(pct)}%`;
  fill.style.width = `${pct}%`;
}

// This computer's readings. Network speeds take two lines instead of a bar.
function createSystemCell(key) {
  if (key !== "network") {
    const cell = createCell(key);
    cell.classList.add("system");
    cell.querySelector(".label").textContent = SYSTEM_LABELS[key];
    return cell;
  }
  const cell = el("div", "cell system speeds");
  cell.append(el("span", "label", "↓"), el("span", "down"), el("span", "label", "↑"), el("span", "up"));
  return cell;
}

function formatSpeed(bytesPerSec) {
  const kb = bytesPerSec / 1000;
  if (kb < 1000) return `${Math.round(kb)} KB/s`;
  const mb = kb / 1000;
  return `${mb < 100 ? mb.toFixed(1) : Math.round(mb)} MB/s`;
}

function renderSystem(readings) {
  syncCells(document.getElementById("system"), readings, createSystemCell).forEach((cell, i) => {
    const r = readings[i];
    if (r.key === "network") {
      cell.querySelector(".down").textContent = r.speed ? formatSpeed(r.speed.down) : "--";
      cell.querySelector(".up").textContent = r.speed ? formatSpeed(r.speed.up) : "--";
      return;
    }
    const pct = r.key !== "memory" ? r.pct : r.total === null ? null : (r.used / r.total) * 100;
    cell.querySelector(".pct").textContent = pct === null ? "--" : `${Math.round(pct)}%`;
    cell.querySelector(".fill").style.width = `${pct || 0}%`;
  });
}

function render(s) {
  const thresholds = (s && s.thresholds) || { warn: 70, crit: 90 };
  const limits = ((s && s.limits) || []).slice(0, MAX_CELLS);
  const items = limits.length ? limits : PLACEHOLDERS;
  const host = document.getElementById("limits");
  syncCells(host, items, createCell).forEach((cell, i) => renderCell(cell, items[i], thresholds));
  host.classList.toggle("stale", !!(s && s.stale));
}

listen("usage-updated", (event) => render(event.payload));
listen("system-updated", (event) => renderSystem(event.payload));
document.getElementById("strip").addEventListener("dblclick", () => invoke("open_details"));
document.addEventListener("contextmenu", (e) => e.preventDefault());
invoke("get_usage").then(render).catch(() => render(null));
invoke("get_system").then(renderSystem);
