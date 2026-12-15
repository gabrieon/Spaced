use eframe::egui::Color32;

#[derive(Clone, Debug)]
pub struct Theme {
    pub name: &'static str,
    pub dark: bool,
    /// Window background (top / bottom of a vertical gradient).
    pub bg_top: Color32,
    pub bg_bottom: Color32,
    /// Cards, list hover, inputs.
    pub surface: Color32,
    pub surface_hi: Color32,
    pub stroke: Color32,
    pub text: Color32,
    pub text_dim: Color32,
    pub text_faint: Color32,
    pub accent: Color32,
    pub accent2: Color32,
    pub danger: Color32,
    pub ok: Color32,
    pub warn: Color32,
    /// Cyclic gradient used to colour the sunburst by angle.
    pub wheel: &'static [[u8; 3]],
    /// Colour of aggregates ("small files", hidden space).
    pub neutral: Color32,
    /// How much deeper rings get lighter (can be negative on light themes).
    pub depth_light: f32,
    // Material 3 colour tokens, derived from the fields above (see `m3`).
    pub m3_primary: Color32,
    pub m3_on_primary: Color32,
    pub m3_primary_container: Color32,
    pub m3_on_primary_container: Color32,
    pub m3_secondary_container: Color32,
    pub m3_on_secondary_container: Color32,
    pub m3_tertiary_container: Color32,
    pub m3_on_tertiary_container: Color32,
    pub m3_surface_container_lowest: Color32,
    pub m3_surface_container_low: Color32,
    pub m3_surface_container: Color32,
    pub m3_surface_container_high: Color32,
    pub m3_surface_container_highest: Color32,
    pub m3_outline: Color32,
    pub m3_outline_variant: Color32,
    pub m3_error_container: Color32,
    pub m3_on_error_container: Color32,
}

const fn c(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

pub fn all() -> Vec<Theme> {
    let default = Theme {
            // Default light theme.
            name: "Default",
            dark: false,
            bg_top: c(0xdb, 0xdb, 0xde),
            bg_bottom: c(0xe5, 0xe5, 0xe8),
            surface: c(0xff, 0xff, 0xff),
            surface_hi: c(0xf5, 0xf5, 0xf7),
            stroke: c(0xd2, 0xd2, 0xd7),
            text: c(0x1d, 0x1d, 0x1f),
            text_dim: c(0x6e, 0x6e, 0x73),
            text_faint: c(0x9a, 0x9a, 0xa1),
            accent: c(0x00, 0x71, 0xe3),
            accent2: c(0x00, 0x7a, 0xff),
            danger: c(0xff, 0x3b, 0x30),
            ok: c(0x28, 0xa7, 0x45),
            warn: c(0xff, 0x95, 0x00),
            wheel: &[
                [0x00, 0x7a, 0xff], [0x32, 0xad, 0xe6], [0x00, 0xc7, 0xbe], [0x34, 0xc7, 0x59], [0xff, 0xcc, 0x00],
                [0xff, 0x95, 0x00], [0xff, 0x3b, 0x30], [0xff, 0x2d, 0x55], [0x64, 0xd2, 0xff],
            ],
            neutral: c(0xc7, 0xc7, 0xcc),
            depth_light: -0.02,
            m3_primary: c(0, 0, 0),
            m3_on_primary: c(0, 0, 0),
            m3_primary_container: c(0, 0, 0),
            m3_on_primary_container: c(0, 0, 0),
            m3_secondary_container: c(0, 0, 0),
            m3_on_secondary_container: c(0, 0, 0),
            m3_tertiary_container: c(0, 0, 0),
            m3_on_tertiary_container: c(0, 0, 0),
            m3_surface_container_lowest: c(0, 0, 0),
            m3_surface_container_low: c(0, 0, 0),
            m3_surface_container: c(0, 0, 0),
            m3_surface_container_high: c(0, 0, 0),
            m3_surface_container_highest: c(0, 0, 0),
            m3_outline: c(0, 0, 0),
            m3_outline_variant: c(0, 0, 0),
            m3_error_container: c(0, 0, 0),
            m3_on_error_container: c(0, 0, 0),
        };
    let mut dark = default.clone();
    dark.name = "Dark";
    dark.dark = true;
    dark.bg_top = c(0x20, 0x21, 0x24);
    dark.bg_bottom = c(0x16, 0x17, 0x19);
    dark.surface = c(0x2b, 0x2c, 0x30);
    dark.surface_hi = c(0x36, 0x37, 0x3c);
    dark.stroke = c(0x48, 0x49, 0x4f);
    dark.text = c(0xf1, 0xf1, 0xf3);
    dark.text_dim = c(0xb0, 0xb1, 0xb7);
    dark.text_faint = c(0x7f, 0x81, 0x89);
    dark.accent = c(0x78, 0xb0, 0xff);
    dark.accent2 = c(0x9a, 0xc7, 0xff);
    dark.neutral = c(0x50, 0x51, 0x57);
    dark.depth_light = 0.03;
    let mut themes = vec![default, dark];
    for t in &mut themes { m3(t); }
    themes
}

/// Derives the Material 3 tokens from a theme's own colours, so every named
/// theme (and any theme added later) gets the same M3 roles: filled buttons
/// use `primary`, tonal buttons use `secondary_container`, selected cards
/// use `primary_container`, and layered surfaces step up through the
/// `surface_container` tones.
fn m3(t: &mut Theme) {
    let lum = |x: Color32| (0.2126 * x.r() as f32 + 0.7152 * x.g() as f32 + 0.0722 * x.b() as f32) / 255.0;
    let on = |bg: Color32| if lum(bg) > 0.55 { c(0x21, 0x16, 0x33) } else { Color32::WHITE };
    t.m3_primary = if t.dark { lighten(t.accent, 0.06) } else { lighten(t.accent, -0.10) };
    t.m3_on_primary = on(t.m3_primary);
    t.m3_primary_container = lighten(lerp_color(t.surface, t.accent, 0.45), if t.dark { -0.04 } else { 0.10 });
    t.m3_on_primary_container = if t.dark { t.text } else { c(0x2b, 0x1a, 0x0e) };
    t.m3_secondary_container = lighten(lerp_color(t.surface_hi, t.accent2, 0.30), if t.dark { -0.02 } else { 0.06 });
    t.m3_on_secondary_container = if t.dark { t.text } else { c(0x33, 0x22, 0x14) };
    t.m3_tertiary_container = lighten(lerp_color(t.surface, t.accent2, 0.38), if t.dark { -0.03 } else { 0.08 });
    t.m3_on_tertiary_container = t.m3_on_secondary_container;
    t.m3_surface_container_lowest = if t.dark { lighten(t.bg_bottom, -0.015) } else { t.surface };
    t.m3_surface_container_low = lerp_color(t.bg_bottom, t.surface, 0.45);
    t.m3_surface_container = t.surface;
    t.m3_surface_container_high = t.surface_hi;
    t.m3_surface_container_highest = lighten(t.surface_hi, if t.dark { 0.05 } else { -0.035 });
    t.m3_outline = if t.dark { lighten(t.stroke, 0.10) } else { lighten(t.stroke, -0.12) };
    t.m3_outline_variant = lerp_color(t.stroke, t.bg_bottom, 0.45);
    t.m3_error_container = lighten(lerp_color(t.surface, t.danger, 0.38), if t.dark { -0.03 } else { 0.10 });
    t.m3_on_error_container = if t.dark { t.text } else { c(0x3d, 0x0a, 0x12) };
}


pub fn by_name(name: &str) -> Theme {
    let v = all();
    // Migrate existing installs from the former default and removed themes.
    let name = if name == "Snow" || !["Default", "Dark"].contains(&name) { "Default" } else { name };
    v.iter().find(|t| t.name == name).cloned().unwrap_or_else(|| v[0].clone())
}

// ---------------------------------------------------------------------------
// colour helpers (HSL in linear-ish sRGB space, good enough for UI work)

pub fn to_hsl(c: Color32) -> (f32, f32, f32) {
    let r = c.r() as f32 / 255.0;
    let g = c.g() as f32 / 255.0;
    let b = c.b() as f32 / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    if (max - min).abs() < 1e-6 {
        return (0.0, 0.0, l);
    }
    let d = max - min;
    let s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
    let h = if max == r {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h / 6.0, s, l)
}

pub fn from_hsl(h: f32, s: f32, l: f32) -> Color32 {
    let hue = |p: f32, q: f32, mut t: f32| {
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    let (s, l) = (s.clamp(0.0, 1.0), l.clamp(0.0, 1.0));
    if s == 0.0 {
        let v = (l * 255.0) as u8;
        return Color32::from_rgb(v, v, v);
    }
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let r = hue(p, q, h + 1.0 / 3.0);
    let g = hue(p, q, h);
    let b = hue(p, q, h - 1.0 / 3.0);
    Color32::from_rgb((r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8)
}

pub fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_premultiplied(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()), l(a.a(), b.a()))
}

pub fn with_alpha(c: Color32, a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (a.clamp(0.0, 1.0) * c.a() as f32) as u8)
}

pub fn lighten(c: Color32, amount: f32) -> Color32 {
    let (h, s, l) = to_hsl(c);
    from_hsl(h, s, l + amount)
}

impl Theme {
    /// Colour of the wheel gradient at `t` in [0,1) (cyclic).
    pub fn wheel_at(&self, t: f32) -> Color32 {
        let n = self.wheel.len();
        let x = t.rem_euclid(1.0) * n as f32;
        let i = x.floor() as usize % n;
        let j = (i + 1) % n;
        let f = x.fract();
        let a = self.wheel[i];
        let b = self.wheel[j];
        lerp_color(c(a[0], a[1], a[2]), c(b[0], b[1], b[2]), f)
    }

    /// Aggregates ("smaller items", "smaller files"): a shade just darker than the background.
    pub fn aggregate_color(&self) -> Color32 {
        let bg = lerp_color(self.bg_top, self.bg_bottom, 0.5);
        lerp_color(bg, Color32::BLACK, if self.dark { 0.14 } else { 0.07 })
    }

    /// Final colour of a segment given its angular midpoint and depth.
    pub fn segment_color(&self, mid: f32, depth: usize, is_file: bool) -> Color32 {
        let base = self.wheel_at(mid);
        let (h, s, l) = to_hsl(base);
        let d = depth.saturating_sub(1) as f32;
        let mut l2 = l + d * self.depth_light;
        let mut s2 = s * (1.0 - d * 0.025);
        if is_file {
            l2 += 0.04 * self.depth_light.signum();
            s2 *= 0.85;
        }
        from_hsl(h, s2, l2.clamp(0.12, 0.88))
    }
}
