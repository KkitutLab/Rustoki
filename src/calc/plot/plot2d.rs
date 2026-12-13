//! Minimal rounded-panel 2D Cartesian, Shaded Definite-Integral, Root-Annotated, Polar,
//! and Parametric plot renderers with transparent outer corners.

use super::canvas::{
    format_tick, nice_step, Align, Canvas, Weight, ACCENT_CORAL, AXIS_LINE, BG_CHIP, BG_STAGE,
    BORDER_STAGE, CURVE_PALETTE, GRID_MAJOR, GRID_MINOR, TEXT_BRIGHT, TEXT_LABEL, TEXT_WHITE,
};

pub struct Curve2D {
    pub label: String,
    pub color: [u8; 4],
    pub points: Vec<(f64, f64)>,
}

pub struct ShadeRegion {
    pub curve_idx: usize,
    pub x_min: f64,
    pub x_max: f64,
}

pub struct PlotMarker {
    pub x: f64,
    pub y: f64,
    pub label: String,
}

pub struct PlotSpec2D {
    pub x_min: f64,
    pub x_max: f64,
    pub y_range: Option<(f64, f64)>,
    pub curves: Vec<Curve2D>,
    pub shade: Option<ShadeRegion>,
    pub markers: Vec<PlotMarker>,
}

pub struct PolarPlotSpec {
    pub points: Vec<(f64, f64)>,
    pub r_max: f64,
}

pub struct ParametricPlotSpec {
    pub points: Vec<(f64, f64)>,
}

pub fn render_2d(spec: &PlotSpec2D) -> Option<Vec<u8>> {
    const W: u32 = 1080;
    const H: u32 = 680;
    let mut canvas = Canvas::new_rounded_panel(W, H)?;

    // Inner plot stage with clean room for larger 20px SUITE ticks on left & bottom
    let px = 88.0f32;
    let py = 26.0f32;
    let pw = W as f32 - 116.0;
    let ph = H as f32 - 80.0;
    canvas.fill_rounded_rect(px, py, pw, ph, 10.0, BG_STAGE);

    let (y_min, y_max) = spec.y_range.unwrap_or_else(|| {
        compute_robust_y_range(&spec.curves, &spec.markers, spec.shade.is_some())
    });

    let x_span = (spec.x_max - spec.x_min).max(1e-9);
    let y_span = (y_max - y_min).max(1e-9);

    let map_x = |x: f64| -> f32 { px + (((x - spec.x_min) / x_span) as f32) * pw };
    let map_y = |y: f64| -> f32 { py + ph - (((y - y_min) / y_span) as f32) * ph };

    let pi_mode = is_pi_domain(spec.x_min, spec.x_max);
    let x_step = if pi_mode {
        nice_pi_step(x_span)
    } else {
        nice_step(x_span, 7)
    };
    let y_step = nice_step(y_span, 5);

    // Minor + Major vertical gridlines & X tick labels
    let x_minor = x_step * 0.5;
    let mut xm = (spec.x_min / x_minor).ceil() * x_minor;
    while xm <= spec.x_max + 1e-9 {
        let sx = map_x(xm);
        if sx > px + 2.0 && sx < px + pw - 2.0 {
            canvas.stroke_line(sx, py, sx, py + ph, 1.0, GRID_MINOR);
        }
        xm += x_minor;
    }
    let mut xt = (spec.x_min / x_step).ceil() * x_step;
    while xt <= spec.x_max + x_step * 1e-6 {
        let sx = map_x(xt);
        if sx >= px - 1.0 && sx <= px + pw + 1.0 {
            if sx > px + 2.0 && sx < px + pw - 2.0 {
                canvas.stroke_line(sx, py, sx, py + ph, 1.0, GRID_MAJOR);
            }
            canvas.stroke_line(sx, py + ph, sx, py + ph + 6.0, 1.2, BORDER_STAGE);
            let lbl = format_tick(xt, pi_mode);
            canvas.draw_text(
                &lbl,
                sx,
                py + ph + 30.0,
                20.0,
                Weight::SemiBold,
                TEXT_BRIGHT,
                Align::Center,
                0.0,
            );
        }
        xt += x_step;
    }

    // Minor + Major horizontal gridlines & Y tick labels
    let y_minor = y_step * 0.5;
    let mut ym = (y_min / y_minor).ceil() * y_minor;
    while ym <= y_max + 1e-9 {
        let sy = map_y(ym);
        if sy > py + 2.0 && sy < py + ph - 2.0 {
            canvas.stroke_line(px, sy, px + pw, sy, 1.0, GRID_MINOR);
        }
        ym += y_minor;
    }
    let mut yt = (y_min / y_step).ceil() * y_step;
    while yt <= y_max + y_step * 1e-6 {
        let sy = map_y(yt);
        if sy >= py - 1.0 && sy <= py + ph + 1.0 {
            if sy > py + 2.0 && sy < py + ph - 2.0 {
                canvas.stroke_line(px, sy, px + pw, sy, 1.0, GRID_MAJOR);
            }
            canvas.stroke_line(px - 6.0, sy, px, sy, 1.2, BORDER_STAGE);
            let lbl = format_tick(yt, false);
            canvas.draw_text(
                &lbl,
                px - 13.0,
                sy + 7.0,
                20.0,
                Weight::SemiBold,
                TEXT_BRIGHT,
                Align::Right,
                0.0,
            );
        }
        yt += y_step;
    }

    // Coordinate axes (x = 0, y = 0)
    if spec.x_min < 0.0 && spec.x_max > 0.0 {
        let ax = map_x(0.0);
        canvas.stroke_line(ax, py, ax, py + ph, 1.6, AXIS_LINE);
    }
    if y_min < 0.0 && y_max > 0.0 {
        let ay = map_y(0.0);
        canvas.stroke_line(px, ay, px + pw, ay, 1.6, AXIS_LINE);
    }

    // Continuous shaded integral region
    if let Some(shade) = &spec.shade {
        if let Some(curve) = spec.curves.get(shade.curve_idx) {
            draw_shaded_area(
                &mut canvas,
                &curve.points,
                shade.x_min,
                shade.x_max,
                y_min,
                y_max,
                &map_x,
                &map_y,
                py,
                ph,
            );
            let a_sx = map_x(shade.x_min).clamp(px, px + pw);
            let b_sx = map_x(shade.x_max).clamp(px, px + pw);
            canvas.stroke_dashed_line(a_sx, py, a_sx, py + ph, 1.4, 6.0, 5.0, [0xff, 0xaa, 0xaa, 0xb0]);
            canvas.stroke_dashed_line(b_sx, py, b_sx, py + ph, 1.4, 6.0, 5.0, [0xff, 0xaa, 0xaa, 0xb0]);
        }
    }

    // Curves (crisp stroke without glow)
    for curve in &spec.curves {
        let segments = split_and_clip_segments(
            &curve.points,
            spec.x_min,
            spec.x_max,
            y_min,
            y_max,
            &map_x,
            &map_y,
        );
        for seg in &segments {
            canvas.stroke_polyline(seg, 2.8, curve.color);
        }
    }

    // Floating multi-curve legend inside top-right of stage (only when >1 curve)
    if spec.curves.len() > 1 {
        let legend: Vec<(String, [u8; 4])> = spec
            .curves
            .iter()
            .map(|c| (c.label.clone(), c.color))
            .collect();
        canvas.draw_floating_legend(px + pw - 14.0, py + 14.0, &legend);
    }

    // Markers (roots / extrema) with bold readable pills
    let mut placed_pills: Vec<(f32, f32, f32)> = Vec::new();
    for m in &spec.markers {
        if !m.x.is_finite() || !m.y.is_finite() {
            continue;
        }
        if m.x < spec.x_min || m.x > spec.x_max || m.y < y_min || m.y > y_max {
            continue;
        }
        let sx = map_x(m.x);
        let sy = map_y(m.y);
        canvas.fill_circle(sx, sy, 6.0, ACCENT_CORAL);
        canvas.fill_circle(sx, sy, 3.0, TEXT_WHITE);

        if !m.label.is_empty() {
            let tw = canvas.measure_text(&m.label, 17.5, Weight::SemiBold, 0.0);
            let pill_w = tw + 20.0;
            let pill_h = 30.0;
            let mut pill_x = (sx - pill_w * 0.5).clamp(px + 8.0, px + pw - pill_w - 8.0);
            let mut pill_y = if sy - 46.0 > py + 8.0 {
                sy - 44.0
            } else {
                sy + 16.0
            };
            for &(ox, oy, ohw) in &placed_pills {
                if (pill_x + pill_w * 0.5 - ox).abs() < (pill_w * 0.5 + ohw + 8.0)
                    && (pill_y - oy).abs() < 34.0
                {
                    pill_y = (pill_y - 36.0).max(py + 8.0);
                    pill_x = pill_x.clamp(px + 8.0, px + pw - pill_w - 8.0);
                }
            }
            placed_pills.push((pill_x + pill_w * 0.5, pill_y, pill_w * 0.5));
            let pill_cx = pill_x + pill_w * 0.5;
            let pill_cy = pill_y + pill_h * 0.5;
            if (pill_cy - sy).abs() > 46.0 {
                canvas.stroke_dashed_line(
                    sx,
                    sy,
                    pill_cx,
                    pill_y + pill_h,
                    1.2,
                    4.0,
                    4.0,
                    [0xff, 0xaa, 0xaa, 0x88],
                );
            }
            canvas.fill_rounded_rect(pill_x, pill_y, pill_w, pill_h, 6.0, BG_CHIP);
            canvas.stroke_rounded_rect(
                pill_x,
                pill_y,
                pill_w,
                pill_h,
                6.0,
                1.1,
                [0xff, 0xaa, 0xaa, 0xa8],
            );
            canvas.draw_text(
                &m.label,
                pill_x + pill_w * 0.5,
                pill_y + 21.0,
                17.5,
                Weight::SemiBold,
                TEXT_WHITE,
                Align::Center,
                0.0,
            );
        }
    }

    canvas.stroke_rounded_rect(px, py, pw, ph, 10.0, 1.1, BORDER_STAGE);
    canvas.stroke_panel_border();
    canvas.encode_png()
}

pub fn render_polar(spec: &PolarPlotSpec) -> Option<Vec<u8>> {
    const W: u32 = 920;
    const H: u32 = 760;
    let mut canvas = Canvas::new_rounded_panel(W, H)?;

    let px = 22.0f32;
    let py = 22.0f32;
    let pw = W as f32 - 44.0;
    let ph = H as f32 - 44.0;
    canvas.fill_rounded_rect(px, py, pw, ph, 10.0, BG_STAGE);

    let cx = px + pw * 0.5;
    let cy = py + ph * 0.5;
    let radius_px = (pw.min(ph) * 0.40).max(20.0);
    let r_max = spec.r_max.max(1e-6);

    // Concentric polar circles
    let r_step = nice_step(r_max, 4);
    let mut rv = r_step;
    let mut r_labels: Vec<(f32, f32, String)> = Vec::new();
    let diag = 45.0_f32.to_radians();
    while rv <= r_max * 1.02 {
        let rr = ((rv / r_max) as f32) * radius_px;
        if rr <= radius_px + 2.0 {
            canvas.stroke_circle(cx, cy, rr, 1.0, GRID_MAJOR);
            r_labels.push((
                cx + rr * diag.cos(),
                cy - rr * diag.sin(),
                format_tick(rv, false),
            ));
        }
        rv += r_step;
    }

    // 12 radial spokes every 30 degrees
    for k in 0..12 {
        let deg = k * 30;
        let rad = (deg as f32).to_radians();
        let ex = cx + radius_px * rad.cos();
        let ey = cy - radius_px * rad.sin();
        let col = if deg % 90 == 0 { AXIS_LINE } else { GRID_MAJOR };
        canvas.stroke_line(cx, cy, ex, ey, if deg % 90 == 0 { 1.4 } else { 1.0 }, col);

        let lx = cx + (radius_px + 29.0) * rad.cos();
        let ly = cy - (radius_px + 25.0) * rad.sin() + 6.5;
        canvas.draw_text(
            &format!("{deg}°"),
            lx,
            ly,
            17.5,
            Weight::SemiBold,
            TEXT_LABEL,
            Align::Center,
            0.0,
        );
    }

    let scale = radius_px as f64 / r_max;
    let mut seg: Vec<(f32, f32)> = Vec::new();
    let flush = |c: &mut Canvas, s: &mut Vec<(f32, f32)>| {
        if s.len() >= 2 {
            c.stroke_polyline(s, 2.8, ACCENT_CORAL);
        }
        s.clear();
    };
    for &(x, y) in &spec.points {
        if !x.is_finite() || !y.is_finite() {
            flush(&mut canvas, &mut seg);
            continue;
        }
        let sx = cx + (x * scale) as f32;
        let sy = cy - (y * scale) as f32;
        if let Some(&(px0, py0)) = seg.last() {
            if (sx - px0).hypot(sy - py0) > radius_px * 0.9 {
                flush(&mut canvas, &mut seg);
            }
        }
        seg.push((sx, sy));
    }
    flush(&mut canvas, &mut seg);

    // Crisp radial tick badges on 45° ray
    for (lx, ly, lbl) in r_labels {
        let tw = canvas.measure_text(&lbl, 16.5, Weight::SemiBold, 0.0);
        let pw_pill = tw + 14.0;
        canvas.fill_rounded_rect(
            lx - pw_pill * 0.5,
            ly - 13.0,
            pw_pill,
            24.0,
            5.0,
            [0x1e, 0x1a, 0x1d, 0xe8],
        );
        canvas.draw_text(
            &lbl,
            lx,
            ly + 5.0,
            16.5,
            Weight::SemiBold,
            TEXT_BRIGHT,
            Align::Center,
            0.0,
        );
    }

    canvas.stroke_rounded_rect(px, py, pw, ph, 10.0, 1.1, BORDER_STAGE);
    canvas.stroke_panel_border();
    canvas.encode_png()
}

pub fn render_parametric(spec: &ParametricPlotSpec) -> Option<Vec<u8>> {
    const W: u32 = 960;
    const H: u32 = 760;
    let mut canvas = Canvas::new_rounded_panel(W, H)?;

    let px = 86.0f32;
    let py = 26.0f32;
    let pw = W as f32 - 114.0;
    let ph = H as f32 - 80.0;
    canvas.fill_rounded_rect(px, py, pw, ph, 10.0, BG_STAGE);

    let mut xmin = f64::INFINITY;
    let mut xmax = f64::NEG_INFINITY;
    let mut ymin = f64::INFINITY;
    let mut ymax = f64::NEG_INFINITY;
    for &(x, y) in &spec.points {
        if x.is_finite() && y.is_finite() {
            xmin = xmin.min(x);
            xmax = xmax.max(x);
            ymin = ymin.min(y);
            ymax = ymax.max(y);
        }
    }
    if !xmin.is_finite() {
        return None;
    }
    let dx = (xmax - xmin).max(1e-6);
    let dy = (ymax - ymin).max(1e-6);
    xmin -= dx * 0.10;
    xmax += dx * 0.10;
    ymin -= dy * 0.10;
    ymax += dy * 0.10;

    let cx_w = (xmin + xmax) * 0.5;
    let cy_w = (ymin + ymax) * 0.5;
    let scale = ((pw as f64) / (xmax - xmin)).min((ph as f64) / (ymax - ymin));
    let half_w = (pw as f64) / (2.0 * scale);
    let half_h = (ph as f64) / (2.0 * scale);
    let vx_min = cx_w - half_w;
    let vx_max = cx_w + half_w;
    let vy_min = cy_w - half_h;
    let vy_max = cy_w + half_h;

    let map_x = |x: f64| -> f32 { px + (((x - vx_min) / (vx_max - vx_min)) as f32) * pw };
    let map_y = |y: f64| -> f32 { py + ph - (((y - vy_min) / (vy_max - vy_min)) as f32) * ph };

    let step = nice_step((vx_max - vx_min).max(vy_max - vy_min), 6);
    let mut xt = (vx_min / step).ceil() * step;
    while xt <= vx_max {
        let sx = map_x(xt);
        if sx > px + 2.0 && sx < px + pw - 2.0 {
            canvas.stroke_line(sx, py, sx, py + ph, 1.0, GRID_MAJOR);
            canvas.stroke_line(sx, py + ph, sx, py + ph + 6.0, 1.2, BORDER_STAGE);
            canvas.draw_text(
                &format_tick(xt, false),
                sx,
                py + ph + 30.0,
                19.5,
                Weight::SemiBold,
                TEXT_BRIGHT,
                Align::Center,
                0.0,
            );
        }
        xt += step;
    }
    let mut yt = (vy_min / step).ceil() * step;
    while yt <= vy_max {
        let sy = map_y(yt);
        if sy > py + 2.0 && sy < py + ph - 2.0 {
            canvas.stroke_line(px, sy, px + pw, sy, 1.0, GRID_MAJOR);
            canvas.stroke_line(px - 6.0, sy, px, sy, 1.2, BORDER_STAGE);
            canvas.draw_text(
                &format_tick(yt, false),
                px - 13.0,
                sy + 7.0,
                19.5,
                Weight::SemiBold,
                TEXT_BRIGHT,
                Align::Right,
                0.0,
            );
        }
        yt += step;
    }

    if vx_min < 0.0 && vx_max > 0.0 {
        let ax = map_x(0.0);
        canvas.stroke_line(ax, py, ax, py + ph, 1.5, AXIS_LINE);
    }
    if vy_min < 0.0 && vy_max > 0.0 {
        let ay = map_y(0.0);
        canvas.stroke_line(px, ay, px + pw, ay, 1.5, AXIS_LINE);
    }

    let n = spec.points.len().max(2);
    let c0 = CURVE_PALETTE[0];
    let c1 = CURVE_PALETTE[1];
    for i in 0..(n - 1) {
        let (x0, y0) = spec.points[i];
        let (x1, y1) = spec.points[i + 1];
        if !x0.is_finite() || !y0.is_finite() || !x1.is_finite() || !y1.is_finite() {
            continue;
        }
        let sx0 = map_x(x0);
        let sy0 = map_y(y0);
        let sx1 = map_x(x1);
        let sy1 = map_y(y1);
        if (sx1 - sx0).hypot(sy1 - sy0) > pw * 0.45 {
            continue;
        }
        let t = i as f32 / (n - 1) as f32;
        let col = lerp_rgba(c0, c1, t);
        canvas.stroke_line(sx0, sy0, sx1, sy1, 2.8, col);
    }

    if let Some(&(x, y)) = spec
        .points
        .iter()
        .find(|p| p.0.is_finite() && p.1.is_finite())
    {
        canvas.fill_circle(map_x(x), map_y(y), 5.5, c0);
        canvas.fill_circle(map_x(x), map_y(y), 2.5, TEXT_WHITE);
    }
    if let Some(&(x, y)) = spec
        .points
        .iter()
        .rev()
        .find(|p| p.0.is_finite() && p.1.is_finite())
    {
        canvas.fill_circle(map_x(x), map_y(y), 5.5, c1);
        canvas.fill_circle(map_x(x), map_y(y), 2.5, TEXT_WHITE);
    }

    canvas.stroke_rounded_rect(px, py, pw, ph, 10.0, 1.1, BORDER_STAGE);
    canvas.stroke_panel_border();
    canvas.encode_png()
}

fn compute_robust_y_range(
    curves: &[Curve2D],
    markers: &[PlotMarker],
    include_zero: bool,
) -> (f64, f64) {
    let mut ys: Vec<f64> = Vec::new();
    for c in curves {
        for &(_, y) in &c.points {
            if y.is_finite() && y.abs() < 1e12 {
                ys.push(y);
            }
        }
    }
    for m in markers {
        if m.y.is_finite() && m.y.abs() < 1e12 {
            ys.push(m.y);
        }
    }
    if include_zero {
        ys.push(0.0);
    }
    if ys.is_empty() {
        return (-5.0, 5.0);
    }
    ys.sort_by(|a, b| a.total_cmp(b));
    let n = ys.len();
    let full_min = ys[0];
    let full_max = ys[n - 1];
    let p02 = ys[(n * 2) / 100];
    let p98 = ys[((n * 98) / 100).min(n - 1)];

    let iqr_span = (p98 - p02).max(1e-6);
    let (mut lo, mut hi) = if (full_max - full_min) > iqr_span * 8.0 && iqr_span > 1e-4 {
        (p02 - iqr_span * 0.25, p98 + iqr_span * 0.25)
    } else {
        (full_min, full_max)
    };

    if include_zero {
        lo = lo.min(0.0);
        hi = hi.max(0.0);
    }
    if (hi - lo).abs() < 1e-6 {
        let pad = lo.abs().max(1.0) * 0.5;
        lo -= pad;
        hi += pad;
    } else {
        let pad = (hi - lo) * 0.12;
        lo -= pad;
        hi += pad;
    }
    (lo, hi)
}

fn split_and_clip_segments(
    points: &[(f64, f64)],
    x_min: f64,
    x_max: f64,
    y_min: f64,
    y_max: f64,
    map_x: &impl Fn(f64) -> f32,
    map_y: &impl Fn(f64) -> f32,
) -> Vec<Vec<(f32, f32)>> {
    let mut segments: Vec<Vec<(f32, f32)>> = Vec::new();
    let mut cur: Vec<(f32, f32)> = Vec::new();
    let y_span = (y_max - y_min).max(1e-9);
    let jump_limit = y_span * 0.65;

    let mut prev_raw: Option<(f64, f64)> = None;
    for &(x, y) in points {
        if !x.is_finite() || !y.is_finite() || x < x_min - 1e-9 || x > x_max + 1e-9 {
            if cur.len() >= 2 {
                segments.push(std::mem::take(&mut cur));
            } else {
                cur.clear();
            }
            prev_raw = None;
            continue;
        }
        let in_y = y >= y_min && y <= y_max;
        if let Some((px, py)) = prev_raw {
            if (y - py).abs() > jump_limit
                && (py < y_min
                    || py > y_max
                    || !in_y
                    || (y * py < 0.0 && (y - py).abs() > y_span * 0.5))
            {
                if cur.len() >= 2 {
                    segments.push(std::mem::take(&mut cur));
                } else {
                    cur.clear();
                }
                if in_y {
                    cur.push((map_x(x), map_y(y)));
                }
                prev_raw = Some((x, y));
                continue;
            }
            let prev_in = py >= y_min && py <= y_max;
            if prev_in && !in_y {
                let bound = if y > y_max { y_max } else { y_min };
                let t = ((bound - py) / (y - py)).clamp(0.0, 1.0);
                let cx = px + t * (x - px);
                cur.push((map_x(cx), map_y(bound)));
                if cur.len() >= 2 {
                    segments.push(std::mem::take(&mut cur));
                } else {
                    cur.clear();
                }
                prev_raw = Some((x, y));
                continue;
            }
            if !prev_in && in_y {
                let bound = if py > y_max { y_max } else { y_min };
                let t = ((bound - py) / (y - py)).clamp(0.0, 1.0);
                let cx = px + t * (x - px);
                cur.push((map_x(cx), map_y(bound)));
                cur.push((map_x(x), map_y(y)));
                prev_raw = Some((x, y));
                continue;
            }
        }
        if in_y {
            cur.push((map_x(x), map_y(y)));
        }
        prev_raw = Some((x, y));
    }
    if cur.len() >= 2 {
        segments.push(cur);
    }
    segments
}

#[allow(clippy::too_many_arguments)]
fn draw_shaded_area(
    canvas: &mut Canvas,
    points: &[(f64, f64)],
    a: f64,
    b: f64,
    y_min: f64,
    y_max: f64,
    map_x: &impl Fn(f64) -> f32,
    map_y: &impl Fn(f64) -> f32,
    py: f32,
    ph: f32,
) {
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    let zero_sy = map_y(0.0).clamp(py, py + ph);
    let pos_fill = [0xff, 0xaa, 0xaa, 0x4a];
    let neg_fill = [0x9f, 0xd5, 0xff, 0x4a];

    let mut clipped: Vec<(f64, f64)> = Vec::new();
    for pair in points.windows(2) {
        let (x0, y0) = pair[0];
        let (x1, y1) = pair[1];
        if !x0.is_finite() || !y0.is_finite() || !x1.is_finite() || !y1.is_finite() {
            continue;
        }
        if x1 < lo || x0 > hi {
            continue;
        }
        let cx0 = x0.max(lo);
        let cx1 = x1.min(hi);
        if cx1 < cx0 {
            continue;
        }
        let dx = x1 - x0;
        let t0 = if dx.abs() > 1e-15 { (cx0 - x0) / dx } else { 0.0 };
        let t1 = if dx.abs() > 1e-15 { (cx1 - x0) / dx } else { 1.0 };
        let cy0 = (y0 + t0 * (y1 - y0)).clamp(y_min, y_max);
        let cy1 = (y0 + t1 * (y1 - y0)).clamp(y_min, y_max);
        if clipped.is_empty() || (clipped.last().unwrap().0 - cx0).abs() > 1e-12 {
            clipped.push((cx0, cy0));
        }
        clipped.push((cx1, cy1));
    }
    if clipped.len() < 2 {
        return;
    }

    let mut run: Vec<(f32, f32)> = Vec::new();
    let mut run_pos = clipped[0].1 >= 0.0;
    let flush_run = |c: &mut Canvas, pts: &mut Vec<(f32, f32)>, is_pos: bool| {
        if pts.len() >= 2 {
            let first_x = pts[0].0;
            let last_x = pts[pts.len() - 1].0;
            let mut poly = Vec::with_capacity(pts.len() + 2);
            poly.push((first_x, zero_sy));
            poly.extend_from_slice(pts);
            poly.push((last_x, zero_sy));
            c.fill_polygon(&poly, if is_pos { pos_fill } else { neg_fill });
        }
        pts.clear();
    };

    run.push((map_x(clipped[0].0), map_y(clipped[0].1)));
    for pair in clipped.windows(2) {
        let (x0, y0) = pair[0];
        let (x1, y1) = pair[1];
        if (y0 >= 0.0) != (y1 >= 0.0) && (y1 - y0).abs() > 1e-12 {
            let t = -y0 / (y1 - y0);
            let xz = x0 + t * (x1 - x0);
            let sxz = map_x(xz);
            run.push((sxz, zero_sy));
            flush_run(canvas, &mut run, run_pos);
            run_pos = y1 >= 0.0;
            run.push((sxz, zero_sy));
        }
        run.push((map_x(x1), map_y(y1)));
    }
    flush_run(canvas, &mut run, run_pos);
}

fn is_pi_domain(x_min: f64, x_max: f64) -> bool {
    let pi = std::f64::consts::PI;
    let a = x_min / (pi * 0.5);
    let b = x_max / (pi * 0.5);
    (a - a.round()).abs() < 1e-3 && (b - b.round()).abs() < 1e-3 && (b - a).abs() >= 2.0
}

fn nice_pi_step(span: f64) -> f64 {
    let pi = std::f64::consts::PI;
    let ratio = span / pi;
    if ratio <= 2.5 {
        pi * 0.5
    } else if ratio <= 6.5 {
        pi
    } else if ratio <= 14.0 {
        pi * 2.0
    } else {
        pi * (ratio / 6.0).round().max(1.0)
    }
}

fn lerp_rgba(a: [u8; 4], b: [u8; 4], t: f32) -> [u8; 4] {
    let t = t.clamp(0.0, 1.0);
    [
        (a[0] as f32 + (b[0] as f32 - a[0] as f32) * t).round() as u8,
        (a[1] as f32 + (b[1] as f32 - a[1] as f32) * t).round() as u8,
        (a[2] as f32 + (b[2] as f32 - a[2] as f32) * t).round() as u8,
        (a[3] as f32 + (b[3] as f32 - a[3] as f32) * t).round() as u8,
    ]
}
