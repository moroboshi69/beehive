// The Info panel of a .hive or .chd: its pictures (box art, title screen, screenshot),
// what's known about the game, every fact about the file and its contents, its music
// and the last check. A .hive keeps its pictures inside it, and they can be changed
// here; a .chd can't hold any, so it shows the box art fetched for its name.
"use strict";

const PICTURE_KINDS = [
  { id: "boxart", name: "Box art" },
  { id: "title_screen", name: "Title screen" },
  { id: "screenshot", name: "Screenshot" },
];

// Pictures inside a .hive, as blob URLs: "path#kind#version" → Promise of a URL or null.
const hivePics = new Map();
const picVersion = new Map(); // path → how many times its pictures changed this session

function pictureType(bytes) {
  if (bytes[0] === 0xff && bytes[1] === 0xd8) return "image/jpeg";
  if (bytes[0] === 0x47 && bytes[1] === 0x49) return "image/gif";
  if (bytes[0] === 0x52 && bytes[8] === 0x57) return "image/webp";
  return "image/png";
}

function hivePictureUrl(path, kind) {
  const key = `${path}#${kind}#${picVersion.get(path) || 0}`;
  if (!hivePics.has(key)) {
    hivePics.set(key, invoke("hive_picture", { path, kind }).then((data) => {
      const bytes = data instanceof ArrayBuffer ? new Uint8Array(data) : Uint8Array.from(data);
      return bytes.length ? URL.createObjectURL(new Blob([bytes], { type: pictureType(bytes) })) : null;
    }).catch(() => null));
  }
  return hivePics.get(key);
}

// Shows a game's box art in `box`: the one inside its .hive if it has one, otherwise
// the one fetched for its name.
async function fillGameArt(box, system, title, path, embedded) {
  if (!settings.boxArt) return;
  if (!(path && embedded)) return fillArt(box, system, title);
  const url = await hivePictureUrl(path, "boxart");
  if (!url) return fillArt(box, system, title);
  if (!box.isConnected) return;
  box.style.backgroundImage = `url("${url}")`;
  box.classList.add("has-art");
}

const hasBoxart = (info) => !!(info && info.media && info.media.pictures.some((p) => p.kind === "boxart"));

// After a .hive's pictures change: forget the old ones and show the new ones everywhere.
function picturesChanged(path, info) {
  picVersion.set(path, (picVersion.get(path) || 0) + 1);
  if (info) lib.hives.set(path, info);
  const e = library.entries && library.entries.find((x) => x.path === path);
  if (e && info) {
    e.pictures = info.media.pictures.map((p) => p.kind);
    e.bytes = info.bytes;
    save("libraryEntries", library.entries);
  }
  if (currentView === "library") renderLibrary();
  else if (lib.selected && lib.selected.kind === "hive" && lib.selected.path === path) renderPlayerContent();
}

// Pictures added to a new .hive after it was made (in the background).
T.event.listen("media-added", ({ payload }) => {
  if (payload.error) return; // offline, or no pictures for this game: nothing to say
  invoke("open_hive", { path: payload.path }).then((info) => picturesChanged(payload.path, info)).catch(() => {});
});

// Runs a change to a .hive's pictures with the Info panel showing that it's working.
async function changePictures(path, what, call) {
  const note = $("info-busy");
  if (note) { note.textContent = `${what}…`; note.classList.remove("hidden"); }
  document.querySelectorAll(".info-modal button.pic-action").forEach((b) => { b.disabled = true; });
  try {
    const info = await call();
    picturesChanged(path, info);
    if ($("info-busy")) infoDialog(path);
    return info;
  } catch (e) {
    toast(`Couldn't change the pictures: ${e}`, true, 8000);
    if ($("info-busy")) infoDialog(path);
    return null;
  }
}

function fetchPictures(path, name) {
  return changePictures(path, "Fetching pictures from libretro-thumbnails", () => invoke("media_fetch", { path, name: name || null }));
}

async function pictureFromFile(path, kind) {
  const file = await T.dialog.open({ title: "Choose a picture", filters: [{ name: "Pictures", extensions: ["png", "jpg", "jpeg", "webp", "gif"] }] });
  if (file) changePictures(path, "Storing the picture", () => invoke("media_set_file", { path, kind, file }));
}

function removePictures(path, kinds) {
  return changePictures(path, "Taking the pictures out", () => invoke("media_remove", { path, kinds }));
}

function factRow(label, value, mono) {
  const tr = el("tr");
  tr.append(el("th", null, label), el("td", mono ? "mono" : null, value));
  return tr;
}

// The Info panel. `path` is a .hive or a .chd.
async function infoDialog(path) {
  let info;
  try {
    info = await invoke("open_hive", { path });
    lib.hives.set(path, info);
  } catch (e) {
    toast(`Can't open ${baseName(path)}: ${e}`, true, 8000);
    return;
  }
  const isHive = info.kind === "hive";
  const entry = library.entries && library.entries.find((x) => x.path === path);
  openModal((m) => {
    m.classList.add("wide-modal", "info-modal");
    const head = el("div", "info-head");
    const titles = el("div");
    const eb = el("div", "eyebrow");
    eb.append(rich(`${SYSTEMS[info.system] ? `((${info.system}))` : "CD"} ((${isHive ? ".hive" : ".chd"}))`));
    titles.append(eb, el("h2", null, info.title));
    const close = iconButton("Close", "×", closeModal);
    head.append(titles, close);
    m.append(head);

    // Pictures
    const pics = el("div", "info-pics");
    const shown = []; // { k, box, stored } per picture, in order
    // One picture large over everything. ← → move between them; a click or Esc goes back.
    const bigPicture = (n) => {
      document.querySelectorAll(".info-pic-big").forEach((x) => x.remove());
      const { k, box, stored } = shown[n];
      const big = el("div", "info-pic-big");
      const img = el("div", "info-pic-big-img");
      if (box.classList.contains("has-art")) img.style.backgroundImage = box.style.backgroundImage;
      else img.append(el("span", "muted", `No ${k.name.toLowerCase()}`));
      const bar = el("div", "info-pic-big-bar");
      bar.append(el("b", null, k.name));
      const options = [];
      if (k.id === "boxart") options.push({ label: "From libretro…", action: () => { close(); changeArt(info.system, info.title, isHive ? path : null); } });
      if (isHive) {
        options.push({ label: "From a file…", action: () => { close(); pictureFromFile(path, k.id); } });
        if (stored) options.push({ label: "Remove", action: () => { close(); removePictures(path, [k.id]); } });
      }
      if (options.length) {
        const change = el("button", "primary", "Change");
        change.addEventListener("click", (e) => { e.stopPropagation(); showMenu(change, options); });
        bar.append(change);
      }
      bar.addEventListener("click", (e) => e.stopPropagation());
      big.append(img, bar);
      big.title = "Click to go back (← → for the other pictures)";
      const close = () => { big.remove(); document.removeEventListener("keydown", keys, true); };
      const keys = (e) => {
        const step = { ArrowLeft: -1, ArrowRight: 1 }[e.key];
        if (e.key === "Escape") { e.stopPropagation(); close(); }
        else if (step) { e.preventDefault(); e.stopPropagation(); close(); bigPicture((n + step + shown.length) % shown.length); }
      };
      document.addEventListener("keydown", keys, true);
      big.addEventListener("click", close);
      document.body.append(big);
    };
    for (const k of PICTURE_KINDS) {
      const fig = el("figure", "info-pic");
      const box = el("div", `info-pic-box art sys-${info.system}`);
      box.append(el("span", "muted small", "None"));
      const stored = isHive && info.media.pictures.find((p) => p.kind === k.id);
      if (stored) {
        hivePictureUrl(path, k.id).then((url) => {
          if (url && box.isConnected) { box.style.backgroundImage = `url("${url}")`; box.classList.add("has-art"); box.replaceChildren(); }
        });
        if (stored.source) box.title = stored.source === "file" ? "A picture you chose" : stored.source;
      } else if (k.id === "boxart") {
        fillArt(box, info.system, info.title).then(() => { if (box.classList.contains("has-art")) { box.replaceChildren(); box.title = isHive ? "Shown from this computer's box-art cache, not stored in the file" : "From libretro-thumbnails (a .chd can't hold pictures)"; } });
      }
      // A click on a picture or its name shows it large, with a Change button.
      const n = shown.length;
      shown.push({ k, box, stored });
      fig.classList.add("clickable");
      fig.title = `Show the ${k.name.toLowerCase()} large`;
      fig.addEventListener("click", () => bigPicture(n));
      fig.append(box, el("figcaption", null, k.name));
      pics.append(fig);
    }
    m.append(pics);

    const about = el("div", "info-about");
    if (isHive) {
      const md = info.media;
      const line = [];
      if (md.name) line.push(`Matched as “${md.name}”`);
      if (md.source) line.push(`from ${md.source}`);
      if (md.updated) line.push(`added ${new Date(md.updated).toLocaleDateString()}`);
      about.append(el("p", "muted small", line.length ? line.join(" · ") : "No pictures are stored in this file yet."));
      const row = el("div", "row gap");
      const again = el("button", "small pic-action", md.pictures.length ? "Fetch pictures again" : "Fetch pictures");
      again.title = "Box art, title screen and screenshot from libretro-thumbnails, stored in the .hive";
      const choice = artChoice[artKey(info.system, info.title)];
      again.addEventListener("click", () => fetchPictures(path, md.name || (choice && choice.name) || null));
      row.append(again);
      if (md.pictures.length || md.name) {
        const all = el("button", "small pic-action", "Remove all pictures");
        all.addEventListener("click", () => removePictures(path, []));
        row.append(all);
      }
      const busy = el("span", "muted small hidden");
      busy.id = "info-busy";
      row.append(busy);
      about.append(row);
    } else {
      about.append(el("p", "muted small", "A .chd can't hold pictures; the box art shown is fetched for its name. Compress the game to a .hive to keep pictures with it."));
    }
    m.append(about);

    // Facts about the file
    const facts = el("table", "info-facts");
    facts.append(factRow("Location", path, true));
    facts.append(factRow("Size", bytes(info.bytes) + (entry && entry.originalBytes > info.bytes ? ` · ${saving(entry.originalBytes, info.bytes)} (about ${bytes(entry.originalBytes)} uncompressed)` : "")));
    if (entry && entry.modified) facts.append(factRow("Changed", new Date(entry.modified * 1000).toLocaleString()));
    for (const f of info.facts) facts.append(factRow(f.label, f.value, /SHA-1/.test(f.label) || /SHA-1 [0-9a-f]{8}/.test(f.value)));
    const c = (entry && checkState(entry)) || null;
    const pc = lib.checks.get(path);
    const checkText = pc && pc.status === "ok" ? "✓ Every file checks out (checked this session)"
      : pc && pc.status === "bad" ? `✗ Damaged: ${pc.message}`
      : c ? (c.ok ? "✓ Every file checks out" : `✗ Damaged: ${c.message}`) : "Not checked yet";
    const checkCell = el("td");
    checkCell.append(checkText + " ");
    const checkNow = el("button", "link small", "Check now");
    checkNow.title = isHive
      ? "Reads the whole .hive back: every entry stored, the ROM and data match their SHA-1, and every music track decodes to its full length"
      : "Reads every part of the .chd and compares its data with the SHA-1 it was made with (like chdman verify)";
    checkNow.addEventListener("click", async () => {
      checkNow.disabled = true;
      checkCell.firstChild.textContent = "Checking… ";
      try {
        await invoke("check_hive", { path });
        lib.checks.set(path, { status: "ok" });
        if (entry) { libChecks[entry.path] = { modified: entry.modified, ok: true }; save("libraryChecks", libChecks); }
        checkCell.firstChild.textContent = "✓ Every file checks out ";
      } catch (e) {
        lib.checks.set(path, { status: "bad", message: String(e) });
        if (entry) { libChecks[entry.path] = { modified: entry.modified, ok: false, message: String(e) }; save("libraryChecks", libChecks); }
        checkCell.firstChild.textContent = `✗ Damaged: ${e} `;
      }
      checkNow.disabled = false;
      if (currentView === "library") renderLibrary();
    });
    checkCell.append(checkNow);
    const checkRow = el("tr");
    checkRow.append(el("th", null, "Check"), checkCell);
    facts.append(checkRow);
    m.append(facts);

    // Music
    if (info.tracks.length) {
      const d = el("details", "info-section");
      d.open = info.tracks.length <= 12;
      d.append(el("summary", null, `Music: ${plural(info.tracks.length, "track")} · ${duration(info.seconds)}`));
      const t = el("table", "parts");
      const hr = el("tr");
      for (const h of ["#", "Name", "Length", "Format", "Size"]) hr.append(el("th", null, h));
      t.append(hr);
      for (const tr0 of info.tracks) {
        const it = trackItem(info, tr0);
        const tr = el("tr");
        const fmt = tr0.codec === "ogg" ? "Ogg Vorbis" : tr0.codec === "cd" ? "CD audio" : tr0.codec.toUpperCase();
        tr.append(el("td", "num", String(tr0.number)), el("td", null, trackName(it)), el("td", "num", duration(tr0.seconds) + (tr0.loopSeconds != null ? " ↻" : "")), el("td", "muted", fmt), el("td", "num", bytes(tr0.bytes)));
        t.append(tr);
      }
      d.append(t);
      m.append(d);
    }

    // Files inside
    const inside = el("details", "info-section");
    inside.append(el("summary", null, isHive ? `Files inside (${info.parts.length})` : `Tracks on the disc (${info.parts.length})`));
    const pt = el("table", "parts");
    const ph = el("tr");
    for (const h of isHive ? ["", "Stored as", "Size", "Uncompressed"] : ["", "Type", "Size", ""]) ph.append(el("th", null, h));
    pt.append(ph);
    for (const p of info.parts) {
      const tr = el("tr");
      tr.append(el("td", null, p.label), el("td", "mono muted", p.entry), el("td", "num", bytes(p.bytes)), el("td", "num muted", p.original ? bytes(p.original) : ""));
      pt.append(tr);
    }
    inside.append(pt);
    m.append(inside);

    const row = el("div", "modal-actions");
    const play = el("button", null, "▶ Play");
    play.disabled = !info.tracks.length;
    play.addEventListener("click", () => { closeModal(); playGame(path); });
    const show = el("button", null, "Show in Finder");
    show.addEventListener("click", () => reveal(path));
    const done = el("button", "primary", "Done");
    done.addEventListener("click", closeModal);
    row.append(play, show, el("span", "grow"), done);
    // Pictures in a column on the left, the details beside them (see .info-body).
    const body = el("div", "info-body");
    const main = el("div", "info-main");
    for (const c of [...m.children]) if (c !== head && c !== pics) main.append(c);
    body.append(pics, main);
    m.append(body, row);
  });
}
