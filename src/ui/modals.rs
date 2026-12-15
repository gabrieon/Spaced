//! Custom modal dialogs.

use super::app::{App, Modal, Target};
use super::theme::{lerp_color, with_alpha, Theme};
use super::widgets::{self, bold, cr, display, font, BtnStyle, Icon};
use crate::delete::Mode;
use crate::i18n::{tr, tr_phase, tr_reason, trf};
use crate::safety::Verdict;
use crate::sound::Sfx;
use crate::tree::fmt_size;
use crate::update::State as UpState;
use eframe::egui::{self, Align2, Color32, Id, Pos2, Rect, Sense, Shape, Stroke, Ui, Vec2};
use std::f32::consts::TAU;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// A made-up answer, for `SQD_AI_FAKE=1` screenshots of the result layout.
pub(super) const FAKE_ANSWER: &str = "## What is taking the space
\nYour home folder holds 175 GB, and 99 GB of that is AppData.\n\n## Safe to delete now\n\n- C:\\Users\\greyd\\AppData\\Local\\npm-cache — 7.9 GB. Download cache for Node packages; it rebuilds itself.\n- C:\\Users\\greyd\\AppData\\Local\\Temp — 3.5 GB. Temporary files of running programs.\n- C:\\Users\\greyd\\AppData\\Local\\NVIDIA — 11.5 GB. GPU shader cache; games rebuild it on first launch.\n\n## Check before you delete\n\n- C:\\Movies — 36 GB. Video files; keep what you still watch.\n- C:\\Users\\greyd\\AppData\\Local\\Programs — 13.6 GB. Apps installed for your user only.\n\n## Keep\n\n- C:\\Windows (49 GB) and C:\\ProgramData\\Microsoft — Windows itself.\n";

thread_local! {
    /// Rects registered inside modal closures (which can't borrow `App`).
    static MARKS: std::cell::RefCell<Vec<(String, Rect)>> = const { std::cell::RefCell::new(Vec::new()) };
}

pub(super) fn mark(name: impl Into<String>, rect: Rect) {
    MARKS.with(|m| m.borrow_mut().push((name.into(), rect)));
}

/// Draws backdrop + card; returns whether the backdrop was clicked.
pub(super) fn modal_frame(ctx: &egui::Context, opened: Instant, size: Vec2, theme: &Theme, add: impl FnOnce(&mut Ui, Rect)) -> bool {
    let screen = ctx.content_rect();
    let t = (opened.elapsed().as_secs_f32() / 0.18).min(1.0);
    let e = 1.0 - (1.0 - t).powi(3);
    let mut backdrop_clicked = false;
    egui::Area::new(Id::new("modal")).order(egui::Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
        let resp = ui.allocate_rect(screen, Sense::click());
        ui.painter().rect_filled(screen, cr(0.0), with_alpha(Color32::from_rgb(8, 5, 14), 0.55 * e));
        let size = Vec2::new(size.x.min(screen.width() - 32.0), size.y.min(screen.height() - 32.0));
        let card = Rect::from_center_size(screen.center() + Vec2::new(0.0, (1.0 - e) * 8.0), size);
        let p = ui.painter();
        widgets::shadow(p, card, 28.0, 1.6 * e, theme);
        p.rect_filled(card, cr(28.0), with_alpha(lerp_color(theme.m3_surface_container_high, theme.surface, 0.25), e));
        p.rect_stroke(card, cr(28.0), Stroke::new(1.0, with_alpha(theme.m3_outline_variant, e)), egui::StrokeKind::Inside);
        // gentle accent glow at the top
        let p2 = p.with_clip_rect(card);
        let _ = &p2;
        if resp.clicked() {
            if let Some(pos) = resp.interact_pointer_pos() {
                backdrop_clicked = !card.contains(pos);
            }
        }
        ui.scope_builder(egui::UiBuilder::new().max_rect(card), |ui| add(ui, card));
    });
    backdrop_clicked
}

pub(super) fn title(ui: &Ui, card: Rect, text: &str, sub: Option<&str>, theme: &Theme) {
    let p = ui.painter();
    p.text(card.left_top() + Vec2::new(28.0, 26.0), Align2::LEFT_TOP, text, display(19.0), theme.text);
    if let Some(s) = sub {
        p.text(card.left_top() + Vec2::new(28.0, 58.0), Align2::LEFT_TOP, s, font(12.5), theme.text_dim);
    }
}

pub(super) fn close_button(ui: &mut Ui, card: Rect, theme: &Theme) -> bool {
    let r = Rect::from_center_size(Pos2::new(card.right() - 30.0, card.top() + 32.0), Vec2::splat(30.0));
    mark("modal-close", r);
    widgets::icon_button(ui, r, Id::new("modal-close"), Icon::Close, theme, true).clicked()
}

/// "- ", "* ", "• " or "1. " at the start of a line: the text after it.
fn marker(line: &str) -> Option<&str> {
    let t = line.trim_start();
    for m in ["- ", "* ", "\u{2022} ", "\u{2013} "] {
        if let Some(r) = t.strip_prefix(m) {
            return Some(r);
        }
    }
    let (num, rest) = t.split_once(". ")?;
    if !num.is_empty() && num.len() <= 2 && num.chars().all(|c| c.is_ascii_digit()) {
        Some(rest)
    } else {
        None
    }
}

/// Drops the markdown marks the app does not draw.
fn clean(s: &str) -> String {
    s.trim_start_matches('#').trim().replace("**", "").replace('`', "")
}

pub(super) fn wrapped(ui: &Ui, pos: Pos2, width: f32, text: &str, f: egui::FontId, color: Color32) -> f32 {
    let g = ui.painter().layout(text.to_string(), f, color, width);
    let h = g.size().y;
    ui.painter().galley(pos, g, color);
    h
}

impl App {
    pub fn modal_ui(&mut self, ctx: &egui::Context) {
        let Some(modal) = self.modal.take() else { return };
        MARKS.with(|m| m.borrow_mut().clear());
        let keep = match modal {
            Modal::Settings => self.settings_modal(ctx),
            Modal::Shortcuts => self.shortcuts_modal(ctx),
            Modal::Ssh { host, path } => self.ssh_modal(ctx, host, path),
            Modal::Rclone { path, confirm_remove } => self.cloud_modal(ctx, path, confirm_remove),
            Modal::CloudAccount(f) => self.account_modal(ctx, f),
            Modal::ConfirmDelete { session, items, mode, backup_folder, backup_remote, ack, secure } => {
                self.confirm_delete_modal(ctx, session, items, mode, backup_folder, backup_remote, ack, secure)
            }
            Modal::ConfirmCompress { session, items, level, uncompress } => self.confirm_compress_modal(ctx, session, items, level, uncompress),
            Modal::Compressing { session, finished_at, uncompress } => self.compressing_modal(ctx, session, finished_at, uncompress),
            Modal::Deleting { session, finished_at } => self.deleting_modal(ctx, session, finished_at),
            Modal::Error { title: t, message } => self.error_modal(ctx, t, message),
            Modal::SshAuth { host, path, secret, retry } => self.ssh_auth_modal(ctx, host, path, secret, retry),
            Modal::Update { scroll, content_h } => self.update_modal(ctx, scroll, content_h),
            Modal::Ai { session, question, key, url, model, job, chat, scroll, content_h } => self.ai_modal(ctx, session, question, key, url, model, job, chat, scroll, content_h),
            Modal::ExportImport { session, pasted, scroll, content_h, include_personal } => self.export_import_modal(ctx, session, pasted, scroll, content_h, include_personal),
            Modal::Advice { session, scroll, content_h } => self.advice_modal(ctx, session, scroll, content_h),
            Modal::DupesConfirm { ack, permanent } => self.dupes_confirm_modal(ctx, ack, permanent),
            Modal::DupesRemoving { finished_at } => self.dupes_removing_modal(ctx, finished_at),
        };
        // a modal may have opened another one
        if self.modal.is_none() {
            self.modal = keep;
        }
        for (name, rect) in MARKS.with(|m| std::mem::take(&mut *m.borrow_mut())) {
            self.mark(name, rect);
        }
    }

    fn shortcuts_modal(&mut self, ctx: &egui::Context) -> Option<Modal> {
        let theme = self.theme.clone();
        let mut close = false;
        let rows: [(&str, &str); 8] = [
            ("Esc", tr("Back one folder, or close this window")),
            ("Backspace", tr("Go up one folder")),
            ("Double-click", tr("Zoom into a folder or a slice")),
            ("Drag", tr("Collect a row or slice for deletion")),
            ("Delete", tr("Collect the selected row")),
            ("Ctrl + ,", tr("Open Settings")),
            ("F1", tr("Show this list")),
            ("Ctrl + Q", tr("Quit, after the scan stops")),
        ];
        let card_h = 108.0 + rows.len() as f32 * 30.0 + 60.0;
        let bd = modal_frame(ctx, self.modal_opened, Vec2::new(520.0, card_h), &theme, |ui, card| {
            title(ui, card, tr("Keyboard shortcuts"), Some(tr("The keys that do the most, without the mouse.")), &theme);
            close = close_button(ui, card, &theme);
            let x0 = card.left() + 28.0;
            let w = card.width() - 56.0;
            let mut y = card.top() + 96.0;
            for (key, what) in rows {
                let p = ui.painter();
                p.rect_filled(Rect::from_min_size(Pos2::new(x0, y - 10.0), Vec2::new(112.0, 24.0)), cr(6.0), with_alpha(theme.surface_hi, 0.9));
                p.text(Pos2::new(x0 + 10.0, y + 2.0), Align2::LEFT_CENTER, key, bold(12.0), theme.text);
                let what = widgets::truncate(p, what, &font(12.5), w - 126.0);
                p.text(Pos2::new(x0 + 126.0, y + 2.0), Align2::LEFT_CENTER, what, font(12.5), theme.text_dim);
                y += 30.0;
            }
            let b = Rect::from_min_size(Pos2::new(card.right() - 128.0, card.bottom() - 56.0), Vec2::new(100.0, 36.0));
            close |= widgets::button(ui, b, Id::new("keys-ok"), tr("Got it"), None, BtnStyle::Primary, &theme).clicked();
        });
        if close || bd { None } else { Some(Modal::Shortcuts) }
    }

    fn ssh_auth_modal(&mut self, ctx: &egui::Context, host: String, path: String, mut secret: String, retry: bool) -> Option<Modal> {
        let theme = self.theme.clone();
        let mut close = false;
        let mut go = false;
        let bd = modal_frame(ctx, self.modal_opened, Vec2::new(500.0, 290.0), &theme, |ui, card| {
            title(ui, card, tr("Authentication needed"), Some(&trf("{host} needs your SSH key passphrase or password.", &[("host", &host)])), &theme);
            close = close_button(ui, card, &theme);
            let x0 = card.left() + 28.0;
            let w = card.width() - 56.0;
            let mut y = card.top() + 96.0;
            ui.painter().text(Pos2::new(x0, y), Align2::LEFT_TOP, tr("PASSPHRASE OR PASSWORD"), bold(11.0), theme.text_faint);
            y += 18.0;
            let r = Rect::from_min_size(Pos2::new(x0, y), Vec2::new(w, 38.0));
            let id = Id::new("ssh-secret");
            {
                let p = ui.painter();
                p.rect_filled(r, cr(6.0), with_alpha(theme.bg_bottom, 0.9));
                p.rect_stroke(r, cr(6.0), Stroke::new(1.0, if retry { theme.danger } else { theme.accent }), egui::StrokeKind::Inside);
            }
            let edit = egui::TextEdit::singleline(&mut secret)
                .id(id)
                .password(true)
                .frame(egui::Frame::NONE)
                .font(font(14.0))
                .text_color(theme.text)
                .desired_width(w - 24.0)
                .vertical_align(egui::Align::Center);
            let resp = ui.put(r.shrink2(Vec2::new(12.0, 0.0)), edit);
            if !resp.has_focus() && secret.is_empty() {
                resp.request_focus();
            }
            if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                go = true;
            }
            y += 48.0;
            let note = if retry { tr("That didn't work, please try again.") } else { tr("Kept in memory for this session only, never saved to disk.") };
            ui.painter().text(Pos2::new(x0, y), Align2::LEFT_TOP, note, font(12.0), if retry { theme.danger } else { theme.text_faint });
            let b = Rect::from_min_size(Pos2::new(card.right() - 150.0, card.bottom() - 60.0), Vec2::new(122.0, 36.0));
            go |= widgets::button_ex(ui, b, Id::new("auth-go"), tr("Connect"), Some(Icon::Bolt), BtnStyle::Primary, &theme, !secret.is_empty()).clicked();
            let c = Rect::from_min_size(Pos2::new(card.right() - 260.0, card.bottom() - 60.0), Vec2::new(100.0, 36.0));
            close |= widgets::button(ui, c, Id::new("auth-cancel"), tr("Cancel"), None, BtnStyle::Ghost, &theme).clicked();
        });
        if go && !secret.is_empty() {
            crate::scan::remote::set_secret(&host, secret);
            self.modal = None;
            self.start_session(Target::Ssh { host, path });
            return None;
        }
        if close || bd {
            self.ssh_tried.remove(&host);
            None
        } else {
            Some(Modal::SshAuth { host, path, secret, retry })
        }
    }

    /// A newer version: what is new in it, and update or restart now, or later.
    fn update_modal(&mut self, ctx: &egui::Context, mut scroll: f32, mut content_h: f32) -> Option<Modal> {
        use crate::update::{Note, State as UpState};
        let theme = self.theme.clone();
        let state = self.updater.state();
        let release = self.updater.latest.lock().unwrap().clone()?;
        let (action, sub, enabled) = match &state {
            UpState::Ready(_) if self.update_restart => {
                crate::update::restart();
                return None;
            }
            UpState::Ready(v) => (tr("Restart now").to_string(), Some(trf("{version} is ready — restart to update", &[("version", v)])), true),
            UpState::Available(_) => (tr("Update now").to_string(), None, true),
            UpState::Downloading => {
                let d = self.updater.downloaded.load(Ordering::Relaxed);
                let total = self.updater.total.load(Ordering::Relaxed).max(1);
                (trf("Downloading {percent}%", &[("percent", &(d * 100 / total))]), Some(tr("Downloading update…").to_string()), false)
            }
            // the update failed or went away: the ribbon and Settings say so
            _ => return None,
        };
        let lines = crate::update::notes(&release.notes);
        let head = if sub.is_some() { 92.0 } else { 70.0 };
        let (mut later, mut go) = (false, false);
        let size = Vec2::new(560.0, (head + content_h + 78.0).clamp(230.0, 640.0));
        let bd = modal_frame(ctx, self.modal_opened, size, &theme, |ui, card| {
            title(ui, card, &trf("Version {version} is available", &[("version", &release.version)]), sub.as_deref(), &theme);
            let (x0, w) = (card.left() + 28.0, card.width() - 56.0);
            // Scrollable middle: title and buttons stay put.
            let body = Rect::from_min_max(Pos2::new(card.left(), card.top() + head), Pos2::new(card.right(), card.bottom() - 70.0));
            if ui.rect_contains_pointer(body) {
                scroll -= ui.input(|i| i.smooth_scroll_delta.y);
            }
            scroll = scroll.clamp(0.0, (content_h - body.height()).max(0.0));
            ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
                ui.set_clip_rect(body.intersect(ui.clip_rect()));
                let top = body.top() + 4.0 - scroll;
                let mut y = top;
                let p = ui.painter().clone();
                p.text(Pos2::new(x0, y), Align2::LEFT_TOP, tr("WHAT'S NEW"), bold(11.0), theme.text_faint);
                y += 24.0;
                for line in &lines {
                    match line {
                        Note::Heading(h) => {
                            y += 6.0;
                            y += wrapped(ui, Pos2::new(x0, y), w, h, bold(13.5), theme.text) + 8.0;
                        }
                        Note::Text(t) => y += wrapped(ui, Pos2::new(x0, y), w, t, font(13.0), theme.text_dim) + 8.0,
                        Note::Bullet(lead, rest) => {
                            p.circle_filled(Pos2::new(x0 + 5.0, y + 8.5), 2.2, theme.text_faint);
                            let mut job = egui::text::LayoutJob::default();
                            job.wrap.max_width = w - 18.0;
                            if !lead.is_empty() {
                                job.append(lead, 0.0, egui::TextFormat { font_id: bold(13.0), color: theme.text, ..Default::default() });
                            }
                            let rest = if lead.is_empty() { rest.clone() } else { format!(" {rest}") };
                            job.append(&rest, 0.0, egui::TextFormat { font_id: font(13.0), color: theme.text_dim, ..Default::default() });
                            let g = p.layout_job(job);
                            y += g.size().y + 8.0;
                            p.galley(Pos2::new(x0 + 18.0, y - g.size().y - 8.0), g, theme.text_dim);
                        }
                    }
                }
                content_h = y - top + 8.0;
            });
            // scrollbar, when the notes are longer than the window
            let max_scroll = (content_h - body.height()).max(0.0);
            if max_scroll > 0.0 {
                let track = Rect::from_min_max(Pos2::new(card.right() - 11.0, body.top() + 4.0), Pos2::new(card.right() - 6.0, body.bottom() - 4.0));
                let thumb_h = (track.height() * body.height() / content_h).max(28.0);
                let t = scroll / max_scroll;
                let thumb = Rect::from_min_size(Pos2::new(track.left(), track.top() + (track.height() - thumb_h) * t), Vec2::new(track.width(), thumb_h));
                let resp = ui.interact(thumb.expand2(Vec2::new(4.0, 0.0)), Id::new("update-scroll"), Sense::drag());
                if resp.dragged() {
                    scroll = (scroll + resp.drag_delta().y * max_scroll / (track.height() - thumb_h).max(1.0)).clamp(0.0, max_scroll);
                }
                let h = ui.ctx().animate_bool_with_time(Id::new("update-scroll-h"), resp.hovered() || resp.dragged(), 0.1);
                let p = ui.painter();
                p.rect_filled(track, widgets::cr(3.0), with_alpha(theme.stroke, 0.35));
                p.rect_filled(thumb, widgets::cr(3.0), lerp_color(with_alpha(theme.text_faint, 0.8), theme.text_dim, h));
            }
            let p = ui.painter();
            p.line_segment([Pos2::new(x0, body.bottom() + 4.0), Pos2::new(x0 + w, body.bottom() + 4.0)], Stroke::new(1.0, with_alpha(theme.stroke, 0.7)));
            let width = |label: &str| p.layout_no_wrap(label.to_string(), bold(13.0), theme.text).size().x + 40.0;
            let (wa, wl) = (width(&action).max(120.0), width(tr("Later")).max(90.0));
            let ra = Rect::from_min_size(Pos2::new(card.right() - 28.0 - wa, card.bottom() - 54.0), Vec2::new(wa, 36.0));
            let rl = Rect::from_min_size(Pos2::new(ra.left() - 10.0 - wl, ra.top()), Vec2::new(wl, 36.0));
            mark("update-later", rl);
            mark("update-go", ra);
            later = widgets::button(ui, rl, Id::new("update-later"), tr("Later"), None, BtnStyle::Subtle, &theme).clicked();
            go = widgets::button_ex(ui, ra, Id::new("update-go"), &action, None, BtnStyle::Primary, &theme, enabled).clicked();
        });
        if go {
            match state {
                UpState::Ready(_) => crate::update::restart(),
                UpState::Available(r) => {
                    self.update_restart = true;
                    self.updater.install(r, ctx.clone());
                }
                _ => {}
            }
        }
        if later || bd {
            // the ribbon stays; an update already started goes on in the background
            self.update_restart = false;
            return None;
        }
        Some(Modal::Update { scroll, content_h })
    }

    fn error_modal(&mut self, ctx: &egui::Context, t: String, message: String) -> Option<Modal> {
        let theme = self.theme.clone();
        let mut close = false;
        let bd = modal_frame(ctx, self.modal_opened, Vec2::new(460.0, 220.0), &theme, |ui, card| {
            title(ui, card, &t, None, &theme);
            wrapped(ui, card.left_top() + Vec2::new(28.0, 66.0), card.width() - 56.0, &message, font(13.0), theme.text_dim);
            let b = Rect::from_min_size(Pos2::new(card.right() - 128.0, card.bottom() - 60.0), Vec2::new(100.0, 36.0));
            close = widgets::button(ui, b, Id::new("err-ok"), tr("OK"), None, BtnStyle::Primary, &theme).clicked();
        });
        if close || bd { None } else { Some(Modal::Error { title: t, message }) }
    }

    fn settings_modal(&mut self, ctx: &egui::Context) -> Option<Modal> {
        let theme = self.theme.clone();
        let themes = self.themes.clone();
        let mut close = false;
        let mut new_theme: Option<String> = None;
        let mut reset_total = false;
        let mut s = self.settings.clone();
        let upd = self.updater.state();
        let mut check_now = false;
        let gl_error = self.gl_error.clone();
        let mut picker = self.lang_picker;
        let mut lang_btn = Rect::NOTHING;
        let mut new_lang: Option<String> = None;
        let mut scroll = self.settings_scroll;
        let mut content_h = self.settings_content_h;
        let bd = modal_frame(ctx, self.modal_opened, Vec2::new(620.0, 760.0), &theme, |ui, card| {
            title(ui, card, tr("Settings"), Some(tr("Appearance, sounds and behaviour.")), &theme);
            close = close_button(ui, card, &theme);
            let x0 = card.left() + 28.0;
            let w = card.width() - 56.0;
            // Scrollable middle: title and footer stay put.
            let body = Rect::from_min_max(Pos2::new(card.left(), card.top() + 88.0), Pos2::new(card.right(), card.bottom() - 66.0));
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
                ui.painter().text(Pos2::new(x0, y), Align2::LEFT_TOP, tr("THEME"), bold(11.0), theme.text_faint);
                y += 20.0;
                // A compact, accessible choice row is easier to scan than a theme gallery.
                let gap = 10.0;
                let tw = (w - gap) / 2.0;
                let th = 42.0;
                for (k, t) in themes.iter().enumerate() {
                    let r = Rect::from_min_size(Pos2::new(x0 + k as f32 * (tw + gap), y), Vec2::new(tw, th));
                    mark(format!("theme:{}", t.name), r);
                    let selected = t.name == theme.name;
                    if widgets::button(ui, r, Id::new(("theme-choice", t.name)), t.name, None,
                        if selected { BtnStyle::Primary } else { BtnStyle::Subtle }, &theme).clicked() {
                        new_theme = Some(t.name.to_string());
                    }
                }
                y += th + 18.0;

                // language
                let lang_row = Rect::from_min_size(Pos2::new(x0, y), Vec2::new(w, 44.0));
                {
                    let p = ui.painter();
                    p.text(Pos2::new(x0, lang_row.top() + 12.0), Align2::LEFT_CENTER, tr("Language"), bold(13.5), theme.text);
                    p.text(Pos2::new(x0, lang_row.top() + 30.0), Align2::LEFT_CENTER, tr("Automatic follows your system language"), font(11.5), theme.text_dim);
                }
                let current = if s.language == "auto" {
                    trf("Automatic ({language})", &[("language", &crate::i18n::lang(crate::i18n::current()).native)])
                } else {
                    crate::i18n::lang(&s.language).native.to_string()
                };
                let lb = Rect::from_min_size(Pos2::new(x0 + w - 220.0, lang_row.top() + 6.0), Vec2::new(220.0, 32.0));
                lang_btn = lb;
            if widgets::button(ui, lb, Id::new("lang-btn"), &current, Some(Icon::Forward), BtnStyle::Subtle, &theme).clicked() {
                    picker = !picker;
                }
                y += 50.0;

                // chart style: sunburst or treemap
                {
                    let p = ui.painter();
                    p.text(Pos2::new(x0, y + 12.0), Align2::LEFT_CENTER, tr("Chart style"), bold(13.5), theme.text);
                    p.text(Pos2::new(x0, y + 30.0), Align2::LEFT_CENTER, tr("Rings (sunburst) or nested boxes (treemap)"), font(11.5), theme.text_dim);
                }
                for (k, (value, label)) in [("sunburst", tr("Sunburst")), ("treemap", tr("Treemap"))].into_iter().enumerate() {
                    let r = Rect::from_min_size(Pos2::new(x0 + w - 220.0 + k as f32 * 112.0, y + 6.0), Vec2::new(108.0, 32.0));
                    let style = if s.chart_style == value { BtnStyle::Primary } else { BtnStyle::Subtle };
                    if widgets::button(ui, r, Id::new(("chart-style", k)), label, None, style, &theme).clicked() {
                        s.chart_style = value.to_string();
                    }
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
                    let r = Rect::from_min_size(Pos2::new(x0, y), Vec2::new(w, 44.0));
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
                p.text(Pos2::new(x0, y + 12.0), Align2::LEFT_CENTER, tr("Chart depth"), bold(13.5), theme.text);
                p.text(Pos2::new(x0, y + 30.0), Align2::LEFT_CENTER, trf("{rings} rings — fewer is faster on old machines", &[("rings", &s.rings)]), font(11.5), theme.text_dim);
                let sr = Rect::from_min_size(Pos2::new(x0 + w - 200.0, y + 8.0), Vec2::new(200.0, 28.0));
                widgets::stepper(ui, sr, Id::new("rings"), &mut s.rings, 3, 9, &theme);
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
                p.text(Pos2::new(x0, y + 12.0), Align2::LEFT_CENTER, tr("Folder menu"), bold(13.5), theme.text);
                let sub = widgets::truncate(p, folder_menu, &font(11.5), w - 60.0);
                p.text(Pos2::new(x0, y + 30.0), Align2::LEFT_CENTER, sub, font(11.5), theme.text_dim);
                let tgl = Rect::from_center_size(Pos2::new(x0 + w - 22.0, y + 22.0), Vec2::new(44.0, 26.0));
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
                p.text(Pos2::new(x0, y + 12.0), Align2::LEFT_CENTER, tr("Command-line tool"), bold(13.5), theme.text);
                let room = if matches!(status, Cli::Missing(_)) { w - 130.0 } else { w };
                let sub = widgets::truncate(p, &sub, &font(11.5), room);
                p.text(Pos2::new(x0, y + 30.0), Align2::LEFT_CENTER, sub, font(11.5), theme.text_dim);
                if matches!(status, Cli::Missing(_)) {
                    let b = Rect::from_min_size(Pos2::new(x0 + w - 116.0, y + 6.0), Vec2::new(116.0, 32.0));
                    let label = if installing { tr("Installing…") } else { tr("Install") };
                    if widgets::button_ex(ui, b, Id::new("cli-install"), label, None, BtnStyle::Subtle, &theme, !installing).clicked() {
                        let job = Arc::new(Mutex::new(None));
                        let (slot, ctx) = (job.clone(), ui.ctx().clone());
                        std::thread::spawn(move || {
                            *slot.lock().unwrap() = Some(super::integration::install_cli(false));
                            ctx.request_repaint();
                        });
                        self.cli_job = Some(job);
                    }
                }
                y += 50.0;

                // saved-so-far total from compression: reset it to zero
                {
                    let p = ui.painter();
                    p.text(Pos2::new(x0, y + 12.0), Align2::LEFT_CENTER, tr("Saved so far"), bold(13.5), theme.text);
                    let sub = trf("Space saved by compression: {size}", &[("size", &fmt_size(s.compressed_saved))]);
                    let sub = widgets::truncate(p, &sub, &font(11.5), w - 170.0);
                    p.text(Pos2::new(x0, y + 30.0), Align2::LEFT_CENTER, sub, font(11.5), theme.text_dim);
                    let rb = Rect::from_min_size(Pos2::new(x0 + w - 158.0, y + 6.0), Vec2::new(158.0, 32.0));
                    mark("reset-total", rb);
                    if widgets::button_ex(ui, rb, Id::new("reset-total"), tr("Reset total"), None, BtnStyle::Subtle, &theme, s.compressed_saved > 0).clicked() {
                        reset_total = true;
                    }
                }
                y += 50.0;

                end_y = y - top + 32.0;
            });
            content_h = end_y;
            if max_scroll > 0.0 {
                // soft fades hint that there is more
                let p = ui.painter();
                let bg = lerp_color(theme.surface, theme.bg_top, 0.3);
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
            let y = card.bottom() - 62.0;
            let p = ui.painter();
            p.line_segment([Pos2::new(x0, y), Pos2::new(x0 + w, y)], Stroke::new(1.0, with_alpha(theme.stroke, 0.7)));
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
            let bw = (p.layout_no_wrap(tr("Check for updates").to_string(), bold(13.0), theme.text).size().x + 52.0).clamp(160.0, w * 0.55);
            let line = widgets::truncate(p, &line, &font(12.0), w - bw - 12.0);
            p.text(Pos2::new(x0, y + 26.0), Align2::LEFT_CENTER, line, font(12.0), theme.text_dim);
            let b = Rect::from_min_size(Pos2::new(x0 + w - bw, y + 10.0), Vec2::new(bw, 32.0));
            check_now = widgets::button(ui, b, Id::new("check-upd"), tr("Check for updates"), Some(Icon::Refresh), BtnStyle::Subtle, &theme).clicked();
            if picker {
                // grid of languages drawn over the settings card
                let cols = 3;
                let (cw, ch) = ((w - 16.0) / cols as f32, 30.0);
                let n = crate::i18n::LANGS.len() + 1;
                let rows_n = n.div_ceil(cols);
                let pr = Rect::from_min_size(Pos2::new(x0, card.top() + 90.0), Vec2::new(w, rows_n as f32 * ch + 56.0));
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
                        Pos2::new(pr.left() + 8.0 + (k % cols) as f32 * cw, pr.top() + 40.0 + (k / cols) as f32 * ch),
                        Vec2::new(cw - 4.0, ch - 4.0),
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
        });
        if check_now {
            self.updater.check(ctx.clone());
        }
        if picker != self.lang_picker {
            // native names need every script's font while the picker is open
            crate::ui::app::install_fonts(ctx, crate::i18n::current(), picker);
        }
        self.lang_picker = picker;
        self.settings_scroll = scroll;
        self.settings_content_h = content_h;
        if let Some(code) = new_lang {
            s.language = code.clone();
            self.set_language(ctx, &code);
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
        self.settings = s;
        if changed {
            self.settings.save();
        }
        if close || bd { None } else { Some(Modal::Settings) }
    }

    /// Built-in advice: what is safe, what to check and what to keep. No
    /// network, no key, no model: it reads the tree and the safety rules.
    fn advice_modal(&mut self, ctx: &egui::Context, session: usize, mut scroll: f32, mut content_h: f32) -> Option<Modal> {
        use crate::advisor::Class;
        let theme = self.theme.clone();
        let (mut close, mut collect, mut ask_ai) = (false, false, false);
        let Some(s) = self.sessions.get(session) else { return None };
        let findings = {
            let t = s.tree.read().unwrap();
            crate::advisor::advice(&t, &crate::safety::Rules::current())
        };
        let safe: u64 = findings.iter().filter(|f| f.class == Class::Safe).map(|f| f.size).sum();
        let check: u64 = findings.iter().filter(|f| f.class == Class::Check).map(|f| f.size).sum();
        let bd = modal_frame(ctx, self.modal_opened, Vec2::new(660.0, 620.0), &theme, |ui, card| {
            title(ui, card, tr("What can I delete?"), Some(&tr("Built-in advice: it works offline and nothing is sent.")), &theme);
            close = close_button(ui, card, &theme);
            let x0 = card.left() + 28.0;
            let w = card.width() - 56.0;
            {
                let p = ui.painter();
                p.text(Pos2::new(x0, card.top() + 92.0), Align2::LEFT_TOP, trf("{size} can be freed now", &[("size", &fmt_size(safe))]), bold(15.0), theme.ok);
                p.text(
                    Pos2::new(x0, card.top() + 114.0),
                    Align2::LEFT_TOP,
                    trf("{size} needs your decision", &[("size", &fmt_size(check))]),
                    font(12.5),
                    theme.text_dim,
                );
            }
            let body = Rect::from_min_max(Pos2::new(card.left(), card.top() + 144.0), Pos2::new(card.right(), card.bottom() - 80.0));
            if ui.rect_contains_pointer(body) {
                scroll -= ui.input(|i| i.smooth_scroll_delta.y);
            }
            scroll = scroll.clamp(0.0, (content_h - body.height()).max(0.0));
            ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
                ui.set_clip_rect(body.intersect(ui.clip_rect()));
                let top = body.top() - scroll;
                let mut y = top;
                let sections = [
                    (Class::Safe, tr("SAFE TO DELETE NOW"), theme.ok, 30),
                    (Class::Check, tr("CHECK BEFORE YOU DELETE"), theme.warn, 30),
                    (Class::Keep, tr("KEEP"), theme.text_faint, 5),
                ];
                for (class, heading, color, max) in sections {
                    let items: Vec<&crate::advisor::Finding> = findings.iter().filter(|f| f.class == class).collect();
                    if items.is_empty() {
                        continue;
                    }
                    ui.painter().text(Pos2::new(x0, y), Align2::LEFT_TOP, heading, bold(11.0), color);
                    y += 20.0;
                    for f in items.iter().take(max) {
                        let r = Rect::from_min_size(Pos2::new(x0, y), Vec2::new(w, 44.0));
                        let p = ui.painter();
                        p.rect_filled(r, cr(8.0), with_alpha(theme.bg_bottom, 0.35));
                        p.text(Pos2::new(r.left() + 12.0, r.top() + 9.0), Align2::LEFT_TOP, widgets::truncate(p, &f.rel, &bold(12.5), w - 130.0), bold(12.5), theme.text);
                        p.text(Pos2::new(r.left() + 12.0, r.top() + 26.0), Align2::LEFT_TOP, widgets::truncate(p, f.what, &font(10.5), w - 130.0), font(10.5), theme.text_dim);
                        p.text(Pos2::new(r.right() - 12.0, r.center().y), Align2::RIGHT_CENTER, fmt_size(f.size), bold(12.5), theme.text_dim);
                        y += 48.0;
                    }
                    if items.len() > max {
                        ui.painter().text(Pos2::new(x0, y), Align2::LEFT_TOP, trf("and {count} more…", &[("count", &(items.len() - max))]), font(11.5), theme.text_faint);
                        y += 22.0;
                    }
                    y += 12.0;
                }
                if findings.is_empty() {
                    ui.painter().text(
                        Pos2::new(x0, y),
                        Align2::LEFT_TOP,
                        tr("Nothing large enough to comment on. Use Ask AI for a closer look."),
                        font(12.5),
                        theme.text_dim,
                    );
                    y += 24.0;
                }
                content_h = y - top + 8.0;
            });
            // soft edge above the buttons: a half row never looks cut
            let bg = lerp_color(theme.m3_surface_container_high, theme.surface, 0.25);
            let fr = Rect::from_min_max(Pos2::new(body.left(), body.bottom() - 16.0), Pos2::new(body.right(), body.bottom()));
            widgets::vgradient(ui.painter(), fr, with_alpha(bg, 0.0), bg);
            let ok = Rect::from_min_size(Pos2::new(card.right() - 28.0 - 212.0, card.bottom() - 54.0), Vec2::new(212.0, 38.0));
            mark("advice-collect", ok);
            collect = widgets::button_ex(ui, ok, Id::new("advice-collect"), tr("Put safe items in the bin"), Some(Icon::Trash), BtnStyle::Primary, &theme, safe > 0).clicked();
            let ai = Rect::from_min_size(Pos2::new(x0, card.bottom() - 54.0), Vec2::new(150.0, 38.0));
            ask_ai = widgets::button(ui, ai, Id::new("advice-ai"), tr("Ask AI"), Some(Icon::Sparkle), BtnStyle::Ghost, &theme).clicked();
        });
        if collect {
            let mut n = 0;
            let mut added = 0u64;
            if let Some(s) = self.sessions.get_mut(session) {
                for f in findings.iter().filter(|f| f.class == Class::Safe) {
                    if s.collect(f.node) {
                        n += 1;
                        added += f.size;
                    }
                }
            }
            let msg = trf("{count} items ({size}) added to the bin", &[("count", &n), ("size", &fmt_size(added))]);
            self.toasts.push(msg, self.theme.ok);
            return None;
        }
        if ask_ai {
            self.open_modal(Modal::Ai {
                session,
                question: crate::ai::DEFAULT_QUESTION.to_string(),
                key: self.settings.ai_key.clone(),
                url: self.settings.ai_url.clone(),
                model: self.settings.ai_model.clone(),
                job: None,
                chat: Vec::new(),
                scroll: 0.0,
                content_h: 0.0,
            });
            return None;
        }
        if close || bd {
            return None;
        }
        Some(Modal::Advice { session, scroll, content_h })
    }

    /// Ask an AI about the open scan. The talk runs on a thread; this window
    /// polls it. Nothing is sent until the user presses Ask.
    #[allow(clippy::too_many_arguments)]
    fn ai_modal(
        &mut self,
        ctx: &egui::Context,
        session: usize,
        mut question: String,
        mut key: String,
        mut url: String,
        mut model: String,
        mut job: Option<Arc<crate::ai::Job>>,
        mut chat: Vec<crate::ai::Turn>,
        mut scroll: f32,
        mut content_h: f32,
    ) -> Option<Modal> {
        let theme = self.theme.clone();
        let (mut close, mut go, mut open_settings, mut find_local, mut share) = (false, false, false, false, false);
        let (mut dl_start, mut local_use, mut local_del) = (false, false, false);
        let local_on = self.settings.ai_local;
        let local_ready = crate::localai::is_downloaded();
        let dl_busy = self.local_dl.as_ref().is_some_and(|d| !d.is_finished());
        // a finished download: tell the user, then forget the state
        if let Some(d) = self.local_dl.as_ref() {
            if d.is_finished() {
                if let Some(r) = d.take_result() {
                    match r {
                        Ok(()) => self.toasts.push(tr("Small AI is ready. Press Ask to use it.").to_string(), self.theme.ok),
                        Err(e) => self.toasts.push(e, self.theme.danger),
                    }
                }
                self.local_dl = None;
            }
        }
        // an answer arrived: keep it in the talk, and free the job
        if let Some(j) = job.as_ref() {
            if let Some(r) = j.result() {
                match r {
                    Ok(a) => chat.push(crate::ai::Turn { me: false, text: a, err: false }),
                    Err(e) => chat.push(crate::ai::Turn { me: false, text: e, err: true }),
                }
                job = None;
            }
        }
        let running = job.is_some();
        let ready = !local_on && crate::ai::configured(&self.settings.ai_url, &self.settings.ai_key);
        let usable = ready || (local_on && local_ready);
        if dl_busy || running {
            ctx.request_repaint_after(std::time::Duration::from_millis(120));
        }
        let title_text = tr("Ask AI about this scan");
        let sub_text = if local_on {
            tr("The small AI runs on this computer. Nothing is sent.")
        } else {
            tr("Your own key. Only a summary of the scan is sent, and only when you ask.")
        };
        let bd = modal_frame(ctx, self.modal_opened, Vec2::new(640.0, 660.0), &theme, |ui, card| {
            title(ui, card, title_text, Some(sub_text), &theme);
            close = close_button(ui, card, &theme);
            let x0 = card.left() + 28.0;
            let w = card.width() - 56.0;
            let body = Rect::from_min_max(Pos2::new(card.left(), card.top() + 92.0), Pos2::new(card.right(), card.bottom() - 84.0));
            let show_small = !running && chat.is_empty();
            let mut y = body.top();
            if show_small {
                // small AI on this computer: download once, no key, no internet after
                ui.painter().text(Pos2::new(x0, y), Align2::LEFT_TOP, tr("SMALL AI ON THIS COMPUTER"), bold(11.0), theme.text_faint);
                y += 18.0;
                let small = cfg!(feature = "localai");
                let btn_w = 150.0;
                let br = Rect::from_min_size(Pos2::new(x0 + w - btn_w, y), Vec2::new(btn_w, 30.0));
                if small && !local_ready && !dl_busy {
                    if widgets::button(ui, br, Id::new("ai-local-dl"), tr("Download (397 MB)"), None, BtnStyle::Subtle, &theme).clicked() {
                        dl_start = true;
                    }
                } else if local_ready {
                    if widgets::button(ui, br, Id::new("ai-local-del"), tr("Delete model"), None, BtnStyle::Ghost, &theme).clicked() {
                        local_del = true;
                    }
                }
                let tgl = Rect::from_center_size(Pos2::new(x0 + 22.0, y + 15.0), Vec2::new(44.0, 26.0));
                let mut use_it = local_on;
                if small && widgets::toggle(ui, tgl, Id::new("ai-local-on"), &mut use_it, &theme).changed() {
                    local_use = true;
                }
                ui.painter().text(Pos2::new(x0 + 52.0, y + 15.0), Align2::LEFT_CENTER, tr("Use small AI on this computer"), bold(12.5), theme.text);
                y += 38.0;
                if dl_busy {
                    let done = self.local_dl.as_ref().map(|d| d.bytes()).unwrap_or(0);
                    let frac = (done as f32 / crate::localai::MODEL_SIZE as f32).clamp(0.0, 1.0);
                    let bar = Rect::from_min_size(Pos2::new(x0, y), Vec2::new(w, 10.0));
                    widgets::progress_bar(ui.painter(), bar, Some(frac), &theme, self.time, None);
                    y += 16.0;
                    let pct = (frac * 100.0) as u64;
                    let msg = trf("Downloading small AI… {pct}%", &[("pct", &pct.to_string())]);
                    y += wrapped(ui, Pos2::new(x0, y), w, &msg, font(12.0), theme.text_dim) + 4.0;
                }
                let note = if local_ready {
                    tr("The small AI is on this computer. Nothing leaves it. Turn it on, then press Ask.")
                } else if small {
                    tr("No key. The model (Qwen3 0.6B, about 397 MB) runs on this computer. The first answer is slow and can make mistakes. Cloud AI is better.")
                } else {
                    tr("This version of the app has no small AI. Use a provider with a key, or Ollama on this computer.")
                };
                y += wrapped(ui, Pos2::new(x0, y + 2.0), w, note, font(11.5), theme.text_faint);
            }
            let mut y2 = y + 18.0;
            if !ready && chat.is_empty() {
                // the setup form scrolls when the window is short
                if ui.rect_contains_pointer(body) {
                    scroll -= ui.input(|i| i.smooth_scroll_delta.y);
                }
                let from = y2;
                let area = Rect::from_min_max(Pos2::new(body.left(), from), Pos2::new(body.right(), body.bottom()));
                let max_scroll = (content_h - area.height()).max(0.0);
                scroll = scroll.clamp(0.0, max_scroll);
                ui.scope_builder(egui::UiBuilder::new().max_rect(area), |ui| {
                ui.set_clip_rect(area.intersect(ui.clip_rect()));
                let mut y = from - scroll;
                ui.painter().text(Pos2::new(x0, y), Align2::LEFT_TOP, tr("PROVIDER"), bold(11.0), theme.text_faint);
                y += 18.0;
                let presets = [
                    ("OpenAI", "https://api.openai.com/v1", "gpt-4o-mini"),
                    ("OpenRouter", "https://openrouter.ai/api/v1", "openai/gpt-4o-mini"),
                    ("Groq", "https://api.groq.com/openai/v1", "llama-3.3-70b-versatile"),
                    (tr("Ollama (local)"), "http://localhost:11434/v1", "llama3.1"),
                    // Puter's OpenAI-compatible address. The key field holds the
                    // user's Puter auth token; usage runs on their own account.
                    ("Puter", "https://api.puter.com/puterai/openai/v1", "gpt-5.4-nano"),
                    // OmniRoute: one address in front of many providers, with
                    // automatic fallback. The local gateway needs no key.
                    (tr("OmniRoute (local)"), "http://localhost:20128/v1", "auto"),
                    (tr("OmniRoute Cloud"), "https://cloud.omniroute.online/v1", "auto"),
                ];
                let bw = (w - 18.0) / 2.0;
                for (k, (name, u, m)) in presets.iter().enumerate() {
                    let r = Rect::from_min_size(Pos2::new(x0 + (k % 2) as f32 * (bw + 18.0), y + (k / 2) as f32 * 42.0), Vec2::new(bw, 34.0));
                    let style = if url == *u { BtnStyle::Primary } else { BtnStyle::Subtle };
                    if widgets::button(ui, r, Id::new(("ai-preset", k)), name, None, style, &theme).clicked() {
                        url = u.to_string();
                        model = m.to_string();
                    }
                }
                y += 176.0;
                let lb = Rect::from_min_size(Pos2::new(x0, y), Vec2::new(w, 30.0));
                find_local = widgets::button(ui, lb, Id::new("ai-find-local"), tr("Find an AI on this computer (Ollama, LM Studio)"), None, BtnStyle::Subtle, &theme).clicked();
                y += 40.0;
                ui.painter().text(Pos2::new(x0, y), Align2::LEFT_TOP, tr("API KEY"), bold(11.0), theme.text_faint);
                y += 18.0;
                {
                    let r = Rect::from_min_size(Pos2::new(x0, y), Vec2::new(w, 36.0));
                    let p = ui.painter();
                    p.rect_filled(r, cr(6.0), with_alpha(theme.bg_bottom, 0.9));
                    p.rect_stroke(r, cr(6.0), Stroke::new(1.0, theme.stroke), egui::StrokeKind::Inside);
                    let edit = egui::TextEdit::singleline(&mut key)
                        .id(Id::new("ai-key"))
                        .password(true)
                        .frame(egui::Frame::NONE)
                        .font(font(14.0))
                        .text_color(theme.text)
                        .hint_text(egui::RichText::new(tr("sk-… (not needed for Ollama or OmniRoute local)")).color(theme.text_faint).font(font(14.0)))
                        .desired_width(w - 24.0)
                        .vertical_align(egui::Align::Center);
                    ui.put(r.shrink2(Vec2::new(12.0, 0.0)), edit);
                }
                y += 50.0;
                ui.painter().text(Pos2::new(x0, y), Align2::LEFT_TOP, tr("MODEL"), bold(11.0), theme.text_faint);
                y += 18.0;
                widgets::text_input(ui, Rect::from_min_size(Pos2::new(x0, y), Vec2::new(w, 36.0)), Id::new("ai-model"), &mut model, "gpt-4o-mini", &theme);
                y += 50.0;
                ui.painter().text(Pos2::new(x0, y), Align2::LEFT_TOP, tr("BASE ADDRESS"), bold(11.0), theme.text_faint);
                y += 18.0;
                widgets::text_input(ui, Rect::from_min_size(Pos2::new(x0, y), Vec2::new(w, 36.0)), Id::new("ai-url"), &mut url, "https://api.openai.com/v1", &theme);
                y += 42.0;
                let _ = wrapped(
                    ui,
                    Pos2::new(x0, y),
                    w,
                    tr("The key is saved in SquirrelDisk's settings file on this computer, in plain text."),
                    font(11.5),
                    theme.text_faint,
                );
                content_h = y + 40.0 - from;
                });
                // a thin bar: the form clearly scrolls when it is taller than the window
                if max_scroll > 0.0 {
                    let track = Rect::from_min_max(
                        Pos2::new(body.right() - 9.0, body.top() + 6.0),
                        Pos2::new(body.right() - 5.0, body.bottom() - 6.0),
                    );
                    let thumb_h = (track.height() * area.height() / content_h.max(1.0)).max(26.0);
                    let ty = track.top() + (track.height() - thumb_h) * (scroll / max_scroll);
                    let p = ui.painter();
                    p.rect_filled(track, cr(2.0), with_alpha(theme.stroke, 0.35));
                    p.rect_filled(
                        Rect::from_min_size(Pos2::new(track.left(), ty), Vec2::new(track.width(), thumb_h)),
                        cr(2.0),
                        with_alpha(theme.text_faint, 0.8),
                    );
                }
            } else {
                // the talk: what the user asked, and what the AI said
                if ui.rect_contains_pointer(body) {
                    scroll -= ui.input(|i| i.smooth_scroll_delta.y);
                }
                let max_scroll = (content_h - body.height()).max(0.0);
                let shown = if running { max_scroll } else { scroll.clamp(0.0, max_scroll) };
                ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
                    ui.set_clip_rect(body.intersect(ui.clip_rect()));
                    let top = body.top() + 4.0 - shown;
                    let mut y = top;
                    if chat.is_empty() {
                        y += wrapped(
                            ui,
                            Pos2::new(x0, y),
                            w,
                            tr("Ask about the scan you have open. The AI gets every folder and file size, like a person looking at the disk. Ask again after the first answer and it keeps the thread."),
                            font(13.0),
                            theme.text_dim,
                        ) + 10.0;
                    }
                    for t in chat.iter() {
                        if t.me {
                            ui.painter().text(Pos2::new(x0, y), Align2::LEFT_TOP, tr("YOU"), bold(10.5), theme.accent);
                            y += 15.0;
                            y += wrapped(ui, Pos2::new(x0, y), w, &t.text, font(13.0), theme.text) + 12.0;
                        } else {
                            ui.painter().text(Pos2::new(x0, y), Align2::LEFT_TOP, tr("AI"), bold(10.5), theme.text_faint);
                            y += 15.0;
                            let col = if t.err { theme.danger } else { theme.text_dim };
                            for raw in t.text.lines() {
                                if let Some(rest) = marker(raw) {
                                    let text = clean(rest);
                                    if text.is_empty() {
                                        y += 6.0;
                                        continue;
                                    }
                                    ui.painter().circle_filled(Pos2::new(x0 + 3.0, y + 8.0), 2.0, theme.text_faint);
                                    y += wrapped(ui, Pos2::new(x0 + 14.0, y), w - 14.0, &text, font(13.0), col) + 5.0;
                                } else {
                                    let text = clean(raw);
                                    if text.is_empty() {
                                        y += 9.0;
                                        continue;
                                    }
                                    let head = raw.trim_start().starts_with('#') || text.ends_with(':');
                                    let (f, c) = if head && !t.err { (bold(13.5), theme.text) } else { (font(13.0), col) };
                                    y += wrapped(ui, Pos2::new(x0, y), w, &text, f, c) + 6.0;
                                }
                            }
                            y += 14.0;
                        }
                    }
                    if running {
                        let secs = job.as_ref().map(|j| j.started.elapsed().as_secs_f32()).unwrap_or(0.0);
                        let c = Pos2::new(x0 + 8.0, y + 8.0);
                        widgets::ring(ui.painter(), c, 8.0, 2.0, ((secs * 0.6) % 1.0).max(0.05), theme.accent, with_alpha(theme.stroke, 0.4));
                        let t = trf("Thinking: {seconds} s", &[("seconds", &format!("{secs:.0}"))]);
                        ui.painter().text(Pos2::new(x0 + 24.0, c.y), Align2::LEFT_CENTER, t, font(12.0), theme.text_dim);
                        y += 26.0;
                    }
                    content_h = y - top + 8.0;
                });
            }
            // soft edge above the bottom row: long text never looks cut
            let bg = lerp_color(theme.m3_surface_container_high, theme.surface, 0.25);
            let fr = Rect::from_min_max(Pos2::new(body.left(), body.bottom() - 16.0), Pos2::new(body.right(), body.bottom()));
            widgets::vgradient(ui.painter(), fr, with_alpha(bg, 0.0), bg);
            // bottom row: question, share, AI settings, ask
            let ask_label = if usable { tr("Ask") } else { tr("Save & ask") };
            let aw = ui.painter().layout_no_wrap(ask_label.to_string(), bold(13.0), Color32::WHITE).size().x.clamp(48.0, 140.0) + 52.0;
            let b = Rect::from_min_size(Pos2::new(card.right() - 28.0 - aw, card.bottom() - 56.0), Vec2::new(aw, 38.0));
            mark("ai-ask", b);
            go = widgets::button_ex(ui, b, Id::new("ai-ask"), ask_label, Some(Icon::Sparkle), BtnStyle::Primary, &theme, !question.trim().is_empty() && !running).clicked();
            let gb = Rect::from_min_size(Pos2::new(b.left() - 10.0 - 100.0, b.top()), Vec2::new(100.0, 38.0));
            open_settings = widgets::button(ui, gb, Id::new("ai-settings"), tr("Settings"), Some(Icon::Gear), BtnStyle::Ghost, &theme).clicked();
            let sw = 92.0;
            let shb = Rect::from_min_size(Pos2::new(gb.left() - 6.0 - sw, b.top()), Vec2::new(sw, 38.0));
            share = widgets::button(ui, shb, Id::new("ai-share"), tr("Export"), None, BtnStyle::Ghost, &theme).clicked();
            let qr = Rect::from_min_size(Pos2::new(x0, b.top()), Vec2::new((shb.left() - 10.0 - x0).max(100.0), 38.0));
            let resp = widgets::text_input(ui, qr, Id::new("ai-question"), &mut question, tr("Your question…"), &theme);
            if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !running && !question.trim().is_empty() {
                go = true;
            }
        });
        if open_settings {
            self.open_modal(Modal::Settings);
            return None;
        }
        if dl_start {
            let c = ctx.clone();
            self.local_dl = Some(crate::localai::start_download(move || c.request_repaint()));
            return Some(Modal::Ai { session, question, key, url, model, job, chat, scroll, content_h });
        }
        if local_use {
            let on = !self.settings.ai_local;
            self.settings.ai_local = on;
            self.settings.save();
            if on && !crate::localai::is_downloaded() {
                self.toasts.push(tr("Download the small AI first, then turn it on.").to_string(), self.theme.warn);
                self.settings.ai_local = false;
                self.settings.save();
            }
            return Some(Modal::Ai { session, question, key, url, model, job, chat, scroll, content_h });
        }
        if local_del {
            crate::localai::delete_model();
            self.local_dl = None;
            if self.settings.ai_local {
                self.settings.ai_local = false;
                self.settings.save();
            }
            self.toasts.push(tr("Small AI model deleted.").to_string(), self.theme.ok);
            return Some(Modal::Ai { session, question, key, url, model, job, chat, scroll, content_h });
        }
        if find_local {
            match crate::ai::find_local() {
                Some((u, m)) => {
                    url = u;
                    model = m;
                }
                None => {
                    let msg = tr("No local AI found. Install Ollama (free), start it, then try again.").to_string();
                    self.toasts.push(msg, self.theme.danger);
                }
            }
            return Some(Modal::Ai { session, question, key, url, model, job, chat, scroll, content_h });
        }
        if share {
            self.open_modal(Modal::ExportImport { session, pasted: String::new(), scroll: 0.0, content_h: 0.0, include_personal: false });
            return None;
        }
        if go {
            self.settings.ai_key = key.trim().to_string();
            self.settings.ai_url = url.trim().to_string();
            self.settings.ai_model = model.trim().to_string();
            self.settings.save();
            let context = match self.sessions.get(session) {
                Some(s) => {
                    let t = s.tree.read().unwrap();
                    crate::ai::build_context(&t, s.free_space)
                }
                None => String::new(),
            };
            let (u, m, k) = (self.settings.ai_url.clone(), self.settings.ai_model.clone(), self.settings.ai_key.clone());
            chat.push(crate::ai::Turn::me(question.trim()));
            question.clear();
            let turns = chat.clone();
            let job = Arc::new(crate::ai::Job::default());
            let j = job.clone();
            let c2 = ctx.clone();
            if self.settings.ai_local && crate::localai::is_downloaded() {
                // short context for a small model: the biggest items and the last turns
                let context = crate::localai::clip(&context, 6000);
                let mut talk = String::new();
                for t in turns.iter().rev().take(4).rev() {
                    let who = if t.me { "Me" } else { "AI" };
                    talk.push_str(&format!("{who}: {}\n", crate::localai::clip(&t.text, 500)));
                }
                let prompt = crate::localai::chat_prompt(
                    crate::ai::SYSTEM,
                    &format!("My disk scan:\n\n{context}\n\nTalk so far:\n{talk}\nAnswer the last question. Keep it short."),
                );
                std::thread::spawn(move || {
                    let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
                    j.set(crate::localai::generate(&prompt, 700, cancel, |_| {}));
                    c2.request_repaint();
                });
            } else {
                std::thread::spawn(move || {
                    let r = crate::ai::ask_chat(&u, &m, &k, &context, &turns);
                    j.set(r);
                    c2.request_repaint();
                });
            }
            return Some(Modal::Ai { session, question, key, url, model, job: Some(job), chat, scroll: 0.0, content_h: 0.0 });
        }
        if close || bd {
            return None;
        }
        Some(Modal::Ai { session, question, key, url, model, job, chat, scroll, content_h })
    }

    /// Export the full scan as one Markdown file for any AI chat, then
    /// import that chat's answer back: the app selects the paths it names.
    /// Personal files (Movies, Pictures...) are skipped on import unless the
    /// user turns on "Include personal files" — an AI must not queue them.
    #[allow(clippy::too_many_arguments)]
    fn export_import_modal(&mut self, ctx: &egui::Context, session: usize, mut pasted: String, mut scroll: f32, mut content_h: f32, mut include_personal: bool) -> Option<Modal> {
        let theme = self.theme.clone();
        let (mut close, mut do_export, mut do_import_file, mut apply) = (false, false, false, false);
        let Some(s) = self.sessions.get(session) else { return None };
        let (text, n_folders, n_files) = {
            let t = s.tree.read().unwrap();
            crate::ai::export_markdown(&t, s.free_space)
        };
        let export_name = format!("squirreldisk-scan-{}.md", chrono_stamp());
        let bd = modal_frame(ctx, self.modal_opened, Vec2::new(700.0, 680.0), &theme, |ui, card| {
            title(
                ui,
                card,
                tr("Export / Import"),
                Some(tr("Export saves one file with every folder and file. Send it to any AI chat. Then import its answer here.")),
                &theme,
            );
            close = close_button(ui, card, &theme);
            let x0 = card.left() + 28.0;
            let w = card.width() - 56.0;
            let mut y = card.top() + 92.0;
            ui.painter().text(Pos2::new(x0, y), Align2::LEFT_TOP, tr("1. EXPORT — SEND THIS FILE TO AN AI"), bold(11.0), theme.text_faint);
            y += 20.0;
            let info = trf("{folders} folders and {files} files, each with its size. Rows marked keep or ask-user must not be deleted.", &[("folders", &n_folders), ("files", &n_files)]);
            y += wrapped(ui, Pos2::new(x0, y), w, &info, font(12.5), theme.text_dim) + 8.0;
            do_export = widgets::button(ui, Rect::from_min_size(Pos2::new(x0, y), Vec2::new(220.0, 36.0)), Id::new("export-save"), tr("Export scan to file…"), Some(Icon::Download), BtnStyle::Primary, &theme).clicked();
            ui.painter().text(Pos2::new(x0 + 232.0, y + 18.0), Align2::LEFT_CENTER, export_name.clone(), font(11.5), theme.text_faint);
            y += 52.0;
            ui.painter().text(Pos2::new(x0, y), Align2::LEFT_TOP, tr("2. IMPORT — PASTE OR OPEN THE AI ANSWER"), bold(11.0), theme.text_faint);
            y += 20.0;
            let tg = Rect::from_center_size(Pos2::new(x0 + 22.0, y + 10.0), Vec2::new(44.0, 26.0));
            widgets::toggle(ui, tg, Id::new("import-personal"), &mut include_personal, &theme);
            let tg_label = tr("Include personal files (Movies, Pictures, Documents…) in the bin");
            ui.painter().text(Pos2::new(x0 + 56.0, y + 10.0), Align2::LEFT_CENTER, tg_label, font(12.5), theme.text);
            y += 34.0;
            ui.painter().text(Pos2::new(x0, y), Align2::LEFT_TOP, tr("Paths marked keep are always skipped. Paths marked ask-user are skipped unless the box above is on."), font(11.5), theme.text_faint);
            y += 36.0;
            let box_r = Rect::from_min_size(Pos2::new(x0, y), Vec2::new(w, (card.bottom() - 130.0 - y).max(60.0)));
            ui.painter().rect_filled(box_r, cr(8.0), with_alpha(theme.bg_bottom, 0.9));
            ui.painter().rect_stroke(box_r, cr(8.0), Stroke::new(1.0, theme.stroke), egui::StrokeKind::Inside);
            let edit = egui::TextEdit::multiline(&mut pasted)
                .id(Id::new("import-paste"))
                .frame(egui::Frame::NONE)
                .font(font(12.5))
                .text_color(theme.text)
                .hint_text(egui::RichText::new(tr("DELETE: C:\\Users\\me\\AppData\\Local\\Temp  old files")).color(theme.text_faint).font(font(12.5)))
                .desired_width(box_r.width() - 20.0);
            ui.put(box_r.shrink2(Vec2::new(10.0, 8.0)), edit);
            let ib = Rect::from_min_size(Pos2::new(x0 + 232.0, card.bottom() - 54.0), Vec2::new(190.0, 38.0));
            mark("import-open", ib);
            do_import_file = widgets::button(ui, ib, Id::new("import-open"), tr("Open answer file…"), None, BtnStyle::Subtle, &theme).clicked();
            let nb = Rect::from_min_size(Pos2::new(card.right() - 28.0 - 190.0, card.bottom() - 54.0), Vec2::new(190.0, 38.0));
            mark("import-apply", nb);
            apply = widgets::button_ex(ui, nb, Id::new("import-apply"), tr("Select these paths"), Some(Icon::Trash), BtnStyle::Primary, &theme, !pasted.trim().is_empty()).clicked();
            let cb = Rect::from_min_size(Pos2::new(x0, card.bottom() - 54.0), Vec2::new(88.0, 38.0));
            close |= widgets::button(ui, cb, Id::new("import-close"), tr("Close"), None, BtnStyle::Ghost, &theme).clicked();
        });
        if do_export {
            match super::pick_save_file(&tr("Export scan to file"), &export_name) {
                Some(path) => match std::fs::write(&path, &text) {
                    Ok(()) => {
                        let msg = trf("Saved {name}. Attach it to any AI chat.", &[("name", &path.display())]);
                        self.toasts.push(msg, self.theme.ok);
                    }
                    Err(e) => self.toasts.push(trf("Could not save the file: {error}", &[("error", &e)]), self.theme.danger),
                },
                None => {}
            }
            return Some(Modal::ExportImport { session, pasted, scroll, content_h, include_personal });
        }
        if do_import_file {
            if let Some(path) = super::pick_import_file(&tr("Open the AI answer")) {
                match std::fs::read_to_string(&path) {
                    Ok(t) => pasted = t,
                    Err(e) => self.toasts.push(trf("Could not open the file: {error}", &[("error", &e)]), self.theme.danger),
                }
            }
            return Some(Modal::ExportImport { session, pasted, scroll, content_h, include_personal });
        }
        if apply {
            let paths = crate::ai::parse_paths(&pasted);
            let (mut got, mut miss, mut kept, mut skipped, mut bytes) = (0u32, 0u32, 0u32, 0u32, 0u64);
            if let Some(s) = self.sessions.get_mut(session) {
                let mut ids = Vec::new();
                {
                    let t = s.tree.read().unwrap();
                    let rules = crate::safety::Rules::current();
                    for p in &paths {
                        match crate::ai::resolve(&t, p) {
                            Some(id) if id != t.root => {
                                let v = rules.check(&t.path(id));
                                if v.is_forbidden() {
                                    kept += 1;
                                } else if v.is_ask_first() && !include_personal {
                                    skipped += 1;
                                } else {
                                    ids.push(id);
                                }
                            }
                            _ => miss += 1,
                        }
                    }
                }
                for id in ids {
                    if s.collect(id) {
                        got += 1;
                        let t = s.tree.read().unwrap();
                        bytes += t.get(id).size;
                    }
                }
            }
            let msg = if got > 0 {
                let size = fmt_size(bytes);
                let mut m = trf("{count} paths ({size}) are in the bin. Press Delete to remove them.", &[("count", &got), ("size", &size)]);
                if skipped > 0 {
                    m.push(' ');
                    m.push_str(&trf("{count} personal paths were skipped. Turn on Include personal files to add them.", &[("count", &skipped)]));
                }
                if kept > 0 {
                    m.push(' ');
                    m.push_str(&trf("{count} protected paths were skipped.", &[("count", &kept)]));
                }
                m
            } else if skipped > 0 {
                tr("Only personal files were in that answer. Turn on Include personal files, then press Select these paths again.").to_string()
            } else {
                tr("No path in that answer matches the scan. Copy the paths exactly as the app shows them.").to_string()
            };
            self.toasts.push(msg, if got > 0 { self.theme.ok } else { self.theme.warn });
            let _ = miss;
            if got > 0 {
                return None;
            }
            return Some(Modal::ExportImport { session, pasted, scroll, content_h, include_personal });
        }
        if close || bd {
            return None;
        }
        Some(Modal::ExportImport { session, pasted, scroll, content_h, include_personal })
    }

    fn ssh_modal(&mut self, ctx: &egui::Context, mut host: String, mut path: String) -> Option<Modal> {
        let theme = self.theme.clone();
        let mut close = false;
        let mut go = false;
        let mut hosts: Vec<String> = self.settings.ssh_history.clone();
        for h in &self.ssh_hosts {
            if !hosts.contains(h) {
                hosts.push(h.clone());
            }
        }
        let bd = modal_frame(ctx, self.modal_opened, Vec2::new(560.0, 420.0), &theme, |ui, card| {
            title(ui, card, tr("Scan a remote server"), Some(tr("Over SSH, using your keys and ~/.ssh/config.")), &theme);
            close = close_button(ui, card, &theme);
            let x0 = card.left() + 28.0;
            let w = card.width() - 56.0;
            let mut y = card.top() + 96.0;
            let p = ui.painter();
            p.text(Pos2::new(x0, y), Align2::LEFT_TOP, tr("HOST"), bold(11.0), theme.text_faint);
            y += 18.0;
            let r = widgets::text_input(ui, Rect::from_min_size(Pos2::new(x0, y), Vec2::new(w, 38.0)), Id::new("ssh-host"), &mut host, "user@server.example.com", &theme);
            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                go = true;
            }
            y += 46.0;
            // host chips
            let mut x = x0;
            for h in hosts.iter().take(8) {
                let wch = ui.painter().layout_no_wrap(h.clone(), font(12.0), Color32::WHITE).size().x + 20.0;
                if x + wch > x0 + w {
                    break;
                }
                let cr_ = Rect::from_min_size(Pos2::new(x, y), Vec2::new(wch, 26.0));
                let id = Id::new(("chip", h));
                let resp = ui.interact(cr_, id, Sense::click());
                let hh = ui.ctx().animate_bool_with_time(id, resp.hovered() || &host == h, 0.1);
                ui.painter().rect_filled(cr_, cr(6.0), lerp_color(theme.surface_hi, with_alpha(theme.accent, 0.5), hh));
                ui.painter().text(cr_.center(), Align2::CENTER_CENTER, h, font(12.0), theme.text);
                if resp.clicked() {
                    host = h.clone();
                }
                x += wch + 6.0;
            }
            if !hosts.is_empty() {
                y += 36.0;
            }
            ui.painter().text(Pos2::new(x0, y), Align2::LEFT_TOP, tr("PATH"), bold(11.0), theme.text_faint);
            y += 18.0;
            widgets::text_input(ui, Rect::from_min_size(Pos2::new(x0, y), Vec2::new(w, 38.0)), Id::new("ssh-path"), &mut path, "/", &theme);
            y += 50.0;
            wrapped(
                ui,
                Pos2::new(x0, y),
                w,
                tr("SquirrelDisk installs a tiny agent in ~/.cache/squirreldisk on the server when possible, otherwise it uses find or du. If your key has a passphrase, you'll be asked for it."),
                font(11.5),
                theme.text_faint,
            );
            let b = Rect::from_min_size(Pos2::new(card.right() - 150.0, card.bottom() - 60.0), Vec2::new(122.0, 36.0));
            go |= widgets::button_ex(ui, b, Id::new("ssh-go"), tr("Connect"), Some(Icon::Bolt), BtnStyle::Primary, &theme, !host.trim().is_empty()).clicked();
            let c = Rect::from_min_size(Pos2::new(card.right() - 260.0, card.bottom() - 60.0), Vec2::new(100.0, 36.0));
            close |= widgets::button(ui, c, Id::new("ssh-cancel"), tr("Cancel"), None, BtnStyle::Ghost, &theme).clicked();
        });
        if go && !host.trim().is_empty() {
            let h = host.trim().to_string();
            self.settings.ssh_history.retain(|x| x != &h);
            self.settings.ssh_history.insert(0, h.clone());
            self.settings.ssh_history.truncate(10);
            self.settings.save();
            let p = if path.trim().is_empty() { "/".to_string() } else { path.trim().to_string() };
            self.modal = None;
            self.start_session(Target::Ssh { host: h, path: p });
            return None;
        }
        if close || bd { None } else { Some(Modal::Ssh { host, path }) }
    }

    #[allow(clippy::too_many_arguments)]
    fn confirm_delete_modal(
        &mut self,
        ctx: &egui::Context,
        session: usize,
        items: Vec<super::app::DeleteItem>,
        mut mode: usize,
        mut backup_folder: String,
        mut backup_remote: String,
        mut ack: bool,
        mut secure: bool,
    ) -> Option<Modal> {
        let theme = self.theme.clone();
        let Some(s) = self.sessions.get(session) else { return None };
        let local = s.source().is_local();
        let has_rclone = matches!(*self.rclone.lock().unwrap(), super::app::RcloneState::Ready(_));
        let ok_items: Vec<&super::app::DeleteItem> = items.iter().filter(|i| !i.verdict.is_forbidden()).collect();
        let total: u64 = ok_items.iter().map(|i| i.size).sum();
        let caution = items.iter().any(|i| matches!(i.verdict, Verdict::Caution(_)));
        let mut close = false;
        let mut confirm = false;
        let mut browse = false;
        let list_rows = items.len().min(5);
        let show_secure = mode == 1 && local;
        let height = 330.0 + list_rows as f32 * 44.0 + if caution { 36.0 } else { 0.0 } + if mode >= 2 { 52.0 } else { 0.0 } + if show_secure { 58.0 } else { 0.0 };
        let bd = modal_frame(ctx, self.modal_opened, Vec2::new(640.0, height), &theme, |ui, card| {
            let n = ok_items.len();
            let t = if n == 1 { tr("Delete 1 item?").to_string() } else { trf("Delete {count} items?", &[("count", &n)]) };
            title(ui, card, &t, Some(&trf("{size} will be freed", &[("size", &fmt_size(total))])), &theme);
            close = close_button(ui, card, &theme);
            let x0 = card.left() + 28.0;
            let w = card.width() - 56.0;
            let mut y = card.top() + 92.0;
            for it in items.iter().take(5) {
                let r = Rect::from_min_size(Pos2::new(x0, y), Vec2::new(w, 40.0));
                let p = ui.painter();
                let (icon, col, note) = match &it.verdict {
                    Verdict::Ok => (Icon::Check, theme.ok, None),
                    Verdict::Caution(why) => (Icon::Warning, theme.warn, Some(tr_reason(why))),
                    Verdict::Forbidden(why) => (Icon::Shield, theme.danger, Some(trf("protected, will be skipped: {reason}", &[("reason", &tr_reason(why))]))),
                    Verdict::AskFirst(why) => (Icon::Warning, theme.warn, Some(tr_reason(why))),
                };
                p.rect_filled(r, cr(10.0), with_alpha(theme.bg_bottom, 0.45));
                widgets::draw_icon(p, icon, Rect::from_center_size(Pos2::new(r.left() + 18.0, r.center().y), Vec2::splat(14.0)), col);
                let lw = w - 150.0;
                p.text(Pos2::new(r.left() + 36.0, r.top() + 13.0), Align2::LEFT_CENTER, widgets::truncate(p, &it.name, &bold(12.5), lw), bold(12.5), if it.verdict.is_forbidden() { theme.text_faint } else { theme.text });
                let second = note.unwrap_or_else(|| it.path.clone());
                p.text(Pos2::new(r.left() + 36.0, r.top() + 28.0), Align2::LEFT_CENTER, widgets::truncate(p, &second, &font(11.0), lw), font(11.0), if it.verdict == Verdict::Ok { theme.text_faint } else { col });
                p.text(Pos2::new(r.right() - 12.0, r.center().y), Align2::RIGHT_CENTER, fmt_size(it.size), bold(12.5), theme.text_dim);
                y += 44.0;
            }
            if items.len() > 5 {
                ui.painter().text(Pos2::new(x0 + 4.0, y), Align2::LEFT_TOP, trf("and {count} more…", &[("count", &(items.len() - 5))]), font(12.0), theme.text_faint);
                y += 20.0;
            }
            y += 8.0;
            // modes
            let gap = 10.0;
            let cw = (w - gap) / 2.0;
            let modes: [(&str, &str, Icon, bool); 4] = [
                (tr("Move to Trash"), tr("Recoverable from the system trash"), Icon::Trash, local),
                (tr("Delete permanently"), tr("Frees space now, no undo"), Icon::Bolt, true),
                (tr("Back up, then delete"), tr("Copy to a folder (e.g. external disk)"), Icon::External, true),
                (tr("Cloud backup, then delete"), if has_rclone { tr("Upload with rclone first") } else { tr("Needs rclone") }, Icon::Cloud, local && has_rclone),
            ];
            for (k, (tt, sub, icon, en)) in modes.iter().enumerate() {
                let r = Rect::from_min_size(Pos2::new(x0 + (k % 2) as f32 * (cw + gap), y + (k / 2) as f32 * 62.0), Vec2::new(cw, 54.0));
                mark(format!("mode-{k}"), r);
                if widgets::choice_card(ui, r, Id::new(("mode", k)), mode == k, tt, sub, *icon, &theme, *en).clicked() {
                    mode = k;
                }
            }
            y += 128.0;
            if mode == 2 {
                let r = Rect::from_min_size(Pos2::new(x0, y), Vec2::new(w - 110.0, 38.0));
                widgets::text_input(ui, r, Id::new("bk-folder"), &mut backup_folder, tr("Backup folder, e.g. /Volumes/External"), &theme);
                let b = Rect::from_min_size(Pos2::new(x0 + w - 100.0, y + 2.0), Vec2::new(100.0, 34.0));
                browse = widgets::button(ui, b, Id::new("bk-browse"), tr("Browse…"), Some(Icon::Folder), BtnStyle::Subtle, &theme).clicked();
                y += 52.0;
            } else if mode == 3 {
                let r = Rect::from_min_size(Pos2::new(x0, y), Vec2::new(w, 38.0));
                widgets::text_input(ui, r, Id::new("bk-remote"), &mut backup_remote, "remote:bucket/backups", &theme);
                y += 52.0;
            }
            if show_secure {
                let r = Rect::from_min_size(Pos2::new(x0, y), Vec2::new(w, 24.0));
                mark("secure", r);
                widgets::checkbox(ui, r, Id::new("secure"), &mut secure, tr("Secure erase: overwrite files before deleting them"), &theme);
                let hint = tr("3 passes (DoD 5220.22-M). On SSDs and APFS some old data may survive: disk encryption protects it fully.");
                wrapped(ui, Pos2::new(x0 + 28.0, y + 22.0), w - 28.0, hint, font(11.0), theme.text_faint);
                y += 58.0;
            }
            if caution {
                let r = Rect::from_min_size(Pos2::new(x0, y), Vec2::new(w, 28.0));
                widgets::checkbox(ui, r, Id::new("ack"), &mut ack, tr("I know some items are app or system data and want to delete them anyway"), &theme);
            }
            let backup_ok = match mode {
                2 => !backup_folder.trim().is_empty() && std::path::Path::new(backup_folder.trim()).is_dir(),
                3 => backup_remote.contains(':'),
                _ => true,
            };
            let enabled = !ok_items.is_empty() && backup_ok && (!caution || ack);
            let label = match mode {
                0 => tr("Move to Trash"),
                2 | 3 => tr("Back up & delete"),
                _ if secure && show_secure => tr("Securely erase"),
                _ => tr("Delete forever"),
            };
            let b = Rect::from_min_size(Pos2::new(card.right() - 196.0, card.bottom() - 60.0), Vec2::new(168.0, 38.0));
            mark("del-go", b);
            confirm = widgets::button_ex(ui, b, Id::new("del-go"), label, Some(Icon::Trash), BtnStyle::Danger, &theme, enabled).clicked();
            let c = Rect::from_min_size(Pos2::new(card.right() - 306.0, card.bottom() - 60.0), Vec2::new(100.0, 38.0));
            close |= widgets::button(ui, c, Id::new("del-cancel"), tr("Cancel"), None, BtnStyle::Ghost, &theme).clicked();
            if mode == 2 && !backup_folder.trim().is_empty() && !backup_ok {
                ui.painter().text(Pos2::new(x0, card.bottom() - 40.0), Align2::LEFT_CENTER, tr("Folder not found"), font(12.0), theme.danger);
            }
        });
        if browse {
            if let Some(p) = super::pick_folder(tr("Choose where to put the backup")) {
                backup_folder = p.to_string_lossy().into_owned();
            }
        }
        if confirm {
            let m = match mode {
                0 => Mode::Trash,
                2 => {
                    self.settings.backup_folder = Some(backup_folder.trim().to_string());
                    Mode::BackupFolder(backup_folder.trim().into())
                }
                3 => {
                    self.settings.backup_remote = Some(backup_remote.trim().to_string());
                    Mode::BackupRclone(backup_remote.trim().to_string())
                }
                _ if secure && local => Mode::SecureErase,
                _ => Mode::Permanent,
            };
            self.settings.save();
            self.start_delete(session, items, m);
            return None; // start_delete opened the progress modal
        }
        if close || bd {
            None
        } else {
            Some(Modal::ConfirmDelete { session, items, mode, backup_folder, backup_remote, ack, secure })
        }
    }

    fn deleting_modal(&mut self, ctx: &egui::Context, session: usize, mut finished_at: Option<Instant>) -> Option<Modal> {
        let theme = self.theme.clone();
        let Some(job) = self.sessions.get(session).and_then(|s| s.delete.clone()) else { return None };
        let finished = job.finished.load(Ordering::Relaxed);
        if finished && finished_at.is_none() {
            finished_at = Some(Instant::now());
            let errs = job.errors.lock().unwrap().len();
            let freed = job.freed.load(Ordering::Relaxed);
            if freed > 0 {
                self.sfx(Sfx::Done);
                let colors: Vec<Color32> = theme.wheel.iter().map(|c| Color32::from_rgb(c[0], c[1], c[2])).collect();
                self.particles.confetti(ctx.content_rect(), &colors);
            } else if errs > 0 {
                self.sfx(Sfx::Error);
            }
        }
        let frac = job.fraction();
        let freed = job.freed.load(Ordering::Relaxed);
        let total = job.total_bytes.load(Ordering::Relaxed);
        let errors = job.errors.lock().unwrap().clone();
        let phase = job.phase.lock().unwrap().clone();
        let current = job.current.lock().unwrap().clone();
        let backup = job.backup_location.lock().unwrap().clone();
        let items_done = job.done_items.load(Ordering::Relaxed);
        let items_total = job.total_items.load(Ordering::Relaxed);
        let mut close = false;
        let mut cancel = false;
        let h = 380.0 + if errors.is_empty() { 0.0 } else { 90.0 };
        let time = self.time;
        modal_frame(ctx, self.modal_opened, Vec2::new(520.0, h), &theme, |ui, card| {
            let p = ui.painter();
            let c = Pos2::new(card.center().x, card.top() + 120.0);
            let disp = ui.ctx().animate_value_with_time(Id::new("del-frac"), if finished { 1.0 } else { frac }, 0.25);
            // glowing ring
            widgets::glow(p, c, 110.0, with_alpha(if finished { theme.ok } else { theme.danger }, 0.18));
            p.circle_stroke(c, 70.0, Stroke::new(10.0, with_alpha(theme.bg_bottom, 0.8)));
            let n = 120;
            let seg = ((disp * n as f32) as usize).max(1);
            for i in 0..seg {
                let a0 = -TAU / 4.0 + TAU * i as f32 / n as f32;
                let a1 = -TAU / 4.0 + TAU * (i + 1) as f32 / n as f32;
                let col = lerp_color(theme.accent2, if finished { theme.ok } else { theme.danger }, i as f32 / n as f32);
                p.line_segment([c + Vec2::angled(a0) * 70.0, c + Vec2::angled(a1) * 70.0], Stroke::new(10.0, col));
            }
            if !finished {
                let a = time as f32 * 3.0;
                p.circle_filled(c + Vec2::angled(a) * 86.0, 3.0, with_alpha(theme.danger, 0.8));
            }
            if finished {
                widgets::draw_icon(p, Icon::Check, Rect::from_center_size(c - Vec2::new(0.0, 14.0), Vec2::splat(30.0)), theme.ok);
                p.text(c + Vec2::new(0.0, 22.0), Align2::CENTER_CENTER, tr("Done"), display(18.0), theme.text);
            } else {
                p.text(c - Vec2::new(0.0, 6.0), Align2::CENTER_CENTER, format!("{:.0}%", disp * 100.0), display(30.0), theme.text);
                p.text(c + Vec2::new(0.0, 22.0), Align2::CENTER_CENTER, format!("{items_done} / {items_total}"), font(12.0), theme.text_dim);
            }
            let mut y = card.top() + 222.0;
            let headline = if finished {
                trf("Freed {size}", &[("size", &fmt_size(freed))])
            } else {
                trf("{phase}… {freed} freed of {total}", &[("phase", &tr_phase(&phase)), ("freed", &fmt_size(freed)), ("total", &fmt_size(total / if backup.is_some() { 2 } else { 1 }))])
            };
            p.text(Pos2::new(card.center().x, y), Align2::CENTER_CENTER, headline, bold(15.0), theme.text);
            y += 24.0;
            let sub = if finished {
                backup.map(|b| trf("Backup saved to {path}", &[("path", &b)])).unwrap_or_else(|| tr("The squirrel is pleased.").into())
            } else {
                current.clone()
            };
            let sub = widgets::truncate(p, &sub, &font(11.5), card.width() - 60.0);
            p.text(Pos2::new(card.center().x, y), Align2::CENTER_CENTER, sub, font(11.5), theme.text_faint);
            y += 24.0;
            if !errors.is_empty() {
                let r = Rect::from_min_size(Pos2::new(card.left() + 28.0, y), Vec2::new(card.width() - 56.0, 80.0));
                p.rect_filled(r, cr(10.0), with_alpha(theme.danger, 0.12));
                p.text(r.left_top() + Vec2::new(12.0, 14.0), Align2::LEFT_CENTER, if errors.len() == 1 { tr("1 problem").to_string() } else { trf("{count} problems", &[("count", &errors.len())]) }, bold(12.0), theme.danger);
                for (k, e) in errors.iter().take(3).enumerate() {
                    let e = widgets::truncate(p, e, &font(11.0), r.width() - 24.0);
                    p.text(r.left_top() + Vec2::new(12.0, 32.0 + k as f32 * 15.0), Align2::LEFT_CENTER, e, font(11.0), theme.text_dim);
                }
            }
            let b = Rect::from_min_size(Pos2::new(card.center().x - 60.0, card.bottom() - 58.0), Vec2::new(120.0, 38.0));
            if finished {
                close = widgets::button(ui, b, Id::new("del-close"), tr("Close"), None, BtnStyle::Primary, &theme).clicked();
            } else {
                cancel = widgets::button(ui, b, Id::new("del-stop"), tr("Stop"), Some(Icon::Close), BtnStyle::Subtle, &theme).clicked();
            }
        });
        if cancel {
            job.cancel.store(true, Ordering::Relaxed);
        }
        if close {
            if let Some(s) = self.sessions.get_mut(session) {
                s.delete = None;
            }
            return None;
        }
        Some(Modal::Deleting { session, finished_at })
    }

    fn confirm_compress_modal(
        &mut self,
        ctx: &egui::Context,
        session: usize,
        items: Vec<super::app::CompressItem>,
        mut level: usize,
        uncompress: bool,
    ) -> Option<Modal> {
        let theme = self.theme.clone();
        let ok_items: Vec<&super::app::CompressItem> = items.iter().filter(|i| !i.verdict.is_forbidden()).collect();
        let total: u64 = ok_items.iter().map(|i| i.size).sum();
        let rows = items.len().min(4);
        let mut close = false;
        let mut confirm = false;
        let height = 330.0 + rows as f32 * 44.0;
        let bd = modal_frame(ctx, self.modal_opened, Vec2::new(620.0, height), &theme, |ui, card| {
            let n = ok_items.len();
            let t = if uncompress {
                tr("Stop compressing these files?").to_string()
            } else if n == 1 {
                tr("Compress 1 item?").to_string()
            } else {
                trf("Compress {count} items?", &[("count", &n)])
            };
            let sub = if uncompress {
                tr("They go back to their normal size on disk").to_string()
            } else {
                trf("Up to {size} can be saved", &[("size", &fmt_size(total))])
            };
            title(ui, card, &t, Some(&sub), &theme);
            close = close_button(ui, card, &theme);
            let x0 = card.left() + 28.0;
            let w = card.width() - 56.0;
            let mut y = card.top() + 92.0;
            for it in items.iter().take(4) {
                let r = Rect::from_min_size(Pos2::new(x0, y), Vec2::new(w, 40.0));
                let p = ui.painter();
                let (icon, col, note) = match &it.verdict {
                    Verdict::Ok => (Icon::Check, theme.ok, None),
                    Verdict::Caution(why) => (Icon::Warning, theme.warn, Some(tr_reason(why))),
                    Verdict::Forbidden(why) => (Icon::Shield, theme.danger, Some(trf("protected, will be skipped: {reason}", &[("reason", &tr_reason(why))]))),
                    Verdict::AskFirst(why) => (Icon::Warning, theme.warn, Some(tr_reason(why))),
                };
                p.rect_filled(r, cr(10.0), with_alpha(theme.bg_bottom, 0.45));
                widgets::draw_icon(p, icon, Rect::from_center_size(Pos2::new(r.left() + 18.0, r.center().y), Vec2::splat(14.0)), col);
                let lw = w - 150.0;
                p.text(Pos2::new(r.left() + 36.0, r.top() + 13.0), Align2::LEFT_CENTER, widgets::truncate(p, &it.name, &bold(12.5), lw), bold(12.5), if it.verdict.is_forbidden() { theme.text_faint } else { theme.text });
                let second = note.unwrap_or_else(|| it.path.clone());
                p.text(Pos2::new(r.left() + 36.0, r.top() + 28.0), Align2::LEFT_CENTER, widgets::truncate(p, &second, &font(11.0), lw), font(11.0), if it.verdict == Verdict::Ok { theme.text_faint } else { col });
                p.text(Pos2::new(r.right() - 12.0, r.center().y), Align2::RIGHT_CENTER, fmt_size(it.size), bold(12.5), theme.text_dim);
                y += 44.0;
            }
            if items.len() > 4 {
                ui.painter().text(Pos2::new(x0 + 4.0, y), Align2::LEFT_TOP, trf("and {count} more…", &[("count", &(items.len() - 4))]), font(12.0), theme.text_faint);
                y += 20.0;
            }
            y += 6.0;
            if !uncompress {
                ui.painter().text(Pos2::new(x0, y), Align2::LEFT_TOP, tr("Which files to squeeze"), bold(12.0), theme.text_dim);
                y += 22.0;
                let gap = 10.0;
                let cw = (w - gap * 2.0) / 3.0;
                for (k, lv) in crate::compress::Level::ALL.iter().enumerate() {
                    let r = Rect::from_min_size(Pos2::new(x0 + k as f32 * (cw + gap), y), Vec2::new(cw, 84.0));
                    let id = Id::new(("clevel", k));
                    let resp = ui.interact(r, id, Sense::click());
                    let sel = level == lv.index();
                    let h = ui.ctx().animate_bool_with_time(id.with("h"), resp.hovered(), 0.1);
                    let p = ui.painter();
                    p.rect_filled(r, cr(12.0), if sel { with_alpha(theme.accent, 0.16) } else { lerp_color(theme.bg_bottom, theme.surface_hi, h) });
                    p.rect_stroke(r, cr(12.0), Stroke::new(if sel { 2.0 } else { 1.0 }, if sel { theme.accent } else { theme.m3_outline_variant }), egui::StrokeKind::Inside);
                    p.text(r.left_top() + Vec2::new(12.0, 16.0), Align2::LEFT_CENTER, tr(lv.label()), bold(13.0), theme.text);
                    let hint = p.layout(tr(lv.hint()).to_string(), font(11.0), theme.text_dim, r.width() - 24.0);
                    p.galley(r.left_top() + Vec2::new(12.0, 28.0), hint, theme.text_dim);
                    if resp.clicked() {
                        level = lv.index();
                    }
                }
                y += 96.0;
            }
            let note = if uncompress {
                tr("The files get bigger on disk again. Their content does not change.")
            } else {
                tr("Files keep their names and content. Nothing is deleted. Windows expands them when a program opens them.")
            };
            wrapped(ui, Pos2::new(x0, y), w, note, font(11.5), theme.text_faint);
            let label = if uncompress { tr("Stop compressing") } else { tr("Compress files") };
            let b = Rect::from_min_size(Pos2::new(card.right() - 210.0, card.bottom() - 58.0), Vec2::new(182.0, 38.0));
            mark("zip-go", b);
            confirm = widgets::button_ex(ui, b, Id::new("zip-go"), label, Some(Icon::Compress), BtnStyle::Primary, &theme, !ok_items.is_empty()).clicked();
            let c = Rect::from_min_size(Pos2::new(card.right() - 320.0, card.bottom() - 58.0), Vec2::new(100.0, 38.0));
            close |= widgets::button(ui, c, Id::new("zip-cancel"), tr("Cancel"), None, BtnStyle::Ghost, &theme).clicked();
        });
        if confirm {
            self.compress_level = level;
            self.start_compress(session, items, crate::compress::Level::from_index(level), uncompress);
            return None; // start_compress opened the progress modal
        }
        if close || bd {
            None
        } else {
            Some(Modal::ConfirmCompress { session, items, level, uncompress })
        }
    }

    fn compressing_modal(&mut self, ctx: &egui::Context, session: usize, mut finished_at: Option<Instant>, uncompress: bool) -> Option<Modal> {
        let theme = self.theme.clone();
        let Some(job) = self.sessions.get(session).and_then(|s| s.compress.clone()) else { return None };
        let finished = job.finished.load(Ordering::Relaxed);
        if finished && finished_at.is_none() {
            finished_at = Some(Instant::now());
            if job.saved.load(Ordering::Relaxed) > 0 {
                self.sfx(Sfx::Done);
            }
        }
        let frac = job.fraction();
        let saved = job.saved.load(Ordering::Relaxed);
        let total = job.total_bytes.load(Ordering::Relaxed);
        let done = job.done_so_far();
        let errors = job.errors.lock().unwrap().clone();
        let phase = job.phase.lock().unwrap().clone();
        let current = job.current.lock().unwrap().clone();
        let items_done = job.done_items.load(Ordering::Relaxed);
        let items_total = job.total_items.load(Ordering::Relaxed);
        let skipped = job.files_skipped.load(Ordering::Relaxed);
        // The running total, already updated by `poll_sessions`.
        let so_far = self.settings.compressed_saved;
        let mut close = false;
        let mut cancel = false;
        let h = 380.0 + if errors.is_empty() { 0.0 } else { 90.0 };
        let time = self.time;
        modal_frame(ctx, self.modal_opened, Vec2::new(520.0, h), &theme, |ui, card| {
            let p = ui.painter();
            let c = Pos2::new(card.center().x, card.top() + 120.0);
            let disp = ui.ctx().animate_value_with_time(Id::new("zip-frac"), if finished { 1.0 } else { frac }, 0.25);
            widgets::glow(p, c, 110.0, with_alpha(if finished { theme.ok } else { theme.accent }, 0.18));
            p.circle_stroke(c, 70.0, Stroke::new(10.0, with_alpha(theme.bg_bottom, 0.8)));
            let n = 120;
            let seg = ((disp * n as f32) as usize).max(1);
            for i in 0..seg {
                let a0 = -TAU / 4.0 + TAU * i as f32 / n as f32;
                let a1 = -TAU / 4.0 + TAU * (i + 1) as f32 / n as f32;
                let col = lerp_color(theme.accent2, if finished { theme.ok } else { theme.accent }, i as f32 / n as f32);
                p.line_segment([c + Vec2::angled(a0) * 70.0, c + Vec2::angled(a1) * 70.0], Stroke::new(10.0, col));
            }
            if !finished {
                let a = time as f32 * 3.0;
                p.circle_filled(c + Vec2::angled(a) * 86.0, 3.0, with_alpha(theme.accent, 0.8));
            }
            if finished {
                widgets::draw_icon(p, Icon::Check, Rect::from_center_size(c - Vec2::new(0.0, 14.0), Vec2::splat(30.0)), theme.ok);
                p.text(c + Vec2::new(0.0, 22.0), Align2::CENTER_CENTER, tr("Done"), display(18.0), theme.text);
            } else {
                p.text(c - Vec2::new(0.0, 6.0), Align2::CENTER_CENTER, format!("{:.0}%", disp * 100.0), display(30.0), theme.text);
                p.text(c + Vec2::new(0.0, 22.0), Align2::CENTER_CENTER, format!("{items_done} / {items_total}"), font(12.0), theme.text_dim);
            }
            let mut y = card.top() + 222.0;
            let headline = if finished {
                if uncompress {
                    tr("Compression off").to_string()
                } else {
                    trf("Saved {size}", &[("size", &fmt_size(saved))])
                }
            } else {
                trf("{phase}… {done} of {total}", &[("phase", &tr_phase(&phase)), ("done", &fmt_size(done)), ("total", &fmt_size(total))])
            };
            p.text(Pos2::new(card.center().x, y), Align2::CENTER_CENTER, headline, bold(15.0), theme.text);
            y += 24.0;
            let sub = if finished {
                if saved == 0 && errors.is_empty() {
                    tr("Nothing to save here: the files were already compressed or too small.").to_string()
                } else if skipped > 0 {
                    trf("{count} files were skipped (already compressed or in use)", &[("count", &skipped)])
                } else {
                    tr("The files are still in the same place.").to_string()
                }
            } else {
                current.clone()
            };
            let sub = widgets::truncate(p, &sub, &font(11.5), card.width() - 60.0);
            p.text(Pos2::new(card.center().x, y), Align2::CENTER_CENTER, sub, font(11.5), theme.text_faint);
            y += 24.0;
            if finished && so_far > 0 {
                let line = trf("Saved so far: {size}", &[("size", &fmt_size(so_far))]);
                p.text(Pos2::new(card.center().x, y), Align2::CENTER_CENTER, line, font(11.5), theme.text_faint);
                y += 22.0;
            }
            if !errors.is_empty() {
                let r = Rect::from_min_size(Pos2::new(card.left() + 28.0, y), Vec2::new(card.width() - 56.0, 80.0));
                p.rect_filled(r, cr(10.0), with_alpha(theme.danger, 0.12));
                p.text(r.left_top() + Vec2::new(12.0, 14.0), Align2::LEFT_CENTER, if errors.len() == 1 { tr("1 problem").to_string() } else { trf("{count} problems", &[("count", &errors.len())]) }, bold(12.0), theme.danger);
                for (k, e) in errors.iter().take(3).enumerate() {
                    let e = widgets::truncate(p, e, &font(11.0), r.width() - 24.0);
                    p.text(r.left_top() + Vec2::new(12.0, 32.0 + k as f32 * 15.0), Align2::LEFT_CENTER, e, font(11.0), theme.text_dim);
                }
            }
            let b = Rect::from_min_size(Pos2::new(card.center().x - 60.0, card.bottom() - 58.0), Vec2::new(120.0, 38.0));
            if finished {
                close = widgets::button(ui, b, Id::new("zip-close"), tr("Close"), None, BtnStyle::Primary, &theme).clicked();
            } else {
                cancel = widgets::button(ui, b, Id::new("zip-stop"), tr("Stop"), Some(Icon::Close), BtnStyle::Subtle, &theme).clicked();
            }
        });
        if cancel {
            job.cancel.store(true, Ordering::Relaxed);
        }
        if close {
            if let Some(s) = self.sessions.get_mut(session) {
                s.compress = None;
            }
            self.compress = None;
            return None;
        }
        Some(Modal::Compressing { session, finished_at, uncompress })
    }
}

/// Mini preview of a theme: its background with a tiny sunburst.
fn theme_swatch(ui: &mut Ui, r: Rect, t: &Theme, selected: bool, time: f64) -> egui::Response {
    let id = Id::new(("swatch", t.name));
    let resp = ui.interact(r, id, Sense::click());
    let h = ui.ctx().animate_bool_with_time(id.with("h"), resp.hovered(), 0.12);
    let s = ui.ctx().animate_bool_with_time(id.with("s"), selected, 0.15);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let p = ui.painter();
    let rr = r.translate(Vec2::new(0.0, -2.0 * h));
    p.rect_filled(rr, cr(12.0), lerp_color(t.bg_top, t.bg_bottom, 0.5));
    let c = Pos2::new(rr.left() + 32.0, rr.top() + 30.0);
    let spin = if h > 0.0 { (time as f32 * 0.8) * h } else { 0.0 };
    let n = 10;
    for ring in 0..2 {
        let (r0, r1) = (7.0 + ring as f32 * 7.0, 13.0 + ring as f32 * 7.0);
        for i in 0..n {
            let a0 = spin + TAU * i as f32 / n as f32 + 0.03;
            let a1 = spin + TAU * (i + 1) as f32 / n as f32 - 0.03;
            let col = t.segment_color(i as f32 / n as f32, ring + 1, false);
            let mut pts = Vec::new();
            for k in 0..=6 {
                let a = a0 + (a1 - a0) * k as f32 / 6.0;
                pts.push(c + Vec2::angled(a) * r1);
            }
            for k in (0..=6).rev() {
                let a = a0 + (a1 - a0) * k as f32 / 6.0;
                pts.push(c + Vec2::angled(a) * r0);
            }
            // non-convex: draw as two triangles fan per step
            for k in 0..6 {
                let q = vec![pts[k], pts[k + 1], pts[13 - k - 1], pts[13 - k]];
                p.add(Shape::convex_polygon(q, col, Stroke::NONE));
            }
        }
    }
    p.circle_filled(c, 6.5, t.surface);
    // fake UI lines
    for k in 0..3 {
        let y = rr.top() + 18.0 + k as f32 * 10.0;
        p.rect_filled(Rect::from_min_size(Pos2::new(rr.left() + 62.0, y), Vec2::new(rr.width() - 76.0 - k as f32 * 8.0, 4.0)), cr(2.0), with_alpha(t.text_dim, 0.5));
    }
    p.text(Pos2::new(rr.left() + 10.0, rr.bottom() - 13.0), Align2::LEFT_CENTER, t.name, bold(11.5), t.text);
    p.rect_stroke(rr, cr(12.0), Stroke::new(1.0 + 1.5 * s, lerp_color(with_alpha(t.stroke, 0.8), t.accent, s.max(h * 0.5))), egui::StrokeKind::Inside);
    resp
}

/// `YYYYMMDD-HHMMSS` from the system clock, for the export file name.
fn chrono_stamp() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) as i64;
    // UTC date from days since epoch, simple loop (at most a few thousand years of days)
    let mut days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    let mut year: i64 = 1970;
    loop {
        let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
        let dy = if leap { 366 } else { 365 };
        if days < dy {
            break;
        }
        days -= dy;
        year += 1;
    }
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let months = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let mut month = 1usize;
    for &len in &months {
        if days < len {
            break;
        }
        days -= len;
        month += 1;
    }
    format!("{year:04}-{month:02}-{:02}-{:02}{:02}{:02}", days + 1, rem / 3600, (rem % 3600) / 60, rem % 60)
}

