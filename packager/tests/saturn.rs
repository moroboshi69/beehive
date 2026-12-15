//! Saturn discs: a made-up one (no real game) packed into a `.hive` from its CUE sheet and
//! from its `.chd`, and still made into a `.chd`.

use beehive::cdsector;
use beehive::game::Game;
use beehive::manifest::{DataCodec, System, TocTrackType};
use beehive::pack::{OutputFormat, PackOptions, Preset};
use beehive::seekable::SeekableReader;
use sha1::{Digest, Sha1};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("beehive-saturn-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn options() -> PackOptions {
    PackOptions { preset: Preset::Handheld, audio: None, data: DataCodec::ZstdSeekable, zstd_level: 3, title: None }
}

fn entry(hive: &Path, name: &str) -> Vec<u8> {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(hive).unwrap()).unwrap();
    let mut buf = Vec::new();
    zip.by_name(name).unwrap().read_to_end(&mut buf).unwrap();
    buf
}

/// Track 1's user data: 20 sectors, the first starting with the Saturn's boot header.
fn user_data() -> Vec<u8> {
    let mut out: Vec<u8> = (0..20 * 2048usize).map(|k| ((k * 7 + (k >> 11) * 13) & 0xFF) as u8).collect();
    out[..16].copy_from_slice(b"SEGA SEGASATURN ");
    out
}

/// A Saturn disc as one `.bin` and a CUE sheet: track 1 data (20 sectors), track 2 audio
/// after a stored pregap of silence (150 sectors), track 3 audio after a stored pregap
/// that holds sound (75 sectors). Sector 19's ECC is spoiled when `spoil` is set.
fn fake_disc(dir: &Path, spoil: bool) -> PathBuf {
    let mut bin = Vec::new();
    for (i, u) in user_data().chunks(2048).enumerate() {
        let mut s = cdsector::mode1(i as u64, u);
        if spoil && i == 19 {
            s[2351] ^= 0xFF;
        }
        bin.extend(s);
    }
    let sound = |n: usize, seed: usize| -> Vec<u8> { (0..n * 2352).map(|k| ((k * seed + (k >> 8)) & 0xFF) as u8).collect() };
    bin.extend(vec![0u8; 150 * 2352]); // track 2's pregap: silence
    bin.extend(sound(100, 3)); // track 2
    bin.extend(sound(75, 5)); // track 3's pregap: sound
    bin.extend(sound(100, 11)); // track 3
    std::fs::write(dir.join("Fake Saturn (USA).bin"), bin).unwrap();
    let cue = dir.join("Fake Saturn (USA).cue");
    std::fs::write(
        &cue,
        "FILE \"Fake Saturn (USA).bin\" BINARY\n  TRACK 01 MODE1/2352\n    INDEX 01 00:00:00\n\
         \x20 TRACK 02 AUDIO\n    INDEX 00 00:00:20\n    INDEX 01 00:02:20\n\
         \x20 TRACK 03 AUDIO\n    INDEX 00 00:03:45\n    INDEX 01 00:04:45\n",
    )
    .unwrap();
    cue
}

/// Packs `image`, checks the pack, and returns its manifest.
fn pack_and_check(image: &Path, out: &Path) -> beehive::manifest::Manifest {
    let g = Game::open(image).unwrap();
    assert!(matches!(g, Game::Saturn(_)), "{}", image.display());
    g.make(out, OutputFormat::Hive, &options(), &|_| {}, &AtomicBool::new(false)).unwrap();
    let m = beehive::verify::verify(out).unwrap();
    assert_eq!(m.system, System::Saturn);
    assert!(m.rom.is_none());
    let disc = m.disc.as_ref().unwrap();
    // The silent pregap is what the reader generates, so it isn't kept; track 3's is.
    let toc: Vec<(u8, TocTrackType, u64, u64, u64)> =
        disc.toc.iter().map(|t| (t.number, t.kind, t.start, t.end, t.pregap)).collect();
    assert_eq!(
        toc,
        [
            (1, TocTrackType::Data, 0, 20, 0),
            (2, TocTrackType::Audio, 170, 270, 0),
            (3, TocTrackType::Audio, 345, 445, 75),
        ]
    );
    assert_eq!(disc.end, 445);
    let t3 = m.tracks.iter().find(|t| t.number == 3).unwrap();
    assert_eq!(t3.samples, (100 + 75) * 588);
    m
}

#[test]
fn a_saturn_disc_becomes_a_hive_or_a_chd() {
    let dir = scratch("pack");
    let cue = fake_disc(&dir, false);
    let g = Game::open(&cue).unwrap();
    assert_eq!(g.formats(), vec![OutputFormat::Hive, OutputFormat::Chd]);

    let m = pack_and_check(&cue, &dir.join("from cue.hive"));
    let data = m.disc.as_ref().unwrap().data.clone().unwrap();
    assert_eq!((data.codec, data.sector_size, data.mode, data.sectors), (DataCodec::ZstdSeekable, 2048, 1, 20));
    assert!(data.exceptions.is_none());
    let want = user_data();
    assert_eq!(data.sha1, hex::encode(Sha1::digest(&want)));
    let blob = entry(&dir.join("from cue.hive"), &data.path);
    let mut got = vec![0u8; want.len()];
    assert_eq!(SeekableReader::new(&blob).unwrap().read_at(0, &mut got).unwrap(), want.len());
    assert!(got == want);

    // Its .chd, and from that the same pack again.
    let chd = dir.join("Fake Saturn (USA).chd");
    g.make(&chd, OutputFormat::Chd, &options(), &|_| {}, &AtomicBool::new(false)).unwrap();
    let from_chd = Game::open(&chd).unwrap();
    assert_eq!(from_chd.formats(), vec![OutputFormat::Hive]);
    let m2 = pack_and_check(&chd, &dir.join("from chd.hive"));
    assert_eq!(m2.disc.as_ref().unwrap().data.as_ref().unwrap().sha1, data.sha1);
}

#[test]
fn a_sector_that_doesnt_rebuild_is_kept_whole() {
    let dir = scratch("spoiled");
    let cue = fake_disc(&dir, true);
    let out = dir.join("out.hive");
    let m = pack_and_check(&cue, &out);
    let data = m.disc.as_ref().unwrap().data.clone().unwrap();
    assert_eq!(data.sector_size, 2048);
    let x = data.exceptions.unwrap();
    assert_eq!(x.sectors, [19]);
    let mut want = cdsector::mode1(19, &user_data()[19 * 2048..]);
    want[2351] ^= 0xFF;
    assert!(entry(&out, &x.path) == want);
}

#[test]
fn saturn_packs_need_vorbis() {
    let dir = scratch("flac");
    let cue = fake_disc(&dir, false);
    let mut opts = options();
    opts.preset = Preset::Archival;
    let err = Game::open(&cue).unwrap().pack(&dir.join("x.hive"), &opts, &|_| {}, &AtomicBool::new(false)).unwrap_err();
    assert!(format!("{err:#}").contains("Yabasanshiro"), "{err:#}");
}
