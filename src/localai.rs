//! A small AI model that runs on this computer. No key. No internet after
//! the one download.
//!
//! The model is Qwen3 0.6B, Q4_K_M version, from Hugging Face
//! (unsloth/Qwen3-0.6B-GGUF). File size: 397 MB. License: Apache-2.0.
//! Download page: https://huggingface.co/unsloth/Qwen3-0.6B-GGUF
//!
//! The app downloads the file once, with ureq. It checks the file size and
//! the first bytes. Then candelabra (candle) runs the model on the CPU.
//!
//! This file is compiled only with the `localai` feature. Without that
//! feature the Ask AI window shows no download button, and this module is
//! a small stub with the same function names.

pub const MODEL_NAME: &str = "Qwen3 0.6B";
pub const MODEL_FILE: &str = "qwen3-0.6b-q4_k_m.gguf";
pub const MODEL_URL: &str =
    "https://huggingface.co/unsloth/Qwen3-0.6B-GGUF/resolve/main/Qwen3-0.6B-Q4_K_M.gguf";
/// Exact size of the Q4_K_M file, in bytes.
pub const MODEL_SIZE: u64 = 396_705_472;
/// First bytes of every GGUF file ("GGUF" as u32 little-endian).
const GGUF_MAGIC: u32 = 0x4655_4747;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

/// Where the model file lives: next to settings.json, in the config folder.
pub fn model_dir() -> Option<PathBuf> {
    crate::settings::config_dir()
}

pub fn model_path() -> Option<PathBuf> {
    model_dir().map(|d| d.join(MODEL_FILE))
}

fn part_path() -> Option<PathBuf> {
    model_dir().map(|d| d.join(format!("{MODEL_FILE}.part")))
}

/// True when a complete model file is on disk.
pub fn is_downloaded() -> bool {
    match model_path() {
        Some(p) => std::fs::metadata(&p).map(|m| m.len() == MODEL_SIZE).unwrap_or(false),
        None => false,
    }
}

/// Bytes already on disk (finished file, or a `.part` file from a download
/// that stopped). Used for the progress bar and for resume.
pub fn downloaded_bytes() -> u64 {
    if is_downloaded() {
        return MODEL_SIZE;
    }
    match part_path() {
        Some(p) => std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0),
        None => 0,
    }
}

/// The state of a download. The UI reads the numbers each frame.
pub struct Download {
    pub done_bytes: Arc<AtomicU64>,
    pub finished: Arc<AtomicBool>,
    pub result: Arc<std::sync::Mutex<Option<Result<(), String>>>>,
}

impl Download {
    fn new() -> Self {
        Download {
            done_bytes: Arc::new(AtomicU64::new(downloaded_bytes())),
            finished: Arc::new(AtomicBool::new(false)),
            result: Arc::new(std::sync::Mutex::new(None)),
        }
    }
    pub fn bytes(&self) -> u64 {
        self.done_bytes.load(Ordering::Relaxed)
    }
    pub fn is_finished(&self) -> bool {
        self.finished.load(Ordering::Relaxed)
    }
    pub fn take_result(&self) -> Option<Result<(), String>> {
        self.result.lock().unwrap().take()
    }
}

/// Start the download on a thread. Resumes a `.part` file when the server
/// allows it. `wake` is called on the UI thread schedule (a repaint).
pub fn start_download(wake: impl Fn() + Send + 'static) -> Arc<Download> {
    let dl = Arc::new(Download::new());
    let work = dl.clone();
    std::thread::spawn(move || {
        let r = download_inner(&work);
        *work.result.lock().unwrap() = Some(r);
        work.finished.store(true, Ordering::Relaxed);
        wake();
    });
    dl
}

fn download_inner(dl: &Download) -> Result<(), String> {
    let dir = model_dir().ok_or_else(|| "Cannot find the settings folder on this computer.".to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("Cannot make the folder for the model: {e}"))?;
    let part = part_path().unwrap();
    let have = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);

    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_connect(Some(std::time::Duration::from_secs(30)))
        .timeout_global(Some(std::time::Duration::from_secs(3600)))
        .user_agent(concat!("SquirrelDisk/", env!("CARGO_PKG_VERSION")))
        .build()
        .into();

    let mut req = agent.get(MODEL_URL);
    if have > 0 && have < MODEL_SIZE {
        req = req.header("Range", &format!("bytes={have}-"));
    }
    let mut resp = req.call().map_err(|e| format!("Download failed: {e}"))?;
    let status = resp.status().as_u16();
    let resume = status == 206 && have > 0 && have < MODEL_SIZE;
    if status != 200 && !resume {
        return Err(format!("Download failed. The server answered with error {status}."));
    }
    let mut file = if resume {
        std::fs::OpenOptions::new().create(true).append(true).open(&part)
    } else {
        std::fs::File::create(&part)
    }
    .map_err(|e| format!("Cannot write the model file: {e}"))?;

    use std::io::Read;
    let mut got = if resume { have } else { 0u64 };
    let mut buf = vec![0u8; 256 * 1024];
    let mut reader = resp.into_body().into_reader();
    loop {
        let n = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) => {
                // ureq sometimes reports a read error at the end of a good
                // download; if the file is complete, keep it.
                if std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0) >= MODEL_SIZE {
                    break;
                }
                return Err(format!("Download stopped early: {e}"));
            }
        };
        use std::io::Write;
        file.write_all(&buf[..n]).map_err(|e| format!("Cannot write the model file: {e}"))?;
        got += n as u64;
        dl.done_bytes.store(got.min(MODEL_SIZE), Ordering::Relaxed);
    }
    drop(file);

    let len = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    if len != MODEL_SIZE {
        return Err(format!(
            "The downloaded file has the wrong size ({} bytes, expected {}). Nothing was saved. Press Download again.",
            len, MODEL_SIZE
        ));
    }
    check_gguf(&part)?;
    let dest = model_path().unwrap();
    std::fs::rename(&part, &dest).map_err(|e| format!("Cannot save the model file: {e}"))?;
    dl.done_bytes.store(MODEL_SIZE, Ordering::Relaxed);
    Ok(())
}

fn check_gguf(path: &std::path::Path) -> Result<(), String> {
    use std::io::Read;
    let mut f = std::fs::File::open(path).map_err(|e| format!("Cannot read the model file: {e}"))?;
    let mut magic = [0u8; 4];
    f.read_exact(&mut magic).map_err(|_| "The model file is too small.".to_string())?;
    if u32::from_le_bytes(magic) != GGUF_MAGIC {
        return Err("The downloaded file is not a model file. Nothing was saved.".into());
    }
    Ok(())
}

/// Delete the downloaded model and any unfinished download.
pub fn delete_model() {
    if let Some(p) = model_path() {
        let _ = std::fs::remove_file(p);
    }
    if let Some(p) = part_path() {
        let _ = std::fs::remove_file(p);
    }
}

/// The Qwen3 chat format: system text, user text, then an open assistant turn.
pub fn chat_prompt(system: &str, user: &str) -> String {
    format!("<|im_start|>system\n{system}<|im_end|>\n<|im_start|>user\n{user}<|im_end|>\n<|im_start|>assistant\n")
}

/// Cut a long text at a byte limit, on a char boundary.
pub fn clip(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_string();
    }
    let mut cut = max_bytes;
    while cut > 0 && !text.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{} …", &text[..cut])
}

/// Run the model once. Blocking: call it from a thread.
/// `on_text` gets the answer in pieces as the model writes it.
pub fn generate(
    prompt: &str,
    max_tokens: usize,
    cancel: Arc<AtomicBool>,
    mut on_text: impl FnMut(&str),
) -> Result<String, String> {
    #[cfg(feature = "localai")]
    {
        generate_inner(prompt, max_tokens, cancel, &mut on_text)
    }
    #[cfg(not(feature = "localai"))]
    {
        let _ = (prompt, max_tokens, cancel);
        let _ = &mut on_text;
        Err("The small AI is not built into this version of the app.".into())
    }
}

#[cfg(feature = "localai")]
fn generate_inner(
    prompt: &str,
    max_tokens: usize,
    cancel: Arc<AtomicBool>,
    on_text: &mut dyn FnMut(&str),
) -> Result<String, String> {
    use candelabra::{InferenceConfig, Model};
    let path = model_path().ok_or_else(|| "Cannot find the settings folder on this computer.".to_string())?;
    if !path.is_file() {
        return Err("The small AI model is not downloaded yet.".into());
    }
    let mut model = Model::load(&path).map_err(|e| format!("Cannot load the small AI model: {e}"))?;
    let tokenizer = load_tokenizer(&path)?;
    let mut config = InferenceConfig::default();
    config.prompt = prompt.to_string();
    config.max_tokens = max_tokens;
    config.temperature = 0.2;
    config.stop_on_eos = true;
    config.max_duration_secs = Some(300);
    let result = candelabra::run_inference(&mut model, &tokenizer, &config, cancel, |piece| {
        on_text(&piece);
        Ok(())
    })
    .map_err(|e| format!("The small AI stopped with an error: {e}"))?;
    let text = result.generated_text.trim().to_string();
    if text.is_empty() {
        return Err("The small AI wrote no answer. Press Ask again.".into());
    }
    Ok(text)
}

/// The tokenizer sits inside the GGUF file. Read it from there first.
/// If that fails, download only the small tokenizer.json once and keep it
/// next to the model.
#[cfg(feature = "localai")]
fn load_tokenizer(gguf_path: &std::path::Path) -> Result<tokenizers::Tokenizer, String> {
    // 1) tokenizer inside the GGUF file (no second download)
    if let Ok(tok) = tokenizer_from_gguf(gguf_path) {
        return Ok(tok);
    }
    // 2) one small tokenizer.json file, saved next to the model
    let tok_path = match model_dir() {
        Some(d) => d.join("tokenizer.json"),
        None => return Err("Cannot find the settings folder on this computer.".into()),
    };
    if !tok_path.is_file() {
        download_tokenizer_file(&tok_path)?;
    }
    // Qwen's file uses the new "merges": [[a, b], ...] format, which
    // tokenizers 0.19 cannot read. Rewrite it once to the old strings.
    fix_tokenizer_merges(&tok_path)?;
    tokenizers::Tokenizer::from_file(&tok_path)
        .map_err(|e| format!("Cannot load the small AI word list: {e}"))
}

#[cfg(feature = "localai")]
fn tokenizer_from_gguf(_gguf_path: &std::path::Path) -> Result<tokenizers::Tokenizer, String> {
    // tokenizers 0.19 has no from_gguf; always use tokenizer.json below.
    Err("no gguf tokenizer".into())
}

#[cfg(feature = "localai")]
fn fix_tokenizer_merges(path: &std::path::Path) -> Result<(), String> {
    use serde_json::Value;
    let raw = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let mut j: Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
    let merges = j.get_mut("model").and_then(|m| m.get_mut("merges"));
    let Some(merges) = merges else { return Ok(()); };
    let arr = match merges.as_array() { Some(a) => a, None => return Ok(()) };
    if arr.first().is_none_or(|v| !v.is_array()) { return Ok(()); }
    let mut out = Vec::with_capacity(arr.len());
    for p in arr {
        let p = p.as_array().ok_or("Bad merges in word list")?;
        let a = p[0].as_str().ok_or("Bad merges")?;
        let b = p[1].as_str().ok_or("Bad merges")?;
        if a.contains(' ') || b.contains(' ') { return Err("Bad merges in word list".into()); }
        out.push(Value::String(format!("{a} {b}")));
    }
    *merges = Value::Array(out);
    let fixed = serde_json::to_string(&j).map_err(|e| e.to_string())?;
    std::fs::write(path, fixed).map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(feature = "localai")]
fn download_tokenizer_file(dest: &std::path::Path) -> Result<(), String> {
    let url = "https://huggingface.co/Qwen/Qwen3-0.6B/resolve/main/tokenizer.json";
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_connect(Some(std::time::Duration::from_secs(30)))
        .timeout_global(Some(std::time::Duration::from_secs(300)))
        .user_agent(concat!("SquirrelDisk/", env!("CARGO_PKG_VERSION")))
        .build()
        .into();
    let mut resp = agent.get(url).call().map_err(|e| format!("Cannot download the word list: {e}"))?;
    let data = resp.body_mut().read_to_vec().map_err(|e| format!("Cannot download the word list: {e}"))?;
    if data.len() < 1000 {
        return Err("The downloaded word list is too small.".into());
    }
    std::fs::write(dest, data).map_err(|e| format!("Cannot save the word list: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_prompt_has_qwen3_shape() {
        let p = chat_prompt("SYS", "USER");
        assert!(p.starts_with("<|im_start|>system\nSYS<|im_end|>"));
        assert!(p.contains("<|im_start|>user\nUSER<|im_end|>"));
        assert!(p.ends_with("<|im_start|>assistant\n"));
    }

    #[test]
    fn clip_keeps_char_boundaries() {
        let s = clip(&"é".repeat(100), 51);
        assert!(s.len() <= 55);
        assert!(s.chars().count() <= 27);
    }

    #[test]
    #[ignore = "needs the downloaded model; run with --ignored"]
    fn real_model_answers() {
        let p = chat_prompt("Answer in short plain English.", "Name the biggest folder in this list: C:\\Users 175 GB, C:\\Windows 49 GB. Which is biggest?");
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let out = generate(&p, 120, cancel, |_| {}).expect("model answer");
        assert!(out.to_lowercase().contains("user"), "unexpected answer: {out}");
    }
}
