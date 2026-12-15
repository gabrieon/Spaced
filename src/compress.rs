//! NTFS compression of collected files and folders (Windows).
//!
//! Files stay where they are and keep their names. Windows stores them in
//! a smaller form on disk and expands them on read, so the file content
//! is unchanged. No data is deleted. Compression can be turned off again
//! per folder ("Compress with SquirrelDisk" -> "Stop compressing").
//!
//! Windows compresses ordinary files with one algorithm only (LZNT1).
//! The level choice therefore picks the smallest file to squeeze:
//! * 1 MB and up: quickest, saves less.
//! * 64 KB and up: the middle path (default).
//! * 4 KB and up: saves the most, takes longest.
//!
//! Already-compressed files are skipped, in use files are skipped with a
//! note, and protected folders are refused first (the safety rules, like
//! delete). On macOS/Linux/Android this module only explains that the
//! feature is Windows-only, so callers do not need `cfg` walls.

use crate::safety::{Os, Rules, Verdict};
use crate::tree::Source;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// The smallest file to squeeze. Windows uses the same algorithm for all
/// three; only this cut-off changes, so the names say just that.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    /// Files of 1 MB and up: fewest files, quickest.
    Over1Mb,
    /// Files of 64 KB and up: the middle path, the default.
    Over64Kb,
    /// Files of 4 KB and up: most files, most space saved.
    Over4Kb,
}

impl Level {
    pub const ALL: [Level; 3] = [Level::Over1Mb, Level::Over64Kb, Level::Over4Kb];

    pub const fn index(self) -> usize {
        match self {
            Level::Over1Mb => 0,
            Level::Over64Kb => 1,
            Level::Over4Kb => 2,
        }
    }

    pub const fn from_index(i: usize) -> Level {
        match i {
            0 => Level::Over1Mb,
            2 => Level::Over4Kb,
            _ => Level::Over64Kb,
        }
    }

    /// Short label for the choice cards: the cut-off itself.
    pub const fn label(self) -> &'static str {
        match self {
            Level::Over1Mb => "1 MB and up",
            Level::Over64Kb => "64 KB and up",
            Level::Over4Kb => "4 KB and up",
        }
    }

    /// One-sentence help shown under the choice: the trade-off.
    pub const fn hint(self) -> &'static str {
        match self {
            Level::Over1Mb => "Quickest. Saves less space.",
            Level::Over64Kb => "A good middle.",
            Level::Over4Kb => "Saves the most. Takes longest.",
        }
    }

    /// Files smaller than this are left alone: they save almost nothing.
    pub const fn min_size(self) -> u64 {
        match self {
            Level::Over1Mb => 1 << 20,
            Level::Over64Kb => 64 << 10,
            Level::Over4Kb => 4 << 10,
        }
    }

    /// The format number handed to `FSCTL_SET_COMPRESSION` on Windows.
    /// 1 = COMPRESSION_FORMAT_DEFAULT (LZNT1), the only format NTFS
    /// accepts for ordinary files. 3/4/5 are refused with error 87.
    const fn format(self) -> u16 {
        let _ = self;
        1
    }
}

/// One collected item to squeeze, copied out of the scan tree.
#[derive(Clone, Debug)]
pub struct Item {
    pub node: u32,
    pub path: String,
    /// Allocated bytes shown in the scan (the "before" size).
    pub size: u64,
}

/// Progress of one compression job, shared with the UI thread.
#[derive(Default)]
pub struct CompressProgress {
    /// The one done count: bytes of the job handled so far. Only the
    /// work thread adds to it, and only by adding, so it only goes
    /// up. The modal reads it through `done_so_far`.
    pub done_bytes: AtomicU64,
    /// Logical bytes of all items.
    pub total_bytes: AtomicU64,
    pub total_items: AtomicU64,
    pub done_items: AtomicU64,
    /// Real space freed (allocated before minus allocated after).
    pub saved: AtomicU64,
    /// Real space given back by turning compression off (allocated after
    /// minus allocated before), so the saved-so-far total can go down.
    pub given_back: AtomicU64,
    /// Per file: space this compress job freed, and the path it freed. Only
    /// these amounts go into the saved-so-far total.
    pub saved_paths: Mutex<Vec<(String, u64)>>,
    /// Per file: space a stop job gave back, and the path it belongs to.
    pub given_back_paths: Mutex<Vec<(String, u64)>>,
    /// Files/partitions actually squeezed.
    pub files_done: AtomicU64,
    /// Files already squeezed, left as they were.
    pub files_skipped: AtomicU64,
    pub phase: Mutex<String>,
    pub current: Mutex<String>,
    pub errors: Mutex<Vec<String>>,
    /// Node ids squeezed in this job. The UI one does NOT remove them:
    /// the files still exist. It only refreshes their sizes.
    pub squeezed: Mutex<Vec<u32>>,
    /// Paths that really changed on disk (folders and files). Skipped items
    /// are not in here, so the list marks only what was compressed.
    pub done_paths: Mutex<Vec<String>>,
    /// Value of the one count (done_bytes) when the current item
    /// started, then when the current file started. They let the
    /// work thread add only what a file or item has not added yet,
    /// so the one count never adds the same bytes twice. Taken only
    /// when a file or item changes, never while a file is rewritten.
    bases: Mutex<(u64, u64)>,
    pub finished: AtomicBool,
    /// The UI added this job's saving to the running total already.
    pub counted: AtomicBool,
    pub cancel: AtomicBool,
    /// True for a "stop compressing" job: the list mark is cleared, not set.
    pub uncompress: AtomicBool,
}

impl CompressProgress {
    pub fn fraction(&self) -> f32 {
        (self.done_so_far() as f64 / self.total_bytes.load(Ordering::Relaxed).max(1) as f64).clamp(0.0, 1.0) as f32
    }
    /// Bytes done so far. This is the one count the modal reads. Only
    /// the compress thread writes it, and it works by adding bytes,
    /// never by storing a new value. So it only goes up, and there is
    /// no moment in which the same bytes sit in two counters at once.
    pub fn done_so_far(&self) -> u64 {
        self.done_bytes.load(Ordering::Relaxed)
    }
    /// Adds bytes to the one count. Only the work thread writes it, and
    /// it works by adding. So the count only goes up, and no byte is
    /// ever in two counters at the same time. Public so demo data can
    /// show the finished look without storing into the count.
    pub fn add_done(&self, bytes: u64) {
        if bytes > 0 {
            self.done_bytes.fetch_add(bytes, Ordering::Relaxed);
        }
    }
    /// Marks the start of a top-level item and snaps the one count.
    fn begin_item(&self) {
        let now = self.done_bytes.load(Ordering::Relaxed);
        *self.bases.lock().unwrap() = (now, now);
    }
    /// Marks the start of a file: snaps the one count again.
    fn begin_file(&self) {
        let now = self.done_bytes.load(Ordering::Relaxed);
        self.bases.lock().unwrap().1 = now;
    }
    /// Bytes this file may still add: up to its size on disk. This is
    /// the cap that stops a file being counted twice. There is no
    /// item cap: an item's size is logical bytes, while files cap
    /// at space on disk, so an item cap would stop the count early.
    fn room(&self, file_cap: u64) -> u64 {
        let file_base = self.bases.lock().unwrap().1;
        let now = self.done_bytes.load(Ordering::Relaxed);
        file_cap.saturating_sub(now.saturating_sub(file_base).min(file_cap))
    }
    /// Adds one finished chunk to the one count, capped by `room`.
    fn add_chunk(&self, chunk: u64, cap: u64) {
        self.add_done(chunk.min(self.room(cap)));
    }
    /// One progress tick while Windows sets compression on a file.
    /// That call squeezes the whole file in one step and reports
    /// nothing until it returns, so a big file would sit at 0 B for a
    /// minute or more. Each tick adds a small part of what is left of
    /// `cap`, so the count keeps moving up and slows near the cap.
    /// `cap` is half the file (see `run_ticking`), so the rewrite pass
    /// after the call still has real bytes to add.
    fn add_tick(&self, cap: u64) {
        let room = self.room(cap);
        if room == 0 {
            return;
        }
        let step = (room / 300).max(1).min(room);
        self.add_done(step);
    }
    /// Ends a file: adds only the part of its size that the chunks
    /// have not added yet. If the chunks added it all, this adds 0.
    fn finish_file(&self, cap: u64) {
        self.add_done(self.room(cap));
    }
    /// Adds one passed file (too small, already compressed, and so
    /// on): its whole size, once, now rather than at the item's end.
    fn pass_file(&self, size: u64) {
        self.begin_file();
        self.finish_file(size);
    }
    /// Ends a top-level item: adds only the part of its size that
    /// no file has added yet. If the files added it all, this adds 0.
    fn finish_item(&self, item_size: u64) {
        let have = self
            .done_bytes
            .load(Ordering::Relaxed)
            .saturating_sub(self.bases.lock().unwrap().0)
            .min(item_size);
        self.add_done(item_size.saturating_sub(have));
    }
    fn err(&self, s: String) {
        self.errors.lock().unwrap().push(s);
    }
    fn set_phase(&self, s: &str) {
        *self.phase.lock().unwrap() = s.to_string();
    }
    fn set_current(&self, s: &str) {
        *self.current.lock().unwrap() = s.to_string();
    }
}

/// Starts the squeeze in a background thread. Nothing is deleted.
pub fn start(items: Vec<Item>, level: Level) -> Arc<CompressProgress> {
    let p = Arc::new(CompressProgress::default());
    let total: u64 = items.iter().map(|i| i.size).sum();
    p.total_bytes.store(total, Ordering::Relaxed);
    p.total_items.store(items.len() as u64, Ordering::Relaxed);
    let pc = p.clone();
    std::thread::Builder::new()
        .name("compress".into())
        .spawn(move || {
            run(&items, level, &pc);
            pc.set_current("");
            pc.finished.store(true, Ordering::Relaxed);
        })
        .expect("spawn compress thread");
    p
}

/// Starts the un-squeeze in a background thread. Nothing is deleted.
pub fn start_off(items: Vec<Item>) -> Arc<CompressProgress> {
    let p = Arc::new(CompressProgress::default());
    p.uncompress.store(true, Ordering::Relaxed);
    let total: u64 = items.iter().map(|i| i.size).sum();
    p.total_bytes.store(total, Ordering::Relaxed);
    p.total_items.store(items.len() as u64, Ordering::Relaxed);
    let pc = p.clone();
    std::thread::Builder::new()
        .name("decompress".into())
        .spawn(move || {
            run_off(&items, &pc);
            pc.set_current("");
            pc.finished.store(true, Ordering::Relaxed);
        })
        .expect("spawn decompress thread");
    p
}

fn rules_for(source: &Source) -> Rules {
    match source {
        Source::Local => Rules::current(),
        Source::Ssh { host } => {
            let home = crate::scan::remote::run_ssh(host, "echo $HOME")
                .ok()
                .map(|h| h.trim().to_string());
            Rules::for_os(Os::Linux, home.as_deref())
        }
        Source::Rclone { .. } | Source::Demo => Rules::for_os(Os::Linux, None),
    }
}

fn run(items: &[Item], level: Level, p: &CompressProgress) {
    // Compression exists only where the OS does it in place.
    #[cfg(not(windows))]
    {
        let _ = (items, level);
        p.err(
            "Compression in place is only available on Windows (NTFS or ReFS drives). \
             On this system use \"Back up, then delete\" or move files to an archive instead."
                .into(),
        );
        for item in items {
            p.add_done(item.size);
            p.done_items.fetch_add(1, Ordering::Relaxed);
        }
        return;
    }
    #[cfg(windows)]
    run_windows(items, level, p);
}

#[cfg(windows)]
fn run_windows(items: &[Item], level: Level, p: &CompressProgress) {
    let rules = rules_for(&Source::Local);
    p.set_phase("Compressing");
    for item in items {
        if p.cancel.load(Ordering::Relaxed) {
            p.err("cancelled by user".into());
            break;
        }
        p.begin_item();
        p.set_current(&item.path);
        if let Verdict::Forbidden(why) = rules.check(&item.path) {
            p.err(format!("{}: refused, {why}", item.path));
            p.done_items.fetch_add(1, Ordering::Relaxed);
            p.finish_item(item.size);
            continue;
        }
        let path = Path::new(&item.path);
        match squeeze(path, level, p) {
            Ok(()) => {
                p.squeezed.lock().unwrap().push(item.node);
                log_compressed(level, &item.path, item.size);
            }
            Err(SqueezeError::Skipped(note)) => {
                p.set_current(&note);
            }
            Err(SqueezeError::Failed(msg)) => {
                p.err(format!("{}: {msg}", item.path));
            }
        }
        // The item adds exactly its size to the one count: the part the
        // files added is already in it, so this adds only what is left.
        p.done_items.fetch_add(1, Ordering::Relaxed);
        p.finish_item(item.size);
    }
}

fn run_off(items: &[Item], p: &CompressProgress) {
    #[cfg(not(windows))]
    {
        let _ = items;
        p.err("Only Windows can turn NTFS compression off again here.".into());
        for item in items {
            p.add_done(item.size);
            p.done_items.fetch_add(1, Ordering::Relaxed);
        }
        return;
    }
    #[cfg(windows)]
    run_off_windows(items, p);
}

#[cfg(windows)]
fn run_off_windows(items: &[Item], p: &CompressProgress) {
    let rules = rules_for(&Source::Local);
    p.set_phase("Turning compression off");
    for item in items {
        if p.cancel.load(Ordering::Relaxed) {
            p.err("cancelled by user".into());
            break;
        }
        p.begin_item();
        p.set_current(&item.path);
        if let Verdict::Forbidden(why) = rules.check(&item.path) {
            p.err(format!("{}: refused, {why}", item.path));
            p.done_items.fetch_add(1, Ordering::Relaxed);
            p.finish_item(item.size);
            continue;
        }
        match unsqueeze(Path::new(&item.path), p) {
            Ok(()) => {
                p.files_done.fetch_add(1, Ordering::Relaxed);
                p.squeezed.lock().unwrap().push(item.node);
            }
            Err(SqueezeError::Skipped(note)) => {
                p.files_skipped.fetch_add(1, Ordering::Relaxed);
                p.set_current(&note);
            }
            Err(SqueezeError::Failed(msg)) => p.err(format!("{}: {msg}", item.path)),
        }
        // The item adds exactly its size to the one count: the part the
        // files added is already in it, so this adds only what is left.
        p.done_items.fetch_add(1, Ordering::Relaxed);
        p.finish_item(item.size);
    }
}

/// Why one path was not squeezed. `Skipped` is normal (already squeezed,
/// in use, too small): counted, not shown as an error.
#[derive(Debug)]
enum SqueezeError {
    Skipped(String),
    Failed(String),
}

#[cfg(windows)]
fn squeeze(path: &Path, level: Level, p: &CompressProgress) -> Result<(), SqueezeError> {
    let md = std::fs::symlink_metadata(path).map_err(|e| SqueezeError::Failed(e.to_string()))?;
    if md.file_type().is_symlink() {
        return Err(SqueezeError::Skipped(format!("{}: link, skipped", path.display())));
    }
    if md.is_dir() {
        // Mark the folder first, so new files land compressed too.
        if set_format(path, level).is_ok() {
            note_done(p, path);
        }
        squeeze_dir(path, level, p, 0)
    } else {
        squeeze_file(path, level, p)
    }
}

#[cfg(windows)]
fn squeeze_dir(dir: &Path, level: Level, p: &CompressProgress, depth: usize) -> Result<(), SqueezeError> {
    if depth > 64 || p.cancel.load(Ordering::Relaxed) {
        return Err(SqueezeError::Skipped("stopped".into()));
    }
    let rd = std::fs::read_dir(dir).map_err(|e| SqueezeError::Failed(format!("{}: {e}", dir.display())))?;
    let mut any_failed: Option<String> = None;
    for e in rd.flatten() {
        if p.cancel.load(Ordering::Relaxed) {
            break;
        }
        let child = e.path();
        let ft = e.file_type().ok();
        let is_dir = ft.map(|t| t.is_dir()).unwrap_or(false);
        let is_link = ft.map(|t| t.is_symlink()).unwrap_or(false);
        if is_link {
            continue; // never follow links
        }
        p.set_current(&child.to_string_lossy());
        let r = if is_dir {
            if set_format(&child, level).is_ok() {
                note_done(p, &child);
            }
            squeeze_dir(&child, level, p, depth + 1)
        } else {
            squeeze_file(&child, level, p)
        };
        match r {
            Ok(()) => {}
            Err(SqueezeError::Skipped(_)) => {
                p.files_skipped.fetch_add(1, Ordering::Relaxed);
            }
            Err(SqueezeError::Failed(msg)) => {
                if any_failed.is_none() {
                    any_failed = Some(msg);
                }
            }
        }
    }
    match any_failed {
        Some(m) => Err(SqueezeError::Failed(m)),
        None => Ok(()),
    }
}

#[cfg(windows)]
fn squeeze_file(path: &Path, level: Level, p: &CompressProgress) -> Result<(), SqueezeError> {
    let md = std::fs::symlink_metadata(path).map_err(|e| SqueezeError::Failed(e.to_string()))?;
    if md.len() < level.min_size() {
        p.pass_file(crate::scan::platform::info(&md, path).alloc);
        return Err(SqueezeError::Skipped(format!("{}: too small for this level, skipped", path.display())));
    }
    if is_compressed(path) {
        p.pass_file(crate::scan::platform::info(&md, path).alloc);
        return Err(SqueezeError::Skipped(format!("{}: already compressed, kept as it is", path.display())));
    }
    let before = crate::scan::platform::info(&md, path).alloc;
    // Windows squeezes the whole file inside this one call and says
    // nothing until it returns, so a big file would sit at 0 B for a
    // minute or more. Run the call on a helper thread and tick the
    // count while it runs (`run_ticking`), capped at half the file,
    // so the ring moves from the start and the rewrite below still
    // has real bytes to add. `room` caps every tick, so a byte is
    // never counted twice.
    let owned = path.to_path_buf();
    run_ticking(p, before / 2, move || set_format(&owned, level))?;
    // Force the rewrite: setting the format alone does not recompress
    // data that is already on disk. A short read+write of the same bytes
    // (in place, same length) makes NTFS store them compressed. The
    // file base is not snapped again, so the ticks and the chunks add
    // up to at most the file's size on disk, never more.
    rewrite_in_place(path, p, before).map_err(|e| {
        p.finish_file(before);
        e
    })?;
    p.finish_file(before);
    let after_md = std::fs::symlink_metadata(path).map_err(|e| SqueezeError::Failed(e.to_string()))?;
    let after = crate::scan::platform::info(&after_md, path).alloc;
    if before > after {
        let freed = before - after;
        p.saved.fetch_add(freed, Ordering::Relaxed);
        p.saved_paths.lock().unwrap().push((path.to_string_lossy().into_owned(), freed));
    }
    p.files_done.fetch_add(1, Ordering::Relaxed);
    note_done(p, path);
    Ok(())
}

/// Adds one finished compress job to the saved-so-far total. It records
/// what each file saved, so a later stop can take back only that.
fn count_saved(total: &mut u64, by_path: &mut std::collections::HashMap<String, u64>, job: &CompressProgress) {
    for (path, bytes) in job.saved_paths.lock().unwrap().drain(..) {
        if bytes == 0 {
            continue;
        }
        *total = total.saturating_add(bytes);
        *by_path.entry(path).or_insert(0) += bytes;
    }
}

/// Takes one finished stop job out of the saved-so-far total. For each
/// file it takes out only what this total counted for that file, and no
/// more than the space the file gave back. A file that was compressed
/// before the total existed has nothing counted, so it takes nothing out.
fn count_given_back(total: &mut u64, by_path: &mut std::collections::HashMap<String, u64>, job: &CompressProgress) {
    for (path, bytes) in job.given_back_paths.lock().unwrap().drain(..) {
        let counted = by_path.remove(&path).unwrap_or(0);
        *total = total.saturating_sub(bytes.min(counted));
    }
}

/// File that keeps the counted savings by path, next to the settings.
/// It has its own small file so settings saves never rewrite it.
fn counted_file() -> Option<std::path::PathBuf> {
    crate::settings::config_dir().map(|d| d.join("compressed_counted.json"))
}

/// Reads the counted savings. Demo runs never touch the file.
fn load_counted() -> std::collections::HashMap<String, u64> {
    if crate::scan::demo::enabled() {
        return Default::default();
    }
    let Some(file) = counted_file() else { return Default::default() };
    std::fs::read_to_string(file)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// Writes the counted savings. Demo runs never touch the file.
fn save_counted(by_path: &std::collections::HashMap<String, u64>) {
    if crate::scan::demo::enabled() {
        return;
    }
    let Some(file) = counted_file() else { return };
    if let Some(d) = file.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    if let Ok(s) = serde_json::to_string(by_path) {
        let _ = std::fs::write(file, s);
    }
}

/// Splits the old counted-savings key out of settings JSON. Returns the
/// settings without that key, and its entries sorted by path.
fn take_old_counted(settings: &str) -> Option<(serde_json::Value, Vec<(String, u64)>)> {
    let mut value: serde_json::Value = serde_json::from_str(settings).ok()?;
    let old = value.as_object_mut()?.remove("compressed_counted")?;
    let mut entries: Vec<(String, u64)> = old
        .as_object()
        .map(|m| {
            m.iter()
                .filter_map(|(path, bytes)| bytes.as_u64().filter(|n| *n > 0).map(|n| (path.clone(), n)))
                .collect()
        })
        .unwrap_or_default();
    entries.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    Some((value, entries))
}

/// Moves old counted-savings entries from settings.json into the map file,
/// once, and drops the old key from settings.json. After that the key is
/// gone, so this runs no more. Demo runs never touch the files.
pub fn migrate_counted(old_settings: &str, settings_path: Option<&Path>) {
    if crate::scan::demo::enabled() {
        return;
    }
    let Some((value, entries)) = take_old_counted(old_settings) else { return };
    let mut counted = load_counted();
    for (path, bytes) in entries {
        let slot = counted.entry(path).or_insert(0);
        *slot = slot.saturating_add(bytes);
    }
    save_counted(&counted);
    if let Some(p) = settings_path {
        if let Ok(s) = serde_json::to_string_pretty(&value) {
            let _ = std::fs::write(p, s);
        }
    }
}

/// Applies one finished compress or stop job to the counted-savings map
/// and the saved-so-far total. It reads the map file only when the job has
/// entries to apply, and writes the file only when the map changed.
/// Returns the new total.
pub fn apply_job(total: u64, job: &CompressProgress) -> u64 {
    let uncompress = job.uncompress.load(Ordering::Relaxed);
    let has_entries = if uncompress {
        !job.given_back_paths.lock().unwrap().is_empty()
    } else {
        !job.saved_paths.lock().unwrap().is_empty()
    };
    if !has_entries {
        return total;
    }
    let start = total;
    let mut total = total;
    let mut counted = load_counted();
    let len_before = counted.len();
    if uncompress {
        count_given_back(&mut total, &mut counted, job);
    } else {
        count_saved(&mut total, &mut counted, job);
    }
    // Drop entries whose file is gone or no longer compressed, and take
    // their savings out of the total: that space is no longer saved.
    let pruned = prune_counted(&mut counted);
    total = total.saturating_sub(pruned);
    if total != start || pruned > 0 || counted.len() != len_before {
        save_counted(&counted);
    }
    total
}

/// Prunes the counted-savings file when the app starts, so files deleted
/// outside SquirrelDisk get cleaned up even when no compress job runs.
/// It reads the file only when it exists, and writes it only on change.
/// Returns the counted savings that no longer match a file, so the caller
/// can take them out of the saved-so-far total.
pub fn prune_counted_file() -> u64 {
    let Some(file) = counted_file() else { return 0 };
    if !file.exists() {
        return 0;
    }
    let mut counted = load_counted();
    let removed = prune_counted(&mut counted);
    if removed > 0 {
        save_counted(&counted);
    }
    removed
}

/// Clears the counted-savings file, so no file counts toward the total
/// any more. Demo runs never touch the file.
pub fn clear_counted_file() {
    save_counted(&std::collections::HashMap::new());
}

/// Drops recorded entries whose file is gone or is no longer compressed.
/// This keeps the map small when files are deleted outside SquirrelDisk.
/// Returns the saved bytes those entries counted.
fn prune_counted(by_path: &mut std::collections::HashMap<String, u64>) -> u64 {
    let mut removed = 0u64;
    by_path.retain(|path, bytes| {
        let keep = is_counted_file(Path::new(path));
        if !keep {
            removed = removed.saturating_add(*bytes);
        }
        keep
    });
    removed
}

/// True when the path is still a compressed file on disk.
fn is_counted_file(path: &Path) -> bool {
    #[cfg(windows)]
    {
        is_compressed(path)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        false
    }
}

/// Records a path that really changed, so the list can mark just that item.
#[cfg(windows)]
fn note_done(p: &CompressProgress, path: &Path) {
    p.done_paths.lock().unwrap().push(path.to_string_lossy().into_owned());
}

#[cfg(windows)]
fn unsqueeze(path: &Path, p: &CompressProgress) -> Result<(), SqueezeError> {
    let md = std::fs::symlink_metadata(path).map_err(|e| SqueezeError::Failed(e.to_string()))?;
    if md.file_type().is_symlink() {
        return Err(SqueezeError::Skipped(format!("{}: link, skipped", path.display())));
    }
    if md.is_dir() {
        if set_format_none(path).is_ok() {
            note_done(p, path);
        }
        unsqueeze_dir(path, p, 0)
    } else {
        unsqueeze_file(path, p)
    }
}

#[cfg(windows)]
fn unsqueeze_dir(dir: &Path, p: &CompressProgress, depth: usize) -> Result<(), SqueezeError> {
    if depth > 64 {
        return Ok(());
    }
    let rd = std::fs::read_dir(dir).map_err(|e| SqueezeError::Failed(format!("{}: {e}", dir.display())))?;
    let mut any_failed: Option<String> = None;
    for e in rd.flatten() {
        if p.cancel.load(Ordering::Relaxed) {
            break;
        }
        let child = e.path();
        let ft = e.file_type().ok();
        if ft.map(|t| t.is_symlink()).unwrap_or(false) {
            continue;
        }
        p.set_current(&child.to_string_lossy());
        let r = if ft.map(|t| t.is_dir()).unwrap_or(false) {
            if set_format_none(&child).is_ok() {
                note_done(p, &child);
            }
            unsqueeze_dir(&child, p, depth + 1)
        } else {
            unsqueeze_file(&child, p)
        };
        match r {
            Ok(()) => {}
            Err(SqueezeError::Skipped(_)) => {
                p.files_skipped.fetch_add(1, Ordering::Relaxed);
            }
            Err(SqueezeError::Failed(msg)) => {
                if any_failed.is_none() {
                    any_failed = Some(msg);
                }
            }
        }
    }
    match any_failed {
        Some(m) => Err(SqueezeError::Failed(m)),
        None => Ok(()),
    }
}

#[cfg(windows)]
fn unsqueeze_file(path: &Path, p: &CompressProgress) -> Result<(), SqueezeError> {
    if !is_compressed(path) {
        if let Ok(md) = std::fs::symlink_metadata(path) {
            p.pass_file(crate::scan::platform::info(&md, path).alloc);
        }
        return Err(SqueezeError::Skipped(format!("{}: not compressed", path.display())));
    }
    let md = std::fs::symlink_metadata(path).map_err(|e| SqueezeError::Failed(e.to_string()))?;
    let before = crate::scan::platform::info(&md, path).alloc;
    let owned = path.to_path_buf();
    run_ticking(p, before / 2, move || set_format_none(&owned))?;
    rewrite_in_place(path, p, before).map_err(|e| {
        p.finish_file(before);
        e
    })?;
    p.finish_file(before);
    let after_md = std::fs::symlink_metadata(path).map_err(|e| SqueezeError::Failed(e.to_string()))?;
    let after = crate::scan::platform::info(&after_md, path).alloc;
    if after > before {
        let back = after - before;
        p.given_back.fetch_add(back, Ordering::Relaxed);
        p.given_back_paths.lock().unwrap().push((path.to_string_lossy().into_owned(), back));
    }
    p.files_done.fetch_add(1, Ordering::Relaxed);
    note_done(p, path);
    Ok(())
}

/// Reads the whole file and writes the same bytes back. On a compressed
/// file NTFS stores the new write compressed; on a plain file it stores
/// it plain. The length does not change and no copy is left behind.
/// Each finished chunk is added to the one count (`add_chunk`), so the
/// ring moves inside one huge file, and bytes add up across the files
/// of a folder because the count only goes up. The caller marks the
/// file's end with `finish_file`, which adds the last part.
#[cfg(windows)]
fn rewrite_in_place(path: &Path, p: &CompressProgress, cap: u64) -> Result<(), SqueezeError> {
    use std::io::{Read, Seek, SeekFrom, Write};
    let mut f = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .map_err(|e| {
            if e.raw_os_error() == Some(32) || e.raw_os_error() == Some(33) {
                SqueezeError::Skipped(format!("{}: in use by another program, skipped", path.display()))
            } else {
                SqueezeError::Failed(format!("{}: {e}", path.display()))
            }
        })?;
    let mut buf = vec![0u8; 1 << 20];
    f.seek(SeekFrom::Start(0)).map_err(|e| SqueezeError::Failed(e.to_string()))?;
    loop {
        if p.cancel.load(Ordering::Relaxed) {
            return Err(SqueezeError::Skipped("stopped".into()));
        }
        let n = f.read(&mut buf).map_err(|e| SqueezeError::Failed(format!("{}: {e}", path.display())))?;
        if n == 0 {
            break;
        }
        if f.seek(SeekFrom::Current(-(n as i64))).is_err() {
            break;
        }
        f.write_all(&buf[..n]).map_err(|e| SqueezeError::Failed(format!("{}: {e}", path.display())))?;
        if f.seek(SeekFrom::Current(0)).is_err() {
            break;
        }
        p.add_chunk(n as u64, cap);
        // After writing n bytes the cursor sits at the next unread byte.
    }
    f.flush().map_err(|e| SqueezeError::Failed(e.to_string()))?;
    Ok(())
}

/// True when the file already carries the NTFS compressed attribute.
#[cfg(windows)]
fn is_compressed(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    std::fs::symlink_metadata(path)
        .map(|md| md.file_attributes() & 0x800 != 0) // FILE_ATTRIBUTE_COMPRESSED
        .unwrap_or(false)
}

/// `FSCTL_SET_COMPRESSION` with a u16 format (1 = default, 3/4/5 = XPRESS
/// variants, 0 = none). Returns Err with the Windows error text.
#[cfg(windows)]
fn ioctl_set_compression(path: &Path, format: u16) -> Result<(), SqueezeError> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::Ioctl::FSCTL_SET_COMPRESSION;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            std::ptr::null_mut(),
        )
    };
    if handle == windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE {
        let e = std::io::Error::last_os_error();
        // 32/33 = sharing violation / lock violation: the file is in use.
        return Err(match e.raw_os_error() {
            Some(32) | Some(33) => SqueezeError::Skipped(format!("{}: in use by another program, skipped", path.display())),
            _ => SqueezeError::Failed(format!("{}: {e}", path.display())),
        });
    }
    let fmt = format;
    let mut returned: u32 = 0;
    let ok = unsafe {
        windows_sys::Win32::System::IO::DeviceIoControl(
            handle,
            FSCTL_SET_COMPRESSION,
            &fmt as *const u16 as *const std::ffi::c_void,
            std::mem::size_of::<u16>() as u32,
            std::ptr::null_mut(),
            0,
            &mut returned,
            std::ptr::null_mut(),
        )
    };
    let err = if ok == 0 { Some(std::io::Error::last_os_error()) } else { None };
    unsafe {
        windows_sys::Win32::Foundation::CloseHandle(handle);
    }
    match err {
        None => Ok(()),
        Some(e) => Err(match e.raw_os_error() {
            // 17 = not same device, 50 = not supported here (FAT/exFAT),
            // 1 = wrong function: the drive cannot do this.
            Some(17) | Some(50) | Some(1) => SqueezeError::Failed(format!(
                "{}: this drive does not support NTFS compression (needs NTFS or ReFS)",
                path.display()
            )),
            Some(32) | Some(33) => SqueezeError::Skipped(format!("{}: in use by another program, skipped", path.display())),
            _ => SqueezeError::Failed(format!("{}: {e}", path.display())),
        }),
    }
}

/// Runs one blocking Windows call (`FSCTL_SET_COMPRESSION`) on a helper
/// thread while ticking the progress count, so the ring keeps moving
/// during a step that otherwise reports nothing for a minute or more.
/// Ticks add up to at most `cap` for this file (see `add_tick`); the
/// later rewrite pass adds the rest. The helper thread's result is
/// returned unchanged, so error handling is the same as calling it
/// directly.
#[cfg(windows)]
fn run_ticking<F>(p: &CompressProgress, cap: u64, f: F) -> Result<(), SqueezeError>
where
    F: FnOnce() -> Result<(), SqueezeError> + Send + 'static,
{
    p.begin_file();
    let handle = std::thread::spawn(move || f());
    // Tick from this thread while the helper thread runs the call.
    loop {
        if handle.is_finished() {
            break;
        }
        p.add_tick(cap);
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    handle.join().unwrap_or_else(|_| Err(SqueezeError::Skipped("stopped".into())))
}

#[cfg(windows)]
fn set_format(path: &Path, level: Level) -> Result<(), SqueezeError> {
    ioctl_set_compression(path, level.format())
}

#[cfg(windows)]
fn set_format_none(path: &Path) -> Result<(), SqueezeError> {
    ioctl_set_compression(path, 0)
}

/// Appends one line per squeezed item to `compressed.log` next to the
/// settings, so the user can look up later what was squeezed.
fn log_compressed(level: Level, path: &str, size: u64) {
    use std::io::Write as _;
    let Some(dir) = crate::settings::config_dir() else { return };
    let _ = std::fs::create_dir_all(&dir);
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("compressed.log")) {
        let _ = writeln!(f, "{secs} {} {size} {path}", level.label());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_have_stable_labels_and_formats() {
        assert_eq!(Level::Over1Mb.index(), 0);
        assert_eq!(Level::Over64Kb.index(), 1);
        assert_eq!(Level::Over4Kb.index(), 2);
        assert_eq!(Level::from_index(99), Level::Over64Kb);
        // NTFS takes only LZNT1 for ordinary files.
        assert_eq!(Level::Over1Mb.format(), 1);
        assert_eq!(Level::Over64Kb.format(), 1);
        assert_eq!(Level::Over4Kb.format(), 1);
        assert_eq!(Level::Over1Mb.min_size(), 1 << 20);
        assert_eq!(Level::Over64Kb.min_size(), 64 << 10);
        assert_eq!(Level::Over4Kb.min_size(), 4 << 10);
        for l in Level::ALL {
            assert!(!l.label().is_empty());
            assert!(!l.hint().is_empty());
        }
    }

    /// Real disk test: each level must be accepted by NTFS on a plain
    /// file, must save space, must keep the bytes, and must undo cleanly.
    #[cfg(windows)]
    #[test]
    fn squeezes_and_restores_a_temp_folder() {
        let dir = std::env::temp_dir().join(format!("sqd_compress_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // 2 MB, so every level takes it.
        let data = b"the quick brown fox jumps over the lazy dog. ".repeat(45000);
        let p = CompressProgress::default();
        for level in Level::ALL {
            let file = dir.join(format!("{}.txt", level.label()));
            std::fs::write(&file, &data).unwrap();
            let before = crate::scan::platform::info(&std::fs::symlink_metadata(&file).unwrap(), &file).alloc;
            let saved_was = p.saved.load(Ordering::Relaxed);
            squeeze(&file, level, &p).expect("squeeze");
            let after = crate::scan::platform::info(&std::fs::symlink_metadata(&file).unwrap(), &file).alloc;
            assert!(is_compressed(&file), "{}: no compressed attribute", level.label());
            assert!(after < before, "{}: no saving ({} -> {})", level.label(), before, after);
            let saved = p.saved.load(Ordering::Relaxed) - saved_was;
            assert_eq!(std::fs::read(&file).unwrap(), data, "{}: content changed", level.label());
            let back_was = p.given_back.load(Ordering::Relaxed);
            unsqueeze(&file, &p).expect("unsqueeze");
            let back = p.given_back.load(Ordering::Relaxed) - back_was;
            assert!(back > 0, "{}: space given back not counted", level.label());
            assert!(back >= saved, "{}: gave back {back}, saved {saved}", level.label());
            assert!(!is_compressed(&file), "{}: still compressed", level.label());
            assert_eq!(std::fs::read(&file).unwrap(), data, "{}: content changed after undo", level.label());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A folder job reports only the paths that really changed: a file that
    /// is too small is skipped and keeps no mark.
    #[cfg(windows)]
    #[test]
    fn folder_job_reports_only_changed_paths() {
        let dir = std::env::temp_dir().join(format!("sqd_compress_paths_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let big = dir.join("sub").join("big.txt");
        let tiny = dir.join("sub").join("tiny.txt");
        std::fs::write(&big, b"the quick brown fox jumps over the lazy dog. ".repeat(45000)).unwrap();
        std::fs::write(&tiny, b"hello").unwrap();
        let big_alloc = crate::scan::platform::info(&std::fs::symlink_metadata(&big).unwrap(), &big).alloc;
        let tiny_alloc = crate::scan::platform::info(&std::fs::symlink_metadata(&tiny).unwrap(), &tiny).alloc;
        let p = CompressProgress::default();
        squeeze(&dir, Level::Over64Kb, &p).expect("squeeze folder");
        // The rewritten bytes of `big` plus the passed bytes of `tiny`
        // add up inside the folder in the one count: it never went
        // back, and no byte was counted twice at a file's end.
        assert_eq!(p.done_so_far(), big_alloc + tiny_alloc, "bytes did not add up across the folder");
        let done = p.done_paths.lock().unwrap().clone();
        assert!(done.iter().any(|d| d.ends_with("big.txt")), "big file not reported: {done:?}");
        assert!(done.iter().any(|d| d.ends_with("sub")), "folder not reported: {done:?}");
        assert!(!done.iter().any(|d| d.ends_with("tiny.txt")), "tiny file reported: {done:?}");
        assert!(is_compressed(&big));
        assert!(!is_compressed(&tiny));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Entries for files that are gone or no longer compressed are dropped;
    /// an entry for a compressed file stays.
    #[cfg(windows)]
    #[test]
    fn prune_drops_missing_and_plain_files() {
        use std::collections::HashMap;
        let dir = std::env::temp_dir().join(format!("sqd_prune_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let kept = dir.join("kept.txt");
        let plain = dir.join("plain.txt");
        let gone = dir.join("gone.txt");
        std::fs::write(&kept, b"the quick brown fox jumps over the lazy dog. ".repeat(45000)).unwrap();
        std::fs::write(&plain, b"hello").unwrap();
        let p = CompressProgress::default();
        squeeze(&kept, Level::Over64Kb, &p).expect("squeeze");
        let mut map: HashMap<String, u64> = HashMap::new();
        map.insert(kept.to_string_lossy().into_owned(), 100);
        map.insert(plain.to_string_lossy().into_owned(), 50);
        map.insert(gone.to_string_lossy().into_owned(), 25);
        let mut total = 1000u64;
        let removed = prune_counted(&mut map);
        // plain (50) and gone (25): the kept file is not counted.
        assert_eq!(removed, 75);
        assert_eq!(map.len(), 1);
        assert!(map.contains_key(&kept.to_string_lossy().into_owned()));
        // The space they saved is no longer on disk, so it leaves the total.
        total = total.saturating_sub(removed);
        assert_eq!(total, 925);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The old counted-savings key leaves settings JSON with its entries.
    #[test]
    fn old_counted_key_leaves_settings_json() {
        let old = r#"{"theme":"Snow","compressed_saved":700,"compressed_counted":{"C:\\a.txt":120,"C:\\b.txt":80,"C:\\zero.txt":0}}"#;
        let (value, entries) = take_old_counted(old).unwrap();
        assert!(value.get("compressed_counted").is_none());
        assert_eq!(value["theme"], "Snow");
        assert_eq!(value["compressed_saved"], 700);
        assert_eq!(entries, vec![("C:\\a.txt".to_string(), 120), ("C:\\b.txt".to_string(), 80)]);
        assert!(take_old_counted(r#"{"theme":"Snow"}"#).is_none());
    }

    /// Stopping files that were compressed before the total existed must
    /// not take out savings that this total added for other files.
    #[test]
    fn uncount_takes_only_savings_it_counted() {
        use std::collections::HashMap;
        let mut total = 0u64;
        let mut by_path: HashMap<String, u64> = HashMap::new();

        // One file compressed now: its saving goes into the total.
        let squeeze = CompressProgress::default();
        squeeze.saved_paths.lock().unwrap().push(("C:\\new.txt".into(), 1000));
        squeeze.saved_paths.lock().unwrap().push(("C:\\same.txt".into(), 500));
        count_saved(&mut total, &mut by_path, &squeeze);
        assert_eq!(total, 1500);

        // A file compressed before the total existed: nothing was counted.
        let old_stop = CompressProgress::default();
        old_stop.given_back_paths.lock().unwrap().push(("C:\\old.txt".into(), 700));
        count_given_back(&mut total, &mut by_path, &old_stop);
        assert_eq!(total, 1500, "an old file took savings it never added");

        // A counted file gives back more than counted: take only what was counted.
        let stop = CompressProgress::default();
        stop.given_back_paths.lock().unwrap().push(("C:\\new.txt".into(), 1200));
        count_given_back(&mut total, &mut by_path, &stop);
        assert_eq!(total, 500);
        assert!(!by_path.contains_key("C:\\new.txt"));

        // A counted file gives back less than counted: take only that much.
        let stop2 = CompressProgress::default();
        stop2.given_back_paths.lock().unwrap().push(("C:\\same.txt".into(), 300));
        count_given_back(&mut total, &mut by_path, &stop2);
        assert_eq!(total, 200);
    }

    #[test]
    fn progress_fraction_is_clamped() {
        let p = CompressProgress::default();
        assert_eq!(p.fraction(), 0.0);
        p.total_bytes.store(200, Ordering::Relaxed);
        p.add_done(50);
        assert_eq!(p.fraction(), 0.25);
        p.add_done(949);
        assert_eq!(p.fraction(), 1.0);
    }

    /// One count only goes up: chunks add to it as they finish, a
    /// file's end adds only what its chunks missed, a passed file
    /// adds once, and the item's end adds only what is left. So for
    /// a folder of big files (like C:\Movies) the ring moves file
    /// by file, never drops, and never counts a byte twice -- not
    /// even for the brief moment while a file or item ends.
    #[test]
    fn one_count_adds_up_across_files_without_double_counting() {
        let p = CompressProgress::default();
        p.total_bytes.store(200, Ordering::Relaxed);
        p.begin_item();
        let mut seen: Vec<u64> = Vec::new();
        let mut snap = |p: &CompressProgress, seen: &mut Vec<u64>| {
            seen.push(p.done_so_far());
        };

        // First file (100 bytes): mid-rewrite, then its end.
        p.begin_file();
        p.add_chunk(50, 100);
        snap(&p, &mut seen);
        assert_eq!(p.done_so_far(), 50);
        assert_eq!(p.fraction(), 0.25);
        p.finish_file(100);
        snap(&p, &mut seen);
        assert_eq!(p.done_so_far(), 100, "file end lost or double-counted bytes");

        // Second file (90 bytes): chunks add on top of the first file.
        p.begin_file();
        p.add_chunk(30, 90);
        snap(&p, &mut seen);
        assert_eq!(p.done_so_far(), 130, "second file dropped the count back");
        p.add_chunk(60, 90);
        snap(&p, &mut seen);
        assert_eq!(p.done_so_far(), 190);
        p.finish_file(90);
        snap(&p, &mut seen);
        assert_eq!(p.done_so_far(), 190, "file end counted its chunks again");

        // A passed file (10 bytes) and the item's end: each adds once.
        p.pass_file(10);
        snap(&p, &mut seen);
        assert_eq!(p.done_so_far(), 200);
        p.finish_item(200);
        snap(&p, &mut seen);
        assert_eq!(p.done_so_far(), 200, "item end counted its files again");
        assert_eq!(p.fraction(), 1.0);

        // The count never dropped at any step.
        for w in seen.windows(2) {
            assert!(w[1] >= w[0], "count dropped: {seen:?}");
        }
    }

    /// Caps hold at the boundaries: a chunk cannot pass its file's
    /// size on disk, and ending a file or item that already added
    /// everything adds 0. There is no item cap: an item's size is
    /// logical bytes, files cap at space on disk.
    #[test]
    fn caps_stop_file_double_counting() {
        // Passed files fill the item exactly; its end adds nothing.
        let p = CompressProgress::default();
        p.total_bytes.store(100, Ordering::Relaxed);
        p.begin_item();
        p.pass_file(60);
        assert_eq!(p.done_so_far(), 60);
        p.pass_file(40);
        assert_eq!(p.done_so_far(), 100);
        p.finish_item(100);
        assert_eq!(p.done_so_far(), 100);
        assert_eq!(p.fraction(), 1.0);

        // A chunk past the file's size on disk stops at that size.
        // The item is bigger (logical bytes), so it must not stop it.
        let r = CompressProgress::default();
        r.total_bytes.store(10000, Ordering::Relaxed);
        r.begin_item();
        r.begin_file();
        r.add_chunk(120, 100);
        assert_eq!(r.done_so_far(), 100);
        r.finish_file(100);
        assert_eq!(r.done_so_far(), 100, "file end counted its chunk again");
    }
}
