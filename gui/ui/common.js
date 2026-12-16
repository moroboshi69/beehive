// Beehive desktop app: what every screen shares. The Rust side (src/main.rs) does the
// work; these scripts keep the queue, playlists and settings (in localStorage) and draw
// the window. Loaded first; compress.js, player.js, library.js, settings.js and main.js
// follow and use what's here.
"use strict";

const T = window.__TAURI__;
const invoke = T.core.invoke;
const $ = (id) => document.getElementById(id);

const SYSTEMS = {
  snes: "SNES", megadrive: "Mega Drive", megacd: "Sega CD", pcecd: "PC Engine CD",
  psx: "PlayStation", saturn: "Saturn", dreamcast: "Dreamcast", psp: "PSP",
};
// Systems that .hive files are made for (the library, devices).
const SYSTEM_ORDER = ["snes", "megadrive", "megacd", "pcecd", "saturn"];
// Systems whose discs are only ever made into a .chd.
const CHD_SYSTEMS = ["psx", "dreamcast", "psp"];

const saved = (key, fallback) => {
  try { const v = localStorage.getItem(`beehive.${key}`); return v === null ? fallback : JSON.parse(v); } catch { return fallback; }
};
const save = (key, value) => localStorage.setItem(`beehive.${key}`, JSON.stringify(value));

// Settings, kept between launches.
const settings = {
  sfx: saved("sfx", true),
  dest: saved("dest", null),
  destChosen: saved("destChosen", false),
  systemDest: saved("systemDest", {}), // system id → folder
  // Times a looping track plays its loop before fading out: -1 forever, 0 not at all.
  loopCount: saved("loopCount", saved("loopTwice", true) ? 2 : 0),
  shuffle: saved("shuffle", false),
  autoUpdate: saved("autoUpdate", true),
  volume: saved("volume", 0.8),
  repeat: saved("repeat", "off"), // off | all | one
  libraryFolders: saved("libraryFolders", []),
  parallel: saved("parallel", 2), // games compressed at once
  trashOriginals: saved("trashOriginals", false),
  // The list's order: a column ("name", "size"…) and which way (1 up, -1 down; 0: that
  // column's usual way). "system" sorts by system, then by name.
  librarySort: saved("librarySort", "name"),
  librarySortDir: saved("librarySortDir", 0),
  playerViews: saved("playerViews", {}), // per Player view: { as: grid|list|columns, sort, group, size }
  colWidths: saved("colWidths", {}), // the column browser's widths, by column
  colFolded: saved("colFolded", {}), // and which columns are folded up
  compactList: saved("compactList", false), // smaller rows in lists
  danceBee: saved("danceBee", true), // the logo dances to the music
  libraryView: saved("libraryView", "list"),
  boxArt: saved("boxArt", true),
  deviceRoot: saved("deviceRoot", null),
  deviceArt: saved("deviceArt", true),
  // The folder each system's games go into on a device (Knulli and Batocera names).
  deviceFolders: { snes: "snes", megadrive: "megadrive", megacd: "segacd", pcecd: "pcenginecd", saturn: "saturn", ...saved("deviceFolders", {}) },
  theme: saved("theme", "system"), // system | light | dark
  openOn: saved("openOn", "player"), // player | library | compress
  watchLibrary: saved("watchLibrary", true),
  existingFile: saved("existingFile", "ask"), // ask | skip | both
  notifyDone: saved("notifyDone", true),
  fadeSeconds: saved("fadeSeconds", 8),
  resumeOnStart: saved("resumeOnStart", true),
  afterGame: saved("afterGame", "stop"), // stop | next
  // Discs named "(Disc 1)", "(Disc 2)" with no .m3u are one game's discs, given a new .m3u.
  groupDiscs: saved("groupDiscs", true),
  watchFolder: saved("watchFolder", ""),
  libraryShow: saved("libraryShow", "all"),
  cards: saved("cards", {}),
  tourDone: saved("tourDone", false),
  watchSeen: saved("watchSeen", null),
  deviceExisting: saved("deviceExisting", "ask"), // ask | skip | overwrite
};
// Light, dark, or the Mac's own choice (style.css keys its colours off data-theme).
function applyTheme() { document.documentElement.dataset.theme = settings.theme; }
applyTheme();
function saveSetting(key, value) { settings[key] = value; save(key, value); }

// ---------- formatting ----------

function bytes(n) {
  const units = ["B", "KB", "MB", "GB", "TB"];
  let v = n, u = 0;
  while (v >= 1000 && u < units.length - 1) { v /= 1000; u++; }
  return u === 0 ? `${n} B` : `${v >= 100 ? v.toFixed(0) : v.toFixed(1)} ${units[u]}`;
}

function duration(seconds) {
  const s = Math.max(0, Math.floor(seconds)), h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60), r = s % 60;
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
function baseName(p) { return p.split(/[\\/]/).pop(); }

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

function sub(parts) { return el("div", "game-sub", parts.filter(Boolean).join(" · ")); }

const LIBRARY_ICON = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M4 4h4v16H4zM10 4h4v16h-4zM16.5 5l3.5-.9 3 15.5-3.5.9z" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round" transform="translate(-1 0)"/></svg>';
const FOLDER_ICON = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round"/></svg>';
const PLAY_ICON = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M8 5l12 7-12 7z" fill="currentColor"/></svg>';
const ADD_LIST_ICON = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M4 6h11M4 11h11M4 16h7M18 13v7M14.5 16.5h7" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"/></svg>';
const EXTRACT_ICON = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 4v11M7.5 10.5L12 15l4.5-4.5M5 19h14" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/></svg>';
const INFO_ICON = '<svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="12" cy="12" r="8.5" fill="none" stroke="currentColor" stroke-width="1.8"/><path d="M12 11v5.5" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"/><circle cx="12" cy="7.8" r="1.1" fill="currentColor"/></svg>';
const CLEAR_ICON = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M5 7h14M10 7V5h4v2M7 7l1 12h8l1-12" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/></svg>';
const RENAME_ICON = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M5 19l1-4 9.5-9.5 3 3L9 18z M13.5 7.5l3 3" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round"/></svg>';
const MORE_ICON = '<svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="5" cy="12" r="1.8" fill="currentColor"/><circle cx="12" cy="12" r="1.8" fill="currentColor"/><circle cx="19" cy="12" r="1.8" fill="currentColor"/></svg>';
const CHEVRON = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M9 6l6 6-6 6" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/></svg>';

// One set of drawn icons, so they all match (the old text characters map onto them).
const X_ICON = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M7 7l10 10M17 7L7 17" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"/></svg>';
const LOOP_ICON = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M17 3l3 3-3 3M20 6H9a5 5 0 0 0-5 5v1M7 21l-3-3 3-3M4 18h11a5 5 0 0 0 5-5v-1" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/></svg>';
const STOP_ICON = '<svg viewBox="0 0 24 24" aria-hidden="true"><rect x="6" y="6" width="12" height="12" rx="2" fill="currentColor"/></svg>';
const UP_ICON = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 19V5M6 11l6-6 6 6" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/></svg>';
const DOWN_ICON = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 5v14M6 13l6 6 6-6" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/></svg>';
const PREV_GAME_ICON = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M15 6l-6 6 6 6" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/></svg>';
const GLYPHS = { "×": X_ICON, "↻": LOOP_ICON, "↑": UP_ICON, "↓": DOWN_ICON, "‹": PREV_GAME_ICON, "›": CHEVRON, "▸": CHEVRON };
// A button: ▶ and a word ("Play"), the ▶ drawn.
function playButton(cls, text = "Play") {
  const b = el("button", `${cls || ""} with-icon`.trim());
  b.innerHTML = PLAY_ICON;
  b.append(text);
  return b;
}

function iconButton(label, glyph, onClick) {
  const b = el("button", "icon");
  if (GLYPHS[glyph]) glyph = GLYPHS[glyph];
  if (glyph.startsWith("<svg")) b.innerHTML = glyph; else b.textContent = glyph;
  b.title = label;
  b.setAttribute("aria-label", label);
  b.addEventListener("click", (e) => { e.stopPropagation(); onClick(e); });
  return b;
}

function systemBadge(system) {
  return el("span", `badge sys-${system}`, SYSTEMS[system] || system);
}

let toastTimer = null;
// `action`: { label, run } adds a button (e.g. Undo) that runs it and hides the toast.
let toastAction = null;
// A message at the bottom. Errors (`bad`) stay until closed, with Copy details, so they
// can't be missed and are easy to pass on.
// ---------- cards ----------

// Each handheld card Beehive has been told about (by its volume's UUID): its name, roms
// folder, each system's folder there and its system. Find folders fills it in, so the
// next time that card is used its own folders are used.
async function cardOf(path) {
  if (!path) return null;
  try { return await invoke("card_id", { path }); } catch { return null; }
}
async function rememberCard(root, folders, os) {
  const c = await cardOf(root);
  if (!c) return;
  saveSetting("cards", { ...(settings.cards || {}), [c.id]: { name: c.volume, root, folders, os: os || null, mount: c.mount } });
}
// The folders to use on the card `root` is on: its own, if it's a card Beehive knows.
async function foldersFor(root) {
  const c = await cardOf(root);
  const known = c && (settings.cards || {})[c.id];
  return { card: c, known, folders: known ? { ...settings.deviceFolders, ...known.folders } : settings.deviceFolders };
}
// A card to work on: the device folder from Settings if it's there, else a known card
// that's plugged in, else none.
async function connectedRoot() {
  if (settings.deviceRoot && await invoke("dir_exists", { path: settings.deviceRoot }).catch(() => false)) return settings.deviceRoot;
  for (const k of Object.values(settings.cards || {})) {
    if (k.root && await invoke("dir_exists", { path: k.root }).catch(() => false)) return k.root;
  }
  return settings.deviceRoot || "";
}

// ---------- closing while busy ----------

// What's under way that closing would cut short: "compress" and "send". Rust asks the
// window ("quit-requested") before closing or quitting while any is.
const busyWith = new Set();
let quitWhenDone = false;
let quitAsking = false;
function setBusy(kind, on) {
  if (on) busyWith.add(kind); else busyWith.delete(kind);
  invoke("set_busy", { on: busyWith.size > 0 }).catch(() => {});
  // "Close when done" or "Stop and close": quit once everything has finished (after the
  // queue is saved).
  if (!busyWith.size && quitWhenDone) setTimeout(() => invoke("quit_now"), 800);
}
async function askBeforeQuit() {
  if (quitAsking || !busyWith.size) { if (!busyWith.size) invoke("quit_now"); return; }
  quitAsking = true;
  const compressing = busyWith.has("compress"), sending = busyWith.has("send");
  const what = compressing && sending ? "compressing games and copying games to your device"
    : compressing ? "compressing games" : "copying games to your device";
  const detail = compressing && typeof runDetail === "function" ? `\n\n${runDetail()}` : "";
  const keep = compressing ? "Keep compressing" : "Keep copying";
  const later = "Close when done", now = "Stop and close";
  try {
    const r = await T.dialog.message(
      `Beehive is still ${what}.${detail}\n\n“${now}” stops now: the game being ${compressing ? "compressed" : "copied"} is not finished and its unfinished file is removed. Finished games are kept${compressing ? ", and games still waiting stay in the queue for next time" : ""}.`,
      // Return keeps going and Esc closes later, so neither key loses work.
      { title: "Close Beehive?", kind: "warning", buttons: { yes: keep, no: now, cancel: later } });
    if (r === later || r === "Cancel") {
      quitWhenDone = true;
      toast("Beehive will close when this finishes", false, 0, { label: "Don't close", run: () => { quitWhenDone = false; } });
    } else if (r === now || r === "No") {
      quitWhenDone = true;
      if (compressing) { state.cancelling = true; invoke("cancel_pack"); }
      if (sending) invoke("cancel_send");
      toast("Stopping, then closing…", false, 0);
    }
  } finally {
    quitAsking = false;
  }
}
T.event.listen("quit-requested", askBeforeQuit);

function toast(text, bad = false, ms = 5000, action = null) {
  const t = $("toast");
  t.replaceChildren(rich(text));
  toastAction = action;
  if (action) {
    const b = el("button", "toast-action", action.label);
    b.addEventListener("click", () => { t.classList.add("hidden"); toastAction = null; action.run(); });
    t.append(b);
  }
  if (bad) {
    ms = 0;
    const copy = el("button", "toast-action", "Copy details");
    copy.addEventListener("click", () => { copyText(`Beehive ${document.querySelector(".app-version")?.textContent || ""}: ${plainText(text)}`); copy.textContent = "Copied"; });
    const close = el("button", "toast-action toast-close");
    close.innerHTML = X_ICON;
    close.setAttribute("aria-label", "Close");
    close.title = "Close";
    close.setAttribute("aria-label", "Close");
    close.addEventListener("click", () => t.classList.add("hidden"));
    t.append(copy, close);
  }
  t.classList.toggle("bad", bad);
  t.classList.remove("hidden");
  clearTimeout(toastTimer);
  if (ms) toastTimer = setTimeout(() => t.classList.add("hidden"), ms);
}

// Puts text on the clipboard (the webview may refuse the Clipboard API; then the old way).
async function copyText(text) {
  try {
    await navigator.clipboard.writeText(text);
  } catch {
    const ta = el("textarea");
    ta.value = text;
    ta.style.position = "fixed";
    ta.style.opacity = "0";
    document.body.append(ta);
    ta.select();
    document.execCommand("copy");
    ta.remove();
  }
  toast("Copied", false, 1500);
}

async function reveal(path) {
  if (await invoke("file_exists", { path })) T.opener.revealItemInDir(path);
  else toast("That file isn't there any more: it was moved or deleted.", true);
}

// ---------- pop-up menu ----------

// Shows a menu under `anchor`: items are { label, action, disabled, danger } or "-".
let lastContext = null;
let menuPoint = null, menuFollow = null, lastPointer = null;
// A new click elsewhere forgets where the last menus were (so a button's menu opens
// under the button again); a click inside a menu keeps it, for the menu it may open.
document.addEventListener("pointerdown", (e) => {
  lastPointer = { x: e.clientX, y: e.clientY };
  lastContext = null;
  if (!(e.target.closest && e.target.closest("#menu"))) menuFollow = null;
}, true);
document.addEventListener("contextmenu", (e) => { lastContext = { x: e.clientX, y: e.clientY, at: Date.now() }; }, true);
// The web view's own right-click menu (Reload, which restarts the window and loses the
// queue) is turned off; text boxes and selected text keep theirs (Cut, Copy, Paste).
document.addEventListener("contextmenu", (e) => {
  if (e.defaultPrevented) return;
  const t = e.target;
  if (t.closest && t.closest("input, textarea, [contenteditable=true]")) return;
  const picked = window.getSelection && String(window.getSelection());
  if (picked && picked.trim()) return;
  e.preventDefault();
});
function showMenu(anchor, items) {
  const m = $("menu");
  m.replaceChildren();
  for (const it of items) {
    if (it === "-") { m.append(el("div", "menu-sep")); continue; }
    const b = el("button", `menu-item${it.danger ? " danger" : ""}`, it.label);
    b.setAttribute("role", "menuitem");
    b.disabled = !!it.disabled;
    // An item that opens another menu ("Add to playlist…") opens it in the same place.
    b.addEventListener("click", (e) => { e.stopPropagation(); menuFollow = { ...menuPoint, at: Date.now() }; hideMenu(); it.action(); });
    m.append(b);
  }
  m.classList.remove("hidden");
  // A right-click opens the menu where the pointer is; a menu opened from another
  // menu's item, where that one was; a button's menu, under the button. (An anchor
  // that's gone, redrawn meanwhile, has no place: the last right-click's is used.)
  const point = (p) => ({ left: p.x, right: p.x, top: p.y, bottom: p.y });
  const now = Date.now();
  let r;
  if (lastContext && now - lastContext.at < 1500) r = point(lastContext);
  else if (menuFollow && now - menuFollow.at < 8000) r = point(menuFollow);
  else {
    r = anchor && anchor.isConnected ? anchor.getBoundingClientRect() : null;
    if (!r || (!r.width && !r.height)) r = lastPointer ? point(lastPointer) : { left: 8, right: 8, top: 8, bottom: 8 };
  }
  lastContext = null;
  menuFollow = null;
  menuPoint = { x: r.left, y: r.bottom === r.top ? r.top : r.bottom };
  const w = m.offsetWidth, h = m.offsetHeight;
  let left = Math.min(r.left, window.innerWidth - w - 8);
  let top = r.bottom + 4;
  if (top + h > window.innerHeight - 8) top = Math.max(8, r.top - h - 4);
  m.style.left = `${Math.max(8, left)}px`;
  m.style.top = `${top}px`;
  const first = m.querySelector("button:not(:disabled)");
  if (first) first.focus();
}
function hideMenu() { $("menu").classList.add("hidden"); }
document.addEventListener("click", (e) => { if (!$("menu").contains(e.target)) hideMenu(); });
document.addEventListener("keydown", (e) => { if (e.key === "Escape") { hideMenu(); if (modalCloseable) closeModal(); } });

// ---------- modal sheet ----------

let modalCloseable = true;
function openModal(build, closeable = true) {
  const m = $("modal");
  m.replaceChildren();
  build(m);
  modalCloseable = closeable;
  $("modal-veil").classList.remove("hidden");
  const f = m.querySelector("button.primary, button");
  if (f) f.focus();
}
function closeModal() { $("modal-veil").classList.add("hidden"); $("modal").replaceChildren(); }
$("modal-veil").addEventListener("click", (e) => { if (e.target === $("modal-veil") && modalCloseable) closeModal(); });

// A text box in a modal, for names (the webview has no prompt()). Resolves to the text
// (maybe empty), or null if cancelled.
function askText(title, value, okLabel = "Save", note = "") {
  return new Promise((resolve) => {
    openModal((m) => {
      m.append(el("h2", null, title));
      if (note) m.append(el("p", "muted small", note));
      const input = el("input", "text-input");
      input.value = value || "";
      m.append(input);
      const row = el("div", "modal-actions");
      const cancel = el("button", null, "Cancel");
      const ok = el("button", "primary", okLabel);
      cancel.addEventListener("click", () => { closeModal(); resolve(null); });
      ok.addEventListener("click", () => { const v = input.value.trim(); closeModal(); resolve(v); });
      input.addEventListener("keydown", (e) => { if (e.key === "Enter") ok.click(); });
      row.append(cancel, ok);
      m.append(row);
      setTimeout(() => { input.focus(); input.select(); }, 0);
    });
  });
}

// ---------- screens ----------

const VIEWS = ["player", "library", "compress", "settings"];
let currentView = "player";
const viewHooks = {}; // view → function run when it's shown

// Each page keeps its place (how far it's scrolled) while another is shown.
const scrollMemory = {};
const scrollers = (v) => [...$(`view-${v}`).querySelectorAll(".content, .pane, #player-content")];
function showView(view) {
  if (currentView && currentView !== view && $(`view-${currentView}`)) scrollMemory[currentView] = scrollers(currentView).map((e) => e.scrollTop);
  currentView = view;
  for (const v of VIEWS) {
    $(`view-${v}`).classList.toggle("hidden", v !== view);
    const tab = $(`tab-${v}`);
    tab.classList.toggle("on", v === view);
    tab.setAttribute("aria-selected", String(v === view));
  }
  hideMenu();
  if (viewHooks[view]) viewHooks[view]();
  const back = scrollMemory[view];
  if (back) scrollers(view).forEach((e, i) => { if (back[i]) e.scrollTop = back[i]; });
  // The Library's bar of chosen games only lifts the toasts while it shows.
  const bar = $(`view-${view}`).querySelector(".sel-bar");
  document.body.classList.toggle("has-selbar", !!bar && !bar.classList.contains("hidden"));
  // The Library's send bar, and the Library tab's progress ring while it's elsewhere.
  if (typeof renderSendBar === "function") renderSendBar();
}
document.querySelectorAll(".tabs button").forEach((b) => b.addEventListener("click", () => showView(b.dataset.view)));

// ---------- ⓘ info icons ----------
// A small yellow ⓘ. Hovering shows the short description; a click opens the long one (a
// few points) in a small box where it was clicked, when it says more than the short one.
// In the page's HTML: <button class="info-i" data-short="…" data-long="point|point">.
function infoIcon(short, long) {
  const b = el("button", "info-i");
  b.dataset.short = short;
  if (long) b.dataset.long = [].concat(long).join("|");
  wireInfoIcon(b);
  return b;
}

function wireInfoIcon(b) {
  if (b.dataset.wired) return;
  b.dataset.wired = "1";
  b.type = "button";
  b.textContent = "i";
  const short = b.dataset.short || "";
  const points = (b.dataset.long || "").split("|").map((x) => x.trim()).filter(Boolean);
  b.title = plainText(short);
  b.setAttribute("aria-label", `About this: ${plainText(short)}`);
  const more = points.length && plainText(points.join(" ")).length > plainText(short).length;
  b.classList.toggle("no-more", !more);
  b.addEventListener("click", (e) => {
    e.preventDefault();
    e.stopPropagation();
    if (more) showInfoPop(e.clientX, e.clientY, points);
  });
}

function initInfoIcons(root = document) {
  root.querySelectorAll(".info-i").forEach(wireInfoIcon);
  // Text written with labels in the page's HTML (data-rich), drawn as such.
  root.querySelectorAll("[data-rich]").forEach((e) => { e.replaceChildren(rich(e.textContent)); e.removeAttribute("data-rich"); });
}

function showInfoPop(x, y, points) {
  hideInfoPop();
  const pop = el("div", "info-pop");
  pop.id = "info-pop";
  pop.setAttribute("role", "dialog");
  // One line each, no bullets. "**Name** text" shows Name in bold; "--" leaves a gap.
  for (const p of points) {
    if (p === "--") { pop.append(el("div", "info-pop-gap")); continue; }
    const row = el("p");
    row.append(rich(p));
    pop.append(row);
  }
  pop.addEventListener("click", (e) => e.stopPropagation());
  document.body.append(pop);
  const w = pop.offsetWidth, h = pop.offsetHeight;
  pop.style.left = `${Math.max(8, Math.min(x + 8, window.innerWidth - w - 8))}px`;
  pop.style.top = `${y + 12 + h > window.innerHeight - 8 ? Math.max(8, y - h - 12) : y + 12}px`;
}
function hideInfoPop() { const p = document.getElementById("info-pop"); if (p) p.remove(); }
document.addEventListener("click", hideInfoPop);
document.addEventListener("keydown", (e) => { if (e.key === "Escape") hideInfoPop(); });
window.addEventListener("resize", hideInfoPop);

// ---------- labels in text ----------
// Text with these marks becomes small labels, so what's mentioned looks like what it is:
//   **bold**        bold text
//   [[Send to Device]]  an action: a flat, button-like label (something to click)
//   {{⌘ O}}         keys: each, split by spaces, drawn as a key cap
//   ((.hive)) ((SNES)) ((High)) ((↻)) ((/path/to/folder)): a value chip — a file type, a
//                   system in its colour, a quality, the loop sign, or a folder (a click
//                   shows it in Finder, its full path on hover).
const RICH = /\*\*(.+?)\*\*|\[\[(.+?)\]\]|\{\{(.+?)\}\}|\(\((.+?)\)\)/g;

function plainText(text) {
  return String(text).replace(RICH, (_, b, a, k, v) => b || a || k || (v && /^[/~]/.test(v) ? v : v) || "");
}

function rich(text) {
  const f = document.createDocumentFragment();
  let at = 0;
  for (const m of String(text).matchAll(RICH)) {
    if (m.index > at) f.append(text.slice(at, m.index));
    const [, b, a, k, v] = m;
    if (b) f.append(el("b", null, b));
    else if (a) f.append(uiLabel(a));
    else if (k) f.append(keyCaps(k));
    else f.append(valueChip(v));
    at = m.index + m[0].length;
  }
  if (at < text.length) f.append(text.slice(at));
  return f;
}

function uiLabel(name) { return el("span", "ui-label", name); }

function keyCaps(keys) {
  const s = el("span", "keys");
  for (const k of keys.split(/\s+/).filter(Boolean)) s.append(el("kbd", null, k));
  return s;
}

function valueChip(v) {
  if (v === "↻") { const c = el("span", "vchip vchip-loop"); c.innerHTML = LOOP_ICON; return c; }
  if (/^\./.test(v)) return el("span", "vchip vchip-type", v);
  if (/^[/~]/.test(v)) return pathChip(v);
  const sys = Object.keys(SYSTEMS).find((k) => k === v || SYSTEMS[k] === v);
  if (sys) return el("span", `vchip badge sys-${sys}`, SYSTEMS[sys]);
  return el("span", "vchip vchip-value", v);
}

// A folder as a label: its name, the full path on hover. With `pick` (the app's usual
// way), a click chooses another folder and a right-click offers Show in Finder (and any
// `more` items); without, a click shows it in Finder. No folder yet: a [Choose…] label.
function pathChip(path, pick = null, more = []) {
  const b = el("button", "vchip vchip-path");
  b.type = "button";
  b.innerHTML = FOLDER_ICON;
  b.append(path ? baseName(path) || path : "Choose…");
  if (!path) b.classList.add("unset");
  b.title = path ? `${pathText(path)}\n${pick ? "Click to choose another folder; right-click for more" : "Click to show in Finder"}` : "Click to choose a folder";
  b.addEventListener("click", (e) => { e.stopPropagation(); if (pick) pick(); else if (path) reveal(path); });
  b.addEventListener("contextmenu", (e) => {
    e.preventDefault();
    e.stopPropagation();
    const items = [];
    if (pick) items.push({ label: path ? "Choose another folder…" : "Choose a folder…", action: pick });
    if (path) items.push({ label: "Show in Finder", action: () => reveal(path) });
    items.push(...more);
    showMenu(b, items);
  });
  return b;
}

// Asks for a folder; resolves its path, or null if cancelled.
async function chooseFolder(title, from) {
  const d = await T.dialog.open({ directory: true, title, defaultPath: from || undefined });
  return d || null;
}

// ---------- sounds ----------

// One of sfx.js's sounds, unless Sounds is off in Settings. WebKit lets audio start only
// in something the person did (a click, a key, a box ticked): the sounds' own audio is
// made, or woken, in the first such sound; one wanted while it can't start (a game done
// before anything was clicked) is left out, not saved up to play late.
let sfxCtx = null;
function sfx(name) {
  if (!settings.sfx) return;
  const now = !navigator.userActivation || navigator.userActivation.isActive;
  if (!sfxCtx) {
    if (!now) return;
    sfxCtx = new AudioContext();
  }
  if (sfxCtx.state !== "running") {
    if (!now) return;
    sfxCtx.resume();
  }
  Sfx.play(sfxCtx, sfxCtx.destination, name);
}
// A box or a choice: a tick, on its click. Not on "change": the queue's boxes redraw the
// list in their own click handler, and a box no longer on the page gets no "change". Caught
// on the way down, before any handler: a label's click and Space come as the box's.
document.addEventListener("click", (e) => { if (e.target.matches("input[type=checkbox], input[type=radio]")) sfx("tick"); }, true);
