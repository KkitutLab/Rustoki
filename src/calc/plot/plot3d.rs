//! Minimal rounded-panel 3D perspective shaded surface plot renderer with transparent outer corners.

use super::canvas::{
    format_tick_compact, Align, Canvas, Weight, BG_STAGE, BORDER_STAGE, GRID_MAJOR, TEXT_BRIGHT,
    TEXT_WHITE,
};

pub struct PlotSpec3D {
    pub x_var: String,
    pub y_var: String,
    pub x_min: f64,
    pub x_max: f64,
    pub y_min: f64,
    pub y_max: f64,
    pub grid: Vec<Vec<f64>>,
}

struct Camera {
    cos_az: f64,
    sin_az: f64,
    cos_el: f64,
    sin_el: f64,
    dist: f64,
    scale: f64,
    cx: f32,
    cy: f32,
}

impl Camera {
    fn fit_stage(px: f32, py: f32, pw: f32, ph: f32) -> Self {
        let az = 38.0_f64.to_radians();
        let el = 28.0_f64.to_radians();
        let dist = 5.4;
        let probe = Self {
            cos_az: az.cos(),
            sin_az: az.sin(),
            cos_el: el.cos(),
            sin_el: el.sin(),
            dist,
            scale: 1.0,
            cx: 0.0,
            cy: 0.0,
        };

        let mut min_x = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for &x in &[-1.0, 1.0] {
            for &y in &[-1.0, 1.0] {
                for &z in &[-1.0, 1.0] {
                    let (sx, sy, _) = probe.project(x, y, z);
                    min_x = min_x.min(sx);
                    max_x = max_x.max(sx);
                    min_y = min_y.min(sy);
                    max_y = max_y.max(sy);
                }
            }
        }

        // Generous margins for larger 18-22px SUITE axis labels & right colorbar
        let usable_left = px + 116.0;
        let usable_right = px + pw - 158.0;
        let usable_top = py + 38.0;
        let usable_bottom = py + ph - 82.0;
        let usable_w = (usable_right - usable_left).max(100.0);
        let usable_h = (usable_bottom - usable_top).max(100.0);

        let scale = (usable_w / (max_x - min_x).max(0.1))
            .min(usable_h / (max_y - min_y).max(0.1)) as f64;

        let mid_x = (min_x + max_x) * 0.5 * (scale as f32);
        let mid_y = (min_y + max_y) * 0.5 * (scale as f32);
        let cx = (usable_left + usable_right) * 0.5 - mid_x;
        let cy = (usable_top + usable_bottom) * 0.5 - mid_y;

        Self {
            scale,
            cx,
            cy,
            ..probe
        }
    }

    fn project(&self, x: f64, y: f64, z: f64) -> (f32, f32, f64) {
        let xr = x * self.cos_az - y * self.sin_az;
        let yr = x * self.sin_az + y * self.cos_az;
        let ye = yr * self.cos_el + z * self.sin_el;
        let ze = -yr * self.sin_el + z * self.cos_el;

        let depth = self.dist - ye;
        let persp = self.dist / depth.max(0.5);
        let sx = self.cx + (xr * persp * self.scale) as f32;
        let sy = self.cy - (ze * persp * self.scale) as f32;
        (sx, sy, depth)
    }
}

pub fn render_3d(spec: &PlotSpec3D) -> Option<Vec<u8>> {
    const W: u32 = 1100;
    const H: u32 = 760;
    let ny = spec.grid.len();
    if ny < 2 || spec.grid[0].len() < 2 {
        return None;
    }
    let nx = spec.grid[0].len();

    let (z_min, z_max) = compute_robust_z_range(&spec.grid)?;
    let z_span = (z_max - z_min).max(1e-9);

    let mut canvas = Canvas::new_rounded_panel(W, H)?;

    let px = 22.0f32;
    let py = 22.0f32;
    let pw = W as f32 - 44.0;
    let ph = H as f32 - 44.0;
    canvas.fill_rounded_rect(px, py, pw, ph, 10.0, BG_STAGE);

    let cam = Camera::fit_stage(px, py, pw, ph);

    draw_back_grid(&mut canvas, &cam);

    struct Quad {
        pts: [(f32, f32); 4],
        depth: f64,
        color: [u8; 4],
    }

    let mut quads: Vec<Quad> = Vec::with_capacity((nx - 1) * (ny - 1));
    let lx = -0.35_f64;
    let ly = 0.55_f64;
    let lz = 0.75_f64;

    let norm_x = |ix: usize| -1.0 + 2.0 * (ix as f64) / ((nx - 1) as f64);
    let norm_y = |iy: usize| -1.0 + 2.0 * (iy as f64) / ((ny - 1) as f64);
    let norm_z = |z: f64| -1.0 + 2.0 * ((z.clamp(z_min, z_max) - z_min) / z_span);

    for iy in 0..(ny - 1) {
        for ix in 0..(nx - 1) {
            let z00 = spec.grid[iy][ix];
            let z10 = spec.grid[iy][ix + 1];
            let z11 = spec.grid[iy + 1][ix + 1];
            let z01 = spec.grid[iy + 1][ix];
            if !z00.is_finite() || !z10.is_finite() || !z11.is_finite() || !z01.is_finite() {
                continue;
            }
            let dz_max = (z00 - z10)
                .abs()
                .max((z10 - z11).abs())
                .max((z11 - z01).abs())
                .max((z01 - z00).abs());
            if dz_max > z_span * 0.85 {
                continue;
            }

            let p00 = (norm_x(ix), norm_y(iy), norm_z(z00));
            let p10 = (norm_x(ix + 1), norm_y(iy), norm_z(z10));
            let p11 = (norm_x(ix + 1), norm_y(iy + 1), norm_z(z11));
            let p01 = (norm_x(ix), norm_y(iy + 1), norm_z(z01));

            let (s00x, s00y, d00) = cam.project(p00.0, p00.1, p00.2);
            let (s10x, s10y, d10) = cam.project(p10.0, p10.1, p10.2);
            let (s11x, s11y, d11) = cam.project(p11.0, p11.1, p11.2);
            let (s01x, s01y, d01) = cam.project(p01.0, p01.1, p01.2);

            let ux = p11.0 - p00.0;
            let uy = p11.1 - p00.1;
            let uz = p11.2 - p00.2;
            let vx = p01.0 - p10.0;
            let vy = p01.1 - p10.1;
            let vz = p01.2 - p10.2;
            let mut nx_v = uy * vz - uz * vy;
            let mut ny_v = uz * vx - ux * vz;
            let mut nz_v = ux * vy - uy * vx;
            let n_len = (nx_v * nx_v + ny_v * ny_v + nz_v * nz_v).sqrt().max(1e-9);
            nx_v /= n_len;
            ny_v /= n_len;
            nz_v /= n_len;
            if nz_v < 0.0 {
                nx_v = -nx_v;
                ny_v = -ny_v;
                nz_v = -nz_v;
            }

            let ndotl = (nx_v * lx + ny_v * ly + nz_v * lz).abs();
            let shade = 0.58 + 0.42 * ndotl;
            let spec_hi = (ndotl.powf(16.0) * 30.0) as f32;

            let z_avg = (p00.2 + p10.2 + p11.2 + p01.2) * 0.25;
            let t = ((z_avg + 1.0) * 0.5).clamp(0.0, 1.0) as f32;
            let base = sample_kkitut_colormap(t);
            let col = [
                ((base[0] as f64 * shade) as f32 + spec_hi).clamp(0.0, 255.0) as u8,
                ((base[1] as f64 * shade) as f32 + spec_hi).clamp(0.0, 255.0) as u8,
                ((base[2] as f64 * shade) as f32 + spec_hi).clamp(0.0, 255.0) as u8,
                0xff,
            ];

            quads.push(Quad {
                pts: [(s00x, s00y), (s10x, s10y), (s11x, s11y), (s01x, s01y)],
                depth: (d00 + d10 + d11 + d01) * 0.25,
                color: col,
            });
        }
    }

    quads.sort_by(|a, b| b.depth.total_cmp(&a.depth));
    let wire = [0xff, 0xff, 0xff, 0x1a];
    for q in &quads {
        canvas.fill_polygon(&q.pts, q.color);
        canvas.stroke_polygon(&q.pts, 0.8, q.color);
        canvas.stroke_polygon(&q.pts, 0.45, wire);
    }

    draw_front_axes_labels(&mut canvas, &cam, spec, z_min, z_max);
    draw_colorbar(
        &mut canvas,
        px + pw - 114.0,
        py + 56.0,
        18.0,
        ph - 112.0,
        z_min,
        z_max,
    );

    canvas.stroke_rounded_rect(px, py, pw, ph, 10.0, 1.1, BORDER_STAGE);
    canvas.stroke_panel_border();
    canvas.encode_png()
}

fn draw_back_grid(canvas: &mut Canvas, cam: &Camera) {
    let steps = 4;
    let wall_edge = [0xff, 0xff, 0xff, 0x58];
    let grid_col = GRID_MAJOR;

    for i in 0..=steps {
        let t = -1.0 + 2.0 * (i as f64) / (steps as f64);
        let a = cam.project(t, -1.0, -1.0);
        let b = cam.project(t, 1.0, -1.0);
        canvas.stroke_line(a.0, a.1, b.0, b.1, 1.0, grid_col);

        let c = cam.project(-1.0, t, -1.0);
        let d = cam.project(1.0, t, -1.0);
        canvas.stroke_line(c.0, c.1, d.0, d.1, 1.0, grid_col);

        // x = -1 back-left wall
        let e = cam.project(-1.0, t, -1.0);
        let f = cam.project(-1.0, t, 1.0);
        canvas.stroke_line(e.0, e.1, f.0, f.1, 1.0, grid_col);
        let g = cam.project(-1.0, -1.0, t);
        let h = cam.project(-1.0, 1.0, t);
        canvas.stroke_line(g.0, g.1, h.0, h.1, 1.0, grid_col);

        // y = -1 back-right wall
        let m = cam.project(t, -1.0, -1.0);
        let n = cam.project(t, -1.0, 1.0);
        canvas.stroke_line(m.0, m.1, n.0, n.1, 1.0, grid_col);
        let p = cam.project(-1.0, -1.0, t);
        let q = cam.project(1.0, -1.0, t);
        canvas.stroke_line(p.0, p.1, q.0, q.1, 1.0, grid_col);
    }

    let edges = [
        ((-1.0, -1.0, -1.0), (1.0, -1.0, -1.0)),
        ((1.0, -1.0, -1.0), (1.0, 1.0, -1.0)),
        ((1.0, 1.0, -1.0), (-1.0, 1.0, -1.0)),
        ((-1.0, 1.0, -1.0), (-1.0, -1.0, -1.0)),
        ((-1.0, -1.0, -1.0), (-1.0, -1.0, 1.0)),
        ((-1.0, 1.0, -1.0), (-1.0, 1.0, 1.0)),
        ((1.0, -1.0, -1.0), (1.0, -1.0, 1.0)),
        ((-1.0, -1.0, 1.0), (-1.0, 1.0, 1.0)),
        ((-1.0, -1.0, 1.0), (1.0, -1.0, 1.0)),
    ];
    for (p0, p1) in edges {
        let a = cam.project(p0.0, p0.1, p0.2);
        let b = cam.project(p1.0, p1.1, p1.2);
        canvas.stroke_line(a.0, a.1, b.0, b.1, 1.3, wall_edge);
    }
}

fn draw_front_axes_labels(
    canvas: &mut Canvas,
    cam: &Camera,
    spec: &PlotSpec3D,
    z_min: f64,
    z_max: f64,
) {
    let tick_col = [0xff, 0xff, 0xff, 0x80];

    // X-axis along front-left bottom edge: y = +1, z = -1 (3 clean ticks: min, mid, max)
    for k in [0, 2, 4] {
        let f = k as f64 / 4.0;
        let nx = -1.0 + 2.0 * f;
        let xv = spec.x_min + f * (spec.x_max - spec.x_min);
        let p0 = cam.project(nx, 1.0, -1.0);
        let p1 = cam.project(nx, 1.07, -1.0);
        canvas.stroke_line(p0.0, p0.1, p1.0, p1.1, 1.2, tick_col);
        let lbl_p = cam.project(nx, 1.15, -1.0);
        let dx = if k == 0 { 10.0 } else { 0.0 };
        canvas.draw_text(
            &format_tick_compact(xv),
            lbl_p.0 + dx,
            lbl_p.1 + 17.0,
            18.0,
            Weight::SemiBold,
            TEXT_BRIGHT,
            Align::Right,
            0.0,
        );
    }
    let xl = cam.project(0.0, 1.35, -1.0);
    canvas.draw_text(
        &spec.x_var,
        xl.0 - 16.0,
        xl.1 + 26.0,
        22.0,
        Weight::Bold,
        TEXT_WHITE,
        Align::Center,
        0.0,
    );

    // Y-axis along front-right bottom edge: x = +1, z = -1 (3 clean ticks: min, mid, skip front corner)
    for k in [0, 2] {
        let f = k as f64 / 4.0;
        let ny = -1.0 + 2.0 * f;
        let yv = spec.y_min + f * (spec.y_max - spec.y_min);
        let p0 = cam.project(1.0, ny, -1.0);
        let p1 = cam.project(1.07, ny, -1.0);
        canvas.stroke_line(p0.0, p0.1, p1.0, p1.1, 1.2, tick_col);
        let lbl_p = cam.project(1.14, ny, -1.0);
        canvas.draw_text(
            &format_tick_compact(yv),
            lbl_p.0 + 8.0,
            lbl_p.1 + 15.0,
            18.0,
            Weight::SemiBold,
            TEXT_BRIGHT,
            Align::Left,
            0.0,
        );
    }
    let yl = cam.project(1.36, 0.0, -1.0);
    canvas.draw_text(
        &spec.y_var,
        yl.0 + 22.0,
        yl.1 + 24.0,
        22.0,
        Weight::Bold,
        TEXT_WHITE,
        Align::Left,
        0.0,
    );

    // Z-axis along far-left vertical edge: x = -1, y = +1 (3 clean ticks: min, mid, max)
    for k in [0, 2, 4] {
        let f = k as f64 / 4.0;
        let nz = -1.0 + 2.0 * f;
        let zv = z_min + f * (z_max - z_min);
        let p0 = cam.project(-1.0, 1.0, nz);
        canvas.stroke_line(p0.0 - 6.0, p0.1, p0.0, p0.1, 1.2, tick_col);
        canvas.draw_text(
            &format_tick_compact(zv),
            p0.0 - 13.0,
            p0.1 + 6.0,
            18.0,
            Weight::SemiBold,
            TEXT_BRIGHT,
            Align::Right,
            0.0,
        );
    }
    let zl = cam.project(-1.0, 1.0, 1.15);
    canvas.draw_text(
        "z",
        zl.0 - 13.0,
        zl.1 + 2.0,
        22.0,
        Weight::Bold,
        TEXT_WHITE,
        Align::Right,
        0.0,
    );
}

fn draw_colorbar(
    canvas: &mut Canvas,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    z_min: f64,
    z_max: f64,
) {
    let steps = 80;
    let sh = h / steps as f32;
    for i in 0..steps {
        let t = 1.0 - (i as f32) / (steps - 1) as f32;
        let col = sample_kkitut_colormap(t);
        canvas.fill_rect(x, y + (i as f32) * sh, w, sh + 1.0, col);
    }
    canvas.stroke_rounded_rect(x, y, w, h, 4.0, 1.2, BORDER_STAGE);

    let labels = [(0.0, z_max), (0.5, (z_min + z_max) * 0.5), (1.0, z_min)];
    for (frac, val) in labels {
        let ly = y + frac * h;
        canvas.stroke_line(x + w, ly, x + w + 6.0, ly, 1.2, BORDER_STAGE);
        canvas.draw_text(
            &format_tick_compact(val),
            x + w + 12.0,
            ly + 6.0,
            17.5,
            Weight::SemiBold,
            TEXT_BRIGHT,
            Align::Left,
            0.0,
        );
    }
}

fn sample_kkitut_colormap(t: f32) -> [u8; 4] {
    const STOPS: &[(f32, [f32; 3])] = &[
        (0.00, [62.0, 53.0, 92.0]),
        (0.25, [95.0, 120.0, 184.0]),
        (0.50, [142.0, 196.0, 220.0]),
        (0.75, [232.0, 178.0, 184.0]),
        (0.92, [255.0, 170.0, 170.0]),
        (1.00, [255.0, 238.0, 238.0]),
    ];
    let t = t.clamp(0.0, 1.0);
    for pair in STOPS.windows(2) {
        let (t0, c0) = pair[0];
        let (t1, c1) = pair[1];
        if t <= t1 {
            let f = if (t1 - t0) > 1e-6 {
                (t - t0) / (t1 - t0)
            } else {
                0.0
            };
            return [
                (c0[0] + (c1[0] - c0[0]) * f).round() as u8,
                (c0[1] + (c1[1] - c0[1]) * f).round() as u8,
                (c0[2] + (c1[2] - c0[2]) * f).round() as u8,
                0xff,
            ];
        }
    }
    [255, 238, 238, 255]
}

fn compute_robust_z_range(grid: &[Vec<f64>]) -> Option<(f64, f64)> {
    let mut zs: Vec<f64> = Vec::new();
    for row in grid {
        for &z in row {
            if z.is_finite() && z.abs() < 1e12 {
                zs.push(z);
            }
        }
    }
    if zs.is_empty() {
        return None;
    }
    zs.sort_by(|a, b| a.total_cmp(b));
    let n = zs.len();
    let full_min = zs[0];
    let full_max = zs[n - 1];
    let p02 = zs[(n * 2) / 100];
    let p98 = zs[((n * 98) / 100).min(n - 1)];
    let span = (p98 - p02).max(1e-6);
    let (mut lo, mut hi) = if (full_max - full_min) > span * 8.0 && span > 1e-4 {
        (p02, p98)
    } else {
        (full_min, full_max)
    };
    if (hi - lo).abs() < 1e-6 {
        lo -= 1.0;
        hi += 1.0;
    }
    Some((lo, hi))
}
