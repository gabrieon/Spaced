//! Clean up screen: a safe plan, developer junk, compression picks and the
//! history of past cleanups. Read-only until the user collects items.

use super::app::{App, Modal, Screen};
use super::theme::with_alpha;
use super::widgets::{self, bold, cr, display, font, BtnStyle, Icon};
use crate::cleanup::{self, JournalEntry, Suggestion};
use crate::i18n::{tr, trf};
use crate::safety::Rules;
use crate::tree::fmt_size;
use eframe::egui::{self, Align2, Id, Pos2, Rect, Stroke, Ui, Vec2};
use std::time::Instant;

pub struct CleanupState {
    pub session: usize,
    /// 0 plan, 1 developer junk, 2 compression, 3 history.
    pub tab: u8,
    pub target: u64,
    pub scroll: f32,
    pub content_h: f32,
    pub journal: Vec<JournalEntry>,
    pub suggestions: Vec<Suggestion>,
    /// (tree version, tab, target) the suggestions were made for.
    pub sig: (u64, u8, u64),
    pub msg: String,
}

impl Default for CleanupState {
    fn default() -> Self {
        CleanupState {
            session: 0,
            tab: 0,
            target: 10 * 1024 * 1024 * 1024,
            scroll: 0.0,
            content_h: 0.0,
            journal: Vec::new(),
            suggestions: Vec::new(),
            sig: (0, 255, 0),
            msg: String::new(),
        }
    }
}

impl CleanupState {
    /// Reads the cleanup history and forces the list to be built again.
    pub fn reload(&mut self) {
        self.journal = cleanup::journal();
        self.sig = (0, 255, 0);
        self.scroll = 0.0;
        self.msg.clear();
    }
}

impl App {
    pub fn cleanup_ui(&mut self, ui: &mut Ui, screen: Rect) {
        let theme = self.theme.clone();
        if self.trash_at.elapsed().as_secs() > 30 {
            self.trash_at = Instant::now();
            self.trash = Some(if crate::scan::demo::enabled() { (12, 3_400_000_000) } else { crate::cleanup::trash_summary() });
        }
        let w = (screen.width() - 48.0).min(900.0);
        let x0 = screen.center().x - w / 2.0;
        let top = screen.top() + super::home::TITLEBAR_INSET + 18.0;
        self.window_drag_area(ui, Rect::from_min_size(screen.min, Vec2::new(screen.width(), 90.0 + super::home::TITLEBAR_INSET)));

        let mut close = false;
        let back = Rect::from_center_size(Pos2::new(x0 + 16.0, top + 18.0), Vec2::splat(32.0));
        if widgets::icon_button(ui, back, Id::new("cleanup-back"), Icon::Back, &theme, true).clicked() {
            close = true;
        }
        {
            let p = ui.painter();
            p.text(Pos2::new(x0 + 44.0, top + 2.0), Align2::LEFT_TOP, tr("Clean up"), display(24.0), theme.text);
            p.text(Pos2::new(x0 + 45.0, top + 34.0), Align2::LEFT_TOP, tr("Free space safely, or check what you removed."), font(12.5), theme.text_dim);
        }

        // tabs
        let si = self.cleanup.session;
        let has_session = si < self.sessions.len();
        let tabs: [(u8, &str); 4] = [(0, tr("Plan")), (1, tr("Developer junk")), (2, tr("Compression")), (3, tr("History"))];
        let tab_y = top + 68.0;
        let gap = 8.0;
        let tw = (w - gap * 3.0) / 4.0;
        for (k, (v, label)) in tabs.into_iter().enumerate() {
            let r = Rect::from_min_size(Pos2::new(x0 + k as f32 * (tw + gap), tab_y), Vec2::new(tw, 34.0));
            let style = if self.cleanup.tab == v { BtnStyle::Primary } else { BtnStyle::Subtle };
            if widgets::button(ui, r, Id::new(("cleanup-tab", k)), label, None, style, &theme).clicked() {
                self.cleanup.tab = v;
                self.cleanup.scroll = 0.0;
                self.cleanup.msg.clear();
            }
        }

        let card = Rect::from_min_max(Pos2::new(x0, tab_y + 46.0), Pos2::new(x0 + w, screen.bottom() - 18.0));
        {
            let p = ui.painter();
            widgets::shadow(p, card, 18.0, 0.5, &theme);
            p.rect_filled(card, cr(18.0), with_alpha(theme.surface, if theme.dark { 0.72 } else { 0.9 }));
            p.rect_stroke(card, cr(18.0), Stroke::new(1.0, with_alpha(theme.stroke, 0.6)), egui::StrokeKind::Inside);
        }

        // build the suggestion list when the scan or tab changed
        if self.cleanup.tab != 3 {
            let ver = if has_session { self.sessions[si].tree.read().unwrap().version } else { 0 };
            let sig = (ver, self.cleanup.tab, if self.cleanup.tab == 0 { self.cleanup.target } else { 0 });
            if sig != self.cleanup.sig {
                self.cleanup.sig = sig;
                self.cleanup.suggestions = if !has_session {
                    Vec::new()
                } else {
                    let t = self.sessions[si].tree.read().unwrap();
                    match self.cleanup.tab {
                        0 => cleanup::plan(&t, &Rules::current(), self.cleanup.target),
                        1 => cleanup::junk(&t),
                        _ => cleanup::compressible(&t),
                    }
                };
            }
        }

        let px = 26.0;
        let cx = card.left() + px;
        let cw = card.width() - px * 2.0;
        let footer_y = card.bottom() - 58.0;
        let body = Rect::from_min_max(Pos2::new(card.left(), card.top() + 8.0), Pos2::new(card.right(), footer_y - 8.0));
        let max_scroll = (self.cleanup.content_h - body.height()).max(0.0);
        if ui.rect_contains_pointer(body) {
            self.cleanup.scroll -= ui.input(|i| i.smooth_scroll_delta.y);
        }
        self.cleanup.scroll = self.cleanup.scroll.clamp(0.0, max_scroll);
        let scroll = self.cleanup.scroll;

        let mut add_all = false;
        let mut put_back: Option<String> = None;
        let mut empty_trash = false;
        let mut end_y = 0.0;
        let tab = self.cleanup.tab;
        let suggestions = self.cleanup.suggestions.clone();
        let journal = self.cleanup.journal.clone();
        let target = self.cleanup.target;
        let session_for_collect: Vec<u32> = if has_session {
            self.sessions[si].collector.clone()
        } else {
            Vec::new()
        };

        ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
            ui.set_clip_rect(body.intersect(ui.clip_rect()));
            let mut y = body.top() + 8.0 - scroll;
            let start_y = y;
            let p = ui.painter().clone();

            if tab == 3 {
                // history
                if journal.is_empty() {
                    p.text(Pos2::new(cx, y + 10.0), Align2::LEFT_TOP, tr("Nothing removed yet. Cleanups appear here."), font(13.0), theme.text_dim);
                    y += 40.0;
                }
                for e in &journal {
                    let row = Rect::from_min_size(Pos2::new(cx, y), Vec2::new(cw, 48.0));
                    p.text(Pos2::new(cx, y + 12.0), Align2::LEFT_CENTER, widgets::truncate(&p, &e.path, &bold(13.0), cw - 210.0), bold(13.0), theme.text);
                    let mode = match e.mode.as_str() {
                        "trash" => tr("Moved to Trash"),
                        "erase" => tr("Securely erased"),
                        "backup-folder" | "backup-remote" => tr("Backed up and removed"),
                        _ => tr("Deleted for good"),
                    };
                    let sub = format!("{} · {} · {}", e.at, mode, fmt_size(e.size));
                    p.text(Pos2::new(cx, y + 32.0), Align2::LEFT_CENTER, widgets::truncate(&p, &sub, &font(11.5), cw - 210.0), font(11.5), theme.text_dim);
                    if e.mode == "trash" {
                        let b = Rect::from_min_size(Pos2::new(cx + cw - 104.0, y + 8.0), Vec2::new(104.0, 30.0));
                        if widgets::button(ui, b, Id::new(("putback", &e.path)), tr("Put back"), None, BtnStyle::Subtle, &theme).clicked() {
                            put_back = Some(e.path.clone());
                        }
                    }
                    p.line_segment([Pos2::new(cx, row.bottom()), Pos2::new(cx + cw, row.bottom())], Stroke::new(1.0, with_alpha(theme.stroke, 0.5)));
                    y += 52.0;
                }
            } else {
                // plan / junk / compression list
                if tab == 0 {
                    let line = trf("Goal: free {size}", &[("size", &fmt_size(target))]);
                    p.text(Pos2::new(cx, y + 14.0), Align2::LEFT_TOP, line, bold(13.0), theme.text);
                    let presets: [(u64, &str); 4] = [(1, "1 GB"), (5, "5 GB"), (10, "10 GB"), (25, "25 GB")];
                    for (k, (gb, label)) in presets.into_iter().enumerate() {
                        let want = gb * 1024 * 1024 * 1024;
                        let r = Rect::from_min_size(Pos2::new(cx + cw - 4.0 * 76.0 + k as f32 * 74.0, y), Vec2::new(70.0, 28.0));
                        let style = if target == want { BtnStyle::Primary } else { BtnStyle::Subtle };
                        if widgets::button(ui, r, Id::new(("plan-gb", k)), label, None, style, &theme).clicked() {
                            self.cleanup.target = want;
                        }
                    }
                    y += 40.0;
                }
                let total: u64 = suggestions.iter().map(|s| s.size).sum();
                if suggestions.is_empty() {
                    p.text(Pos2::new(cx, y + 10.0), Align2::LEFT_TOP, tr("Nothing large enough to suggest. Scan a disk or a folder first."), font(13.0), theme.text_dim);
                    y += 40.0;
                }
                for (k, s) in suggestions.iter().enumerate() {
                    let row = Rect::from_min_size(Pos2::new(cx, y), Vec2::new(cw, 46.0));
                    let collected = session_for_collect.contains(&s.node);
                    let name = widgets::truncate(&p, &s.name, &bold(13.0), cw - 190.0);
                    p.text(Pos2::new(cx, y + 11.0), Align2::LEFT_CENTER, name, bold(13.0), theme.text);
                    let why = widgets::truncate(&p, &s.path, &font(11.0), cw - 190.0);
                    p.text(Pos2::new(cx, y + 30.0), Align2::LEFT_CENTER, why, font(11.0), theme.text_dim);
                    p.text(Pos2::new(cx + cw - 116.0, y + 12.0), Align2::RIGHT_CENTER, fmt_size(s.size), bold(12.5), theme.text);
                    let r = Rect::from_min_size(Pos2::new(cx + cw - 104.0, y + 8.0), Vec2::new(104.0, 30.0));
                    let label = if collected { tr("Collected") } else { tr("Collect") };
                    let style = if collected { BtnStyle::Subtle } else { BtnStyle::Primary };
                    if widgets::button(ui, r, Id::new(("collect-hint", k)), label, Some(Icon::Plus), style, &theme).clicked() {
                        self.cleanup.msg = format!("{}::{}", k, s.node);
                    }
                    p.line_segment([Pos2::new(cx, row.bottom()), Pos2::new(cx + cw, row.bottom())], Stroke::new(1.0, with_alpha(theme.stroke, 0.5)));
                    y += 50.0;
                }
                if !suggestions.is_empty() {
                    let p2 = ui.painter();
                    let line = if tab == 0 && suggestions.len() == 1 {
                        trf("This plan frees {size}", &[("size", &fmt_size(total))])
                    } else if tab == 0 {
                        trf("This plan frees {size} across {count} items", &[("size", &fmt_size(total)), ("count", &suggestions.len())])
                    } else {
                        trf("{size} across {count} items", &[("size", &fmt_size(total)), ("count", &suggestions.len())])
                    };
                    p2.text(Pos2::new(cx, y + 12.0), Align2::LEFT_CENTER, line, bold(12.5), theme.ok);
                    y += 34.0;
                }
            }
            end_y = y - start_y + 24.0;
        });
        self.cleanup.content_h = end_y;

        // clicking a Collect button: the row index and node were packed in msg
        if let Some((k, node)) = self.cleanup.msg.split_once("::").and_then(|(a, b)| Some((a.parse::<usize>().ok()?, b.parse::<u32>().ok()?))) {
            self.cleanup.msg.clear();
            if has_session && k < suggestions.len() && suggestions[k].node == node {
                self.sessions[si].collect(node);
            }
        }
        if let Some(path) = put_back {
            let n = cleanup::restore(&[path]);
            self.cleanup.reload();
            self.cleanup.msg = if n > 0 { format!("{}: {n}", tr("Restored")) } else { tr("Could not put it back").to_string() };
        }

        // footer
        let fy = footer_y + 29.0;
        let p = ui.painter().clone();
        p.line_segment([Pos2::new(cx, footer_y + 2.0), Pos2::new(cx + cw, footer_y + 2.0)], Stroke::new(1.0, with_alpha(theme.stroke, 0.6)));
        if tab == 3 {
            let (cnt, bytes) = self.trash.unwrap_or((0, 0));
            let line = trf("Trash: {count} items, {size}", &[("count", &cnt), ("size", &fmt_size(bytes))]);
            p.text(Pos2::new(cx, fy), Align2::LEFT_CENTER, line, font(12.5), theme.text_dim);
            let b = Rect::from_min_size(Pos2::new(cx + cw - 150.0, fy - 16.0), Vec2::new(150.0, 32.0));
            let label = tr("Empty Trash");
            if widgets::button_ex(ui, b, Id::new("empty-trash"), label, Some(Icon::Trash), BtnStyle::Danger, &theme, cnt > 0).clicked() {
                empty_trash = true;
            }
        } else {
            let total: u64 = suggestions.iter().map(|s| s.size).sum();
            p.text(Pos2::new(cx, fy), Align2::LEFT_CENTER, trf("{size} selected for review", &[("size", &fmt_size(total))]), font(12.5), theme.text_dim);
            let label = tr("Collect all");
            let b = Rect::from_min_size(Pos2::new(cx + cw - 190.0, fy - 16.0), Vec2::new(190.0, 32.0));
            if widgets::button_ex(ui, b, Id::new("collect-all"), label, Some(Icon::Acorn), BtnStyle::Primary, &theme, has_session && !suggestions.is_empty()).clicked() {
                add_all = true;
            }
        }
        if !self.cleanup.msg.is_empty() {
            p.text(Pos2::new(cx, fy - 26.0), Align2::LEFT_CENTER, &self.cleanup.msg, font(11.5), theme.ok);
        }

        if add_all && has_session {
            let mut n = 0usize;
            for s in &suggestions {
                if self.sessions[si].collect(s.node) {
                    n += 1;
                }
            }
            self.cleanup.msg = trf("{count} items added to the collector", &[("count", &n)]);
        }
        if empty_trash {
            if let Some((count, bytes)) = self.trash.filter(|(c, _)| *c > 0) {
                self.open_modal(Modal::EmptyTrash { count, bytes });
            }
        }
        if close {
            self.goto_home();
        }
        let _ = Screen::Cleanup;
    }
}
