//! Home screen: disks, recent scans and other sources.

use super::app::{App, Modal, RcloneState, Screen, Target};
use super::theme::{lerp_color, lighten, with_alpha};
use super::widgets::{self, bold, cr, font, BtnStyle, Icon};
use crate::i18n::{tr, tr_status, trf};
use crate::tree::fmt_size;
use crate::update::State as UpState;
use eframe::egui::{self, Align2, Color32, Id, Mesh, Painter, Pos2, Rect, Sense, Shape, Stroke, Ui, Vec2};
use std::f32::consts::{PI, TAU};
use std::sync::atomic::Ordering;
use std::time::Instant;

pub const TITLEBAR_INSET: f32 = if cfg!(target_os = "macos") { 28.0 } else { 0.0 };

impl App {
    /// Header shared by all screens; returns the remaining rect below it.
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
        if self.home_history_dirty {
            self.refresh_home_history();
        }
        let theme = self.theme.clone();
        if self.trash_at.elapsed().as_secs() > 30 {
            self.trash_at = Instant::now();
            self.trash = Some(if crate::scan::demo::enabled() { (12, 3_400_000_000) } else { crate::cleanup::trash_summary() });
        }
        self.window_drag_area(ui, Rect::from_min_size(screen.min, Vec2::new(screen.width(), 90.0 + TITLEBAR_INSET)));

        // 100px of margin (not 48) leaves room for the fixed gear and
        // the scrollbar in the right margin, clear of the cards.
        let w = (screen.width() - 100.0).clamp(200.0, 980.0);
        let x0 = screen.center().x - w / 2.0;
        let volumes = self.volumes.clone();
        // The disk on show: the one picked with the pills, else the boot disk.
        let sel_i = self
            .home_disk
            .as_ref()
            .and_then(|m| volumes.iter().position(|v| &v.mount == m))
            .or_else(|| volumes.iter().position(|v| v.is_boot))
            .or_else(|| if volumes.is_empty() { None } else { Some(0) });
        if let Some(i) = sel_i {
            let m = volumes[i].mount.clone();
            if self.home_disk.as_deref() != Some(m.as_str()) {
                self.home_disk = Some(m);
            }
        }
        let sel_v: Option<crate::disks::Volume> = sel_i.map(|i| volumes[i].clone());
        let sel_session = sel_v.as_ref().and_then(|v| self.sessions.iter().position(|s| matches!(&s.target, Target::Volume(x) if x.mount == v.mount)));
        let sel_scanning = sel_session.is_some_and(|s| self.sessions[s].is_scanning());
        let scan_status: Option<String> = match sel_session {
            Some(si) if sel_scanning => {
                let s = &self.sessions[si];
                let frac = s.progress.fraction();
                let files = s.progress.files.load(Ordering::Relaxed);
                Some(match frac {
                    Some(f) => trf("scanning · {percent}% · {files} files", &[("percent", &format!("{:.0}", f * 100.0)), ("files", &crate::tree::fmt_count_compact(files))]),
                    None => trf("scanning · {files} files", &[("files", &crate::tree::fmt_count_compact(files))]),
                })
            }
            _ => None,
        };
        let low_space = sel_v.as_ref().is_some_and(|v| {
            let pct = self.settings.low_space_percent.max(1) as u64;
            let avail_low = if crate::scan::demo::enabled() && std::env::var_os("SQD_DEMO_LOW").is_some() { v.total / 25 } else { v.available };
            v.total > 0 && avail_low.saturating_mul(100) < v.total.saturating_mul(pct)
        });
        let has_disk = sel_v.is_some();
        let narrow = screen.width() < 720.0;
        let multi = volumes.len() > 1;
        let donut_d = if narrow {
            (screen.width() * 0.56).clamp(180.0, 240.0).min((screen.height() * 0.38).clamp(150.0, 240.0))
        } else {
            (screen.height() * 0.39).clamp(210.0, 320.0).min((screen.width() * 0.36).max(200.0))
        };
        let header_h = 54.0;
        let pills_block = if multi { 10.0 + 28.0 + 10.0 } else { 0.0 };
        let donut_gap = if multi { 18.0 } else { 30.0 };
        let labels_below_h = if narrow && has_disk { 58.0 } else { 0.0 };
        let btn_gap = if has_disk { 34.0 } else { 0.0 };
        let btn_h = if has_disk { 50.0 } else { 0.0 };
        let status_h = if sel_scanning { 24.0 } else { 0.0 };
        let saved_h = if has_disk && self.settings.compressed_saved > 0 { 20.0 } else { 0.0 };
        let low_h = if low_space { 68.0 } else { 0.0 };
        // Approx. height of the closed block, used only to centre it.
        let closed_h = header_h
            + pills_block
            + donut_gap
            + if has_disk { donut_d + labels_below_h } else { 0.0 }
            + btn_gap
            + btn_h
            + status_h
            + saved_h
            + low_h
            + 36.0;
        // The page scrolls when the window is shorter than the content.
        let max_scroll = (self.home_content_h - screen.height()).max(0.0);
        if self.modal.is_none() && ui.rect_contains_pointer(screen) {
            self.home_scroll -= ui.input(|i| i.smooth_scroll_delta.y);
        }
        self.home_scroll = self.home_scroll.clamp(0.0, max_scroll);
        let page_top = screen.top() - self.home_scroll;
        // Closed home is short. Centre the block in the window so it does
        // not cling to the top with empty space below.
        let mut adv_open = ui.ctx().memory(|m| m.data.get_temp::<bool>(Id::new("home-advanced")).unwrap_or(false));
        let lift = if adv_open { 0.0 } else { (((screen.height() - closed_h) / 2.0) - 24.0).clamp(0.0, 110.0) };
        let mut y = page_top + TITLEBAR_INSET + 24.0 + lift;
        // Hangs from the top edge, left of the window caption buttons.
        self.update_pill(ui, screen, screen.right() - 152.0);

        // --- centred disk header, donut and one big button: the whole
        // home screen while Advanced is closed. Only with more than one
        // disk does the pill picker appear under the header.
        let cx = screen.center().x;
        if let Some(v) = &sel_v {
            let kind = if v.is_boot { tr("startup disk") } else if v.removable { tr("removable") } else { tr("volume") };
            let mut parts = vec![fmt_size(v.total), kind.to_string()];
            if !v.fs.is_empty() {
                parts.push(v.fs.clone());
            }
            parts.push(v.mount.clone());
            let sub = parts.join(" · ");
            let p = ui.painter();
            let avail_text = (w - 46.0).max(80.0);
            let name = widgets::truncate(p, &v.name, &bold(16.0), avail_text);
            let sub = widgets::truncate(p, &sub, &font(12.0), avail_text);
            let text_w = p
                .layout_no_wrap(name.clone(), bold(16.0), Color32::WHITE)
                .size()
                .x
                .max(p.layout_no_wrap(sub.clone(), font(12.0), Color32::WHITE).size().x);
            let hx = cx - (34.0 + 12.0 + text_w) / 2.0;
            widgets::draw_icon(p, if v.removable { Icon::External } else { Icon::Disk }, Rect::from_min_size(Pos2::new(hx, y + 9.0), Vec2::splat(34.0)), theme.accent);
            p.text(Pos2::new(hx + 46.0, y + 5.0), Align2::LEFT_TOP, name, bold(16.0), theme.text);
            p.text(Pos2::new(hx + 46.0, y + 29.0), Align2::LEFT_TOP, sub, font(12.0), theme.text_dim);
        } else {
            ui.painter().text(Pos2::new(cx, y + 16.0), Align2::CENTER_CENTER, tr("No disks found"), font(13.0), theme.text_faint);
        }
        y += header_h;
        if multi {
            y += 10.0;
            self.disk_pills(ui, y, cx, &volumes, sel_i, w);
            y += 28.0 + 10.0;
        }
        y += donut_gap;
        if let Some(v) = &sel_v {
            let r_out = donut_d / 2.0;
            let centre = Pos2::new(cx, y + r_out);
            let frac = v.used_frac();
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
            // Real sunburst disk: one ring with used/free slices.
            let geo = super::sunburst::Geometry::new(centre, r_out, 3);
            widgets::glow(ui.painter(), centre, r_out * 1.35, with_alpha(theme.accent, if theme.dark { 0.18 } else { 0.10 }));
            let segs = if self.home_disk_cache.as_ref().map(|c| c.0 == v.mount && c.1 == v.total).unwrap_or(false) {
                self.home_disk_cache.as_ref().unwrap().2.clone()
            } else {
                let mut t = crate::tree::Tree::new(&v.mount, &v.name, crate::tree::Source::Local);
                let used = v.used();
                let free = v.available;
                t.add_child_sized(0, "Used", crate::tree::Kind::Dir, used, 0);
                if free > 0 { t.add_child_sized(0, "Free", crate::tree::Kind::Dir, free, 0); }
                t.get_mut(0).size = v.total.max(1);
                let s = super::sunburst::layout(&t, super::sunburst::View::node(0), &geo, 3, &theme, 0);
                self.home_disk_cache = Some((v.mount.clone(), v.total, s.clone()));
                s
            };
            self.home_anim.set_target(&segs, true);
            self.home_anim.step(self.dt, None);
            let draw = self.home_anim.draw_list();
            let screen = ui.ctx().content_rect();
            let mut verts = Vec::new();
            let mut idx = Vec::new();
            super::sunburst::build_vertices(&draw, &geo, |_a| super::sunburst::SegStyle { flags: 0.0, lift: 0.0 }, &mut verts, &mut idx);
            if let Some(gl) = &self.gl {
                let frame = super::shader::Frame { vertices: verts.clone(), indices: idx.clone(), screen: [screen.width(), screen.height()], center: [geo.center.x, geo.center.y], time: self.time as f32, fx: self.settings.shader_fx };
                p.with_clip_rect(Rect::from_center_size(centre, Vec2::splat(donut_d + 20.0))).add(super::shader::callback(gl.clone(), std::sync::Arc::new(frame), screen));
            } else {
                let mut mesh = egui::Mesh::default();
                for v in verts.chunks_exact(super::sunburst::VERT_FLOATS) {
                    let a = v[5];
                    let c = egui::Color32::from_rgba_premultiplied((v[2] * a * 255.0) as u8, (v[3] * a * 255.0) as u8, (v[4] * a * 255.0) as u8, (a * 255.0) as u8);
                    mesh.colored_vertex(egui::Pos2::new(v[0], v[1]), c);
                }
                mesh.indices = idx;
                p.add(egui::Shape::mesh(mesh));
            }
            let used_pct = if v.total > 0 { (v.used() as f32 * 100.0 / v.total as f32).round() as i64 } else { 0 };
            p.text(Pos2::new(cx, centre.y - 11.0), Align2::CENTER_CENTER, fmt_size(v.total), bold(25.0), theme.text);
            p.text(Pos2::new(cx, centre.y + 15.0), Align2::CENTER_CENTER, tr("Total"), font(13.5), theme.text_dim);
            let used_main = trf("{size} used", &[("size", &fmt_size(v.used()))]);
            let free_main = trf("{size} free", &[("size", &fmt_size(v.available))]);
            let used_sub = format!("({used_pct}%)");
            let free_sub = format!("({}%)", 100 - used_pct);
            if narrow {
                let ly = centre.y + r_out + 18.0;
                p.text(Pos2::new(cx - 14.0, ly), Align2::RIGHT_CENTER, &used_main, bold(15.0), theme.text);
                p.text(Pos2::new(cx - 14.0, ly + 20.0), Align2::RIGHT_CENTER, &used_sub, font(12.5), theme.text_dim);
                p.text(Pos2::new(cx + 14.0, ly), Align2::LEFT_CENTER, &free_main, bold(15.0), used_col);
                p.text(Pos2::new(cx + 14.0, ly + 20.0), Align2::LEFT_CENTER, &free_sub, font(12.5), theme.text_dim);
            } else {
                let lx = centre.x - r_out - 30.0;
                let rx = centre.x + r_out + 30.0;
                p.text(Pos2::new(lx, centre.y - 11.0), Align2::RIGHT_CENTER, used_main, bold(16.5), theme.text);
                p.text(Pos2::new(lx, centre.y + 12.0), Align2::RIGHT_CENTER, used_sub, font(13.0), theme.text_dim);
                p.text(Pos2::new(rx, centre.y - 11.0), Align2::LEFT_CENTER, free_main, bold(16.5), used_col);
                p.text(Pos2::new(rx, centre.y + 12.0), Align2::LEFT_CENTER, free_sub, font(13.0), theme.text_dim);
            }
            // Clicking the disk opens the sunburst view for it.
            let donut_rect = Rect::from_center_size(centre, Vec2::splat(donut_d + 16.0));
            let resp = ui.interact(donut_rect, Id::new("home-donut-click"), Sense::click());
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if resp.clicked() {
                match sel_session {
                    Some(si) => {
                        self.screen = Screen::Session(si);
                        self.sfx(crate::sound::Sfx::Blip);
                    }
                    None => self.start_session(Target::Volume(v.clone())),
                }
            }
            y += donut_d + labels_below_h;
        }
        if let Some(v) = &sel_v {
            y += btn_gap;
            let btn_w = 284.0f32.min((screen.width() - 48.0).max(160.0));
            let btn = Rect::from_center_size(Pos2::new(cx, y + btn_h / 2.0), Vec2::new(btn_w, btn_h));
            self.mark(format!("scan:{}", v.mount), btn);
            match sel_session {
                None => {
                    if widgets::button(ui, btn, Id::new("scan-this"), tr("Scan this disk"), Some(Icon::Bolt), BtnStyle::Primary, &theme).clicked() {
                        self.start_session(Target::Volume(v.clone()));
                    }
                }
                Some(si) if sel_scanning => {
                    if widgets::button(ui, btn, Id::new("scan-this"), tr("Watch"), Some(Icon::Eye), BtnStyle::Primary, &theme).clicked() {
                        self.screen = Screen::Session(si);
                    }
                    let xbtn = Rect::from_center_size(Pos2::new(btn.left() - 24.0, btn.center().y), Vec2::splat(30.0));
                    if widgets::icon_button(ui, xbtn, Id::new("scan-cancel"), Icon::Close, &theme, true).clicked() {
                        self.cancel_session(si);
                    }
                }
                Some(si) => {
                    if widgets::button(ui, btn, Id::new("scan-this"), tr("View"), Some(Icon::Eye), BtnStyle::Primary, &theme).clicked() {
                        self.screen = Screen::Session(si);
                        self.sfx(crate::sound::Sfx::Blip);
                    }
                    let xbtn = Rect::from_center_size(Pos2::new(btn.left() - 24.0, btn.center().y), Vec2::splat(30.0));
                    if widgets::icon_button(ui, xbtn, Id::new("scan-rescan"), Icon::Refresh, &theme, true).clicked() {
                        self.start_session(Target::Volume(v.clone()));
                    }
                }
            }
            y += btn_h;
            if let Some(txt) = &scan_status {
                ui.painter().text(Pos2::new(cx, y + status_h / 2.0), Align2::CENTER_CENTER, txt.as_str(), font(11.5), theme.text_dim);
                y += status_h;
            }
            // A small running total: what squeezing has freed so far.
            if self.settings.compressed_saved > 0 {
                let line = trf("Saved so far: {size}", &[("size", &fmt_size(self.settings.compressed_saved))]);
                ui.painter().text(Pos2::new(cx, y + saved_h / 2.0), Align2::CENTER_CENTER, line, font(11.5), theme.text_faint);
                y += saved_h;
            }
            // low space warning
            if low_space {
                let avail_low = if crate::scan::demo::enabled() && std::env::var_os("SQD_DEMO_LOW").is_some() { v.total / 25 } else { v.available };
                y += 6.0;
                let bw = w.min(600.0);
                let br = Rect::from_min_size(Pos2::new(cx - bw / 2.0, y), Vec2::new(bw, 56.0));
                let p = ui.painter();
                p.rect_filled(br, cr(12.0), with_alpha(theme.warn, 0.14));
                p.rect_stroke(br, cr(12.0), Stroke::new(1.0, with_alpha(theme.warn, 0.5)), egui::StrokeKind::Inside);
                widgets::draw_icon(p, Icon::Warning, Rect::from_center_size(Pos2::new(br.left() + 28.0, br.center().y), Vec2::splat(18.0)), theme.warn);
                let msg = trf("Only {size} free on {name}", &[("size", &fmt_size(avail_low)), ("name", &v.name)]);
                let msg = widgets::truncate(p, &msg, &bold(13.0), (bw - 220.0).max(80.0));
                p.text(Pos2::new(br.left() + 48.0, br.center().y), Align2::LEFT_CENTER, msg, bold(13.0), theme.text);
                let btn = Rect::from_min_size(Pos2::new(br.right() - 166.0, br.center().y - 16.0), Vec2::new(154.0, 32.0));
                if widgets::button(ui, btn, Id::new("low-free"), tr("Free up space"), Some(Icon::Bolt), BtnStyle::Primary, &theme).clicked() {
                    if let Some(si) = sel_session {
                        self.open_cleanup(si);
                    } else {
                        self.start_session(Target::Volume(v.clone()));
                    }
                }
                y += 56.0 + 6.0;
            }
        }
        // --- Top space users: a quick way to act on a finished scan.
        let top_items: Vec<(String, u64)> = match sel_session {
            Some(si) if !sel_scanning => {
                let s = &self.sessions[si];
                let t = s.tree.read().unwrap();
                t.sorted_children(0)
                    .into_iter()
                    .take(3)
                    .map(|n| (t.get(n).name.to_string(), t.get(n).size))
                    .collect()
            }
            _ => Vec::new(),
        };
        if !top_items.is_empty() {
            let h = 44.0 + 22.0 * top_items.len() as f32;
            let rect = Rect::from_min_size(Pos2::new(x0, y), Vec2::new(w, h));
            let p = ui.painter();
            widgets::shadow(p, rect, 14.0, 0.5, &theme);
            p.rect_filled(rect, cr(14.0), theme.m3_surface_container);
            p.rect_stroke(rect, cr(14.0), Stroke::new(1.0, theme.m3_outline_variant), egui::StrokeKind::Inside);
            p.text(Pos2::new(rect.left() + 16.0, rect.top() + 20.0), Align2::LEFT_CENTER, tr("Top space users"), bold(13.0), theme.text);
            let mut yy = rect.top() + 42.0;
            for (name, size) in &top_items {
                let nm = widgets::truncate(p, name, &font(12.0), rect.width() - 140.0);
                p.text(Pos2::new(rect.left() + 16.0, yy), Align2::LEFT_CENTER, nm, font(12.0), theme.text_dim);
                p.text(Pos2::new(rect.right() - 16.0, yy), Align2::RIGHT_CENTER, crate::tree::fmt_size(*size), bold(12.0), theme.text);
                yy += 22.0;
            }
            let btn = Rect::from_min_size(Pos2::new(rect.right() - 120.0, rect.top() + 12.0), Vec2::new(104.0, 28.0));
            if widgets::button(ui, btn, Id::new("home-top-clean"), tr("Clean up"), Some(Icon::Bolt), BtnStyle::Primary, &theme).clicked() {
                if let Some(si) = sel_session {
                    self.open_cleanup(si);
                }
            }
            y += h + 12.0;
        }

        // --- First-run tip: a short hint until the user scans something.
        let tip_dismissed = ui.ctx().memory(|m| m.data.get_temp::<bool>(Id::new("home-tip-dismissed")).unwrap_or(false));
        if !tip_dismissed && self.sessions.is_empty() && self.home_history.is_empty() {
            let rect = Rect::from_min_size(Pos2::new(x0, y), Vec2::new(w, 56.0));
            let p = ui.painter();
            widgets::shadow(p, rect, 14.0, 0.4, &theme);
            p.rect_filled(rect, cr(14.0), theme.m3_secondary_container);
            p.rect_stroke(rect, cr(14.0), Stroke::new(1.0, theme.m3_outline_variant), egui::StrokeKind::Inside);
            p.text(Pos2::new(rect.left() + 16.0, rect.center().y), Align2::LEFT_CENTER, tr("Tip: drag a folder onto this window, or click Scan this disk."), font(12.5), theme.m3_on_secondary_container);
            let close = Rect::from_center_size(Pos2::new(rect.right() - 20.0, rect.center().y), Vec2::splat(24.0));
            if widgets::icon_button(ui, close, Id::new("home-tip-close"), Icon::Close, &theme, true).clicked() {
                ui.ctx().memory_mut(|m| m.data.insert_temp(Id::new("home-tip-dismissed"), true));
            }
            y += 68.0;
        }

        // --- Advanced: deliberately small and faint, tucked under the
        // button. Everything else (Trash, other disks, recent scans,
        // other sources and tools) lives behind it.
        y += 10.0;
        {
            let label = if adv_open { tr("Hide") } else { tr("Advanced") };
            let id = Id::new("home-advanced");
            let tw = ui.painter().layout_no_wrap(label.to_string(), font(11.5), Color32::WHITE).size().x;
            let rect = Rect::from_center_size(Pos2::new(cx, y + 11.0), Vec2::new(tw + 28.0, 22.0));
            let resp = ui.interact(rect, id.with("hit"), Sense::click());
            let hov = ui.ctx().animate_bool_with_time(id.with("h"), resp.hovered(), 0.15);
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if resp.clicked() {
                adv_open = !adv_open;
                ui.ctx().memory_mut(|m| m.data.insert_temp(id, adv_open));
                if adv_open {
                    self.sfx(crate::sound::Sfx::Blip);
                }
            }
            let col = lerp_color(with_alpha(theme.text_faint, 0.72), theme.text_dim, hov);
            let p = ui.painter();
            p.text(Pos2::new(cx, y + 11.0), Align2::CENTER_CENTER, label, font(11.5), col);
            if hov > 0.05 {
                let uy = y + 19.0;
                p.line_segment([Pos2::new(cx - tw / 2.0, uy), Pos2::new(cx + tw / 2.0, uy)], Stroke::new(1.0, with_alpha(col, hov)));
            }
        }
        y += 22.0;
        if adv_open {
            y += 14.0;
        }

        // --- Trash: a common place where space hides (inside Advanced)
        if adv_open {
            let (tc, tb) = self.trash.unwrap_or((0, 0));
            let tr_rect = Rect::from_min_size(Pos2::new(x0, y), Vec2::new(w, 64.0));
            let tr_sub = format!("{} · {}", if tc == 1 { tr("1 item").to_string() } else { trf("{count} items", &[("count", &tc)]) }, fmt_size(tb));
            if tool_card(ui, tr_rect, Id::new("tool-trash"), Icon::Trash, tr("Trash"), &tr_sub, None, &theme) {
                self.cleanup.tab = 3;
                self.open_cleanup(0);
            }
            y += 76.0;
        }

        // --- recent cleanups, when there are any
        if adv_open {
            let j = crate::cleanup::journal();
            if !j.is_empty() {
                let rect = Rect::from_min_size(Pos2::new(x0, y), Vec2::new(w, 64.0));
                let sub = if j.len() == 1 { tr("1 item removed").to_string() } else { trf("{count} items removed", &[("count", &j.len())]) };
                if tool_card(ui, rect, Id::new("tool-journal"), Icon::Clock, tr("Recent cleanups"), &sub, None, &theme) {
                    self.cleanup.tab = 3;
                    self.open_cleanup(0);
                }
                y += 76.0;
            }
        }

        // --- the rest of the scannables, behind Advanced. Other disks
        // are the ones not on show (the pills pick the disk on show).
        y += 8.0;
        let others_vol: Vec<usize> = volumes.iter().enumerate().filter(|(i, _)| Some(*i) != sel_i).map(|(i, _)| i).collect();
        let others: Vec<usize> = (0..self.sessions.len()).filter(|i| !matches!(self.sessions[*i].target, Target::Volume(_))).collect();
        let has_adv = !others_vol.is_empty() || !others.is_empty();
        if adv_open && has_adv {
            if !others_vol.is_empty() {
                section_label(ui, Pos2::new(x0, y), tr("OTHER DISKS"), &theme);
                y += 22.0;
                for i in others_vol {
                    let rect = Rect::from_min_size(Pos2::new(x0, y), Vec2::new(w, 76.0));
                    self.volume_card(ui, rect, i, &volumes[i]);
                    y += 86.0;
                }
            }
            if !others.is_empty() {
                y += 8.0;
                section_label(ui, Pos2::new(x0, y), tr("RECENT SCANS"), &theme);
                y += 22.0;
                for i in others {
                    let rect = Rect::from_min_size(Pos2::new(x0, y), Vec2::new(w, 64.0));
                    self.session_card(ui, rect, i);
                    y += 74.0;
                }
            }
        }
        if adv_open {
        // --- add a place
        y += 8.0;
        section_label(ui, Pos2::new(x0, y), tr("SCAN SOMETHING ELSE"), &theme);
        y += 22.0;
        let gap = 14.0;
        let cw = (w - gap * 2.0) / 3.0;
        let rclone_state = self.rclone.lock().unwrap().clone();
        let rclone_sub = match &rclone_state {
            RcloneState::Looking => tr("Looking for rclone…").to_string(),
            RcloneState::Missing => tr("S3, Drive, FTP… (needs rclone)").to_string(),
            RcloneState::Ready(v) if v.is_empty() => tr("Add Google Drive, S3, Dropbox…").to_string(),
            RcloneState::Ready(v) => if v.len() == 1 { tr("1 remote configured").to_string() } else { trf("{n} remotes configured", &[("n", &v.len())]) },
        };
        let cards = [
            (Icon::Folder, tr("A folder"), tr("Pick any folder, or drop it here").to_string(), 0usize),
            (Icon::Server, tr("Remote server"), tr("Any machine you can SSH into").to_string(), 1),
            (Icon::Cloud, tr("Cloud storage"), rclone_sub, 2),
        ];
        for (k, (icon, title, sub, action)) in cards.into_iter().enumerate() {
            let rect = Rect::from_min_size(Pos2::new(x0 + k as f32 * (cw + gap), y), Vec2::new(cw, 104.0));
            if source_card(ui, rect, Id::new(("src", k)), icon, title, &sub, &theme).clicked() {
                match action {
                    0 => {
                        if let Some(p) = super::pick_folder(tr("Choose a folder to scan")) {
                            self.start_session(Target::Folder(p));
                        }
                    }
                    1 => {
                        let host = self.settings.ssh_history.first().cloned().unwrap_or_default();
                        self.open_modal(Modal::Ssh { host, path: "/".into() });
                    }
                    _ => self.open_modal(Modal::Rclone { path: String::new(), confirm_remove: None }),
                }
            }
        }
        y += 118.0;

        // --- tools
        section_label(ui, Pos2::new(x0, y), tr("TOOLS"), &theme);
        y += 22.0;
        let rect = Rect::from_min_size(Pos2::new(x0, y), Vec2::new(w, 64.0));
        if tool_card(ui, rect, Id::new("tool-dupes"), Icon::Copies, tr("Find duplicates"), tr("Photos, videos and projects copied in more than one place"), self.dupes.as_ref().map(|d| d.is_scanning()), &theme) {
            self.open_dupes();
        }
        y += 76.0;
        } // end Advanced block

        // --- what changed: only when a place has 2+ saved scans
        // Reads the cached list only; see `refresh_home_history`.
        #[allow(clippy::needless_question_mark)]
        if adv_open {
            use std::collections::HashMap;
            let all = &self.home_history;
            let mut by_place: HashMap<String, Vec<crate::history::Snapshot>> = HashMap::new();
            for s in all.iter() {
                by_place.entry(s.place.clone()).or_default().push(s.clone());
            }
            let mut ready: Vec<(String, String, Vec<u64>)> = by_place
                .into_iter()
                .filter(|(_, v)| v.len() >= 2)
                .map(|(place, v)| {
                    let totals: Vec<u64> = v.iter().map(|s| s.total).collect();
                    let b = v.last().unwrap();
                    (place, b.title.clone(), totals)
                })
                .collect();
            ready.sort();
            if !ready.is_empty() {
                section_label(ui, Pos2::new(x0, y), tr("HISTORY"), &theme);
                y += 22.0;
                for (k, (place, newest, totals)) in ready.iter().enumerate() {
                    let rect = Rect::from_min_size(Pos2::new(x0, y), Vec2::new(w, 52.0));
                    let btn = Rect::from_min_size(Pos2::new(rect.right() - 150.0, rect.center().y - 16.0), Vec2::new(136.0, 32.0));
                    let first = totals.first().copied().unwrap_or(0);
                    let last = totals.last().copied().unwrap_or(0);
                    let sub = format!("{} · {} to {}", place, crate::tree::fmt_size(first), crate::tree::fmt_size(last));
                    let id = Id::new(("chg", k));
                    let resp = ui.interact(rect, id, Sense::click());
                    let h = ui.ctx().animate_bool_with_time(id.with("h"), resp.hovered(), 0.15);
                    {
                        let p = ui.painter();
                        widgets::shadow(p, rect, 10.0, 0.5, &theme);
                        p.rect_filled(rect, cr(12.0), lerp_color(theme.m3_surface_container, theme.m3_surface_container_high, h));
                        p.rect_stroke(rect, cr(12.0), Stroke::new(1.0, theme.m3_outline_variant), egui::StrokeKind::Inside);
                        let tile = Rect::from_min_size(rect.min + Vec2::new(12.0, 6.0), Vec2::splat(40.0));
                        p.rect_filled(tile, cr(12.0), theme.accent);
                        widgets::draw_icon(p, Icon::Clock, tile.shrink(10.0), Color32::WHITE);
                        let title = if newest.is_empty() { place.clone() } else { newest.clone() };
                        let t2 = widgets::truncate(p, &title, &bold(14.0), rect.width() - 320.0);
                        p.text(Pos2::new(tile.right() + 12.0, rect.top() + 17.0), Align2::LEFT_CENTER, t2, bold(14.0), theme.text);
                        let s2 = widgets::truncate(p, &sub, &font(12.0), rect.width() - 320.0);
                        p.text(Pos2::new(tile.right() + 12.0, rect.top() + 37.0), Align2::LEFT_CENTER, s2, font(12.0), theme.text_dim);
                        // Small trend sparkline on the right side of the card.
                        if totals.len() >= 2 {
                            let spark = Rect::from_min_size(Pos2::new(rect.right() - 250.0, rect.top() + 8.0), Vec2::new(90.0, 36.0));
                            let mn = *totals.iter().min().unwrap() as f32;
                            let mx = *totals.iter().max().unwrap() as f32;
                            let range = (mx - mn).max(1.0);
                            let mut pts = Vec::new();
                            for (i, t) in totals.iter().enumerate() {
                                let x = spark.left() + spark.width() * i as f32 / (totals.len() - 1) as f32;
                                let y = spark.bottom() - ((*t as f32 - mn) / range) * spark.height();
                                pts.push(Pos2::new(x, y));
                            }
                            p.add(Shape::line(pts, Stroke::new(1.5, theme.accent)));
                        }
                    }
                    if widgets::button(ui, btn, id.with("b"), tr("History"), Some(Icon::Clock), BtnStyle::Primary, &theme).clicked() || resp.clicked() {
                        self.open_compare(place.clone());
                    }
                    y += 62.0;
                }
                y += 8.0;
            }
        }

        // Settings: a lone gear fixed in the bottom-right corner.
        {
            let gear = Rect::from_min_size(Pos2::new(screen.right() - 46.0, screen.bottom() - 46.0), Vec2::splat(30.0));
            if widgets::icon_button(ui, gear, Id::new("settings"), Icon::Gear, &theme, true).clicked() {
                self.open_settings();
            }
        }
        let p = ui.painter();
        let foot = format!("v{} · {}", env!("CARGO_PKG_VERSION"), tr("drop a folder anywhere to scan it · Esc goes back"));
        let foot_y = (y + 20.0).max(screen.bottom() - 26.0 - self.home_scroll);
        p.text(Pos2::new(screen.center().x, foot_y), Align2::CENTER_CENTER, foot, font(11.5), theme.text_faint);
        // Extra room at the end so the last card can scroll clear of
        // the fixed gear in the corner.
        self.home_content_h = y + 64.0 - page_top;
        if max_scroll > 0.0 {
            let track = Rect::from_min_max(Pos2::new(screen.right() - 9.0, screen.top() + TITLEBAR_INSET + 8.0), Pos2::new(screen.right() - 4.0, screen.bottom() - 8.0));
            let thumb_h = (track.height() * screen.height() / self.home_content_h).max(32.0);
            let t = self.home_scroll / max_scroll;
            let thumb = Rect::from_min_size(Pos2::new(track.left(), track.top() + (track.height() - thumb_h) * t), Vec2::new(track.width(), thumb_h));
            let resp = ui.interact(thumb.expand2(Vec2::new(4.0, 0.0)), Id::new("home-scroll"), Sense::drag());
            if resp.dragged() {
                self.home_scroll = (self.home_scroll + resp.drag_delta().y * max_scroll / (track.height() - thumb_h).max(1.0)).clamp(0.0, max_scroll);
            }
            let h = ui.ctx().animate_bool_with_time(Id::new("home-scroll-h"), resp.hovered() || resp.dragged(), 0.12);
            let p = ui.painter();
            p.rect_filled(track, cr(3.0), with_alpha(theme.stroke, 0.35));
            p.rect_filled(thumb, cr(3.0), lerp_color(with_alpha(theme.text_faint, 0.8), theme.text_dim, h));
        }
    }

    /// The update button, as a ribbon hanging from the top edge of the
    /// window: it slides down when it appears. `right` is its right edge.
    pub fn update_pill(&mut self, ui: &mut Ui, screen: Rect, right: f32) {
        let theme = self.theme.clone();
        let state = self.updater.state();
        let id = Id::new("update-pill");
        let (label, style, icon) = match &state {
            UpState::Available(r) => (trf("Update to {version}", &[("version", &r.version)]), BtnStyle::Primary, Icon::Download),
            UpState::Downloading => {
                let d = self.updater.downloaded.load(Ordering::Relaxed);
                let tot = self.updater.total.load(Ordering::Relaxed).max(1);
                (trf("Downloading {percent}%", &[("percent", &(d * 100 / tot))]), BtnStyle::Subtle, Icon::Download)
            }
            UpState::Ready(_) => (tr("Restart to update").to_string(), BtnStyle::Primary, Icon::Refresh),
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
                UpState::Available(r) => self.updater.install(r, ui.ctx().clone()),
                UpState::Ready(_) => crate::update::restart(),
                _ => {}
            }
        }
    }

    /// Centred pill picker under the disk header; only drawn (by the
    /// caller) when there is more than one disk to pick from.
    fn disk_pills(&mut self, ui: &mut Ui, y: f32, cx: f32, volumes: &[crate::disks::Volume], sel_i: Option<usize>, page_w: f32) {
        let theme = self.theme.clone();
        let gap = 8.0;
        let n = volumes.len().max(1);
        let avail = page_w.max(120.0);
        let max_w = ((avail - gap * (n - 1) as f32) / n as f32).max(44.0);
        let mut widths: Vec<f32> = Vec::with_capacity(volumes.len());
        {
            let p = ui.painter();
            for v in volumes {
                let tw = p.layout_no_wrap(v.name.clone(), bold(12.0), Color32::WHITE).size().x;
                widths.push((tw + 26.0).clamp(44.0, max_w));
            }
        }
        let total_w: f32 = widths.iter().sum::<f32>() + gap * (n - 1) as f32;
        let mut x = cx - total_w / 2.0;
        for (i, v) in volumes.iter().enumerate() {
            let rect = Rect::from_min_size(Pos2::new(x, y), Vec2::new(widths[i], 28.0));
            let id = Id::new(("disk-pill", &v.mount));
            let resp = ui.interact(rect, id, Sense::click());
            let hov = ui.ctx().animate_bool_with_time(id.with("h"), resp.hovered(), 0.12);
            let sel = ui.ctx().animate_bool_with_time(id.with("s"), sel_i == Some(i), 0.18);
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            let p = ui.painter();
            let fill = lerp_color(lerp_color(with_alpha(theme.surface, 0.55), theme.surface_hi, hov), theme.m3_primary, sel);
            p.rect_filled(rect, cr(14.0), fill);
            p.rect_stroke(rect, cr(14.0), Stroke::new(1.0, lerp_color(theme.m3_outline_variant, with_alpha(theme.m3_primary, 0.0), sel)), egui::StrokeKind::Inside);
            let label = widgets::truncate(p, &v.name, &bold(12.0), (widths[i] - 26.0).max(20.0));
            let col = lerp_color(lerp_color(theme.text_dim, theme.text, hov), theme.m3_on_primary, sel);
            p.text(rect.center(), Align2::CENTER_CENTER, label, bold(12.0), col);
            if resp.clicked() && sel_i != Some(i) {
                self.home_disk = Some(v.mount.clone());
                self.sfx(crate::sound::Sfx::Blip);
            }
            x += widths[i] + gap;
        }
    }

    fn volume_card(&mut self, ui: &mut Ui, rect: Rect, i: usize, v: &crate::disks::Volume) {
        let theme = self.theme.clone();
        let id = Id::new(("vol", &v.mount));
        let resp = ui.interact(rect, id, Sense::click());
        let hov = ui.ctx().animate_bool_with_time(id.with("h"), resp.hovered(), 0.15);
        let session = self.sessions.iter().position(|s| matches!(&s.target, Target::Volume(x) if x.mount == v.mount));
        // The featured device row (104 high) has larger type and no small Scan
        // button; the big centred button below it does the job.
        let big = rect.height() > 90.0;
        let show_btn = !(big && session.is_none());
        let r = rect;
        {
            let p = ui.painter();
            widgets::shadow(p, r, 14.0, 0.5 + 0.7 * hov, &theme);
            p.rect_filled(r, cr(14.0), lerp_color(theme.m3_surface_container, theme.m3_surface_container_high, hov));
            p.rect_stroke(r, cr(14.0), Stroke::new(1.0, lerp_color(theme.m3_outline_variant, theme.m3_outline, hov)), egui::StrokeKind::Inside);
            // icon (no tile)
            let tile_size = if big { 56.0 } else { 44.0 };
            let tile_off = if big { 24.0 } else { 16.0 };
            let tile = Rect::from_min_size(r.min + Vec2::new(14.0, tile_off), Vec2::splat(tile_size));
            let tc = if v.is_boot { theme.accent } else { theme.accent2 };
            widgets::draw_icon(p, if v.removable { Icon::External } else { Icon::Disk }, tile.shrink(10.0), tc);
            // texts
            p.text(Pos2::new(tile.right() + 14.0, r.top() + if big { 38.0 } else { 26.0 }), Align2::LEFT_CENTER, &v.name, bold(if big { 17.0 } else { 15.0 }), theme.text);
            let kind = if v.is_boot { tr("startup disk") } else if v.removable { tr("removable") } else { tr("volume") };
            let sub = format!("{} · {} · {} · {}", fmt_size(v.total), kind, v.fs, v.mount);
            let sub = widgets::truncate(p, &sub, &font(12.0), (r.width() - 480.0).max(80.0));
            p.text(Pos2::new(tile.right() + 14.0, r.top() + if big { 64.0 } else { 48.0 }), Align2::LEFT_CENTER, sub, font(12.0), theme.text_dim);
        }

        // right side: bar + button(s)
        let btn = Rect::from_min_size(Pos2::new(r.right() - 118.0, r.center().y - 16.0), Vec2::new(104.0, 32.0));
        // leave room for the small refresh / cancel button that sits left of `btn`;
        // with no button, the bar takes that space instead
        let bar = if show_btn {
            Rect::from_min_size(Pos2::new(btn.left() - 48.0 - 190.0, r.center().y - 10.0), Vec2::new(190.0, 8.0))
        } else {
            Rect::from_min_size(Pos2::new(r.right() - 344.0, r.center().y - 10.0), Vec2::new(320.0, 8.0))
        };
        let p = ui.painter().clone();
        match session.map(|s| &self.sessions[s]) {
            Some(s) if s.is_scanning() => {
                let frac = s.progress.fraction();
                widgets::progress_bar(&p, bar, frac, &theme, self.time, None);
                let files = s.progress.files.load(Ordering::Relaxed);
                let txt = match frac {
                    Some(f) => trf("scanning · {percent}% · {files} files", &[("percent", &format!("{:.0}", f * 100.0)), ("files", &crate::tree::fmt_count_compact(files))]),
                    None => trf("scanning · {files} files", &[("files", &crate::tree::fmt_count_compact(files))]),
                };
                let txt = widgets::truncate(&p, &txt, &font(11.5), bar.width().max(60.0));
                p.text(Pos2::new(bar.left(), bar.bottom() + 12.0), Align2::LEFT_CENTER, txt, font(11.5), theme.text_dim);
                if widgets::button(ui, btn, id.with("view"), tr("Watch"), Some(Icon::Eye), BtnStyle::Subtle, &theme).clicked() {
                    self.screen = Screen::Session(session.unwrap());
                }
                let x = Rect::from_center_size(Pos2::new(btn.left() - 22.0, btn.center().y), Vec2::splat(28.0));
                if widgets::icon_button(ui, x, id.with("cancel"), Icon::Close, &theme, true).clicked() {
                    self.cancel_session(session.unwrap());
                }
            }
            other => {
                let used = v.used_frac();
                let col = if used > 0.9 { theme.danger } else if used > 0.75 { theme.warn } else { theme.ok };
                widgets::progress_bar(&p, bar, Some(used), &theme, 0.25, Some(col));
                p.text(Pos2::new(bar.right(), bar.bottom() + 12.0), Align2::RIGHT_CENTER, trf("{size} free", &[("size", &fmt_size(v.available))]), bold(12.0), col);
                p.text(Pos2::new(bar.left(), bar.bottom() + 12.0), Align2::LEFT_CENTER, trf("{size} used", &[("size", &fmt_size(v.used()))]), font(11.5), theme.text_faint);
                if other.is_some() {
                    if widgets::button(ui, btn, id.with("view"), tr("View"), Some(Icon::Eye), BtnStyle::Primary, &theme).clicked() || resp.clicked() {
                        self.screen = Screen::Session(session.unwrap());
                        self.sfx(crate::sound::Sfx::Blip);
                    }
                    let rr = Rect::from_center_size(Pos2::new(btn.left() - 22.0, btn.center().y), Vec2::splat(28.0));
                    if widgets::icon_button(ui, rr, id.with("rescan"), Icon::Refresh, &theme, true).clicked() {
                        self.start_session(Target::Volume(v.clone()));
                    }
                } else if show_btn && {
                    self.mark(format!("scan:{}", v.mount), btn);
                    widgets::button(ui, btn, id.with("scan"), tr("Scan"), Some(Icon::Bolt), BtnStyle::Primary, &theme).clicked() || resp.clicked()
                } {
                    self.start_session(Target::Volume(v.clone()));
                }
            }
        }
        let _ = i;
    }

    fn session_card(&mut self, ui: &mut Ui, rect: Rect, i: usize) {
        let theme = self.theme.clone();
        let id = Id::new(("sess", i));
        let resp = ui.interact(rect, id, Sense::click());
        let hov = ui.ctx().animate_bool_with_time(id.with("h"), resp.hovered(), 0.15);
        let s = &self.sessions[i];
        let (icon, kind) = match &s.target {
            Target::Folder(_) => (Icon::Folder, tr("folder")),
            Target::Ssh { .. } => (Icon::Server, tr("server")),
            Target::Rclone(_) => (Icon::Cloud, tr("cloud")),
            Target::Volume(_) => (Icon::Disk, tr("disk")),
        };
        let size = {
            let t = s.tree.read().unwrap();
            t.get(t.root).size
        };
        let status = if let Some(e) = s.progress.error.lock().unwrap().clone() {
            trf("failed: {error}", &[("error", &e)])
        } else if s.is_scanning() {
            let st = s.progress.status.lock().unwrap().clone();
            trf("{status}… {files} files", &[("status", &tr_status(&st)), ("files", &crate::tree::fmt_count_compact(s.progress.files.load(Ordering::Relaxed)))])
        } else {
            format!("{} · {}", kind, fmt_size(size))
        };
        let scanning = s.is_scanning();
        let title = s.title.clone();
        {
            let p = ui.painter();
            let r = rect;
            widgets::shadow(p, r, 14.0, 0.5 + 0.7 * hov, &theme);
            p.rect_filled(r, cr(14.0), lerp_color(theme.m3_surface_container, theme.m3_surface_container_high, hov));
            p.rect_stroke(r, cr(14.0), Stroke::new(1.0, lerp_color(theme.m3_outline_variant, theme.m3_outline, hov)), egui::StrokeKind::Inside);
            let tile = Rect::from_min_size(r.min + Vec2::new(12.0, 12.0), Vec2::splat(40.0));
            widgets::draw_icon(p, icon, tile.shrink(10.0), theme.accent);
            let t2 = widgets::truncate(p, &title, &bold(14.0), r.width() - 260.0);
            p.text(Pos2::new(tile.right() + 12.0, r.top() + 22.0), Align2::LEFT_CENTER, t2, bold(14.0), theme.text);
            let st = widgets::truncate(p, &status, &font(12.0), r.width() - 260.0);
            p.text(Pos2::new(tile.right() + 12.0, r.top() + 42.0), Align2::LEFT_CENTER, st, font(12.0), theme.text_dim);
        }
        let btn = Rect::from_min_size(Pos2::new(rect.right() - 118.0, rect.center().y - 16.0), Vec2::new(104.0, 32.0));
        if widgets::button(ui, btn, id.with("v"), if scanning { tr("Watch") } else { tr("View") }, Some(Icon::Eye), BtnStyle::Primary, &theme).clicked() || resp.clicked() {
            self.screen = Screen::Session(i);
        }
        let x = Rect::from_center_size(Pos2::new(btn.left() - 22.0, btn.center().y), Vec2::splat(28.0));
        if widgets::icon_button(ui, x, id.with("x"), Icon::Close, &theme, true).clicked() {
            self.cancel_session(i);
        }
    }
}

/// Annulus sector from angle `a0` to `a1` as a triangle mesh, so the
/// radial cuts at both ends are flat (the caller draws the separators).
fn donut_sector(p: &Painter, centre: Pos2, r_in: f32, r_out: f32, a0: f32, a1: f32, col: Color32) {
    let sweep = a1 - a0;
    if sweep.abs() < 1e-4 || r_out <= r_in {
        return;
    }
    let steps = ((sweep.abs() / TAU) * 128.0).ceil().max(2.0) as usize;
    let mut mesh = Mesh::default();
    for i in 0..=steps {
        let a = a0 + sweep * i as f32 / steps as f32;
        let dir = Vec2::angled(a);
        mesh.colored_vertex(centre + dir * r_out, col);
        mesh.colored_vertex(centre + dir * r_in, col);
    }
    for i in 0..steps as u32 {
        let a = 2 * i;
        mesh.add_triangle(a, a + 1, a + 2);
        mesh.add_triangle(a + 1, a + 3, a + 2);
    }
    p.add(Shape::mesh(mesh));
}

pub fn section_label(ui: &Ui, pos: Pos2, text: &str, theme: &super::theme::Theme) {
    ui.painter().text(pos, Align2::LEFT_TOP, text, bold(11.0), theme.text_faint);
}

/// A wide card that opens a tool; `running` is Some once the tool was opened.
#[allow(clippy::too_many_arguments)]
fn tool_card(ui: &mut Ui, rect: Rect, id: Id, icon: Icon, title: &str, sub: &str, running: Option<bool>, theme: &super::theme::Theme) -> bool {
    let resp = ui.interact(rect, id, Sense::click());
    let hov = ui.ctx().animate_bool_with_time(id.with("h"), resp.hovered(), 0.15);
    {
        let p = ui.painter();
        let r = rect;
        widgets::shadow(p, r, 14.0, 0.5 + 0.7 * hov, theme);
        p.rect_filled(r, cr(14.0), lerp_color(theme.m3_surface_container, theme.m3_surface_container_high, hov));
        p.rect_stroke(r, cr(14.0), Stroke::new(1.0, lerp_color(theme.m3_outline_variant, theme.m3_outline, hov)), egui::StrokeKind::Inside);
        let tile = Rect::from_min_size(r.min + Vec2::new(12.0, 12.0), Vec2::splat(40.0));
        let tcol = if icon == Icon::Copies { theme.accent2 } else { theme.accent };
        widgets::draw_icon(p, icon, tile.shrink(10.0), tcol);
        p.text(Pos2::new(tile.right() + 12.0, r.top() + 22.0), Align2::LEFT_CENTER, title, bold(14.0), theme.text);
        let status = match running {
            Some(true) => tr("Comparing…").to_string(),
            _ => sub.to_string(),
        };
        let st = widgets::truncate(p, &status, &font(12.0), r.width() - 200.0);
        p.text(Pos2::new(tile.right() + 12.0, r.top() + 42.0), Align2::LEFT_CENTER, st, font(12.0), theme.text_dim);
    }
    let btn = Rect::from_min_size(Pos2::new(rect.right() - 118.0, rect.center().y - 16.0), Vec2::new(104.0, 32.0));
    let label = if running.is_some() { tr("View") } else { tr("Open") };
    widgets::button(ui, btn, id.with("b"), label, Some(Icon::Copies), BtnStyle::Primary, theme).clicked() || resp.clicked()
}

fn source_card(ui: &mut Ui, rect: Rect, id: Id, icon: Icon, title: &str, sub: &str, theme: &super::theme::Theme) -> egui::Response {
    let resp = ui.interact(rect, id, Sense::click());
    let hov = ui.ctx().animate_bool_with_time(id.with("h"), resp.hovered(), 0.15);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let p = ui.painter();
    let r = rect;
    widgets::shadow(p, r, 14.0, 0.4 + 0.6 * hov, theme);
    p.rect_filled(r, cr(14.0), lerp_color(theme.m3_surface_container, theme.m3_surface_container_high, hov));
    p.rect_stroke(r, cr(14.0), Stroke::new(1.0, lerp_color(theme.m3_outline_variant, theme.m3_outline, hov)), egui::StrokeKind::Inside);

    let ic = Pos2::new(r.left() + 20.0, r.top() + 24.0);
    widgets::draw_icon(p, icon, Rect::from_center_size(ic, Vec2::splat(20.0)), theme.accent);
    p.text(Pos2::new(r.left() + 16.0, r.top() + 66.0), Align2::LEFT_CENTER, title, bold(14.0), theme.text);
    let s = widgets::truncate(p, sub, &font(11.5), r.width() - 28.0);
    p.text(Pos2::new(r.left() + 16.0, r.top() + 86.0), Align2::LEFT_CENTER, s, font(11.5), theme.text_dim);
    resp
}
