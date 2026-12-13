// Beehive desktop app: the window's behaviour. The Rust side (src/main.rs) does the work;
// this file asks it to scan and pack, and shows what it reports.
"use strict";

const T = window.__TAURI__;
const invoke = T.core.invoke;
const $ = (id) => document.getElementById(id);

const state = {
  source: null,        // path the user chose (folder, or a game's .msu / .md / .chd)
  recursive: false,
  scan: null,          // { sourceDir, games, problems }
  selected: new Set(), // game ids
  dest: null,
  destChosen: false,   // the user picked the destination (don't follow the source)
  preset: "handheld",
  busy: false,
  status: new Map(),   // id -> { kind, frac, output, packed, original, message }
  done: [],            // outputs written in the last batch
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

// Paths are shown right-to-left so a long one keeps its end visible; the marks keep
// its slashes where they belong.
function pathText(p) { return `\u200E${p}\u200E`; }

function plural(n, word) { return `${n} ${word}${n === 1 ? "" : "s"}`; }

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

// ---------- source ----------

async function scan(path) {
  state.source = path;
  state.scan = null;
  state.status.clear();
  state.done = [];
  render();
  $("footer-text").textContent = "Looking for games…";
  $("footer").classList.remove("hidden");
  try {
    const result = await invoke("scan_source", { path, recursive: state.recursive });
    state.scan = result;
    state.selected = new Set(result.games.map((g) => g.id));
    if (!state.destChosen) state.dest = result.sourceDir;
  } catch (e) {
    state.source = null;
    toast(String(e), true);
  }
  render();
}

async function pickFolder() {
  const path = await T.dialog.open({ directory: true, title: "Choose a folder of MSU-1, MSU-MD or Sega CD games" });
  if (path) scan(path);
}

async function pickMsu() {
  const path = await T.dialog.open({
    title: "Choose a game's .msu, .md or .chd file",
    filters: [{ name: "MSU-1, MSU-MD or Sega CD game", extensions: ["msu", "md", "gen", "chd"] }],
  });
  if (path) scan(path);
}

async function pickDest() {
  const path = await T.dialog.open({ directory: true, title: "Save .hive packs to", defaultPath: state.dest || undefined });
  if (path) { state.dest = path; state.destChosen = true; render(); }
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

// ---------- rendering ----------

function selectedGames() {
  return state.scan ? state.scan.games.filter((g) => state.selected.has(g.id)) : [];
}

function render() {
  const hasSource = state.source !== null;
  $("source-empty").classList.toggle("hidden", hasSource);
  $("source-set").classList.toggle("hidden", !hasSource);
  $("games-card").classList.toggle("hidden", !state.scan);
  const games = state.scan ? state.scan.games : [];
  $("output-card").classList.toggle("hidden", !state.scan || games.length === 0);
  $("footer").classList.toggle("hidden", !hasSource);
  if (hasSource) {
    $("source-path").textContent = pathText(state.source);
    $("source-path").title = state.source;
  }
  document.querySelectorAll(".recursive").forEach((c) => { c.checked = state.recursive; c.disabled = state.busy; });

  if (state.scan) {
    renderGames();
    renderProblems();
    renderOutput();
  }
  renderFooter();
}

function renderGames() {
  const games = state.scan.games;
  const list = $("games");
  list.replaceChildren();
  $("no-games").classList.toggle("hidden", games.length > 0);
  $("games-title").textContent = games.length ? plural(games.length, "game") : "Games";
  const all = $("select-all");
  all.checked = games.length > 0 && state.selected.size === games.length;
  all.indeterminate = state.selected.size > 0 && state.selected.size < games.length;
  all.disabled = state.busy || games.length === 0;
  $("games-total").textContent = games.length
    ? `${bytes(games.reduce((s, g) => s + g.sourceBytes, 0))} as loose files` : "";

  for (const g of games) {
    const on = state.selected.has(g.id);
    const li = el("li", "game" + (on ? "" : " off"));

    const box = el("input");
    box.type = "checkbox";
    box.checked = on;
    box.disabled = state.busy;
    box.setAttribute("aria-label", `Pack ${g.name}`);
    box.addEventListener("change", () => {
      if (box.checked) state.selected.add(g.id); else state.selected.delete(g.id);
      render();
    });
    li.append(box);

    const info = el("div");
    info.append(el("div", "game-name", g.name));
    const system = { megadrive: "Mega Drive", megacd: "Sega CD" }[g.system] || "SNES";
    const parts = [system, plural(g.tracks, "track"), `${duration(g.audioSeconds)} of music`];
    if (g.dataBytes) parts.push(`data ${bytes(g.dataBytes)}`);
    if (g.folder) parts.push(`in ${g.folder}`);
    info.append(el("div", "game-sub", parts.join(" · ")));
    if (g.noFlac && state.preset === "archival") {
      const kind = g.system === "megacd" ? "Sega CD" : "MSU-MD";
      const n = el("div", "game-note", `Packs at Balanced (no FLAC for ${kind})`);
      n.title = `Genesis Plus GX can't play FLAC, so ${kind} games are packed with Balanced (Vorbis) instead.`;
      info.append(n);
    }
    if (g.warnings.length) {
      const w = el("div", "game-warn", `⚠ ${g.warnings[0]}${g.warnings.length > 1 ? ` (+${g.warnings.length - 1} more)` : ""}`);
      w.title = g.warnings.join("\n");
      info.append(w);
    }
    li.append(info);

    const st = state.status.get(g.id);
    const size = el("div", "game-size");
    if (st && st.kind === "done") {
      size.append(`${bytes(st.original)} → `);
      size.append(el("b", null, bytes(st.packed)));
    } else {
      size.append(`${bytes(g.sourceBytes)} → about `);
      size.append(el("b", null, bytes(g.estimates[state.preset])));
    }
    li.append(size);

    li.append(statusCell(g, st));
    if (st && st.kind === "failed") li.append(el("div", "game-error", st.message));
    list.append(li);
  }
}

function statusCell(g, st) {
  const cell = el("div", "status");
  if (!st) {
    cell.classList.add("ready");
    cell.textContent = state.selected.has(g.id) ? "Ready" : "Not packing";
    return cell;
  }
  cell.classList.add(st.kind);
  switch (st.kind) {
    case "waiting": cell.textContent = "Waiting"; break;
    case "packing": {
      cell.textContent = st.text || "Starting…";
      const bar = el("div", "mini");
      const fill = el("div");
      fill.style.width = `${Math.round(st.frac * 100)}%`;
      bar.append(fill);
      cell.append(bar);
      break;
    }
    case "done": cell.textContent = `✓ ${Math.round((st.packed / st.original) * 100)}% of original`; break;
    case "skipped": cell.textContent = "Skipped: pack exists"; break;
    case "cancelled": cell.textContent = "Cancelled"; break;
    case "notstarted": cell.textContent = "Not started"; break;
    case "failed": cell.textContent = "Failed"; cell.title = st.message; break;
  }
  return cell;
}

function renderProblems() {
  const problems = state.scan.problems;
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

function renderOutput() {
  const sel = selectedGames();
  for (const span of document.querySelectorAll(".preset-size")) {
    const total = sel.reduce((s, g) => s + g.estimates[span.dataset.preset], 0);
    span.textContent = sel.length ? `about ${bytes(total)}` : "";
  }
  document.querySelectorAll('input[name="preset"]').forEach((r) => {
    r.checked = r.value === state.preset;
    r.disabled = state.busy;
  });
  $("dest-path").textContent = state.dest ? pathText(state.dest) : "Choose a folder";
  $("dest-path").title = state.dest || "";
  $("pick-dest").disabled = state.busy;
  $("change-source").disabled = state.busy;
  $("change-source-file").disabled = state.busy;
}

function renderFooter() {
  const text = $("footer-text");
  const pack = $("pack");
  if (!state.scan) { pack.classList.add("hidden"); return; }
  const sel = selectedGames();
  const games = state.scan.games;

  if (state.busy) return;   // the progress handlers own the footer while packing

  $("overall").classList.add("hidden");
  $("cancel").classList.add("hidden");
  pack.classList.toggle("hidden", games.length === 0);
  pack.disabled = sel.length === 0 || !state.dest;
  pack.textContent = sel.length > 1 ? `Pack ${sel.length} games` : "Pack";
  $("reveal").classList.toggle("hidden", state.done.length === 0);

  if (state.summary) {
    text.textContent = state.summary;
  } else if (games.length === 0) {
    text.textContent = "";
  } else {
    const est = sel.reduce((s, g) => s + g.estimates[state.preset], 0);
    const src = sel.reduce((s, g) => s + g.sourceBytes, 0);
    text.textContent = sel.length
      ? `${sel.length} of ${plural(games.length, "game")} selected · about ${bytes(est)} from ${bytes(src)}`
      : "No games selected";
  }
}

// ---------- packing ----------

let current = null; // { id, hasData, index, total }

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

function updateOverall() {
  if (!current) return;
  const st = state.status.get(current.id);
  const frac = (current.index + (st ? st.frac : 0)) / current.total;
  $("overall-fill").style.width = `${Math.round(frac * 100)}%`;
  const g = state.scan.games.find((x) => x.id === current.id);
  const step = st && st.text ? `: ${st.text.toLowerCase()}` : "";
  $("footer-text").textContent = current.total > 1
    ? `Packing ${current.index + 1} of ${current.total} · ${g.name}${step}`
    : `Packing ${g.name}${step}`;
}

T.event.listen("progress", ({ payload }) => {
  const st = state.status.get(payload.id);
  if (!st || st.kind !== "packing") return;
  const f = fraction(payload.progress, st.hasData);
  if (f !== null) st.frac = Math.max(st.frac, f);
  const t = stepText(payload.progress);
  if (t) st.text = t;
  renderGames();
  updateOverall();
});

T.event.listen("game", ({ payload }) => {
  const id = payload.id;
  const g = state.scan.games.find((x) => x.id === id);
  switch (payload.status) {
    case "packing":
      current = { ...current, id, index: current.order.indexOf(id) };
      state.status.set(id, { kind: "packing", frac: 0, hasData: !!(g && g.dataBytes !== null), text: "Starting" });
      break;
    case "done":
      state.status.set(id, { kind: "done", original: payload.originalBytes, packed: payload.packedBytes, output: payload.output });
      state.done.push(payload.output);
      break;
    case "skipped": state.status.set(id, { kind: "skipped" }); break;
    case "cancelled": state.status.set(id, { kind: "cancelled" }); break;
    case "failed": state.status.set(id, { kind: "failed", message: payload.message }); break;
  }
  renderGames();
  updateOverall();
});

async function startPack() {
  const ids = selectedGames().map((g) => g.id);
  if (!ids.length || !state.dest) return;

  let replace = false;
  try {
    const existing = await invoke("existing_outputs", { ids, dest: state.dest });
    if (existing.length) {
      replace = await T.dialog.ask(
        existing.length === 1
          ? "A pack for one of these games is already in the destination folder. Replace it, or skip that game?"
          : `${existing.length} of these games already have a pack in the destination folder. Replace them, or skip those games?`,
        { title: "Packs already exist", kind: "warning", okLabel: "Replace", cancelLabel: "Skip them" },
      );
    }
  } catch (e) { toast(String(e), true); return; }

  state.busy = true;
  state.summary = null;
  state.done = [];
  state.status.clear();
  for (const id of ids) state.status.set(id, { kind: "waiting" });
  current = { id: ids[0], index: 0, total: ids.length, order: ids };
  render();
  $("pack").classList.add("hidden");
  $("reveal").classList.add("hidden");
  const cancel = $("cancel");
  cancel.classList.remove("hidden");
  cancel.disabled = false;
  cancel.textContent = "Cancel";
  $("overall").classList.remove("hidden");
  $("overall-fill").style.width = "0%";
  $("footer-text").textContent = "Starting…";

  let sum = null;
  try {
    sum = await invoke("pack_games", { ids, dest: state.dest, preset: state.preset, replace });
  } catch (e) {
    toast(String(e), true);
  }
  state.busy = false;
  current = null;

  if (sum) {
    const parts = [];
    if (sum.packed) parts.push(`Packed ${plural(sum.packed, "game")}: ${bytes(sum.originalBytes)} → ${bytes(sum.packedBytes)}`);
    if (sum.skipped) parts.push(`${sum.skipped} skipped`);
    if (sum.failed) parts.push(`${sum.failed} failed`);
    if (sum.cancelled) parts.push("cancelled");
    state.summary = parts.join(" · ") || "Nothing packed";
  }
  // Games the batch never reached (cancelled, or the batch failed to start).
  for (const [id, st] of state.status) if (st.kind === "waiting") state.status.set(id, { kind: "notstarted" });
  render();
}

// ---------- wiring ----------

$("pick-folder").addEventListener("click", pickFolder);
$("pick-msu").addEventListener("click", pickMsu);
$("change-source").addEventListener("click", pickFolder);
$("change-source-file").addEventListener("click", pickMsu);
$("pick-dest").addEventListener("click", pickDest);
$("check-hive").addEventListener("click", () => checkHive());
$("pack").addEventListener("click", startPack);
$("cancel").addEventListener("click", async () => {
  $("cancel").disabled = true;
  $("cancel").textContent = "Cancelling…";
  await invoke("cancel_pack");
});
$("reveal").addEventListener("click", () => {
  if (state.done.length) T.opener.revealItemInDir(state.done[0]);
});
$("select-all").addEventListener("change", (e) => {
  state.selected = e.target.checked ? new Set(state.scan.games.map((g) => g.id)) : new Set();
  render();
});
document.querySelectorAll(".recursive").forEach((c) => c.addEventListener("change", () => {
  state.recursive = c.checked;
  if (state.source) scan(state.source); else render();
}));
document.querySelectorAll('input[name="preset"]').forEach((r) => r.addEventListener("change", () => {
  state.preset = r.value;
  state.summary = null;
  render();
}));

// Dropping a folder or a game's file scans it; dropping a .hive checks it.
T.webview.getCurrentWebview().onDragDropEvent(({ payload }) => {
  const veil = $("drag-veil");
  if (payload.type === "enter" || payload.type === "over") {
    if (!state.busy) { veil.classList.remove("hidden"); document.body.classList.add("dragging"); }
  } else {
    veil.classList.add("hidden");
    document.body.classList.remove("dragging");
    if (payload.type === "drop" && !state.busy && payload.paths && payload.paths.length) {
      const path = payload.paths[0];
      if (/\.hive$/i.test(path)) checkHive(path); else scan(path);
    }
  }
});

render();
