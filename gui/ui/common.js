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
  psx: "PlayStation", saturn: "Saturn", dreamcast: "Dreamcast",
};
// Systems that .hive files are made for (the library, devices).
const SYSTEM_ORDER = ["snes", "megadrive", "megacd", "pcecd"];
// Systems whose discs are only ever made into a .chd.
const CHD_SYSTEMS = ["psx", "saturn", "dreamcast"];

const saved = (key, fallback) => {
  try { const v = localStorage.getItem(`beehive.${key}`); return v === null ? fallback : JSON.parse(v); } catch { return fallback; }
};
const save = (key, value) => localStorage.setItem(`beehive.${key}`, JSON.stringify(value));

// Settings, kept between launches.
const settings = {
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
  librarySort: saved("librarySort", "system"),
  libraryView: saved("libraryView", "list"),
  boxArt: saved("boxArt", true),
  deviceRoot: saved("deviceRoot", null),
  deviceArt: saved("deviceArt", true),
  // The folder each system's games go into on a device (Knulli and Batocera names).
  deviceFolders: { snes: "snes", megadrive: "megadrive", megacd: "segacd", pcecd: "pcenginecd", ...saved("deviceFolders", {}) },
};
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

const FOLDER_ICON = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round"/></svg>';
const PLAY_ICON = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M8 5l12 7-12 7z" fill="currentColor"/></svg>';
const MORE_ICON = '<svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="5" cy="12" r="1.8" fill="currentColor"/><circle cx="12" cy="12" r="1.8" fill="currentColor"/><circle cx="19" cy="12" r="1.8" fill="currentColor"/></svg>';
const CHEVRON = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M9 6l6 6-6 6" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/></svg>';

function iconButton(label, glyph, onClick) {
  const b = el("button", "icon");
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
function toast(text, bad = false, ms = 5000, action = null) {
  const t = $("toast");
  t.textContent = text;
  toastAction = action;
  if (action) {
    const b = el("button", "toast-action", action.label);
    b.addEventListener("click", () => { t.classList.add("hidden"); toastAction = null; action.run(); });
    t.append(b);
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
function showMenu(anchor, items) {
  const m = $("menu");
  m.replaceChildren();
  for (const it of items) {
    if (it === "-") { m.append(el("div", "menu-sep")); continue; }
    const b = el("button", `menu-item${it.danger ? " danger" : ""}`, it.label);
    b.setAttribute("role", "menuitem");
    b.disabled = !!it.disabled;
    b.addEventListener("click", (e) => { e.stopPropagation(); hideMenu(); it.action(); });
    m.append(b);
  }
  m.classList.remove("hidden");
  const r = anchor.getBoundingClientRect();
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

function showView(view) {
  currentView = view;
  for (const v of VIEWS) {
    $(`view-${v}`).classList.toggle("hidden", v !== view);
    const tab = $(`tab-${v}`);
    tab.classList.toggle("on", v === view);
    tab.setAttribute("aria-selected", String(v === view));
  }
  hideMenu();
  if (viewHooks[view]) viewHooks[view]();
  // The Library's bar of chosen games only lifts the toasts while it shows.
  const bar = $("library-selbar");
  document.body.classList.toggle("has-selbar", view === "library" && !!bar && !bar.classList.contains("hidden"));
}
document.querySelectorAll(".tabs button").forEach((b) => b.addEventListener("click", () => showView(b.dataset.view)));
