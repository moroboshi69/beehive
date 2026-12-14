//! Reading an ordinary MSU-1 game folder: `game.sfc`, `game.msu`, `game-N.pcm`.

use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};

/// Bytes per sample frame: 2 channels × 16 bits.
pub const FRAME_BYTES: usize = 4;
pub const SAMPLE_RATE: u32 = 44_100;
pub const CHANNELS: u8 = 2;
const PCM_MAGIC: &[u8; 4] = b"MSU1";
const PCM_HEADER: usize = 8;

/// A folder holding one MSU-1 game.
#[derive(Debug, Clone)]
pub struct MsuFolder {
    /// File name shared by every file, e.g. `game` for `game.sfc`.
    pub base_name: String,
    pub rom: PathBuf,
    pub data: Option<PathBuf>,
    /// Tracks sorted by number.
    pub tracks: Vec<(u16, PathBuf)>,
    /// Things worth telling the user that don't stop packing.
    pub warnings: Vec<String>,
}

impl MsuFolder {
    /// Opens one game: an `.msu` file, or a folder holding exactly one game.
    pub fn open(path: &Path) -> Result<Self> {
        if path.is_file() {
            let is_msu = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("msu"));
            if !is_msu {
                bail!("{} is not a folder or an .msu file", path.display());
            }
            return Self::from_msu(path);
        }
        let mut games = find_games(path, false)?;
        match games.len() {
            0 => bail!("no MSU-1 game found in {}", path.display()),
            1 => games.remove(0).map_err(|p| anyhow::anyhow!("{}", p.message)),
            n => bail!("{} holds {n} MSU-1 games; pass one of their .msu files instead", path.display()),
        }
    }

    /// Kept for callers of the old name: same as [`MsuFolder::open`].
    pub fn scan(dir: &Path) -> Result<Self> {
        Self::open(dir)
    }

    /// The game an `.msu` file belongs to: `name.msu`, `name.sfc` (or `.smc`) and
    /// `name-N.pcm`, all in the same folder.
    pub fn from_msu(msu: &Path) -> Result<Self> {
        let dir = folder_of(msu);
        let base_name = msu
            .file_stem()
            .with_context(|| format!("{} has no file name", msu.display()))?
            .to_string_lossy()
            .into_owned();
        let files = list_files(dir)?;
        let rom = files
            .iter()
            .find(|p| {
                let name = p.file_name().unwrap().to_string_lossy();
                ["sfc", "smc"].iter().any(|ext| name.eq_ignore_ascii_case(&format!("{base_name}.{ext}")))
            })
            .cloned()
            .with_context(|| format!("no ROM named \"{base_name}.sfc\" or \"{base_name}.smc\" next to it"))?;
        Ok(Self::assemble(base_name, rom, Some(msu.to_path_buf()), &files))
    }

    /// Collects the data file and tracks belonging to `base_name` among `files`.
    fn assemble(base_name: String, rom: PathBuf, data: Option<PathBuf>, files: &[PathBuf]) -> Self {
        let mut data = data;
        let mut tracks = Vec::new();
        let mut warnings = Vec::new();
        let prefix = format!("{base_name}-");
        for path in files {
            let name = path.file_name().unwrap().to_string_lossy();
            let Some(stem) = name.strip_suffix(".pcm").or_else(|| name.strip_suffix(".PCM")) else {
                if data.is_none() && name.eq_ignore_ascii_case(&format!("{base_name}.msu")) {
                    data = Some(path.clone());
                }
                continue;
            };
            let Some(num) = stem.strip_prefix(&prefix) else { continue };
            match num.parse::<u16>() {
                Ok(n) => tracks.push((n, path.clone())),
                Err(_) => warnings.push(format!("skipping {name}: not a valid track number")),
            }
        }
        tracks.sort_by_key(|(n, _)| *n);
        Self { base_name, rom, data, tracks, warnings }
    }
}

/// A game that couldn't be opened, with why.
#[derive(Debug, Clone)]
pub struct GameProblem {
    pub path: PathBuf,
    pub message: String,
}

/// Every MSU-1 game in a folder (and its subfolders, if `recursive`), sorted by path.
///
/// Each `.msu` file is one game. A folder with no `.msu` but exactly one ROM and some
/// `-N.pcm` tracks for it is also taken as a game, since a few releases ship without
/// the (often empty) `.msu`. A game that can't be opened is returned as a problem.
pub fn find_games(dir: &Path, recursive: bool) -> Result<Vec<std::result::Result<MsuFolder, GameProblem>>> {
    find_games_with(dir, recursive, &|_| true)
}

/// [`find_games`], telling `on_dir` each folder it looks in; `on_dir` returning false
/// stops the search (an error saying so).
pub fn find_games_with(
    dir: &Path,
    recursive: bool,
    on_dir: &dyn Fn(&Path) -> bool,
) -> Result<Vec<std::result::Result<MsuFolder, GameProblem>>> {
    let mut out = Vec::new();
    let mut dirs = vec![dir.to_path_buf()];
    let mut first = true;
    while let Some(d) = dirs.pop() {
        if !on_dir(&d) {
            anyhow::bail!("stopped");
        }
        let (files, subdirs) = match list_dir(&d) {
            Ok(f) => f,
            Err(e) if !first => {
                out.push(Err(GameProblem { path: d.clone(), message: format!("{e:#}") }));
                continue;
            }
            Err(e) => return Err(e),
        };
        first = false;
        if recursive {
            dirs.extend(subdirs.into_iter().rev());
        }
        let msus: Vec<&PathBuf> =
            files.iter().filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("msu"))).collect();
        if msus.is_empty() {
            let roms: Vec<&PathBuf> = files.iter().filter(|p| is_rom(p)).collect();
            if let [rom] = roms[..] {
                let base = rom.file_stem().unwrap().to_string_lossy().into_owned();
                let game = MsuFolder::assemble(base, rom.clone(), None, &files);
                if !game.tracks.is_empty() {
                    out.push(Ok(game));
                }
            }
            continue;
        }
        for msu in msus {
            out.push(
                MsuFolder::from_msu(msu).map_err(|e| GameProblem { path: msu.clone(), message: format!("{e:#}") }),
            );
        }
    }
    out.sort_by(|a, b| key(a).cmp(key(b)));
    Ok(out)
}

fn key(g: &std::result::Result<MsuFolder, GameProblem>) -> &Path {
    match g {
        Ok(f) => f.data.as_deref().unwrap_or(&f.rom),
        Err(p) => &p.path,
    }
}

fn is_rom(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("sfc") || e.eq_ignore_ascii_case("smc"))
}

fn is_hidden(p: &Path) -> bool {
    p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.'))
}

/// A folder's files and subfolders (sorted, hidden ones left out), read once. The kind of
/// each entry comes with the listing, so no file is looked up on its own.
fn list_dir(dir: &Path) -> Result<(Vec<PathBuf>, Vec<PathBuf>)> {
    let mut files = Vec::new();
    let mut dirs = Vec::new();
    for entry in std::fs::read_dir(dir).with_context(|| format!("can't read {}", dir.display()))? {
        let entry = entry?;
        let path = entry.path();
        if is_hidden(&path) {
            continue;
        }
        // A link is followed, as before.
        let kind = entry.file_type()?;
        let (is_dir, is_file) =
            if kind.is_symlink() { (path.is_dir(), path.is_file()) } else { (kind.is_dir(), kind.is_file()) };
        if is_dir {
            dirs.push(path);
        } else if is_file {
            files.push(path);
        }
    }
    files.sort();
    dirs.sort();
    Ok((files, dirs))
}

fn list_files(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir).with_context(|| format!("can't read {}", dir.display()))? {
        let path = entry?.path();
        if path.is_file() && !is_hidden(&path) {
            files.push(path);
        }
    }
    files.sort();
    Ok(files)
}

/// One decoded MSU-1 `.pcm` track.
pub struct PcmTrack {
    pub loop_start: u64,
    /// Interleaved signed 16-bit samples (L, R, L, R, ...).
    pub samples: Vec<i16>,
    /// Bytes after the last whole sample frame, dropped when parsing.
    pub stray_bytes: usize,
}

impl PcmTrack {
    pub fn frames(&self) -> u64 {
        (self.samples.len() / 2) as u64
    }

    pub fn read(path: &Path) -> Result<Self> {
        let bytes = std::fs::read(path).with_context(|| format!("can't read {}", path.display()))?;
        Self::parse(&bytes).with_context(|| format!("bad MSU-1 audio file {}", path.display()))
    }

    pub fn parse(bytes: &[u8]) -> Result<Self> {
        if bytes.len() < PCM_HEADER || &bytes[..4] != PCM_MAGIC {
            bail!("missing the \"MSU1\" header");
        }
        let loop_start = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as u64;
        let mut body = &bytes[PCM_HEADER..];
        let stray_bytes = body.len() % FRAME_BYTES;
        body = &body[..body.len() - stray_bytes];
        let samples = body.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
        Ok(Self { loop_start, samples, stray_bytes })
    }

    /// The original file bytes (header + audio), as stored for the `pcm` codec.
    pub fn to_pcm_file(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(PCM_HEADER + self.samples.len() * 2);
        out.extend_from_slice(PCM_MAGIC);
        out.extend_from_slice(&(self.loop_start as u32).to_le_bytes());
        for s in &self.samples {
            out.extend_from_slice(&s.to_le_bytes());
        }
        out
    }
}

/// SHA-1 of interleaved samples as s16le bytes (the manifest's `audio_sha1`).
pub fn audio_sha1(samples: impl IntoIterator<Item = i16>) -> String {
    use sha1::{Digest, Sha1};
    let mut h = Sha1::new();
    let mut buf = Vec::with_capacity(64 * 1024);
    for s in samples {
        buf.extend_from_slice(&s.to_le_bytes());
        if buf.len() >= 64 * 1024 {
            h.update(&buf);
            buf.clear();
        }
    }
    h.update(&buf);
    hex::encode(h.finalize())
}

/// The folder a file is in: "." for a bare file name like `Game.msu`, whose
/// `parent()` is an empty path rather than none.
pub fn folder_of(path: &Path) -> &Path {
    match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    }
}
