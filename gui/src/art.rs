//! Box art from libretro-thumbnails (github.com/libretro-thumbnails, one repository per
//! system): its list of box-art names for a system, the name that best matches a game's
//! title, and the picture, all kept in the app's cache folder so each is fetched once.
//! (thumbnails.libretro.com used to serve the same files but no longer lists them.)
//!
//! Titles in `.hive` files rarely match libretro's No-Intro names exactly ("Chrono
//! Trigger MSU", "Sonic CD (USA) (MSU)"), so matching compares the words of the name
//! without its bracketed tags, then uses tags (region, revision) to choose among equals.

use anyhow::{bail, Context, Result};
use serde::Serialize;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// The list of a system's names: one GitHub API call per system a month (well inside
/// GitHub's 60 calls an hour without an account).
const API: &str = "https://api.github.com/repos/libretro-thumbnails";
/// The pictures themselves.
const RAW: &str = "https://raw.githubusercontent.com/libretro-thumbnails";
/// A system's list of names is fetched again after this long.
const INDEX_AGE: Duration = Duration::from_secs(30 * 24 * 3600);

/// libretro's repository for each system id the app uses.
pub fn system_repo(system: &str) -> Option<&'static str> {
    Some(match system {
        "snes" => "Nintendo_-_Super_Nintendo_Entertainment_System",
        "megadrive" => "Sega_-_Mega_Drive_-_Genesis",
        "megacd" => "Sega_-_Mega-CD_-_Sega_CD",
        "pcecd" => "NEC_-_PC_Engine_CD_-_TurboGrafx-CD",
        "psx" => "Sony_-_PlayStation",
        "saturn" => "Sega_-_Saturn",
        "dreamcast" => "Sega_-_Dreamcast",
        "psp" => "Sony_-_PlayStation_Portable",
        _ => return None,
    })
}

/// libretro's file names replace these characters with `_`.
fn file_name(name: &str) -> String {
    name.chars().map(|c| if "&*/:`<>?\\|\"".contains(c) { '_' } else { c }).collect()
}

fn client() -> Result<reqwest::Client> {
    // The same TLS setup as the updater plugin (ring), so no second crypto library is built.
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    Ok(reqwest::Client::builder()
        .user_agent(concat!("Beehive/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(30))
        .build()?)
}

fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// libretro's three kinds of picture, each in its own folder under the same names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Boxart,
    Title,
    Snap,
}

impl Kind {
    fn folder(self) -> &'static str {
        match self {
            Kind::Boxart => "Named_Boxarts",
            Kind::Title => "Named_Titles",
            Kind::Snap => "Named_Snaps",
        }
    }
}

/// The address of a picture of `name` (what a `.hive` records as its source).
pub fn source_url(system: &str, kind: Kind, name: &str) -> Option<String> {
    Some(picture_url_of(system_repo(system)?, kind, &format!("{}.png", file_name(name))))
}

/// Where a picture file of a system's box art (or title screen, or screenshot) is.
pub fn picture_url_of(repo: &str, kind: Kind, file: &str) -> String {
    format!("{RAW}/{repo}/master/{}/{}", kind.folder(), encode(file))
}

#[cfg(test)]
fn picture_url(repo: &str, file: &str) -> String {
    picture_url_of(repo, Kind::Boxart, file)
}

/// The box-art names (without `.png`) for a system: from the cache, or fetched.
pub async fn index(cache: &Path, system: &str) -> Result<Vec<String>> {
    let repo = system_repo(system).context("no box art for this system")?;
    let file = cache.join(format!("{system}-names.json"));
    let fresh = std::fs::metadata(&file)
        .and_then(|m| m.modified())
        .is_ok_and(|t| SystemTime::now().duration_since(t).unwrap_or_default() < INDEX_AGE);
    if fresh {
        if let Ok(names) = serde_json::from_slice::<Vec<String>>(&std::fs::read(&file)?) {
            return Ok(names);
        }
    }
    let json = client()?
        .get(format!("{API}/{repo}/git/trees/master:Named_Boxarts"))
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .context("couldn't get libretro's list of box art from GitHub")?
        .text()
        .await?;
    let names = parse_tree(&json)?;
    if names.is_empty() {
        bail!("libretro-thumbnails has no box art listed for {repo}");
    }
    std::fs::create_dir_all(cache)?;
    std::fs::write(&file, serde_json::to_vec(&names)?)?;
    Ok(names)
}

/// The `.png` names in a GitHub tree listing (files and links alike).
fn parse_tree(json: &str) -> Result<Vec<String>> {
    #[derive(serde::Deserialize)]
    struct Tree {
        tree: Vec<Entry>,
    }
    #[derive(serde::Deserialize)]
    struct Entry {
        path: String,
        #[serde(rename = "type")]
        kind: String,
    }
    let t: Tree = serde_json::from_str(json).context("GitHub's list of box art made no sense")?;
    let mut names: Vec<String> = t
        .tree
        .into_iter()
        .filter(|e| e.kind == "blob")
        .filter_map(|e| e.path.strip_suffix(".png").map(str::to_string))
        .collect();
    names.sort();
    names.dedup();
    Ok(names)
}

/// Words that say nothing about which game it is.
const NOISE: &[&str] = &["the", "a", "msu", "msu1", "msumd", "md", "cd", "hack", "patched"];

/// A name's words (lower case, letters and digits, `&` as "and", noise dropped) and its
/// bracketed tags ("usa", "rev 1", ...).
fn words_and_tags(name: &str) -> (Vec<String>, Vec<String>) {
    let mut base = String::new();
    let mut tags = Vec::new();
    let mut depth = 0;
    let mut tag = String::new();
    for c in name.chars() {
        match c {
            '(' | '[' => {
                depth += 1;
                tag.clear();
            }
            ')' | ']' => {
                depth = (depth - 1i32).max(0);
                for t in tag.split(',') {
                    let t = t.trim().to_lowercase();
                    if !t.is_empty() {
                        tags.push(t);
                    }
                }
                tag.clear();
            }
            _ if depth > 0 => tag.push(c),
            _ => base.push(c),
        }
    }
    let base = base.to_lowercase().replace('&', " and ").replace("msu-1", "msu").replace("msu-md", "msu");
    let words = base
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty() && !NOISE.contains(w))
        .map(|w| roman(w).unwrap_or(w).to_string())
        .collect();
    (words, tags)
}

/// "ii" → "2" and so on, so "Golden Axe II" matches "Golden Axe 2".
fn roman(w: &str) -> Option<&'static str> {
    Some(match w {
        "ii" => "2",
        "iii" => "3",
        "iv" => "4",
        "v" => "5",
        "vi" => "6",
        _ => return None,
    })
}

/// How well `candidate` (a libretro name) fits `title`: 0 is no match.
fn score(title: &(Vec<String>, Vec<String>), candidate: &str) -> f64 {
    let (tw, tt) = title;
    let (cw, ct) = words_and_tags(candidate);
    if tw.is_empty() || cw.is_empty() {
        return 0.0;
    }
    let base = if *tw == cw {
        100.0
    } else {
        let a: HashSet<&String> = tw.iter().collect();
        let b: HashSet<&String> = cw.iter().collect();
        let shared = a.intersection(&b).count() as f64;
        let jaccard = shared / a.union(&b).count() as f64;
        // "Sonic CD" for "Sonic CD - ..." : every word of the title, in order, at the start.
        let prefix = cw.len() > tw.len() && cw[..tw.len()] == tw[..];
        let s = if prefix { 70.0 + 10.0 * jaccard } else { 75.0 * jaccard };
        if s < 45.0 {
            return 0.0;
        }
        s
    };
    let mut s = base;
    for t in &ct {
        if tt.contains(t) {
            s += 4.0; // the same region or revision as the title says
        } else if matches!(t.as_str(), "usa" | "world") {
            s += 2.0;
        } else if t == "europe" {
            s += 1.0;
        } else if ["switch online", "virtual console", "collection", "classic mini", "evercade", "nintendo power"]
            .iter()
            .any(|x| t.contains(x))
        {
            s -= 3.0; // a re-release's box; the original's comes first
        } else if ["beta", "proto", "demo", "sample", "pirate", "unl", "aftermarket", "program"]
            .iter()
            .any(|x| t.starts_with(x))
        {
            s -= 8.0;
        } else {
            s -= 0.5;
        }
    }
    s
}

/// The best names for a title, best first, at most `n`.
pub fn best_matches(names: &[String], title: &str, n: usize) -> Vec<String> {
    let t = words_and_tags(title);
    let mut scored: Vec<(f64, &String)> = names.iter().map(|c| (score(&t, c), c)).filter(|(s, _)| *s > 0.0).collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(b.1)));
    scored.into_iter().take(n).map(|(_, c)| c.clone()).collect()
}

/// Names containing every word typed, for the "Change art…" search.
pub fn search(names: &[String], query: &str, n: usize) -> Vec<String> {
    let words: Vec<String> = query.to_lowercase().split_whitespace().map(str::to_string).collect();
    if words.is_empty() {
        return Vec::new();
    }
    names
        .iter()
        .filter(|c| {
            let l = c.to_lowercase();
            words.iter().all(|w| l.contains(w.as_str()))
        })
        .take(n)
        .cloned()
        .collect()
}

/// Where a box-art picture is kept.
pub fn picture_path(cache: &Path, system: &str, name: &str) -> PathBuf {
    cache.join(system).join(format!("{}.png", file_name(name)))
}

/// The picture for `name`: from the cache, or fetched.
pub async fn picture(cache: &Path, system: &str, name: &str) -> Result<PathBuf> {
    picture_of(cache, system, Kind::Boxart, name).await
}

/// A picture of any kind for `name`: from the cache, or fetched. Title screens and
/// screenshots are kept beside the box art, in their own folders.
pub async fn picture_of(cache: &Path, system: &str, kind: Kind, name: &str) -> Result<PathBuf> {
    let path = match kind {
        Kind::Boxart => picture_path(cache, system, name),
        _ => cache.join(system).join(kind.folder()).join(format!("{}.png", file_name(name))),
    };
    if path.is_file() {
        return Ok(path);
    }
    let repo = system_repo(system).context("no box art for this system")?;
    let client = client()?;
    let mut file = format!("{}.png", file_name(name));
    let mut bytes = Vec::new();
    // Some names are links to another name's picture: the file holds that name.
    for _ in 0..3 {
        bytes = client
            .get(picture_url_of(repo, kind, &file))
            .send()
            .await
            .and_then(|r| r.error_for_status())
            .with_context(|| format!("couldn't fetch the box art for {name}"))?
            .bytes()
            .await?
            .to_vec();
        match link_target(&bytes) {
            Some(target) => file = target,
            None => break,
        }
    }
    if !bytes.starts_with(b"\x89PNG") {
        bail!("libretro-thumbnails sent something that isn't a picture for {name}");
    }
    std::fs::create_dir_all(path.parent().unwrap())?;
    let part = path.with_extension("png.part");
    std::fs::write(&part, &bytes)?;
    std::fs::rename(&part, &path)?;
    Ok(path)
}

/// The picture a link entry points to (its contents are just that file's name, in the
/// same folder).
fn link_target(bytes: &[u8]) -> Option<String> {
    if bytes.len() > 400 || bytes.starts_with(b"\x89PNG") {
        return None;
    }
    let text = std::str::from_utf8(bytes).ok()?.trim();
    let name = text.rsplit('/').next()?;
    name.ends_with(".png").then(|| name.to_string())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtMatch {
    /// The libretro name chosen.
    pub name: String,
    /// The picture on disk.
    pub file: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names() -> Vec<String> {
        [
            "Chrono Trigger (USA)",
            "Chrono Trigger (Japan)",
            "Chrono Trigger (USA) (Beta)",
            "Sonic CD (USA)",
            "Sonic CD (Europe)",
            "Golden Axe II (World)",
            "Legend of Zelda, The - A Link to the Past (USA)",
            "Super Metroid (Japan, USA) (En,Ja)",
            "Lunar - The Silver Star (USA)",
            "Lunar - Eternal Blue (USA)",
            "Gate of Thunder (USA)",
            "Castlevania - Bloodlines (USA)",
            "Castlevania - Dracula X (USA)",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect()
    }

    fn best(title: &str) -> Option<String> {
        best_matches(&names(), title, 1).pop()
    }

    #[test]
    fn hive_titles_find_their_box_art() {
        assert_eq!(best("Chrono Trigger MSU").as_deref(), Some("Chrono Trigger (USA)"));
        assert_eq!(best("Chrono Trigger (Japan) (MSU-1)").as_deref(), Some("Chrono Trigger (Japan)"));
        assert_eq!(best("Sonic CD (Europe)").as_deref(), Some("Sonic CD (Europe)"));
        assert_eq!(best("Golden Axe 2 (World) (MSU-MD)").as_deref(), Some("Golden Axe II (World)"));
        assert_eq!(
            best("The Legend of Zelda - A Link to the Past").as_deref(),
            Some("Legend of Zelda, The - A Link to the Past (USA)")
        );
        assert_eq!(best("Super Metroid").as_deref(), Some("Super Metroid (Japan, USA) (En,Ja)"));
        assert_eq!(best("Lunar - Eternal Blue (USA) (Disc 1)").as_deref(), Some("Lunar - Eternal Blue (USA)"));
        assert_eq!(best("Castlevania - Bloodlines (USA) (MSU-MD)").as_deref(), Some("Castlevania - Bloodlines (USA)"));
        assert_eq!(best("Totally Unknown Game"), None);
    }

    #[test]
    fn names_come_out_of_a_github_listing() {
        let json = r#"{"sha":"x","tree":[
            {"path":"Chrono Trigger (USA).png","mode":"100644","type":"blob"},
            {"path":"Chrono Trigger (Japan) (Sample).png","mode":"120000","type":"blob"},
            {"path":"Rock _ Roll Racing (USA).png","mode":"100644","type":"blob"},
            {"path":"Old","mode":"040000","type":"tree"},
            {"path":"readme.txt","mode":"100644","type":"blob"}],"truncated":false}"#;
        assert_eq!(
            parse_tree(json).unwrap(),
            ["Chrono Trigger (Japan) (Sample)", "Chrono Trigger (USA)", "Rock _ Roll Racing (USA)"]
        );
        assert_eq!(file_name("Rock & Roll Racing (USA)"), "Rock _ Roll Racing (USA)");
        assert_eq!(
            picture_url("Sega_-_Mega-CD_-_Sega_CD", "Sonic CD (USA).png"),
            "https://raw.githubusercontent.com/libretro-thumbnails/Sega_-_Mega-CD_-_Sega_CD/master/Named_Boxarts/Sonic%20CD%20%28USA%29.png"
        );
        assert_eq!(
            link_target(b"3-jigen Kakutou Ballz (Japan).png").as_deref(),
            Some("3-jigen Kakutou Ballz (Japan).png")
        );
        assert_eq!(link_target(b"\x89PNG\r\n"), None);
    }

    /// Fetches from GitHub for real: `cargo test -- --ignored live_box_art`.
    #[test]
    #[ignore]
    fn live_box_art() {
        tauri::async_runtime::block_on(live());
    }

    async fn live() {
        let dir = std::env::temp_dir().join(format!("beehive-art-{}", std::process::id()));
        let names = index(&dir, "megacd").await.unwrap();
        assert!(names.len() > 100, "{}", names.len());
        let best = best_matches(&names, "Sonic CD (USA) (MSU)", 1).pop().unwrap();
        assert_eq!(best, "Sonic CD (USA)");
        let pic = picture(&dir, "megacd", &best).await.unwrap();
        assert!(std::fs::read(&pic).unwrap().starts_with(b"\x89PNG"));
        // A name that's a link to another picture.
        let snes = index(&dir, "snes").await.unwrap();
        assert!(snes.iter().any(|n| n == "3-jigen Kakutou Ballz (Japan) (En)"));
        let linked = picture(&dir, "snes", "3-jigen Kakutou Ballz (Japan) (En)").await.unwrap();
        assert!(std::fs::read(&linked).unwrap().starts_with(b"\x89PNG"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn search_needs_every_word() {
        assert_eq!(search(&names(), "lunar blue", 10), ["Lunar - Eternal Blue (USA)"]);
        assert_eq!(search(&names(), "castlevania", 10).len(), 2);
    }
}
