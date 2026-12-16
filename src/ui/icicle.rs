//! Icicle view: one row per folder depth (a flame graph turned upside down).
//! The top row is the open folder; each row below shows the contents of the
//! folders above it, sized by how much space they take. Works with the same
//! keys as the sunburst and the treemap, so zooming keeps the same view.

use super::app::{App, CtxMenu, Target};
use super::sunburst::{group_key, view_children, SegKind, View, FREE_KEY};
use super::theme::{lerp_color, with_alpha, Theme};
use super::treemap::Tile;
use super::view::node_label;
use super::widgets::{self, bold, cr, font};
use crate::i18n::{tr, trf};
use crate::sound::Sfx;
use crate::tree::{fmt_count, fmt_size, Kind, Tree, NONE};
use eframe::egui::{self, Align2, Color32, Id, Pos2, Rect, Sense, Stroke, Ui, Vec2};
use std::time::Instant;

/// Cells narrower than this (in points) fold into "smaller items".
const MIN_W: f32 = 7.0;
/// A folder this wide shows its children in the next row.
const EXPAND_W: f32 = 46.0;
/// Gap between cells, in points.
const PAD: f32 = 1.0;
const MAX_TILES: usize = 9000;

#[derive(Clone)]
struct Cell {
    key: u64,
    node: u32,
    kind: SegKind,
    size: u64,
    x0: f32,
    x1: f32,
    depth: u8,
    color: Color32,
    expand: bool,
}

fn cell_color(theme: &Theme, kind: Kind, index: usize, depth: u8) -> Color32 {
    match kind {
        Kind::Dir => theme.sibling_color(index, depth as usize, false),
        Kind::File => theme.sibling_color(index, depth as usize, true),
        Kind::SmallFiles => theme.aggregate_color(),
        Kind::Hidden => lerp_color(theme.neutral, theme.bg_bottom, 0.35),
        Kind::Mount | Kind::Link => theme.text_faint,
    }
}

#[allow(clippy::too_many_arguments)]
fn place_children(
    tree: &Tree,
    kids: &[u32],
    base_skip: usize,
    parent_node: u32,
    parent_size: u64,
    x0: f32,
    x1: f32,
    area_w: f32,
    depth: u8,
    max_depth: usize,
    theme: &Theme,
    out: &mut Vec<Cell>,
) {
    if parent_size == 0 || x1 <= x0 {
        return;
    }
    let span = x1 - x0;
    let n = kids.len();
    let mut i = 0;
    let mut x = x0;
    let mut rest = 0u64;
    while i < n {
        let c = kids[i];
        let node = tree.get(c);
        let w = span * node.size as f32 / parent_size as f32;
        let wpx = w * area_w;
        if (wpx < MIN_W && i + 1 < n) || wpx < MIN_W * 0.25 {
            rest = kids[i..].iter().map(|k| tree.get(*k).size).sum();
            break;
        }
        let expand = (depth as usize) < max_depth
            && node.kind == Kind::Dir
            && node.first_child != NONE
            && tree.can_enter(c)
            && wpx >= EXPAND_W;
        out.push(Cell {
            key: c as u64,
            node: c,
            kind: SegKind::Node(node.kind),
            size: node.size,
            x0: x,
            x1: if i + 1 == n { x1 } else { x + w },
            depth,
            color: cell_color(theme, node.kind, i, depth),
            expand,
        });
        x += w;
        i += 1;
    }
    if rest > 0 {
        let skip = base_skip + i;
        out.push(Cell {
            key: group_key(parent_node, skip),
            node: parent_node,
            kind: SegKind::Group { parent: parent_node, skip, count: n - i },
            size: rest,
            x0: x,
            x1,
            depth,
            color: theme.aggregate_color(),
            expand: false,
        });
    }
}

/// Lays out the view inside `area`: one equal-height row per depth.
pub fn layout(tree: &Tree, view: View, area: Rect, max_depth: usize, theme: &Theme, free: u64) -> Vec<Tile> {
    let mut out = Vec::new();
    if !tree.is_alive(view.node) {
        return out;
    }
    let (kids, total) = view_children(tree, view);
    let root_kind = if view.skip > 0 {
        SegKind::Group { parent: view.node, skip: view.skip, count: kids.len() }
    } else {
        SegKind::Node(tree.get(view.node).kind)
    };
    let mut rows: Vec<Vec<Cell>> = Vec::new();
    rows.push(vec![Cell {
        key: view.key(),
        node: view.node,
        kind: root_kind,
        size: total,
        x0: 0.0,
        x1: 1.0,
        depth: 0,
        color: theme.surface_hi,
        expand: total > 0 && max_depth > 0,
    }]);
    while rows.len() <= max_depth {
        let depth = rows.len() as u8;
        let parents: Vec<(u32, u64, f32, f32, bool)> = rows[depth as usize - 1]
            .iter()
            .filter(|c| c.expand)
            .map(|c| (c.node, c.size, c.x0, c.x1, c.depth == 0))
            .collect();
        if parents.is_empty() {
            break;
        }
        let mut next: Vec<Cell> = Vec::new();
        for (pnode, psize, x0, x1, is_root) in parents {
            if out.len() + next.len() > MAX_TILES {
                break;
            }
            let (ckids, base_skip) = if is_root { (kids.clone(), view.skip) } else { (tree.sorted_children(pnode), 0) };
            let (px0, px1) = if is_root && free > 0 {
                let frac = total as f32 / (total + free) as f32;
                (x0, x0 + (x1 - x0) * frac)
            } else {
                (x0, x1)
            };
            if is_root && free > 0 {
                next.push(Cell {
                    key: FREE_KEY,
                    node: view.node,
                    kind: SegKind::Free,
                    size: free,
                    x0: px1,
                    x1,
                    depth,
                    color: lerp_color(theme.bg_top, theme.text_faint, 0.32),
                    expand: false,
                });
            }
            place_children(tree, &ckids, base_skip, pnode, psize, px0, px1, area.width(), depth, max_depth, theme, &mut next);
        }
        if next.is_empty() {
            break;
        }
        next.sort_by(|a, b| a.x0.partial_cmp(&b.x0).unwrap_or(std::cmp::Ordering::Equal));
        rows.push(next);
    }
    let n_rows = rows.len() as f32;
    let row_h = area.height() / n_rows.max(1.0);
    for (d, row) in rows.iter().enumerate() {
        let top = area.top() + row_h * d as f32;
        for c in row {
            let left = area.left() + area.width() * c.x0;
            let right = area.left() + area.width() * c.x1;
            let r = Rect::from_min_max(Pos2::new(left, top), Pos2::new(right, top + row_h));
            if r.width() < 1.0 || r.height() < 1.0 {
                continue;
            }
            out.push(Tile { key: c.key, node: c.node, kind: c.kind, rect: r, depth: c.depth, color: c.color, size: c.size, nested: false });
        }
    }
    out
}

/// Dark or light text depending on the cell colour.
fn contrast_text(bg: Color32, default: Color32) -> Color32 {
    let l = 0.299 * bg.r() as f32 + 0.587 * bg.g() as f32 + 0.114 * bg.b() as f32;
    if l > 150.0 {
        Color32::from_rgb(0x1d, 0x1d, 0x1f)
    } else if default == Color32::from_rgb(0x1d, 0x1d, 0x1f) {
        Color32::WHITE
    } else {
        default
    }
}

impl App {
    pub fn icicle_ui(&mut self, ui: &mut Ui, chart: Rect, panel: Rect, si: usize) {
        let theme = self.theme.clone();
        let depth = self.settings.rings.clamp(3, 9);
        let area = chart.shrink2(Vec2::new(12.0, 10.0));
        let modal_open = self.modal.is_some() || self.ctx_menu.is_some();
        let dragging_node = self.drag.as_ref().filter(|d| d.session == si).map(|d| d.node);

        // free space cell only at the root of a whole-disk scan
        {
            let s = &mut self.sessions[si];
            if let Target::Volume(v) = &s.target {
                if s.free_at.elapsed().as_secs_f32() > 2.0 {
                    s.free_space = if crate::scan::demo::enabled() {
                        v.available
                    } else {
                        crate::scan::platform::volume_space(std::path::Path::new(&v.mount)).map(|x| x.1).unwrap_or(v.available)
                    };
                    s.free_at = Instant::now();
                }
            }
        }

        // layout (throttled while scanning)
        {
            let s = &mut self.sessions[si];
            let t = s.tree.read().unwrap();
            let free = if s.view == View::node(t.root) && matches!(s.target, Target::Volume(_)) { s.free_space } else { 0 };
            let r = [area.left() as i32, area.top() as i32, area.width() as i32, area.height() as i32];
            let sig = (t.version ^ (free >> 20).rotate_left(40), s.view, depth, r, theme.name.to_string());
            let changed_view = s.icicle.sig.as_ref().is_none_or(|old| old.1 != sig.1 || old.3 != sig.3 || old.4 != sig.4 || old.2 != sig.2);
            let interval = if s.is_scanning() { 160 } else { 30 };
            let due = s.icicle.last_layout.is_none_or(|l| l.elapsed().as_millis() > interval);
            if s.icicle.sig.as_ref() != Some(&sig) && (changed_view || due) {
                let tiles = layout(&t, s.view, area, depth, &theme, free);
                drop(t);
                s.icicle.set_target(tiles);
                s.icicle.sig = Some(sig);
                s.icicle.last_layout = Some(Instant::now());
            }
        }

        // interaction
        let resp = ui.interact(chart, Id::new(("icicle", si)), Sense::click_and_drag());
        let pointer = ui.ctx().input(|i| i.pointer.latest_pos());
        let hit = if !modal_open && self.drag.is_none() {
            pointer.filter(|p| area.contains(*p)).and_then(|p| self.sessions[si].icicle.hit_any(p).map(|a| a.tile.clone()))
        } else {
            None
        };
        {
            let s = &mut self.sessions[si];
            s.hovered_key = hit.as_ref().map(|t| t.key).or(s.list_hover.map(|n| n as u64));
            let in_panel = pointer.is_some_and(|p| panel.contains(p));
            if let Some(t) = &hit {
                if t.depth == 0 {
                    s.panel_view = s.view;
                    s.selected = None;
                } else {
                    s.panel_view = match t.kind {
                        SegKind::Node(Kind::Dir | Kind::Hidden) if s.can_enter(t.node) => View::node(t.node),
                        SegKind::Group { parent, skip, .. } => View { node: parent, skip },
                        SegKind::Free => s.view,
                        _ => {
                            let tr_ = s.tree.read().unwrap();
                            if tr_.is_alive(t.node) { View::node(tr_.get(t.node).parent) } else { s.view }
                        }
                    };
                    s.selected = if t.kind != SegKind::Free { Some(t.node) } else { None };
                }
            } else if !in_panel && self.drag.is_none() {
                s.panel_view = s.view;
                s.selected = None;
            }
        }
        if hit.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if resp.clicked() {
            if let Some(t) = &hit {
                if t.depth == 0 {
                    if self.sessions[si].go_up() {
                        self.sfx(Sfx::BlipDown);
                    }
                } else {
                    match t.kind {
                        SegKind::Group { parent, skip, .. } => {
                            self.sessions[si].navigate(View { node: parent, skip });
                            self.sfx(Sfx::Blip);
                        }
                        SegKind::Node(Kind::Dir | Kind::Hidden) if self.sessions[si].can_enter(t.node) => {
                            self.sessions[si].navigate(View::node(t.node));
                            self.sfx(Sfx::Blip);
                        }
                        SegKind::Node(Kind::SmallFiles) => self.expand(si, t.node),
                        _ => {}
                    }
                }
            }
        }
        if resp.double_clicked() {
            if let Some(t) = &hit {
                if t.depth > 0 && matches!(t.kind, SegKind::Node(Kind::File)) && self.sessions[si].source().is_local() {
                    let path = self.sessions[si].tree.read().unwrap().path(t.node);
                    super::app::os_open(&path, false);
                }
            }
        }
        if resp.secondary_clicked() {
            if let (Some(t), Some(p)) = (&hit, pointer) {
                if t.depth > 0 && matches!(t.kind, SegKind::Node(_)) {
                    self.ctx_menu = Some(CtxMenu { session: si, node: t.node, pos: p, opened: Instant::now() });
                }
            }
        }
        if resp.drag_started() && self.drag.is_none() {
            if let Some(o) = ui.ctx().input(|i| i.pointer.press_origin()) {
                let t = self.sessions[si].icicle.hit_any(o).map(|a| (a.tile.clone(), a.color));
                if let Some((t, color)) = t {
                    if t.depth > 0 {
                        if let SegKind::Node(k) = t.kind {
                            if !matches!(k, Kind::Hidden | Kind::Mount) {
                                self.begin_drag(si, t.node, color, o);
                            }
                        }
                    }
                }
            }
        }
        if !modal_open && self.drag.is_none() && ui.ctx().input(|i| i.key_pressed(egui::Key::Delete)) {
            if let Some(t) = &hit {
                if t.depth > 0 && self.sessions[si].collect(t.node) {
                    self.sfx(Sfx::Plop);
                    self.bin_bounce = 1.0;
                }
            }
        }

        // animate + draw
        let dt = self.dt;
        let s = &mut self.sessions[si];
        let hk = s.hovered_key;
        s.icicle.step(dt, hk);
        let t = s.tree.read().unwrap();
        let root = t.root;
        let collector = s.collector.clone();
        let p = ui.painter().with_clip_rect(area.expand(2.0));
        for a in s.icicle.draw_list() {
            let r = a.rect.shrink(PAD);
            if r.width() < 1.0 || r.height() < 1.0 {
                continue;
            }
            let top_row = a.tile.depth == 0;
            let collected = !top_row
                && matches!(a.tile.kind, SegKind::Node(_))
                && a.tile.node != root
                && t.is_alive(a.tile.node)
                && collector.iter().any(|c| *c == a.tile.node || t.is_ancestor(*c, a.tile.node));
            let mut fill = if top_row { theme.surface_hi } else { a.color };
            if collected {
                let (h, _, l) = super::theme::to_hsl(fill);
                fill = super::theme::from_hsl(h, 0.08, l * 0.8);
            }
            if Some(a.tile.node) == dragging_node && !top_row && matches!(a.tile.kind, SegKind::Node(_)) {
                fill = lerp_color(fill, theme.bg_bottom, 0.5);
            }
            fill = lerp_color(fill, Color32::WHITE, 0.14 * a.hover);
            let radius = if r.height() > 16.0 { 3.0 } else { 1.5 };
            p.rect_filled(r, cr(radius), with_alpha(fill, a.alpha));
            if a.hover > 0.01 {
                p.rect_stroke(r, cr(radius), Stroke::new(1.5, with_alpha(Color32::WHITE, 0.6 * a.hover * a.alpha)), egui::StrokeKind::Inside);
            }
            if collected && r.width() > 8.0 && r.height() > 8.0 {
                let hp = p.with_clip_rect(r.intersect(area));
                let mut x = r.left() - r.height();
                while x < r.right() {
                    hp.line_segment([Pos2::new(x, r.bottom()), Pos2::new(x + r.height(), r.top())], Stroke::new(1.0, with_alpha(Color32::WHITE, 0.12 * a.alpha)));
                    x += 7.0;
                }
            }
            // label and size
            let label = if top_row {
                if t.is_alive(a.tile.node) { node_label(&t, a.tile.node) } else { String::new() }
            } else {
                match a.tile.kind {
                    SegKind::Group { count, .. } => trf("{count} smaller items", &[("count", &fmt_count(count as u64))]),
                    SegKind::Free => tr("Free space").to_string(),
                    _ if t.is_alive(a.tile.node) => node_label(&t, a.tile.node),
                    _ => String::new(),
                }
            };
            let tc = if top_row { with_alpha(theme.text, a.alpha) } else { with_alpha(contrast_text(fill, theme.text), a.alpha) };
            let lp = p.with_clip_rect(r.intersect(area));
            if r.width() > 34.0 && r.height() > 15.0 {
                let sz = fmt_size(a.tile.size);
                let sw = lp.layout_no_wrap(sz.clone(), font(10.5), tc).size().x;
                let both = r.width() > sw + 70.0;
                let room = if both { r.width() - sw - 18.0 } else { r.width() - 10.0 };
                let name = widgets::truncate(&lp, &label, &bold(11.0), room);
                lp.text(Pos2::new(r.left() + 5.0, r.center().y), Align2::LEFT_CENTER, name, bold(11.0), tc);
                if both {
                    lp.text(Pos2::new(r.right() - 5.0, r.center().y), Align2::RIGHT_CENTER, sz, font(10.5), with_alpha(tc, 0.75 * a.alpha));
                }
            }
        }
        let empty = s.icicle.anims.len() <= 1;
        let scanning = s.is_scanning();
        drop(t);
        if empty {
            let msg = if scanning { tr("Scanning…") } else { tr("Empty") };
            ui.painter().text(area.center(), Align2::CENTER_CENTER, msg, font(13.0), theme.text_faint);
        }
        if scanning {
            let p = ui.painter().clone();
            self.scan_pill(&p, chart, si);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::Source;

    #[test]
    fn icicle_rows_fill_the_area() {
        let mut t = Tree::new("/", "Demo", Source::Local);
        let a = t.add_child_sized(0, "a", Kind::Dir, 600, 3);
        let a1 = t.add_child_sized(a, "a1", Kind::File, 400, 1);
        t.add_child_sized(a, "a2", Kind::File, 200, 1);
        let b = t.add_child_sized(0, "b", Kind::File, 400, 1);
        let theme = crate::ui::theme::all().remove(0);
        let area = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
        let tiles = layout(&t, View::node(0), area, 6, &theme, 0);
        // root, two children, and a's two children
        assert_eq!(tiles.len(), 5);
        let root = tiles.iter().find(|x| x.depth == 0).unwrap();
        assert!((root.rect.width() - 800.0).abs() < 0.01);
        let bt = tiles.iter().find(|x| x.node == b).unwrap();
        let at = tiles.iter().find(|x| x.node == a).unwrap();
        assert!((at.rect.width() - 600.0).abs() < 0.5);
        assert!((bt.rect.width() - 200.0).abs() < 0.5);
        let a1t = tiles.iter().find(|x| x.node == a1).unwrap();
        assert!((a1t.rect.width() - 200.0).abs() < 0.5);
        assert!(a1t.rect.top() >= at.rect.bottom() - 0.01);
    }
}
