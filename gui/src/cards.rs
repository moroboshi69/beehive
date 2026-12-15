//! Handheld cards: telling one from another, what on a card differs from the library,
//! backing up and restoring its saves, and checking the BIOS files the `.hive` cores need.

use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CardId {
    /// The card's volume UUID (macOS), else its mount point.
    pub id: String,
    /// Its name ("ZYPEROS").
    pub volume: String,
    /// Where it's mounted ("/Volumes/ZYPEROS").
    pub mount: String,
}

/// The drive a folder is on: the topmost folder above it on the same device.
fn mount_point(p: &Path) -> Option<PathBuf> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let dev = std::fs::metadata(p).ok()?.dev();
        let mut top = p.to_path_buf();
        while let Some(up) = top.parent() {
            if std::fs::metadata(up).ok()?.dev() != dev {
                break;
            }
            top = up.to_path_buf();
        }
        Some(top)
    }
    #[cfg(not(unix))]
    {
        p.ancestors().last().map(Path::to_path_buf)
    }
}

pub fn card_id(path: &Path) -> Option<CardId> {
    let mount = mount_point(path)?;
    let volume = mount.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "/".into());
    let mut id = mount.to_string_lossy().into_owned();
    #[cfg(target_os = "macos")]
    if let Ok(out) = std::process::Command::new("/usr/sbin/diskutil").arg("info").arg(&mount).output() {
        let text = String::from_utf8_lossy(&out.stdout);
        if let Some(line) = text.lines().find(|l| l.trim_start().starts_with("Volume UUID:")) {
            id = line.split(':').nth(1).unwrap_or_default().trim().to_string();
        }
    }
    Some(CardId { id, volume, mount: mount.to_string_lossy().into_owned() })
}

/// A file's size, or None when it isn't there.
fn size(p: &Path) -> Option<u64> {
    std::fs::metadata(p).ok().filter(|m| m.is_file()).map(|m| m.len())
}

/// How a library game stands on the card: "missing", "same" or "changed" (a different
/// size; for a multi-disc game, any disc).
pub fn compare(game: &Path, folder: &Path) -> &'static str {
    let Some(name) = game.file_name() else { return "missing" };
    let there = folder.join(name);
    let Some(theirs) = size(&there) else { return "missing" };
    if beehive::multidisc::is_m3u(game) {
        let discs = beehive::multidisc::read_m3u(game).unwrap_or_default();
        for d in discs {
            let rel =
                d.strip_prefix(game.parent().unwrap_or(Path::new(""))).map(Path::to_path_buf).unwrap_or(d.clone());
            if size(&d) != size(&folder.join(&rel)) {
                return "changed";
            }
        }
        return "same";
    }
    if size(game) == Some(theirs) {
        "same"
    } else {
        "changed"
    }
}

/// `.hive` files and their `.m3u`s in a system folder on the card that aren't among
/// `keep` (file names).
pub fn extras(folder: &Path, keep: &std::collections::HashSet<String>) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(folder) else { return Vec::new() };
    let mut out: Vec<String> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let n = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let lower = n.to_lowercase();
            !n.starts_with('.') && (lower.ends_with(".hive") || lower.ends_with(".m3u")) && !keep.contains(&n)
        })
        .filter(|p| {
            // An .m3u counts only when it lists .hive discs (others are other emulators').
            !beehive::multidisc::is_m3u(p)
                || beehive::multidisc::read_m3u(p)
                    .is_ok_and(|d| d.iter().all(|d| d.extension().is_some_and(|e| e == "hive")))
        })
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    out.sort();
    out
}

const SAVE_EXTS: [&str; 14] =
    ["srm", "sav", "state", "auto", "mcd", "brm", "bkr", "sra", "eep", "fla", "rtc", "dsv", "mcr", "mpk"];

fn is_save(p: &Path) -> bool {
    let n = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    if n.starts_with("._") {
        return false;
    }
    let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    SAVE_EXTS.contains(&ext.as_str()) || (ext.starts_with("state") && ext[5..].chars().all(|c| c.is_ascii_digit()))
}

fn saves_on(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut dirs = vec![(root.to_path_buf(), 0)];
    while let Some((d, depth)) = dirs.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_lowercase();
            let Ok(t) = e.file_type() else { continue };
            if t.is_dir() {
                if depth < 6
                    && !matches!(
                        name.as_str(),
                        ".trashes" | ".spotlight-v100" | ".fseventsd" | "system volume information"
                    )
                {
                    dirs.push((p, depth + 1));
                }
            } else if t.is_file() && is_save(&p) {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Backup {
    pub files: usize,
    pub bytes: u64,
    pub folder: String,
}

/// Copies every save and save state on the card into `dest/<date time>`, keeping where
/// each was on the card.
pub fn backup_saves(root: &Path, dest: &Path, stamp: &str) -> anyhow::Result<Backup> {
    let folder = dest.join(stamp);
    let mut files = 0;
    let mut bytes = 0;
    for f in saves_on(root) {
        let rel = f.strip_prefix(root)?;
        let to = folder.join(rel);
        std::fs::create_dir_all(to.parent().unwrap_or(&folder))?;
        bytes += std::fs::copy(&f, &to)?;
        files += 1;
    }
    anyhow::ensure!(files > 0, "no saves were found on the card");
    Ok(Backup { files, bytes, folder: folder.to_string_lossy().into_owned() })
}

/// The saves in a backup that differ from the card's (or aren't on it): (in the
/// backup, on the card).
pub fn restore_plan(backup: &Path, root: &Path) -> Vec<(String, String)> {
    saves_on(backup)
        .into_iter()
        .filter_map(|f| {
            let rel = f.strip_prefix(backup).ok()?;
            let to = root.join(rel);
            let same = std::fs::read(&f).ok().is_some_and(|a| std::fs::read(&to).ok().is_some_and(|b| a == b));
            (!same).then(|| (f.to_string_lossy().into_owned(), to.to_string_lossy().into_owned()))
        })
        .collect()
}

/// Puts the backup's saves back; a card's own copy goes to the Trash first.
pub fn restore(plan: &[(String, String)]) -> anyhow::Result<usize> {
    for (from, to) in plan {
        let to = Path::new(to);
        if to.exists() {
            trash::delete(to)?;
        }
        std::fs::create_dir_all(to.parent().unwrap_or(Path::new(".")))?;
        std::fs::copy(from, to)?;
    }
    Ok(plan.len())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Bios {
    pub name: &'static str,
    pub system: &'static str,
    pub path: Option<String>,
    pub size: u64,
    pub md5: String,
    /// "ok": the usual dump; "header": the usual dump with a copier's header (fine);
    /// "other": another dump of the right size (it may still work);
    /// "size": not the size it should be; "missing".
    pub status: &'static str,
}

/// The BIOS files the Sega CD, PC Engine CD and Saturn `.hive` cores need, with their
/// sizes and checksums as ZyperOS's config/systems.cfg lists them (firmware and
/// firmware-md5). The Saturn's goes by any of three names (the same chip): the first
/// found is checked, and only the first name's checksum is listed.
const BIOS: [(&[&str], &str, &[u64], &str); 3] = [
    (&["bios_CD_U.bin"], "megacd", &[131_072], "2efd74e3232ff260e371b99f84024f7f"),
    (&["syscard3.pce"], "pcecd", &[262_144, 262_656], "38179df8f4ac870017db21ebcbf53114"),
    (&["saturn_bios.bin", "sega_101.bin", "mpr-17933.bin"], "saturn", &[524_288], "af5828fdff51384f99b3c4926be27762"),
];

/// Looks for each BIOS file on the card (any folder, by name), and checks it. Only reads
/// what's there.
pub fn bios_check(root: &Path) -> Vec<Bios> {
    let mut found: Vec<PathBuf> = Vec::new();
    let mut dirs = vec![(root.to_path_buf(), 0)];
    while let Some((d, depth)) = dirs.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_lowercase();
            let Ok(t) = e.file_type() else { continue };
            if t.is_dir() && depth < 4 && !name.starts_with('.') {
                dirs.push((p, depth + 1));
            } else if t.is_file() && BIOS.iter().any(|b| b.0.iter().any(|n| n.eq_ignore_ascii_case(&name))) {
                found.push(p);
            }
        }
    }
    found.sort();
    BIOS.iter()
        .map(|(names, system, sizes, md5)| {
            let hit = names.iter().find_map(|name| {
                found
                    .iter()
                    .find(|p| p.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(name)))
                    .map(|p| (*name, p))
            });
            match hit {
                None => Bios { name: names[0], system, path: None, size: 0, md5: String::new(), status: "missing" },
                Some((name, p)) => {
                    let bytes = std::fs::read(p).unwrap_or_default();
                    use md5::Digest;
                    let sum: String = md5::Md5::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
                    let size = bytes.len() as u64;
                    // A copier's 512-byte header in front (the core skips it).
                    let headerless = size % 1024 == 512
                        && md5::Md5::digest(&bytes[512..]).iter().map(|b| format!("{b:02x}")).collect::<String>()
                            == *md5;
                    let status = if sum == *md5 {
                        "ok"
                    } else if headerless {
                        "header"
                    } else if sizes.contains(&size) {
                        "other"
                    } else {
                        "size"
                    };
                    Bios { name, system, path: Some(p.to_string_lossy().into_owned()), size, md5: sum, status }
                }
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_compare_and_bios() {
        let d = std::env::temp_dir().join(format!("beehive-cards-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let card = d.join("card");
        std::fs::create_dir_all(card.join("Saves/SNES")).unwrap();
        std::fs::create_dir_all(card.join("Roms/SNES")).unwrap();
        std::fs::create_dir_all(card.join("Bios")).unwrap();
        std::fs::write(card.join("Saves/SNES/Game.srm"), b"save").unwrap();
        std::fs::write(card.join("Saves/SNES/Game.state3"), b"st").unwrap();
        std::fs::write(card.join("Roms/SNES/Game.hive"), b"12345").unwrap();
        std::fs::write(card.join("Roms/SNES/Old.hive"), b"1").unwrap();
        std::fs::write(card.join("Bios/syscard3.pce"), vec![0u8; 262_144]).unwrap();

        let b = backup_saves(&card, &d.join("backups"), "now").unwrap();
        assert_eq!(b.files, 2);
        assert!(restore_plan(Path::new(&b.folder), &card).is_empty());
        std::fs::write(card.join("Saves/SNES/Game.srm"), b"newer").unwrap();
        assert_eq!(restore_plan(Path::new(&b.folder), &card).len(), 1);

        let lib = d.join("lib");
        std::fs::create_dir_all(&lib).unwrap();
        std::fs::write(lib.join("Game.hive"), b"12345").unwrap();
        std::fs::write(lib.join("New.hive"), b"1").unwrap();
        assert_eq!(compare(&lib.join("Game.hive"), &card.join("Roms/SNES")), "same");
        assert_eq!(compare(&lib.join("New.hive"), &card.join("Roms/SNES")), "missing");
        let keep = ["Game.hive".to_string()].into_iter().collect();
        assert_eq!(extras(&card.join("Roms/SNES"), &keep).len(), 1);

        let bios = bios_check(&card);
        assert_eq!(bios[0].status, "missing");
        assert_eq!(bios[1].status, "other");
        assert_eq!((bios[2].name, bios[2].status), ("saturn_bios.bin", "missing"));
        std::fs::write(card.join("Bios/mpr-17933.bin"), vec![0u8; 524_288]).unwrap();
        let bios = bios_check(&card);
        assert_eq!((bios[2].name, bios[2].status), ("mpr-17933.bin", "other"));
        let _ = std::fs::remove_dir_all(&d);
    }
}

/// `BEEHIVE_BIOS=/Volumes/CARD cargo test -p beehive-gui -- --ignored --nocapture bios_on_card` (reads only).
#[cfg(test)]
#[test]
#[ignore]
fn bios_on_card() {
    let root = std::env::var("BEEHIVE_BIOS").unwrap_or_default();
    for b in bios_check(Path::new(&root)) {
        println!("{} {} {:?} {} {}", b.name, b.status, b.path, b.size, b.md5);
    }
}
