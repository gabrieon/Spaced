//! Settings page: a full screen of its own, opened from the gear button.

use super::app::{App, Screen};
use super::theme::{lerp_color, with_alpha};
use super::widgets::{self, bold, cr, display, font, BtnStyle, Icon};
use crate::i18n::{tr, trf};
use crate::sound::Sfx;
use crate::tree::fmt_size;
use crate::update::State as UpState;
use eframe::egui::{self, Align2, Id, Pos2, Rect, Sense, Stroke, Ui, Vec2};
use std::sync::{Arc, Mutex};

impl App {
    /// Opens the Settings page and remembers where to go back to.
    pub fn open_settings(&mut self) {
        if self.screen != Screen::Settings {
            self.settings_back = self.screen;
        }
        // a running delete or compress keeps its progress window
        let busy = matches!(
            self.modal,
            Some(super::app::Modal::Deleting { .. } | super::app::Modal::Compressing { .. } | super::app::Modal::DupesRemoving { .. })
        );
        if !busy {
            self.modal = None;
        }
        self.ctx_menu = None;
        self.screen = Screen::Settings;
    }

    /// Leaves the Settings page, back to where it was opened from.
    pub fn close_settings(&mut self) {
        let back = self.settings_back;
        self.screen = if back == Screen::Settings { Screen::Home } else { back };
    }

    pub fn settings_ui(&mut self, ui: &mut Ui, screen: Rect) {
        let ctx = ui.ctx().clone();
        let theme = self.theme.clone();
        let themes = self.themes.clone();
        let mut close = false;
        let mut new_theme: Option<String> = None;
        let mut reset_total = false;
        let mut s = self.settings.clone();
        let upd = self.updater.state();
        let check_now;
        let gl_error = self.gl_error.clone();
        let mut picker = self.lang_picker;
        let mut lang_btn = Rect::NOTHING;
        let mut new_lang: Option<String> = None;
        let mut scroll = self.settings_scroll;
        let mut content_h = self.settings_content_h;

        self.window_drag_area(ui, Rect::from_min_size(screen.min, Vec2::new(screen.width(), 90.0 + super::home::TITLEBAR_INSET)));
        let w = screen.width();
        let x0 = screen.left();
        let top = screen.top() + super::home::TITLEBAR_INSET + 18.0;

        // --- header: back button, title and subtitle
        let back = Rect::from_center_size(Pos2::new(x0 + 16.0, top + 18.0), Vec2::splat(32.0));
        if widgets::icon_button(ui, back, Id::new("settings-back"), Icon::Back, &theme, true).clicked() {
            close = true;
        }
        {
            let p = ui.painter();
            p.text(Pos2::new(x0 + 44.0, top + 2.0), Align2::LEFT_TOP, tr("Settings"), display(24.0), theme.text);
            p.text(Pos2::new(x0 + 45.0, top + 34.0), Align2::LEFT_TOP, tr("Appearance, sounds and behaviour."), font(12.5), theme.text_dim);
        }

        let card = Rect::from_min_max(Pos2::new(x0, top + 66.0), Pos2::new(x0 + w, screen.bottom()));
        {
            let p = ui.painter();
            widgets::shadow(p, card, 18.0, 0.5, &theme);
            p.rect_filled(card, cr(18.0), with_alpha(theme.surface, if theme.dark { 0.72 } else { 0.9 }));
            p.rect_stroke(card, cr(18.0), Stroke::new(1.0, with_alpha(theme.stroke, 0.6)), egui::StrokeKind::Inside);
        }
        let px = 26.0;
        let cx = card.left() + px;
        let cw = card.width() - px * 2.0;
        let footer_y = card.bottom() - 56.0;
        let body = Rect::from_min_max(Pos2::new(card.left(), card.top() + 8.0), Pos2::new(card.right(), footer_y - 8.0));
        let max_scroll = (content_h - body.height()).max(0.0);
        if ui.rect_contains_pointer(body) {
            scroll -= ui.input(|i| i.smooth_scroll_delta.y);
        }
        scroll = scroll.clamp(0.0, max_scroll);

        let mut end_y = 0.0;
        ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
            ui.set_clip_rect(body.intersect(ui.clip_rect()));
            let top = body.top() + 8.0 - scroll;
            let mut y = top;
            ui.painter().text(Pos2::new(cx, y), Align2::LEFT_TOP, tr("THEME"), bold(11.0), theme.text_faint);
            y += 20.0;
            // A compact, accessible choice row is easier to scan than a theme gallery.
            let gap = 10.0;
            let tw = (cw - gap) / 2.0;
            let th = 42.0;
            for (k, t) in themes.iter().enumerate() {
                let r = Rect::from_min_size(Pos2::new(cx + k as f32 * (tw + gap), y), Vec2::new(tw, th));
                let selected = t.name == theme.name;
                if widgets::button(ui, r, Id::new(("theme-choice", t.name)), t.name, None,
                    if selected { BtnStyle::Primary } else { BtnStyle::Subtle }, &theme).clicked() {
                    new_theme = Some(t.name.to_string());
                }
            }
            y += th + 18.0;

            // language
            let lang_row = Rect::from_min_size(Pos2::new(cx, y), Vec2::new(cw, 44.0));
            {
                let p = ui.painter();
                p.text(Pos2::new(cx, lang_row.top() + 12.0), Align2::LEFT_CENTER, tr("Language"), bold(13.5), theme.text);
                p.text(Pos2::new(cx, lang_row.top() + 30.0), Align2::LEFT_CENTER, tr("Automatic follows your system language"), font(11.5), theme.text_dim);
            }
            let current = if s.language == "auto" {
                trf("Automatic ({language})", &[("language", &crate::i18n::lang(crate::i18n::current()).native)])
            } else {
                crate::i18n::lang(&s.language).native.to_string()
            };
            let lb = Rect::from_min_size(Pos2::new(cx + cw - 220.0, lang_row.top() + 6.0), Vec2::new(220.0, 32.0));
            lang_btn = lb;
            if widgets::button(ui, lb, Id::new("lang-btn"), &current, Some(Icon::Forward), BtnStyle::Subtle, &theme).clicked() {
                picker = !picker;
            }
            y += 50.0;


            let rows: [(&str, &str, u8); 5] = [
                (tr("Sound effects"), tr("Plops, crunches and a little fanfare"), 0),
                (tr("Shader effects"), tr("GPU-rendered, anti-aliased segments (turn off on very old GPUs)"), 1),
                (tr("Watch for changes"), tr("Update the chart when files change on disk"), 2),
                (tr("Check for updates"), tr("Look for new releases on GitHub at launch"), 3),
                (tr("Install updates automatically"), tr("Download new versions in the background and apply them on restart"), 4),
            ];
            for (label, sub, k) in rows {
                let r = Rect::from_min_size(Pos2::new(cx, y), Vec2::new(cw, 44.0));
                let p = ui.painter();
                p.text(Pos2::new(r.left(), r.top() + 12.0), Align2::LEFT_CENTER, label, bold(13.5), theme.text);
                p.text(Pos2::new(r.left(), r.top() + 30.0), Align2::LEFT_CENTER, sub, font(11.5), theme.text_dim);
                let tgl = Rect::from_center_size(Pos2::new(r.right() - 22.0, r.center().y), Vec2::new(44.0, 26.0));
                let v = match k {
                    0 => &mut s.sound,
                    1 => &mut s.shader_fx,
                    2 => &mut s.watch_fs,
                    3 => &mut s.auto_update,
                    _ => &mut s.auto_install,
                };
                widgets::toggle(ui, tgl, Id::new(("set-toggle", k)), v, &theme);
                y += 46.0;
            }
            let p = ui.painter();
            p.text(Pos2::new(cx, y + 12.0), Align2::LEFT_CENTER, tr("Chart depth"), bold(13.5), theme.text);
            p.text(Pos2::new(cx, y + 30.0), Align2::LEFT_CENTER, trf("{rings} rings — fewer is faster on old machines", &[("rings", &s.rings)]), font(11.5), theme.text_dim);
            let sr = Rect::from_min_size(Pos2::new(cx + cw - 200.0, y + 8.0), Vec2::new(200.0, 28.0));
            widgets::stepper(ui, sr, Id::new("rings"), &mut s.rings, 3, 9, &theme);
            y += 50.0;

            // chart style: sunburst, treemap or icicle
            {
                let p = ui.painter();
                p.text(Pos2::new(cx, y + 12.0), Align2::LEFT_CENTER, tr("Chart style"), bold(13.5), theme.text);
                p.text(Pos2::new(cx, y + 30.0), Align2::LEFT_CENTER, tr("Rings, nested boxes or layered rows"), font(11.5), theme.text_dim);
            }
            let styles = [("sunburst", tr("Sunburst")), ("treemap", tr("Treemap")), ("icicle", tr("Icicle")), ("bubbles", tr("Bubbles"))];
            let bw = 100.0;
            let bgap = 6.0;
            let total = styles.len() as f32 * bw + (styles.len() as f32 - 1.0) * bgap;
            for (k, (value, label)) in styles.into_iter().enumerate() {
                let r = Rect::from_min_size(Pos2::new(cx + cw - total + k as f32 * (bw + bgap), y + 6.0), Vec2::new(bw, 32.0));
                let style = if s.chart_style == value { BtnStyle::Primary } else { BtnStyle::Subtle };
                if widgets::button(ui, r, Id::new(("chart-style", value)), label, None, style, &theme).clicked() {
                    s.chart_style = value.to_string();
                }
            }
            y += 50.0;

            // system integration: the folder menu and the terminal command
            let folder_menu = if cfg!(target_os = "macos") {
                tr("Adds “Scan with SquirrelDisk” to Quick Actions when you right-click a folder in Finder")
            } else if cfg!(windows) {
                tr("Adds “Scan with SquirrelDisk” when you right-click a folder (under “Show more options” on Windows 11)")
            } else {
                tr("Adds “Scan with SquirrelDisk” to your file manager, or to its “Open with” menu")
            };
            let p = ui.painter();
            p.text(Pos2::new(cx, y + 12.0), Align2::LEFT_CENTER, tr("Folder menu"), bold(13.5), theme.text);
            let sub = widgets::truncate(p, folder_menu, &font(11.5), cw - 60.0);
            p.text(Pos2::new(cx, y + 30.0), Align2::LEFT_CENTER, sub, font(11.5), theme.text_dim);
            let tgl = Rect::from_center_size(Pos2::new(cx + cw - 22.0, y + 22.0), Vec2::new(44.0, 26.0));
            widgets::toggle(ui, tgl, Id::new("set-folder-menu"), &mut s.folder_menu, &theme);
            y += 46.0;

            use super::integration::Cli;
            let status = super::integration::cli_status();
            let installing = self.cli_job.is_some();
            let sub = match &status {
                Cli::Installed(link) if !cfg!(target_os = "linux") || super::integration::cli_on_path(link) => trf("Type {command} in a terminal", &[("command", &"squirreldisk scan <folder>")]),
                Cli::Installed(link) => trf("Linked at {path}, but that folder isn't on your PATH", &[("path", &link.display())]),
                Cli::Missing(_) => trf("Scan folders from a terminal, without the window: {command}", &[("command", &"squirreldisk scan <folder>")]),
                Cli::Taken(link) => trf("{path} already belongs to another program", &[("path", &link.display())]),
                Cli::Unavailable(why) => why.clone(),
            };
            let p = ui.painter();
            p.text(Pos2::new(cx, y + 12.0), Align2::LEFT_CENTER, tr("Command-line tool"), bold(13.5), theme.text);
            let room = if matches!(status, Cli::Missing(_)) { cw - 130.0 } else { cw };
            let sub = widgets::truncate(p, &sub, &font(11.5), room);
            p.text(Pos2::new(cx, y + 30.0), Align2::LEFT_CENTER, sub, font(11.5), theme.text_dim);
            if matches!(status, Cli::Missing(_)) {
                let b = Rect::from_min_size(Pos2::new(cx + cw - 116.0, y + 6.0), Vec2::new(116.0, 32.0));
                let label = if installing { tr("Installing…") } else { tr("Install") };
                if widgets::button_ex(ui, b, Id::new("cli-install"), label, None, BtnStyle::Subtle, &theme, !installing).clicked() {
                    let job = Arc::new(Mutex::new(None));
                    let (slot, c) = (job.clone(), ui.ctx().clone());
                    std::thread::spawn(move || {
                        *slot.lock().unwrap() = Some(super::integration::install_cli(false));
                        c.request_repaint();
                    });
                    self.cli_job = Some(job);
                }
            }
            y += 50.0;

            // saved-so-far total from compression: reset it to zero
            {
                let p = ui.painter();
                p.text(Pos2::new(cx, y + 12.0), Align2::LEFT_CENTER, tr("Saved so far"), bold(13.5), theme.text);
                let sub = trf("Space saved by compression: {size}", &[("size", &fmt_size(s.compressed_saved))]);
                let sub = widgets::truncate(p, &sub, &font(11.5), cw - 170.0);
                p.text(Pos2::new(cx, y + 30.0), Align2::LEFT_CENTER, sub, font(11.5), theme.text_dim);
                let rb = Rect::from_min_size(Pos2::new(cx + cw - 158.0, y + 6.0), Vec2::new(158.0, 32.0));
                if widgets::button_ex(ui, rb, Id::new("reset-total"), tr("Reset total"), None, BtnStyle::Subtle, &theme, s.compressed_saved > 0).clicked() {
                    reset_total = true;
                }
            }
            y += 50.0;

            // low space warning threshold
            {
                let p = ui.painter();
                p.text(Pos2::new(cx, y + 12.0), Align2::LEFT_CENTER, tr("Low space warning"), bold(13.5), theme.text);
                let sub = trf("Show a warning on Home when free space is below {percent}%", &[("percent", &s.low_space_percent)]);
                let sub = widgets::truncate(p, &sub, &font(11.5), cw - 170.0);
                p.text(Pos2::new(cx, y + 30.0), Align2::LEFT_CENTER, sub, font(11.5), theme.text_dim);
                let before = s.low_space_percent as usize;
                let mut v = before;
                let sr = Rect::from_min_size(Pos2::new(cx + cw - 120.0, y + 8.0), Vec2::new(120.0, 28.0));
                widgets::stepper(ui, sr, Id::new("low-pct"), &mut v, 5, 30, &theme);
                if v != before {
                    s.low_space_percent = v as u8;
                }
            }
            y += 50.0;

            // protected folders
            {
                let p = ui.painter();
                p.text(Pos2::new(cx, y + 12.0), Align2::LEFT_CENTER, tr("Protected folders"), bold(13.5), theme.text);
                p.text(Pos2::new(cx, y + 30.0), Align2::LEFT_CENTER, tr("Never delete these folders or anything inside them"), font(11.5), theme.text_dim);
            }
            y += 46.0;
            let prot = s.protected.clone();
            for (k, path) in prot.iter().enumerate() {
                let r = Rect::from_min_size(Pos2::new(cx, y), Vec2::new(cw, 34.0));
                let p = ui.painter().clone();
                p.text(Pos2::new(r.left(), r.center().y), Align2::LEFT_CENTER, widgets::truncate(&p, path, &font(12.0), cw - 110.0), font(12.0), theme.text);
                let b = Rect::from_min_size(Pos2::new(r.right() - 96.0, r.center().y - 14.0), Vec2::new(96.0, 28.0));
                if widgets::button(ui, b, Id::new(("prot-del", k)), tr("Remove"), None, BtnStyle::Subtle, &theme).clicked() {
                    s.protected.remove(k);
                }
                y += 38.0;
            }
            {
                let mut input = ui.ctx().memory(|m| m.data.get_temp::<String>(Id::new("prot-add")).unwrap_or_default());
                let field = Rect::from_min_size(Pos2::new(cx, y), Vec2::new(cw - 130.0, 32.0));
                let resp = ui.put(field, egui::TextEdit::singleline(&mut input).hint_text(tr("Folder path")));
                if resp.changed() {
                    ui.ctx().memory_mut(|m| m.data.insert_temp(Id::new("prot-add"), input.clone()));
                }
                let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let b = Rect::from_min_size(Pos2::new(cx + cw - 120.0, y), Vec2::new(120.0, 32.0));
                let add = widgets::button(ui, b, Id::new("prot-add-btn"), tr("Add"), Some(Icon::Plus), BtnStyle::Subtle, &theme).clicked();
                let t = input.trim().to_string();
                if (add || enter) && !t.is_empty() {
                    if !s.protected.contains(&t) {
                        s.protected.push(t);
                    }
                    ui.ctx().memory_mut(|m| m.data.insert_temp(Id::new("prot-add"), String::new()));
                }
            }
            y += 50.0;

            end_y = y - top + 24.0;
        });
        content_h = end_y;
        if max_scroll > 0.0 {
            // soft fades hint that there is more
            let p = ui.painter();
            let bg = with_alpha(lerp_color(theme.surface, theme.bg_top, 0.3), 0.92);
            if scroll > 1.0 {
                let r = Rect::from_min_size(body.left_top(), Vec2::new(body.width() - 14.0, 28.0));
                widgets::vgradient(p, r, bg, with_alpha(bg, 0.0));
            }
            if scroll < max_scroll - 1.0 {
                let r = Rect::from_min_max(Pos2::new(body.left(), body.bottom() - 28.0), Pos2::new(body.right() - 14.0, body.bottom()));
                widgets::vgradient(p, r, with_alpha(bg, 0.0), bg);
            }
            // custom scrollbar
            let track = Rect::from_min_max(Pos2::new(card.right() - 11.0, body.top() + 4.0), Pos2::new(card.right() - 6.0, body.bottom() - 4.0));
            let thumb_h = (track.height() * body.height() / content_h).max(28.0);
            let t = scroll / max_scroll;
            let thumb = Rect::from_min_size(Pos2::new(track.left(), track.top() + (track.height() - thumb_h) * t), Vec2::new(track.width(), thumb_h));
            let resp = ui.interact(thumb.expand2(Vec2::new(4.0, 0.0)), Id::new("settings-scroll"), Sense::drag());
            if resp.dragged() {
                scroll = (scroll + resp.drag_delta().y * max_scroll / (track.height() - thumb_h).max(1.0)).clamp(0.0, max_scroll);
            }
            let h = ui.ctx().animate_bool_with_time(Id::new("settings-scroll-h"), resp.hovered() || resp.dragged(), 0.12);
            let p = ui.painter();
            p.rect_filled(track, widgets::cr(3.0), with_alpha(theme.stroke, 0.35));
            p.rect_filled(thumb, widgets::cr(3.0), lerp_color(with_alpha(theme.text_faint, 0.8), theme.text_dim, h));
        }

        // footer: version, update state and the check button
        {
            let y = footer_y;
            let p = ui.painter();
            p.line_segment([Pos2::new(cx, y), Pos2::new(cx + cw, y)], Stroke::new(1.0, with_alpha(theme.stroke, 0.7)));
            let status = match &upd {
                UpState::Idle => "".to_string(),
                UpState::Checking => tr("Checking…").to_string(),
                UpState::UpToDate => tr("You're up to date").to_string(),
                UpState::Available(r) => trf("Version {version} is available", &[("version", &r.version)]),
                UpState::Downloading => tr("Downloading update…").to_string(),
                UpState::Ready(v) => trf("{version} is ready — restart to update", &[("version", v)]),
                UpState::Failed(e) => trf("Update check failed: {error}", &[("error", e)]),
            };
            let mut line = format!("SquirrelDisk {}  ·  {}", env!("CARGO_PKG_VERSION"), status);
            if let Some(e) = &gl_error {
                line = format!("{line}  ·  {}", trf("CPU renderer ({reason})", &[("reason", e)]));
            }
            // the button grows with its (translated) label
            let bw = (p.layout_no_wrap(tr("Check for updates").to_string(), bold(13.0), theme.text).size().x + 52.0).clamp(160.0, cw * 0.55);
            let line = widgets::truncate(p, &line, &font(12.0), cw - bw - 12.0);
            p.text(Pos2::new(cx, y + 29.0), Align2::LEFT_CENTER, line, font(12.0), theme.text_dim);
            let b = Rect::from_min_size(Pos2::new(cx + cw - bw, y + 13.0), Vec2::new(bw, 32.0));
            check_now = widgets::button(ui, b, Id::new("check-upd"), tr("Check for updates"), Some(Icon::Refresh), BtnStyle::Subtle, &theme).clicked();
        }
        if picker {
            // grid of languages drawn over the settings card
            let cols = 3;
            let (cw_, ch) = ((cw - 16.0) / cols as f32, 30.0);
            let n = crate::i18n::LANGS.len() + 1;
            let rows_n = n.div_ceil(cols);
            let pr = Rect::from_min_size(Pos2::new(cx, card.top() + 8.0), Vec2::new(cw, rows_n as f32 * ch + 56.0));
            // a click anywhere else closes the picker
            if ui.input(|i| i.pointer.any_pressed()) {
                if let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
                    if !pr.contains(pos) && !lang_btn.contains(pos) {
                        picker = false;
                    }
                }
            }
            let p = ui.painter();
            widgets::shadow(p, pr, 12.0, 1.2, &theme);
            p.rect_filled(pr, widgets::cr(12.0), theme.surface_hi);
            p.rect_stroke(pr, widgets::cr(12.0), Stroke::new(1.0, theme.stroke), egui::StrokeKind::Inside);
            p.text(pr.left_top() + Vec2::new(14.0, 20.0), Align2::LEFT_CENTER, tr("Language"), bold(13.0), theme.text);
            let codes: Vec<(&str, String)> = std::iter::once(("auto", tr("Automatic").to_string()))
                .chain(crate::i18n::LANGS.iter().map(|l| (l.code, l.native.to_string())))
                .collect();
            for (k, (code, name)) in codes.iter().enumerate() {
                let cell = Rect::from_min_size(
                    Pos2::new(pr.left() + 8.0 + (k % cols) as f32 * cw_, pr.top() + 40.0 + (k / cols) as f32 * ch),
                    Vec2::new(cw_ - 4.0, ch - 4.0),
                );
                let id = Id::new(("lang", *code));
                let resp = ui.interact(cell, id, Sense::click());
                let selected = s.language == *code;
                let h = ui.ctx().animate_bool_with_time(id, resp.hovered(), 0.08);
                let p = ui.painter();
                let fill = if selected { with_alpha(theme.accent, 0.35) } else { with_alpha(theme.surface, h) };
                p.rect_filled(cell, widgets::cr(6.0), fill);
                p.text(Pos2::new(cell.left() + 10.0, cell.center().y), Align2::LEFT_CENTER, name, font(13.0), theme.text);
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if resp.clicked() {
                    new_lang = Some(code.to_string());
                    picker = false;
                }
            }
        }
        if check_now {
            self.updater.check(ctx.clone());
        }
        if picker != self.lang_picker {
            // native names need every script's font while the picker is open
            super::app::install_fonts(&ctx, crate::i18n::current(), picker);
        }
        self.lang_picker = picker;
        self.settings_scroll = scroll;
        self.settings_content_h = content_h;
        if let Some(code) = new_lang {
            s.language = code.clone();
            self.set_language(&ctx, &code);
            self.sfx(Sfx::Blip);
        }
        if s.sound && !self.settings.sound {
            self.settings.sound = true;
            self.sfx(Sfx::Plop);
        }
        let rings_changed = s.rings != self.settings.rings;
        if rings_changed {
            self.sfx(Sfx::Blip);
        }
        if let Some(n) = new_theme {
            s.theme = n.clone();
            self.theme = super::theme::by_name(&n);
            self.sfx(Sfx::Blip);
        }
        if s.folder_menu != self.settings.folder_menu {
            if let Err(e) = super::integration::set_folder_menu(s.folder_menu) {
                s.folder_menu = self.settings.folder_menu;
                self.toasts.push(e, self.theme.danger);
            }
        }
        if let Some(Some(done)) = self.cli_job.as_ref().map(|j| j.lock().unwrap().take()) {
            self.cli_job = None;
            if let Err(e) = done {
                self.toasts.push(trf("Couldn't install the command: {error}", &[("error", &e)]), self.theme.danger);
            }
        }
        if !s.personalized_sponsors && self.settings.personalized_sponsors {
            self.sponsors.forget_interests();
        }
        if reset_total {
            s.compressed_saved = 0;
            crate::compress::clear_counted_file();
        }
        let changed = serde_json::to_string(&s).ok() != serde_json::to_string(&self.settings).ok();
        crate::safety::set_protected(s.protected.clone());
        self.settings = s;
        if changed {
            self.settings.save();
        }
        if close {
            self.close_settings();
        }
    }
}
