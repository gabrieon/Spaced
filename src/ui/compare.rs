//! "What changed": this scan against the one saved before it.
//!
//! Read-only. It lists folders that grew (red), shrank (green), are new,
//! or are gone, largest change first. It never deletes anything.

use super::app::{App, Screen};
use super::home::{section_label, TITLEBAR_INSET};
use super::theme::lerp_color;
use super::widgets::{self, bold, cr, font, BtnStyle, Icon};
use crate::history::{self, Change};
use crate::i18n::{tr, trf};
use crate::tree::fmt_size;
use eframe::egui::{self, Align2, Color32, Id, Pos2, Rect, Sense, Stroke, Ui, Vec2};
use std::hash::{Hash, Hasher};

/// State for the compare screen, kept on `App`.
#[derive(Default)]
pub struct CompareState {
    pub scroll: f32,
    pub content_h: f32,
    /// The place being compared, once chosen.
    pub place: Option<String>,
    /// Snapshots of `place`, oldest first.
    pub snaps: Vec<history::Snapshot>,
    /// Index of the newer side (last by default).
    pub newer: usize,
    /// Index of the older side.
    pub older: usize,
    /// Show only growth, only shrinkage, or all.
    pub filter: u8,
    /// Row limit: 100, or all.
    pub show_all: bool,
}

fn hash2(a: usize, b: usize) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    a.hash(&mut h);
    b.hash(&mut h);
    h.finish()
}

impl App {
    pub fn open_compare(&mut self, place: String) {
        let snaps = history::list_place(&place);
        let n = snaps.len();
        self.compare.place = Some(place);
        self.compare.snaps = snaps;
        self.compare.newer = n.saturating_sub(1);
        self.compare.older = n.saturating_sub(2);
        self.compare.filter = 0;
        self.compare.show_all = false;
        self.compare.scroll = 0.0;
        self.screen = Screen::Compare;
    }

    pub fn compare_ui(&mut self, ui: &mut Ui, screen: Rect) {
        let theme = self.theme.clone();
        self.window_drag_area(ui, Rect::from_min_size(screen.min, Vec2::new(screen.width(), 90.0 + TITLEBAR_INSET)));

        let w = (screen.width() - 48.0).min(980.0);
        let x0 = screen.center().x - w / 2.0;
        // Page scroll like the home screen (content height is measured after drawing).
        let max_scroll = (self.compare.content_h - screen.height()).max(0.0);
        if self.modal.is_none() && ui.rect_contains_pointer(screen) {
            self.compare.scroll -= ui.input(|i| i.smooth_scroll_delta.y);
        }
        self.compare.scroll = self.compare.scroll.clamp(0.0, max_scroll);
        let scroll = self.compare.scroll;
        let mut y = screen.top() + TITLEBAR_INSET + 24.0 - scroll;

        // --- header: back, title, subtitle
        let back = Rect::from_center_size(Pos2::new(x0 + 18.0, y + 22.0), Vec2::splat(36.0));
        if widgets::icon_button(ui, back, Id::new("compare-back"), Icon::Back, &theme, true).clicked() {
            self.goto_home();
        }
        let p = ui.painter();
        p.text(Pos2::new(x0 + 44.0, y + 4.0), Align2::LEFT_TOP, tr("History"), widgets::brand(24.0), theme.text);
        p.text(Pos2::new(x0 + 45.0, y + 36.0), Align2::LEFT_TOP, tr("Changes on your scans, and files that changed on your computer."), font(13.0), theme.text_dim);
        y += 78.0;

        // --- activity on this computer
        let acts = crate::activity::list(30);
        if !acts.is_empty() {
            section_label(ui, Pos2::new(x0, y), tr("ACTIVITY ON THIS COMPUTER"), &theme);
            y += 22.0;
            for e in &acts {
                let row = Rect::from_min_size(Pos2::new(x0, y), Vec2::new(w, 44.0));
                let label = match e.kind.as_str() {
                    "download" => tr("Downloaded"),
                    "delete" => tr("Deleted"),
                    "compress" => tr("Compressed"),
                    "create" => tr("Added"),
                    _ => tr("Edited"),
                };
                let pnt = ui.painter();
                pnt.text(Pos2::new(x0, y + 12.0), Align2::LEFT_CENTER, widgets::truncate(pnt, &e.path, &bold(13.0), w - 230.0), bold(13.0), theme.text);
                let sub = format!("{} · {} · {}", fmt_when(e.at), label, fmt_size(e.size));
                pnt.text(Pos2::new(x0, y + 32.0), Align2::LEFT_CENTER, widgets::truncate(pnt, &sub, &font(11.5), w - 230.0), font(11.5), theme.text_dim);
                y += 48.0;
            }
            y += 8.0;
        }

        let place = self.compare.place.clone().unwrap_or_default();
        let snaps = std::mem::take(&mut self.compare.snaps);
        if snaps.len() < 2 {
            let msg = if snaps.is_empty() {
                tr("No saved scans yet. Finish a scan and it is saved here, on this computer only.")
            } else {
                tr("Only one saved scan so far. Scan this place again, then the changes show here.")
            };
            ui.painter().text(Pos2::new(x0, y + 8.0), Align2::LEFT_TOP, msg, font(13.0), theme.text_dim);
            self.compare.snaps = snaps;
            self.compare_footer(ui, screen);
            return;
        }
        let n = snaps.len();
        if self.compare.newer >= n || self.compare.older >= n || self.compare.newer == self.compare.older {
            self.compare.newer = n - 1;
            self.compare.older = n - 2;
        }
        let (old_idx, new_idx) = (self.compare.older.min(self.compare.newer), self.compare.newer.max(self.compare.older));

        // --- pickers: two small lists of saved scans
        let pick = |ui: &mut Ui, snaps: &[history::Snapshot], sel: usize, id: &str, x: f32, y: f32| -> Option<usize> {
            let mut chosen = None;
            let mut cy = y;
            for (i, s) in snaps.iter().enumerate() {
                let r = Rect::from_min_size(Pos2::new(x, cy), Vec2::new(220.0, 30.0));
                let resp = ui.interact(r, Id::new((id, i)), Sense::click());
                let h = ui.ctx().animate_bool_with_time(Id::new((id, i)).with("h"), resp.hovered(), 0.12);
                let p = ui.painter();
                let on = i == sel;
                p.rect_filled(r, cr(8.0), if on { theme.surface_hi } else { lerp_color(theme.surface, theme.surface_hi, h) });
                if on {
                    p.rect_stroke(r, cr(8.0), Stroke::new(1.0, theme.accent), egui::StrokeKind::Inside);
                }
                let label = fmt_when(s.at);
                let sub = format!("{} · {}", snaps[i].title, fmt_size(s.total));
                p.text(Pos2::new(r.left() + 10.0, r.center().y), Align2::LEFT_CENTER, label, font(12.5), if on { theme.text } else { theme.text_dim });
                p.text(Pos2::new(r.right() - 10.0, r.center().y), Align2::RIGHT_CENTER, sub, font(11.5), theme.text_faint);
                if resp.clicked() {
                    chosen = Some(i);
                }
                cy += 34.0;
            }
            chosen
        };
        section_label(ui, Pos2::new(x0, y), tr("COMPARE WITH"), &theme);
        y += 22.0;
        if let Some(i) = pick(ui, &snaps, old_idx, "cmp-old", x0, y) {
            if i != new_idx {
                self.compare.older = i;
                self.compare.scroll = 0.0;
            }
        }
        section_label(ui, Pos2::new(x0 + 260.0, y - 22.0), tr("THIS SCAN"), &theme);
        if let Some(i) = pick(ui, &snaps, new_idx, "cmp-new", x0 + 260.0, y) {
            if i != old_idx {
                self.compare.newer = i;
                self.compare.scroll = 0.0;
            }
        }
        y += (n * 34).min(170) as f32 + 6.0;

        let old = snaps[old_idx].clone();
        let new = snaps[new_idx].clone();
        let delta_total = new.total as i64 - old.total as i64;
        let changes: Vec<Change> = history::compare(&old, &new);

        // --- summary line
        let grew = changes.iter().filter(|c| c.delta() > 0).count();
        let shrank = changes.iter().filter(|c| c.delta() < 0).count();
        let sum = if delta_total >= 0 {
            trf("Grew by {size} since {when}", &[("size", &fmt_size(delta_total as u64)), ("when", &fmt_when(old.at))])
        } else {
            trf("Shrank by {size} since {when}", &[("size", &fmt_size(delta_total.unsigned_abs())), ("when", &fmt_when(old.at))])
        };
        let col = if delta_total >= 0 { theme.danger } else { theme.ok };
        ui.painter().text(Pos2::new(x0, y + 12.0), Align2::LEFT_CENTER, sum, bold(16.0), col);
        y += 34.0;
        let counts = trf("{grew} grew · {shrank} shrank · {total} folders changed", &[("grew", &grew), ("shrank", &shrank), ("total", &changes.len())]);
        ui.painter().text(Pos2::new(x0, y + 8.0), Align2::LEFT_TOP, counts, font(12.5), theme.text_dim);
        y += 26.0;

        // --- filter chips
        let filters = [(tr("All"), 0u8), (tr("Grew"), 1), (tr("Shrank"), 2)];
        let mut fx = x0;
        for (label, val) in filters {
            let tw = ui.painter().layout_no_wrap(label.to_string(), bold(12.5), Color32::WHITE).size().x;
            let r = Rect::from_min_size(Pos2::new(fx, y), Vec2::new(tw + 28.0, 30.0));
            let on = self.compare.filter == val;
            let style = if on { BtnStyle::Primary } else { BtnStyle::Subtle };
            if widgets::button(ui, r, Id::new(("cmp-filter", val)), label, None, style, &theme).clicked() {
                self.compare.filter = val;
                self.compare.scroll = 0.0;
            }
            fx += r.width() + 8.0;
        }
        y += 44.0;

        // --- rows
        let filter = self.compare.filter;
        let rows: Vec<&Change> = changes
            .iter()
            .filter(|c| match filter {
                1 => c.delta() > 0,
                2 => c.delta() < 0,
                _ => true,
            })
            .collect();
        let shown: &[&Change] = if self.compare.show_all || rows.len() <= 100 { &rows } else { &rows[..100] };
        if rows.is_empty() {
            ui.painter().text(Pos2::new(x0, y + 8.0), Align2::LEFT_TOP, tr("Nothing changed here."), font(13.0), theme.text_dim);
            y += 32.0;
        }
        let row_h = 52.0;
        for (k, c) in shown.iter().enumerate() {
            let r = Rect::from_min_size(Pos2::new(x0, y), Vec2::new(w, row_h));
            let id = Id::new(("cmp-row", hash2(old_idx, k)));
            let resp = ui.interact(r, id, Sense::click());
            let hh = ui.ctx().animate_bool_with_time(id.with("h"), resp.hovered(), 0.12);
            let p = ui.painter();
            widgets::shadow(p, r, 10.0, 0.5, &theme);
            p.rect_filled(r, cr(12.0), lerp_color(theme.m3_surface_container, theme.m3_surface_container_high, hh));
            p.rect_stroke(r, cr(12.0), Stroke::new(1.0, theme.m3_outline_variant), egui::StrokeKind::Inside);

            let d = c.delta();
            let (sign, dcol) = if d > 0 { ("+", theme.danger) } else if d < 0 { ("−", theme.ok) } else { ("", theme.text_dim) };
            let dtext = format!("{sign}{}", fmt_size(d.unsigned_abs()));
            let label = if c.path.is_empty() { new.title.clone() } else { c.path.clone() };
            let tag = if c.is_new {
                format!(" · {}", tr("new"))
            } else if c.is_gone {
                format!(" · {}", tr("gone"))
            } else {
                String::new()
            };
            let name = format!("{label}{tag}");
            let name = widgets::truncate(p, &name, &bold(14.0), r.width() - 360.0);
            p.text(Pos2::new(r.left() + 16.0, r.top() + 18.0), Align2::LEFT_CENTER, name, bold(14.0), theme.text);

            let sub = if c.is_new {
                trf("now {size}", &[("size", &fmt_size(c.after))])
            } else if c.is_gone {
                trf("was {size}", &[("size", &fmt_size(c.before))])
            } else {
                trf("{before} → {after}", &[("before", &fmt_size(c.before)), ("after", &fmt_size(c.after))])
            };
            p.text(Pos2::new(r.left() + 16.0, r.top() + 38.0), Align2::LEFT_CENTER, sub, font(12.0), theme.text_dim);

            p.text(Pos2::new(r.right() - 16.0, r.center().y), Align2::RIGHT_CENTER, dtext, bold(14.0), dcol);

            // bar: before (pale) and change (coloured), scaled to the bigger side
            let bw = (r.width() * 0.34).clamp(120.0, 300.0);
            let bar = Rect::from_min_size(Pos2::new(r.right() - 170.0 - bw, r.top() + 14.0), Vec2::new(bw, 7.0));
            let maxv = c.before.max(c.after).max(1) as f64;
            p.rect_filled(bar, cr(3.5), theme.m3_surface_container_high);
            let base_w = bw * (c.before.min(c.after) as f64 / maxv) as f32;
            let diff_w = bw * ((c.before.max(c.after) - c.before.min(c.after)) as f64 / maxv) as f32;
            if c.after >= c.before {
                if base_w > 0.0 {
                    p.rect_filled(Rect::from_min_size(bar.min, Vec2::new(base_w, 7.0)), cr(3.5), theme.text_faint);
                }
                if diff_w > 0.0 {
                    p.rect_filled(Rect::from_min_size(Pos2::new(bar.left() + base_w, bar.top()), Vec2::new(diff_w, 7.0)), cr(3.5), theme.danger);
                }
            } else {
                if base_w > 0.0 {
                    p.rect_filled(Rect::from_min_size(bar.min, Vec2::new(base_w, 7.0)), cr(3.5), theme.text_faint);
                }
                if diff_w > 0.0 {
                    p.rect_filled(Rect::from_min_size(Pos2::new(bar.left() + base_w, bar.top()), Vec2::new(diff_w, 7.0)), cr(3.5), theme.ok);
                }
            }
            y += row_h + 10.0;
        }
        if !self.compare.show_all && rows.len() > 100 {
            let r = Rect::from_center_size(Pos2::new(screen.center().x, y + 20.0), Vec2::new(280.0, 40.0));
            if widgets::button(ui, r, Id::new("cmp-all"), tr("Show all"), None, BtnStyle::Subtle, &theme).clicked() {
                self.compare.show_all = true;
            }
            y += 52.0;
        }

        self.compare.snaps = snaps;
        let _ = place;
        let content_h = y - (screen.top() + TITLEBAR_INSET + 24.0 - self.compare.scroll) + 60.0;
        self.compare.content_h = content_h;
        self.compare_footer(ui, screen);
        // scrollbar (same pattern as the home screen)
        let max_scroll = (content_h - screen.height()).max(0.0);
        let Vmin = screen.top() + TITLEBAR_INSET + 8.0;
        if max_scroll > 0.0 {
            let track = Rect::from_min_max(Pos2::new(screen.right() - 9.0, Vmin), Pos2::new(screen.right() - 4.0, screen.bottom() - 40.0));
            let thumb_h = (track.height() * screen.height() / content_h).max(32.0);
            let t = self.compare.scroll / max_scroll;
            let thumb = Rect::from_min_size(Pos2::new(track.left(), track.top() + (track.height() - thumb_h) * t), Vec2::new(track.width(), thumb_h));
            let resp = ui.interact(thumb.expand2(Vec2::new(4.0, 0.0)), Id::new("compare-scroll"), Sense::drag());
            if resp.dragged() {
                self.compare.scroll = (self.compare.scroll + resp.drag_delta().y * max_scroll / (track.height() - thumb_h).max(1.0)).clamp(0.0, max_scroll);
            }
        }
    }

    fn compare_footer(&mut self, ui: &mut Ui, screen: Rect) {
        ui.painter().text(Pos2::new(screen.center().x, screen.bottom() - 14.0), Align2::CENTER_CENTER, tr("Saved scans stay on this computer. Nothing is deleted here."), font(11.5), self.theme.text_faint);
    }
}

/// `12 Dec 2025, 14:03` from a Unix timestamp, in local terms (UTC ± offset
/// is not read; the clock time is good enough for a label).
fn fmt_when(at: u64) -> String {
    let secs = at as i64;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // civil date from days since 1970-01-01 (Howard Hinnant's algorithm)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let hh = rem / 3600;
    let mm = (rem % 3600) / 60;
    format!("{} {} {}, {:02}:{:02}", d, MONTHS[(m - 1) as usize], year, hh, mm)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(fmt_when(0), "1 Jan 1970, 00:00");
        assert_eq!(fmt_when(1_735_689_600), "1 Jan 2025, 00:00"); // 2025-01-01 UTC
        assert_eq!(fmt_when(1_735_689_600 + 86_400), "2 Jan 2025, 00:00");
    }
}
