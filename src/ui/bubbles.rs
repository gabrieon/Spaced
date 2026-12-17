//! Bubble view: nested circles, an alternative to the sunburst and treemap.

use super::app::{App, CtxMenu, Target};
use super::sunburst::{group_key, view_children, SegKind, View, FREE_KEY};
use super::theme::{lerp_color, with_alpha, Theme};
use super::view::node_label;
use super::widgets::{self, bold, cr, font};
use crate::i18n::{tr, trf};
use crate::sound::Sfx;
use crate::tree::{fmt_count, fmt_size, Kind, Tree, NONE};
use eframe::egui::{self, Align2, Color32, Id, Pos2, Rect, Sense, Stroke, Ui, Vec2};
use std::collections::HashMap;
use std::time::Instant;

const PAD: f32 = 4.0;
const MIN_RADIUS: f32 = 6.0;
const MAX_BUBBLES: usize = 4000;

#[derive(Clone, Debug)]
pub struct Bubble {
    pub key: u64,
    pub node: u32,
    pub kind: SegKind,
    pub center: Pos2,
    pub radius: f32,
    pub depth: u8,
    pub color: Color32,
    pub size: u64,
    pub nested: bool,
}

fn bubble_color(theme: &Theme, kind: Kind, index: usize, depth: u8) -> Color32 {
    match kind {
        Kind::Dir => theme.sibling_color(index, depth as usize, false),
        Kind::File => theme.sibling_color(index, depth as usize, true),
        Kind::SmallFiles => theme.aggregate_color(),
        Kind::Hidden => lerp_color(theme.neutral, theme.bg_bottom, 0.35),
        Kind::Mount | Kind::Link => theme.text_faint,
    }
}

/// Pack child circles inside `parent` (center, radius). Returns centers.
fn pack_children(center: Pos2, parent_r: f32, radii: &[f32]) -> Vec<Pos2> {
    let mut placed: Vec<(Pos2, f32)> = Vec::new();
    let mut out = Vec::with_capacity(radii.len());
    for &r in radii {
        if r < 1.0 {
            out.push(center);
            continue;
        }
        if placed.is_empty() {
            placed.push((center, r));
            out.push(center);
            continue;
        }
        let mut found = false;
        let mut pos = center;
        'outer: for step in 0..300 {
            let dist = step as f32 * 1.5;
            for ai in 0..72 {
                let ang = ai as f32 * 5.0 * std::f32::consts::PI / 180.0;
                let cand = center + Vec2::angled(ang) * dist;
                if cand.distance(center) + r > parent_r - PAD {
                    continue;
                }
                let ok = placed.iter().all(|(p, pr)| cand.distance(*p) >= r + *pr + 2.0);
                if ok {
                    pos = cand;
                    found = true;
                    break 'outer;
                }
            }
            if found {
                break;
            }
        }
        placed.push((pos, r));
        out.push(pos);
    }
    out
}

fn layout_into(tree: &Tree, view: View, area: Rect, max_depth: usize, theme: &Theme, free: u64, out: &mut Vec<Bubble>, depth: u8) {
    if !tree.is_alive(view.node) {
        return;
    }
    let (kids, total) = view_children(tree, view);
    let center = area.center();
    let radius = (area.width().min(area.height()) / 2.0 - PAD).max(MIN_RADIUS);
    let root_kind = if view.skip > 0 {
        SegKind::Group { parent: view.node, skip: view.skip, count: kids.len() }
    } else {
        SegKind::Node(tree.get(view.node).kind)
    };
    out.push(Bubble {
        key: view.key(),
        node: view.node,
        kind: root_kind,
        center,
        radius,
        depth,
        color: theme.surface,
        size: total + free,
        nested: true,
    });
    if total == 0 && free == 0 {
        return;
    }
    let grand = (total + free).max(1) as f32;
    // build list of (child node or free)
    let mut items: Vec<(u32, u64, bool)> = kids.iter().map(|&c| (c, tree.get(c).size, false)).collect();
    if free > 0 {
        items.push((view.node, free, true));
    }
    // sort by size desc
    items.sort_by(|a, b| b.1.cmp(&a.1));
    let radii: Vec<f32> = items
        .iter()
        .map(|(_, sz, _)| (*sz as f32 / grand).sqrt() * (radius - PAD * 2.0).max(MIN_RADIUS))
        .collect();
    let centers = pack_children(center, radius, &radii);
    for (i, ((node, sz, is_free), r)) in items.iter().zip(radii.iter()).enumerate() {
        let c = centers[i];
        let (key, kind, color, nested) = if *is_free {
            (FREE_KEY, SegKind::Free, lerp_color(theme.bg_top, theme.text_faint, 0.32), false)
        } else {
            let n = tree.get(*node);
            let nest = tree.can_enter(*node) && (depth as usize) < max_depth && *r >= 18.0 && n.first_child != NONE;
            let col = bubble_color(theme, n.kind, i, depth + 1);
            (*node as u64, SegKind::Node(n.kind), col, nest)
        };
        out.push(Bubble {
            key,
            node: *node,
            kind,
            center: c,
            radius: *r,
            depth: depth + 1,
            color,
            size: *sz,
            nested,
        });
        // Keep the view to one level of bubbles for a stable layout.
        let _ = (nested, max_depth);
    }
    let _ = out.len() <= MAX_BUBBLES;
}

pub fn layout(tree: &Tree, view: View, area: Rect, max_depth: usize, theme: &Theme, free: u64) -> Vec<Bubble> {
    let mut out = Vec::with_capacity(256);
    layout_into(tree, view, area, max_depth, theme, free, &mut out, 0);
    out
}

// ---------------------------------------------------------------------------
// Animation

#[derive(Clone, Debug)]
pub struct BubbleAnim {
    pub bubble: Bubble,
    pub center: Pos2,
    pub radius: f32,
    pub alpha: f32,
    pub hover: f32,
    alive: bool,
}

#[derive(Default)]
pub struct BubbleState {
    pub anims: HashMap<u64, BubbleAnim>,
    order: Vec<u64>,
    pub sig: Option<(u64, View, usize, [i32; 4], String)>,
    pub last_layout: Option<Instant>,
    pub settled: bool,
}

fn lerp_f(a: f32, b: f32, k: f32) -> f32 {
    a + (b - a) * k
}

impl BubbleState {
    pub(super) fn set_target(&mut self, bubbles: Vec<Bubble>) {
        for a in self.anims.values_mut() {
            a.alive = false;
        }
        self.order.clear();
        for b in bubbles {
            self.order.push(b.key);
            match self.anims.get_mut(&b.key) {
                Some(a) => {
                    a.alive = true;
                    a.bubble = b;
                }
                None => {
                    self.anims.insert(
                        b.key,
                        BubbleAnim {
                            center: b.center,
                            radius: b.radius * 0.6,
                            alpha: 0.0,
                            hover: 0.0,
                            alive: true,
                            bubble: b,
                        },
                    );
                }
            }
        }
        self.settled = false;
    }

    pub(super) fn step(&mut self, dt: f32, hovered: Option<u64>) {
        let k = 1.0 - (-dt * 12.0).exp();
        let kh = 1.0 - (-dt * 18.0).exp();
        let mut moving = false;
        self.anims.retain(|_, a| a.alive || a.alpha > 0.01);
        for a in self.anims.values_mut() {
            let ht = if Some(a.bubble.key) == hovered { 1.0 } else { 0.0 };
            a.hover += (ht - a.hover) * kh;
            if a.alive {
                a.center = a.center + (a.bubble.center - a.center) * k;
                a.radius = lerp_f(a.radius, a.bubble.radius, k);
                a.alpha += (1.0 - a.alpha) * k;
                if (a.center - a.bubble.center).length() > 0.3 || (a.radius - a.bubble.radius).abs() > 0.3 || a.alpha < 0.99 {
                    moving = true;
                }
            } else {
                a.alpha = (a.alpha - a.alpha * k * 1.5 - dt).max(0.0);
                moving = true;
            }
            if (a.hover - ht).abs() > 0.01 {
                moving = true;
            }
        }
        self.settled = !moving;
    }

    pub fn center_of(&self, key: u64) -> Option<Pos2> {
        self.anims.get(&key).filter(|a| a.alive).map(|a| a.center)
    }

    pub fn color_of(&self, key: u64) -> Option<Color32> {
        self.anims.get(&key).filter(|a| a.alive).map(|a| a.
bubble.color)
    }

    pub(super) fn draw_list(&self) -> Vec<&BubbleAnim> {
        let mut v: Vec<&BubbleAnim> = self.anims.values().filter(|a| !a.alive && a.alpha > 0.01).collect();
        v.extend(self.order.iter().filter_map(|k| self.anims.get(k)));
        v
    }

    pub(super) fn hit(&self, p: Pos2) -> Option<&BubbleAnim> {
        self.order.iter().rev().filter_map(|k| self.anims.get(k)).find(|a| a.alpha > 0.5 && p.distance(a.center) <= a.radius)
    }
}

impl App {
    pub fn bubbles_ui(&mut self, ui: &mut Ui, chart: Rect, panel: Rect, si: usize) {
        let theme = self.theme.clone();
        let depth = self.settings.rings.clamp(3, 9);
        let area = chart.shrink2(Vec2::new(12.0, 10.0));
        let modal_open = self.modal.is_some() || self.ctx_menu.is_some();
        let dragging_node = self.drag.as_ref().filter(|d| d.session == si).map(|d| d.node);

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

        {
            let s = &mut self.sessions[si];
            let t = s.tree.read().unwrap();
            let free = if s.view == View::node(t.root) && matches!(s.target, Target::Volume(_)) { s.free_space } else { 0 };
            let r = [area.left() as i32, area.top() as i32, area.width() as i32, area.height() as i32];
            let sig = (t.version ^ (free >> 20).rotate_left(40), s.view, depth, r, theme.name.to_string());
            let changed_view = s.bubbles.sig.as_ref().is_none_or(|old| old.1 != sig.1 || old.3 != sig.3 || old.4 != sig.4 || old.2 != sig.2);
            let interval = if s.is_scanning() { 160 } else { 30 };
            let due = s.bubbles.last_layout.is_none_or(|l| l.elapsed().as_millis() > interval);
            if s.bubbles.sig.as_ref() != Some(&sig) && (changed_view || due) {
                let bubbles = layout(&t, s.view, area, depth, &theme, free);
                drop(t);
                s.bubbles.set_target(bubbles);
                s.bubbles.sig = Some(sig);
                s.bubbles.last_layout = Some(Instant::now());
            }
        }

        let resp = ui.interact(chart, Id::new(("bubbles", si)), Sense::click_and_drag());
        let pointer = ui.ctx().input(|i| i.pointer.latest_pos());
        let hit = if !modal_open && self.drag.is_none() {
            pointer.filter(|p| area.contains(*p)).and_then(|p| self.sessions[si].bubbles.hit(p).map(|a| a.bubble.clone()))
        } else {
            None
        };
        {
            let s = &mut self.sessions[si];
            s.hovered_key = hit.as_ref().map(|b| b.key).or(s.list_hover.map(|n| n as u64));
            let in_panel = pointer.is_some_and(|p| panel.contains(p));
            if let Some(b) = &hit {
                s.panel_view = match b.kind {
                    SegKind::Node(Kind::Dir | Kind::Hidden) if s.can_enter(b.node) => View::node(b.node),
                    SegKind::Group { parent, skip, .. } => View { node: parent, skip },
                    SegKind::Free => s.view,
                    _ => {
                        let tr_ = s.tree.read().unwrap();
                        if tr_.is_alive(b.node) { View::node(tr_.get(b.node).parent) } else { s.view }
                    }
                };
                s.selected = if b.kind != SegKind::Free { Some(b.node) } else { None };
            } else if !in_panel && self.drag.is_none() {
                s.panel_view = s.view;
                s.selected = None;
            }
        }
        if hit.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if resp.clicked() {
            if let Some(b) = hit.clone() {
                match b.kind {
                    SegKind::Group { parent, skip, .. } => {
                        self.sessions[si].navigate(View { node: parent, skip });
                        self.sfx(Sfx::Blip);
                    }
                    SegKind::Node(Kind::Dir | Kind::Hidden) if self.sessions[si].can_enter(b.node) => {
                        self.sessions[si].navigate(View::node(b.node));
                        self.sfx(Sfx::Blip);
                    }
                    SegKind::Node(Kind::SmallFiles) => self.expand(si, b.node),
                    _ => {}
                }
            } else if pointer.is_some_and(|p| area.contains(p)) && self.sessions[si].go_up() {
                self.sfx(Sfx::BlipDown);
            }
        }
        if resp.double_clicked() {
            if let Some(b) = &hit {
                if matches!(b.kind, SegKind::Node(Kind::File)) && self.sessions[si].source().is_local() {
                    let path = self.sessions[si].tree.read().unwrap().path(b.node);
                    super::app::os_open(&path, false);
                }
            }
        }
        if resp.secondary_clicked() {
            if let (Some(b), Some(p)) = (&hit, pointer) {
                if matches!(b.kind, SegKind::Node(_)) {
                    self.ctx_menu = Some(CtxMenu { session: si, node: b.node, pos: p, opened: Instant::now() });
                }
            }
        }
        if resp.drag_started() && self.drag.is_none() {
            if let Some(o) = ui.ctx().input(|i| i.pointer.press_origin()) {
                let t = self.sessions[si].bubbles.hit(o).map(|a| (a.bubble.clone(), a.bubble.color));
                if let Some((b, color)) = t {
                    if let SegKind::Node(k) = b.kind {
                        if !matches!(k, Kind::Hidden | Kind::Mount) {
                            self.begin_drag(si, b.node, color, o);
                        }
                    }
                }
            }
        }
        if !modal_open && self.drag.is_none() && ui.ctx().input(|i| i.key_pressed(egui::Key::Delete)) {
            if let Some(b) = &hit {
                if self.sessions[si].collect(b.node) {
                    self.sfx(Sfx::Plop);
                    self.bin_bounce = 1.0;
                }
            }
        }

        let dt = self.dt;
        let s = &mut self.sessions[si];
        let hk = s.hovered_key;
        s.bubbles.step(dt, hk);
        let t = s.tree.read().unwrap();
        let root = t.root;
        let collector = s.collector.clone();
        let p = ui.painter().with_clip_rect(area.expand(2.0));
        for a in s.bubbles.draw_list() {
            if a.bubble.depth == 0 {
                continue;
            }
            let mut fill = a.bubble.color;
            let collected = matches!(a.bubble.kind, SegKind::Node(_))
                && a.bubble.node != root
                && t.is_alive(a.bubble.node)
                && collector.iter().any(|c| *c == a.bubble.node || t.is_ancestor(*c, a.bubble.node));
            if collected {
                let (h, _, l) = super::theme::to_hsl(fill);
                fill = super::theme::from_hsl(h, 0.08, l * 0.8);
            }
            if Some(a.bubble.node) == dragging_node && matches!(a.bubble.kind, SegKind::Node(_)) {
                fill = lerp_color(fill, theme.bg_bottom, 0.5);
            }
            fill = lerp_color(fill, Color32::WHITE, 0.14 * a.hover);
            p.circle_filled(a.center, a.radius.max(1.0), with_alpha(fill, a.alpha));
            if a.hover > 0.01 {
                p.circle_stroke(a.center, a.radius.max(1.0), Stroke::new(1.5, with_alpha(Color32::WHITE, 0.6 * a.hover * a.alpha)));
            }
            let label = match a.bubble.kind {
                SegKind::Group { count, .. } => trf("{count} smaller items", &[("count", &fmt_count(count as u64))]),
                SegKind::Free => tr("Free space").to_string(),
                _ if t.is_alive(a.bubble.node) => node_label(&t, a.bubble.node),
                _ => String::new(),
            };
            if a.radius > 18.0 {
                let tc = with_alpha(if theme.dark { theme.text } else { Color32::from_rgb(0x1d,0x1d,0x1f) }, a.alpha);
                let name = widgets::truncate(&p, &label, &bold(11.0), a.radius * 1.6);
                p.text(a.center, Align2::CENTER_CENTER, name, bold(11.0), tc);
            }
        }
        let empty = s.bubbles.anims.len() <= 1;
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
