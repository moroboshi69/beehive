//! Any game Beehive can pack: an MSU-1 (SNES) game, an MSU-MD (Mega Drive) game, a
//! Sega CD game, a PC Engine CD game or a Saturn game (each into a `.hive`, the disc
//! games also into a `.chd`), or a PlayStation, Dreamcast or PSP disc (into a `.chd` only).

use crate::discgame::{self, DiscGame};
use crate::msu::{self, GameProblem, MsuFolder};
use crate::pack::{OutputFormat, PackOptions, PackReport, Progress};
use anyhow::{bail, Context, Result};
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
    /// A Sega Saturn disc.
    Saturn(DiscGame),
    /// A disc that can only become a `.chd`: PlayStation (`.cue`/`.iso`), Dreamcast
    /// (`.gdi`), or a Saturn disc laid out in a way a `.hive` doesn't hold yet.
    ChdOnly(DiscGame),
    /// A PSP disc (`.iso`): only ever made into a DVD `.chd`.
    Psp(crate::psp::PspDisc),
}

/// The error for a disc no part of Beehive is for (an audio CD, another console's disc,
/// a PlayStation disc that is a `.chd` already). Folder scans leave these out quietly.
#[derive(Debug)]
pub struct NotForBeehive(pub String);

impl std::fmt::Display for NotForBeehive {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NotForBeehive {}

impl Game {
    /// Opens one game: an `.msu`, a Mega Drive ROM, a CD image (`.chd`, `.cue`, `.iso` or
    /// `.gdi`: MSU-MD if a ROM of the same name is beside it, otherwise Sega CD, PC Engine
    /// CD, Saturn, PlayStation, Dreamcast or PSP), or a folder holding one game.
    pub fn open(path: &Path) -> Result<Game> {
        if path.is_file() {
            let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
            return match ext.as_str() {
                "msu" => Ok(Game::Msu1(MsuFolder::from_msu(path)?)),
                _ if discgame::is_lone_disc(path) => open_lone_disc(path),
                "chd" | "cue" => Ok(Game::MsuMd(DiscGame::open_md(path)?)),
                e if discgame::ROM_EXTENSIONS.contains(&e) => Ok(Game::MsuMd(DiscGame::open_md(path)?)),
                _ => bail!(
                    "{} is not a folder, an .msu file, a Mega Drive ROM (.md) or a CD image (.chd, .cue, .iso or .gdi)",
                    path.display()
                ),
            };
        }
        let mut games = find_games(path, false)?;
        match games.len() {
            0 => bail!("no MSU-1, MSU-MD, Sega CD, PC Engine CD, Saturn, PlayStation, Dreamcast or PSP game found in {}", path.display()),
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
            Game::MsuMd(g) | Game::SegaCd(g) | Game::PceCd(g) | Game::Saturn(g) | Game::ChdOnly(g) => &g.base_name,
            Game::Psp(p) => &p.base_name,
        }
    }

    /// The disc of a disc game.
    pub fn disc(&self) -> Option<&DiscGame> {
        match self {
            Game::Msu1(_) | Game::Psp(_) => None,
            Game::MsuMd(g) | Game::SegaCd(g) | Game::PceCd(g) | Game::Saturn(g) | Game::ChdOnly(g) => Some(g),
        }
    }

    /// The disc of a disc game, to change.
    pub fn disc_mut(&mut self) -> Option<&mut DiscGame> {
        match self {
            Game::Msu1(_) | Game::Psp(_) => None,
            Game::MsuMd(g) | Game::SegaCd(g) | Game::PceCd(g) | Game::Saturn(g) | Game::ChdOnly(g) => Some(g),
        }
    }

    /// Which disc of a multi-disc game this is, if it's one.
    pub fn set(&self) -> Option<&crate::multidisc::DiscSet> {
        self.disc().and_then(|d| d.set.as_ref())
    }

    /// What the game can be made into, the default first: a `.hive` for every game but
    /// PlayStation and Dreamcast discs, and a `.chd` for every disc game whose
    /// image isn't a `.chd` already.
    pub fn formats(&self) -> Vec<OutputFormat> {
        let chd = matches!(self, Game::Psp(_)) || self.disc().is_some_and(|g| g.toc.format != crate::disc::ImageFormat::Chd);
        let hive = !matches!(self, Game::ChdOnly(_) | Game::Psp(_));
        [(hive, OutputFormat::Hive), (chd, OutputFormat::Chd)]
            .into_iter()
            .filter(|(ok, _)| *ok)
            .map(|(_, f)| f)
            .collect()
    }

    /// The file that stands for the game: its ROM, or a disc game's CD image.
    pub fn main_file(&self) -> &Path {
        match self {
            Game::Msu1(g) => &g.rom,
            Game::MsuMd(g) | Game::SegaCd(g) | Game::PceCd(g) | Game::Saturn(g) | Game::ChdOnly(g) => {
                g.rom.as_deref().unwrap_or(&g.image)
            }
            Game::Psp(p) => &p.image,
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
            Game::MsuMd(g) | Game::SegaCd(g) | Game::PceCd(g) | Game::Saturn(g) | Game::ChdOnly(g) => g
                .rom
                .clone()
                .into_iter()
                .chain(std::iter::once(g.toc.path.clone()))
                .chain(g.toc.files.iter().cloned())
                .collect(),
            Game::Psp(p) => vec![p.image.clone()],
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
            Game::MsuMd(g) | Game::SegaCd(g) | Game::PceCd(g) | Game::Saturn(g) => {
                discgame::pack_disc_game(g, output, opts, progress, cancel)
            }
            Game::ChdOnly(g) => bail!("{} can only be made into a .chd", g.base_name),
            Game::Psp(p) => bail!("{} can only be made into a .chd", p.base_name),
        }
    }

    /// Makes the game into `output` as `format`: a `.hive` ([`Game::pack`]) or a `.chd`
    /// ([`Game::make_chd`]).
    pub fn make(
        &self,
        output: &Path,
        format: OutputFormat,
        opts: &PackOptions,
        progress: &(dyn Fn(Progress) + Sync),
        cancel: &AtomicBool,
    ) -> Result<PackReport> {
        match format {
            OutputFormat::Hive => self.pack(output, opts, progress, cancel),
            OutputFormat::Chd => self.make_chd(output, progress, cancel),
        }
    }

    /// Writes a disc game's CD image as a `.chd` at `output` (read back and checked; see
    /// [`crate::chd_write::write_chd`]). An MSU-MD game's ROM is copied beside it under the
    /// same name, as Genesis Plus GX looks for them in pairs.
    pub fn make_chd(
        &self,
        output: &Path,
        progress: &(dyn Fn(Progress) + Sync),
        cancel: &AtomicBool,
    ) -> Result<PackReport> {
        if let Game::Psp(p) = self {
            progress(Progress::Found {
                rom: p.image.file_name().unwrap_or_default().to_string_lossy().into_owned(),
                tracks: 0,
                has_data: true,
            });
            let packed_bytes = crate::psp::write_dvd_chd(p, output, progress, cancel)?;
            return Ok(PackReport {
                output: output.to_path_buf(),
                original_bytes: p.bytes,
                packed_bytes,
                tracks: 0,
                also_written: Vec::new(),
            });
        }
        let g = match self.disc() {
            Some(g) if self.formats().contains(&OutputFormat::Chd) => g,
            Some(g) => bail!("{} is a .chd already", g.image.display()),
            None => bail!("{} isn't a disc game, so it can't be made into a .chd", self.name()),
        };
        // An MSU-MD ROM goes beside the .chd as `<name of the .chd>.md`.
        let rom_copy = g.rom.as_ref().map(|rom| {
            let ext = rom.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_else(|| "md".into());
            (rom, output.with_extension(ext))
        });
        let same_file = |a: &Path, b: &Path| match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
            (Ok(a), Ok(b)) => a == b,
            _ => false,
        };
        if let Some((rom, dest)) = &rom_copy {
            if dest.exists() && !same_file(rom, dest) && std::fs::read(rom)? != std::fs::read(dest)? {
                bail!("a different ROM named {} is already there", dest.display());
            }
        }
        progress(Progress::Found {
            rom: g.image.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            tracks: g.toc.tracks.len(),
            has_data: g.toc.data_tracks().next().is_some(),
        });
        let r = crate::chd_write::write_chd(&g.toc, output, progress, cancel)?;
        let mut also_written = Vec::new();
        let mut packed_bytes = r.bytes;
        if let Some((rom, dest)) = rom_copy {
            if !dest.exists() {
                std::fs::copy(rom, &dest).with_context(|| format!("can't copy the ROM to {}", dest.display()))?;
            }
            packed_bytes += std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
            also_written.push(dest);
        }
        Ok(PackReport {
            output: output.to_path_buf(),
            original_bytes: g.source_bytes(),
            packed_bytes,
            tracks: g.toc.tracks.len(),
            also_written,
        })
    }
}

/// Opens the game any one of its files belongs to: an `.msu`, ROM, `-N.pcm` track, CD
/// image, or a `.bin` or `.wav` a CUE sheet names.
pub fn open_any_file(path: &Path) -> Result<Game> {
    let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    if matches!(ext.as_str(), "msu" | "chd" | "cue" | "iso" | "gdi") || discgame::ROM_EXTENSIONS.contains(&ext.as_str())
    {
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
        "{} isn't part of a game Beehive can compress (an MSU-1, MSU-MD, Sega CD, PC Engine CD, Saturn, PlayStation, Dreamcast or PSP game)",
        path.file_name().unwrap_or_default().to_string_lossy()
    )
}

/// A CD image with no Mega Drive ROM beside it: a Sega CD, PC Engine CD, PlayStation,
/// Saturn or Dreamcast game. A disc of none of these fails with [`NotForBeehive`].
fn open_lone_disc(path: &Path) -> Result<Game> {
    let is_gdi = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("gdi"));
    // A PSP disc, before it's read as a CD.
    let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    if ext == "iso" && crate::psp::is_psp_iso(path)? {
        return Ok(Game::Psp(crate::psp::PspDisc::open(path)?));
    }
    if ext == "chd" && crate::psp::is_dvd_chd(path) {
        return Err(NotForBeehive(format!("{} is a DVD .chd already; there's nothing more to compress", path.display())).into());
    }
    // The disc is read once, and each console's check looks at what was read.
    let toc = crate::disc::read_image(path)?;
    if !is_gdi {
        let segacd = DiscGame::open_segacd_toc(path, toc.clone());
        if let Ok(g) = segacd {
            return Ok(Game::SegaCd(g));
        }
        match DiscGame::open_pcecd_toc(path, toc.clone()) {
            Ok(g) => return Ok(Game::PceCd(g)),
            Err(e) if format!("{e:#}").contains("isn't a PC Engine CD disc") => {}
            Err(e) => return Err(e),
        }
    }
    let is_chd = toc.format == crate::disc::ImageFormat::Chd;
    if crate::discgame::chd_only_system(&toc)? == Some(crate::manifest::System::Saturn) {
        match DiscGame::open_saturn_toc(path, toc.clone()) {
            Ok(g) => return Ok(Game::Saturn(g)),
            // A layout a .hive doesn't hold yet (a postgap, track 1's stored pregap): a
            // .chd still can, from anything but a .chd.
            Err(e) if is_chd => return Err(NotForBeehive(format!("{e:#}")).into()),
            Err(_) => {}
        }
    }
    match DiscGame::open_chd_only(path, toc)? {
        Some(g) if is_chd => Err(NotForBeehive(format!(
            "{} is a {} .chd already; there's nothing more to compress",
            path.display(),
            crate::discgame::system_name(g.system)
        ))
        .into()),
        Some(g) => Ok(Game::ChdOnly(g)),
        None => Err(NotForBeehive(format!(
            "{} isn't a Sega CD, PC Engine CD, Saturn, PlayStation, Dreamcast or PSP disc",
            path.display()
        ))
        .into()),
    }
}

/// Every game in a folder (and its subfolders, if `recursive`), sorted by path: each
/// `.msu` is an MSU-1 game, each Mega Drive ROM with a `.chd` of the same name is an
/// MSU-MD game, and each other CD image (`.chd`, `.cue`, `.iso`, `.gdi`) that is a Sega CD,
/// PC Engine CD, Saturn, PlayStation, Dreamcast or PSP disc is a game of that console (other
/// discs, and PlayStation, Saturn and Dreamcast `.chd` files, are left out quietly). An image
/// that a `.chd` of the same name stands for, or that is one of a CUE sheet's files, isn't
/// a game of its own. Games that can't be opened are returned as problems.
pub fn find_games(dir: &Path, recursive: bool) -> Result<Vec<std::result::Result<Game, GameProblem>>> {
    find_games_with(dir, recursive, &|_| true)
}

/// [`find_games`], telling `on_dir` each folder it looks in (each is looked in twice: for
/// MSU-1 games, then for disc games); `on_dir` returning false stops the search.
pub fn find_games_with(
    dir: &Path,
    recursive: bool,
    on_dir: &dyn Fn(&Path) -> bool,
) -> Result<Vec<std::result::Result<Game, GameProblem>>> {
    let mut out: Vec<std::result::Result<Game, GameProblem>> =
        msu::find_games_with(dir, recursive, on_dir)?.into_iter().map(|g| g.map(Game::Msu1)).collect();
    let (roms, mut discs, playlists) = disc_files(dir, recursive, on_dir)?;
    // A playlist's discs are opened as its game's discs, not on their own (they're often
    // in a hidden folder, which the search doesn't look in).
    let mut sets: Vec<(PathBuf, Vec<PathBuf>)> = Vec::new();
    for m3u in playlists {
        let Ok(list) = crate::multidisc::read_m3u(&m3u) else { continue };
        // Only playlists of CD images Beehive can compress (not one of .hive files, say).
        let images = |p: &PathBuf| {
            p.extension().is_some_and(|e| crate::disc::IMAGE_EXTENSIONS.iter().any(|x| e.eq_ignore_ascii_case(x)))
        };
        if list.len() < 2 || !list.iter().all(images) {
            continue;
        }
        let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        let listed: HashSet<PathBuf> = list.iter().map(|p| canon(p)).collect();
        discs.retain(|d| !listed.contains(&canon(d)));
        sets.push((m3u, list));
    }
    for rom in roms {
        out.push(
            DiscGame::open_md(&rom).map(Game::MsuMd).map_err(|e| GameProblem { path: rom, message: format!("{e:#}") }),
        );
    }
    for disc in discs {
        if !on_dir(crate::msu::folder_of(&disc)) {
            bail!("stopped");
        }
        match open_lone_disc(&disc) {
            Ok(g) => out.push(Ok(g)),
            // A disc for another console isn't a problem worth showing. (It was read to
            // know that, so it isn't broken.)
            Err(e) if e.downcast_ref::<NotForBeehive>().is_some() => {}
            Err(e) => out.push(Err(GameProblem { path: disc, message: format!("{e:#}") })),
        }
    }
    for (m3u, list) in sets {
        out.extend(open_set(&m3u, list, on_dir)?);
    }
    group_by_name(&mut out);
    out.sort_by(|a, b| key(a).cmp(key(b)));
    Ok(out)
}

/// The discs an `.m3u` lists, as one game's discs. Discs for another console are left out
/// quietly (a playlist of PlayStation `.chd` files has nothing to compress).
pub fn open_playlist(m3u: &Path) -> Result<Vec<std::result::Result<Game, GameProblem>>> {
    let list = crate::multidisc::read_m3u(m3u)?;
    if list.is_empty() {
        bail!("{} lists no discs", m3u.display());
    }
    open_set(m3u, list, &|_| true)
}

fn open_set(
    m3u: &Path,
    list: Vec<PathBuf>,
    on_dir: &dyn Fn(&Path) -> bool,
) -> Result<Vec<std::result::Result<Game, GameProblem>>> {
    let title = m3u.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let count = list.len();
    let mut out = Vec::new();
    for (i, disc) in list.into_iter().enumerate() {
        if !on_dir(crate::msu::folder_of(&disc)) {
            bail!("stopped");
        }
        let set =
            crate::multidisc::DiscSet { title: title.clone(), disc: i + 1, discs: count, m3u: Some(m3u.to_path_buf()) };
        match open_lone_disc(&disc) {
            Ok(mut g) => {
                if let Some(d) = g.disc_mut() {
                    d.set = Some(set);
                }
                out.push(Ok(g));
            }
            Err(e) if e.downcast_ref::<NotForBeehive>().is_some() => {}
            Err(e) => out.push(Err(GameProblem { path: disc, message: format!("{e:#}") })),
        }
    }
    Ok(out)
}

/// Discs named "Game (Disc 1)", "Game (Disc 2)"… in one folder, for one console, with no
/// playlist, are made one game's discs.
fn group_by_name(games: &mut [std::result::Result<Game, GameProblem>]) {
    use std::collections::HashMap;
    let mut groups: HashMap<(PathBuf, String, String), Vec<(usize, usize)>> = HashMap::new();
    for (i, g) in games.iter().enumerate() {
        let Ok(g) = g else { continue };
        if matches!(g, Game::MsuMd(_)) {
            continue;
        }
        let Some(d) = g.disc() else { continue };
        if d.set.is_some() {
            continue;
        }
        let Some((name, n)) = crate::multidisc::disc_number(&d.base_name) else { continue };
        groups
            .entry((crate::msu::folder_of(&d.image).to_path_buf(), name, format!("{:?}", d.system)))
            .or_default()
            .push((i, n));
    }
    for ((_, title, _), mut members) in groups {
        members.sort_by_key(|&(_, n)| n);
        // Disc 1, 2, 3…: one of each, none missing.
        if members.len() < 2 || members.iter().enumerate().any(|(k, &(_, n))| n != k + 1) {
            continue;
        }
        let count = members.len();
        for (i, n) in members {
            if let Ok(g) = &mut games[i] {
                if let Some(d) = g.disc_mut() {
                    d.set = Some(crate::multidisc::DiscSet { title: title.clone(), disc: n, discs: count, m3u: None });
                }
            }
        }
    }
}

fn key(g: &std::result::Result<Game, GameProblem>) -> &Path {
    match g {
        Ok(Game::Msu1(f)) => f.data.as_deref().unwrap_or(&f.rom),
        Ok(g @ (Game::MsuMd(_) | Game::SegaCd(_) | Game::PceCd(_) | Game::Saturn(_) | Game::ChdOnly(_) | Game::Psp(_))) => g.main_file(),
        Err(p) => &p.path,
    }
}

/// MSU-MD ROMs (with a CD image beside them), CD images with no ROM beside them (leaving
/// out a `.cue` or `.iso` beside a `.chd` of the same name and the files a CUE sheet
/// names), and `.m3u` playlists.
#[allow(clippy::type_complexity)]
fn disc_files(
    dir: &Path,
    recursive: bool,
    on_dir: &dyn Fn(&Path) -> bool,
) -> Result<(Vec<PathBuf>, Vec<PathBuf>, Vec<PathBuf>)> {
    let mut roms = Vec::new();
    let mut playlists = Vec::new();
    let mut discs = Vec::new();
    let mut used: HashSet<PathBuf> = HashSet::new();
    let mut dirs = vec![dir.to_path_buf()];
    let ext_of = |p: &Path| p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let stem_of = |p: &Path| p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    while let Some(d) = dirs.pop() {
        if !on_dir(&d) {
            bail!("stopped");
        }
        let Ok(entries) = std::fs::read_dir(&d) else {
            continue;
        };
        // The folder is listed once; "is there a Game.chd beside Game.md?" is then a
        // lookup in this list, not another read of the folder.
        let mut files = Vec::new();
        for e in entries.flatten() {
            let path = e.path();
            if path.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')) {
                continue;
            }
            let Ok(kind) = e.file_type() else { continue };
            let (is_dir, is_file) =
                if kind.is_symlink() { (path.is_dir(), path.is_file()) } else { (kind.is_dir(), kind.is_file()) };
            if is_dir {
                if recursive {
                    dirs.push(path);
                }
            } else if is_file {
                files.push(path);
            }
        }
        let names: HashSet<(String, String)> = files.iter().map(|p| (stem_of(p), ext_of(p))).collect();
        let beside = |stem: &str, ext: &str| names.contains(&(stem.to_string(), ext.to_string()));
        for path in files {
            let (stem, ext) = (stem_of(&path), ext_of(&path));
            if ext == "m3u" {
                playlists.push(path);
                continue;
            }
            if discgame::ROM_EXTENSIONS.contains(&ext.as_str()) && (beside(&stem, "chd") || beside(&stem, "cue")) {
                roms.push(path);
            } else if crate::disc::IMAGE_EXTENSIONS.contains(&ext.as_str())
                && !discgame::ROM_EXTENSIONS.iter().any(|e| beside(&stem, e))
            {
                if ext == "cue" {
                    used.extend(crate::disc::cue_files(&path));
                }
                if ext == "gdi" {
                    used.extend(crate::disc::gdi_files(&path));
                }
                if ext != "chd" && beside(&stem, "chd") {
                    continue;
                }
                discs.push(path);
            }
        }
    }
    discs.retain(|p| !used.contains(p));
    Ok((roms, discs, playlists))
}
