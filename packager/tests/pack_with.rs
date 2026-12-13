//! Progress reporting and cancelling in `pack_with`, on the synthetic test game.

use beehive::manifest::DataCodec;
use beehive::pack::{pack_with, Cancelled, PackOptions, Preset, Progress};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("beehive-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn options() -> PackOptions {
    PackOptions { preset: Preset::Handheld, audio: None, data: DataCodec::ZstdSeekable, zstd_level: 3, title: None }
}

#[test]
fn reports_every_step_once() {
    let dir = scratch("events");
    let game = dir.join("game");
    beehive::testpack::generate(&game).unwrap();
    let out = dir.join("out.hive");
    let events = Mutex::new(Vec::new());

    let report = pack_with(&game, &out, &options(), &|p| events.lock().unwrap().push(p), &AtomicBool::new(false))
        .unwrap();
    let events = events.into_inner().unwrap();

    assert!(matches!(events.first(), Some(Progress::Found { has_data: true, .. })), "Found comes first");
    let mut done: Vec<usize> = events
        .iter()
        .filter_map(|e| match e {
            Progress::Track { done, total, .. } => {
                assert_eq!(*total, report.tracks);
                Some(*done)
            }
            _ => None,
        })
        .collect();
    done.sort();
    assert_eq!(done, (1..=report.tracks).collect::<Vec<_>>(), "each track reported once, counting up");
    let last_data = events.iter().rev().find_map(|e| match e {
        Progress::Data { done, total } => Some((*done, *total)),
        _ => None,
    });
    assert!(matches!(last_data, Some((d, t)) if d == t && t > 0), "data progress reaches 100%");
    assert!(matches!(events.last(), Some(Progress::Verifying)), "Verifying comes last");
    assert!(out.exists());
    assert!(!out.with_extension("hive.partial").exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn cancel_stops_and_leaves_nothing() {
    let dir = scratch("cancel");
    let game = dir.join("game");
    beehive::testpack::generate(&game).unwrap();
    let out = dir.join("out.hive");
    let cancel = AtomicBool::new(false);

    // Cancel as soon as the data file starts compressing: the pack is half written by then.
    let result = pack_with(
        &game,
        &out,
        &options(),
        &|p| {
            if let Progress::Data { .. } = p {
                cancel.store(true, Ordering::Relaxed);
            }
        },
        &cancel,
    );

    let err = result.err().expect("cancelled pack returns an error");
    assert!(err.downcast_ref::<Cancelled>().is_some(), "error is Cancelled, got: {err:#}");
    assert!(!out.exists(), "no output");
    assert!(!out.with_extension("hive.partial").exists(), "no partial file left");
    std::fs::remove_dir_all(&dir).unwrap();
}
