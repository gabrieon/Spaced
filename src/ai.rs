//! Export a scan for any AI chat, and read that chat's answer back.
//!
//! Nothing leaves the computer. The user saves one Markdown file, sends it
//! to the AI chat they like, then imports the answer here. The app selects
//! the paths the answer names, following its own safety rules.

use crate::safety::{Rules, Verdict};
use crate::tree::{fmt_size, Kind, Tree};

/// Short mark used in the export file (and read back on import).
fn verdict_mark(v: &Verdict) -> &'static str {
    match v {
        Verdict::Ok => "ok",
        Verdict::Caution(_) => "check",
        Verdict::Forbidden(_) => "keep",
        Verdict::AskFirst(_) => "ask-user",
    }
}

/// One row of the export file: a folder or a file and its size on disk.
pub struct ExportRow {
    pub path: String,
    pub kind: &'static str,
}

fn md_escape(s: &str) -> String {
    // A pipe would break the table. A newline cannot occur in our table rows
    // because we only write names we built; still, flatten it to be safe.
    s.replace('|', "/").replace('\n', " ").replace('\r', " ")
}

/// The full scan as one Markdown file the user can attach to any AI chat.
///
/// Every folder and every file in the tree gets a row (no size cut-off, no
/// depth cut-off), largest first inside each folder, with the size in bytes
/// and in a short form, plus this app's safety mark. The instructions at the
/// top tell the AI exactly how to answer so Import can read it back.
pub fn export_markdown(tree: &Tree, free: u64) -> (String, usize, usize) {
    let root = tree.get(tree.root);
    let rules = Rules::current();
    let mut out = String::new();
    out.push_str("# SquirrelDisk scan\n\n");
    out.push_str("You are helping me free disk space. Use only the paths in the table below.\n\n");
    out.push_str(&format!("- Scan root: `{}`\n", tree.root_path));
    out.push_str(&format!("- Total size: {} bytes ({}) in {} files\n", root.size, fmt_size(root.size), root.files));
    if free > 0 {
        out.push_str(&format!("- Free space on this disk: {} bytes ({})\n", free, fmt_size(free)));
    }
    out.push_str("\n## How to answer\n\n");
    out.push_str("1. Never suggest deleting a row marked `keep`.\n");
    out.push_str("2. Never suggest deleting a row marked `ask-user` unless I first say I do not need it. Personal files (movies, pictures, documents) are mine to decide.\n");
    out.push_str("3. For `ok` and `check` rows you may suggest deletion. Say in one short sentence why.\n");
    out.push_str("4. Answer with one line per path, in this exact form:\n\n");
    out.push_str("```\nDELETE: <exact path from the table>  <your short reason>\n```\n\n");
    out.push_str("Copy each path exactly as written. Do not shorten it. No table and no extra text in your answer.\n");
    out.push_str("\n## Every folder and file (largest first)\n\n");
    out.push_str("| Path | Type | Size (bytes) | Size | Safety |\n");
    out.push_str("|---|---|---:|---|---|\n");

    let mut files = 0usize;
    let mut folders = 0usize;
    // iterative walk, biggest first; root itself is not a row
    fn walk(tree: &Tree, id: u32, rules: &Rules, out: &mut String, files: &mut usize, folders: &mut usize) {
        for child in tree.sorted_children(id) {
            let n = tree.get(child);
            if matches!(n.kind, Kind::Hidden | Kind::Mount) {
                continue;
            }
            let path = tree.path(child);
            let (kind, mark) = match n.kind {
                Kind::Dir => ("folder", verdict_mark(&rules.check(&path))),
                Kind::File => ("file", verdict_mark(&rules.check(&path))),
                Kind::SmallFiles => ("small files inside", verdict_mark(&rules.check(&path))),
                _ => ("item", verdict_mark(&rules.check(&path))),
            };
            if n.kind == Kind::File {
                *files += 1;
            } else if n.kind == Kind::Dir {
                *folders += 1;
            }
            out.push_str(&format!("| `{}` | {} | {} | {} | {} |\n", md_escape(&path), kind, n.size, fmt_size(n.size), mark));
            if n.kind == Kind::Dir {
                walk(tree, child, rules, out, files, folders);
            }
        }
    }
    walk(tree, tree.root, &rules, &mut out, &mut files, &mut folders);
    (out, folders, files)
}

/// Backwards-compatible name used until the UI switch is complete.
pub fn export_block(tree: &Tree, free: u64) -> String {
    export_markdown(tree, free).0
}

/// Reads the answer of any chatbot: every line that holds a path.
pub fn parse_paths(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in text.lines() {
        let mut l = raw.trim();
        loop {
            let before = l;
            l = l.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '-' | '*' | '•' | '·' | '`' | '"' | '\''));
            let digits = l.len() - l.trim_start_matches(|c: char| c.is_ascii_digit()).len();
            if (1..=2).contains(&digits) {
                let rest = &l[digits..];
                if let Some(r) = rest.strip_prefix('.').or_else(|| rest.strip_prefix(')')) {
                    l = r.trim_start();
                }
            }
            if l == before {
                break;
            }
        }
        for pre in ["DELETE:", "delete:", "Delete:", "DELETE ", "delete "] {
            if let Some(r) = l.strip_prefix(pre) {
                l = r.trim_start();
                break;
            }
        }
        if let Some(i) = l.find("  ").or_else(|| l.find(" | ")).or_else(|| l.find(" — ")) {
            l = l[..i].trim_end();
        }
        // a size or a reason in brackets at the end: " (49 GB)", " (old files)".
        // A name such as "Program Files (x86)" has no space inside, so it stays.
        if let Some(i) = l.rfind(" (") {
            let tail = &l[i..];
            if tail.ends_with(')') && tail.contains(' ') && !tail.contains('\\') && !tail.contains('/') {
                l = l[..i].trim_end();
            }
        }
        l = l.trim_matches(|c: char| matches!(c, '`' | '"' | '\'' | ',' | ';' | '.' | ')' | ']'));
        if l.len() < 3 || !(l.contains('\\') || l.contains('/')) {
            continue;
        }
        if !out.iter().any(|x| x.eq_ignore_ascii_case(l)) {
            out.push(l.to_string());
        }
    }
    out
}

/// Finds the node for a path, ignoring upper/lower case and `/` vs `\`.
pub fn resolve(tree: &Tree, path: &str) -> Option<u32> {
    let root = tree.root_path.replace('/', "\\");
    let root = root.trim_end_matches('\\').to_lowercase();
    let p = path.trim().trim_end_matches(['\\', '/']).replace('/', "\\").to_lowercase();
    let rest = if root.is_empty() { p.as_str() } else { p.strip_prefix(&root)? };
    let mut cur = tree.root;
    for seg in rest.split('\\').filter(|s| !s.is_empty()) {
        let mut found = None;
        let mut c = tree.get(cur).first_child;
        while c != crate::tree::NONE {
            if tree.get(c).name.to_lowercase() == seg {
                found = Some(c);
                break;
            }
            c = tree.get(c).next_sibling;
        }
        cur = found?;
    }
    Some(cur)
}

/// What an imported answer would do, checked against the scan.
#[derive(Default, Clone)]
pub struct ImportPreview {
    pub ready: Vec<u32>,
    pub bytes: u64,
    pub personal: u32,
    pub protected: u32,
    pub missing: u32,
    /// Up to four ready paths, for the preview list.
    pub labels: Vec<String>,
}

pub fn preview(tree: &Tree, text: &str, rules: &Rules, include_personal: bool) -> ImportPreview {
    let mut pv = ImportPreview::default();
    let mut kept: Vec<u32> = Vec::new();
    for path in parse_paths(text) {
        match resolve(tree, &path) {
            Some(id) if id != tree.root => {
                let full = tree.path(id);
                let n = tree.get(id);
                if matches!(n.kind, Kind::Hidden | Kind::Mount) {
                    pv.missing += 1;
                    continue;
                }
                let v = rules.check(&full);
                if v.is_forbidden() {
                    pv.protected += 1;
                } else if v.is_ask_first() && !include_personal {
                    pv.personal += 1;
                } else {
                    if kept.iter().any(|c| *c == id || tree.is_ancestor(*c, id)) {
                        continue;
                    }
                    kept.retain(|c| !tree.is_ancestor(id, *c));
                    kept.push(id);
                }
            }
            _ => pv.missing += 1,
        }
    }
    pv.bytes = kept.iter().map(|c| tree.get(*c).size).sum();
    pv.labels = kept.iter().take(4).map(|c| tree.path(*c)).collect();
    pv.ready = kept;
    pv
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::Source;

    #[test]
    fn export_lists_paths_and_parse_reads_them_back() {
        let mut t = Tree::new("C:\\", "C:", Source::Local);
        let users = t.add_child_sized(0, "Users", Kind::Dir, 5000, 4);
        let temp = t.add_child_sized(users, "Temp", Kind::Dir, 3000, 2);
        t.add_child_sized(temp, "a.tmp", Kind::File, 8, 1);
        let text = export_block(&t, 1024);
        assert!(text.contains("DELETE:"));
        assert!(text.contains("C:\\Users\\Temp"));
        assert!(text.contains("a.tmp"));
        assert!(text.contains("| 8 |"));
        let paths = parse_paths("Sure! Here is the list:\nDELETE: C:\\Users\\Temp   old files\n- `C:\\Users`  big\n3. C:\\Windows (49 GB)\n");
        assert_eq!(paths, vec!["C:\\Users\\Temp".to_string(), "C:\\Users".to_string(), "C:\\Windows".to_string()]);
        assert_eq!(resolve(&t, "c:/users/TEMP"), Some(temp));
        assert_eq!(resolve(&t, "C:\\Nope"), None);
    }

    #[test]
    fn export_marks_personal_folders_ask_user() {
        // C:/Movies at the drive root reads as personal files on Windows rules
        let r = crate::safety::Rules::for_os(crate::safety::Os::Windows, Some("C:/Users/greyd"));
        assert!(r.check("C:/Movies/film.mkv").is_ask_first());
        assert!(r.check("C:/Users/greyd/Videos/a.mp4").is_ask_first());
        assert!(!r.check("C:/Users/greyd/AppData/Local/Temp/x.tmp").is_ask_first());
    }
}
