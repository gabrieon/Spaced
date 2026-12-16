//! Custom modal dialogs.

use super::app::{App, Modal, Target};
use super::theme::{lerp_color, with_alpha, Theme};
use super::widgets::{self, bold, cr, display, font, BtnStyle, Icon};
use crate::delete::Mode;
use crate::i18n::{tr, tr_phase, tr_reason, trf};
use crate::safety::Verdict;
use crate::sound::Sfx;
use crate::tree::fmt_size;
use eframe::egui::{self, Align2, Color32, Id, Pos2, Rect, Sense, Stroke, Ui, Vec2};
use std::f32::consts::TAU;
use std::sync::atomic::Ordering;
use std::time::Instant;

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
            Modal::ExportImport { session, pasted, scroll, content_h, include_personal, export_text, export_folders, export_files, preview, preview_for } => self.export_import_modal(ctx, session, pasted, scroll, content_h, include_personal, export_text, export_folders, export_files, preview, preview_for),
            Modal::Advice { session, scroll, content_h } => self.advice_modal(ctx, session, scroll, content_h),
            Modal::DupesConfirm { ack, permanent } => self.dupes_confirm_modal(ctx, ack, permanent),
            Modal::DupesRemoving { finished_at } => self.dupes_removing_modal(ctx, finished_at),
            Modal::EmptyTrash { count, bytes } => self.empty_trash_modal(ctx, count, bytes),
        };
        // a modal may have opened another one
        if self.modal.is_none() {
            self.modal = keep;
        }
        for (name, rect) in MARKS.with(|m| std::mem::take(&mut *m.borrow_mut())) {
            self.mark(name, rect);
        }
    }

    fn empty_trash_modal(&mut self, ctx: &egui::Context, count: usize, bytes: u64) -> Option<Modal> {
        let theme = self.theme.clone();
        let mut close = false;
        let mut empty = false;
        let sub = trf("{count} items take {size}", &[("count", &count), ("size", &fmt_size(bytes))]);
        let bd = modal_frame(ctx, self.modal_opened, Vec2::new(470.0, 250.0), &theme, |ui, card| {
            title(ui, card, tr("Empty Trash?"), Some(&sub), &theme);
            wrapped(ui, card.left_top() + Vec2::new(28.0, 96.0), card.width() - 56.0, tr("Emptying the Trash removes these files for good. You cannot undo it."), font(13.0), theme.text_dim);
            let cancel = Rect::from_min_size(Pos2::new(card.left() + 28.0, card.bottom() - 58.0), Vec2::new(150.0, 36.0));
            let ok = Rect::from_min_size(Pos2::new(card.right() - 178.0, card.bottom() - 58.0), Vec2::new(150.0, 36.0));
            if widgets::button(ui, cancel, Id::new("et-cancel"), tr("Cancel"), None, BtnStyle::Subtle, &theme).clicked() {
                close = true;
            }
            if widgets::button(ui, ok, Id::new("et-ok"), tr("Empty Trash"), Some(Icon::Trash), BtnStyle::Danger, &theme).clicked() {
                empty = true;
            }
        });
        if close || bd {
            return None;
        }
        if empty {
            let _ = crate::cleanup::empty_trash();
            self.trash = Some((0, 0));
            self.trash_at = Instant::now() - std::time::Duration::from_secs(600);
            return None;
        }
        Some(Modal::EmptyTrash { count, bytes })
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


    /// Built-in advice: what is safe, what to check and what to keep. No
    /// network, no key, no model: it reads the tree and the safety rules.
    fn advice_modal(&mut self, ctx: &egui::Context, session: usize, mut scroll: f32, mut content_h: f32) -> Option<Modal> {
        use crate::advisor::Class;
        let theme = self.theme.clone();
        let (mut close, mut collect) = (false, false);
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
                        tr("Nothing large enough to comment on."),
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
        if close || bd {
            return None;
        }
        Some(Modal::Advice { session, scroll, content_h })
    }


    /// Export the full scan as one Markdown file for any AI chat, then
    /// import that chat's answer back: the app selects the paths it names.
    /// Personal files (Movies, Pictures...) are skipped on import unless the
    /// user turns on "Include personal files" — an AI must not queue them.
    #[allow(clippy::too_many_arguments)]
    fn export_import_modal(&mut self, ctx: &egui::Context, session: usize, mut pasted: String, scroll: f32, content_h: f32, mut include_personal: bool, mut export_text: String, mut export_folders: usize, mut export_files: usize, mut preview: Option<crate::ai::ImportPreview>, mut preview_for: (u64, bool, u64)) -> Option<Modal> {
        let theme = self.theme.clone();
        let (mut close, mut do_export, mut do_import_file, mut apply, mut clear) = (false, false, false, false, false);
        let Some(s) = self.sessions.get(session) else { return None };
        if export_text.is_empty() {
            if let Some(ses) = self.sessions.get(session) {
                let t = ses.tree.read().unwrap();
                let (txt, nf, nfi) = crate::ai::export_markdown(&t, ses.free_space);
                export_text = txt;
                export_folders = nf;
                export_files = nfi;
            }
        }
        let text = export_text.clone();
        let n_folders = export_folders;
        let n_files = export_files;
        let export_name = format!("squirreldisk-scan-{}.md", chrono_stamp());
        let bd = modal_frame(ctx, self.modal_opened, Vec2::new(720.0, 720.0), &theme, |ui, card| {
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

            // --- step 1: export card
            let export_h = 112.0;
            let c1 = Rect::from_min_size(Pos2::new(x0, y), Vec2::new(w, export_h));
            {
                let p = ui.painter();
                p.rect_filled(c1, cr(14.0), with_alpha(theme.bg_bottom, 0.45));
                p.rect_stroke(c1, cr(14.0), Stroke::new(1.0, with_alpha(theme.stroke, 0.7)), egui::StrokeKind::Inside);
                let badge = Pos2::new(c1.left() + 30.0, c1.top() + 27.0);
                p.circle_filled(badge, 12.0, theme.accent);
                p.text(badge, Align2::CENTER_CENTER, "1", bold(13.0), Color32::WHITE);
                p.text(Pos2::new(c1.left() + 52.0, c1.top() + 27.0), Align2::LEFT_CENTER, tr("1. EXPORT — SEND THIS FILE TO AN AI"), bold(11.5), theme.text_dim);
                let info = trf("{folders} folders and {files} files, each with its size. Rows marked keep or ask-user must not be deleted.", &[("folders", &n_folders), ("files", &n_files)]);
                let info = widgets::truncate(p, &info, &font(12.0), w - 40.0);
                p.text(Pos2::new(c1.left() + 20.0, c1.top() + 53.0), Align2::LEFT_CENTER, info, font(12.0), theme.text_faint);
            }
            do_export = widgets::button(ui, Rect::from_min_size(Pos2::new(x0 + 20.0, y + export_h - 47.0), Vec2::new(220.0, 36.0)), Id::new("export-save"), tr("Export scan to file…"), Some(Icon::Download), BtnStyle::Primary, &theme).clicked();
            ui.painter().text(Pos2::new(x0 + 252.0, y + export_h - 29.0), Align2::LEFT_CENTER, export_name.clone(), font(11.5), theme.text_faint);
            y += export_h + 12.0;

            // --- step 2: import card
            let foot_h = 54.0;
            let c2 = Rect::from_min_size(Pos2::new(x0, y), Vec2::new(w, (card.bottom() - foot_h - 10.0 - y).max(120.0)));
            {
                let p = ui.painter();
                p.rect_filled(c2, cr(14.0), with_alpha(theme.bg_bottom, 0.45));
                p.rect_stroke(c2, cr(14.0), Stroke::new(1.0, with_alpha(theme.stroke, 0.7)), egui::StrokeKind::Inside);
                let badge = Pos2::new(c2.left() + 30.0, c2.top() + 27.0);
                p.circle_filled(badge, 12.0, theme.accent);
                p.text(badge, Align2::CENTER_CENTER, "2", bold(13.0), Color32::WHITE);
                p.text(Pos2::new(c2.left() + 52.0, c2.top() + 27.0), Align2::LEFT_CENTER, tr("2. IMPORT — PASTE OR OPEN THE AI ANSWER"), bold(11.5), theme.text_dim);
            }
            if !pasted.trim().is_empty() {
                let cb = Rect::from_min_size(Pos2::new(c2.right() - 20.0 - 80.0, c2.top() + 14.0), Vec2::new(80.0, 26.0));
                mark("import-clear", cb);
                clear = widgets::button(ui, cb, Id::new("import-clear"), tr("Clear"), None, BtnStyle::Ghost, &theme).clicked();
            }
            let box_r = Rect::from_min_size(
                Pos2::new(c2.left() + 20.0, c2.top() + 48.0),
                Vec2::new(w - 40.0, (c2.height() - 48.0 - 164.0).max(60.0)),
            );
            {
                let p = ui.painter();
                p.rect_filled(box_r, cr(8.0), with_alpha(theme.bg_bottom, 0.9));
                p.rect_stroke(box_r, cr(8.0), Stroke::new(1.0, theme.stroke), egui::StrokeKind::Inside);
            }
            let edit = egui::TextEdit::multiline(&mut pasted)
                .id(Id::new("import-paste"))
                .frame(egui::Frame::NONE)
                .font(font(12.5))
                .text_color(theme.text)
                .hint_text(egui::RichText::new(tr("DELETE: C:\\Users\\me\\AppData\\Local\\Temp  old files")).color(theme.text_faint).font(font(12.5)))
                .desired_width(box_r.width() - 20.0);
            ui.put(box_r.shrink2(Vec2::new(10.0, 8.0)), edit);
            let mut by = box_r.bottom() + 10.0;
            let tg = Rect::from_center_size(Pos2::new(c2.left() + 37.0, by + 13.0), Vec2::new(44.0, 26.0));
            widgets::toggle(ui, tg, Id::new("import-personal"), &mut include_personal, &theme);
            let tg_label = tr("Include personal files (Movies, Pictures, Documents…) in the bin");
            ui.painter().text(Pos2::new(c2.left() + 71.0, by + 13.0), Align2::LEFT_CENTER, tg_label, font(12.5), theme.text);
            by += 34.0;
            ui.painter().text(Pos2::new(c2.left() + 20.0, by), Align2::LEFT_TOP, tr("Paths marked keep are always skipped. Paths marked ask-user are skipped unless the box above is on."), font(11.0), theme.text_faint);
            by += 24.0;
            // live preview of what the answer holds, checked against this scan
            let pr = if pasted.trim().is_empty() {
                None
            } else {
                let ver = s.tree.read().unwrap().version;
                let h = {
                    use std::hash::{Hash, Hasher};
                    let mut hh = std::collections::hash_map::DefaultHasher::new();
                    pasted.hash(&mut hh);
                    hh.finish()
                };
                if preview_for != (h, include_personal, ver) || preview.is_none() {
                    let t = s.tree.read().unwrap();
                    preview = Some(crate::ai::preview(&t, &pasted, &crate::safety::Rules::current(), include_personal));
                    preview_for = (h, include_personal, ver);
                }
                preview.clone()
            };
            if let Some(pr) = &pr {
                let summary = trf(
                    "Preview: {ready} paths ready ({size}), {personal} personal, {protected} protected, {missing} not found",
                    &[
                        ("ready", &pr.ready.len()),
                        ("size", &fmt_size(pr.bytes)),
                        ("personal", &pr.personal),
                        ("protected", &pr.protected),
                        ("missing", &pr.missing),
                    ],
                );
                let col = if pr.ready.is_empty() { theme.warn } else { theme.ok };
                let p = ui.painter();
                let s_line = widgets::truncate(p, &summary, &bold(12.0), w - 40.0);
                p.text(Pos2::new(c2.left() + 20.0, by + 8.0), Align2::LEFT_CENTER, s_line, bold(12.0), col);
                let mut ly = by + 28.0;
                for label in pr.labels.iter().take(3) {
                    if ly + 14.0 > c2.bottom() - 8.0 {
                        break;
                    }
                    let l = widgets::truncate(p, label, &font(11.0), w - 60.0);
                    p.text(Pos2::new(c2.left() + 28.0, ly), Align2::LEFT_CENTER, l, font(11.0), theme.text_dim);
                    ly += 17.0;
                }
            }
            y = c2.bottom() + 10.0;
            // footer buttons
            let cb = Rect::from_min_size(Pos2::new(x0, y), Vec2::new(88.0, 38.0));
            close |= widgets::button(ui, cb, Id::new("import-close"), tr("Close"), None, BtnStyle::Ghost, &theme).clicked();
            let ib = Rect::from_min_size(Pos2::new(x0 + 96.0, y), Vec2::new(190.0, 38.0));
            mark("import-open", ib);
            do_import_file = widgets::button(ui, ib, Id::new("import-open"), tr("Open answer file…"), None, BtnStyle::Subtle, &theme).clicked();
            let nb = Rect::from_min_size(Pos2::new(card.right() - 28.0 - 190.0, y), Vec2::new(190.0, 38.0));
            mark("import-apply", nb);
            apply = widgets::button_ex(ui, nb, Id::new("import-apply"), tr("Select these paths"), Some(Icon::Trash), BtnStyle::Primary, &theme, !pasted.trim().is_empty()).clicked();
        });
        let _ = (scroll, content_h);
        if clear {
            pasted.clear();
            return Some(Modal::ExportImport { session, pasted, scroll, content_h, include_personal, export_text: export_text.clone(), export_folders, export_files, preview: preview.clone(), preview_for });
        }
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
            return Some(Modal::ExportImport { session, pasted, scroll, content_h, include_personal, export_text: export_text.clone(), export_folders, export_files, preview: preview.clone(), preview_for });
        }
        if do_import_file {
            if let Some(path) = super::pick_import_file(&tr("Open the AI answer")) {
                match std::fs::read_to_string(&path) {
                    Ok(t) => pasted = t,
                    Err(e) => self.toasts.push(trf("Could not open the file: {error}", &[("error", &e)]), self.theme.danger),
                }
            }
            return Some(Modal::ExportImport { session, pasted, scroll, content_h, include_personal, export_text: export_text.clone(), export_folders, export_files, preview: preview.clone(), preview_for });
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
            return Some(Modal::ExportImport { session, pasted, scroll, content_h, include_personal, export_text: export_text.clone(), export_folders, export_files, preview: preview.clone(), preview_for });
        }
        if close || bd {
            return None;
        }
        Some(Modal::ExportImport { session, pasted, scroll, content_h, include_personal, export_text: export_text.clone(), export_folders, export_files, preview: preview.clone(), preview_for })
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
