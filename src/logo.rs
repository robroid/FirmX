//! Single source of truth for the Ajazz AJ139 Pro 4K top-down blueprint logo.
//! Precision CAD wireframe with exact contour-matched obsidian-graphite shell
//! fill, small slim rectangular LED bar above the scroll wheel (zero vertical
//! line above wheel), clean floating ridged scroll wheel, lower horizontal seam,
//! and vertical seam below the scroll wheel with the DPI button mounted on it.

use eframe::egui::{self, pos2, vec2, Color32, CornerRadius, Mesh, Pos2, Rect, Shape, Stroke, StrokeKind};

/// Normalized width / height ratio measured directly from the polished AJ139 Pro 4K silhouette.
pub const AJ139_ASPECT: f32 = 0.506;

/// Smooth Catmull-Rom half-contour control points (right side, top USB-C peak to tail center).
fn aj139_right_ctrl() -> &'static [[f32; 2]] {
    &[
        [0.194, 0.000],
        [0.320, 0.011],
        [0.460, 0.026],
        [0.600, 0.044],
        [0.735, 0.064],
        [0.840, 0.084],
        [0.912, 0.106],
        [0.953, 0.136],
        [0.974, 0.178],
        [0.982, 0.235],
        [0.982, 0.295],
        [0.972, 0.355],
        [0.959, 0.415],
        [0.951, 0.475],
        [0.953, 0.540],
        [0.971, 0.598],
        [0.990, 0.652],
        [1.000, 0.708],
        [0.994, 0.758],
        [0.964, 0.806],
        [0.896, 0.854],
        [0.782, 0.899],
        [0.625, 0.941],
        [0.435, 0.973],
        [0.228, 0.993],
        [0.000, 1.000],
    ]
}

/// Smooth outer paddle seam curve on the right (`sign = 1.0`) or left (`sign = -1.0`).
fn aj139_paddle_seam(sign: f32) -> Vec<[f32; 2]> {
    let ctrl = [
        [0.864 * sign, 0.092],
        [0.876 * sign, 0.175],
        [0.880 * sign, 0.275],
        [0.872 * sign, 0.365],
        [0.862 * sign, 0.425],
    ];
    catmull_rom_open(&ctrl, 6)
}

/// Smooth horizontal split seam gently bowed downward across the body center.
fn aj139_horizontal_seam() -> Vec<[f32; 2]> {
    let ctrl = [
        [-0.953, 0.422],
        [-0.500, 0.434],
        [0.000, 0.438],
        [0.500, 0.434],
        [0.953, 0.422],
    ];
    catmull_rom_open(&ctrl, 8)
}

/// Smooth curved lip framing the top of the scroll wheel recess inside the center island.
fn aj139_wheel_lip() -> Vec<[f32; 2]> {
    let ctrl = [
        [-0.160, 0.168],
        [-0.088, 0.153],
        [0.000, 0.147],
        [0.088, 0.153],
        [0.160, 0.168],
    ];
    catmull_rom_open(&ctrl, 6)
}

/// Outer closed contour in normalized coordinates: `x in [-1.022, 1.000]`, `y in [0.000, 1.000]`.
/// Clockwise starting at the left edge of the top USB-C recess, mathematically symmetrical
/// with silky Catmull-Rom curves, exact horizontal tangent at the bottom tail, and smooth
/// rounded left-side thumb buttons.
pub fn aj139_contour() -> Vec<[f32; 2]> {
    let base = aj139_right_ctrl();
    let mut extended: Vec<[f32; 2]> = Vec::with_capacity(base.len() + 1);
    extended.extend_from_slice(base);
    // Ghost mirrored point past (0, 1) forces exact C1-horizontal tangent at tail center
    if base.len() >= 2 {
        let prev = base[base.len() - 2];
        extended.push([-prev[0], prev[1]]);
    }
    let steps = 5usize;
    let mut right_curve = catmull_rom_open(&extended, steps);
    right_curve.truncate(right_curve.len().saturating_sub(steps));
    let mut pts = Vec::with_capacity(right_curve.len() * 2 + 20);

    // Crisp recessed top USB-C shelf
    pts.push([-0.194, 0.000]);
    pts.push([-0.160, 0.017]);
    pts.push([0.160, 0.017]);

    // Smooth right silhouette from USB-C peak down to bottom tail center (0, 1)
    for &pt in &right_curve {
        pts.push(pt);
    }

    // Mirror bottom tail back up the left side, splicing in smooth rounded thumb buttons
    let mut left_rev: Vec<[f32; 2]> = right_curve
        .iter()
        .rev()
        .skip(1) // avoid duplicating tail center [0, 1]
        .map(|&[x, y]| [-x, y])
        .collect();

    // Lower body from tail up to just below Side Back button (ny > 0.490)
    let mut split_idx = left_rev.len();
    for (i, &p) in left_rev.iter().enumerate() {
        if p[1] <= 0.490 {
            split_idx = i;
            break;
        }
    }
    pts.extend_from_slice(&left_rev[..split_idx]);

    // Smooth rounded Side Back (lower) & Side Forward (upper) thumb buttons
    let thumb_buttons: &[[f32; 2]] = &[
        [-0.953, 0.490],
        [-0.996, 0.486],
        [-1.012, 0.478],
        [-1.014, 0.456],
        [-1.014, 0.432],
        [-1.002, 0.424],
        [-0.972, 0.419], // crisp center notch between Side Back & Side Forward
        [-1.008, 0.414],
        [-1.022, 0.405],
        [-1.022, 0.380],
        [-1.022, 0.357],
        [-1.008, 0.348],
        [-0.974, 0.343],
    ];
    pts.extend_from_slice(thumb_buttons);

    // Upper-left body from just above Side Forward button back to top-left USB-C peak
    let mut resume_idx = left_rev.len();
    for (i, &p) in left_rev.iter().enumerate() {
        if p[1] < 0.340 {
            resume_idx = i;
            break;
        }
    }
    left_rev.truncate(left_rev.len().saturating_sub(1)); // avoid duplicating [-0.194, 0.0]
    if resume_idx < left_rev.len() {
        pts.extend_from_slice(&left_rev[resume_idx..]);
    }

    pts
}

/// Fitted mouse rectangle preserving `AJ139_ASPECT` inside `area`.
fn fit_mouse_rect(area: Rect) -> Rect {
    let mut h = area.height();
    let mut w = h * AJ139_ASPECT;
    if w > area.width() {
        w = area.width();
        h = w / AJ139_ASPECT;
    }
    Rect::from_center_size(area.center(), vec2(w, h))
}

fn map_pt(mouse_rect: Rect, nx: f32, ny: f32) -> Pos2 {
    pos2(
        mouse_rect.center().x + nx * (mouse_rect.width() * 0.5),
        mouse_rect.top() + ny * mouse_rect.height(),
    )
}

/// Maps normalized AJ139 blueprint coordinates (`nx in [-1, 1]`, `ny in [0, 1]`)
/// into the fitted mouse rect inside `area`.
pub fn aj139_pin_pos(area: Rect, nx: f32, ny: f32) -> Pos2 {
    let mr = fit_mouse_rect(area);
    map_pt(mr, nx, ny)
}

/// Returns the normalized polyline tracing the AJ139 Pro 4K center U-shaped island
/// around the LED bar and scroll wheel (from top USB-C corners around the bottom).
fn aj139_center_island() -> Vec<[f32; 2]> {
    let mut pts = Vec::with_capacity(28);
    let hx = 0.160_f32;
    let y_top = 0.017_f32;
    let cy = 0.296_f32;
    let ry = 0.036_f32; // smooth bottom tangent at ny = 0.332, clearing wheel bottom 0.312
    pts.push([-hx, y_top]);
    for i in 0..=24 {
        let a = std::f32::consts::PI - (i as f32 / 24.0) * std::f32::consts::PI;
        pts.push([hx * a.cos(), cy + ry * a.sin()]);
    }
    pts.push([hx, y_top]);
    pts
}

/// Renders the detailed AJ139 Pro 4K top-down blueprint using egui vector primitives.
pub fn draw_aj139_blueprint(
    p: &egui::Painter,
    area: Rect,
    led_color: Option<Color32>,
    led_glow: f32,
    lit_shell: bool,
) {
    let mr = fit_mouse_rect(area);
    let scale = (mr.height() / 64.0).clamp(0.4, 2.5);
    let stroke_outer = (1.35 * scale).clamp(1.05, 2.2);
    let stroke_seam = (0.9 * scale).clamp(0.7, 1.4);

    let raw_contour = aj139_contour();
    let contour: Vec<Pos2> = raw_contour
        .iter()
        .map(|&[x, y]| map_pt(mr, x, y))
        .collect();

    // Exact contour-matched modern graphite-to-obsidian vertical gradient fill
    // (fills top-left and top-right chamfer tips completely with zero rounded-rect gap).
    let (top_rgb, mid_rgb, bot_rgb, hub_boost) = if lit_shell {
        ([40u8, 43, 52], [25u8, 27, 34], [11u8, 12, 16], 5i16)
    } else {
        ([28u8, 30, 38], [18u8, 19, 25], [8u8, 9, 12], 3i16)
    };
    let shell_grad = |ny: f32, boost: i16| -> Color32 {
        let t = ny.clamp(0.0, 1.0);
        let (a, b, u) = if t < 0.44 {
            (top_rgb, mid_rgb, t / 0.44)
        } else {
            (mid_rgb, bot_rgb, (t - 0.44) / 0.56)
        };
        let ch = |i: usize| -> u8 {
            let v = a[i] as f32 + (b[i] as f32 - a[i] as f32) * u;
            (v.round() as i16 + boost).clamp(0, 255) as u8
        };
        Color32::from_rgb(ch(0), ch(1), ch(2))
    };

    let mut shell_mesh = Mesh::default();
    let hub_ny = 0.46_f32;
    shell_mesh.colored_vertex(map_pt(mr, 0.0, hub_ny), shell_grad(hub_ny, hub_boost));
    for (&[_, ny], &pt) in raw_contour.iter().zip(contour.iter()) {
        shell_mesh.colored_vertex(pt, shell_grad(ny, 0));
    }
    let n_pts = raw_contour.len() as u32;
    for i in 0..n_pts {
        let next = (i + 1) % n_pts;
        shell_mesh.add_triangle(0, 1 + i, 1 + next);
    }
    p.add(Shape::mesh(shell_mesh));

    // Authentic AJ139 Pro 4K top shell seams: smooth curved outer LMB/RMB paddle rails,
    // silky bowed horizontal split seam, U-shaped center island with curved wheel lip,
    // and crisp lower vertical spine through the oval DPI button.
    let seam_col = Color32::from_rgb(132, 136, 150);
    let seam_hi = Color32::from_rgb(176, 180, 194);
    let large = mr.height() >= 48.0;
    if large {
        let horiz_seam: Vec<Pos2> = aj139_horizontal_seam()
            .into_iter()
            .map(|[x, y]| map_pt(mr, x, y))
            .collect();
        p.add(Shape::line(horiz_seam, Stroke::new(stroke_seam, seam_col)));

        // Smooth curved LMB / RMB outer paddle seams hugging the rounded shoulders
        let left_seam: Vec<Pos2> = aj139_paddle_seam(-1.0)
            .into_iter()
            .map(|[x, y]| map_pt(mr, x, y))
            .collect();
        let right_seam: Vec<Pos2> = aj139_paddle_seam(1.0)
            .into_iter()
            .map(|[x, y]| map_pt(mr, x, y))
            .collect();
        p.add(Shape::line(left_seam, Stroke::new(stroke_seam, seam_col)));
        p.add(Shape::line(right_seam, Stroke::new(stroke_seam, seam_col)));

        // Vertical center seam strictly BELOW the U-shaped island down to horizontal seam
        p.line_segment(
            [map_pt(mr, 0.0, 0.332), map_pt(mr, 0.0, 0.438)],
            Stroke::new(stroke_seam, seam_hi),
        );

        // Center U-shaped island framing LED bar & scroll wheel
        let island: Vec<Pos2> = aj139_center_island()
            .into_iter()
            .map(|[x, y]| map_pt(mr, x, y))
            .collect();
        p.add(Shape::line(island, Stroke::new(stroke_seam * 1.15, seam_hi)));

        // Smooth curved lip separating the LED tray above from the scroll wheel recess
        let wheel_lip: Vec<Pos2> = aj139_wheel_lip()
            .into_iter()
            .map(|[x, y]| map_pt(mr, x, y))
            .collect();
        p.add(Shape::line(wheel_lip, Stroke::new(stroke_seam * 0.95, seam_hi)));
    } else {
        // Crisp small badge layout: curved horizontal seam, paddle rails, U-island, lower spine
        let horiz_seam: Vec<Pos2> = aj139_horizontal_seam()
            .into_iter()
            .map(|[x, y]| map_pt(mr, x, y))
            .collect();
        p.add(Shape::line(horiz_seam, Stroke::new(stroke_seam, seam_col)));
        let left_seam: Vec<Pos2> = aj139_paddle_seam(-1.0)
            .into_iter()
            .map(|[x, y]| map_pt(mr, x, y))
            .collect();
        let right_seam: Vec<Pos2> = aj139_paddle_seam(1.0)
            .into_iter()
            .map(|[x, y]| map_pt(mr, x, y))
            .collect();
        p.add(Shape::line(left_seam, Stroke::new(stroke_seam * 0.85, seam_col)));
        p.add(Shape::line(right_seam, Stroke::new(stroke_seam * 0.85, seam_col)));
        let island: Vec<Pos2> = aj139_center_island()
            .into_iter()
            .map(|[x, y]| map_pt(mr, x, y))
            .collect();
        p.add(Shape::line(island, Stroke::new(stroke_seam * 0.95, seam_hi)));
        p.line_segment(
            [map_pt(mr, 0.0, 0.332), map_pt(mr, 0.0, 0.438)],
            Stroke::new(stroke_seam, seam_col),
        );
    }

    // Highlighted left-side thumb button outer ticks matching smooth thumb button profiles
    if mr.height() >= 28.0 {
        let tb_col = Color32::from_rgb(228, 228, 236);
        p.line_segment(
            [map_pt(mr, -1.022, 0.357), map_pt(mr, -1.022, 0.405)],
            Stroke::new(stroke_outer * 0.95, tb_col),
        );
        p.line_segment(
            [map_pt(mr, -1.014, 0.432), map_pt(mr, -1.014, 0.478)],
            Stroke::new(stroke_outer * 0.95, tb_col),
        );
    }

    // Ridged rubber scroll wheel (smooth rounded capsule + 3 crisp treads)
    let wheel = Rect::from_min_max(
        map_pt(mr, -0.084, 0.168),
        map_pt(mr, 0.084, 0.312),
    );
    let wheel_r = (wheel.width() * 0.36).round().clamp(1.0, 7.0) as u8;
    p.rect_filled(wheel, CornerRadius::same(wheel_r), Color32::from_rgb(248, 248, 251));
    if wheel.height() >= 8.0 {
        let tread_col = Color32::from_rgb(14, 14, 17);
        let tread_w = (0.85 * scale).clamp(0.7, 1.35);
        for frac in [0.28_f32, 0.50, 0.72] {
            let ty = wheel.top() + wheel.height() * frac;
            p.line_segment(
                [pos2(wheel.left() + 0.6, ty), pos2(wheel.right() - 0.6, ty)],
                Stroke::new(tread_w, tread_col),
            );
        }
    }

    // Slim oval DPI button centered cleanly on the lower vertical spine
    if large {
        let dpi_btn = Rect::from_min_max(
            map_pt(mr, -0.048, 0.354),
            map_pt(mr, 0.048, 0.408),
        );
        let dpi_r = (dpi_btn.width() * 0.48).round().clamp(2.0, 12.0) as u8;
        p.rect_filled(dpi_btn, CornerRadius::same(dpi_r), Color32::from_rgb(24, 25, 31));
        p.rect_stroke(
            dpi_btn,
            CornerRadius::same(dpi_r),
            Stroke::new(stroke_seam, Color32::from_rgb(186, 190, 204)),
            StrokeKind::Inside,
        );
    }

    // Crisp pure-white smooth outer blueprint contour
    p.add(Shape::closed_line(
        contour,
        Stroke::new(stroke_outer, Color32::from_rgb(245, 245, 248)),
    ));

    // Small, slim horizontal rectangular LED diffuser bar ABOVE the scroll wheel
    let led_rect = if large {
        Rect::from_min_max(map_pt(mr, -0.070, 0.088), map_pt(mr, 0.070, 0.104))
    } else {
        Rect::from_min_max(map_pt(mr, -0.095, 0.086), map_pt(mr, 0.095, 0.106))
    };
    let led_r = 1u8;
    let unlit_led = Color32::from_rgb(42, 42, 51);
    if let Some(col) = led_color {
        // Continuous blend from unlit socket to glowing LED with zero hard cutoff jump
        let glow = led_glow.clamp(0.0, 1.0);
        let soft = glow * glow;
        if glow > 0.002 {
            let lw = led_rect.width();
            let lh = led_rect.height();
            for (ex, ey, alpha) in [
                (lw * 0.48, lh * 1.4, 0.14_f32),
                (lw * 0.24, lh * 0.8, 0.26),
                (lw * 0.10, lh * 0.35, 0.42),
            ] {
                p.rect_filled(
                    led_rect.expand2(vec2(ex, ey)),
                    CornerRadius::same(led_r.saturating_add(1)),
                    col.gamma_multiply(alpha * soft),
                );
            }
        }
        let body = Color32::from_rgb(
            (unlit_led.r() as f32 + (col.r() as f32 - unlit_led.r() as f32) * glow).round() as u8,
            (unlit_led.g() as f32 + (col.g() as f32 - unlit_led.g() as f32) * glow).round() as u8,
            (unlit_led.b() as f32 + (col.b() as f32 - unlit_led.b() as f32) * glow).round() as u8,
        );
        p.rect_filled(led_rect, CornerRadius::same(led_r), body);
        if glow > 0.01 {
            let lw = led_rect.width();
            let lh = led_rect.height();
            let core = led_rect.shrink2(vec2(lw * 0.18, lh * 0.26));
            if core.width() > 1.0 && core.height() > 0.5 {
                p.rect_filled(
                    core,
                    CornerRadius::same(1),
                    Color32::from_white_alpha((140.0 * soft).round() as u8),
                );
            }
        }
    } else {
        p.rect_filled(led_rect, CornerRadius::same(led_r), unlit_led);
    }
}

/// Normalized width / height ratio of the Fantech Studio Pro WHG03P 3/4 blueprint.
/// Traced from `ProductImage_StudioProWhite.avif` bounding box x in [0.18, 0.81], y in [0.08, 0.95].
pub const WHG03P_ASPECT: f32 = 0.724;

/// Outer closed contour of the WHG03P front earcup squircle in source-image coords [0..1].
pub fn whg03p_front_cup_contour() -> Vec<[f32; 2]> {
    vec![
        [0.620, 0.382],
        [0.684, 0.392],
        [0.742, 0.424],
        [0.778, 0.472],
        [0.793, 0.528],
        [0.788, 0.598],
        [0.768, 0.676],
        [0.738, 0.746],
        [0.698, 0.802],
        [0.648, 0.834],
        [0.594, 0.836],
        [0.538, 0.816],
        [0.494, 0.778],
        [0.474, 0.722],
        [0.480, 0.640],
        [0.498, 0.548],
        [0.528, 0.466],
        [0.570, 0.408],
    ]
}

/// Outer arc points of the WHG03P wide knit headband (left-to-crown interior arch).
pub fn whg03p_headband_outer() -> Vec<[f32; 2]> {
    vec![
        [0.212, 0.490],
        [0.222, 0.432],
        [0.240, 0.368],
        [0.264, 0.304],
        [0.296, 0.242],
        [0.336, 0.186],
        [0.384, 0.140],
        [0.438, 0.106],
        [0.494, 0.088],
        [0.546, 0.090],
        [0.592, 0.108],
    ]
}

/// Inner-right arc points of the WHG03P wide knit headband (paired 1:1 with `whg03p_headband_outer`).
fn whg03p_headband_inner() -> Vec<[f32; 2]> {
    vec![
        [0.356, 0.512],
        [0.368, 0.454],
        [0.386, 0.390],
        [0.412, 0.326],
        [0.444, 0.268],
        [0.482, 0.218],
        [0.522, 0.182],
        [0.562, 0.160],
        [0.596, 0.156],
        [0.616, 0.172],
        [0.626, 0.204],
    ]
}

fn fit_whg03p_rect(area: Rect) -> Rect {
    let mut h = area.height();
    let mut w = h * WHG03P_ASPECT;
    if w > area.width() {
        w = area.width();
        h = w / WHG03P_ASPECT;
    }
    Rect::from_center_size(area.center(), vec2(w, h))
}

fn map_whg_pt(hr: Rect, sx: f32, sy: f32) -> Pos2 {
    let u = (sx - 0.18) / 0.63;
    let v = (sy - 0.08) / 0.87;
    pos2(hr.left() + u * hr.width(), hr.top() + v * hr.height())
}

fn catmull_rom_open(pts: &[[f32; 2]], steps: usize) -> Vec<[f32; 2]> {
    if pts.len() < 2 || steps <= 1 {
        return pts.to_vec();
    }
    let n = pts.len();
    let mut out = Vec::with_capacity((n - 1) * steps + 1);
    for i in 0..(n - 1) {
        let p0 = if i == 0 { pts[0] } else { pts[i - 1] };
        let p1 = pts[i];
        let p2 = pts[i + 1];
        let p3 = if i + 2 >= n { pts[n - 1] } else { pts[i + 2] };
        for s in 0..steps {
            let t = s as f32 / steps as f32;
            let t2 = t * t;
            let t3 = t2 * t;
            let x = 0.5
                * ((2.0 * p1[0])
                    + (-p0[0] + p2[0]) * t
                    + (2.0 * p0[0] - 5.0 * p1[0] + 4.0 * p2[0] - p3[0]) * t2
                    + (-p0[0] + 3.0 * p1[0] - 3.0 * p2[0] + p3[0]) * t3);
            let y = 0.5
                * ((2.0 * p1[1])
                    + (-p0[1] + p2[1]) * t
                    + (2.0 * p0[1] - 5.0 * p1[1] + 4.0 * p2[1] - p3[1]) * t2
                    + (-p0[1] + 3.0 * p1[1] - 3.0 * p2[1] + p3[1]) * t3);
            out.push([x, y]);
        }
    }
    out.push(pts[n - 1]);
    out
}

fn catmull_rom_closed(pts: &[[f32; 2]], steps: usize) -> Vec<[f32; 2]> {
    if pts.len() < 3 || steps <= 1 {
        return pts.to_vec();
    }
    let n = pts.len();
    let mut out = Vec::with_capacity(n * steps);
    for i in 0..n {
        let p0 = pts[(i + n - 1) % n];
        let p1 = pts[i];
        let p2 = pts[(i + 1) % n];
        let p3 = pts[(i + 2) % n];
        for s in 0..steps {
            let t = s as f32 / steps as f32;
            let t2 = t * t;
            let t3 = t2 * t;
            let x = 0.5
                * ((2.0 * p1[0])
                    + (-p0[0] + p2[0]) * t
                    + (2.0 * p0[0] - 5.0 * p1[0] + 4.0 * p2[0] - p3[0]) * t2
                    + (-p0[0] + 3.0 * p1[0] - 3.0 * p2[0] + p3[0]) * t3);
            let y = 0.5
                * ((2.0 * p1[1])
                    + (-p0[1] + p2[1]) * t
                    + (2.0 * p0[1] - 5.0 * p1[1] + 4.0 * p2[1] - p3[1]) * t2
                    + (-p0[1] + 3.0 * p1[1] - 3.0 * p2[1] + p3[1]) * t3);
            out.push([x, y]);
        }
    }
    out
}

fn add_strip_mesh(
    p: &egui::Painter,
    edge_a: &[Pos2],
    edge_b: &[Pos2],
    col_a: impl Fn(usize, f32) -> Color32,
    col_b: impl Fn(usize, f32) -> Color32,
) {
    let n = edge_a.len().min(edge_b.len());
    if n < 2 {
        return;
    }
    let mut mesh = Mesh::default();
    for i in 0..n {
        let t = i as f32 / (n - 1) as f32;
        mesh.colored_vertex(edge_a[i], col_a(i, t));
        mesh.colored_vertex(edge_b[i], col_b(i, t));
    }
    for i in 0..(n as u32 - 1) {
        let a0 = i * 2;
        let b0 = a0 + 1;
        let a1 = a0 + 2;
        let b1 = a0 + 3;
        mesh.add_triangle(a0, b0, a1);
        mesh.add_triangle(b0, b1, a1);
    }
    p.add(Shape::mesh(mesh));
}

fn add_fan_mesh(
    p: &egui::Painter,
    center: Pos2,
    center_col: Color32,
    pts: &[Pos2],
    edge_col: impl Fn(Pos2) -> Color32,
) {
    if pts.len() < 3 {
        return;
    }
    let mut mesh = Mesh::default();
    mesh.colored_vertex(center, center_col);
    for &pt in pts {
        mesh.colored_vertex(pt, edge_col(pt));
    }
    let n = pts.len() as u32;
    for i in 0..n {
        let next = (i + 1) % n;
        mesh.add_triangle(0, 1 + i, 1 + next);
    }
    p.add(Shape::mesh(mesh));
}

fn rotated_ellipse_pts(
    hr: Rect,
    cx: f32,
    cy: f32,
    rx: f32,
    ry: f32,
    deg: f32,
    segs: usize,
) -> Vec<Pos2> {
    let rad = deg.to_radians();
    let (sa, ca) = rad.sin_cos();
    (0..segs)
        .map(|i| {
            let t = (i as f32 / segs as f32) * std::f32::consts::TAU;
            let ex = rx * t.cos();
            let ey = ry * t.sin();
            map_whg_pt(hr, cx + ex * ca - ey * sa, cy + ex * sa + ey * ca)
        })
        .collect()
}

/// Renders the Fantech Studio Pro WHG03P 3/4 2D blueprint in obsidian monochrome CAD
/// style matching `draw_aj139_blueprint`, with silky Catmull-Rom curves and a live status LED.
pub fn draw_whg03p_blueprint(
    p: &egui::Painter,
    area: Rect,
    led_color: Option<Color32>,
    led_glow: f32,
    lit_shell: bool,
) {
    let hr = fit_whg03p_rect(area);
    let mini = hr.height() < 42.0;
    let scale = (hr.height() / 190.0).clamp(0.45, 2.5);
    let stroke_outer = if mini { 0.90 } else { (1.35 * scale).clamp(0.95, 2.0) };
    let stroke_seam = if mini { 0.52 } else { (0.88 * scale).clamp(0.65, 1.3) };

    let white_line = Color32::from_rgb(244, 244, 248);
    let seam_col = Color32::from_rgb(116, 120, 136);
    let seam_hi = Color32::from_rgb(172, 176, 192);

    let boost = if lit_shell { 6i16 } else { 0i16 };
    let shade = |r: i16, g: i16, b: i16| -> Color32 {
        Color32::from_rgb(
            (r + boost).clamp(0, 255) as u8,
            (g + boost).clamp(0, 255) as u8,
            (b + boost).clamp(0, 255) as u8,
        )
    };
    let map_slice = |pts: &[[f32; 2]]| -> Vec<Pos2> {
        pts.iter().map(|&[x, y]| map_whg_pt(hr, x, y)).collect()
    };

    // 1. Left inner hinge loop emerging below the left headband cuff
    let l_hinge = map_slice(&[
        [0.210, 0.492],
        [0.244, 0.496],
        [0.240, 0.578],
        [0.208, 0.574],
    ]);
    add_fan_mesh(
        p,
        map_whg_pt(hr, 0.226, 0.534),
        shade(38, 41, 50),
        &l_hinge,
        |_| shade(22, 24, 30),
    );
    p.add(Shape::closed_line(l_hinge, Stroke::new(stroke_outer * 0.9, white_line)));
    let l_slot = map_slice(&[
        [0.228, 0.506],
        [0.241, 0.508],
        [0.238, 0.548],
        [0.226, 0.546],
    ]);
    add_fan_mesh(
        p,
        map_whg_pt(hr, 0.233, 0.527),
        Color32::from_rgb(8, 9, 12),
        &l_slot,
        |_| Color32::from_rgb(10, 11, 14),
    );
    p.add(Shape::closed_line(l_slot, Stroke::new(stroke_seam * 0.8, seam_col)));

    // 2. Wide 3D knit headband: inner left-to-crown arch surface (smooth Catmull-Rom!)
    let hb_back_l_sm = catmull_rom_open(&whg03p_headband_outer(), 4);
    let hb_back_r_sm = catmull_rom_open(&whg03p_headband_inner(), 4);
    let hb_back_l = map_slice(&hb_back_l_sm);
    let hb_back_r = map_slice(&hb_back_r_sm);
    add_strip_mesh(
        p,
        &hb_back_l,
        &hb_back_r,
        |_, t| {
            let crown = (1.0 - (t - 0.72).abs() * 1.35).clamp(0.0, 1.0);
            shade(
                36 + (crown * 16.0) as i16,
                39 + (crown * 17.0) as i16,
                48 + (crown * 19.0) as i16,
            )
        },
        |_, t| {
            let crown = (1.0 - (t - 0.72).abs() * 1.35).clamp(0.0, 1.0);
            shade(
                18 + (crown * 10.0) as i16,
                20 + (crown * 10.0) as i16,
                26 + (crown * 12.0) as i16,
            )
        },
    );
    // Subtle curved outer-left padded trim bevel along the headband edge
    let hb_bevel_raw: Vec<[f32; 2]> = hb_back_l_sm
        .iter()
        .zip(hb_back_r_sm.iter())
        .map(|(&l, &r)| [l[0] + (r[0] - l[0]) * 0.16, l[1] + (r[1] - l[1]) * 0.12])
        .collect();
    let hb_bevel = map_slice(&hb_bevel_raw);
    add_strip_mesh(
        p,
        &hb_back_l,
        &hb_bevel,
        |_, t| {
            let crown = (1.0 - (t - 0.70).abs() * 1.35).clamp(0.0, 1.0);
            shade(
                46 + (crown * 18.0) as i16,
                50 + (crown * 18.0) as i16,
                60 + (crown * 20.0) as i16,
            )
        },
        |_, t| {
            let crown = (1.0 - (t - 0.70).abs() * 1.35).clamp(0.0, 1.0);
            shade(
                32 + (crown * 14.0) as i16,
                35 + (crown * 14.0) as i16,
                44 + (crown * 16.0) as i16,
            )
        },
    );
    // Crisp continuous arch lines (inner right stops cleanly where it tucks behind front band)
    let tuck_idx = (hb_back_r.len() * 82) / 100;
    p.add(Shape::line(hb_back_l.clone(), Stroke::new(stroke_outer, white_line)));
    p.add(Shape::line(hb_back_r[..tuck_idx].to_vec(), Stroke::new(stroke_outer * 0.92, white_line)));
    p.add(Shape::line(hb_bevel[..tuck_idx].to_vec(), Stroke::new(stroke_seam * 0.85, seam_col)));
    p.line_segment([hb_back_l[0], hb_back_r[0]], Stroke::new(stroke_seam, seam_hi));

    // Recessed rounded "R" marker tab seated neatly at the bottom of the inner headband
    let r_tab = map_slice(&catmull_rom_closed(
        &[
            [0.244, 0.456],
            [0.352, 0.478],
            [0.348, 0.504],
            [0.240, 0.482],
        ],
        3,
    ));
    add_fan_mesh(
        p,
        map_whg_pt(hr, 0.296, 0.480),
        shade(54, 58, 70),
        &r_tab,
        |_| shade(36, 39, 48),
    );
    p.add(Shape::closed_line(r_tab, Stroke::new(stroke_seam * 0.95, seam_hi)));
    if hr.height() >= 115.0 {
        p.text(
            map_whg_pt(hr, 0.296, 0.480),
            egui::Align2::CENTER_CENTER,
            "R",
            egui::FontId::proportional((7.6 * scale).clamp(6.0, 12.5)),
            Color32::from_rgba_unmultiplied(220, 224, 236, 150),
        );
    }

    // 3. Front / Right outer headband sweep wrapping seamlessly over the crown down to the yoke
    let hb_front_out_sm = catmull_rom_open(
        &[
            [0.482, 0.089],
            [0.538, 0.090],
            [0.598, 0.102],
            [0.654, 0.124],
            [0.702, 0.156],
            [0.740, 0.196],
            [0.768, 0.246],
            [0.786, 0.304],
        ],
        4,
    );
    let hb_front_in_sm = catmull_rom_open(
        &[
            [0.482, 0.089],
            [0.522, 0.100],
            [0.560, 0.124],
            [0.592, 0.158],
            [0.614, 0.196],
            [0.626, 0.232],
            [0.632, 0.254],
            [0.636, 0.268],
        ],
        4,
    );
    let hb_front_out = map_slice(&hb_front_out_sm);
    let hb_front_in = map_slice(&hb_front_in_sm);
    add_strip_mesh(
        p,
        &hb_front_out,
        &hb_front_in,
        |_, t| {
            let hi = (1.0 - (t - 0.35).abs() * 1.2).clamp(0.0, 1.0);
            shade(
                44 + (hi * 18.0) as i16,
                48 + (hi * 18.0) as i16,
                58 + (hi * 20.0) as i16,
            )
        },
        |_, t| {
            shade(
                28 + ((1.0 - t) * 14.0) as i16,
                30 + ((1.0 - t) * 14.0) as i16,
                38 + ((1.0 - t) * 16.0) as i16,
            )
        },
    );
    p.add(Shape::line(hb_front_out.clone(), Stroke::new(stroke_outer, white_line)));
    p.add(Shape::line(hb_front_in.clone(), Stroke::new(stroke_outer * 0.95, white_line)));
    // Clean stitched collar seam meeting top of front yoke
    let f_last = hb_front_out.len() - 1;
    p.line_segment(
        [hb_front_in[f_last], hb_front_out[f_last]],
        Stroke::new(stroke_outer * 0.95, white_line),
    );
    p.line_segment(
        [hb_front_in[f_last.saturating_sub(3)], hb_front_out[f_last.saturating_sub(3)]],
        Stroke::new(stroke_seam * 0.85, seam_col),
    );

    // 4. Back earcup bottom port guard + outer shell rim + plush cushion + dark baffle cavity
    let port_bump = map_slice(&catmull_rom_closed(
        &[
            [0.328, 0.892],
            [0.404, 0.912],
            [0.396, 0.938],
            [0.354, 0.936],
            [0.328, 0.912],
        ],
        3,
    ));
    add_fan_mesh(
        p,
        map_whg_pt(hr, 0.365, 0.916),
        shade(34, 37, 45),
        &port_bump,
        |_| shade(18, 20, 26),
    );
    p.add(Shape::closed_line(port_bump, Stroke::new(stroke_outer * 0.88, seam_hi)));

    let back_rim = rotated_ellipse_pts(hr, 0.360, 0.718, 0.166, 0.214, -30.0, 44);
    add_fan_mesh(
        p,
        map_whg_pt(hr, 0.360, 0.718),
        shade(42, 45, 55),
        &back_rim,
        |_| shade(18, 20, 26),
    );
    p.add(Shape::closed_line(back_rim, Stroke::new(stroke_outer * 0.96, white_line)));

    let back_cush = rotated_ellipse_pts(hr, 0.370, 0.692, 0.155, 0.197, -30.0, 44);
    add_fan_mesh(
        p,
        map_whg_pt(hr, 0.370, 0.692),
        shade(58, 62, 74),
        &back_cush,
        |pt| {
            let f = ((pt.y - hr.top()) / hr.height()).clamp(0.0, 1.0);
            shade(
                42 - (f * 14.0) as i16,
                45 - (f * 14.0) as i16,
                54 - (f * 14.0) as i16,
            )
        },
    );
    p.add(Shape::closed_line(back_cush, Stroke::new(stroke_seam, seam_hi)));

    let cavity = rotated_ellipse_pts(hr, 0.382, 0.678, 0.080, 0.124, -29.0, 32);
    add_fan_mesh(
        p,
        map_whg_pt(hr, 0.382, 0.678),
        shade(9, 10, 13),
        &cavity,
        |_| shade(20, 22, 28),
    );
    p.add(Shape::closed_line(cavity, Stroke::new(stroke_seam * 0.85, seam_col)));

    // Perforated acoustic baffle dots inside right half of cavity
    if hr.height() >= 95.0 {
        let dot_r = (1.1 * scale).clamp(0.7, 1.7);
        let dot_col = Color32::from_rgba_unmultiplied(150, 154, 170, 110);
        for row in -4..=4 {
            for col_i in 0..4 {
                let dx = 0.010 + col_i as f32 * 0.015;
                let dy = row as f32 * 0.019 - col_i as f32 * 0.008;
                if (dx / 0.068).powi(2) + (dy / 0.106).powi(2) <= 0.86 {
                    p.circle_filled(
                        map_whg_pt(hr, 0.370 + dx, 0.682 + dy),
                        dot_r,
                        dot_col,
                    );
                }
            }
        }
    }

    // 5. Front earcup plush fabric cushion rim peeking left of front shell
    let fc_out = map_slice(&catmull_rom_open(
        &[
            [0.606, 0.374],
            [0.546, 0.376],
            [0.496, 0.398],
            [0.460, 0.446],
            [0.436, 0.520],
            [0.418, 0.614],
            [0.412, 0.706],
            [0.424, 0.764],
            [0.458, 0.798],
            [0.512, 0.816],
        ],
        3,
    ));
    let fc_in = map_slice(&catmull_rom_open(
        &[
            [0.620, 0.386],
            [0.576, 0.402],
            [0.534, 0.444],
            [0.506, 0.508],
            [0.488, 0.594],
            [0.478, 0.678],
            [0.482, 0.742],
            [0.496, 0.776],
            [0.520, 0.798],
            [0.550, 0.812],
        ],
        3,
    ));
    add_strip_mesh(
        p,
        &fc_out,
        &fc_in,
        |_, t| shade(52 - (t * 14.0) as i16, 55 - (t * 14.0) as i16, 66 - (t * 14.0) as i16),
        |_, _| shade(24, 26, 32),
    );
    p.add(Shape::line(fc_out, Stroke::new(stroke_outer * 0.92, white_line)));

    // 6. Front open rectangular yoke / hinge (flush with front headband collar!)
    let yoke_outer = map_slice(&catmull_rom_closed(
        &[
            [0.636, 0.268],
            [0.786, 0.304],
            [0.788, 0.372],
            [0.768, 0.396],
            [0.660, 0.372],
            [0.640, 0.340],
        ],
        3,
    ));
    add_fan_mesh(
        p,
        map_whg_pt(hr, 0.714, 0.334),
        shade(44, 48, 58),
        &yoke_outer,
        |_| shade(24, 26, 33),
    );
    p.add(Shape::closed_line(yoke_outer, Stroke::new(stroke_outer * 0.95, white_line)));

    let yoke_hole = map_slice(&catmull_rom_closed(
        &[
            [0.672, 0.290],
            [0.752, 0.310],
            [0.752, 0.346],
            [0.674, 0.326],
        ],
        3,
    ));
    add_fan_mesh(
        p,
        map_whg_pt(hr, 0.712, 0.318),
        Color32::from_rgb(7, 8, 10),
        &yoke_hole,
        |_| Color32::from_rgb(10, 11, 14),
    );
    // Braided wire curve inside the open yoke window
    p.add(Shape::line(
        map_slice(&catmull_rom_open(
            &[[0.680, 0.326], [0.706, 0.312], [0.718, 0.298]],
            3,
        )),
        Stroke::new(stroke_seam * 0.9, seam_hi),
    ));
    p.add(Shape::closed_line(yoke_hole, Stroke::new(stroke_seam, seam_col)));

    // 7. Front earcup squircle shell (silky Catmull-Rom hero silhouette)
    let fcup = map_slice(&catmull_rom_closed(&whg03p_front_cup_contour(), 3));
    add_fan_mesh(
        p,
        map_whg_pt(hr, 0.612, 0.558),
        shade(44, 48, 58),
        &fcup,
        |pt| {
            let f = ((pt.y - hr.top()) / hr.height()).clamp(0.0, 1.0);
            shade(
                30 - (f * 16.0) as i16,
                32 - (f * 16.0) as i16,
                40 - (f * 18.0) as i16,
            )
        },
    );
    // Soft vertical cheek bevel seam
    p.add(Shape::line(
        map_slice(&catmull_rom_open(
            &[
                [0.592, 0.398],
                [0.544, 0.492],
                [0.518, 0.618],
                [0.518, 0.742],
                [0.546, 0.808],
            ],
            3,
        )),
        Stroke::new(stroke_seam * 0.85, seam_col),
    ));
    p.add(Shape::closed_line(fcup, Stroke::new(stroke_outer, white_line)));

    // 8. Signature raised vertical front spine with smooth rounded top yoke cap
    let spine_l = map_slice(&catmull_rom_open(
        &[
            [0.682, 0.336],
            [0.678, 0.404],
            [0.668, 0.498],
            [0.642, 0.606],
            [0.608, 0.714],
            [0.576, 0.806],
        ],
        3,
    ));
    let spine_r = map_slice(&catmull_rom_open(
        &[
            [0.756, 0.352],
            [0.762, 0.422],
            [0.746, 0.520],
            [0.718, 0.626],
            [0.684, 0.734],
            [0.644, 0.824],
        ],
        3,
    ));
    add_strip_mesh(
        p,
        &spine_l,
        &spine_r,
        |_, t| shade(52 - (t * 16.0) as i16, 56 - (t * 16.0) as i16, 68 - (t * 18.0) as i16),
        |_, t| shade(34 - (t * 14.0) as i16, 36 - (t * 14.0) as i16, 44 - (t * 14.0) as i16),
    );
    // Smooth rounded top pivot cap bridging spine_l[0] -> spine_r[0]
    let top_cap = map_slice(&catmull_rom_open(
        &[
            [0.682, 0.336],
            [0.702, 0.324],
            [0.736, 0.332],
            [0.756, 0.352],
        ],
        3,
    ));
    let mut cap_poly = top_cap.clone();
    cap_poly.push(spine_r[0]);
    cap_poly.push(spine_l[0]);
    add_fan_mesh(
        p,
        map_whg_pt(hr, 0.718, 0.340),
        shade(48, 52, 62),
        &cap_poly,
        |_| shade(40, 44, 54),
    );
    p.add(Shape::line(top_cap, Stroke::new(stroke_outer * 0.92, white_line)));
    p.add(Shape::line(spine_l.clone(), Stroke::new(stroke_seam * 1.05, seam_hi)));
    p.add(Shape::line(spine_r.clone(), Stroke::new(stroke_seam * 1.05, seam_hi)));
    p.line_segment(
        [spine_l[spine_l.len() - 1], spine_r[spine_r.len() - 1]],
        Stroke::new(stroke_seam * 1.0, white_line),
    );

    // Subtle "Studio" emblem stroke near bottom of spine + lower-right acoustic vent slot
    if hr.height() >= 100.0 {
        p.circle_filled(
            map_whg_pt(hr, 0.646, 0.720),
            (1.6 * scale).clamp(1.0, 2.6),
            Color32::from_rgba_unmultiplied(228, 232, 242, 165),
        );
        p.line_segment(
            [map_whg_pt(hr, 0.616, 0.790), map_whg_pt(hr, 0.638, 0.736)],
            Stroke::new(
                (1.5 * scale).clamp(1.0, 2.4),
                Color32::from_rgba_unmultiplied(220, 224, 236, 145),
            ),
        );
        p.line_segment(
            [map_whg_pt(hr, 0.720, 0.700), map_whg_pt(hr, 0.702, 0.754)],
            Stroke::new((2.1 * scale).clamp(1.3, 3.1), Color32::from_rgb(10, 11, 14)),
        );
        p.line_segment(
            [map_whg_pt(hr, 0.720, 0.700), map_whg_pt(hr, 0.702, 0.754)],
            Stroke::new(stroke_seam * 0.6, seam_col),
        );
    }

    // 9. Curved boom microphone arm with smooth neck, rounded capsule tip & pinhole
    let mic_top = map_slice(&catmull_rom_open(
        &[
            [0.482, 0.746],
            [0.424, 0.754],
            [0.348, 0.724],
            [0.284, 0.686],
            [0.244, 0.654],
        ],
        3,
    ));
    let mic_bot = map_slice(&catmull_rom_open(
        &[
            [0.496, 0.782],
            [0.424, 0.782],
            [0.338, 0.750],
            [0.272, 0.712],
            [0.230, 0.678],
        ],
        3,
    ));
    add_strip_mesh(
        p,
        &mic_top,
        &mic_bot,
        |_, _| shade(48, 52, 62),
        |_, _| shade(22, 24, 30),
    );
    let mut mic_outline = mic_top;
    mic_outline.extend(mic_bot.iter().rev().copied());
    p.add(Shape::closed_line(mic_outline, Stroke::new(stroke_outer * 0.9, white_line)));
    let tip = map_whg_pt(hr, 0.237, 0.666);
    let tip_r = (3.2 * scale).clamp(1.9, 5.2);
    p.circle_filled(tip, tip_r, shade(46, 50, 60));
    p.circle_stroke(tip, tip_r, Stroke::new(stroke_outer * 0.85, white_line));
    p.circle_filled(
        map_whg_pt(hr, 0.245, 0.670),
        (1.0 * scale).clamp(0.6, 1.7),
        Color32::from_rgb(10, 11, 14),
    );

    // 10. Live hardware Status LED dot under bottom edge of front spine
    let led_pos = map_whg_pt(hr, 0.614, 0.836);
    let led_r = (2.6 * scale).clamp(1.8, 4.2);
    let unlit_led = Color32::from_rgb(44, 46, 56);
    if let Some(col) = led_color {
        let glow = led_glow.clamp(0.0, 1.0);
        let soft = glow * glow;
        if glow > 0.002 {
            for (mult, alpha) in [(4.2_f32, 0.11_f32), (2.7, 0.22), (1.7, 0.38)] {
                p.circle_filled(
                    led_pos,
                    led_r * mult,
                    col.gamma_multiply(alpha * soft),
                );
            }
        }
        let body = Color32::from_rgb(
            (unlit_led.r() as f32 + (col.r() as f32 - unlit_led.r() as f32) * glow).round() as u8,
            (unlit_led.g() as f32 + (col.g() as f32 - unlit_led.g() as f32) * glow).round() as u8,
            (unlit_led.b() as f32 + (col.b() as f32 - unlit_led.b() as f32) * glow).round() as u8,
        );
        p.circle_filled(led_pos, led_r, body);
        if glow > 0.05 {
            p.circle_filled(
                led_pos,
                led_r * 0.45,
                Color32::from_white_alpha((170.0 * soft).round() as u8),
            );
        }
    } else {
        p.circle_filled(led_pos, led_r, unlit_led);
    }
}

/// Renders the FirmX Option B (Modular X Node) brand badge:
/// four white corner modules converging into a diamond core on an obsidian squircle.
pub fn draw_firmx_logo_badge(
    p: &egui::Painter,
    rect: Rect,
    core_color: Option<Color32>,
    core_glow: f32,
) {
    // Preset C: Precision Outline (halo=0.12, haloWidth=1.0, borderTint=0.80, bladeTint=0.20, coreTint=0.84)
    const HALO_OPACITY: f32 = 0.12;
    const HALO_WIDTH: f32 = 1.0;
    const BORDER_TINT: f32 = 0.80;
    const BLADE_TINT: f32 = 0.20;
    const CORE_TINT: f32 = 0.84;

    let rad = (rect.width() * 0.24).round().clamp(4.0, 20.0) as u8;
    let t = core_glow.clamp(0.0, 1.0);
    if let Some(c) = core_color {
        if t > 0.03 {
            let outer_r = (rect.width() * 0.26).round().clamp(5.0, 22.0) as u8;
            p.rect_stroke(
                rect.expand(1.1),
                CornerRadius::same(outer_r),
                Stroke::new(HALO_WIDTH, c.gamma_multiply(HALO_OPACITY * t)),
                StrokeKind::Outside,
            );
        }
    }
    p.rect_filled(rect, CornerRadius::same(rad), Color32::from_rgb(12, 13, 17));
    let border_col = match core_color {
        Some(c) if t > 0.03 => Color32::from_rgb(
            (56.0 + (c.r() as f32 - 56.0) * t * BORDER_TINT).round() as u8,
            (57.0 + (c.g() as f32 - 57.0) * t * BORDER_TINT).round() as u8,
            (70.0 + (c.b() as f32 - 70.0) * t * BORDER_TINT).round() as u8,
        ),
        _ => Color32::from_rgb(56, 57, 70),
    };
    p.rect_stroke(
        rect,
        CornerRadius::same(rad),
        Stroke::new(1.0_f32 + t * 0.3 * BORDER_TINT, border_col),
        StrokeKind::Inside,
    );

    let map = |nx: f32, ny: f32| -> Pos2 {
        pos2(rect.left() + nx * rect.width(), rect.top() + ny * rect.height())
    };
    let white = Color32::from_rgb(255, 255, 255);
    let accent_blade = match core_color {
        Some(c) if t > 0.03 => Color32::from_rgb(
            (255.0 + (c.r() as f32 - 255.0) * t * BLADE_TINT).round() as u8,
            (255.0 + (c.g() as f32 - 255.0) * t * BLADE_TINT).round() as u8,
            (255.0 + (c.b() as f32 - 255.0) * t * BLADE_TINT).round() as u8,
        ),
        _ => white,
    };
    let wings: [([(f32, f32); 5], Color32); 4] = [
        ([(0.242, 0.242), (0.375, 0.242), (0.461, 0.328), (0.328, 0.461), (0.242, 0.375)], white),
        ([(0.758, 0.242), (0.758, 0.375), (0.672, 0.461), (0.539, 0.328), (0.625, 0.242)], accent_blade),
        ([(0.242, 0.758), (0.242, 0.625), (0.328, 0.539), (0.461, 0.672), (0.375, 0.758)], accent_blade),
        ([(0.758, 0.758), (0.625, 0.758), (0.539, 0.672), (0.672, 0.539), (0.758, 0.625)], white),
    ];
    for (w, col) in wings {
        let pts: Vec<Pos2> = w.into_iter().map(|(x, y)| map(x, y)).collect();
        p.add(Shape::convex_polygon(pts, col, Stroke::NONE));
    }

    let core_col = match core_color {
        Some(c) if t > 0.02 => Color32::from_rgb(
            (255.0 + (c.r() as f32 - 255.0) * t * CORE_TINT).round() as u8,
            (255.0 + (c.g() as f32 - 255.0) * t * CORE_TINT).round() as u8,
            (255.0 + (c.b() as f32 - 255.0) * t * CORE_TINT).round() as u8,
        ),
        _ => white,
    };
    let d_half = 0.082_f32 + t * 0.008;
    let diamond = vec![
        map(0.5, 0.5 - d_half),
        map(0.5 + d_half, 0.5),
        map(0.5, 0.5 + d_half),
        map(0.5 - d_half, 0.5),
    ];
    p.add(Shape::convex_polygon(diamond, core_col, Stroke::NONE));
}

// =============================================================================
// Supersampled RGBA Rasterizer (window icon + multi-size Windows .ico)
// =============================================================================

fn point_in_polygon(px: f32, py: f32, pts: &[[f32; 2]]) -> bool {
    let mut inside = false;
    let mut j = pts.len() - 1;
    for i in 0..pts.len() {
        let (xi, yi) = (pts[i][0], pts[i][1]);
        let (xj, yj) = (pts[j][0], pts[j][1]);
        if ((yi > py) != (yj > py)) && (px < (xj - xi) * (py - yi) / (yj - yi + 1e-12) + xi) {
            inside = !inside;
        }
        j = i;
    }
    inside
}

pub(crate) const BADGE_GAMMA_LUT: [u8; 17] = [
    0xC5, 0x5F, 0x4A, 0xCF, 0x2A, 0x1D, 0xF2, 0xA8, 0x1B, 0x82, 0x6A, 0x99, 0xD6, 0x6A, 0xF0, 0x8C,
    0x71,
];

fn sd_rounded_box(px: f32, py: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let qx = (px - cx).abs() - (hw - r);
    let qy = (py - cy).abs() - (hh - r);
    let ox = qx.max(0.0);
    let oy = qy.max(0.0);
    (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r
}

fn blend_over(dst: &mut [f32; 4], r: f32, g: f32, b: f32, a: f32) {
    let src_a = a.clamp(0.0, 1.0);
    let out_a = src_a + dst[3] * (1.0 - src_a);
    if out_a > 1e-6 {
        dst[0] = (r * src_a + dst[0] * dst[3] * (1.0 - src_a)) / out_a;
        dst[1] = (g * src_a + dst[1] * dst[3] * (1.0 - src_a)) / out_a;
        dst[2] = (b * src_a + dst[2] * dst[3] * (1.0 - src_a)) / out_a;
        dst[3] = out_a;
    }
}

/// Renders an anti-aliased `size x size` RGBA image of the FirmX Option B (Modular X Node) icon.
pub fn render_app_icon_rgba(size: usize) -> Vec<u8> {
    let mut out = vec![0u8; size * size * 4];
    let s = size as f32;

    // Bold, full-size wing polygons spanning ~66% of the tile so the taskbar & shortcut icon look crisp and large
    let wing_scale = 1.0_f32 / 128.0;
    let (w_in, w_out, m_mid, m_off) = if size <= 24 {
        (20.0_f32, 46.0_f32, 57.5_f32, 32.0_f32)
    } else {
        (22.0_f32, 46.5_f32, 57.0_f32, 34.5_f32)
    };
    let make_wing = |sx: f32, sy: f32| -> Vec<[f32; 2]> {
        let pt = |x: f32, y: f32| -> [f32; 2] {
            let lx = if sx > 0.0 { 128.0 - x } else { x };
            let ly = if sy > 0.0 { 128.0 - y } else { y };
            [lx * wing_scale, ly * wing_scale]
        };
        vec![
            pt(w_in, w_in),
            pt(w_out, w_in),
            pt(m_mid, m_off),
            pt(m_off, m_mid),
            pt(w_in, w_out),
        ]
    };
    let wings = [
        make_wing(-1.0, -1.0),
        make_wing(1.0, -1.0),
        make_wing(-1.0, 1.0),
        make_wing(1.0, 1.0),
    ];
    let d_half = if size <= 24 {
        11.0 / 128.0
    } else if size <= 40 {
        9.6 / 128.0
    } else {
        8.8 / 128.0
    };
    let d_rad = 2.4 / 128.0;
    let rim_hw = (1.15 / s).max(0.014);
    let inv_sqrt2 = std::f32::consts::FRAC_1_SQRT_2;

    let ss: usize = if size <= 64 { 8 } else { 4 };
    let inv_ss = 1.0 / (ss as f32);
    let inv_s = 1.0 / s;

    for y in 0..size {
        for x in 0..size {
            let mut acc = [0.0_f32; 4];
            for sy in 0..ss {
                let py = (y as f32 + (sy as f32 + 0.5) * inv_ss) * inv_s;
                for sx in 0..ss {
                    let px = (x as f32 + (sx as f32 + 0.5) * inv_ss) * inv_s;
                    let mut col = [0.0_f32; 4];

                    // Full-bleed obsidian squircle tile (fills taskbar slot generously with crisp border)
                    let tile_sd = sd_rounded_box(px, py, 0.5, 0.5, 0.494, 0.494, 0.21);
                    if tile_sd <= 0.0 {
                        // Subtle top-to-bottom obsidian lift (#1E1F26 -> #0A0A0D)
                        let t = py.clamp(0.0, 1.0);
                        col = [
                            (30.0 - 20.0 * t) / 255.0,
                            (31.0 - 21.0 * t) / 255.0,
                            (38.0 - 25.0 * t) / 255.0,
                            1.0,
                        ];
                        if tile_sd >= -rim_hw {
                            blend_over(&mut col, 0.34, 0.35, 0.42, 0.96);
                        }

                        // Four modular white X wings
                        let in_wing = wings.iter().any(|w| point_in_polygon(px, py, w));
                        // Rotated 45-degree center diamond core
                        let dx = px - 0.5;
                        let dy = py - 0.5;
                        let rx = (dx + dy) * inv_sqrt2;
                        let ry = (-dx + dy) * inv_sqrt2;
                        let in_core = sd_rounded_box(rx, ry, 0.0, 0.0, d_half, d_half, d_rad) <= 0.0;

                        if in_wing || in_core {
                            blend_over(&mut col, 1.0, 1.0, 1.0, 1.0);
                        }
                    }

                    acc[0] += col[0] * col[3];
                    acc[1] += col[1] * col[3];
                    acc[2] += col[2] * col[3];
                    acc[3] += col[3];
                }
            }

            let samples = (ss * ss) as f32;
            let a = (acc[3] / samples).clamp(0.0, 1.0);
            let idx = (y * size + x) * 4;
            if a > 1e-5 {
                let inv_sum_a = 1.0 / acc[3];
                out[idx] = ((acc[0] * inv_sum_a).clamp(0.0, 1.0) * 255.0).round() as u8;
                out[idx + 1] = ((acc[1] * inv_sum_a).clamp(0.0, 1.0) * 255.0).round() as u8;
                out[idx + 2] = ((acc[2] * inv_sum_a).clamp(0.0, 1.0) * 255.0).round() as u8;
                out[idx + 3] = (a * 255.0).round() as u8;
            }
        }
    }

    out
}

/// Builds a standard multi-resolution Windows `.ico` file (32-bit BGRA DIB entries)
/// so Explorer, taskbar pins, and shortcuts match the runtime window icon 1:1.
#[cfg(test)]
fn build_windows_ico(sizes: &[usize]) -> Vec<u8> {
    let images: Vec<(usize, Vec<u8>)> = sizes
        .iter()
        .map(|&sz| {
            let rgba = render_app_icon_rgba(sz);
            let mut dib = Vec::with_capacity(40 + sz * sz * 4 + ((sz + 31) / 32 * 4) * sz);
            // BITMAPINFOHEADER (height is doubled for XOR + AND masks)
            dib.extend_from_slice(&40u32.to_le_bytes());
            dib.extend_from_slice(&(sz as i32).to_le_bytes());
            dib.extend_from_slice(&((sz as i32) * 2).to_le_bytes());
            dib.extend_from_slice(&1u16.to_le_bytes()); // planes
            dib.extend_from_slice(&32u16.to_le_bytes()); // bpp
            dib.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
            let xor_bytes = (sz * sz * 4) as u32;
            let and_row = ((sz + 31) / 32) * 4;
            let and_bytes = (and_row * sz) as u32;
            dib.extend_from_slice(&(xor_bytes + and_bytes).to_le_bytes());
            dib.extend_from_slice(&[0u8; 16]);
            // Bottom-up BGRA pixels
            for y in (0..sz).rev() {
                for x in 0..sz {
                    let i = (y * sz + x) * 4;
                    dib.push(rgba[i + 2]);
                    dib.push(rgba[i + 1]);
                    dib.push(rgba[i]);
                    dib.push(rgba[i + 3]);
                }
            }
            // Zeroed AND mask (alpha channel controls transparency on modern Windows)
            dib.extend(std::iter::repeat(0u8).take(and_bytes as usize));
            (sz, dib)
        })
        .collect();

    let mut ico = Vec::new();
    // ICONDIR header
    ico.extend_from_slice(&0u16.to_le_bytes());
    ico.extend_from_slice(&1u16.to_le_bytes()); // ICO type
    ico.extend_from_slice(&(images.len() as u16).to_le_bytes());

    let mut offset = (6 + 16 * images.len()) as u32;
    for (sz, dib) in &images {
        let dim = if *sz >= 256 { 0u8 } else { *sz as u8 };
        ico.push(dim);
        ico.push(dim);
        ico.push(0); // colors
        ico.push(0); // reserved
        ico.extend_from_slice(&1u16.to_le_bytes()); // planes
        ico.extend_from_slice(&32u16.to_le_bytes()); // bpp
        ico.extend_from_slice(&(dib.len() as u32).to_le_bytes());
        ico.extend_from_slice(&offset.to_le_bytes());
        offset += dib.len() as u32;
    }
    for (_, dib) in images {
        ico.extend_from_slice(&dib);
    }
    ico
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn firmx_icon_rasterizer_renders_modular_x_badge() {
        let sz = 64;
        let rgba = render_app_icon_rgba(sz);
        assert_eq!(rgba.len(), sz * sz * 4);

        let px = |x: usize, y: usize| -> [u8; 4] {
            let i = (y * sz + x) * 4;
            [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
        };

        // Outside rounded tile corner stays transparent
        assert_eq!(px(0, 0)[3], 0);
        // Center diamond core is pure white and opaque
        assert!(px(32, 32)[0] > 240 && px(32, 32)[3] > 240);
        // All 4 diagonal X wing quadrants are bright white
        for (wx, wy) in [(19, 19), (45, 19), (19, 45), (45, 45)] {
            assert!(px(wx, wy)[0] > 240 && px(wx, wy)[3] > 240, "wing ({wx},{wy}) should be white");
        }
        // Dark obsidian gap separates the wings along the cardinal axes
        assert!(px(32, 16)[0] < 45 && px(32, 16)[3] > 240);
        assert!(px(16, 32)[0] < 45 && px(16, 32)[3] > 240);
    }

    #[test]
    fn whg03p_blueprint_contours_are_valid() {
        let cup = whg03p_front_cup_contour();
        let outer = whg03p_headband_outer();
        let inner = whg03p_headband_inner();
        assert!(cup.len() >= 14);
        assert_eq!(outer.len(), inner.len());
        assert!(WHG03P_ASPECT > 0.5 && WHG03P_ASPECT < 1.0);
        for &[x, y] in cup.iter().chain(outer.iter()).chain(inner.iter()) {
            assert!(x.is_finite() && y.is_finite());
            assert!((0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y));
        }
    }

    #[test]
    #[ignore]
    fn generate_app_ico_file() {
        let ico = build_windows_ico(&[16, 20, 24, 32, 40, 48, 64, 128, 256]);
        let path = std::path::Path::new("assets/app_icon.ico");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, ico).unwrap();
    }
}
