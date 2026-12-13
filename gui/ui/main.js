// Start-up: files dropped on the window or opened from Finder/Explorer, the version,
// the update check, and the first screen.
"use strict";

// Dropping .hive files opens them in the Player; dropping anything else adds games to
// the Compress queue.
T.webview.getCurrentWebview().onDragDropEvent(({ payload }) => {
  const veil = $("drag-veil");
  if (payload.type === "enter" || payload.type === "over") {
    const paths = payload.paths || [];
    if (paths.length) {
      $("drag-text").textContent = paths.every((p) => /\.hive$/i.test(p)) ? "Drop to open in the Player" : "Drop to add to the Compress queue";
    }
    veil.classList.remove("hidden");
    document.body.classList.add("dragging");
  } else {
    veil.classList.add("hidden");
    document.body.classList.remove("dragging");
    if (payload.type === "drop" && payload.paths && payload.paths.length) {
      const hives = payload.paths.filter((p) => /\.hive$/i.test(p));
      const others = payload.paths.filter((p) => !/\.hive$/i.test(p));
      if (others.length) { showView("compress"); addPaths(others); }
      for (const h of hives) openHiveInPlayer(h);
    }
  }
});

// .hive files opened from Finder or Explorer: shown in the Player, their tracks added to
// the Main Playlist.
async function takeOpened() {
  const paths = await invoke("take_opened");
  for (const p of paths) await openHiveInPlayer(p, true);
}
T.event.listen("opened", takeOpened);

(async function start() {
  try {
    const v = await T.app.getVersion();
    document.querySelectorAll(".app-version").forEach((e) => { e.textContent = v; });
  } catch { /* unknown */ }
  const main = playlistById(MAIN_ID);
  lib.selected = main.items.length ? { kind: "playlist", id: MAIN_ID } : { kind: "home" };
  restoreResume();
  showView("player");
  renderTransport();
  renderCompress();
  await takeOpened();
  if (settings.autoUpdate) setTimeout(() => checkForUpdates(true), 3000);
})();
