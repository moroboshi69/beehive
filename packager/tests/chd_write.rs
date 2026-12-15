//! Writing CHD files: every image kind (CUE sheets of each layout, ISO, Dreamcast GDI)
//! must give exactly the CHD chdman gives (the same data SHA-1 and overall SHA-1, so the
//! same track list too), and must read back as the source, frame by frame. The SHA-1s
//! below are chdman 0.289's for the same synthetic images. When chdman is installed
//! (only ever for tests), the CHDs are also checked with `chdman verify`.
//!
//! Set BEEHIVE_CHD_DISCS to a list of `.cue`/`.gdi`/`.iso` files (separated by `:`) and
//! run the ignored test to check real discs against `chdman createcd` the same way.

use beehive::cdsector;
use beehive::chd_write::{write_chd, ChdLayout, FRAME};
use beehive::disc::{open_chd, read_image, DiscReader, DiscToc, TrackKind};
use beehive::game::Game;
use beehive::manifest::System;
use beehive::pack::OutputFormat;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;

const CHDMAN: &str = "/opt/homebrew/bin/chdman";

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("beehive-chdw-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

/// Bytes that look a little like game data: repeats and noise (deterministic).
struct Noise(u64);

impl Noise {
    fn next(&mut self) -> u8 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 24) as u8
    }

    fn user(&mut self, n: usize) -> Vec<u8> {
        let mut v = Vec::with_capacity(n);
        while v.len() < n {
            let b = self.next();
            let run = (b % 7) as usize + 1;
            for _ in 0..run.min(n - v.len()) {
                v.push(if b & 0x80 != 0 { b } else { 0 });
            }
        }
        v
    }

    /// Raw Mode 1 sectors (valid sync, EDC and ECC, so the ECC trick applies), with every
    /// tenth one damaged so it doesn't.
    fn mode1(&mut self, first_lba: u64, sectors: u64) -> Vec<u8> {
        let mut out = Vec::new();
        for i in 0..sectors {
            let mut s = cdsector::mode1(first_lba + i, &self.user(2048));
            if i % 10 == 9 {
                s[2100] ^= 0x55;
            }
            out.extend_from_slice(&s);
        }
        out
    }

    /// Raw Mode 2 sectors: sync, header, then anything.
    fn mode2(&mut self, sectors: u64) -> Vec<u8> {
        let mut out = Vec::new();
        for _ in 0..sectors {
            out.extend_from_slice(&[0, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 0, 0, 2, 0, 2]);
            out.extend(self.user(2336));
        }
        out
    }

    /// CD audio: a wobbling tone, little-endian.
    fn audio(&mut self, sectors: u64) -> Vec<u8> {
        let mut out = Vec::new();
        for i in 0..sectors * 588 {
            let t = i as f64 / 44_100.0;
            let l = ((t * 440.0 * std::f64::consts::TAU).sin() * 9000.0) as i16 + (self.next() as i16 - 128);
            let r = ((t * 660.0 * std::f64::consts::TAU).sin() * 7000.0) as i16;
            out.extend(l.to_le_bytes());
            out.extend(r.to_le_bytes());
        }
        out
    }
}

/// Synthetic images of every kind, written into `dir`: (name, image).
fn make_images(dir: &Path) -> Vec<(&'static str, PathBuf)> {
    let mut n = Noise(0x1234_5678_9abc_def0);
    let mut out = Vec::new();
    let write = |name: &str, bytes: &[u8]| std::fs::write(dir.join(name), bytes).unwrap();

    // One .bin: data, audio with a PREGAP (not in the file), audio with an INDEX 00 (in
    // the file) and a POSTGAP; the file ends part way through a sector.
    let mut one = n.mode1(0, 300);
    one.extend(n.audio(200));
    one.extend(n.audio(150 + 99));
    one.extend(&[1, 2, 3, 4]);
    write("one.bin", &one);
    write(
        "one.cue",
        b"FILE \"one.bin\" BINARY\n  TRACK 01 MODE1/2352\n    INDEX 01 00:00:00\n  TRACK 02 AUDIO\n    PREGAP 00:02:00\n    INDEX 01 00:04:00\n  TRACK 03 AUDIO\n    INDEX 00 00:06:50\n    INDEX 01 00:08:50\n    POSTGAP 00:00:10\n",
    );
    out.push(("one", dir.join("one.cue")));

    // A .bin per track, as redump has them: Mode 2 data, then audio starting with its
    // 2-second pregap.
    write("split (Track 1).bin", &n.mode2(123));
    write("split (Track 2).bin", &n.audio(150 + 61));
    write("split (Track 3).bin", &n.audio(150 + 7));
    write(
        "split.cue",
        b"FILE \"split (Track 1).bin\" BINARY\n  TRACK 01 MODE2/2352\n    INDEX 01 00:00:00\nFILE \"split (Track 2).bin\" BINARY\n  TRACK 02 AUDIO\n    INDEX 00 00:00:00\n    INDEX 01 00:02:00\nFILE \"split (Track 3).bin\" BINARY\n  TRACK 03 AUDIO\n    INDEX 00 00:00:00\n    INDEX 01 00:02:00\n",
    );
    out.push(("split", dir.join("split.cue")));

    // MODE1/2048 in a CUE sheet, and a lone ISO.
    write("cooked.bin", &n.user(2048 * 41));
    write("cooked.cue", b"FILE \"cooked.bin\" BINARY\n  TRACK 01 MODE1/2048\n    INDEX 01 00:00:00\n");
    out.push(("cooked", dir.join("cooked.cue")));
    write("lone.iso", &n.user(2048 * 77));
    out.push(("iso", dir.join("lone.iso")));

    // A Dreamcast GDI: low-density data and audio, the high-density area at 45000 (the
    // gap before it is padding in the CHD), a quoted name with spaces.
    write("track01.bin", &n.mode1(0, 302));
    write("track02.raw", &n.audio(75 * 4 + 1));
    write("track 03.bin", &n.mode1(45000, 500));
    write("track04.raw", &n.audio(80));
    write("track05.bin", &n.mode1(45000 + 500 + 150 + 80, 33));
    write(
        "disc.gdi",
        b"5\n1 0 4 2352 track01.bin 0\n2 452 0 2352 track02.raw 0\n3 45000 4 2352 \"track 03.bin\" 0\n4 45650 0 2352 track04.raw 0\n5 45730 4 2352 track05.bin 0\n",
    );
    out.push(("gdi", dir.join("disc.gdi")));
    out
}

/// chdman 0.289's data SHA-1 and overall SHA-1 for each image of [`make_images`].
const CHDMAN_SHA1: [(&str, &str, &str); 5] = [
    ("one", "7264ccdbe7be50107ac66c057488580282d276c4", "c4ba9028f5b0be653f1875a4a90daa7659031b11"),
    ("split", "7229c419367d4f6eee6265a1665a3e849c97f772", "2b20d7668edc4600994317092fe7691ce09ecbad"),
    ("cooked", "67b73a879bca824472f989eeefcc429cd5c8c48f", "fc1d2d61a8276bcf3afbe2799e3b75522c9b00a2"),
    ("iso", "5b294573d33ec4b665bce24b273206c33d55353b", "6a12a36ff4d463b7bf024ddcb83a4e0b3ceea272"),
    ("gdi", "c41fdcb0e0cf23257af27e6e5cadd6f82ce32d17", "359dce80f22fdf03fa52207c5cc53360f49ebf4b"),
];

fn sha1s(chd: &Path) -> (String, String) {
    let chd = open_chd(chd).unwrap();
    let h = chd.header();
    (hex::encode(h.raw_sha1().unwrap()), hex::encode(h.sha1().unwrap()))
}

fn chdman(args: &[&str]) -> Option<String> {
    if !Path::new(CHDMAN).exists() {
        return None;
    }
    let out = Command::new(CHDMAN).args(args).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "chdman {args:?} failed: {text}");
    Some(text)
}

/// Every frame of the CHD, read with the `chd` crate, is the source's sector (audio
/// byte-swapped, a 2048-byte sector at the frame's start) or empty padding.
fn assert_reads_back(toc: &DiscToc, chd_path: &Path) {
    let layout = ChdLayout::of(toc).unwrap();
    let mut chd = open_chd(chd_path).unwrap();
    let mut hunk = chd.get_hunksized_buffer();
    let mut compressed = Vec::new();
    let mut loaded = None;
    let mut reader = DiscReader::open(toc).unwrap();
    let mut frame_no = 0u64;
    for (lt, t) in layout.tracks.iter().zip(&toc.tracks) {
        let padded = lt.frames.div_ceil(4) * 4;
        for f in 0..padded {
            let pos = (frame_no + f) * FRAME as u64;
            let num = (pos / hunk.len() as u64) as u32;
            if loaded != Some(num) {
                chd.hunk(num).unwrap().read_hunk_in(&mut compressed, &mut hunk).unwrap();
                loaded = Some(num);
            }
            let at = (pos % hunk.len() as u64) as usize;
            let got = &hunk[at..at + FRAME];
            let mut want = vec![0u8; FRAME];
            let lba = t.start - t.stored_pregap + f;
            if lba < t.end && f < lt.frames {
                let s = reader.sector(t, lba).unwrap();
                want[..s.len()].copy_from_slice(s);
                if t.kind == TrackKind::Audio {
                    for p in want[..2352].chunks_exact_mut(2) {
                        p.swap(0, 1);
                    }
                }
            }
            assert!(got == &want[..], "track {} frame {f} differs", t.number);
        }
        frame_no += padded;
    }
}

#[test]
fn every_image_kind_gives_chdmans_chd() {
    let dir = scratch("kinds");
    let mut computed = String::new();
    let mut wrong = Vec::new();
    for (name, image) in make_images(&dir) {
        let toc = read_image(&image).unwrap();
        let out = dir.join(format!("{name}.chd"));
        let report = write_chd(&toc, &out, &|_| {}, &AtomicBool::new(false)).unwrap();
        assert_eq!(report.bytes, std::fs::metadata(&out).unwrap().len());
        assert!(report.bytes < toc.bytes(), "{name}: the CHD isn't smaller than the image");
        assert_reads_back(&toc, &out);
        let (raw, overall) = sha1s(&out);
        writeln!(computed, "    (\"{name}\", \"{raw}\", \"{overall}\"),").unwrap();

        if let Some(_) = chdman(&["verify", "-i", out.to_str().unwrap()]) {
            let theirs = dir.join(format!("{name}.chdman.chd"));
            chdman(&["createcd", "-f", "-i", image.to_str().unwrap(), "-o", theirs.to_str().unwrap()]);
            assert_eq!(sha1s(&theirs), (raw.clone(), overall.clone()), "{name}: not the CHD chdman makes");
        }
        let (_, want_raw, want_overall) = CHDMAN_SHA1.iter().find(|(n, _, _)| *n == name).unwrap();
        if (raw.as_str(), overall.as_str()) != (*want_raw, *want_overall) {
            wrong.push(name);
        }
    }
    assert!(wrong.is_empty(), "not chdman's SHA-1s: {wrong:?}; ours:\n{computed}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Writes `toc`'s disc as chdman's `extractcd` does: one .bin, stored pregaps as INDEX 00,
/// other pregaps as PREGAP.
fn extract_cue(toc: &DiscToc, dir: &Path) -> PathBuf {
    let mut reader = DiscReader::open(toc).unwrap();
    let (mut cue, mut bin, mut at) = (String::from("FILE \"disc.bin\" BINARY\n"), Vec::new(), 0u64);
    let msf = |s: u64| format!("{:02}:{:02}:{:02}", s / 4500, s / 75 % 60, s % 75);
    let mut prev_end = 0;
    for t in &toc.tracks {
        let kind = match t.kind {
            TrackKind::Audio => "AUDIO".to_string(),
            TrackKind::Data { sector_size, mode } => format!("MODE{mode}/{sector_size}"),
        };
        writeln!(cue, "  TRACK {:02} {kind}", t.number).unwrap();
        let unstored = if t.number == 1 { 0 } else { t.start - prev_end - t.stored_pregap };
        if unstored > 0 {
            writeln!(cue, "    PREGAP {}", msf(unstored)).unwrap();
        }
        if t.stored_pregap > 0 {
            writeln!(cue, "    INDEX 00 {}", msf(at)).unwrap();
        }
        writeln!(cue, "    INDEX 01 {}", msf(at + t.stored_pregap)).unwrap();
        if t.postgap > 0 {
            writeln!(cue, "    POSTGAP {}", msf(t.postgap)).unwrap();
        }
        for lba in t.start - t.stored_pregap..t.end {
            bin.extend_from_slice(reader.sector(t, lba).unwrap());
        }
        at += t.end - (t.start - t.stored_pregap);
        prev_end = t.end + t.postgap;
    }
    std::fs::write(dir.join("disc.bin"), bin).unwrap();
    std::fs::write(dir.join("disc.cue"), cue).unwrap();
    dir.join("disc.cue")
}

/// The test discs in tests/fixtures were made by chdman; taken out to a CUE sheet and
/// written again, each must come back as the same CHD.
#[test]
fn chdman_fixtures_round_trip() {
    for name in ["test-disc.chd", "test-disc-audio.chd", "test-segacd.chd", "test-segacd-mode2.chd", "test-pcecd.chd"] {
        let dir = scratch(&format!("rt-{name}"));
        let original = read_image(&fixture(name)).unwrap();
        let cue = extract_cue(&original, &dir);
        let toc = read_image(&cue).unwrap();
        let out = dir.join("again.chd");
        write_chd(&toc, &out, &|_| {}, &AtomicBool::new(false)).unwrap();
        assert_eq!(sha1s(&out), sha1s(&fixture(name)), "{name}");
        assert_reads_back(&toc, &out);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// A raw Mode 2 PlayStation-like disc: the ISO 9660 volume descriptor in sector 16 names
/// the system "PLAYSTATION".
fn fake_ps1(dir: &Path) -> PathBuf {
    let mut bin = Vec::new();
    for lba in 0..40u64 {
        let mut s = vec![0u8; 2352];
        s[..12].copy_from_slice(&[0, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 0]);
        s[15] = 2;
        if lba == 16 {
            s[24] = 1;
            s[25..30].copy_from_slice(b"CD001");
            s[32..43].copy_from_slice(b"PLAYSTATION");
        }
        bin.extend(s);
    }
    std::fs::write(dir.join("Fake PS1.bin"), bin).unwrap();
    std::fs::write(
        dir.join("Fake PS1.cue"),
        "FILE \"Fake PS1.bin\" BINARY\n  TRACK 01 MODE2/2352\n    INDEX 01 00:00:00\n",
    )
    .unwrap();
    dir.join("Fake PS1.cue")
}

fn fake_saturn(dir: &Path) -> PathBuf {
    let mut n = Noise(7);
    let mut user = n.user(2048 * 20);
    user[..16].copy_from_slice(b"SEGA SEGASATURN ");
    let mut bin = Vec::new();
    for (i, u) in user.chunks(2048).enumerate() {
        bin.extend(cdsector::mode1(i as u64, u));
    }
    std::fs::write(dir.join("Fake Saturn.bin"), bin).unwrap();
    std::fs::write(
        dir.join("Fake Saturn.cue"),
        "FILE \"Fake Saturn.bin\" BINARY\n  TRACK 01 MODE1/2352\n    INDEX 01 00:00:00\n",
    )
    .unwrap();
    dir.join("Fake Saturn.cue")
}

#[test]
fn playstation_and_dreamcast_discs_are_chd_only() {
    let dir = scratch("systems");
    let ps1 = fake_ps1(&dir);
    // A Saturn disc can be a .hive too (tests/saturn.rs); this one is found beside them.
    let saturn = fake_saturn(&dir);
    let gdi_dir = dir.join("dc");
    std::fs::create_dir_all(&gdi_dir).unwrap();
    let gdi = make_images(&gdi_dir).into_iter().find(|(n, _)| *n == "gdi").unwrap().1;
    // A folder scan finds all three, not the GDI's track files.
    let found = beehive::game::find_games(&dir, true).unwrap();
    assert_eq!(found.len(), 3, "{found:?}");
    assert_eq!(found.iter().filter(|g| matches!(g, Ok(Game::ChdOnly(_)))).count(), 2);
    assert!(matches!(Game::open(&saturn).unwrap(), Game::Saturn(_)));
    for (image, system) in [(&ps1, System::Psx), (&gdi, System::Dreamcast)] {
        let g = Game::open(image).unwrap();
        match &g {
            Game::ChdOnly(d) => assert_eq!(d.system, system, "{}", image.display()),
            _ => panic!("{} isn't a .chd-only game", image.display()),
        }
        assert_eq!(g.formats(), vec![OutputFormat::Chd]);
        assert!(g.pack(&dir.join("x.hive"), &options(), &|_| {}, &AtomicBool::new(false)).is_err());
        let out = dir.join(format!("{}.chd", g.name()));
        let r = g.make(&out, OutputFormat::Chd, &options(), &|_| {}, &AtomicBool::new(false)).unwrap();
        assert_eq!(r.packed_bytes, std::fs::metadata(&out).unwrap().len());
        assert_reads_back(&g.disc().unwrap().toc, &out);
    }
    // Once they are .chd files, those stand for the CUE sheets, and a PlayStation or
    // Dreamcast .chd is left out quietly (no problem shown); the GDI's .chd was written
    // into another folder, so the GDI is still found, and the Saturn disc is as it was.
    let found = beehive::game::find_games(&dir, true).unwrap();
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found.iter().any(|g| matches!(g, Ok(Game::ChdOnly(g)) if g.system == System::Dreamcast)));
    assert!(found.iter().any(|g| matches!(g, Ok(Game::Saturn(_)))));
    for chd in ["Fake PS1.chd", "disc.chd"] {
        let err = Game::open(&dir.join(chd)).unwrap_err();
        assert!(err.downcast_ref::<beehive::game::NotForBeehive>().is_some(), "{chd}: {err:#}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

fn options() -> beehive::pack::PackOptions {
    beehive::pack::PackOptions {
        preset: beehive::pack::Preset::Handheld,
        audio: None,
        data: beehive::manifest::DataCodec::ZstdSeekable,
        zstd_level: 3,
        title: None,
    }
}

/// Sega CD and PC Engine CD games can be a .hive or a .chd, unless they are a .chd
/// already; an MSU-MD game's ROM goes beside its .chd.
#[test]
fn disc_games_offer_hive_and_chd() {
    let dir = scratch("formats");
    let scd = Game::open(&fixture("test-segacd.chd")).unwrap();
    assert_eq!(scd.formats(), vec![OutputFormat::Hive]);
    let cue = extract_cue(&read_image(&fixture("test-segacd.chd")).unwrap(), &dir);
    let scd = Game::open(&cue).unwrap();
    assert!(matches!(scd, Game::SegaCd(_)));
    assert_eq!(scd.formats(), vec![OutputFormat::Hive, OutputFormat::Chd]);

    let md = dir.join("md");
    std::fs::create_dir_all(&md).unwrap();
    extract_cue(&read_image(&fixture("test-disc.chd")).unwrap(), &md);
    std::fs::rename(md.join("disc.cue"), md.join("Test Disc.cue")).unwrap();
    std::fs::write(md.join("Test Disc.md"), b"a fake rom, not a game").unwrap();
    let g = Game::open(&md.join("Test Disc.md")).unwrap();
    assert!(matches!(g, Game::MsuMd(_)));
    let out_dir = dir.join("out");
    std::fs::create_dir_all(&out_dir).unwrap();
    let r = g
        .make(&out_dir.join("Test Disc (2).chd"), OutputFormat::Chd, &options(), &|_| {}, &AtomicBool::new(false))
        .unwrap();
    assert_eq!(r.also_written, vec![out_dir.join("Test Disc (2).md")]);
    assert_eq!(std::fs::read(out_dir.join("Test Disc (2).md")).unwrap(), b"a fake rom, not a game");
    assert_eq!(sha1s(&out_dir.join("Test Disc (2).chd")), sha1s(&fixture("test-disc.chd")));
    // A different ROM of that name already there stops it, before anything is written.
    std::fs::write(out_dir.join("Other.md"), b"another rom").unwrap();
    let err = g.make(&out_dir.join("Other.chd"), OutputFormat::Chd, &options(), &|_| {}, &AtomicBool::new(false));
    assert!(err.is_err());
    assert!(!out_dir.join("Other.chd").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Cancelling leaves nothing behind.
#[test]
fn cancelled_chd_leaves_nothing() {
    let dir = scratch("cancel");
    let image = make_images(&dir).remove(0).1;
    let toc = read_image(&image).unwrap();
    let out = dir.join("x.chd");
    let err = write_chd(&toc, &out, &|_| {}, &AtomicBool::new(true)).unwrap_err();
    assert!(err.downcast_ref::<beehive::pack::Cancelled>().is_some());
    assert!(!out.exists());
    assert!(!dir.join("x.chd.partial").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Real discs (never part of the repo): BEEHIVE_CHD_DISCS=/a.cue:/b.gdi cargo test
/// --release --test chd_write -- --ignored
#[test]
#[ignore]
fn real_discs_match_chdman() {
    let list = std::env::var("BEEHIVE_CHD_DISCS").expect("set BEEHIVE_CHD_DISCS");
    let dir = scratch("real");
    for image in list.split(':').filter(|s| !s.is_empty()).map(PathBuf::from) {
        let toc = read_image(&image).unwrap();
        let out = dir.join("ours.chd");
        let started = std::time::Instant::now();
        let r = write_chd(&toc, &out, &|_| {}, &AtomicBool::new(false)).unwrap();
        let ours = started.elapsed();
        chdman(&["verify", "-i", out.to_str().unwrap()]).expect("chdman is needed for this test");
        let theirs = dir.join("theirs.chd");
        let started = std::time::Instant::now();
        chdman(&["createcd", "-f", "-i", image.to_str().unwrap(), "-o", theirs.to_str().unwrap()]);
        let took = started.elapsed();
        assert_eq!(sha1s(&out), sha1s(&theirs), "{}", image.display());
        let theirs_bytes = std::fs::metadata(&theirs).unwrap().len();
        println!(
            "{}: {} bytes (chdman {theirs_bytes}, {:+.2}%), {:.1}s with check (chdman {:.1}s)",
            image.file_name().unwrap().to_string_lossy(),
            r.bytes,
            (r.bytes as f64 / theirs_bytes as f64 - 1.0) * 100.0,
            ours.as_secs_f64(),
            took.as_secs_f64()
        );
        std::fs::remove_file(&out).unwrap();
        std::fs::remove_file(&theirs).unwrap();
    }
    let _ = std::fs::remove_dir_all(&dir);
}
