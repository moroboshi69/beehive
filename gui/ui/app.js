// Beehive desktop app: the window's behaviour. The Rust side (src/main.rs) finds games
// and packs them; this file keeps the queue, packs it one game at a time, and remembers
// packed games between launches (in localStorage).
"use strict";

const T = window.__TAURI__;
const invoke = T.core.invoke;
const $ = (id) => document.getElementById(id);

// The quality steps, smallest first: the slider's positions.
const STEPS = [
  { id: "smallest", name: "Smallest", desc: "Ogg Vorbis q−1 · about 20 MB per hour of music · muffled, for the most space saved" },
  { id: "tiny", name: "Tiny", desc: "Ogg Vorbis q1 · about 34 MB per hour · fine on a handheld's speaker" },
  { id: "small", name: "Small", desc: "Ogg Vorbis q2 · about 41 MB per hour" },
  { id: "handheld", name: "Handheld", desc: "Ogg Vorbis q4 · about 55 MB per hour · good on headphones" },
  { id: "balanced", name: "Balanced", desc: "Ogg Vorbis q6 · about 80 MB per hour · higher quality" },
  { id: "high", name: "High", desc: "Ogg Vorbis q8 · about 107 MB per hour · near the original" },
  { id: "archival", name: "Lossless", desc: "FLAC · 300–380 MB per hour · exactly the original (SNES MSU-1 only)" },
];
const stepName = (id) => (STEPS.find((s) => s.id === id) || STEPS[3]).name;
const SYSTEMS = { snes: "SNES", megadrive: "Mega Drive", megacd: "Sega CD", pcecd: "PC Engine CD" };

const saved = (key, fallback) => {
  try { const v = localStorage.getItem(`beehive.${key}`); return v === null ? fallback : JSON.parse(v); } catch { return fallback; }
};
const save = (key, value) => localStorage.setItem(`beehive.${key}`, JSON.stringify(value));

const state = {
  // Queue items, in order: { id, info, preset (own quality, or null), status, frac, text, message, output }
  // status: waiting | packing | skipped | failed. Packed games move to `history`.
  queue: [],
  // Packed games, oldest first, kept between launches:
  // { key, name, system, tracks, output, originalBytes, packedBytes, preset, seconds, at }
  history: saved("history", []),
  problems: [],
  dest: saved("dest", null),
  destChosen: saved("destChosen", false),
  preset: saved("preset", "handheld"),
  recursive: saved("recursive", false),
  running: false,
  cancelling: false,
  run: null, // this run: { replace: null|bool, taken: [], packed, original, packedBytes, failed, skipped }
  summary: null,
};

// ---------- formatting ----------

function bytes(n) {
  const units = ["B", "KB", "MB", "GB", "TB"];
  let v = n, u = 0;
  while (v >= 1000 && u < units.length - 1) { v /= 1000; u++; }
  return u === 0 ? `${n} B` : `${v >= 100 ? v.toFixed(0) : v.toFixed(1)} ${units[u]}`;
}

function duration(seconds) {
  const s = Math.round(seconds), h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60), r = s % 60;
  const pad = (x) => String(x).padStart(2, "0");
  return h ? `${h}:${pad(m)}:${pad(r)}` : `${m}:${pad(r)}`;
}

function when(ms) {
  const d = new Date(ms), now = new Date();
  const time = d.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
  return d.toDateString() === now.toDateString() ? `today ${time}` : `${d.toLocaleDateString([], { day: "numeric", month: "short" })} ${time}`;
}

// Paths are shown right-to-left so a long one keeps its end visible; the marks keep
// its slashes where they belong.
function pathText(p) { return `‎${p}‎`; }

function plural(n, word) { return `${n} ${word}${n === 1 ? "" : "s"}`; }

function saving(original, packed) {
  return original ? `${Math.max(0, Math.round((1 - packed / original) * 100))}% smaller` : "";
}

function el(tag, cls, text) {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text !== undefined) e.textContent = text;
  return e;
}

let toastTimer = null;
function toast(text, bad = false, ms = 5000) {
  const t = $("toast");
  t.textContent = text;
  t.classList.toggle("bad", bad);
  t.classList.remove("hidden");
  clearTimeout(toastTimer);
  if (ms) toastTimer = setTimeout(() => t.classList.add("hidden"), ms);
}

// ---------- quality ----------

// The step a queue item packs at, and what that becomes for a game with no FLAC.
function presetOf(item) { return item.preset || state.preset; }
function usedPreset(item) {
  const p = presetOf(item);
  return p === "archival" && item.info.noFlac ? "high" : p;
}

// ---------- adding games ----------

async function addPath(path) {
  try {
    const r = await invoke("add_source", { path, recursive: state.recursive });
    for (const info of r.games) state.queue.push({ id: info.id, info, preset: null, status: "waiting", frac: 0 });
    const known = new Set(state.problems.map((p) => p.path));
    for (const p of r.problems) if (!known.has(p.path)) state.problems.push(p);
    if (!state.dest) state.dest = r.sourceDir;
    state.summary = null;
    const parts = [];
    if (r.games.length) parts.push(`Added ${plural(r.games.length, "game")}`);
    if (r.duplicates) parts.push(`${r.duplicates} already in the queue`);
    if (r.problems.length) parts.push(`${plural(r.problems.length, "file")} couldn't be used`);
    if (!r.games.length && !r.duplicates && !r.problems.length) parts.push("No games found there");
    toast(parts.join(" · "), !r.games.length && !r.duplicates, 4000);
    return r.games.length;
  } catch (e) {
    toast(String(e), true);
    return 0;
  }
}

async function addPaths(paths) {
  $("footer-text").textContent = "Looking for games…";
  for (const p of paths) await addPath(p);
  render();
}

async function pickFolder() {
  const paths = await T.dialog.open({ directory: true, multiple: true, title: "Add folders of MSU-1, MSU-MD, Sega CD or PC Engine CD games" });
  if (paths) addPaths([].concat(paths));
}

async function pickFile() {
  const paths = await T.dialog.open({
    title: "Add games: their .msu, .md, .chd, .cue or .iso files",
    multiple: true,
    filters: [{ name: "MSU-1, MSU-MD, Sega CD or PC Engine CD game", extensions: ["msu", "md", "gen", "chd", "cue", "iso"] }],
  });
  if (paths) addPaths([].concat(paths));
}

async function pickDest() {
  const path = await T.dialog.open({ directory: true, title: "Save .hive packs to", defaultPath: state.dest || undefined });
  if (path) {
    state.dest = path;
    state.destChosen = true;
    save("dest", path);
    save("destChosen", true);
    render();
  }
}

async function removeItem(item) {
  state.queue = state.queue.filter((i) => i !== item);
  await invoke("remove_game", { id: item.id });
  render();
}

function clearFinished() {
  state.history = [];
  save("history", state.history);
  state.queue = state.queue.filter((i) => i.status !== "skipped");
  state.summary = null;
  render();
}

async function checkHive(path) {
  if (!path) {
    path = await T.dialog.open({ title: "Check a .hive pack", filters: [{ name: "Beehive pack", extensions: ["hive"] }] });
    if (!path) return;
  }
  toast("Checking every file in the pack…", false, 0);
  try {
    const r = await invoke("check_hive", { path });
    toast(`✓ ${r.title}: ${plural(r.tracks, "track")} (${r.codec}), ${bytes(r.bytes)}. Every file checks out.`, false, 8000);
  } catch (e) {
    toast(`This pack failed its check: ${e}`, true, 10000);
  }
}

async function reveal(path) {
  if (await invoke("file_exists", { path })) T.opener.revealItemInDir(path);
  else toast("That pack isn't there any more: it was moved or deleted.", true);
}

// ---------- rendering ----------

const waiting = () => state.queue.filter((i) => i.status === "waiting");

function render() {
  const any = state.queue.length > 0 || state.history.length > 0;
  $("empty").classList.toggle("hidden", any);
  $("queue-card").classList.toggle("hidden", !any);
  document.querySelectorAll(".recursive").forEach((c) => { c.checked = state.recursive; });
  if (any) renderQueue();
  renderProblems();
  renderQuality();
  renderFooter();
}

function renderQueue() {
  const list = $("queue");
  list.replaceChildren();
  // What's still to do comes first; packed games follow, newest first.
  for (const item of state.queue) list.append(itemRow(item));
  for (const h of [...state.history].reverse()) list.append(historyRow(h));

  const w = waiting().length, packing = state.queue.some((i) => i.status === "packing");
  const parts = [];
  if (packing) parts.push("1 packing");
  if (w) parts.push(`${w} waiting`);
  if (state.history.length) parts.push(`${state.history.length} packed`);
  const failed = state.queue.filter((i) => i.status === "failed").length;
  if (failed) parts.push(`${failed} failed`);
  $("queue-counts").textContent = parts.join(" · ");
  $("clear-finished").disabled = !state.history.length && !state.queue.some((i) => i.status === "skipped");
}

function sub(parts) { return el("div", "game-sub", parts.filter(Boolean).join(" · ")); }

const FOLDER_ICON = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round"/></svg>';

function iconButton(label, glyph, onClick) {
  const b = el("button", "icon");
  if (glyph.startsWith("<svg")) b.innerHTML = glyph; else b.textContent = glyph;
  b.title = label;
  b.setAttribute("aria-label", label);
  b.addEventListener("click", onClick);
  return b;
}

function historyRow(h) {
  const li = el("li", "game done");
  const info = el("div");
  info.append(el("div", "game-name", h.name));
  info.append(sub([SYSTEMS[h.system] || "", plural(h.tracks, "track"), `packed ${when(h.at)}`]));
  const size = el("div", "game-size");
  size.append(`${bytes(h.originalBytes)} → `, el("b", null, bytes(h.packedBytes)), " · ", el("span", "saving", saving(h.originalBytes, h.packedBytes)));
  info.append(size);
  li.append(info);

  li.append(el("div", "quality-cell", stepName(h.preset)));
  const st = el("div", "status done", "✓ Done");
  st.append(el("div", "status-sub", `in ${duration(h.seconds)}`));
  li.append(st);

  const actions = el("div", "actions");
  actions.append(iconButton("Show in Finder", FOLDER_ICON, () => reveal(h.output)));
  actions.append(iconButton("Remove from the list (the pack stays)", "×", () => {
    state.history = state.history.filter((x) => x !== h);
    save("history", state.history);
    render();
  }));
  li.append(actions);
  li.title = h.output;
  return li;
}

function itemRow(item) {
  const g = item.info;
  const li = el("li", `game ${item.status}`);
  const info = el("div");
  info.append(el("div", "game-name", g.name));
  const music = `${duration(g.audioSeconds)} of music`;
  info.append(sub([SYSTEMS[g.system], plural(g.tracks, "track"), music, g.dataBytes ? `data ${bytes(g.dataBytes)}` : ""]));
  if (g.warnings.length) {
    const w = el("div", "game-warn", `⚠ ${g.warnings[0]}${g.warnings.length > 1 ? ` (+${g.warnings.length - 1} more)` : ""}`);
    w.title = g.warnings.join("\n");
    info.append(w);
  }
  const size = el("div", "game-size");
  size.append(`${bytes(g.sourceBytes)} → about `, el("b", null, bytes(g.estimates[presetOf(item)])));
  info.append(size);
  li.append(info);
  li.title = g.path;

  li.append(qualityMenu(item));
  li.append(statusCell(item));

  const actions = el("div", "actions");
  if (item.status !== "packing") actions.append(iconButton("Remove from the queue", "×", () => removeItem(item)));
  li.append(actions);

  if (item.status === "failed") {
    const err = el("div", "game-error", item.message);
    const again = el("button", "link", "Try again");
    again.addEventListener("click", () => { item.status = "waiting"; item.message = null; render(); });
    err.append(" ", again);
    li.append(err);
  }
  return li;
}

// Each waiting game can have its own quality; "Default" follows the slider.
function qualityMenu(item) {
  const sel = el("select", "quality-menu");
  sel.setAttribute("aria-label", `Quality for ${item.info.name}`);
  const def = el("option", null, `Default (${stepName(state.preset === "archival" && item.info.noFlac ? "high" : state.preset)})`);
  def.value = "";
  sel.append(def);
  for (const s of STEPS) {
    const o = el("option", null, s.name);
    o.value = s.id;
    if (s.id === "archival" && item.info.noFlac) { o.disabled = true; o.textContent = "Lossless (not for this system)"; }
    sel.append(o);
  }
  sel.value = item.preset || "";
  sel.disabled = item.status === "packing";
  sel.addEventListener("change", () => { item.preset = sel.value || null; render(); });
  return sel;
}

function statusCell(item) {
  const cell = el("div", `status ${item.status}`);
  switch (item.status) {
    case "waiting": cell.textContent = item.cancelled ? "Waiting (stopped)" : "Waiting"; break;
    case "packing": {
      cell.textContent = item.text || "Starting…";
      const bar = el("div", "mini");
      const fill = el("div");
      fill.style.width = `${Math.round(item.frac * 100)}%`;
      bar.append(fill);
      cell.append(bar);
      break;
    }
    case "skipped": cell.textContent = "Skipped: pack exists"; break;
    case "failed": cell.textContent = "Failed"; break;
  }
  return cell;
}

function renderProblems() {
  const problems = state.problems;
  $("problems").classList.toggle("hidden", problems.length === 0);
  if (!problems.length) return;
  $("problems-title").textContent = `${plural(problems.length, "file")} couldn't be used`;
  const ul = $("problems-list");
  ul.replaceChildren();
  for (const p of problems) {
    const li = el("li");
    li.append(el("b", null, p.path), `: ${p.message}`);
    ul.append(li);
  }
}

function renderQuality() {
  const i = Math.max(0, STEPS.findIndex((s) => s.id === state.preset));
  $("quality").value = String(i);
  $("quality-name").textContent = STEPS[i].name;
  $("quality-desc").textContent = STEPS[i].desc;
  document.querySelectorAll(".quality-ticks i").forEach((t, n) => t.classList.toggle("on", n === i));
  const w = waiting();
  const est = w.reduce((s, item) => s + item.info.estimates[presetOf(item)], 0);
  $("quality-estimate").textContent = w.length ? `${plural(w.length, "waiting game")} → about ${bytes(est)}` : "";
  $("dest-path").textContent = state.dest ? pathText(state.dest) : "Choose a folder";
  $("dest-path").title = state.dest || "";
}

function renderFooter() {
  const text = $("footer-text");
  const pack = $("pack");
  const cancel = $("cancel");
  if (state.running) {
    pack.classList.add("hidden");
    cancel.classList.remove("hidden");
    cancel.disabled = state.cancelling;
    cancel.textContent = state.cancelling ? "Stopping…" : "Stop";
    $("overall").classList.remove("hidden");
    updateRunText();
    return;
  }
  cancel.classList.add("hidden");
  $("overall").classList.add("hidden");
  const w = waiting();
  pack.classList.remove("hidden");
  pack.disabled = w.length === 0 || !state.dest;
  pack.textContent = w.length > 1 ? `Pack ${w.length} games` : "Pack";
  if (state.summary) {
    text.textContent = state.summary;
  } else if (w.length) {
    const est = w.reduce((s, item) => s + item.info.estimates[presetOf(item)], 0);
    const src = w.reduce((s, item) => s + item.info.sourceBytes, 0);
    text.textContent = `${plural(w.length, "game")} waiting · about ${bytes(est)} from ${bytes(src)}`
      + (state.dest ? "" : " · choose where to save them");
  } else if (state.history.length) {
    const o = state.history.reduce((s, h) => s + h.originalBytes, 0);
    const p = state.history.reduce((s, h) => s + h.packedBytes, 0);
    text.textContent = `${plural(state.history.length, "game")} packed: ${bytes(o)} → ${bytes(p)} (${saving(o, p)})`;
  } else {
    text.textContent = "Add games to start";
  }
}

// ---------- packing ----------

function fraction(p, hasData) {
  switch (p.kind) {
    case "found": return 0.02;
    case "track": return 0.02 + (hasData ? 0.68 : 0.88) * (p.done / p.total);
    case "data": return 0.7 + 0.25 * (p.total ? p.done / p.total : 1);
    case "writing": return hasData ? 0.7 : 0.92;
    case "verifying": return 0.96;
    default: return null;
  }
}

function stepText(p) {
  switch (p.kind) {
    case "track": return `Track ${p.done}/${p.total}`;
    case "data": return `Data ${Math.round((p.total ? p.done / p.total : 1) * 100)}%`;
    case "writing": return "Writing";
    case "verifying": return "Verifying";
    default: return null;
  }
}

// The footer while packing: which game, how far, and the run's total so far.
function updateRunText() {
  const item = state.queue.find((i) => i.status === "packing");
  const run = state.run;
  const left = waiting().length;
  const doneCount = run.packed + run.failed + run.skipped;
  const total = doneCount + left + (item ? 1 : 0);
  $("overall-fill").style.width = `${Math.round(((doneCount + (item ? item.frac : 0)) / Math.max(total, 1)) * 100)}%`;
  if (!item) { $("footer-text").textContent = "Packing…"; return; }
  const step = item.text ? `: ${item.text.toLowerCase()}` : "";
  $("footer-text").textContent = `Packing ${doneCount + 1} of ${total} · ${item.info.name}${step}`;
}

T.event.listen("progress", ({ payload }) => {
  const item = state.queue.find((i) => i.id === payload.id);
  if (!item || item.status !== "packing") return;
  const f = fraction(payload.progress, item.info.dataBytes !== null);
  if (f !== null) item.frac = Math.max(item.frac, f);
  const t = stepText(payload.progress);
  if (t) item.text = t;
  render();
});

async function packOne(item) {
  item.status = "packing";
  item.frac = 0;
  item.text = "Starting";
  item.cancelled = false;
  render();
  let plan;
  try {
    plan = await invoke("plan_output", { id: item.id, dest: state.dest, taken: state.run.taken });
  } catch (e) {
    Object.assign(item, { status: "failed", message: String(e) });
    state.run.failed++;
    return;
  }
  if (plan.exists) {
    if (state.run.replace === null) {
      state.run.replace = await T.dialog.ask(
        `A pack named “${plan.output.split(/[\\/]/).pop()}” is already in the destination folder. Replace existing packs, or skip those games? (This answer holds until the queue stops.)`,
        { title: "Pack already exists", kind: "warning", okLabel: "Replace", cancelLabel: "Skip them" },
      );
    }
    if (!state.run.replace) {
      item.status = "skipped";
      state.run.skipped++;
      return;
    }
  }
  state.run.taken.push(plan.output);

  let r;
  try {
    r = await invoke("pack_game", { id: item.id, output: plan.output, preset: presetOf(item) });
  } catch (e) {
    r = { status: "failed", message: String(e) };
  }
  if (r.status === "done") {
    state.history.push({
      key: item.info.path, name: item.info.name, system: item.info.system, tracks: item.info.tracks,
      output: r.output, originalBytes: r.originalBytes, packedBytes: r.packedBytes,
      preset: r.preset, seconds: r.seconds, at: Date.now(),
    });
    save("history", state.history);
    state.queue = state.queue.filter((i) => i !== item);
    invoke("remove_game", { id: item.id });
    state.run.packed++;
    state.run.original += r.originalBytes;
    state.run.packedBytes += r.packedBytes;
  } else if (r.status === "cancelled") {
    Object.assign(item, { status: "waiting", frac: 0, text: null, cancelled: true });
  } else {
    Object.assign(item, { status: "failed", message: r.message });
    state.run.failed++;
  }
}

// Packs waiting games in queue order until none are left or Stop is pressed. Games
// added meanwhile join the end and are packed too.
async function runQueue() {
  if (state.running || !state.dest) return;
  state.running = true;
  state.cancelling = false;
  state.summary = null;
  state.run = { replace: null, taken: [], packed: 0, original: 0, packedBytes: 0, failed: 0, skipped: 0 };
  render();
  for (;;) {
    if (state.cancelling) break;
    const item = state.queue.find((i) => i.status === "waiting");
    if (!item) break;
    await packOne(item);
    render();
  }
  const run = state.run;
  const parts = [];
  if (run.packed) parts.push(`Packed ${plural(run.packed, "game")}: ${bytes(run.original)} → ${bytes(run.packedBytes)} (${saving(run.original, run.packedBytes)})`);
  if (run.skipped) parts.push(`${run.skipped} skipped`);
  if (run.failed) parts.push(`${run.failed} failed`);
  if (state.cancelling) parts.push(`stopped with ${plural(waiting().length, "game")} still waiting`);
  const summary = parts.join(" · ") || "Nothing packed";
  state.summary = summary[0].toUpperCase() + summary.slice(1);
  state.running = false;
  state.cancelling = false;
  render();
}

// ---------- wiring ----------

document.querySelectorAll(".add-folder").forEach((b) => b.addEventListener("click", pickFolder));
document.querySelectorAll(".add-file").forEach((b) => b.addEventListener("click", pickFile));
$("pick-dest").addEventListener("click", pickDest);
$("check-hive").addEventListener("click", () => checkHive());
$("clear-finished").addEventListener("click", clearFinished);
$("pack").addEventListener("click", runQueue);
$("cancel").addEventListener("click", async () => {
  state.cancelling = true;
  render();
  await invoke("cancel_pack");
});
$("quality").addEventListener("input", (e) => {
  state.preset = STEPS[Number(e.target.value)].id;
  save("preset", state.preset);
  state.summary = null;
  render();
});
document.querySelectorAll(".recursive").forEach((c) => c.addEventListener("change", () => {
  state.recursive = c.checked;
  save("recursive", state.recursive);
  render();
}));

// ---------- resizable panels ----------

// The settings panel's width: dragged with the divider (or arrow keys on it), kept
// between launches, and always leaving the queue room.
const SIDE_DEFAULT = 300, SIDE_MIN = 240, SIDE_MAX = 480, QUEUE_MIN = 520;
function setSideWidth(w, keep = true) {
  const main = $("main");
  const room = main.clientWidth - parseFloat(getComputedStyle(main).paddingLeft) * 2 - $("splitter").offsetWidth - QUEUE_MIN;
  const width = Math.round(Math.max(SIDE_MIN, Math.min(w, Math.max(SIDE_MIN, room), SIDE_MAX)));
  main.style.setProperty("--side-width", `${width}px`);
  $("splitter").setAttribute("aria-valuenow", String(width));
  if (keep) save("sideWidth", width);
  return width;
}
(function splitter() {
  const bar = $("splitter");
  let wanted = saved("sideWidth", SIDE_DEFAULT);
  setSideWidth(wanted, false);
  bar.addEventListener("pointerdown", (e) => {
    bar.setPointerCapture(e.pointerId);
    bar.classList.add("dragging");
    document.body.classList.add("resizing");
  });
  bar.addEventListener("pointermove", (e) => {
    if (!bar.hasPointerCapture(e.pointerId)) return;
    const main = $("main").getBoundingClientRect();
    const pad = parseFloat(getComputedStyle($("main")).paddingRight);
    wanted = setSideWidth(main.right - pad - e.clientX - bar.offsetWidth / 2);
  });
  const end = (e) => {
    if (bar.hasPointerCapture(e.pointerId)) bar.releasePointerCapture(e.pointerId);
    bar.classList.remove("dragging");
    document.body.classList.remove("resizing");
  };
  bar.addEventListener("pointerup", end);
  bar.addEventListener("pointercancel", end);
  bar.addEventListener("dblclick", () => { wanted = setSideWidth(SIDE_DEFAULT); });
  bar.addEventListener("keydown", (e) => {
    const step = e.shiftKey ? 64 : 16;
    if (e.key === "ArrowLeft") wanted = setSideWidth(wanted + step);
    else if (e.key === "ArrowRight") wanted = setSideWidth(wanted - step);
    else return;
    e.preventDefault();
  });
  // A narrower window squeezes the settings panel first; widening gives it back.
  window.addEventListener("resize", () => setSideWidth(saved("sideWidth", SIDE_DEFAULT), false));
})();

// Dropping folders or game files adds them to the queue (also while packing); dropping
// a .hive checks it.
T.webview.getCurrentWebview().onDragDropEvent(({ payload }) => {
  const veil = $("drag-veil");
  if (payload.type === "enter" || payload.type === "over") {
    veil.classList.remove("hidden");
    document.body.classList.add("dragging");
  } else {
    veil.classList.add("hidden");
    document.body.classList.remove("dragging");
    if (payload.type === "drop" && payload.paths && payload.paths.length) {
      const hives = payload.paths.filter((p) => /\.hive$/i.test(p));
      const others = payload.paths.filter((p) => !/\.hive$/i.test(p));
      if (others.length) addPaths(others);
      else if (hives.length) checkHive(hives[0]);
    }
  }
});

render();
