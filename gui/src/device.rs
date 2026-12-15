//! Sending `.hive` files to a handheld: each into its system's folder on the device (or
//! its SD card), with its box art in `images/` and an entry in that folder's
//! `gamelist.xml` when asked (the EmulationStation layout Knulli, Batocera and others use).

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone)]
pub struct Item {
    pub path: PathBuf,
    pub title: String,
    /// The system folder on the device.
    pub folder: PathBuf,
    /// Box art to copy beside it, if any.
    pub art: Option<PathBuf>,
    /// Replace a file of the same name already there (else it's left as it is).
    pub overwrite: bool,
}

#[derive(Debug, PartialEq)]
pub enum Sent {
    Copied(u64),
    /// A file of the same name is already there, and wasn't to be replaced.
    AlreadyThere,
}

/// Other names firmware uses for each system's folder (lower case).
fn aliases(system: &str) -> &'static [&'static str] {
    match system {
        "snes" => &["snes", "sfc", "supernintendo", "superfamicom", "snes-msu1", "msu1"],
        "megadrive" => &["megadrive", "genesis", "md", "mega drive", "megadrive-genesis", "msu-md"],
        "megacd" => &["segacd", "megacd", "mcd", "sega cd", "mega-cd", "sega-cd"],
        "pcecd" => &["pcenginecd", "pcecd", "pce-cd", "tg16cd", "tgcd", "turbografxcd", "turbografx-cd"],
        "saturn" => &["saturn", "segasaturn", "sega saturn", "sat"],
        _ => &[],
    }
}

/// The folder a system's games go into under `root`. `root` may itself be that system's
/// folder (someone picked `Roms/SNES`); otherwise an existing folder is used whatever its
/// case (`SNES` for `snes`) or its other usual names (`MD` for `megadrive`); only when
/// there is none is `root/wanted` made.
pub fn system_dir(root: &Path, wanted: &str, system: &str) -> PathBuf {
    let names: Vec<String> =
        std::iter::once(wanted.to_lowercase()).chain(aliases(system).iter().map(|s| s.to_string())).collect();
    let own = root.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    if names.contains(&own) {
        return root.to_path_buf();
    }
    let subdirs: Vec<(String, PathBuf)> = std::fs::read_dir(root)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.path().is_dir())
                .map(|e| (e.file_name().to_string_lossy().to_lowercase(), e.path()))
                .collect()
        })
        .unwrap_or_default();
    // The folder asked for first, then the other names in order.
    for n in &names {
        if let Some((_, p)) = subdirs.iter().find(|(k, _)| k == n) {
            return p.clone();
        }
    }
    root.join(wanted)
}

/// Copies one game (and its art, and its gamelist entry). The copy is written under a
/// temporary name first, so a pulled card never holds half a `.hive` under the real name.
pub fn send(item: &Item, cancel: &AtomicBool) -> Result<Sent> {
    let name = item.path.file_name().context("no file name")?;
    let dest = item.folder.join(name);
    std::fs::create_dir_all(&item.folder).with_context(|| format!("can't create {}", item.folder.display()))?;
    let len = std::fs::metadata(&item.path)?.len();
    let sent = if !item.overwrite && dest.exists() {
        Sent::AlreadyThere
    } else {
        // A multi-disc game's .m3u: its discs first (in the same places beside it, the
        // hidden folder kept), then the playlist, so the game never shows half there.
        let mut total = len;
        if beehive::multidisc::is_m3u(&item.path) {
            let from = beehive::msu::folder_of(&item.path);
            for disc in beehive::multidisc::read_m3u(&item.path)? {
                let rel = disc.strip_prefix(from).with_context(|| {
                    format!("{} lists a disc outside its folder ({})", item.path.display(), disc.display())
                })?;
                let to = item.folder.join(rel);
                let size = std::fs::metadata(&disc).with_context(|| format!("can't find {}", disc.display()))?.len();
                if item.overwrite || !to.exists() || std::fs::metadata(&to).map(|m| m.len()).unwrap_or(0) != size {
                    copy_whole(&disc, &to, cancel)?;
                    total += size;
                }
            }
        }
        copy_whole(&item.path, &dest, cancel)?;
        Sent::Copied(total)
    };
    if let Some(art) = &item.art {
        let stem = Path::new(name).file_stem().unwrap().to_string_lossy().into_owned();
        let image = format!("{stem}-image.{}", art.extension().and_then(|e| e.to_str()).unwrap_or("png"));
        let images = item.folder.join("images");
        std::fs::create_dir_all(&images)?;
        std::fs::copy(art, images.join(&image))
            .with_context(|| format!("can't copy box art to {}", images.display()))?;
        let list = item.folder.join("gamelist.xml");
        let old = std::fs::read_to_string(&list).unwrap_or_default();
        let new = add_to_gamelist(&old, &name.to_string_lossy(), &item.title, &format!("./images/{image}"));
        if new != old {
            std::fs::write(&list, new).with_context(|| format!("can't write {}", list.display()))?;
        }
    }
    Ok(sent)
}

/// Copies `from` to `to` by way of a hidden `.part` file beside it, so a copy cut short
/// never looks finished.
fn copy_whole(from: &Path, to: &Path, cancel: &AtomicBool) -> Result<()> {
    let dir = to.parent().context("no folder")?;
    std::fs::create_dir_all(dir).with_context(|| format!("can't create {}", dir.display()))?;
    let part = dir.join(format!(".{}.part", to.file_name().context("no file name")?.to_string_lossy()));
    let r = copy(from, &part, cancel).and_then(|_| Ok(std::fs::rename(&part, to)?));
    if r.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    r.with_context(|| format!("can't copy to {}", to.display()))
}

/// Bytes copied by `copy` so far (for Send to Device's progress); reset before a send.
pub static COPIED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn copy(from: &Path, to: &Path, cancel: &AtomicBool) -> Result<()> {
    use std::io::{Read, Write};
    let mut r = std::fs::File::open(from)?;
    let mut w = std::io::BufWriter::with_capacity(1 << 20, std::fs::File::create(to)?);
    let mut buf = vec![0u8; 1 << 20];
    loop {
        if cancel.load(Ordering::Relaxed) {
            anyhow::bail!("stopped");
        }
        let n = r.read(&mut buf)?;
        if n == 0 {
            break;
        }
        w.write_all(&buf[..n])?;
        COPIED.fetch_add(n as u64, Ordering::Relaxed);
    }
    w.into_inner().map_err(|e| e.into_error())?.sync_all()?;
    Ok(())
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// `gamelist.xml` with an entry for `file` (named `title`, picture `image`). A game the
/// list already has keeps its entry, gaining an `<image>` only if it had none; everything
/// else in the file stays as it was.
pub fn add_to_gamelist(xml: &str, file: &str, title: &str, image: &str) -> String {
    let path = format!("./{file}");
    let paths = [escape(&path), path.clone()];
    // An existing <game> whose <path> is this file.
    let mut at = 0;
    while let Some(start) = xml[at..].find("<game").map(|i| i + at) {
        let after = &xml[start + 5..];
        if !after.starts_with('>') && !after.starts_with(' ') {
            at = start + 5;
            continue;
        }
        let Some(end) = xml[start..].find("</game>").map(|i| i + start + 7) else { break };
        let block = &xml[start..end];
        if paths.iter().any(|p| block.contains(&format!("<path>{p}</path>"))) {
            if block.contains("<image>") {
                return xml.to_string();
            }
            // Just before the line with </game>.
            let close = end - 7;
            let line = xml[..close].rfind('\n').map_or(close, |i| i + 1);
            return format!("{}\t\t<image>{}</image>\n{}", &xml[..line], escape(image), &xml[line..]);
        }
        at = end;
    }
    let entry = format!(
        "\t<game>\n\t\t<path>{}</path>\n\t\t<name>{}</name>\n\t\t<image>{}</image>\n\t</game>\n",
        escape(&path),
        escape(title),
        escape(image)
    );
    match xml.rfind("</gameList>") {
        Some(i) => format!("{}{entry}{}", &xml[..i], &xml[i..]),
        None => format!("<?xml version=\"1.0\"?>\n<gameList>\n{entry}</gameList>\n"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn games_go_into_the_folder_the_device_already_has() {
        let root = std::env::temp_dir().join(format!("beehive-sysdir-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("Roms/SNES")).unwrap();
        std::fs::create_dir_all(root.join("Roms/MD")).unwrap();
        let roms = root.join("Roms");
        // Upper case and other names are found.
        assert_eq!(system_dir(&roms, "snes", "snes"), roms.join("SNES"));
        assert_eq!(system_dir(&roms, "megadrive", "megadrive"), roms.join("MD"));
        // Picking the system's own folder doesn't put another inside it.
        assert_eq!(system_dir(&roms.join("SNES"), "snes", "snes"), roms.join("SNES"));
        // Nothing there yet: the folder from Settings.
        assert_eq!(system_dir(&roms, "segacd", "megacd"), roms.join("segacd"));
        std::fs::create_dir_all(roms.join("megacd")).unwrap();
        assert_eq!(system_dir(&roms, "segacd", "megacd"), roms.join("megacd"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_new_list_gets_the_game() {
        let xml = add_to_gamelist("", "Sonic CD (USA).hive", "Sonic CD", "./images/Sonic CD (USA)-image.png");
        assert_eq!(
            xml,
            "<?xml version=\"1.0\"?>\n<gameList>\n\t<game>\n\t\t<path>./Sonic CD (USA).hive</path>\n\t\t<name>Sonic CD</name>\n\t\t<image>./images/Sonic CD (USA)-image.png</image>\n\t</game>\n</gameList>\n"
        );
    }

    #[test]
    fn other_games_and_existing_entries_are_kept() {
        let old = "<?xml version=\"1.0\"?>\n<gameList>\n\t<game id=\"5\">\n\t\t<path>./Other.chd</path>\n\t\t<name>Other</name>\n\t</game>\n</gameList>\n";
        let added = add_to_gamelist(old, "Rock & Roll.hive", "Rock & Roll", "./images/r.png");
        assert!(added.starts_with(&old[..old.len() - "</gameList>\n".len()]));
        assert!(
            added.contains("<path>./Rock &amp; Roll.hive</path>") && added.contains("<name>Rock &amp; Roll</name>")
        );
        // Sending it again changes nothing.
        assert_eq!(add_to_gamelist(&added, "Rock & Roll.hive", "Rock & Roll", "./images/r.png"), added);
        // A game listed without a picture gains one, and keeps its own name.
        let named = add_to_gamelist(old, "Other.chd", "x", "./images/o.png");
        assert!(named.contains("<name>Other</name>\n\t\t<image>./images/o.png</image>\n\t</game>"), "{named}");
        assert!(!named.contains("<name>x</name>"));
    }

    #[test]
    fn games_are_copied_once_with_art() {
        let dir = std::env::temp_dir().join(format!("beehive-device-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Game.hive"), b"hive bytes").unwrap();
        std::fs::write(dir.join("art.png"), b"\x89PNG").unwrap();
        let item = Item {
            path: dir.join("Game.hive"),
            title: "Game".into(),
            folder: dir.join("sd/roms/segacd"),
            art: Some(dir.join("art.png")),
            overwrite: false,
        };
        let no = AtomicBool::new(false);
        assert_eq!(send(&item, &no).unwrap(), Sent::Copied(10));
        assert_eq!(send(&item, &no).unwrap(), Sent::AlreadyThere);
        // A different file of the same name is left alone unless it's to be replaced.
        std::fs::write(dir.join("sd/roms/segacd/Game.hive"), b"old").unwrap();
        assert_eq!(send(&item, &no).unwrap(), Sent::AlreadyThere);
        assert_eq!(send(&Item { overwrite: true, ..item.clone() }, &no).unwrap(), Sent::Copied(10));
        assert_eq!(std::fs::read(dir.join("sd/roms/segacd/Game.hive")).unwrap(), b"hive bytes");
        assert!(dir.join("sd/roms/segacd/images/Game-image.png").is_file());
        let list = std::fs::read_to_string(dir.join("sd/roms/segacd/gamelist.xml")).unwrap();
        assert_eq!(list.matches("<game>").count(), 1);
        // Stopping leaves nothing behind.
        std::fs::remove_file(dir.join("sd/roms/segacd/Game.hive")).unwrap();
        assert!(send(&item, &AtomicBool::new(true)).is_err());
        let left: Vec<_> =
            std::fs::read_dir(dir.join("sd/roms/segacd")).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(left.len(), 2, "{left:?}"); // images and gamelist.xml only
        let _ = std::fs::remove_dir_all(&dir);
    }
}
