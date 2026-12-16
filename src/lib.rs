//! Android build of SquirrelDisk.
//!
//! The desktop build has `main()` (see `main.rs`). Android starts a
//! `NativeActivity` instead, which looks for an `android_main` function in a
//! shared library. So the same sources are also built as a `cdylib`, with the
//! module tree below and the entry point at the bottom of this file.
//!
//! Build: `cargo apk build --lib` (see README-ANDROID.md).
#![cfg(all(feature = "gui", target_os = "android"))]

use eframe::egui;
use winit::platform::android::activity::AndroidApp;

/// GitHub repository used for releases, self-update and agent downloads.
pub const GITHUB_REPO: &str = "gabrieon/Spaced";

mod agent;
mod ai;
mod advisor;
mod cli;
mod cleanup;
mod compress;
mod delete;
mod disks;
mod dupes;
mod i18n;
mod history;
mod icon;
mod ipc;
mod rclone;
mod safety;
mod scan;
mod settings;
mod sound;
mod sponsor;
mod tree;
mod ui;
mod update;
mod watch;
mod activity;

use std::path::PathBuf;

/// Where Android keeps every file the user can see ("shared storage").
const SHARED_STORAGE: &str = "/storage/emulated/0";

#[unsafe(no_mangle)]
fn android_main(android_app: AndroidApp) {
    // Settings and saved scans live in the app's own folder, which needs no
    // permission. `HOME` is what the rest of the code already reads.
    if let Some(dir) = android_app.internal_data_path() {
        std::env::set_var("HOME", &dir);
        std::env::set_var("XDG_CONFIG_HOME", dir.join("config"));
    }
    let start = start_folder(&android_app);
    // `getRootWindowInsets` answers only once the window exists, so the first
    // try usually fails; `Shell` asks again for a while.
    let insets = system_insets(&android_app);
    let options = eframe::NativeOptions { android_app: Some(android_app.clone()), centered: true, ..Default::default() };
    if let Err(e) = eframe::run_native(
        "SquirrelDisk",
        options,
        Box::new(move |cc| {
            let mut app = ui::app::App::new(cc);
            app.open_at_start = start.clone();
            Ok(Box::new(Shell { app, android_app, insets, frames: 0 }))
        }),
    ) {
        eprintln!("SquirrelDisk failed to start: {e}");
    }
}

/// The folder to scan first: shared storage when the user gave the app access
/// to all files, otherwise the app's own visible folder.
fn start_folder(app: &AndroidApp) -> Option<PathBuf> {
    let shared = std::env::var_os("SQD_SCAN").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(SHARED_STORAGE));
    if std::fs::read_dir(&shared).is_ok() {
        return Some(shared);
    }
    // "All files access" was not given yet: scan what the app may read.
    app.external_data_path().or_else(|| app.internal_data_path())
}

/// Heights of the status bar and the gesture bar, in physical pixels:
/// (left, top, right, bottom). Android 15 draws apps edge to edge, so the
/// window covers them and the app must keep its own content clear.
fn system_insets(app: &AndroidApp) -> Option<(f32, f32, f32, f32)> {
    use jni::{objects::JObject, objects::JValue, JavaVM};
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) }.ok()?;
    let mut env = vm.attach_current_thread().ok()?;
    let activity = unsafe { JObject::from_raw(app.activity_as_ptr().cast()) };
    let window = env.call_method(&activity, "getWindow", "()Landroid/view/Window;", &[]).ok()?.l().ok()?;
    let decor = env.call_method(&window, "getDecorView", "()Landroid/view/View;", &[]).ok()?.l().ok()?;
    let insets = env.call_method(&decor, "getRootWindowInsets", "()Landroid/view/WindowInsets;", &[]).ok()?.l().ok()?;
    // WindowInsets.Type.statusBars() | navigationBars() | displayCutout()
    let types = 1 | 2 | 128;
    let edges = env.call_method(&insets, "getInsets", "(I)Landroid/graphics/Insets;", &[JValue::Int(types)]).ok()?.l().ok()?;
    let mut edge = |name: &str| -> f32 {
        env.get_field(&edges, name, "I").ok().and_then(|v| v.i().ok()).unwrap_or(0) as f32
    };
    Some((edge("left"), edge("top"), edge("right"), edge("bottom")))
}

/// The app plus one Android detail: the status bar and the gesture bar cover
/// part of the window, so the app keeps its content out of their way.
struct Shell {
    app: ui::app::App,
    android_app: AndroidApp,
    insets: Option<(f32, f32, f32, f32)>,
    frames: u32,
}

impl eframe::App for Shell {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.app.ui(ui, frame);
    }

    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        self.frames += 1;
        let empty = self.insets.is_none_or(|(l, t, r, b)| l + t + r + b <= 0.0);
        if empty && self.frames % 30 == 0 && self.frames < 3_000 {
            self.insets = system_insets(&self.android_app).filter(|(l, t, r, b)| l + t + r + b > 0.0);
        }
        if let Some((l, t, r, b)) = self.insets {
            let ppp = ctx.pixels_per_point().max(1.0);
            raw.safe_area_insets = Some(egui::SafeAreaInsets(egui::epaint::MarginF32 {
                left: l / ppp,
                right: r / ppp,
                top: t / ppp,
                bottom: b / ppp,
            }));
        }
        self.app.raw_input_hook(ctx, raw);
    }

    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        self.app.clear_color(visuals)
    }

    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        self.app.on_exit(gl);
    }
}
