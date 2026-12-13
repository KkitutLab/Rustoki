//! Low-level anti-aliased `tiny-skia` canvas + embedded SUITE (`tnum` + `ss17`) text rasterizer
//! with transparent outer corners and minimal `kkitut.github.io` rounded-panel styling.

use ab_glyph::{Font, FontRef, PxScale, ScaleFont};
use image::codecs::png::PngEncoder;
use image::{ColorType, ImageEncoder};
use once_cell::sync::Lazy;
use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Rect, Stroke,
    StrokeDash, Transform,
};

static FONT_SEMIBOLD_BYTES: &[u8] = include_bytes!("../../../assets/fonts/SUITE-SemiBold.ttf");
static FONT_BOLD_BYTES: &[u8] = include_bytes!("../../../assets/fonts/SUITE-Bold.ttf");

static FONT_SEMIBOLD: Lazy<FontRef<'static>> =
    Lazy::new(|| FontRef::try_from_slice(FONT_SEMIBOLD_BYTES).expect("SUITE-SemiBold.ttf"));
static FONT_BOLD: Lazy<FontRef<'static>> =
    Lazy::new(|| FontRef::try_from_slice(FONT_BOLD_BYTES).expect("SUITE-Bold.ttf"));

/// `kkitut.github.io` + Rustoki minimal plot palette
pub const BG_PANEL: [u8; 4] = [0x26, 0x22, 0x25, 0xff]; // deep warm kkitut charcoal
pub const BG_STAGE: [u8; 4] = [0x1e, 0x1a, 0x1d, 0xff]; // inner plot stage
pub const BG_CHIP: [u8; 4] = [0x2c, 0x27, 0x2a, 0xf2];
pub const ACCENT_CORAL: [u8; 4] = [0xff, 0xaa, 0xaa, 0xff]; // #FFAAAA Rustoki signature
pub const BORDER_PANEL: [u8; 4] = [0xff, 0xff, 0xff, 0x6e]; // crisp rounded frame border
pub const BORDER_STAGE: [u8; 4] = [0xff, 0xff, 0xff, 0x55];
pub const GRID_MAJOR: [u8; 4] = [0xff, 0xff, 0xff, 0x26];
pub const GRID_MINOR: [u8; 4] = [0xff, 0xff, 0xff, 0x0f];
pub const AXIS_LINE: [u8; 4] = [0xff, 0xff, 0xff, 0xa8];
pub const TEXT_WHITE: [u8; 4] = [0xff, 0xff, 0xff, 0xff];
pub const TEXT_BRIGHT: [u8; 4] = [0xff, 0xff, 0xff, 0xe8]; // ~91% opacity
pub const TEXT_LABEL: [u8; 4] = [0xff, 0xff, 0xff, 0xd9]; // ~85% opacity

pub const PANEL_RADIUS: f32 = 16.0;

pub const CURVE_PALETTE: &[[u8; 4]] = &[
    [0xff, 0xaa, 0xaa, 0xff], // #FFAAAA Rustoki coral
    [0x9f, 0xd5, 0xff, 0xff], // #9FD5FF ice sky
    [0xb4, 0xf0, 0xc4, 0xff], // #B4F0C4 soft mint
    [0xff, 0xe0, 0x99, 0xff], // #FFE099 warm amber
    [0xd7, 0xb8, 0xff, 0xff], // #D7B8FF soft lavender
];

#[derive(Clone, Copy)]
pub enum Weight {
    SemiBold,
    Bold,
}

#[derive(Clone, Copy)]
pub enum Align {
    Left,
    Center,
    Right,
}

pub struct Canvas {
    pub pixmap: Pixmap,
    pub width: u32,
    pub height: u32,
}

impl Canvas {
    /// Creates a transparent canvas and draws ONLY the single rounded plot panel
    /// (preserving transparent pixels outside the 4 rounded corners).
    pub fn new_rounded_panel(width: u32, height: u32) -> Option<Self> {
        let mut pixmap = Pixmap::new(width, height)?;
        pixmap.fill(Color::TRANSPARENT);
        let mut canvas = Self {
            pixmap,
            width,
            height,
        };
        canvas.fill_rounded_rect(
            1.0,
            1.0,
            width as f32 - 2.0,
            height as f32 - 2.0,
            PANEL_RADIUS,
            BG_PANEL,
        );
        Some(canvas)
    }

    /// Strokes the crisp outer rounded border after all plot elements are drawn.
    pub fn stroke_panel_border(&mut self) {
        self.stroke_rounded_rect(
            1.0,
            1.0,
            self.width as f32 - 2.0,
            self.height as f32 - 2.0,
            PANEL_RADIUS,
            1.5,
            BORDER_PANEL,
        );
    }

    pub fn fill_rect(&mut self, x: f32, y: f32, w: f32, h: f32, rgba: [u8; 4]) {
        let Some(rect) = Rect::from_xywh(x, y, w, h) else {
            return;
        };
        let mut paint = Paint::default();
        paint.set_color(rgba_to_color(rgba));
        paint.anti_alias = true;
        self.pixmap
            .fill_rect(rect, &paint, Transform::identity(), None);
    }

    pub fn fill_rounded_rect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, rgba: [u8; 4]) {
        if let Some(path) = rounded_rect_path(x, y, w, h, r) {
            let mut paint = Paint::default();
            paint.set_color(rgba_to_color(rgba));
            paint.anti_alias = true;
            self.pixmap
                .fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn stroke_rounded_rect(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
        width: f32,
        rgba: [u8; 4],
    ) {
        if let Some(path) = rounded_rect_path(x, y, w, h, r) {
            let mut paint = Paint::default();
            paint.set_color(rgba_to_color(rgba));
            paint.anti_alias = true;
            let stroke = Stroke {
                width,
                ..Stroke::default()
            };
            self.pixmap
                .stroke_path(&path, &paint, &stroke, Transform::identity(), None);
        }
    }

    pub fn stroke_line(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, width: f32, rgba: [u8; 4]) {
        let mut pb = PathBuilder::new();
        pb.move_to(x1, y1);
        pb.line_to(x2, y2);
        let Some(path) = pb.finish() else { return };
        let mut paint = Paint::default();
        paint.set_color(rgba_to_color(rgba));
        paint.anti_alias = true;
        let stroke = Stroke {
            width,
            line_cap: LineCap::Round,
            ..Stroke::default()
        };
        self.pixmap
            .stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn stroke_dashed_line(
        &mut self,
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        width: f32,
        dash: f32,
        gap: f32,
        rgba: [u8; 4],
    ) {
        let mut pb = PathBuilder::new();
        pb.move_to(x1, y1);
        pb.line_to(x2, y2);
        let Some(path) = pb.finish() else { return };
        let mut paint = Paint::default();
        paint.set_color(rgba_to_color(rgba));
        paint.anti_alias = true;
        let stroke = Stroke {
            width,
            dash: StrokeDash::new(vec![dash, gap], 0.0),
            ..Stroke::default()
        };
        self.pixmap
            .stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    }

    pub fn stroke_polyline(&mut self, pts: &[(f32, f32)], width: f32, rgba: [u8; 4]) {
        if pts.len() < 2 {
            return;
        }
        let mut pb = PathBuilder::new();
        pb.move_to(pts[0].0, pts[0].1);
        for &(x, y) in &pts[1..] {
            pb.line_to(x, y);
        }
        let Some(path) = pb.finish() else { return };
        let mut paint = Paint::default();
        paint.set_color(rgba_to_color(rgba));
        paint.anti_alias = true;
        let stroke = Stroke {
            width,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        self.pixmap
            .stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    }

    pub fn fill_polygon(&mut self, pts: &[(f32, f32)], rgba: [u8; 4]) {
        if pts.len() < 3 {
            return;
        }
        let mut pb = PathBuilder::new();
        pb.move_to(pts[0].0, pts[0].1);
        for &(x, y) in &pts[1..] {
            pb.line_to(x, y);
        }
        pb.close();
        let Some(path) = pb.finish() else { return };
        let mut paint = Paint::default();
        paint.set_color(rgba_to_color(rgba));
        paint.anti_alias = true;
        self.pixmap
            .fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
    }

    pub fn stroke_polygon(&mut self, pts: &[(f32, f32)], width: f32, rgba: [u8; 4]) {
        if pts.len() < 3 {
            return;
        }
        let mut pb = PathBuilder::new();
        pb.move_to(pts[0].0, pts[0].1);
        for &(x, y) in &pts[1..] {
            pb.line_to(x, y);
        }
        pb.close();
        let Some(path) = pb.finish() else { return };
        let mut paint = Paint::default();
        paint.set_color(rgba_to_color(rgba));
        paint.anti_alias = true;
        let stroke = Stroke {
            width,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        self.pixmap
            .stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    }

    pub fn fill_circle(&mut self, cx: f32, cy: f32, r: f32, rgba: [u8; 4]) {
        let Some(path) = PathBuilder::from_circle(cx, cy, r) else {
            return;
        };
        let mut paint = Paint::default();
        paint.set_color(rgba_to_color(rgba));
        paint.anti_alias = true;
        self.pixmap
            .fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
    }

    pub fn stroke_circle(&mut self, cx: f32, cy: f32, r: f32, width: f32, rgba: [u8; 4]) {
        let Some(path) = PathBuilder::from_circle(cx, cy, r) else {
            return;
        };
        let mut paint = Paint::default();
        paint.set_color(rgba_to_color(rgba));
        paint.anti_alias = true;
        let stroke = Stroke {
            width,
            ..Stroke::default()
        };
        self.pixmap
            .stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    }

    pub fn measure_text(&self, text: &str, size: f32, weight: Weight, tracking: f32) -> f32 {
        let clean = sanitize_for_suite(text);
        let font = font_for(weight);
        let scaled = font.as_scaled(PxScale::from(size));
        let mut width = 0.0f32;
        let mut prev = None;
        for ch in clean.chars() {
            let gid = font.glyph_id(ch);
            if let Some(p) = prev {
                width += scaled.kern(p, gid) + tracking;
            }
            width += scaled.h_advance(gid);
            prev = Some(gid);
        }
        width
    }

    /// Draws SUITE text at `(x, baseline_y)` with optional horizontal alignment & letter-spacing.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_text(
        &mut self,
        text: &str,
        x: f32,
        baseline_y: f32,
        size: f32,
        weight: Weight,
        rgba: [u8; 4],
        align: Align,
        tracking: f32,
    ) {
        let clean = sanitize_for_suite(text);
        let font = font_for(weight);
        let scaled = font.as_scaled(PxScale::from(size));

        let total_w = match align {
            Align::Left => 0.0,
            Align::Center | Align::Right => self.measure_text(&clean, size, weight, tracking),
        };
        let mut cursor_x = match align {
            Align::Left => x,
            Align::Center => x - total_w * 0.5,
            Align::Right => x - total_w,
        };

        let w = self.width as i32;
        let h = self.height as i32;
        let data = self.pixmap.data_mut();
        let src_r = rgba[0] as f32 / 255.0;
        let src_g = rgba[1] as f32 / 255.0;
        let src_b = rgba[2] as f32 / 255.0;
        let src_a = rgba[3] as f32 / 255.0;

        let mut prev = None;
        for ch in clean.chars() {
            let gid = font.glyph_id(ch);
            if let Some(p) = prev {
                cursor_x += scaled.kern(p, gid) + tracking;
            }
            let glyph = gid.with_scale_and_position(
                PxScale::from(size),
                ab_glyph::point(cursor_x, baseline_y),
            );
            if let Some(outlined) = font.outline_glyph(glyph) {
                let bounds = outlined.px_bounds();
                let x0 = bounds.min.x.floor() as i32;
                let y0 = bounds.min.y.floor() as i32;
                outlined.draw(|gx, gy, cov| {
                    let px = x0 + gx as i32;
                    let py = y0 + gy as i32;
                    if px < 0 || py < 0 || px >= w || py >= h {
                        return;
                    }
                    let a = (cov * src_a).clamp(0.0, 1.0);
                    if a <= 0.001 {
                        return;
                    }
                    let idx = ((py * w + px) * 4) as usize;
                    let inv = 1.0 - a;
                    let dst_r = data[idx] as f32 / 255.0;
                    let dst_g = data[idx + 1] as f32 / 255.0;
                    let dst_b = data[idx + 2] as f32 / 255.0;
                    let dst_a = data[idx + 3] as f32 / 255.0;

                    let out_r = (src_r * a + dst_r * inv).clamp(0.0, 1.0);
                    let out_g = (src_g * a + dst_g * inv).clamp(0.0, 1.0);
                    let out_b = (src_b * a + dst_b * inv).clamp(0.0, 1.0);
                    let out_a = (a + dst_a * inv).clamp(0.0, 1.0);

                    data[idx] = (out_r * 255.0 + 0.5) as u8;
                    data[idx + 1] = (out_g * 255.0 + 0.5) as u8;
                    data[idx + 2] = (out_b * 255.0 + 0.5) as u8;
                    data[idx + 3] = (out_a * 255.0 + 0.5) as u8;
                });
            }
            cursor_x += scaled.h_advance(gid);
            prev = Some(gid);
        }
    }

    /// Compact floating legend chips inside top-right corner of the plot (only for multi-curve).
    pub fn draw_floating_legend(&mut self, right_x: f32, top_y: f32, legend: &[(String, [u8; 4])]) {
        if legend.is_empty() {
            return;
        }
        let mut rx = right_x;
        for (label, color) in legend.iter().rev() {
            let short = truncate_label(label, 20);
            let tw = self.measure_text(&short, 17.5, Weight::SemiBold, 0.0);
            let chip_w = tw + 34.0;
            let chip_h = 31.0;
            let chip_x = rx - chip_w;
            self.fill_rounded_rect(chip_x, top_y, chip_w, chip_h, 7.0, BG_CHIP);
            self.stroke_rounded_rect(chip_x, top_y, chip_w, chip_h, 7.0, 1.0, BORDER_STAGE);
            self.fill_circle(chip_x + 14.0, top_y + chip_h * 0.5, 5.0, *color);
            self.draw_text(
                &short,
                chip_x + 25.0,
                top_y + 21.5,
                17.5,
                Weight::SemiBold,
                TEXT_WHITE,
                Align::Left,
                0.0,
            );
            rx = chip_x - 10.0;
        }
    }

    pub fn encode_png(&self) -> Option<Vec<u8>> {
        let mut unpremul = Vec::with_capacity((self.width * self.height * 4) as usize);
        for px in self.pixmap.data().as_chunks::<4>().0 {
            let a = px[3];
            if a == 255 || a == 0 {
                unpremul.extend_from_slice(px);
            } else {
                let af = a as f32 / 255.0;
                unpremul.push(((px[0] as f32 / af).min(255.0)) as u8);
                unpremul.push(((px[1] as f32 / af).min(255.0)) as u8);
                unpremul.push(((px[2] as f32 / af).min(255.0)) as u8);
                unpremul.push(a);
            }
        }
        let mut buf = Vec::new();
        let encoder = PngEncoder::new(&mut buf);
        encoder
            .write_image(&unpremul, self.width, self.height, ColorType::Rgba8.into())
            .ok()?;
        Some(buf)
    }
}

fn font_for(weight: Weight) -> &'static FontRef<'static> {
    match weight {
        Weight::SemiBold => &FONT_SEMIBOLD,
        Weight::Bold => &FONT_BOLD,
    }
}

fn rgba_to_color(c: [u8; 4]) -> Color {
    Color::from_rgba8(c[0], c[1], c[2], c[3])
}

fn rounded_rect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    let r = r.min(w * 0.5).min(h * 0.5).max(0.0);
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.quad_to(x + w, y, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.quad_to(x + w, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.quad_to(x, y + h, x, y + h - r);
    pb.line_to(x, y + r);
    pb.quad_to(x, y, x + r, y);
    pb.close();
    pb.finish()
}

pub fn sanitize_for_suite(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            'π' | 'Π' => out.push_str("pi"),
            'τ' | 'Τ' => out.push_str("tau"),
            'φ' | 'Φ' => out.push_str("phi"),
            '−' => out.push('-'),
            '∞' => out.push_str("inf"),
            '√' => out.push_str("sqrt"),
            '≤' => out.push_str("<="),
            '≥' => out.push_str(">="),
            '≠' => out.push_str("!="),
            '∈' => out.push_str("in"),
            '→' => out.push_str("->"),
            other => out.push(other),
        }
    }
    out
}

pub fn truncate_label(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(3)).collect();
        out.push_str("...");
        out
    }
}

pub fn nice_step(range: f64, target_ticks: usize) -> f64 {
    if !range.is_finite() || range <= 0.0 {
        return 1.0;
    }
    let rough = range / (target_ticks.max(2) as f64);
    let pow10 = 10.0_f64.powf(rough.log10().floor());
    let frac = rough / pow10;
    let nice = if frac <= 1.2 {
        1.0
    } else if frac <= 2.2 {
        2.0
    } else if frac <= 3.0 {
        2.5
    } else if frac <= 6.0 {
        5.0
    } else {
        10.0
    };
    nice * pow10
}

pub fn format_tick_compact(v: f64) -> String {
    if v.abs() < 1e-11 {
        return "0".to_string();
    }
    let abs = v.abs();
    if !(1e-3..1e5).contains(&abs) {
        return format!("{:.2e}", v);
    }
    let s = if abs >= 100.0 {
        format!("{:.1}", v)
    } else {
        format!("{:.2}", v)
    };
    let trimmed = s.trim_end_matches('0').trim_end_matches('.');
    if trimmed == "-0" {
        "0".to_string()
    } else {
        trimmed.to_string()
    }
}

pub fn format_tick(v: f64, pi_mode: bool) -> String {
    if v.abs() < 1e-11 {
        return "0".to_string();
    }
    if pi_mode {
        let k = v / std::f64::consts::PI;
        let k2 = (k * 2.0).round();
        if (k * 2.0 - k2).abs() < 1e-4 {
            let n = k2 as i64;
            return match n {
                0 => "0".to_string(),
                1 => "pi/2".to_string(),
                -1 => "-pi/2".to_string(),
                2 => "pi".to_string(),
                -2 => "-pi".to_string(),
                _ if n % 2 == 0 => format!("{}pi", n / 2),
                _ => format!("{n}pi/2"),
            };
        }
    }
    let abs = v.abs();
    if !(1e-4..1e6).contains(&abs) {
        return format!("{:.2e}", v);
    }
    let s = format!("{:.4}", v);
    let trimmed = s.trim_end_matches('0').trim_end_matches('.');
    if trimmed == "-0" {
        "0".to_string()
    } else {
        trimmed.to_string()
    }
}
