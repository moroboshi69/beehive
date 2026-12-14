//! Checks before long jobs: room on the drive, the Mac on battery, and files a job cut
//! short left behind (`.hive.partial`, `.chd.partial`).

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The drive a path is on (its device number) and its free bytes. A folder not made yet
/// counts as the nearest folder above it that exists.
pub fn free_space(path: &Path) -> Option<(u64, u64)> {
    let mut p = path;
    while !p.exists() {
        p = p.parent()?;
    }
    stat(p)
}

#[cfg(unix)]
fn stat(p: &Path) -> Option<(u64, u64)> {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;
    let c = std::ffi::CString::new(p.as_os_str().as_bytes()).ok()?;
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
        return None;
    }
    let dev = std::fs::metadata(p).ok()?.dev();
    Some((dev, s.f_bavail as u64 * s.f_frsize as u64))
}

#[cfg(not(unix))]
fn stat(_p: &Path) -> Option<(u64, u64)> {
    None
}

#[derive(Deserialize)]
pub struct Need {
    pub path: String,
    pub bytes: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Short {
    /// One of the folders on that drive.
    pub path: String,
    pub need: u64,
    pub free: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Checks {
    /// Drives without room for what's going on them (with 5% to spare).
    pub short: Vec<Short>,
    /// The battery's charge when the computer runs on it, else None.
    pub battery: Option<u8>,
}

pub fn run_checks(needs: &[Need]) -> Checks {
    let mut by_drive: HashMap<u64, Short> = HashMap::new();
    for n in needs {
        let Some((dev, free)) = free_space(Path::new(&n.path)) else { continue };
        let s = by_drive.entry(dev).or_insert(Short { path: n.path.clone(), need: 0, free });
        s.need += n.bytes;
    }
    let mut short: Vec<Short> = by_drive.into_values().filter(|s| s.need + s.need / 20 > s.free).collect();
    short.sort_by(|a, b| a.path.cmp(&b.path));
    Checks { short, battery: battery() }
}

/// The charge, when on battery power (macOS: `pmset -g batt`).
fn battery() -> Option<u8> {
    #[cfg(target_os = "macos")]
    {
        let out = std::process::Command::new("/usr/bin/pmset").args(["-g", "batt"]).output().ok()?;
        let text = String::from_utf8_lossy(&out.stdout);
        if !text.contains("'Battery Power'") {
            return None;
        }
        let pct = text.split('%').next()?.rsplit(|c: char| !c.is_ascii_digit()).next()?;
        return pct.parse().ok();
    }
    #[allow(unreachable_code)]
    None
}

fn is_leftover(p: &Path) -> bool {
    let n = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    n.ends_with(".hive.partial") || n.ends_with(".chd.partial")
}

/// Unfinished files in these folders and the hidden multi-disc folders in them.
pub fn find_leftovers(dirs: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for d in dirs {
        let d = PathBuf::from(d);
        if !seen.insert(d.clone()) {
            continue;
        }
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let Ok(t) = e.file_type() else { continue };
            if t.is_file() && is_leftover(&p) {
                out.push(p.to_string_lossy().into_owned());
            } else if t.is_dir() && p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')) {
                if let Ok(sub) = std::fs::read_dir(&p) {
                    out.extend(
                        sub.flatten()
                            .map(|e| e.path())
                            .filter(|p| p.is_file() && is_leftover(p))
                            .map(|p| p.to_string_lossy().into_owned()),
                    );
                }
            }
        }
    }
    out.sort();
    out
}

/// Moves unfinished files to the Trash (only those: anything else is refused).
pub fn trash_leftovers(paths: &[String]) -> anyhow::Result<usize> {
    let files: Vec<&String> = paths.iter().filter(|p| is_leftover(Path::new(p)) && Path::new(p).is_file()).collect();
    trash::delete_all(files.iter().map(|p| Path::new(p.as_str())))?;
    Ok(files.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leftovers_and_space() {
        let d = std::env::temp_dir().join(format!("beehive-checks-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join(".Game")).unwrap();
        for f in ["A.hive.partial", "B.hive", ".Game/C.chd.partial", "D.txt"] {
            std::fs::write(d.join(f), b"x").unwrap();
        }
        let found = find_leftovers(&[d.to_string_lossy().into_owned()]);
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(free_space(&d.join("not/made/yet")).is_some_and(|(_, free)| free > 0));
        let c = run_checks(&[Need { path: d.to_string_lossy().into_owned(), bytes: u64::MAX / 4 }]);
        assert_eq!(c.short.len(), 1);
        let _ = std::fs::remove_dir_all(&d);
    }
}
