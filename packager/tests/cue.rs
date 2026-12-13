//! Disc games from CUE sheets and ISO images: the fake Sega CD and PC Engine CD in
//! tests/fixtures, written back out as the kinds of image people have (one .bin, a .bin
//! per track, "ISO + WAV", a lone .iso), must pack exactly as their .chd does.

use beehive::disc::{read_image, DiscReader, DiscToc, ImageFormat, TrackKind};
use beehive::game::{find_games, Game};
use beehive::manifest::{DataCodec, Manifest, TocTrackType};
use beehive::pack::{pack_with, PackOptions, Preset};
use std::fmt::Write as _;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("beehive-cue-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

fn options() -> PackOptions {
    PackOptions { preset: Preset::Handheld, audio: None, data: DataCodec::ZstdSeekable, zstd_level: 3, title: None }
}

fn pack(image: &Path, out: &Path) -> Vec<u8> {
    pack_with(image, out, &options(), &|_| {}, &AtomicBool::new(false)).unwrap();
    std::fs::read(out).unwrap()
}

fn manifest(hive: &Path) -> Manifest {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(hive).unwrap()).unwrap();
    let mut text = String::new();
    zip.by_name("manifest.json").unwrap().read_to_string(&mut text).unwrap();
    serde_json::from_str(&text).unwrap()
}

#[derive(Clone, Copy, PartialEq)]
enum Style {
    /// One BINARY file for the whole disc, stored pregaps as INDEX 00 (as chdman writes).
    OneBin,
    /// A BINARY file per track, each starting with its stored pregap.
    SplitBin,
    /// A file per track: data as MODE1/2048 .iso, audio as .wav.
    IsoWav,
}

fn mmssff(sectors: u64) -> String {
    format!("{:02}:{:02}:{:02}", sectors / 4500, sectors / 75 % 60, sectors % 75)
}

/// Writes the disc `toc` describes as a CUE sheet `dir/name.cue` and its files.
fn write_cue(toc: &DiscToc, dir: &Path, name: &str, style: Style) -> PathBuf {
    let mut reader = DiscReader::open(toc).unwrap();
    let mut cue = String::new();
    let mut one = Vec::new();
    let mut one_sectors = 0u64;
    let mut prev_end = 0;
    for t in &toc.tracks {
        let mut bytes = Vec::new();
        for lba in t.start - t.stored_pregap..t.end {
            let sector = reader.sector(t, lba).unwrap();
            match (style, t.kind) {
                (Style::IsoWav, TrackKind::Data { sector_size: 2352, .. }) => {
                    bytes.extend_from_slice(&sector[16..2064])
                }
                _ => bytes.extend_from_slice(sector),
            }
        }
        let kind = match (style, t.kind) {
            (_, TrackKind::Audio) => "AUDIO".to_string(),
            (Style::IsoWav, TrackKind::Data { .. }) => "MODE1/2048".to_string(),
            (_, TrackKind::Data { sector_size, mode }) => format!("MODE{mode}/{sector_size}"),
        };
        let unstored = if t.number == 1 { 0 } else { t.start - prev_end - t.stored_pregap };
        let at = if style == Style::OneBin { one_sectors } else { 0 };
        match style {
            Style::OneBin => {
                if t.number == 1 {
                    writeln!(cue, "FILE \"{name}.bin\" BINARY").unwrap();
                }
            }
            Style::SplitBin => writeln!(cue, "FILE \"{name} (Track {:02}).bin\" BINARY", t.number).unwrap(),
            Style::IsoWav if t.kind == TrackKind::Audio => {
                writeln!(cue, "FILE \"{name} (Track {:02}).wav\" WAVE", t.number).unwrap()
            }
            Style::IsoWav => writeln!(cue, "FILE \"{name} (Track {:02}).iso\" BINARY", t.number).unwrap(),
        }
        writeln!(cue, "  TRACK {:02} {kind}", t.number).unwrap();
        if unstored > 0 {
            writeln!(cue, "    PREGAP {}", mmssff(unstored)).unwrap();
        }
        if t.stored_pregap > 0 {
            writeln!(cue, "    INDEX 00 {}", mmssff(at)).unwrap();
        }
        writeln!(cue, "    INDEX 01 {}", mmssff(at + t.stored_pregap)).unwrap();
        match style {
            Style::OneBin => {
                one_sectors += t.end - (t.start - t.stored_pregap);
                one.extend(bytes)
            }
            Style::SplitBin => std::fs::write(dir.join(format!("{name} (Track {:02}).bin", t.number)), &bytes).unwrap(),
            Style::IsoWav if t.kind == TrackKind::Audio => {
                let mut wav = Vec::new();
                wav.extend(b"RIFF");
                wav.extend((36 + bytes.len() as u32).to_le_bytes());
                wav.extend(b"WAVEfmt ");
                for v in [16u32, 1 | 2 << 16, 44_100, 44_100 * 4, 4 | 16 << 16] {
                    wav.extend(v.to_le_bytes());
                }
                // a chunk a reader must skip
                wav.extend(b"LIST\x04\x00\x00\x00INFO");
                wav.extend(b"data");
                wav.extend((bytes.len() as u32).to_le_bytes());
                wav.extend(&bytes);
                let riff = (wav.len() - 8) as u32;
                wav[4..8].copy_from_slice(&riff.to_le_bytes());
                std::fs::write(dir.join(format!("{name} (Track {:02}).wav", t.number)), wav).unwrap();
            }
            Style::IsoWav => std::fs::write(dir.join(format!("{name} (Track {:02}).iso", t.number)), &bytes).unwrap(),
        }
        prev_end = t.end;
    }
    if style == Style::OneBin {
        std::fs::write(dir.join(format!("{name}.bin")), one).unwrap();
    }
    let path = dir.join(format!("{name}.cue"));
    std::fs::write(&path, cue).unwrap();
    path
}

#[test]
fn a_sega_cd_from_any_cue_sheet_packs_like_its_chd() {
    let dir = scratch("scd");
    let chd = dir.join("Fake Sega CD.chd");
    std::fs::copy(fixture("test-segacd.chd"), &chd).unwrap();
    let want = pack(&chd, &dir.join("chd.hive"));
    let toc = read_image(&chd).unwrap();
    for style in [Style::OneBin, Style::SplitBin, Style::IsoWav] {
        let sub = dir.join(format!("{}", style as u8));
        std::fs::create_dir_all(&sub).unwrap();
        let cue = write_cue(&toc, &sub, "Fake Sega CD", style);
        assert!(matches!(Game::open(&cue).unwrap(), Game::SegaCd(_)));
        let got = pack(&cue, &dir.join(format!("{}.hive", style as u8)));
        assert!(got == want, "style {}: the pack differs from the .chd's", style as u8);
    }
}

#[test]
fn a_pc_engine_cd_from_a_cue_sheet_packs_like_its_chd() {
    let dir = scratch("pce");
    let chd = dir.join("Fake PC Engine CD.chd");
    std::fs::copy(fixture("test-pcecd.chd"), &chd).unwrap();
    let want = pack(&chd, &dir.join("chd.hive"));
    let toc = read_image(&chd).unwrap();
    for style in [Style::OneBin, Style::SplitBin] {
        let sub = dir.join(format!("{}", style as u8));
        std::fs::create_dir_all(&sub).unwrap();
        let cue = write_cue(&toc, &sub, "Fake PC Engine CD", style);
        let read = read_image(&cue).unwrap();
        // the same layout, stored pregaps included
        let layout = |t: &DiscToc| {
            t.tracks.iter().map(|t| (t.number, t.kind, t.start, t.end, t.stored_pregap)).collect::<Vec<_>>()
        };
        assert_eq!(layout(&read), layout(&toc));
        assert_eq!(read.end, toc.end);
        assert!(matches!(Game::open(&cue).unwrap(), Game::PceCd(_)));
        let got = pack(&cue, &dir.join(format!("{}.hive", style as u8)));
        assert!(got == want, "style {}: the pack differs from the .chd's", style as u8);
    }

    // ISO + WAV can't hold the disc's all-zero sector (its 2048 bytes of user data rebuild
    // a normal sector): otherwise the same pack.
    let sub = dir.join("isowav");
    std::fs::create_dir_all(&sub).unwrap();
    let cue = write_cue(&toc, &sub, "Fake PC Engine CD", Style::IsoWav);
    let got = dir.join("isowav.hive");
    pack(&cue, &got);
    let (a, b) = (manifest(&dir.join("chd.hive")), manifest(&got));
    let (da, db) = (a.disc.as_ref().unwrap(), b.disc.as_ref().unwrap());
    assert_eq!(da.toc, db.toc);
    assert_eq!(a.tracks, b.tracks);
    assert_eq!(da.data.as_ref().unwrap().sha1, db.data.as_ref().unwrap().sha1);
    assert!(da.data.as_ref().unwrap().exceptions.is_some() && db.data.as_ref().unwrap().exceptions.is_none());
}

#[test]
fn a_lone_iso_is_a_sega_cd_with_no_audio() {
    let dir = scratch("iso");
    let chd = dir.join("Fake.chd");
    std::fs::copy(fixture("test-segacd.chd"), &chd).unwrap();
    let toc = read_image(&chd).unwrap();
    let cue = write_cue(&toc, &dir, "Fake Sega CD", Style::IsoWav);
    let iso = dir.join("Fake Sega CD (Track 01).iso");
    std::fs::remove_file(cue).unwrap();
    let lone = read_image(&iso).unwrap();
    assert_eq!(lone.format, ImageFormat::Iso);
    assert_eq!(lone.tracks.len(), 1);
    assert_eq!((lone.tracks[0].start, lone.tracks[0].end, lone.end), (0, 300, 300));

    pack(&chd, &dir.join("chd.hive"));
    pack(&iso, &dir.join("iso.hive"));
    let (a, b) = (manifest(&dir.join("chd.hive")), manifest(&dir.join("iso.hive")));
    let (da, db) = (a.disc.as_ref().unwrap(), b.disc.as_ref().unwrap());
    assert_eq!(da.data, db.data);
    assert!(b.tracks.is_empty());
    assert_eq!(db.toc.len(), 1);
    assert_eq!(db.toc[0].kind, TocTrackType::Data);

    // A raw (2352-byte) image named .iso is read as raw sectors.
    let raw = dir.join("Raw.iso");
    let mut reader = DiscReader::open(&toc).unwrap();
    let t = &toc.tracks[0];
    let bytes: Vec<u8> = (t.start..t.end).flat_map(|lba| reader.sector(t, lba).unwrap().to_vec()).collect();
    std::fs::write(&raw, bytes).unwrap();
    assert_eq!(read_image(&raw).unwrap().tracks[0].kind, TrackKind::Data { sector_size: 2352, mode: 1 });
    pack(&raw, &dir.join("raw.hive"));
    assert_eq!(manifest(&dir.join("raw.hive")).disc.unwrap().data, da.data);
}

#[test]
fn folders_list_each_disc_once() {
    let dir = scratch("find");
    let toc = read_image(&fixture("test-segacd.chd")).unwrap();
    // A game as a single .bin, another as ISO + WAV, and a third as both .chd and .cue.
    write_cue(&toc, &dir, "A", Style::OneBin);
    write_cue(&toc, &dir, "B", Style::IsoWav);
    std::fs::copy(fixture("test-pcecd.chd"), dir.join("C.chd")).unwrap();
    write_cue(&read_image(&fixture("test-pcecd.chd")).unwrap(), &dir, "C", Style::SplitBin);
    let games = find_games(&dir, false).unwrap();
    let names: Vec<String> = games
        .iter()
        .map(|g| g.as_ref().unwrap().main_file().file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["A.cue", "B.cue", "C.chd"]);
}

#[test]
fn unsupported_cue_sheets_say_why() {
    let dir = scratch("bad");
    let cue = dir.join("Game.cue");
    std::fs::write(dir.join("Game.mp3"), b"").unwrap();
    std::fs::write(&cue, "FILE \"Game.mp3\" MP3\n  TRACK 01 AUDIO\n    INDEX 01 00:00:00\n").unwrap();
    let err = format!("{:#}", read_image(&cue).unwrap_err());
    assert!(err.contains("only BINARY and WAVE files"), "{err}");

    std::fs::write(&cue, "FILE \"Missing.bin\" BINARY\n  TRACK 01 MODE1/2352\n    INDEX 01 00:00:00\n").unwrap();
    let err = format!("{:#}", read_image(&cue).unwrap_err());
    assert!(err.contains("can't find Missing.bin"), "{err}");

    std::fs::write(dir.join("Game.bin"), vec![0u8; 2352 * 4]).unwrap();
    std::fs::write(&cue, "FILE \"Game.bin\" BINARY\n  TRACK 01 MODE2/2336\n    INDEX 01 00:00:00\n").unwrap();
    let err = format!("{:#}", read_image(&cue).unwrap_err());
    assert!(err.contains("unsupported type (MODE2/2336)"), "{err}");

    let wav = dir.join("Song.wav");
    let mut mono = b"RIFF\x24\x00\x00\x00WAVEfmt \x10\x00\x00\x00\x01\x00\x01\x00\x44\xac\x00\x00\x88\x58\x01\x00\x02\x00\x10\x00data\x00\x00\x00\x00".to_vec();
    mono.truncate(44);
    std::fs::write(&wav, mono).unwrap();
    std::fs::write(&cue, "FILE \"Song.wav\" WAVE\n  TRACK 01 AUDIO\n    INDEX 01 00:00:00\n").unwrap();
    let err = format!("{:#}", read_image(&cue).unwrap_err());
    assert!(err.contains("isn't CD audio"), "{err}");
}
