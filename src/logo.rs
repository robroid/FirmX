//! Single source of truth for the Ajazz AJ139 Pro 4K top-down blueprint logo.
//! Precision CAD wireframe with exact contour-matched obsidian-graphite shell
//! fill, small slim rectangular LED bar above the scroll wheel (zero vertical
//! line above wheel), clean floating ridged scroll wheel, lower horizontal seam,
//! and vertical seam below the scroll wheel with the DPI button mounted on it.

use eframe::egui::{self, pos2, vec2, Color32, CornerRadius, Mesh, Pos2, Rect, Shape, Stroke, StrokeKind};

/// Normalized width / height ratio measured directly from the AJ139 Pro 4K blueprint.
pub const AJ139_ASPECT: f32 = 0.5032;

/// Outer closed contour in normalized coordinates: `x in [-1.02, 1.00]`, `y in [0.00, 1.00]`.
/// Clockwise starting at the left side of the top USB-C recess.
pub fn aj139_contour() -> Vec<[f32; 2]> {
    vec![
        // Top USB-C notch (recessed flat shelf across x = -0.16..+0.16)
        [-0.192, 0.000],
        [-0.162, 0.014],
        [0.162, 0.014],
        [0.192, 0.000],
        // Front right curve (symmetrical)
        [0.396, 0.019],
        [0.583, 0.042],
        [0.753, 0.064],
        [0.847, 0.083],
        [0.881, 0.096],
        // Subtle outer LMB/RMB chamfer step (right)
        [0.922, 0.104],
        [0.949, 0.125],
        // Right side upper straight -> gentle ergonomic waist -> rear hump -> tail
        [0.974, 0.167],
        [0.983, 0.220],
        [0.983, 0.292],
        [0.974, 0.350],
        [0.957, 0.417],
        [0.949, 0.458],
        [0.949, 0.542],
        [0.966, 0.583],
        [0.983, 0.625],
        [0.996, 0.675],
        [1.000, 0.725],
        [0.992, 0.768],
        [0.970, 0.798],
        [0.923, 0.833],
        [0.847, 0.875],
        [0.728, 0.917],
        [0.532, 0.958],
        [0.295, 0.988],
        [0.080, 0.998],
        [0.000, 1.000],
        [-0.080, 0.998],
        [-0.295, 0.988],
        [-0.540, 0.958],
        [-0.728, 0.917],
        [-0.838, 0.875],
        [-0.923, 0.833],
        [-0.966, 0.792],
        [-0.992, 0.764],
        [-1.000, 0.725],
        [-0.996, 0.675],
        [-0.983, 0.625],
        [-0.966, 0.583],
        [-0.957, 0.542],
        [-0.949, 0.458],
        // Left side thumb buttons: Side Back (lower) & Side Forward (upper) with crisp notch
        [-0.972, 0.450],
        [-1.012, 0.444],
        [-1.012, 0.394],
        [-0.976, 0.388],
        [-1.020, 0.380],
        [-1.020, 0.318],
        [-0.983, 0.310],
        // Left side upper straight back toward front left chamfer
        [-0.983, 0.220],
        [-0.974, 0.167],
        [-0.957, 0.125],
        [-0.922, 0.104],
        [-0.881, 0.096],
        [-0.847, 0.083],
        [-0.753, 0.064],
        [-0.583, 0.042],
        [-0.396, 0.019],
    ]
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
    let mut pts = Vec::with_capacity(17);
    let hx = 0.162_f32;
    let y_top = 0.014_f32;
    let cy = 0.294_f32;
    let ry = 0.036_f32; // bottom tangent at ny = 0.330, clearing wheel bottom 0.312
    pts.push([-hx, y_top]);
    for i in 0..=12 {
        let a = std::f32::consts::PI - (i as f32 / 12.0) * std::f32::consts::PI;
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

    // Authentic AJ139 Pro 4K top shell seams traced from the user's reference sketch:
    // outer straight LMB/RMB paddle bevels (nx = +-0.855), center U-shaped island around
    // LED bar + scroll wheel, subtle curved wheel lip above wheel, lower vertical spine,
    // and horizontal trigger split seam.
    let seam_col = Color32::from_rgb(132, 136, 150);
    let seam_hi = Color32::from_rgb(176, 180, 194);
    let large = mr.height() >= 48.0;
    if large {
        let horiz_seam = vec![
            map_pt(mr, -0.94, 0.410),
            map_pt(mr, -0.48, 0.420),
            map_pt(mr, 0.0, 0.422),
            map_pt(mr, 0.48, 0.420),
            map_pt(mr, 0.94, 0.410),
        ];
        p.add(Shape::line(horiz_seam, Stroke::new(stroke_seam, seam_col)));

        // Outer straight vertical LMB / RMB paddle seams
        p.line_segment(
            [map_pt(mr, -0.855, 0.088), map_pt(mr, -0.855, 0.412)],
            Stroke::new(stroke_seam, seam_col),
        );
        p.line_segment(
            [map_pt(mr, 0.855, 0.088), map_pt(mr, 0.855, 0.412)],
            Stroke::new(stroke_seam, seam_col),
        );

        // Vertical center seam strictly BELOW the U-shaped island down to horizontal seam
        p.line_segment(
            [map_pt(mr, 0.0, 0.330), map_pt(mr, 0.0, 0.422)],
            Stroke::new(stroke_seam, seam_hi),
        );

        // Center U-shaped island framing LED bar & scroll wheel
        let island: Vec<Pos2> = aj139_center_island()
            .into_iter()
            .map(|[x, y]| map_pt(mr, x, y))
            .collect();
        p.add(Shape::line(island, Stroke::new(stroke_seam * 1.15, seam_hi)));

        // Subtle curved lip separating the LED tray above from the scroll wheel recess
        let wheel_lip = vec![
            map_pt(mr, -0.145, 0.162),
            map_pt(mr, -0.075, 0.152),
            map_pt(mr, 0.0, 0.148),
            map_pt(mr, 0.075, 0.152),
            map_pt(mr, 0.145, 0.162),
        ];
        p.add(Shape::line(wheel_lip, Stroke::new(stroke_seam * 0.95, seam_hi)));
    } else {
        // Crisp small badge layout: outer paddle ticks, U-island, horizontal seam, lower spine
        p.line_segment(
            [map_pt(mr, -0.92, 0.414), map_pt(mr, 0.92, 0.414)],
            Stroke::new(stroke_seam, seam_col),
        );
        p.line_segment(
            [map_pt(mr, -0.855, 0.095), map_pt(mr, -0.855, 0.414)],
            Stroke::new(stroke_seam * 0.85, seam_col),
        );
        p.line_segment(
            [map_pt(mr, 0.855, 0.095), map_pt(mr, 0.855, 0.414)],
            Stroke::new(stroke_seam * 0.85, seam_col),
        );
        let island: Vec<Pos2> = aj139_center_island()
            .into_iter()
            .map(|[x, y]| map_pt(mr, x, y))
            .collect();
        p.add(Shape::line(island, Stroke::new(stroke_seam * 0.95, seam_hi)));
        p.line_segment(
            [map_pt(mr, 0.0, 0.330), map_pt(mr, 0.0, 0.414)],
            Stroke::new(stroke_seam, seam_col),
        );
    }

    // Highlighted left-side thumb button outer ticks
    if mr.height() >= 28.0 {
        let tb_col = Color32::from_rgb(220, 220, 228);
        p.line_segment(
            [map_pt(mr, -1.02, 0.320), map_pt(mr, -1.02, 0.378)],
            Stroke::new(stroke_outer * 0.95, tb_col),
        );
        p.line_segment(
            [map_pt(mr, -1.012, 0.396), map_pt(mr, -1.012, 0.442)],
            Stroke::new(stroke_outer * 0.95, tb_col),
        );
    }

    // Ridged rubber scroll wheel (crisp white rectangle with subtle rounded corners + 3 treads)
    let wheel = Rect::from_min_max(
        map_pt(mr, -0.088, 0.165),
        map_pt(mr, 0.088, 0.312),
    );
    let wheel_r = (wheel.width() * 0.34).round().clamp(1.0, 6.0) as u8;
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

    // Slim pill/oval DPI button placed directly ON the vertical seam below the U-island
    if large {
        let dpi_btn = Rect::from_min_max(
            map_pt(mr, -0.050, 0.350),
            map_pt(mr, 0.050, 0.400),
        );
        let dpi_r = (dpi_btn.width() * 0.45).round().clamp(2.0, 12.0) as u8;
        p.rect_filled(dpi_btn, CornerRadius::same(dpi_r), Color32::from_rgb(24, 25, 31));
        p.rect_stroke(
            dpi_btn,
            CornerRadius::same(dpi_r),
            Stroke::new(stroke_seam, Color32::from_rgb(186, 190, 204)),
            StrokeKind::Inside,
        );
    }

    // Crisp pure-white outer blueprint contour
    p.add(Shape::closed_line(
        contour,
        Stroke::new(stroke_outer, Color32::from_rgb(245, 245, 248)),
    ));

    // Small, slim horizontal rectangular LED diffuser bar ABOVE the scroll wheel
    // (zero vertical straight line above the scroll wheel)
    let led_rect = if large {
        Rect::from_min_max(map_pt(mr, -0.072, 0.090), map_pt(mr, 0.072, 0.104))
    } else {
        Rect::from_min_max(map_pt(mr, -0.095, 0.088), map_pt(mr, 0.095, 0.106))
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

/// Renders the FirmX Option B (Modular X Node) brand badge:
/// four white corner modules converging into a diamond core on an obsidian squircle.
pub fn draw_firmx_logo_badge(
    p: &egui::Painter,
    rect: Rect,
    core_color: Option<Color32>,
    core_glow: f32,
) {
    let rad = (rect.width() * 0.24).round().clamp(4.0, 20.0) as u8;
    p.rect_filled(rect, CornerRadius::same(rad), Color32::from_rgb(12, 13, 17));
    p.rect_stroke(
        rect,
        CornerRadius::same(rad),
        Stroke::new(1.0_f32, Color32::from_rgb(56, 57, 70)),
        StrokeKind::Inside,
    );

    let map = |nx: f32, ny: f32| -> Pos2 {
        pos2(rect.left() + nx * rect.width(), rect.top() + ny * rect.height())
    };
    let white = Color32::from_rgb(255, 255, 255);
    let wings: [[(f32, f32); 5]; 4] = [
        // Top-left module
        [(0.242, 0.242), (0.375, 0.242), (0.461, 0.328), (0.328, 0.461), (0.242, 0.375)],
        // Top-right module
        [(0.758, 0.242), (0.758, 0.375), (0.672, 0.461), (0.539, 0.328), (0.625, 0.242)],
        // Bottom-left module
        [(0.242, 0.758), (0.242, 0.625), (0.328, 0.539), (0.461, 0.672), (0.375, 0.758)],
        // Bottom-right module
        [(0.758, 0.758), (0.625, 0.758), (0.539, 0.672), (0.672, 0.539), (0.758, 0.625)],
    ];
    for w in wings {
        let pts: Vec<Pos2> = w.into_iter().map(|(x, y)| map(x, y)).collect();
        p.add(Shape::convex_polygon(pts, white, Stroke::NONE));
    }

    // Center diamond core (subtly glows with live LED color when online, white otherwise)
    let core_col = match core_color {
        Some(c) if core_glow > 0.02 => {
            let t = core_glow.clamp(0.0, 1.0);
            Color32::from_rgb(
                (255.0 + (c.r() as f32 - 255.0) * t * 0.78).round() as u8,
                (255.0 + (c.g() as f32 - 255.0) * t * 0.78).round() as u8,
                (255.0 + (c.b() as f32 - 255.0) * t * 0.78).round() as u8,
            )
        }
        _ => white,
    };
    let d_half = 0.082_f32;
    let diamond = vec![
        map(0.5, 0.5 - d_half),
        map(0.5 + d_half, 0.5),
        map(0.5, 0.5 + d_half),
        map(0.5 - d_half, 0.5),
    ];
    if let Some(c) = core_color {
        let t = core_glow.clamp(0.0, 1.0);
        if t > 0.05 {
            p.circle_filled(map(0.5, 0.5), rect.width() * 0.14, c.gamma_multiply(0.24 * t * t));
        }
    }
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
    #[ignore]
    fn generate_app_ico_file() {
        let ico = build_windows_ico(&[16, 20, 24, 32, 40, 48, 64, 128, 256]);
        let path = std::path::Path::new("assets/app_icon.ico");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, ico).unwrap();
    }
}
