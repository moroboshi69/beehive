// The Player screen and the playback bar: open a .hive, see and check what's in it,
// extract it, play its music, and keep playlists of tracks from any .hive.
"use strict";

// ---------- playlists, recently opened packs, track names (kept between launches) ----------

// Playlist items: { hive (path), number, title (the game), system, seconds, loop (seconds or null) }
const MAIN_ID = "main";
const lib = {
  playlists: saved("playlists", [{ id: MAIN_ID, name: "Main Playlist", items: [] }]),
  recents: saved("recentHives", []), // { path, title, system }
  names: saved("trackNames", {}), // "system:title#number" → name
  // What the Player shows: { kind: "home" } | { kind: "hive", path } | { kind: "playlist", id }
  selected: null,
  hives: new Map(), // path → what open_hive said
  checks: new Map(), // path → { status: "checking" | "ok" | "bad", message }
  missing: new Set(), // .hive files playlists name that aren't there any more
};
if (!lib.playlists.some((p) => p.id === MAIN_ID)) lib.playlists.unshift({ id: MAIN_ID, name: "Main Playlist", items: [] });

function savePlaylists() { save("playlists", lib.playlists); }
const playlistById = (id) => lib.playlists.find((p) => p.id === id);
const sameTrack = (a, b) => a && b && a.hive === b.hive && a.number === b.number;

// Names belong to the game, not the file: two .hive files of one game share them.
const nameKey = (it) => `${it.system}:${it.title}#${it.number}`;
function trackName(it) { return lib.names[nameKey(it)] || `Track ${it.number}`; }

async function renameTrack(it) {
  const name = await askText(`Name ${it.title}, track ${it.number}`, lib.names[nameKey(it)] || "", "Save", "Leave it empty to go back to “Track " + it.number + "”.");
  if (name === null) return;
  if (name) lib.names[nameKey(it)] = name; else delete lib.names[nameKey(it)];
  save("trackNames", lib.names);
  renderPlayerContent();
  renderTransport();
  mediaSession();
}

function trackItem(info, t) {
  return { hive: info.path, number: t.number, title: info.title, system: info.system, seconds: t.seconds, loop: t.loopSeconds ?? null };
}

// Adds tracks a playlist doesn't have yet; returns how many were added.
function addToPlaylist(id, items) {
  const pl = playlistById(id);
  let n = 0;
  for (const it of items) {
    if (!pl.items.some((x) => sameTrack(x, it))) { pl.items.push({ ...it }); n++; }
  }
  savePlaylists();
  renderPlayerNav();
  if (lib.selected && lib.selected.kind === "playlist" && lib.selected.id === id) renderPlayerContent();
  return n;
}

async function newPlaylist(items) {
  const name = await askText("New playlist", `Playlist ${lib.playlists.length}`, "Create");
  if (!name) return null;
  const pl = { id: `p${Date.now().toString(36)}`, name, items: [] };
  lib.playlists.push(pl);
  savePlaylists();
  if (items && items.length) addToPlaylist(pl.id, items);
  renderPlayerNav();
  return pl;
}

// "Add to playlist" choices for these tracks.
function playlistEntries(items, except) {
  const entries = lib.playlists.filter((pl) => pl.id !== except).map((pl) => ({
    label: `Add to ${pl.name}`,
    action: () => {
      const n = addToPlaylist(pl.id, items);
      toast(n ? `Added ${plural(n, "track")} to ${pl.name}` : `${pl.name} already has ${items.length === 1 ? "that track" : "those tracks"}`, false, 3000);
    },
  }));
  entries.push({ label: "New playlist…", action: async () => {
    const pl = await newPlaylist(items);
    if (pl) toast(`Made ${pl.name} with ${plural(items.length, "track")}`, false, 3000);
  } });
  return entries;
}
function playlistMenu(anchor, items) { showMenu(anchor, playlistEntries(items)); }

async function refreshMissing() {
  const paths = [...new Set(lib.playlists.flatMap((p) => p.items.map((i) => i.hive)))];
  if (!paths.length) { lib.missing.clear(); return; }
  const there = await invoke("files_exist", { paths });
  lib.missing = new Set(paths.filter((_, i) => !there[i]));
}

function remember(info) {
  lib.recents = [{ path: info.path, title: info.title, system: info.system }, ...lib.recents.filter((r) => r.path !== info.path)].slice(0, 12);
  save("recentHives", lib.recents);
}

// ---------- opening a .hive ----------

async function chooseHive() {
  const path = await T.dialog.open({ title: "Open a .hive or .chd", filters: [{ name: "Game (.hive or .chd)", extensions: ["hive", "chd"] }] });
  if (path) openHiveInPlayer(path);
}

// Shows a .hive in the Player and checks it in the background. `fromSystem`: Finder or
// Explorer opened it, so its tracks also join the Main Playlist (and play, if nothing is).
// A multi-disc game (.m3u): each of its discs, in order.
async function playlistDiscs(path) {
  try { return await invoke("read_playlist", { path }); } catch (e) { toast(`Can't open ${baseName(path)}: ${e}`, true, 10000); return []; }
}

async function openHiveInPlayer(path, fromSystem = false) {
  // A multi-disc game: every disc opens, the first one shown.
  if (/\.m3u$/i.test(path)) {
    const discs = await playlistDiscs(path);
    for (const d of [...discs].reverse()) await openHiveInPlayer(d, fromSystem && d === discs[0]);
    return;
  }
  let info;
  try {
    info = await invoke("open_hive", { path });
  } catch (e) {
    toast(`Can't open ${baseName(path)}: ${e}`, true, 10000);
    return;
  }
  lib.hives.set(path, info);
  remember(info);
  lib.missing.delete(path);
  lib.selected = { kind: "hive", path };
  showView("player");
  renderPlayerNav();
  renderPlayerContent();
  if (fromSystem && info.tracks.length) {
    const items = info.tracks.map((t) => trackItem(info, t));
    const n = addToPlaylist(MAIN_ID, items);
    if (n) toast(`Added ${plural(n, "track")} from ${info.title} to the Main Playlist`, false, 3500);
    if (!player.playing) {
      const main = playlistById(MAIN_ID);
      play(main.items, main.items.findIndex((x) => sameTrack(x, items[0])), { kind: "playlist", id: MAIN_ID });
    }
  }
  checkHive(path);
}

async function checkHive(path, again = false) {
  const c = lib.checks.get(path);
  if (c && !again && c.status !== "bad") return;
  lib.checks.set(path, { status: "checking" });
  renderHiveCheck(path);
  try {
    await invoke("check_hive", { path });
    lib.checks.set(path, { status: "ok" });
  } catch (e) {
    lib.checks.set(path, { status: "bad", message: String(e) });
  }
  renderHiveCheck(path);
}

// The games to step through with Previous/Next game: the Library's order if the game is
// in it, otherwise the recently opened list.
function gameSequence(path) {
  const libList = (typeof libraryOrder === "function" ? libraryOrder() : []).map((e) => e.path);
  if (libList.includes(path)) return libList;
  return lib.recents.map((r) => r.path);
}
function stepGame(path, by) {
  const seq = gameSequence(path);
  const i = seq.indexOf(path);
  const next = seq[i + by];
  if (i >= 0 && next) openHiveInPlayer(next);
}

// ---------- the Player's sidebar ----------

function renderPlayerNav() {
  const sel = lib.selected || {};
  const ul = $("playlist-nav");
  ul.replaceChildren();
  for (const pl of lib.playlists) {
    const li = el("li", `side-item${sel.kind === "playlist" && sel.id === pl.id ? " on" : ""}`);
    li.tabIndex = 0;
    const icon = el("span", "side-icon");
    icon.innerHTML = pl.id === MAIN_ID
      ? '<svg viewBox="0 0 24 24"><path d="M4 6h12M4 11h12M4 16h7M17 14v6m-3-3h6" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"/></svg>'
      : '<svg viewBox="0 0 24 24"><path d="M9 18V6l10-2v12" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round"/><circle cx="6.5" cy="18" r="2.5" fill="currentColor"/><circle cx="16.5" cy="16" r="2.5" fill="currentColor"/></svg>';
    li.append(icon, el("span", "side-name", pl.name), el("span", "side-count", String(pl.items.length)));
    const pick = () => { lib.selected = { kind: "playlist", id: pl.id }; renderPlayerNav(); renderPlayerContent(); };
    li.addEventListener("click", pick);
    li.addEventListener("keydown", (e) => { if (e.key === "Enter") pick(); });
    li.addEventListener("contextmenu", (e) => { e.preventDefault(); playlistNavMenu(li, pl); });
    ul.append(li);
  }
  const rec = $("recent-nav");
  rec.replaceChildren();
  if (!lib.recents.length) rec.append(el("li", "side-empty", "Nothing yet"));
  for (const r of lib.recents) {
    const li = el("li", `side-item${sel.kind === "hive" && sel.path === r.path ? " on" : ""}`);
    li.tabIndex = 0;
    li.title = r.path;
    li.append(el("span", `dot sys-${r.system}`), el("span", "side-name", r.title));
    const pick = () => openHiveInPlayer(r.path);
    li.addEventListener("click", pick);
    li.addEventListener("keydown", (e) => { if (e.key === "Enter") pick(); });
    rec.append(li);
  }
}

// Right-click on a playlist in the sidebar.
function playlistNavMenu(anchor, pl) {
  const entries = [
    { label: "Play", disabled: !pl.items.length, action: () => play(pl.items, 0, { kind: "playlist", id: pl.id }) },
    { label: "Rename…", action: async () => {
      const name = await askText("Rename playlist", pl.name);
      if (name) { pl.name = name; savePlaylists(); renderPlayerNav(); renderPlayerContent(); }
    } },
    "-",
    { label: "Clear playlist", disabled: !pl.items.length, action: () => clearPlaylist(pl) },
  ];
  if (pl.id !== MAIN_ID) {
    entries.push({ label: "Delete playlist", danger: true, action: async () => {
      if (await T.dialog.ask(`Delete ${pl.name}? The .hive files aren't touched.`, { title: "Delete playlist", kind: "warning", okLabel: "Delete" })) {
        lib.playlists = lib.playlists.filter((p) => p !== pl);
        savePlaylists();
        if (lib.selected && lib.selected.id === pl.id) lib.selected = { kind: "playlist", id: MAIN_ID };
        renderPlayerNav(); renderPlayerContent();
      }
    } });
  }
  showMenu(anchor, entries);
}

// ---------- searching the music ----------

// Typing in the sidebar's search box: games whose name matches, and tracks (by their
// name or their game's) from every playlist and every game opened so far.
let beforeSearch = null;
function searchView(q) {
  const v = el("div", "hive-view");
  const words = q.toLowerCase().split(/\s+/).filter(Boolean);
  const hit = (text) => { const t = text.toLowerCase(); return words.every((w) => t.includes(w)); };
  v.append(el("div", "eyebrow", "Search"), el("h2", "hive-title", `“${q}”`));
  const games = new Map();
  for (const e of (typeof library !== "undefined" && library.entries) || []) if (hit(e.title)) games.set(e.path, { path: e.path, title: e.title, system: e.system });
  for (const r of lib.recents) if (hit(r.title) && !games.has(r.path)) games.set(r.path, r);
  const tracks = [];
  const add = (it) => { if (!tracks.some((x) => sameTrack(x, it)) && (hit(trackName(it)) || hit(it.title))) tracks.push(it); };
  for (const pl of lib.playlists) for (const it of pl.items) add(it);
  for (const info of lib.hives.values()) for (const t of info.tracks) add(trackItem(info, t));
  if (!games.size && !tracks.length) {
    const none = el("div", "empty-state");
    none.append(el("p", null, "Nothing matches. Only games you've opened are searched by track; the Library is searched by name."));
    const clear = el("button", null, "Clear the search");
    clear.addEventListener("click", () => { $("player-search").value = ""; endSearch(); });
    none.append(clear);
    v.append(none);
    return v;
  }
  if (games.size) {
    v.append(el("h3", "section-title", plural(games.size, "game")));
    const grid = el("div", "search-games");
    for (const g of [...games.values()].slice(0, 30)) {
      const b = el("button", "search-game");
      b.append(systemBadge(g.system), el("span", null, g.title));
      b.title = g.path;
      b.addEventListener("click", () => openHiveInPlayer(g.path));
      grid.append(b);
    }
    v.append(grid);
  }
  if (tracks.length) {
    v.append(el("h3", "section-title", plural(tracks.length, "track")));
    v.append(trackTable(tracks.slice(0, 300), { kind: "search", id: q }, false));
  }
  return v;
}
function endSearch() {
  if (lib.selected && lib.selected.kind === "search") lib.selected = beforeSearch || { kind: "home" };
  beforeSearch = null;
  renderPlayerNav();
  renderPlayerContent();
}
$("player-search").addEventListener("input", (e) => {
  const q = e.target.value.trim();
  if (!q) { endSearch(); return; }
  if (!lib.selected || lib.selected.kind !== "search") beforeSearch = lib.selected;
  lib.selected = { kind: "search", q };
  renderPlayerNav();
  renderPlayerContent();
});
$("player-search").addEventListener("keydown", (e) => {
  if (e.key === "Escape") { e.target.value = ""; endSearch(); e.target.blur(); }
  else if (e.key === "ArrowDown") { const r = document.querySelector("#player-content .track"); if (r) { e.preventDefault(); r.focus(); } }
});

// ---------- the Player's main area ----------

function renderPlayerContent() {
  const box = $("player-content");
  const focused = document.activeElement && document.activeElement.closest && document.activeElement.closest(".track");
  const focusIndex = focused ? [...focused.parentNode.children].indexOf(focused) : -1;
  box.replaceChildren();
  const sel = lib.selected || { kind: "home" };
  if (sel.kind === "hive" && lib.hives.has(sel.path)) box.append(hiveView(lib.hives.get(sel.path)));
  else if (sel.kind === "playlist" && playlistById(sel.id)) box.append(playlistView(playlistById(sel.id)));
  else if (sel.kind === "search") box.append(searchView(sel.q));
  else box.append(homeView());
  if (focusIndex >= 0) {
    const rows = box.querySelectorAll(".track");
    if (rows[focusIndex]) rows[focusIndex].focus({ preventScroll: true });
  }
}

function homeView() {
  const v = el("div", "home");
  const hero = el("div", "hero");
  hero.innerHTML = '<img class="hero-icon" src="logo.svg" alt="">';
  hero.append(el("h2", null, "Welcome to Beehive!"));
  hero.append(el("p", "muted", "Listen to game music, see what's inside your .hive, or create a new compressed .hive from your favorite game."));
  const row = el("div", "row gap center");
  const open = el("button", "primary big", "Open Hive…");
  open.addEventListener("click", chooseHive);
  const make = el("button", "big", "New Hive…");
  make.addEventListener("click", () => showView("compress"));
  row.append(open, make);
  hero.append(row);
  hero.append(el("p", "muted small", "You can also drop a .hive anywhere on this window."));
  v.append(hero);
  if (lib.recents.length) {
    v.append(el("h3", "section-title", "Recently opened"));
    const grid = el("div", "tiles");
    for (const r of lib.recents.slice(0, 8)) {
      const t = el("button", "tile");
      const pic = el("div", `tile-art art sys-${r.system}`);
      fillArt(pic, r.system, r.title);
      t.append(pic, systemBadge(r.system), el("div", "tile-title", r.title));
      t.title = r.path;
      t.addEventListener("click", () => openHiveInPlayer(r.path));
      grid.append(t);
    }
    v.append(grid);
  }
  return v;
}

function hiveView(info) {
  const v = el("div", "hive-view");
  const head = el("div", "hive-head");
  const art = el("button", `art clickable sys-${info.system}`);
  art.textContent = SYSTEMS[info.system] || "";
  art.title = "Info: pictures, game details and everything about this file";
  art.setAttribute("aria-label", `Info for ${info.title}`);
  art.addEventListener("click", () => infoDialog(info.path));
  fillGameArt(art, info.system, info.title, info.path, hasBoxart(info));
  const titles = el("div", "hive-titles");
  const eb = el("div", "eyebrow");
  eb.append(rich(`${SYSTEMS[info.system] ? `((${info.system}))` : "CD"} ((${info.kind === "chd" ? ".chd" : ".hive"}))`));
  titles.append(eb);
  titles.append(el("h2", "hive-title", info.title));
  const codecs = [...new Set(info.tracks.map((t) => (t.codec === "ogg" ? "Ogg Vorbis" : t.codec === "cd" ? "CD audio" : t.codec.toUpperCase())))].join(", ");
  titles.append(el("div", "muted", [plural(info.tracks.length, "track"), info.tracks.length ? `${duration(info.seconds)} of music` : "", codecs, bytes(info.bytes)].filter(Boolean).join(" · ")));
  const chip = el("div", "check-chip");
  chip.id = "check-chip";
  titles.append(chip);
  head.append(art, titles);
  const seq = gameSequence(info.path), at = seq.indexOf(info.path);
  const steps = el("div", "game-steps");
  const prev = iconButton("Previous game (⌘[)", "‹", () => stepGame(info.path, -1));
  const next = iconButton("Next game (⌘])", "›", () => stepGame(info.path, 1));
  prev.disabled = at <= 0;
  next.disabled = at < 0 || at >= seq.length - 1;
  steps.append(prev, next);
  head.append(steps);
  v.append(head);

  const actions = el("div", "row gap hive-actions");
  const playAll = playButton("primary");
  playAll.disabled = !info.tracks.length;
  const items = info.tracks.map((t) => trackItem(info, t));
  playAll.addEventListener("click", () => play(items, 0, { kind: "hive", path: info.path }));
  const add = el("button", null, "Add to playlist…");
  add.disabled = !info.tracks.length;
  add.addEventListener("click", (e) => { e.stopPropagation(); playlistMenu(add, items); });
  const extract = el("button", null, "Extract…");
  extract.addEventListener("click", () => extractDialog(info));
  const show = el("button", null, "Show in Finder");
  show.addEventListener("click", () => reveal(info.path));
  actions.append(playAll, add);
  if (info.kind === "hive") actions.append(extract);
  actions.append(show);
  v.append(actions);

  if (info.tracks.length) {
    v.append(trackTable(items, { kind: "hive", path: info.path }, false));
  } else {
    v.append(el("p", "muted pad", "This game has no music tracks."));
  }

  const contents = el("details", "contents");
  contents.append(el("summary", null, `What's inside (${plural(info.parts.length, "file")})`));
  const table = el("table", "parts");
  const hr = el("tr");
  for (const h of ["", "Stored as", "Size", "Uncompressed"]) hr.append(el("th", null, h));
  table.append(hr);
  for (const p of info.parts) {
    const tr = el("tr");
    tr.append(el("td", null, p.label), el("td", "mono muted", p.entry), el("td", "num", bytes(p.bytes)), el("td", "num muted", p.original ? bytes(p.original) : ""));
    table.append(tr);
  }
  contents.append(table);
  if (info.createdBy) contents.append(el("p", "muted small", `Made by ${info.createdBy}`));
  v.append(contents);
  setTimeout(() => renderHiveCheck(info.path), 0);
  return v;
}

function renderHiveCheck(path) {
  const chip = $("check-chip");
  const sel = lib.selected;
  if (!chip || !sel || sel.kind !== "hive" || sel.path !== path) return;
  const c = lib.checks.get(path) || { status: "checking" };
  chip.className = `check-chip ${c.status}`;
  chip.replaceChildren();
  if (c.status === "checking") chip.textContent = "Checking every file…";
  else if (c.status === "ok") chip.textContent = "✓ Every file checks out";
  else {
    chip.append(`✗ This file is damaged: ${c.message} `);
    const again = el("button", "link", "Check again");
    again.addEventListener("click", () => checkHive(path, true));
    chip.append(again);
  }
}

// A list of tracks. A click chooses a track (⌘-click adds or removes one, Shift-click
// takes a run, ⌘A all of them, Esc none); double-click, Enter or the number's play button
// plays from there; ↑/↓ move between tracks. Right-click (or ⋯) acts on the chosen tracks.
// In a playlist (`editable`) Delete removes them, and dragging moves them. `context` is
// where they come from, so the next track is the next one here.
const trackSel = { key: "", set: new Set(), anchor: -1 };
const ctxKey = (c) => (c ? `${c.kind}:${c.path || c.id || ""}` : "");
function chosenTracks(context) {
  if (trackSel.key !== ctxKey(context)) { trackSel.key = ctxKey(context); trackSel.set.clear(); trackSel.anchor = -1; }
  return trackSel.set;
}
function markChosen(list) {
  [...list.children].forEach((li, i) => {
    li.classList.toggle("chosen", trackSel.set.has(i));
    li.setAttribute("aria-selected", String(trackSel.set.has(i)));
  });
}

// The menu for track `i`, or for every chosen track when it's one of several.
function trackMenu(anchor, items, i, context, editable) {
  const sel = chosenTracks(context);
  const many = sel.has(i) && sel.size > 1;
  const idx = many ? [...sel].sort((a, b) => a - b) : [i];
  const its = idx.map((j) => items[j]);
  const n = plural(idx.length, "track");
  const entries = [];
  if (!many) entries.push({ label: "Play", action: () => play(items, i, context) }, { label: "Rename…", action: () => renameTrack(items[i]) }, "-");
  else entries.push({ label: `Play the ${n}`, action: () => play(its, 0, { kind: "chosen", id: Date.now() }) }, "-");
  entries.push(...playlistEntries(its, editable ? context.id : null).map((e) => (many ? { ...e, label: e.label.replace(/^Add to /, `Add ${n} to `) } : e)));
  if (editable) {
    entries.push("-");
    if (!many) {
      entries.push(
        { label: "Move up", disabled: i === 0, action: () => moveItems(context.id, [i], i - 1) },
        { label: "Move down", disabled: i === items.length - 1, action: () => moveItems(context.id, [i], i + 2) },
        { label: "Move to the top", disabled: i === 0, action: () => moveItems(context.id, [i], 0) },
        { label: "Move to the bottom", disabled: i === items.length - 1, action: () => moveItems(context.id, [i], items.length) });
    }
    entries.push({ label: many ? `Remove ${n} from the playlist` : "Remove from the playlist", danger: true, action: () => removeTracks(context.id, idx) });
  }
  if (!many) entries.push("-", { label: "Show the game", action: () => openHiveInPlayer(items[i].hive) });
  showMenu(anchor, entries);
}

function trackTable(items, context, editable) {
  const list = el("ol", `tracks${editable ? " editable" : ""}`);
  list.setAttribute("role", "listbox");
  list.setAttribute("aria-multiselectable", "true");
  const sel = chosenTracks(context);
  const pick = (i, e) => {
    if (e.shiftKey && trackSel.anchor >= 0) {
      const [a, b] = [Math.min(trackSel.anchor, i), Math.max(trackSel.anchor, i)];
      if (!(e.metaKey || e.ctrlKey)) sel.clear();
      for (let j = a; j <= b; j++) sel.add(j);
    } else if (e.metaKey || e.ctrlKey) {
      if (sel.has(i)) sel.delete(i); else sel.add(i);
      trackSel.anchor = i;
    } else {
      sel.clear(); sel.add(i); trackSel.anchor = i;
    }
    markChosen(list);
  };
  items.forEach((it, i) => {
    const li = el("li", "track");
    li.tabIndex = 0;
    li.setAttribute("role", "option");
    const missing = lib.missing.has(it.hive);
    if (missing) li.classList.add("missing");
    if (sameTrack(player.current(), it) && sameContext(player.context, context)) li.classList.add("playing");
    const num = el("button", "track-num");
    num.innerHTML = `<span>${i + 1}</span>${PLAY_ICON}`;
    num.title = "Play";
    num.tabIndex = -1;
    num.setAttribute("aria-label", `Play ${trackName(it)}`);
    num.addEventListener("click", (e) => { e.stopPropagation(); play(items, i, context); });
    const name = el("div", "track-name");
    const named = lib.names[nameKey(it)];
    const label = el("div", null, trackName(it));
    if (named) label.append(el("span", "muted small", `  #${it.number}`));
    name.append(label);
    if (editable || context.kind === "search") name.append(el("div", "muted small", it.title + (missing ? " · file missing" : "")));
    const len = el("div", "track-len");
    len.textContent = duration(it.seconds);
    if (it.loop !== null && it.loop !== undefined) {
      const loop = el("span", "loop-mark");
      loop.innerHTML = LOOP_ICON;
      loop.title = `Loops back to ${duration(it.loop)}`;
      len.prepend(loop, " ");
    }
    const acts = el("div", "actions");
    const more = iconButton("More", MORE_ICON, () => trackMenu(more, items, i, context, editable));
    more.tabIndex = -1;
    acts.append(more);
    li.append(num, name, len, acts);
    li.addEventListener("click", (e) => {
      if (e.target.closest("button") || list.dataset.dragged) return;
      pick(i, e);
    });
    li.addEventListener("mousedown", (e) => { if (e.shiftKey) e.preventDefault(); });
    li.addEventListener("dblclick", (e) => { if (!e.target.closest("button")) play(items, i, context); });
    li.addEventListener("contextmenu", (e) => {
      e.preventDefault();
      if (!sel.has(i)) { sel.clear(); sel.add(i); trackSel.anchor = i; markChosen(list); }
      trackMenu(li, items, i, context, editable);
    });
    li.addEventListener("keydown", (e) => {
      if (e.key === "Enter") { e.preventDefault(); play(items, i, context); }
      else if (e.key === " ") { e.preventDefault(); pick(i, { metaKey: true }); }
      else if ((e.key === "ArrowDown" || e.key === "ArrowUp") && (e.key === "ArrowDown" ? li.nextElementSibling : li.previousElementSibling)) {
        e.preventDefault();
        const to = e.key === "ArrowDown" ? li.nextElementSibling : li.previousElementSibling;
        to.focus();
        if (e.shiftKey) pick([...list.children].indexOf(to), { shiftKey: true });
      } else if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "a") {
        e.preventDefault(); sel.clear(); items.forEach((_, j) => sel.add(j)); markChosen(list);
      } else if (e.key === "Escape" && sel.size) { e.preventDefault(); sel.clear(); markChosen(list); }
      else if (editable && (e.key === "Delete" || e.key === "Backspace")) {
        e.preventDefault();
        removeTracks(context.id, sel.size ? [...sel] : [i]);
      }
    });
    if (editable) dragToReorder(li, list, i, context);
    list.append(li);
  });
  markChosen(list);
  return list;
}

// Dragging tracks in a playlist moves them (every chosen track when one of them is
// dragged). Done with the mouse rather than the web view's drag and drop, which the app's
// own file dropping takes over.
function dragToReorder(li, list, i, context) {
  li.addEventListener("mousedown", (down) => {
    if (down.button !== 0 || down.target.closest("button") || down.shiftKey || down.metaKey || down.ctrlKey) return;
    let dragging = false, target = -1;
    const line = el("div", "drop-line");
    const move = (e) => {
      if (!dragging) {
        if (Math.abs(e.clientY - down.clientY) < 5) return;
        dragging = true;
        list.classList.add("dragging");
        const sel = chosenTracks(context);
        if (!sel.has(i)) { sel.clear(); sel.add(i); trackSel.anchor = i; markChosen(list); }
        list.append(line);
      }
      e.preventDefault();
      const rows = [...list.querySelectorAll(".track")];
      target = rows.length;
      for (let j = 0; j < rows.length; j++) {
        const r = rows[j].getBoundingClientRect();
        if (e.clientY < r.top + r.height / 2) { target = j; break; }
      }
      const ref = rows[target] ? rows[target].getBoundingClientRect() : rows[rows.length - 1].getBoundingClientRect();
      const top = (rows[target] ? ref.top : ref.bottom) - list.getBoundingClientRect().top;
      line.style.top = `${top - 1}px`;
      // Near the top or bottom of the view, scroll.
      const sc = list.closest(".content, .player-main") || document.scrollingElement;
      const box = sc.getBoundingClientRect();
      if (e.clientY < box.top + 40) sc.scrollTop -= 12; else if (e.clientY > box.bottom - 40) sc.scrollTop += 12;
    };
    const up = () => {
      window.removeEventListener("mousemove", move);
      window.removeEventListener("mouseup", up);
      if (!dragging) return;
      line.remove();
      list.classList.remove("dragging");
      list.dataset.dragged = "1";
      setTimeout(() => delete list.dataset.dragged, 0);
      if (target >= 0) moveItems(context.id, [...chosenTracks(context)], target);
    };
    window.addEventListener("mousemove", move);
    window.addEventListener("mouseup", up);
  });
}

function playlistView(pl) {
  const v = el("div", "hive-view");
  const head = el("div", "hive-head");
  const art = el("div", "art playlist-art");
  art.innerHTML = '<svg viewBox="0 0 24 24"><path d="M9 18V6l10-2v12" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linejoin="round"/><circle cx="6.5" cy="18" r="2.5" fill="currentColor"/><circle cx="16.5" cy="16" r="2.5" fill="currentColor"/></svg>';
  const titles = el("div", "hive-titles");
  titles.append(el("div", "eyebrow", "Playlist"));
  titles.append(el("h2", "hive-title", pl.name));
  const secs = pl.items.reduce((s, i) => s + i.seconds, 0);
  const games = new Set(pl.items.map((i) => i.hive)).size;
  titles.append(el("div", "muted", pl.items.length ? `${plural(pl.items.length, "track")} from ${plural(games, "game")} · ${duration(secs)}` : "Empty"));
  if (pl.id === MAIN_ID) titles.append(el("div", "muted small", "Tracks of every .hive you open from Finder land here."));
  head.append(art, titles);
  v.append(head);

  const actions = el("div", "row gap hive-actions");
  const playAll = playButton("primary");
  playAll.disabled = !pl.items.length;
  playAll.addEventListener("click", () => play(pl.items, 0, { kind: "playlist", id: pl.id }));
  actions.append(playAll);
  const more = iconButton("More", MORE_ICON, () => {
    const items = [
      { label: "Rename…", action: async () => {
        const name = await askText("Rename playlist", pl.name);
        if (name) { pl.name = name; savePlaylists(); renderPlayerNav(); renderPlayerContent(); }
      } },
      { label: "Export as music files and .m3u8…", disabled: !pl.items.length, action: () => exportPlaylist(pl) },
      { label: "Remove tracks whose file is missing", disabled: !pl.items.some((i) => lib.missing.has(i.hive)), action: () => {
        pl.items = pl.items.filter((i) => !lib.missing.has(i.hive));
        savePlaylists(); renderPlayerNav(); renderPlayerContent();
      } },
      { label: "Clear playlist", disabled: !pl.items.length, action: () => clearPlaylist(pl) },
    ];
    if (pl.id !== MAIN_ID) {
      items.push("-", { label: "Delete playlist", danger: true, action: async () => {
        if (await T.dialog.ask(`Delete ${pl.name}? The .hive files aren't touched.`, { title: "Delete playlist", kind: "warning", okLabel: "Delete" })) {
          lib.playlists = lib.playlists.filter((p) => p !== pl);
          savePlaylists();
          lib.selected = { kind: "playlist", id: MAIN_ID };
          renderPlayerNav(); renderPlayerContent();
        }
      } });
    }
    showMenu(more, items);
  });
  more.classList.add("more-button");
  actions.append(more);
  v.append(actions);

  if (pl.items.length) v.append(trackTable(pl.items, { kind: "playlist", id: pl.id }, true));
  else {
    const empty = el("div", "empty-state");
    empty.append(el("p", null, pl.id === MAIN_ID ? "Nothing here yet. Open a .hive, or play a game from the Library." : "Nothing here yet. Add tracks with any game's “Add to playlist” button, or right-click a track."));
    const row = el("div", "row gap center");
    const lib1 = el("button", "primary", "Go to the Library");
    lib1.addEventListener("click", () => showView("library"));
    const open = el("button", null, "Open Hive…");
    open.addEventListener("click", chooseHive);
    row.append(lib1, open);
    empty.append(row);
    v.append(empty);
  }
  return v;
}

// A playlist as plain music files (in order, named after the game and track) and an
// .m3u8 of them, in a new folder: for phones, music players, or another computer.
async function exportPlaylist(pl) {
  const dest = await T.dialog.open({ directory: true, title: `Export ${pl.name} into`, defaultPath: saved("exportDir", undefined) });
  if (!dest) return;
  save("exportDir", dest);
  const items = pl.items.filter((i) => !lib.missing.has(i.hive));
  const skipped = pl.items.length - items.length;
  toast(`Exporting ${plural(items.length, "track")}…`, false, 0);
  try {
    const folder = await invoke("export_playlist", {
      items: items.map((i) => ({ hive: i.hive, number: i.number, game: i.title, name: trackName(i) })),
      dest,
      playlist: pl.name,
    });
    toast(`Exported to ${baseName(folder)}${skipped ? ` (${skipped} missing tracks left out)` : ""}`, false, 5000);
    T.opener.revealItemInDir(folder);
  } catch (e) {
    toast(`Couldn't export ${pl.name}: ${e}`, true, 10000);
  }
}

// Moves the tracks at `idx` (in their order) to before position `to`; they stay chosen.
function moveItems(id, idx, to) {
  const pl = playlistById(id);
  const set = new Set(idx);
  const moving = pl.items.filter((_, j) => set.has(j));
  const before = [...set].filter((j) => j < to).length;
  const rest = pl.items.filter((_, j) => !set.has(j));
  const at = Math.max(0, Math.min(rest.length, to - before));
  if (moving.length === 1 && at === idx[0]) return;
  pl.items = [...rest.slice(0, at), ...moving, ...rest.slice(at)];
  const sel = chosenTracks({ kind: "playlist", id });
  sel.clear();
  moving.forEach((_, k) => sel.add(at + k));
  trackSel.anchor = at;
  savePlaylists();
  renderPlayerContent();
}

// Removes tracks from a playlist, with Undo in the message for a few seconds.
function removeTracks(id, idx) {
  const pl = playlistById(id);
  if (!pl || !idx.length) return;
  const before = pl.items.slice();
  const set = new Set(idx);
  pl.items = pl.items.filter((_, j) => !set.has(j));
  chosenTracks({ kind: "playlist", id }).clear();
  savePlaylists();
  renderPlayerNav();
  renderPlayerContent();
  const n = before.length - pl.items.length;
  toast(pl.items.length ? `Removed ${plural(n, "track")} from ${pl.name}` : `Cleared ${pl.name}`, false, 6000, { label: "Undo", run: () => {
    pl.items = before; savePlaylists(); renderPlayerNav(); renderPlayerContent();
  } });
}
function removeFromPlaylist(id, i) { removeTracks(id, [i]); }
function clearPlaylist(pl) { removeTracks(pl.id, pl.items.map((_, j) => j)); }

// ---------- extracting ----------

function extractDialog(info) {
  let dest = saved("extractDir", null) || info.path.replace(/[\\/][^\\/]*$/, "");
  let pcm = false;
  let busy = false;
  openModal((m) => {
    m.append(el("h2", null, `Extract ${info.title}`));
    m.append(el("p", "muted", "Writes the game's files into a new folder: the ROM or disc data (uncompressed) and every music track."));
    const where = el("div", "path-row");
    const p = el("span", "path", pathText(dest));
    const choose = el("button", "small", "Choose…");
    choose.addEventListener("click", async () => {
      const d = await T.dialog.open({ directory: true, title: "Extract into", defaultPath: dest });
      if (d) { dest = d; p.textContent = pathText(d); save("extractDir", d); }
    });
    where.append(p, choose);
    m.append(el("div", "dest-label", "Into a new folder in"), where);
    if (info.system === "snes") {
      const opts = el("div", "radios");
      const mk = (val, label, note) => {
        const l = el("label", "radio");
        const r = el("input");
        r.type = "radio"; r.name = "music"; r.checked = val === pcm;
        r.addEventListener("change", () => { pcm = val; });
        const t = el("div");
        t.append(el("b", null, label), el("div", "muted small", note));
        l.append(r, t);
        return l;
      };
      opts.append(mk(false, "Music as .ogg/.flac files", "Small; they play in any music player."));
      opts.append(mk(true, "A playable MSU-1 game folder (.pcm tracks)", "ROM, .msu and -N.pcm files, ready for an MSU-1 emulator. Much bigger."));
      m.append(opts);
    }
    const bar = el("div", "meter hidden");
    const fill = el("div", "meter-fill");
    bar.append(fill);
    m.append(bar);
    const row = el("div", "modal-actions");
    const cancel = el("button", null, "Cancel");
    cancel.addEventListener("click", () => { if (!busy) closeModal(); });
    const go = el("button", "primary", "Extract");
    go.addEventListener("click", async () => {
      busy = true; go.disabled = true; cancel.disabled = true; choose.disabled = true;
      bar.classList.remove("hidden");
      modalCloseable = false;
      const un = await T.event.listen("extract-progress", ({ payload }) => {
        if (payload.path === info.path) fill.style.width = `${Math.round((payload.done / Math.max(1, payload.total)) * 100)}%`;
      });
      try {
        const folder = await invoke("extract_hive", { path: info.path, dest, pcm });
        closeModal();
        toast(`Extracted to ${baseName(folder)}`, false, 5000);
        T.opener.revealItemInDir(folder);
      } catch (e) {
        closeModal();
        toast(`Couldn't extract: ${e}`, true, 10000);
      } finally {
        un();
        modalCloseable = true;
      }
    });
    row.append(cancel, go);
    m.append(row);
  });
}

// ---------- playback ----------

// The Rust side decodes a track a few seconds at a time (track_open / track_read). Each
// piece becomes an AudioBuffer, and pieces are scheduled back to back a few seconds
// ahead of what's playing: a track starts as soon as its first second is decoded, the
// next track follows with no gap, and a loop jumps back to its loop point exactly. A
// looping track plays its loop `settings.loopCount` times, then fades out while it keeps
// looping (-1: forever; 0: it stops at its end like any other track).
const RATE = 44100;
const FIRST_PIECE = RATE; // 1 s, to start quickly
const PIECE = RATE * 3;
const AHEAD = 6; // seconds scheduled ahead
// How long a looping track takes to fade out: Settings › Fade-out.
const fadeSeconds = () => settings.fadeSeconds || 8;

const player = {
  ctx: null, out: null, fade: null,
  list: [], index: -1, context: null,
  order: [], // the order to play `list` in (indices): shuffled or not
  playing: false,
  tracks: new Map(), // "hive#number" → track data being decoded
  cursor: null, // where scheduling has got to
  segs: [], // pieces scheduled: { src, start, end, index, pos, ends, td }
  restorePos: 0, // a position from the last launch, until Play
  sleep: null, // { mode: "time", at } | { mode: "track" } | { mode: "list" }
  current() { return this.list[this.index]; },
};

function sameContext(a, b) {
  if (!a || !b || a.kind !== b.kind) return false;
  return a.kind === "hive" ? a.path === b.path : a.id === b.id;
}

function audio() {
  if (!player.ctx) {
    player.ctx = new AudioContext({ sampleRate: RATE });
    player.out = player.ctx.createGain();
    player.fade = player.ctx.createGain();
    player.fade.connect(player.out);
    player.out.connect(player.ctx.destination);
    setVolume(settings.volume);
  }
  return player.ctx;
}

function setVolume(v) {
  saveSetting("volume", v);
  if (player.out) player.out.gain.value = v * v;
}

// ---------- decoding pieces ----------

const trackKey = (it) => `${it.hive}#${it.number}`;

function loadTrack(it) {
  const key = trackKey(it);
  let td = player.tracks.get(key);
  if (td) return td;
  td = { key, it, id: null, frames: 0, chunks: [], starts: [], loaded: 0, done: false, error: null, closed: false };
  player.tracks.set(key, td);
  (async () => {
    try {
      const r = await invoke("track_open", { path: it.hive, number: it.number });
      td.id = r.id;
      td.frames = r.frames;
      while (!td.done && !td.closed) {
        let data = await invoke("track_read", { id: td.id, frames: td.chunks.length ? PIECE : FIRST_PIECE });
        if (!(data instanceof ArrayBuffer)) data = new Uint8Array(data).buffer;
        if (td.closed) break;
        if (!data.byteLength) { td.done = true; break; }
        const f = new Float32Array(data);
        const n = f.length / 2;
        const buf = audio().createBuffer(2, n, RATE);
        buf.copyToChannel(f.subarray(0, n), 0);
        buf.copyToChannel(f.subarray(n), 1);
        td.starts.push(td.loaded);
        td.chunks.push(buf);
        td.loaded += n;
        fill();
      }
    } catch (e) {
      td.error = String(e);
      fill();
    } finally {
      if (td.id !== null) invoke("track_close", { id: td.id });
    }
  })();
  return td;
}

function chunkAt(td, frame) {
  for (let i = td.chunks.length - 1; i >= 0; i--) {
    if (td.starts[i] <= frame) return frame < td.starts[i] + td.chunks[i].length ? i : -1;
  }
  return -1;
}

// Only the tracks being played, scheduled or prepared next stay decoded.
function evict() {
  const keep = new Set(player.segs.map((s) => s.td.key));
  if (player.cursor) keep.add(player.cursor.td.key);
  const ni = player.index >= 0 ? nextIndex(player.cursor ? player.cursor.index : player.index, true) : null;
  if (ni !== null && player.list[ni]) keep.add(trackKey(player.list[ni]));
  for (const [k, td] of player.tracks) if (!keep.has(k)) { td.closed = true; player.tracks.delete(k); }
}

// Decodes the next track once this one is ready, so it can follow without a gap.
function prefetch() {
  const c = player.cursor;
  if (!c || !c.td.done) return;
  const ni = nextIndex(c.index, true);
  if (ni !== null && player.list[ni]) loadTrack(player.list[ni]);
}

// ---------- the order of play ----------

function makeOrder(first) {
  const idx = player.list.map((_, i) => i);
  if (!settings.shuffle) return idx;
  const rest = idx.filter((i) => i !== first);
  for (let i = rest.length - 1; i > 0; i--) {
    const j = Math.floor(Math.random() * (i + 1));
    [rest[i], rest[j]] = [rest[j], rest[i]];
  }
  return first >= 0 ? [first, ...rest] : rest;
}

// The track after `i`. `auto`: the one before ended by itself (repeat-one and the sleep
// timer apply). `commit`: it's really going there, so a shuffled list that starts again
// is shuffled anew.
function nextIndex(i, auto, commit = false) {
  if (!player.list.length) return null;
  if (auto && player.sleep && player.sleep.mode === "track") return null;
  if (auto && settings.repeat === "one") return i;
  const k = player.order.indexOf(i);
  if (k + 1 < player.order.length) return player.order[k + 1];
  if (settings.repeat === "all" && !(auto && player.sleep && player.sleep.mode === "list")) {
    if (settings.shuffle && commit) player.order = makeOrder(-1);
    return player.order[0];
  }
  return null;
}

function prevIndex(i) {
  const k = player.order.indexOf(i);
  if (k > 0) return player.order[k - 1];
  if (settings.repeat === "all" && player.order.length) return player.order[player.order.length - 1];
  return null;
}

// ---------- scheduling ----------

function loopOf(it, d) {
  return it.loop !== null && it.loop !== undefined && it.loop < d - 0.05 ? it.loop : null;
}

function clearSchedule() {
  for (const s of player.segs) {
    try { s.src.stop(); } catch { /* not started */ }
    s.src.disconnect();
  }
  player.segs = [];
  if (player.fade) {
    const g = player.fade.gain;
    g.cancelScheduledValues(0);
    g.setValueAtTime(1, player.ctx.currentTime);
  }
}

// Schedules pieces until AHEAD seconds are queued (or the data isn't decoded yet).
function fill() {
  const ctx = player.ctx;
  let c = player.cursor;
  if (!ctx || !c) return;
  let guard = 0;
  while (c && c.at - ctx.currentTime < AHEAD && guard++ < 200) {
    const td = c.td;
    const it = player.list[c.index];
    if (td.error) {
      toast(`Can't play ${trackName(it)} of ${it.title}: ${td.error}`, true, 8000);
      c = advance(c);
      continue;
    }
    if (!td.frames) break; // still opening
    const d = td.frames / RATE;
    if (c.fadeEnd !== null && c.at >= c.fadeEnd - 1e-5) { c = advance(c); continue; }
    if (c.pos >= d - 1e-6) {
      c.ends++;
      const L = loopOf(it, d);
      const loops = L !== null && (settings.loopCount !== 0 || settings.repeat === "one");
      if (loops && (settings.repeat === "one" || settings.loopCount < 0 || c.ends < settings.loopCount)) { c.pos = L; continue; }
      if (loops) {
        if (c.fadeEnd === null) {
          c.fadeEnd = c.at + fadeSeconds();
          const g = player.fade.gain;
          g.setValueAtTime(1, c.at);
          g.linearRampToValueAtTime(0, c.fadeEnd);
        }
        c.pos = L;
        continue;
      }
      c = advance(c);
      continue;
    }
    const ci = chunkAt(td, Math.floor(c.pos * RATE + 1e-6));
    if (ci < 0) {
      if (td.done) { c.pos = d; continue; } // the track is shorter than it said
      break; // wait for the next piece
    }
    if (c.at < ctx.currentTime) c.at = ctx.currentTime + 0.02; // fell behind (decoding slower than playing)
    const buf = td.chunks[ci], cs = td.starts[ci] / RATE;
    let dur = Math.min(cs + buf.duration, d) - c.pos;
    if (c.fadeEnd !== null) dur = Math.min(dur, c.fadeEnd - c.at);
    if (dur <= 1e-5) { c.pos = Math.max(c.pos + 1e-4, Math.min(cs + buf.duration, d)); continue; }
    const src = ctx.createBufferSource();
    src.buffer = buf;
    src.connect(player.fade);
    src.start(c.at, c.pos - cs, dur);
    player.segs.push({ src, start: c.at, end: c.at + dur, index: c.index, pos: c.pos, ends: c.ends, td });
    c.at += dur;
    c.pos += dur;
  }
  player.cursor = c;
  prefetch();
}

// Moves scheduling on to the next track, right where this one ends.
function advance(c) {
  if (c.fadeEnd !== null) player.fade.gain.setValueAtTime(1, c.fadeEnd);
  const ni = nextIndex(c.index, true, true);
  if (ni === null || !player.list[ni]) return null;
  return { index: ni, td: loadTrack(player.list[ni]), pos: 0, ends: 0, at: c.fadeEnd ?? c.at, fadeEnd: null };
}

// Plays list item `index` from `pos` seconds (`ends`: loops already heard, when going on
// from where a track is).
function playFrom(index, pos = 0, ends = 0) {
  const ctx = audio();
  clearSchedule();
  player.index = index;
  player.restorePos = 0;
  player.cursor = { index, td: loadTrack(player.list[index]), pos: Math.max(0, pos), ends, at: ctx.currentTime + 0.05, fadeEnd: null };
  fill();
  evict();
  renderTransport();
  refreshPlaying();
  mediaSession();
}

// Plays `list` from `index`.
async function play(list, index, context) {
  if (index < 0 || index >= list.length) return;
  player.list = list.slice();
  player.context = context;
  player.order = makeOrder(index);
  if (lib.missing.has(list[index].hive)) {
    toast(`${baseName(list[index].hive)} isn't there any more, so it can't play.`, true);
    return;
  }
  const ctx = audio();
  playFrom(index, 0);
  if (ctx.state === "suspended") await ctx.resume();
  player.playing = true;
  renderTransport();
}

// The piece playing now (or the last one started).
function currentSeg() {
  const now = player.ctx ? player.ctx.currentTime : 0;
  let s = null;
  for (const x of player.segs) { if (x.start <= now + 1e-4) s = x; else break; }
  return s;
}

// Seconds into the current track.
function position() {
  if (!player.ctx) return player.restorePos;
  const s = currentSeg();
  if (s) return s.pos + Math.min(player.ctx.currentTime, s.end) - s.start;
  if (player.cursor && player.cursor.index === player.index) return player.cursor.pos;
  return player.restorePos || (player.stoppedAtEnd ? trackLength() : 0);
}

function trackLength() {
  const it = player.current();
  if (!it) return 0;
  const td = player.tracks.get(trackKey(it));
  return td && td.frames ? td.frames / RATE : it.seconds;
}

// Starts again from where things are, e.g. after the repeat, shuffle or loop settings
// change and what's already scheduled no longer follows them.
function replan() {
  if (!player.ctx || player.index < 0 || (!player.cursor && !player.segs.length)) return;
  const s = currentSeg();
  playFrom(player.index, position(), s ? s.ends : 0);
}

let lastSaved = 0;
function tick() {
  const ctx = player.ctx;
  if (!ctx) return;
  const now = ctx.currentTime;
  const s = currentSeg();
  if (s && s.index !== player.index) {
    // The next track has begun.
    player.index = s.index;
    if (player.sleep && player.sleep.mode === "track") player.sleep = null;
    renderTransport();
    refreshPlaying();
    mediaSession();
  }
  // Pieces that have finished playing.
  while (player.segs.length > 1 && player.segs[0].end < now - 0.5) player.segs.shift().src.disconnect();
  if (player.playing && !player.cursor) {
    const last = player.segs[player.segs.length - 1];
    if (!last || now >= last.end) stopped();
  }
  fill();
  if (player.sleep && player.sleep.mode === "time" && Date.now() >= player.sleep.at) sleepNow();
  if (player.playing && Date.now() - lastSaved > 2000) saveResume();
}

// Everything that was queued has played.
function stopped() {
  const hadSleep = !!player.sleep;
  clearSchedule();
  player.playing = false;
  player.stoppedAtEnd = true;
  if (player.sleep && player.sleep.mode !== "time") { player.sleep = null; renderSleep(); }
  player.ctx.suspend();
  renderTransport();
  saveResume();
  if (settings.afterGame === "next" && !hadSleep) playNextGame();
}

// Settings › When a game's music ends › Play the next game: the next game in the
// Library's order (or the recent games), from its first track.
async function playNextGame() {
  const ctx = player.context;
  if (!ctx || ctx.kind !== "hive") return;
  const seq = gameSequence(ctx.path);
  const next = seq[seq.indexOf(ctx.path) + 1];
  if (!next) return;
  const info = await hiveInfo(next);
  if (!info || !info.tracks.length) return;
  play(info.tracks.map((t) => trackItem(info, t)), 0, { kind: "hive", path: info.path });
}

async function togglePlay() {
  if (!player.current()) {
    // Nothing chosen yet: play what's on screen.
    const sel = lib.selected || {};
    if (sel.kind === "hive" && lib.hives.has(sel.path)) {
      const info = lib.hives.get(sel.path);
      play(info.tracks.map((t) => trackItem(info, t)), 0, { kind: "hive", path: info.path });
    } else {
      const pl = sel.kind === "playlist" ? playlistById(sel.id) : playlistById(MAIN_ID);
      if (pl && pl.items.length) play(pl.items, 0, { kind: "playlist", id: pl.id });
    }
    return;
  }
  const ctx = audio();
  if (player.playing) {
    await ctx.suspend();
    player.playing = false;
    saveResume();
  } else {
    if (!player.cursor && !player.segs.length) {
      // Stopped, or restored from the last launch: start where it was.
      const at = player.stoppedAtEnd ? 0 : player.restorePos;
      player.stoppedAtEnd = false;
      if (!player.order.length) player.order = makeOrder(player.index);
      playFrom(player.index, at);
    }
    await ctx.resume();
    player.playing = true;
  }
  renderTransport();
}

function seek(pos) {
  if (!player.current()) return;
  const p = Math.max(0, Math.min(pos, trackLength() - 0.05));
  if (!player.ctx || (!player.cursor && !player.segs.length)) {
    player.restorePos = p;
    player.stoppedAtEnd = false;
    renderTransport();
    return;
  }
  playFrom(player.index, p);
}

function nextTrack() {
  if (!player.current()) return;
  const ni = nextIndex(player.index, false);
  if (ni === null) return;
  jumpTo(ni);
}

function prevTrack() {
  if (!player.current()) return;
  const pi = prevIndex(player.index);
  if (position() > 3 || pi === null) { seek(0); return; }
  jumpTo(pi);
}

// Goes to another track of the list, playing if playing, paused if paused.
function jumpTo(i) {
  player.stoppedAtEnd = false;
  if (!player.ctx || (!player.cursor && !player.segs.length && !player.playing)) {
    player.index = i;
    player.restorePos = 0;
    renderTransport();
    refreshPlaying();
    return;
  }
  playFrom(i, 0);
}

function cycleRepeat() {
  const next = { off: "all", all: "one", one: "off" }[settings.repeat] || "off";
  saveSetting("repeat", next);
  replan();
  renderTransport();
}

function toggleShuffle() {
  saveSetting("shuffle", !settings.shuffle);
  player.order = makeOrder(player.index);
  // What's queued next may have changed.
  if (player.cursor && player.cursor.index !== player.index) replan();
  renderTransport();
  toast(settings.shuffle ? "Shuffle on" : "Shuffle off", false, 1500);
}

// ---------- sleep timer ----------

function setSleep(mode, minutes) {
  player.sleep = mode === "off" ? null : mode === "time" ? { mode, at: Date.now() + minutes * 60000, minutes } : { mode };
  if (mode === "track" || mode === "list") replan();
  renderSleep();
  const text = { off: "Sleep timer off", time: `Pausing in ${minutes} minutes`, track: "Stopping after this track", list: "Stopping at the end of the list" }[mode];
  toast(text, false, 2500);
}

function sleepMenu(anchor) {
  const on = player.sleep;
  showMenu(anchor, [
    ...[15, 30, 45, 60, 90].map((m) => ({ label: `In ${m} minutes`, action: () => setSleep("time", m) })),
    { label: "At the end of this track", action: () => setSleep("track") },
    { label: "At the end of the list", action: () => setSleep("list") },
    "-",
    { label: "Off", disabled: !on, action: () => setSleep("off") },
  ]);
}

// The timer ran out: fade out over three seconds, then pause.
function sleepNow() {
  player.sleep = null;
  renderSleep();
  if (!player.playing) return;
  const g = player.out.gain, t = player.ctx.currentTime, v = g.value;
  g.setValueAtTime(v, t);
  g.linearRampToValueAtTime(0, t + 3);
  setTimeout(async () => {
    if (player.playing) await togglePlay();
    g.cancelScheduledValues(0);
    setVolume(settings.volume);
    toast("Sleep timer: paused", false, 4000);
  }, 3100);
}

function renderSleep() {
  const b = $("tp-sleep");
  const s = player.sleep;
  b.classList.toggle("on", !!s);
  let t = "Sleep timer: pause after a while, after this track or at the end of the list";
  if (s && s.mode === "time") t = `Sleep timer: pausing in ${Math.max(1, Math.ceil((s.at - Date.now()) / 60000))} min`;
  else if (s && s.mode === "track") t = "Sleep timer: after this track";
  else if (s && s.mode === "list") t = "Sleep timer: at the end of the list";
  b.title = t;
  b.setAttribute("aria-label", t);
}

// ---------- remembering where it was ----------

function saveResume() {
  lastSaved = Date.now();
  if (!player.current()) return;
  save("resume", { list: player.list, index: player.index, context: player.context, pos: player.stoppedAtEnd ? 0 : position() });
}

function restoreResume() {
  const r = saved("resume", null);
  if (!r || !r.list || !r.list[r.index]) return;
  player.list = r.list;
  player.index = r.index;
  player.context = r.context;
  player.restorePos = r.pos || 0;
  player.order = makeOrder(r.index);
}

// ---------- the playback bar ----------

let scrubbing = false;
function renderTransport() {
  mediaSession();
  const it = player.current();
  if (typeof markPlayingTracks === "function") markPlayingTracks(it);
  const loading = it && player.cursor && player.cursor.index === player.index && !player.segs.length && player.playing;
  $("np-title").textContent = it ? trackName(it) : "Nothing playing";
  $("np-sub").textContent = it ? `${it.title}${loading ? " · loading…" : ""}` : "";
  $("np-title").title = it ? it.hive : "";
  nowPlayingArt(it);
  $("play-path").setAttribute("d", player.playing ? "M7 5h4v14H7zM13 5h4v14h-4z" : "M8 5l12 7-12 7z");
  $("tp-play").title = player.playing ? "Pause (Space)" : "Play (Space)";
  $("tp-play").setAttribute("aria-label", player.playing ? "Pause" : "Play");
  for (const id of ["tp-back", "tp-fwd"]) $(id).disabled = !it;
  $("tp-prev").disabled = !it;
  $("tp-next").disabled = !it || nextIndex(player.index, false) === null;
  $("tp-scrub").disabled = !it;
  const r = settings.repeat;
  $("tp-repeat").classList.toggle("on", r !== "off");
  $("repeat-one").classList.toggle("hidden", r !== "one");
  const rt = { off: "Repeat: off", all: "Repeat: all", one: "Repeat: this track" }[r];
  $("tp-repeat").title = `${rt} (R)`;
  $("tp-repeat").setAttribute("aria-label", rt);
  $("tp-shuffle").classList.toggle("on", !!settings.shuffle);
  $("tp-shuffle").title = settings.shuffle ? "Shuffle: on (S)" : "Shuffle: off (S)";
  $("tp-shuffle").setAttribute("aria-label", settings.shuffle ? "Shuffle: on" : "Shuffle: off");
  $("tp-volume").value = String(Math.round(settings.volume * 100));
  renderSleep();
  updatePosition();
}

// The playing game's box art beside its name (its system's colour until the art comes).
let npArtKey = null;
function nowPlayingArt(it) {
  const box = $("np-art");
  const key = it ? `${it.hive}|${settings.boxArt}` : null;
  if (key === npArtKey) return;
  npArtKey = key;
  box.classList.toggle("hidden", !it);
  if (!it) return;
  box.className = `np-art art sys-${it.system}`;
  box.style.backgroundImage = "";
  box.textContent = "";
  const info = lib.hives.get(it.hive);
  const entry = typeof library !== "undefined" && library.entries ? library.entries.find((e) => e.path === it.hive || (e.discs || []).includes(it.hive)) : null;
  const embedded = info ? hasBoxart(info) : !!(entry && entry.pictures && entry.pictures.includes("boxart"));
  fillGameArt(box, it.system, it.title, it.hive, embedded);
}
$("np-art").addEventListener("click", () => { const it = player.current(); if (it) { showView("player"); openHiveInPlayer(it.hive); } });

function updatePosition() {
  if (scrubbing) return;
  const d = trackLength();
  const p = Math.min(position(), d);
  $("tp-pos").textContent = duration(p);
  $("tp-len").textContent = duration(d);
  $("tp-scrub").value = String(d ? Math.round((p / d) * 1000) : 0);
  if (navigator.mediaSession && navigator.mediaSession.setPositionState && player.current() && d) {
    try { navigator.mediaSession.setPositionState({ duration: d, position: Math.max(0, Math.min(p, d)), playbackRate: 1 }); } catch { /* not supported */ }
  }
}

function refreshPlaying() {
  if (currentView === "player") renderPlayerContent();
}

// The keyboard's media keys and the Mac's Now Playing: the web view hands those to a page
// that plays an <audio> element, so a silent one plays alongside the music (which is
// Web Audio), and the Media Session says what's playing and takes the keys.
const silence = (() => {
  const a = new Audio("silence.wav");
  a.loop = true;
  a.preload = "auto";
  return a;
})();
let sessionWired = false;
function mediaSession() {
  const ms = navigator.mediaSession;
  const it = player.current();
  if (player.playing) silence.play().catch(() => {}); else silence.pause();
  if (!ms || !it) return;
  try {
    if (!sessionWired) {
      sessionWired = true;
      const on = (action, fn) => { try { ms.setActionHandler(action, fn); } catch { /* not this one */ } };
      on("play", () => { if (!player.playing) togglePlay(); });
      on("pause", () => { if (player.playing) togglePlay(); });
      on("nexttrack", () => nextTrack());
      on("previoustrack", () => prevTrack());
      on("seekbackward", () => seek(position() - 10));
      on("seekforward", () => seek(position() + 10));
      on("seekto", (d) => { if (d && typeof d.seekTime === "number") seek(d.seekTime); });
    }
    ms.metadata = new MediaMetadata({ title: trackName(it), album: it.title, artist: SYSTEMS[it.system] || "Beehive" });
    ms.playbackState = player.playing ? "playing" : "paused";
  } catch { /* not supported */ }
}

(function wireTransport() {
  $("tp-play").addEventListener("click", togglePlay);
  $("tp-next").addEventListener("click", nextTrack);
  $("tp-prev").addEventListener("click", prevTrack);
  $("tp-back").addEventListener("click", () => seek(position() - 10));
  $("tp-fwd").addEventListener("click", () => seek(position() + 10));
  $("tp-repeat").addEventListener("click", cycleRepeat);
  $("tp-shuffle").addEventListener("click", toggleShuffle);
  $("tp-sleep").addEventListener("click", (e) => { e.stopPropagation(); sleepMenu($("tp-sleep")); });
  $("tp-volume").addEventListener("input", (e) => setVolume(Number(e.target.value) / 100));
  const scrub = $("tp-scrub");
  scrub.addEventListener("input", () => {
    scrubbing = true;
    $("tp-pos").textContent = duration((Number(scrub.value) / 1000) * trackLength());
  });
  scrub.addEventListener("change", () => {
    scrubbing = false;
    seek((Number(scrub.value) / 1000) * trackLength());
  });
  setInterval(() => { tick(); updatePosition(); }, 200);
  setInterval(() => { if (player.sleep) renderSleep(); }, 30000);
  window.addEventListener("beforeunload", saveResume);
  const ms = navigator.mediaSession;
  if (ms) {
    const h = (a, f) => { try { ms.setActionHandler(a, f); } catch { /* not supported */ } };
    h("play", () => { if (!player.playing) togglePlay(); });
    h("pause", () => { if (player.playing) togglePlay(); });
    h("nexttrack", nextTrack);
    h("previoustrack", prevTrack);
    h("seekbackward", () => seek(position() - 10));
    h("seekforward", () => seek(position() + 10));
  }
  $("open-hive").addEventListener("click", chooseHive);
  $("new-hive").addEventListener("click", () => showView("compress"));
  $("new-playlist").addEventListener("click", async () => {
    const pl = await newPlaylist();
    if (pl) { lib.selected = { kind: "playlist", id: pl.id }; renderPlayerNav(); renderPlayerContent(); }
  });
  // Drawn at once; files that went missing are marked when the disk answers (a sleeping
// external drive can take many seconds to wake).
viewHooks.player = () => {
  renderPlayerNav();
  renderPlayerContent();
  refreshMissing().then(() => { if (currentView === "player") { renderPlayerNav(); renderPlayerContent(); } });
};
})();

// ---------- hover hints ----------

// Anything with a title shows it in a quick hint of our own after a short pause (the
// system's tooltip is slow, and doesn't show on every control). The title is taken off
// while the hint shows, so the system's doesn't show too, and put back afterwards.
const tip = { el: null, target: null, timer: 0 };
function hideTip() {
  clearTimeout(tip.timer);
  if (tip.target && tip.target.dataset.tip !== undefined) {
    if (!tip.target.getAttribute("title")) tip.target.setAttribute("title", tip.target.dataset.tip);
    delete tip.target.dataset.tip;
  }
  tip.target = null;
  if (tip.el) tip.el.classList.add("hidden");
}
document.addEventListener("mouseover", (e) => {
  const t = e.target.closest && e.target.closest("[title]");
  if (!t || t === tip.target) return;
  hideTip();
  const text = t.getAttribute("title");
  if (!text) return;
  tip.target = t;
  t.dataset.tip = text;
  t.removeAttribute("title");
  tip.timer = setTimeout(() => {
    if (tip.target !== t || !document.contains(t)) return;
    if (!tip.el) { tip.el = el("div", "tip hidden"); tip.el.setAttribute("role", "tooltip"); document.body.append(tip.el); }
    // Code may have changed the title meanwhile (Play/Pause): show the newest.
    tip.el.textContent = t.getAttribute("title") || t.dataset.tip;
    tip.el.classList.remove("hidden");
    const r = t.getBoundingClientRect(), w = tip.el.offsetWidth, h = tip.el.offsetHeight;
    let x = Math.min(Math.max(6, r.left + r.width / 2 - w / 2), window.innerWidth - w - 6);
    let y = r.top - h - 8;
    if (y < 6) y = r.bottom + 8;
    tip.el.style.left = `${x}px`;
    tip.el.style.top = `${y}px`;
  }, 350);
});
document.addEventListener("mouseout", (e) => {
  if (tip.target && (!e.relatedTarget || !tip.target.contains(e.relatedTarget))) hideTip();
});
document.addEventListener("mousedown", hideTip, true);
document.addEventListener("keydown", hideTip, true);
window.addEventListener("blur", hideTip);

// ---------- keyboard shortcuts ----------

const SHORTCUTS = [
  ["Space", "Play or pause"],
  ["← / →", "Back or forward 10 seconds"],
  ["⌘← / ⌘→", "Previous or next track"],
  ["⌘[ / ⌘]", "Previous or next game"],
  ["↑ / ↓, Return", "Choose a track in a list, and play it"],
  ["S / R", "Shuffle on or off / change repeat"],
  ["⌘O", "Open a .hive"],
  ["⌘N", "New Hive (the Compress screen)"],
  ["⌘F", "Search the music (Player) or the Library"],
  ["⌘1 – ⌘4", "Music Player, Library, Compress, Settings"],
];

document.addEventListener("keydown", (e) => {
  const t = e.target;
  const typing = t && ((t.tagName === "INPUT" && !["range", "checkbox", "radio"].includes(t.type)) || t.tagName === "SELECT" || t.tagName === "TEXTAREA");
  if (!$("modal-veil").classList.contains("hidden")) return;
  const cmd = e.metaKey || e.ctrlKey;
  if (cmd && !e.shiftKey && !e.altKey) {
    const k = e.key.toLowerCase();
    if (k === "o") { e.preventDefault(); chooseHive(); return; }
    if (k === "n") { e.preventDefault(); showView("compress"); return; }
    if (k === "f") {
      e.preventDefault();
      if (currentView === "player") $("player-search").focus();
      else { showView("library"); $("library-filter").focus(); }
      return;
    }
    if (["1", "2", "3", "4"].includes(k)) { e.preventDefault(); showView(VIEWS[Number(k) - 1]); return; }
    if (typing) return;
    if (e.key === "ArrowRight") { e.preventDefault(); nextTrack(); return; }
    if (e.key === "ArrowLeft") { e.preventDefault(); prevTrack(); return; }
    const sel = lib.selected;
    if ((e.key === "[" || e.key === "]") && sel && sel.kind === "hive" && currentView === "player") {
      e.preventDefault();
      stepGame(sel.path, e.key === "]" ? 1 : -1);
    }
    return;
  }
  if (typing || e.altKey || cmd) return;
  if (e.key === " " && !(t && t.tagName === "BUTTON")) { e.preventDefault(); togglePlay(); }
  else if (e.key === "ArrowRight" && !(t && t.type === "range")) { e.preventDefault(); seek(position() + 10); }
  else if (e.key === "ArrowLeft" && !(t && t.type === "range")) { e.preventDefault(); seek(position() - 10); }
  else if (e.key === "s" || e.key === "S") toggleShuffle();
  else if (e.key === "r" || e.key === "R") cycleRepeat();
});
