//! Beehive desktop app: a queue of MSU-1, MSU-MD, Sega CD and PC Engine CD games, gathered from any
//! number of folders and game files, each packed into its own `.hive` in a destination
//! folder. All the work is the `beehive` library; this file only connects it to the window
//! (ui/), which keeps the queue and the history of packed games.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use beehive::discgame::DiscGame;
use beehive::game::{find_games, Game};
use beehive::manifest::{DataCodec, System};
use beehive::msu::MsuFolder;
use beehive::pack::{Cancelled, PackOptions, Preset, Progress};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tauri::{AppHandle, Emitter, State};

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

#[derive(Default)]
struct AppState {
    /// Every game added and not removed, by id. Ids are never reused.
    games: Mutex<Queue>,
    cancel: Arc<AtomicBool>,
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
    /// "snes" (MSU-1), "megadrive" (MSU-MD), "megacd" (Sega CD) or "pcecd" (PC Engine CD).
    system: &'static str,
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

fn estimates(fixed: f64, audio_seconds: f64, no_flac: bool) -> BTreeMap<Preset, u64> {
    Preset::ALL
        .into_iter()
        .map(|p| {
            let used = if no_flac { p.without_flac() } else { p };
            (p, (fixed + audio_seconds * audio_rate(used)) as u64)
        })
        .collect()
}

fn describe(id: usize, g: &Game) -> GameInfo {
    match g {
        Game::Msu1(g) => describe_msu1(id, g),
        Game::MsuMd(g) | Game::SegaCd(g) | Game::PceCd(g) => describe_disc(id, g),
    }
}

fn folder_of(p: &Path) -> String {
    p.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
}

fn describe_disc(id: usize, g: &DiscGame) -> GameInfo {
    let audio_seconds = g.audio_seconds();
    let main = g.rom.as_deref().unwrap_or(&g.image);
    let (system, fixed, data_bytes) = match (&g.rom, g.system()) {
        (Some(rom), _) => ("megadrive", size(rom) as f64, None),
        (None, System::Pcecd) => ("pcecd", g.data_bytes() as f64 * DISC_DATA_RATIO, Some(g.data_bytes())),
        (None, _) => ("megacd", g.data_bytes() as f64 * DISC_DATA_RATIO, Some(g.data_bytes())),
    };
    GameInfo {
        id,
        system,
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
    }
}

/// The quality a game is packed at: Genesis Plus GX and Beetle PCE Fast have no FLAC
/// decoder, so for MSU-MD, Sega CD and PC Engine CD games Lossless means High.
fn preset_for(game: &Game, preset: Preset) -> Preset {
    match game {
        Game::MsuMd(_) | Game::SegaCd(_) | Game::PceCd(_) => preset.without_flac(),
        Game::Msu1(_) => preset,
    }
}

/// The same game twice is the same file standing for it.
fn same_game(a: &Game, b: &Game) -> bool {
    let canon = |g: &Game| std::fs::canonicalize(g.main_file()).unwrap_or_else(|_| g.main_file().to_path_buf());
    canon(a) == canon(b)
}

/// Adds the games in a folder, or the one game an `.msu`, `.md`, `.chd`, `.cue` or `.iso`
/// file belongs to,
/// to the queue. Games already in it are counted, not added again.
#[tauri::command]
fn add_source(state: State<'_, AppState>, path: String, recursive: bool) -> Result<AddResult, String> {
    add_to_queue(&mut state.games.lock().unwrap(), Path::new(&path), recursive)
}

fn add_to_queue(queue: &mut Queue, path: &Path, recursive: bool) -> Result<AddResult, String> {
    let path = path.to_path_buf();
    let (root, found) = if path.is_file() {
        let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        if !matches!(ext.as_str(), "msu" | "md" | "gen" | "chd" | "cue" | "iso") {
            return Err(format!(
                "{} isn't a folder, an .msu file, an MSU-MD game's .md, .chd or .cue, or a Sega CD or PC Engine CD disc image (.chd, .cue or .iso).",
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

/// Where a game's pack goes: `<name>.hive` in `dest`, or `<name> (2).hive` and so on if a
/// name in `taken` (packs this run already wrote or will write) is the same.
#[tauri::command]
fn plan_output(state: State<'_, AppState>, id: usize, dest: String, taken: Vec<String>) -> Result<OutputPlan, String> {
    let queue = state.games.lock().unwrap();
    let game = queue.games.get(&id).ok_or("that game is no longer in the queue")?;
    let output = output_name(game.name(), Path::new(&dest), &taken);
    Ok(OutputPlan { exists: output.exists(), output: output.to_string_lossy().into_owned() })
}

fn output_name(base: &str, dest: &Path, taken: &[String]) -> PathBuf {
    let taken: Vec<String> = taken.iter().map(|t| t.to_lowercase()).collect();
    let mut n = 1;
    loop {
        let name = if n == 1 { format!("{base}.hive") } else { format!("{base} ({n}).hive") };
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
        seconds: f64,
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
/// sending "progress" events while it works.
#[tauri::command]
async fn pack_game(
    app: AppHandle,
    state: State<'_, AppState>,
    id: usize,
    output: String,
    preset: Preset,
) -> Result<GameOutcome, String> {
    let game = state.games.lock().unwrap().games.get(&id).cloned().ok_or("that game is no longer in the queue")?;
    let output = PathBuf::from(output);
    if let Some(dir) = output.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("can't create {}: {e}", dir.display()))?;
    }
    let cancel = state.cancel.clone();
    cancel.store(false, Ordering::Relaxed);

    tauri::async_runtime::spawn_blocking(move || {
        let preset = preset_for(&game, preset);
        let opts = PackOptions { preset, audio: None, data: DataCodec::ZstdSeekable, zstd_level: 19, title: None };
        let report = |p: Progress| {
            let _ = app.emit("progress", GameProgress { id, progress: p });
        };
        let started = Instant::now();
        match game.pack(&output, &opts, &report, &cancel) {
            Ok(r) => GameOutcome::Done {
                id,
                output: output.to_string_lossy().into_owned(),
                original_bytes: r.original_bytes,
                packed_bytes: r.packed_bytes,
                preset,
                seconds: started.elapsed().as_secs_f64(),
            },
            Err(e) if e.downcast_ref::<Cancelled>().is_some() => GameOutcome::Cancelled { id },
            Err(e) => GameOutcome::Failed { id, message: format!("{e:#}") },
        }
    })
    .await
    .map_err(|e| e.to_string())
}

/// Stops the game being packed: it stops soon and leaves no file.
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

/// Does this file still exist? (Finished packs in the history may have been moved.)
#[tauri::command]
fn file_exists(path: String) -> bool {
    Path::new(&path).is_file()
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(AppState::default())
        .invoke_handler(tauri::generate_handler![
            add_source,
            remove_game,
            plan_output,
            pack_game,
            cancel_pack,
            check_hive,
            file_exists
        ])
        .run(tauri::generate_context!())
        .expect("error while running Beehive");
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
            seconds: 1.5,
        })
        .unwrap();
        assert_eq!(
            done,
            serde_json::json!({
                "status": "done", "id": 3, "output": "x.hive", "originalBytes": 10, "packedBytes": 5,
                "preset": "high", "seconds": 1.5,
            })
        );
        let dir = temp("names");
        beehive::testpack::generate(&dir).unwrap();
        let game = Game::open(&dir).unwrap();
        let info = serde_json::to_value(describe(0, &game)).unwrap();
        let steps: Vec<&String> = info["estimates"].as_object().unwrap().keys().collect();
        assert_eq!(steps, ["archival", "balanced", "handheld", "high", "small", "smallest", "tiny"]);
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
        // The .bin beside the .cue isn't a game of its own.
        let Err(err) = add_to_queue(&mut queue, &dir.join("cue/Game.bin"), false) else { panic!("a .bin was added") };
        assert!(err.contains("isn't a folder"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Two games with the same name from different folders get different pack names.
    #[test]
    fn same_names_get_numbered_outputs() {
        let dest = Path::new("/packs");
        let first = output_name("Game", dest, &[]);
        assert_eq!(first, dest.join("Game.hive"));
        let second = output_name("Game", dest, &[first.to_string_lossy().to_uppercase()]);
        assert_eq!(second, dest.join("Game (2).hive"));
    }
}
