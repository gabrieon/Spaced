//! Saved scans: one small file per finished scan, kept on this computer.
//!
//! A snapshot holds folder names and sizes only — never file contents.
//! At most [`MAX_PER_PLACE`] snapshots per place, at most
//! [`MAX_TOTAL`] overall. The oldest are dropped first.
//! Demo scans are never saved (see [`Snapshot::of`]).

use crate::settings::config_dir;
use crate::tree::{Kind, Source, Tree, HIDDEN};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

/// The newest snapshots kept per scanned place (disk or folder).
pub const MAX_PER_PLACE: usize = 10;
/// The most snapshots kept in total, across all places.
pub const MAX_TOTAL: usize = 60;
/// One compared row is dropped when both sizes are below this and the
/// change is below this too (keeps a noisy diff readable).
const NOISE_BYTES: u64 = 10_000_000;
const NOISE_CHANGE: u64 = 1_000_000;

/// What one place was at one time: its root size, and every folder's size
/// by path below the root (`""` is the root itself).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Snapshot {
    /// Scan target (disk mount, folder path, `host:path`, remote name).
    pub place: String,
    /// Display name, e.g. `Macintosh HD` or `Photos`.
    pub title: String,
    /// Unix time in seconds when the scan finished.
    pub at: u64,
    /// Total size of the scanned place in bytes.
    pub total: u64,
    /// Folder path (relative to the root, joined with `/`) → size in bytes.
    /// The root itself is under `""`.
    pub folders: HashMap<String, u64>,
}

impl Snapshot {
    /// Builds a snapshot from a finished scan. Returns `None` for demo
    /// scans and for trees that are empty.
    pub fn of(place: &str, title: &str, tree: &Tree, at: u64) -> Option<Snapshot> {
        if crate::scan::demo::enabled() || matches!(tree.source, Source::Demo) {
            return None;
        }
        let mut folders: HashMap<String, u64> = HashMap::new();
        collect(tree, tree.root, String::new(), &mut folders);
        if folders.is_empty() {
            return None;
        }
        let total = tree.get(tree.root).size;
        Some(Snapshot { place: place.to_string(), title: title.to_string(), at, total, folders })
    }
}

/// Adds `id` and every live folder below it, keyed by relative path.
fn collect(tree: &Tree, id: u32, rel: String, out: &mut HashMap<String, u64>) {
    if !tree.is_alive(id) || tree.get(id).kind == Kind::Mount {
        return;
    }
    let name = tree.get(id).name.to_string();
    if name == HIDDEN {
        return; // system space is not a folder the user can act on
    }
    if tree.get(id).kind == Kind::Dir {
        out.insert(rel.clone(), tree.get(id).size);
    }
    for child in tree.children(id) {
        if tree.get(child).kind != Kind::Dir || !tree.is_alive(child) {
            continue;
        }
        let key = if rel.is_empty() { tree.get(child).name.to_string() } else { format!("{rel}/{}", tree.get(child).name) };
        collect(tree, child, key, out);
    }
}

fn dir() -> Option<PathBuf> {
    config_dir().map(|d| d.join("scans"))
}

/// A safe one-line file name for a place: non-word characters become `_`.
pub fn file_name(place: &str) -> String {
    let mut s: String = place.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    while s.contains("__") {
        s = s.replace("__", "_");
    }
    let s = s.trim_matches('_');
    if s.is_empty() { "place".to_string() } else { s.to_string() }
}

/// Saves one snapshot. Keeps at most [`MAX_PER_PLACE`] per place and
/// [`MAX_TOTAL`] in all; the oldest go first. All errors are ignored:
/// history is a helper, never a reason to fail a scan.
pub fn save(snap: &Snapshot) {
    if crate::scan::demo::enabled() {
        return;
    }
    let Some(d) = dir() else { return };
    let _ = std::fs::create_dir_all(&d);
    let file = d.join(format!("{}.json", file_name(&snap.place)));
    let mut all = load_place(&file);
    all.push(snap.clone());
    all.sort_by_key(|s| s.at);
    while all.len() > MAX_PER_PLACE {
        all.remove(0); // oldest of this place
    }
    let write = |file: &std::path::Path, v: &[Snapshot]| {
        if v.is_empty() {
            let _ = std::fs::remove_file(file);
        } else if let Ok(s) = serde_json::to_string(v) {
            let _ = std::fs::write(file, s);
        }
    };
    write(&file, &all);
    // Trim other places until the total fits, oldest snapshot first.
    let fname = file.file_name().unwrap_or_default().to_owned();
    let Ok(rd) = std::fs::read_dir(&d) else { return };
    let mut rest: Vec<(PathBuf, Vec<Snapshot>)> = rd
        .flatten()
        .filter(|e| e.file_name() != fname && e.path().extension().is_some_and(|x| x == "json"))
        .map(|e| (e.path(), load_place(&e.path())))
        .collect();
    loop {
        let total: usize = all.len() + rest.iter().map(|(_, v)| v.len()).sum::<usize>();
        if total <= MAX_TOTAL {
            break;
        }
        // the oldest snapshot among the other places
        let oldest = rest.iter_mut().filter(|(_, v)| !v.is_empty()).min_by_key(|(_, v)| v.first().map(|s| s.at).unwrap_or(u64::MAX));
        match oldest {
            Some((_, v)) => {
                v.remove(0);
            }
            None => break,
        }
    }
    for (f, v) in &rest {
        write(f, v);
    }
}

fn load_place(file: &std::path::Path) -> Vec<Snapshot> {
    std::fs::read_to_string(file)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// All saved snapshots of one place, oldest first.
pub fn list_place(place: &str) -> Vec<Snapshot> {
    let Some(d) = dir() else { return Vec::new() };
    let mut v = load_place(&d.join(format!("{}.json", file_name(place))));
    v.sort_by_key(|s| s.at);
    v.dedup_by(|a, b| a.at == b.at && a.total == b.total);
    v
}

/// Every saved snapshot, oldest first.
pub fn list_all() -> Vec<Snapshot> {
    let Some(d) = dir() else { return Vec::new() };
    let Ok(rd) = std::fs::read_dir(&d) else { return Vec::new() };
    let mut v: Vec<Snapshot> = rd
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .flat_map(|e| load_place(&e.path()))
        .collect();
    v.sort_by_key(|s| s.at);
    v
}

/// One changed (or new, or gone) folder in a compare.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    /// Path below the root (`""` for the root itself).
    pub path: String,
    /// Size in the older snapshot (0 when new).
    pub before: u64,
    /// Size in the newer snapshot (0 when gone).
    pub after: u64,
    /// The folder did not exist in the older snapshot.
    pub is_new: bool,
    /// The folder does not exist in the newer snapshot.
    pub is_gone: bool,
}

impl Change {
    /// `after - before`, signed.
    pub fn delta(&self) -> i64 {
        self.after as i64 - self.before as i64
    }
}

/// Compares two snapshots of the same place. Returns the folders that
/// changed, largest absolute change first. Tiny noise is dropped.
pub fn compare(old: &Snapshot, new: &Snapshot) -> Vec<Change> {
    let mut paths: Vec<&String> = old.folders.keys().chain(new.folders.keys()).collect();
    paths.sort();
    paths.dedup();
    let mut out: Vec<Change> = paths
        .into_iter()
        .filter_map(|p| {
            let was = old.folders.contains_key(p);
            let now = new.folders.contains_key(p);
            let before = old.folders.get(p).copied().unwrap_or(0);
            let after = new.folders.get(p).copied().unwrap_or(0);
            let change = Change { path: p.clone(), before, after, is_new: !was && now, is_gone: was && !now };
            if change.delta() == 0 {
                return None;
            }
            if before < NOISE_BYTES && after < NOISE_BYTES && change.delta().unsigned_abs() < NOISE_CHANGE {
                return None; // rounding-level noise
            }
            Some(change)
        })
        .collect();
    out.sort_by(|a, b| b.delta().unsigned_abs().cmp(&a.delta().unsigned_abs()).then_with(|| a.path.cmp(&b.path)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::{Kind, Source, Tree};

    fn fake_tree() -> Tree {
        let mut t = Tree::new("/root", "root", Source::Local);
        t.add_child_sized(0, "Photos", Kind::Dir, 300, 3);
        let b = t.add_child(0, "big", Kind::Dir, 0, 0);
        t.add_child_sized(b, "junk", Kind::Dir, 50, 1);
        t.add_child_sized(0, "Movies", Kind::Dir, 200, 2);
        t
    }

    #[test]
    fn snapshot_keeps_folders_only() {
        let t = fake_tree();
        let s = Snapshot::of("C:\\", "C:", &t, 100).unwrap();
        assert_eq!(s.total, 550);
        assert_eq!(s.folders.get(""), Some(&550));
        assert_eq!(s.folders.get("Photos"), Some(&300));
        assert_eq!(s.folders.get("big/junk"), Some(&50));
        assert_eq!(s.folders.len(), 5); // "", Photos, big, big/junk, Movies
    }

    #[test]
    fn compare_finds_growth_shrink_new_gone() {
        let mb: i64 = 1_000_000;
        let folders = |v: &[(&str, i64)]| v.iter().map(|(k, n)| (k.to_string(), (n * mb) as u64)).collect::<HashMap<_, _>>();
        let old = Snapshot { place: "p".into(), title: "p".into(), at: 1, total: 1000 * mb as u64, folders: folders(&[("", 1000), ("a", 600), ("b", 400)]) };
        let new = Snapshot { place: "p".into(), title: "p".into(), at: 2, total: 1400 * mb as u64, folders: folders(&[("", 1400), ("a", 900), ("c", 500)]) };
        let d = compare(&old, &new);
        let by = |p: &str| d.iter().find(|c| c.path == p).unwrap();
        assert_eq!(by("").delta(), 400 * mb);
        assert_eq!(by("a").delta(), 300 * mb);
        assert_eq!(by("b").delta(), -400 * mb);
        assert!(by("b").is_gone);
        assert_eq!(by("c").delta(), 500 * mb);
        assert!(by("c").is_new);
        // biggest absolute change first
        assert_eq!(d.first().unwrap().path, "c");
    }

    #[test]
    fn compare_drops_noise() {
        let old = Snapshot { place: "p".into(), title: "p".into(), at: 1, total: 500, folders: HashMap::from([("".into(), 500), ("a".into(), 500)]) };
        let new = Snapshot { place: "p".into(), title: "p".into(), at: 2, total: 600, folders: HashMap::from([("".into(), 600), ("a".into(), 600)]) };
        assert!(compare(&old, &new).is_empty());
    }

    #[test]
    fn file_names_are_safe() {
        assert_eq!(file_name("C:\\"), "C");
        assert_eq!(file_name("/Volumes/My Disk/"), "Volumes_My_Disk");
        assert_eq!(file_name(""), "place");
        assert_eq!(file_name("a/b:c"), "a_b_c");
    }
}
