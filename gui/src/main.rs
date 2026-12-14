//! Beehive desktop app: a player for `.hive` files (their music, contents and check), a
//! library of them, and a queue of MSU-1, MSU-MD, Sega CD and PC Engine CD games to
//! compress, each into its own `.hive`. All the work is the `beehive` library; this file
//! only connects it to the window (ui/), which keeps the queue, playlists and settings.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod art;
mod device;
mod discs;

use beehive::discgame::DiscGame;
use beehive::game::{find_games, open_any_file, Game};
use beehive::manifest::{DataCodec, Manifest, System, TocTrackType};
use beehive::msu::MsuFolder;
use beehive::pack::{Cancelled, OutputFormat, PackOptions, Preset, Progress};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tauri::{AppHandle, Emitter, Manager, State};

/// Bytes per second of music for each quality step. Handheld, Balanced and Lossless were
/// measured on F-Zero (BS) MSU-1 (53 minutes of music); the others are scaled from Sonic
/// CD's soundtrack packed at every step. Only for estimates: music varies.
fn audio_rate(preset: Preset) -> f64 {
    match preset {
        Preset::Smallest => 6_000.0,
        Preset::Tiny => 10_200.0,
        Preset::Small => 12_300.0,
        Preset::Handheld => 16_500.0,
        Preset::Balanced => 23_500.0,
        Preset::High => 32_000.0,
        Preset::Archival => 111_000.0,
    }
}
/// Rough share of the data file left after zstd; FMV data varies a lot.
const DATA_RATIO: f64 = 0.75;
/// Rough share of a Sega CD or PC Engine CD data track (2048-byte sectors) left after zstd.
const DISC_DATA_RATIO: f64 = 0.6;
/// The share of a CD image a `.chd` is expected to keep (Saturn discs came to 56-68%).
const CHD_RATIO: f64 = 0.65;

#[derive(Default)]
struct AppState {
    /// Every game added and not removed, by id. Ids are never reused.
    games: Mutex<Queue>,
    /// Stop flags of the games being compressed, by id.
    cancels: Mutex<HashMap<usize, Arc<AtomicBool>>>,
    /// Stop flag of the measuring under way, if any.
    measure_cancel: Mutex<Arc<AtomicBool>>,
    /// Keeps the computer from sleeping while games are compressed.
    awake: Mutex<Option<keepawake::KeepAwake>>,
    /// What the library last read of each `.hive`, by path (kept in the cache folder), so
    /// a rescan only opens files that changed.
    library: Mutex<Option<HashMap<String, LibraryEntry>>>,
    /// Stop flag of a copy to a device.
    send_cancel: Arc<AtomicBool>,
    /// `.hive` files the system asked the app to open (Finder, Explorer, the command line)
    /// that the window hasn't taken yet.
    opened: Mutex<Vec<String>>,
    /// Tracks the player has open, by id.
    streams: Mutex<HashMap<u32, Arc<Mutex<discs::PlayStream>>>>,
    next_stream: std::sync::atomic::AtomicU32,
    /// Settings: don't put box art and screenshots into new `.hive` files.
    no_media: AtomicBool,
}

#[derive(Default)]
struct Queue {
    games: HashMap<usize, Game>,
    next_id: usize,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct GameInfo {
    id: usize,
    /// "snes" (MSU-1), "megadrive" (MSU-MD), "megacd" (Sega CD), "pcecd" (PC Engine CD),
    /// "psx", "saturn" or "dreamcast".
    system: &'static str,
    /// What the game can be made into, its default first: "hive" and/or "chd".
    formats: Vec<OutputFormat>,
    /// Estimated size of the game as a `.chd` (when it can be one).
    chd_estimate: u64,
    name: String,
    /// The folder the game's files are in.
    folder: String,
    /// The file that stands for the game (its ROM, or a disc game's CD image).
    path: String,
    rom_name: String,
    tracks: usize,
    audio_seconds: f64,
    source_bytes: u64,
    data_bytes: Option<u64>,
    warnings: Vec<String>,
    /// MSU-MD, Sega CD and PC Engine CD: their cores can't play FLAC, so Lossless packs this game at
    /// High.
    no_flac: bool,
    /// Estimated pack size at each quality step, by the step's name ("smallest" ...).
    estimates: BTreeMap<Preset, u64>,
    /// The part of every estimate that isn't music (ROM, data).
    fixed_estimate: u64,
    /// What estimates are worked out from (the window redoes them after measuring):
    /// estimate = stored_bytes + data_bytes × data_ratio + audio_seconds × audio_rates[step].
    /// Bytes per second of music at each step (Lossless is High for games without FLAC).
    audio_rates: BTreeMap<Preset, f64>,
    /// Bytes stored as they are (an SNES or MSU-MD ROM).
    stored_bytes: u64,
    /// The share of `data_bytes` expected to be left after zstd.
    data_ratio: f64,
    /// The music tracks.
    track_list: Vec<TrackInfo>,
    /// The game's files, for the queue's details.
    files: Vec<FileInfo>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct FileInfo {
    name: String,
    /// What the file is: "ROM", "MSU-1 data", "Track 3", "CD image", ...
    kind: String,
    bytes: u64,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct TrackInfo {
    number: u16,
    seconds: f64,
    /// Bytes in the original (the `.pcm` file, or the track's sectors on the disc).
    bytes: u64,
}

fn file_info(p: &Path, kind: impl Into<String>) -> FileInfo {
    FileInfo {
        name: p.file_name().unwrap_or_default().to_string_lossy().into_owned(),
        kind: kind.into(),
        bytes: size(p),
    }
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Problem {
    path: String,
    message: String,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct AddResult {
    /// The folder that was added (a file's folder, for a game file).
    source_dir: String,
    games: Vec<GameInfo>,
    problems: Vec<Problem>,
    /// Games found that were already in the queue.
    duplicates: usize,
}

fn size(p: &Path) -> u64 {
    std::fs::metadata(p).map(|m| m.len()).unwrap_or(0)
}

fn audio_rates(no_flac: bool) -> BTreeMap<Preset, f64> {
    Preset::ALL.into_iter().map(|p| (p, audio_rate(if no_flac { p.without_flac() } else { p }))).collect()
}

fn estimates(fixed: f64, audio_seconds: f64, no_flac: bool) -> BTreeMap<Preset, u64> {
    audio_rates(no_flac).into_iter().map(|(p, rate)| (p, (fixed + audio_seconds * rate) as u64)).collect()
}

fn describe(id: usize, g: &Game) -> GameInfo {
    let mut info = match g {
        Game::Msu1(m) => describe_msu1(id, m),
        Game::MsuMd(d) | Game::SegaCd(d) | Game::PceCd(d) | Game::ChdOnly(d) => describe_disc(id, d),
    };
    info.formats = g.formats();
    info
}

fn folder_of(p: &Path) -> String {
    p.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
}

fn describe_disc(id: usize, g: &DiscGame) -> GameInfo {
    let audio_seconds = g.audio_seconds();
    let main = g.rom.as_deref().unwrap_or(&g.image);
    let (system, stored, data_bytes) = match (&g.rom, g.system()) {
        (Some(rom), _) => ("megadrive", size(rom), None),
        (None, s) => (system_id(s), 0, Some(g.data_bytes())),
    };
    let rom_bytes = g.rom.as_deref().map(size).unwrap_or(0);
    let chd_estimate = rom_bytes + ((g.source_bytes() - rom_bytes) as f64 * CHD_RATIO) as u64;
    let fixed = stored as f64 + data_bytes.unwrap_or(0) as f64 * DISC_DATA_RATIO;
    GameInfo {
        id,
        system,
        formats: Vec::new(),
        chd_estimate,
        name: g.base_name.clone(),
        folder: folder_of(main),
        path: main.to_string_lossy().into_owned(),
        rom_name: main.file_name().unwrap().to_string_lossy().into_owned(),
        tracks: g.toc.audio_tracks().count(),
        audio_seconds,
        source_bytes: g.source_bytes(),
        data_bytes,
        warnings: Vec::new(),
        no_flac: true,
        estimates: estimates(fixed, audio_seconds, true),
        fixed_estimate: fixed as u64,
        audio_rates: audio_rates(true),
        stored_bytes: stored,
        data_ratio: DISC_DATA_RATIO,
        track_list: g
            .toc
            .audio_tracks()
            .map(|t| TrackInfo {
                number: t.number as u16,
                seconds: t.sectors() as f64 / 75.0,
                bytes: t.sectors() * 2352,
            })
            .collect(),
        files: g
            .rom
            .iter()
            .map(|r| file_info(r, "Mega Drive ROM"))
            .chain(std::iter::once(file_info(
                &g.toc.path,
                match g.toc.format {
                    beehive::disc::ImageFormat::Chd => "CD image (CHD)",
                    beehive::disc::ImageFormat::Cue => "CUE sheet",
                    beehive::disc::ImageFormat::Iso => "CD image (ISO)",
                    beehive::disc::ImageFormat::Gdi => "GD-ROM sheet (GDI)",
                },
            )))
            .chain(g.toc.files.iter().filter(|f| **f != g.toc.path).map(|f| file_info(f, "Track file")))
            .collect(),
    }
}

fn describe_msu1(id: usize, g: &MsuFolder) -> GameInfo {
    let rom_bytes = size(&g.rom);
    let data_bytes = g.data.as_deref().map(size);
    let track_bytes: Vec<u64> = g.tracks.iter().map(|(_, p)| size(p)).collect();
    let audio_seconds: f64 = track_bytes.iter().map(|b| b.saturating_sub(8) as f64 / 4.0 / 44_100.0).sum();
    let fixed = rom_bytes as f64 + data_bytes.unwrap_or(0) as f64 * DATA_RATIO;
    GameInfo {
        id,
        system: "snes",
        formats: Vec::new(),
        chd_estimate: 0,
        name: g.base_name.clone(),
        folder: folder_of(&g.rom),
        path: g.rom.to_string_lossy().into_owned(),
        rom_name: g.rom.file_name().unwrap().to_string_lossy().into_owned(),
        tracks: g.tracks.len(),
        audio_seconds,
        source_bytes: rom_bytes + data_bytes.unwrap_or(0) + track_bytes.iter().sum::<u64>(),
        data_bytes,
        warnings: g.warnings.clone(),
        no_flac: false,
        estimates: estimates(fixed, audio_seconds, false),
        fixed_estimate: fixed as u64,
        audio_rates: audio_rates(false),
        stored_bytes: rom_bytes,
        data_ratio: DATA_RATIO,
        track_list: g
            .tracks
            .iter()
            .zip(&track_bytes)
            .map(|((n, _), b)| TrackInfo {
                number: *n,
                seconds: b.saturating_sub(8) as f64 / 4.0 / 44_100.0,
                bytes: *b,
            })
            .collect(),
        files: std::iter::once(file_info(&g.rom, "SNES ROM"))
            .chain(g.data.iter().map(|d| file_info(d, "MSU-1 data")))
            .chain(g.tracks.iter().map(|(n, p)| file_info(p, format!("Track {n}"))))
            .collect(),
    }
}

/// The quality a game is packed at: Genesis Plus GX and Beetle PCE Fast have no FLAC
/// decoder, so for MSU-MD, Sega CD and PC Engine CD games Lossless means High.
fn preset_for(game: &Game, preset: Preset) -> Preset {
    match game {
        Game::MsuMd(_) | Game::SegaCd(_) | Game::PceCd(_) | Game::ChdOnly(_) => preset.without_flac(),
        Game::Msu1(_) => preset,
    }
}

/// The same game twice is the same file standing for it.
fn same_game(a: &Game, b: &Game) -> bool {
    let canon = |g: &Game| std::fs::canonicalize(g.main_file()).unwrap_or_else(|_| g.main_file().to_path_buf());
    canon(a) == canon(b)
}

/// Adds the games in a folder, or the one game a file belongs to (any of its files: ROM,
/// `.msu`, a track, a CD image or a file a CUE sheet names), to the queue. Games already
/// in it are counted, not added again.
#[tauri::command]
fn add_source(state: State<'_, AppState>, path: String, recursive: bool) -> Result<AddResult, String> {
    add_to_queue(&mut state.games.lock().unwrap(), Path::new(&path), recursive)
}

fn add_to_queue(queue: &mut Queue, path: &Path, recursive: bool) -> Result<AddResult, String> {
    let path = path.to_path_buf();
    let (root, found) = if path.is_file() {
        let root = path.parent().unwrap_or(Path::new("/")).to_path_buf();
        let game = open_any_file(&path).map_err(|e| format!("{e:#}"))?;
        (root, vec![Ok(game)])
    } else {
        let found = find_games(&path, recursive).map_err(|e| format!("{e:#}"))?;
        (path, found)
    };

    let mut games = Vec::new();
    let mut problems = Vec::new();
    let mut duplicates = 0;
    for g in found {
        match g {
            Ok(g) if queue.games.values().any(|q| same_game(q, &g)) => duplicates += 1,
            Ok(g) => {
                let id = queue.next_id;
                queue.next_id += 1;
                games.push(describe(id, &g));
                queue.games.insert(id, g);
            }
            Err(p) => problems.push(Problem {
                path: p.path.strip_prefix(&root).unwrap_or(&p.path).to_string_lossy().into_owned(),
                message: p.message,
            }),
        }
    }
    Ok(AddResult { source_dir: root.to_string_lossy().into_owned(), games, problems, duplicates })
}

/// Takes a game out of the queue, so adding it again works.
#[tauri::command]
fn remove_game(state: State<'_, AppState>, id: usize) {
    state.games.lock().unwrap().games.remove(&id);
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct OutputPlan {
    output: String,
    exists: bool,
}

/// Empties the queue.
#[tauri::command]
fn clear_queue(state: State<'_, AppState>) {
    state.games.lock().unwrap().games.clear();
}

/// Where a game's pack goes: `<name>.hive` (or `.chd`, by `format`) in `dest`, or
/// `<name> (2).hive` and so on if a name in `taken` (packs this run already wrote or will
/// write) is the same.
#[tauri::command]
fn plan_output(
    state: State<'_, AppState>,
    id: usize,
    dest: String,
    taken: Vec<String>,
    format: Option<OutputFormat>,
) -> Result<OutputPlan, String> {
    let queue = state.games.lock().unwrap();
    let game = queue.games.get(&id).ok_or("that game is no longer in the queue")?;
    let format = format.unwrap_or_default();
    let output = output_name(game.name(), Path::new(&dest), &taken, format.extension());
    Ok(OutputPlan { exists: output.exists(), output: output.to_string_lossy().into_owned() })
}

fn output_name(base: &str, dest: &Path, taken: &[String], ext: &str) -> PathBuf {
    let taken: Vec<String> = taken.iter().map(|t| t.to_lowercase()).collect();
    let mut n = 1;
    loop {
        let name = if n == 1 { format!("{base}.{ext}") } else { format!("{base} ({n}).{ext}") };
        let path = dest.join(&name);
        if !taken.contains(&path.to_string_lossy().to_lowercase()) {
            return path;
        }
        n += 1;
    }
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct GameProgress {
    id: usize,
    progress: Progress,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase", tag = "status")]
enum GameOutcome {
    /// `preset` is the quality the game was packed at (Lossless becomes High for games
    /// that can't have FLAC).
    Done {
        id: usize,
        output: String,
        original_bytes: u64,
        packed_bytes: u64,
        preset: Preset,
        /// What was made: "hive" or "chd".
        format: OutputFormat,
        seconds: f64,
        /// The original files were moved to the Trash (when asked to).
        trashed: bool,
        /// Why they couldn't be, if they couldn't.
        trash_error: Option<String>,
    },
    Failed {
        id: usize,
        message: String,
    },
    Cancelled {
        id: usize,
    },
}

/// Packs one game into `output` (from `plan_output`), replacing a file that is there,
/// sending "progress" events while it works. Several games can be packed at once.
/// `trash_originals`: once the new pack has passed its check (packing reads every pack
/// back), the game's files go to the Trash.
#[tauri::command]
async fn pack_game(
    app: AppHandle,
    state: State<'_, AppState>,
    id: usize,
    output: String,
    preset: Preset,
    format: Option<OutputFormat>,
    trash_originals: bool,
) -> Result<GameOutcome, String> {
    let format = format.unwrap_or_default();
    let game = state.games.lock().unwrap().games.get(&id).cloned().ok_or("that game is no longer in the queue")?;
    let output = PathBuf::from(output);
    if let Some(dir) = output.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("can't create {}: {e}", dir.display()))?;
    }
    let cancel = Arc::new(AtomicBool::new(false));
    state.cancels.lock().unwrap().insert(id, cancel.clone());
    let app_for_media = app.clone();

    let outcome = tauri::async_runtime::spawn_blocking(move || {
        let preset = preset_for(&game, preset);
        let opts = PackOptions { preset, audio: None, data: DataCodec::ZstdSeekable, zstd_level: 19, title: None };
        let report = |p: Progress| {
            let _ = app.emit("progress", GameProgress { id, progress: p });
        };
        let started = Instant::now();
        match game.make(&output, format, &opts, &report, &cancel) {
            Ok(r) => {
                let seconds = started.elapsed().as_secs_f64();
                let keep: Vec<PathBuf> =
                    std::iter::once(output.clone()).chain(r.also_written.iter().cloned()).collect();
                let trash_error = if trash_originals { trash_files(&game.files(), &keep).err() } else { None };
                GameOutcome::Done {
                    id,
                    output: output.to_string_lossy().into_owned(),
                    original_bytes: r.original_bytes,
                    packed_bytes: r.packed_bytes,
                    preset,
                    format,
                    seconds,
                    trashed: trash_originals && trash_error.is_none(),
                    trash_error,
                }
            }
            Err(e) if e.downcast_ref::<Cancelled>().is_some() => GameOutcome::Cancelled { id },
            Err(e) => GameOutcome::Failed { id, message: format!("{e:#}") },
        }
    })
    .await
    .map_err(|e| e.to_string());
    state.cancels.lock().unwrap().remove(&id);
    // A new .hive gets its box art and screenshots in the background (Settings can turn
    // this off); the window hears "media-added" when they're in.
    if let Ok(GameOutcome::Done { output, .. }) = &outcome {
        if output.to_ascii_lowercase().ends_with(".hive") && !state.no_media.load(Ordering::Relaxed) {
            discs::embed_in_background(app_for_media, PathBuf::from(output));
        }
    }
    outcome
}

/// Moves a game's files to the Trash (never what was just made, nor a file twice).
fn trash_files(files: &[PathBuf], keep: &[PathBuf]) -> Result<(), String> {
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let keep: Vec<PathBuf> = keep.iter().map(|k| canon(k)).collect();
    let mut files: Vec<&PathBuf> = files.iter().filter(|f| f.exists() && !keep.contains(&canon(f))).collect();
    files.sort();
    files.dedup();
    trash::delete_all(files).map_err(|e| format!("couldn't move the originals to the Trash: {e}"))
}

/// Stops every game being packed: each stops soon and leaves no file.
#[tauri::command]
fn cancel_pack(state: State<'_, AppState>) {
    for c in state.cancels.lock().unwrap().values() {
        c.store(true, Ordering::Relaxed);
    }
}

/// Encodes a short sample of a queued game's music at every quality step (and
/// compresses slices of its data) for better size estimates. Takes a second or two.
#[tauri::command]
async fn measure_game(state: State<'_, AppState>, id: usize) -> Result<beehive::measure::Measured, String> {
    let game = state.games.lock().unwrap().games.get(&id).cloned().ok_or("that game is no longer in the queue")?;
    let cancel = state.measure_cancel.lock().unwrap().clone();
    tauri::async_runtime::spawn_blocking(move || match beehive::measure::measure(&game, &cancel) {
        Ok(m) => Ok(m),
        Err(e) if e.downcast_ref::<Cancelled>().is_some() => Err("cancelled".to_string()),
        Err(e) => Err(format!("{e:#}")),
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Stops measuring under way (compressing is about to start and wants the processor).
#[tauri::command]
fn cancel_measure(state: State<'_, AppState>) {
    let mut c = state.measure_cancel.lock().unwrap();
    c.store(true, Ordering::Relaxed);
    *c = Arc::new(AtomicBool::new(false));
}

/// Keeps the computer awake (the screen may still sleep) while `on`.
#[tauri::command]
fn keep_awake(state: State<'_, AppState>, on: bool) -> Result<(), String> {
    let mut awake = state.awake.lock().unwrap();
    if !on {
        *awake = None;
    } else if awake.is_none() {
        let guard = keepawake::Builder::default()
            .idle(true)
            .reason("Compressing games")
            .app_name("Beehive")
            .app_reverse_domain("io.github.moroboshi69.beehive")
            .create()
            .map_err(|e| e.to_string())?;
        *awake = Some(guard);
    }
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CheckResult {
    title: String,
    tracks: usize,
    codec: String,
    bytes: u64,
}

/// Reads a `.hive` back completely and checks every hash, like `beehive verify`.
#[tauri::command]
async fn check_hive(path: String) -> Result<CheckResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let p = Path::new(&path);
        if discs::is_chd(p) {
            return discs::check_chd(p);
        }
        let m = beehive::verify::verify(p).map_err(|e| format!("{e:#}"))?;
        let mut codecs: Vec<&str> = m.tracks.iter().map(|t| t.codec.extension()).collect();
        codecs.sort();
        codecs.dedup();
        Ok(CheckResult {
            title: m.title.clone().unwrap_or_else(|| "untitled".into()),
            tracks: m.tracks.len(),
            codec: codecs.join(", "),
            bytes: size(p),
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Does this file still exist? (Finished packs in the history may have been moved.)
#[tauri::command]
fn file_exists(path: String) -> bool {
    Path::new(&path).is_file()
}

// ---------- .hive files: the player, the library, extracting ----------

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct HiveTrack {
    number: u16,
    /// "ogg", "flac" or "pcm".
    codec: &'static str,
    seconds: f64,
    /// Where the track loops back to, in seconds, for a track that loops (MSU-1 tracks
    /// with a loop point after their start).
    loop_seconds: Option<f64>,
    /// Bytes the track takes in the pack.
    bytes: u64,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct HivePart {
    /// What the entry is, in words ("ROM", "Track 3", ...).
    label: String,
    entry: String,
    bytes: u64,
    /// Its size uncompressed, when the pack says.
    original: Option<u64>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct HiveInfo {
    path: String,
    title: String,
    system: &'static str,
    bytes: u64,
    created_by: Option<String>,
    tracks: Vec<HiveTrack>,
    parts: Vec<HivePart>,
    /// Music, in seconds.
    seconds: f64,
    /// "hive" or "chd".
    kind: &'static str,
    /// The pictures and facts stored in a `.hive` (none in a `.chd`).
    media: discs::MediaView,
    /// Everything else worth knowing about the file, for its Info panel.
    facts: Vec<discs::Fact>,
}

fn system_id(s: System) -> &'static str {
    match s {
        System::Snes => "snes",
        System::Megadrive => "megadrive",
        System::Megacd => "megacd",
        System::Pcecd => "pcecd",
        System::Psx => "psx",
        System::Saturn => "saturn",
        System::Dreamcast => "dreamcast",
    }
}

fn title_of(m: &Manifest, path: &Path) -> String {
    m.title.clone().unwrap_or_else(|| path.file_stem().unwrap_or_default().to_string_lossy().into_owned())
}

fn track_seconds(m: &Manifest) -> f64 {
    m.tracks.iter().map(|t| t.samples as f64 / 44_100.0).sum()
}

fn hive_info(path: &Path) -> anyhow::Result<HiveInfo> {
    if discs::is_chd(path) {
        return discs::chd_info(path);
    }
    let m = beehive::hive::manifest(path)?;
    let sizes: HashMap<String, u64> = beehive::hive::entry_sizes(path)?.into_iter().collect();
    let entry = |e: &str| sizes.get(e).copied().unwrap_or(0);
    let mut parts = vec![HivePart {
        label: "Table of contents".into(),
        entry: beehive::manifest::MANIFEST_PATH.into(),
        bytes: entry(beehive::manifest::MANIFEST_PATH),
        original: None,
    }];
    if let Some(r) = &m.rom {
        parts.push(HivePart { label: "ROM".into(), entry: r.path.clone(), bytes: entry(&r.path), original: None });
    }
    if let Some(d) = &m.data {
        parts.push(HivePart {
            label: "MSU-1 data".into(),
            entry: d.path.clone(),
            bytes: entry(&d.path),
            original: Some(d.size),
        });
    }
    if let Some(disc) = &m.disc {
        if let Some(d) = &disc.data {
            let tracks = disc.toc.iter().filter(|t| t.kind == TocTrackType::Data).count();
            let label =
                if tracks == 1 { "Disc data track".to_string() } else { format!("Disc data ({tracks} tracks)") };
            parts.push(HivePart {
                label,
                entry: d.path.clone(),
                bytes: entry(&d.path),
                original: Some(d.sectors * u64::from(d.sector_size)),
            });
            if let Some(x) = &d.exceptions {
                parts.push(HivePart {
                    label: "Disc sectors kept whole".into(),
                    entry: x.path.clone(),
                    bytes: entry(&x.path),
                    original: None,
                });
            }
        }
    }
    let tracks: Vec<HiveTrack> = m
        .tracks
        .iter()
        .map(|t| HiveTrack {
            number: t.number,
            codec: t.codec.extension(),
            seconds: t.samples as f64 / 44_100.0,
            loop_seconds: (m.system == System::Snes && t.loop_start > 0).then(|| t.loop_start as f64 / 44_100.0),
            bytes: entry(&t.path),
        })
        .collect();
    for t in &m.tracks {
        parts.push(HivePart {
            label: format!("Track {}", t.number),
            entry: t.path.clone(),
            bytes: entry(&t.path),
            original: Some(t.samples * 4),
        });
    }
    Ok(HiveInfo {
        path: path.to_string_lossy().into_owned(),
        title: title_of(&m, path),
        system: system_id(m.system),
        bytes: size(path),
        created_by: m.created_by.clone(),
        seconds: track_seconds(&m),
        tracks,
        parts,
        kind: "hive",
        media: discs::media_view(&m),
        facts: discs::hive_facts(&m, &sizes),
    })
}

/// What's in a `.hive`: its title, system, tracks and files (reads only its table of
/// contents, so it's quick; `check_hive` reads everything).
#[tauri::command]
async fn open_hive(path: String) -> Result<HiveInfo, String> {
    tauri::async_runtime::spawn_blocking(move || hive_info(Path::new(&path)).map_err(|e| format!("{e:#}")))
        .await
        .map_err(|e| e.to_string())?
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct OpenedTrack {
    id: u32,
    /// Length in sample frames (44.1 kHz).
    frames: u64,
}

/// Opens one track of a `.hive` for the player, which then reads it a piece at a time
/// with `track_read` (so it can start playing at once) and closes it with `track_close`.
#[tauri::command]
async fn track_open(state: State<'_, AppState>, path: String, number: u16) -> Result<OpenedTrack, String> {
    let stream = tauri::async_runtime::spawn_blocking(move || {
        discs::PlayStream::open(Path::new(&path), number).map_err(|e| format!("{e:#}"))
    })
    .await
    .map_err(|e| e.to_string())??;
    let frames = stream.frames();
    let id = state.next_stream.fetch_add(1, Ordering::Relaxed);
    state.streams.lock().unwrap().insert(id, Arc::new(Mutex::new(stream)));
    Ok(OpenedTrack { id, frames })
}

/// The next (up to) `frames` frames of an opened track, as little-endian 32-bit floats:
/// the left channel, then the right. Empty at the end.
#[tauri::command]
async fn track_read(state: State<'_, AppState>, id: u32, frames: usize) -> Result<tauri::ipc::Response, String> {
    let stream = state.streams.lock().unwrap().get(&id).cloned().ok_or("that track was closed")?;
    tauri::async_runtime::spawn_blocking(move || {
        let samples = stream.lock().unwrap().read(frames.min(441_000)).map_err(|e| format!("{e:#}"))?;
        let mut bytes = Vec::with_capacity(samples.len() * 4);
        for v in samples {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        Ok(tauri::ipc::Response::new(bytes))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn track_close(state: State<'_, AppState>, id: u32) {
    state.streams.lock().unwrap().remove(&id);
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct ExtractProgress {
    path: String,
    done: usize,
    total: usize,
}

/// Writes a `.hive`'s files into a new folder in `dest` and returns that folder. `pcm`
/// writes an MSU-1 pack's music as `.pcm` tracks, so the folder is a playable game again.
#[tauri::command]
async fn extract_hive(app: AppHandle, path: String, dest: String, pcm: bool) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let music = if pcm { beehive::hive::MusicAs::Pcm } else { beehive::hive::MusicAs::Stored };
        let report = |done, total| {
            let _ = app.emit("extract-progress", ExtractProgress { path: path.clone(), done, total });
        };
        beehive::hive::extract(Path::new(&path), Path::new(&dest), music, &report)
            .map(|p| p.to_string_lossy().into_owned())
            .map_err(|e| format!("{e:#}"))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[derive(Serialize, serde::Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct LibraryEntry {
    path: String,
    title: String,
    system: String,
    tracks: usize,
    seconds: f64,
    bytes: u64,
    /// When the file last changed (seconds since 1970): with `bytes`, how a rescan knows
    /// it can reuse this.
    modified: u64,
    /// About how big the game is uncompressed (ROM, data, disc and music as plain
    /// samples), for what compressing saved.
    original_bytes: u64,
    /// "ogg", "flac" or "pcm" (the first track's), "cd" for a `.chd`, or "" with no music.
    codec: String,
    /// The pictures a `.hive` holds ("boxart", "title_screen", "screenshot").
    #[serde(default)]
    pictures: Vec<String>,
}

fn modified_secs(m: &std::fs::Metadata) -> u64 {
    m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs())
}

fn library_entry(p: &Path, meta: &std::fs::Metadata) -> Option<LibraryEntry> {
    if discs::is_chd(p) {
        return discs::chd_library_entry(p, meta);
    }
    let (mut zip, m) = beehive::verify::open(p).ok()?;
    let rom = m.rom.as_ref().and_then(|r| zip.by_name(&r.path).ok().map(|e| e.size())).unwrap_or(0);
    let data = m.data.as_ref().map_or(0, |d| d.size);
    let music: u64 = m.tracks.iter().map(|t| t.samples * 4).sum();
    let disc = m.disc.as_ref().map_or(0, |d| d.end * 2352);
    // A disc's sectors hold its music too: count them once.
    let original = rom + data + if disc > 0 { disc } else { music };
    Some(LibraryEntry {
        title: title_of(&m, p),
        system: system_id(m.system).to_string(),
        tracks: m.tracks.len(),
        seconds: track_seconds(&m),
        bytes: meta.len(),
        modified: modified_secs(meta),
        original_bytes: original,
        codec: m.tracks.first().map(|t| t.codec.extension().to_string()).unwrap_or_default(),
        path: p.to_string_lossy().into_owned(),
        pictures: m.media.files().map(|(k, _)| k.id().to_string()).collect(),
    })
}

/// Every `.hive` in these folders and their subfolders (hidden folders left out), with
/// what its table of contents says. Files that aren't packs are left out. Files that
/// haven't changed since `known` was read are taken from it unopened.
fn scan(folders: &[String], known: &HashMap<String, LibraryEntry>) -> Vec<LibraryEntry> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>, depth: usize) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let p = e.path();
            let hidden = e.file_name().to_string_lossy().starts_with('.');
            if hidden {
                continue;
            }
            if p.is_dir() {
                if depth < 8 {
                    walk(&p, out, depth + 1);
                }
            } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("hive") || x.eq_ignore_ascii_case("chd")) {
                out.push(p);
            }
        }
    }
    let mut files = Vec::new();
    for f in folders {
        walk(Path::new(f), &mut files, 0);
    }
    files.sort();
    files.dedup();
    files
        .into_iter()
        .filter_map(|p| {
            let meta = std::fs::metadata(&p).ok()?;
            let key = p.to_string_lossy();
            match known.get(key.as_ref()) {
                Some(e) if e.bytes == meta.len() && e.modified == modified_secs(&meta) => Some(e.clone()),
                _ => library_entry(&p, &meta),
            }
        })
        .collect()
}

fn cache_dir(app: &AppHandle) -> Result<PathBuf, String> {
    app.path().app_cache_dir().map_err(|e| e.to_string())
}

#[tauri::command]
async fn scan_library(app: AppHandle, folders: Vec<String>) -> Result<Vec<LibraryEntry>, String> {
    let file = cache_dir(&app)?.join("library.json");
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let known = state.library.lock().unwrap().clone().unwrap_or_else(|| {
            std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
        });
        let entries = scan(&folders, &known);
        let map: HashMap<String, LibraryEntry> = entries.iter().map(|e| (e.path.clone(), e.clone())).collect();
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(&file, serde_json::to_vec(&map).unwrap_or_default());
        *state.library.lock().unwrap() = Some(map);
        entries
    })
    .await
    .map_err(|e| e.to_string())
}

/// Moves `.hive` and `.chd` files to the Trash (the duplicate finder). Nothing else is
/// touched.
#[tauri::command]
fn trash_hives(paths: Vec<String>) -> Result<(), String> {
    let files: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
    let not_hive = |p: &&PathBuf| !discs::is_game_file(p) || !p.is_file();
    if let Some(p) = files.iter().find(not_hive) {
        return Err(format!("{} isn't a .hive or .chd file", p.display()));
    }
    trash::delete_all(&files).map_err(|e| format!("couldn't move them to the Trash: {e}"))
}

// ---------- box art ----------

fn art_dir(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(cache_dir(app)?.join("art"))
}

/// The box art that best matches a game's title, fetched (once) from libretro-thumbnails.
#[tauri::command]
async fn art_match(app: AppHandle, system: String, title: String) -> Result<Option<art::ArtMatch>, String> {
    let dir = art_dir(&app)?;
    let names = art::index(&dir, &system).await.map_err(|e| format!("{e:#}"))?;
    let Some(name) = art::best_matches(&names, &title, 1).pop() else { return Ok(None) };
    let file = art::picture(&dir, &system, &name).await.map_err(|e| format!("{e:#}"))?;
    Ok(Some(art::ArtMatch { name, file: file.to_string_lossy().into_owned() }))
}

/// Box-art names for "Change art…": the best for the title, or those with every word of
/// `query`.
#[tauri::command]
async fn art_search(app: AppHandle, system: String, title: String, query: String) -> Result<Vec<String>, String> {
    let names = art::index(&art_dir(&app)?, &system).await.map_err(|e| format!("{e:#}"))?;
    Ok(if query.trim().is_empty() { art::best_matches(&names, &title, 12) } else { art::search(&names, &query, 60) })
}

/// One box art by its libretro name.
#[tauri::command]
async fn art_picture(app: AppHandle, system: String, name: String) -> Result<art::ArtMatch, String> {
    let file = art::picture(&art_dir(&app)?, &system, &name).await.map_err(|e| format!("{e:#}"))?;
    Ok(art::ArtMatch { name, file: file.to_string_lossy().into_owned() })
}

/// A picture's bytes, for the window to show (only pictures).
#[tauri::command]
async fn art_bytes(path: String) -> Result<tauri::ipc::Response, String> {
    let p = PathBuf::from(&path);
    let ext = p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    if !["png", "jpg", "jpeg", "webp", "gif"].contains(&ext.as_str()) {
        return Err(format!("{path} isn't a picture"));
    }
    tauri::async_runtime::spawn_blocking(move || std::fs::read(&p))
        .await
        .map_err(|e| e.to_string())?
        .map(tauri::ipc::Response::new)
        .map_err(|e| format!("can't read {path}: {e}"))
}

// ---------- playlists out, games to a device ----------

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExportItem {
    hive: String,
    number: u16,
    /// The game's title and the track's name, for the file and the playlist.
    game: String,
    name: String,
}

/// Characters file systems refuse, replaced.
fn safe_name(s: &str) -> String {
    s.chars()
        .map(|c| if "/\\:*?\"<>|".contains(c) || c.is_control() { '_' } else { c })
        .collect::<String>()
        .trim()
        .to_string()
}

/// Writes a playlist's tracks into a new folder `<dest>/<playlist>`, as music files any
/// player opens (Ogg Vorbis and FLAC as stored; uncompressed tracks as WAV), with an
/// `.m3u8` playlist of them in order. Returns the folder.
fn export_tracks(items: &[ExportItem], dest: &Path, playlist: &str) -> anyhow::Result<PathBuf> {
    let name = safe_name(playlist);
    let mut folder = dest.join(&name);
    let mut n = 2;
    while folder.exists() {
        folder = dest.join(format!("{name} ({n})"));
        n += 1;
    }
    std::fs::create_dir_all(&folder)?;
    let mut m3u = String::from("#EXTM3U\n");
    for (i, it) in items.iter().enumerate() {
        let (mut zip, m) = beehive::verify::open(Path::new(&it.hive))?;
        let t = m
            .tracks
            .iter()
            .find(|t| t.number == it.number)
            .ok_or_else(|| anyhow::anyhow!("{} has no track {}", it.game, it.number))?;
        let bytes = beehive::verify::read_entry(&mut zip, &t.path)?;
        let (bytes, ext) = match t.codec {
            beehive::manifest::AudioCodec::Pcm => (beehive::hive::wav(&beehive::hive::decode(&bytes, t.codec)?), "wav"),
            c => (bytes, c.extension()),
        };
        let file = format!("{:02} - {} - {}.{ext}", i + 1, safe_name(&it.game), safe_name(&it.name));
        std::fs::write(folder.join(&file), bytes)?;
        m3u.push_str(&format!("#EXTINF:{},{} - {}\n{file}\n", t.samples / 44_100, it.game, it.name));
    }
    std::fs::write(folder.join(format!("{name}.m3u8")), m3u)?;
    Ok(folder)
}

#[tauri::command]
async fn export_playlist(items: Vec<ExportItem>, dest: String, playlist: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || export_tracks(&items, Path::new(&dest), &playlist))
        .await
        .map_err(|e| e.to_string())?
        .map(|p| p.to_string_lossy().into_owned())
        .map_err(|e| format!("{e:#}"))
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct SendItem {
    path: String,
    title: String,
    system: String,
    art: Option<String>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct SendProgress {
    done: usize,
    total: usize,
    name: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SendSummary {
    copied: usize,
    already_there: usize,
    bytes: u64,
    failed: Vec<Problem>,
    stopped: bool,
    /// The folders games went into, for the window to name.
    places: Vec<String>,
}

/// Copies games into `<root>/<folder of their system>` (folders: system id → folder
/// name), with art and gamelist entries for those that have art. Sends "send-progress".
#[tauri::command]
async fn send_to_device(
    app: AppHandle,
    items: Vec<SendItem>,
    root: String,
    folders: HashMap<String, String>,
) -> Result<SendSummary, String> {
    let cancel = app.state::<AppState>().send_cancel.clone();
    cancel.store(false, Ordering::Relaxed);
    tauri::async_runtime::spawn_blocking(move || {
        let mut sum = SendSummary {
            copied: 0,
            already_there: 0,
            bytes: 0,
            failed: Vec::new(),
            stopped: false,
            places: Vec::new(),
        };
        let total = items.len();
        for (i, it) in items.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                sum.stopped = true;
                break;
            }
            let _ = app.emit("send-progress", SendProgress { done: i, total, name: it.title.clone() });
            let wanted = folders.get(&it.system).cloned().unwrap_or_else(|| it.system.clone());
            let folder = device::system_dir(Path::new(&root), &wanted, &it.system);
            let place = folder.to_string_lossy().into_owned();
            if !sum.places.contains(&place) {
                sum.places.push(place);
            }
            let item = device::Item {
                path: PathBuf::from(&it.path),
                title: it.title.clone(),
                folder,
                art: it.art.as_ref().map(PathBuf::from),
            };
            match device::send(&item, &cancel) {
                Ok(device::Sent::Copied(n)) => {
                    sum.copied += 1;
                    sum.bytes += n;
                }
                Ok(device::Sent::AlreadyThere) => sum.already_there += 1,
                Err(_) if cancel.load(Ordering::Relaxed) => sum.stopped = true,
                Err(e) => sum.failed.push(Problem { path: it.title.clone(), message: format!("{e:#}") }),
            }
        }
        let _ = app.emit("send-progress", SendProgress { done: total, total, name: String::new() });
        sum
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
fn cancel_send(state: State<'_, AppState>) {
    state.send_cancel.store(true, Ordering::Relaxed);
}

/// Which of these files still exist (playlists remember packs that may have moved).
#[tauri::command]
fn files_exist(paths: Vec<String>) -> Vec<bool> {
    paths.iter().map(|p| Path::new(p).is_file()).collect()
}

/// `.hive` files the system asked the app to open before the window was listening.
#[tauri::command]
fn take_opened(state: State<'_, AppState>) -> Vec<String> {
    std::mem::take(&mut *state.opened.lock().unwrap())
}

/// The `.hive` files among a command line or the files Finder hands over.
fn hive_args(args: impl IntoIterator<Item = String>) -> Vec<String> {
    args.into_iter().filter(|a| discs::is_game_file(Path::new(a)) && Path::new(a).is_file()).collect()
}

/// Hands opened `.hive` files to the window: now if it's listening, or when it asks.
fn open_files(app: &AppHandle, paths: Vec<String>) {
    if paths.is_empty() {
        return;
    }
    app.state::<AppState>().opened.lock().unwrap().extend(paths);
    let _ = app.emit("opened", ());
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

/// The Mac menu bar: About and Check for Updates open the app's own About window, and
/// Undo also undoes removals in the Compress queue (the window decides; it gets "menu").
#[cfg(target_os = "macos")]
fn mac_menu(app: &tauri::App) -> tauri::Result<()> {
    use tauri::menu::{MenuBuilder, MenuItemBuilder, SubmenuBuilder};
    let about = MenuItemBuilder::with_id("about", "About Beehive").build(app)?;
    let updates = MenuItemBuilder::with_id("check-updates", "Check for Updates…").build(app)?;
    let settings = MenuItemBuilder::with_id("settings", "Settings…").accelerator("CmdOrCtrl+,").build(app)?;
    let app_menu = SubmenuBuilder::new(app, "Beehive")
        .item(&about)
        .item(&updates)
        .separator()
        .item(&settings)
        .separator()
        .services()
        .separator()
        .hide()
        .hide_others()
        .show_all()
        .separator()
        .quit()
        .build()?;
    let undo = MenuItemBuilder::with_id("undo", "Undo").accelerator("CmdOrCtrl+Z").build(app)?;
    let edit =
        SubmenuBuilder::new(app, "Edit").item(&undo).redo().separator().cut().copy().paste().select_all().build()?;
    let window = SubmenuBuilder::new(app, "Window").minimize().maximize().separator().close_window().build()?;
    let menu = MenuBuilder::new(app).items(&[&app_menu, &edit, &window]).build()?;
    app.set_menu(menu)?;
    app.on_menu_event(|app, e| {
        let _ = app.emit("menu", e.id().0.clone());
    });
    Ok(())
}

fn main() {
    let app = tauri::Builder::default()
        // A second launch (Explorer opening a .hive while the app runs) hands its files to
        // this one instead of opening another window.
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| open_files(app, hive_args(args))))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_notification::init())
        .manage(AppState::default())
        .setup(|app| {
            // Windows and Linux pass the files to open on the command line.
            let files = hive_args(std::env::args().skip(1));
            app.state::<AppState>().opened.lock().unwrap().extend(files);
            #[cfg(target_os = "macos")]
            mac_menu(app)?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            add_source,
            remove_game,
            clear_queue,
            plan_output,
            pack_game,
            cancel_pack,
            measure_game,
            cancel_measure,
            keep_awake,
            check_hive,
            file_exists,
            files_exist,
            open_hive,
            track_open,
            track_read,
            track_close,
            extract_hive,
            scan_library,
            trash_hives,
            art_match,
            art_search,
            art_picture,
            art_bytes,
            discs::hive_picture,
            discs::media_fetch,
            discs::media_set_file,
            discs::media_remove,
            discs::set_embed_media,
            export_playlist,
            send_to_device,
            cancel_send,
            take_opened
        ])
        .build(tauri::generate_context!())
        .expect("error while running Beehive");
    app.run(|_app, _event| {
        // macOS hands over files opened from Finder as an event, at launch too.
        #[cfg(target_os = "macos")]
        if let tauri::RunEvent::Opened { urls } = _event {
            let paths = urls.iter().filter_map(|u| u.to_file_path().ok()).map(|p| p.to_string_lossy().into_owned());
            open_files(_app, hive_args(paths));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("beehive-gui-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../packager/tests/fixtures").join(name)
    }

    /// The window reads these exact names (ui/app.js); a snake_case field shows as "undefined".
    #[test]
    fn results_use_the_names_the_window_reads() {
        let done = serde_json::to_value(GameOutcome::Done {
            id: 3,
            output: "x.hive".into(),
            original_bytes: 10,
            packed_bytes: 5,
            preset: Preset::High,
            format: OutputFormat::Chd,
            seconds: 1.5,
            trashed: false,
            trash_error: None,
        })
        .unwrap();
        assert_eq!(
            done,
            serde_json::json!({
                "status": "done", "id": 3, "output": "x.hive", "originalBytes": 10, "packedBytes": 5,
                "preset": "high", "format": "chd", "seconds": 1.5, "trashed": false, "trashError": null,
            })
        );
        let dir = temp("names");
        beehive::testpack::generate(&dir).unwrap();
        let game = Game::open(&dir).unwrap();
        let info = serde_json::to_value(describe(0, &game)).unwrap();
        let steps: Vec<&String> = info["estimates"].as_object().unwrap().keys().collect();
        assert_eq!(steps, ["archival", "balanced", "handheld", "high", "small", "smallest", "tiny"]);
        assert_eq!(info["formats"], serde_json::json!(["hive"]));
        assert_eq!(info["system"], "snes");
        assert!(info["estimates"]["smallest"].as_u64() < info["estimates"]["handheld"].as_u64());
        assert!(info["sourceBytes"].is_u64() && info["audioSeconds"].is_f64() && info["noFlac"] == false);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An MSU-MD game shows as a Mega Drive game, and Lossless (FLAC, which Genesis Plus GX
    /// can't play) packs it at High instead of failing.
    #[test]
    fn msu_md_games_are_listed_and_never_get_flac() {
        let dir = temp("md");
        std::fs::write(dir.join("Test Disc.md"), vec![0u8; 16 * 1024]).unwrap();
        std::fs::copy(fixture("test-disc-audio.chd"), dir.join("Test Disc.chd")).unwrap();

        let games: Vec<Game> = find_games(&dir, false).unwrap().into_iter().map(|g| g.unwrap()).collect();
        assert_eq!(games.len(), 1);
        let info = serde_json::to_value(describe(0, &games[0])).unwrap();
        assert_eq!(info["system"], "megadrive");
        assert_eq!(info["noFlac"], true);
        assert_eq!(info["tracks"], 2);
        assert_eq!(info["estimates"]["archival"], info["estimates"]["high"]);

        assert_eq!(preset_for(&games[0], Preset::Archival), Preset::High);
        assert_eq!(preset_for(&games[0], Preset::Smallest), Preset::Smallest);
        let out = dir.join("out.hive");
        let opts = PackOptions {
            preset: preset_for(&games[0], Preset::Archival),
            audio: None,
            data: DataCodec::ZstdSeekable,
            zstd_level: 3,
            title: None,
        };
        games[0].pack(&out, &opts, &|_| {}, &AtomicBool::new(false)).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn estimates_can_be_redone_from_their_parts() {
        // The window works estimates out again after measuring, from these parts.
        let dir = temp("parts");
        beehive::testpack::generate(&dir).unwrap();
        std::fs::copy(fixture("test-segacd.chd"), dir.join("Fake Sega CD.chd")).unwrap();
        let games: Vec<Game> = find_games(&dir, false).unwrap().into_iter().map(|g| g.unwrap()).collect();
        assert_eq!(games.len(), 2);
        for g in &games {
            let info = serde_json::to_value(describe(0, g)).unwrap();
            let tracks = info["trackList"].as_array().unwrap();
            assert_eq!(tracks.len() as u64, info["tracks"].as_u64().unwrap());
            let secs: f64 = tracks.iter().map(|t| t["seconds"].as_f64().unwrap()).sum();
            assert!((secs - info["audioSeconds"].as_f64().unwrap()).abs() < 0.01);
            for (step, est) in info["estimates"].as_object().unwrap() {
                let redone = info["storedBytes"].as_f64().unwrap()
                    + info["dataBytes"].as_f64().unwrap_or(0.0) * info["dataRatio"].as_f64().unwrap()
                    + info["audioSeconds"].as_f64().unwrap() * info["audioRates"][step].as_f64().unwrap();
                assert!((redone - est.as_f64().unwrap()).abs() <= 2.0, "{step}: {redone} vs {est}");
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A Sega CD disc on its own shows as a Sega CD game with its data track's size.
    #[test]
    fn sega_cd_games_are_listed_and_never_get_flac() {
        let dir = temp("scd");
        std::fs::copy(fixture("test-segacd.chd"), dir.join("Fake Sega CD.chd")).unwrap();
        let games: Vec<Game> = find_games(&dir, false).unwrap().into_iter().map(|g| g.unwrap()).collect();
        assert_eq!(games.len(), 1);
        let info = serde_json::to_value(describe(0, &games[0])).unwrap();
        assert_eq!(info["system"], "megacd");
        assert_eq!(info["romName"], "Fake Sega CD.chd");
        assert_eq!(info["dataBytes"], 300 * 2048);
        assert_eq!(info["noFlac"], true);
        assert_eq!(info["tracks"], 2);
        assert_eq!(preset_for(&games[0], Preset::Archival), Preset::High);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A PC Engine CD disc shows as one, with all its data tracks' size.
    #[test]
    fn pc_engine_cd_games_are_listed_and_never_get_flac() {
        let dir = temp("pce");
        std::fs::copy(fixture("test-pcecd.chd"), dir.join("Fake PC Engine CD.chd")).unwrap();
        let games: Vec<Game> = find_games(&dir, false).unwrap().into_iter().map(|g| g.unwrap()).collect();
        assert_eq!(games.len(), 1);
        let info = serde_json::to_value(describe(0, &games[0])).unwrap();
        assert_eq!(info["system"], "pcecd");
        assert_eq!(info["dataBytes"], 70 * 2048);
        assert_eq!(info["noFlac"], true);
        assert_eq!(info["tracks"], 3);
        assert_eq!(preset_for(&games[0], Preset::Archival), Preset::High);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Adding the same folder twice, or a game's file after its folder, adds nothing new;
    /// a removed game can be added again.
    #[test]
    fn adding_again_skips_games_already_queued() {
        let dir = temp("again");
        std::fs::copy(fixture("test-segacd.chd"), dir.join("Fake Sega CD.chd")).unwrap();
        beehive::testpack::generate(&dir.join("msu")).unwrap();
        let mut queue = Queue::default();
        let first = add_to_queue(&mut queue, &dir, true).unwrap();
        assert_eq!((first.games.len(), first.duplicates), (2, 0));
        let again = add_to_queue(&mut queue, &dir, true).unwrap();
        assert_eq!((again.games.len(), again.duplicates), (0, 2));
        let file = add_to_queue(&mut queue, &dir.join("Fake Sega CD.chd"), false).unwrap();
        assert_eq!((file.games.len(), file.duplicates), (0, 1));

        let scd = first.games.iter().find(|g| g.system == "megacd").unwrap().id;
        queue.games.remove(&scd);
        let back = add_to_queue(&mut queue, &dir.join("Fake Sega CD.chd"), false).unwrap();
        assert_eq!(back.games.len(), 1);
        assert!(back.games[0].id > first.games.iter().map(|g| g.id).max().unwrap(), "ids are never reused");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A CUE sheet or a lone ISO can be added like a `.chd`.
    #[test]
    fn cue_sheets_and_isos_are_added() {
        let dir = temp("cue");
        let toc = beehive::disc::read_image(&fixture("test-segacd.chd")).unwrap();
        let mut reader = beehive::disc::DiscReader::open(&toc).unwrap();
        let data = &toc.tracks[0];
        let bytes: Vec<u8> =
            (data.start..data.end).flat_map(|lba| reader.sector(data, lba).unwrap().to_vec()).collect();
        std::fs::create_dir_all(dir.join("iso")).unwrap();
        std::fs::write(dir.join("iso/Data Only.iso"), &bytes).unwrap();
        std::fs::create_dir_all(dir.join("cue")).unwrap();
        std::fs::write(dir.join("cue/Game.bin"), &bytes).unwrap();
        std::fs::write(
            dir.join("cue/Game.cue"),
            "FILE \"Game.bin\" BINARY\n  TRACK 01 MODE1/2352\n    INDEX 01 00:00:00\n",
        )
        .unwrap();

        let mut queue = Queue::default();
        for file in ["iso/Data Only.iso", "cue/Game.cue"] {
            let added = add_to_queue(&mut queue, &dir.join(file), false).unwrap();
            assert_eq!(added.games.len(), 1, "{file}");
            assert_eq!(added.games[0].system, "megacd");
            assert_eq!(added.games[0].data_bytes, Some(300 * 2048));
        }
        // The .bin a CUE sheet names is the same game again.
        let again = add_to_queue(&mut queue, &dir.join("cue/Game.bin"), false).unwrap();
        assert_eq!((again.games.len(), again.duplicates), (0, 1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Any file of a game adds that game: here an MSU-1 track.
    #[test]
    fn any_file_of_a_game_adds_it() {
        let dir = temp("anyfile");
        beehive::testpack::generate(&dir).unwrap();
        let mut queue = Queue::default();
        let track = dir.join(format!("{}-1.pcm", beehive::testpack::BASE_NAME));
        let added = add_to_queue(&mut queue, &track, false).unwrap();
        assert_eq!(added.games.len(), 1);
        assert_eq!(added.games[0].system, "snes");
        assert!(added.games[0].files.iter().any(|f| f.kind == "SNES ROM"));
        assert!(added.games[0].files.iter().any(|f| f.kind == "Track 1"));
        assert!(
            added.games[0].fixed_estimate > 0
                && added.games[0].fixed_estimate < added.games[0].estimates[&Preset::Handheld]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The player's view of a .hive, and the library finding it (but not a file that only
    /// has the extension).
    #[test]
    fn hives_are_described_and_found() {
        let dir = temp("hiveinfo");
        beehive::testpack::generate(&dir.join("game")).unwrap();
        let out = dir.join("packs/sub/Test.hive");
        std::fs::create_dir_all(out.parent().unwrap()).unwrap();
        let opts = PackOptions {
            preset: Preset::Handheld,
            audio: None,
            data: DataCodec::ZstdSeekable,
            zstd_level: 3,
            title: None,
        };
        Game::open(&dir.join("game")).unwrap().pack(&out, &opts, &|_| {}, &AtomicBool::new(false)).unwrap();
        std::fs::write(dir.join("packs/broken.hive"), b"not a zip").unwrap();

        let info = serde_json::to_value(hive_info(&out).unwrap()).unwrap();
        assert_eq!(info["system"], "snes");
        assert!(info["tracks"].as_array().unwrap().len() >= 2);
        assert_eq!(info["tracks"][0]["codec"], "ogg");
        assert!(info["tracks"][0]["seconds"].as_f64().unwrap() > 0.0);
        assert!(info["tracks"].as_array().unwrap().iter().any(|t| t["loopSeconds"].is_f64()), "a looping test track");
        assert_eq!(info["parts"][0]["label"], "Table of contents");
        assert!(info["parts"].as_array().unwrap().iter().any(|p| p["label"] == "MSU-1 data"));

        let folders = [dir.join("packs").to_string_lossy().into_owned()];
        let found = scan(&folders, &HashMap::new());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].path, out.to_string_lossy());
        assert_eq!(found[0].codec, "ogg");
        assert!(found[0].original_bytes > found[0].bytes, "{} vs {}", found[0].original_bytes, found[0].bytes);

        // A rescan reuses what it knew of an unchanged file, and reads a changed one again.
        let mut known: HashMap<String, LibraryEntry> = found.iter().map(|e| (e.path.clone(), e.clone())).collect();
        known.get_mut(&found[0].path).unwrap().title = "Remembered".into();
        assert_eq!(scan(&folders, &known)[0].title, "Remembered");
        known.get_mut(&found[0].path).unwrap().bytes += 1;
        assert_ne!(scan(&folders, &known)[0].title, "Remembered");

        // A playlist goes out as music files and an .m3u8 of them, in order.
        let items = vec![
            ExportItem { hive: found[0].path.clone(), number: 4, game: "Test".into(), name: "Boss: Theme".into() },
            ExportItem { hive: found[0].path.clone(), number: 1, game: "Test".into(), name: "Track 1".into() },
        ];
        let folder = export_tracks(&items, &dir, "My List").unwrap();
        assert_eq!(folder, dir.join("My List"));
        assert!(folder.join("01 - Test - Boss_ Theme.ogg").is_file());
        assert!(folder.join("02 - Test - Track 1.ogg").is_file());
        let m3u = std::fs::read_to_string(folder.join("My List.m3u8")).unwrap();
        assert_eq!(m3u, "#EXTM3U\n#EXTINF:10,Test - Boss: Theme\n01 - Test - Boss_ Theme.ogg\n#EXTINF:6,Test - Track 1\n02 - Test - Track 1.ogg\n");
        assert_eq!(export_tracks(&items, &dir, "My List").unwrap(), dir.join("My List (2)"));
        assert_eq!(
            hive_args(vec!["app".into(), out.to_string_lossy().into_owned(), "/nope.hive".into()]),
            vec![out.to_string_lossy().into_owned()]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Two games with the same name from different folders get different pack names.
    #[test]
    fn same_names_get_numbered_outputs() {
        let dest = Path::new("/packs");
        let first = output_name("Game", dest, &[], "hive");
        assert_eq!(first, dest.join("Game.hive"));
        let second = output_name("Game", dest, &[first.to_string_lossy().to_uppercase()], "hive");
        assert_eq!(second, dest.join("Game (2).hive"));
        assert_eq!(output_name("Game", dest, &[first.to_string_lossy().into_owned()], "chd"), dest.join("Game.chd"));
    }
}
