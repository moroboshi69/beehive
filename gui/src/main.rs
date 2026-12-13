//! Beehive desktop app: finds the MSU-1, MSU-MD and Sega CD games in a folder (or one
//! game's `.msu`, `.md` or `.chd`) and packs each into its own `.hive` in a destination folder. All the work is the `beehive` library;
//! this file only connects it to the window (ui/).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use beehive::manifest::DataCodec;
use beehive::game::{find_games, Game};
use beehive::msu::MsuFolder;
use beehive::discgame::DiscGame;
use beehive::pack::{Cancelled, PackOptions, Preset, Progress};
use serde::Serialize;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, State};

/// Bytes per second of music each preset produced on a real game (F-Zero (BS) MSU-1,
/// 53 minutes of music). Only for estimates: music varies, especially for FLAC.
const RATE_HANDHELD: f64 = 16_500.0;
const RATE_BALANCED: f64 = 23_500.0;
const RATE_ARCHIVAL: f64 = 111_000.0;
/// Rough share of the data file left after zstd; FMV data varies a lot.
const DATA_RATIO: f64 = 0.75;
/// Rough share of a Sega CD data track (2048-byte sectors) left after zstd.
const DISC_DATA_RATIO: f64 = 0.6;

#[derive(Default)]
struct AppState {
    /// Games from the last scan; the window refers to them by index.
    games: Mutex<Vec<Game>>,
    cancel: Arc<AtomicBool>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Estimates {
    handheld: u64,
    balanced: u64,
    archival: u64,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct GameInfo {
    id: usize,
    /// "snes" (MSU-1), "megadrive" (MSU-MD) or "megacd" (Sega CD).
    system: &'static str,
    name: String,
    /// The game's folder, relative to the scanned folder ("" for the folder itself).
    folder: String,
    rom_name: String,
    tracks: usize,
    audio_seconds: f64,
    source_bytes: u64,
    data_bytes: Option<u64>,
    warnings: Vec<String>,
    /// MSU-MD and Sega CD: Genesis Plus GX can't play FLAC, so Archival packs this game at
    /// Balanced.
    no_flac: bool,
    estimates: Estimates,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Problem {
    path: String,
    message: String,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct ScanResult {
    source_dir: String,
    games: Vec<GameInfo>,
    problems: Vec<Problem>,
}

fn size(p: &Path) -> u64 {
    std::fs::metadata(p).map(|m| m.len()).unwrap_or(0)
}

fn describe(id: usize, g: &Game, root: &Path) -> GameInfo {
    match g {
        Game::Msu1(g) => describe_msu1(id, g, root),
        Game::MsuMd(g) | Game::SegaCd(g) => describe_disc(id, g, root),
    }
}

fn relative_folder(rom: &Path, root: &Path) -> String {
    rom.parent().and_then(|p| p.strip_prefix(root).ok()).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
}

fn describe_disc(id: usize, g: &DiscGame, root: &Path) -> GameInfo {
    let audio_seconds = g.audio_seconds();
    let main = g.rom.as_deref().unwrap_or(&g.chd);
    let (system, fixed, data_bytes) = match &g.rom {
        Some(rom) => ("megadrive", size(rom) as f64, None),
        None => ("megacd", g.data_bytes() as f64 * DISC_DATA_RATIO, Some(g.data_bytes())),
    };
    let est = |rate: f64| (fixed + audio_seconds * rate) as u64;
    GameInfo {
        id,
        system,
        name: g.base_name.clone(),
        folder: relative_folder(main, root),
        rom_name: main.file_name().unwrap().to_string_lossy().into_owned(),
        tracks: g.toc.audio_tracks().count(),
        audio_seconds,
        source_bytes: g.source_bytes(),
        data_bytes,
        warnings: Vec::new(),
        no_flac: true,
        estimates: Estimates {
            handheld: est(RATE_HANDHELD),
            balanced: est(RATE_BALANCED),
            archival: est(RATE_BALANCED),
        },
    }
}

/// The preset a game is packed with: Genesis Plus GX has no FLAC decoder, so for MSU-MD
/// and Sega CD games Archival means Balanced.
fn preset_for(game: &Game, preset: Preset) -> Preset {
    match (game, preset) {
        (Game::MsuMd(_) | Game::SegaCd(_), Preset::Archival) => Preset::Balanced,
        _ => preset,
    }
}

fn describe_msu1(id: usize, g: &MsuFolder, root: &Path) -> GameInfo {
    let rom_bytes = size(&g.rom);
    let data_bytes = g.data.as_deref().map(size);
    let track_bytes: Vec<u64> = g.tracks.iter().map(|(_, p)| size(p)).collect();
    let audio_seconds: f64 = track_bytes.iter().map(|b| b.saturating_sub(8) as f64 / 4.0 / 44_100.0).sum();
    let fixed = rom_bytes as f64 + data_bytes.unwrap_or(0) as f64 * DATA_RATIO;
    let est = |rate: f64| (fixed + audio_seconds * rate) as u64;
    GameInfo {
        id,
        system: "snes",
        name: g.base_name.clone(),
        folder: relative_folder(&g.rom, root),
        rom_name: g.rom.file_name().unwrap().to_string_lossy().into_owned(),
        tracks: g.tracks.len(),
        audio_seconds,
        source_bytes: rom_bytes + data_bytes.unwrap_or(0) + track_bytes.iter().sum::<u64>(),
        data_bytes,
        warnings: g.warnings.clone(),
        no_flac: false,
        estimates: Estimates {
            handheld: est(RATE_HANDHELD),
            balanced: est(RATE_BALANCED),
            archival: est(RATE_ARCHIVAL),
        },
    }
}

/// Finds the games in a folder, or the one game an `.msu`, `.md` or `.chd` file belongs to.
#[tauri::command]
fn scan_source(state: State<'_, AppState>, path: String, recursive: bool) -> Result<ScanResult, String> {
    let path = PathBuf::from(path);
    let (root, found) = if path.is_file() {
        let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        if !matches!(ext.as_str(), "msu" | "md" | "gen" | "chd") {
            return Err(format!(
                "{} isn't a folder, an .msu file, an MSU-MD game's .md or .chd, or a Sega CD .chd.",
                path.file_name().unwrap_or_default().to_string_lossy()
            ));
        }
        let root = path.parent().unwrap_or(Path::new("/")).to_path_buf();
        let game = Game::open(&path).map_err(|e| format!("{e:#}"))?;
        (root, vec![Ok(game)])
    } else {
        let found = find_games(&path, recursive).map_err(|e| format!("{e:#}"))?;
        (path, found)
    };

    let mut games = Vec::new();
    let mut problems = Vec::new();
    for g in found {
        match g {
            Ok(g) => games.push(g),
            Err(p) => problems.push(Problem {
                path: p.path.strip_prefix(&root).unwrap_or(&p.path).to_string_lossy().into_owned(),
                message: p.message,
            }),
        }
    }
    let infos = games.iter().enumerate().map(|(i, g)| describe(i, g, &root)).collect();
    *state.games.lock().unwrap() = games;
    Ok(ScanResult { source_dir: root.to_string_lossy().into_owned(), games: infos, problems })
}

/// Output file for each game: `<name>.hive` in `dest`, with " (2)" and so on added when
/// two games in one batch share a name.
fn output_names(games: &[Game], ids: &[usize], dest: &Path) -> Vec<PathBuf> {
    let mut used = HashSet::new();
    ids.iter()
        .map(|&id| {
            let base = games[id].name();
            let mut n = 1;
            loop {
                let name = if n == 1 { format!("{base}.hive") } else { format!("{base} ({n}).hive") };
                if used.insert(name.to_lowercase()) {
                    break dest.join(name);
                }
                n += 1;
            }
        })
        .collect()
}

/// Which of these games already have a pack in `dest` (by game id).
#[tauri::command]
fn existing_outputs(state: State<'_, AppState>, ids: Vec<usize>, dest: String) -> Result<Vec<usize>, String> {
    let games = state.games.lock().unwrap();
    if ids.iter().any(|&id| id >= games.len()) {
        return Err("the game list changed; scan again".into());
    }
    let outs = output_names(&games, &ids, Path::new(&dest));
    Ok(ids.iter().zip(outs).filter(|(_, o)| o.exists()).map(|(&id, _)| id).collect())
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
    Packing { id: usize, output: String },
    Done { id: usize, output: String, original_bytes: u64, packed_bytes: u64 },
    Skipped { id: usize, output: String },
    Failed { id: usize, message: String },
    Cancelled { id: usize },
}

#[derive(Serialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
struct BatchSummary {
    packed: usize,
    skipped: usize,
    failed: usize,
    cancelled: bool,
    original_bytes: u64,
    packed_bytes: u64,
}

/// Packs each game into `dest`, one after another, sending "game" events as each starts
/// and ends and "progress" events while it packs. Existing packs are replaced only if
/// `replace`; otherwise those games are skipped.
#[tauri::command]
async fn pack_games(
    app: AppHandle,
    state: State<'_, AppState>,
    ids: Vec<usize>,
    dest: String,
    preset: Preset,
    replace: bool,
) -> Result<BatchSummary, String> {
    let games = state.games.lock().unwrap().clone();
    if ids.iter().any(|&id| id >= games.len()) {
        return Err("the game list changed; scan again".into());
    }
    let dest = PathBuf::from(dest);
    std::fs::create_dir_all(&dest).map_err(|e| format!("can't create {}: {e}", dest.display()))?;
    let cancel = state.cancel.clone();
    cancel.store(false, Ordering::Relaxed);

    tauri::async_runtime::spawn_blocking(move || {
        let outputs = output_names(&games, &ids, &dest);
        let mut sum = BatchSummary::default();
        let opts = |preset| PackOptions { preset, audio: None, data: DataCodec::ZstdSeekable, zstd_level: 19, title: None };
        for (&id, output) in ids.iter().zip(outputs) {
            let out = output.to_string_lossy().into_owned();
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            if output.exists() && !replace {
                sum.skipped += 1;
                let _ = app.emit("game", GameOutcome::Skipped { id, output: out });
                continue;
            }
            let _ = app.emit("game", GameOutcome::Packing { id, output: out.clone() });
            let report = |p: Progress| {
                let _ = app.emit("progress", GameProgress { id, progress: p });
            };
            let opts = opts(preset_for(&games[id], preset));
            match games[id].pack(&output, &opts, &report, &cancel) {
                Ok(r) => {
                    sum.packed += 1;
                    sum.original_bytes += r.original_bytes;
                    sum.packed_bytes += r.packed_bytes;
                    let _ = app.emit(
                        "game",
                        GameOutcome::Done { id, output: out, original_bytes: r.original_bytes, packed_bytes: r.packed_bytes },
                    );
                }
                Err(e) if e.downcast_ref::<Cancelled>().is_some() => {
                    sum.cancelled = true;
                    let _ = app.emit("game", GameOutcome::Cancelled { id });
                    break;
                }
                Err(e) => {
                    sum.failed += 1;
                    let _ = app.emit("game", GameOutcome::Failed { id, message: format!("{e:#}") });
                }
            }
        }
        sum.cancelled |= cancel.load(Ordering::Relaxed);
        sum
    })
    .await
    .map_err(|e| e.to_string())
}

/// Stops the batch: the game being packed stops soon and leaves no file; the rest are
/// not started.
#[tauri::command]
fn cancel_pack(state: State<'_, AppState>) {
    state.cancel.store(true, Ordering::Relaxed);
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

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(AppState::default())
        .invoke_handler(tauri::generate_handler![scan_source, existing_outputs, pack_games, cancel_pack, check_hive])
        .run(tauri::generate_context!())
        .expect("error while running Beehive");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The window reads these exact names (ui/app.js); a snake_case field shows as "undefined".
    #[test]
    fn game_events_use_the_names_the_window_reads() {
        let done = serde_json::to_value(GameOutcome::Done {
            id: 3, output: "x.hive".into(), original_bytes: 10, packed_bytes: 5,
        }).unwrap();
        assert_eq!(done, serde_json::json!({
            "status": "done", "id": 3, "output": "x.hive", "originalBytes": 10, "packedBytes": 5,
        }));
        let sum = serde_json::to_value(BatchSummary { packed: 1, original_bytes: 10, packed_bytes: 5, ..Default::default() }).unwrap();
        assert_eq!(sum["originalBytes"], 10);
        assert_eq!(sum["packedBytes"], 5);
    }

    /// An MSU-MD game in a folder shows as a Mega Drive game, and Archival (FLAC, which
    /// Genesis Plus GX can't play) packs it at Balanced instead of failing.
    #[test]
    fn msu_md_games_are_listed_and_never_get_flac() {
        let dir = std::env::temp_dir().join(format!("beehive-gui-md-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Test Disc.md"), vec![0u8; 16 * 1024]).unwrap();
        std::fs::copy(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../packager/tests/fixtures/test-disc-audio.chd"),
            dir.join("Test Disc.chd"),
        )
        .unwrap();

        let games: Vec<Game> = find_games(&dir, false).unwrap().into_iter().map(|g| g.unwrap()).collect();
        assert_eq!(games.len(), 1);
        let info = serde_json::to_value(describe(0, &games[0], &dir)).unwrap();
        assert_eq!(info["system"], "megadrive");
        assert_eq!(info["noFlac"], true);
        assert_eq!(info["tracks"], 2);
        assert_eq!(info["estimates"]["archival"], info["estimates"]["balanced"]);

        assert_eq!(preset_for(&games[0], Preset::Archival), Preset::Balanced);
        assert_eq!(preset_for(&games[0], Preset::Handheld), Preset::Handheld);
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

    /// A Sega CD disc on its own shows as a Sega CD game with its data track's size, and
    /// packs at Balanced when Archival is picked.
    #[test]
    fn sega_cd_games_are_listed_and_never_get_flac() {
        let dir = std::env::temp_dir().join(format!("beehive-gui-scd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../packager/tests/fixtures/test-segacd.chd"),
            dir.join("Fake Sega CD.chd"),
        )
        .unwrap();

        let games: Vec<Game> = find_games(&dir, false).unwrap().into_iter().map(|g| g.unwrap()).collect();
        assert_eq!(games.len(), 1);
        let info = serde_json::to_value(describe(0, &games[0], &dir)).unwrap();
        assert_eq!(info["system"], "megacd");
        assert_eq!(info["romName"], "Fake Sega CD.chd");
        assert_eq!(info["dataBytes"], 300 * 2048);
        assert_eq!(info["noFlac"], true);
        assert_eq!(info["tracks"], 2);
        assert_eq!(preset_for(&games[0], Preset::Archival), Preset::Balanced);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
