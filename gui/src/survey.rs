//! Settings › Folders › Find folders: which folder on a handheld's card each `.hive`
//! system's games belong in, worked out only from what is on the card. Nothing is
//! assumed about the card's system or its usual folder names: a folder counts for a
//! system only by what it holds, strongest evidence first:
//!
//! 1. `.hive` files (each pack's table of contents names its system);
//! 2. CD images whose boot sector is a Sega CD's or a PC Engine CD's;
//! 3. ROMs: `.sfc`/`.smc` (SNES), `.md`/`.gen`/`.smd` (Mega Drive);
//! 4. its name alone (`Sega CD`, `SFC`…), only for a folder holding none of the above.
//!
//! The roms folder is the folder (the one picked, or one a few levels under it) whose
//! subfolders most look like system folders by those same tests.

use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The `.hive` systems, in the order the window lists them.
pub const SYSTEMS: [&str; 4] = ["snes", "megadrive", "megacd", "pcecd"];

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    /// The folder's name in the roms folder.
    pub folder: String,
    /// Why it counts, in words ("412 SNES ROMs").
    pub evidence: String,
    /// 4 `.hive` files, 3 CD images read, 2 ROMs, 1 name only.
    pub strength: u8,
    /// How many files back it up (0 for a name).
    pub count: usize,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SystemFolders {
    pub system: String,
    /// Best first.
    pub candidates: Vec<Candidate>,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Survey {
    /// The roms folder.
    pub root: String,
    pub systems: Vec<SystemFolders>,
    /// Every folder in the roms folder, to choose from by hand.
    pub folders: Vec<String>,
    /// Other folders that looked like roms folders, with how many system folders each has.
    pub other_roots: Vec<(String, usize)>,
}

/// Names a system's folder goes by (lower case), for the weakest evidence.
pub fn names(system: &str) -> &'static [&'static str] {
    match system {
        "snes" => &[
            "snes",
            "sfc",
            "supernintendo",
            "super nintendo",
            "superfamicom",
            "super famicom",
            "snes-msu1",
            "snes_msu1",
            "msu1",
            "msu-1",
        ],
        "megadrive" => {
            &["megadrive", "mega drive", "genesis", "sega genesis", "md", "gen", "megadrive-genesis", "msu-md", "msumd"]
        }
        "megacd" => &["segacd", "sega cd", "megacd", "mega cd", "mega-cd", "sega-cd", "mcd", "scd"],
        "pcecd" => &[
            "pcenginecd",
            "pc engine cd",
            "pcecd",
            "pce-cd",
            "tg16cd",
            "tgcd",
            "tg-cd",
            "turbografxcd",
            "turbografx-cd",
            "turbografx cd",
            "turbografx-16 cd",
        ],
        _ => &[],
    }
}

/// The system a folder name stands for: the whole name, or a tag in brackets at its end
/// ("Super Nintendo Entertainment System (SFC)").
fn system_by_name(folder: &str) -> Option<&'static str> {
    let lower = folder.trim().to_lowercase();
    let tag = lower.rfind('(').and_then(|i| lower[i + 1..].strip_suffix(')')).map(str::trim);
    SYSTEMS.into_iter().find(|s| names(s).iter().any(|n| *n == lower || Some(*n) == tag))
}

fn ext(p: &Path) -> String {
    p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}

fn hidden(p: &Path) -> bool {
    p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.'))
}

/// The files in a folder and in the folders inside it (MSU-1 games are often a folder
/// each), at most `limit` of them.
fn files_in(dir: &Path, limit: usize) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut dirs = vec![(dir.to_path_buf(), 0)];
    while let Some((d, depth)) = dirs.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if hidden(&p) {
                continue;
            }
            match e.file_type() {
                Ok(t) if t.is_dir() && depth == 0 => dirs.push((p, 1)),
                Ok(t) if t.is_file() => out.push(p),
                _ => {}
            }
            if out.len() >= limit {
                return out;
            }
        }
    }
    out
}

fn plural(n: usize, one: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {one}s")
    }
}

/// The files directly in a folder, at most `limit` of them.
fn top_files(dir: &Path, limit: usize) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.file_type().is_ok_and(|t| t.is_file()) && !hidden(&e.path()))
                .take(limit)
                .map(|e| e.path())
                .collect()
        })
        .unwrap_or_default()
}

/// What a folder holds, as evidence for one system (the strongest found), if any.
fn identify(dir: &Path, read_discs: bool) -> Option<(&'static str, Candidate)> {
    let folder = dir.file_name()?.to_string_lossy().into_owned();
    let files = files_in(dir, 5000);
    let cand = |system, evidence: String, strength, count| {
        Some((system, Candidate { folder: folder.clone(), evidence, strength, count }))
    };

    // 1. .hive files say which system they're for.
    let hives: Vec<&PathBuf> = files.iter().filter(|p| ext(p) == "hive").collect();
    if !hives.is_empty() {
        let mut by: HashMap<&'static str, usize> = HashMap::new();
        for h in hives.iter().take(if read_discs { 5 } else { 1 }) {
            if let Ok(m) = beehive::hive::manifest(h) {
                *by.entry(crate::system_id(m.system)).or_default() += 1;
            }
        }
        if let Some((sys, _)) = by.into_iter().max_by_key(|(_, n)| *n) {
            if SYSTEMS.contains(&sys) {
                let kind = match sys {
                    "snes" => "MSU-1",
                    "megadrive" => "MSU-MD",
                    "megacd" => "Sega CD",
                    _ => "PC Engine CD",
                };
                return cand(sys, plural(hives.len(), &format!("{kind} .hive file")), 4, hives.len());
            }
        }
    }

    // 2. CD images: their boot sector tells a Sega CD from a PC Engine CD. (Reading one
    // costs a little; while looking for the roms folder only names and ROMs are used.)
    // A disc with a Mega Drive ROM of the same name beside it is an MSU-MD game's music
    // (its ROM counts, below), not a Sega CD game.
    let roms: std::collections::HashSet<PathBuf> = files
        .iter()
        .filter(|p| matches!(ext(p).as_str(), "md" | "gen" | "smd"))
        .map(|p| p.with_extension(""))
        .collect();
    let images: Vec<&PathBuf> = files
        .iter()
        .filter(|p| matches!(ext(p).as_str(), "chd" | "cue") && !roms.contains(&p.with_extension("")))
        .collect();
    if read_discs && !images.is_empty() {
        for img in images.iter().take(3) {
            let Ok(toc) = beehive::disc::read_image(img) else { continue };
            let name = img.file_name().unwrap_or_default().to_string_lossy().into_owned();
            if beehive::discgame::DiscGame::open_segacd_toc(img, toc.clone()).is_ok() {
                return cand("megacd", format!("Sega CD discs (read {name})"), 3, images.len());
            }
            match beehive::discgame::DiscGame::open_pcecd_toc(img, toc) {
                Ok(_) => return cand("pcecd", format!("PC Engine CD discs (read {name})"), 3, images.len()),
                Err(e) if !format!("{e:#}").contains("isn't a PC Engine CD disc") => {
                    return cand("pcecd", format!("PC Engine CD discs (read {name})"), 3, images.len())
                }
                Err(_) => {}
            }
        }
    }

    // 3. ROMs.
    let snes = files.iter().filter(|p| matches!(ext(p).as_str(), "sfc" | "smc")).count();
    let md = files.iter().filter(|p| matches!(ext(p).as_str(), "md" | "gen" | "smd")).count();
    if snes > 0 || md > 0 {
        return if snes >= md {
            cand("snes", plural(snes, "SNES ROM"), 2, snes)
        } else {
            cand("megadrive", plural(md, "Mega Drive ROM"), 2, md)
        };
    }

    // 4. Its name, for a folder that holds nothing above.
    let sys = system_by_name(&folder)?;
    cand(sys, "its name only".into(), 1, 0)
}

fn subfolders(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()) && !hidden(&e.path()))
                .map(|e| e.path())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

/// How many of a folder's subfolders look like one of the `.hive` systems' folders, by
/// their names and the ROMs and packs in them (no disc is read).
fn score(dir: &Path) -> usize {
    subfolders(dir)
        .iter()
        .filter(|d| system_by_name(&d.file_name().unwrap_or_default().to_string_lossy()).is_some() || quick(d))
        .count()
}

/// A quick look into a folder: SNES or Mega Drive ROMs, or `.hive` files, among its first
/// files.
fn quick(dir: &Path) -> bool {
    top_files(dir, 200).iter().any(|p| matches!(ext(p).as_str(), "sfc" | "smc" | "md" | "gen" | "smd" | "hive"))
}

/// Looks for the roms folder in `picked` and up to three levels under it (or takes
/// `picked` as it is, with `exact`), then which of its folders fits each system.
pub fn survey(picked: &Path, exact: bool) -> Option<Survey> {
    let mut roots: Vec<(PathBuf, usize, usize)> = Vec::new(); // (folder, score, depth)
    if exact {
        roots.push((picked.to_path_buf(), score(picked), 0));
    } else {
        let mut stack = vec![(picked.to_path_buf(), 0usize)];
        while let Some((d, depth)) = stack.pop() {
            let s = score(&d);
            // Two system folders make a roms folder; its own folders are systems, so
            // there's no need to look further down.
            if s >= 2 || (s >= 1 && d == picked) {
                roots.push((d, s, depth));
                continue;
            }
            if depth < 3 {
                for sub in subfolders(&d) {
                    stack.push((sub, depth + 1));
                }
            }
        }
    }
    // The most system folders, then the shallowest.
    roots.sort_by(|a, b| b.1.cmp(&a.1).then(a.2.cmp(&b.2)).then(a.0.cmp(&b.0)));
    let (root, _, _) = roots.first().cloned()?;
    if roots[0].1 == 0 {
        return None;
    }

    let mut found: HashMap<&'static str, Vec<Candidate>> = HashMap::new();
    let folders = subfolders(&root);
    for d in &folders {
        if let Some((sys, c)) = identify(d, true) {
            found.entry(sys).or_default().push(c);
        }
    }
    let systems = SYSTEMS
        .iter()
        .map(|s| {
            let mut candidates = found.remove(s).unwrap_or_default();
            candidates.sort_by(|a, b| b.strength.cmp(&a.strength).then(b.count.cmp(&a.count)));
            SystemFolders { system: s.to_string(), candidates }
        })
        .collect();
    Some(Survey {
        root: root.to_string_lossy().into_owned(),
        systems,
        folders: folders.iter().map(|d| d.file_name().unwrap_or_default().to_string_lossy().into_owned()).collect(),
        other_roots: roots[1..].iter().map(|(p, s, _)| (p.to_string_lossy().into_owned(), *s)).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../packager/tests/fixtures").join(name)
    }

    /// The roms folder is found a few levels down; each folder counts by what it holds
    /// (a disc read, a ROM, a .hive), and by its name only when it holds nothing.
    #[test]
    fn folders_are_found_by_what_they_hold() {
        let card = std::env::temp_dir().join(format!("beehive-survey-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&card);
        let roms = card.join("userdata/roms");
        for d in ["Super Nintendo (SFC)", "Genesis", "MD", "Discs A", "Discs B", "psx", "CD", "Empty", "MSU-MD games"] {
            std::fs::create_dir_all(roms.join(d)).unwrap();
        }
        std::fs::create_dir_all(card.join("Music/albums")).unwrap();
        std::fs::write(roms.join("Super Nintendo (SFC)/Game.sfc"), b"x").unwrap();
        std::fs::create_dir_all(roms.join("Genesis/Some Game")).unwrap();
        std::fs::write(roms.join("Genesis/Some Game/Some Game.md"), b"x").unwrap();
        std::fs::copy(fixture("test-segacd.chd"), roms.join("Discs A/Game.chd")).unwrap();
        std::fs::copy(fixture("test-pcecd.chd"), roms.join("Discs B/Game.chd")).unwrap();
        // An audio CD is no console's; an MSU-MD game's disc (Sega CD header and all) is
        // the Mega Drive's, by its ROM.
        std::fs::copy(fixture("test-disc-audio.chd"), roms.join("psx/Game.chd")).unwrap();
        std::fs::write(roms.join("MSU-MD games/Game.md"), b"x").unwrap();
        std::fs::copy(fixture("test-disc.chd"), roms.join("MSU-MD games/Game.chd")).unwrap();
        // A .hive says it's Sega CD, whatever its folder is called.
        let game = beehive::game::Game::open(&fixture("test-segacd.chd")).unwrap();
        let opts = beehive::pack::PackOptions {
            preset: beehive::pack::Preset::Small,
            audio: None,
            data: beehive::manifest::DataCodec::ZstdSeekable,
            zstd_level: 3,
            title: None,
        };
        game.pack(&roms.join("CD/Game.hive"), &opts, &|_| {}, &std::sync::atomic::AtomicBool::new(false)).unwrap();

        let s = survey(&card, false).expect("a roms folder");
        assert_eq!(s.root, roms.to_string_lossy());
        let best = |sys: &str| {
            let f = s.systems.iter().find(|f| f.system == sys).unwrap();
            f.candidates.iter().map(|c| (c.folder.clone(), c.strength)).collect::<Vec<_>>()
        };
        assert_eq!(best("snes"), vec![("Super Nintendo (SFC)".into(), 2)]);
        // A folder of ROMs before one that only has the name.
        assert_eq!(best("megadrive"), vec![("Genesis".into(), 2), ("MSU-MD games".into(), 2), ("MD".into(), 1)]);
        assert_eq!(best("megacd"), vec![("CD".into(), 4), ("Discs A".into(), 3)]);
        assert_eq!(best("pcecd"), vec![("Discs B".into(), 3)]);
        assert!(s.folders.contains(&"Empty".to_string()));
        let _ = std::fs::remove_dir_all(&card);
    }

    #[test]
    fn names_with_tags() {
        assert_eq!(system_by_name("Sega CD"), Some("megacd"));
        assert_eq!(system_by_name("Super Nintendo Entertainment System (SFC)"), Some("snes"));
        assert_eq!(system_by_name("TurboGrafx-CD"), Some("pcecd"));
        assert_eq!(system_by_name("PCE"), None);
    }
}

/// Prints what Find folders makes of real cards, read only:
/// `BEEHIVE_SURVEY="/Volumes/A:/Volumes/B" cargo test -p beehive-gui -- --ignored --nocapture survey_cards`
#[cfg(test)]
#[test]
#[ignore]
fn survey_cards() {
    for p in std::env::var("BEEHIVE_SURVEY").unwrap_or_default().split(':').filter(|p| !p.is_empty()) {
        let t = std::time::Instant::now();
        match survey(Path::new(p), false) {
            None => println!("== {p}: no roms folder found ({:.1}s)", t.elapsed().as_secs_f64()),
            Some(s) => {
                println!("== {p} ({:.1}s)\n   roms folder: {}", t.elapsed().as_secs_f64(), s.root);
                for f in &s.systems {
                    let c: Vec<String> =
                        f.candidates.iter().map(|c| format!("{} [{}]", c.folder, c.evidence)).collect();
                    println!("   {:10} {}", f.system, if c.is_empty() { "not found".into() } else { c.join("  |  ") });
                }
                if !s.other_roots.is_empty() {
                    println!("   also: {:?}", s.other_roots);
                }
            }
        }
    }
}
