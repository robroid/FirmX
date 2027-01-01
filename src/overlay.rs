//! Native Win32 always-on-top, click-through, non-focus-stealing System Overlay (OSD).
//! Uses `ab_glyph` directly on FirmX's embedded `Inter` TTF fonts for silky-smooth,
//! sharp analytical anti-aliased text at native physical monitor DPI, and reuses FirmX's
//! exact live vector icon geometry and telemetry (music-reactive Speaker, voice/sidetone Mic,
//! Pack A Rob3D mode geometry, 10-band EQ curve, and AJ139 Pro 4K silhouette with real LED color).

use crate::audio_dsp::{OverlayPosition, OverlaySettings, OverlayStyle, SurroundMode};
use ab_glyph::{point, Font, FontRef, PxScale, ScaleFont};
use core::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayIcon {
    Speaker,
    SpeakerMuted,
    MicOn,
    MicMuted,
    Rob3D,
    Eq,
    Output,
    Dpi,
    LowBattery,
    #[allow(dead_code)]
    FirmX,
}

#[derive(Debug, Clone)]
pub struct OverlayEvent {
    pub title: String,
    pub subtitle: String,
    pub badge: String,
    pub progress: Option<f32>,
    pub icon: OverlayIcon,
    /// Optional LED indicator dot drawn inline beside the subtitle (e.g. AJ139 DPI stage color)
    /// and used to tint the mouse LED diffuser bar when `icon == OverlayIcon::Dpi`.
    pub dot_color: Option<[u8; 3]>,
    pub alert: bool,
    pub settings: OverlaySettings,
}

#[derive(Debug, Clone, Copy)]
pub struct OverlayTelemetry {
    pub out_peak: f32,
    pub spectrum: [f32; 10],
    pub out_vol_pct: u8,
    pub out_muted: bool,
    pub mic_peak: f32,
    pub sidetone_on: bool,
    pub mic_enc: bool,
    pub surround_mode: SurroundMode,
    pub engine_on: bool,
    pub eq_gains_db: [f32; 10],
    pub eq_on: bool,
    pub dpi_led_rgb: [u8; 3],
}

impl Default for OverlayTelemetry {
    fn default() -> Self {
        Self {
            out_peak: 0.0,
            spectrum: [0.0; 10],
            out_vol_pct: 50,
            out_muted: false,
            mic_peak: 0.0,
            sidetone_on: false,
            mic_enc: false,
            surround_mode: SurroundMode::Off,
            engine_on: true,
            eq_gains_db: [0.0; 10],
            eq_on: true,
            dpi_led_rgb: [255, 255, 255],
        }
    }
}

struct SharedOverlay {
    current: Option<OverlayEvent>,
    pinned: Option<OverlayEvent>,
    settings: OverlaySettings,
    telemetry: OverlayTelemetry,
    ev_seq: u64,
    pin_seq: u64,
    shutdown: bool,
}

static OVERLAY_STATE: OnceLock<Arc<(Mutex<SharedOverlay>, Condvar)>> = OnceLock::new();
static OVERLAY_VISIBLE: AtomicBool = AtomicBool::new(false);
static OVERLAY_MIC_VISIBLE: AtomicBool = AtomicBool::new(false);

pub fn is_visible() -> bool {
    OVERLAY_VISIBLE.load(Ordering::Relaxed)
}

pub fn is_mic_visible() -> bool {
    OVERLAY_MIC_VISIBLE.load(Ordering::Relaxed)
}

fn ensure_overlay_thread() -> &'static Arc<(Mutex<SharedOverlay>, Condvar)> {
    OVERLAY_STATE.get_or_init(|| {
        let shared = Arc::new((
            Mutex::new(SharedOverlay {
                current: None,
                pinned: None,
                settings: OverlaySettings::default(),
                telemetry: OverlayTelemetry::default(),
                ev_seq: 0,
                pin_seq: 0,
                shutdown: false,
            }),
            Condvar::new(),
        ));
        let bg = Arc::clone(&shared);
        let _ = std::thread::Builder::new()
            .name("firmx-overlay".to_string())
            .spawn(move || run_overlay_loop(bg));
        shared
    })
}

pub fn set_settings(settings: OverlaySettings) {
    let state = ensure_overlay_thread();
    if let Ok(mut g) = state.0.lock() {
        g.settings = settings;
    }
}

pub fn update_audio_telemetry(out_peak: f32, spectrum: [f32; 10], mic_peak: f32) {
    let Some(state) = OVERLAY_STATE.get() else {
        return;
    };
    if let Ok(mut g) = state.0.try_lock() {
        g.telemetry.out_peak = out_peak.clamp(0.0, 1.0);
        g.telemetry.spectrum = spectrum;
        g.telemetry.mic_peak = mic_peak.clamp(0.0, 1.0);
    }
}

#[allow(clippy::too_many_arguments)]
pub fn update_dsp_telemetry(
    out_vol_pct: u8,
    out_muted: bool,
    sidetone_on: bool,
    mic_enc: bool,
    surround_mode: SurroundMode,
    engine_on: bool,
    eq_gains_db: [f32; 10],
    eq_on: bool,
) {
    let Some(state) = OVERLAY_STATE.get() else {
        return;
    };
    if let Ok(mut g) = state.0.try_lock() {
        g.telemetry.out_vol_pct = out_vol_pct;
        g.telemetry.out_muted = out_muted;
        g.telemetry.sidetone_on = sidetone_on;
        g.telemetry.mic_enc = mic_enc;
        g.telemetry.surround_mode = surround_mode;
        g.telemetry.engine_on = engine_on;
        g.telemetry.eq_gains_db = eq_gains_db;
        g.telemetry.eq_on = eq_on;
    }
}

pub fn update_mouse_led_rgb(rgb: [u8; 3]) {
    let Some(state) = OVERLAY_STATE.get() else {
        return;
    };
    if let Ok(mut g) = state.0.try_lock() {
        g.telemetry.dpi_led_rgb = rgb;
    }
}

/// Pins or unpins a live preview overlay while the user customizes settings in FirmX.
pub fn set_pinned(ev: Option<OverlayEvent>) {
    if ev.is_none() && OVERLAY_STATE.get().is_none() {
        return;
    }
    let state = ensure_overlay_thread();
    if let Ok(mut g) = state.0.lock() {
        if let Some(ref e) = ev {
            g.settings = e.settings;
        }
        g.pinned = ev;
        g.pin_seq = g.pin_seq.wrapping_add(1);
        state.1.notify_one();
    }
}

#[allow(clippy::too_many_arguments)]
pub fn show_overlay_mouse(
    title: impl Into<String>,
    subtitle: impl Into<String>,
    badge: impl Into<String>,
    progress: Option<f32>,
    icon: OverlayIcon,
    dot_color: Option<[u8; 3]>,
    alert: bool,
) {
    let state = ensure_overlay_thread();
    if let Ok(mut g) = state.0.lock() {
        if !g.settings.enabled || !g.settings.show_mouse {
            return;
        }
        let settings = g.settings;
        let dot = dot_color.or(Some(g.telemetry.dpi_led_rgb));
        g.current = Some(OverlayEvent {
            title: title.into(),
            subtitle: subtitle.into(),
            badge: badge.into(),
            progress,
            icon,
            dot_color: dot,
            alert,
            settings,
        });
        g.ev_seq = g.ev_seq.wrapping_add(1);
        state.1.notify_one();
    }
}

pub fn show_overlay(ev: OverlayEvent) {
    if !ev.settings.enabled {
        return;
    }
    let state = ensure_overlay_thread();
    if let Ok(mut g) = state.0.lock() {
        g.settings = ev.settings;
        g.current = Some(ev);
        g.ev_seq = g.ev_seq.wrapping_add(1);
        state.1.notify_one();
    }
}

pub fn shutdown_overlay() {
    OVERLAY_VISIBLE.store(false, Ordering::Relaxed);
    OVERLAY_MIC_VISIBLE.store(false, Ordering::Relaxed);
    if let Some(state) = OVERLAY_STATE.get() {
        if let Ok(mut g) = state.0.lock() {
            g.pinned = None;
            g.pin_seq = g.pin_seq.wrapping_add(1);
            g.shutdown = true;
            state.1.notify_one();
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn lerp_rgba(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let t = t.clamp(0.0, 1.0);
    Rgba::new(
        (a.r as f32 + (b.r as f32 - a.r as f32) * t).round() as u8,
        (a.g as f32 + (b.g as f32 - a.g as f32) * t).round() as u8,
        (a.b as f32 + (b.b as f32 - a.b as f32) * t).round() as u8,
        a.a + (b.a - a.a) * t,
    )
}

fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

fn ease_in_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * t
}

fn ease_in_out_quad(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        2.0 * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(2) * 0.5
    }
}

#[derive(Clone, Copy)]
struct Rgba {
    r: u8,
    g: u8,
    b: u8,
    a: f32,
}

impl Rgba {
    const fn new(r: u8, g: u8, b: u8, a: f32) -> Self {
        Self { r, g, b, a }
    }

    const fn with_alpha(self, a: f32) -> Self {
        Self { r: self.r, g: self.g, b: self.b, a }
    }
}

const INK_PURE: Rgba = Rgba::new(255, 255, 255, 1.0);
const INK_HIGH: Rgba = Rgba::new(244, 244, 245, 1.0);
const INK_DIM: Rgba = Rgba::new(126, 126, 138, 1.0);
const ALERT_RED: Rgba = Rgba::new(239, 68, 68, 1.0);

#[derive(Clone, Copy)]
enum FontWeight {
    Reg,
    Med,
    Semi,
}

struct InterFonts {
    reg: FontRef<'static>,
    med: FontRef<'static>,
    semi: FontRef<'static>,
}

fn inter_fonts() -> &'static InterFonts {
    static FONTS: OnceLock<InterFonts> = OnceLock::new();
    FONTS.get_or_init(|| InterFonts {
        reg: FontRef::try_from_slice(crate::app::FONT_INTER_REG).expect("Inter-Regular valid"),
        med: FontRef::try_from_slice(crate::app::FONT_INTER_MED).expect("Inter-Medium valid"),
        semi: FontRef::try_from_slice(crate::app::FONT_INTER_SEMI).expect("Inter-SemiBold valid"),
    })
}

fn pick_font(weight: FontWeight) -> &'static FontRef<'static> {
    let f = inter_fonts();
    match weight {
        FontWeight::Reg => &f.reg,
        FontWeight::Med => &f.med,
        FontWeight::Semi => &f.semi,
    }
}

/// Converts CSS/egui em size into `ab_glyph::PxScale` so Inter cap height matches FirmX 1:1.
fn em_to_px_scale(font: &FontRef<'static>, em_px: f32) -> PxScale {
    let u = font.units_per_em().unwrap_or(2048.0);
    let h = font.height_unscaled();
    PxScale::from((em_px * (h / u)).max(6.0))
}

fn measure_text_w(text: &str, em_px: f32, weight: FontWeight) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    let font = pick_font(weight);
    let scale = em_to_px_scale(font, em_px);
    let scaled = font.as_scaled(scale);
    let mut w = 0.0_f32;
    let mut prev = None;
    for ch in text.chars() {
        let gid = font.glyph_id(ch);
        if let Some(pg) = prev {
            w += scaled.kern(pg, gid);
        }
        w += scaled.h_advance(gid);
        prev = Some(gid);
    }
    w.max(0.0)
}

fn fit_text_ellipsis(text: &str, em_px: f32, weight: FontWeight, max_w: f32) -> String {
    if measure_text_w(text, em_px, weight) <= max_w {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut lo = 0usize;
    let mut hi = chars.len();
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let cand = format!("{}...", chars[..mid].iter().collect::<String>().trim_end());
        if measure_text_w(&cand, em_px, weight) <= max_w {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    if lo == 0 {
        "...".to_string()
    } else {
        format!("{}...", chars[..lo].iter().collect::<String>().trim_end())
    }
}

#[derive(Clone, Copy)]
enum TextAlign {
    Left,
    Center,
    Right,
}

struct MonitorMetrics {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    dpi_scale: f32,
}

unsafe fn active_monitor_metrics() -> MonitorMetrics {
    use windows_sys::Win32::Graphics::Gdi::{
        GetDC, GetDeviceCaps, GetMonitorInfoW, MonitorFromWindow, ReleaseDC, LOGPIXELSX,
        MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryA};
    use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

    type GetDpiForMonitorFn = unsafe extern "system" fn(
        hmonitor: *mut c_void,
        dpi_type: i32,
        dpi_x: *mut u32,
        dpi_y: *mut u32,
    ) -> i32;

    static FN_GET_DPI_FOR_MONITOR: OnceLock<Option<GetDpiForMonitorFn>> = OnceLock::new();
    let get_dpi_fn = *FN_GET_DPI_FOR_MONITOR.get_or_init(|| {
        let lib = LoadLibraryA(b"shcore.dll\0".as_ptr());
        if lib.is_null() {
            return None;
        }
        let proc = GetProcAddress(lib, b"GetDpiForMonitor\0".as_ptr());
        proc.map(|p| std::mem::transmute(p))
    });

    let fg = GetForegroundWindow();
    let hmon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    let (left, top, right, bottom) = if !hmon.is_null() && GetMonitorInfoW(hmon, &mut mi) != 0 {
        (mi.rcWork.left, mi.rcWork.top, mi.rcWork.right, mi.rcWork.bottom)
    } else {
        (0, 0, 1920, 1040)
    };

    let mut dpi_x = 0u32;
    if !hmon.is_null() {
        if let Some(f) = get_dpi_fn {
            let mut dy = 0u32;
            if f(hmon, 0, &mut dpi_x, &mut dy) == 0 && dpi_x >= 72 {
                return MonitorMetrics {
                    left,
                    top,
                    right,
                    bottom,
                    dpi_scale: (dpi_x as f32 / 96.0).clamp(1.0, 3.0),
                };
            }
        }
    }
    let screen_dc = GetDC(null_mut());
    if !screen_dc.is_null() {
        let d = GetDeviceCaps(screen_dc, LOGPIXELSX as i32);
        ReleaseDC(null_mut(), screen_dc);
        if d >= 72 {
            dpi_x = d as u32;
        }
    }
    let dpi_scale = if dpi_x >= 72 {
        (dpi_x as f32 / 96.0).clamp(1.0, 3.0)
    } else {
        1.0
    };
    MonitorMetrics {
        left,
        top,
        right,
        bottom,
        dpi_scale,
    }
}

struct Canvas {
    w: usize,
    h: usize,
    /// Premultiplied BGRA pixels (`u32 = 0xAARRGGBB` in little-endian memory order `[B,G,R,A]`).
    px: Vec<u32>,
}

impl Canvas {
    fn new(w: usize, h: usize) -> Self {
        Self {
            w,
            h,
            px: vec![0u32; w * h],
        }
    }

    #[inline]
    fn srgb_to_lin(c: f32) -> f32 {
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }

    #[inline]
    fn lin_to_srgb(c: f32) -> f32 {
        let c = c.clamp(0.0, 1.0);
        if c <= 0.0031308 {
            c * 12.92
        } else {
            1.055 * c.powf(1.0 / 2.4) - 0.055
        }
    }

    /// Gamma-correct linear-light premultiplied compositing for crisp, silky-smooth text
    /// and thin vector strokes (prevents notched/pixelated edges on white-over-dark glyphs).
    #[inline]
    fn blend_px_linear(&mut self, x: i32, y: i32, col: Rgba, cov: f32) {
        if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 {
            return;
        }
        let sa = (col.a * cov).clamp(0.0, 1.0);
        if sa <= 0.002 {
            return;
        }
        let idx = y as usize * self.w + x as usize;
        let dst = self.px[idx];
        let da = ((dst >> 24) & 0xFF) as f32 / 255.0;
        let inv = 1.0 - sa;
        let oa = (sa + da * inv).clamp(0.0, 1.0);
        if oa <= 0.001 {
            return;
        }
        let (dr_l, dg_l, db_l) = if da > 0.001 {
            (
                Self::srgb_to_lin((((dst >> 16) & 0xFF) as f32 / 255.0 / da).clamp(0.0, 1.0)),
                Self::srgb_to_lin((((dst >> 8) & 0xFF) as f32 / 255.0 / da).clamp(0.0, 1.0)),
                Self::srgb_to_lin(((dst & 0xFF) as f32 / 255.0 / da).clamp(0.0, 1.0)),
            )
        } else {
            (0.0, 0.0, 0.0)
        };
        let sr_l = Self::srgb_to_lin(col.r as f32 / 255.0);
        let sg_l = Self::srgb_to_lin(col.g as f32 / 255.0);
        let sb_l = Self::srgb_to_lin(col.b as f32 / 255.0);

        let or_s = Self::lin_to_srgb((sr_l * sa + dr_l * da * inv) / oa);
        let og_s = Self::lin_to_srgb((sg_l * sa + dg_l * da * inv) / oa);
        let ob_s = Self::lin_to_srgb((sb_l * sa + db_l * da * inv) / oa);

        self.px[idx] = (((oa * 255.0).round() as u32) << 24)
            | ((((or_s * oa) * 255.0).round().clamp(0.0, 255.0) as u32) << 16)
            | ((((og_s * oa) * 255.0).round().clamp(0.0, 255.0) as u32) << 8)
            | (((ob_s * oa) * 255.0).round().clamp(0.0, 255.0) as u32);
    }

    #[inline]
    fn blend_px(&mut self, x: i32, y: i32, col: Rgba, cov: f32) {
        if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 {
            return;
        }
        let sa = (col.a * cov).clamp(0.0, 1.0);
        if sa <= 0.002 {
            return;
        }
        let idx = y as usize * self.w + x as usize;
        let dst = self.px[idx];
        let da = ((dst >> 24) & 0xFF) as f32 / 255.0;
        let dr = ((dst >> 16) & 0xFF) as f32 / 255.0;
        let dg = ((dst >> 8) & 0xFF) as f32 / 255.0;
        let db = (dst & 0xFF) as f32 / 255.0;

        let sr = (col.r as f32 / 255.0) * sa;
        let sg = (col.g as f32 / 255.0) * sa;
        let sb = (col.b as f32 / 255.0) * sa;

        let inv = 1.0 - sa;
        let oa = (sa + da * inv).clamp(0.0, 1.0);
        let or = (sr + dr * inv).clamp(0.0, 1.0);
        let og = (sg + dg * inv).clamp(0.0, 1.0);
        let ob = (sb + db * inv).clamp(0.0, 1.0);

        self.px[idx] = (((oa * 255.0).round() as u32) << 24)
            | (((or * 255.0).round() as u32) << 16)
            | (((og * 255.0).round() as u32) << 8)
            | ((ob * 255.0).round() as u32);
    }

    #[inline]
    fn sd_round_rect(px: f32, py: f32, x0: f32, y0: f32, x1: f32, y1: f32, r: f32) -> f32 {
        let cx = (x0 + x1) * 0.5;
        let cy = (y0 + y1) * 0.5;
        let hw = ((x1 - x0) * 0.5).max(0.0);
        let hh = ((y1 - y0) * 0.5).max(0.0);
        let rad = r.min(hw).min(hh);
        let qx = (px - cx).abs() - (hw - rad);
        let qy = (py - cy).abs() - (hh - rad);
        let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
        let inside = qx.max(qy).min(0.0);
        outside + inside - rad
    }

    fn fill_round_rect(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, r: f32, col: Rgba) {
        let ix0 = (x0.floor() as i32 - 2).max(0);
        let iy0 = (y0.floor() as i32 - 2).max(0);
        let ix1 = (x1.ceil() as i32 + 2).min(self.w as i32 - 1);
        let iy1 = (y1.ceil() as i32 + 2).min(self.h as i32 - 1);
        for y in iy0..=iy1 {
            let py = y as f32 + 0.5;
            for x in ix0..=ix1 {
                let d = Self::sd_round_rect(x as f32 + 0.5, py, x0, y0, x1, y1, r);
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_px(x, y, col, cov);
                }
            }
        }
    }

    fn stroke_round_rect(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, r: f32, lw: f32, col: Rgba) {
        let ix0 = (x0.floor() as i32 - 3).max(0);
        let iy0 = (y0.floor() as i32 - 3).max(0);
        let ix1 = (x1.ceil() as i32 + 3).min(self.w as i32 - 1);
        let iy1 = (y1.ceil() as i32 + 3).min(self.h as i32 - 1);
        let hlw = lw * 0.5;
        for y in iy0..=iy1 {
            let py = y as f32 + 0.5;
            for x in ix0..=ix1 {
                let d = Self::sd_round_rect(x as f32 + 0.5, py, x0, y0, x1, y1, r).abs() - hlw;
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_px(x, y, col, cov);
                }
            }
        }
    }

    fn fill_circle(&mut self, cx: f32, cy: f32, r: f32, col: Rgba) {
        let ix0 = ((cx - r).floor() as i32 - 2).max(0);
        let iy0 = ((cy - r).floor() as i32 - 2).max(0);
        let ix1 = ((cx + r).ceil() as i32 + 2).min(self.w as i32 - 1);
        let iy1 = ((cy + r).ceil() as i32 + 2).min(self.h as i32 - 1);
        for y in iy0..=iy1 {
            let dy = y as f32 + 0.5 - cy;
            for x in ix0..=ix1 {
                let dx = x as f32 + 0.5 - cx;
                let d = (dx * dx + dy * dy).sqrt() - r;
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_px(x, y, col, cov);
                }
            }
        }
    }

    fn stroke_circle(&mut self, cx: f32, cy: f32, r: f32, lw: f32, col: Rgba) {
        let ix0 = ((cx - r - lw).floor() as i32 - 2).max(0);
        let iy0 = ((cy - r - lw).floor() as i32 - 2).max(0);
        let ix1 = ((cx + r + lw).ceil() as i32 + 2).min(self.w as i32 - 1);
        let iy1 = ((cy + r + lw).ceil() as i32 + 2).min(self.h as i32 - 1);
        let hlw = lw * 0.5;
        for y in iy0..=iy1 {
            let dy = y as f32 + 0.5 - cy;
            for x in ix0..=ix1 {
                let dx = x as f32 + 0.5 - cx;
                let d = ((dx * dx + dy * dy).sqrt() - r).abs() - hlw;
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_px(x, y, col, cov);
                }
            }
        }
    }

    fn draw_line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, lw: f32, col: Rgba) {
        let vx = x1 - x0;
        let vy = y1 - y0;
        let vlen2 = vx * vx + vy * vy;
        if vlen2 < 1e-5 {
            return;
        }
        let hlw = lw * 0.5;
        let ix0 = (x0.min(x1) - lw - 2.0).floor() as i32;
        let iy0 = (y0.min(y1) - lw - 2.0).floor() as i32;
        let ix1 = (x0.max(x1) + lw + 2.0).ceil() as i32;
        let iy1 = (y0.max(y1) + lw + 2.0).ceil() as i32;
        for y in iy0.max(0)..=iy1.min(self.h as i32 - 1) {
            let py = y as f32 + 0.5;
            for x in ix0.max(0)..=ix1.min(self.w as i32 - 1) {
                let px = x as f32 + 0.5;
                let t = (((px - x0) * vx + (py - y0) * vy) / vlen2).clamp(0.0, 1.0);
                let dx = px - (x0 + vx * t);
                let dy = py - (y0 + vy * t);
                let d = (dx * dx + dy * dy).sqrt() - hlw;
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_px(x, y, col, cov);
                }
            }
        }
    }

    fn draw_arc(&mut self, cx: f32, cy: f32, r: f32, a0: f32, a1: f32, lw: f32, col: Rgba) {
        if (a1 - a0).abs() < 0.01 || r <= 0.1 {
            return;
        }
        let steps = 16;
        let mut pts = Vec::with_capacity(steps + 1);
        for i in 0..=steps {
            let a = a0 + (a1 - a0) * (i as f32 / steps as f32);
            pts.push((cx + a.cos() * r, cy + a.sin() * r));
        }
        self.stroke_open_polyline(&pts, lw, col);
    }

    fn stroke_open_polyline(&mut self, pts: &[(f32, f32)], lw: f32, col: Rgba) {
        if pts.len() < 2 {
            return;
        }
        let mut min_x = f32::MAX;
        let mut min_y = f32::MAX;
        let mut max_x = f32::MIN;
        let mut max_y = f32::MIN;
        for &(x, y) in pts {
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        }
        let hlw = lw * 0.5;
        let ix0 = (min_x - lw - 2.0).floor().max(0.0) as i32;
        let iy0 = (min_y - lw - 2.0).floor().max(0.0) as i32;
        let ix1 = (max_x + lw + 2.0).ceil().min(self.w as f32 - 1.0) as i32;
        let iy1 = (max_y + lw + 2.0).ceil().min(self.h as f32 - 1.0) as i32;
        for y in iy0..=iy1 {
            let py = y as f32 + 0.5;
            for x in ix0..=ix1 {
                let px = x as f32 + 0.5;
                let mut best_d2 = f32::MAX;
                for seg in pts.windows(2) {
                    let (x0, y0) = seg[0];
                    let (x1, y1) = seg[1];
                    let vx = x1 - x0;
                    let vy = y1 - y0;
                    let vlen2 = vx * vx + vy * vy;
                    if vlen2 < 1e-6 {
                        continue;
                    }
                    let t = (((px - x0) * vx + (py - y0) * vy) / vlen2).clamp(0.0, 1.0);
                    let dx = px - (x0 + vx * t);
                    let dy = py - (y0 + vy * t);
                    let d2 = dx * dx + dy * dy;
                    if d2 < best_d2 {
                        best_d2 = d2;
                    }
                }
                let d = best_d2.sqrt() - hlw;
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov > 0.002 {
                    self.blend_px(x, y, col, cov);
                }
            }
        }
    }

    fn stroke_closed_polyline(&mut self, pts: &[(f32, f32)], lw: f32, col: Rgba) {
        if pts.len() < 2 {
            return;
        }
        let mut min_x = f32::MAX;
        let mut min_y = f32::MAX;
        let mut max_x = f32::MIN;
        let mut max_y = f32::MIN;
        for &(x, y) in pts {
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        }
        let hlw = lw * 0.5;
        let ix0 = (min_x - lw - 2.0).floor().max(0.0) as i32;
        let iy0 = (min_y - lw - 2.0).floor().max(0.0) as i32;
        let ix1 = (max_x + lw + 2.0).ceil().min(self.w as f32 - 1.0) as i32;
        let iy1 = (max_y + lw + 2.0).ceil().min(self.h as f32 - 1.0) as i32;
        let n = pts.len();
        for y in iy0..=iy1 {
            let py = y as f32 + 0.5;
            for x in ix0..=ix1 {
                let px = x as f32 + 0.5;
                let mut best_d2 = f32::MAX;
                for i in 0..n {
                    let (x0, y0) = pts[i];
                    let (x1, y1) = pts[(i + 1) % n];
                    let vx = x1 - x0;
                    let vy = y1 - y0;
                    let vlen2 = vx * vx + vy * vy;
                    if vlen2 < 1e-6 {
                        continue;
                    }
                    let t = (((px - x0) * vx + (py - y0) * vy) / vlen2).clamp(0.0, 1.0);
                    let dx = px - (x0 + vx * t);
                    let dy = py - (y0 + vy * t);
                    let d2 = dx * dx + dy * dy;
                    if d2 < best_d2 {
                        best_d2 = d2;
                    }
                }
                let d = best_d2.sqrt() - hlw;
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov > 0.002 {
                    self.blend_px(x, y, col, cov);
                }
            }
        }
    }

    fn fill_polygon_grad(&mut self, pts: &[(f32, f32)], top_col: Rgba, bot_col: Rgba, y_top: f32, y_bot: f32) {
        if pts.len() < 3 {
            return;
        }
        let mut min_x = f32::MAX;
        let mut min_y = f32::MAX;
        let mut max_x = f32::MIN;
        let mut max_y = f32::MIN;
        for &(x, y) in pts {
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        }
        let ix0 = min_x.floor().max(0.0) as i32;
        let iy0 = min_y.floor().max(0.0) as i32;
        let ix1 = max_x.ceil().min(self.w as f32 - 1.0) as i32;
        let iy1 = max_y.ceil().min(self.h as f32 - 1.0) as i32;
        let n = pts.len();
        let span = (y_bot - y_top).max(1.0);
        for y in iy0..=iy1 {
            let py = y as f32 + 0.5;
            let col = lerp_rgba(top_col, bot_col, (py - y_top) / span);
            for x in ix0..=ix1 {
                let px = x as f32 + 0.5;
                let mut inside = false;
                let mut j = n - 1;
                for i in 0..n {
                    let (xi, yi) = pts[i];
                    let (xj, yj) = pts[j];
                    if ((yi > py) != (yj > py))
                        && (px < (xj - xi) * (py - yi) / (yj - yi + 1e-9) + xi)
                    {
                        inside = !inside;
                    }
                    j = i;
                }
                if inside {
                    self.blend_px(x, y, col, 1.0);
                }
            }
        }
    }

    fn erase_line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, lw: f32) {
        let vx = x1 - x0;
        let vy = y1 - y0;
        let vlen2 = vx * vx + vy * vy;
        if vlen2 < 1e-5 {
            return;
        }
        let hlw = lw * 0.5;
        let ix0 = (x0.min(x1) - lw - 2.0).floor().max(0.0) as i32;
        let iy0 = (y0.min(y1) - lw - 2.0).floor().max(0.0) as i32;
        let ix1 = (x0.max(x1) + lw + 2.0).ceil().min(self.w as f32 - 1.0) as i32;
        let iy1 = (y0.max(y1) + lw + 2.0).ceil().min(self.h as f32 - 1.0) as i32;
        for y in iy0..=iy1 {
            let py = y as f32 + 0.5;
            for x in ix0..=ix1 {
                let px = x as f32 + 0.5;
                let t = (((px - x0) * vx + (py - y0) * vy) / vlen2).clamp(0.0, 1.0);
                let dx = px - (x0 + vx * t);
                let dy = py - (y0 + vy * t);
                let d = (dx * dx + dy * dy).sqrt() - hlw;
                let erase = (0.5 - d).clamp(0.0, 1.0);
                if erase > 0.002 {
                    let keep = 1.0 - erase;
                    let idx = y as usize * self.w + x as usize;
                    let p = self.px[idx];
                    let a = (((p >> 24) & 0xFF) as f32 * keep).round() as u32;
                    let r = (((p >> 16) & 0xFF) as f32 * keep).round() as u32;
                    let g = (((p >> 8) & 0xFF) as f32 * keep).round() as u32;
                    let b = ((p & 0xFF) as f32 * keep).round() as u32;
                    self.px[idx] = (a << 24) | (r << 16) | (g << 8) | b;
                }
            }
        }
    }

    fn composite_over(&mut self, src: &Canvas, ox: i32, oy: i32) {
        for sy in 0..src.h as i32 {
            let dy = oy + sy;
            if dy < 0 || dy >= self.h as i32 {
                continue;
            }
            for sx in 0..src.w as i32 {
                let dx = ox + sx;
                if dx < 0 || dx >= self.w as i32 {
                    continue;
                }
                let sp = src.px[sy as usize * src.w + sx as usize];
                let sa = ((sp >> 24) & 0xFF) as f32 / 255.0;
                if sa <= 0.002 {
                    continue;
                }
                let sr = ((sp >> 16) & 0xFF) as f32 / 255.0;
                let sg = ((sp >> 8) & 0xFF) as f32 / 255.0;
                let sb = (sp & 0xFF) as f32 / 255.0;
                let didx = dy as usize * self.w + dx as usize;
                let dp = self.px[didx];
                let da = ((dp >> 24) & 0xFF) as f32 / 255.0;
                let dr = ((dp >> 16) & 0xFF) as f32 / 255.0;
                let dg = ((dp >> 8) & 0xFF) as f32 / 255.0;
                let db = (dp & 0xFF) as f32 / 255.0;
                let inv = 1.0 - sa;
                let oa = (sa + da * inv).clamp(0.0, 1.0);
                let or = (sr + dr * inv).clamp(0.0, 1.0);
                let og = (sg + dg * inv).clamp(0.0, 1.0);
                let ob = (sb + db * inv).clamp(0.0, 1.0);
                self.px[didx] = (((oa * 255.0).round() as u32) << 24)
                    | (((or * 255.0).round() as u32) << 16)
                    | (((og * 255.0).round() as u32) << 8)
                    | ((ob * 255.0).round() as u32);
            }
        }
    }

    fn draw_radar_wedge(&mut self, cx: f32, cy: f32, r: f32, head_ang: f32, sweep: f32, col: Rgba) {
        let ix0 = (cx - r - 1.0).floor().max(0.0) as i32;
        let iy0 = (cy - r - 1.0).floor().max(0.0) as i32;
        let ix1 = (cx + r + 1.0).ceil().min(self.w as f32 - 1.0) as i32;
        let iy1 = (cy + r + 1.0).ceil().min(self.h as f32 - 1.0) as i32;
        for y in iy0..=iy1 {
            let dy = y as f32 + 0.5 - cy;
            for x in ix0..=ix1 {
                let dx = x as f32 + 0.5 - cx;
                let dist = (dx * dx + dy * dy).sqrt();
                if dist > r + 0.5 {
                    continue;
                }
                let ang = dy.atan2(dx);
                let mut diff = head_ang - ang;
                while diff < 0.0 {
                    diff += std::f32::consts::TAU;
                }
                while diff >= std::f32::consts::TAU {
                    diff -= std::f32::consts::TAU;
                }
                if diff <= sweep {
                    let frac = 1.0 - diff / sweep;
                    let edge = (0.5 - (dist - r)).clamp(0.0, 1.0);
                    self.blend_px(x, y, col, (0.04 + frac * 0.22) * edge);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_icon_firmx(
        &mut self,
        icon: OverlayIcon,
        cx: f32,
        cy: f32,
        s: f32,
        compact_hero: bool,
        phase_s: f32,
        progress: Option<f32>,
        mute_t: f32,
        dot_color: Option<[u8; 3]>,
        tel: &OverlayTelemetry,
        disp_out_peak: f32,
        disp_spec: &[f32; 10],
        disp_mic_peak: f32,
    ) {
        match icon {
            // Exact FirmX `draw_hud_output_icon`: clean cone-to-arc gap, optically centered, live music-reactive
            OverlayIcon::Speaker | OverlayIcon::SpeakerMuted | OverlayIcon::Output => {
                let m = if matches!(icon, OverlayIcon::Output) {
                    0.0
                } else {
                    mute_t.clamp(0.0, 1.0)
                };
                let live = 1.0 - m;
                let si = if compact_hero { s * 1.12 } else { s * 1.20 };
                let vol_pct = match (icon, progress) {
                    (OverlayIcon::Speaker | OverlayIcon::SpeakerMuted, Some(p)) => {
                        (p.clamp(0.0, 1.0) * 100.0).round() as u8
                    }
                    _ => tel.out_vol_pct,
                };
                let inactive = matches!(icon, OverlayIcon::Output) && tel.out_muted;
                let active = live > 0.02 && !inactive && vol_pct > 0;
                let lvl = if active { disp_out_peak.clamp(0.0, 1.0) } else { 0.0 };
                let vol_frac = vol_pct.min(100) as f32 / 100.0;
                let vol_gain = 0.62 + 0.38 * vol_frac;

                let has_spec = active && lvl > 0.002 && disp_spec.iter().any(|&v| v > 0.01);
                let (bass_raw, mid_raw, treble_raw) = if has_spec {
                    let b = (disp_spec[0] * 0.42 + disp_spec[1] * 0.40 + disp_spec[2] * 0.18).clamp(0.0, 1.0);
                    let mid = ((disp_spec[3] + disp_spec[4] + disp_spec[5] + disp_spec[6]) * 0.25).clamp(0.0, 1.0);
                    let tr = (disp_spec[7] * 0.42 + disp_spec[8] * 0.36 + disp_spec[9] * 0.22).clamp(0.0, 1.0);
                    (b, mid, tr)
                } else if lvl > 0.008 {
                    let e = (lvl * 1.45).clamp(0.0, 1.0).powf(0.62);
                    (e, e * 0.82, e * 0.64)
                } else {
                    (0.0, 0.0, 0.0)
                };
                let shape_band = |raw: f32, boost: f32, gamma: f32| -> f32 {
                    ((raw * boost).clamp(0.0, 1.0).powf(gamma) * vol_gain).clamp(0.0, 1.0)
                };
                let bass = shape_band(bass_raw, 1.38, 0.80) * live;
                let mid = shape_band(mid_raw, 1.42, 0.82) * live;
                let treble = shape_band(treble_raw, 1.62, 0.78) * live;
                let energy = (bass * 0.50 + mid * 0.30 + treble * 0.20).clamp(0.0, 1.0);

                // Optically center cone + arcs (or cone + X when muted) directly on (cx, cy)
                let vol_arcs = match vol_pct {
                    0 => 0usize,
                    1..=33 => 1,
                    34..=66 => 2,
                    _ => 3,
                };
                let live_shift = match vol_arcs {
                    0 => 2.1,
                    1 => -0.2,
                    2 => -1.5,
                    _ => -2.6,
                };
                let muted_shift = -1.7_f32;
                let spk_x = cx + (live_shift + (muted_shift - live_shift) * m) * si;

                let live_col = if inactive || vol_pct == 0 {
                    INK_DIM
                } else if energy > 0.04 {
                    INK_PURE
                } else {
                    INK_HIGH
                };
                let spk_col = lerp_rgba(live_col, ALERT_RED, m);
                // Keep bass cone punch expressive without crashing into the inner arc
                let cone_kick = bass * 1.35 * si;
                let cone_stretch = bass * 0.95 * si;
                let cone = [
                    (spk_x - 5.2 * si, cy - 2.3 * si),
                    (spk_x - 2.3 * si, cy - 2.3 * si),
                    (spk_x + 0.9 * si + cone_kick, cy - 5.2 * si - cone_stretch),
                    (spk_x + 0.9 * si + cone_kick, cy + 5.2 * si + cone_stretch),
                    (spk_x - 2.3 * si, cy + 2.3 * si),
                    (spk_x - 5.2 * si, cy + 2.3 * si),
                ];
                self.stroke_closed_polyline(&cone, (1.28 + bass * 0.42) * si, spk_col);

                if live > 0.02 {
                    let ox = spk_x + 2.2 * si;
                    let radii = [3.6_f32, 6.2, 8.8];
                    let bands = [bass, mid, treble];
                    let kicks = [1.25_f32, 1.15, 1.05];
                    for i in 0..3 {
                        let wf = ease_out_cubic(((live - i as f32 * 0.1) / (1.0 - i as f32 * 0.1)).clamp(0.0, 1.0));
                        if wf <= 0.01 {
                            continue;
                        }
                        let in_vol = !inactive && i < vol_arcs;
                        let bv = if in_vol { bands[i] } else { 0.0 };
                        let r = (radii[i] + bv * kicks[i]) * si;
                        let col = if inactive || !in_vol {
                            INK_DIM.with_alpha(0.18 * wf)
                        } else if bv > 0.03 {
                            let base = if lvl > 0.88 && i == 2 && bv > 0.65 {
                                ALERT_RED
                            } else {
                                INK_PURE
                            };
                            base.with_alpha(((0.30 + 0.70 * bv) * wf).clamp(0.0, 1.0))
                        } else {
                            INK_HIGH.with_alpha(0.42 * wf)
                        };
                        let span = (0.66_f32 + i as f32 * 0.04 + bv * 0.14) * wf;
                        let lw = if in_vol { (1.08 + bv * 0.72) * si } else { 0.90 * si };
                        self.draw_arc(ox, cy, r, -span, span, lw, col);
                    }
                }
                if m > 0.22 {
                    let xp = ease_out_cubic(((m - 0.22) / 0.78).clamp(0.0, 1.0));
                    let xc = spk_x + 6.3 * si;
                    let half = 2.6 * si * (0.25 + 0.75 * xp);
                    let ang = -0.45_f32 * (1.0 - xp);
                    let (sa, ca) = ang.sin_cos();
                    let rot = |dx: f32, dy: f32| (xc + dx * ca - dy * sa, cy + dx * sa + dy * ca);
                    let xcol = ALERT_RED.with_alpha(xp);
                    let (a0x, a0y) = rot(-half, -half);
                    let (a1x, a1y) = rot(half, half);
                    let (b0x, b0y) = rot(half, -half);
                    let (b1x, b1y) = rot(-half, half);
                    self.draw_line(a0x, a0y, a1x, a1y, 1.45 * si, xcol);
                    self.draw_line(b0x, b0y, b1x, b1y, 1.45 * si, xcol);
                }
            }

            // Exact FirmX `draw_hud_mic_icon`: optically centered in live, sidetone, and muted states
            OverlayIcon::MicOn | OverlayIcon::MicMuted => {
                let m = mute_t.clamp(0.0, 1.0);
                let live = 1.0 - m;
                let si = if compact_hero { s * 1.12 } else { s * 1.18 };
                let lvl = if live > 0.02 { disp_mic_peak.clamp(0.0, 1.0) } else { 0.0 };
                let v = lvl.powf(0.72) * live;
                let side = tel.sidetone_on && live > 0.02;
                let live_col = if v > 0.03 || side || tel.mic_enc {
                    INK_PURE
                } else {
                    INK_HIGH
                };
                let c_draw = lerp_rgba(live_col, ALERT_RED, m);

                let box_sz = (36.0 * si).ceil() as usize;
                let ox = (cx - box_sz as f32 * 0.5).floor() as i32;
                let oy = (cy - box_sz as f32 * 0.5).floor() as i32;
                // Center optically: shift left only when right broadcast arcs are active without sidetone
                let mic_shift = if side { 0.0 } else { -2.7 * live };
                let mx = cx - ox as f32 + mic_shift * si;
                let lcy = cy - oy as f32 + 0.3 * si;
                let bw = 5.8 * si;
                let bh = 9.0 * si;

                let mut layer = Canvas::new(box_sz, box_sz);
                let fill_a = if side {
                    (0.22 + v * 0.28) * live
                } else {
                    v * 0.16 * live
                };
                if fill_a > 0.01 {
                    layer.fill_round_rect(
                        mx - bw * 0.5,
                        lcy - 1.7 * si - bh * 0.5,
                        mx + bw * 0.5,
                        lcy - 1.7 * si + bh * 0.5,
                        2.9 * si,
                        live_col.with_alpha(fill_a),
                    );
                }
                layer.stroke_round_rect(
                    mx - bw * 0.5,
                    lcy - 1.7 * si - bh * 0.5,
                    mx + bw * 0.5,
                    lcy - 1.7 * si + bh * 0.5,
                    2.9 * si,
                    1.28 * si,
                    c_draw,
                );
                let slit_c = c_draw.with_alpha(0.34);
                for dy in [-1.6_f32, 0.3, 2.2] {
                    layer.draw_line(
                        mx - 1.45 * si,
                        lcy + (-1.7 + dy) * si,
                        mx + 1.45 * si,
                        lcy + (-1.7 + dy) * si,
                        (0.78 * si).max(0.68),
                        slit_c,
                    );
                }
                layer.draw_arc(
                    mx,
                    lcy - 0.5 * si,
                    4.9 * si,
                    std::f32::consts::PI * 0.08,
                    std::f32::consts::PI * 0.92,
                    1.2 * si,
                    c_draw,
                );
                layer.draw_line(mx, lcy + 4.3 * si, mx, lcy + 6.5 * si, 1.2 * si, c_draw);
                layer.draw_line(mx - 2.8 * si, lcy + 6.5 * si, mx + 2.8 * si, lcy + 6.5 * si, 1.2 * si, c_draw);

                if live > 0.02 {
                    let wo = mx + 2.4 * si;
                    let woy = lcy - 1.1 * si;
                    let radii = [4.4_f32, 7.0, 9.6];
                    let bands = [
                        (v * 1.15).clamp(0.0, 1.0),
                        (v.powf(0.92) * (0.86 + 0.14 * (phase_s * 7.2).sin())).clamp(0.0, 1.0),
                        (v.powf(1.05) * (0.74 + 0.26 * (phase_s * 9.6 + 1.0).sin())).clamp(0.0, 1.0),
                    ];
                    for i in 0..3 {
                        let wf = ease_out_cubic(((live - i as f32 * 0.1) / (1.0 - i as f32 * 0.1)).clamp(0.0, 1.0));
                        if wf <= 0.01 {
                            continue;
                        }
                        let bv = bands[i];
                        let r = (radii[i] + bv * 1.35) * si;
                        let span = (0.60 + i as f32 * 0.04 + bv * 0.14) * wf;
                        let base = if bv > 0.88 && i == 2 { ALERT_RED } else { INK_PURE };
                        let alpha = (if bv > 0.03 { 0.28 + 0.72 * bv } else { 0.26 }) * wf;
                        layer.draw_arc(wo, woy, r, -span, span, (1.02 + bv * 0.85) * si, base.with_alpha(alpha));
                    }
                    if side {
                        let lo = mx - 2.1 * si;
                        for k in 0..2 {
                            let ph = (phase_s * 1.35 + k as f32 * 0.5).fract();
                            let r = (7.9 - ph * 2.8) * si;
                            let alpha = (ph * std::f32::consts::PI).sin() * (0.45 + 0.5 * v.max(0.25)) * live;
                            let span = 0.60 * live;
                            layer.draw_arc(
                                lo,
                                woy,
                                r,
                                std::f32::consts::PI - span,
                                std::f32::consts::PI + span,
                                (1.08 + v * 0.35) * si,
                                INK_PURE.with_alpha(alpha.clamp(0.0, 1.0)),
                            );
                        }
                    }
                }
                if m > 0.01 {
                    let sp = ease_in_out_quad(m);
                    let x0 = mx - 6.6 * si;
                    let y0 = lcy - 6.9 * si;
                    let x1 = mx + 6.6 * si;
                    let y1 = lcy + 6.3 * si;
                    let ex = x0 + (x1 - x0) * sp;
                    let ey = y0 + (y1 - y0) * sp;
                    layer.erase_line(x0, y0, ex, ey, 3.4 * si);
                    layer.draw_line(
                        x0,
                        y0,
                        ex,
                        ey,
                        1.48 * si,
                        ALERT_RED.with_alpha((sp * 1.4).min(1.0)),
                    );
                }
                self.composite_over(&layer, ox, oy);
            }

            // Exact FirmX `draw_hud_rob3d_icon` (Option B1 / Pack A), scaled & optically centered
            OverlayIcon::Rob3D => {
                let si = if compact_hero { s * 1.06 } else { s * 1.18 };
                let u = (20.0 / 24.0) * si;
                let y_bias = match tel.surround_mode {
                    SurroundMode::StudioNearfield => -0.9 * u,
                    SurroundMode::Cinema71 => -0.45 * u,
                    _ => 0.0,
                };
                let cy = cy + y_bias;
                let pt = |x: f32, y: f32| (cx + x * u, cy + y * u);
                let on = tel.engine_on;
                let ink = |a: f32| {
                    let base = if on { INK_PURE } else { INK_DIM };
                    base.with_alpha(a.clamp(0.0, 1.0))
                };
                match tel.surround_mode {
                    SurroundMode::Off => {
                        let (lx, ly) = pt(-8.2, 0.0);
                        let (rx, ry) = pt(8.2, 0.0);
                        self.fill_circle(lx, ly, 1.55 * si, ink(1.0));
                        self.fill_circle(rx, ry, 1.55 * si, ink(1.0));
                        if on {
                            for i in 0..2 {
                                let ph = (phase_s * 0.72 + i as f32 * 0.5).fract();
                                let r = (2.6 + ph * 4.8) * u;
                                let a = (ph * std::f32::consts::PI).sin().clamp(0.0, 1.0) * 0.92;
                                self.draw_arc(lx, ly, r, -0.78, 0.78, 1.25 * si, ink(a));
                                self.draw_arc(
                                    rx,
                                    ry,
                                    r,
                                    std::f32::consts::PI - 0.78,
                                    std::f32::consts::PI + 0.78,
                                    1.25 * si,
                                    ink(a),
                                );
                            }
                            let mid_a = 0.25 + 0.35 * (0.5 + 0.5 * (phase_s * 4.0).sin());
                            let (ax0, ay0) = pt(0.0, -3.5);
                            let (ax1, ay1) = pt(0.0, 3.5);
                            self.draw_line(ax0, ay0, ax1, ay1, 1.2 * si, ink(mid_a));
                        } else {
                            self.draw_arc(lx, ly, 4.6 * u, -0.75, 0.75, 1.2 * si, ink(0.5));
                            self.draw_arc(
                                rx,
                                ry,
                                4.6 * u,
                                std::f32::consts::PI - 0.75,
                                std::f32::consts::PI + 0.75,
                                1.2 * si,
                                ink(0.5),
                            );
                        }
                    }
                    SurroundMode::Tactical71 => {
                        self.stroke_circle(cx, cy, 7.6 * u, 1.15 * si, ink(0.32));
                        for k in 0..4 {
                            let a = k as f32 * std::f32::consts::FRAC_PI_2;
                            let (x0, y0) = pt(a.cos() * 6.0, a.sin() * 6.0);
                            let (x1, y1) = pt(a.cos() * 9.8, a.sin() * 9.8);
                            self.draw_line(x0, y0, x1, y1, 1.28 * si, ink(0.90));
                        }
                        if on {
                            let ang = phase_s * 2.15 - std::f32::consts::FRAC_PI_2;
                            self.draw_radar_wedge(cx, cy, 7.4 * u, ang, 0.85, ink(1.0));
                            let (bx, by) = pt(ang.cos() * 7.2, ang.sin() * 7.2);
                            self.draw_line(cx, cy, bx, by, 1.35 * si, ink(1.0));
                        }
                        self.fill_circle(cx, cy, 1.48 * si, ink(1.0));
                    }
                    SurroundMode::StudioNearfield => {
                        let tri = [pt(-7.2, -5.6), pt(7.2, -5.6), pt(0.0, 7.4)];
                        self.stroke_closed_polyline(&tri, 1.18 * si, ink(0.48));
                        if on {
                            let ph = (phase_s * 0.78).fract();
                            let r = (1.4 + ph * 4.8) * u;
                            let a = (ph * std::f32::consts::PI).sin().clamp(0.0, 1.0) * 0.78;
                            let (ox, oy) = pt(0.0, -1.2);
                            self.stroke_circle(ox, oy, r, 1.08 * si, ink(a));
                        }
                        let pulse = if on { 0.5 + 0.5 * (phase_s * 3.2).sin() } else { 0.0 };
                        self.fill_circle(tri[0].0, tri[0].1, 1.5 * si, ink(0.75 + 0.25 * pulse));
                        self.fill_circle(tri[1].0, tri[1].1, 1.5 * si, ink(0.75 + 0.25 * pulse));
                        self.fill_circle(tri[2].0, tri[2].1, 1.7 * si, ink(1.0));
                    }
                    SurroundMode::Cinema71 => {
                        let screen: Vec<(f32, f32)> = (0..=14)
                            .map(|i| {
                                let k = i as f32 / 14.0;
                                let inv = 1.0 - k;
                                let x = inv * inv * -9.0 + k * k * 9.0;
                                let y = inv * inv * -4.6 + 2.0 * inv * k * -9.6 + k * k * -4.6;
                                pt(x, y)
                            })
                            .collect();
                        self.stroke_open_polyline(&screen, 1.55 * si, ink(1.0));
                        let (ox, oy) = pt(0.0, -2.6);
                        if on {
                            for i in 0..2 {
                                let ph = (phase_s * 0.65 + i as f32 * 0.5).fract();
                                let rr = (3.5 + ph * 6.5) * u;
                                let a = (ph * std::f32::consts::PI).sin().clamp(0.0, 1.0) * 0.85;
                                self.draw_arc(ox, oy, rr, 0.30, std::f32::consts::PI - 0.30, 1.15 * si, ink(a));
                            }
                        } else {
                            self.draw_arc(ox, oy, 6.2 * u, 0.30, std::f32::consts::PI - 0.30, 1.12 * si, ink(0.45));
                        }
                        let (lx, ly) = pt(0.0, 6.4);
                        self.fill_circle(lx, ly, 1.55 * si, ink(1.0));
                    }
                }
            }

            // Exact FirmX `draw_hud_eq_sparkline`: live 10-band EQ curve across 0 dB center line
            OverlayIcon::Eq => {
                let rw = if compact_hero { 20.0 * s } else { 23.0 * s };
                let rh = if compact_hero { 14.0 * s } else { 16.0 * s };
                let x0 = cx - rw * 0.5;
                let y0 = cy - rh * 0.5;
                self.draw_line(x0, cy, x0 + rw, cy, (0.9 * s).max(0.75), INK_PURE.with_alpha(0.16));
                let step = rw / 9.0;
                let pts: Vec<(f32, f32)> = tel
                    .eq_gains_db
                    .iter()
                    .enumerate()
                    .map(|(i, &g)| {
                        let x = x0 + i as f32 * step;
                        let norm = (g / 10.0).clamp(-1.0, 1.0);
                        let y = (cy - norm * (rh * 0.44)).clamp(y0 + 1.0, y0 + rh - 1.0);
                        (x, y)
                    })
                    .collect();
                if tel.eq_on && tel.engine_on {
                    self.stroke_open_polyline(&pts, 1.6 * s, INK_PURE);
                } else {
                    for seg in pts.windows(2) {
                        let (ax, ay) = seg[0];
                        let (bx, by) = seg[1];
                        self.draw_line(ax, ay, (ax + bx) * 0.5, (ay + by) * 0.5, 1.25 * s, INK_DIM.with_alpha(0.75));
                    }
                }
            }

            // Exact FirmX AJ139 Pro 4K blueprint sized harmoniously with other icons + real LED bar
            OverlayIcon::Dpi => {
                let mh = if compact_hero { 20.5 * s } else { 24.0 * s };
                let hw = mh * crate::logo::AJ139_ASPECT * 0.52;
                let map = |nx: f32, ny: f32| (cx + nx * hw, cy + (ny - 0.5) * mh);
                let contour_norm = crate::logo::aj139_contour();
                let mapped: Vec<(f32, f32)> = contour_norm.into_iter().map(|[nx, ny]| map(nx, ny)).collect();

                self.fill_polygon_grad(
                    &mapped,
                    Rgba::new(34, 37, 46, 0.96),
                    Rgba::new(10, 11, 15, 0.96),
                    cy - mh * 0.5,
                    cy + mh * 0.5,
                );
                let seam_col = Rgba::new(138, 142, 158, 0.72);
                let seam_hi = Rgba::new(186, 190, 206, 0.85);
                let (hlx, hly) = map(-0.92, 0.424);
                let (hrx, hry) = map(0.92, 0.424);
                self.draw_line(hlx, hly, hrx, hry, (0.72 * s).max(0.62), seam_col);
                let (sp0x, sp0y) = map(0.0, 0.332);
                let (sp1x, sp1y) = map(0.0, 0.436);
                self.draw_line(sp0x, sp0y, sp1x, sp1y, (0.72 * s).max(0.62), seam_hi);

                // Ridged pure-white scroll wheel with subtle tread notches
                let (wx0, wy0) = map(-0.10, 0.168);
                let (wx1, wy1) = map(0.10, 0.312);
                self.fill_round_rect(wx0, wy0, wx1, wy1, (wx1 - wx0) * 0.38, Rgba::new(248, 248, 251, 1.0));
                if mh >= 18.0 {
                    let tread = Rgba::new(16, 16, 20, 0.90);
                    for frac in [0.34_f32, 0.66] {
                        let ty = wy0 + (wy1 - wy0) * frac;
                        self.draw_line(wx0 + 0.35 * s, ty, wx1 - 0.35 * s, ty, (0.65 * s).max(0.55), tread);
                    }
                }

                // Pure-white outer silhouette contour
                self.stroke_closed_polyline(&mapped, (1.12 * s).max(0.92), Rgba::new(245, 245, 248, 1.0));

                // Real LED color diffuser bar above scroll wheel with subtle breathing halo
                let [lr, lg, lb] = dot_color.unwrap_or(tel.dpi_led_rgb);
                let led = Rgba::new(lr, lg, lb, 1.0);
                let glow = 0.78 + 0.22 * (phase_s * 3.1).sin();
                let (lx0, ly0) = map(-0.16, 0.080);
                let (lx1, ly1) = map(0.16, 0.118);
                self.fill_round_rect(lx0 - 2.2 * s, ly0 - 1.8 * s, lx1 + 2.2 * s, ly1 + 1.8 * s, 2.0 * s, led.with_alpha(0.22 * glow));
                self.fill_round_rect(lx0 - 1.0 * s, ly0 - 0.8 * s, lx1 + 1.0 * s, ly1 + 0.8 * s, 1.2 * s, led.with_alpha(0.42 * glow));
                self.fill_round_rect(lx0, ly0, lx1, ly1, 0.7 * s, led);
            }

            OverlayIcon::LowBattery => {
                let si = if compact_hero { s * 1.1 } else { s * 1.22 };
                let p = 0.5 + 0.5 * (phase_s * 5.0).sin();
                self.stroke_round_rect(
                    cx - 8.4 * si,
                    cy - 4.5 * si,
                    cx + 6.2 * si,
                    cy + 4.5 * si,
                    1.8 * si,
                    1.4 * si,
                    ALERT_RED.with_alpha(0.72 + 0.28 * p),
                );
                self.fill_round_rect(cx + 6.7 * si, cy - 2.0 * si, cx + 8.6 * si, cy + 2.0 * si, 0.8 * si, ALERT_RED);
                self.fill_round_rect(
                    cx - 6.1 * si,
                    cy - 2.3 * si,
                    cx - (2.4 - 1.0 * p) * si,
                    cy + 2.3 * si,
                    0.8 * si,
                    ALERT_RED.with_alpha(0.45 + 0.55 * p),
                );
            }

            OverlayIcon::FirmX => {
                let si = if compact_hero { s * 1.1 } else { s * 1.2 };
                let p = 0.78 + 0.22 * (phase_s * 2.6).sin();
                let xc = INK_PURE.with_alpha(p);
                self.draw_line(cx - 5.6 * si, cy - 5.6 * si, cx + 5.6 * si, cy + 5.6 * si, 1.8 * si, xc);
                self.draw_line(cx + 5.6 * si, cy - 5.6 * si, cx - 5.6 * si, cy + 5.6 * si, 1.8 * si, xc);
            }
        }
    }

    fn draw_shadow_card(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, r: f32, s: f32, bg: Rgba, border: Rgba) {
        let pad = 11.0 * s;
        let reach = 12.0 * s;
        let y_off = 3.0 * s;
        let ix0 = (x0 - pad).floor().max(0.0) as i32;
        let iy0 = (y0 - pad).floor().max(0.0) as i32;
        let ix1 = (x1 + pad).ceil().min(self.w as f32 - 1.0) as i32;
        let iy1 = (y1 + pad).ceil().min(self.h as f32 - 1.0) as i32;
        for y in iy0..=iy1 {
            let py = y as f32 + 0.5 - y_off;
            for x in ix0..=ix1 {
                let d = Self::sd_round_rect(x as f32 + 0.5, py, x0, y0, x1, y1, r);
                if d > 0.0 && d < reach {
                    let sh = ((1.0 - d / reach).powi(2)) * 0.42;
                    self.blend_px(x, y, Rgba::new(0, 0, 0, 1.0), sh);
                }
            }
        }
        self.fill_round_rect(x0, y0, x1, y1, r, bg);
        self.stroke_round_rect(x0, y0, x1, y1, r, (1.05 * s).max(1.0), border);
    }

/// Draws smooth, sharp TrueType Inter glyphs via `ab_glyph` with exact optical centering
/// (measured from real glyph ink bounds for `Center`/`Right` and exact cap-height for vertical).
#[allow(clippy::too_many_arguments)]
fn draw_text_inner(
    canvas: &mut Canvas,
    text: &str,
    x: f32,
    cy: f32,
    box_w: f32,
    em_px: f32,
    weight: FontWeight,
    col: Rgba,
    align: TextAlign,
) {
    if text.is_empty() || box_w <= 2.0 {
        return;
    }
    let fitted = fit_text_ellipsis(text, em_px, weight, box_w);
    let font = pick_font(weight);
    let scale = em_to_px_scale(font, em_px);
    let scaled = font.as_scaled(scale);
    // Measure exact visual ink horizontal bounds so Center/Right ignore asymmetric sidebearings
    let mut pen = 0.0_f32;
    let mut prev = None;
    let mut min_ink_x = f32::MAX;
    let mut max_ink_x = f32::MIN;
    let mut glyphs = Vec::with_capacity(fitted.len());
    for ch in fitted.chars() {
        let gid = font.glyph_id(ch);
        if let Some(pg) = prev {
            pen += scaled.kern(pg, gid);
        }
        let g = gid.with_scale_and_position(scale, point(pen, 0.0));
        if let Some(outlined) = font.outline_glyph(g) {
            let b = outlined.px_bounds();
            min_ink_x = min_ink_x.min(b.min.x);
            max_ink_x = max_ink_x.max(b.max.x);
            glyphs.push(outlined);
        }
        pen += scaled.h_advance(gid);
        prev = Some(gid);
    }
    if glyphs.is_empty() {
        return;
    }
    let ink_w = (max_ink_x - min_ink_x).max(0.0);
    let shift_x = match align {
        TextAlign::Left => (x - min_ink_x).round(),
        TextAlign::Center => (x + (box_w - ink_w) * 0.5 - min_ink_x).round(),
        TextAlign::Right => (x + box_w - max_ink_x).round(),
    };
    // Exact Inter cap-height optical baseline (so uppercase labels, numbers & subtitles lock dead-center)
    let cap_h = em_px * (1490.0 / 2048.0);
    let baseline_y = (cy + cap_h * 0.5).round();
    for outlined in glyphs {
        let b = outlined.px_bounds();
        let ox = (b.min.x + shift_x).floor() as i32;
        let oy = (b.min.y + baseline_y).floor() as i32;
        outlined.draw(|gx, gy, cov| {
            if cov > 0.002 {
                canvas.blend_px_linear(ox + gx as i32, oy + gy as i32, col, cov);
            }
        });
    }
}

fn measure_ink_w(text: &str, em_px: f32, weight: FontWeight) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    let font = pick_font(weight);
    let scale = em_to_px_scale(font, em_px);
    let scaled = font.as_scaled(scale);
    let mut pen = 0.0_f32;
    let mut prev = None;
    let mut min_x = f32::MAX;
    let mut max_x = f32::MIN;
    for ch in text.chars() {
        let gid = font.glyph_id(ch);
        if let Some(pg) = prev {
            pen += scaled.kern(pg, gid);
        }
        if let Some(out) = font.outline_glyph(gid.with_scale_and_position(scale, point(pen, 0.0))) {
            let b = out.px_bounds();
            min_x = min_x.min(b.min.x);
            max_x = max_x.max(b.max.x);
        }
        pen += scaled.h_advance(gid);
        prev = Some(gid);
    }
    if min_x < max_x {
        max_x - min_x
    } else {
        pen.max(0.0)
    }
}

    fn draw_led_dot(&mut self, cx: f32, cy: f32, s: f32, rgb: [u8; 3]) {
        let c = Rgba::new(rgb[0], rgb[1], rgb[2], 1.0);
        self.fill_circle(cx, cy, 4.9 * s, c.with_alpha(0.24));
        self.fill_circle(cx, cy, 3.0 * s, c);
        self.stroke_circle(cx, cy, 3.0 * s, (0.75 * s).max(0.6), Rgba::new(255, 255, 255, 0.35));
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_text(
        &mut self,
        text: &str,
        x: f32,
        cy: f32,
        box_w: f32,
        em_px: f32,
        weight: FontWeight,
        col: Rgba,
        align: TextAlign,
    ) {
        Self::draw_text_inner(self, text, x, cy, box_w, em_px, weight, col, align);
    }
}

struct OverlayScene {
    base: Canvas,
    icon_cx: f32,
    icon_cy: f32,
    scale: f32,
    compact_hero: bool,
    icon: OverlayIcon,
    progress: Option<f32>,
    dot_color: Option<[u8; 3]>,
}

impl OverlayScene {
    #[allow(clippy::too_many_arguments)]
    fn compose_frame(
        &self,
        phase_s: f32,
        mute_t: f32,
        tel: &OverlayTelemetry,
        disp_out_peak: f32,
        disp_spec: &[f32; 10],
        disp_mic_peak: f32,
    ) -> Canvas {
        let mut frame = Canvas {
            w: self.base.w,
            h: self.base.h,
            px: self.base.px.clone(),
        };
        frame.draw_icon_firmx(
            self.icon,
            self.icon_cx,
            self.icon_cy,
            self.scale,
            self.compact_hero,
            phase_s,
            self.progress,
            mute_t,
            self.dot_color,
            tel,
            disp_out_peak,
            disp_spec,
            disp_mic_peak,
        );
        frame
    }
}

fn render_scene(ev: &OverlayEvent, dpi_scale: f32) -> OverlayScene {
    let user_scale = (ev.settings.scale_pct.clamp(75, 140) as f32) / 100.0;
    let s = (dpi_scale * user_scale).clamp(0.75, 3.0);
    let ps = |v: f32| -> f32 { v * s };

    let bg_alpha = (ev.settings.opacity_pct.clamp(50, 100) as f32 / 100.0) * 0.96;
    let bg = Rgba::new(11, 12, 17, bg_alpha);
    let border = Rgba::new(255, 255, 255, 0.19);
    let accent = if ev.alert { ALERT_RED } else { INK_PURE };
    let track_bg = Rgba::new(255, 255, 255, 0.14);
    let title_up = ev.title.to_uppercase();
    let pad_sh = ps(12.0).round();
    let pad_sh_b = ps(14.0).round();
    let pad_sh_t = ps(10.0).round();
    let dot_r = ps(3.0);
    let dot_gap = ps(6.5);
    let dot_slot = if ev.dot_color.is_some() { dot_r * 2.0 + dot_gap } else { 0.0 };

    // Shared exact vertical stack helper: optically centers (eyebrow + subtitle) cap-heights around `cy`
    let stack_cys = |cy: f32, f_t: f32, f_s: f32, gap: f32| -> (f32, f32) {
        let ch_t = f_t * (1490.0 / 2048.0);
        let ch_s = f_s * (1490.0 / 2048.0);
        let total = ch_t + gap + ch_s;
        let top = cy - total * 0.5;
        (top + ch_t * 0.5, top + ch_t + gap + ch_s * 0.5)
    };

    match ev.settings.style {
        OverlayStyle::CapsulePill => {
            let has_bar = ev.progress.is_some();
            let f_title = ps(10.0);
            let f_sub = ps(13.8);
            let f_badge = ps(14.0);
            let tw = measure_text_w(&title_up, f_title, FontWeight::Med);
            let sw = measure_text_w(&ev.subtitle, f_sub, FontWeight::Semi) + dot_slot;
            let bw = measure_text_w(&ev.badge, f_badge, FontWeight::Semi);

            let icon_cx = pad_sh + ps(30.0);
            let text_x = pad_sh + ps(54.0);
            let right_inset = ps(22.0);
            let badge_w = bw.max(ps(36.0)) + ps(6.0);
            let max_inner = ps(548.0);
            let ch = ps(76.0).round() as usize;
            let card_b = ch as f32 - pad_sh_b;
            let card_cy = (pad_sh_t + card_b) * 0.5;

            let (inner_w, bar_geom) = if has_bar {
                let bar_w = ps(84.0);
                let gap_tb = ps(16.0);
                let gap_bb = ps(12.0);
                let txt_need = tw.max(sw).max(ps(116.0)) + ps(4.0);
                let w = (ps(54.0) + txt_need + gap_tb + bar_w + gap_bb + badge_w + right_inset)
                    .clamp(ps(336.0), max_inner);
                (w, Some((bar_w, gap_tb, gap_bb)))
            } else {
                let gap_tb = ps(18.0);
                let txt_need = tw.max(sw).max(ps(118.0)) + ps(4.0);
                let w = (ps(54.0) + txt_need + gap_tb + badge_w + right_inset)
                    .clamp(ps(286.0), max_inner);
                (w, None)
            };
            let cw = (inner_w + pad_sh * 2.0).round() as usize;
            let card_r = cw as f32 - pad_sh;
            let mut c = Canvas::new(cw, ch);
            c.draw_shadow_card(pad_sh, pad_sh_t, card_r, card_b, ps(26.0), s, bg, border);

            let badge_x = card_r - right_inset - badge_w;
            let txt_w = if let Some((bar_w, gap_tb, gap_bb)) = bar_geom {
                let bx1 = badge_x - gap_bb;
                let bx0 = bx1 - bar_w;
                c.fill_round_rect(bx0, card_cy - ps(2.2), bx1, card_cy + ps(2.2), ps(2.2), track_bg);
                if let Some(p) = ev.progress {
                    let fw = ((bx1 - bx0) * p.clamp(0.0, 1.0)).max(if p > 0.01 { ps(4.0) } else { 0.0 });
                    if fw > 0.5 {
                        c.fill_round_rect(bx0, card_cy - ps(2.2), bx0 + fw, card_cy + ps(2.2), ps(2.2), accent);
                    }
                }
                (bx0 - gap_tb - text_x).max(ps(60.0))
            } else {
                (badge_x - ps(16.0) - text_x).max(ps(60.0))
            };

            let (title_cy, sub_cy) = stack_cys(card_cy, f_title, f_sub, ps(6.8));
            c.draw_text(&title_up, text_x, title_cy, txt_w, f_title, FontWeight::Med, INK_DIM, TextAlign::Left);
            if let Some(rgb) = ev.dot_color {
                c.draw_led_dot(text_x + dot_r, sub_cy, s, rgb);
            }
            c.draw_text(&ev.subtitle, text_x + dot_slot, sub_cy, (txt_w - dot_slot).max(ps(36.0)), f_sub, FontWeight::Semi, INK_PURE, TextAlign::Left);
            c.draw_text(&ev.badge, badge_x, card_cy, badge_w, f_badge, FontWeight::Semi, accent, TextAlign::Right);
            OverlayScene {
                base: c,
                icon_cx,
                icon_cy: card_cy,
                scale: s,
                compact_hero: false,
                icon: ev.icon,
                progress: ev.progress,
                dot_color: ev.dot_color,
            }
        }
        OverlayStyle::SegmentBar => {
            let has_bar = ev.progress.is_some();
            let f_title = ps(10.0);
            let f_sub = ps(13.8);
            let f_badge = ps(14.0);
            let tw = measure_text_w(&title_up, f_title, FontWeight::Med);
            let sw = measure_text_w(&ev.subtitle, f_sub, FontWeight::Semi) + dot_slot;
            let bw = measure_text_w(&ev.badge, f_badge, FontWeight::Semi);

            let icon_cx = pad_sh + ps(30.0);
            let text_x = pad_sh + ps(54.0);
            let right_inset = ps(22.0);
            let badge_w = bw.max(ps(38.0)) + ps(6.0);
            let max_inner = ps(568.0);
            let ch = ps(78.0).round() as usize;
            let card_b = ch as f32 - pad_sh_b;
            let card_cy = (pad_sh_t + card_b) * 0.5;
            let meter_w = ps(9.0 * 9.0 + 5.8);

            let inner_w = if has_bar {
                let gap_tb = ps(16.0);
                let gap_mb = ps(14.0);
                let txt_need = tw.max(sw).max(ps(130.0)) + ps(4.0);
                (ps(54.0) + txt_need + gap_tb + meter_w + gap_mb + badge_w + right_inset)
                    .clamp(ps(384.0), max_inner)
            } else {
                let gap_tb = ps(18.0);
                let txt_need = tw.max(sw).max(ps(160.0)) + ps(4.0);
                (ps(54.0) + txt_need + gap_tb + badge_w + right_inset)
                    .clamp(ps(332.0), max_inner)
            };
            let cw = (inner_w + pad_sh * 2.0).round() as usize;
            let card_r = cw as f32 - pad_sh;
            let mut c = Canvas::new(cw, ch);
            c.draw_shadow_card(pad_sh, pad_sh_t, card_r, card_b, ps(13.0), s, bg, border);

            let badge_x = card_r - right_inset - badge_w;
            let txt_w = if let Some(p) = ev.progress {
                let on_cnt = (p.clamp(0.0, 1.0) * 10.0).round() as usize;
                let mut sx = badge_x - ps(14.0) - meter_w;
                let seg_x0 = sx;
                for i in 0..10 {
                    let col = if i < on_cnt { accent } else { track_bg };
                    c.fill_round_rect(sx, card_cy - ps(7.0), sx + ps(5.8), card_cy + ps(7.0), ps(2.0), col);
                    sx += ps(9.0);
                }
                (seg_x0 - ps(16.0) - text_x).max(ps(60.0))
            } else {
                (badge_x - ps(16.0) - text_x).max(ps(60.0))
            };

            let (title_cy, sub_cy) = stack_cys(card_cy, f_title, f_sub, ps(6.8));
            c.draw_text(&title_up, text_x, title_cy, txt_w, f_title, FontWeight::Med, INK_DIM, TextAlign::Left);
            if let Some(rgb) = ev.dot_color {
                c.draw_led_dot(text_x + dot_r, sub_cy, s, rgb);
            }
            c.draw_text(&ev.subtitle, text_x + dot_slot, sub_cy, (txt_w - dot_slot).max(ps(36.0)), f_sub, FontWeight::Semi, INK_PURE, TextAlign::Left);
            c.draw_text(&ev.badge, badge_x, card_cy, badge_w, f_badge, FontWeight::Semi, accent, TextAlign::Right);
            OverlayScene {
                base: c,
                icon_cx,
                icon_cy: card_cy,
                scale: s,
                compact_hero: false,
                icon: ev.icon,
                progress: ev.progress,
                dot_color: ev.dot_color,
            }
        }
        OverlayStyle::TelemetryCard => {
            let has_bar = ev.progress.is_some();
            let f_title = ps(10.0);
            let f_sub = ps(13.5);
            let f_badge = ps(20.0);
            let tw = measure_text_w(&title_up, f_title, FontWeight::Med);
            let raw_sw = Canvas::measure_ink_w(&ev.subtitle, f_sub, FontWeight::Med);
            let total_sub_w = raw_sw + dot_slot;
            let bw = measure_text_w(&ev.badge, f_badge, FontWeight::Semi);

            let pad_x = ps(18.0);
            let icon_slot = ps(32.0);
            let gap_tb = ps(14.0);
            let badge_w = bw.max(ps(44.0)) + ps(6.0);
            let top_need = pad_x + icon_slot + tw + gap_tb + badge_w + pad_x;
            let sub_need = pad_x + total_sub_w + pad_x + ps(8.0);
            let inner_w = top_need.max(sub_need).clamp(ps(250.0), ps(528.0));
            let cw = (inner_w + pad_sh * 2.0).round() as usize;
            let ch = ps(if has_bar { 108.0 } else { 94.0 }).round() as usize;
            let card_r = cw as f32 - pad_sh;
            let card_b = ch as f32 - pad_sh_b;
            let left_x = pad_sh + pad_x;
            let right_x = card_r - pad_x;

            let mut c = Canvas::new(cw, ch);
            c.draw_shadow_card(pad_sh, pad_sh_t, card_r, card_b, ps(13.0), s, bg, border);
            let rail_r = pad_sh + ps(3.2);
            c.fill_round_rect(pad_sh, pad_sh_t + ps(11.0), rail_r, card_b - ps(11.0), ps(1.6), accent);

            // Perfectly balanced vertical rhythm: equal top/mid/bottom optical gaps
            let (row_cy, sub_cy) = if has_bar {
                (pad_sh_t + ps(22.5), pad_sh_t + ps(48.0))
            } else {
                (pad_sh_t + ps(23.5), pad_sh_t + ps(51.5))
            };
            let badge_x = right_x - badge_w;
            let title_x = left_x + icon_slot;
            let title_w = (badge_x - title_x - ps(8.0)).max(ps(48.0));

            c.draw_text(&title_up, title_x, row_cy, title_w, f_title, FontWeight::Med, INK_DIM, TextAlign::Left);
            c.draw_text(&ev.badge, badge_x, row_cy, badge_w, f_badge, FontWeight::Semi, accent, TextAlign::Right);
            // Center subtitle optically across the card surface clear of the left accent rail
            let sub_cx = (rail_r + card_r) * 0.5;
            if let Some(rgb) = ev.dot_color {
                let start_x = (sub_cx - total_sub_w * 0.5).round();
                c.draw_led_dot(start_x + dot_r, sub_cy, s, rgb);
                c.draw_text(&ev.subtitle, start_x + dot_slot, sub_cy, raw_sw + ps(6.0), f_sub, FontWeight::Med, INK_HIGH, TextAlign::Left);
            } else {
                c.draw_text(&ev.subtitle, left_x, sub_cy, (right_x - left_x).max(ps(60.0)), f_sub, FontWeight::Med, INK_HIGH, TextAlign::Center);
            }

            if let Some(p) = ev.progress {
                let by0 = card_b - ps(16.0);
                let by1 = by0 + ps(4.2);
                c.fill_round_rect(left_x, by0, right_x, by1, ps(2.1), track_bg);
                let fw = ((right_x - left_x) * p.clamp(0.0, 1.0)).max(if p > 0.01 { ps(4.0) } else { 0.0 });
                if fw > 0.5 {
                    c.fill_round_rect(left_x, by0, left_x + fw, by1, ps(2.1), accent);
                }
            }
            OverlayScene {
                base: c,
                icon_cx: left_x + ps(12.0),
                icon_cy: row_cy,
                scale: s,
                compact_hero: true,
                icon: ev.icon,
                progress: ev.progress,
                dot_color: ev.dot_color,
            }
        }
        OverlayStyle::CompactStrip => {
            if let Some(p) = ev.progress {
                let f_badge = ps(13.0);
                let bw = measure_text_w(&ev.badge, f_badge, FontWeight::Semi);
                let inner_w = (bw + ps(28.0)).clamp(ps(64.0), ps(128.0));
                let cw = (inner_w + pad_sh * 2.0).round() as usize;
                let ch = ps(196.0).round() as usize;
                let card_r = cw as f32 - pad_sh;
                let card_b = ch as f32 - pad_sh_b;
                let mut c = Canvas::new(cw, ch);
                c.draw_shadow_card(pad_sh, pad_sh_t, card_r, card_b, ps(15.0), s, bg, border);
                let card_cx = (pad_sh + card_r) * 0.5;
                c.draw_text(&ev.badge, pad_sh, pad_sh_t + ps(20.0), card_r - pad_sh, f_badge, FontWeight::Semi, accent, TextAlign::Center);
                let tx = card_cx.round();
                let ty0 = pad_sh_t + ps(39.0);
                let ty1 = card_b - ps(43.0);
                c.fill_round_rect(tx - ps(3.0), ty0, tx + ps(3.0), ty1, ps(3.0), track_bg);
                let fh = ((ty1 - ty0) * p.clamp(0.0, 1.0)).max(if p > 0.01 { ps(5.0) } else { 0.0 });
                if fh > 0.5 {
                    c.fill_round_rect(tx - ps(3.0), ty1 - fh, tx + ps(3.0), ty1, ps(3.0), accent);
                }
                OverlayScene {
                    base: c,
                    icon_cx: tx,
                    icon_cy: card_b - ps(21.0),
                    scale: s,
                    compact_hero: true,
                    icon: ev.icon,
                    progress: ev.progress,
                    dot_color: ev.dot_color,
                }
            } else {
                let f_title = ps(10.0);
                let f_sub = ps(13.5);
                let f_badge = ps(13.5);
                let tw = measure_text_w(&title_up, f_title, FontWeight::Med);
                let sw = measure_text_w(&ev.subtitle, f_sub, FontWeight::Semi) + dot_slot;
                let bw = measure_text_w(&ev.badge, f_badge, FontWeight::Semi);

                let icon_cx = pad_sh + ps(30.0);
                let text_x = pad_sh + ps(54.0);
                let right_inset = ps(22.0);
                let badge_w = bw.max(ps(38.0)) + ps(6.0);
                let txt_need = tw.max(sw).max(ps(110.0)) + ps(4.0);
                let inner_w = (ps(54.0) + txt_need + ps(16.0) + badge_w + right_inset)
                    .clamp(ps(268.0), ps(548.0));
                let cw = (inner_w + pad_sh * 2.0).round() as usize;
                let ch = ps(76.0).round() as usize;
                let card_r = cw as f32 - pad_sh;
                let card_b = ch as f32 - pad_sh_b;
                let card_cy = (pad_sh_t + card_b) * 0.5;
                let mut c = Canvas::new(cw, ch);
                c.draw_shadow_card(pad_sh, pad_sh_t, card_r, card_b, ps(14.0), s, bg, border);
                let badge_x = card_r - right_inset - badge_w;
                let txt_w = (badge_x - ps(16.0) - text_x).max(ps(60.0));
                let (title_cy, sub_cy) = stack_cys(card_cy, f_title, f_sub, ps(6.8));
                c.draw_text(&title_up, text_x, title_cy, txt_w, f_title, FontWeight::Med, INK_DIM, TextAlign::Left);
                if let Some(rgb) = ev.dot_color {
                    c.draw_led_dot(text_x + dot_r, sub_cy, s, rgb);
                }
                c.draw_text(&ev.subtitle, text_x + dot_slot, sub_cy, (txt_w - dot_slot).max(ps(36.0)), f_sub, FontWeight::Semi, INK_PURE, TextAlign::Left);
                c.draw_text(&ev.badge, badge_x, card_cy, badge_w, f_badge, FontWeight::Semi, accent, TextAlign::Right);
                OverlayScene {
                    base: c,
                    icon_cx,
                    icon_cy: card_cy,
                    scale: s,
                    compact_hero: false,
                    icon: ev.icon,
                    progress: ev.progress,
                    dot_color: ev.dot_color,
                }
            }
        }
    }
}

fn target_origin(
    mon: &MonitorMetrics,
    settings: &OverlaySettings,
    w: i32,
    h: i32,
    slide_px: i32,
) -> (i32, i32) {
    let pad = (20.0 * mon.dpi_scale).round() as i32;
    let ox = (settings.offset_x.clamp(-240, 240) as f32 * mon.dpi_scale).round() as i32;
    let oy = (settings.offset_y.clamp(-240, 240) as f32 * mon.dpi_scale).round() as i32;
    let cx = mon.left + (mon.right - mon.left - w) / 2;
    let cy = mon.top + (mon.bottom - mon.top - h) / 2;
    let (bx, by, dx, dy) = match settings.position {
        OverlayPosition::TopLeft => (mon.left + pad, mon.top + pad, 0, -slide_px),
        OverlayPosition::TopCenter => (cx, mon.top + pad, 0, -slide_px),
        OverlayPosition::TopRight => (mon.right - w - pad, mon.top + pad, 0, -slide_px),
        OverlayPosition::MidLeft => (mon.left + pad, cy, -slide_px, 0),
        OverlayPosition::MidRight => (mon.right - w - pad, cy, slide_px, 0),
        OverlayPosition::BottomLeft => (mon.left + pad, mon.bottom - h - pad, 0, slide_px),
        OverlayPosition::BottomCenter => (cx, mon.bottom - h - pad, 0, slide_px),
        OverlayPosition::BottomRight => (mon.right - w - pad, mon.bottom - h - pad, 0, slide_px),
    };
    let max_x = (mon.right - w).max(mon.left);
    let max_y = (mon.bottom - h).max(mon.top);
    // Clamp the resting anchor first, then apply swipe offset so screen edges never clip the slide
    let rx = (bx + ox).clamp(mon.left, max_x);
    let ry = (by + oy).clamp(mon.top, max_y);
    (rx + dx, ry + dy)
}

unsafe fn push_layered(
    hwnd: windows_sys::Win32::Foundation::HWND,
    canvas: &Canvas,
    x: i32,
    y: i32,
    alpha_01: f32,
) {
    use windows_sys::Win32::Foundation::{POINT, SIZE};
    use windows_sys::Win32::Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, AC_SRC_ALPHA,
        AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{UpdateLayeredWindow, ULW_ALPHA};

    let hdc = CreateCompatibleDC(null_mut());
    if hdc.is_null() {
        return;
    }
    let mut bi: BITMAPINFO = zeroed();
    bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    bi.bmiHeader.biWidth = canvas.w as i32;
    bi.bmiHeader.biHeight = -(canvas.h as i32);
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    bi.bmiHeader.biCompression = BI_RGB;
    let mut bits: *mut c_void = null_mut();
    let hbmp = CreateDIBSection(hdc, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
    if hbmp.is_null() || bits.is_null() {
        DeleteDC(hdc);
        return;
    }
    std::ptr::copy_nonoverlapping(canvas.px.as_ptr(), bits as *mut u32, canvas.px.len());
    let old = SelectObject(hdc, hbmp);
    let dst_pt = POINT { x, y };
    let size = SIZE {
        cx: canvas.w as i32,
        cy: canvas.h as i32,
    };
    let src_pt = POINT { x: 0, y: 0 };
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: (alpha_01.clamp(0.0, 1.0) * 255.0).round() as u8,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    let _ = UpdateLayeredWindow(
        hwnd,
        null_mut(),
        &dst_pt,
        &size,
        hdc,
        &src_pt,
        0,
        &blend,
        ULW_ALPHA,
    );
    SelectObject(hdc, old);
    DeleteObject(hbmp);
    DeleteDC(hdc);
}

fn run_overlay_loop(state: Arc<(Mutex<SharedOverlay>, Condvar)>) {
    use windows_sys::Win32::Graphics::Gdi::ValidateRect;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, PeekMessageW,
        RegisterClassW, SetWindowPos, ShowWindow, TranslateMessage, HWND_TOPMOST, MSG, PM_REMOVE,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOREDRAW, SWP_NOSIZE, SWP_SHOWWINDOW, SW_HIDE,
        SW_SHOWNOACTIVATE, WNDCLASSW, WM_ERASEBKGND, WM_PAINT, WS_EX_LAYERED, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
    };

    unsafe extern "system" fn wnd_proc(
        hwnd: windows_sys::Win32::Foundation::HWND,
        msg: u32,
        wparam: windows_sys::Win32::Foundation::WPARAM,
        lparam: windows_sys::Win32::Foundation::LPARAM,
    ) -> windows_sys::Win32::Foundation::LRESULT {
        match msg {
            WM_ERASEBKGND => 1,
            WM_PAINT => {
                ValidateRect(hwnd, null());
                0
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    unsafe {
        let hinst = GetModuleHandleW(null());
        let cls_name = wide("FirmXSystemOverlayClass");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinst,
            lpszClassName: cls_name.as_ptr(),
            ..zeroed()
        };
        let _ = RegisterClassW(&wc);
        let ex_style = WS_EX_TOPMOST
            | WS_EX_LAYERED
            | WS_EX_TRANSPARENT
            | WS_EX_NOACTIVATE
            | WS_EX_TOOLWINDOW;
        let hwnd = CreateWindowExW(
            ex_style,
            cls_name.as_ptr(),
            wide("FirmX Overlay").as_ptr(),
            WS_POPUP,
            0,
            0,
            320,
            74,
            null_mut(),
            null_mut(),
            hinst,
            null(),
        );
        if hwnd.is_null() {
            return;
        }

        let start_t = Instant::now();
        let mut last_tick = Instant::now();
        let mut last_ev_seq = 0u64;
        let mut last_pin_seq = 0u64;
        let mut was_pinned = false;
        let mut active_ev: Option<OverlayEvent> = None;
        let mut active_scene: Option<OverlayScene> = None;
        let mut active_mon = active_monitor_metrics();
        let mut last_mon_check = Instant::now();
        let mut shown_at = Instant::now();
        let mut visible = false;
        let mut pin_swipe_at: Option<Instant> = None;
        let mut unpin_exit_at: Option<Instant> = None;
        let mut is_animating = false;
        let mut disp_out_peak = 0.0_f32;
        let mut disp_spec = [0.0_f32; 10];
        let mut disp_mic_peak = 0.0_f32;
        let mut spk_mute_t = 0.0_f32;
        let mut spk_mute_from = 0.0_f32;
        let mut spk_mute_to = 0.0_f32;
        let mut spk_mute_at = Instant::now();
        let mut mic_mute_t = 0.0_f32;
        let mut mic_mute_from = 0.0_f32;
        let mut mic_mute_to = 0.0_f32;
        let mut mic_mute_at = Instant::now();

        let trigger_mute_anim = |icon: OverlayIcon,
                                 prev_icon: Option<OverlayIcon>,
                                 spk_t: &mut f32,
                                 spk_from: &mut f32,
                                 spk_to: &mut f32,
                                 spk_at: &mut Instant,
                                 mic_t: &mut f32,
                                 mic_from: &mut f32,
                                 mic_to: &mut f32,
                                 mic_at: &mut Instant| {
            let now = Instant::now();
            match icon {
                OverlayIcon::SpeakerMuted => {
                    let from = if matches!(prev_icon, Some(OverlayIcon::Speaker | OverlayIcon::Output | OverlayIcon::SpeakerMuted)) {
                        *spk_t
                    } else {
                        0.0
                    };
                    *spk_from = from;
                    *spk_to = 1.0;
                    *spk_t = from;
                    *spk_at = now;
                }
                OverlayIcon::Speaker => {
                    let from = if matches!(prev_icon, Some(OverlayIcon::SpeakerMuted | OverlayIcon::Speaker | OverlayIcon::Output)) {
                        *spk_t
                    } else {
                        0.0
                    };
                    *spk_from = from;
                    *spk_to = 0.0;
                    *spk_t = from;
                    *spk_at = now;
                }
                OverlayIcon::MicMuted => {
                    let from = if matches!(prev_icon, Some(OverlayIcon::MicOn | OverlayIcon::MicMuted)) {
                        *mic_t
                    } else {
                        0.0
                    };
                    *mic_from = from;
                    *mic_to = 1.0;
                    *mic_t = from;
                    *mic_at = now;
                }
                OverlayIcon::MicOn => {
                    let from = if matches!(prev_icon, Some(OverlayIcon::MicMuted | OverlayIcon::MicOn)) {
                        *mic_t
                    } else {
                        0.0
                    };
                    *mic_from = from;
                    *mic_to = 0.0;
                    *mic_t = from;
                    *mic_at = now;
                }
                _ => {}
            }
        };
        let step_mute = |cur: &mut f32, from: f32, to: f32, at: Instant| {
            if (*cur - to).abs() > 0.001 {
                let p = (at.elapsed().as_secs_f32() / 0.28).clamp(0.0, 1.0);
                *cur = from + (to - from) * ease_out_cubic(p);
                if p >= 1.0 {
                    *cur = to;
                }
            }
        };
        let smooth_vu = |cur: &mut f32, target: f32, dt: f32| {
            let tau = if target > *cur { 0.006_f32 } else { 0.095_f32 };
            let alpha = 1.0 - (-dt / tau).exp();
            *cur += (target - *cur) * alpha;
            if *cur < 0.0008 && target < 0.0008 {
                *cur = 0.0;
            }
        };
        let smooth_spec = |cur: &mut f32, target: f32, dt: f32| {
            let tau = if target > *cur { 0.004_f32 } else { 0.055_f32 };
            let alpha = 1.0 - (-dt / tau).exp();
            *cur += (target - *cur) * alpha;
            if *cur < 0.0008 && target < 0.0008 {
                *cur = 0.0;
            }
        };

        loop {
            let mut msg: MSG = zeroed();
            while PeekMessageW(&mut msg, hwnd, 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            let (should_quit, is_pinned, new_pin_ev, new_ev, tel) = {
                let mut guard = state.0.lock().unwrap_or_else(|e| e.into_inner());
                let no_event = guard.pin_seq == last_pin_seq
                    && guard.ev_seq == last_ev_seq
                    && !guard.shutdown;
                if no_event {
                    // ~120 fps silky pacing during swipe/morph transitions, calm 20 ms while steady visible
                    let wait_for = if is_animating {
                        Duration::from_millis(8)
                    } else if visible {
                        Duration::from_millis(20)
                    } else {
                        Duration::from_secs(60)
                    };
                    let (g2, _) = state
                        .1
                        .wait_timeout(guard, wait_for)
                        .unwrap_or_else(|e| e.into_inner());
                    guard = g2;
                }
                let q = guard.shutdown;
                let pin_changed = guard.pin_seq != last_pin_seq;
                let ev_changed = guard.ev_seq != last_ev_seq;
                if pin_changed {
                    last_pin_seq = guard.pin_seq;
                }
                if ev_changed {
                    last_ev_seq = guard.ev_seq;
                }
                let is_pin = guard.pinned.is_some();
                let np = if pin_changed { guard.pinned.clone() } else { None };
                let ne = if ev_changed && !is_pin {
                    guard.current.clone()
                } else {
                    None
                };
                (q, is_pin, np, ne, guard.telemetry)
            };
            if should_quit {
                break;
            }

            let dt = last_tick.elapsed().as_secs_f32().clamp(0.001, 0.1);
            last_tick = Instant::now();
            smooth_vu(&mut disp_out_peak, tel.out_peak, dt);
            smooth_vu(&mut disp_mic_peak, tel.mic_peak, dt);
            for i in 0..10 {
                smooth_spec(&mut disp_spec[i], tel.spectrum[i].clamp(0.0, 1.0), dt);
            }
            let phase_s = start_t.elapsed().as_secs_f32();
            step_mute(&mut spk_mute_t, spk_mute_from, spk_mute_to, spk_mute_at);
            step_mute(&mut mic_mute_t, mic_mute_from, mic_mute_to, mic_mute_at);
            let mute_animating = (spk_mute_t - spk_mute_to).abs() > 0.002
                || (mic_mute_t - mic_mute_to).abs() > 0.002;
            is_animating = mute_animating;

            if is_pinned {
                unpin_exit_at = None;
                let fresh_pin_open = !was_pinned;
                was_pinned = true;
                if let Some(ev) = new_pin_ev {
                    let content_changed = match &active_ev {
                        None => true,
                        Some(prev) => {
                            prev.icon != ev.icon
                                || prev.title != ev.title
                                || prev.subtitle != ev.subtitle
                                || prev.settings.style != ev.settings.style
                                || prev.settings.position != ev.settings.position
                        }
                    };
                    let prev_icon = active_ev.as_ref().map(|e| e.icon);
                    trigger_mute_anim(
                        ev.icon,
                        prev_icon,
                        &mut spk_mute_t,
                        &mut spk_mute_from,
                        &mut spk_mute_to,
                        &mut spk_mute_at,
                        &mut mic_mute_t,
                        &mut mic_mute_from,
                        &mut mic_mute_to,
                        &mut mic_mute_at,
                    );
                    if fresh_pin_open || content_changed {
                        pin_swipe_at = Some(Instant::now());
                    }
                    active_mon = active_monitor_metrics();
                    last_mon_check = Instant::now();
                    active_scene = Some(render_scene(&ev, active_mon.dpi_scale));
                    active_ev = Some(ev);
                } else if last_mon_check.elapsed() >= Duration::from_millis(400) {
                    let mon_now = active_monitor_metrics();
                    last_mon_check = Instant::now();
                    if (mon_now.dpi_scale - active_mon.dpi_scale).abs() > 0.01 {
                        if let Some(ref ev) = active_ev {
                            active_scene = Some(render_scene(ev, mon_now.dpi_scale));
                        }
                    }
                    active_mon = mon_now;
                }
                if let (Some(ev), Some(scene)) = (&active_ev, &active_scene) {
                    let icon_mute_t = match ev.icon {
                        OverlayIcon::Speaker | OverlayIcon::SpeakerMuted => spk_mute_t,
                        OverlayIcon::MicOn | OverlayIcon::MicMuted => mic_mute_t,
                        _ => 0.0,
                    };
                    let (pin_alpha, pin_slide) = if let Some(sa) = pin_swipe_at {
                        let p = (sa.elapsed().as_secs_f32() / 0.24).clamp(0.0, 1.0);
                        if p < 1.0 {
                            is_animating = true;
                            let e = ease_out_cubic(p);
                            (0.15 + 0.85 * e, ((1.0 - e) * 32.0 * active_mon.dpi_scale).round() as i32)
                        } else {
                            pin_swipe_at = None;
                            (1.0, 0)
                        }
                    } else {
                        (1.0, 0)
                    };
                    OVERLAY_VISIBLE.store(true, Ordering::Relaxed);
                    OVERLAY_MIC_VISIBLE.store(
                        matches!(ev.icon, OverlayIcon::MicOn | OverlayIcon::MicMuted),
                        Ordering::Relaxed,
                    );
                    let frame = scene.compose_frame(phase_s, icon_mute_t, &tel, disp_out_peak, &disp_spec, disp_mic_peak);
                    let (x, y) = target_origin(&active_mon, &ev.settings, frame.w as i32, frame.h as i32, pin_slide);
                    push_layered(hwnd, &frame, x, y, pin_alpha);
                    if !visible {
                        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                        let _ = SetWindowPos(
                            hwnd,
                            HWND_TOPMOST,
                            0,
                            0,
                            0,
                            0,
                            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOREDRAW | SWP_SHOWWINDOW,
                        );
                        visible = true;
                    } else {
                        let _ = SetWindowPos(
                            hwnd,
                            HWND_TOPMOST,
                            0,
                            0,
                            0,
                            0,
                            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOREDRAW,
                        );
                    }
                }
                continue;
            }

            if was_pinned {
                if let Some(ev) = new_ev.clone() {
                    was_pinned = false;
                    unpin_exit_at = None;
                    pin_swipe_at = None;
                    let _ = ev;
                } else {
                    let exit_at = *unpin_exit_at.get_or_insert_with(Instant::now);
                    let p = (exit_at.elapsed().as_secs_f32() / 0.20).clamp(0.0, 1.0);
                    if p < 1.0 {
                        is_animating = true;
                        if let (Some(ev), Some(scene)) = (&active_ev, &active_scene) {
                            let e = ease_in_cubic(p);
                            let alpha = 1.0 - e;
                            let slide = (e * 28.0 * active_mon.dpi_scale).round() as i32;
                            let icon_mute_t = match ev.icon {
                                OverlayIcon::Speaker | OverlayIcon::SpeakerMuted => spk_mute_t,
                                OverlayIcon::MicOn | OverlayIcon::MicMuted => mic_mute_t,
                                _ => 0.0,
                            };
                            let frame = scene.compose_frame(phase_s, icon_mute_t, &tel, disp_out_peak, &disp_spec, disp_mic_peak);
                            let (x, y) = target_origin(&active_mon, &ev.settings, frame.w as i32, frame.h as i32, slide);
                            push_layered(hwnd, &frame, x, y, alpha);
                        }
                        continue;
                    }
                    was_pinned = false;
                    unpin_exit_at = None;
                    pin_swipe_at = None;
                    let _ = ShowWindow(hwnd, SW_HIDE);
                    visible = false;
                    OVERLAY_VISIBLE.store(false, Ordering::Relaxed);
                    OVERLAY_MIC_VISIBLE.store(false, Ordering::Relaxed);
                    active_ev = None;
                    active_scene = None;
                    continue;
                }
            }

            if let Some(ev) = new_ev {
                let was_visible = visible;
                let same_kind = active_ev
                    .as_ref()
                    .is_some_and(|p| p.icon == ev.icon && p.title == ev.title && p.settings.style == ev.settings.style);
                let prev_icon = active_ev.as_ref().map(|e| e.icon);
                trigger_mute_anim(
                    ev.icon,
                    prev_icon,
                    &mut spk_mute_t,
                    &mut spk_mute_from,
                    &mut spk_mute_to,
                    &mut spk_mute_at,
                    &mut mic_mute_t,
                    &mut mic_mute_from,
                    &mut mic_mute_to,
                    &mut mic_mute_at,
                );
                active_mon = active_monitor_metrics();
                last_mon_check = Instant::now();
                active_scene = Some(render_scene(&ev, active_mon.dpi_scale));
                let now = Instant::now();
                // Keep steady-state open when tapping volume repeatedly, but swipe cleanly on new events/Test Overlay
                shown_at = if was_visible
                    && same_kind
                    && now.saturating_duration_since(shown_at) >= Duration::from_millis(260)
                {
                    now.checked_sub(Duration::from_millis(260)).unwrap_or(now)
                } else {
                    now
                };
                active_ev = Some(ev);
                if !visible {
                    visible = true;
                }
            }

            if visible {
                if let (Some(ev), Some(scene)) = (&active_ev, &active_scene) {
                    let elapsed_ms = shown_at.elapsed().as_secs_f32() * 1000.0;
                    let hold_ms = ev.settings.duration_ds.clamp(10, 50) as f32 * 100.0;
                    let fade_in = 260.0_f32;
                    let fade_out = 220.0_f32;
                    let total_ms = fade_in + hold_ms + fade_out;
                    if elapsed_ms >= total_ms {
                        let _ = ShowWindow(hwnd, SW_HIDE);
                        visible = false;
                        OVERLAY_VISIBLE.store(false, Ordering::Relaxed);
                        OVERLAY_MIC_VISIBLE.store(false, Ordering::Relaxed);
                        active_ev = None;
                        active_scene = None;
                    } else {
                        OVERLAY_VISIBLE.store(true, Ordering::Relaxed);
                        OVERLAY_MIC_VISIBLE.store(
                            matches!(ev.icon, OverlayIcon::MicOn | OverlayIcon::MicMuted),
                            Ordering::Relaxed,
                        );
                        let (alpha, slide_px) = if elapsed_ms < fade_in {
                            is_animating = true;
                            let e = ease_out_cubic(elapsed_ms / fade_in);
                            (e, ((1.0 - e) * 38.0).round() as i32)
                        } else if elapsed_ms > fade_in + hold_ms {
                            is_animating = true;
                            let t = ((elapsed_ms - fade_in - hold_ms) / fade_out).clamp(0.0, 1.0);
                            let e = ease_in_cubic(t);
                            (1.0 - e, (e * 30.0).round() as i32)
                        } else {
                            (1.0, 0)
                        };
                        let icon_mute_t = match ev.icon {
                            OverlayIcon::Speaker | OverlayIcon::SpeakerMuted => spk_mute_t,
                            OverlayIcon::MicOn | OverlayIcon::MicMuted => mic_mute_t,
                            _ => 0.0,
                        };
                        let frame = scene.compose_frame(phase_s, icon_mute_t, &tel, disp_out_peak, &disp_spec, disp_mic_peak);
                        let scaled_slide = (slide_px as f32 * active_mon.dpi_scale).round() as i32;
                        let (x, y) = target_origin(
                            &active_mon,
                            &ev.settings,
                            frame.w as i32,
                            frame.h as i32,
                            scaled_slide,
                        );
                        push_layered(hwnd, &frame, x, y, alpha);
                        let _ = SetWindowPos(
                            hwnd,
                            HWND_TOPMOST,
                            0,
                            0,
                            0,
                            0,
                            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOREDRAW | SWP_SHOWWINDOW,
                        );
                    }
                }
            }
        }

        OVERLAY_VISIBLE.store(false, Ordering::Relaxed);
        OVERLAY_MIC_VISIBLE.store(false, Ordering::Relaxed);
        DestroyWindow(hwnd);
    }
}
