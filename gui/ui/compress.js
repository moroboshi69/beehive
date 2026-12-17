// The Compress screen: a queue of games, each compressed into its own .hive, a few at a
// time (Settings). The queue and the compressed games (the history) are remembered
// between launches.
"use strict";

// The quality steps, smallest first: the slider's positions.
const STEPS = [
  { id: "smallest", name: "Smallest", desc: "About 20 MB per hour of music. Muffled; saves the most space." },
  { id: "tiny", name: "Tiny", desc: "About 34 MB per hour. Fine on a handheld's speaker." },
  { id: "small", name: "Small", desc: "About 41 MB per hour. A little clearer." },
  { id: "handheld", name: "Handheld", desc: "About 55 MB per hour. Good on headphones. The default." },
  { id: "balanced", name: "Balanced", desc: "About 80 MB per hour. Higher quality." },
  { id: "high", name: "High", desc: "About 107 MB per hour. Close to the original." },
  { id: "archival", name: "Lossless", desc: "300–380 MB per hour. Exactly the original. ((SNES)) MSU-1 games only; other games use ((High)) instead." },
];
// The Audio quality ⓘ: every step, smallest to lossless, in the slider's own words.
$("quality-info").dataset.long = [...STEPS.map((x) => `**${x.name}** ${x.desc}`), "--", "Each game in the queue can also have its own quality."].join("|");
const stepName = (id) => (STEPS.find((s) => s.id === id) || STEPS[3]).name;

const state = {
  // Queue items: { id, info, preset (own quality, or null), selected, open, status, frac, text, message }
  // status: waiting | packing | skipped | failed. Compressed games move to `history`.
  queue: [],
  // Compressed games, oldest first, kept between launches:
  // { key, name, system, tracks, output, originalBytes, packedBytes, preset, seconds, at }
  history: saved("history", []),
  problems: [],
  preset: saved("preset", "handheld"),
  // What disc games are made into by default: "hive" or "chd".
  format: saved("format", "hive"),
  recursive: saved("recursive", false),
  running: false,
  cancelling: false,
  run: null, // this run: { replace, taken, packed, original, packedBytes, failed, skipped, rows }
  summary: null,
  lastRun: null,
};

// ---------- quality and size estimates ----------

function presetOf(item) { return item.preset || state.preset; }

// What a game is made into: its own choice, else the default if the game can be that,
// else the one thing it can be.
function formatOf(item) {
  const f = item.info.formats || ["hive"];
  if (item.format && f.includes(item.format)) return item.format;
  return f.includes(state.format) ? state.format : f[0];
}
const isChd = (item) => formatOf(item) === "chd";

// The .hive's expected size: the ROM as it is, the data after zstd and the music at
// this step's bytes per second. Measuring a game replaces its ratio and rates.
function estimate(info, preset) {
  return Math.round(info.storedBytes + (info.dataBytes || 0) * info.dataRatio + info.audioSeconds * info.audioRates[preset]);
}
const estimateOf = (item) => (isChd(item) ? item.info.chdEstimate : estimate(item.info, presetOf(item)));
const fixedOf = (info) => Math.round(info.storedBytes + (info.dataBytes || 0) * info.dataRatio);

// Where a game's file goes: the folder chosen on this page (an override, until the app
// quits or "Use defaults"), else its system's own folder from Settings, else the default.
// The bee animation in the footer (bee-scene.js), shown while games are compressing.
const bee = new BeeScene($("bee-scene"));

function destFor(item) { return state.destOverride || defaultDestFor(item.info.system); }
// A multi-disc game's discs go into a hidden folder named after it, beside its new .m3u
// ("Snatcher.m3u" and ".Snatcher/"), the way handhelds list such games once.
function discFolder(item) {
  const d = destFor(item), set = item.info.set;
  if (!d || !set) return d;
  const sep = d.includes("\\") && !d.includes("/") ? "\\" : "/";
  return `${d.replace(/[\\/]+$/, "")}${sep}.${set.title}`;
}
const setLabel = (set) => `Disc ${set.disc} of ${set.discs}`;
function defaultDestFor(system) { return settings.systemDest[system] || settings.dest; }

// ---------- adding games ----------

// `quiet`: report nothing (addPaths reports the totals once).
async function addPath(path, quiet = false) {
  try {
    const r = await invoke("add_source", { path, recursive: state.recursive, groupDiscs: settings.groupDiscs });
    for (const info of r.games) {
      state.queue.push({ id: info.id, info, preset: null, format: null, selected: true, open: false, status: "waiting", frac: 0 });
    }
    const known = new Set(state.problems.map((p) => p.path));
    for (const p of r.problems) if (!known.has(p.path)) state.problems.push(p);
    if (!settings.dest) saveSetting("dest", r.sourceDir);
    state.summary = null;
    if (quiet) return r;
    const parts = [];
    if (r.games.length) parts.push(`Added ${plural(r.games.length, "game")}`);
    if (r.duplicates) parts.push(`${r.duplicates} already in the queue`);
    if (r.problems.length) parts.push(`${plural(r.problems.length, "file")} couldn't be used`);
    if (!r.games.length && !r.duplicates && !r.problems.length) parts.push("No games found there");
    toast(parts.join(" · "), !r.games.length && !r.duplicates, 4000);
    return r.games.length;
  } catch (e) {
    if (/stopped/.test(String(e))) toast(`Stopped looking in ${baseName(path) || path}`, false, 4000);
    else toast(String(e), true, 8000);
    return quiet ? null : 0;
  }
}

// Adding: a big folder can take a while to look through, so its progress shows in the
// footer with a Stop button; other games can still be added meanwhile.
async function addPaths(paths) {
  if (!state.searches) invoke("start_search").catch(() => {});
  state.searches = (state.searches || 0) + 1;
  state.searchAt = state.searchAt || { folders: 0, folder: paths[0] };
  renderSearch();
  try {
    if (paths.length === 1) await addPath(paths[0]);
    else {
      // Several picked at once: one message with the totals.
      let games = 0, dups = 0, bad = 0, failed = 0;
      for (const p of paths) {
        const r = await addPath(p, true);
        if (!r) { failed++; continue; }
        games += r.games.length; dups += r.duplicates || 0; bad += r.problems.length;
      }
      const parts = [];
      if (games) parts.push(`Added ${plural(games, "game")}`);
      if (dups) parts.push(`${dups} already in the queue`);
      if (bad) parts.push(`${plural(bad, "file")} couldn't be used`);
      if (!games && !dups && !bad && !failed) parts.push("No games found there");
      if (parts.length) toast(parts.join(" · "), !games && !dups, 4000);
    }
  } finally {
    state.searches -= 1;
    if (!state.searches) state.searchAt = null;
    renderCompress();
  }
}

function renderSearch() {
  if (!state.searches || state.running) return;
  const text = $("footer-text");
  text.replaceChildren();
  const at = state.searchAt || {};
  text.append(`Looking for games… ${at.folders ? `${plural(at.folders, "folder")} checked · ` : ""}`);
  const where = el("span", "muted", baseName(at.folder || "") || "");
  where.title = at.folder || "";
  const stop = el("button", "link", "Stop");
  stop.addEventListener("click", () => invoke("cancel_search"));
  text.append(where, " · ", stop);
}
T.event.listen("search-progress", ({ payload }) => {
  if (!state.searches) return;
  state.searchAt = payload;
  renderSearch();
});

// The + button: one picker for files or a folder. One file adds that game, several add
// each of theirs, and a folder (or Open with nothing selected) adds every game in it.
async function addGamesMenu() {
  const paths = await invoke("pick_games", { start: settings.lastAddDir || null });
  if (!paths.length) return;
  const first = paths[0];
  saveSetting("lastAddDir", paths.length === 1 && !/\.[A-Za-z0-9]{2,4}$/.test(first) ? first : first.replace(/\/[^/]*$/, ""));
  addPaths(paths);
}

// "Save to": Defaults unless a folder is chosen here, which then overrides every system's
// default folder until the app quits or "Use defaults" is pressed.
async function pickDest() {
  const path = await T.dialog.open({ directory: true, title: "Save compressed games to", defaultPath: state.destOverride || settings.dest || undefined });
  if (!path) return;
  state.destOverride = path;
  renderCompress();
}

function useDefaultDests() {
  state.destOverride = null;
  renderCompress();
}

// Asks before a run, naming where its files will go: each system's folder, or the override.
function confirmRun() {
  return new Promise((resolve) => {
    const games = toDo();
    openModal((m) => {
      m.append(el("h2", null, `Compress ${plural(games.length, "game")}?`));
      if (state.destOverride) {
        m.append(el("p", null, "The compressed files will be saved in:"));
        const where = el("p");
        where.append(pathChip(state.destOverride, async () => {
          const d = await chooseFolder("Save compressed games to", state.destOverride);
          if (d) { state.destOverride = d; closeModal(); renderCompress(); confirmRun().then(resolve); }
        }));
        m.append(where);
      } else {
        m.append(el("p", null, "The compressed files will be saved in each system's default folder:"));
        const counts = new Map();
        for (const g of games) counts.set(g.info.system, (counts.get(g.info.system) || 0) + 1);
        const ul = el("ul", "small-list");
        for (const [k, n] of counts) {
          const li = el("li");
          const to = defaultDestFor(k);
          // A click on the folder gives this system a folder of its own (as in Settings).
          li.append(valueChip(k), ` ${plural(n, "game")} → `, pathChip(to, async () => {
            const d = await chooseFolder(`Save ${SYSTEMS[k] || k} games to`, to);
            if (d) { saveSetting("systemDest", { ...settings.systemDest, [k]: d }); closeModal(); renderCompress(); confirmRun().then(resolve); }
          }));
          ul.append(li);
        }
        m.append(ul);
      }
      // Room on each drive for what's going there, and the battery, checked meanwhile.
      const checks = el("div", "run-checks");
      m.append(checks);
      const needs = games.filter((g) => destFor(g)).map((g) => ({ path: destFor(g), bytes: estimateOf(g) || 0 }));
      invoke("run_checks", { needs }).then((c) => {
        for (const s of c.short) {
          const p = el("p", "warn-note");
          p.append(`Not enough room: these need about ${bytes(s.need)}, and only ${bytes(s.free)} is free on the drive with `, pathChip(s.path, null), ". Compressing would stop when it fills up.");
          checks.append(p);
        }
        if (c.battery != null) checks.append(el("p", "warn-note", `Your Mac is running on battery (${c.battery}%). A long run uses a lot of power: plug it in if you can.`));
      }).catch(() => {});
      const row = el("div", "modal-actions");
      const cancel = el("button", null, "Cancel");
      cancel.addEventListener("click", () => { closeModal(); resolve(false); });
      row.append(cancel);
      if (state.destOverride) {
        const defs = el("button", null, "Use the default folders instead");
        defs.addEventListener("click", () => { closeModal(); useDefaultDests(); confirmRun().then(resolve); });
        row.append(defs);
      }
      const go = el("button", "primary", "Compress");
      go.addEventListener("click", () => { closeModal(); resolve(true); });
      row.append(go);
      m.append(row);
    }, false);
  });
}

// ---------- removing, and undoing it ----------

// What the last removal took away: { history, problems, removed: [{ item, index }] }.
let undoable = null;

// Takes `items` out of the queue (and the app's list of games), remembering where they were.
function takeOut(items) {
  const removed = items.map((item) => ({ item, index: state.queue.indexOf(item) })).sort((a, b) => a.index - b.index);
  state.queue = state.queue.filter((i) => !items.includes(i));
  for (const { item } of removed) if (item.id !== null) invoke("remove_game", { id: item.id });
  return removed;
}

function offerUndo(text, snapshot) {
  undoable = snapshot;
  toast(text, false, 8000, { label: "Undo", run: undo });
}

async function undo() {
  const u = undoable;
  undoable = null;
  if (!u) return;
  $("toast").classList.add("hidden");
  state.history = u.history;
  save("history", state.history);
  state.problems = u.problems;
  // The removed games go back where they were; the app has to find their files again.
  for (const { item, index } of u.removed) {
    item.id = null;
    item.checking = true;
    state.queue.splice(Math.min(index, state.queue.length), 0, item);
  }
  state.summary = null;
  renderCompress();
  for (const { item } of u.removed) await recheck(item);
}

function snapshot(removed) {
  return { history: state.history.slice(), problems: state.problems.slice(), removed };
}

function removeItem(item) {
  const before = snapshot([]);
  before.removed = takeOut([item]);
  renderCompress();
  offerUndo(`Removed ${item.info.name}`, before);
}

function removeHistory(h) {
  const before = snapshot([]);
  state.history = state.history.filter((x) => x !== h);
  save("history", state.history);
  renderCompress();
  offerUndo(`Took ${h.name} off the list (the .hive stays)`, before);
}

function clearFinished() {
  const before = snapshot([]);
  const n = state.history.length;
  state.history = [];
  save("history", state.history);
  before.removed = takeOut(state.queue.filter((i) => i.status === "skipped" || i.status === "failed"));
  state.summary = null;
  renderCompress();
  offerUndo(`Cleared ${plural(n + before.removed.length, "game")}`, before);
}

function removeAll() {
  if (state.running) return;
  const n = state.queue.length + state.history.length;
  if (!n) return;
  const before = snapshot([]);
  before.removed = takeOut(state.queue.slice());
  state.history = [];
  state.problems = [];
  state.summary = null;
  save("history", state.history);
  renderCompress();
  offerUndo(`Removed ${plural(n, "game")} (.hive files already made stay where they are)`, before);
}

// ---------- the queue between launches ----------

// Waiting and failed games are kept with what the app knew of them, so the queue shows at
// once next time; their files are then looked at again in the background.
let saveTimer = null;
function saveQueue() {
  clearTimeout(saveTimer);
  saveTimer = setTimeout(() => {
    save("queue", state.queue.map((i) => ({
      info: i.info, preset: i.preset, format: i.format || null, selected: i.selected,
      status: i.status === "failed" ? "failed" : "waiting", message: i.status === "failed" ? i.message : null,
    })));
  }, 400);
}

// Finds a game's files again (after a launch, or an undo): it gets a new id, and a fresh
// description that keeps what measuring found if the files haven't changed.
async function recheck(item, again = false) {
  item.checking = true;
  if (again) renderCompress();
  try {
    const r = await invoke("add_source", { path: item.info.path, recursive: false });
    const info = r.games[0];
    if (!info) throw new Error(r.duplicates ? "it's in the queue already" : "no game there");
    if (!state.queue.includes(item)) { invoke("remove_game", { id: info.id }); return; }
    // A disc found again on its own still belongs to its game.
    if (item.info.set && !info.set) info.set = item.info.set;
    if (item.info.measured && info.sourceBytes === item.info.sourceBytes) {
      Object.assign(info, { audioRates: item.info.audioRates, dataRatio: item.info.dataRatio, measured: true });
    }
    item.id = info.id;
    item.info = info;
    if (item.missing) { item.status = "waiting"; item.message = null; item.missing = false; }
  } catch (e) {
    item.id = null;
    item.missing = true;
    item.status = "failed";
    item.message = `Its files aren't there any more (${String(e).replace(/^Error: /, "")})`;
  } finally {
    item.checking = false;
    renderCompress();
  }
}

async function restoreQueue() {
  const kept = saved("queue", []);
  if (!kept.length) return;
  state.queue = kept.filter((k) => k.info && k.info.audioRates).map((k) => ({
    id: null, info: k.info, preset: k.preset, format: k.format || null, selected: k.selected !== false, open: false,
    status: k.status, message: k.message, frac: 0, checking: true,
  }));
  renderCompress();
  for (const item of state.queue.slice()) await recheck(item);
}

// ---------- measuring ----------

async function measureItem(item) {
  if (item.id === null || item.measuring) return;
  item.measuring = true;
  renderCompress();
  try {
    const m = await invoke("measure_game", { id: item.id });
    if (Object.keys(m.audioRates).length) item.info.audioRates = m.audioRates;
    if (m.dataRatio !== null && m.dataRatio !== undefined) item.info.dataRatio = m.dataRatio;
    item.info.measured = true;
  } catch (e) {
    if (String(e) !== "cancelled") toast(`Couldn't measure ${item.info.name}: ${e}`, true, 6000);
  } finally {
    item.measuring = false;
    renderCompress();
  }
}

// ---------- error details ----------

async function copyDetails(d) {
  let version = "";
  try { version = await T.app.getVersion(); } catch { /* not in the app */ }
  copyText([
    `Beehive ${version}`.trim(),
    `Game: ${d.name}`,
    `File: ${d.path}`,
    d.format === "chd" ? "Making: .chd" : `Quality: ${stepName(d.preset)}`,
    `Error: ${d.message}`,
  ].join("\n"));
}

// ---------- rendering ----------

const waiting = () => state.queue.filter((i) => i.status === "waiting");
const toDo = () => waiting().filter((i) => i.selected && i.id !== null);

function renderCompress() {
  const any = state.queue.length > 0 || state.history.length > 0;
  $("empty").classList.toggle("hidden", any);
  $("queue-card").classList.toggle("hidden", !any);
  document.querySelectorAll(".recursive").forEach((c) => { c.checked = state.recursive; });
  if (any) renderQueue();
  renderProblems();
  renderQuality();
  renderFooter();
  const w = toDo().length;
  $("compress-badge").textContent = state.running ? "…" : String(w);
  $("compress-badge").classList.toggle("hidden", !state.running && !w);
  saveQueue();
}

function renderQueue() {
  const list = $("queue");
  list.replaceChildren();
  // Still to do first (in queue order), then games that failed or were skipped, then
  // compressed games, newest first.
  const rank = (i) => (i.status === "waiting" || i.status === "packing" ? 0 : 1);
  const ordered = [...state.queue].sort((a, b) => rank(a) - rank(b));
  // A multi-disc game: a heading, then its discs together under it.
  const shown = new Set();
  for (const item of ordered) {
    if (shown.has(item)) continue;
    const set = item.info.set;
    if (!set) { list.append(itemRow(item)); continue; }
    const discs = ordered.filter((i) => i.info.set && i.info.set.key === set.key && !shown.has(i))
      .sort((a, b) => a.info.set.disc - b.info.set.disc);
    list.append(setHead(set, discs));
    for (const d of discs) { shown.add(d); list.append(itemRow(d)); }
  }
  for (const h of [...state.history].reverse()) list.append(historyRow(h));

  const w = waiting(), packing = state.queue.filter((i) => i.status === "packing").length;
  const unticked = w.filter((i) => !i.selected).length;
  const parts = [];
  if (packing) parts.push(`${packing} compressing`);
  if (w.length) parts.push(`${w.length} waiting${unticked ? ` (${unticked} not selected)` : ""}`);
  if (state.history.length) parts.push(`${state.history.length} done`);
  const failed = state.queue.filter((i) => i.status === "failed").length;
  if (failed) parts.push(`${failed} failed`);
  $("queue-counts").textContent = parts.join(" · ");
  $("clear-finished").disabled = !state.history.length && !state.queue.some((i) => i.status === "skipped" || i.status === "failed");
  $("remove-all").disabled = state.running || (!state.queue.length && !state.history.length);
  const all = $("select-all");
  all.disabled = !w.length;
  all.checked = w.length > 0 && w.every((i) => i.selected);
  all.indeterminate = w.some((i) => i.selected) && !all.checked;
}

// The heading over a multi-disc game's discs: select or remove them all at once.
function setHead(set, discs) {
  const li = el("li", "game set-head");
  const waitingDiscs = discs.filter((d) => d.status === "waiting" && d.id !== null);
  const tick = el("input");
  tick.type = "checkbox";
  tick.checked = waitingDiscs.length > 0 && waitingDiscs.every((d) => d.selected);
  tick.indeterminate = !tick.checked && waitingDiscs.some((d) => d.selected);
  tick.disabled = !waitingDiscs.length;
  tick.title = "Compress every disc of this game in the next run";
  tick.setAttribute("aria-label", `Compress ${set.title}`);
  tick.addEventListener("change", () => { for (const d of waitingDiscs) d.selected = tick.checked; renderCompress(); });
  const tc = el("label", "tick-cell");
  tc.append(tick);
  li.append(tc, el("span"));
  const info = el("div");
  info.append(el("div", "game-name", set.title));
  const note = el("div", "game-sub");
  const missing = set.discs - discs.length;
  note.append(rich(`${set.discs} discs · makes ((${set.title}.m3u)), its discs in a hidden folder ((.${set.title}))${missing > 0 ? ` · ${plural(missing, "disc")} done or not in the queue` : ""}`));
  info.append(note);
  li.append(info, el("span"), el("span"));
  const actions = el("div", "actions");
  if (!state.running && !discs.some((d) => d.status === "packing")) {
    actions.append(iconButton("Remove the whole game from the queue", "×", () => {
      const before = snapshot([]);
      before.removed = takeOut(discs);
      renderCompress();
      offerUndo(`Removed ${set.title}`, before);
    }));
  }
  li.append(actions);
  li.title = set.m3u || "";
  return li;
}

function historyRow(h) {
  const li = el("li", "game done");
  li.append(el("span", "tick-cell", "✓"));
  li.append(el("span"));
  const info = el("div");
  info.append(el("div", "game-name", h.name));
  info.append(sub([h.set ? `${h.set.title}, ${setLabel(h.set)}` : "", SYSTEMS[h.system] || "", plural(h.tracks, "track"), `compressed ${when(h.at)}`]));
  const size = el("div", "game-size");
  size.append(`${bytes(h.originalBytes)} → `, el("b", null, bytes(h.packedBytes)), " · ", el("span", "saving", saving(h.originalBytes, h.packedBytes)));
  info.append(size);
  li.append(info);

  li.append(el("div", "quality-cell", h.format === "chd" ? ".chd" : stepName(h.preset)));
  const st = el("div", "status done", "Done");
  st.append(el("div", "status-sub", `in ${duration(h.seconds)}`));
  li.append(st);

  const actions = el("div", "actions");
  // A disc of a multi-disc game: the Library lists its .m3u.
  if (h.format !== "chd") actions.append(iconButton("Play in Beehive", PLAY_ICON, () => openHiveInPlayer(h.output)));
  actions.append(iconButton("Show in Files", LIBRARY_ICON, () => showInLibrary(h.playlist || h.output)));
  actions.append(iconButton("Show in Finder", FOLDER_ICON, () => reveal(h.output)));
  actions.append(iconButton(`Remove from the list (the ${h.format === "chd" ? ".chd" : ".hive"} stays)`, "×", () => removeHistory(h)));
  li.append(actions);
  li.title = h.output;
  li.addEventListener("contextmenu", (e) => {
    e.preventDefault();
    showMenu(li, [
      { label: "Play in Beehive", disabled: h.format === "chd", action: () => openHiveInPlayer(h.output) },
      { label: "Show in Files", action: () => showInLibrary(h.playlist || h.output) },
      { label: "Show in Finder", action: () => reveal(h.output) },
      "-",
      { label: "Remove from the list", action: () => removeHistory(h) },
    ]);
  });
  return li;
}

// A waiting game's menu, from its ⋯ or a right-click.
let tickAnchor = null;
function itemMenu(item) {
  const waiting = item.status === "waiting" && item.id !== null;
  const entries = [
    { label: item.open ? "Hide details" : "Show what's in this game", action: () => { item.open = !item.open; renderCompress(); } },
    { label: item.selected ? "Leave out of the next run" : "Compress in the next run", disabled: !waiting, action: () => { item.selected = !item.selected; renderCompress(); } },
  ];
  if (item.status === "failed") entries.push({ label: item.id === null ? "Look again" : "Try again", action: () => {
    if (item.id === null) { recheck(item, true); return; }
    item.status = "waiting"; item.message = null; item.selected = true; renderCompress();
  } });
  entries.push({ label: "Show in Finder", action: () => reveal(item.info.path) }, "-",
    { label: "Remove from the queue", disabled: item.status === "packing" || state.running, action: () => removeItem(item) });
  return entries;
}

function itemRow(item) {
  const g = item.info;
  const li = el("li", `game ${item.status}${item.selected ? "" : " unticked"}${item.checking ? " checking" : ""}${item.info.set ? " in-set" : ""}`);

  const tick = el("input");
  tick.type = "checkbox";
  tick.checked = item.selected;
  tick.disabled = item.status !== "waiting" || item.id === null;
  tick.title = "Compress this game in the next run";
  tick.setAttribute("aria-label", `Compress ${g.name}`);
  tick.addEventListener("click", (e) => {
    // Shift-click ticks (or unticks) every waiting game from the last one clicked.
    const waiting = state.queue.filter((x) => x.status === "waiting" && x.id !== null);
    const a = waiting.indexOf(tickAnchor), b = waiting.indexOf(item);
    if (e.shiftKey && a >= 0 && b >= 0) for (const x of waiting.slice(Math.min(a, b), Math.max(a, b) + 1)) x.selected = tick.checked;
    item.selected = tick.checked;
    tickAnchor = item;
    renderCompress();
  });
  const tc = el("label", "tick-cell");
  tc.append(tick);
  li.append(tc);

  const exp = el("button", `icon expander${item.open ? " open" : ""}`);
  exp.innerHTML = CHEVRON;
  exp.title = item.open ? "Hide details" : "Show what's in this game";
  exp.setAttribute("aria-expanded", String(!!item.open));
  exp.setAttribute("aria-label", exp.title);
  exp.addEventListener("click", () => { item.open = !item.open; renderCompress(); });
  li.append(exp);

  const info = el("div");
  info.append(el("div", "game-name", g.name));
  const music = `${duration(g.audioSeconds)} of music`;
  info.append(sub([g.set ? setLabel(g.set) : "", SYSTEMS[g.system], plural(g.tracks, "track"), music, g.dataBytes ? `data ${bytes(g.dataBytes)}` : ""]));
  if (g.warnings.length) {
    const w = el("div", "game-warn", `⚠ ${g.warnings[0]}${g.warnings.length > 1 ? ` (+${g.warnings.length - 1} more)` : ""}`);
    w.title = g.warnings.join("\n");
    info.append(w);
  }
  const size = el("div", "game-size");
  size.append(`${bytes(g.sourceBytes)} → about `, el("b", null, bytes(estimateOf(item))));
  info.append(size);
  li.append(info);
  li.title = g.path;

  const choice = el("div", "choice-cell");
  choice.append(formatMenu(item));
  if (!isChd(item)) choice.append(qualityMenu(item));
  li.append(choice);
  li.append(statusCell(item));

  const actions = el("div", "actions");
  const more = iconButton("More", MORE_ICON, () => showMenu(more, itemMenu(item)));
  more.tabIndex = -1;
  actions.append(more);
  li.append(actions);
  li.addEventListener("contextmenu", (e) => { e.preventDefault(); showMenu(li, itemMenu(item)); });

  if (item.status === "failed") {
    const err = el("div", "game-error", item.message);
    const again = el("button", "link", item.id === null ? "Look again" : "Try again");
    again.addEventListener("click", () => {
      if (item.id === null) { recheck(item, true); return; }
      item.status = "waiting"; item.message = null; item.selected = true; renderCompress();
    });
    const copy = el("button", "link", "Copy details");
    copy.addEventListener("click", () => copyDetails({ name: g.name, path: g.path, preset: presetOf(item), format: formatOf(item), message: item.message }));
    err.append(" ", again, copy);
    li.append(err);
  }
  if (item.status === "waiting" && item.existing) {
    const note = el("div", "game-note");
    note.append(`Not compressed: there's already a file at ${item.existing}. `);
    const show = el("button", "link", "Show in Finder");
    show.addEventListener("click", () => reveal(item.existing));
    note.append(show);
    li.append(note);
  }
  if (item.open) li.append(details(item));
  // A click anywhere on the row (not on its controls or its details) opens or closes it.
  li.addEventListener("click", (e) => {
    if (e.target.closest("button, input, select, label, a, .game-details, .chd-details, .vchip, [contenteditable]")) return;
    if (window.getSelection && String(window.getSelection()).trim()) return;
    item.open = !item.open;
    renderCompress();
  });
  li.classList.add("openable");
  return li;
}

// What's in the original, and what compressing should make of it.
function details(item) {
  if (isChd(item)) return chdDetails(item);
  const g = item.info;
  const box = el("div", "game-details");
  const p = presetOf(item);
  const used = p === "archival" && g.noFlac ? "high" : p;
  const total = estimate(g, p);
  const fixed = fixedOf(g);
  const music = Math.max(0, total - fixed);
  const fileBytes = (kinds) => g.files.filter((f) => kinds(f.kind)).reduce((s, f) => s + f.bytes, 0);
  const isMusic = (k) => /^Track/.test(k);
  const est = el("table", "est");
  const row = (label, from, to, note, cls) => {
    const tr = el("tr", cls || null);
    const first = el("td");
    first.append(label);
    tr.append(first, el("td", "num", from), el("td", "arrow", "→"), el("td", "num", to), el("td", "muted", note || ""));
    est.append(tr);
    return tr;
  };
  // The music row opens a second level: every track's size before and after.
  // Every track is listed under the music line (shown unless hidden with its link).
  const tracksShown = item.tracksOpen !== false;
  const musicLabel = (text) => {
    const frag = document.createDocumentFragment();
    frag.append(text);
    if (!g.trackList || !g.trackList.length) return frag;
    const t = el("button", "link small track-toggle", tracksShown ? `hide the ${plural(g.trackList.length, "track")}` : `show all ${plural(g.trackList.length, "track")}`);
    t.setAttribute("aria-expanded", String(tracksShown));
    t.addEventListener("click", (e) => { e.stopPropagation(); item.tracksOpen = !tracksShown; renderCompress(); });
    frag.append(" · ", t);
    return frag;
  };
  const tracksRow = () => {
    if (!tracksShown || !g.trackList || !g.trackList.length) return;
    const tr = el("tr", "tracks-row");
    const td = el("td");
    td.colSpan = 5;
    const t = el("table", "track-sizes");
    const head = el("tr");
    for (const h of ["Track", "Length", "Now", "", "Compressed", ""]) head.append(el("th", h === "Track" ? null : "num", h));
    t.append(head);
    // MSU-1 tracks are files of their own: show each one's name too.
    const fileOf = new Map(g.files.filter((f) => /^Track \d+$/.test(f.kind)).map((f) => [Number(f.kind.slice(6)), f.name]));
    for (const k of g.trackList) {
      const r = el("tr");
      const name = el("td", null, `Track ${k.number}`);
      if (fileOf.has(k.number)) name.append(el("span", "muted small", `  ${fileOf.get(k.number)}`));
      const after = k.seconds * g.audioRates[p];
      r.append(name, el("td", "num muted", duration(k.seconds)), el("td", "num", bytes(k.bytes)), el("td", "arrow", "→"),
        el("td", "num", `about ${bytes(Math.round(after))}`), el("td", "saving", saving(k.bytes, after)));
      t.append(r);
    }
    td.append(t);
    tr.append(td);
    est.append(tr);
  };
  const musicRow = (label, from, note) => {
    row(musicLabel(label), from, `about ${bytes(music)}`, note, "music-row");
    tracksRow();
  };
  if (g.system === "snes") {
    musicRow("Music", bytes(fileBytes(isMusic)), `${duration(g.audioSeconds)} at ${stepName(used)}`);
    row("ROM and data", bytes(fileBytes((k) => !isMusic(k))), `about ${bytes(fixed)}`, "zstd, the game reads it as before");
  } else {
    const cdBytes = (g.trackList || []).reduce((s2, k) => s2 + k.bytes, 0);
    musicRow("Music (CD audio)", cdBytes ? bytes(cdBytes) : "", `${plural(g.tracks, "track")}, ${duration(g.audioSeconds)} at ${stepName(used)}`);
    if (g.dataBytes) row("Game data", bytes(g.dataBytes), `about ${bytes(fixed)}`, "zstd, checked sector by sector");
    else row("ROM", "", `about ${bytes(fixed)}`);
  }
  const tr = el("tr", "total");
  tr.append(el("td", null, "Altogether"), el("td", "num", bytes(g.sourceBytes)), el("td", "arrow", "→"), el("td", "num", `about ${bytes(total)}`), el("td", "saving", saving(g.sourceBytes, total)));
  est.append(tr);
  box.append(est);

  // Estimates use average rates; measuring encodes 20 seconds of this game's own music.
  const m = el("div", "measure-row");
  if (g.measured) {
    m.append(el("span", "measured", "✓ Measured"), el("span", "muted", "Sizes come from a sample of this game's own music and data."));
  } else if (item.measuring) {
    m.append(el("span", "muted", "Measuring a 20-second sample…"));
  } else {
    const b = el("button", "small", "Measure");
    b.title = "Compress a 20-second sample of this game's music (and a little of its data) for a closer estimate";
    b.disabled = item.id === null || item.status === "packing" || state.running;
    b.addEventListener("click", () => measureItem(item));
    m.append(b, el("span", "muted", "These sizes are estimates. Measuring takes a second or two."));
  }
  box.append(m);

  const files = el("details", "file-list");
  files.append(el("summary", null, `${plural(g.files.length, "file")} in ${g.folder}`));
  const ul = el("ul");
  for (const f of g.files) {
    const li = el("li");
    li.append(el("span", "file-name", f.name), el("span", "muted", f.kind), el("span", "num", bytes(f.bytes)));
    ul.append(li);
  }
  files.append(ul);
  box.append(files);
  return box;
}

// A game made into a .chd: the whole disc, lossless; only its size changes.
function chdDetails(item) {
  const g = item.info;
  const box = el("div", "game-details");
  const est = el("table", "est");
  const tr = el("tr", "total");
  tr.append(el("td", null, "CD image → .chd"), el("td", "num", bytes(g.sourceBytes)), el("td", "arrow", "→"),
    el("td", "num", `about ${bytes(g.chdEstimate)}`), el("td", "saving", saving(g.sourceBytes, g.chdEstimate)));
  est.append(tr);
  box.append(est);
  const rom = g.system === "megadrive" ? " The game's ROM is copied beside it, with the same name." : "";
  box.append(el("p", "muted small",
    `Every sector and audio track is kept exactly (chdman-compatible CHD v5), so any emulator that reads CHD files plays it. The size is a rough guess.${rom}`));
  const files = el("details", "file-list");
  files.append(el("summary", null, `${plural(g.files.length, "file")} in ${g.folder}`));
  const ul = el("ul");
  for (const f of g.files) {
    const li = el("li");
    li.append(el("span", "file-name", f.name), el("span", "muted", f.kind), el("span", "num", bytes(f.bytes)));
    ul.append(li);
  }
  files.append(ul);
  box.append(files);
  return box;
}

// Each waiting game can be made into its own kind of file; "Default" follows the Make
// choice. A game that can only be one kind says so.
function formatMenu(item) {
  const f = item.info.formats || ["hive"];
  if (f.length < 2) {
    const only = el("div", "format-only", f[0] === "chd" ? ".chd only" : ".hive");
    only.title = f[0] === "chd"
      ? `${SYSTEMS[item.info.system] || "This"} discs are made into a .chd (no Beehive core plays them from a .hive)`
      : item.info.system === "snes" ? "SNES MSU-1 games are made into a .hive"
        : item.info.system === "megadrive" ? "Mega Drive MSU-MD games are made into a .hive"
        : "This game is a .chd already, so it can only become a .hive";
    return only;
  }
  const sel = el("select", "quality-menu format-menu");
  sel.setAttribute("aria-label", `What to make of ${item.info.name}`);
  const def = el("option", null, `Default (.${f.includes(state.format) ? state.format : f[0]})`);
  def.value = "";
  sel.append(def);
  for (const x of f) {
    const o = el("option", null, `.${x}`);
    o.value = x;
    sel.append(o);
  }
  sel.value = item.format || "";
  sel.disabled = item.status === "packing";
  sel.addEventListener("change", () => { item.format = sel.value || null; saveQueue(); renderCompress(); });
  return sel;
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
  sel.addEventListener("change", () => { item.preset = sel.value || null; renderCompress(); });
  return sel;
}

function statusCell(item) {
  const cell = el("div", `status ${item.status}`);
  switch (item.status) {
    case "waiting":
      cell.textContent = !item.selected ? "Not this run" : item.existing ? "Skipped: already there" : item.cancelled ? "Waiting (stopped)" : "Waiting";
      break;
    case "packing": {
      cell.textContent = item.text || "Starting…";
      const bar = el("div", "mini");
      const fill = el("div");
      fill.style.width = `${Math.round(item.frac * 100)}%`;
      bar.append(fill);
      // This game's time left, from how fast it has gone (once there's enough to go by)
      const secs = (Date.now() - item.started) / 1000;
      const left = item.frac > 0.03 && secs > 3 ? shortTime((secs * (1 - item.frac)) / item.frac) : "";
      const line = el("div", "mini-line");
      line.append(bar, el("span", "mini-eta", left));
      line.title = left ? `About ${left.slice(1)} left for this game` : "";
      cell.append(line);
      break;
    }
    case "skipped": cell.textContent = "Skipped: file exists"; break;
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

// ---------- hear it ----------

// The game the Hear buttons play: the first selected waiting game with music.
function hearGame() {
  return state.queue.find((i) => i.selected && i.id !== null && !isChd(i) && i.status !== "done" && i.info.audioSeconds > 0)
    || state.queue.find((i) => i.id !== null && !isChd(i) && i.info.audioSeconds > 0);
}
const hear = { ctx: null, src: null, which: null, busy: false };
function hearStop() {
  if (hear.src) { try { hear.src.stop(); } catch { /* ended */ } }
  hear.src = null; hear.which = null;
  renderHear();
}
async function hearPlay(which) {
  if (hear.which === which) { hearStop(); return; }
  hearStop();
  const g = hearGame();
  if (!g || hear.busy) return;
  hear.busy = true; hear.which = which; renderHear();
  try {
    const data = await invoke("preview_sound", { id: g.id, preset: which === "quality" ? presetOf(g) : null });
    if (hear.which !== which) return;
    const f = new Float32Array(data instanceof ArrayBuffer ? data : new Uint8Array(data).buffer);
    const n = f.length / 2;
    hear.ctx = hear.ctx || new AudioContext({ sampleRate: 44100 });
    const buf = hear.ctx.createBuffer(2, n, 44100);
    buf.copyToChannel(f.subarray(0, n), 0);
    buf.copyToChannel(f.subarray(n), 1);
    const src = hear.ctx.createBufferSource();
    src.buffer = buf;
    src.connect(hear.ctx.destination);
    src.onended = () => { if (hear.src === src) hearStop(); };
    // The Music Player pauses meanwhile.
    if (typeof player !== "undefined" && player.playing && typeof togglePlay === "function") togglePlay();
    src.start();
    hear.src = src;
  } catch (e) {
    toast(`Can't play a sample: ${e}`, true);
    hear.which = null;
  } finally {
    hear.busy = false;
    renderHear();
  }
}
function renderHear() {
  const g = hearGame();
  $("hear").classList.toggle("hidden", !g);
  if (!g) return;
  $("hear-game").textContent = `Hear it, from ${g.info.name}:`;
  const label = (b, w, text) => {
    b.classList.add("with-icon");
    if (hear.which === w && hear.busy) { b.textContent = "Preparing…"; return; }
    b.innerHTML = hear.which === w ? STOP_ICON : PLAY_ICON;
    b.append(hear.which === w ? "Stop" : text);
  };
  label($("hear-quality"), "quality", STEPS.find((s) => s.id === presetOf(g))?.name || "This quality");
  label($("hear-original"), "original", "Original");
}
// ---------- fit to a size ----------

// The best quality at which the selected games fit in a size: chosen for every game
// without a quality of its own.
function fitDialog() {
  const games = toDo().length ? toDo() : state.queue.filter((i) => i.selected && i.id !== null);
  if (!games.length) { toast("Add some games to the queue first."); return; }
  const totalAt = (preset) => games.reduce((s, g) => s + (isChd(g) ? g.info.chdEstimate || 0 : estimate(g.info, g.preset || preset)), 0);
  openModal((m) => {
    m.append(el("h2", null, "Fit to a size"));
    m.append(el("p", "muted", `The best quality at which the ${plural(games.length, "game")} fit, for each game without a quality of its own.`));
    const row = el("p", "fit-row");
    const input = el("input", "ft-input");
    input.type = "number"; input.min = "0.1"; input.step = "0.1"; input.value = "4";
    input.setAttribute("aria-label", "Size in GB");
    row.append("Fit in ", input, " GB");
    m.append(row);
    const quick = el("div", "fit-quick");
    m.append(quick);
    const dest = destFor(games[0]);
    if (dest) invoke("free_bytes", { path: dest }).then((free) => {
      if (!free) return;
      const b = el("button", "small", `The free space where they're saved (${bytes(free)})`);
      b.addEventListener("click", () => { input.value = (free / 1e9 * 0.95).toFixed(1); show(); });
      quick.append(b);
    }).catch(() => {});
    if (settings.deviceRoot) invoke("free_bytes", { path: settings.deviceRoot }).then((free) => {
      if (!free) return;
      const b = el("button", "small", `The free space on your device's card (${bytes(free)})`);
      b.addEventListener("click", () => { input.value = (free / 1e9 * 0.95).toFixed(1); show(); });
      quick.append(b);
    }).catch(() => {});
    const out = el("p", "fit-out");
    m.append(out);
    let pick = null;
    const show = () => {
      const want = Number(input.value) * 1e9;
      pick = [...STEPS].reverse().find((s) => totalAt(s.id) <= want) || null;
      if (!want) { out.textContent = ""; pick = null; }
      else if (pick) out.textContent = `${pick.name}: about ${bytes(totalAt(pick.id))} in all.`;
      else out.textContent = `Even at ${STEPS[0].name} they'd need about ${bytes(totalAt(STEPS[0].id))}. Choose fewer games, or a bigger size.`;
      use.disabled = !pick;
    };
    input.addEventListener("input", show);
    const actions = el("div", "modal-actions");
    const cancel = el("button", null, "Cancel");
    cancel.addEventListener("click", closeModal);
    const use = el("button", "primary", "Use this quality");
    use.addEventListener("click", () => {
      state.preset = pick.id; save("preset", state.preset); state.summary = null;
      closeModal(); renderCompress();
      toast(`Quality set to ${pick.name}`);
    });
    actions.append(cancel, use);
    m.append(actions);
    show();
  });
}
$("fit-size").addEventListener("click", fitDialog);

$("hear-quality").addEventListener("click", () => hearPlay("quality"));
$("hear-original").addEventListener("click", () => hearPlay("original"));

function renderQuality() {
  renderHear();
  $("make-hive").checked = state.format !== "chd";
  $("make-chd").checked = state.format === "chd";
  const i = Math.max(0, STEPS.findIndex((s) => s.id === state.preset));
  $("quality").value = String(i);
  $("quality-name").textContent = STEPS[i].name;
  const descs = $("quality-descs");
  if (!descs.children.length) for (const s of STEPS) { const d = el("span", "muted"); d.append(rich(s.desc)); descs.append(d); }
  [...descs.children].forEach((d, n) => d.classList.toggle("on", n === i));
  document.querySelectorAll(".quality-ticks i").forEach((t, n) => t.classList.toggle("on", n === i));
  const w = toDo();
  const est = w.reduce((s, item) => s + estimateOf(item), 0);
  $("quality-estimate").textContent = w.length ? `${plural(w.length, "game")} → about ${bytes(est)}` : "";
  // "Defaults", or the folder chosen here (its full path on hover).
  const o = state.destOverride;
  $("dest-path").textContent = o ? (baseName(o) || o) : "Defaults";
  $("pick-dest").title = o ? `${pathText(o)}: every game goes here.\nClick to choose another folder; right-click for more`
    : "Each system's default folder from Settings.\nClick to choose one folder for every game; right-click for more";
  $("pick-dest").classList.remove("unset");
  $("dest-defaults").classList.toggle("hidden", !o);
  $("dest-note").replaceChildren();
  // The Make switch only matters for games that can be either kind.
  const either = waiting().filter((i) => (i.info.formats || []).length > 1).length;
  $("make-count").textContent = waiting().length ? `applies to ${either} of ${plural(waiting().length, "game")}` : "";
  // Hidden when no game in the queue can be either kind.
  $("make-card").classList.toggle("hidden", waiting().length > 0 && either === 0);
}

function renderFooter() {
  const text = $("footer-text");
  const pack = $("pack");
  const cancel = $("cancel");
  $("last-summary").classList.toggle("hidden", !state.lastRun || state.running);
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
  const w = toDo();
  const missingDest = w.some((i) => !destFor(i));
  pack.classList.remove("hidden");
  pack.disabled = w.length === 0 || missingDest;
  pack.textContent = w.length > 1 ? `Compress ${w.length} games` : "Compress";
  if (state.searches) { renderSearch(); return; }
  if (state.summary) {
    text.textContent = state.summary;
  } else if (w.length) {
    const est = w.reduce((s, item) => s + estimateOf(item), 0);
    const src = w.reduce((s, item) => s + item.info.sourceBytes, 0);
    text.textContent = `${plural(w.length, "game")} selected · about ${bytes(est)} from ${bytes(src)}`
      + (missingDest ? " · set a default folder in Settings, or choose one under Save to" : "");
  } else if (waiting().length) {
    text.textContent = "Select the games to compress";
  } else if (state.history.length) {
    const o = state.history.reduce((s, h) => s + h.originalBytes, 0);
    const p = state.history.reduce((s, h) => s + h.packedBytes, 0);
    text.textContent = `${plural(state.history.length, "game")} compressed: ${bytes(o)} → ${bytes(p)} (${saving(o, p)})`;
  } else {
    text.textContent = "Add games to start";
  }
}

// ---------- compressing ----------

function fraction(p, hasData, chd) {
  if (chd) {
    switch (p.kind) {
      case "found": return 0.02;
      case "data": return 0.02 + 0.83 * (p.total ? p.done / p.total : 1);
      case "verifying": return 0.86;
      default: return null;
    }
  }
  switch (p.kind) {
    case "found": return 0.02;
    // Reading and encoding, as it goes: the bytes read and encoded of all there are (a
    // finished track's own event is only for the step text)
    case "work": return 0.02 + (hasData ? 0.68 : 0.88) * (p.total ? p.done / p.total : 1);
    case "data": return 0.7 + 0.25 * (p.total ? p.done / p.total : 1);
    case "writing": return hasData ? 0.7 : 0.92;
    case "verifying": return 0.96;
    default: return null;
  }
}

function stepText(p, chd) {
  if (chd && p.kind === "data") return `Compressing ${Math.round((p.total ? p.done / p.total : 1) * 100)}%`;
  switch (p.kind) {
    case "track": return `Track ${p.done}/${p.total}`;
    case "data": return `Data ${Math.round((p.total ? p.done / p.total : 1) * 100)}%`;
    case "writing": return "Writing";
    case "verifying": return "Checking";
    default: return null;
  }
}

// For the Close Beehive? question: how far the run is.
function runDetail() {
  const run = state.run;
  if (!run) return "";
  const doneCount = run.packed + run.failed + run.skipped;
  const total = doneCount + toDo().length + state.queue.filter((i) => i.status === "packing").length;
  const now = state.queue.filter((i) => i.status === "packing").map((i) => i.info.name);
  return `${doneCount} of ${total} games done${now.length ? ` · ${now.join(", ")} in progress` : ""}`;
}

// A short time left, beside a bar: "~40 s", "~12 min", "~1 h 5 min"
function shortTime(s) {
  if (!isFinite(s) || s < 0) return "…";
  if (s < 60) return `~${Math.max(5, Math.round(s / 5) * 5)} s`;
  const m = Math.round(s / 60);
  return m < 60 ? `~${m} min` : `~${Math.floor(m / 60)} h ${m % 60} min`;
}

// The footer while compressing: which game, how far, and the run's total so far.
function timeLeft(s) {
  if (s < 60) return "less than a minute left";
  const m = Math.round(s / 60);
  if (m < 60) return `about ${m} min left`;
  return `about ${Math.floor(m / 60)} h ${m % 60 ? `${m % 60} min ` : ""}left`;
}

function updateRunText() {
  const items = state.queue.filter((i) => i.status === "packing");
  const run = state.run;
  const left = toDo().length;
  const doneCount = run.packed + run.failed + run.skipped;
  const total = doneCount + left + items.length;
  // How far, by bytes: the games done (compressed or failed: a skipped one took no time and
  // isn't counted), those compressing as far as each has got, and those still to do
  const done = run.doneBytes + items.reduce((s2, i) => s2 + i.info.sourceBytes * i.frac, 0);
  const all = run.doneBytes + items.reduce((s2, i) => s2 + i.info.sourceBytes, 0) + toDo().reduce((s2, i) => s2 + i.info.sourceBytes, 0);
  const p = all ? done / all : 0;
  $("overall-fill").style.width = `${Math.round(p * 100)}%`;
  bee.progress(p);
  // Time left, from how fast this run has gone so far (once there's enough to go by).
  const secs = (Date.now() - run.started) / 1000;
  const eta = p > 0.03 && secs > 20 ? timeLeft((secs * (1 - p)) / p) : "";
  const tail = eta ? ` · ${eta}` : "";
  if (!items.length) { $("footer-text").textContent = `Compressing…${tail}`; return; }
  if (items.length === 1) {
    const item = items[0];
    const step = item.text ? `: ${item.text.toLowerCase()}` : "";
    $("footer-text").textContent = `Compressing ${doneCount + 1} of ${total}${tail} · ${item.info.name}${step}`;
    return;
  }
  $("footer-text").textContent = `Compressing ${items.length} at once, ${doneCount} of ${total} done${tail} · ${items.map((i) => i.info.name).join(", ")}`;
}

T.event.listen("progress", ({ payload }) => {
  const item = state.queue.find((i) => i.id === payload.id);
  if (!item || item.status !== "packing") return;
  const chd = item.making === "chd";
  const f = fraction(payload.progress, item.info.dataBytes !== null, chd);
  if (f !== null) item.frac = Math.max(item.frac, f);
  const t = stepText(payload.progress, chd);
  if (t) item.text = t;
  renderCompress();
});

// A .hive (or .chd) of this game is already where it would be saved: replace it, keep both, or skip
// this game (it stays in the queue). Resolves "replace", "both" or "skip".
function askExists(item, path) {
  sfx("warn");
  return new Promise((resolve) => {
    openModal((m) => {
      m.append(el("h2", null, "This game is already compressed"));
      m.append(el("p", null, `There's already a ${path.toLowerCase().endsWith(".chd") ? ".chd" : ".hive"} for ${item.info.name} at:`));
      const where = el("div", "path-row");
      where.append(el("span", "path", pathText(path)));
      const show = el("button", "small", "Show in Finder");
      show.addEventListener("click", () => reveal(path));
      where.append(show);
      m.append(where);
      const own = settings.systemDest[item.info.system];
      if (!state.destOverride && own && settings.dest && own !== settings.dest) {
        m.append(el("p", "muted small", `${SYSTEMS[item.info.system]} games are saved to their own folder, set in Settings, rather than ${pathText(settings.dest)}.`));
      }
      const allRow = el("label", "check-line");
      const all = el("input");
      all.type = "checkbox";
      allRow.append(all, " Do the same for other games already there");
      m.append(allRow);
      const row = el("div", "modal-actions");
      const pick = (answer) => {
        if (all.checked) state.run.existsAnswer = answer;
        closeModal();
        resolve(answer);
      };
      const skip = el("button", null, "Skip this game");
      const both = el("button", null, "Keep both");
      both.title = "Saves the new one with (2) after its name";
      if (!state.destOverride && own && settings.dest && own !== settings.dest) {
        const there = el("button", null, `Save to ${baseName(settings.dest) || settings.dest} instead`);
        there.title = `Saves ${SYSTEMS[item.info.system]} games to ${settings.dest} from now on`;
        there.addEventListener("click", () => {
          const next = { ...settings.systemDest };
          delete next[item.info.system];
          saveSetting("systemDest", next);
          if (viewHooks.settingsRefresh) viewHooks.settingsRefresh();
          closeModal();
          resolve("elsewhere");
        });
        row.append(there);
      }
      const replace = el("button", "primary", "Replace it");
      skip.addEventListener("click", () => pick("skip"));
      both.addEventListener("click", () => pick("both"));
      replace.addEventListener("click", () => pick("replace"));
      row.append(skip, both, replace);
      m.append(row);
    }, false);
  });
}

async function packOne(item) {
  item.status = "packing";
  item.started = Date.now();
  item.frac = 0;
  item.text = "Starting";
  item.cancelled = false;
  // Fixed for this game's run, whatever the menus say meanwhile.
  const format = formatOf(item);
  item.making = format;
  renderCompress();
  const row = { name: item.info.name, system: item.info.system, originalBytes: item.info.sourceBytes, path: item.info.path, preset: presetOf(item), format };
  state.run.rows.push(row);
  let plan;
  try {
    // One game at a time picks its file name, so two games never get the same one.
    const lock = state.run.planLock.then(async () => {
      const p = await invoke("plan_output", { id: item.id, dest: discFolder(item), format, taken: state.run.taken });
      state.run.taken.push(p.output);
      return p;
    });
    state.run.planLock = lock.catch(() => {});
    plan = await lock;
  } catch (e) {
    Object.assign(item, { status: "failed", message: String(e) });
    Object.assign(row, { status: "failed", message: String(e) });
    state.run.failed++;
    bee.gameFailed();
    sfx("warn");
    return;
  }
  while (plan.exists) {
    // Asked one game at a time (several workers may find files at once), unless the
    // answer was given for every game.
    const ask = state.run.askLock.then(async () => state.run.existsAnswer || await askExists(item, plan.output));
    state.run.askLock = ask.catch(() => {});
    const answer = await ask;
    if (answer === "elsewhere") {
      // Its system's own folder was dropped: plan again in the folder now used.
      const lock = state.run.planLock.then(async () => {
        const p = await invoke("plan_output", { id: item.id, dest: discFolder(item), format, taken: state.run.taken });
        state.run.taken.push(p.output);
        return p;
      });
      state.run.planLock = lock.catch(() => {});
      plan = await lock;
      continue;
    }
    if (answer === "skip") {
      // Not compressed, so it stays in the queue, waiting, with a note saying why.
      Object.assign(item, { status: "waiting", frac: 0, text: null, existing: plan.output });
      state.run.skippedNow.add(item);
      Object.assign(row, { status: "skipped", output: plan.output });
      state.run.skipped++;
      return;
    }
    if (answer === "both") {
      // The next free name ("Name (2).hive" and so on), handed out under the same lock as
      // every other name, so two games never get the same one.
      const first = plan.output;
      const lock = state.run.planLock.then(async () => {
        const skip = [first];
        for (;;) {
          const p = await invoke("plan_output", { id: item.id, dest: discFolder(item), format, taken: [...state.run.taken, ...skip] });
          if (!p.exists) { state.run.taken.push(p.output); return p; }
          skip.push(p.output);
        }
      });
      state.run.planLock = lock.catch(() => {});
      plan = await lock;
    }
    break;
  }
  item.existing = null;
  let r;
  try {
    r = await invoke("pack_game", { id: item.id, output: plan.output, preset: presetOf(item), format, trashOriginals: !!settings.trashOriginals });
  } catch (e) {
    r = { status: "failed", message: String(e) };
  }
  if (r.status === "done") {
    state.history.push({
      key: item.info.path, name: item.info.name, system: item.info.system, tracks: item.info.tracks,
      output: r.output, originalBytes: r.originalBytes, packedBytes: r.packedBytes,
      preset: r.preset, format: r.format, seconds: r.seconds, at: Date.now(), trashed: !!r.trashed,
      set: item.info.set || null, dest: destFor(item),
    });
    if (r.trashError) toast(`${item.info.name}: ${r.trashError}`, true, 8000);
    save("history", state.history);
    state.queue = state.queue.filter((i) => i !== item);
    invoke("remove_game", { id: item.id });
    state.run.packed++;
    state.run.doneBytes += item.info.sourceBytes;
    bee.gameDone();
    sfx("gameDone");
    state.run.original += r.originalBytes;
    state.run.packedBytes += r.packedBytes;
    Object.assign(row, { status: "done", output: r.output, originalBytes: r.originalBytes, packedBytes: r.packedBytes, seconds: r.seconds, preset: r.preset, format: r.format });
    // A multi-disc game goes to the card once every disc is made, as its .m3u
    if (item.info.set) {
      const made = await finishSet(item.info.set);
      if (made && state.run.sendTo) thenSend(made.playlist, item.info.set.title, item.info.system, made.bytes);
    } else if (state.run.sendTo) thenSend(r.output, item.info.name, item.info.system, r.packedBytes);
  } else if (r.status === "cancelled") {
    Object.assign(item, { status: "waiting", frac: 0, text: null, cancelled: true });
    state.run.rows = state.run.rows.filter((x) => x !== row);
  } else {
    Object.assign(item, { status: "failed", message: r.message });
    Object.assign(row, { status: "failed", message: r.message });
    state.run.failed++;
    state.run.doneBytes += item.info.sourceBytes;
    bee.gameFailed();
    sfx("warn");
  }
}

// Once every disc of a multi-disc game is compressed (in this run or earlier ones), its
// new .m3u is written beside the discs' hidden folder, listing them in order. The .m3u
// the discs came from is never written over; it goes to the Trash with the discs' files
// when that's asked for.
async function finishSet(set) {
  const done = state.history.filter((h) => h.set && h.set.key === set.key && !h.playlist);
  const byDisc = new Map(done.map((h) => [h.set.disc, h]));
  if (byDisc.size < set.discs) return null;
  const discs = [...byDisc.keys()].sort((a, b) => a - b).map((n) => byDisc.get(n));
  try {
    const playlist = await invoke("write_playlist", { dest: discs[0].dest, title: set.title, discs: discs.map((h) => h.output), source: set.m3u || null });
    for (const h of discs) h.playlist = playlist;
    save("history", state.history);
    if (set.m3u && settings.trashOriginals) invoke("trash_hives", { paths: [set.m3u] }).catch(() => {});
    toast(`Made ((${baseName(playlist)})) for the ${set.discs} discs of **${set.title}**`, false, 5000);
    return { playlist, bytes: discs.reduce((n, h) => n + (h.packedBytes || 0), 0) };
  } catch (e) {
    toast(`${set.title}: couldn't write its .m3u (${e})`, true);
    return null;
  }
}

// ---------- sessions ----------

// A run with Then send to, kept until all it made is on the card: if Beehive is closed or
// stops first, the next launch offers to continue. Saved as "session": the card (by its
// volume's id), the games made but not yet on it, and whether compressing stopped short.
let session = saved("session", null);
function sessionSave() { save("session", session); }

async function sessionBegin(root) {
  const c = await cardOf(root);
  session = { card: { id: c ? c.id : null, name: (c && c.volume) || baseName(root), root }, unsent: session && session.card && c && session.card.id === c.id ? session.unsent : [], compressing: true };
  sessionSave();
  $("resume-banner").classList.add("hidden");
}
function sessionMade(game) {
  if (!session) return;
  if (!session.unsent.some((g) => g.path === game.path)) session.unsent.push(game);
  sessionSave();
}
// Games on the card now (copied, or there already): the session is done once nothing is
// left to make or send
function sessionSent(paths) {
  if (!session) return;
  session.unsent = session.unsent.filter((g) => !paths.includes(g.path));
  sessionEnd();
}
function sessionCompressed(stopped) {
  if (!session) return;
  session.compressing = !!stopped;
  sessionEnd();
}
function sessionEnd() {
  if (session && !session.compressing && !session.unsent.length) session = null;
  sessionSave();
}

// The card the session sends to, where it is: its root if that card is plugged in there
// (or where Beehive last saw it); "other" when a different card is at its root
async function sessionCard() {
  const want = session.card;
  const roots = [want.root, want.id && settings.cards && settings.cards[want.id] ? settings.cards[want.id].root : null].filter(Boolean);
  let other = false;
  for (const root of roots) {
    if (!await invoke("dir_exists", { path: root }).catch(() => false)) continue;
    const c = await cardOf(root);
    if (!want.id || (c && c.id === want.id)) return { root };
    other = true;
  }
  return { root: null, other };
}

// At launch: a session that didn't finish, offered in a banner until carried on or
// dropped; while its card isn't in, the banner says to put it in
let sessionWait = null;
async function sessionLaunch() {
  if (!session || (!session.unsent.length && !session.compressing)) return;
  const banner = $("resume-banner");
  const say = async () => {
    if (!session || banner.classList.contains("hidden")) { clearInterval(sessionWait); return; }
    const left = toDo().length;
    const parts = [];
    if (session.unsent.length) parts.push(`${plural(session.unsent.length, "game")} made but not yet sent to ${session.card.name}`);
    if (session.compressing && left) parts.push(`${plural(left, "game")} still to compress`);
    const at = await sessionCard();
    const what = `Your last session didn't finish: ${parts.join(", ") || `sending to ${session.card.name}`}.`;
    $("resume-text").textContent = at.root ? what
      : at.other ? `${what} The card in is a different one: insert ${session.card.name} to continue.`
      : `${what} Insert ${session.card.name} to continue.`;
    $("resume-go").disabled = !at.root;
  };
  banner.classList.remove("hidden");
  await say();
  sessionWait = setInterval(say, 1500);
}

$("resume-fresh").addEventListener("click", () => {
  session = null;
  sessionSave();
  $("resume-banner").classList.add("hidden");
});
$("resume-go").addEventListener("click", async () => {
  const at = await sessionCard();
  if (!at.root || !session) return;
  $("resume-banner").classList.add("hidden");
  clearInterval(sessionWait);
  showView("compress");
  // The card chosen again, its games sent, then the rest compressed and sent as they're made
  await fillThenSend();
  const sel = $("then-send");
  if (![...sel.options].some((o) => o.value === at.root)) sel.append(new Option(session.card.name, at.root));
  sel.value = at.root;
  for (const g of session.unsent.slice()) await thenSend(g.path, g.title, g.system, g.size, at.root);
  if (session.compressing && toDo().length) runQueue(true);
  else sessionCompressed(false);
});

// ---------- then send to ----------

// The cards "Then send to" offers: the device folder from Settings and every card Beehive
// knows, each only while it is plugged in; the one chosen kept while it stays there.
async function fillThenSend() {
  const sel = $("then-send");
  const roots = new Map();
  if (settings.deviceRoot) roots.set(settings.deviceRoot, baseName(settings.deviceRoot));
  for (const k of Object.values(settings.cards || {})) if (k.root && !roots.has(k.root)) roots.set(k.root, k.name || baseName(k.root));
  const there = [];
  for (const [root, name] of roots) if (await invoke("dir_exists", { path: root }).catch(() => false)) there.push([root, name]);
  const was = sel.value;
  sel.replaceChildren(new Option("Don't send", ""), ...there.map(([root, name]) => new Option(name, root)));
  sel.value = there.some(([root]) => root === was) ? was : "";
  sel.disabled = !!state.running;
}

// A game just made, to the card chosen: into the send going on, or a new one. A file of
// the same name there is copied over only if it differs, as Sync does.
async function thenSend(path, title, system, size, root = state.run.sendTo) {
  const f = await foldersFor(root);
  const item = { path, title, system, art: null, overwrite: false };
  sessionMade({ path, title, system, size });
  const [st] = await invoke("device_compare", { items: [item], root, folders: f.folders }).catch(() => ["missing"]);
  item.overwrite = st === "changed";
  if (settings.deviceArt && settings.boxArt) { try { item.art = await artFile(system, title); } catch { item.art = null; } }
  sendMore({ items: [item], sizes: [size], need: size, root, folders: f.folders, withArt: false, auto: true });
}

// Compresses selected waiting games in queue order until none are left or Stop is
// pressed. Games added meanwhile join the end and are compressed too.
async function runQueue(auto = false) {
  if (state.running || !toDo().length) return;
  if (!auto && !await confirmRun()) return;
  if (state.running) return;
  state.running = true;
  state.cancelling = false;
  state.summary = null;
  state.run = {
    existsAnswer: settings.existingFile === "ask" ? null : settings.existingFile, askLock: Promise.resolve(), skippedNow: new Set(), planLock: Promise.resolve(), taken: [],
    packed: 0, original: 0, packedBytes: 0, failed: 0, skipped: 0, rows: [], started: Date.now(), doneBytes: 0,
    sendTo: $("then-send").value || null,
  };
  $("then-send").disabled = true;
  if (state.run.sendTo) await sessionBegin(state.run.sendTo);
  // Measuring would slow compressing down; and the computer shouldn't sleep meanwhile.
  invoke("cancel_measure");
  invoke("keep_awake", { on: true }).catch(() => {});
  setBusy("compress", true);
  renderCompress();
  bee.start();
  // A few workers, each taking the next selected game until none are left or Stop is
  // pressed. (packOne marks its game at once, so two workers never take the same one.)
  const next = () => state.queue.find((i) => i.status === "waiting" && i.selected && i.id !== null && destFor(i) && !state.run.skippedNow.has(i));
  const worker = async () => {
    for (;;) {
      if (state.cancelling) return;
      const item = next();
      if (!item) return;
      await packOne(item);
      renderCompress();
    }
  };
  const n = Math.max(1, Math.min(4, Number(settings.parallel) || 1));
  await Promise.all(Array.from({ length: n }, worker));
  invoke("keep_awake", { on: false }).catch(() => {});
  const run = state.run;
  const parts = [];
  if (run.packed) parts.push(`Compressed ${plural(run.packed, "game")}: ${bytes(run.original)} → ${bytes(run.packedBytes)} (${saving(run.original, run.packedBytes)})`);
  if (run.skipped) parts.push(`${run.skipped} skipped`);
  if (run.failed) parts.push(`${run.failed} failed`);
  if (state.cancelling) parts.push(`stopped with ${plural(toDo().length, "game")} still waiting`);
  const summary = parts.join(" · ") || "Nothing compressed";
  state.summary = summary[0].toUpperCase() + summary.slice(1);
  run.stopped = state.cancelling;
  // Nothing compressed ends with the bee's shrug, not its celebration.
  if (run.stopped || !run.packed) bee.stop(); else bee.finish();
  run.seconds = (Date.now() - run.started) / 1000;
  state.running = false;
  $("then-send").disabled = false;
  if (run.sendTo) sessionCompressed(run.stopped);
  setBusy("compress", false);
  state.cancelling = false;
  if (run.rows.length) {
    state.lastRun = run;
    showRunSummary(run);
    notifyDone(run, state.summary);
  }
  renderCompress();
}

// When the window is in the background: a notification, and the Dock badge counts the
// games compressed until the window comes forward again.
let badgeCount = 0;
async function notifyDone(run, summary) {
  if (document.hasFocus() || !settings.notifyDone) return;
  badgeCount += run.packed;
  try { if (badgeCount) await T.window.getCurrentWindow().setBadgeCount(badgeCount); } catch { /* no badge here */ }
  try {
    const n = T.notification;
    let ok = await n.isPermissionGranted();
    if (!ok) ok = (await n.requestPermission()) === "granted";
    if (ok) n.sendNotification({ title: run.stopped ? "Compressing stopped" : "Compressing finished", body: summary });
  } catch { /* notifications unavailable */ }
}
window.addEventListener("focus", () => {
  if (!badgeCount) return;
  badgeCount = 0;
  try { T.window.getCurrentWindow().setBadgeCount(undefined); } catch { /* no badge here */ }
});

// After a run: every game's sizes before and after, the total saved, and any errors.
function showRunSummary(run) {
  openModal((m) => {
    m.classList.add("wide-modal");
    m.append(el("h2", null, run.stopped ? "Stopped" : "Done"));
    const saved = run.original - run.packedBytes;
    const lead = el("p", "muted");
    lead.textContent = run.packed
      ? `${plural(run.packed, "game")} compressed in ${duration(run.seconds)}: ${bytes(run.original)} → ${bytes(run.packedBytes)}, ${bytes(Math.max(0, saved))} saved (${saving(run.original, run.packedBytes)}).`
      : "No game was compressed.";
    m.append(lead);
    const table = el("table", "summary-table");
    const head = el("tr");
    for (const h of ["Game", "Before", "After", "Saved", ""]) head.append(el("th", null, h));
    table.append(head);
    for (const r of run.rows) {
      const tr = el("tr", r.status);
      const name = el("td");
      name.append(el("div", "game-name", r.name), el("div", "game-sub", SYSTEMS[r.system] || ""));
      tr.append(name);
      tr.append(el("td", "num", bytes(r.originalBytes)));
      if (r.status === "done") {
        tr.append(el("td", "num", bytes(r.packedBytes)), el("td", "num saving", saving(r.originalBytes, r.packedBytes)));
        const a = el("td", "actions");
        if (r.format !== "chd") a.append(iconButton("Play in Beehive", PLAY_ICON, () => { closeModal(); openHiveInPlayer(r.output); }));
        a.append(iconButton("Show in Finder", FOLDER_ICON, () => reveal(r.output)));
        tr.append(a);
      } else {
        const msg = el("td", r.status === "failed" ? "bad" : "muted", r.status === "failed" ? `Failed: ${r.message}` : "Skipped: a file with its name exists");
        msg.colSpan = 3;
        tr.append(msg);
        if (r.status === "failed") {
          const a = el("td", "actions");
          const copy = el("button", "link", "Copy details");
          copy.addEventListener("click", () => copyDetails(r));
          a.append(copy);
          tr.append(a);
        }
      }
      table.append(tr);
    }
    const scroll = el("div", "summary-scroll");
    scroll.append(table);
    m.append(scroll);
    const row = el("div", "modal-actions");
    // Every new .hive's music in a playlist of its own.
    const hives = run.rows.filter((r) => r.status === "done" && r.format !== "chd" && r.output);
    if (hives.length) {
      const pl = el("button", null, "Make a playlist of the new soundtracks");
      pl.addEventListener("click", async () => {
        pl.disabled = true;
        const items = [];
        for (const r of hives) {
          const info = await hiveInfo(r.output);
          if (info) items.push(...info.tracks.map((t) => trackItem(info, t)));
        }
        const name = `New soundtracks ${new Date().toLocaleDateString()}`;
        const p = { id: `p${Date.now().toString(36)}`, name, items: [] };
        lib.playlists.push(p);
        savePlaylists();
        addToPlaylist(p.id, items);
        renderPlayerNav();
        closeModal();
        toast(`Made “${name}”: ${plural(items.length, "track")}`, false, 5000, { label: "Play it", run: () => { showView("player"); play(p.items, 0, { kind: "playlist", id: p.id }); } });
      });
      row.append(pl);
    }
    const close = el("button", "primary", "Close");
    close.addEventListener("click", closeModal);
    row.append(close);
    m.append(row);
  });
}

// ---------- wiring ----------

document.querySelectorAll(".add-games").forEach((b) => b.addEventListener("click", (e) => { e.stopPropagation(); addGamesMenu(); }));
$("pick-dest").addEventListener("click", pickDest);
// The cards plugged in, looked for again whenever the menu is about to open
$("then-send").addEventListener("mousedown", fillThenSend);
$("then-send").addEventListener("focus", fillThenSend);
fillThenSend();
$("dest-defaults").addEventListener("click", useDefaultDests);
// Right-click on Save to: Show in Finder, and back to the defaults.
$("pick-dest").addEventListener("contextmenu", (e) => {
  e.preventDefault();
  const shown = state.destOverride || settings.dest;
  showMenu($("pick-dest"), [
    { label: "Choose a folder…", action: pickDest },
    { label: "Show in Finder", disabled: !shown, action: () => reveal(shown) },
    { label: "Use defaults", disabled: !state.destOverride, action: useDefaultDests },
  ]);
});
$("clear-finished").addEventListener("click", clearFinished);
$("remove-all").addEventListener("click", removeAll);
$("pack").addEventListener("click", runQueue);
$("pack").addEventListener("click", () => sfx("next"));
$("last-summary").addEventListener("click", () => state.lastRun && showRunSummary(state.lastRun));
$("cancel").addEventListener("click", async () => {
  sfx("pause");
  state.cancelling = true;
  renderCompress();
  await invoke("cancel_pack");
});
document.addEventListener("keydown", (e) => {
  if (!(e.metaKey || e.ctrlKey) || e.shiftKey || e.key.toLowerCase() !== "z" || currentView !== "compress" || !undoable) return;
  const t = e.target;
  if (t && (t.tagName === "TEXTAREA" || (t.tagName === "INPUT" && !["checkbox", "range", "radio"].includes(t.type)))) return;
  e.preventDefault();
  undo();
});
// ⌘A ticks every waiting game, as it chooses every game in the Library and every track
// in the Music Player.
document.addEventListener("keydown", (e) => {
  if (!(e.metaKey || e.ctrlKey) || e.shiftKey || e.key.toLowerCase() !== "a" || currentView !== "compress" || state.running) return;
  const t = e.target;
  if (t && (t.tagName === "TEXTAREA" || (t.tagName === "INPUT" && !["checkbox", "range", "radio"].includes(t.type)) || t.isContentEditable)) return;
  if (!$("modal-veil").classList.contains("hidden")) return;
  e.preventDefault();
  for (const i of waiting()) if (i.id !== null) i.selected = true;
  renderCompress();
});
$("select-all").addEventListener("change", (e) => {
  for (const i of waiting()) if (i.id !== null) i.selected = e.target.checked;
  renderCompress();
});
for (const id of ["make-hive", "make-chd"]) {
  $(id).addEventListener("change", (e) => {
    if (!e.target.checked) return;
    state.format = e.target.value;
    save("format", state.format);
    state.summary = null;
    renderCompress();
  });
}
$("quality").addEventListener("input", (e) => {
  state.preset = STEPS[Number(e.target.value)].id;
  save("preset", state.preset);
  state.summary = null;
  renderCompress();
});
document.querySelectorAll(".recursive").forEach((c) => c.addEventListener("change", () => {
  state.recursive = c.checked;
  save("recursive", state.recursive);
  renderCompress();
}));

// ---------- resizable panels ----------

// The settings panel's width: dragged with the divider (or arrow keys on it), kept
// between launches, and always leaving the queue room.
const SIDE_DEFAULT = 300, SIDE_MIN = 240, SIDE_MAX = 480, QUEUE_MIN = 520;
function setSideWidth(w, keep = true) {
  const main = $("main");
  if (!main.clientWidth) return w; // hidden: sized when shown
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
  $("main").style.setProperty("--side-width", `${wanted}px`);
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
  viewHooks.compress = () => { setSideWidth(saved("sideWidth", SIDE_DEFAULT), false); renderCompress(); fillThenSend(); };
})();

restoreQueue().then(sessionLaunch);
lookForLeftovers();

// ---------- watch a folder ----------

// New games put in the watched folder (Settings) are added and compressed with the
// defaults, once their files stop changing. What was there when it was chosen is left.
const watchPending = new Map(); // path → "size:time" last seen
async function watchTick() {
  const dir = settings.watchFolder;
  if (!dir) return;
  let list;
  try { list = await invoke("watch_scan", { path: dir }); } catch { return; }
  if (settings.watchFolder !== dir) return;
  let seen = settings.watchSeen;
  if (!Array.isArray(seen)) { saveSetting("watchSeen", list.map(([p]) => p)); return; }
  seen = new Set(seen);
  const ready = [];
  for (const [p, size, time] of list) {
    if (seen.has(p)) continue;
    const stamp = `${size}:${time}`;
    if (watchPending.get(p) === stamp && Date.now() / 1000 - time > 20) { ready.push(p); watchPending.delete(p); }
    else watchPending.set(p, stamp);
  }
  if (!ready.length) return;
  for (const p of ready) seen.add(p);
  saveSetting("watchSeen", [...seen]);
  toast(`New in ${baseName(dir)}: ${ready.map(baseName).join(", ")}. Adding to the queue…`, false, 4000);
  await addPaths(ready);
  if (!state.running && toDo().length) runQueue(true);
}
setInterval(watchTick, 30_000);
setTimeout(watchTick, 5_000);

// Files a run that was cut short (Beehive closed, or the Mac turned off) left behind:
// offered for the Trash once, at start.
async function lookForLeftovers() {
  const dirs = [settings.dest, ...Object.values(settings.systemDest || {})].filter(Boolean);
  let found = [];
  try { found = await invoke("find_leftovers", { dirs }); } catch { return; }
  if (!found.length) return;
  toast(`Found ${plural(found.length, "unfinished file")} from a run that didn't finish (${found.map(baseName).slice(0, 3).join(", ")}${found.length > 3 ? "…" : ""})`, false, 0, {
    label: "Move to Trash",
    run: async () => {
      try { const n = await invoke("trash_leftovers", { paths: found }); toast(`Moved ${plural(n, "unfinished file")} to the Trash`); } catch (e) { toast(String(e), true); }
    },
  });
}
