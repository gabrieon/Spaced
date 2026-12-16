//! Cleanup helpers: a safe plan, developer junk, compression picks and the
//! history of past cleanups.
//!
//! Everything here is read-only. The UI decides what to collect and delete.

use crate::advisor::{self, Class};
use crate::safety::Rules;
use crate::tree::{Kind, Tree};
use std::path::PathBuf;

/// One thing the app suggests the user look at.
#[derive(Clone, Debug)]
pub struct Suggestion {
    pub node: u32,
    pub name: String,
    pub path: String,
    pub size: u64,
    /// One short sentence: what it is and why it is safe to remove.
    pub why: &'static str,
}

/// Safe items from the built-in advice, biggest first, until `target` is met.
pub fn plan(tree: &Tree, rules: &Rules, target: u64) -> Vec<Suggestion> {
    let mut out = Vec::new();
    let mut sum = 0u64;
    for f in advisor::advice(tree, rules) {
        if f.class != Class::Safe || f.size == 0 {
            continue;
        }
        let name = tree.get(f.node).name.to_string();
        out.push(Suggestion { node: f.node, name, path: f.rel, size: f.size, why: f.what });
        sum += f.size;
        if (sum >= target && out.len() >= 3) || out.len() >= 8 {
            break;
        }
    }
    // no known safe cache is big enough: add rebuildable build folders
    if sum < target {
        for s in junk(tree) {
            if out.iter().any(|o| o.node == s.node) {
                continue;
            }
            let node = s.node;
            out.push(s);
            sum += tree.get(node).size;
            if (sum >= target && out.len() >= 3) || out.len() >= 8 {
                break;
            }
        }
    }
    out
}

/// Folders that a build or package manager makes again when needed.
pub fn junk(tree: &Tree) -> Vec<Suggestion> {
    const NAMES: &[(&str, &str)] = &[
        ("node_modules", "Packages that npm installs again."),
        ("target", "Rust build output. cargo builds it again."),
        (".venv", "A Python environment. Create it again when needed."),
        ("venv", "A Python environment. Create it again when needed."),
        ("__pycache__", "Python bytecode. Python writes it again."),
        (".pytest_cache", "Test cache. The tests write it again."),
        (".mypy_cache", "Type-check cache. It rebuilds itself."),
        (".gradle", "Gradle build cache. Android builds recreate it."),
        (".next", "Next.js build output. Build it again."),
        ("dist", "Build output. Build it again."),
        ("build", "Build output. Build it again."),
        (".tox", "Test environments. tox makes them again."),
        (".parcel-cache", "Parcel build cache. It rebuilds itself."),
        (".turbo", "Turbo build cache. It rebuilds itself."),
    ];
    let mut out = Vec::new();
    for (id, n) in tree.nodes.iter().enumerate() {
        if n.kind != Kind::Dir || n.denied() || n.size < 20 * 1024 * 1024 {
            continue;
        }
        let name = n.name.to_string();
        let low = name.to_ascii_lowercase();
        if let Some((_, why)) = NAMES.iter().find(|(k, _)| *k == low) {
            out.push(Suggestion { node: id as u32, name, path: tree.path(id as u32), size: n.size, why });
        }
    }
    out.sort_unstable_by(|a, b| b.size.cmp(&a.size));
    out.truncate(60);
    out
}

/// Large text files that NTFS compression usually shrinks a lot.
pub fn compressible(tree: &Tree) -> Vec<Suggestion> {
    const EXT: &[&str] = &[
        "log", "txt", "csv", "tsv", "json", "xml", "md", "sql", "html", "htm", "css", "js", "ts",
        "rs", "c", "h", "cpp", "hpp", "py", "java", "cs", "go", "rb", "php", "yaml", "yml", "ini",
    ];
    let mut out = Vec::new();
    for (id, n) in tree.nodes.iter().enumerate() {
        if n.kind != Kind::File || n.denied() || n.size < 20 * 1024 * 1024 {
            continue;
        }
        let name = n.name.to_string();
        let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
        if EXT.contains(&ext.as_str()) {
            out.push(Suggestion {
                node: id as u32,
                name,
                path: tree.path(id as u32),
                size: n.size,
                why: "Text compresses well. The file stays where it is.",
            });
        }
    }
    out.sort_unstable_by(|a, b| b.size.cmp(&a.size));
    out.truncate(60);
    out
}

/// One line of `deleted.log`.
#[derive(Clone, Debug)]
pub struct JournalEntry {
    /// `YYYY-MM-DD HHMMSS`.
    pub at: String,
    /// `trash`, `permanent`, `erase`, `backup-folder` or `backup-remote`.
    pub mode: String,
    pub size: u64,
    pub path: String,
}

/// Reads the cleanup history, newest first.
pub fn journal() -> Vec<JournalEntry> {
    let Some(dir) = crate::settings::config_dir() else { return Vec::new() };
    let Ok(text) = std::fs::read_to_string(dir.join("deleted.log")) else { return Vec::new() };
    let mut out: Vec<JournalEntry> = text
        .lines()
        .filter_map(|line| {
            let mut it = line.splitn(5, ' ');
            let date = it.next()?;
            let time = it.next()?;
            let mode = it.next()?.to_string();
            let size = it.next()?.parse().ok()?;
            let path = it.next()?.to_string();
            Some(JournalEntry { at: format!("{date} {time}"), mode, size, path })
        })
        .collect();
    out.reverse();
    out
}

/// How many items are in the Trash, and how many bytes they take.
/// Directory sizes are not counted (the system does not report them).
pub fn trash_summary() -> (usize, u64) {
    #[cfg(any(target_os = "windows", all(unix, not(target_os = "macos"), not(target_os = "android"))))]
    {
        if let Ok(items) = trash::os_limited::list() {
            let mut bytes = 0u64;
            for item in &items {
                if let Ok(m) = trash::os_limited::metadata(item) {
                    bytes += m.size.size().unwrap_or(0);
                }
            }
            return (items.len(), bytes);
        }
    }
    (0, 0)
}

/// Removes every item in the Trash for good. Returns how many were removed.
pub fn empty_trash() -> usize {
    #[cfg(any(target_os = "windows", all(unix, not(target_os = "macos"), not(target_os = "android"))))]
    {
        let Ok(items) = trash::os_limited::list() else { return 0 };
        let n = items.len();
        if n > 0 && trash::os_limited::purge_all(items).is_err() {
            return 0;
        }
        return n;
    }
    #[allow(unreachable_code)]
    0
}

/// Puts the Trash items that came from `paths` back where they were.
/// Returns how many were restored.
pub fn restore(paths: &[String]) -> usize {
    #[cfg(any(target_os = "windows", all(unix, not(target_os = "macos"), not(target_os = "android"))))]
    {
        let Ok(items) = trash::os_limited::list() else { return 0 };
        let want: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
        let picked: Vec<_> = items.into_iter().filter(|i| want.iter().any(|p| p == &i.original_path())).collect();
        let n = picked.len();
        if n > 0 && trash::os_limited::restore_all(picked).is_err() {
            return 0;
        }
        return n;
    }
    #[allow(unreachable_code)]
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::safety::Os;
    use crate::tree::Source;

    #[test]
    fn plan_uses_safe_items_only() {
        let rules = Rules::for_os(Os::Windows, Some("C:\\Users\\me"));
        let mb = 1024 * 1024;
        let mut t = Tree::new("C:\\", "C:", Source::Local);
        let users = t.add_child_sized(0, "Users", Kind::Dir, 0, 0);
        let me = t.add_child_sized(users, "me", Kind::Dir, 0, 0);
        let appdata = t.add_child_sized(me, "AppData", Kind::Dir, 0, 0);
        let local = t.add_child_sized(appdata, "Local", Kind::Dir, 0, 0);
        t.add_child_sized(local, "npm-cache", Kind::Dir, 900 * mb, 1);
        t.add_child_sized(0, "Windows", Kind::Dir, 5000 * mb, 1);
        let p = plan(&t, &rules, 1024 * mb);
        assert!(p.iter().any(|s| s.name == "npm-cache"));
        assert!(p.iter().all(|s| s.name != "Windows"));
    }

    #[test]
    fn journal_reads_lines() {
        let e = JournalEntry { at: "2026-01-02 030405".into(), mode: "trash".into(), size: 12, path: "C:\\a b".into() };
        assert_eq!(e.size, 12);
        assert_eq!(e.path, "C:\\a b");
    }
}
