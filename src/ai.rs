//! Bring-your-own-key AI advice about the open scan.
//!
//! Nothing leaves the computer until the user presses Ask. Then the app sends
//! a text summary of the scan (paths, sizes, and this app's own safety verdict
//! per path) to the provider the user configured, and shows the answer.

use crate::safety::{Rules, Verdict};
use crate::tree::{fmt_size, Kind, Tree};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Instant;

/// Asked when the AI window opens: the three questions the feature exists for.
pub const DEFAULT_QUESTION: &str =
    "What is using my storage? What can I delete, and what should I check before deleting?";

/// One answer per path, and the budget of lines the summary may use.
const MAX_FOLDERS: usize = 80;
const MAX_FILES: usize = 15;
const MAX_TYPES: usize = 8;
const MAX_DEPTH: usize = 3;

pub const SYSTEM: &str = "You are a disk-space advisor inside SquirrelDisk, a program that shows what uses disk space. \
You receive a summary of one scanned folder or disk: paths, sizes, file types, and the app's own safety verdict for each path \
(\"ok to delete\", \"check first (reason)\", \"do not delete (reason)\"). \
Answer in short, plain English, with these four sections: \
1. What is taking the space. 2. Safe to delete now. 3. Check before you delete. 4. Keep. \
For every item give the exact path from the summary and its size. \
Say in one short sentence what each cache or folder is for. \
Never tell the user to delete anything marked \"do not delete\". \
Do not invent paths or sizes that are not in the summary. Prefer the biggest wins first.";

/// A running (or finished) question. The UI polls it each frame.
pub struct Job {
    answer: Mutex<Option<Result<String, String>>>,
    pub started: Instant,
}

impl Default for Job {
    fn default() -> Self {
        Job { answer: Mutex::new(None), started: Instant::now() }
    }
}

impl Job {
    pub fn set(&self, r: Result<String, String>) {
        *self.answer.lock().unwrap() = Some(r);
    }

    pub fn result(&self) -> Option<Result<String, String>> {
        self.answer.lock().unwrap().clone()
    }

    pub fn running(&self) -> bool {
        self.answer.lock().unwrap().is_none()
    }
}

/// How many things of this kind the summary lists.
fn verdict_text(v: &Verdict) -> String {
    match v {
        Verdict::Ok => "ok to delete".into(),
        Verdict::Caution(why) => format!("check first ({why})"),
        Verdict::Forbidden(why) => format!("do not delete ({why})"),
        Verdict::AskFirst(why) => format!("ask the user first, personal files ({why})"),
    }
}

/// Short mark used in the export file (and read back on import).
fn verdict_mark(v: &Verdict) -> &'static str {
    match v {
        Verdict::Ok => "ok",
        Verdict::Caution(_) => "check",
        Verdict::Forbidden(_) => "keep",
        Verdict::AskFirst(_) => "ask-user",
    }
}

/// The text sent to the AI provider: what the scan holds, and what this app
/// already knows about each path's safety.
pub fn build_context(tree: &Tree, free: u64) -> String {
    let root = tree.get(tree.root);
    let total = root.size.max(1);
    let rules = Rules::current();
    let mut s = String::new();
    s.push_str(&format!("Scan root: {}\n", tree.root_path));
    s.push_str(&format!("Total size: {} in {} files\n", fmt_size(root.size), root.files));
    if free > 0 {
        s.push_str(&format!("Free space on this disk: {}\n", fmt_size(free)));
    }
    s.push_str("\nFolders, largest first (size and this app's safety verdict):\n");
    let mut left = MAX_FOLDERS;
    walk(tree, tree.root, 0, total, &rules, &mut s, &mut left);
    if left == 0 {
        s.push_str("  (list cut short: more small folders not shown)\n");
    }

    // the biggest single files, wherever they are
    let mut files: Vec<(u64, u32)> = tree
        .nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.kind == Kind::File && n.size > 0)
        .map(|(i, n)| (n.size, i as u32))
        .collect();
    files.sort_unstable_by(|a, b| b.0.cmp(&a.0));
    if !files.is_empty() {
        s.push_str("\nLargest files:\n");
        for (size, id) in files.iter().take(MAX_FILES) {
            s.push_str(&format!("  {}  {}  [{}]\n", fmt_size(*size), tree.path(*id), verdict_text(&rules.check(&tree.path(*id)))));
        }
    }

    // what kinds of data fill the disk
    let mut types: HashMap<String, (u64, u32)> = HashMap::new();
    for (size, id) in &files {
        let name = &tree.get(*id).name;
        let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).filter(|e| e.len() <= 6 && !e.is_empty()).unwrap_or_else(|| "(no extension)".into());
        let e = types.entry(ext).or_insert((0, 0));
        e.0 += size;
        e.1 += 1;
    }
    let mut types: Vec<(String, u64, u32)> = types.into_iter().map(|(k, (b, n))| (k, b, n)).collect();
    types.sort_unstable_by(|a, b| b.1.cmp(&a.1));
    if !types.is_empty() {
        s.push_str("\nSpace by file type:\n");
        for (ext, size, n) in types.iter().take(MAX_TYPES) {
            s.push_str(&format!("  {ext}: {} in {n} files\n", fmt_size(*size)));
        }
    }
    s.push_str("\nThe safety verdicts come from this app's rules, not from the AI.\n");
    s
}

fn walk(tree: &Tree, id: u32, depth: usize, total: u64, rules: &Rules, out: &mut String, left: &mut usize) {
    if *left == 0 || depth >= MAX_DEPTH {
        return;
    }
    let indent = "  ".repeat(depth + 1);
    // ignore what nobody would notice: under 1/300 of the whole scan
    let min = (total / 300).max(1);
    for child in tree.sorted_children(id).into_iter().take(8) {
        if *left == 0 {
            return;
        }
        let n = tree.get(child);
        if n.size == 0 || (n.size < min && depth > 0) {
            continue;
        }
        let path = tree.path(child);
        let label = match n.kind {
            Kind::Dir | Kind::Hidden => path.clone(),
            _ => format!("{}  ({})", path, &*n.name),
        };
        let verdict = if n.kind == Kind::Hidden { "space the file system reports but cannot name".to_string() } else { verdict_text(&rules.check(&path)) };
        out.push_str(&format!("{indent}{}  {label}  [{verdict}]\n", fmt_size(n.size)));
        *left -= 1;
        if n.kind == Kind::Dir {
            walk(tree, child, depth + 1, total, rules, out, left);
        }
    }
}

fn is_local(url: &str) -> bool {
    let u = url.to_ascii_lowercase();
    u.contains("localhost") || u.contains("127.0.0.1") || u.contains("0.0.0.0")
}

/// Looks for an AI server on this computer: Ollama first, then LM Studio.
/// Returns (base address, model) when one is running.
pub fn find_local() -> Option<(String, String)> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_connect(Some(std::time::Duration::from_millis(800)))
        .timeout_global(Some(std::time::Duration::from_secs(3)))
        .user_agent(concat!("SquirrelDisk/", env!("CARGO_PKG_VERSION")))
        .build()
        .into();
    let json = |url: &str| -> Option<serde_json::Value> {
        let mut resp = agent.get(url).call().ok()?;
        resp.body_mut().read_json().ok()
    };
    if let Some(name) = json("http://127.0.0.1:11434/api/tags")
        .and_then(|v| v.get("models").and_then(|m| m.get(0)).and_then(|m| m.get("name")).and_then(|n| n.as_str()).map(str::to_string))
    {
        return Some(("http://127.0.0.1:11434/v1".into(), name));
    }
    let found = json("http://127.0.0.1:1234/v1/models")
        .and_then(|v| v.get("data").and_then(|d| d.get(0)).and_then(|m| m.get("id")).and_then(|i| i.as_str()).map(str::to_string));
    found.map(|id| ("http://127.0.0.1:1234/v1".to_string(), id))
}

/// Is the setup good enough to send a question?
pub fn configured(url: &str, key: &str) -> bool {
    !url.trim().is_empty() && (!key.trim().is_empty() || is_local(url))
}

/// One turn in the chat window. `me` is true for the user's own words.
#[derive(Clone, Debug)]
pub struct Turn {
    pub me: bool,
    pub text: String,
    /// This turn is an error from the provider, not an answer.
    pub err: bool,
}

impl Turn {
    pub fn me(text: impl Into<String>) -> Turn {
        Turn { me: true, text: text.into(), err: false }
    }
}

/// Asks the provider once. Blocking: call it from a thread.
pub fn ask(url: &str, model: &str, key: &str, question: &str, context: &str) -> Result<String, String> {
    ask_chat(url, model, key, context, &[Turn::me(question)])
}

/// Asks with the whole chat: the AI keeps the thread of the conversation.
/// The scan summary goes with the first question only, so later turns are cheap.
pub fn ask_chat(url: &str, model: &str, key: &str, context: &str, turns: &[Turn]) -> Result<String, String> {
    let mut messages = vec![serde_json::json!({ "role": "system", "content": SYSTEM })];
    let mut first = true;
    for t in turns.iter().filter(|t| !t.err) {
        if t.me {
            let content = if first {
                first = false;
                format!("My disk scan:\n\n{context}\n\nMy question: {}", t.text)
            } else {
                t.text.clone()
            };
            messages.push(serde_json::json!({ "role": "user", "content": content }));
        } else {
            messages.push(serde_json::json!({ "role": "assistant", "content": t.text }));
        }
    }
    post_chat(url, model, key, serde_json::json!(messages))
}

fn post_chat(url: &str, model: &str, key: &str, messages: serde_json::Value) -> Result<String, String> {
    let base = url.trim().trim_end_matches('/');
    if base.is_empty() {
        return Err("Add the API address of your AI provider in Settings.".into());
    }
    let model = model.trim();
    if model.is_empty() {
        return Err("Add a model name in Settings, for example gpt-4o-mini.".into());
    }
    let endpoint = if base.ends_with("/chat/completions") { base.to_string() } else { format!("{base}/chat/completions") };
    let body = serde_json::json!({
        "model": model,
        "temperature": 0.2,
        "max_tokens": 1400,
        "messages": messages,
    });
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_connect(Some(std::time::Duration::from_secs(20)))
        .timeout_global(Some(std::time::Duration::from_secs(180)))
        .user_agent(concat!("SquirrelDisk/", env!("CARGO_PKG_VERSION")))
        .build()
        .into();
    let mut req = agent.post(&endpoint);
    if !key.trim().is_empty() {
        req = req.header("Authorization", &format!("Bearer {}", key.trim()));
    }
    let mut resp = req.send_json(&body).map_err(|e| match e {
        ureq::Error::StatusCode(code) => match code {
            401 | 403 => "The provider refused the key (401/403). Check the key in Settings.".to_string(),
            402 => "The provider needs a paid plan, or your free allowance is used up (402). For Puter: sign in at puter.com and check your usage, or add credits.".to_string(),
            404 => "No chat endpoint at that address (404). Check the base address and the model name.".to_string(),
            429 => "The provider is limiting requests right now (429). Try again in a minute.".to_string(),
            _ => format!("The provider answered with error {code}."),
        },
        other => format!("Could not reach the provider: {other}"),
    })?;
    let v: serde_json::Value = resp.body_mut().read_json().map_err(|e| format!("The provider sent a reply this app could not read: {e}"))?;
    if let Some(text) = v.pointer("/choices/0/message/content").and_then(|c| c.as_str()) {
        let text = text.trim();
        if !text.is_empty() {
            return Ok(text.to_string());
        }
    }
    if let Some(msg) = v.pointer("/error/message").and_then(|c| c.as_str()) {
        return Err(msg.to_string());
    }
    Err("The provider returned no text. Check that the model name is right.".into())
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

    #[test]
    fn context_lists_paths_sizes_and_verdicts() {
        let mut t = Tree::new("/", "Demo", Source::Local);
        let home = t.add_child_sized(0, "home", Kind::Dir, 0, 0);
        t.add_child_sized(home, "cache", Kind::Dir, 900, 3);
        t.add_child_sized(0, "big.mkv", Kind::File, 8_000, 1);
        let text = build_context(&t, 1024);
        assert!(text.contains("big.mkv"));
        assert!(text.contains("Largest files"));
        assert!(text.contains("Free space"));
    }

    #[test]
    fn asks_a_local_provider_and_reads_the_answer() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            if let Ok((mut s, _)) = listener.accept() {
                // read the whole request (headers and body) before the reply:
                // closing early with a body still in flight aborts the socket
                let _ = s.set_read_timeout(Some(std::time::Duration::from_secs(2)));
                let mut got: Vec<u8> = Vec::new();
                let mut buf = [0u8; 8192];
                loop {
                    match s.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            got.extend_from_slice(&buf[..n]);
                            if let Some(pos) = got.windows(4).position(|w| w == b"\r\n\r\n") {
                                let head = String::from_utf8_lossy(&got[..pos]).to_ascii_lowercase();
                                let len = head
                                    .split("content-length:")
                                    .nth(1)
                                    .and_then(|r| r.split('\r').next())
                                    .and_then(|v| v.trim().parse::<usize>().ok())
                                    .unwrap_or(0);
                                if got.len() >= pos + 4 + len {
                                    break;
                                }
                            }
                        }
                    }
                }
                let body = r#"{"choices":[{"message":{"content":"Free up 3 GB in the cache."}}]}"#;
                let resp = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body);
                let _ = s.write_all(resp.as_bytes());
            }
        });
        let answer = ask(&format!("http://{addr}/v1"), "test-model", "", "what?", "root: /").unwrap();
        assert!(answer.contains("3 GB"));
    }

    #[test]
    fn setup_needs_a_key_unless_local() {
        assert!(!configured("https://api.openai.com/v1", ""));
        assert!(configured("https://api.openai.com/v1", "sk-x"));
        assert!(configured("http://localhost:11434/v1", ""));
    }
}
