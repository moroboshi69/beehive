//! Pictures inside a `.hive` (SPEC.md §12): adding, replacing and removing them keeps
//! every other entry byte for byte, and the pack still passes a full check.

use beehive::manifest::{DataCodec, MediaKind};
use beehive::media::{read_picture, update_media, MediaChange, Picture};
use beehive::pack::{pack_with, PackOptions, Preset};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("beehive-media-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Every entry but the manifest and pictures, with its bytes.
fn payload(hive: &Path) -> Vec<(String, Vec<u8>)> {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(hive).unwrap()).unwrap();
    let mut out = Vec::new();
    for i in 0..zip.len() {
        let mut e = zip.by_index(i).unwrap();
        let name = e.name().unwrap().to_string();
        if name == "manifest.json" || name.starts_with("media/") {
            continue;
        }
        let mut b = Vec::new();
        e.read_to_end(&mut b).unwrap();
        out.push((name, b));
    }
    out
}

fn png(tag: u8) -> Vec<u8> {
    let mut v = b"\x89PNG\r\n\x1a\n".to_vec();
    v.extend([tag; 40]);
    v
}

#[test]
fn pictures_go_in_and_out_of_a_pack() {
    let dir = scratch("pics");
    let chd = dir.join("Fake Sega CD.chd");
    std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/test-segacd.chd"), &chd).unwrap();
    let hive = dir.join("game.hive");
    let opts = PackOptions {
        preset: Preset::Handheld,
        audio: None,
        data: DataCodec::ZstdSeekable,
        zstd_level: 3,
        title: None,
    };
    pack_with(&chd, &hive, &opts, &|_| {}, &AtomicBool::new(false)).unwrap();
    let before = payload(&hive);
    assert!(beehive::verify::verify(&hive).unwrap().media.is_empty());

    let change = MediaChange {
        pictures: vec![
            Picture { kind: MediaKind::Boxart, bytes: png(1), source: Some("https://example.invalid/box.png".into()) },
            Picture {
                kind: MediaKind::Screenshot,
                bytes: vec![0xFF, 0xD8, 0xFF, 0xE0, 9, 9],
                source: Some("file".into()),
            },
        ],
        name: Some("Fake Sega CD (USA)".into()),
        tags: Some(vec!["USA".into()]),
        source: Some("libretro-thumbnails".into()),
        ..Default::default()
    };
    let m = update_media(&hive, &change).unwrap();
    assert_eq!(m.media.boxart.as_ref().unwrap().path, "media/boxart.png");
    assert_eq!(m.media.screenshot.as_ref().unwrap().path, "media/screenshot.jpg");
    assert!(m.media.updated.is_some());
    let checked = beehive::verify::verify(&hive).unwrap();
    assert_eq!(checked.media, m.media);
    assert_eq!(payload(&hive), before, "the game's own entries must not change");
    assert_eq!(read_picture(&hive, MediaKind::Boxart).unwrap().unwrap(), png(1));
    assert_eq!(read_picture(&hive, MediaKind::TitleScreen).unwrap(), None);

    // Replace one, keep the other, then remove everything.
    let m = update_media(
        &hive,
        &MediaChange {
            pictures: vec![Picture { kind: MediaKind::Boxart, bytes: png(2), source: None }],
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(read_picture(&hive, MediaKind::Boxart).unwrap().unwrap(), png(2));
    assert!(m.media.screenshot.is_some());
    assert_eq!(m.media.name.as_deref(), Some("Fake Sega CD (USA)"));
    beehive::verify::verify(&hive).unwrap();
    let m = update_media(
        &hive,
        &MediaChange {
            remove: vec![MediaKind::Boxart, MediaKind::Screenshot],
            name: Some(String::new()),
            tags: Some(vec![]),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(m.media.is_empty(), "{:?}", m.media);
    beehive::verify::verify(&hive).unwrap();
    assert_eq!(payload(&hive), before);

    // Something that isn't a picture is refused, and the pack is left alone.
    let err = update_media(
        &hive,
        &MediaChange {
            pictures: vec![Picture { kind: MediaKind::Boxart, bytes: b"<html>".to_vec(), source: None }],
            ..Default::default()
        },
    );
    assert!(err.is_err());
    assert!(!dir.join("game.hive.partial").exists());
    beehive::verify::verify(&hive).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}
