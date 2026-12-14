//! Reading CHDs for the app: track lists (CD and Dreamcast GD-ROM), CD audio streamed
//! from them, and the full check.

use beehive::chd_info::{read_disc, verify, ChdAudioStream};
use beehive::disc::{read_audio_track, read_image, DiscReader, TrackKind};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("beehive-chdinfo-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn stream_all(path: &Path, number: u16) -> Vec<i16> {
    let mut s = ChdAudioStream::open(path, number).unwrap();
    let mut out = Vec::new();
    loop {
        let planar = s.read(5000).unwrap();
        if planar.is_empty() {
            break;
        }
        let n = planar.len() / 2;
        for i in 0..n {
            out.push((planar[i] * 32768.0) as i16);
            out.push((planar[n + i] * 32768.0) as i16);
        }
    }
    assert_eq!(out.len() as u64, s.frames() * 2);
    out
}

#[test]
fn cd_tracks_and_music_match_the_disc_reader() {
    for name in ["test-disc.chd", "test-segacd.chd", "test-pcecd.chd"] {
        let path = fixture(name);
        let disc = read_disc(&path).unwrap();
        let toc = read_image(&path).unwrap();
        assert!(!disc.gdrom);
        assert_eq!(disc.tracks.len(), toc.tracks.len(), "{name}");
        let mut reader = DiscReader::open(&toc).unwrap();
        for (a, b) in disc.tracks.iter().zip(&toc.tracks) {
            assert_eq!(a.number, b.number);
            assert_eq!(a.sectors, b.sectors(), "{name} track {}", a.number);
            assert_eq!(a.is_audio(), b.kind == TrackKind::Audio);
            if a.is_audio() {
                assert_eq!(
                    stream_all(&path, a.number.into()),
                    read_audio_track(&mut reader, b).unwrap(),
                    "{name} track {}",
                    a.number
                );
            } else {
                assert!(ChdAudioStream::open(&path, a.number.into()).is_err());
            }
        }
        verify(&path, &AtomicBool::new(false)).unwrap();
        assert!(disc.codecs.iter().any(|c| c.starts_with("cd")), "{:?}", disc.codecs);
    }
}

#[test]
fn a_damaged_chd_fails_the_check() {
    let dir = scratch("damaged");
    let copy = dir.join("bad.chd");
    let mut bytes = std::fs::read(fixture("test-disc.chd")).unwrap();
    let mid = bytes.len() / 2;
    for b in &mut bytes[mid..mid + 64] {
        *b ^= 0xA5;
    }
    std::fs::write(&copy, bytes).unwrap();
    assert!(verify(&copy, &AtomicBool::new(false)).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A GD-ROM CHD (CHGD track list, tracks padded up to the next one).
#[test]
fn dreamcast_gdrom_tracks() {
    let dir = scratch("gdi");
    let audio: Vec<u8> = (0..2352 * 100u32).map(|i| (i * 7 % 251) as u8).collect();
    std::fs::write(dir.join("t1.bin"), vec![0u8; 2352 * 300]).unwrap();
    std::fs::write(dir.join("t2.raw"), &audio).unwrap();
    std::fs::write(dir.join("t3.bin"), vec![1u8; 2352 * 50]).unwrap();
    std::fs::write(dir.join("disc.gdi"), "3\n1 0 4 2352 t1.bin 0\n2 450 0 2352 t2.raw 0\n3 45000 4 2352 t3.bin 0\n")
        .unwrap();
    let toc = read_image(&dir.join("disc.gdi")).unwrap();
    let chd = dir.join("disc.chd");
    beehive::chd_write::write_chd(&toc, &chd, &|_| {}, &AtomicBool::new(false)).unwrap();
    let disc = read_disc(&chd).unwrap();
    assert!(disc.gdrom);
    let sectors: Vec<u64> = disc.tracks.iter().map(|t| t.sectors).collect();
    assert_eq!(sectors, vec![300, 100, 50]);
    let want: Vec<i16> = audio.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
    assert_eq!(stream_all(&chd, 2), want);
    verify(&chd, &AtomicBool::new(false)).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}
