//! What the app shows of a game file beyond its music: `.chd` disc images (track list,
//! CD audio for the player, a full check, library entries), the pictures and facts kept
//! in a `.hive` (shown in its Info panel, fetched from libretro-thumbnails when a pack
//! is made, and changed from the Info panel), and every other fact about either file.

use crate::{art, art_dir, size, system_id, title_of, CheckResult, HiveInfo, HivePart, HiveTrack, LibraryEntry};
use anyhow::{bail, Context};
use beehive::chd_info::{self, ChdAudioStream, ChdDisc};
use beehive::manifest::{DataCodec, Manifest, MediaKind};
use beehive::media::{name_tags, update_media, MediaChange, Picture};
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{AppHandle, Emitter, State};

pub fn is_chd(p: &Path) -> bool {
    p.extension().is_some_and(|x| x.eq_ignore_ascii_case("chd"))
}

/// A `.hive` or a `.chd`: the files the player and library open.
pub fn is_game_file(p: &Path) -> bool {
    is_chd(p) || p.extension().is_some_and(|x| x.eq_ignore_ascii_case("hive"))
}

// ---------- playing ----------

/// A track the player has open: from a `.hive`, or CD audio from a `.chd`.
pub enum PlayStream {
    Hive(beehive::hive::TrackStream),
    Chd(ChdAudioStream),
}

impl PlayStream {
    pub fn open(path: &Path, number: u16) -> anyhow::Result<PlayStream> {
        Ok(if is_chd(path) {
            PlayStream::Chd(ChdAudioStream::open(path, number)?)
        } else {
            PlayStream::Hive(beehive::hive::TrackStream::open(path, number)?)
        })
    }

    pub fn frames(&self) -> u64 {
        match self {
            PlayStream::Hive(s) => s.frames(),
            PlayStream::Chd(s) => s.frames(),
        }
    }

    pub fn read(&mut self, max: usize) -> anyhow::Result<Vec<f32>> {
        match self {
            PlayStream::Hive(s) => s.read(max),
            PlayStream::Chd(s) => s.read(max),
        }
    }
}

// ---------- facts ----------

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Fact {
    pub label: String,
    pub value: String,
}

fn fact(label: &str, value: impl Into<String>) -> Fact {
    Fact { label: label.into(), value: value.into() }
}

fn minutes(sectors: u64) -> String {
    let s = sectors / 75;
    format!("{}:{:02}", s / 60, s % 60)
}

fn system_name(id: &str) -> &'static str {
    match id {
        "snes" => "SNES (MSU-1)",
        "megadrive" => "Mega Drive (MSU-MD)",
        "megacd" => "Sega CD",
        "pcecd" => "PC Engine CD",
        "psx" => "PlayStation",
        "saturn" => "Saturn",
        "dreamcast" => "Dreamcast",
        "psp" => "PSP",
        _ => "CD",
    }
}

/// The Info panel's facts about a `.hive`.
pub fn hive_facts(m: &Manifest, sizes: &HashMap<String, u64>) -> Vec<Fact> {
    let mut f = vec![
        fact("File", format!("Beehive pack (.hive), format version {}", m.version)),
        fact("System", system_name(system_id(m.system))),
    ];
    if let Some(t) = &m.title {
        f.push(fact("Title", t.clone()));
    }
    if let Some(c) = &m.created_by {
        f.push(fact("Made by", c.clone()));
    }
    if let Some(r) = &m.rom {
        let bytes = sizes.get(&r.path).copied().unwrap_or(0);
        f.push(fact("ROM", format!("{} · {} · SHA-1 {}", r.path, beehive::pack::human(bytes), r.sha1)));
    }
    let codec = |c: DataCodec| if c == DataCodec::ZstdSeekable { "zstd, seekable" } else { "stored as is" };
    if let Some(d) = &m.data {
        f.push(fact(
            "MSU-1 data",
            format!("{} uncompressed ({}) · SHA-1 {}", beehive::pack::human(d.size), codec(d.codec), d.sha1),
        ));
    }
    if let Some(d) = &m.disc {
        let data = d.toc.iter().filter(|t| t.kind == beehive::manifest::TocTrackType::Data).count();
        f.push(fact(
            "Disc",
            format!("{} tracks ({} data, {} audio) · {}", d.toc.len(), data, d.toc.len() - data, minutes(d.end)),
        ));
        if let Some(dd) = &d.data {
            f.push(fact(
                "Disc data",
                format!("{} sectors of {} bytes ({}) · SHA-1 {}", dd.sectors, dd.sector_size, codec(dd.codec), dd.sha1),
            ));
        }
    }
    let mut codecs: Vec<&str> = m.tracks.iter().map(|t| t.codec.extension()).collect();
    codecs.sort();
    codecs.dedup();
    if !m.tracks.is_empty() {
        let names: Vec<&str> = codecs
            .iter()
            .map(|c| match *c {
                "ogg" => "Ogg Vorbis",
                "flac" => "FLAC (lossless)",
                _ => "PCM (uncompressed)",
            })
            .collect();
        f.push(fact("Music", format!("{} tracks · {}", m.tracks.len(), names.join(", "))));
    }
    f
}

/// The pictures and facts kept in a `.hive`, as the window shows them.
#[derive(Serialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct MediaView {
    pub name: Option<String>,
    pub tags: Vec<String>,
    pub source: Option<String>,
    pub updated: Option<String>,
    pub pictures: Vec<PictureView>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct PictureView {
    /// "boxart", "title_screen" or "screenshot".
    pub kind: &'static str,
    pub source: Option<String>,
}

pub fn media_view(m: &Manifest) -> MediaView {
    MediaView {
        name: m.media.name.clone(),
        tags: m.media.tags.clone(),
        source: m.media.source.clone(),
        updated: m.media.updated.clone(),
        pictures: m.media.files().map(|(k, f)| PictureView { kind: k.id(), source: f.source.clone() }).collect(),
    }
}

// ---------- .chd files ----------

/// The console a `.chd` is for, as the app names systems ("cd" if it can't tell).
fn chd_system(path: &Path, disc: &ChdDisc) -> &'static str {
    if disc.gdrom {
        return "dreamcast";
    }
    if disc.dvd {
        return "psp";
    }
    use beehive::game::Game;
    match Game::open(path) {
        Ok(Game::SegaCd(_)) => "megacd",
        Ok(Game::PceCd(_)) => "pcecd",
        Ok(Game::Saturn(_)) => "saturn",
        Ok(Game::MsuMd(_)) => "megadrive",
        _ => beehive::disc::read_image(path)
            .ok()
            .and_then(|toc| beehive::discgame::chd_only_system(&toc).ok().flatten())
            .map_or("cd", system_id),
    }
}

fn stem(path: &Path) -> String {
    path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

/// A `.chd` as the player shows it: its audio tracks to play, every track as a part.
pub fn chd_info(path: &Path) -> anyhow::Result<HiveInfo> {
    let disc = chd_info::read_disc(path)?;
    let system = chd_system(path, &disc);
    let tracks: Vec<HiveTrack> = disc
        .tracks
        .iter()
        .filter(|t| t.is_audio())
        .map(|t| HiveTrack {
            number: u16::from(t.number),
            codec: "cd",
            seconds: t.seconds(),
            loop_seconds: None,
            bytes: t.sectors * 2352,
        })
        .collect();
    let parts = disc
        .tracks
        .iter()
        .map(|t| HivePart {
            label: format!("Track {} ({})", t.number, if t.is_audio() { "audio" } else { "data" }),
            entry: t.kind.clone(),
            bytes: t.sectors * 2352,
            original: None,
        })
        .collect();
    let sectors: u64 = disc.tracks.iter().map(|t| t.sectors).sum();
    let data = disc.tracks.iter().filter(|t| !t.is_audio()).count();
    let mut facts = vec![
        fact(
            "File",
            format!(
                "CHD version {} ({})",
                disc.version,
                if disc.gdrom {
                    "Dreamcast GD-ROM"
                } else if disc.dvd {
                    "DVD image"
                } else {
                    "CD image"
                }
            ),
        ),
        fact("System", system_name(system)),
        fact(
            "Disc",
            format!(
                "{} tracks ({} data, {} audio) · {}",
                disc.tracks.len(),
                data,
                disc.tracks.len() - data,
                minutes(sectors)
            ),
        ),
        fact("Uncompressed", beehive::pack::human(disc.logical_bytes)),
        fact("Compression", if disc.codecs.is_empty() { "none".to_string() } else { disc.codecs.join(", ") }),
    ];
    if let Some(s) = &disc.data_sha1 {
        facts.push(fact("Data SHA-1", s.clone()));
    }
    if let Some(s) = &disc.sha1 {
        facts.push(fact("SHA-1", s.clone()));
    }
    Ok(HiveInfo {
        path: path.to_string_lossy().into_owned(),
        title: stem(path),
        system,
        bytes: size(path),
        created_by: None,
        seconds: tracks.iter().map(|t| t.seconds).sum(),
        tracks,
        parts,
        kind: "chd",
        media: MediaView::default(),
        facts,
    })
}

pub fn chd_library_entry(p: &Path, meta: &std::fs::Metadata) -> Option<LibraryEntry> {
    let disc = chd_info::read_disc(p).ok()?;
    let audio: Vec<_> = disc.tracks.iter().filter(|t| t.is_audio()).collect();
    Some(LibraryEntry {
        title: stem(p),
        system: chd_system(p, &disc).to_string(),
        tracks: audio.len(),
        seconds: audio.iter().map(|t| t.seconds()).sum(),
        bytes: meta.len(),
        modified: crate::modified_secs(meta),
        original_bytes: disc.logical_bytes / 2448 * 2352,
        codec: "cd".into(),
        path: p.to_string_lossy().into_owned(),
        pictures: Vec::new(),
        discs: Vec::new(),
    })
}

/// "Check this file" for a `.chd`: every hunk read and the data's SHA-1 compared with
/// the one the CHD was made with (like `chdman verify`).
pub fn check_chd(p: &Path) -> Result<CheckResult, String> {
    let disc = chd_info::read_disc(p).map_err(|e| format!("{e:#}"))?;
    chd_info::verify(p, &AtomicBool::new(false)).map_err(|e| format!("{e:#}"))?;
    Ok(CheckResult {
        title: stem(p),
        tracks: disc.tracks.iter().filter(|t| t.is_audio()).count(),
        codec: "cd".into(),
        bytes: size(p),
    })
}

// ---------- pictures in a .hive ----------

fn kind_of(id: &str) -> Result<MediaKind, String> {
    MediaKind::ALL.into_iter().find(|k| k.id() == id).ok_or_else(|| format!("{id} isn't a kind of picture"))
}

fn hive_only(path: &Path) -> Result<(), String> {
    if is_chd(path) {
        return Err("pictures can only be kept in a .hive (a .chd has no room for them)".into());
    }
    Ok(())
}

/// Fetches box art, title screen and screenshot from libretro-thumbnails under `name`
/// (or the best match for the pack's title) and stores them in the pack.
async fn fetch_and_store(app: &AppHandle, path: &Path, name: Option<String>) -> anyhow::Result<()> {
    let dir = art_dir(app).map_err(anyhow::Error::msg)?;
    fetch_into(&dir, path, name).await
}

/// `fetch_and_store` with the picture cache in `dir`.
async fn fetch_into(dir: &Path, path: &Path, name: Option<String>) -> anyhow::Result<()> {
    let dir = dir.to_path_buf();
    let m = beehive::hive::manifest(path)?;
    let system = system_id(m.system);
    let title = title_of(&m, path);
    let name = match name.filter(|n| !n.is_empty()) {
        Some(n) => n,
        None => {
            let names = art::index(&dir, system).await?;
            art::best_matches(&names, &title, 1)
                .pop()
                .context("libretro-thumbnails has no pictures that match this game's title")?
        }
    };
    let mut pictures = Vec::new();
    let mut missing = Vec::new();
    for (kind, from) in [
        (MediaKind::Boxart, art::Kind::Boxart),
        (MediaKind::TitleScreen, art::Kind::Title),
        (MediaKind::Screenshot, art::Kind::Snap),
    ] {
        match art::picture_of(&dir, system, from, &name).await {
            Ok(file) => pictures.push(Picture {
                kind,
                bytes: std::fs::read(file)?,
                source: art::source_url(system, from, &name),
            }),
            Err(_) => missing.push(kind),
        }
    }
    if pictures.is_empty() {
        bail!("libretro-thumbnails has no pictures for {name}");
    }
    let change = MediaChange {
        pictures,
        remove: missing,
        tags: Some(name_tags(&name)),
        name: Some(name),
        source: Some("libretro-thumbnails".into()),
    };
    let p = path.to_path_buf();
    tauri::async_runtime::spawn_blocking(move || update_media(&p, &change)).await??;
    Ok(())
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct MediaAdded {
    path: String,
    error: Option<String>,
}

/// After a pack is made: its pictures, fetched and stored without holding up the queue.
pub fn embed_in_background(app: AppHandle, path: PathBuf) {
    tauri::async_runtime::spawn(async move {
        let r = fetch_and_store(&app, &path, None).await;
        let _ = app.emit(
            "media-added",
            MediaAdded { path: path.to_string_lossy().into_owned(), error: r.err().map(|e| format!("{e:#}")) },
        );
    });
}

async fn info_after(path: PathBuf) -> Result<HiveInfo, String> {
    tauri::async_runtime::spawn_blocking(move || crate::hive_info(&path).map_err(|e| format!("{e:#}")))
        .await
        .map_err(|e| e.to_string())?
}

/// One picture stored in a `.hive` (empty if it has none of that kind).
#[tauri::command]
pub async fn hive_picture(path: String, kind: String) -> Result<tauri::ipc::Response, String> {
    let kind = kind_of(&kind)?;
    tauri::async_runtime::spawn_blocking(move || {
        // A multi-disc game's pictures are its first disc's.
        let mut p = PathBuf::from(&path);
        if beehive::multidisc::is_m3u(&p) {
            p = beehive::multidisc::read_m3u(&p).ok().and_then(|l| l.into_iter().next()).unwrap_or(p);
        }
        let bytes = beehive::media::read_picture(&p, kind).map_err(|e| format!("{e:#}"))?;
        Ok(tauri::ipc::Response::new(bytes.unwrap_or_default()))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Fetches the pictures again (from `name`, a libretro name, or the best match) and
/// stores them in the `.hive`.
#[tauri::command]
pub async fn media_fetch(app: AppHandle, path: String, name: Option<String>) -> Result<HiveInfo, String> {
    let p = PathBuf::from(&path);
    hive_only(&p)?;
    fetch_and_store(&app, &p, name).await.map_err(|e| format!("{e:#}"))?;
    info_after(p).await
}

/// Stores a picture file the user chose as one of the `.hive`'s pictures.
#[tauri::command]
pub async fn media_set_file(path: String, kind: String, file: String) -> Result<HiveInfo, String> {
    let p = PathBuf::from(&path);
    hive_only(&p)?;
    let kind = kind_of(&kind)?;
    let bytes = std::fs::read(&file).map_err(|e| format!("can't read {file}: {e}"))?;
    let change =
        MediaChange { pictures: vec![Picture { kind, bytes, source: Some("file".into()) }], ..Default::default() };
    let q = p.clone();
    tauri::async_runtime::spawn_blocking(move || update_media(&q, &change))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))?;
    info_after(p).await
}

/// Takes pictures out of a `.hive` (all of them, and the facts, when `kinds` is empty).
#[tauri::command]
pub async fn media_remove(path: String, kinds: Vec<String>) -> Result<HiveInfo, String> {
    let p = PathBuf::from(&path);
    hive_only(&p)?;
    let all = kinds.is_empty();
    let remove =
        if all { MediaKind::ALL.to_vec() } else { kinds.iter().map(|k| kind_of(k)).collect::<Result<_, _>>()? };
    let change = MediaChange { remove, name: all.then(String::new), tags: all.then(Vec::new), ..Default::default() };
    let q = p.clone();
    tauri::async_runtime::spawn_blocking(move || update_media(&q, &change))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))?;
    info_after(p).await
}

/// Settings: whether new `.hive` files get pictures.
#[tauri::command]
pub fn set_embed_media(state: State<'_, crate::AppState>, on: bool) {
    state.no_media.store(!on, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fetches real pictures from libretro-thumbnails into a copy of a test pack
    /// (needs the internet: `cargo test -p beehive-gui -- --ignored fetch`).
    #[test]
    #[ignore]
    fn fetch_pictures_into_a_pack() {
        let dir = std::env::temp_dir().join(format!("beehive-fetch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../packager/tests/fixtures/test-segacd.chd");
        let hive = dir.join("t.hive");
        let game = beehive::game::Game::open(&fixture).unwrap();
        let opts = beehive::pack::PackOptions {
            preset: beehive::pack::Preset::Handheld,
            audio: None,
            data: DataCodec::ZstdSeekable,
            zstd_level: 3,
            title: None,
        };
        game.make(&hive, Default::default(), &opts, &|_| {}, &AtomicBool::new(false)).unwrap();
        tauri::async_runtime::block_on(fetch_into(&dir.join("cache"), &hive, Some("Sonic CD (USA)".into()))).unwrap();
        let m = beehive::verify::verify(&hive).unwrap();
        assert_eq!(m.media.name.as_deref(), Some("Sonic CD (USA)"));
        assert_eq!(m.media.tags, vec!["USA"]);
        let kinds: Vec<&str> = m.media.files().map(|(k, _)| k.id()).collect();
        assert_eq!(kinds, vec!["boxart", "title_screen", "screenshot"]);
        let info = crate::hive_info(&hive).unwrap();
        assert_eq!(info.media.pictures.len(), 3);
        // Pictures off again.
        let change = MediaChange {
            remove: MediaKind::ALL.to_vec(),
            name: Some(String::new()),
            tags: Some(vec![]),
            ..Default::default()
        };
        update_media(&hive, &change).unwrap();
        assert!(beehive::verify::verify(&hive).unwrap().media.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
