//! Reading the fake MSU-MD disc in tests/fixtures (made by make_test_disc.py).

use beehive::disc::{open_chd, read_audio_track, read_data_track, read_toc, TrackKind};
use sha1::{Digest, Sha1};
use std::path::Path;

fn fixture() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/test-disc.chd"))
}

#[test]
fn toc_matches_genesis_plus_gx() {
    let mut chd = open_chd(fixture()).unwrap();
    let toc = read_toc(&mut chd).unwrap();
    let got: Vec<(u8, u64, u64)> = toc.tracks.iter().map(|t| (t.number, t.start, t.end)).collect();
    // Track 2 follows a 150-sector silent pause; track 3's 38-sector stored pregap is
    // skipped, so it starts 38 sectors after track 2 and holds its 45 sectors of tone.
    assert_eq!(got, [(1, 0, 40), (2, 190, 265), (3, 303, 348), (4, 348, 446)]);
    assert_eq!(toc.end, 446);
    assert_eq!(toc.tracks[0].kind, TrackKind::Data { sector_size: 2048, mode: 1 });
}

#[test]
fn reads_the_tracks_exactly() {
    let mut chd = open_chd(fixture()).unwrap();
    let toc = read_toc(&mut chd).unwrap();

    let mut data = Sha1::new();
    read_data_track(&mut chd, toc.data_track().unwrap(), |s| {
        data.update(s);
        Ok(())
    })
    .unwrap();
    assert_eq!(hex::encode(data.finalize()), "0775c6fc240c2699a1faab3b6d70054eb0b6b5ff", "data track");

    // SHA-1 of the little-endian audio the generator wrote (track 3 without its pregap).
    let want = [
        (2, "c66c778556480c90a232cbdd413e89692a1bbb3f"),
        (3, "ac35499fae9121e903a36e317df55bfea514d89c"),
        (4, "085b21ea5c9a01ebe3063c058a6070f1a72143b7"),
    ];
    for (track, (number, sha)) in toc.audio_tracks().zip(want) {
        assert_eq!(track.number, number);
        let samples = read_audio_track(&mut chd, track).unwrap();
        let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        assert_eq!(hex::encode(Sha1::digest(&bytes)), sha, "track {number}");
    }
}
