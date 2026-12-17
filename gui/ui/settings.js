// The Settings screen: where compressed games go, the player's looping, updates, About.
"use strict";

function renderSettings() {
  $("set-dest").replaceChildren(pathChip(settings.dest, async () => {
    const d = await chooseFolder("Save compressed games to", settings.dest);
    if (d) { saveSetting("dest", d); renderSettings(); if (typeof renderCompress === "function") renderCompress(); }
  }));
  $("set-dest").title = settings.dest || "";
  // One row per system: where its games are saved, and its folder on the device.
  const box = $("system-dests");
  box.replaceChildren();
  for (const sys of [...SYSTEM_ORDER, ...CHD_SYSTEMS]) {
    const name = el("div", "ft-sys");
    name.append(valueChip(sys));
    const save = el("div");
    const own = settings.systemDest[sys];
    const pick = async () => {
      const d = await chooseFolder(`Save ${SYSTEMS[sys]} games to`, own || settings.dest);
      if (d) { saveSetting("systemDest", { ...settings.systemDest, [sys]: d }); renderSettings(); }
    };
    const useDefault = () => {
      const next = { ...settings.systemDest };
      delete next[sys];
      saveSetting("systemDest", next);
      renderSettings();
    };
    if (own) save.append(pathChip(own, pick, [{ label: "Use the default folder", action: useDefault }]));
    else {
      // No folder of its own: the default's label, grayed; a click gives it its own.
      const c = pathChip(settings.dest, pick);
      c.classList.add("inherited");
      c.title = `Same as the default folder${settings.dest ? ` (${pathText(settings.dest)})` : ""}\nClick to choose a folder for ${SYSTEMS[sys]} games`;
      save.append(c);
    }
    const device = el("div");
    if (settings.deviceFolders[sys] !== undefined) {
      const input = el("input", "ft-input");
      input.value = settings.deviceFolders[sys];
      input.title = `The folder ${SYSTEMS[sys]} games go into on the device`;
      input.setAttribute("aria-label", `Device folder for ${SYSTEMS[sys]} games`);
      input.addEventListener("change", () => {
        const v = input.value.trim().replace(/^[\\/]+|[\\/]+$/g, "");
        if (!v) { input.value = settings.deviceFolders[sys]; return; }
        saveSetting("deviceFolders", { ...settings.deviceFolders, [sys]: v });
      });
      device.append(input);
    } else {
      const none = el("span", "muted small", "—");
      none.title = "Send to Device copies .hive files only";
      device.append(none);
    }
    box.append(name, save, device);
  }
  $("set-loop").value = String(settings.loopCount);
  $("set-theme").value = settings.theme;
  $("set-open-on").value = settings.openOn;
  $("set-watch").checked = !!settings.watchLibrary;
  $("set-sfx").checked = !!settings.sfx;
  $("set-existing").value = settings.existingFile;
  $("set-notify").checked = !!settings.notifyDone;
  $("set-fade").value = String(settings.fadeSeconds);
  $("set-resume").checked = !!settings.resumeOnStart;
  $("set-compact").checked = !!settings.compactList;
  $("set-dance").checked = !!settings.danceBee;
  $("set-after-game").value = settings.afterGame;
  $("set-device-existing").value = settings.deviceExisting;
  // The Library's folders, each with its × to stop looking there.
  const lf = $("set-library-folders");
  lf.replaceChildren();
  if (!settings.libraryFolders.length) lf.append(el("span", "muted small", "None yet"));
  for (const f of settings.libraryFolders) {
    const c = el("span", "chip");
    c.title = f;
    c.append(el("span", "chip-text", baseName(f) || f));
    c.append(iconButton(`Stop looking in ${f}`, "×", () => {
      saveSetting("libraryFolders", settings.libraryFolders.filter((x) => x !== f));
      renderSettings();
      scanLibrary(true);
    }));
    lf.append(c);
  }
  $("set-parallel").value = String(settings.parallel);
  $("set-trash").checked = !!settings.trashOriginals;
  $("set-group-discs").checked = settings.groupDiscs !== false;
  $("set-watch").replaceChildren(pathChip(settings.watchFolder || "", async () => {
    const d = await chooseFolder("Watch this folder for new games", settings.watchFolder);
    if (d) { saveSetting("watchFolder", d); saveSetting("watchSeen", null); renderSettings(); watchTick(); }
  }, settings.watchFolder ? [{ label: "Stop watching", action: () => { saveSetting("watchFolder", ""); renderSettings(); } }] : []));
  const sc = $("shortcuts");
  if (!sc.children.length) {
    for (const [keys, what] of SHORTCUTS) {
      const tr = el("tr");
      const k = el("td", "keys-cell");
      // "⌘← / ⌘→" → key caps: ⌘ ← or ⌘ →; "↑ / ↓, Return" → ↑ or ↓, Return.
      keys.split(/\s*\/\s*/).forEach((part, n) => {
        if (n) k.append(" or ");
        part.split(/,\s*/).forEach((p, m) => {
          if (m) k.append(", ");
          k.append(keyCaps(p.replace(/^⌘(.)/, "⌘ $1").replace(/\s*–\s*/, " – ")));
        });
      });
      tr.append(k, el("td", null, what));
      sc.append(tr);
    }
  }
  $("set-updates").checked = settings.autoUpdate;
  $("set-art").checked = !!settings.boxArt;
  $("set-embed").checked = saved("embedMedia", true);
  $("set-device").replaceChildren(pathChip(settings.deviceRoot, async () => {
    const d = await chooseFolder("The device's roms folder", settings.deviceRoot);
    if (d) { saveSetting("deviceRoot", d); renderSettings(); }
  }));
  $("set-device").title = settings.deviceRoot || "";
}

// ---------- updates ----------

let pendingUpdate = null;

// Looks for a newer release on GitHub. `quiet`: at start-up, say nothing unless there is one.
async function checkForUpdates(quiet) {
  // The Settings line, and the About window's when it's open.
  const lines = [$("update-status"), $("about-status")].filter(Boolean);
  const status = { set textContent(t) { for (const l of lines) l.textContent = t; } };
  if (!T.updater) { if (!quiet) status.textContent = "Updates aren't available in this build."; return; }
  status.textContent = "Checking…";
  try {
    const update = await T.updater.check();
    if (update) {
      pendingUpdate = update;
      status.textContent = `Version ${update.version} is available.`;
      $("update-text").textContent = `Beehive ${update.version} is available${update.body ? `: ${update.body.split("\n")[0]}` : "."}`;
      $("update-banner").classList.remove("hidden");
      const ab = $("about-install");
      if (ab) { ab.classList.remove("hidden"); ab.textContent = `Update to ${update.version}`; }
    } else {
      status.textContent = `You have the newest version (checked ${when(Date.now())}).`;
    }
  } catch (e) {
    status.textContent = quiet ? "" : `Couldn't check for updates: ${e}`;
  }
}

async function installUpdate() {
  if (!pendingUpdate) return;
  const btn = $("update-install");
  btn.disabled = true;
  let total = 0, got = 0;
  try {
    await pendingUpdate.downloadAndInstall((ev) => {
      if (ev.event === "Started") total = ev.data.contentLength || 0;
      else if (ev.event === "Progress") {
        got += ev.data.chunkLength;
        $("update-text").textContent = total ? `Downloading the update… ${Math.round((got / total) * 100)}%` : "Downloading the update…";
      } else if (ev.event === "Finished") $("update-text").textContent = "Installing…";
    });
    await T.process.relaunch();
  } catch (e) {
    btn.disabled = false;
    $("update-text").textContent = `The update failed: ${e}`;
  }
}

// The About window (the Mac menu's About Beehive and Check for Updates…).
function showAbout(check) {
  openModal((m) => {
    m.classList.add("about-modal");
    const logo = el("img", "logo big");
    logo.src = "logo.svg";
    logo.alt = "";
    m.append(logo, el("h2", null, "Beehive"));
    const v = el("p", "muted", "Version ");
    const span = el("span", "app-version", document.querySelector(".app-version")?.textContent || "");
    v.append(span);
    m.append(v);
    m.append(el("p", null, "Compresses MSU-1, MSU-MD, Sega CD, PC Engine CD and Saturn games into .hive files, and makes .chd files of PlayStation, Saturn, Dreamcast, PSP and other disc games. Plays their music; the games themselves play in the Beehive emulator cores."));
    const by = el("p");
    by.append("Made by ", el("b", null, "Sean B. Moore"));
    m.append(by);
    const status = el("p", "muted small");
    status.id = "about-status";
    status.textContent = pendingUpdate ? `Version ${pendingUpdate.version} is available.` : "";
    m.append(status);
    const row = el("div", "modal-actions");
    const gh = el("button", null, "GitHub");
    gh.addEventListener("click", () => T.opener.openUrl("https://github.com/moroboshi69/beehive"));
    const again = el("button", null, "Check for updates");
    again.addEventListener("click", () => checkForUpdates(false));
    const install = el("button", `primary${pendingUpdate ? "" : " hidden"}`, pendingUpdate ? `Update to ${pendingUpdate.version}` : "Update");
    install.id = "about-install";
    install.addEventListener("click", async () => {
      install.disabled = true;
      status.textContent = "Downloading the update…";
      await installUpdate();
      install.disabled = false;
      status.textContent = $("update-text").textContent;
    });
    const close = el("button", null, "Close");
    close.addEventListener("click", closeModal);
    row.append(gh, again, install, close);
    m.append(row);
  });
  if (check) checkForUpdates(false);
}

// Setting names written with labels ("[[Send to Device]] folder") drawn as such.
document.querySelectorAll(".set-name b").forEach((b) => { if (/\[\[|\(\(|\{\{/.test(b.textContent)) b.replaceChildren(rich(b.textContent)); });

$("set-theme").addEventListener("change", (e) => { saveSetting("theme", e.target.value); applyTheme(); });
$("set-open-on").addEventListener("change", (e) => saveSetting("openOn", e.target.value));
$("set-watch").addEventListener("change", (e) => saveSetting("watchLibrary", e.target.checked));
$("set-sfx").addEventListener("change", (e) => saveSetting("sfx", e.target.checked));
$("set-existing").addEventListener("change", (e) => saveSetting("existingFile", e.target.value));
$("set-notify").addEventListener("change", (e) => saveSetting("notifyDone", e.target.checked));
$("set-fade").addEventListener("change", (e) => saveSetting("fadeSeconds", Number(e.target.value)));
$("set-resume").addEventListener("change", (e) => saveSetting("resumeOnStart", e.target.checked));
$("set-compact").addEventListener("change", (e) => { saveSetting("compactList", e.target.checked); document.body.classList.toggle("compact", e.target.checked); });
document.body.classList.toggle("compact", !!settings.compactList);
$("set-dance").addEventListener("change", (e) => { saveSetting("danceBee", e.target.checked); danceUpdate(); });
$("set-after-game").addEventListener("change", (e) => saveSetting("afterGame", e.target.value));
$("set-device-existing").addEventListener("change", (e) => saveSetting("deviceExisting", e.target.value));
// ---------- Find folders ----------

// Looks at the folders on a handheld's card (one the user picks) and proposes the folder
// each system's games go into, from what the folders hold (survey.rs). Nothing is assumed:
// a system with no folder found keeps its current setting. "Use these" saves them.
async function findDeviceFolders(then) {
  const picked = await chooseFolder("Choose your handheld's card (or its roms folder)", settings.deviceRoot);
  if (!picked) return;
  await surveyAndPropose(picked, false, then);
}

async function surveyAndPropose(path, exact, then) {
  toast(`Looking at the folders in ${baseName(path) || path}…`, false, 2500);
  let s;
  try { s = await invoke("survey_device", { path, exact }); } catch (e) { toast(String(e), true); return; }
  if (!s) {
    toast(`No folder in ${baseName(path) || path} holds SNES, Mega Drive, Sega CD, PC Engine CD or Saturn games, or is named for them.`, true);
    return;
  }
  openModal((m) => {
    m.classList.add("wide-modal");
    m.append(el("h2", null, "Folders on the device"));
    m.append(el("p", "muted small", s.os
      ? `This card has ${s.os}: each system's own folder is proposed when it's there. A system whose folder isn't is looked for by what the folders hold.`
      : "No handheld system recognised on this card, so each folder is proposed for what it holds: .hive files, Sega CD, PC Engine CD or Saturn discs (one is read), SNES or Mega Drive ROMs, or, for a folder holding none of these, its name."));
    const head = el("p");
    head.append("Roms folder ", pathChip(s.root, null));
    if (s.otherRoots.length) {
      const pick = el("select", "select");
      pick.setAttribute("aria-label", "Another roms folder");
      pick.append(new Option("Use another folder found there…", ""));
      for (const [p, n] of s.otherRoots) pick.append(new Option(`${pathText(p)} (${n} system folder${n === 1 ? "" : "s"})`, p));
      pick.addEventListener("change", () => { if (pick.value) { closeModal(); surveyAndPropose(pick.value, true, then); } });
      head.append(" ", pick);
    }
    m.append(head);
    const table = el("div", "folder-table find-table");
    table.append(el("div", "ft-head", "System"), el("div", "ft-head", "Folder"), el("div", "ft-head", "Why"));
    const choice = {};
    for (const f of s.systems) {
      const now = settings.deviceFolders[f.system];
      const sel = el("select", "select");
      sel.setAttribute("aria-label", `Folder for ${SYSTEMS[f.system]} games`);
      for (const c of f.candidates) sel.append(new Option(c.folder, `c:${c.folder}`));
      if (!f.candidates.length) sel.append(new Option(`Not found: keep “${now}”`, "keep"));
      const others = s.folders.filter((x) => !f.candidates.some((c) => c.folder === x));
      if (others.length) {
        const g = document.createElement("optgroup");
        g.label = "Other folders there";
        for (const x of others) g.append(new Option(x, `c:${x}`));
        sel.append(g);
      }
      if (f.candidates.length) sel.append(new Option(`Keep “${now}”`, "keep"));
      const why = el("div", "muted small");
      const explain = () => {
        const v = sel.value;
        choice[f.system] = v === "keep" ? null : v.slice(2);
        const c = f.candidates.find((x) => `c:${x.folder}` === v);
        const same = choice[f.system] && choice[f.system].toLowerCase() === String(now).toLowerCase();
        why.textContent = v === "keep" ? (f.candidates.length ? "" : "No folder there holds these games")
          : `${c ? c.evidence : "chosen by hand"}${same ? " · same as now" : ` · now “${now}”`}`;
      };
      sel.addEventListener("change", explain);
      explain();
      const sys = el("div", "ft-sys");
      sys.append(valueChip(f.system));
      table.append(sys, sel, why);
    }
    m.append(table);
    const row = el("div", "modal-actions");
    const cancel = el("button", null, "Cancel");
    cancel.addEventListener("click", closeModal);
    const use = el("button", "primary", "Use these");
    use.addEventListener("click", () => {
      const next = { ...settings.deviceFolders };
      for (const [sys, v] of Object.entries(choice)) if (v) next[sys] = v;
      saveSetting("deviceFolders", next);
      saveSetting("deviceRoot", s.root);
      rememberCard(s.root, next, s.os);
      closeModal();
      renderSettings();
      toast(`Send to Device now uses ${baseName(s.root) || s.root} and these folders`, false, 3500);
      if (then) then(s.root);
    });
    row.append(cancel, use);
    m.append(row);
  });
}
$("find-device-folders").addEventListener("click", () => findDeviceFolders());

// ---------- the tour ----------

const TOUR = [
  { title: "Compress", view: "compress", text: "Add games with **+**, or drop their files or folders on the window. MSU-1, MSU-MD, Sega CD, PC Engine CD and Saturn games become one **.hive** file each, a fraction of the size, at the music quality you choose. PlayStation, Dreamcast and PSP games become **.chd** files, and Sega CD, PC Engine CD and Saturn discs can too." },
  { title: "Play", view: "player", text: "Every .hive's soundtrack plays in the **Music Player**: by game, or in playlists of your own. **Files** lists every .hive and .chd in your folders, checks them, and finds their box art." },
  { title: "Send", view: "library", text: "Plug in your handheld's card and choose **Send to Device** in Files. **Find folders…** works out where each system's games go on the card, and Beehive remembers each card after that. The games play in the **Beehive emulator cores**." },
];
function tour(step = 0) {
  const s = TOUR[step];
  showView(s.view);
  openModal((m) => {
    m.classList.add("tour");
    m.append(el("div", "tour-step muted small", `${step + 1} of ${TOUR.length}`));
    m.append(el("h2", null, s.title));
    const p = el("p");
    p.append(rich(s.text));
    m.append(p);
    const dots = el("div", "tour-dots");
    TOUR.forEach((_, i) => dots.append(el("i", i === step ? "on" : null)));
    m.append(dots);
    const row = el("div", "modal-actions");
    const done = () => { saveSetting("tourDone", true); closeModal(); };
    const skip = el("button", null, step === TOUR.length - 1 ? "Close" : "Skip");
    skip.addEventListener("click", done);
    row.append(skip);
    if (step > 0) { const back = el("button", null, "Back"); back.addEventListener("click", () => tour(step - 1)); row.append(back); }
    if (step < TOUR.length - 1) { const next = el("button", "primary", "Next"); next.addEventListener("click", () => tour(step + 1)); row.append(next); }
    else { const go = el("button", "primary", "Start"); go.addEventListener("click", () => { done(); showView("compress"); }); row.append(go); }
    m.append(row);
  });
}
$("show-tour").addEventListener("click", () => tour());

$("show-shortcuts").addEventListener("click", () => openModal((m) => {
  m.append(el("h2", null, "Keyboard shortcuts"));
  const t = $("shortcuts").cloneNode(true);
  t.removeAttribute("id");
  t.classList.remove("hidden");
  m.append(t);
  const row = el("div", "modal-actions");
  const close = el("button", "primary", "Close");
  close.addEventListener("click", closeModal);
  row.append(close);
  m.append(row);
}));
$("set-library-add").addEventListener("click", async () => { await addLibraryFolder(); renderSettings(); });

// The Mac menu bar's own items.
T.event.listen("menu", ({ payload }) => {
  if (payload === "about") showAbout(false);
  else if (payload === "check-updates") showAbout(true);
  else if (payload === "settings") showView("settings");
  else if (payload === "undo") {
    // In a text box: undo typing. Otherwise the Compress queue's last removal.
    const t = document.activeElement;
    if (t && (t.tagName === "INPUT" || t.tagName === "TEXTAREA") && !["checkbox", "radio", "range"].includes(t.type)) document.execCommand("undo");
    else if (typeof undo === "function" && undoable) undo();
  }
});

$("set-embed").addEventListener("change", (e) => {
  save("embedMedia", e.target.checked);
  invoke("set_embed_media", { on: e.target.checked }).catch(() => {});
});
invoke("set_embed_media", { on: saved("embedMedia", true) }).catch(() => {});
$("set-art").addEventListener("change", (e) => {
  saveSetting("boxArt", e.target.checked);
  artUrls.clear();
  artFiles.clear();
});
$("set-loop").addEventListener("change", (e) => { saveSetting("loopCount", Number(e.target.value)); replan(); });
$("set-parallel").addEventListener("change", (e) => saveSetting("parallel", Number(e.target.value)));
$("set-group-discs").addEventListener("change", (e) => saveSetting("groupDiscs", e.target.checked));
$("set-trash").addEventListener("change", async (e) => {
  if (!e.target.checked) { saveSetting("trashOriginals", false); return; }
  e.target.checked = false;
  const ok = await T.dialog.ask(
    "After each game is compressed and its .hive passes its check, Beehive will move the game's original files (ROM, data, music tracks or CD image) to the Trash. Turn this on?",
    { title: "Move originals to the Trash", kind: "warning", okLabel: "Turn on", cancelLabel: "Cancel" },
  );
  e.target.checked = ok;
  saveSetting("trashOriginals", ok);
});
$("set-updates").addEventListener("change", (e) => saveSetting("autoUpdate", e.target.checked));
$("check-updates").addEventListener("click", () => checkForUpdates(false));
$("update-install").addEventListener("click", installUpdate);
$("update-later").addEventListener("click", () => $("update-banner").classList.add("hidden"));
$("open-github").addEventListener("click", () => T.opener.openUrl("https://github.com/moroboshi69/beehive"));
// The About section's links to the emulator cores that play .hive files.
document.querySelectorAll(".core-link").forEach((b) => b.addEventListener("click", () => T.opener.openUrl(b.dataset.url)));
viewHooks.settings = renderSettings;
viewHooks.settingsRefresh = renderSettings;
