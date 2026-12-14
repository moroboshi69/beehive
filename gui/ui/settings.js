// The Settings screen: where compressed games go, the player's looping, updates, About.
"use strict";

function renderSettings() {
  $("set-dest").textContent = settings.dest ? pathText(settings.dest) : "Not chosen yet";
  $("set-dest").title = settings.dest || "";
  const box = $("system-dests");
  box.replaceChildren();
  for (const sys of [...SYSTEM_ORDER, ...CHD_SYSTEMS]) {
    const row = el("div", "setting");
    const label = el("div");
    label.append(el("b", null, `${SYSTEMS[sys]} games`));
    row.append(label);
    const path = el("div", "path-row");
    const own = settings.systemDest[sys];
    const p = el("span", "path", own ? pathText(own) : "Same as the default folder");
    p.title = own || "";
    const choose = el("button", "small", "Choose…");
    choose.addEventListener("click", async () => {
      const d = await T.dialog.open({ directory: true, title: `Save ${SYSTEMS[sys]} games to`, defaultPath: own || settings.dest || undefined });
      if (d) { saveSetting("systemDest", { ...settings.systemDest, [sys]: d }); renderSettings(); }
    });
    path.append(p, choose);
    if (own) {
      const clear = el("button", "small ghost", "Use default");
      clear.addEventListener("click", () => {
        const next = { ...settings.systemDest };
        delete next[sys];
        saveSetting("systemDest", next);
        renderSettings();
      });
      path.append(clear);
    }
    row.append(path);
    box.append(row);
  }
  $("set-loop").value = String(settings.loopCount);
  $("set-parallel").value = String(settings.parallel);
  $("set-trash").checked = !!settings.trashOriginals;
  const sc = $("shortcuts");
  if (!sc.children.length) {
    for (const [keys, what] of SHORTCUTS) {
      const tr = el("tr");
      tr.append(el("td", "keys", keys), el("td", null, what));
      sc.append(tr);
    }
  }
  $("set-updates").checked = settings.autoUpdate;
  $("set-art").checked = !!settings.boxArt;
  $("set-embed").checked = saved("embedMedia", true);
  $("set-device").textContent = settings.deviceRoot ? pathText(settings.deviceRoot) : "Not chosen yet";
  $("set-device").title = settings.deviceRoot || "";
  const df = $("device-folders");
  df.replaceChildren();
  for (const sys of SYSTEM_ORDER) {
    const row = el("label", "device-row");
    row.append(el("span", null, `${SYSTEMS[sys]} games go into the folder`));
    const input = el("input");
    input.value = settings.deviceFolders[sys];
    input.setAttribute("aria-label", `Device folder for ${SYSTEMS[sys]} games`);
    input.addEventListener("change", () => {
      const v = input.value.trim().replace(/^[\\/]+|[\\/]+$/g, "");
      if (!v) { input.value = settings.deviceFolders[sys]; return; }
      saveSetting("deviceFolders", { ...settings.deviceFolders, [sys]: v });
    });
    row.append(input);
    df.append(row);
  }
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
    m.append(el("p", null, "Plays .hive files, and compresses MSU-1, MSU-MD, Sega CD and PC Engine CD games into them."));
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
$("set-device-pick").addEventListener("click", async () => {
  const d = await T.dialog.open({ directory: true, title: "The device's roms folder", defaultPath: settings.deviceRoot || undefined });
  if (d) { saveSetting("deviceRoot", d); renderSettings(); }
});
$("set-dest-pick").addEventListener("click", async () => { await pickDest(); renderSettings(); });
$("set-loop").addEventListener("change", (e) => { saveSetting("loopCount", Number(e.target.value)); replan(); });
$("set-parallel").addEventListener("change", (e) => saveSetting("parallel", Number(e.target.value)));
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
viewHooks.settings = renderSettings;
viewHooks.settingsRefresh = renderSettings;
