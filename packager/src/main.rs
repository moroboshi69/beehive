use anyhow::Result;
use beehive::manifest::{AudioCodec, DataCodec, System};
use beehive::pack::{human, pack, PackOptions, Preset};
use clap::{Parser, Subcommand};
use std::path::PathBuf;

/// Pack MSU-1 (SNES), MSU-MD (Mega Drive), Sega CD, PC Engine CD and Saturn games into single
/// compressed .hive files.
#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Pack a game into a .hive file: MSU-1 (ROM + .msu + -N.pcm), MSU-MD (.md + CD image),
    /// or a Sega CD, PC Engine CD or Saturn disc (CD image: .chd, .cue or .iso)
    Pack {
        /// A game's .msu, .md, .chd, .cue or .iso file, or a folder holding one game
        input: PathBuf,
        /// Output file, or a folder to write <name>.hive into (default: next to the game's folder)
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Audio quality preset
        #[arg(short, long, value_enum, default_value_t = Preset::Handheld)]
        preset: Preset,
        /// Override the preset's audio codec (pcm = uncompressed, for testing)
        #[arg(long, value_enum)]
        audio: Option<AudioCodec>,
        /// How to store the .msu data file (raw = uncompressed, for testing)
        #[arg(long, value_enum, default_value_t = DataCodec::ZstdSeekable)]
        data: DataCodec,
        /// zstd compression level for the data file (1-22; higher = smaller but slower)
        #[arg(long, default_value_t = 19)]
        zstd_level: i32,
        /// Title to store in the manifest (default: the ROM's file name)
        #[arg(long)]
        title: Option<String>,
    },
    /// Write a CD image (.cue, .iso or Dreamcast .gdi) as a CHD file, like chdman createcd, or a PSP .iso as a DVD CHD, like chdman createdvd
    Chd {
        /// The .cue, .iso or .gdi
        input: PathBuf,
        /// Output file, or a folder to write <name>.chd into (default: next to the input)
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// Check that a .hive file is intact and matches its manifest, or that a .chd's every
    /// block reads back and its data matches the SHA-1 in its header
    Verify { file: PathBuf },
    /// Show what's inside a .hive or .chd file
    Info { file: PathBuf },
    /// Generate a small fake MSU-1 game folder for testing (test tones, not a real game)
    MakeTestPack { dir: PathBuf },
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Pack { input, output, preset, audio, data, zstd_level, title } => {
            let output = match output {
                Some(o) if !o.is_dir() => o,
                dir => {
                    let game = beehive::game::Game::open(&input)?;
                    let name = format!("{}.hive", game.name());
                    match dir {
                        Some(dir) => dir.join(name),
                        None => {
                            let game_dir = if input.is_file() { beehive::msu::folder_of(&input) } else { &input };
                            let game_dir =
                                if game_dir.as_os_str().is_empty() { std::path::Path::new(".") } else { game_dir };
                            game_dir.canonicalize()?.parent().map(PathBuf::from).unwrap_or_default().join(name)
                        }
                    }
                }
            };
            let report = pack(&input, &output, &PackOptions { preset, audio, data, zstd_level, title })?;
            println!(
                "Wrote {} ({} tracks): {} -> {} ({:.1}% of original)",
                report.output.display(),
                report.tracks,
                human(report.original_bytes),
                human(report.packed_bytes),
                report.packed_bytes as f64 * 100.0 / report.original_bytes.max(1) as f64
            );
        }
        Command::Chd { input, output } => {
            let output = match output {
                Some(o) if !o.is_dir() => o,
                Some(dir) => dir.join(input.with_extension("chd").file_name().unwrap_or_default()),
                None => input.with_extension("chd"),
            };
            if output.exists() {
                anyhow::bail!("{} already exists", output.display());
            }
            if beehive::psp::is_psp_iso(&input)? {
                let disc = beehive::psp::PspDisc::open(&input)?;
                let bytes = beehive::psp::write_dvd_chd(&disc, &output, &|_| {}, &std::sync::atomic::AtomicBool::new(false))?;
                println!(
                    "Wrote {} (DVD): {} -> {} ({:.1}% of original), read back and checked",
                    output.display(),
                    human(disc.bytes),
                    human(bytes),
                    bytes as f64 * 100.0 / disc.bytes.max(1) as f64
                );
                return Ok(());
            }
            let toc = beehive::disc::read_image(&input)?;
            let r = beehive::chd_write::write_chd(&toc, &output, &|_| {}, &std::sync::atomic::AtomicBool::new(false))?;
            println!(
                "Wrote {}: {} -> {} ({:.1}% of original), read back and checked",
                r.output.display(),
                human(toc.bytes()),
                human(r.bytes),
                r.bytes as f64 * 100.0 / toc.bytes().max(1) as f64
            );
        }
        Command::Verify { file } if is_chd(&file) => {
            beehive::chd_info::verify(&file, &std::sync::atomic::AtomicBool::new(false))?;
            println!("OK: {} verified (every block read back, data SHA-1 matches)", file.display());
        }
        Command::Info { file } if is_chd(&file) => chd_info(&file)?,
        Command::Verify { file } => {
            let m = beehive::verify::verify(&file)?;
            println!("OK: {} ({} tracks) verified", m.title.as_deref().unwrap_or("untitled"), m.tracks.len());
        }
        Command::Info { file } => {
            let (_, m) = beehive::verify::open(&file)?;
            println!("Title:   {}", m.title.as_deref().unwrap_or("-"));
            println!("Made by: {}", m.created_by.as_deref().unwrap_or("-"));
            let system = match m.system {
                System::Snes => "SNES (MSU-1)",
                System::Megadrive => "Mega Drive (MSU-MD)",
                System::Megacd => "Sega CD",
                System::Pcecd => "PC Engine CD",
                System::Psx => "PlayStation",
                System::Saturn => "Saturn",
                System::Dreamcast => "Dreamcast",
            };
            println!("System:  {system}");
            if let Some(rom) = &m.rom {
                println!("ROM:     {} (sha1 {})", rom.path, rom.sha1);
            }
            if let Some(d) = &m.disc {
                let data = match &d.data {
                    Some(data) => format!(
                        "{} {} sectors of {} bytes{}",
                        if d.toc.iter().filter(|t| t.kind == beehive::manifest::TocTrackType::Data).count() > 1 {
                            "data tracks"
                        } else {
                            "data track"
                        },
                        data.sectors,
                        data.sector_size,
                        if data.codec == DataCodec::ZstdSeekable { ", zstd" } else { "" }
                    ),
                    None => "audio only".to_string(),
                };
                println!("Disc:    {} tracks, {:.1} min; {data}", d.toc.len(), d.end as f64 / 75.0 / 60.0);
            }
            match &m.data {
                Some(d) => println!("Data:    {} ({}, {:?})", d.path, human(d.size), d.codec),
                None if m.disc.is_none() => println!("Data:    none"),
                None => {}
            }
            println!("Tracks:  {}", m.tracks.len());
            for t in &m.tracks {
                let secs = t.samples as f64 / 44_100.0;
                if m.disc.is_some() {
                    // CD audio doesn't loop; the game decides what plays next.
                    println!("  {:>5}  {:<7} {:>7.1}s", t.number, t.codec.extension(), secs);
                    continue;
                }
                println!(
                    "  {:>5}  {:<7} {:>7.1}s  loop at {:.2}s",
                    t.number,
                    t.codec.extension(),
                    secs,
                    t.loop_start as f64 / 44_100.0
                );
            }
        }
        Command::MakeTestPack { dir } => {
            beehive::testpack::generate(&dir)?;
            println!("Created a fake MSU-1 game in {}", dir.display());
        }
    }
    Ok(())
}

fn is_chd(path: &std::path::Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("chd"))
}

fn chd_info(path: &std::path::Path) -> Result<()> {
    let d = beehive::chd_info::read_disc(path)?;
    let file_bytes = std::fs::metadata(path)?.len();
    println!(
        "CHD:     version {}{}",
        d.version,
        if d.gdrom { ", Dreamcast GD-ROM" } else if d.dvd { ", DVD image (PSP)" } else { "" }
    );
    println!("Codecs:  {}", if d.codecs.is_empty() { "none".to_string() } else { d.codecs.join(", ") });
    println!(
        "Size:    {} -> {} ({:.1}% of original), hunks of {} bytes",
        human(d.logical_bytes),
        human(file_bytes),
        file_bytes as f64 * 100.0 / d.logical_bytes.max(1) as f64,
        d.hunk_bytes
    );
    println!("SHA-1:   {}", d.sha1.as_deref().unwrap_or("-"));
    println!("Data:    {}", d.data_sha1.as_deref().unwrap_or("-"));
    if d.dvd {
        return Ok(());
    }
    let secs: f64 = d.tracks.iter().map(|t| t.seconds()).sum();
    println!("Tracks:  {}, {:.1} min", d.tracks.len(), secs / 60.0);
    for t in &d.tracks {
        println!("  {:>5}  {:<10} {:>7.1}s", t.number, t.kind, t.seconds());
    }
    Ok(())
}
