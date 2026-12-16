// Beehive · card tools in Files › ⋯: Sync with a card, back up and put back its saves,
// and check its BIOS files. (Sending games is library.js's sendDialog.)
"use strict";

async function pickCardRoot(title) {
  return chooseFolder(title, await connectedRoot());
}

// ---------- sync ----------

// The library's .hive games on a card, kept up to date: new ones copied, changed ones
// copied again, and (only if ticked) games on the card that aren't in the library
// moved to the card's Trash.
async function syncDialog() {
  if (sendJob.running) { toast("A send is going on: wait for it to finish first."); return; }
  const root = await pickCardRoot("Sync with this card (its roms folder)");
  if (!root) return;
  const games = (library.entries || []).filter(isHiveGame);
  if (!games.length) { toast("There are no .hive games in the library to sync."); return; }
  const f = await foldersFor(root);
  const items = games.map((g) => ({ path: g.path, title: g.title, system: g.system, art: null }));
  toast("Comparing the card with your library…", false, 2000);
  const st = await invoke("device_compare", { items, root, folders: f.folders }).catch((e) => { toast(String(e), true); return null; });
  if (!st) return;
  const systems = [...new Set(games.map((g) => g.system))];
  const extras = await invoke("device_extras", { root, folders: f.folders, systems, keep: games.map((g) => baseName(g.path)) }).catch(() => []);
  const fresh = games.filter((_, i) => st[i] === "missing"), changed = games.filter((_, i) => st[i] === "changed");
  const size = (l) => bytes(l.reduce((s, g) => s + g.bytes, 0));
  openModal((m) => {
    m.classList.add("wide-modal");
    m.append(el("h2", null, `Sync with ${f.known ? f.known.name : baseName(root) || root}`));
    m.append(el("p", "muted", `${plural(games.length - fresh.length - changed.length, "game")} already on the card as they are.`));
    const opt = (text, on, disabled) => {
      const l = el("label", "check-line");
      const c = el("input"); c.type = "checkbox"; c.checked = on && !disabled; c.disabled = disabled;
      l.append(c, ` ${text}`);
      m.append(l);
      return c;
    };
    const cNew = opt(`Copy ${plural(fresh.length, "new game")}${fresh.length ? ` (${size(fresh)})` : ""}`, true, !fresh.length);
    const cChanged = opt(`Copy again ${plural(changed.length, "game")} that changed${changed.length ? ` (${size(changed)})` : ""}`, true, !changed.length);
    const cExtra = opt(`Move ${plural(extras.length, "game")} on the card that ${extras.length === 1 ? "isn't" : "aren't"} in your library to the card's Trash`, false, !extras.length);
    if (extras.length) {
      const d = el("details", "small");
      d.append(el("summary", null, "Which ones"));
      const ul = el("ul", "small-list");
      for (const x of extras) ul.append(el("li", null, baseName(x)));
      d.append(ul);
      m.append(d);
    }
    const bar = el("div", "meter hidden"); const fill = el("div", "meter-fill"); bar.append(fill);
    const status = el("p", "muted small");
    m.append(bar, status);
    const row = el("div", "modal-actions");
    const cancel = el("button", null, "Cancel");
    cancel.addEventListener("click", () => { if (busyWith.has("send")) invoke("cancel_send"); else closeModal(); });
    const go = el("button", "primary", "Sync");
    go.disabled = !fresh.length && !changed.length && !extras.length;
    go.addEventListener("click", async () => {
      const send = [...(cNew.checked ? fresh : []), ...(cChanged.checked ? changed : [])];
      if (cExtra.checked && !await T.dialog.ask(`Move ${plural(extras.length, "game")} on the card to its Trash? They aren't in your library.`, { title: "Sync", kind: "warning", okLabel: "Move to Trash" })) return;
      go.disabled = true; cancel.textContent = "Stop"; modalCloseable = false;
      setBusy("send", true);
      bar.classList.remove("hidden");
      const un = await T.event.listen("send-progress", ({ payload }) => {
        fill.style.width = `${Math.round((payload.done / Math.max(1, payload.total)) * 100)}%`;
        status.textContent = payload.name ? `Copying ${payload.name} (${payload.done + 1} of ${payload.total})…` : "";
      });
      const parts = [];
      try {
        if (send.length) {
          const its = [];
          for (const g of send) {
            let a = null;
            if (settings.deviceArt && settings.boxArt) { try { a = await artFile(g.system, g.title); } catch { a = null; } }
            its.push({ path: g.path, title: g.title, system: g.system, art: a, overwrite: changed.includes(g) });
          }
          sfx("next");
          const r = await invoke("send_to_device", { items: its, root, folders: f.folders });
          if (r.copied) parts.push(`copied ${plural(r.copied, "game")} (${bytes(r.bytes)})`);
          if (r.failed.length) parts.push(`${r.failed.length} failed: ${r.failed.map((x) => `${x.path}: ${x.message}`).join("; ")}`);
          if (r.stopped) parts.push("stopped");
          if (r.cardRemoved) parts.push("the card was removed");
        }
        if (cExtra.checked) {
          const n = await invoke("trash_on_card", { root, paths: extras });
          parts.push(`moved ${plural(n, "game")} to the card's Trash`);
        }
      } catch (e) { parts.push(String(e)); }
      finally { un(); setBusy("send", false); modalCloseable = true; }
      const text = parts.join(" · ") || "Nothing to do";
      status.textContent = text[0].toUpperCase() + text.slice(1);
      cancel.textContent = "Close";
    });
    row.append(cancel, go);
    m.append(row);
  }, false);
}

// ---------- saves ----------

const stampNow = () => new Date().toISOString().slice(0, 16).replace("T", " ").replace(":", "-");

async function backupSavesDialog() {
  const root = await pickCardRoot("Back up the saves on this card");
  if (!root) return;
  const f = await foldersFor(root);
  const name = f.known ? f.known.name : f.card ? f.card.volume : baseName(root);
  toast(`Copying the saves on ${name}…`, false, 2000);
  try {
    const b = await invoke("backup_saves", { root: f.card ? f.card.mount : root, card: name, stamp: stampNow() });
    toast(`Backed up ${plural(b.files, "save")} (${bytes(b.bytes)})`, false, 6000, { label: "Show in Finder", run: () => reveal(b.folder) });
  } catch (e) { toast(String(e), true); }
}

async function restoreSavesDialog() {
  const root = await pickCardRoot("Put saves back on this card");
  if (!root) return;
  const f = await foldersFor(root);
  const name = f.known ? f.known.name : f.card ? f.card.volume : baseName(root);
  const cardRoot = f.card ? f.card.mount : root;
  const backups = await invoke("list_backups", { card: name }).catch(() => []);
  if (!backups.length) { toast(`No backups of ${name} yet: Files › ⋯ › Back up a card's saves makes one.`); return; }
  openModal((m) => {
    m.append(el("h2", null, `Put saves back on ${name}`));
    const sel = el("select", "select");
    sel.setAttribute("aria-label", "Backup");
    for (const b of backups) sel.append(new Option(baseName(b), b));
    m.append(el("p", null, "From the backup made:"), sel);
    const info = el("p", "muted small");
    m.append(info);
    let plan = [];
    const look = async () => {
      plan = await invoke("restore_plan", { backup: sel.value, root: cardRoot }).catch(() => []);
      info.textContent = plan.length ? `${plural(plan.length, "save")} differ from the card's or aren't on it. The card's own copies go to its Trash first.` : "The card already has these saves, as they are.";
      go.disabled = !plan.length;
    };
    sel.addEventListener("change", look);
    const row = el("div", "modal-actions");
    const cancel = el("button", null, "Cancel");
    cancel.addEventListener("click", closeModal);
    const go = el("button", "primary", "Put them back");
    go.addEventListener("click", async () => {
      try { const n = await invoke("restore_saves", { plan }); closeModal(); toast(`Put back ${plural(n, "save")}`); } catch (e) { info.textContent = String(e); info.className = "bad small"; }
    });
    row.append(cancel, go);
    m.append(row);
    look();
  });
}

// ---------- BIOS ----------

async function biosDialog() {
  const root = await pickCardRoot("Check the BIOS files on this card");
  if (!root) return;
  const f = await foldersFor(root);
  const list = await invoke("bios_check", { root: f.card ? f.card.mount : root }).catch(() => []);
  openModal((m) => {
    m.classList.add("wide-modal");
    m.append(el("h2", null, "BIOS files"));
    m.append(el("p", "muted", "What the Sega CD, PC Engine CD and Saturn .hive games need, checked against the sizes and checksums ZyperOS lists. Beehive only looks: it never downloads BIOS files."));
    const words = {
      ok: "✓ The usual dump",
      header: "✓ The usual dump, with a copier's header the core skips",
      other: "Another dump of the right size: it may well work, but it isn't the usual one",
      size: "✗ Not the right size: probably a bad copy",
      missing: "✗ Not on the card: these games won't start without it",
    };
    for (const b of list) {
      const box = el("div", `health-line${b.status === "ok" || b.status === "header" ? "" : " bad"}`);
      const left = el("div");
      left.append(valueChip(b.system), " ", el("b", null, b.name));
      left.append(el("div", "muted small", b.path ? `${b.path} · ${bytes(b.size)} · MD5 ${b.md5}` : "Looked for in every folder on the card"));
      box.append(left, el("span", "small", words[b.status]));
      m.append(box);
    }
    const row = el("div", "modal-actions");
    const close = el("button", "primary", "Close");
    close.addEventListener("click", closeModal);
    row.append(close);
    m.append(row);
  });
}
