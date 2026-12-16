//! Activity on the computer: files downloaded, deleted, compressed or
//! created in the user's folders. Watched in the background and saved
//! in `activity.log` so the History screen can show them.

use crate::settings::config_dir;
use notify::Watcher;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug)]
pub struct Entry {
    /// Unix time in seconds.
    pub at: u64,
    /// "download", "delete", "compress", "create" or "edit".
    pub kind: String,
    pub size: u64,
    pub path: String,
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

pub fn log_path() -> Option<PathBuf> {
    config_dir().map(|d| d.join("activity.log"))
}

pub fn append(kind: &str, size: u64, path: &str) {
    if crate::scan::demo::enabled() {
        return;
    }
    let Some(p) = log_path() else { return };
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let line = format!("{}\t{}\t{}\t{}\n", now(), kind, size, path);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        use std::io::Write;
        let _ = f.write_all(line.as_bytes());
    }
    trim();
}

pub fn list(limit: usize) -> Vec<Entry> {
    if crate::scan::demo::enabled() {
        let n = now();
        return vec![
            Entry { at: n.saturating_sub(300), kind: "download".into(), size: 1_200_000_000, path: "C:\\Users\\alex\\Downloads\\video.mp4".into() },
            Entry { at: n.saturating_sub(1200), kind: "compress".into(), size: 45_000_000, path: "C:\\Users\\alex\\Documents\\report.csv".into() },
            Entry { at: n.saturating_sub(3600), kind: "delete".into(), size: 800_000_000, path: "C:\\Users\\alex\\Desktop\\old.zip".into() },
            Entry { at: n.saturating_sub(7200), kind: "create".into(), size: 12_000_000, path: "C:\\Users\\alex\\Documents\\notes.md".into() },
        ];
    }
    let Some(p) = log_path() else { return Vec::new() };
    let Ok(text) = std::fs::read_to_string(&p) else { return Vec::new() };
    let mut out: Vec<Entry> = text
        .lines()
        .filter_map(|line| {
            let parts: Vec<&str> = line.splitn(4, '\t').collect();
            if parts.len() < 4 {
                return None;
            }
            Some(Entry {
                at: parts[0].parse().ok()?,
                kind: parts[1].to_string(),
                size: parts[2].parse().unwrap_or(0),
                path: parts[3].to_string(),
            })
        })
        .collect();
    out.sort_by(|a, b| b.at.cmp(&a.at));
    out.truncate(limit);
    out
}

fn trim() {
    let Some(p) = log_path() else { return };
    let Ok(text) = std::fs::read_to_string(&p) else { return };
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() <= 500 {
        return;
    }
    let keep = &lines[lines.len() - 500..];
    let _ = std::fs::write(&p, keep.join("\n") + "\n");
}

pub fn watch_dirs() -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Some(home) = crate::settings::home_dir() else { return out };
    for sub in ["Downloads", "Desktop", "Documents"] {
        let p = home.join(sub);
        if p.is_dir() {
            out.push(p);
        }
    }
    out
}

fn noisy_ext(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    low.ends_with(".tmp")
        || low.ends_with(".crdownload")
        || low.ends_with(".part")
        || low.ends_with(".download")
        || low.ends_with(".partial")
        || low.ends_with(".ds_store")
        || low.ends_with(".swp")
        || low.starts_with("~$")
}

fn archive_ext(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    [".zip", ".7z", ".rar", ".gz", ".xz", ".zst", ".tar", ".tgz", ".bz2"].iter().any(|e| low.ends_with(e))
}

fn seed_dir(root: &Path, seen: &mut HashMap<PathBuf, u64>, depth: usize) {
    if depth > 4 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(root) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if let Ok(m) = e.metadata() {
            if m.is_file() {
                seen.insert(p, m.len());
            } else if m.is_dir() {
                seed_dir(&p, seen, depth + 1);
            }
        }
    }
}

fn process_batch(seen: &mut HashMap<PathBuf, u64>, batch: &mut Vec<PathBuf>) {
    // dedup
    let mut uniq: Vec<PathBuf> = Vec::new();
    for p in batch.drain(..) {
        if !uniq.contains(&p) {
            uniq.push(p);
        }
    }
    for p in uniq {
        if p.is_file() {
            let s = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
            if s == 0 {
                continue;
            }
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            let old = seen.get(&p).copied();
            seen.insert(p.clone(), s);
            match old {
                None => {
                    if noisy_ext(name) {
                        continue;
                    }
                    let kind = if archive_ext(name) {
                        "compress"
                    } else {
                        let in_downloads = p.to_string_lossy().to_lowercase().contains("downloads");
                        if in_downloads { "download" } else { "create" }
                    };
                    append(kind, s, &p.to_string_lossy());
                }
                Some(a) => {
                    if a > 100_000 && s * 100 <= a * 85 {
                        append("compress", s, &p.to_string_lossy());
                    }
                }
            }
        } else if !p.exists() {
            if let Some(sz) = seen.remove(&p) {
                append("delete", sz, &p.to_string_lossy());
            }
        }
    }
}

pub fn start() {
    if crate::scan::demo::enabled() {
        return;
    }
    let dirs = watch_dirs();
    if dirs.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        let (tx, rx) = mpsc::channel();
        let mut watcher = match notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            if let Ok(ev) = res {
                if matches!(ev.kind, notify::EventKind::Access(_)) {
                    return;
                }
                for p in ev.paths {
                    let _ = tx.send(p);
                }
            }
        }) {
            Ok(w) => w,
            Err(_) => return,
        };
        let recursive_root = !cfg!(target_os = "linux");
        for d in &dirs {
            if recursive_root {
                let _ = watcher.watch(d, notify::RecursiveMode::Recursive);
            } else {
                let _ = watcher.watch(d, notify::RecursiveMode::NonRecursive);
            }
        }
        let mut seen: HashMap<PathBuf, u64> = HashMap::new();
        for d in &dirs {
            seed_dir(d, &mut seen, 0);
        }
        let mut batch: Vec<PathBuf> = Vec::new();
        loop {
            match rx.recv_timeout(std::time::Duration::from_millis(500)) {
                Ok(p) => batch.push(p),
                Err(mpsc::RecvTimeoutError::Timeout) => process_batch(&mut seen, &mut batch),
                Err(_) => break,
            }
            while let Ok(p) = rx.try_recv() {
                batch.push(p);
            }
            if batch.len() > 2000 {
                process_batch(&mut seen, &mut batch);
            }
        }
    });
}
