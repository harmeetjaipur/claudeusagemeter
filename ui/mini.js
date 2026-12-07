// Mini window: just the percentages, one cell per limit. No dependencies.
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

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

function syncCells(items) {
  const strip = document.getElementById("strip");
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

function render(s) {
  const thresholds = (s && s.thresholds) || { warn: 70, crit: 90 };
  const limits = ((s && s.limits) || []).slice(0, MAX_CELLS);
  const items = limits.length ? limits : PLACEHOLDERS;
  syncCells(items).forEach((cell, i) => renderCell(cell, items[i], thresholds));
  document.getElementById("strip").classList.toggle("stale", !!(s && s.stale));
}

listen("usage-updated", (event) => render(event.payload));
document.getElementById("strip").addEventListener("dblclick", () => invoke("open_details"));
document.addEventListener("contextmenu", (e) => e.preventDefault());
invoke("get_usage").then(render).catch(() => render(null));
