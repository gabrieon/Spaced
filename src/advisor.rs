//! Built-in, offline advice: what a folder or file is, and whether it can go.
//!
//! This runs with no network, no key and no model download. It knows the
//! common caches and system locations by name, and it asks [`crate::safety`]
//! about everything else, so it never suggests deleting a protected path.

use crate::safety::Rules;
use crate::tree::{Kind, Tree};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Class {
    /// Nothing breaks: the data comes back by itself.
    Safe,
    /// Your data or an installed app: decide before you delete.
    Check,
    /// Windows or the app itself.
    Keep,
}

pub struct Finding {
    pub node: u32,
    /// The path without the scanned root, for the line in the window.
    pub rel: String,
    pub size: u64,
    pub class: Class,
    /// One short sentence: what this is and what happens if it goes.
    pub what: &'static str,
}

struct Rule {
    /// Lower-case part of the path, with `/` separators.
    pat: &'static str,
    class: Class,
    what: &'static str,
    /// A catch-all for a whole folder of apps. It is only used for a folder
    /// that holds nothing better known, so "AppData" never hides "npm-cache".
    generic: bool,
}

const fn r(pat: &'static str, class: Class, what: &'static str) -> Rule {
    Rule { pat, class, what, generic: false }
}

const fn g(pat: &'static str, class: Class, what: &'static str) -> Rule {
    Rule { pat, class, what, generic: true }
}

/// Most specific first: the first match wins.
const RULES: &[Rule] = &[
    // ---- caches and temporary files: they rebuild themselves
    r("/$recycle.bin", Class::Safe, "The Recycle Bin: files you already deleted. Emptying it frees the space."),
    r("/.trash/", Class::Safe, "The Trash: files you already deleted. Emptying it frees the space."),
    r("/.local/share/trash", Class::Safe, "The Trash: files you already deleted. Emptying it frees the space."),
    r("appdata/local/temp", Class::Safe, "Temporary files of running programs. Files in use are skipped."),
    r("/windows/temp", Class::Safe, "Temporary files of Windows and installers."),
    r(":/tmp/", Class::Safe, "Temporary files of Windows and programs. Files in use are skipped."),
    r("/private/tmp", Class::Safe, "Temporary files of macOS and programs. Files in use are skipped."),
    r("/var/tmp", Class::Safe, "Temporary files of programs. Files in use are skipped."),
    r("/var/folders", Class::Safe, "Per-app temporary folders of macOS."),
    r("npm-cache", Class::Safe, "The npm download cache. npm downloads the packages again when needed."),
    r("/.npm/_cacache", Class::Safe, "The npm download cache. npm downloads the packages again when needed."),
    r("/pip/cache", Class::Safe, "The pip download cache. pip downloads the packages again when needed."),
    r("/yarn/cache", Class::Safe, "The Yarn download cache. Yarn downloads the packages again when needed."),
    r(".pnpm-store", Class::Safe, "The pnpm package store. pnpm fills it again when needed."),
    r("/.gradle/caches", Class::Safe, "The Gradle build cache. Android builds recreate it."),
    r("/.cargo/registry", Class::Safe, "The crates.io download cache for Rust builds."),
    r("/.m2/repository", Class::Safe, "The Maven download cache for Java builds."),
    r("/.nuget/packages", Class::Safe, "The NuGet download cache for .NET builds."),
    r("appdata/local/nvidia", Class::Safe, "NVIDIA shader cache. Games and apps rebuild it on the next start."),
    r("/dxcache", Class::Safe, "GPU shader cache. Apps rebuild it on the next start."),
    r("/glcache", Class::Safe, "GPU shader cache. Apps rebuild it on the next start."),
    r("windows/softwaredistribution/download", Class::Safe, "Windows Update leftovers after an update is installed."),
    r("deliveryoptimization", Class::Safe, "The Windows Update download cache."),
    r("/windows/logs", Class::Safe, "Windows log files. Windows writes new ones as needed."),
    r("windows/livekernelreports", Class::Safe, "Reports of crashed drivers."),
    r("programdata/microsoft/windows/wer", Class::Safe, "Crash reports kept by Windows Error Reporting."),
    r("appdata/local/crashdumps", Class::Safe, "Crash dumps of programs that stopped working."),
    r("/user data/default/cache", Class::Safe, "Browser cache. Pages load again from the network."),
    r("/user data/default/code cache", Class::Safe, "Browser script cache. Pages build it again."),
    r("/user data/default/gpucache", Class::Safe, "Browser graphics cache. Rebuilt when needed."),
    r("/cache2", Class::Safe, "Browser cache. Pages load again from the network."),
    r("inetcache", Class::Safe, "Browser cache. Pages load again from the network."),
    r("/node_modules", Class::Safe, "Installed JavaScript packages of a project. `npm install` puts them back."),
    r("/target/debug", Class::Safe, "Rust build output. `cargo build` makes it again."),
    r("/target/release", Class::Safe, "Rust build output. `cargo build --release` makes it again."),
    r("/.cache/", Class::Safe, "App caches on Linux and macOS. Apps rebuild them when needed."),
    r("/library/caches", Class::Safe, "App caches on macOS. Apps rebuild them when needed."),
    // ---- system locations: never delete
    r("pagefile.sys", Class::Keep, "Windows virtual memory. Windows needs it."),
    r("hiberfil.sys", Class::Keep, "The hibernation file. Only Windows settings can turn it off."),
    r("swapfile.sys", Class::Keep, "Windows system file. Windows needs it."),
    r("system volume information", Class::Keep, "Windows restore points and indexing data."),
    r("/recovery/", Class::Keep, "Windows recovery data. Windows needs it to repair itself."),
    r("$windows.~", Class::Keep, "Leftover of a Windows upgrade. Windows removes it by itself."),
    r("programdata/microsoft", Class::Keep, "System data that Windows and its services use."),
    r("c:/windows", Class::Keep, "Windows itself."),
    r("/windows/", Class::Keep, "Windows itself."),
    r("/system/", Class::Keep, "macOS itself."),
    r("/usr/", Class::Keep, "System programs and libraries."),
    r("/library/apple", Class::Keep, "System libraries on macOS."),
    // ---- your data and installed apps: decide first
    r("/downloads", Class::Check, "Files you downloaded. Keep the installers you still need."),
    r("/movies", Class::Check, "Your own video files."),
    r("/videos", Class::Check, "Your own video files."),
    r("/pictures", Class::Check, "Your own photos and images."),
    r("/music", Class::Check, "Your own music."),
    r("/documents", Class::Check, "Your own documents."),
    r("/desktop", Class::Check, "Files on your desktop."),
    r("/onedrive", Class::Check, "A cloud sync folder. Deleting here deletes it in the cloud too."),
    r("/dropbox", Class::Check, "A cloud sync folder. Deleting here deletes it in the cloud too."),
    r("google drive", Class::Check, "A cloud sync folder. Deleting here deletes it in the cloud too."),
    r("/.android", Class::Check, "Android emulator data and phone images for app development."),
    r("appdata/local/android", Class::Check, "The Android SDK: development tools and phone images."),
    r(".lmstudio", Class::Check, "AI models downloaded by LM Studio. Download them again if you need them."),
    r("comfyui", Class::Check, "AI models and outputs of ComfyUI. Models can be downloaded again."),
    r("windows subsystem for android", Class::Check, "Data of Android apps on Windows. Deleting it removes those apps' data."),
    r(".vhdx", Class::Check, "A virtual disk: an app or a Linux environment keeps its files inside."),
    r("docker", Class::Check, "Docker images and containers. Docker downloads and rebuilds them."),
    r("virtualbox", Class::Check, "Virtual machine disks. The guest system and its files live inside."),
    r("/vortex", Class::Check, "Mod manager data for games. The mods can be downloaded again."),
    r("steamapps", Class::Check, "Game files. Steam downloads them again."),
    r("/epic games", Class::Check, "Game files. Epic downloads them again."),
    r("/roblox", Class::Check, "Roblox game files. Roblox downloads them again."),
    r("appdata/local/programs", Class::Check, "Apps installed for this user only. Uninstall the ones you do not use."),
    r("appdata/local/packages", Class::Check, "Data of Microsoft Store apps. Deleting it removes their data."),
    r("/.rustup", Class::Check, "The Rust toolchain. Rust builds need it."),
    r("/.gradle", Class::Check, "Gradle files for Android and Java builds."),
    g("appdata/roaming", Class::Check, "Settings and data of your apps."),
    g("appdata/locallow", Class::Check, "Settings and caches of your apps."),
    g("appdata/local", Class::Check, "Data of your apps. Uninstalling an app removes its data."),
    g("/library/application support", Class::Check, "Settings and data of your apps."),
    g("/library/containers", Class::Check, "Data of sandboxed apps."),
    g("/program files", Class::Check, "Installed programs. Uninstall the ones you do not use."),
    g("/applications/", Class::Check, "Installed apps. Drag one to the Trash to uninstall it."),
    g("/programdata", Class::Check, "Shared data of your programs. Uninstall an app to remove its part."),
    g("/opt/", Class::Check, "Programs installed outside the package manager."),
    r("/.claude", Class::Check, "Data of the Claude app, including a virtual machine disk."),
    r("claude-3p", Class::Check, "A virtual machine disk of the Claude app."),
];

/// Everything worth telling the user about, biggest first.
///
/// Only nodes over 0.5% of the scan (and at least 5 MB) are looked at, so this
/// stays fast on a disk with millions of files.
pub fn advice(tree: &Tree, rules: &Rules) -> Vec<Finding> {
    let total = tree.get(tree.root).size.max(1);
    let floor = (total / 200).max(5 * 1024 * 1024);
    let mut cands: Vec<(u64, u32)> = tree
        .nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.size >= floor && matches!(n.kind, Kind::Dir | Kind::File) && !n.denied())
        .map(|(i, n)| (n.size, i as u32))
        .collect();
    cands.sort_unstable_by(|a, b| b.0.cmp(&a.0));
    cands.truncate(800);
    let mut out: Vec<Finding> = Vec::new();
    // named places first (caches, games, your folders), then the catch-alls
    for generic in [false, true] {
        for &(size, id) in &cands {
            if id == tree.root || !tree.is_alive(id) {
                continue;
            }
            // one line per place: skip a node already covered, and its children
            if out.iter().any(|f| f.node == id || tree.is_ancestor(f.node, id)) {
                continue;
            }
            let path = tree.path(id);
            let Some((class, what)) = classify(&path, rules, generic) else { continue };
            let rel = path.strip_prefix(&tree.root_path).unwrap_or(&path).trim_start_matches(['/', '\\']).to_string();
            out.push(Finding { node: id, rel, size, class, what });
        }
    }
    out.sort_unstable_by(|a, b| b.size.cmp(&a.size));
    out
}

fn classify(path: &str, rules: &Rules, generic: bool) -> Option<(Class, &'static str)> {
    let p = path.replace('\\', "/").to_ascii_lowercase();
    let rule = RULES.iter().find(|r| r.generic == generic && p.contains(r.pat))?;
    // The app's own safety rules win: never suggest a protected path.
    if rule.class != Class::Keep && rules.check(path).is_forbidden() {
        return Some((Class::Keep, "A protected system location."));
    }
    Some((rule.class, rule.what))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::Source;

    #[test]
    fn knows_caches_and_keeps_the_system() {
        let rules = Rules::for_os(crate::safety::Os::Windows, Some("C:\\Users\\me"));
        let mb = 1024 * 1024;
        let mut t = Tree::new("C:\\", "C:", Source::Local);
        let users = t.add_child_sized(0, "Users", Kind::Dir, 0, 0);
        let me = t.add_child_sized(users, "me", Kind::Dir, 0, 0);
        let appdata = t.add_child_sized(me, "AppData", Kind::Dir, 0, 0);
        let local = t.add_child_sized(appdata, "Local", Kind::Dir, 0, 0);
        let npm = t.add_child_sized(local, "npm-cache", Kind::Dir, 900 * mb, 1);
        let win = t.add_child_sized(0, "Windows", Kind::Dir, 5000 * mb, 1);
        let found = advice(&t, &rules);        let by_path = |p: &str| found.iter().find(|f| f.rel.contains(p)).map(|f| f.class);
        assert_eq!(by_path("npm-cache"), Some(Class::Safe));
        assert_eq!(by_path("Windows"), Some(Class::Keep));
        // the safe cache is listed, not its parent
        assert!(found.iter().any(|f| f.node == npm));
        assert!(found.iter().all(|f| f.node != win || f.class == Class::Keep));
    }
}
