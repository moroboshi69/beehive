// The Files screen (the "library" view): every .hive in the folders you choose, with box art, sorting, what
// compressing saved, a check of every file, a duplicate finder, and copying games to a
// handheld. Also the box art the Player shows.
"use strict";

// The list is shown at once from what was found last time, then looked at again.
const library = { entries: saved("libraryEntries", null), scanning: false, scannedAt: 0 };
// Results of checking each file: path → { modified, ok, message }.
const libChecks = saved("libraryChecks", {});
const checkRun = { running: false, stop: false, done: 0, total: 0 };

// `quiet`: the periodic look (below), which only redraws when something changed.
async function scanLibrary(quiet = false) {
  if (quiet && (library.scanning || !settings.libraryFolders.length)) return;
  if (!settings.libraryFolders.length) {
    // First visit: offer the folders compressed games already go to.
    const guesses = [settings.dest, ...Object.values(settings.systemDest)].filter(Boolean);
    if (guesses.length) saveSetting("libraryFolders", [...new Set(guesses)]);
  }
  if (!settings.libraryFolders.length) { library.entries = []; renderLibrary(); return; }
  library.scanning = true;
  if (!quiet) renderLibrary();
  const before = JSON.stringify(library.entries);
  try {
    library.entries = await invoke("scan_library", { folders: settings.libraryFolders });
    save("libraryEntries", library.entries);
  } catch (e) {
    if (!quiet) toast(`Couldn't read the library: ${e}`, true);
    library.entries = library.entries || [];
  }
  library.scanning = false;
  library.scannedAt = Date.now();
  if (!quiet || JSON.stringify(library.entries) !== before) {
    // Games deleted meanwhile (in Finder, say) leave the choice too.
    const here = new Set(library.entries.map((e) => e.path));
    for (const p of [...libSel]) if (!here.has(p)) libSel.delete(p);
    if (currentView === "library") renderLibrary();
  }
}

// Files added or deleted outside the app show up on their own: the library folders are
// looked at again every 10 seconds while the Library is on screen, and whenever the app
// comes back to the front. (Unchanged files aren't read again, so this is cheap.)
setInterval(() => { if (settings.watchLibrary && currentView === "library" && !document.hidden) scanLibrary(true); }, 10_000);
window.addEventListener("focus", () => { if (settings.watchLibrary && currentView === "library") scanLibrary(true); });

async function addLibraryFolder() {
  const path = await T.dialog.open({ directory: true, multiple: true, title: "Add folders of .hive and .chd files to the library" });
  if (!path) return;
  saveSetting("libraryFolders", [...new Set([...settings.libraryFolders, ...[].concat(path)])]);
  scanLibrary();
}

// ---------- order ----------

const savedFrac = (e) => (e.originalBytes > e.bytes ? 1 - e.bytes / e.originalBytes : 0);
// Damaged first, then not checked yet, then fine.
const checkRank = (e) => { const c = checkState(e); return c ? (c.ok ? 2 : 0) : 1; };
const bySystem = (a, b) => SYSTEM_ORDER.indexOf(a.system) - SYSTEM_ORDER.indexOf(b.system);
// Each column's order and its usual way (dir): names A–Z, numbers biggest first.
const SORTS = {
  name: { label: "Name", dir: 1, cmp: (a, b) => byTitle(a, b) },
  system: { label: "System", dir: 1, cmp: bySystem },
  tracks: { label: "Tracks", dir: -1, cmp: (a, b) => (a.tracks || 0) - (b.tracks || 0) },
  music: { label: "Music", dir: -1, cmp: (a, b) => (a.seconds || 0) - (b.seconds || 0) },
  size: { label: "Size", dir: -1, cmp: (a, b) => a.bytes - b.bytes },
  saved: { label: "Saved", dir: -1, cmp: (a, b) => savedFrac(a) - savedFrac(b) },
  added: { label: "Added", dir: -1, cmp: (a, b) => a.modified - b.modified },
  checked: { label: "Checked", dir: 1, cmp: (a, b) => checkRank(a) - checkRank(b) },
};
function byTitle(a, b) { return a.title.localeCompare(b.title, undefined, { sensitivity: "base", numeric: true }); }
const sortKey = () => (SORTS[settings.librarySort] ? settings.librarySort : "name");
const sortDir = () => settings.librarySortDir || SORTS[sortKey()].dir;

// A click on a column's heading sorts by it; another click turns the order round.
function sortBy(key) {
  if (sortKey() === key) saveSetting("librarySortDir", -sortDir());
  else { saveSetting("librarySort", key); saveSetting("librarySortDir", 0); }
  renderLibrary();
}

// The Library's games in the order it shows them: what Previous/Next game steps through.
function libraryOrder() {
  const s = SORTS[sortKey()], dir = sortDir();
  return (library.entries || []).slice().sort((a, b) => dir * s.cmp(a, b) || byTitle(a, b));
}

// The list's column headings (list view), lined up with its rows.
const COLUMNS = [["name", "Name"], ["system", "System"], ["tracks", "Tracks"], ["music", "Music"], ["size", "Size"], ["saved", "Saved"], ["added", "Added"], ["checked", "✓"]];
function libHead() {
  const h = el("div", "lib-head");
  h.setAttribute("role", "row");
  // Above the rows' arrows: choose every game shown, or let them all go.
  const shown = shownEntries();
  const n = shown.filter((e) => libSel.has(e.path)).length;
  const all = !!shown.length && n === shown.length;
  const ca = el("button", `choose-all${n ? " on" : ""}`, all ? "✓" : n ? "–" : "");
  ca.title = all ? "Let go of every game (Esc)" : `Choose all ${plural(shown.length, "shown game")} (⌘A)`;
  ca.setAttribute("aria-label", ca.title);
  ca.setAttribute("aria-pressed", all ? "true" : n ? "mixed" : "false");
  ca.addEventListener("click", (e) => {
    e.stopPropagation();
    // What's chosen now, not when the list was drawn (it isn't drawn again on a click).
    const now = shownEntries();
    if (now.length && now.every((x) => libSel.has(x.path))) { libSel.clear(); libAnchor = null; }
    else for (const x of now) libSel.add(x.path);
    showChosen();
  });
  h.append(ca, el("span"));
  for (const [key, label] of COLUMNS) {
    const b = el("button", `lib-col c-${key}${sortKey() === key ? " on" : ""}`);
    b.append(el("span", null, label));
    if (sortKey() === key) b.insertAdjacentHTML("beforeend", `<svg class="sort-arrow${sortDir() < 0 ? " down" : ""}" viewBox="0 0 24 24" aria-hidden="true"><path d="M7 14l5-5 5 5" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"/></svg>`);
    b.title = key === "checked" ? "Sort by whether each file checks out" : `Sort by ${SORTS[key].label.toLowerCase()}`;
    b.setAttribute("aria-sort", sortKey() !== key ? "none" : sortDir() > 0 ? "ascending" : "descending");
    b.addEventListener("click", () => sortBy(key));
    h.append(b);
  }
  h.append(el("span"));
  return h;
}

const shortDate = (secs) => (secs ? new Date(secs * 1000).toLocaleDateString(undefined, { day: "numeric", month: "short", year: "2-digit" }) : "");

// A speaker on the game whose music is playing; a click shows it in the Music Player.
const SPEAKER_ICON = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M4 9h4l5-4v14l-5-4H4z" fill="currentColor"/><path d="M16 9a4 4 0 0 1 0 6M18.5 6.5a7.5 7.5 0 0 1 0 11" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"/></svg>';
function playingPath() {
  const it = player.current && player.current();
  return it ? it.hive : null;
}
function isPlayingGame(g) {
  const p = playingPath();
  return !!p && (p === g.path || (g.discs || []).includes(p));
}
function nowPlayingMark(g) {
  const b = el("button", "icon now-mark");
  b.innerHTML = SPEAKER_ICON;
  b.title = "Playing now: show it in the Music Player";
  b.setAttribute("aria-label", b.title);
  b.tabIndex = -1;
  b.addEventListener("click", (e) => { e.stopPropagation(); showView("player"); openHiveInPlayer(playingPath()); });
  return b;
}

// ---------- dragging out ----------

// A game dragged out of the Library is a real file drop: onto a card in Finder, say.
// Several chosen games go together; a multi-disc game takes its hidden disc folder.
let dragPicture = null;
function dragImage() {
  if (dragPicture) return dragPicture;
  const c = document.createElement("canvas");
  c.width = c.height = 64;
  const x = c.getContext("2d");
  x.fillStyle = "#f6b40f"; x.beginPath(); x.roundRect(4, 4, 56, 56, 12); x.fill();
  x.fillStyle = "#2b1d0e"; x.font = "bold 15px -apple-system, sans-serif"; x.textAlign = "center"; x.fillText(".hive", 32, 38);
  return (dragPicture = c.toDataURL("image/png"));
}
function dragFiles(g) {
  const games = libSel.has(g.path) && libSel.size > 1 ? (library.entries || []).filter((e) => libSel.has(e.path)) : [g];
  const files = [];
  for (const e of games) {
    files.push(e.path);
    if (e.discs && e.discs.length) {
      const folder = e.discs[0].replace(/[\\/][^\\/]*$/, "");
      if (!files.includes(folder)) files.push(folder);
    }
  }
  return files;
}
function dragOut(li, g) {
  li.draggable = true;
  li.addEventListener("dragstart", (e) => {
    e.preventDefault();
    const onEvent = new T.core.Channel();
    invoke("plugin:drag|start_drag", { item: dragFiles(g), image: dragImage(), onEvent }).catch(() => {});
  });
}

// The Show menu's collections.
const COLLECTIONS = {
  all: () => true,
  recent: (e) => Date.now() / 1000 - (e.modified || 0) < 7 * 86400,
  multi: (e) => e.discs && e.discs.length > 1,
  damaged: (e) => { const c = checkState(e); return !!c && !c.ok; },
  unchecked: (e) => !checkState(e),
  noart: (e) => settings.boxArt && artFiles.has(artKey(e.system, e.title)) && !artFiles.get(artKey(e.system, e.title)),
};
function shownEntries() {
  const q = $("library-filter").value.trim().toLowerCase();
  const show = COLLECTIONS[settings.libraryShow] || COLLECTIONS.all;
  return libraryOrder().filter((e) => show(e) && (!q || e.title.toLowerCase().includes(q) || (SYSTEMS[e.system] || "").toLowerCase().includes(q)));
}
$("library-show").value = settings.libraryShow || "all";
$("library-show").addEventListener("change", (e) => { saveSetting("libraryShow", e.target.value); renderLibrary(); });
function showCollection(id) { saveSetting("libraryShow", id); $("library-show").value = id; renderLibrary(); }

// ---------- library health ----------

// Library › ⋯ › Library health: space saved by system, damaged and unchecked files,
// games without box art, and unfinished files left in the library folders.
async function healthDialog() {
  const entries = library.entries || [];
  const leftovers = await invoke("find_leftovers", { dirs: settings.libraryFolders }).catch(() => []);
  openModal((m) => {
    m.classList.add("wide-modal");
    m.append(el("h2", null, "Library health"));
    const by = new Map();
    for (const e of entries) {
      const s = by.get(e.system) || { n: 0, bytes: 0, original: 0 };
      s.n++; s.bytes += e.bytes; s.original += e.originalBytes || e.bytes;
      by.set(e.system, s);
    }
    const t = el("div", "folder-table health-table");
    t.append(el("div", "ft-head", "System"), el("div", "ft-head", "Games"), el("div", "ft-head", "Size"), el("div", "ft-head", "Saved"));
    let all = { n: 0, bytes: 0, original: 0 };
    for (const [sys, s] of [...by].sort((a, b) => (SYSTEMS[a[0]] || a[0]).localeCompare(SYSTEMS[b[0]] || b[0]))) {
      const c = el("div"); c.append(valueChip(sys));
      t.append(c, el("div", null, String(s.n)), el("div", null, bytes(s.bytes)), el("div", null, s.original > s.bytes ? `${bytes(s.original - s.bytes)} (${saving(s.original, s.bytes)})` : "—"));
      all.n += s.n; all.bytes += s.bytes; all.original += s.original;
    }
    t.append(el("b", null, "All"), el("b", null, String(all.n)), el("b", null, bytes(all.bytes)), el("b", null, all.original > all.bytes ? `${bytes(all.original - all.bytes)} (${saving(all.original, all.bytes)})` : "—"));
    m.append(t);
    const list = el("div", "health-list");
    const line = (text, label, run, bad = false) => {
      const r = el("div", `health-line${bad ? " bad" : ""}`);
      r.append(el("span", null, text));
      if (label) { const b = el("button", "small", label); b.addEventListener("click", run); r.append(b); }
      list.append(r);
    };
    const damaged = entries.filter(COLLECTIONS.damaged), unchecked = entries.filter(COLLECTIONS.unchecked);
    line(damaged.length ? `✗ ${plural(damaged.length, "damaged file")}` : "✓ No damaged files found", damaged.length ? "Show them" : null, () => { closeModal(); showView("library"); showCollection("damaged"); }, damaged.length > 0);
    line(unchecked.length ? `${plural(unchecked.length, "file")} not checked yet` : "✓ Every file checked", unchecked.length ? "Check them" : null, () => { closeModal(); checkAll(unchecked); });
    if (settings.boxArt) {
      const known = entries.filter((e) => artFiles.has(artKey(e.system, e.title)));
      const none = known.filter((e) => !artFiles.get(artKey(e.system, e.title))).length;
      const unknown = entries.length - known.length;
      line(unknown ? `${plural(unknown, "game")} not looked up for box art yet${none ? `, ${none} without any` : ""}` : none ? `${plural(none, "game")} without box art` : "✓ Every game has box art",
        unknown || none ? "Get box art for every game" : null, () => { closeModal(); batchArt(); });
    }
    line(leftovers.length ? `${plural(leftovers.length, "unfinished file")} left by runs cut short` : "✓ No unfinished files", leftovers.length ? "Move to Trash" : null, async () => {
      try { const n = await invoke("trash_leftovers", { paths: leftovers }); closeModal(); toast(`Moved ${plural(n, "unfinished file")} to the Trash`); } catch (e) { toast(String(e), true); }
    });
    m.append(list);
    const row = el("div", "modal-actions");
    const close = el("button", "primary", "Close");
    close.addEventListener("click", closeModal);
    row.append(close);
    m.append(row);
  });
}

// Box art for every game in the library, a few at a time, with progress in the footer
// of the window as a toast.
async function batchArt() {
  if (!settings.boxArt) { toast("Box art is turned off in Settings."); return; }
  const todo = (library.entries || []).filter((e) => !artFiles.has(artKey(e.system, e.title)));
  if (!todo.length) { toast("Every game has been looked up already."); return; }
  let done = 0, found = 0, stop = false;
  const show = () => toast(`Getting box art: ${done} of ${todo.length}, ${found} found`, false, 0, { label: "Stop", run: () => { stop = true; } });
  show();
  let next = 0;
  const worker = async () => {
    while (!stop && next < todo.length) {
      const e = todo[next++];
      try { if (await artFile(e.system, e.title)) found++; } catch { /* none */ }
      done++;
      if (!stop) show();
    }
  };
  await Promise.all([worker(), worker(), worker()]);
  toast(`${stop ? "Stopped: " : ""}box art found for ${found} of ${done} games`, false, 6000);
  if (currentView === "library") renderLibrary();
}

// Library › ⋯ › Export a list: a CSV of the games shown.
async function exportList() {
  const rows = shownEntries();
  const path = await T.dialog.save({ title: "Export a list of the games", defaultPath: "Beehive library.csv", filters: [{ name: "CSV", extensions: ["csv"] }] });
  if (!path) return;
  const q = (v) => `"${String(v ?? "").replace(/"/g, '""')}"`;
  const lines = [["Title", "System", "File", "Size (bytes)", "Uncompressed (bytes)", "Tracks", "Music (minutes)", "Discs", "Folder"].map(q).join(",")];
  for (const e of rows) {
    const folder = e.path.replace(/[\\/][^\\/]*$/, "");
    lines.push([e.title, SYSTEMS[e.system] || e.system, baseName(e.path), e.bytes, e.originalBytes || e.bytes, e.tracks, Math.round((e.seconds || 0) / 60), (e.discs || []).length || 1, folder].map(q).join(","));
  }
  try { await invoke("write_text", { path, text: lines.join("\r\n") + "\r\n" }); toast(`Saved a list of ${plural(rows.length, "game")}`, false, 4000, { label: "Show in Finder", run: () => reveal(path) }); }
  catch (e) { toast(String(e), true); }
}

// Library › ⋯ › Check a card: reads every .hive and .chd on a card (or any folder).
async function checkCardDialog() {
  const root = await chooseFolder("Check the games on this card", settings.deviceRoot);
  if (!root) return;
  const files = await invoke("list_packs", { root }).catch(() => []);
  if (!files.length) { toast(`No .hive or .chd files in ${baseName(root) || root}.`); return; }
  let stop = false, done = 0;
  const bad = [];
  openModal((m) => {
    m.classList.add("wide-modal");
    m.append(el("h2", null, `Checking ${baseName(root) || root}`));
    const bar = el("div", "meter"); const fill = el("div", "meter-fill"); bar.append(fill);
    const status = el("p", "muted small", `0 of ${files.length}`);
    const out = el("ul", "small-list");
    m.append(bar, status, out);
    const row = el("div", "modal-actions");
    const b = el("button", null, "Stop");
    b.addEventListener("click", () => { if (done < files.length && !stop) stop = true; else closeModal(); });
    row.append(b); m.append(row);
    (async () => {
      let next = 0;
      const worker = async () => {
        while (!stop && next < files.length) {
          const f = files[next++];
          try { await invoke("check_hive", { path: f }); }
          catch (e) { bad.push(f); const li = el("li", "bad"); li.append(el("b", null, baseName(f)), `: ${e}`); out.append(li); }
          done++;
          fill.style.width = `${Math.round((done / files.length) * 100)}%`;
          status.textContent = `${done} of ${files.length} checked${bad.length ? ` · ${bad.length} damaged` : ""}`;
        }
      };
      await Promise.all([worker(), worker()]);
      status.textContent = `${stop ? "Stopped after" : "Checked"} ${plural(done, "file")}: ${bad.length ? `${plural(bad.length, "damaged file")} (listed above): copy them to the card again` : "all fine"}`;
      status.className = bad.length ? "bad small" : "muted small";
      b.textContent = "Close"; b.classList.add("primary");
    })();
  }, false);
}

// ---------- drawing ----------

function checkState(e) {
  const c = libChecks[e.path];
  return c && c.modified === e.modified ? c : null;
}

function renderLibrary() {
  // The folders: one button ("3 folders") that opens their list, instead of a row of them.
  const nf = settings.libraryFolders.length;
  const add = $("library-add");
  add.replaceChildren();
  add.insertAdjacentHTML("beforeend", FOLDER_ICON);
  add.append(nf ? ` ${plural(nf, "folder")}` : " Add folder…");
  add.title = nf ? `Your games are listed from: ${settings.libraryFolders.map(pathText).join(", ")}\nClick to add or remove folders` : "Add a folder of .hive and .chd files";
  add.classList.toggle("primary", !nf);
  $("library-folders").classList.add("hidden");
  $("library-sort").value = sortKey();
  $("library-sort").classList.toggle("hidden", settings.libraryView !== "grid");
  $("library-as-list").setAttribute("aria-pressed", String(settings.libraryView !== "grid"));
  $("library-as-grid").setAttribute("aria-pressed", String(settings.libraryView === "grid"));
  const list = $("library-list");
  const scroller = list.closest(".content");
  const keepTop = scroller ? scroller.scrollTop : 0;
  list.style.minHeight = `${list.offsetHeight}px`;
  list.replaceChildren();
  requestAnimationFrame(() => { list.style.minHeight = ""; });
  const entries = library.entries || [];
  const shown = shownEntries();
  const total = entries.reduce((s, e) => s + e.bytes, 0);
  const original = entries.reduce((s, e) => s + (e.originalBytes || e.bytes), 0);
  const bad = entries.filter((e) => { const c = checkState(e); return c && !c.ok; }).length;
  let sub = !settings.libraryFolders.length ? "Add the folders your .hive and .chd files are in."
    : `${plural(entries.length, "game")} · ${bytes(total)}`
      + (original > total ? ` · ${bytes(original - total)} saved (${saving(original, total)} than uncompressed)` : "");
  if (checkRun.running) sub += ` · checking ${Math.min(checkRun.done + 1, checkRun.total)} of ${checkRun.total}…`;
  else if (bad) sub += ` · ${plural(bad, "damaged file")}`;
  if (library.scanning) sub = library.entries && library.entries.length ? `${sub} · looking for changes…` : "Looking for .hive and .chd files…";
  $("library-sub").textContent = sub;
  $("library-rescan").disabled = library.scanning || !settings.libraryFolders.length;
  $("library-more").disabled = !entries.length;
  renderSelBar();

  if (!library.scanning && !settings.libraryFolders.length) {
    const empty = el("div", "empty-state");
    empty.append(el("p", null, "Your library lists every .hive in the folders you add, so you can play any of them with one click."));
    const b = el("button", "primary", "Add folder…");
    b.addEventListener("click", addLibraryFolder);
    empty.append(b);
    list.append(empty);
    renderLibDetails();
    return;
  }
  if (entries.length && !shown.length) {
    const none = el("div", "empty-state");
    none.append(el("p", null, "Nothing matches."));
    const clear = el("button", null, "Clear the search");
    clear.addEventListener("click", () => { $("library-filter").value = ""; save("libraryFilter", ""); renderLibrary(); });
    none.append(clear);
    list.append(none);
  }
  if (!library.scanning && !entries.length && settings.libraryFolders.length) {
    const none = el("div", "empty-state");
    none.append(el("p", null, "No .hive or .chd files in these folders yet."));
    const go = el("button", "primary", "Compress games");
    go.addEventListener("click", () => showView("compress"));
    none.append(go);
    list.append(none);
  }
  // One list in the chosen order; the System column sorts by system (then by name).
  const order = libraryOrder().filter((e) => shown.includes(e));
  const grid = settings.libraryView === "grid";
  if (order.length) {
    if (!grid) list.append(libHead());
    const ul = el("ul", grid ? "lib-grid" : "lib-list");
    for (const g of order) {
      ul.append(grid ? libCard(g) : libRow(g));
      if (!grid && libOpen.has(g.path)) ul.append(libTracks(g));
    }
    list.append(ul);
  }
  renderLibDetails();
  // Drawn again in place: the list keeps where it was scrolled to.
  if (scroller) scroller.scrollTop = keepTop;
}

// ---------- the details pane ----------

// Beside the list: the chosen game (box art, what's in it, its tracks), or what's chosen,
// or with nothing chosen the library as a whole.
function renderLibDetails() {
  const box = $("library-details");
  if (!box) return;
  box.replaceChildren();
  const entries = library.entries || [];
  const chosen = selectedEntries();
  if (chosen.length === 1) return gameDetails(box, chosen[0]);
  if (chosen.length > 1) {
    box.append(el("h2", null, `${plural(chosen.length, "game")} chosen`));
    box.append(detailLines([
      ["Size", bytes(chosen.reduce((s, e) => s + e.bytes, 0))],
      ["Music", duration(chosen.reduce((s, e) => s + (e.seconds || 0), 0))],
      ["Tracks", String(chosen.reduce((s, e) => s + (e.tracks || 0), 0))],
    ]));
    const ul = el("ul", "detail-names");
    for (const e of chosen.slice(0, 12)) { const li = el("li"); li.append(systemBadge(e.system), " ", e.title); ul.append(li); }
    if (chosen.length > 12) ul.append(el("li", "muted", `and ${chosen.length - 12} more`));
    box.append(ul);
    return;
  }
  box.append(el("h2", null, "Your library"));
  if (!entries.length) { box.append(el("p", "muted small", "Click a game to see it here.")); return; }
  const total = entries.reduce((s, e) => s + e.bytes, 0);
  const original = entries.reduce((s, e) => s + (e.originalBytes || e.bytes), 0);
  box.append(detailLines([
    ["Games", String(entries.length)],
    ["Size", bytes(total)],
    ...(original > total ? [["Saved", `${bytes(original - total)} (${saving(original, total)})`]] : []),
    ["Music", duration(entries.reduce((s, e) => s + (e.seconds || 0), 0))],
  ]));
  const per = el("div", "detail-systems");
  for (const sys of SYSTEM_ORDER) {
    const games = entries.filter((e) => e.system === sys);
    if (!games.length) continue;
    const row = el("button", "detail-system");
    row.title = `Show only the ${SYSTEMS[sys]} games`;
    row.append(systemBadge(sys), el("span", "num", plural(games.length, "game")), el("span", "num muted", bytes(games.reduce((s, e) => s + e.bytes, 0))));
    row.addEventListener("click", () => { $("library-filter").value = SYSTEMS[sys]; $("library-filter").dispatchEvent(new Event("input")); });
    per.append(row);
  }
  box.append(per);
  const bad = entries.filter((e) => checkRank(e) === 0).length, unchecked = entries.filter((e) => checkRank(e) === 1).length;
  if (bad || unchecked) box.append(el("p", `small ${bad ? "bad" : "muted"}`, [bad ? plural(bad, "damaged file") : "", unchecked ? `${unchecked} not checked yet` : ""].filter(Boolean).join(" · ")));
  box.append(el("p", "muted small", "Click a game to see it here."));
}

function detailLines(rows) {
  const dl = el("dl", "detail-lines");
  for (const [k, v] of rows) dl.append(el("dt", null, k), el("dd", null, v));
  return dl;
}

function gameDetails(box, g) {
  const art = el("div", `detail-art art sys-${g.system}`);
  const stand = el("div", "card-stand");
  stand.append(systemBadge(g.system), el("div", "card-stand-name", g.title));
  art.append(stand);
  lazyArt(art, g.system, g.title, g.path, embeddedArt(g));
  box.append(art);
  const h = el("h2", "detail-title");
  h.append(nowPlayingMark(g), el("span", null, g.title));
  if (isPlayingGame(g)) box.classList.add("now-playing"); else box.classList.remove("now-playing");
  box.append(h);
  const c = checkState(g);
  box.append(detailLines([
    ["System", SYSTEMS[g.system] || g.system],
    ...(g.discs && g.discs.length ? [["Discs", String(g.discs.length)]] : []),
    ["Size", bytes(g.bytes)],
    ...(g.originalBytes > g.bytes ? [["Saved", `${bytes(g.originalBytes - g.bytes)} (${saving(g.originalBytes, g.bytes)})`]] : []),
    ["Music", g.tracks ? `${plural(g.tracks, "track")} · ${duration(g.seconds)}` : "none"],
    ["Added", shortDate(g.modified)],
    ["Checked", c ? (c.ok ? "✓ Every file checks out" : `✗ ${c.message}`) : "Not yet"],
  ]));
  const acts = el("div", "row gap detail-actions");
  const playB = playButton("primary small");
  playB.disabled = !g.tracks;
  playB.addEventListener("click", () => playGame(g.path));
  const send = el("button", "small", "Send to Device…");
  send.disabled = !isHiveGame(g);
  send.addEventListener("click", () => sendDialog([g]));
  const more = iconButton("More", MORE_ICON, () => rowMenu(more, g));
  acts.append(playB, send, more);
  box.append(acts);
  box.append(pathChip(g.path));
  if (!g.tracks) return;
  const tracks = el("ol", "detail-tracks");
  box.append(el("h3", "section-title", "Tracks"), tracks);
  const fill = (infos) => {
    const items = infos.flatMap((info) => info.tracks.map((t) => trackItem(info, t)));
    items.forEach((it, i) => {
      const row = el("li", "lib-track");
      row.tabIndex = 0;
      row.dataset.hive = it.hive;
      row.dataset.number = String(it.number);
      if (sameTrack(player.current(), it)) row.classList.add("playing");
      row.title = "Play from this track (right-click: add to a playlist)";
      row.append(el("span", "num muted", String(i + 1)), el("span", "lib-track-name", trackName(it)), el("span", "num muted", duration(it.seconds)));
      const go = () => { play(items, i, { kind: "hive", path: it.hive }); markPlayingTracks(it); };
      row.addEventListener("click", go);
      row.addEventListener("keydown", (e) => { if (e.key === "Enter") go(); });
      row.addEventListener("contextmenu", (e) => { e.preventDefault(); playlistMenu(row, [it]); });
      tracks.append(row);
    });
  };
  const files = g.discs && g.discs.length ? g.discs : [g.path];
  const have = files.map((f) => lib.hives.get(f));
  if (have.every(Boolean)) fill(have);
  else {
    tracks.append(el("li", "muted small", "Opening…"));
    Promise.all(files.map((f) => hiveInfo(f))).then((infos) => {
      if (!tracks.isConnected) return;
      tracks.replaceChildren();
      if (infos.every(Boolean)) fill(infos);
    });
  }
}

// ---------- choosing games ----------
// A click chooses a game (like Finder), ⌘-click adds or removes one, Shift-click takes
// everything from the last one clicked, ⌘A takes every game shown, Esc or a click on
// empty space lets go. The art box on the left opens a game in the Player.
const libSel = new Set();
let libAnchor = null;

function selectedEntries() {
  return libraryOrder().filter((e) => libSel.has(e.path));
}

function clearSelection() {
  if (!libSel.size) return;
  libSel.clear();
  libAnchor = null;
  showChosen();
}

function pickRow(g, e) {
  const shown = shownEntries();
  if (e.shiftKey && libAnchor && shown.some((x) => x.path === libAnchor)) {
    const order = libraryOrder().filter((x) => shown.includes(x));
    let a = order.findIndex((x) => x.path === libAnchor);
    let b = order.findIndex((x) => x.path === g.path);
    if (a > b) [a, b] = [b, a];
    if (!(e.metaKey || e.ctrlKey)) libSel.clear();
    for (const x of order.slice(a, b + 1)) libSel.add(x.path);
  } else if (e.metaKey || e.ctrlKey) {
    if (libSel.has(g.path)) libSel.delete(g.path);
    else libSel.add(g.path);
    libAnchor = g.path;
  } else if (libSel.size === 1 && libSel.has(g.path)) {
    // A click on the one chosen game lets it go.
    libSel.clear();
    libAnchor = null;
  } else {
    libSel.clear();
    libSel.add(g.path);
    libAnchor = g.path;
  }
  showChosen();
  // Keep the keyboard where the click was, without moving the list.
  const row = [...document.querySelectorAll("#library-list [data-path]")].find((r) => r.dataset.path === g.path);
  if (row) row.focus({ preventScroll: true });
}

// After the choice changes: the rows' marks, the bar and the pane change; the list
// itself isn't drawn again, so nothing on screen moves.
function showChosen() {
  for (const r of document.querySelectorAll("#library-list [data-path]")) {
    const on = libSel.has(r.dataset.path);
    r.classList.toggle("selected", on);
    r.setAttribute("aria-selected", String(on));
  }
  renderSelBar();
  renderLibDetails();
  markChooseAll();
}

// The heading's choose-all button follows the choice.
function markChooseAll() {
  const ca = document.querySelector("#library-list .choose-all");
  if (!ca) return;
  const shown = shownEntries();
  const n = shown.filter((e) => libSel.has(e.path)).length;
  const all = !!shown.length && n === shown.length;
  ca.textContent = all ? "✓" : n ? "–" : "";
  ca.classList.toggle("on", !!n);
  ca.title = all ? "Let go of every game (Esc)" : `Choose all ${plural(shown.length, "shown game")} (⌘A)`;
  ca.setAttribute("aria-label", ca.title);
  ca.setAttribute("aria-pressed", all ? "true" : n ? "mixed" : "false");
}

function renderSelBar() {
  // Games that went away (a rescan, the Trash) drop out of the choice.
  const have = new Set((library.entries || []).map((e) => e.path));
  for (const p of [...libSel]) if (!have.has(p)) libSel.delete(p);
  const list = selectedEntries();
  $("library-selbar").classList.toggle("hidden", !list.length);
  if (currentView === "library") document.body.classList.toggle("has-selbar", !!list.length);
  if (!list.length) return;
  $("library-selcount").textContent = list.length === 1 ? `${list[0].title} · ${bytes(list[0].bytes)}`
    : `${plural(list.length, "game")} chosen · ${bytes(list.reduce((s, e) => s + e.bytes, 0))}`;
  $("library-selhint").textContent = list.length === 1 ? "⌘-click or Shift-click to choose more" : "⌘-click to add or remove one";
  $("sel-check").disabled = checkRun.running;
}

async function trashChosen(list) {
  const what = list.length === 1 ? `“${baseName(list[0].path)}”` : `these ${list.length} games (${bytes(list.reduce((s, e) => s + e.bytes, 0))})`;
  const ok = await T.dialog.ask(`Move ${what} to the Trash?`, { title: "Move to Trash", kind: "warning", okLabel: "Move to Trash" });
  if (!ok) return;
  try {
    await invoke("trash_hives", { paths: list.map((e) => e.path) });
    const gone = new Set(list.map((e) => e.path));
    library.entries = library.entries.filter((x) => !gone.has(x.path));
    save("libraryEntries", library.entries);
    for (const p of gone) libSel.delete(p);
    renderLibrary();
    toast(list.length === 1 ? `Moved ${baseName(list[0].path)} to the Trash` : `Moved ${plural(list.length, "game")} to the Trash`, false, 3000);
  } catch (err) { toast(String(err), true, 8000); }
}

// Games whose music tracks are shown under their row (list view).
// Kept between runs, like the Library's place in the list.
const libOpen = new Set(saved("libraryOpen", []));

// Opens a game's .hive or .chd for its track list, once; null (with a message) if it can't.
async function hiveInfo(path) {
  if (lib.hives.has(path)) return lib.hives.get(path);
  try {
    const info = await invoke("open_hive", { path });
    lib.hives.set(path, info);
    return info;
  } catch (e) {
    toast(`Can't open ${baseName(path)}: ${e}`, true, 8000);
    return null;
  }
}

async function toggleTracks(g) {
  if (libOpen.has(g.path)) libOpen.delete(g.path);
  else {
    if (!(await hiveInfo(g.path))) return;
    libOpen.add(g.path);
  }
  save("libraryOpen", [...libOpen]);
  renderLibrary();
}

// The music tracks of an expanded game: click a track to play the game from there.
function libTracks(g) {
  const li = el("li", "lib-tracks");
  const info = lib.hives.get(g.path);
  if (!info || !info.tracks.length) { li.append(el("div", "muted small", info ? "No music tracks." : "Opening…")); return li; }
  const items = info.tracks.map((t) => trackItem(info, t));
  const ol = el("ol", "lib-track-list");
  items.forEach((it, i) => {
    const row = el("li", "lib-track");
    row.tabIndex = 0;
    row.title = "Play from this track (right-click: add to a playlist)";
    row.dataset.hive = it.hive;
    row.dataset.number = String(it.number);
    if (sameTrack(player.current(), it)) row.classList.add("playing");
    row.append(el("span", "num muted", String(it.number)), el("span", "lib-track-name", trackName(it)), el("span", "num muted", duration(it.seconds)));
    const go = () => { play(items, i, { kind: "hive", path: info.path }); markPlayingTracks(it); };
    row.addEventListener("click", go);
    row.addEventListener("keydown", (e) => { if (e.key === "Enter") go(); });
    row.addEventListener("contextmenu", (e) => { e.preventDefault(); playlistMenu(row, [it]); });
    ol.append(row);
  });
  li.append(ol);
  return li;
}

// Highlights the track playing (or about to) in the Library's open games, at once: the
// rest of the page needn't be drawn again for it.
function markPlayingTracks(it = player.current()) {
  for (const r of document.querySelectorAll("#library-list [data-path]")) {
    const g = (library.entries || []).find((e) => e.path === r.dataset.path);
    r.classList.toggle("now-playing", !!g && !!it && (it.hive === g.path || (g.discs || []).includes(it.hive)));
  }
  for (const r of document.querySelectorAll("#library-list .lib-track, #library-details .lib-track")) {
    r.classList.toggle("playing", !!it && r.dataset.hive === it.hive && r.dataset.number === String(it.number));
  }
}

// Opens a game in the Player and plays its music from the first track.
async function playGame(path) {
  // A multi-disc game: the music of every disc, one after another.
  if (/\.m3u$/i.test(path)) {
    const discs = await playlistDiscs(path);
    await openHiveInPlayer(path);
    const items = discs.flatMap((d) => { const info = lib.hives.get(d); return info ? info.tracks.map((t) => trackItem(info, t)) : []; });
    if (items.length) play(items, firstTrack(items), { kind: "hive", path: discs[0] });
    return;
  }
  await openHiveInPlayer(path);
  const info = lib.hives.get(path);
  if (!info || !info.tracks.length) return;
  const items = info.tracks.map((t) => trackItem(info, t));
  play(items, firstTrack(items), { kind: "hive", path });
}

async function addGameToPlaylist(anchor, g) { return addGamesToPlaylist(anchor, [g]); }

// Every track of these games, in the Library's order (a multi-disc game: every disc's),
// to a playlist chosen from the menu. A game that can't be opened is left out.
async function addGamesToPlaylist(anchor, games) {
  const items = [];
  const left = [];
  for (const g of games) {
    let ok = true;
    for (const f of g.discs && g.discs.length ? g.discs : [g.path]) {
      const info = await hiveInfo(f);
      if (!info) { ok = false; break; }
      items.push(...info.tracks.map((t) => trackItem(info, t)));
    }
    if (!ok) left.push(g.title);
  }
  if (!items.length) { toast(games.length === 1 ? `${games[0].title} has no music tracks.` : "These games have no music tracks.", false, 3000); return; }
  if (left.length) toast(`Left out ${left.length === 1 ? left[0] : plural(left.length, "game")}: couldn't open it`, true, 6000);
  playlistMenu(anchor, items);
}

function libRow(g) {
  const li = el("li", `lib-row${libSel.has(g.path) ? " selected" : ""}${isPlayingGame(g) ? " now-playing" : ""}`);
  li.dataset.path = g.path;
  li.setAttribute("aria-selected", String(libSel.has(g.path)));
  li.tabIndex = 0;
  li.title = g.path;
  const thumb = el("div", `lib-art art sys-${g.system}`);
  thumb.innerHTML = PLAY_ICON;
  thumb.title = "Play this game's music";
  thumb.setAttribute("role", "button");
  thumb.setAttribute("aria-label", `Play ${g.title}'s music in the Music Player`);
  lazyArt(thumb, g.system, g.title, g.path, embeddedArt(g));
  const name = el("div", "lib-name");
  const title = el("div", "game-name");
  title.append(nowPlayingMark(g), el("span", null, g.title));
  name.append(title, el("div", "game-sub", [discCount(g), g.path].filter(Boolean).join(" · ")));
  const cells = [name];
  const sc = el("div", "c-system"); sc.append(systemBadge(g.system)); cells.push(sc);
  cells.push(el("div", "num muted c-tracks", g.tracks ? String(g.tracks) : "—"));
  cells.push(el("div", "num muted c-music", g.tracks ? duration(g.seconds) : "—"));
  cells.push(el("div", "num c-size", bytes(g.bytes)));
  const sv = el("div", "num saving c-saved", g.originalBytes > g.bytes ? `${Math.round(savedFrac(g) * 100)}%` : "");
  sv.title = g.originalBytes > g.bytes ? `${bytes(g.originalBytes - g.bytes)} saved: ${saving(g.originalBytes, g.bytes)} than uncompressed` : "";
  cells.push(sv);
  cells.push(el("div", "num muted c-added", shortDate(g.modified)));
  const c = checkState(g);
  const check = el("div", `lib-check c-checked ${c ? (c.ok ? "ok" : "bad") : ""}`, c ? (c.ok ? "✓" : "✗") : "");
  check.title = c ? (c.ok ? "Every file checks out" : `Damaged: ${c.message}`) : "Not checked yet";
  cells.push(check);
  const more = iconButton("More", MORE_ICON, (e) => { if (e) e.stopPropagation(); rowMenu(more, g); });
  more.tabIndex = -1;
  const shown = libOpen.has(g.path);
  const expand = iconButton(shown ? "Hide the tracks" : "Show the tracks", CHEVRON, (e) => { if (e) e.stopPropagation(); toggleTracks(g); });
  expand.classList.add("lib-expand", "expander");
  if (shown) expand.classList.add("open");
  expand.setAttribute("aria-expanded", String(shown));
  expand.tabIndex = -1;
  expand.disabled = !g.tracks;
  li.append(expand, thumb, ...cells, more);
  const open = () => openHiveInPlayer(g.path);
  li.addEventListener("click", (e) => {
    if (e.target.closest("button")) return;
    if (e.target.closest(".lib-art") && !(e.metaKey || e.ctrlKey || e.shiftKey)) { playGame(g.path); return; }
    e.preventDefault();
    pickRow(g, e);
  });
  // Shift-click would otherwise select the page's text.
  li.addEventListener("mousedown", (e) => { if (e.shiftKey) e.preventDefault(); });
  li.addEventListener("keydown", (e) => {
    if (e.key === "Enter") open();
    else if (e.key === " ") { e.preventDefault(); pickRow(g, { metaKey: true }); }
    else if ((e.key === "ArrowRight") !== libOpen.has(g.path) && (e.key === "ArrowRight" || e.key === "ArrowLeft") && g.tracks) { e.preventDefault(); toggleTracks(g); }
    else if (e.key === "ArrowDown" && li.nextElementSibling) { e.preventDefault(); li.nextElementSibling.focus(); }
    else if (e.key === "ArrowUp" && li.previousElementSibling) { e.preventDefault(); li.previousElementSibling.focus(); }
  });
  dragOut(li, g);
  li.addEventListener("contextmenu", (e) => {
    e.preventDefault();
    // Right-click on one of several chosen games acts on all of them.
    if (libSel.has(g.path) && libSel.size > 1) chosenMenu(li);
    else rowMenu(li, g);
  });
  return li;
}

// A game in the grid: its box art (or a stand-in), name and size. A click chooses it;
// the play button on the art opens it.
function libCard(g) {
  const li = el("li", libSel.has(g.path) ? "lib-card selected" : "lib-card");
  li.dataset.path = g.path;
  li.setAttribute("aria-selected", String(libSel.has(g.path)));
  li.tabIndex = 0;
  li.title = g.path;
  const cover = el("div", `card-art art sys-${g.system}`);
  const stand = el("div", "card-stand");
  stand.append(systemBadge(g.system), el("div", "card-stand-name", g.title));
  cover.append(stand);
  lazyArt(cover, g.system, g.title, g.path, embeddedArt(g));
  const play = el("button", "card-play");
  play.innerHTML = PLAY_ICON;
  play.title = "Play this game's music";
  play.setAttribute("aria-label", `Play ${g.title}'s music in the Music Player`);
  play.tabIndex = -1;
  play.addEventListener("click", (e) => { e.stopPropagation(); playGame(g.path); });
  const more = iconButton("More", MORE_ICON, (e) => { if (e) e.stopPropagation(); rowMenu(more, g); });
  more.classList.add("card-more");
  more.tabIndex = -1;
  const c = checkState(g);
  if (c) {
    const mark = el("div", `card-check ${c.ok ? "ok" : "bad"}`, c.ok ? "✓" : "✗");
    mark.title = c.ok ? "Every file checks out" : `Damaged: ${c.message}`;
    cover.append(mark);
  }
  cover.append(play, more);
  if (isPlayingGame(g)) li.classList.add("now-playing");
  const name = el("div", "card-name");
  name.append(nowPlayingMark(g), el("span", null, g.title));
  const sub = el("div", "card-sub");
  sub.append(bytes(g.bytes));
  if (g.originalBytes > g.bytes) sub.append(" · ", el("span", "saving", saving(g.originalBytes, g.bytes)));
  li.append(cover, name, sub);
  li.addEventListener("click", (e) => {
    if (e.target.closest("button")) return;
    e.preventDefault();
    pickRow(g, e);
  });
  li.addEventListener("dblclick", (e) => { if (!e.target.closest("button")) openHiveInPlayer(g.path); });
  li.addEventListener("mousedown", (e) => { if (e.shiftKey) e.preventDefault(); });
  li.addEventListener("keydown", (e) => {
    if (e.key === "Enter") { openHiveInPlayer(g.path); return; }
    if (e.key === " ") { e.preventDefault(); pickRow(g, { metaKey: true }); return; }
    const cards = [...document.querySelectorAll("#library-list .lib-card")];
    const i = cards.indexOf(li);
    // Cards in the same row share a top edge: that's how many go across.
    const across = cards.filter((x) => x.offsetTop === cards[0].offsetTop).length || 1;
    const step = { ArrowRight: 1, ArrowLeft: -1, ArrowDown: across, ArrowUp: -across }[e.key];
    if (step && cards[i + step]) { e.preventDefault(); cards[i + step].focus(); }
  });
  dragOut(li, g);
  li.addEventListener("contextmenu", (e) => {
    e.preventDefault();
    if (libSel.has(g.path) && libSel.size > 1) chosenMenu(li);
    else rowMenu(li, g);
  });
  return li;
}

function chosenMenu(anchor) {
  const list = selectedEntries();
  showMenu(anchor, [
    { label: `Add ${plural(list.length, "game")} to playlist…`, action: () => addGamesToPlaylist(anchor, list) },
    { label: `Send ${plural(list.length, "game")} to Device…`, action: () => sendDialog(list) },
    { label: `Check ${plural(list.length, "file")}`, action: () => checkAll(list) },
    { label: "Move to Trash…", action: () => trashChosen(list) },
    { label: "Clear the choice", action: clearSelection },
  ]);
}

// A multi-disc game (.m3u): "2 discs". Its first disc stands in for it where one file is
// needed (Info, box art, Extract).
function discCount(g) { return g.discs && g.discs.length ? `${g.discs.length} discs` : ""; }
function fileOf(g) { return g.discs && g.discs.length ? g.discs[0] : g.path; }
function isHiveGame(g) { return /\.hive$/i.test(fileOf(g)); }

function rowMenu(anchor, g) {
  const f = fileOf(g);
  showMenu(anchor, [
    { label: "Play", action: () => playGame(g.path) },
    { label: "Open in the Music Player", action: () => openHiveInPlayer(g.path) },
    { label: g.discs && g.discs.length ? "Info (disc 1)…" : "Info…", action: () => infoDialog(f) },
    { label: "Add to playlist…", action: () => addGameToPlaylist(anchor, g) },
    { label: "Change box art…", action: () => changeArt(g.system, g.title, isHiveGame(g) ? f : null) },
    { label: g.discs && g.discs.length ? "Check these files" : "Check this file", action: () => checkAll([g]) },
    ...(isHiveGame(g) ? [{ label: g.discs && g.discs.length ? "Extract disc 1…" : "Extract…", action: async () => { const info = await hiveInfo(f); if (info) extractDialog(info); } }] : []),
    ...(isHiveGame(g) && g.system === "snes" && !(g.discs && g.discs.length) ? [{ label: "Compress again…", action: () => recompressDialog(g) }] : []),
    { label: "Send to Device…", disabled: !isHiveGame(g), action: () => sendDialog([g]) },
    { label: "Show in Finder", action: () => reveal(g.path) },
  ]);
}

// ---------- checking every file ----------

// Reads each .hive back completely (like opening it in the Player), two at a time.
async function checkAll(list) {
  if (checkRun.running) return;
  const todo = list || libraryOrder();
  Object.assign(checkRun, { running: true, stop: false, done: 0, total: todo.length });
  renderLibrary();
  let next = 0, bad = 0;
  const worker = async () => {
    while (!checkRun.stop && next < todo.length) {
      const e = todo[next++];
      try {
        await invoke("check_hive", { path: e.path });
        libChecks[e.path] = { modified: e.modified, ok: true };
        lib.checks.set(e.path, { status: "ok" });
      } catch (err) {
        bad++;
        libChecks[e.path] = { modified: e.modified, ok: false, message: String(err) };
        lib.checks.set(e.path, { status: "bad", message: String(err) });
      }
      checkRun.done++;
      save("libraryChecks", libChecks);
      if (currentView === "library") renderLibrary();
    }
  };
  await Promise.all([worker(), worker()]);
  const stopped = checkRun.stop;
  checkRun.running = false;
  renderLibrary();
  toast(stopped ? `Stopped after checking ${plural(checkRun.done, "file")}`
    : bad ? `${plural(bad, "file")} of ${todo.length} damaged: see the ✗ marks` : `All ${plural(todo.length, "file")} check out`, bad > 0, 6000);
}

// ---------- duplicates ----------

// Packs of the same game: the same system and the same title once a numbered copy's
// " (2)" is left out.
function duplicateGroups() {
  const key = (e) => `${e.system}:${e.title.replace(/\s*\(\d+\)$/, "").toLowerCase().replace(/[^\p{L}\p{N}]+/gu, " ").trim()}`;
  const groups = new Map();
  for (const e of library.entries || []) {
    const k = key(e);
    if (!groups.has(k)) groups.set(k, []);
    groups.get(k).push(e);
  }
  return [...groups.values()].filter((g) => g.length > 1).map((g) => g.sort((a, b) => b.modified - a.modified));
}

function duplicatesDialog() {
  const groups = duplicateGroups();
  openModal((m) => {
    m.classList.add("wide-modal");
    m.append(el("h2", null, "Duplicates"));
    if (!groups.length) {
      m.append(el("p", "muted", "No game is in the library twice."));
    } else {
      const extra = groups.reduce((s, g) => s + g.slice(1).reduce((t, e) => t + e.bytes, 0), 0);
      m.append(el("p", "muted", `${plural(groups.length, "game")} more than once. Keeping only the newest of each would free ${bytes(extra)}.`));
      const box = el("div", "summary-scroll");
      for (const g of groups) {
        const sec = el("div", "dup-group");
        sec.append(el("div", "game-name", `${g[0].title} · ${SYSTEMS[g[0].system] || ""}`));
        for (const [i, e] of g.entries()) {
          const row = el("div", "dup-row");
          const info = el("div", "lib-name");
          info.append(el("div", "game-sub", e.path), el("div", "muted small", `${bytes(e.bytes)} · ${e.codec || "no music"} · ${when(e.modified * 1000)}${i === 0 ? " · newest" : ""}`));
          const acts = el("div", "actions");
          acts.append(iconButton("Show in Finder", FOLDER_ICON, () => reveal(e.path)));
          const trash = el("button", "small", "Move to Trash");
          trash.addEventListener("click", async () => {
            const ok = await T.dialog.ask(`Move “${baseName(e.path)}” to the Trash?`, { title: "Move to Trash", kind: "warning", okLabel: "Move to Trash" });
            if (!ok) return;
            try {
              await invoke("trash_hives", { paths: [e.path] });
              library.entries = library.entries.filter((x) => x.path !== e.path);
              save("libraryEntries", library.entries);
              row.remove();
              renderLibrary();
              toast(`Moved ${baseName(e.path)} to the Trash`, false, 3000);
            } catch (err) { toast(String(err), true, 8000); }
          });
          acts.append(trash);
          row.append(info, acts);
          sec.append(row);
        }
        box.append(sec);
      }
      m.append(box);
    }
    const row = el("div", "modal-actions");
    const close = el("button", "primary", "Close");
    close.addEventListener("click", closeModal);
    row.append(close);
    m.append(row);
  });
}

// ---------- box art (libretro-thumbnails) ----------

// Chosen art by game: "system:title" → { name } (libretro's) | { file } | { none: true }.
const artChoice = saved("artChoice", {});
const artUrls = new Map(); // key → Promise of a blob URL or null
const artFiles = new Map(); // key → the picture on disk
const artKey = (system, title) => `${system}:${title}`;

// At most two pictures fetched at a time.
let artBusy = 0;
const artWaiting = [];
async function artSlot(fn) {
  if (artBusy >= 2) await new Promise((r) => artWaiting.push(r));
  artBusy++;
  try { return await fn(); } finally { artBusy--; if (artWaiting.length) artWaiting.shift()(); }
}

// The picture on disk for a game, or null (none found, none wanted, or offline).
async function artFile(system, title) {
  if (!settings.boxArt) return null;
  const key = artKey(system, title);
  if (artFiles.has(key)) return artFiles.get(key);
  const c = artChoice[key];
  let file = null;
  if (c && c.none) file = null;
  else if (c && c.file) file = c.file;
  else if (c && c.name) file = (await artSlot(() => invoke("art_picture", { system, name: c.name }))).file;
  else {
    const m = await artSlot(() => invoke("art_match", { system, title }));
    artChoice[key] = m ? { name: m.name, auto: true } : { none: true, auto: true };
    save("artChoice", artChoice);
    file = m ? m.file : null;
  }
  artFiles.set(key, file);
  return file;
}

// A picture file as a Blob. Raw bytes come as an ArrayBuffer, or as a list of numbers if
// the webview had to fall back to its slower message channel.
async function pictureBlob(file) {
  const data = await invoke("art_bytes", { path: file });
  const bytes = data instanceof ArrayBuffer ? new Uint8Array(data) : Uint8Array.from(data);
  const ext = file.split(".").pop().toLowerCase();
  const type = { jpg: "image/jpeg", jpeg: "image/jpeg", webp: "image/webp", gif: "image/gif" }[ext] || "image/png";
  return new Blob([bytes], { type });
}

function artUrl(system, title) {
  const key = artKey(system, title);
  if (!artUrls.has(key)) {
    artUrls.set(key, artFile(system, title).then(async (file) => {
      if (!file) return null;
      return URL.createObjectURL(await pictureBlob(file));
    }).catch(() => { artUrls.delete(key); return null; }));
  }
  return artUrls.get(key);
}

// Puts a game's art in `box` when it arrives (the system colour stays until then).
async function fillArt(box, system, title) {
  if (!settings.boxArt) return;
  const url = await artUrl(system, title);
  if (!url || !box.isConnected) return;
  box.style.backgroundImage = `url("${url}")`;
  box.classList.add("has-art");
}

// Library rows fetch art only when they scroll into view.
const artObserver = "IntersectionObserver" in window ? new IntersectionObserver((seen) => {
  for (const s of seen) {
    if (!s.isIntersecting) continue;
    artObserver.unobserve(s.target);
    const d = s.target.dataset;
    fillGameArt(s.target, d.system, d.title, d.path || null, d.embedded === "1");
  }
}, { rootMargin: "200px" }) : null;
// `path` and `embedded`: a .hive that holds its own box art shows that.
function lazyArt(box, system, title, path, embedded) {
  if (!settings.boxArt) return;
  box.dataset.system = system;
  box.dataset.title = title;
  if (path) box.dataset.path = path;
  box.dataset.embedded = embedded ? "1" : "";
  if (artObserver) artObserver.observe(box); else fillGameArt(box, system, title, path, embedded);
}
const embeddedArt = (g) => !!(g.pictures && g.pictures.includes("boxart"));

function forgetArt(key) {
  artUrls.delete(key);
  artFiles.delete(key);
}

// Choosing a game's art: libretro's best guesses or a search, a picture file, or none.
// With `hivePath` (a .hive), the choice is also stored in the file, with the title screen
// and screenshot of the same libretro name.
function changeArt(system, title, hivePath) {
  const key = artKey(system, title);
  let picked = null; // { name } | { file }
  openModal((m) => {
    m.classList.add("wide-modal");
    m.append(el("h2", null, `Box art for ${title}`));
    const body = el("div", "art-picker");
    const left = el("div", "art-choices");
    const search = el("input", "text-input");
    search.type = "search";
    search.placeholder = "Search libretro's box art";
    search.setAttribute("aria-label", "Search libretro's box art");
    const names = el("ul", "art-names");
    left.append(search, names);
    const preview = el("div", `art art-preview sys-${system}`);
    preview.textContent = SYSTEMS[system] || "";
    body.append(left, preview);
    m.append(body);
    const row = el("div", "modal-actions");
    const file = el("button", null, "Choose a picture…");
    const none = el("button", null, "No art");
    const cancel = el("button", null, "Cancel");
    const use = el("button", "primary", "Use this");
    use.disabled = true;
    const show = async (choice, button) => {
      picked = choice;
      use.disabled = true;
      names.querySelectorAll(".on").forEach((b) => b.classList.remove("on"));
      if (button) button.classList.add("on");
      preview.style.backgroundImage = "";
      preview.classList.remove("has-art");
      preview.title = "";
      try {
        const f = choice.file || (await invoke("art_picture", { system, name: choice.name })).file;
        if (picked !== choice) return;
        preview.style.backgroundImage = `url("${URL.createObjectURL(await pictureBlob(f))}")`;
        preview.classList.add("has-art");
        use.disabled = false;
      } catch (e) { toast(String(e), true, 6000); }
    };
    let timer = null;
    const list = async () => {
      names.replaceChildren(el("li", "muted small", "Looking…"));
      try {
        const found = await invoke("art_search", { system, title, query: search.value });
        names.replaceChildren();
        if (!found.length) names.append(el("li", "muted small", "Nothing found. Try fewer words."));
        for (const n of found) {
          const li = el("li");
          const b = el("button", "art-name", n);
          b.addEventListener("click", () => show({ name: n }, b));
          li.append(b);
          names.append(li);
        }
      } catch (e) {
        names.replaceChildren(el("li", "bad small", `Couldn't reach libretro-thumbnails: ${e}`));
      }
    };
    search.addEventListener("input", () => { clearTimeout(timer); timer = setTimeout(list, 250); });
    list().then(() => {
      // The name chosen before, if it's in the list, is marked as the one in use.
      const c = artChoice[key];
      if (!c || !c.name || picked) return;
      const b = [...names.querySelectorAll(".art-name")].find((x) => x.textContent === c.name);
      if (b) { b.classList.add("on"); b.scrollIntoView({ block: "nearest" }); }
    });
    // Start on the box art shown now (stored in the .hive, else the cached one), if any.
    (async () => {
      const url = (hivePath && await hivePictureUrl(hivePath, "boxart")) || (!(artChoice[key] && artChoice[key].none) && await artUrl(system, title));
      if (!url || picked || !preview.isConnected) return;
      preview.style.backgroundImage = `url("${url}")`;
      preview.classList.add("has-art");
      preview.textContent = "";
      preview.title = "The box art in use now";
    })();
    file.addEventListener("click", async () => {
      const path = await T.dialog.open({ title: "Choose box art", filters: [{ name: "Pictures", extensions: ["png", "jpg", "jpeg", "webp"] }] });
      if (path) show({ file: path });
    });
    const done = (choice) => {
      artChoice[key] = choice;
      save("artChoice", artChoice);
      forgetArt(key);
      closeModal();
      if (currentView === "library") renderLibrary(); else renderPlayerContent();
      if (!hivePath) return;
      if (choice.name) fetchPictures(hivePath, choice.name).then(() => infoDialog(hivePath));
      else if (choice.file) changePictures(hivePath, "Storing the picture", () => invoke("media_set_file", { path: hivePath, kind: "boxart", file: choice.file })).then(() => infoDialog(hivePath));
      else if (choice.none) removePictures(hivePath, ["boxart"]).then(() => infoDialog(hivePath));
    };
    none.addEventListener("click", () => done({ none: true }));
    cancel.addEventListener("click", closeModal);
    use.addEventListener("click", () => picked && done(picked));
    row.append(file, none, el("span", "grow"), cancel, use);
    m.append(row);
    setTimeout(() => search.focus(), 0);
  });
}

// ---------- sending to a device ----------

// Games go into <device folder>/<system folder> (Settings), e.g. roms/segacd on a
// Knulli or Batocera card, with box art and gamelist.xml entries if wanted.
// Library › Compress again: an SNES pack at another quality (smaller for a full card),
// in place of the old one or beside it.
function recompressDialog(g) {
  openModal((m) => {
    m.append(el("h2", null, `Compress ${g.title} again`));
    m.append(el("p", "muted", `It's ${bytes(g.bytes)} now. Its music is compressed again at the quality you choose; the game, its title and pictures stay as they are.`));
    const sel = el("select", "select");
    sel.setAttribute("aria-label", "Quality");
    for (const s of STEPS) sel.append(new Option(`${s.name}: ${s.desc}`, s.id));
    sel.value = "smallest";
    m.append(sel);
    const how = el("div", "radio-list");
    const mk = (val, text) => {
      const l = el("label", "check-line");
      const r = el("input"); r.type = "radio"; r.name = "recompress-how"; r.value = val; r.checked = val === "copy";
      l.append(r, ` ${text}`);
      how.append(l);
    };
    mk("copy", "Save it beside the old one, with the quality in its name");
    mk("replace", "Replace the old one (it goes to the Trash)");
    m.append(how);
    const status = el("p", "muted small");
    m.append(status);
    const row = el("div", "modal-actions");
    const cancel = el("button", null, "Cancel");
    cancel.addEventListener("click", closeModal);
    const go = el("button", "primary", "Compress");
    go.addEventListener("click", async () => {
      go.disabled = cancel.disabled = true;
      modalCloseable = false;
      status.textContent = "Compressing…";
      const replace = m.querySelector("input[name=recompress-how]:checked").value === "replace";
      try {
        const out = await invoke("recompress_hive", { path: g.path, preset: sel.value, replace });
        modalCloseable = true;
        closeModal();
        toast(`Compressed again: ${baseName(out)}`);
        if (typeof scanLibrary === "function") scanLibrary();
      } catch (e) {
        status.textContent = String(e);
        status.className = "bad small";
        go.disabled = cancel.disabled = false;
        modalCloseable = true;
      }
    });
    row.append(cancel, go);
    m.append(row);
  });
}

function sendDialog(games) {
  games = games.filter(isHiveGame); // a .chd isn't for the Beehive cores
  if (!games.length) { toast("Only .hive files can be sent to a device."); return; }
  let root = settings.deviceRoot;
  let withArt = settings.deviceArt;
  const ticked = new Set(games.map((g) => g.path));
  let preparing = false;
  openModal((m) => {
    m.classList.add("wide-modal");
    m.append(el("h2", null, games.length === 1 ? `Send ${games[0].title} to a device` : "Send to Device"));
    m.append(el("p", "muted", "Copies .hive files into each system's folder on your handheld or its SD card. Games already there are skipped. The copying goes on in the background: keep using Beehive meanwhile."));
    const where = el("div", "path-row");
    const pickRoot = async () => {
      const d = await chooseFolder("The device's roms folder", root);
      if (d) { root = d; saveSetting("deviceRoot", d); where.replaceChildren(pathChip(root, pickRoot)); where.append(find); refresh(); showCard(); }
    };
    where.append(pathChip(root, pickRoot));
    const find = el("button", "link small", "Find folders…");
    find.title = "Look at the folders on your handheld's card and propose the one for each system";
    find.addEventListener("click", () => { closeModal(); findDeviceFolders(() => sendDialog(games)); });
    where.append(find);
    m.append(el("div", "dest-label", "Device folder (its roms folder, or one system's folder)"), where);
    const folders = el("p", "muted small");
    folders.textContent = `Into each system's folder there, whatever its case or usual name (SNES, MD, SEGACD, PCECD…); if there's none: ${SYSTEM_ORDER.map((s) => `${SYSTEMS[s]} → ${settings.deviceFolders[s]}`).join(", ")} (change these in Settings).`;
    m.append(folders);
    // A card Beehive knows: say so, and use its own folders. A plugged-in known card is
    // chosen when the usual device folder isn't there.
    const cardLine = el("p", "muted small");
    m.append(cardLine);
    const showCard = async () => {
      const f = await foldersFor(root);
      cardLine.textContent = f.known ? `This is your ${f.known.name} card${f.known.os ? ` (${f.known.os})` : ""}: its own folders are used (${SYSTEM_ORDER.map((s) => f.folders[s]).join(", ")}).`
        : root ? "A card Beehive doesn't know yet: Find folders… remembers its folders." : "";
    };
    connectedRoot().then((r) => { if (r && r !== root) { root = r; where.replaceChildren(pathChip(root, pickRoot)); where.append(find); refresh(); } showCard(); });
    const artRow = el("label", "check-line");
    const art = el("input");
    art.type = "checkbox";
    art.checked = withArt;
    art.disabled = !settings.boxArt;
    art.addEventListener("change", () => { withArt = art.checked; saveSetting("deviceArt", withArt); });
    artRow.append(art, " Copy box art into images/ and add the games to gamelist.xml");
    m.append(artRow);

    // Several games: a line for each system, closed; its arrow shows its games.
    const groups = [];
    if (games.length > 1) {
      const head = el("div", "send-head");
      head.append(el("span", "dest-label", "Games"));
      const fresh = el("button", "link small", "Deselect the games already on the card");
      fresh.addEventListener("click", async () => {
        if (!root) return;
        const f = await foldersFor(root);
        const items = games.map((g) => ({ path: g.path, title: g.title, system: g.system, art: null }));
        const st = await invoke("device_compare", { items, root, folders: f.folders }).catch(() => null);
        if (!st) return;
        games.forEach((g, i) => { if (st[i] === "same") ticked.delete(g.path); });
        syncTicks();
        toast(`${st.filter((x) => x === "same").length} already there, ${st.filter((x) => x !== "same").length} to send`, false, 3000);
      });
      head.append(fresh);
      m.append(head);
      const box = el("div", "summary-scroll send-list");
      for (const sys of SYSTEM_ORDER) {
        const mine = games.filter((g) => g.system === sys);
        if (!mine.length) continue;
        const grp = el("div", "send-group");
        const line = el("div", "send-sys");
        const exp = el("button", "icon expander");
        exp.innerHTML = CHEVRON;
        exp.title = `Show the ${SYSTEMS[sys]} games`;
        exp.setAttribute("aria-expanded", "false");
        const all = el("input");
        all.type = "checkbox";
        all.setAttribute("aria-label", `Send every ${SYSTEMS[sys]} game`);
        const count = el("span", "muted small");
        const label = el("label", "send-sys-label");
        label.append(all, systemBadge(sys), count);
        line.append(exp, label);
        const list = el("div", "send-games hidden");
        for (const g of mine) {
          const l = el("label", "check-line");
          const t = el("input");
          t.type = "checkbox";
          t.dataset.path = g.path;
          t.addEventListener("change", () => { if (t.checked) ticked.add(g.path); else ticked.delete(g.path); syncTicks(); });
          l.append(t, ` ${g.title}`, el("span", "muted small", ` · ${bytes(g.bytes)}`));
          list.append(l);
        }
        const flip = () => {
          const open = list.classList.toggle("hidden") === false;
          exp.classList.toggle("open", open);
          exp.setAttribute("aria-expanded", String(open));
          exp.title = open ? `Hide the ${SYSTEMS[sys]} games` : `Show the ${SYSTEMS[sys]} games`;
        };
        exp.addEventListener("click", flip);
        line.addEventListener("click", (e) => { if (!e.target.closest("label, button")) flip(); });
        all.addEventListener("change", () => { for (const g of mine) { if (all.checked) ticked.add(g.path); else ticked.delete(g.path); } syncTicks(); });
        grp.append(line, list);
        box.append(grp);
        groups.push({ games: mine, all, count, list });
      }
      m.append(box);
    }
    // Every checkbox and each system's line as `ticked` says.
    const syncTicks = () => {
      for (const t of m.querySelectorAll(".send-games input[type=checkbox]")) t.checked = ticked.has(t.dataset.path);
      for (const g of groups) {
        const on = g.games.filter((x) => ticked.has(x.path));
        g.all.checked = on.length === g.games.length;
        g.all.indeterminate = on.length > 0 && on.length < g.games.length;
        g.count.textContent = `${on.length === g.games.length ? plural(g.games.length, "game") : `${on.length} of ${plural(g.games.length, "game")}`} · ${bytes(on.reduce((s, x) => s + x.bytes, 0))}`;
      }
      refresh();
    };
    const status = el("p", "muted small");
    m.append(status);
    const row = el("div", "modal-actions");
    const cancel = el("button", null, "Cancel");
    const go = el("button", "primary", "Send");
    const refresh = () => {
      const list = games.filter((g) => ticked.has(g.path));
      const size = list.reduce((s, g) => s + g.bytes, 0);
      go.disabled = preparing || sendJob.running || !root || !list.length;
      go.textContent = sendJob.running ? "Another send is going on" : list.length ? `Send ${plural(list.length, "game")} (${bytes(size)})` : "Send";
    };
    cancel.addEventListener("click", closeModal);
    go.addEventListener("click", async () => {
      preparing = true;
      refresh();
      const list = games.filter((g) => ticked.has(g.path));
      try {
        const items = list.map((g) => ({ path: g.path, title: g.title, system: g.system, art: null }));
        const f = (await foldersFor(root)).folders;
        // Games already on the device: asked about one by one (Skip first), unless
        // Settings says to always skip or always overwrite.
        const mode = settings.deviceExisting || "ask";
        let there = null;
        if (mode !== "skip") {
          there = await invoke("on_device", { items, root, folders: f });
          const many = there.filter(Boolean).length > 1;
          let all = mode === "overwrite" ? "overwrite" : null;
          for (let i = 0; i < items.length; i++) {
            if (!there[i]) continue;
            let a = all || await askOnDevice(status, items[i].title, many);
            if (a === "skipAll" || a === "overwriteAll") { all = a === "skipAll" ? "skip" : "overwrite"; a = all; }
            items[i].overwrite = a === "overwrite";
          }
        }
        // Room on the card for what isn't there yet.
        const byPath = new Map(list.map((g) => [g.path, g]));
        const need = items.filter((it, i) => !(there && there[i] && !it.overwrite)).reduce((s, it) => s + (byPath.get(it.path)?.bytes || 0), 0);
        try {
          const c = await invoke("run_checks", { needs: [{ path: root, bytes: need }] });
          if (c.short.length) sfx("warn");
          if (c.short.length && !await T.dialog.ask(`These games need about ${bytes(c.short[0].need)}, and only ${bytes(c.short[0].free)} is free on the card. Copying would stop when it fills up.`, { title: "Not enough room", kind: "warning", okLabel: "Send anyway", cancelLabel: "Cancel" })) {
            status.textContent = "Not sent: not enough room on the card";
            return;
          }
        } catch { /* no check: send */ }
        closeModal();
        startSend({ items, sizes: items.map((it) => byPath.get(it.path)?.bytes || 0), need, root, folders: f, withArt: withArt && settings.boxArt });
      } catch (e) {
        status.textContent = String(e);
        status.className = "bad small";
      } finally {
        preparing = false;
        if (document.body.contains(go)) refresh();
      }
    });
    row.append(cancel, go);
    m.append(row);
    syncTicks();
  });
}

// ---------- sending in the background ----------
// A send runs on after its window closes: the Library's status bar shows how far it's
// got, with the bees carrying hives to a handheld, and Stop. Only one at a time.
const sendJob = { running: false };
let sendScene = null;

function sendBarShown(on) {
  $("send-bar").classList.toggle("hidden", !on);
  document.body.classList.toggle("has-sendbar", on && currentView === "library");
}

function renderSendBar() {
  const j = sendJob;
  const text = $("send-text");
  const tab = $("tab-send");
  if (j.running) {
    const pct = j.need ? Math.min(100, (j.bytes / j.need) * 100) : (Math.max(0, j.index) / Math.max(1, j.total)) * 100;
    $("send-fill").style.width = `${pct.toFixed(1)}%`;
    tab.classList.toggle("hidden", currentView === "library");
    tab.style.setProperty("--p", pct.toFixed(0));
    tab.parentElement.title = `Files (⌘2) · sending ${Math.round(pct)}%`;
    if (j.stage === "art") text.textContent = `Finding box art${j.name ? ` for ${j.name}` : ""}…`;
    else {
      const secs = (Date.now() - j.copyStart) / 1000;
      const rate = secs > 3 && j.bytes ? j.bytes / secs : 0;
      const left = rate ? (j.need - j.bytes) / rate : 0;
      text.replaceChildren(el("b", null, j.name ? `Copying ${j.name}` : "Copying"),
        el("span", "muted", ` · ${Math.min(j.total, j.index + 1)} of ${j.total}${j.need ? ` · ${bytes(j.bytes)} of ${bytes(j.need)}` : ""}${left > 5 ? ` · about ${timeWords(left)} left` : ""}`));
    }
  } else {
    tab.classList.add("hidden");
    tab.parentElement.title = "Files (⌘2)";
  }
  renderFooterSend();
  document.body.classList.toggle("has-sendbar", !$("send-bar").classList.contains("hidden") && currentView === "library");
}
// The Compress page's copy bar: while games are sent to a card (Then send to, or any send),
// how far the copy has got and its time left, under the compressing bar.
function renderFooterSend() {
  const j = sendJob, box = $("footer-send");
  box.classList.toggle("hidden", !j.running);
  if (!j.running) return;
  const pct = j.need ? Math.min(100, (j.bytes / j.need) * 100) : 0;
  $("footer-send-fill").style.width = `${pct.toFixed(1)}%`;
  const secs = (Date.now() - j.copyStart) / 1000;
  const rate = secs > 3 && j.bytes ? j.bytes / secs : 0;
  const left = rate ? (j.need - j.bytes) / rate : 0;
  const card = (Object.values(settings.cards || {}).find((k) => k.root === j.job.root) || {}).name || baseName(j.job.root || "");
  $("footer-send-text").textContent = j.index < 0 ? `Sending to ${card}…`
    : `Sending to ${card}: ${Math.min(j.total, j.index + 1)} of ${j.total}${j.name ? ` · ${j.name}` : ""}${left > 5 ? ` · about ${timeWords(left)} left` : ""}`;
}

function timeWords(s) { return s < 90 ? `${Math.round(s / 10) * 10 || 10} seconds` : s < 5400 ? plural(Math.round(s / 60), "minute") : `${(s / 3600).toFixed(1)} hours`; }

function sendActions(...buttons) { $("send-actions").replaceChildren(...buttons); }
function barButton(text, run, cls) { const b = el("button", cls || null, text); b.addEventListener("click", run); return b; }
function closeSendBar() { sendBarShown(false); if (sendScene) sendScene.stop(); }

// Games to send after those being sent: Compress's "Then send to" adds each game as it is
// made, while the copy of the one before goes on. Each: { items, sizes, root, folders }.
const sendLater = [];

// Sends `job`'s games, or, if a send is going on, adds them to it: they go once it has
// copied the games it has, under the same bar.
function sendMore(job) {
  if (!sendJob.running) return startSend(job);
  sendLater.push({ items: job.items, sizes: job.sizes, root: job.root, folders: job.folders });
  sendJob.total += job.items.length;
  sendJob.need += job.need;
  renderSendBar();
  // More games to carry: the bees' count grows, without starting over
  sendScene.total = sendJob.total;
}

async function startSend(job) {
  if (sendJob.running) return;
  if (!sendScene) sendScene = new SendScene($("send-scene"));
  // Started by hand: the pickup (Then send to's sends start on their own, quietly)
  if (!job.auto) sfx("next");
  Object.assign(sendJob, { running: true, stage: job.withArt ? "art" : "copy", total: job.items.length, index: -1, name: "", bytes: 0, gameStart: 0,
    need: job.need, sizes: [...job.sizes], copyStart: Date.now(), job, base: 0, offset: 0 });
  setBusy("send", true);
  $("send-text").className = "";
  $("send-meter").classList.remove("hidden");
  sendActions(barButton("Stop", () => { sfx("pause"); invoke("cancel_send"); }));
  sendBarShown(true);
  sendScene.start(job.items.length);
  renderSendBar();
  let items = job.items.map((it) => ({ ...it }));
  if (job.withArt) {
    for (const it of items) {
      sendJob.name = it.title;
      renderSendBar();
      try { it.art = await artFile(it.system, it.title); } catch { it.art = null; }
    }
  }
  sendJob.stage = "copy";
  sendJob.copyStart = Date.now();
  const un1 = await T.event.listen("send-progress", ({ payload }) => {
    if (payload.name) {
      // The game before this one is on the card
      if (payload.done > 0) sfx("gameDone");
      sendJob.index = sendJob.offset + payload.done;
      sendJob.name = payload.name;
      sendJob.gameStart = sendJob.bytes;
      sendScene.game(sendJob.index);
    }
    renderSendBar();
  });
  const un2 = await T.event.listen("send-bytes", ({ payload }) => {
    // Each send_to_device counts from 0: the games of the sends before it come first
    sendJob.bytes = sendJob.base + payload;
    const size = sendJob.sizes[sendJob.index] || 0;
    if (size) sendScene.fraction((sendJob.bytes - sendJob.gameStart) / size);
    renderSendBar();
  });
  // What all the sends did, together; and the games not sent if the card went away
  const r = { copied: 0, alreadyThere: 0, bytes: 0, failed: [], stopped: false, cardRemoved: null, places: [] };
  let err = null, root = job.root, folders = job.folders;
  let rest = [], restSizes = [];
  try {
    for (;;) {
      let one = null;
      try { one = await invoke("send_to_device", { items, root, folders }); } catch (e) { err = String(e); }
      if (err || !one) break;
      r.copied += one.copied;
      r.alreadyThere += one.alreadyThere;
      r.bytes += one.bytes;
      r.failed.push(...one.failed);
      for (const p of one.places || []) if (!r.places.includes(p)) r.places.push(p);
      sendJob.base += one.bytes;
      sendJob.bytes = sendJob.base;
      sendJob.offset += items.length;
      // The last game of these is on the card
      if (!one.cardRemoved && !one.stopped && one.copied) sfx("gameDone");
      // Those on the card now, for Then send to's session: all but those that failed, unless
      // the send stopped short
      if (!one.cardRemoved && !one.stopped) {
        const failed = new Set(one.failed.map((x) => x.path));
        sessionSent(items.filter((it) => !failed.has(it.title)).map((it) => it.path));
      }
      if (one.cardRemoved) {
        rest = one.cardRemoved.map((i) => items[i]);
        restSizes = one.cardRemoved.map((i) => sendJob.sizes[sendJob.offset - items.length + i]);
        for (const b of sendLater.splice(0)) { rest.push(...b.items); restSizes.push(...b.sizes); }
        r.cardRemoved = true;
        break;
      }
      if (one.stopped) { r.stopped = true; break; }
      const next = sendLater.shift();
      if (!next) break;
      items = next.items.map((it) => ({ ...it }));
      sendJob.sizes.push(...next.sizes);
      ({ root, folders } = next);
    }
  } finally { un1(); un2(); }
  // Stopped or failed: games added meanwhile aren't sent either
  sendLater.splice(0);
  sendJob.running = false;
  setBusy("send", false);
  renderSendBar();
  $("send-fill").style.width = "100%";
  const text = $("send-text");
  if (err) {
    sendScene.stop("failed");
    sfx("warn");
    text.textContent = err || "The send failed";
    text.className = "bad";
    sendActions(barButton("Close", closeSendBar));
    return;
  }
  const parts = [];
  if (r.copied) parts.push(`Sent ${plural(r.copied, "game")} (${bytes(r.bytes)})`);
  if (r.alreadyThere) parts.push(`${r.alreadyThere} already there`);
  const where = (r.places || []).map((p) => baseName(p)).join(", ");
  if (r.cardRemoved) {
    // The card went away: wait for it, then offer to send the rest.
    sendScene.stop("removed");
    sfx("warn");
    text.className = "bad";
    text.textContent = `${parts.length ? `${parts.join(" · ")} · ` : ""}The card was removed, so ${plural(rest.length, "game")} weren't copied. Insert it again to continue.`;
    sendActions(barButton("Close", closeSendBar));
    const wait = setInterval(async () => {
      if ($("send-bar").classList.contains("hidden") || sendJob.running) { clearInterval(wait); return; }
      if (await invoke("dir_exists", { path: root }).catch(() => false)) {
        clearInterval(wait);
        text.className = "";
        text.textContent = `The card is back: ${plural(rest.length, "game")} still to send.`;
        sendActions(barButton("Close", closeSendBar), barButton("Send the rest", () => startSend({ ...job, root, folders, withArt: false, items: rest, sizes: restSizes, need: restSizes.reduce((a, b) => a + b, 0) }), "primary"));
      }
    }, 1500);
    return;
  }
  if (r.failed.length) {
    sendScene.stop("failed");
    sfx("warn");
    text.className = "bad";
    text.textContent = `${parts.length ? `${parts.join(" · ")} · ` : ""}${plural(r.failed.length, "game")} couldn't be copied`;
    sendActions(barButton("Details", () => sendFailures(r.failed)), barButton("Close", closeSendBar));
    return;
  }
  if (r.stopped) {
    sendScene.stop();
    text.textContent = `Stopped${parts.length ? `: ${parts.join(" · ")}` : ""}`;
    sendActions(barButton("Close", closeSendBar));
    return;
  }
  // All went well: the bees celebrate, then the bar goes.
  sendScene.done();
  text.textContent = (parts.join(" · ") || "Already on the device") + (where ? ` · in ${where}` : "");
  $("send-meter").classList.add("hidden");
  sendActions(barButton("Close", closeSendBar));
  if (currentView !== "library") toast(text.textContent, false, 5000);
  setTimeout(() => { if (!sendJob.running && !$("send-bar").classList.contains("hidden") && $("send-text").textContent === text.textContent) closeSendBar(); }, 9500);
}

function sendFailures(failed) {
  openModal((m) => {
    m.append(el("h2", null, "Couldn't be copied"));
    const ul = el("ul", "small-list");
    for (const f of failed) { const li = el("li"); li.append(el("b", null, f.path), el("div", "muted small", f.message)); ul.append(li); }
    m.append(ul);
    const row = el("div", "modal-actions");
    const close = el("button", "primary", "Close");
    close.addEventListener("click", closeModal);
    row.append(close);
    m.append(row);
  });
}

// ---------- wiring ----------

$("sel-send").addEventListener("click", () => sendDialog(selectedEntries()));
$("sel-check").addEventListener("click", () => checkAll(selectedEntries()));
$("sel-playlist").addEventListener("click", (e) => { e.stopPropagation(); addGamesToPlaylist($("sel-playlist"), selectedEntries()); });
$("sel-trash").addEventListener("click", () => trashChosen(selectedEntries()));
$("sel-clear").addEventListener("click", clearSelection);
// A click on empty space in the list lets go of the chosen games.
$("view-library").addEventListener("click", (e) => { if (!e.target.closest(".lib-row, .lib-card, .lib-tracks, .lib-head, .lib-details, .send-bar, button, a, input, select, label, .sel-bar, .chip, .menu, .modal")) clearSelection(); });
document.addEventListener("keydown", (e) => {
  if (currentView !== "library" || !$("modal-veil").classList.contains("hidden")) return;
  const t = e.target;
  if (t && (t.tagName === "TEXTAREA" || t.tagName === "SELECT" || (t.tagName === "INPUT" && !["checkbox", "range", "radio"].includes(t.type)))) return;
  if ((e.metaKey || e.ctrlKey) && !e.shiftKey && e.key.toLowerCase() === "a") {
    e.preventDefault();
    for (const x of shownEntries()) libSel.add(x.path);
    renderLibrary();
  } else if (e.key === "Escape" && libSel.size) {
    clearSelection();
  }
});
$("library-add").addEventListener("click", () => (settings.libraryFolders.length ? libraryFoldersDialog() : addLibraryFolder()));

// The Library's folders, to add to or take out of (the files stay where they are).
function libraryFoldersDialog() {
  openModal((m) => {
    m.append(el("h2", null, "Library folders"));
    m.append(el("p", "muted small", "Every .hive and .chd in these folders, and the folders inside them, shows in Files and the Music Player."));
    const ul = el("ul", "folder-list");
    const draw = () => {
      ul.replaceChildren();
      for (const f of settings.libraryFolders) {
        const li = el("li");
        const swap = async () => {
          const d = await chooseFolder("Use this folder instead", f);
          if (d) { saveSetting("libraryFolders", settings.libraryFolders.map((x) => (x === f ? d : x))); draw(); scanLibrary(); }
        };
        const remove = () => {
          const before = settings.libraryFolders.slice();
          saveSetting("libraryFolders", settings.libraryFolders.filter((x) => x !== f)); draw(); scanLibrary();
          toast(`The Library stopped looking in ${baseName(f)}`, false, 8000, { label: "Undo", run: () => { saveSetting("libraryFolders", before); draw(); scanLibrary(); } });
        };
        li.append(pathChip(f, swap, [{ label: "Stop looking here", action: remove }]), el("span", "muted small grow", pathText(f)), iconButton(`Stop looking in ${f}`, "×", remove));
        ul.append(li);
      }
    };
    draw();
    m.append(ul);
    const row = el("div", "modal-actions");
    const add = el("button", null, "Add folder…");
    add.addEventListener("click", async () => { await addLibraryFolder(); draw(); });
    const done = el("button", "primary", "Done");
    done.addEventListener("click", closeModal);
    row.append(add, el("span", "grow"), done);
    m.append(row);
  });
}
$("library-rescan").addEventListener("click", scanLibrary);
// The search is kept between runs, like the sort.
$("library-filter").value = saved("libraryFilter", "");
$("library-filter").addEventListener("input", () => { save("libraryFilter", $("library-filter").value); renderLibrary(); });
for (const [id, v] of [["library-as-list", "list"], ["library-as-grid", "grid"]]) {
  $(id).addEventListener("click", () => { if (settings.libraryView !== v) { saveSetting("libraryView", v); renderLibrary(); } });
}
$("library-sort").addEventListener("change", (e) => { saveSetting("librarySort", e.target.value); saveSetting("librarySortDir", 0); renderLibrary(); });
$("library-more").addEventListener("click", (e) => {
  e.stopPropagation();
  const shown = shownEntries();
  const filtered = !!$("library-filter").value.trim();
  showMenu($("library-more"), [
    checkRun.running
      ? { label: "Stop checking", action: () => { checkRun.stop = true; } }
      : { label: "Check every file", action: () => checkAll() },
    { label: "Find duplicates…", action: duplicatesDialog },
    { label: "Library health…", disabled: !(library.entries || []).length, action: healthDialog },
    { label: "Get box art for every game", disabled: !settings.boxArt || !(library.entries || []).length, action: batchArt },
    { label: "Export a list…", disabled: !shown.length, action: exportList },
    "-",
    { label: "Sync with a card…", action: syncDialog },
    { label: "Check a card…", action: checkCardDialog },
    { label: "Check a card's BIOS files…", action: biosDialog },
    { label: "Back up a card's saves…", action: backupSavesDialog },
    { label: "Put saves back on a card…", action: restoreSavesDialog },
    "-",
    { label: filtered ? `Send ${plural(shown.length, "shown game")} to Device…` : "Send to Device…", disabled: !shown.length, action: () => sendDialog(shown) },
    "-",
    { label: filtered ? "Choose the shown games  ⌘A" : "Choose every game  ⌘A", disabled: !shown.length, action: () => { for (const x of shown) libSel.add(x.path); renderLibrary(); } },
  ]);
});
viewHooks.library = () => {
  // Shown straight away; looked at again when it's been a while.
  renderLibrary();
  if (!library.scannedAt || Date.now() - library.scannedAt > 60_000) scanLibrary();
};

// Shows a game in the Library, chosen and scrolled to (from the Compress page's finished
// games). A file outside the library folders gets a word saying so.
async function showInLibrary(path) {
  showView("library");
  await scanLibrary(true);
  if (!library.entries.some((e) => e.path === path)) {
    toast(`${baseName(path)} isn't in a library folder.`, false, 6000, { label: "Add its folder", run: () => {
      saveSetting("libraryFolders", [...settings.libraryFolders, path.replace(/[\\/][^\\/]*$/, "")]);
      showInLibrary(path);
    } });
    return;
  }
  const e = library.entries.find((x) => x.path === path);
  if ($("library-filter").value) { $("library-filter").value = ""; save("libraryFilter", ""); }
  libSel.clear();
  libSel.add(path);
  libAnchor = path;
  renderLibrary();
  const row = [...document.querySelectorAll("#library-list [data-path]")].find((r) => r.dataset.path === path);
  if (row) { row.scrollIntoView({ block: "center" }); row.focus(); }
}

// Asks, inside the Send to Device window, what to do with a game already on the device.
// Resolves "skip", "overwrite", or (sending several) "skipAll" or "overwriteAll".
function askOnDevice(after, title, many) {
  return new Promise((resolve) => {
    const box = el("div", "inline-ask");
    const q = el("p");
    q.append(el("b", null, title), " is already on the device.");
    const row = el("div", "modal-actions");
    const btn = (label, answer, primary) => {
      const b = el("button", primary ? "primary" : null, label);
      b.addEventListener("click", () => { box.remove(); resolve(answer); });
      return b;
    };
    const skip = btn("Skip", "skip", true);
    if (many) row.append(btn("Overwrite all", "overwriteAll"), btn("Skip all", "skipAll"));
    row.append(el("span", "grow"), btn("Overwrite", "overwrite"), skip);
    box.append(q, row);
    after.after(box);
    skip.focus();
  });
}
