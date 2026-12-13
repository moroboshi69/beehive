//! Any game Beehive can pack: an MSU-1 (SNES) game or an MSU-MD (Mega Drive) game.

use crate::msu::{self, GameProblem, MsuFolder};
use crate::msumd::{self, MdGame};
use crate::pack::{PackOptions, PackReport, Progress};
use anyhow::{bail, Result};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

#[derive(Debug, Clone)]
pub enum Game {
    Msu1(MsuFolder),
    MsuMd(MdGame),
}

impl Game {
    /// Opens one game: an `.msu`, a Mega Drive ROM or `.chd`, or a folder holding one game.
    pub fn open(path: &Path) -> Result<Game> {
        if path.is_file() {
            let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
            return match ext.as_str() {
                "msu" => Ok(Game::Msu1(MsuFolder::from_msu(path)?)),
                "chd" => Ok(Game::MsuMd(MdGame::open(path)?)),
                e if msumd::ROM_EXTENSIONS.contains(&e) => Ok(Game::MsuMd(MdGame::open(path)?)),
                _ => bail!("{} is not a folder, an .msu file, a Mega Drive ROM (.md) or a .chd", path.display()),
            };
        }
        let mut games = find_games(path, false)?;
        match games.len() {
            0 => bail!("no MSU-1 or MSU-MD game found in {}", path.display()),
            1 => games.remove(0).map_err(|p| anyhow::anyhow!("{}", p.message)),
            n => bail!("{} holds {n} games; pass one game's .msu or .md file instead", path.display()),
        }
    }

    /// The game's name (its files' common name).
    pub fn name(&self) -> &str {
        match self {
            Game::Msu1(g) => &g.base_name,
            Game::MsuMd(g) => &g.base_name,
        }
    }

    pub fn rom(&self) -> &Path {
        match self {
            Game::Msu1(g) => &g.rom,
            Game::MsuMd(g) => &g.rom,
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
            Game::MsuMd(g) => msumd::pack_md_game(g, output, opts, progress, cancel),
        }
    }
}

/// Every game in a folder (and its subfolders, if `recursive`), sorted by path: each
/// `.msu` is an MSU-1 game, and each Mega Drive ROM with a `.chd` of the same name is an
/// MSU-MD game. Games that can't be opened are returned as problems.
pub fn find_games(dir: &Path, recursive: bool) -> Result<Vec<std::result::Result<Game, GameProblem>>> {
    let mut out: Vec<std::result::Result<Game, GameProblem>> = msu::find_games(dir, recursive)?
        .into_iter()
        .map(|g| g.map(Game::Msu1))
        .collect();
    for rom in md_roms(dir, recursive) {
        out.push(MdGame::open(&rom).map(Game::MsuMd).map_err(|e| GameProblem { path: rom, message: format!("{e:#}") }));
    }
    out.sort_by(|a, b| key(a).cmp(key(b)));
    Ok(out)
}

fn key(g: &std::result::Result<Game, GameProblem>) -> &Path {
    match g {
        Ok(Game::Msu1(f)) => f.data.as_deref().unwrap_or(&f.rom),
        Ok(Game::MsuMd(m)) => &m.rom,
        Err(p) => &p.path,
    }
}

fn md_roms(dir: &Path, recursive: bool) -> Vec<PathBuf> {
    let mut roms = Vec::new();
    let mut dirs = vec![dir.to_path_buf()];
    while let Some(d) = dirs.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else { continue };
        for path in entries.filter_map(|e| e.ok().map(|e| e.path())) {
            let hidden = path.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.'));
            if hidden {
                continue;
            }
            if path.is_dir() {
                if recursive {
                    dirs.push(path);
                }
            } else if msumd::is_md_rom(&path) {
                roms.push(path);
            }
        }
    }
    roms
}
