//! Any game Beehive can pack: an MSU-1 (SNES) game, an MSU-MD (Mega Drive) game, a
//! Sega CD game or a PC Engine CD game.

use crate::discgame::{self, DiscGame};
use crate::msu::{self, GameProblem, MsuFolder};
use crate::pack::{PackOptions, PackReport, Progress};
use anyhow::{bail, Result};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

#[derive(Debug, Clone)]
pub enum Game {
    Msu1(MsuFolder),
    /// A Mega Drive cartridge with a CD image of music.
    MsuMd(DiscGame),
    /// A Sega CD disc.
    SegaCd(DiscGame),
    /// A PC Engine CD (TurboGrafx-CD) disc.
    PceCd(DiscGame),
}

impl Game {
    /// Opens one game: an `.msu`, a Mega Drive ROM, a CD image (`.chd`, `.cue` or `.iso`:
    /// MSU-MD if a ROM of the same name is beside it, otherwise Sega CD or PC Engine CD),
    /// or a folder holding one game.
    pub fn open(path: &Path) -> Result<Game> {
        if path.is_file() {
            let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
            return match ext.as_str() {
                "msu" => Ok(Game::Msu1(MsuFolder::from_msu(path)?)),
                _ if discgame::is_lone_disc(path) => open_lone_disc(path),
                "chd" | "cue" => Ok(Game::MsuMd(DiscGame::open_md(path)?)),
                e if discgame::ROM_EXTENSIONS.contains(&e) => Ok(Game::MsuMd(DiscGame::open_md(path)?)),
                _ => bail!(
                    "{} is not a folder, an .msu file, a Mega Drive ROM (.md) or a CD image (.chd, .cue or .iso)",
                    path.display()
                ),
            };
        }
        let mut games = find_games(path, false)?;
        match games.len() {
            0 => bail!("no MSU-1, MSU-MD, Sega CD or PC Engine CD game found in {}", path.display()),
            1 => games.remove(0).map_err(|p| anyhow::anyhow!("{}", p.message)),
            n => {
                bail!("{} holds {n} games; pass one game's .msu, .md, .chd, .cue or .iso file instead", path.display())
            }
        }
    }

    /// The game's name (its files' common name).
    pub fn name(&self) -> &str {
        match self {
            Game::Msu1(g) => &g.base_name,
            Game::MsuMd(g) | Game::SegaCd(g) | Game::PceCd(g) => &g.base_name,
        }
    }

    /// The file that stands for the game: its ROM, or a disc game's CD image.
    pub fn main_file(&self) -> &Path {
        match self {
            Game::Msu1(g) => &g.rom,
            Game::MsuMd(g) | Game::SegaCd(g) | Game::PceCd(g) => g.rom.as_deref().unwrap_or(&g.image),
        }
    }

    /// Every file the game is made of: ROM, data file and tracks, or the CD image and the
    /// files a CUE sheet names.
    pub fn files(&self) -> Vec<PathBuf> {
        match self {
            Game::Msu1(g) => std::iter::once(g.rom.clone())
                .chain(g.data.clone())
                .chain(g.tracks.iter().map(|(_, p)| p.clone()))
                .collect(),
            Game::MsuMd(g) | Game::SegaCd(g) | Game::PceCd(g) => g
                .rom
                .clone()
                .into_iter()
                .chain(std::iter::once(g.toc.path.clone()))
                .chain(g.toc.files.iter().cloned())
                .collect(),
        }
    }

    /// Packs the game into `output`; see [`crate::pack::pack_game`].
    pub fn pack(
        &self,
        output: &Path,
        opts: &PackOptions,
        progress: &(dyn Fn(Progress) + Sync),
        cancel: &AtomicBool,
    ) -> Result<PackReport> {
        match self {
            Game::Msu1(g) => crate::pack::pack_game(g, output, opts, progress, cancel),
            Game::MsuMd(g) | Game::SegaCd(g) | Game::PceCd(g) => {
                discgame::pack_disc_game(g, output, opts, progress, cancel)
            }
        }
    }
}

/// Opens the game any one of its files belongs to: an `.msu`, ROM, `-N.pcm` track, CD
/// image, or a `.bin` or `.wav` a CUE sheet names.
pub fn open_any_file(path: &Path) -> Result<Game> {
    let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    if matches!(ext.as_str(), "msu" | "chd" | "cue" | "iso") || discgame::ROM_EXTENSIONS.contains(&ext.as_str()) {
        return Game::open(path);
    }
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let want = canon(path);
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    for g in find_games(dir, false)?.into_iter().flatten() {
        if g.files().iter().any(|f| canon(f) == want) {
            return Ok(g);
        }
    }
    bail!(
        "{} isn't part of a game Beehive can compress (an MSU-1, MSU-MD, Sega CD or PC Engine CD game)",
        path.file_name().unwrap_or_default().to_string_lossy()
    )
}

/// A CD image with no Mega Drive ROM beside it: a Sega CD or a PC Engine CD game.
fn open_lone_disc(path: &Path) -> Result<Game> {
    let segacd = DiscGame::open_segacd(path);
    if let Ok(g) = segacd {
        return Ok(Game::SegaCd(g));
    }
    match DiscGame::open_pcecd(path) {
        Ok(g) => Ok(Game::PceCd(g)),
        Err(e) if format!("{e:#}").contains("isn't a PC Engine CD disc") => {
            bail!("{} isn't a Sega CD or PC Engine CD disc", path.display())
        }
        Err(e) => Err(e),
    }
}

/// Every game in a folder (and its subfolders, if `recursive`), sorted by path: each
/// `.msu` is an MSU-1 game, each Mega Drive ROM with a `.chd` of the same name is an
/// MSU-MD game, and each other CD image (`.chd`, `.cue`, `.iso`) that is a Sega CD or PC
/// Engine CD disc is a game of that console (other discs are left out quietly). An image
/// that a `.chd` of the same name stands for, or that is one of a CUE sheet's files, isn't
/// a game of its own. Games that can't be opened are returned as problems.
pub fn find_games(dir: &Path, recursive: bool) -> Result<Vec<std::result::Result<Game, GameProblem>>> {
    let mut out: Vec<std::result::Result<Game, GameProblem>> =
        msu::find_games(dir, recursive)?.into_iter().map(|g| g.map(Game::Msu1)).collect();
    let (roms, discs) = disc_files(dir, recursive);
    for rom in roms {
        out.push(
            DiscGame::open_md(&rom).map(Game::MsuMd).map_err(|e| GameProblem { path: rom, message: format!("{e:#}") }),
        );
    }
    for disc in discs {
        match open_lone_disc(&disc) {
            Ok(g) => out.push(Ok(g)),
            // A disc for another console isn't a problem worth showing.
            Err(e) if format!("{e:#}").contains("isn't a Sega CD or PC Engine CD disc") && !looks_broken(&disc) => {}
            Err(e) => out.push(Err(GameProblem { path: disc, message: format!("{e:#}") })),
        }
    }
    out.sort_by(|a, b| key(a).cmp(key(b)));
    Ok(out)
}

fn key(g: &std::result::Result<Game, GameProblem>) -> &Path {
    match g {
        Ok(Game::Msu1(f)) => f.data.as_deref().unwrap_or(&f.rom),
        Ok(g @ (Game::MsuMd(_) | Game::SegaCd(_) | Game::PceCd(_))) => g.main_file(),
        Err(p) => &p.path,
    }
}

/// A CD image that can't even be read (rather than one for another console).
fn looks_broken(image: &Path) -> bool {
    crate::disc::read_image(image).is_err()
}

/// MSU-MD ROMs (with a CD image beside them), and CD images with no ROM beside them,
/// leaving out a `.cue` or `.iso` beside a `.chd` of the same name and the files a CUE
/// sheet names.
fn disc_files(dir: &Path, recursive: bool) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut roms = Vec::new();
    let mut discs = Vec::new();
    let mut used: HashSet<PathBuf> = HashSet::new();
    let mut dirs = vec![dir.to_path_buf()];
    while let Some(d) = dirs.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else {
            continue;
        };
        for path in entries.filter_map(|e| e.ok().map(|e| e.path())) {
            let hidden = path.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.'));
            if hidden {
                continue;
            }
            if path.is_dir() {
                if recursive {
                    dirs.push(path);
                }
            } else if discgame::is_md_rom(&path) {
                roms.push(path);
            } else if discgame::is_lone_disc(&path) {
                let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
                if ext == "cue" {
                    used.extend(crate::disc::cue_files(&path));
                }
                let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                if ext != "chd" && discgame::sibling(&d, &stem, "chd").is_some() {
                    continue;
                }
                discs.push(path);
            }
        }
    }
    discs.retain(|p| !used.contains(p));
    (roms, discs)
}
