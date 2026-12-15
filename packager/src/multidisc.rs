//! Multi-disc games: the `.m3u` playlists that list a game's discs, and discs named
//! "Game (Disc 1)", "Game (Disc 2)" with no playlist.
//!
//! Once compressed, a multi-disc game is laid out the way handhelds expect: its discs in a
//! hidden folder named after the game, and an `.m3u` beside that folder listing them, so
//! the game shows once in the handheld's list:
//!
//! ```text
//! Sega CD/
//!   Snatcher.m3u              .Snatcher/Snatcher (Disc 1).hive
//!   .Snatcher/                .Snatcher/Snatcher (Disc 2).hive
//!     Snatcher (Disc 1).hive
//!     Snatcher (Disc 2).hive
//! ```

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

/// The disc of a multi-disc game a [`crate::discgame::DiscGame`] is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscSet {
    /// The game's name: its `.m3u`'s name, or the discs' name without "(Disc N)".
    pub title: String,
    /// Which disc this is, from 1.
    pub disc: usize,
    /// How many discs the game has.
    pub discs: usize,
    /// The playlist the discs came from, if they came from one.
    pub m3u: Option<PathBuf>,
}

impl DiscSet {
    /// The hidden folder the game's discs go into, in `dest`.
    pub fn folder(&self, dest: &Path) -> PathBuf {
        dest.join(format!(".{}", self.title))
    }

    /// The new playlist, in `dest`.
    pub fn playlist(&self, dest: &Path) -> PathBuf {
        dest.join(format!("{}.m3u", self.title))
    }
}

/// Is `path` an `.m3u` playlist?
pub fn is_m3u(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("m3u"))
}

/// The files an `.m3u` lists, in order, each made into a full path (entries are taken as
/// relative to the playlist's folder unless they're absolute). Comments (`#...`) and blank
/// lines are left out.
pub fn read_m3u(path: &Path) -> Result<Vec<PathBuf>> {
    let text = std::fs::read(path).with_context(|| format!("can't read {}", path.display()))?;
    let text = String::from_utf8_lossy(&text);
    let dir = crate::msu::folder_of(path);
    Ok(text
        .lines()
        .map(|l| l.trim_start_matches('\u{feff}').trim())
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| {
            let p = Path::new(l.trim_matches('"'));
            // A playlist made on Windows may use backslashes.
            let p = if cfg!(windows) { p.to_path_buf() } else { PathBuf::from(p.to_string_lossy().replace('\\', "/")) };
            if p.is_absolute() {
                p
            } else {
                dir.join(p)
            }
        })
        .collect())
}

/// Writes an `.m3u` listing `discs`, each as a path relative to the playlist's folder
/// with forward slashes (what every emulator reads, and still right once the folder is
/// copied to a handheld).
pub fn write_m3u(path: &Path, discs: &[PathBuf]) -> Result<()> {
    let dir = crate::msu::folder_of(path);
    let mut text = String::new();
    for d in discs {
        let rel = d.strip_prefix(dir).unwrap_or(d);
        let parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
        text.push_str(&parts.join("/"));
        text.push('\n');
    }
    std::fs::write(path, text).with_context(|| format!("can't write {}", path.display()))
}

/// A disc's number and the game's name from a file name such as "Snatcher (USA) (Disc 2)"
/// or "Lunar (Disk 2 of 2) (Rev 1)": `("Snatcher (USA)", 2)`. `None` if the name says no
/// disc number. What comes after the disc's tag (a revision, say) is kept in the name.
pub fn disc_number(stem: &str) -> Option<(String, usize)> {
    let lower = stem.to_ascii_lowercase();
    for word in ["(disc ", "(disk ", "(cd "] {
        let Some(start) = lower.find(word) else { continue };
        let rest = &stem[start + word.len()..];
        let end = rest.find(')')?;
        let inside = &rest[..end];
        let number = inside.split_whitespace().next()?;
        // "1", or a letter: "A" is 1, "B" is 2.
        let n = match number.parse::<usize>() {
            Ok(n) if n >= 1 => n,
            _ if number.len() == 1 && number.as_bytes()[0].is_ascii_alphabetic() => {
                (number.as_bytes()[0].to_ascii_uppercase() - b'A') as usize + 1
            }
            _ => return None,
        };
        let after = &rest[end + 1..];
        let name = format!("{}{}", stem[..start].trim_end(), after).trim().to_string();
        return Some((name, n));
    }
    None
}

/// A disc named "Game (Disc N)", as a multi-disc game's disc: see [`named_disc`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedDisc {
    /// The folder the game's discs are grouped in.
    pub folder: PathBuf,
    /// The game's name: the disc's name without "(Disc N)".
    pub title: String,
    /// Which disc it is, from 1.
    pub disc: usize,
    /// The disc's own folder's name, when it is in a folder named for it alone.
    pub own_folder: Option<String>,
}

/// Which multi-disc game a disc image is a disc of, by its name: discs named "Game (Disc 1)",
/// "Game (Disc 2)"… in one folder are one game's (once [`whole_set`] says they're all
/// there). A disc in a folder named for it alone, as many dumps come
/// (`Game (Disc 2)/Game (Disc 2).cue`), is in the folder above it. `None` if the name says
/// no disc number.
pub fn named_disc(image: &Path) -> Option<NamedDisc> {
    let stem = image.file_stem()?.to_string_lossy();
    let (title, disc) = disc_number(&stem)?;
    let dir = crate::msu::folder_of(image);
    let own = dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| disc_number(n).is_some_and(|(t, d)| t == title && d == disc));
    let folder = match &own {
        Some(_) => crate::msu::folder_of(dir).to_path_buf(),
        None => dir.to_path_buf(),
    };
    Some(NamedDisc { folder, title, disc, own_folder: own })
}

/// Whether discs numbered `numbers` (in any order) are a whole game: 1, 2, 3…, one of each,
/// none missing, and more than one.
pub fn whole_set(numbers: &[usize]) -> bool {
    let mut n = numbers.to_vec();
    n.sort_unstable();
    n.len() > 1 && n.iter().enumerate().all(|(k, &d)| d == k + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disc_numbers() {
        assert_eq!(disc_number("Snatcher (USA) (Disc 2)"), Some(("Snatcher (USA)".into(), 2)));
        assert_eq!(disc_number("Lunar (Disk 2 of 2) (Rev 1)"), Some(("Lunar (Rev 1)".into(), 2)));
        assert_eq!(disc_number("Gradius II (Disk B)"), Some(("Gradius II".into(), 2)));
        assert_eq!(disc_number("Night Trap (CD 1)"), Some(("Night Trap".into(), 1)));
        assert_eq!(disc_number("Sonic CD (Europe)"), None);
        assert_eq!(disc_number("Discworld (USA)"), None);
    }

    #[test]
    fn named_discs() {
        let d = named_disc(Path::new("Saturn/Saga (USA)/Saga (USA) (Disc 2)/Saga (USA) (Disc 2).cue")).unwrap();
        assert_eq!(
            d,
            NamedDisc {
                folder: PathBuf::from("Saturn/Saga (USA)"),
                title: "Saga (USA)".into(),
                disc: 2,
                own_folder: Some("Saga (USA) (Disc 2)".into()),
            }
        );
        // Beside the other discs: their folder
        let d = named_disc(Path::new("Sega CD/Snatcher (USA) (Disc 1).chd")).unwrap();
        assert_eq!((d.folder, d.own_folder), (PathBuf::from("Sega CD"), None));
        // A folder named for another disc, or another game, isn't the disc's own
        assert_eq!(named_disc(Path::new("x/Lone (Disc 1)/Lone (Disc 2).cue")).unwrap().folder, PathBuf::from("x/Lone (Disc 1)"));
        assert_eq!(named_disc(Path::new("x/Other (Disc 2)/Lone (Disc 2).cue")).unwrap().own_folder, None);
        assert_eq!(named_disc(Path::new("Lone (Disc 2).cue")).unwrap().folder, PathBuf::from("."));
        assert_eq!(named_disc(Path::new("x/Lone.cue")), None);
    }

    #[test]
    fn whole_sets() {
        assert!(whole_set(&[2, 1, 3]));
        assert!(!whole_set(&[1]));
        assert!(!whole_set(&[1, 3]));
        assert!(!whole_set(&[1, 2, 2]));
    }

    #[test]
    fn m3u_round_trip() {
        let dir = std::env::temp_dir().join(format!("beehive-m3u-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let m3u = dir.join("Game.m3u");
        let discs = vec![dir.join(".Game/Game (Disc 1).hive"), dir.join(".Game/Game (Disc 2).hive")];
        write_m3u(&m3u, &discs).unwrap();
        assert_eq!(std::fs::read_to_string(&m3u).unwrap(), ".Game/Game (Disc 1).hive\n.Game/Game (Disc 2).hive\n");
        assert_eq!(read_m3u(&m3u).unwrap(), discs);
        std::fs::write(&m3u, "#EXTM3U\r\n\r\nGame (Disc 1).cue\r\n.Game\\Game (Disc 2).cue\r\n").unwrap();
        assert_eq!(read_m3u(&m3u).unwrap(), vec![dir.join("Game (Disc 1).cue"), dir.join(".Game/Game (Disc 2).cue")]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
