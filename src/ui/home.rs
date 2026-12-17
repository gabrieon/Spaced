//! Home screen: a single centered progress ring.

use super::app::{App, Screen, Target};
use super::theme::{lerp_color, lighten, with_alpha};
use super::widgets::{self, bold, cr, font, BtnStyle, Icon};
use crate::i18n::{tr, trf};
use crate::tree::fmt_size;
use crate::update::State as UpState;
use eframe::egui::{self, Align2, Color32, Id, Pos2, Rect, Sense, Stroke, Ui, Vec2};
use std::sync::atomic::Ordering;

pub const TITLEBAR_INSET: f32 = if cfg!(target_os = "macos") { 28.0 } else { 0.0 };

impl App {
    pub fn window_drag_area(&self, ui: &mut Ui, rect: Rect) {
        let resp = ui.interact(rect, Id::new("window-drag").with(rect.min.x as i32), Sense::click_and_drag());
        if resp.drag_started() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if resp.double_clicked() {
            let max = ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false));
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Maximized(!max));
        }
    }

    pub fn home_ui(&mut self, ui: &mut Ui, screen: Rect) {
        let theme = self.theme.clone();
        self.window_drag_area(ui, Rect::from_min_size(screen.min, Vec2::new(screen.width(), 90.0 + TITLEBAR_INSET)));
        let volumes = self.volumes.clone();
        let v = volumes.iter().find(|v| v.is_boot).cloned()
            .or_else(|| volumes.first().cloned());
        let cx = screen.center().x;
        let cy = screen.center().y;
        let d = (screen.width().min(screen.height()) * 0.42).clamp(180.0, 320.0);
        let r_out = d / 2.0;
        let centre = Pos2::new(cx, cy - 20.0);

        if let Some(v) = &v {
            let frac = v.used_frac();
            let anim_frac = ui.ctx().animate_value_with_time(Id::new("home-ring-frac"), frac, 0.6);
            let used_col = if frac > 0.9 {
                theme.danger
            } else if frac > 0.75 {
                theme.warn
            } else if theme.dark {
                lighten(theme.ok, 0.10)
            } else {
                theme.ok
            };
            let p = ui.painter();
            widgets::glow(p, centre, r_out * 1.2, with_alpha(theme.accent, if theme.dark { 0.18 } else { 0.10 }));
            widgets::ring(p, centre, r_out * 0.55, 12.0, anim_frac, used_col, with_alpha(theme.m3_surface_container_highest, 0.7));
            let pct = (anim_frac * 100.0).round() as i64;
            p.text(centre, Align2::CENTER_CENTER, format!("{}%", pct), bold(24.0), theme.text);

            let used_main = trf("{size} used", &[("size", &fmt_size_1(v.used()))]);
            let free_main = trf("{size} free", &[("size", &fmt_size_1(v.available))]);
            let ly = centre.y + r_out + 24.0;
            p.text(Pos2::new(cx - 20.0, ly), Align2::RIGHT_CENTER, used_main, bold(16.0), theme.text);
            p.text(Pos2::new(cx + 20.0, ly), Align2::LEFT_CENTER, free_main, bold(16.0), used_col);

            // scan button
            let btn = Rect::from_center_size(Pos2::new(cx, ly + 52.0), Vec2::new(220.0, 46.0));
            let sel_session = self.sessions.iter().position(|s| matches!(&s.target, Target::Volume(x) if x.mount == v.mount));
            let scanning = sel_session.is_some_and(|s| self.sessions[s].is_scanning());
            if scanning {
                if widgets::button(ui, btn, Id::new("scan-this"), tr("View results"), Some(Icon::Eye), BtnStyle::Primary, &theme).clicked() {
                    if let Some(si) = sel_session { self.screen = Screen::Session(si); }
                }
            } else if sel_session.is_some() {
                if widgets::button(ui, btn, Id::new("scan-this"), tr("View"), Some(Icon::Eye), BtnStyle::Primary, &theme).clicked() {
                    if let Some(si) = sel_session { self.screen = Screen::Session(si); self.sfx(crate::sound::Sfx::Blip); }
                }
            } else {
                if widgets::button(ui, btn, Id::new("scan-this"), tr("Scan this disk"), Some(Icon::Bolt), BtnStyle::Primary, &theme).clicked() {
                    self.start_session(Target::Volume(v.clone()));
                }
            }
        } else {
            ui.painter().text(centre, Align2::CENTER_CENTER, tr("No disks found"), font(13.0), theme.text_faint);
        }

        // settings gear, bottom right
        let gear = Rect::from_center_size(Pos2::new(screen.right() - 30.0, screen.bottom() - 30.0), Vec2::splat(28.0));
        if widgets::icon_button(ui, gear, Id::new("settings"), Icon::Gear, &theme, true).on_hover_text(tr("Settings")).clicked() {
            self.open_settings();
        }
    }

    pub fn update_pill(&mut self, ui: &mut Ui, screen: Rect, right: f32) {
        let theme = self.theme.clone();
        let state = self.updater.state();
        let id = Id::new("update-pill");
        let (label, style, icon) = match &state {
            crate::update::State::Available(r) => (trf("Update to {version}", &[("version", &r.version)]), BtnStyle::Primary, Icon::Download),
            crate::update::State::Downloading => {
                let d = self.updater.downloaded.load(Ordering::Relaxed);
                let tot = self.updater.total.load(Ordering::Relaxed).max(1);
                (trf("Downloading {percent}%", &[("percent", &(d * 100 / tot))]), BtnStyle::Subtle, Icon::Download)
            }
            crate::update::State::Ready(_) => (tr("Restart to update").to_string(), BtnStyle::Primary, Icon::Refresh),
            _ => {
                ui.ctx().animate_bool_with_time(id.with("in"), false, 0.0);
                return;
            }
        };
        let shown = super::sunburst::ease(ui.ctx().animate_bool_with_time(id.with("in"), true, 0.45));
        let (w, h) = (ui.painter().layout_no_wrap(label.clone(), bold(13.0), Color32::WHITE).size().x + 50.0, 30.0);
        let rect = Rect::from_min_size(Pos2::new(right - w, screen.top() - h * (1.0 - shown)), Vec2::new(w, h));
        let corners = egui::CornerRadius { nw: 0, ne: 0, sw: 9, se: 9 };
        if widgets::button_shaped(ui, rect, id, &label, Some(icon), style, &theme, true, corners).clicked() {
            match state {
                crate::update::State::Available(r) => self.updater.install(r, ui.ctx().clone()),
                crate::update::State::Ready(_) => crate::update::restart(),
                _ => {}
            }
        }
    }
}

pub fn section_label(ui: &Ui, pos: Pos2, text: &str, theme: &super::theme::Theme) {
    ui.painter().text(pos, Align2::LEFT_TOP, text, bold(11.0), theme.text_faint);
}

fn fmt_size_1(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KB", "MB", "GB", "TB", "PB"];
    if bytes < 1000 {
        return format!("{bytes} B");
    }
    let mut v = bytes as f64;
    let mut u = 0;
    while v >= 1000.0 && u < UNITS.len() - 1 {
        v /= 1000.0;
        u += 1;
    }
    format!("{:.1} {}", v, UNITS[u])
}
