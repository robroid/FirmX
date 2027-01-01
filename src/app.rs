//! Minimal obsidian black-and-white dark UI for FirmX (multi-device peripheral suite;
//! currently supporting Ajazz AJ139 Pro 4K),
//! typeset in Inter Variable with static Inter fallbacks.

use crate::headset::{
    set_app_mixer_active, set_headset_meters_active, spawn_headset_worker, HeadsetCommand,
    HeadsetEvent, HeadsetLinkMode, HeadsetSnapshot,
};
use crate::audio_dsp::{DspEngineMode, EqPreset, HeadsetSettings, MicEffect};
use crate::logo;
use crate::protocol::{
    format_hex, ButtonAction, ConnectionKind, DpiLedMode, DpiStage, MouseConfig, SensorMode,
    PEAK_TIME_OPTIONS_SECS, POLLING_RATES, SLEEP_OPTIONS_SECS,
};
use crate::tray::{
    apply_dark_titlebar, hide_own_window, is_autostart_enabled, is_own_window_maximized,
    is_own_window_minimized, is_own_window_visible, open_classic_mouse_properties, open_windows_mouse_settings,
    read_polling_rate_stats, read_win_pointer_settings, reset_polling_meter,
    set_autostart_enabled, set_polling_meter_active, show_own_window, take_autostart_dirty,
    TrayAction, TrayHandle, WinPointerClient, WinPointerSettings, APP_VERSION,
};
use crate::worker::{
    apply_perceptual_brightness, battery_tier_index, friendly_action, sample_effect_rgb,
    spawn_worker, ActiveEffect, DeviceSnapshot, EffectPace, LedEffect, PacketLogEntry,
    SystemDiagnostics, UiCommand, UpdateState, WorkerEvent, DEFAULT_BATTERY_TIER_COLORS,
};
use eframe::egui::{
    self, pos2, vec2, Align, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId,
    Frame, Layout, Margin, Pos2, Rect, Response, RichText, ScrollArea, Sense, Stroke, StrokeKind,
    Ui, Vec2,
};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

// --- Bundled Inter Variable + static Inter weights (SIL OFL 1.1) ---
const FONT_INTER_VAR: &[u8] = include_bytes!("../assets/fonts/InterVariable.ttf");
pub const FONT_INTER_REG: &[u8] = include_bytes!("../assets/fonts/Inter-Regular.ttf");
pub const FONT_INTER_MED: &[u8] = include_bytes!("../assets/fonts/Inter-Medium.ttf");
pub const FONT_INTER_SEMI: &[u8] = include_bytes!("../assets/fonts/Inter-SemiBold.ttf");

const FAM_MEDIUM: &str = "inter-medium";
const FAM_SEMIBOLD: &str = "inter-semibold";

// --- Pure Obsidian Monochrome Palette ---
pub(crate) const BG_VOID: Color32 = Color32::from_rgb(6, 6, 7);       // #060607 main canvas
pub(crate) const BG_RAIL: Color32 = Color32::from_rgb(10, 10, 12);    // #0A0A0C sidebar & caption bar
pub(crate) const BG_STAGE: Color32 = Color32::from_rgb(9, 9, 11);     // #09090B hardware hero stage
pub(crate) const BG_CARD: Color32 = Color32::from_rgb(15, 15, 18);    // #0F0F12 primary card surface
pub(crate) const BG_TRACK: Color32 = Color32::from_rgb(22, 22, 26);   // #16161A inset tracks & controls
pub(crate) const BG_HOVER: Color32 = Color32::from_rgb(31, 31, 37);   // #1F1F25 hover lift
pub(crate) const BORDER_HAIR: Color32 = Color32::from_rgb(31, 31, 36);   // #1F1F24 hairline stroke
pub(crate) const BORDER_SUB: Color32 = Color32::from_rgb(42, 42, 49);    // #2A2A31 subtle elevated stroke
pub(crate) const BORDER_STRONG: Color32 = Color32::from_rgb(72, 72, 82); // #484852 active hover rim

pub(crate) const INK_PURE: Color32 = Color32::from_rgb(255, 255, 255); // #FFFFFF inverted fills & primary data
pub(crate) const INK_HIGH: Color32 = Color32::from_rgb(244, 244, 245); // #F4F4F5 headings & active text
pub(crate) const INK_MID: Color32 = Color32::from_rgb(161, 161, 170);  // #A1A1AA secondary text
pub(crate) const INK_DIM: Color32 = Color32::from_rgb(126, 126, 138);  // #7E7E8A quiet captions & eyebrows
pub(crate) const INK_ON_LIGHT: Color32 = Color32::from_rgb(9, 9, 11);  // #09090B ink on pure white pills
pub(crate) const ALERT_RED: Color32 = Color32::from_rgb(239, 68, 68);  // #EF4444 critical disconnect / low bat only
pub(crate) const EMERALD: Color32 = Color32::from_rgb(74, 222, 128);   // #4ADE80 charging accent

const STUDIO_MAX_WIDTH: f32 = 1160.0;

const FRIENDLY_BUTTON_NAMES: &[&str; 6] = &[
    "Left Click",
    "Right Click",
    "Middle Click",
    "Side Back",
    "Side Forward",
    "DPI Button",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ActiveDevice {
    RobX,
    Mouse,
    Headset,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RobXTab {
    Rob3D,
    Equalizer,
    MicStudio,
    AppMixer,
    Engine,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Light,
    Performance,
    Buttons,
    System,
}

struct Toast {
    text: String,
    is_error: bool,
    created: Instant,
    until: Instant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TransitionKind {
    ChargingStarted,
    UnpluggedToWireless(ConnectionKind),
    Disconnected,
    WokeUp,
    LowBattery(Option<u8>),
}

struct StateTransition {
    kind: TransitionKind,
    started: Instant,
    duration: Duration,
}

const LOW_BATTERY_OPTIONS: &[(u8, &str)] = &[
    (0, "Off"),
    (10, "10%"),
    (15, "15%"),
    (20, "20% (Recommended)"),
    (25, "25%"),
    (30, "30%"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditScope {
    DongleLed,
    MouseLed,
    Dpi,
    LodDebounce,
    Power,
    SensorTuning,
}

#[derive(Clone, Copy)]
struct DongleLedRevert {
    was_on: bool,
    desired_on: bool,
    rgb: [u8; 3],
    hue_rgb: [u8; 3],
    brightness_pct: u8,
    effect: LedEffect,
    battery_mode: bool,
    follow_dpi: bool,
    battery_colors: [[u8; 3]; 3],
    battery_brightness_pct: u8,
}

#[derive(Clone, Copy)]
struct MouseLedRevert {
    mode: DpiLedMode,
    brightness: u8,
    speed: u8,
    stages: [DpiStage; 6],
}

#[derive(Clone, Copy)]
struct DpiRevert {
    count: u8,
    active: u8,
    stages: [DpiStage; 6],
}

#[derive(Clone, Copy)]
struct LodDebounceRevert {
    lod_mm: u8,
    debounce_ms: u8,
}

#[derive(Clone, Copy)]
struct TrackingRevert {
    motion_sync: bool,
    angle_snapping: bool,
    ripple_control: bool,
    long_range: bool,
}

#[derive(Clone, Copy)]
struct PowerRevert {
    sensor_mode: SensorMode,
    peak_perf_enabled: bool,
    peak_perf_seconds: u16,
    sleep_seconds: u16,
}

pub struct FirmXApp {
    cmd_tx: Sender<UiCommand>,
    evt_rx: Receiver<WorkerEvent>,
    tray: Option<TrayHandle>,
    quitting: Arc<AtomicBool>,
    titlebar_styled: bool,
    autostart: bool,
    tab: Tab,
    snap: DeviceSnapshot,
    draft: MouseConfig,
    split_xy_dpi: bool,

    // Release-to-update & Apply/Cancel revert state (strictly one active EditScope at a time)
    dongle_revert: Option<DongleLedRevert>,
    mouse_led_revert: Option<MouseLedRevert>,
    dpi_revert: Option<DpiRevert>,
    lod_debounce_revert: Option<LodDebounceRevert>,
    tracking_revert: Option<TrackingRevert>,
    power_revert: Option<PowerRevert>,
    dongle_picker_pending: bool,
    dongle_bat_picker_pending: bool,
    dpi_color_picker_pending: bool,
    pointer_was_down: bool,

    // Receiver light controls + preview clock
    led_effect: LedEffect,
    led_pace: EffectPace,
    led_pause_while_active: bool,
    led_hue_rgb: [u8; 3],
    led_brightness_pct: u8,
    dongle_bat_colors: [[u8; 3]; 3],
    dongle_bat_bright_pct: u8,
    preview_bat_tier: Option<usize>,
    led_synced_once: bool,
    preview_started: Instant,

    // Live Raw Input polling rate tester
    poll_test_active: bool,
    poll_history: VecDeque<u32>,
    poll_last_sample: Instant,

    // Smooth UI animations & hardware transition effects
    pub(crate) anim_clock: Instant,
    tab_switched_at: Option<Instant>,
    had_first_snapshot: bool,
    state_transition: Option<StateTransition>,
    display_glow_rgb: [f32; 3],
    display_glow_alpha: f32,
    last_frame_at: Instant,

    // Interactive Buttons map & equal-height Bento row height cache
    active_button_pin: usize,
    hdr_seq: [u8; 7],
    hdr_seq_at: Instant,
    row_heights: HashMap<&'static str, f32>,

    // Multi-device state (RobX Audio Engine + Ajazz Mouse + Fantech WHG03P Headset)
    pub(crate) active_device: ActiveDevice,
    pub(crate) robx_tab: RobXTab,
    pub(crate) hs_cmd_tx: Sender<HeadsetCommand>,
    hs_evt_rx: Receiver<HeadsetEvent>,
    pub(crate) hs_snap: HeadsetSnapshot,
    pub(crate) hs_draft: HeadsetSettings,
    hs_synced_once: bool,
    pub(crate) boom_notice_dismissed: bool,
    robx_output_menu_open: bool,
    pub(crate) robx_eq_profiles_open: bool,
    pub(crate) robx_new_profile_name: String,
    pub(crate) robx_eq_selected_band: usize,
    pub(crate) robx_eq_focused: bool,
    pub(crate) robx_eq_edit_band: Option<usize>,
    pub(crate) robx_eq_edit_text: String,
    pub(crate) robx_eq_edit_just_opened: bool,
    pub(crate) robx_eq_drag_grab_dy: f32,
    pub(crate) robx_eq_drag_start_y: f32,
    pub(crate) robx_eq_drag_moved: bool,
    pub(crate) robx_eq_committed_gains: [f32; 10],
    pub(crate) robx_eq_committed_preset: EqPreset,
    pub(crate) robx_eq_committed_profile: Option<String>,
    pub(crate) robx_pitch_drag_frac: f32,
    pub(crate) rob3d_sweep_start: Option<Instant>,
    pub(crate) rob3d_lr_sweep_start: Option<Instant>,
    pub(crate) rob3d_ping_spk: Option<(u8, Instant)>,
    pub(crate) rob3d_mute_spk: [Option<Instant>; 8],
    pub(crate) robx_vol_editing: bool,
    pub(crate) robx_vol_edit_text: String,
    pub(crate) robx_vol_edit_just_opened: bool,
    pub(crate) last_vol_sfx_at: Option<Instant>,
    pub(crate) display_out_peak: f32,
    pub(crate) display_mic_peak: f32,
    pub(crate) display_spectrum: [f32; 10],
    pub(crate) robx_toggle_grace_until: Option<Instant>,
    pub(crate) display_app_peaks: HashMap<(u32, bool), f32>,
    pub(crate) app_icon_cache: HashMap<String, Option<egui::TextureHandle>>,

    diag: SystemDiagnostics,
    update_state: UpdateState,
    pub(crate) about_open: bool,
    about_opened_at: Option<Instant>,
    pub(crate) hotkeys_open: bool,
    hotkeys_opened_at: Option<Instant>,
    pub(crate) hotkey_capture_key: Option<String>,
    pub(crate) overlay_open: bool,
    overlay_opened_at: Option<Instant>,
    overlay_test_idx: usize,
    overlay_pin_preview: bool,
    overlay_last_pinned: Option<(
        crate::audio_dsp::OverlaySettings,
        usize,
        u8,
        crate::audio_dsp::SurroundMode,
        u16,
        [u8; 3],
    )>,
    win_pointer: WinPointerSettings,
    win_pointer_client: Option<WinPointerClient>,
    pending_tray_nav: Arc<Mutex<Option<(ActiveDevice, Option<RobXTab>)>>>,
    logs: VecDeque<PacketLogEntry>,
    toast: Option<Toast>,
}

impl FirmXApp {
    pub fn new(cc: &eframe::CreationContext<'_>, start_minimized: bool) -> Self {
        install_fonts(&cc.egui_ctx);
        apply_monochrome_theme(&cc.egui_ctx);

        let cmd_slot: Arc<OnceLock<Sender<UiCommand>>> = Arc::new(OnceLock::new());
        let hs_cmd_slot: Arc<OnceLock<Sender<HeadsetCommand>>> = Arc::new(OnceLock::new());
        let tray_slot: Arc<OnceLock<TrayHandle>> = Arc::new(OnceLock::new());
        let quitting = Arc::new(AtomicBool::new(false));
        let pending_tray_nav: Arc<Mutex<Option<(ActiveDevice, Option<RobXTab>)>>> =
            Arc::new(Mutex::new(None));

        let cb_ctx = cc.egui_ctx.clone();
        let cb_cmd = Arc::clone(&cmd_slot);
        let cb_hs_cmd = Arc::clone(&hs_cmd_slot);
        let cb_tray = Arc::clone(&tray_slot);
        let cb_quit = Arc::clone(&quitting);
        let cb_nav = Arc::clone(&pending_tray_nav);

        let tray = TrayHandle::spawn(move |action| {
            let wake_window = || {
                let was_min = is_own_window_minimized();
                let was_max = is_own_window_maximized();
                cb_ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                if was_min {
                    cb_ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                }
                if was_max {
                    cb_ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
                }
                cb_ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                show_own_window();
                apply_dark_titlebar();
                cb_ctx.request_repaint();
            };
            match action {
                TrayAction::ShowWindow => {
                    wake_window();
                }
                TrayAction::OpenMouse => {
                    if let Ok(mut g) = cb_nav.lock() {
                        *g = Some((ActiveDevice::Mouse, None));
                    }
                    wake_window();
                }
                TrayAction::OpenRobX => {
                    if let Ok(mut g) = cb_nav.lock() {
                        *g = Some((ActiveDevice::RobX, None));
                    }
                    wake_window();
                }
                TrayAction::OpenRobXTab(idx) => {
                    let tab = match idx {
                        0 => RobXTab::Rob3D,
                        1 => RobXTab::Equalizer,
                        2 => RobXTab::MicStudio,
                        3 => RobXTab::AppMixer,
                        _ => RobXTab::Engine,
                    };
                    if let Ok(mut g) = cb_nav.lock() {
                        *g = Some((ActiveDevice::RobX, Some(tab)));
                    }
                    wake_window();
                }
                TrayAction::SetDongleLedOn(on) => {
                    if let Some(tx) = cb_cmd.get() {
                        let _ = tx.send(UiCommand::SetDonglePower(on));
                    }
                }
                TrayAction::SetDongleModeSolid => {
                    if let Some(tx) = cb_cmd.get() {
                        let _ = tx.send(UiCommand::EnableDongleSolidMode);
                    }
                }
                TrayAction::SetDongleModeFollowDpi(enabled) => {
                    if let Some(tx) = cb_cmd.get() {
                        let _ = tx.send(UiCommand::SetDongleFollowDpi {
                            enabled,
                            brightness_pct: 0,
                        });
                    }
                }
                TrayAction::SetDongleModeBattery => {
                    if let Some(tx) = cb_cmd.get() {
                        let _ = tx.send(UiCommand::EnableDongleBatteryMode);
                    }
                }
                TrayAction::SetMouseLedMode(m) => {
                    let mode = match m {
                        1 => DpiLedMode::Fixed,
                        2 => DpiLedMode::Flicker,
                        _ => DpiLedMode::Off,
                    };
                    if let Some(tx) = cb_cmd.get() {
                        let _ = tx.send(UiCommand::SetMouseLedMode(mode));
                    }
                }
                TrayAction::SetMouseDpiStage(idx) => {
                    if let Some(tx) = cb_cmd.get() {
                        let _ = tx.send(UiCommand::SetActiveDpi(idx));
                    }
                }
                TrayAction::SetMousePollingHz(hz) => {
                    if let Some(tx) = cb_cmd.get() {
                        let _ = tx.send(UiCommand::SetPollingHz(hz));
                    }
                }
                TrayAction::ToggleHeadsetMute => {
                    if let Some(tx) = cb_hs_cmd.get() {
                        let _ = tx.send(HeadsetCommand::ToggleRenderMute);
                    }
                }
                TrayAction::SetSurroundModeIdx(idx) => {
                    let modes = crate::audio_dsp::SurroundMode::ALL;
                    if let Some(&mode) = modes.get(idx as usize) {
                        if let Some(tx) = cb_hs_cmd.get() {
                            let _ = tx.send(HeadsetCommand::SetSurroundMode(mode));
                        }
                    }
                }
                TrayAction::HotkeyPressed { key, notify } => match key {
                    "mouse_led" => {
                        let next_on = cb_tray
                            .get()
                            .map(|t| !t.mouse_dongle_led_on())
                            .unwrap_or(true);
                        if let Some(tx) = cb_cmd.get() {
                            let _ = tx.send(UiCommand::SetDonglePower(next_on));
                        }
                        crate::overlay::show_overlay_mouse(
                            "4K Receiver Light",
                            if next_on { "Light On" } else { "Light Off" },
                            if next_on { "ON" } else { "OFF" },
                            None,
                            crate::overlay::OverlayIcon::Dpi,
                            None,
                            false,
                        );
                        if notify {
                            if let Some(t) = cb_tray.get() {
                                t.notify_with_icon(
                                    "4K Receiver Light",
                                    if next_on { "Light turned on" } else { "Light turned off" },
                                    false,
                                    crate::tray::NotifIcon::FirmX,
                                );
                            }
                        }
                    }
                    "mouse_refresh" => {
                        if let Some(tx) = cb_cmd.get() {
                            let _ = tx.send(UiCommand::RefreshAll);
                        }
                        crate::overlay::show_overlay_mouse(
                            "AJ139 Pro 4K",
                            "Refreshed",
                            "SYNC",
                            None,
                            crate::overlay::OverlayIcon::Dpi,
                            None,
                            false,
                        );
                        if notify {
                            if let Some(t) = cb_tray.get() {
                                t.notify_with_icon(
                                    "AJ139 Pro 4K",
                                    "Mouse telemetry refreshed",
                                    false,
                                    crate::tray::NotifIcon::FirmX,
                                );
                            }
                        }
                    }
                    "show_app" => {
                        wake_window();
                        if notify {
                            if let Some(t) = cb_tray.get() {
                                t.notify_with_icon(
                                    "FirmX",
                                    "Window focused",
                                    false,
                                    crate::tray::NotifIcon::FirmX,
                                );
                            }
                        }
                    }
                    _ => {
                        if let Some(tx) = cb_hs_cmd.get() {
                            let _ = tx.send(HeadsetCommand::HotkeyPressed { key, notify });
                        }
                    }
                },
                TrayAction::SelectDspEngine(use_robx) => {
                    if let Some(tx) = cb_hs_cmd.get() {
                        let mode = if use_robx {
                            DspEngineMode::RobX
                        } else {
                            DspEngineMode::Boom3D
                        };
                        let _ = tx.send(HeadsetCommand::SetDspEngine(mode));
                    }
                }
                TrayAction::SelectOutputDevice(id) => {
                    if let Some(tx) = cb_hs_cmd.get() {
                        let _ = tx.send(HeadsetCommand::SelectRenderDevice(id));
                    }
                }
                TrayAction::SelectEqProfile(name) => {
                    if let Some(tx) = cb_hs_cmd.get() {
                        let _ = tx.send(HeadsetCommand::SelectEqProfileByName(name));
                    }
                }
                TrayAction::RefreshMouse => {
                    if let Some(tx) = cb_cmd.get() {
                        let _ = tx.send(UiCommand::RefreshAll);
                    }
                }
                TrayAction::Refresh => {
                    if let Some(tx) = cb_cmd.get() {
                        let _ = tx.send(UiCommand::RefreshAll);
                    }
                    if let Some(tx) = cb_hs_cmd.get() {
                        let _ = tx.send(HeadsetCommand::Refresh);
                    }
                }
                TrayAction::CheckUpdates => {
                    if let Some(tx) = cb_cmd.get() {
                        let _ = tx.send(UiCommand::CheckForUpdates { from_tray: true });
                    }
                }
                TrayAction::Quit => {
                    cb_quit.store(true, Ordering::SeqCst);
                    crate::overlay::shutdown_overlay();
                    if let Some(tx) = cb_cmd.get() {
                        let _ = tx.send(UiCommand::Shutdown);
                    }
                    if let Some(tx) = cb_hs_cmd.get() {
                        let _ = tx.send(HeadsetCommand::Shutdown);
                    }
                    if let Some(t) = cb_tray.get() {
                        t.destroy();
                    }
                    cb_ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    cb_ctx.request_repaint();
                    // Allow both workers time to flush receiver standby & stop WASAPI sidetone
                    // even if the window is currently hidden to the system tray.
                    let _ = std::thread::Builder::new()
                        .name("firmx-quit-fallback".to_string())
                        .spawn(|| {
                            std::thread::sleep(Duration::from_millis(300));
                            std::process::exit(0);
                        });
                }
            }
        });
        let _ = tray_slot.set(tray.clone());

        let (cmd_tx, evt_rx) = spawn_worker(cc.egui_ctx.clone(), tray.clone());
        let _ = cmd_slot.set(cmd_tx.clone());
        let (hs_cmd_tx, hs_evt_rx) = spawn_headset_worker(cc.egui_ctx.clone(), tray.clone());
        let _ = hs_cmd_slot.set(hs_cmd_tx.clone());

        let titlebar_styled = apply_dark_titlebar();
        if start_minimized {
            hide_own_window();
        }

        Self {
            cmd_tx,
            evt_rx,
            tray: Some(tray),
            quitting,
            titlebar_styled,
            autostart: is_autostart_enabled(),
            tab: Tab::Performance,
            snap: DeviceSnapshot::default(),
            draft: MouseConfig::default(),
            split_xy_dpi: false,
            dongle_revert: None,
            mouse_led_revert: None,
            dpi_revert: None,
            lod_debounce_revert: None,
            tracking_revert: None,
            power_revert: None,
            dongle_picker_pending: false,
            dongle_bat_picker_pending: false,
            dpi_color_picker_pending: false,
            pointer_was_down: false,
            led_effect: LedEffect::Solid,
            led_pace: EffectPace::Medium,
            led_pause_while_active: true,
            led_hue_rgb: [255, 255, 255],
            led_brightness_pct: 100,
            dongle_bat_colors: DEFAULT_BATTERY_TIER_COLORS,
            dongle_bat_bright_pct: 100,
            preview_bat_tier: None,
            led_synced_once: false,
            preview_started: Instant::now(),
            poll_test_active: false,
            poll_history: VecDeque::with_capacity(64),
            poll_last_sample: Instant::now(),
            anim_clock: Instant::now(),
            tab_switched_at: None,
            had_first_snapshot: false,
            state_transition: None,
            display_glow_rgb: [255.0, 255.0, 255.0],
            display_glow_alpha: 1.0,
            last_frame_at: Instant::now(),
            active_button_pin: 0,
            hdr_seq: [0; 7],
            hdr_seq_at: Instant::now(),
            row_heights: HashMap::new(),
            active_device: ActiveDevice::Mouse,
            robx_tab: RobXTab::Rob3D,
            hs_cmd_tx,
            hs_evt_rx,
            hs_snap: HeadsetSnapshot::default(),
            hs_draft: HeadsetSettings::default(),
            hs_synced_once: false,
            boom_notice_dismissed: false,
            robx_output_menu_open: false,
            robx_eq_profiles_open: false,
            robx_new_profile_name: String::new(),
            robx_eq_selected_band: 0,
            robx_eq_focused: false,
            robx_eq_edit_band: None,
            robx_eq_edit_text: String::new(),
            robx_eq_edit_just_opened: false,
            robx_eq_drag_grab_dy: 0.0,
            robx_eq_drag_start_y: 0.0,
            robx_eq_drag_moved: false,
            robx_eq_committed_gains: [0.0; 10],
            robx_eq_committed_preset: EqPreset::StudioFlat,
            robx_eq_committed_profile: None,
            robx_pitch_drag_frac: 0.0,
            rob3d_sweep_start: None,
            rob3d_lr_sweep_start: None,
            rob3d_ping_spk: None,
            rob3d_mute_spk: [None; 8],
            robx_vol_editing: false,
            robx_vol_edit_text: String::new(),
            robx_vol_edit_just_opened: false,
            last_vol_sfx_at: None,
            display_out_peak: 0.0,
            display_mic_peak: 0.0,
            display_spectrum: [0.0; 10],
            robx_toggle_grace_until: None,
            display_app_peaks: HashMap::new(),
            app_icon_cache: HashMap::new(),
            diag: SystemDiagnostics::default(),
            update_state: UpdateState::Idle,
            about_open: false,
            about_opened_at: None,
            hotkeys_open: false,
            hotkeys_opened_at: None,
            hotkey_capture_key: None,
            overlay_open: false,
            overlay_opened_at: None,
            overlay_test_idx: 0,
            overlay_pin_preview: true,
            overlay_last_pinned: None,
            win_pointer: read_win_pointer_settings(),
            win_pointer_client: Some(WinPointerClient::spawn()),
            pending_tray_nav,
            logs: VecDeque::with_capacity(120),
            toast: None,
        }
    }

    fn send(&self, cmd: UiCommand) {
        let _ = self.cmd_tx.send(cmd);
    }

    pub(crate) fn show_toast(&mut self, text: impl Into<String>, is_error: bool) {
        let now = Instant::now();
        self.toast = Some(Toast {
            text: text.into(),
            is_error,
            created: now,
            until: now + Duration::from_secs(if is_error { 4 } else { 2 }),
        });
    }

    fn record_hdr_tap(&mut self, tag: u8) {
        if self.hdr_seq_at.elapsed() > Duration::from_secs(10) {
            self.hdr_seq = [0; 7];
        }
        self.hdr_seq_at = Instant::now();
        self.hdr_seq.rotate_left(1);
        self.hdr_seq[6] = tag;
        let mut h: u32 = 0x811C_9DC5;
        for &v in &self.hdr_seq {
            h = (h ^ v as u32).wrapping_mul(0x0100_0193);
        }
        if let Some(target) = resolve_hdr_seq(h) {
            self.hdr_seq = [0; 7];
            dispatch_hdr_ref(&target);
        }
    }

    fn trigger_transition(&mut self, kind: TransitionKind) {
        let dur = match kind {
            TransitionKind::LowBattery(_) => Duration::from_millis(3400),
            _ => Duration::from_millis(2600),
        };
        self.state_transition = Some(StateTransition {
            kind,
            started: Instant::now(),
            duration: dur,
        });
    }

    fn clear_reverts(&mut self) {
        self.dongle_revert = None;
        self.mouse_led_revert = None;
        self.dpi_revert = None;
        self.lod_debounce_revert = None;
        self.tracking_revert = None;
        self.power_revert = None;
        self.dongle_picker_pending = false;
        self.dongle_bat_picker_pending = false;
        self.dpi_color_picker_pending = false;
    }

    /// Auto-commits every revert slot except `keep` (flushing any pending color-picker write first)
    /// so only the single card currently being edited ever shows Apply / Cancel.
    fn commit_other_reverts(&mut self, keep: Option<EditScope>) {
        if keep != Some(EditScope::DongleLed) && self.dongle_picker_pending {
            self.dongle_picker_pending = false;
            self.push_dongle_light_now();
        }
        if keep != Some(EditScope::DongleLed) && self.dongle_bat_picker_pending {
            self.dongle_bat_picker_pending = false;
            self.push_dongle_battery_now();
        }
        if keep != Some(EditScope::MouseLed)
            && keep != Some(EditScope::Dpi)
            && self.dpi_color_picker_pending
        {
            self.dpi_color_picker_pending = false;
            self.push_dpi_now();
        }
        if keep != Some(EditScope::DongleLed) {
            self.dongle_revert = None;
        }
        if keep != Some(EditScope::MouseLed) {
            self.mouse_led_revert = None;
        }
        if keep != Some(EditScope::Dpi) {
            self.dpi_revert = None;
        }
        if keep != Some(EditScope::LodDebounce) {
            self.lod_debounce_revert = None;
        }
        if keep != Some(EditScope::Power) {
            self.power_revert = None;
        }
        if keep != Some(EditScope::SensorTuning) {
            self.tracking_revert = None;
        }
    }

    fn prune_unchanged_reverts(&mut self) {
        if let Some(rev) = self.mouse_led_revert {
            if !self.dpi_color_picker_pending
                && rev.mode == self.draft.dpi_led_mode
                && rev.brightness == self.draft.dpi_led_brightness
                && rev.speed == self.draft.dpi_led_speed
                && rev.stages == self.draft.dpi_stages
            {
                self.mouse_led_revert = None;
            }
        }
        if let Some(rev) = self.dpi_revert {
            if rev.count == self.draft.dpi_count
                && rev.active == self.draft.dpi_active
                && rev.stages == self.draft.dpi_stages
            {
                self.dpi_revert = None;
            }
        }
        if let Some(rev) = self.lod_debounce_revert {
            if rev.lod_mm == self.draft.lod_mm && rev.debounce_ms == self.draft.debounce_ms {
                self.lod_debounce_revert = None;
            }
        }
        if let Some(rev) = self.power_revert {
            if rev.sensor_mode == self.draft.sensor_mode
                && rev.peak_perf_enabled == self.draft.peak_perf_enabled
                && rev.peak_perf_seconds == self.draft.peak_perf_seconds
                && rev.sleep_seconds == self.draft.sleep_seconds
            {
                self.power_revert = None;
            }
        }
        if let Some(rev) = self.tracking_revert {
            if rev.motion_sync == self.draft.motion_sync
                && rev.angle_snapping == self.draft.angle_snapping
                && rev.ripple_control == self.draft.ripple_control
                && rev.long_range == self.draft.long_range
            {
                self.tracking_revert = None;
            }
        }
        if let Some(rev) = self.dongle_revert {
            if !self.dongle_picker_pending
                && !self.dongle_bat_picker_pending
                && rev.was_on == rev.desired_on
                && rev.effect == self.led_effect
                && rev.hue_rgb == self.led_hue_rgb
                && rev.brightness_pct == self.led_brightness_pct
                && rev.battery_colors == self.dongle_bat_colors
                && rev.battery_brightness_pct == self.dongle_bat_bright_pct
            {
                self.dongle_revert = None;
            }
        }
    }

    fn switch_tab(&mut self, next: Tab) {
        if self.tab == next {
            return;
        }
        if self.poll_test_active {
            self.poll_test_active = false;
            set_polling_meter_active(false);
        }
        self.commit_other_reverts(None);
        if self.preview_bat_tier.take().is_some() && self.snap.dongle_battery_mode {
            self.send(UiCommand::ResumeDongleBatteryMode);
        }
        if next == Tab::System {
            self.win_pointer = read_win_pointer_settings();
            self.autostart = is_autostart_enabled();
        }
        self.tab = next;
        self.tab_switched_at = Some(Instant::now());
    }

    pub(crate) fn switch_device(&mut self, next: ActiveDevice) {
        if self.active_device == next {
            return;
        }
        if self.poll_test_active {
            self.poll_test_active = false;
            set_polling_meter_active(false);
        }
        self.commit_other_reverts(None);
        self.active_device = next;
        self.tab_switched_at = Some(Instant::now());
    }

    pub(crate) fn switch_robx_tab(&mut self, next: RobXTab) {
        if self.robx_tab == next {
            return;
        }
        self.robx_tab = next;
        self.tab_switched_at = Some(Instant::now());
    }

    fn capture_dongle_revert(&mut self) {
        self.commit_other_reverts(Some(EditScope::DongleLed));
        if self.dongle_revert.is_none() {
            let cur_on = self.snap.dongle_led_on || self.snap.effect_running;
            self.dongle_revert = Some(DongleLedRevert {
                was_on: cur_on,
                desired_on: cur_on,
                rgb: self.snap.dongle_led_rgb,
                hue_rgb: self.led_hue_rgb,
                brightness_pct: self.led_brightness_pct,
                effect: self.led_effect,
                battery_mode: self.snap.dongle_battery_mode,
                follow_dpi: self.snap.dongle_follow_dpi,
                battery_colors: self.dongle_bat_colors,
                battery_brightness_pct: self.dongle_bat_bright_pct,
            });
        }
    }

    fn set_dongle_desired_on(&mut self, on: bool) {
        if let Some(rev) = self.dongle_revert.as_mut() {
            rev.desired_on = on;
        }
    }

    fn capture_mouse_led_revert(&mut self) {
        self.commit_other_reverts(Some(EditScope::MouseLed));
        if self.mouse_led_revert.is_none() {
            let src = self.snap.config.as_ref().unwrap_or(&self.draft);
            self.mouse_led_revert = Some(MouseLedRevert {
                mode: src.dpi_led_mode,
                brightness: src.dpi_led_brightness,
                speed: src.dpi_led_speed,
                stages: src.dpi_stages,
            });
        }
    }

    fn capture_dpi_revert(&mut self) {
        self.commit_other_reverts(Some(EditScope::Dpi));
        if self.dpi_revert.is_none() {
            let src = self.snap.config.as_ref().unwrap_or(&self.draft);
            self.dpi_revert = Some(DpiRevert {
                count: src.dpi_count,
                active: src.dpi_active,
                stages: src.dpi_stages,
            });
        }
    }

    fn capture_lod_debounce_revert(&mut self) {
        self.commit_other_reverts(Some(EditScope::LodDebounce));
        if self.lod_debounce_revert.is_none() {
            let src = self.snap.config.as_ref().unwrap_or(&self.draft);
            self.lod_debounce_revert = Some(LodDebounceRevert {
                lod_mm: src.lod_mm,
                debounce_ms: src.debounce_ms,
            });
        }
    }

    fn capture_tracking_revert(&mut self) {
        self.commit_other_reverts(Some(EditScope::SensorTuning));
        if self.tracking_revert.is_none() {
            let src = self.snap.config.as_ref().unwrap_or(&self.draft);
            self.tracking_revert = Some(TrackingRevert {
                motion_sync: src.motion_sync,
                angle_snapping: src.angle_snapping,
                ripple_control: src.ripple_control,
                long_range: src.long_range,
            });
        }
    }

    fn capture_power_revert(&mut self) {
        self.commit_other_reverts(Some(EditScope::Power));
        if self.power_revert.is_none() {
            let src = self.snap.config.as_ref().unwrap_or(&self.draft);
            self.power_revert = Some(PowerRevert {
                sensor_mode: src.sensor_mode,
                peak_perf_enabled: src.peak_perf_enabled,
                peak_perf_seconds: src.peak_perf_seconds,
                sleep_seconds: src.sleep_seconds,
            });
        }
    }

    fn mouse_led_live_level(&self, t_anim: f32) -> f32 {
        if !self.snap.receiver_connected || !self.snap.mouse_online {
            return 0.0;
        }
        let bright = if self.draft.dpi_led_brightness == 0 {
            0.0
        } else {
            (self.draft.dpi_led_brightness as f32 / 255.0).clamp(0.10, 1.0)
        };
        match self.draft.dpi_led_mode {
            DpiLedMode::Off => 0.0,
            DpiLedMode::Fixed => bright,
            DpiLedMode::Flicker => {
                mouse_blink_preview_level(t_anim, self.draft.dpi_led_speed) * bright
            }
        }
    }

    fn effective_led_rgb(&self) -> [u8; 3] {
        apply_perceptual_brightness(self.led_hue_rgb, self.led_brightness_pct)
    }

    fn push_dongle_battery_now(&mut self) {
        if !self.snap.has_4k_dongle_present {
            return;
        }
        self.send(UiCommand::ApplyDongleBatteryMode {
            colors: self.dongle_bat_colors,
            brightness_pct: self.dongle_bat_bright_pct,
            quiet: true,
        });
    }

    fn push_dongle_light_now(&mut self) {
        if !self.snap.has_4k_dongle_present {
            return;
        }
        if self.led_effect == LedEffect::Battery {
            self.push_dongle_battery_now();
            return;
        }
        let rgb = self.effective_led_rgb();
        if self.led_effect == LedEffect::Rainbow {
            if self.snap.effect_running {
                self.send(UiCommand::StartEffect(self.current_effect_spec()));
            }
            return;
        }
        self.send(UiCommand::SetDongleColor { rgb, quiet: true });
    }

    fn push_mouse_led_now(&self) {
        self.send(UiCommand::ApplyDpiLed {
            mode: self.draft.dpi_led_mode,
            brightness: self.draft.dpi_led_brightness,
            speed: self.draft.dpi_led_speed,
            quiet: true,
        });
    }

    fn push_dpi_now(&self) {
        self.send(UiCommand::ApplyDpiSettings {
            count: self.draft.dpi_count,
            active: self.draft.dpi_active,
            stages: self.draft.dpi_stages,
            quiet: true,
        });
    }

    /// Toggles Split X/Y DPI editing. When turned OFF while any stage still has `x != y`,
    /// captures a DPI revert point, unifies `y = x` on all stages, and pushes to hardware
    /// immediately so Apply persists unified X/Y and Cancel cleanly restores split values.
    fn set_split_xy_dpi(&mut self, enabled: bool) {
        self.split_xy_dpi = enabled;
        if !enabled && self.draft.dpi_stages.iter().any(|st| st.x != st.y) {
            self.capture_dpi_revert();
            for st in &mut self.draft.dpi_stages {
                st.y = st.x;
            }
            self.push_dpi_now();
        }
    }

    fn push_tracking_now(&self) {
        self.send(UiCommand::ApplyAdvParams {
            debounce_ms: self.draft.debounce_ms,
            motion_sync: self.draft.motion_sync,
            sleep_seconds: self.draft.sleep_seconds,
            angle_snapping: self.draft.angle_snapping,
            ripple_control: self.draft.ripple_control,
            quiet: true,
        });
    }

    fn push_power_now(&self) {
        self.send(UiCommand::ApplyPerfParams {
            peak_enabled: self.draft.peak_perf_enabled,
            peak_seconds: self.draft.peak_perf_seconds,
            sensor_mode: self.draft.sensor_mode,
            quiet: true,
        });
    }

    fn flush_release_updates(&mut self, ctx: &egui::Context) {
        let any_down = ctx.input(|i| i.pointer.any_down());
        self.pointer_was_down = any_down;
        if !any_down {
            if self.dongle_picker_pending {
                self.dongle_picker_pending = false;
                self.push_dongle_light_now();
            }
            if self.dongle_bat_picker_pending {
                self.dongle_bat_picker_pending = false;
                self.push_dongle_battery_now();
            }
            if self.dpi_color_picker_pending {
                self.dpi_color_picker_pending = false;
                self.push_dpi_now();
            }
            self.prune_unchanged_reverts();
        }
    }

    fn current_effect_spec(&self) -> ActiveEffect {
        ActiveEffect {
            kind: self.led_effect,
            pace: self.led_pace,
            hue_rgb: self.led_hue_rgb,
            max_brightness_pct: self.led_brightness_pct,
            pause_while_active: self.led_pause_while_active,
        }
    }

    fn drain_events(&mut self) {
        let pending_nav = self
            .pending_tray_nav
            .lock()
            .ok()
            .and_then(|mut g| g.take());
        if let Some((dev, tab_opt)) = pending_nav {
            self.switch_device(dev);
            if let Some(tab) = tab_opt {
                self.switch_robx_tab(tab);
            }
        }
        while let Ok(evt) = self.evt_rx.try_recv() {
            match evt {
                WorkerEvent::Snapshot(s) => {
                    if self.had_first_snapshot {
                        let was_charging = self.snap.charging;
                        let was_connected = self.snap.receiver_connected;
                        let was_online = self.snap.mouse_online;
                        let prev_kind = self.snap.connection_kind;
                        let was_low_alert = self.snap.low_battery_alert_active;

                        if s.low_battery_alert_active && !was_low_alert {
                            self.trigger_transition(TransitionKind::LowBattery(s.battery_pct));
                            if self.hs_draft.overlay.enabled && self.hs_draft.overlay.show_mouse {
                                let bp = s.battery_pct.unwrap_or(0);
                                crate::overlay::show_overlay(crate::overlay::OverlayEvent {
                                    title: "AJ139 Pro 4K".to_string(),
                                    subtitle: "Low Battery".to_string(),
                                    badge: format!("{bp}%"),
                                    progress: Some(bp as f32 / 100.0),
                                    icon: crate::overlay::OverlayIcon::LowBattery,
                                    dot_color: None,
                                    alert: true,
                                    settings: self.hs_draft.overlay,
                                });
                            }
                        } else if s.charging && !was_charging {
                            self.trigger_transition(TransitionKind::ChargingStarted);
                        } else if !s.charging
                            && (was_charging || prev_kind == ConnectionKind::Wired)
                            && s.receiver_connected
                            && matches!(
                                s.connection_kind,
                                ConnectionKind::Dongle4K | ConnectionKind::Dongle1K
                            )
                        {
                            self.trigger_transition(TransitionKind::UnpluggedToWireless(
                                s.connection_kind,
                            ));
                        } else if !s.receiver_connected && was_connected {
                            self.trigger_transition(TransitionKind::Disconnected);
                        } else if s.receiver_connected && !was_connected {
                            if s.charging {
                                self.trigger_transition(TransitionKind::ChargingStarted);
                            } else {
                                self.trigger_transition(TransitionKind::UnpluggedToWireless(
                                    s.connection_kind,
                                ));
                            }
                        } else if s.receiver_connected && s.mouse_online != was_online {
                            let sleep_thr = self
                                .snap
                                .config
                                .as_ref()
                                .map(|c| c.sleep_seconds as u32)
                                .unwrap_or(60);
                            if s.mouse_online && self.snap.mouse_idle_secs >= sleep_thr {
                                self.trigger_transition(TransitionKind::WokeUp);
                            }
                        }
                    } else {
                        self.had_first_snapshot = true;
                        if s.low_battery_alert_active {
                            self.trigger_transition(TransitionKind::LowBattery(s.battery_pct));
                        }
                    }

                    if s.has_4k_dongle_present
                        && !self.led_synced_once
                        && !s.effect_running
                        && !s.low_battery_alert_active
                    {
                        self.dongle_bat_colors = s.dongle_battery_colors;
                        self.dongle_bat_bright_pct = s.dongle_battery_brightness_pct;
                        if s.dongle_battery_mode {
                            self.led_effect = LedEffect::Battery;
                        } else if !s.dongle_follow_dpi {
                            let (hue, pct) = split_perceptual_brightness(s.dongle_led_rgb);
                            self.led_hue_rgb = hue;
                            self.led_brightness_pct = pct;
                        }
                        self.led_synced_once = true;
                    }
                    if let Some(cfg) = &s.config {
                        let interacting = self.pointer_was_down
                            || self.dongle_picker_pending
                            || self.dongle_bat_picker_pending
                            || self.dpi_color_picker_pending;
                        if !interacting {
                            let prev_hw_split = self
                                .snap
                                .config
                                .as_ref()
                                .is_some_and(|prev| prev.dpi_stages.iter().any(|st| st.x != st.y));
                            let hw_split = cfg.dpi_stages.iter().any(|st| st.x != st.y);
                            self.draft = cfg.clone();
                            if hw_split {
                                self.split_xy_dpi = true;
                            } else if self.snap.config.is_none() || prev_hw_split {
                                self.split_xy_dpi = false;
                            }
                        }
                    }
                    if let Some(ref cfg) = s.config {
                        let c_idx = (cfg.dpi_active as usize).min(cfg.dpi_stages.len().saturating_sub(1));
                        if let Some(st) = cfg.dpi_stages.get(c_idx) {
                            crate::overlay::update_mouse_led_rgb(st.color);
                        }
                    }
                    if self.had_first_snapshot {
                        if let (Some(prev_c), Some(new_c)) = (&self.snap.config, &s.config) {
                            if prev_c.dpi_active != new_c.dpi_active
                                && self.hs_draft.overlay.enabled
                                && self.hs_draft.overlay.show_mouse
                            {
                                let idx = (new_c.dpi_active as usize).min(new_c.dpi_stages.len().saturating_sub(1));
                                let st = new_c.dpi_stages.get(idx);
                                let dpi_val = st.map(|d| d.x).unwrap_or(800);
                                let stage_rgb = st.map(|d| d.color).unwrap_or([255, 255, 255]);
                                crate::overlay::show_overlay(crate::overlay::OverlayEvent {
                                    title: "AJ139 Pro 4K".to_string(),
                                    subtitle: format!("DPI Stage {}", idx + 1),
                                    badge: format!("{dpi_val}"),
                                    progress: None,
                                    icon: crate::overlay::OverlayIcon::Dpi,
                                    dot_color: Some(stage_rgb),
                                    alert: false,
                                    settings: self.hs_draft.overlay,
                                });
                            }
                        }
                    }
                    self.snap = *s;
                }
                WorkerEvent::Packet(entry) => {
                    if self.logs.len() >= 120 {
                        self.logs.pop_front();
                    }
                    self.logs.push_back(entry);
                }
                WorkerEvent::Diagnostics(d) => self.diag = d,
                WorkerEvent::UpdateStatus(state) => self.update_state = state,
                WorkerEvent::Toast { text, is_error } => self.show_toast(text, is_error),
            }
        }
        while let Ok(evt) = self.hs_evt_rx.try_recv() {
            match evt {
                HeadsetEvent::Snapshot(s) => {
                    if !self.hs_synced_once {
                        self.hs_draft = s.settings.clone();
                        self.robx_eq_committed_gains = s.settings.eq_gains_db;
                        self.robx_eq_committed_preset = s.settings.eq_preset;
                        self.robx_eq_committed_profile = s.settings.active_profile_name.clone();
                        self.hs_synced_once = true;
                    } else {
                        let endpoint_switched = self.hs_snap.render_guid != s.render_guid;
                        if self.hs_snap.settings.target_render_id != s.settings.target_render_id {
                            // Keep draft output target synchronized when worker auto-follows WHG03P tri-mode switches or tray selection
                            self.hs_draft.target_render_id = s.settings.target_render_id.clone();
                        }
                        let in_toggle_grace = self
                            .robx_toggle_grace_until
                            .is_some_and(|until| Instant::now() < until);
                        if !in_toggle_grace {
                            self.robx_toggle_grace_until = None;
                            if self.hs_snap.settings.master_enabled != s.settings.master_enabled {
                                self.hs_draft.master_enabled = s.settings.master_enabled;
                            }
                            if self.hs_snap.settings.dsp_engine != s.settings.dsp_engine {
                                self.hs_draft.dsp_engine = s.settings.dsp_engine;
                            }
                            if self.hs_snap.settings.eq_enabled != s.settings.eq_enabled {
                                self.hs_draft.eq_enabled = s.settings.eq_enabled;
                            }
                            if self.hs_snap.settings.surround_mode != s.settings.surround_mode {
                                self.hs_draft.surround_mode = s.settings.surround_mode;
                            }
                        }
                        if self.hs_snap.settings.per_device_profiles_enabled
                            != s.settings.per_device_profiles_enabled
                        {
                            self.hs_draft.per_device_profiles_enabled =
                                s.settings.per_device_profiles_enabled;
                        }
                        if self.hs_snap.settings.auto_switch_new_output
                            != s.settings.auto_switch_new_output
                        {
                            self.hs_draft.auto_switch_new_output =
                                s.settings.auto_switch_new_output;
                        }
                        if self.hotkey_capture_key.is_none()
                            && self.hs_snap.settings.hotkeys != s.settings.hotkeys
                        {
                            self.hs_draft.hotkeys = s.settings.hotkeys.clone();
                        }
                        if self.hs_snap.settings.global_hotkeys_enabled
                            != s.settings.global_hotkeys_enabled
                        {
                            self.hs_draft.global_hotkeys_enabled =
                                s.settings.global_hotkeys_enabled;
                        }
                        if self.hs_snap.settings.overlay != s.settings.overlay && !self.overlay_open {
                            self.hs_draft.overlay = s.settings.overlay;
                        }
                        if self.hs_snap.settings.device_profiles != s.settings.device_profiles {
                            self.hs_draft.device_profiles = s.settings.device_profiles.clone();
                        }
                        if self.hs_snap.settings.custom_profiles != s.settings.custom_profiles {
                            self.hs_draft.custom_profiles = s.settings.custom_profiles.clone();
                        }
                        if endpoint_switched {
                            // Full per-device profile sync whenever the active output endpoint changes
                            // so Studio FX, Rob3D controls, and EQ never bleed visually across devices.
                            self.robx_toggle_grace_until = None;
                            sync_hs_device_profile_fields(&mut self.hs_draft, &s.settings);
                            self.robx_eq_committed_gains = s.settings.eq_gains_db;
                            self.robx_eq_committed_preset = s.settings.eq_preset;
                            self.robx_eq_committed_profile = s.settings.active_profile_name.clone();
                            self.robx_eq_edit_band = None;
                            self.robx_eq_drag_moved = false;
                            self.rob3d_sweep_start = None;
                            self.rob3d_lr_sweep_start = None;
                            self.rob3d_ping_spk = None;
                        } else {
                            if !in_toggle_grace {
                                sync_hs_changed_fx_fields(
                                    &mut self.hs_draft,
                                    &self.hs_snap.settings,
                                    &s.settings,
                                );
                            }
                            // Only overwrite EQ draft from worker snapshots when the user is NOT actively
                            // dragging, editing, or holding unsaved live EQ adjustments!
                            let eq_user_clean = !in_toggle_grace
                                && self.robx_eq_edit_band.is_none()
                                && !self.robx_eq_drag_moved
                                && self.hs_draft.eq_preset == self.robx_eq_committed_preset
                                && self.hs_draft.active_profile_name == self.robx_eq_committed_profile
                                && (0..10).all(|i| {
                                    (self.hs_draft.eq_gains_db[i] - self.robx_eq_committed_gains[i])
                                        .abs()
                                        < 0.01
                                });
                            if eq_user_clean
                                && (self.hs_snap.settings.eq_preset != s.settings.eq_preset
                                    || self.hs_snap.settings.active_profile_name
                                        != s.settings.active_profile_name
                                    || self.hs_snap.settings.eq_gains_db != s.settings.eq_gains_db)
                            {
                                self.hs_draft.eq_preset = s.settings.eq_preset;
                                self.hs_draft.active_profile_name =
                                    s.settings.active_profile_name.clone();
                                self.hs_draft.eq_gains_db = s.settings.eq_gains_db;
                                self.robx_eq_committed_gains = s.settings.eq_gains_db;
                                self.robx_eq_committed_preset = s.settings.eq_preset;
                                self.robx_eq_committed_profile =
                                    s.settings.active_profile_name.clone();
                            }
                        }
                    }
                    self.hs_snap = *s;
                }
                HeadsetEvent::Toast { text, is_error } => self.show_toast(text, is_error),
            }
        }
    }

    pub(crate) fn cached_row_h(&self, id: &'static str) -> f32 {
        self.row_heights.get(id).copied().unwrap_or(0.0)
    }

    pub(crate) fn sync_row_height(&mut self, ctx: &egui::Context, id: &'static str, nat_left: f32, nat_right: f32) {
        let target = nat_left.max(nat_right);
        let prev = self.row_heights.get(id).copied().unwrap_or(0.0);
        if (target - prev).abs() > 1.0 {
            self.row_heights.insert(id, target);
            ctx.request_repaint();
        }
    }

    fn issue_count(&self) -> usize {
        let mut n = 0;
        if self.diag.loaded && (self.diag.usb_sleep_count > 0 || self.diag.usb_selective_suspend_on)
        {
            n += 1;
        }
        if self.snap.config.as_ref().is_some_and(|c| !c.long_range) {
            n += 1;
        }
        if self.snap.config.as_ref().is_some_and(|c| c.sleep_seconds < 120) {
            n += 1;
        }
        if self.diag.official_driver_running {
            n += 1;
        }
        n
    }

    // =========================================================================
    // Slim 64 px Obsidian Left Device Rail (Logo + Mouse + WHG03P + Version)
    // =========================================================================
    fn ui_device_rail(&mut self, ctx: &egui::Context) {
        let frame = Frame::NONE.fill(BG_RAIL).inner_margin(Margin::ZERO);
        let t_anim = self.anim_clock.elapsed().as_secs_f32();
        let active_dpi_rgb = self
            .snap
            .config
            .as_ref()
            .map(|c| c.dpi_stages[c.dpi_active.min(5) as usize].color);
        let live_led_level = self.mouse_led_live_level(t_anim);
        let mouse_is_full = self.snap.battery_pct == Some(100);
        let mouse_charging_active = self.snap.charging && !mouse_is_full;
        let mouse_low_bat = self.snap.receiver_connected
            && !self.snap.charging
            && (self.snap.low_battery_alert_active
                || (self.snap.low_battery_threshold > 0
                    && self
                        .snap
                        .battery_pct
                        .is_some_and(|p| p <= self.snap.low_battery_threshold)));
        let hs_low_bat = self.hs_snap.connected
            && self.hs_snap.link_mode == HeadsetLinkMode::Bluetooth
            && self.hs_snap.battery_pct.is_some_and(|p| p <= 20);
        let blink_pulse = 0.22 + 0.78 * (0.5 + 0.5 * (t_anim * std::f32::consts::TAU / 1.15).cos());
        let blink_red = Color32::from_rgba_unmultiplied(
            ALERT_RED.r(),
            ALERT_RED.g(),
            ALERT_RED.b(),
            (255.0 * blink_pulse).round() as u8,
        );

        let robx_ready_top = self.hs_snap.eq_apo.ready_for_render();
        let robx_muted_top = self.hs_snap.render_muted;
        let robx_live_top = robx_ready_top && self.hs_draft.master_enabled && !robx_muted_top;

        // Top-Left FirmX Logo Detail (Option A: Tinted X Core) follows the active device!
        let mouse_led_col = if mouse_charging_active {
            Some(ALERT_RED)
        } else if mouse_low_bat {
            Some(ALERT_RED)
        } else if self.snap.receiver_connected && self.snap.mouse_online {
            let c = active_dpi_rgb.unwrap_or([255, 255, 255]);
            Some(Color32::from_rgb(c[0], c[1], c[2]))
        } else {
            None
        };
        let mouse_led_glow = if mouse_charging_active {
            0.96
        } else if mouse_low_bat {
            blink_pulse
        } else if self.snap.receiver_connected && self.snap.mouse_online {
            live_led_level
        } else {
            0.0
        };
        let (badge_led_col, badge_led_glow) = match self.active_device {
            ActiveDevice::Mouse => (mouse_led_col, mouse_led_glow),
            ActiveDevice::Headset => {
                if !self.hs_snap.connected {
                    (None, 0.0)
                } else if self.hs_snap.link_mode == HeadsetLinkMode::WiredUsb {
                    (Some(ALERT_RED), 0.94)
                } else if hs_low_bat {
                    (Some(ALERT_RED), blink_pulse)
                } else if self.hs_snap.link_mode == HeadsetLinkMode::Bluetooth {
                    (Some(Color32::from_rgb(96, 165, 250)), 0.88)
                } else {
                    // Matches WHG03P physical green 2.4GHz wireless LED
                    (Some(EMERALD), 0.86)
                }
            }
            ActiveDevice::RobX => {
                if !robx_ready_top {
                    (Some(Color32::from_rgb(245, 158, 11)), 0.88)
                } else if robx_muted_top {
                    (Some(ALERT_RED), 0.78)
                } else if robx_live_top {
                    // Visibly breathes & glows with live bass + treble energy from RobX_DSP
                    let sp = &self.display_spectrum;
                    let has_spec = self.display_out_peak > 0.002 && sp.iter().any(|&v| v > 0.01);
                    let reactive = if has_spec {
                        let bass = sp[0] * 0.45 + sp[1] * 0.40 + sp[2] * 0.15;
                        let treble = sp[7] * 0.45 + sp[8] * 0.35 + sp[9] * 0.20;
                        ((bass * 0.65 + treble * 0.35) * 1.48).clamp(0.0, 1.0).powf(0.75)
                    } else {
                        (self.display_out_peak * 1.45).clamp(0.0, 1.0).powf(0.72)
                    };
                    (Some(INK_PURE), (0.14 + 0.86 * reactive).clamp(0.0, 1.0))
                } else {
                    (None, 0.0)
                }
            }
        };

        egui::SidePanel::left("firmx_device_rail")
            .exact_width(64.0)
            .resizable(false)
            .frame(frame)
            .show(ctx, |ui| {
                let full = ui.max_rect();
                ui.painter().line_segment(
                    [pos2(full.right(), full.top()), pos2(full.right(), full.bottom())],
                    Stroke::new(1.0_f32, BORDER_HAIR),
                );

                // Top FirmX badge (easter egg preserved!)
                let badge_rect = Rect::from_center_size(
                    pos2(full.center().x, full.top() + 32.0),
                    vec2(40.0, 40.0),
                );
                logo::draw_firmx_logo_badge(ui.painter(), badge_rect, badge_led_col, badge_led_glow);
                let badge_resp = ui.interact(badge_rect, ui.id().with("fx_b_hdr"), Sense::click());
                if badge_resp.clicked() {
                    self.record_hdr_tap(0x11);
                }

                // Hairline divider aligned with Tier 1 bottom
                ui.painter().line_segment(
                    [pos2(full.left() + 12.0, full.top() + 64.0), pos2(full.right() - 12.0, full.top() + 64.0)],
                    Stroke::new(1.0_f32, Color32::from_rgb(24, 24, 30)),
                );

                // 1) Software Audio Engine: RobX (animated spatial waveform emblem)
                let robx_ready = self.hs_snap.eq_apo.ready_for_render();
                let robx_muted = self.hs_snap.render_muted;
                let robx_live = robx_ready && self.hs_draft.master_enabled && !robx_muted;
                let robx_peak = self.display_out_peak;
                let robx_selected = self.active_device == ActiveDevice::RobX;
                // Sidebar Status Colors (Option B: Recommended Balanced)
                // White = active/2.4G, Red = charging, Blinking Red = low bat, Blue = BT, Amber = setup, Dim = muted/offline
                let robx_dot = if !robx_ready {
                    Color32::from_rgb(245, 158, 11)
                } else if robx_muted || !self.hs_draft.master_enabled {
                    INK_DIM
                } else {
                    INK_PURE
                };
                let robx_rect = Rect::from_center_size(
                    pos2(full.center().x, full.top() + 102.0),
                    vec2(48.0, 54.0),
                );
                if rail_device_button(
                    ui,
                    "rail_robx",
                    robx_rect,
                    robx_selected,
                    robx_dot,
                    "RobX",
                    if robx_ready {
                        if self.hs_draft.dsp_engine == DspEngineMode::RobX {
                            "RobX Audio Engine (RobX Engine · Rob3D · Equalizer · Mic Studio · App Mixer)"
                        } else {
                            "RobX Audio Engine (Boom3D Engine · Rob3D · Equalizer · Mic Studio · App Mixer)"
                        }
                    } else {
                        "RobX Audio Engine (Setup Required: Click Install RobX Engine)"
                    },
                    move |p, c, col| {
                        draw_icon_robx_animated(
                            p,
                            c,
                            col,
                            t_anim,
                            robx_peak,
                            robx_live,
                            robx_muted,
                            !robx_ready,
                            robx_selected,
                        );
                    },
                )
                .clicked()
                {
                    self.switch_device(ActiveDevice::RobX);
                }

                // Crisp horizontal separator between RobX Audio Engine and Hardware Peripherals
                let sep_y = full.top() + 141.0;
                ui.painter().line_segment(
                    [pos2(full.left() + 10.0, sep_y), pos2(full.right() - 10.0, sep_y)],
                    Stroke::new(1.0_f32, BORDER_SUB),
                );

                // 2) Peripheral: Ajazz AJ139 Pro 4K Mouse (using real 2D AJ139 blueprint vector!)
                let mouse_caption = if !self.snap.receiver_connected {
                    "--".to_string()
                } else if let Some(p) = self.snap.battery_pct {
                    format!("{p}%")
                } else {
                    "4K".to_string()
                };
                let mouse_dot = if !self.snap.receiver_connected {
                    INK_DIM
                } else if mouse_low_bat {
                    blink_red
                } else if mouse_charging_active {
                    ALERT_RED
                } else if self.snap.mouse_online {
                    INK_PURE
                } else {
                    INK_DIM
                };
                let m_selected = self.active_device == ActiveDevice::Mouse;
                let m_led_col = if self.snap.receiver_connected && self.snap.mouse_online {
                    Some(mouse_led_col.unwrap_or(EMERALD))
                } else {
                    None
                };
                let m_led_glow = if self.snap.receiver_connected && self.snap.mouse_online {
                    mouse_led_glow.max(0.75)
                } else {
                    0.0
                };
                let m_rect = Rect::from_center_size(
                    pos2(full.center().x, full.top() + 180.0),
                    vec2(48.0, 58.0),
                );
                if rail_device_button(
                    ui,
                    "rail_mouse",
                    m_rect,
                    m_selected,
                    mouse_dot,
                    &mouse_caption,
                    if self.snap.receiver_connected {
                        "Ajazz AJ139 Pro 4K"
                    } else {
                        "Ajazz AJ139 Pro 4K (Unplugged)"
                    },
                    move |p, c, _| {
                        let icon_area = Rect::from_center_size(pos2(c.x, c.y + 1.0), vec2(26.0, 27.0));
                        logo::draw_aj139_blueprint(p, icon_area, m_led_col, m_led_glow, m_selected);
                    },
                )
                .clicked()
                {
                    self.switch_device(ActiveDevice::Mouse);
                }

                // 3) Peripheral: Fantech Studio Pro WHG03P Headset (using real 2D WHG03P vector!)
                let hs_caption = if !self.hs_snap.connected {
                    "--".to_string()
                } else if let Some(bp) = self.hs_snap.battery_pct {
                    format!("{bp}%")
                } else if self.hs_snap.link_mode == HeadsetLinkMode::WiredUsb {
                    "USB".to_string()
                } else {
                    self.hs_snap.link_mode.short_tag().to_string()
                };
                let hs_dot = if !self.hs_snap.connected {
                    INK_DIM
                } else if hs_low_bat {
                    blink_red
                } else if self.hs_snap.link_mode == HeadsetLinkMode::WiredUsb {
                    ALERT_RED
                } else if self.hs_snap.link_mode == HeadsetLinkMode::Bluetooth {
                    Color32::from_rgb(96, 165, 250)
                } else {
                    INK_PURE
                };
                let h_selected = self.active_device == ActiveDevice::Headset;
                let h_led_col = if !self.hs_snap.connected {
                    None
                } else {
                    match self.hs_snap.link_mode {
                        HeadsetLinkMode::WiredUsb => Some(Color32::from_rgb(248, 113, 113)),
                        HeadsetLinkMode::Wireless24G => Some(EMERALD),
                        HeadsetLinkMode::Bluetooth => Some(Color32::from_rgb(96, 165, 250)),
                        HeadsetLinkMode::Disconnected => None,
                    }
                };
                let h_led_glow = if self.hs_snap.connected { 0.92 } else { 0.0 };
                let h_rect = Rect::from_center_size(
                    pos2(full.center().x, full.top() + 246.0),
                    vec2(48.0, 58.0),
                );
                if rail_device_button(
                    ui,
                    "rail_headset",
                    h_rect,
                    h_selected,
                    hs_dot,
                    &hs_caption,
                    if self.hs_snap.connected {
                        "Fantech Studio Pro WHG03P"
                    } else {
                        "Fantech Studio Pro WHG03P (Unplugged)"
                    },
                    move |p, c, _| {
                        let icon_area = Rect::from_center_size(pos2(c.x, c.y + 1.0), vec2(26.0, 27.0));
                        logo::draw_whg03p_blueprint(p, icon_area, h_led_col, h_led_glow, h_selected);
                    },
                )
                .clicked()
                {
                    self.switch_device(ActiveDevice::Headset);
                }

                // Bottom version pill -> About FirmX modal
                let update_avail = matches!(self.update_state, UpdateState::Available { .. });
                let ver_rect = Rect::from_center_size(
                    pos2(full.center().x, full.bottom() - 21.0),
                    vec2(46.0, 20.0),
                );
                let ver_resp = ui.interact(ver_rect, ui.id().with("fx_ver_about"), Sense::click());
                let vh = ver_resp.hovered();
                let vp = ui.painter();
                vp.rect_filled(ver_rect, CornerRadius::same(6), if vh { BG_HOVER } else { BG_TRACK });
                vp.rect_stroke(
                    ver_rect,
                    CornerRadius::same(6),
                    Stroke::new(
                        1.0_f32,
                        if vh {
                            BORDER_STRONG
                        } else if update_avail {
                            Color32::from_rgb(134, 96, 40)
                        } else {
                            BORDER_SUB
                        },
                    ),
                    StrokeKind::Inside,
                );
                vp.text(
                    ver_rect.center(),
                    egui::Align2::CENTER_CENTER,
                    APP_VERSION,
                    font_med(9.2),
                    if vh { INK_PURE } else { INK_MID },
                );
                if update_avail {
                    vp.circle_filled(
                        pos2(ver_rect.right() - 4.0, ver_rect.top() + 4.0),
                        2.5,
                        Color32::from_rgb(252, 211, 77),
                    );
                }
                if ver_resp
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text("About FirmX & check for updates")
                    .clicked()
                {
                    self.about_open = !self.about_open;
                    self.about_opened_at = Some(Instant::now());
                }
            });
    }

    // =========================================================================
    // Option B: Two-Tier Command Header (Unified 50 px Telemetry · Centered Tabs)
    // =========================================================================
    fn ui_top_bar(&mut self, ctx: &egui::Context) {
        let _ = self.ui_top_bar_measured(ctx);
    }

    fn ui_top_bar_measured(&mut self, ctx: &egui::Context) -> [Rect; 3] {
        let frame = Frame::NONE.fill(BG_RAIL).inner_margin(Margin::ZERO);
        let mut telemetry_rects = [Rect::NOTHING; 3];

        egui::TopBottomPanel::top("studio_top_bar")
            .resizable(false)
            .frame(frame)
            .show(ctx, |ui| {
                let outer_w = ui.available_width();
                let side_gutter = 24.0_f32;
                let (content_w, center_pad) =
                    centered_studio_width((outer_w - side_gutter * 2.0).max(320.0));
                let inner_x0 = ui.max_rect().left() + side_gutter + center_pad;
                let panel_left = ui.max_rect().left();
                let panel_right = ui.max_rect().right();

                let t_anim = self.anim_clock.elapsed().as_secs_f32();
                let issues = self.issue_count();

                // ---------- TIER 1 (64 px): Device Brand Left · 3 Equal 50 px Cards Right ----------
                let tier1_h = 64.0_f32;
                let tier1_full =
                    ui.allocate_exact_size(vec2(outer_w, tier1_h), Sense::hover()).0;
                let tier1_rect = Rect::from_min_size(
                    pos2(inner_x0, tier1_full.top()),
                    vec2(content_w, tier1_h),
                );
                let cy = tier1_rect.center().y;

                if self.active_device == ActiveDevice::RobX {
                    let p = ui.painter();
                    // Option B: Exact Tier 1 parity with AJ139 Pro & WHG03P - bare `RobX` when healthy,
                    // single sleek clickable pill ONLY when attention is needed!
                    let row1_y = cy - 8.5;
                    let row2_y = cy + 10.5;
                    let name_g = p.layout_no_wrap("RobX".to_string(), font_semi(15.2), INK_PURE);
                    let name_w = name_g.size().x;
                    p.galley(
                        pos2(tier1_rect.left(), row1_y - name_g.size().y * 0.5),
                        name_g,
                        INK_PURE,
                    );

                    let apo_installed = self.hs_snap.eq_apo.installed;
                    let apo_ready = self.hs_snap.eq_apo.ready_for_render();
                    let boom_conflict =
                        self.hs_snap.boom_audio_present && !self.boom_notice_dismissed;
                    let has_output = self.hs_snap.robx_has_output;
                    let m_on = self.hs_draft.master_enabled;

                    let attn_pill = if !apo_installed {
                        Some((
                            "NOT INSTALLED",
                            Color32::from_rgb(30, 24, 16),
                            Color32::from_rgb(76, 58, 30),
                            Color32::from_rgb(252, 211, 77),
                            "RobX Audio Engine is unavailable until Equalizer APO is installed (click to open Engine)",
                            true,
                        ))
                    } else if !apo_ready {
                        Some((
                            "SETUP REQUIRED",
                            Color32::from_rgb(30, 24, 16),
                            Color32::from_rgb(76, 58, 30),
                            Color32::from_rgb(252, 211, 77),
                            "Attach Equalizer APO to your playback device (click to open Engine)",
                            true,
                        ))
                    } else if boom_conflict {
                        Some((
                            "CONFLICT",
                            Color32::from_rgb(38, 18, 21),
                            Color32::from_rgb(92, 38, 44),
                            ALERT_RED,
                            "Boom 3D virtual audio driver detected (click to open Engine & resolve)",
                            true,
                        ))
                    } else if !has_output {
                        Some((
                            "NO OUTPUT",
                            Color32::from_rgb(38, 18, 21),
                            Color32::from_rgb(92, 38, 44),
                            ALERT_RED,
                            "No active playback device selected",
                            true,
                        ))
                    } else if !m_on {
                        Some((
                            "BYPASS",
                            BG_TRACK,
                            BORDER_SUB,
                            INK_DIM,
                            "RobX Audio Engine is bypassed (click to re-enable)",
                            false,
                        ))
                    } else {
                        None
                    };

                    if let Some((pill_txt, pill_bg, pill_border, pill_fg, pill_tip, open_engine)) =
                        attn_pill
                    {
                        let p_font = font_semi(8.2);
                        let p_tw = ui
                            .painter()
                            .layout_no_wrap(pill_txt.to_string(), p_font.clone(), pill_fg)
                            .size()
                            .x;
                        let pwr_rect = Rect::from_min_size(
                            pos2(tier1_rect.left() + name_w + 9.0, row1_y - 8.5),
                            vec2((p_tw + 14.0).max(54.0), 17.0),
                        );
                        let pwr_resp =
                            ui.interact(pwr_rect, ui.id().with("robx_master_hdr"), Sense::click());
                        let hp_p = ui.painter();
                        hp_p.rect_filled(pwr_rect, CornerRadius::same(5), pill_bg);
                        hp_p.rect_stroke(
                            pwr_rect,
                            CornerRadius::same(5),
                            Stroke::new(1.0_f32, pill_border),
                            StrokeKind::Inside,
                        );
                        let p_off = optical_text_offset_y(hp_p, &p_font);
                        let pg = hp_p.layout_no_wrap(pill_txt.to_string(), p_font, pill_fg);
                        hp_p.galley(
                            pos2(pwr_rect.center().x - pg.size().x * 0.5, pwr_rect.center().y - p_off),
                            pg,
                            pill_fg,
                        );
                        if pwr_resp
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(pill_tip)
                            .clicked()
                        {
                            if open_engine {
                                self.switch_robx_tab(RobXTab::Engine);
                            } else {
                                self.hs_draft.master_enabled = true;
                                self.push_hs_dsp(false);
                            }
                        }
                    }

                    // Clean, airy status subtitle on Row 2 (identical vertical rhythm & monochrome dot)
                    let dot_c = pos2(tier1_rect.left() + 4.0, row2_y);
                    let p = ui.painter();
                    let dev_sub = if !apo_installed {
                        p.circle_filled(dot_c, 4.4, Color32::from_rgba_unmultiplied(252, 211, 77, 42));
                        p.circle_filled(dot_c, 2.8, Color32::from_rgb(252, 211, 77));
                        "Setup required · Install RobX Engine to unlock DSP".to_string()
                    } else if !apo_ready {
                        p.circle_filled(dot_c, 4.4, Color32::from_rgba_unmultiplied(252, 211, 77, 42));
                        p.circle_filled(dot_c, 2.8, Color32::from_rgb(252, 211, 77));
                        "Setup required · Attach your playback device".to_string()
                    } else if boom_conflict {
                        p.circle_filled(dot_c, 4.4, Color32::from_rgba_unmultiplied(248, 113, 113, 44));
                        p.circle_filled(dot_c, 2.8, ALERT_RED);
                        "Boom 3D driver detected · Uninstall for clean audio".to_string()
                    } else if !has_output || self.hs_snap.render_name.is_empty() {
                        p.circle_filled(dot_c, 4.4, Color32::from_rgba_unmultiplied(248, 113, 113, 44));
                        p.circle_filled(dot_c, 2.8, ALERT_RED);
                        "No active playback device selected".to_string()
                    } else if !m_on {
                        p.circle_stroke(dot_c, 2.8, Stroke::new(1.3_f32, INK_DIM));
                        "Audio Engine · Bypassed · Click pill to enable".to_string()
                    } else {
                        p.circle_filled(dot_c, 4.4, Color32::from_white_alpha(32));
                        p.circle_filled(dot_c, 2.7, INK_PURE);
                        let short = if self.hs_snap.render_name.chars().count() > 36 {
                            format!(
                                "{}...",
                                self.hs_snap.render_name.chars().take(34).collect::<String>()
                            )
                        } else {
                            self.hs_snap.render_name.clone()
                        };
                        format!(
                            "Audio Engine · {short} · {:.0} kHz",
                            self.hs_snap.sample_rate_hz as f32 / 1000.0
                        )
                    };
                    let sg_max_w = (tier1_rect.width() - (if tier1_rect.width() < 940.0 { 514.0 } else { 560.0 })).max(120.0);
                    let dev_sub_fit = fit_text_to_width(p, &dev_sub, font_reg(11.2), sg_max_w);
                    let sg = p.layout_no_wrap(dev_sub_fit, font_reg(11.2), INK_MID);
                    p.galley(
                        pos2(tier1_rect.left() + 14.0, row2_y - sg.size().y * 0.5),
                        sg,
                        INK_MID,
                    );

                    // Option A topbar + Option B1 (Twin Vector Split): [ROB3D | EQ] | [MIC] | [Output Device + Mute + Fader]
                    // Text sizes match Mouse & WHG03P top cards (8.8 pt eyebrow labels, 14.5 pt primary values).
                    let card_h = 50.0_f32;
                    let wide_hud = tier1_rect.width() >= 960.0;
                    let narrow_hud = tier1_rect.width() < 780.0;
                    let w1 = if wide_hud {
                        318.0_f32
                    } else if narrow_hud {
                        182.0_f32
                    } else {
                        246.0_f32
                    };
                    let w2 = if wide_hud {
                        148.0_f32
                    } else if narrow_hud {
                        114.0_f32
                    } else {
                        130.0_f32
                    };
                    let w3 = if wide_hud {
                        248.0_f32
                    } else if narrow_hud {
                        184.0_f32
                    } else {
                        208.0_f32
                    };
                    let card_top = cy - card_h * 0.5;
                    let r3 = Rect::from_min_size(pos2(tier1_rect.right() - w3, card_top), vec2(w3, card_h));
                    let r2 = Rect::from_min_size(pos2(r3.left() - w2, card_top), vec2(w2, card_h));
                    let r1 = Rect::from_min_size(pos2(r2.left() - w1, card_top), vec2(w1, card_h));
                    let r1_split_x = if wide_hud {
                        r1.left() + 162.0
                    } else if narrow_hud {
                        r1.left() + 128.0
                    } else {
                        r1.left() + 128.0
                    };
                    let r1_l = Rect::from_min_max(r1.min, pos2(r1_split_x, r1.bottom()));
                    let r1_r = Rect::from_min_max(pos2(r1_split_x, r1.top()), r1.max);
                    let hud_rect = Rect::from_min_max(r1.min, r3.max);
                    telemetry_rects = [r1, r2, r3];

                    let c1_l_resp = ui.interact(r1_l, ui.id().with("robx_hud_3d"), Sense::click());
                    let c1_r_resp = ui.interact(r1_r, ui.id().with("robx_hud_eq"), Sense::click());
                    let c2_resp = ui.interact(r2, ui.id().with("robx_hud_mic"), Sense::click());

                    // Split Output Cell (r3): top band = Device Selector dropdown, bottom band = Mute + Volume Slider
                    let render_devices = self.hs_snap.render_devices.clone();
                    let (raw_dev_name, mode_hint) = match self.hs_draft.target_render_id.as_deref() {
                        None => {
                            if self.hs_snap.render_name.is_empty() {
                                ("Windows Default".to_string(), None)
                            } else {
                                let hint = self
                                    .hs_snap
                                    .render_guid
                                    .as_deref()
                                    .and_then(|gid| render_devices.iter().find(|d| d.id == gid))
                                    .map(|d| d.mode);
                                (self.hs_snap.render_name.clone(), hint)
                            }
                        }
                        Some(id) => render_devices
                            .iter()
                            .find(|d| d.id == id)
                            .map(|d| (d.name.clone(), Some(d.mode)))
                            .unwrap_or_else(|| ("Selected (Offline)".to_string(), None)),
                    };
                    let friendly_dev = friendly_output_device_name(&raw_dev_name, mode_hint);
                    let has_out = self.hs_snap.robx_has_output;
                    let out_muted = self.hs_snap.render_muted;

                    let dev_row_r = Rect::from_min_max(
                        pos2(r3.left() + 2.0, r3.top() + 2.0),
                        pos2(r3.right() - 2.0, cy - 1.0),
                    );
                    let spk_btn_r = Rect::from_min_max(
                        pos2(r3.left() + 8.0, cy - 1.0),
                        pos2(r3.left() + 30.0, r3.bottom() - 2.0),
                    );
                    let num_w = 24.0_f32;
                    let sld_r = Rect::from_min_max(
                        pos2(spk_btn_r.right() + 2.0, cy - 1.0),
                        pos2(r3.right() - num_w - 11.0, r3.bottom() - 2.0),
                    );

                    let pill_resp = ui
                        .interact(dev_row_r, ui.id().with("robx_out_pill_btn"), Sense::click())
                        .on_hover_text(format!(
                            "{raw_dev_name}\nWindows Default · {:.0} kHz · {}ch\nClick to switch playback output",
                            self.hs_snap.sample_rate_hz as f32 / 1000.0,
                            self.hs_snap.channels
                        ));
                    let spk_resp = ui
                        .interact(spk_btn_r, ui.id().with("robx_top_vol_mute"), Sense::click())
                        .on_hover_text(if out_muted { "Unmute playback output" } else { "Mute playback output" });
                    let sld_resp = ui
                        .interact(sld_r, ui.id().with("robx_top_vol_sld"), Sense::click_and_drag())
                        .on_hover_text("Drag or scroll to adjust output volume");

                    if c1_l_resp.hovered()
                        || c1_r_resp.hovered()
                        || c2_resp.hovered()
                        || pill_resp.hovered()
                        || (has_out && (spk_resp.hovered() || sld_resp.hovered() || sld_resp.dragged()))
                    {
                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                    }

                    let track_l = sld_r.left() + 4.0;
                    let track_r = (sld_r.right() - 4.0).max(track_l + 8.0);
                    if has_out && (sld_resp.dragged() || sld_resp.clicked()) {
                        if let Some(pos) = sld_resp.interact_pointer_pos() {
                            let frac = ((pos.x - track_l) / (track_r - track_l)).clamp(0.0, 1.0);
                            let next_v = (frac * 100.0).round() as u8;
                            let prev_v = self.hs_snap.render_vol_pct;
                            if next_v != prev_v {
                                self.emit_volume_sfx(prev_v, next_v);
                                self.hs_snap.render_vol_pct = next_v;
                                self.send_hs(HeadsetCommand::SetRenderVolume(next_v as f32 / 100.0));
                            }
                            if out_muted && next_v > 0 {
                                self.hs_snap.render_muted = false;
                                self.send_hs(HeadsetCommand::SetRenderMute(false));
                            }
                        }
                    }
                    if has_out && (sld_resp.hovered() || spk_resp.hovered() || pill_resp.hovered()) {
                        let dy = ctx.input(|i| i.raw_scroll_delta.y);
                        if dy.abs() > 0.1 {
                            let step: i16 = if dy > 0.0 { 2 } else { -2 };
                            let prev_v = self.hs_snap.render_vol_pct;
                            let next_v = (prev_v as i16 + step).clamp(0, 100) as u8;
                            if next_v != prev_v {
                                self.emit_volume_sfx(prev_v, next_v);
                                self.hs_snap.render_vol_pct = next_v;
                                self.send_hs(HeadsetCommand::SetRenderVolume(next_v as f32 / 100.0));
                            }
                        }
                    }
                    if has_out && spk_resp.clicked() {
                        self.send_hs(HeadsetCommand::ToggleRenderMute);
                    }
                    if pill_resp.clicked() {
                        self.robx_output_menu_open = !self.robx_output_menu_open;
                    }

                    let h1l = ctx.animate_bool_responsive(ui.id().with("robx_h1l"), c1_l_resp.hovered());
                    let h1r = ctx.animate_bool_responsive(ui.id().with("robx_h1r"), c1_r_resp.hovered());
                    let h2 = ctx.animate_bool_responsive(ui.id().with("robx_h2"), c2_resp.hovered());
                    let phov = ctx.animate_bool_responsive(
                        ui.id().with("robx_out_pill_hov"),
                        pill_resp.hovered() || self.robx_output_menu_open,
                    );
                    let fhov = ctx.animate_bool_responsive(
                        ui.id().with("robx_top_vol_hov"),
                        spk_resp.hovered() || sld_resp.hovered() || sld_resp.dragged(),
                    );

                    let rob3d_live = apo_ready
                        && self.hs_draft.master_enabled
                        && self.hs_draft.surround_mode != crate::audio_dsp::SurroundMode::Off;
                    let hud_border = if !apo_ready {
                        Color32::from_rgba_unmultiplied(252, 211, 77, 74)
                    } else if self.robx_output_menu_open {
                        BORDER_STRONG
                    } else if rob3d_live {
                        Color32::from_white_alpha(68)
                    } else {
                        BORDER_SUB
                    };

                    {
                        let hp = ui.painter();
                        hp.rect_filled(hud_rect.translate(vec2(0.0, 2.0)), CornerRadius::same(13), Color32::from_black_alpha(52));
                        hp.rect_filled(hud_rect, CornerRadius::same(13), BG_CARD);
                        if h1l > 0.01 {
                            hp.rect_filled(
                                r1_l.shrink2(vec2(1.0, 1.0)),
                                CornerRadius { nw: 12, ne: 0, sw: 12, se: 0 },
                                lerp_color(BG_CARD, BG_HOVER, h1l * 0.72),
                            );
                            hp.line_segment(
                                [pos2(r1_l.left() + 14.0, r1_l.bottom() - 2.0), pos2(r1_l.right() - 10.0, r1_l.bottom() - 2.0)],
                                Stroke::new(1.6_f32, Color32::from_white_alpha(((if rob3d_live { 215.0 } else { 175.0 }) * h1l).round() as u8)),
                            );
                        }
                        if h1r > 0.01 {
                            hp.rect_filled(
                                r1_r.shrink2(vec2(0.0, 1.0)),
                                CornerRadius::ZERO,
                                lerp_color(BG_CARD, BG_HOVER, h1r * 0.72),
                            );
                            hp.line_segment(
                                [pos2(r1_r.left() + 10.0, r1_r.bottom() - 2.0), pos2(r1_r.right() - 10.0, r1_r.bottom() - 2.0)],
                                Stroke::new(1.6_f32, Color32::from_white_alpha((185.0 * h1r).round() as u8)),
                            );
                        }
                        if h2 > 0.01 {
                            hp.rect_filled(
                                r2.shrink2(vec2(0.0, 1.0)),
                                CornerRadius::ZERO,
                                lerp_color(BG_CARD, BG_HOVER, h2 * 0.72),
                            );
                            hp.line_segment(
                                [pos2(r2.left() + 14.0, r2.bottom() - 2.0), pos2(r2.right() - 14.0, r2.bottom() - 2.0)],
                                Stroke::new(1.6_f32, Color32::from_white_alpha((175.0 * h2).round() as u8)),
                            );
                        }
                        if phov > 0.01 {
                            hp.rect_filled(
                                Rect::from_min_max(pos2(r3.left() + 1.0, r3.top() + 1.0), pos2(r3.right() - 1.0, cy - 1.0)),
                                CornerRadius { nw: 0, ne: 12, sw: 0, se: 0 },
                                lerp_color(BG_CARD, BG_HOVER, phov * 0.62),
                            );
                        }
                        hp.line_segment([pos2(r1_split_x, hud_rect.top() + 13.0), pos2(r1_split_x, hud_rect.bottom() - 13.0)], Stroke::new(1.0_f32, BORDER_HAIR));
                        hp.line_segment([pos2(r2.left(), hud_rect.top() + 10.0), pos2(r2.left(), hud_rect.bottom() - 10.0)], Stroke::new(1.0_f32, BORDER_HAIR));
                        hp.line_segment([pos2(r3.left(), hud_rect.top() + 10.0), pos2(r3.left(), hud_rect.bottom() - 10.0)], Stroke::new(1.0_f32, BORDER_HAIR));
                        hp.rect_stroke(hud_rect, CornerRadius::same(13), Stroke::new(1.0_f32, hud_border), StrokeKind::Inside);
                        hp.line_segment([pos2(hud_rect.left() + 12.0, hud_rect.top() + 1.0), pos2(hud_rect.right() - 12.0, hud_rect.top() + 1.0)], Stroke::new(1.0_f32, Color32::from_white_alpha(18)));

                        // Segment 1 (Option B1 Twin Vector Split): [Pack A Animated Mode Icon + Mode] | [10-Band EQ Curve + Preset]
                        let engine_on = apo_ready && self.hs_draft.master_enabled;
                        let orb_c = pos2(r1_l.left() + 21.0, cy);
                        draw_hud_rob3d_icon(hp, orb_c, self.hs_draft.surround_mode, engine_on, t_anim);
                        let t1_x = r1_l.left() + 38.0;
                        hp.text(pos2(t1_x, cy - 10.5), egui::Align2::LEFT_CENTER, "ROB3D", font_med(8.8), lerp_color(INK_DIM, INK_HIGH, h1l * 0.75));
                        let fx_n = self.hs_draft.active_fx_count();
                        let (rob3d_tag, rob3d_tag_col) = if !apo_ready {
                            ("OFF".to_string(), INK_DIM)
                        } else if !self.hs_draft.master_enabled {
                            ("BYPASS".to_string(), INK_DIM)
                        } else if fx_n > 0 {
                            (format!("{fx_n} FX"), INK_PURE)
                        } else if self.hs_draft.surround_mode == crate::audio_dsp::SurroundMode::Off {
                            ("2.0".to_string(), INK_DIM)
                        } else {
                            ("7.1".to_string(), INK_PURE)
                        };
                        hp.text(pos2(r1_l.right() - 10.0, cy - 10.5), egui::Align2::RIGHT_CENTER, rob3d_tag, font_med(8.8), rob3d_tag_col);
                        let surr_val = if !apo_ready {
                            "Locked"
                        } else if !self.hs_draft.master_enabled {
                            "Bypass"
                        } else if wide_hud {
                            self.hs_draft.surround_mode.short_label()
                        } else {
                            match self.hs_draft.surround_mode {
                                crate::audio_dsp::SurroundMode::Off => "Studio 2.0",
                                crate::audio_dsp::SurroundMode::Tactical71 => "Tactical",
                                crate::audio_dsp::SurroundMode::StudioNearfield => "Nearfield",
                                crate::audio_dsp::SurroundMode::Cinema71 => "Cinema",
                            }
                        };
                        let m_font = font_semi(if wide_hud { 14.5 } else { 13.0 });
                        let m_fit = fit_text_to_width(hp, surr_val, m_font.clone(), (r1_l.right() - t1_x - 8.0).max(40.0));
                        hp.text(pos2(t1_x, cy + 5.8), egui::Align2::LEFT_CENTER, m_fit, m_font, if engine_on { INK_PURE } else { INK_DIM });

                        // Right half: Live 10-band EQ curve + active preset name + top-right state tag
                        let eq_on = engine_on && self.hs_draft.eq_enabled;
                        let eq_flat = self.hs_draft.eq_gains_db.iter().all(|g| g.abs() < 0.05);
                        let curve_w = if narrow_hud { 32.0 } else { 30.0 };
                        let curve_r = Rect::from_min_size(
                            pos2(r1_r.left() + 11.0, cy - 9.0),
                            vec2(curve_w, 18.0),
                        );
                        draw_hud_eq_sparkline(hp, curve_r, &self.hs_draft.eq_gains_db, eq_on);
                        if !narrow_hud {
                            let eq_x = curve_r.right() + 8.0;
                            hp.text(pos2(eq_x, cy - 10.5), egui::Align2::LEFT_CENTER, "EQ", font_med(8.8), lerp_color(INK_DIM, INK_HIGH, h1r * 0.75));
                            let (eq_tag, eq_tag_col) = if !apo_ready {
                                ("LOCK".to_string(), INK_DIM)
                            } else if !self.hs_draft.master_enabled {
                                ("BYPASS".to_string(), INK_DIM)
                            } else if !self.hs_draft.eq_enabled {
                                ("OFF".to_string(), INK_DIM)
                            } else if self.hs_draft.manual_preamp_db.abs() >= 0.05 {
                                let db = self.hs_draft.manual_preamp_db;
                                (
                                    if db > 0.0 { format!("+{db:.1} dB") } else { format!("{db:.1} dB") },
                                    INK_PURE,
                                )
                            } else if eq_flat {
                                ("FLAT".to_string(), INK_DIM)
                            } else if self.hs_draft.auto_preamp {
                                ("AUTO".to_string(), INK_PURE)
                            } else {
                                ("ON".to_string(), INK_PURE)
                            };
                            hp.text(pos2(r1_r.right() - 10.0, cy - 10.5), egui::Align2::RIGHT_CENTER, eq_tag, font_med(8.8), eq_tag_col);
                            let raw_eq_name = if !apo_ready {
                                "Locked"
                            } else if !self.hs_draft.master_enabled {
                                "Bypass"
                            } else if !self.hs_draft.eq_enabled {
                                "Off"
                            } else if self.hs_draft.eq_preset == crate::audio_dsp::EqPreset::Custom {
                                self.hs_draft.active_profile_name.as_deref().unwrap_or("Custom")
                            } else if !wide_hud {
                                match self.hs_draft.eq_preset {
                                    crate::audio_dsp::EqPreset::StudioFlat => "Flat",
                                    crate::audio_dsp::EqPreset::FpsFootsteps => "FPS",
                                    crate::audio_dsp::EqPreset::WarmMusic => "Music",
                                    _ => self.hs_draft.eq_preset.label(),
                                }
                            } else {
                                self.hs_draft.eq_preset.label()
                            };
                            let eq_font = font_semi(if wide_hud { 14.5 } else { 13.0 });
                            let eq_fit = fit_text_to_width(hp, raw_eq_name, eq_font.clone(), (r1_r.right() - eq_x - 8.0).max(36.0));
                            hp.text(pos2(eq_x, cy + 5.8), egui::Align2::LEFT_CENTER, eq_fit, eq_font, if eq_on { INK_PURE } else { INK_DIM });
                        }

                        // Segment 2: MIC (Option C · Broadcast Wave Arcs + Cutout Diagonal Slash transition)
                        let robx_mic_mute_t = ctx.animate_value_with_time(
                            ui.id().with("robx_hud_mic_mute_t"),
                            if self.hs_snap.capture_muted { 1.0 } else { 0.0 },
                            0.28,
                        );
                        draw_hud_mic_icon(
                            hp,
                            pos2(r2.left() + 19.5, cy),
                            self.display_mic_peak,
                            robx_mic_mute_t,
                            apo_ready && self.hs_draft.mic_enc_enabled,
                            self.hs_snap.sidetone_active,
                            ctx.input(|i| i.time) as f32,
                            lerp_color(BG_CARD, BG_HOVER, h2 * 0.72),
                        );
                        let t2_x = r2.left() + 38.0;
                        hp.text(pos2(t2_x, cy - 10.5), egui::Align2::LEFT_CENTER, "MIC", font_med(8.8), lerp_color(INK_DIM, INK_HIGH, h2 * 0.75));
                        let (mic_tag, mic_tag_col) = if self.hs_snap.capture_muted {
                            ("MUTE", ALERT_RED)
                        } else if apo_ready && self.hs_draft.mic_enc_enabled {
                            ("ENC", INK_PURE)
                        } else if self.hs_snap.sidetone_active {
                            ("LIVE", INK_PURE)
                        } else if apo_ready && self.hs_draft.mic_effect != MicEffect::Normal {
                            ("FX", INK_PURE)
                        } else {
                            ("OPEN", INK_DIM)
                        };
                        hp.text(pos2(r2.right() - 10.0, cy - 10.5), egui::Align2::RIGHT_CENTER, mic_tag, font_med(8.8), mic_tag_col);
                        let mic_val = if self.hs_snap.capture_muted {
                            "Muted".to_string()
                        } else if apo_ready && self.hs_draft.mic_effect != MicEffect::Normal {
                            self.hs_draft.mic_effect.label().to_string()
                        } else {
                            format!("{}%", self.hs_snap.capture_vol_pct)
                        };
                        hp.text(pos2(t2_x, cy + 5.8), egui::Align2::LEFT_CENTER, mic_val, font_semi(if wide_hud { 14.5 } else { 13.0 }), if self.hs_snap.capture_muted { ALERT_RED } else { INK_PURE });

                        // Segment 3: Integrated Output Selector (top) + Mute & Master Volume Slider (bottom)
                        let top_cy = cy - 10.5;
                        let bot_cy = cy + 9.0;
                        let out_lbl = "OUTPUT";
                        let out_lbl_col = lerp_color(INK_DIM, INK_HIGH, phov * 0.8);
                        let olg = hp.layout_no_wrap(out_lbl.to_string(), font_med(8.8), out_lbl_col);
                        let ol_w = olg.size().x;
                        hp.galley(pos2(r3.left() + 12.0, top_cy - olg.size().y * 0.5), olg, out_lbl_col);

                        let ch_c = pos2(r3.right() - 14.0, top_cy);
                        let ch_dy = if self.robx_output_menu_open { -1.8_f32 } else { 1.8_f32 };
                        let ch_col = lerp_color(INK_DIM, INK_PURE, phov);
                        hp.line_segment([pos2(ch_c.x - 3.0, ch_c.y - ch_dy * 0.55), pos2(ch_c.x, ch_c.y + ch_dy)], Stroke::new(1.25_f32, ch_col));
                        hp.line_segment([pos2(ch_c.x, ch_c.y + ch_dy), pos2(ch_c.x + 3.0, ch_c.y - ch_dy * 0.55)], Stroke::new(1.25_f32, ch_col));

                        let dev_max_w = (ch_c.x - 9.0 - (r3.left() + 12.0 + ol_w + 8.0)).max(56.0);
                        let dev_font = font_med(9.3);
                        let disp_dev = fit_text_to_width(hp, &friendly_dev, dev_font.clone(), dev_max_w);
                        let dev_col = if !has_out {
                            INK_DIM
                        } else if phov > 0.05 {
                            INK_PURE
                        } else {
                            INK_HIGH
                        };
                        let dg = hp.layout_no_wrap(disp_dev, dev_font, dev_col);
                        hp.galley(pos2(ch_c.x - 7.0 - dg.size().x, top_cy - dg.size().y * 0.5), dg, dev_col);

                        // Music-reactive speaker vector icon (Option C · smooth wave-retract to clean X)
                        let robx_out_mute_t = ctx.animate_value_with_time(
                            ui.id().with("robx_hud_out_mute_t"),
                            if out_muted { 1.0 } else { 0.0 },
                            0.28,
                        );
                        let spk_c = pos2(spk_btn_r.center().x + 2.0, bot_cy);
                        draw_hud_output_icon(
                            hp,
                            spk_c,
                            self.display_out_peak,
                            &self.display_spectrum,
                            self.hs_snap.render_vol_pct,
                            !has_out,
                            robx_out_mute_t,
                        );

                        // Compact Option A Detent Rail volume slider (shared across FirmX)
                        let vol_target = if has_out { self.hs_snap.render_vol_pct as f32 / 100.0 } else { 0.0 };
                        let vol_anim_id = ui.id().with("robx_top_vol_anim");
                        let vol_disp = if sld_resp.dragged() {
                            let _ = ctx.animate_value_with_time(vol_anim_id, vol_target, 0.0);
                            vol_target
                        } else {
                            ctx.animate_value_with_time(vol_anim_id, vol_target, 0.085)
                        };
                        paint_detent_rail_mode(
                            hp,
                            track_l,
                            track_r,
                            bot_cy,
                            2.5,
                            10.6,
                            vol_disp,
                            None,
                            false,
                            has_out,
                            fhov,
                            out_muted,
                        );

                        // Click-to-type bare tabular volume number on bottom right (no % sign!)
                        let num_r = Rect::from_min_max(
                            pos2(r3.right() - 36.0, bot_cy - 9.0),
                            pos2(r3.right() - 8.0, bot_cy + 9.0),
                        );
                        if !self.robx_vol_editing {
                            let num_txt = if !has_out {
                                "--".to_string()
                            } else {
                                format!("{}", self.hs_snap.render_vol_pct)
                            };
                            let num_font = font_semi(10.8);
                            let num_col = if !has_out {
                                INK_DIM
                            } else if out_muted {
                                ALERT_RED
                            } else {
                                INK_PURE
                            };
                            let ng = hp.layout_no_wrap(num_txt, num_font.clone(), num_col);
                            let off_y = optical_text_offset_y(hp, &num_font);
                            hp.galley(
                                pos2(r3.right() - 12.0 - ng.size().x, bot_cy - off_y),
                                ng,
                                num_col,
                            );
                        }
                        if has_out && !self.robx_vol_editing {
                            let n_resp = ui
                                .interact(num_r, ui.id().with("robx_top_vol_num"), Sense::click())
                                .on_hover_text("Click to type exact volume (0-100)");
                            if n_resp.hovered() {
                                ctx.set_cursor_icon(egui::CursorIcon::Text);
                                ui.painter().rect_stroke(
                                    num_r.shrink(0.5),
                                    CornerRadius::same(4),
                                    Stroke::new(0.8_f32, BORDER_STRONG),
                                    StrokeKind::Inside,
                                );
                            }
                            if n_resp.clicked() {
                                self.robx_vol_editing = true;
                                self.robx_vol_edit_text = format!("{}", self.hs_snap.render_vol_pct);
                                self.robx_vol_edit_just_opened = true;
                            }
                        }
                    }

                    if self.robx_vol_editing && has_out {
                        let edit_r = Rect::from_min_max(
                            pos2(r3.right() - 40.0, (cy + 9.0) - 9.5),
                            pos2(r3.right() - 7.0, (cy + 9.0) + 9.5),
                        );
                        let mut commit_v = false;
                        let mut cancel_v = false;
                        let area_v = egui::Area::new(egui::Id::new("robx_vol_inline_edit"))
                            .order(egui::Order::Foreground)
                            .fixed_pos(edit_r.min)
                            .show(ctx, |ui| {
                                Frame::NONE
                                    .fill(Color32::from_rgb(18, 19, 25))
                                    .stroke(Stroke::new(1.2_f32, INK_PURE))
                                    .corner_radius(CornerRadius::same(5))
                                    .inner_margin(Margin::symmetric(3, 1))
                                    .show(ui, |ui| {
                                        let te = ui.add_sized(
                                            vec2(27.0, 17.0),
                                            egui::TextEdit::singleline(&mut self.robx_vol_edit_text)
                                                .horizontal_align(Align::Center)
                                                .frame(false)
                                                .text_color(INK_PURE)
                                                .char_limit(3),
                                        );
                                        if self.robx_vol_edit_just_opened {
                                            te.request_focus();
                                            self.robx_vol_edit_just_opened = false;
                                        }
                                        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                            cancel_v = true;
                                        } else if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                            commit_v = true;
                                        } else if te.lost_focus() {
                                            commit_v = true;
                                        }
                                    });
                            });
                        if !cancel_v && !commit_v && ctx.input(|i| i.pointer.any_pressed()) {
                            if let Some(ppos) = ctx.input(|i| i.pointer.interact_pos()) {
                                if !area_v.response.rect.contains(ppos) {
                                    commit_v = true;
                                }
                            }
                        }
                        if commit_v {
                            if let Ok(parsed) = self.robx_vol_edit_text.trim().parse::<i32>() {
                                let next_v = parsed.clamp(0, 100) as u8;
                                let prev_v = self.hs_snap.render_vol_pct;
                                if next_v != prev_v {
                                    self.emit_volume_sfx(prev_v, next_v);
                                    self.hs_snap.render_vol_pct = next_v;
                                    self.send_hs(HeadsetCommand::SetRenderVolume(next_v as f32 / 100.0));
                                }
                                if out_muted && next_v > 0 {
                                    self.hs_snap.render_muted = false;
                                    self.send_hs(HeadsetCommand::SetRenderMute(false));
                                }
                            }
                            self.robx_vol_editing = false;
                        } else if cancel_v {
                            self.robx_vol_editing = false;
                        }
                    }

                    let rob3d_tip = if !apo_ready {
                        "RobX Audio Engine unavailable\nRight-click: Open Rob3D".to_string()
                    } else {
                        format!(
                            "Rob3D: {}\nLeft-click: Cycle 2.0 / 7.1 mode · Scroll: Prev/Next · Right-click: Open Rob3D",
                            self.hs_draft.surround_mode.short_label()
                        )
                    };
                    let eq_name_lbl = if self.hs_draft.eq_preset == crate::audio_dsp::EqPreset::Custom {
                        self.hs_draft.active_profile_name.as_deref().unwrap_or("Custom")
                    } else {
                        self.hs_draft.eq_preset.label()
                    };
                    let eq_tip = if !apo_ready {
                        "Equalizer unavailable until RobX Audio Engine is ready\nRight-click: Open Equalizer".to_string()
                    } else {
                        format!(
                            "Equalizer: {} ({})\nLeft-click: Toggle On/Off · Scroll: Cycle presets · Right-click: Open Equalizer",
                            eq_name_lbl,
                            if self.hs_draft.eq_enabled { "On" } else { "Off" }
                        )
                    };
                    let mic_tip = format!(
                        "Mic: {}\nLeft-click: Mute / Unmute · Scroll: Volume · Right-click: Open Mic Studio",
                        if self.hs_snap.capture_muted {
                            "Muted".to_string()
                        } else {
                            format!("{}%", self.hs_snap.capture_vol_pct)
                        }
                    );

                    let c1_l = c1_l_resp.on_hover_text(rob3d_tip);
                    let c1_r = c1_r_resp.on_hover_text(eq_tip);
                    let c2 = c2_resp.on_hover_text(mic_tip);
                    let top_scroll_y = ctx.input(|i| i.raw_scroll_delta.y);

                    // ROB3D: Left-click / Scroll cycles modes without committing unsaved EQ edits (Bug #1 & #2 fix)
                    if c1_l.secondary_clicked() {
                        self.switch_robx_tab(RobXTab::Rob3D);
                    } else if apo_ready && (c1_l.clicked() || (c1_l.hovered() && top_scroll_y.abs() > 0.1)) {
                        let modes = crate::audio_dsp::SurroundMode::ALL;
                        let cur_idx = modes.iter().position(|m| *m == self.hs_draft.surround_mode).unwrap_or(0);
                        let next_idx = if c1_l.clicked() || top_scroll_y < 0.0 {
                            (cur_idx + 1) % modes.len()
                        } else {
                            (cur_idx + modes.len() - 1) % modes.len()
                        };
                        let next_mode = modes[next_idx];
                        self.hs_draft.surround_mode = next_mode;
                        self.rob3d_sweep_start = None;
                        self.rob3d_lr_sweep_start = None;
                        self.rob3d_ping_spk = None;
                        self.robx_toggle_grace_until =
                            Some(Instant::now() + std::time::Duration::from_millis(450));
                        self.send_hs(HeadsetCommand::SetSurroundMode(next_mode));
                    }

                    // EQ: Left-click toggles On/Off without committing unsaved EQ edits (Bug #1 & #2 fix)
                    if c1_r.secondary_clicked() {
                        self.switch_robx_tab(RobXTab::Equalizer);
                    } else if apo_ready && c1_r.clicked() {
                        self.hs_draft.eq_enabled = !self.hs_draft.eq_enabled;
                        self.robx_toggle_grace_until =
                            Some(Instant::now() + std::time::Duration::from_millis(450));
                        self.send_hs(HeadsetCommand::ToggleEqEnabled);
                    } else if apo_ready && c1_r.hovered() && top_scroll_y.abs() > 0.1 {
                        let eq_clean = self.robx_eq_edit_band.is_none()
                            && !self.robx_eq_drag_moved
                            && (0..10).all(|i| {
                                (self.hs_draft.eq_gains_db[i] - self.robx_eq_committed_gains[i]).abs() < 0.01
                            });
                        if eq_clean {
                            let mut choices: Vec<(bool, String)> = crate::audio_dsp::EqPreset::BUILTINS
                                .iter()
                                .map(|p| (false, p.label().to_string()))
                                .collect();
                            for cp in &self.hs_draft.custom_profiles {
                                choices.push((true, cp.name.clone()));
                            }
                            if !choices.is_empty() {
                                let cur_idx = choices
                                    .iter()
                                    .position(|(is_c, nm)| {
                                        if *is_c {
                                            self.hs_draft.eq_preset == crate::audio_dsp::EqPreset::Custom
                                                && self.hs_draft.active_profile_name.as_deref() == Some(nm.as_str())
                                        } else {
                                            self.hs_draft.eq_preset.label() == nm.as_str()
                                        }
                                    })
                                    .unwrap_or(0);
                                let step = if top_scroll_y < 0.0 { 1 } else { choices.len() - 1 };
                                let (next_c, next_nm) = &choices[(cur_idx + step) % choices.len()];
                                if *next_c {
                                    self.hs_draft.select_custom_profile(next_nm);
                                } else if let Some(&p) = crate::audio_dsp::EqPreset::BUILTINS
                                    .iter()
                                    .find(|p| p.label() == next_nm.as_str())
                                {
                                    self.hs_draft.apply_preset(p);
                                }
                                self.robx_eq_committed_gains = self.hs_draft.eq_gains_db;
                                self.robx_eq_committed_preset = self.hs_draft.eq_preset;
                                self.robx_eq_committed_profile = self.hs_draft.active_profile_name.clone();
                                self.push_hs_live();
                                self.push_hs_dsp(true);
                            }
                        }
                    }

                    // MIC: Left-click toggles Mute/Unmute; Scroll adjusts volume %; Right-click opens Mic Studio tab
                    if c2.secondary_clicked() {
                        self.switch_robx_tab(RobXTab::MicStudio);
                    } else if c2.clicked() {
                        let next_m = !self.hs_snap.capture_muted;
                        self.hs_snap.capture_muted = next_m;
                        self.send_hs(HeadsetCommand::SetCaptureMute(next_m));
                    } else if c2.hovered() && top_scroll_y.abs() > 0.1 {
                        let step: i16 = if top_scroll_y > 0.0 { 2 } else { -2 };
                        let next_v = (self.hs_snap.capture_vol_pct as i16 + step).clamp(0, 100) as u8;
                        if next_v != self.hs_snap.capture_vol_pct {
                            self.hs_snap.capture_vol_pct = next_v;
                            self.send_hs(HeadsetCommand::SetCaptureVolume(next_v as f32 / 100.0));
                        }
                    }

                    let mid_y = tier1_full.bottom();
                    ui.painter().line_segment([pos2(panel_left, mid_y), pos2(panel_right, mid_y)], Stroke::new(1.0_f32, Color32::from_rgb(24, 24, 30)));

                    // Tier 2 (42 px): Crisp Centered 5-Tab Bar (matches AJ139 Pro & WHG03P rhythm 1:1!)
                    let tier2_h = 42.0_f32;
                    let tier2_full = ui.allocate_exact_size(vec2(outer_w, tier2_h), Sense::hover()).0;
                    let compact_nav = tier1_rect.width() < 740.0;
                    let robx_nav: [(RobXTab, &str, f32); 5] = if compact_nav {
                        [
                            (RobXTab::Rob3D, "Rob3D", 74.0),
                            (RobXTab::Equalizer, "Equalizer", 86.0),
                            (RobXTab::MicStudio, "Mic Studio", 92.0),
                            (RobXTab::AppMixer, "App Mixer", 88.0),
                            (RobXTab::Engine, "Engine", 74.0),
                        ]
                    } else {
                        [
                            (RobXTab::Rob3D, "Rob3D", 92.0),
                            (RobXTab::Equalizer, "Equalizer", 108.0),
                            (RobXTab::MicStudio, "Mic Studio", 114.0),
                            (RobXTab::AppMixer, "App Mixer", 110.0),
                            (RobXTab::Engine, "Engine", 92.0),
                        ]
                    };
                    let nav_gap = if compact_nav { 4.0_f32 } else { 8.0_f32 };
                    let total_nav_w: f32 = robx_nav.iter().map(|(_, _, w)| *w).sum::<f32>() + nav_gap * 4.0;
                    let mut cx = tier2_full.center().x - total_nav_w * 0.5;
                    for (rt, label, w) in robx_nav {
                        let tab_rect = Rect::from_min_size(pos2(cx, tier2_full.top()), vec2(w, tier2_h));
                        let resp = ui.interact(tab_rect, ui.id().with(("robx_tier2_tab", label)), Sense::click());
                        let selected = self.robx_tab == rt;
                        let tp = ui.painter();
                        if resp.hovered() && !selected {
                            tp.rect_filled(tab_rect.shrink2(vec2(2.0, 5.0)), CornerRadius::same(8), Color32::from_rgb(20, 20, 25));
                        }
                        let fg = if selected { INK_PURE } else if resp.hovered() { INK_HIGH } else { Color32::from_rgb(146, 146, 159) };
                        let nav_fs = if compact_nav { 11.8 } else { 12.6 };
                        let lg = tp.layout_no_wrap(label.into(), if selected { font_semi(nav_fs) } else { font_med(nav_fs) }, fg);
                        let cw = 14.0 + 6.0 + lg.size().x;
                        let sx = tab_rect.center().x - cw * 0.5;
                        let ic = pos2(sx + 7.0, tab_rect.center().y);
                        match rt {
                            RobXTab::Rob3D => draw_icon_surround(tp, ic, fg),
                            RobXTab::Equalizer => draw_icon_eq(tp, ic, fg),
                            RobXTab::MicStudio => draw_icon_mic(tp, ic, fg),
                            RobXTab::AppMixer => draw_icon_mixer(tp, ic, fg),
                            RobXTab::Engine => draw_icon_engine(tp, ic, fg),
                        }
                        tp.galley(pos2(sx + 20.0, tab_rect.center().y - lg.size().y * 0.5), lg, fg);
                        if rt == RobXTab::Engine && !apo_ready {
                            tp.circle_filled(pos2(tab_rect.right() - 8.0, tab_rect.top() + 11.0), 2.4, Color32::from_rgb(252, 211, 77));
                        }
                        if selected {
                            let bar = Rect::from_min_max(pos2(tab_rect.left() + 10.0, tab_rect.bottom() - 2.5), pos2(tab_rect.right() - 10.0, tab_rect.bottom()));
                            tp.rect_filled(bar, CornerRadius::same(2), INK_PURE);
                        }
                        if resp.clicked() && self.robx_tab != rt {
                            self.switch_robx_tab(rt);
                        }
                        cx += w + nav_gap;
                    }

                    // Custom obsidian floating dropdown menu for Output selection (anchored under r3!)
                    if self.robx_output_menu_open {
                        let menu_w = r3.width().max(332.0);
                        let menu_pos = pos2(r3.right() - menu_w, r3.bottom() + 6.0);
                        let mut close_menu = false;
                        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                            close_menu = true;
                        }
                        let area_resp = egui::Area::new(egui::Id::new("robx_out_menu_popup"))
                            .order(egui::Order::Foreground)
                            .fixed_pos(menu_pos)
                            .show(ctx, |ui| {
                                Frame::NONE
                                    .fill(Color32::from_rgb(13, 13, 16))
                                    .stroke(Stroke::new(1.0_f32, BORDER_STRONG))
                                    .corner_radius(CornerRadius::same(11))
                                    .inner_margin(Margin::symmetric(8, 8))
                                    .shadow(egui::Shadow {
                                        offset: [0, 8],
                                        blur: 22,
                                        spread: 0,
                                        color: Color32::from_black_alpha(150),
                                    })
                                    .show(ui, |ui| {
                                        ui.set_width(menu_w - 16.0);
                                        ui.spacing_mut().item_spacing.y = 4.0;
                                        ui.label(txt_med("PLAYBACK OUTPUT DEVICE", 9.0, INK_DIM));
                                        ui.add_space(2.0);

                                        let mut chosen_out = self.hs_draft.target_render_id.clone();
                                        let mut clicked_existing_non_default = false;
                                        if render_devices.is_empty() {
                                            ui.add_space(4.0);
                                            ui.label(txt_reg("No playback devices detected.", 10.6, INK_DIM));
                                        }
                                        for d in &render_devices {
                                            let sel = chosen_out
                                                .as_deref()
                                                .map_or(d.is_default, |tid| tid == d.id.as_str());
                                            let label = friendly_output_device_name(&d.name, Some(d.mode));
                                            if draw_output_device_row(
                                                ui,
                                                &label,
                                                Some(&d.name),
                                                sel,
                                                d.is_default,
                                            ) {
                                                // Selecting an output immediately sets it as Windows default and keeps the menu open
                                                if sel && !d.is_default {
                                                    clicked_existing_non_default = true;
                                                }
                                                chosen_out = Some(d.id.clone());
                                            }
                                        }
                                        if chosen_out != self.hs_draft.target_render_id {
                                            self.hs_draft.target_render_id = chosen_out;
                                            self.push_hs_dsp(false);
                                        } else if clicked_existing_non_default {
                                            self.send_hs(HeadsetCommand::SetDefaultRender);
                                        }

                                        let (sep_r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 7.0), Sense::hover());
                                        ui.painter().line_segment(
                                            [pos2(sep_r.left() + 2.0, sep_r.center().y), pos2(sep_r.right() - 2.0, sep_r.center().y)],
                                            Stroke::new(1.0_f32, BORDER_HAIR),
                                        );
                                        let mut auto_new = self.hs_draft.auto_switch_new_output;
                                        ui.allocate_ui_with_layout(
                                            vec2(ui.available_width(), 24.0),
                                            Layout::left_to_right(Align::Center),
                                            |ui| {
                                                ui.set_min_height(24.0);
                                                ui.label(txt_med("Auto-switch new devices", 10.2, INK_HIGH))
                                                    .on_hover_text("Automatically switch playback to newly plugged-in or turned-on devices");
                                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                    if pill_toggle_sm(ui, &mut auto_new).changed() {
                                                        self.hs_draft.auto_switch_new_output = auto_new;
                                                        self.send_hs(HeadsetCommand::SetAutoSwitchNewOutput(auto_new));
                                                    }
                                                });
                                            },
                                        );
                                    });
                            });
                        if !pill_resp.clicked() && ctx.input(|i| i.pointer.any_pressed()) {
                            if let Some(pos) = ctx.input(|i| i.pointer.interact_pos()) {
                                if !area_resp.response.rect.contains(pos) && !dev_row_r.contains(pos) {
                                    close_menu = true;
                                }
                            }
                        }
                        if close_menu {
                            self.robx_output_menu_open = false;
                        }
                    }

                    let bot_y = tier2_full.bottom();
                    ui.painter().line_segment([pos2(panel_left, bot_y), pos2(panel_right, bot_y)], Stroke::new(1.0_f32, BORDER_HAIR));
                    return;
                }

                if self.active_device == ActiveDevice::Headset {
                    let p = ui.painter();
                    let name_g = p.layout_no_wrap(
                        self.hs_snap.product_name.clone(),
                        font_semi(15.2),
                        INK_PURE,
                    );
                    p.galley(
                        pos2(tier1_rect.left(), cy - 8.5 - name_g.size().y * 0.5),
                        name_g,
                        INK_PURE,
                    );
                    let dot_c = pos2(tier1_rect.left() + 4.0, cy + 10.5);
                    let sr_khz = self.hs_snap.sample_rate_hz as f32 / 1000.0;
                    let (st_lbl, st_col) = if !self.hs_snap.connected {
                        p.circle_filled(dot_c, 3.0, ALERT_RED);
                        ("Unplugged · RobX still active for other headphones".to_string(), INK_DIM)
                    } else {
                        match self.hs_snap.link_mode {
                            HeadsetLinkMode::WiredUsb => {
                                let phase = (t_anim * 0.72) % 1.0;
                                let ring_r = 2.6 + ease_out_cubic(phase) * 4.8;
                                let ring_a = ((1.0 - phase) * 165.0).round() as u8;
                                p.circle_stroke(
                                    dot_c,
                                    ring_r,
                                    Stroke::new(
                                        1.1_f32,
                                        Color32::from_rgba_unmultiplied(
                                            EMERALD.r(),
                                            EMERALD.g(),
                                            EMERALD.b(),
                                            ring_a,
                                        ),
                                    ),
                                );
                                p.circle_filled(dot_c, 2.8, EMERALD);
                                (format!("Fantech · Wired USB-C · Charging · {sr_khz:.0} kHz"), INK_HIGH)
                            }
                            HeadsetLinkMode::Bluetooth => {
                                let bt_blue = Color32::from_rgb(96, 165, 250);
                                p.circle_filled(dot_c, 4.4, Color32::from_rgba_unmultiplied(96, 165, 250, 42));
                                p.circle_filled(dot_c, 2.8, bt_blue);
                                let lbl = match self.hs_snap.battery_pct {
                                    Some(bp) => format!("Fantech · Bluetooth · {bp}% Battery"),
                                    None => format!("Fantech · Bluetooth · {sr_khz:.0} kHz"),
                                };
                                (lbl, INK_HIGH)
                            }
                            HeadsetLinkMode::Wireless24G => {
                                p.circle_filled(dot_c, 2.8, EMERALD);
                                (format!("Fantech · 2.4GHz Wireless · {sr_khz:.0} kHz"), INK_MID)
                            }
                            HeadsetLinkMode::Disconnected => {
                                p.circle_filled(dot_c, 3.0, ALERT_RED);
                                ("Unplugged".to_string(), INK_DIM)
                            }
                        }
                    };
                    let sg = p.layout_no_wrap(st_lbl, font_reg(11.2), st_col);
                    p.galley(pos2(tier1_rect.left() + 14.0, cy + 10.5 - sg.size().y * 0.5), sg, st_col);

                    // Right: Machined Unified Obsidian HUD Strip (Link · Output · Microphone)
                    let card_h = 50.0_f32;
                    let w1 = 158.0_f32;
                    let w2 = 156.0_f32;
                    let w3 = 156.0_f32;
                    let card_top = cy - card_h * 0.5;
                    let r3 = Rect::from_min_size(pos2(tier1_rect.right() - w3, card_top), vec2(w3, card_h));
                    let r2 = Rect::from_min_size(pos2(r3.left() - w2, card_top), vec2(w2, card_h));
                    let r1 = Rect::from_min_size(pos2(r2.left() - w1, card_top), vec2(w1, card_h));
                    let hud_rect = Rect::from_min_max(r1.min, r3.max);
                    telemetry_rects = [r1, r2, r3];

                    let c1_resp = ui.interact(r1, ui.id().with("hs_hud_link"), Sense::click());
                    let c2_resp = ui.interact(r2, ui.id().with("hs_hud_out"), Sense::click());
                    let c3_resp = ui.interact(r3, ui.id().with("hs_hud_mic"), Sense::click());
                    let h1 = ctx.animate_bool_responsive(ui.id().with("hs_h1"), c1_resp.hovered());
                    let h2 = ctx.animate_bool_responsive(ui.id().with("hs_h2"), c2_resp.hovered());
                    let h3 = ctx.animate_bool_responsive(ui.id().with("hs_h3"), c3_resp.hovered());
                    if c1_resp.hovered() || c2_resp.hovered() || c3_resp.hovered() {
                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                    }

                    let bt_blue = Color32::from_rgb(96, 165, 250);
                    let hud_border = match self.hs_snap.link_mode {
                        HeadsetLinkMode::WiredUsb => Color32::from_rgba_unmultiplied(EMERALD.r(), EMERALD.g(), EMERALD.b(), 88),
                        HeadsetLinkMode::Bluetooth => Color32::from_rgba_unmultiplied(96, 165, 250, 92),
                        _ => BORDER_SUB,
                    };

                    {
                        let hp = ui.painter();
                        hp.rect_filled(hud_rect.translate(vec2(0.0, 2.0)), CornerRadius::same(13), Color32::from_black_alpha(52));
                        hp.rect_filled(hud_rect, CornerRadius::same(13), BG_CARD);
                        if h1 > 0.01 {
                            hp.rect_filled(
                                r1.shrink(1.0),
                                CornerRadius { nw: 12, ne: 0, sw: 12, se: 0 },
                                lerp_color(BG_CARD, BG_HOVER, h1 * 0.72),
                            );
                            let acc = if self.hs_snap.link_mode == HeadsetLinkMode::Bluetooth { bt_blue } else { INK_PURE };
                            hp.line_segment(
                                [pos2(r1.left() + 18.0, r1.bottom() - 2.0), pos2(r1.right() - 16.0, r1.bottom() - 2.0)],
                                Stroke::new(1.6_f32, acc.gamma_multiply(0.8 * h1)),
                            );
                        }
                        if h2 > 0.01 {
                            hp.rect_filled(
                                r2.shrink2(vec2(0.0, 1.0)),
                                CornerRadius::ZERO,
                                lerp_color(BG_CARD, BG_HOVER, h2 * 0.72),
                            );
                            hp.line_segment(
                                [pos2(r2.left() + 16.0, r2.bottom() - 2.0), pos2(r2.right() - 16.0, r2.bottom() - 2.0)],
                                Stroke::new(1.6_f32, Color32::from_white_alpha((175.0 * h2).round() as u8)),
                            );
                        }
                        if h3 > 0.01 {
                            hp.rect_filled(
                                r3.shrink(1.0),
                                CornerRadius { nw: 0, ne: 12, sw: 0, se: 12 },
                                lerp_color(BG_CARD, BG_HOVER, h3 * 0.72),
                            );
                            hp.line_segment(
                                [pos2(r3.left() + 16.0, r3.bottom() - 2.0), pos2(r3.right() - 18.0, r3.bottom() - 2.0)],
                                Stroke::new(1.6_f32, Color32::from_white_alpha((175.0 * h3).round() as u8)),
                            );
                        }
                        hp.line_segment([pos2(r2.left(), hud_rect.top() + 10.0), pos2(r2.left(), hud_rect.bottom() - 10.0)], Stroke::new(1.0_f32, BORDER_HAIR));
                        hp.line_segment([pos2(r3.left(), hud_rect.top() + 10.0), pos2(r3.left(), hud_rect.bottom() - 10.0)], Stroke::new(1.0_f32, BORDER_HAIR));
                        hp.rect_stroke(hud_rect, CornerRadius::same(13), Stroke::new(1.0_f32, hud_border), StrokeKind::Inside);
                        hp.line_segment([pos2(hud_rect.left() + 12.0, hud_rect.top() + 1.0), pos2(hud_rect.right() - 12.0, hud_rect.top() + 1.0)], Stroke::new(1.0_f32, Color32::from_white_alpha(18)));

                        // Segment 1: LINK (Animated Mode Icon + Live BT Battery Bar)
                        draw_hud_link_icon(hp, pos2(r1.left() + 21.0, cy), self.hs_snap.link_mode, t_anim);
                        let t1_x = r1.left() + 39.0;
                        hp.text(pos2(t1_x, cy - 10.5), egui::Align2::LEFT_CENTER, "LINK", font_med(8.8), lerp_color(INK_DIM, INK_HIGH, h1 * 0.75));
                        if let Some(bp) = self.hs_snap.battery_pct {
                            hp.text(pos2(r1.right() - 12.0, cy - 10.5), egui::Align2::RIGHT_CENTER, format!("{bp}%"), font_semi(9.6), bt_blue);
                            let br = Rect::from_min_max(pos2(t1_x, r1.bottom() - 5.5), pos2(r1.right() - 12.0, r1.bottom() - 2.8));
                            hp.rect_filled(br, CornerRadius::same(2), BG_TRACK);
                            let fw = (br.width() * (bp.min(100) as f32 / 100.0)).max(3.0);
                            hp.rect_filled(Rect::from_min_size(br.min, vec2(fw, br.height())), CornerRadius::same(2), bt_blue);
                        } else if let Some(fw) = &self.hs_snap.fw_version {
                            hp.text(pos2(r1.right() - 12.0, cy - 10.5), egui::Align2::RIGHT_CENTER, fw, font_reg(9.0), INK_DIM);
                        }
                        let link_val = match self.hs_snap.link_mode {
                            HeadsetLinkMode::WiredUsb => "USB-C",
                            HeadsetLinkMode::Wireless24G => "2.4GHz",
                            HeadsetLinkMode::Bluetooth => "Bluetooth",
                            HeadsetLinkMode::Disconnected => "Offline",
                        };
                        hp.text(pos2(t1_x, cy + 5.5), egui::Align2::LEFT_CENTER, link_val, font_semi(14.5), if self.hs_snap.connected { INK_PURE } else { INK_DIM });

                        // Segment 2: OUTPUT (Option C · Music-Reactive Speaker Cone + smooth X transition)
                        let hs_out_mute_t = ctx.animate_value_with_time(
                            ui.id().with("hs_hud_out_mute_t"),
                            if self.hs_snap.render_muted { 1.0 } else { 0.0 },
                            0.28,
                        );
                        draw_hud_output_icon(
                            hp,
                            pos2(r2.left() + 22.0, cy),
                            self.display_out_peak,
                            &self.display_spectrum,
                            self.hs_snap.render_vol_pct,
                            !self.hs_snap.connected,
                            hs_out_mute_t,
                        );
                        let t2_x = r2.left() + 42.0;
                        hp.text(pos2(t2_x, cy - 10.5), egui::Align2::LEFT_CENTER, "OUTPUT", font_med(8.8), lerp_color(INK_DIM, INK_HIGH, h2 * 0.75));
                        let out_txt = if !self.hs_snap.connected {
                            "--".to_string()
                        } else if self.hs_snap.render_muted {
                            "Muted".to_string()
                        } else {
                            format!("{}%", self.hs_snap.render_vol_pct)
                        };
                        let og = hp.layout_no_wrap(out_txt, font_semi(15.6), if self.hs_snap.render_muted { ALERT_RED } else { INK_PURE });
                        let ow = og.size().x;
                        hp.galley(pos2(t2_x, cy + 6.0 - og.size().y * 0.5), og, if self.hs_snap.render_muted { ALERT_RED } else { INK_PURE });
                        if self.hs_snap.connected && !self.hs_snap.render_muted {
                            hp.text(pos2(t2_x + ow + 4.0, cy + 7.2), egui::Align2::LEFT_CENTER, format!("{:+.0} dB", self.hs_snap.render_vol_db), font_reg(9.6), INK_MID);
                        }

                        // Segment 3: MICROPHONE (Option C · Broadcast Wave Arcs + Cutout Diagonal Slash transition)
                        let apo_ready = self.hs_snap.eq_apo.ready_for_render();
                        let hs_mic_mute_t = ctx.animate_value_with_time(
                            ui.id().with("hs_hud_mic_mute_t"),
                            if self.hs_snap.capture_muted || !self.hs_snap.connected {
                                1.0
                            } else {
                                0.0
                            },
                            0.28,
                        );
                        draw_hud_mic_icon(
                            hp,
                            pos2(r3.left() + 20.0, cy),
                            self.display_mic_peak,
                            hs_mic_mute_t,
                            apo_ready && self.hs_draft.mic_enc_enabled,
                            self.hs_snap.sidetone_active,
                            ctx.input(|i| i.time) as f32,
                            lerp_color(BG_CARD, BG_HOVER, h3 * 0.72),
                        );
                        let t3_x = r3.left() + 40.0;
                        hp.text(pos2(t3_x, cy - 10.5), egui::Align2::LEFT_CENTER, "MICROPHONE", font_med(8.8), lerp_color(INK_DIM, INK_HIGH, h3 * 0.75));
                        if apo_ready && self.hs_draft.mic_enc_enabled {
                            hp.text(pos2(r3.right() - 12.0, cy - 10.5), egui::Align2::RIGHT_CENTER, "ENC", font_med(8.8), INK_PURE);
                        }
                        let mic_txt = if !self.hs_snap.connected {
                            "--".to_string()
                        } else if self.hs_snap.capture_muted {
                            "Muted".to_string()
                        } else {
                            format!("{}%", self.hs_snap.capture_vol_pct)
                        };
                        hp.text(pos2(t3_x, cy + 6.5), egui::Align2::LEFT_CENTER, mic_txt, font_semi(15.6), if self.hs_snap.capture_muted { ALERT_RED } else { INK_PURE });
                    }

                    if c1_resp.on_hover_text("Click to refresh WHG03P hardware status").clicked() {
                        self.send_hs(HeadsetCommand::Refresh);
                    }
                    if c2_resp.on_hover_text("Click to mute / unmute headphones").clicked() {
                        self.send_hs(HeadsetCommand::ToggleRenderMute);
                    }
                    if c3_resp.on_hover_text("Click to mute / unmute microphone").clicked() {
                        self.send_hs(HeadsetCommand::SetCaptureMute(!self.hs_snap.capture_muted));
                    }

                    let mid_y = tier1_full.bottom();
                    ui.painter().line_segment([pos2(panel_left, mid_y), pos2(panel_right, mid_y)], Stroke::new(1.0_f32, Color32::from_rgb(24, 24, 30)));

                    // Tier 2 (42 px): Headset Overview + quick Open RobX shortcut
                    let tier2_h = 42.0_f32;
                    let tier2_full = ui.allocate_exact_size(vec2(outer_w, tier2_h), Sense::hover()).0;
                    let hw_w = 128.0_f32;
                    let robx_w = 132.0_f32;
                    let nav_gap = 8.0_f32;
                    let start_x = tier2_full.center().x - (hw_w + robx_w + nav_gap) * 0.5;
                    let hw_rect = Rect::from_min_size(pos2(start_x, tier2_full.top()), vec2(hw_w, tier2_h));
                    let tp = ui.painter();
                    let lg = tp.layout_no_wrap("Overview".into(), font_semi(12.8), INK_PURE);
                    let cw = 14.0 + 7.0 + lg.size().x;
                    let sx = hw_rect.center().x - cw * 0.5;
                    draw_icon_headset(tp, pos2(sx + 7.0, hw_rect.center().y), INK_PURE);
                    tp.galley(pos2(sx + 21.0, hw_rect.center().y - lg.size().y * 0.5), lg, INK_PURE);
                    tp.rect_filled(
                        Rect::from_min_max(pos2(hw_rect.left() + 10.0, hw_rect.bottom() - 2.5), pos2(hw_rect.right() - 10.0, hw_rect.bottom())),
                        CornerRadius::same(2),
                        INK_PURE,
                    );

                    let rx_rect = Rect::from_min_size(pos2(hw_rect.right() + nav_gap, tier2_full.top()), vec2(robx_w, tier2_h));
                    let rx_resp = ui.interact(rx_rect, ui.id().with("hs_jump_robx"), Sense::click());
                    let tp = ui.painter();
                    if rx_resp.hovered() {
                        tp.rect_filled(rx_rect.shrink2(vec2(2.0, 5.0)), CornerRadius::same(8), Color32::from_rgb(20, 20, 25));
                    }
                    let rfg = if rx_resp.hovered() { INK_PURE } else { Color32::from_rgb(146, 146, 159) };
                    let rlg = tp.layout_no_wrap("Open RobX".into(), font_med(12.8), rfg);
                    let rcw = 14.0 + 7.0 + rlg.size().x;
                    let rsx = rx_rect.center().x - rcw * 0.5;
                    draw_icon_robx(tp, pos2(rsx + 7.0, rx_rect.center().y), rfg);
                    tp.galley(pos2(rsx + 21.0, rx_rect.center().y - rlg.size().y * 0.5), rlg, rfg);
                    if rx_resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        self.switch_device(ActiveDevice::RobX);
                    }

                    let bot_y = tier2_full.bottom();
                    ui.painter().line_segment([pos2(panel_left, bot_y), pos2(panel_right, bot_y)], Stroke::new(1.0_f32, BORDER_HAIR));
                    return;
                }

                // Mouse Mode: clean device name + live status left (logo & version live on left rail)
                let live_led_level = self.mouse_led_live_level(t_anim);
                let p = ui.painter();
                let firmx_galley =
                    p.layout_no_wrap("AJ139 Pro 4K".to_string(), font_semi(15.2), INK_PURE);
                p.galley(
                    pos2(tier1_rect.left(), cy - 8.5 - firmx_galley.size().y * 0.5),
                    firmx_galley,
                    INK_PURE,
                );

                let dot_c = pos2(tier1_rect.left() + 4.0, cy + 10.5);
                let active_dpi_dot = self
                    .snap
                    .config
                    .as_ref()
                    .map(|c| c.dpi_stages[c.dpi_active.min(5) as usize].color)
                    .filter(|c| c[0].max(c[1]).max(c[2]) >= 40)
                    .map(|c| Color32::from_rgb(c[0], c[1], c[2]))
                    .unwrap_or(INK_PURE);
                let mouse_full = self.snap.battery_pct == Some(100);
                let (status_label, status_col) = if !self.snap.receiver_connected {
                    p.circle_filled(dot_c, 3.0, ALERT_RED);
                    ("Unplugged", INK_MID)
                } else if self.snap.charging && !mouse_full {
                    let phase = (t_anim * 0.72) % 1.0;
                    let ring_r = 2.6 + ease_out_cubic(phase) * 4.8;
                    let ring_a = ((1.0 - phase) * 165.0).round() as u8;
                    p.circle_stroke(
                        dot_c,
                        ring_r,
                        Stroke::new(
                            1.1_f32,
                            Color32::from_rgba_unmultiplied(ALERT_RED.r(), ALERT_RED.g(), ALERT_RED.b(), ring_a),
                        ),
                    );
                    p.circle_filled(dot_c, 2.8, ALERT_RED);
                    ("Wired · Charging", INK_HIGH)
                } else if self.snap.charging && mouse_full {
                    p.circle_filled(dot_c, 4.6, active_dpi_dot.gamma_multiply(0.24));
                    p.circle_filled(dot_c, 2.8, active_dpi_dot);
                    ("Wired · Full", INK_HIGH)
                } else if self.snap.mouse_online {
                    p.circle_filled(dot_c, 4.6, active_dpi_dot.gamma_multiply(0.24));
                    p.circle_filled(dot_c, 2.8, active_dpi_dot);
                    let lbl = match self.snap.connection_kind {
                        ConnectionKind::Dongle4K => "4K Wireless",
                        ConnectionKind::Dongle1K => "1K Wireless",
                        ConnectionKind::Wired => "Wired USB",
                        ConnectionKind::Disconnected => "Connected",
                    };
                    (lbl, INK_MID)
                } else {
                    p.circle_stroke(dot_c, 2.8, Stroke::new(1.25_f32, INK_DIM));
                    let sleep_thr = self
                        .snap
                        .config
                        .as_ref()
                        .map(|c| c.sleep_seconds as u32)
                        .unwrap_or(60);
                    let is_deep_sleep = self.snap.mouse_idle_secs >= sleep_thr;
                    let lbl = match (is_deep_sleep, self.snap.connection_kind) {
                        (false, ConnectionKind::Dongle4K) => "Idle · 4K",
                        (false, ConnectionKind::Dongle1K) => "Idle · 1K",
                        (false, _) => "Idle",
                        (true, ConnectionKind::Dongle4K) => "Asleep · 4K",
                        (true, ConnectionKind::Dongle1K) => "Asleep · 1K",
                        (true, _) => "Asleep",
                    };
                    (lbl, INK_DIM)
                };
                let status_galley = p.layout_no_wrap(
                    format!("Ajazz · {status_label}"),
                    font_reg(11.4),
                    status_col,
                );
                p.galley(
                    pos2(tier1_rect.left() + 14.0, cy + 10.5 - status_galley.size().y * 0.5),
                    status_galley,
                    status_col,
                );

                // Right: Option A Unified Obsidian HUD Strip (Polling · Active DPI · Battery)
                let card_h = 50.0_f32;
                let poll_w = 158.0_f32;
                let dpi_w = 156.0_f32;
                let bat_w = 156.0_f32;
                let card_top = cy - card_h * 0.5;

                let bat_rect = Rect::from_min_size(
                    pos2(tier1_rect.right() - bat_w, card_top),
                    vec2(bat_w, card_h),
                );
                let dpi_rect = Rect::from_min_size(
                    pos2(bat_rect.left() - dpi_w, card_top),
                    vec2(dpi_w, card_h),
                );
                let poll_rect = Rect::from_min_size(
                    pos2(dpi_rect.left() - poll_w, card_top),
                    vec2(poll_w, card_h),
                );
                let hud_rect = Rect::from_min_max(poll_rect.min, bat_rect.max);
                telemetry_rects = [poll_rect, dpi_rect, bat_rect];

                let low = self.snap.low_battery_alert_active
                    || (self
                        .snap
                        .battery_pct
                        .is_some_and(|p| p <= self.snap.low_battery_threshold.max(20))
                        && !self.snap.charging);
                let is_active_online = self.snap.receiver_connected && self.snap.mouse_online;
                let hud_border = if low {
                    let pulse = 0.5 - 0.5 * (t_anim / 1.3 * std::f32::consts::TAU).cos();
                    lerp_color(
                        ALERT_RED.gamma_multiply(0.35),
                        ALERT_RED.gamma_multiply(0.95),
                        pulse,
                    )
                } else if self.snap.charging {
                    Color32::from_rgba_unmultiplied(EMERALD.r(), EMERALD.g(), EMERALD.b(), 92)
                } else {
                    BORDER_SUB
                };

                let poll_resp =
                    ui.interact(poll_rect, ui.id().with("hero_poll_card"), Sense::click());
                let dpi_resp =
                    ui.interact(dpi_rect, ui.id().with("hero_dpi_card"), Sense::click());
                let bat_resp =
                    ui.interact(bat_rect, ui.id().with("hero_bat_card"), Sense::click());

                let poll_hover = ctx.animate_bool_responsive(
                    ui.id().with("hud_poll_hov_anim"),
                    poll_resp.hovered(),
                );
                let dpi_hover = ctx.animate_bool_responsive(
                    ui.id().with("hud_dpi_hov_anim"),
                    dpi_resp.hovered(),
                );
                if poll_resp.hovered() || dpi_resp.hovered() {
                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                }

                let mut jump_to_perf = false;

                // Machined unified strip shell (clean flat obsidian surface, sheen, hairline dividers)
                {
                    let hp = ui.painter();
                    hp.rect_filled(
                        hud_rect.translate(vec2(0.0, 2.0)),
                        CornerRadius::same(13),
                        Color32::from_black_alpha(52),
                    );
                    hp.rect_filled(
                        hud_rect,
                        CornerRadius::same(13),
                        BG_CARD,
                    );

                    // Sleek animated hover lift clipped neatly inside each clickable segment
                    if poll_hover > 0.01 {
                        hp.rect_filled(
                            poll_rect.shrink(1.0),
                            CornerRadius {
                                nw: 12,
                                ne: 0,
                                sw: 12,
                                se: 0,
                            },
                            lerp_color(BG_CARD, BG_HOVER, poll_hover * 0.72),
                        );
                        hp.line_segment(
                            [
                                pos2(poll_rect.left() + 18.0, poll_rect.bottom() - 2.0),
                                pos2(poll_rect.right() - 16.0, poll_rect.bottom() - 2.0),
                            ],
                            Stroke::new(
                                1.6_f32,
                                Color32::from_white_alpha((175.0 * poll_hover).round() as u8),
                            ),
                        );
                    }
                    if dpi_hover > 0.01 {
                        hp.rect_filled(
                            dpi_rect.shrink2(vec2(0.0, 1.0)),
                            CornerRadius::ZERO,
                            lerp_color(BG_CARD, BG_HOVER, dpi_hover * 0.72),
                        );
                    }

                    // Hairline internal dividers
                    hp.line_segment(
                        [
                            pos2(dpi_rect.left(), hud_rect.top() + 10.0),
                            pos2(dpi_rect.left(), hud_rect.bottom() - 10.0),
                        ],
                        Stroke::new(1.0_f32, BORDER_HAIR),
                    );
                    hp.line_segment(
                        [
                            pos2(bat_rect.left(), hud_rect.top() + 10.0),
                            pos2(bat_rect.left(), hud_rect.bottom() - 10.0),
                        ],
                        Stroke::new(1.0_f32, BORDER_HAIR),
                    );

                    // Crisp outer border & inner top sheen
                    hp.rect_stroke(
                        hud_rect,
                        CornerRadius::same(13),
                        Stroke::new(1.0_f32, hud_border),
                        StrokeKind::Inside,
                    );
                    hp.line_segment(
                        [
                            pos2(hud_rect.left() + 12.0, hud_rect.top() + 1.0),
                            pos2(hud_rect.right() - 12.0, hud_rect.top() + 1.0),
                        ],
                        Stroke::new(1.0_f32, Color32::from_white_alpha(18)),
                    );

                    // --- Segment 1: Polling Rate + Packet Tick Train ---
                    let poll_hz = self.snap.config.as_ref().map(|c| c.polling_hz);
                    draw_hud_polling_gauge(
                        hp,
                        pos2(poll_rect.left() + 23.5, cy + 1.0),
                        poll_hz,
                        is_active_online,
                        t_anim,
                    );

                    let p_tx = poll_rect.left() + 43.0;
                    hp.text(
                        pos2(p_tx, cy - 10.5),
                        egui::Align2::LEFT_CENTER,
                        "POLLING",
                        font_med(8.8),
                        lerp_color(INK_DIM, INK_HIGH, poll_hover * 0.75),
                    );
                    let hz_num = poll_hz
                        .map(|hz| hz.to_string())
                        .unwrap_or_else(|| "--".to_string());
                    let hz_galley = hp.layout_no_wrap(hz_num, font_semi(16.0), INK_PURE);
                    let hz_w = hz_galley.size().x;
                    hp.galley(
                        pos2(p_tx, cy + 6.0 - hz_galley.size().y * 0.5),
                        hz_galley,
                        INK_PURE,
                    );
                    let poll_sub = if !self.snap.receiver_connected {
                        "Hz · Off".to_string()
                    } else if !self.snap.mouse_online {
                        "Hz · Idle".to_string()
                    } else if let Some(hz) = poll_hz {
                        format!("Hz · {}", format_polling_latency(hz))
                    } else {
                        "Hz".to_string()
                    };
                    hp.text(
                        pos2(p_tx + hz_w + 4.0, cy + 7.2),
                        egui::Align2::LEFT_CENTER,
                        poll_sub,
                        font_reg(9.8),
                        INK_MID,
                    );

                    // --- Segment 2: Active DPI + Morphing Glowing Orb + Stage Pips ---
                    let (target_rgb, dpi_num, dpi_count, dpi_active) =
                        if let Some(cfg) = &self.snap.config {
                            let cnt = cfg.dpi_count.clamp(1, 6) as usize;
                            let idx = (cfg.dpi_active as usize).min(cnt - 1);
                            let rgb = cfg.dpi_stages[idx].color;
                            (
                                [rgb[0] as f32, rgb[1] as f32, rgb[2] as f32],
                                fmt_thousands(cfg.dpi_stages[idx].x),
                                cnt,
                                idx,
                            )
                        } else {
                            (
                                [INK_DIM.r() as f32, INK_DIM.g() as f32, INK_DIM.b() as f32],
                                "--".to_string(),
                                0,
                                0,
                            )
                        };
                    let orb_r = ctx.animate_value_with_time(
                        egui::Id::new("hud_dpi_orb_r"),
                        target_rgb[0],
                        0.22,
                    );
                    let orb_g = ctx.animate_value_with_time(
                        egui::Id::new("hud_dpi_orb_g"),
                        target_rgb[1],
                        0.22,
                    );
                    let orb_b = ctx.animate_value_with_time(
                        egui::Id::new("hud_dpi_orb_b"),
                        target_rgb[2],
                        0.22,
                    );
                    let orb_col = Color32::from_rgb(
                        orb_r.round().clamp(0.0, 255.0) as u8,
                        orb_g.round().clamp(0.0, 255.0) as u8,
                        orb_b.round().clamp(0.0, 255.0) as u8,
                    );

                    if dpi_hover > 0.01 {
                        let accent = if self.snap.config.is_some() {
                            orb_col
                        } else {
                            INK_PURE
                        };
                        hp.line_segment(
                            [
                                pos2(dpi_rect.left() + 16.0, dpi_rect.bottom() - 2.0),
                                pos2(dpi_rect.right() - 16.0, dpi_rect.bottom() - 2.0),
                            ],
                            Stroke::new(
                                1.6_f32,
                                accent.gamma_multiply(0.85 * dpi_hover),
                            ),
                        );
                    }

                    let orb_c = pos2(dpi_rect.left() + 21.0, cy);
                    if self.snap.config.is_some() {
                        // Continuous blend from unlit matte socket to glowing orb (zero pop/snap)
                        let glow = live_led_level.clamp(0.0, 1.0);
                        let soft = glow * glow;
                        if glow > 0.002 {
                            hp.circle_filled(orb_c, 10.5, orb_col.gamma_multiply(0.15 * soft));
                            hp.circle_filled(orb_c, 7.2, orb_col.gamma_multiply(0.32 * soft));
                        }
                        let orb_fill =
                            lerp_color(Color32::from_rgb(26, 26, 32), orb_col, glow);
                        hp.circle_filled(orb_c, 4.9, orb_fill);
                        if glow < 0.98 {
                            hp.circle_stroke(
                                orb_c,
                                4.9,
                                Stroke::new(
                                    1.2_f32,
                                    orb_col.gamma_multiply(0.55 * (1.0 - glow)),
                                ),
                            );
                        }
                        if glow > 0.01 {
                            hp.circle_filled(
                                orb_c + vec2(-1.4, -1.4),
                                1.5,
                                Color32::from_white_alpha((105.0 * soft).round() as u8),
                            );
                        }
                    } else {
                        hp.circle_filled(orb_c, 4.5, INK_DIM);
                    }

                    let d_tx = dpi_rect.left() + 36.0;
                    hp.text(
                        pos2(d_tx, cy - 10.5),
                        egui::Align2::LEFT_CENTER,
                        "ACTIVE DPI",
                        font_med(8.8),
                        lerp_color(INK_DIM, INK_HIGH, dpi_hover * 0.75),
                    );
                    if dpi_count > 0 {
                        let mut px = d_tx + 57.0;
                        let py = cy - 10.5;
                        for i in 0..dpi_count {
                            let is_cur = i == dpi_active;
                            let pw = if is_cur { 11.0_f32 } else { 4.5 };
                            let pr = Rect::from_min_size(
                                pos2(px, py - 2.25),
                                vec2(pw, 4.5),
                            );
                            if is_cur {
                                let glow = live_led_level.clamp(0.0, 1.0);
                                let soft = glow * glow;
                                if glow > 0.002 {
                                    hp.rect_filled(
                                        pr.expand2(vec2(1.5, 1.2)),
                                        CornerRadius::same(3),
                                        orb_col.gamma_multiply(0.32 * soft),
                                    );
                                }
                                let pip_fill =
                                    lerp_color(Color32::from_rgb(30, 30, 36), orb_col, glow);
                                hp.rect_filled(pr, CornerRadius::same(3), pip_fill);
                                if glow < 0.98 {
                                    hp.rect_stroke(
                                        pr,
                                        CornerRadius::same(3),
                                        Stroke::new(
                                            1.0_f32,
                                            orb_col.gamma_multiply(0.55 * (1.0 - glow)),
                                        ),
                                        StrokeKind::Inside,
                                    );
                                }
                            } else {
                                hp.rect_filled(pr, CornerRadius::same(3), BORDER_SUB);
                            }
                            px += pw + 3.5;
                        }
                    }

                    let d_galley = hp.layout_no_wrap(dpi_num, font_semi(16.0), INK_PURE);
                    let dw = d_galley.size().x;
                    hp.galley(
                        pos2(d_tx, cy + 6.0 - d_galley.size().y * 0.5),
                        d_galley,
                        INK_PURE,
                    );
                    hp.text(
                        pos2(d_tx + dw + 4.0, cy + 7.2),
                        egui::Align2::LEFT_CENTER,
                        "DPI",
                        font_reg(10.0),
                        INK_MID,
                    );

                    // --- Segment 3: Battery + Animated Shimmer / Low-Battery Pulse Bar ---
                    let bx0 = bat_rect.left() + 14.0;
                    let bx1 = bat_rect.right() - 14.0;
                    let pct_str = self
                        .snap
                        .battery_pct
                        .map(|p| format!("{p}%"))
                        .unwrap_or_else(|| "--".to_string());
                    let low_wave = 0.5 - 0.5 * (t_anim / 1.1 * std::f32::consts::TAU).cos();
                    let pct_col = if low {
                        lerp_color(ALERT_RED, Color32::from_rgb(252, 165, 165), low_wave * 0.6)
                    } else if self.snap.charging {
                        EMERALD
                    } else {
                        INK_PURE
                    };

                    let mut pct_x = bx0;
                    if self.snap.charging {
                        let glow = 0.55 + 0.45 * (t_anim * 3.0).sin();
                        draw_icon_bolt(
                            hp,
                            pos2(bx0 + 4.0, cy - 6.5),
                            lerp_color(EMERALD, INK_PURE, glow * 0.4),
                        );
                        pct_x += 12.0;
                    }
                    let pct_galley = hp.layout_no_wrap(pct_str, font_semi(16.5), pct_col);
                    let pct_w = pct_galley.size().x;
                    hp.galley(
                        pos2(pct_x, cy - 6.5 - pct_galley.size().y * 0.5),
                        pct_galley,
                        pct_col,
                    );

                    if self.snap.battery_settling && !self.snap.charging {
                        // Crisp compact pill badge with generous >= 10 px clearance from battery %
                        let badge_w = 56.0_f32;
                        let avail_r = bx1 - (pct_x + pct_w + 10.0);
                        if avail_r >= badge_w {
                            let badge_r = Rect::from_min_size(
                                pos2(bx1 - badge_w, cy - 14.5),
                                vec2(badge_w, 16.0),
                            );
                            hp.rect_filled(badge_r, CornerRadius::same(8), BG_TRACK);
                            hp.rect_stroke(
                                badge_r,
                                CornerRadius::same(8),
                                Stroke::new(1.0_f32, BORDER_SUB),
                                StrokeKind::Inside,
                            );
                            let dot_a = (0.35 + 0.65 * (0.5 + 0.5 * (t_anim * 3.8).sin())).clamp(0.0, 1.0);
                            hp.circle_filled(
                                pos2(badge_r.left() + 8.0, badge_r.center().y),
                                2.2,
                                INK_PURE.gamma_multiply(dot_a),
                            );
                            hp.text(
                                pos2(badge_r.center().x + 4.0, badge_r.center().y),
                                egui::Align2::CENTER_CENTER,
                                "Updating",
                                font_med(8.6),
                                INK_HIGH,
                            );
                        }
                    } else {
                        let v_str = self
                            .snap
                            .battery_mv
                            .filter(|&v| v > 0)
                            .map(|mv| format!("{:.3} V", mv as f32 / 1000.0))
                            .unwrap_or_else(|| "-- V".to_string());
                        hp.text(
                            pos2(bx1, cy - 5.5),
                            egui::Align2::RIGHT_CENTER,
                            v_str,
                            font_reg(10.2),
                            INK_MID,
                        );
                    }

                    // Option A: Thick 9 px Liquid Shimmer charging bar + bold animated crimson stripe low-battery bar
                    let bar_rect = Rect::from_min_max(
                        pos2(bx0, cy + 5.5),
                        pos2(bx1, cy + 14.5),
                    );
                    let bar_rad = CornerRadius::same(5);
                    hp.rect_filled(bar_rect, bar_rad, Color32::from_rgb(35, 35, 44));
                    let target_frac = self
                        .snap
                        .battery_pct
                        .map(|p| (p.min(100) as f32) / 100.0)
                        .unwrap_or(0.0);
                    let smooth_frac = ctx.animate_value_with_time(
                        egui::Id::new("bat_bar_smooth_frac"),
                        target_frac,
                        0.45,
                    );
                    if smooth_frac > 0.005 {
                        let fill_w = (bar_rect.width() * smooth_frac).max(9.0);
                        let fill_rect = Rect::from_min_size(
                            bar_rect.min,
                            vec2(fill_w, bar_rect.height()),
                        );

                        if self.snap.charging {
                            // Soft emerald aura under the capsule
                            hp.rect_filled(
                                fill_rect.expand2(vec2(1.5, 2.2)),
                                CornerRadius::same(6),
                                Color32::from_rgba_unmultiplied(74, 222, 128, 42),
                            );
                            // Smooth emerald horizontal gradient (#16A34A -> #4ADE80 -> #86EFAC)
                            let mut grad_mesh = egui::Mesh::default();
                            let stops: [(f32, Color32); 3] = [
                                (0.0, Color32::from_rgb(22, 163, 74)),
                                (0.55, Color32::from_rgb(74, 222, 128)),
                                (1.0, Color32::from_rgb(134, 239, 172)),
                            ];
                            let inset = 2.0_f32.min(fill_w * 0.25);
                            let mid = Rect::from_min_max(
                                pos2(fill_rect.left() + inset, fill_rect.top()),
                                pos2(fill_rect.right() - inset, fill_rect.bottom()),
                            );
                            // Rounded endcaps first so capsule silhouette stays silky smooth
                            hp.rect_filled(fill_rect, bar_rad, stops[0].1);
                            hp.circle_filled(
                                pos2(fill_rect.left() + 4.5, fill_rect.center().y),
                                4.5,
                                stops[0].1,
                            );
                            hp.circle_filled(
                                pos2(fill_rect.right() - 4.5, fill_rect.center().y),
                                4.5,
                                stops[2].1,
                            );
                            for (u, col) in stops {
                                let x = mid.left() + u * mid.width();
                                grad_mesh.colored_vertex(pos2(x, mid.top()), col);
                                grad_mesh.colored_vertex(pos2(x, mid.bottom()), col);
                            }
                            grad_mesh.add_triangle(0, 2, 3);
                            grad_mesh.add_triangle(0, 3, 1);
                            grad_mesh.add_triangle(2, 4, 5);
                            grad_mesh.add_triangle(2, 5, 3);
                            hp.add(egui::Shape::mesh(grad_mesh));

                            // Wide feathered liquid sheen sweeping smoothly left-to-right
                            if fill_w > 14.0 {
                                let cp = hp.with_clip_rect(fill_rect.shrink2(vec2(1.0, 0.5)));
                                let wave_phase = (t_anim / 1.65) % 1.0;
                                let band_w = (fill_w * 0.52).clamp(24.0, 62.0);
                                let cx = fill_rect.left() - band_w * 0.6
                                    + wave_phase * (fill_w + band_w * 1.2);
                                const SLICES: usize = 12;
                                let sw = band_w / SLICES as f32;
                                for i in 0..SLICES {
                                    let u = (i as f32 + 0.5) / SLICES as f32;
                                    let bell = (1.0 - (u * 2.0 - 1.0).abs()).powf(1.8);
                                    let a = (bell * 165.0).round() as u8;
                                    if a > 3 {
                                        let sx = cx - band_w * 0.5 + i as f32 * sw;
                                        cp.rect_filled(
                                            Rect::from_min_size(
                                                pos2(sx, fill_rect.top()),
                                                vec2(sw + 0.6, fill_rect.height()),
                                            ),
                                            CornerRadius::same(2),
                                            Color32::from_white_alpha(a),
                                        );
                                    }
                                }
                            }
                        } else if low {
                            // Soft pulsing crimson aura + bold animated diagonal warning stripes
                            let glow_a = (36.0 + 38.0 * low_wave).round() as u8;
                            hp.rect_filled(
                                fill_rect.expand2(vec2(1.5, 2.2)),
                                CornerRadius::same(6),
                                Color32::from_rgba_unmultiplied(239, 68, 68, glow_a),
                            );
                            let base_red = lerp_color(
                                Color32::from_rgb(200, 32, 32),
                                Color32::from_rgb(239, 68, 68),
                                low_wave * 0.55,
                            );
                            let hi_red = lerp_color(
                                Color32::from_rgb(239, 68, 68),
                                Color32::from_rgb(252, 165, 165),
                                low_wave * 0.45,
                            );
                            hp.rect_filled(fill_rect, bar_rad, base_red);
                            let cp = hp.with_clip_rect(fill_rect);
                            let period = 10.0_f32;
                            let offset = (t_anim * 12.0) % period;
                            let mut sx = fill_rect.left() - fill_rect.height() - period + offset;
                            while sx < fill_rect.right() + period {
                                let poly = vec![
                                    pos2(sx, fill_rect.bottom()),
                                    pos2(sx + 4.2, fill_rect.bottom()),
                                    pos2(sx + 9.2, fill_rect.top()),
                                    pos2(sx + 5.0, fill_rect.top()),
                                ];
                                cp.add(egui::Shape::convex_polygon(poly, hi_red, Stroke::NONE));
                                sx += period;
                            }
                        } else if self.snap.battery_settling {
                            // Calm gentle pulse while finishing resting-voltage measurement after unplug
                            let settle_wave = 0.5 - 0.5 * (t_anim / 1.8 * std::f32::consts::TAU).cos();
                            let bar_col = lerp_color(
                                Color32::from_rgb(156, 158, 168),
                                Color32::from_rgb(232, 232, 240),
                                settle_wave,
                            );
                            hp.rect_filled(fill_rect, bar_rad, bar_col);
                        } else {
                            let bar_col = if self.snap.mouse_online {
                                INK_PURE
                            } else {
                                INK_DIM
                            };
                            hp.rect_filled(fill_rect, bar_rad, bar_col);
                        }
                    }
                    if self.snap.low_battery_threshold > 0 && self.snap.low_battery_threshold < 100
                    {
                        let nx = bar_rect.left()
                            + bar_rect.width()
                                * (self.snap.low_battery_threshold as f32 / 100.0);
                        hp.rect_filled(
                            Rect::from_center_size(
                                pos2(nx, bar_rect.center().y),
                                vec2(2.0, bar_rect.height() + 4.0),
                            ),
                            CornerRadius::same(1),
                            Color32::from_rgb(138, 138, 156),
                        );
                    }
                }

                let status_line = if self.snap.charging {
                    "Charging via Wired · Adjusted for charger voltage"
                } else if self.snap.battery_settling {
                    "Just unplugged · Updating battery reading"
                } else if self.snap.mouse_online {
                    "On battery · Live reading"
                } else {
                    "Mouse asleep · Last saved reading"
                };
                let bat_hover = match (
                    self.snap.battery_pct,
                    self.snap.battery_mv.filter(|&v| v > 0),
                    self.snap.fw_battery_pct,
                ) {
                    (Some(pct), Some(v), Some(fw)) => format!(
                        "{status_line}\n\nEstimated charge: {pct}% (2000 mAh cell profile)\nCell voltage: {:.3} V ({v} mV)\nMouse built-in report: {fw}% (5% steps)\nHealthy range: 3.40 V (empty) to 4.16 V+ (full)",
                        v as f32 / 1000.0
                    ),
                    (Some(pct), Some(v), None) => format!(
                        "{status_line}\n\nEstimated charge: {pct}% (2000 mAh cell profile)\nCell voltage: {:.3} V ({v} mV)\nHealthy range: 3.40 V (empty) to 4.16 V+ (full)",
                        v as f32 / 1000.0
                    ),
                    _ => "Move your mouse once to read its battery level and voltage.".to_string(),
                };
                if poll_resp
                    .on_hover_text("Click to change or test polling rate")
                    .clicked()
                {
                    self.record_hdr_tap(0x22);
                    jump_to_perf = true;
                }
                if dpi_resp
                    .on_hover_text("Click to edit DPI stages")
                    .clicked()
                {
                    self.record_hdr_tap(0x33);
                    jump_to_perf = true;
                }
                if bat_resp.on_hover_text(bat_hover).clicked() {
                    self.record_hdr_tap(0x44);
                }

                // Subtle divider between Tier 1 and Tier 2
                let mid_y = tier1_full.bottom();
                ui.painter().line_segment(
                    [pos2(panel_left, mid_y), pos2(panel_right, mid_y)],
                    Stroke::new(1.0_f32, Color32::from_rgb(24, 24, 30)),
                );

                // ---------- TIER 2 (40 px): Clean Centered Tab Strip ----------
                let tier2_h = 40.0_f32;
                let tier2_full =
                    ui.allocate_exact_size(vec2(outer_w, tier2_h), Sense::hover()).0;

                let nav_items: [(Tab, &str, f32); 4] = [
                    (Tab::Performance, "Performance", 134.0),
                    (Tab::Light, "Light", 94.0),
                    (Tab::Buttons, "Buttons", 108.0),
                    (Tab::System, "System", if issues > 0 { 120.0 } else { 104.0 }),
                ];
                let nav_gap = 8.0_f32;
                let total_nav_w: f32 =
                    nav_items.iter().map(|(_, _, w)| *w).sum::<f32>() + nav_gap * 3.0;
                let mut cursor_x = tier2_full.center().x - total_nav_w * 0.5;

                for (tab, label, w) in nav_items {
                    let tab_rect = Rect::from_min_size(
                        pos2(cursor_x, tier2_full.top()),
                        vec2(w, tier2_h),
                    );
                    let resp = ui.interact(
                        tab_rect,
                        ui.id().with(("tier2_tab", label)),
                        Sense::click(),
                    );
                    let selected = self.tab == tab;
                    let tp = ui.painter();

                    if resp.hovered() && !selected {
                        tp.rect_filled(
                            tab_rect.shrink2(vec2(2.0, 4.0)),
                            CornerRadius::same(8),
                            Color32::from_rgb(20, 20, 25),
                        );
                    }

                    let fg = if selected {
                        INK_PURE
                    } else if resp.hovered() {
                        INK_HIGH
                    } else {
                        Color32::from_rgb(146, 146, 159)
                    };

                    let tab_font = if selected {
                        font_semi(13.0)
                    } else {
                        font_med(13.0)
                    };
                    let label_galley = tp.layout_no_wrap(label.into(), tab_font, fg);
                    let icon_w = 14.0_f32;
                    let icon_gap = 7.0_f32;
                    let extra_badge_w = if tab == Tab::System && issues > 0 {
                        24.0
                    } else {
                        0.0
                    };
                    let cluster_w = icon_w + icon_gap + label_galley.size().x + extra_badge_w;
                    let start_x = tab_rect.center().x - cluster_w * 0.5;
                    let tcy = tab_rect.center().y;

                    let icon_c = pos2(start_x + icon_w * 0.5, tcy);
                    match tab {
                        Tab::Performance => draw_icon_speed(tp, icon_c, fg),
                        Tab::Light => draw_icon_light(tp, icon_c, fg),
                        Tab::Buttons => draw_icon_mouse(tp, icon_c, fg),
                        Tab::System => draw_icon_shield(tp, icon_c, fg),
                    }

                    let lbl_x = start_x + icon_w + icon_gap;
                    let lbl_end_x = lbl_x + label_galley.size().x;
                    tp.galley(
                        pos2(lbl_x, tcy - label_galley.size().y * 0.5),
                        label_galley,
                        fg,
                    );

                    if tab == Tab::System && issues > 0 {
                        let bc = pos2(lbl_end_x + 15.0, tcy);
                        let br = Rect::from_center_size(bc, vec2(17.0, 15.0));
                        tp.rect_filled(br, CornerRadius::same(7), BG_HOVER);
                        tp.text(
                            bc,
                            egui::Align2::CENTER_CENTER,
                            issues.to_string(),
                            font_semi(9.8),
                            INK_PURE,
                        );
                    }

                    if selected {
                        let bar = Rect::from_min_max(
                            pos2(tab_rect.left() + 10.0, tab_rect.bottom() - 2.5),
                            pos2(tab_rect.right() - 10.0, tab_rect.bottom()),
                        );
                        tp.rect_filled(bar, CornerRadius::same(2), INK_PURE);
                    }

                    if resp.clicked() && self.tab != tab {
                        self.switch_tab(tab);
                    }
                    cursor_x += w + nav_gap;
                }

                // Bottom edge-to-edge hairline
                let bot_y = tier2_full.bottom();
                ui.painter().line_segment(
                    [pos2(panel_left, bot_y), pos2(panel_right, bot_y)],
                    Stroke::new(1.0_f32, BORDER_HAIR),
                );

                if jump_to_perf && self.tab != Tab::Performance {
                    self.switch_tab(Tab::Performance);
                }
            });

        telemetry_rects
    }

    // =========================================================================
    // Studio Footer (Authoritative FW + Refresh · Hide to Tray · Quit App)
    // =========================================================================
    fn ui_bottom_bar(&mut self, ctx: &egui::Context) {
        let frame = Frame::NONE.fill(BG_RAIL).inner_margin(Margin::ZERO);

        egui::TopBottomPanel::bottom("studio_bottom_bar")
            .resizable(false)
            .frame(frame)
            .show(ctx, |ui| {
                let outer_w = ui.available_width();
                let side_gutter = 24.0_f32;
                let (content_w, center_pad) =
                    centered_studio_width((outer_w - side_gutter * 2.0).max(320.0));
                let full_rect =
                    ui.allocate_exact_size(vec2(outer_w, 42.0), Sense::hover()).0;
                ui.painter().line_segment(
                    [
                        pos2(ui.max_rect().left(), full_rect.top()),
                        pos2(ui.max_rect().right(), full_rect.top()),
                    ],
                    Stroke::new(1.0_f32, BORDER_HAIR),
                );

                let inner_rect = Rect::from_min_size(
                    pos2(ui.max_rect().left() + side_gutter + center_pad, full_rect.top()),
                    vec2(content_w, 42.0),
                );

                ui.allocate_new_ui(egui::UiBuilder::new().max_rect(inner_rect), |ui| {
                    ui.horizontal_centered(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        if footer_action_button(
                            ui,
                            "Refresh",
                            false,
                            vec2(88.0, 26.0),
                            draw_icon_refresh,
                        )
                        .on_hover_text("Re-read mouse, headset, and RobX status")
                        .clicked()
                        {
                            self.clear_reverts();
                            self.led_synced_once = false;
                            self.send(UiCommand::RefreshAll);
                            self.send_hs(HeadsetCommand::Refresh);
                        }
                        let hk_resp = footer_action_button(
                            ui,
                            "Hotkeys",
                            false,
                            vec2(92.0, 26.0),
                            draw_icon_keyboard,
                        );
                        let hk_tip = if self.hs_draft.global_hotkeys_enabled {
                            "View & toggle global keyboard shortcuts (Active)"
                        } else {
                            "View & toggle global keyboard shortcuts (Paused)"
                        };
                        if hk_resp.on_hover_text(hk_tip).clicked() {
                            self.about_open = false;
                            self.overlay_open = false;
                            self.hotkeys_open = !self.hotkeys_open;
                            self.hotkeys_opened_at = Some(Instant::now());
                        }
                        let ov_resp = footer_action_button(
                            ui,
                            "Overlay",
                            false,
                            vec2(88.0, 26.0),
                            draw_icon_overlay,
                        );
                        let ov_tip = if self.hs_draft.overlay.enabled {
                            format!("System Overlay: {} ({}%)", self.hs_draft.overlay.style.title(), self.hs_draft.overlay.opacity_pct)
                        } else {
                            "Configure external always-on-top System Overlay (Paused)".to_string()
                        };
                        if ov_resp.on_hover_text(ov_tip).clicked() {
                            self.about_open = false;
                            self.hotkeys_open = false;
                            self.overlay_open = !self.overlay_open;
                            self.overlay_opened_at = Some(Instant::now());
                        }
                        let about_resp = footer_action_button(
                            ui,
                            "About",
                            false,
                            vec2(78.0, 26.0),
                            draw_icon_info,
                        );
                        if matches!(self.update_state, UpdateState::Available { .. }) {
                            ui.painter().circle_filled(
                                pos2(about_resp.rect.right() - 5.0, about_resp.rect.top() + 5.0),
                                2.8,
                                Color32::from_rgb(252, 211, 77),
                            );
                        }
                        let about_tip = match &self.update_state {
                            UpdateState::Available { latest, .. } => {
                                format!("FirmX {APP_VERSION} · Update available ({latest})")
                            }
                            _ => format!("About FirmX {APP_VERSION} & check for updates"),
                        };
                        if about_resp.on_hover_text(about_tip).clicked() {
                            self.hotkeys_open = false;
                            self.overlay_open = false;
                            self.about_open = !self.about_open;
                            self.about_opened_at = Some(Instant::now());
                        }

                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;
                            if footer_action_button(
                                ui,
                                "Quit App",
                                true,
                                vec2(98.0, 28.0),
                                draw_icon_power,
                            )
                            .on_hover_text("Exit FirmX completely and remove taskbar icon")
                            .clicked()
                            {
                                self.quitting.store(true, Ordering::SeqCst);
                                crate::overlay::shutdown_overlay();
                                self.send(UiCommand::Shutdown);
                                self.send_hs(HeadsetCommand::Shutdown);
                                if let Some(t) = &self.tray {
                                    t.destroy();
                                }
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                            if footer_action_button(
                                ui,
                                "Hide to Tray",
                                false,
                                vec2(116.0, 28.0),
                                draw_icon_tray_hide,
                            )
                            .on_hover_text(
                                "Minimize to taskbar tray (keeps battery monitor running)",
                            )
                            .clicked()
                            {
                                self.commit_other_reverts(None);
                                if self.poll_test_active {
                                    self.poll_test_active = false;
                                    set_polling_meter_active(false);
                                }
                                hide_own_window();
                                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                            }
                        });
                    });
                });
            });
    }

    // =========================================================================
    // Animated Hardware Plug / Unplug / Charging Transition Banner
    // =========================================================================
    fn ui_state_transition(&mut self, ctx: &egui::Context) {
        if let Some(tr) = &self.state_transition {
            if tr.started.elapsed() >= tr.duration {
                self.state_transition = None;
            }
        }
        let Some(tr) = &self.state_transition else {
            return;
        };
        let elapsed = tr.started.elapsed().as_secs_f32();
        let total = tr.duration.as_secs_f32();
        let fade_in = ease_out_cubic((elapsed / 0.24).clamp(0.0, 1.0));
        let fade_out = ((total - elapsed) / 0.35).clamp(0.0, 1.0);
        let alpha = (fade_in * fade_out).clamp(0.0, 1.0);
        let slide_y = -14.0 * (1.0 - fade_in);

        let (title, subtitle): (String, &'static str) = match tr.kind {
            TransitionKind::ChargingStarted => (
                "Wired · Charging".to_string(),
                "Live voltage & mouse settings synced",
            ),
            TransitionKind::UnpluggedToWireless(ConnectionKind::Dongle4K) => (
                "Switched to 4K Wireless".to_string(),
                "Cable unplugged, 4K receiver active",
            ),
            TransitionKind::UnpluggedToWireless(ConnectionKind::Dongle1K) => (
                "Switched to 1K Wireless".to_string(),
                "Cable unplugged, 1K receiver active",
            ),
            TransitionKind::UnpluggedToWireless(_) => (
                "Connected".to_string(),
                "Device ready",
            ),
            TransitionKind::Disconnected => (
                "Device unplugged".to_string(),
                "Plug in your Wired cable or wireless receiver",
            ),
            TransitionKind::WokeUp => (
                "Mouse awake".to_string(),
                "Settings & battery telemetry live",
            ),
            TransitionKind::LowBattery(pct) => (
                match pct {
                    Some(p) => format!("Low battery · {p}%"),
                    None => "Low battery".to_string(),
                },
                "Plug in USB-C cable to charge your mouse",
            ),
        };

        egui::Area::new(egui::Id::new("state_transition_banner"))
            .anchor(egui::Align2::CENTER_TOP, vec2(0.0, 114.0 + slide_y))
            .interactable(false)
            .show(ctx, |ui| {
                let bg = match tr.kind {
                    TransitionKind::LowBattery(_) => {
                        Color32::from_rgba_unmultiplied(24, 13, 15, (245.0 * alpha) as u8)
                    }
                    _ => Color32::from_rgba_unmultiplied(15, 15, 18, (242.0 * alpha) as u8),
                };
                let rim = match tr.kind {
                    TransitionKind::Disconnected | TransitionKind::LowBattery(_) => {
                        ALERT_RED.gamma_multiply(0.75 * alpha)
                    }
                    TransitionKind::ChargingStarted => INK_PURE.gamma_multiply(0.45 * alpha),
                    _ => BORDER_STRONG.gamma_multiply(alpha),
                };
                Frame::NONE
                    .fill(bg)
                    .stroke(Stroke::new(1.0_f32, rim))
                    .corner_radius(CornerRadius::same(14))
                    .inner_margin(Margin::symmetric(18, 10))
                    .show(ui, |ui| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 12.0;
                            let (icon_r, _) =
                                ui.allocate_exact_size(vec2(24.0, 24.0), Sense::hover());
                            let c = icon_r.center();
                            let p = ui.painter();
                            let wave = (elapsed * 1.15) % 1.0;

                            match tr.kind {
                                TransitionKind::ChargingStarted => {
                                    let r1 = 5.0 + ease_out_cubic(wave) * 9.0;
                                    let a1 = ((1.0 - wave) * 160.0 * alpha) as u8;
                                    p.circle_stroke(
                                        c,
                                        r1,
                                        Stroke::new(1.3_f32, Color32::from_white_alpha(a1)),
                                    );
                                    p.circle_filled(
                                        c,
                                        10.0,
                                        Color32::from_white_alpha((22.0 * alpha) as u8),
                                    );
                                    draw_icon_bolt(
                                        p,
                                        c,
                                        INK_PURE.gamma_multiply(alpha),
                                    );
                                }
                                TransitionKind::UnpluggedToWireless(_) => {
                                    // Radiating monochrome wireless arcs
                                    p.circle_filled(c, 2.4, INK_PURE.gamma_multiply(alpha));
                                    for ring in 0..2 {
                                        let ph = (wave + ring as f32 * 0.45) % 1.0;
                                        let rad = 4.0 + ease_out_cubic(ph) * 8.5;
                                        let ra = ((1.0 - ph) * 185.0 * alpha) as u8;
                                        p.circle_stroke(
                                            c,
                                            rad,
                                            Stroke::new(1.3_f32, Color32::from_white_alpha(ra)),
                                        );
                                    }
                                }
                                TransitionKind::Disconnected => {
                                    let r1 = 11.0 - ease_out_cubic(wave) * 6.0;
                                    p.circle_stroke(
                                        c,
                                        r1,
                                        Stroke::new(1.3_f32, ALERT_RED.gamma_multiply((1.0 - wave) * alpha)),
                                    );
                                    p.circle_filled(c, 3.6, ALERT_RED.gamma_multiply(alpha));
                                }
                                TransitionKind::WokeUp => {
                                    let r1 = 4.0 + ease_out_cubic(wave) * 8.0;
                                    p.circle_stroke(
                                        c,
                                        r1,
                                        Stroke::new(1.2_f32, Color32::from_white_alpha(((1.0 - wave) * 150.0 * alpha) as u8)),
                                    );
                                    p.circle_filled(c, 3.5, INK_PURE.gamma_multiply(alpha));
                                }
                                TransitionKind::LowBattery(_) => {
                                    let r1 = 5.0 + ease_out_cubic(wave) * 8.5;
                                    p.circle_stroke(
                                        c,
                                        r1,
                                        Stroke::new(1.3_f32, ALERT_RED.gamma_multiply((1.0 - wave) * 0.85 * alpha)),
                                    );
                                    // Crisp low-battery cell vector icon
                                    let bat = Rect::from_center_size(pos2(c.x - 1.0, c.y), vec2(12.0, 7.6));
                                    p.rect_stroke(
                                        bat,
                                        CornerRadius::same(2),
                                        Stroke::new(1.3_f32, ALERT_RED.gamma_multiply(alpha)),
                                        StrokeKind::Inside,
                                    );
                                    let nub = Rect::from_min_size(pos2(bat.right(), c.y - 2.0), vec2(2.0, 4.0));
                                    p.rect_filled(nub, CornerRadius::same(1), ALERT_RED.gamma_multiply(alpha));
                                    let bar = Rect::from_min_max(
                                        pos2(bat.left() + 2.0, bat.top() + 2.0),
                                        pos2(bat.left() + 4.4, bat.bottom() - 2.0),
                                    );
                                    p.rect_filled(bar, CornerRadius::same(1), ALERT_RED.gamma_multiply(alpha));
                                }
                            }

                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 1.0;
                                ui.label(txt_semi(title, 12.6, INK_PURE.gamma_multiply(alpha)));
                                ui.label(txt_reg(subtitle, 10.8, INK_MID.gamma_multiply(alpha)));
                            });
                        });
                    });
            });
    }

    // =========================================================================
    // Floating Minimal Toast (smooth slide-in & fade-out)
    // =========================================================================
    fn ui_floating_toast(&mut self, ctx: &egui::Context) {
        if let Some(t) = &self.toast {
            if Instant::now() > t.until {
                self.toast = None;
            }
        }
        let Some(t) = &self.toast else {
            return;
        };
        let elapsed = t.created.elapsed().as_secs_f32();
        let rem = t.until.saturating_duration_since(Instant::now()).as_secs_f32();
        let fade_in = ease_out_cubic((elapsed / 0.18).clamp(0.0, 1.0));
        let fade_out = (rem / 0.25).clamp(0.0, 1.0);
        let alpha = (fade_in * fade_out).clamp(0.0, 1.0);
        let dy = 10.0 * (1.0 - fade_in);

        egui::Area::new(egui::Id::new("floating_toast"))
            .anchor(egui::Align2::RIGHT_BOTTOM, vec2(-24.0, -56.0 + dy))
            .interactable(false)
            .show(ctx, |ui| {
                let fill = if t.is_error {
                    Color32::from_rgba_unmultiplied(28, 14, 15, (240.0 * alpha) as u8)
                } else {
                    Color32::from_rgba_unmultiplied(15, 15, 18, (240.0 * alpha) as u8)
                };
                Frame::NONE
                    .fill(fill)
                    .stroke(Stroke::new(
                        1.0_f32,
                        if t.is_error {
                            ALERT_RED.gamma_multiply(0.6 * alpha)
                        } else {
                            BORDER_SUB.gamma_multiply(alpha)
                        },
                    ))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::symmetric(14, 9))
                    .show(ui, |ui| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            let (r, _) = ui.allocate_exact_size(vec2(6.0, 6.0), Sense::hover());
                            ui.painter().circle_filled(
                                r.center(),
                                3.0,
                                if t.is_error {
                                    ALERT_RED.gamma_multiply(alpha)
                                } else {
                                    INK_PURE.gamma_multiply(alpha)
                                },
                            );
                            ui.label(txt_med(&t.text, 12.0, INK_HIGH.gamma_multiply(alpha)));
                        });
                    });
            });
    }

    // =========================================================================
    // Page 1: Light Studio (Option B: 50/50 Side-by-Side, Mouse Left / Receiver Right)
    // =========================================================================
    fn ui_light(&mut self, ui: &mut Ui) {
        let _ = self.ui_light_measured(ui);
    }

    fn ui_light_measured(&mut self, ui: &mut Ui) -> (Rect, Rect) {
        let connected = self.snap.receiver_connected;
        let has_receiver_led = self.snap.has_4k_dongle_present;
        let online = connected && self.snap.mouse_online;

        if !connected {
            status_notice(
                ui,
                "Connect your USB receiver or cable to adjust lighting.",
                true,
            );
            ui.add_space(14.0);
        }

        let mut left_rect = Rect::NOTHING;
        let mut right_rect = Rect::NOTHING;
        let gap = 16.0_f32;
        let avail = ui.available_width();

        if avail >= 680.0 {
            let min_h = self.cached_row_h("light_row");
            let mut nat_l = 0.0_f32;
            let mut nat_r = 0.0_f32;
            let col_w = ((avail - gap) * 0.5).floor();
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;

                // Left column (FIRST): Mouse Body LED
                ui.allocate_ui_with_layout(
                    vec2(col_w, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_min_width(col_w);
                        ui.set_max_width(col_w);
                        (left_rect, nat_l) =
                            self.ui_light_mouse_column(ui, connected, online, min_h);
                    },
                );

                ui.add_space(gap);

                // Right column (SECOND): 4K Receiver Light
                ui.allocate_ui_with_layout(
                    vec2(col_w, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_min_width(col_w);
                        ui.set_max_width(col_w);
                        (right_rect, nat_r) = self.ui_light_receiver_column(
                            ui,
                            connected,
                            has_receiver_led,
                            min_h,
                        );
                    },
                );
            });
            self.sync_row_height(ui.ctx(), "light_row", nat_l, nat_r);
        } else {
            (left_rect, _) = self.ui_light_mouse_column(ui, connected, online, 0.0);
            ui.add_space(14.0);
            (right_rect, _) =
                self.ui_light_receiver_column(ui, connected, has_receiver_led, 0.0);
        }

        (left_rect, right_rect)
    }

    fn ui_light_mouse_column(
        &mut self,
        ui: &mut Ui,
        connected: bool,
        online: bool,
        min_inner_h: f32,
    ) -> (Rect, f32) {
        panel_card_equal(ui, min_inner_h, |ui| {
            // Header row: MOUSE | Apply/Cancel or status badge
            ui.horizontal(|ui| {
                ui.set_min_height(26.0);
                ui.label(txt_med("MOUSE", 10.5, INK_DIM));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if let Some(action) = apply_cancel_bar(ui, self.mouse_led_revert.is_some()) {
                        match action {
                            ConfirmAction::Apply => {
                                self.mouse_led_revert = None;
                                self.show_toast("Mouse light applied.", false);
                            }
                            ConfirmAction::Cancel => {
                                if let Some(rev) = self.mouse_led_revert.take() {
                                    self.draft.dpi_led_mode = rev.mode;
                                    self.draft.dpi_led_brightness = rev.brightness;
                                    self.draft.dpi_led_speed = rev.speed;
                                    self.draft.dpi_stages = rev.stages;
                                    self.dpi_color_picker_pending = false;
                                    self.push_mouse_led_now();
                                    self.push_dpi_now();
                                    self.show_toast("Mouse light reverted.", false);
                                }
                            }
                        }
                    } else if self.snap.charging {
                        Frame::NONE
                            .fill(Color32::from_rgb(35, 17, 19))
                            .stroke(Stroke::new(1.0_f32, Color32::from_rgb(92, 36, 40)))
                            .corner_radius(CornerRadius::same(7))
                            .inner_margin(Margin::symmetric(7, 2))
                            .show(ui, |ui| {
                                ui.label(txt_med(
                                    "Charging · LED Red",
                                    9.6,
                                    Color32::from_rgb(252, 165, 165),
                                ));
                            });
                    } else if connected && !online {
                        ui.label(txt_reg("Idle", 10.8, INK_DIM));
                    }
                });
            });
            ui.add_space(8.0);

            // Obsidian AJ139 Pro 4K Blueprint Hero Stage (compact so whole Light tab fits 1080x760)
            let active_idx = self.draft.dpi_active.min(5) as usize;
            let active_rgb = self.draft.dpi_stages[active_idx].color;
            let active_col = Color32::from_rgb(active_rgb[0], active_rgb[1], active_rgb[2]);
            let mut bright_pct =
                ((self.draft.dpi_led_brightness as f32 / 255.0) * 100.0).round() as u8;
            let (m_led_col, m_led_glow, m_headline, m_subtitle, m_note) = if self.snap.charging {
                (
                    ALERT_RED,
                    1.0_f32,
                    "Solid Red  ·  Charging".to_string(),
                    "Mouse stays solid red while charging (Wired)".to_string(),
                    "Unplug to change mouse lighting.",
                )
            } else if !online {
                (
                    active_col,
                    0.0_f32,
                    "Mouse asleep".to_string(),
                    format!(
                        "DPI Level 0{}  ·  {} DPI",
                        active_idx + 1,
                        fmt_thousands(self.draft.dpi_stages[active_idx].x)
                    ),
                    "Move mouse once to edit its LED.",
                )
            } else {
                let live_glow = self.mouse_led_live_level(self.anim_clock.elapsed().as_secs_f32());
                let cname = friendly_color_name(active_rgb);
                let (glow, hl, sub) = match self.draft.dpi_led_mode {
                    DpiLedMode::Off => (
                        0.0_f32,
                        "Off".to_string(),
                        format!(
                            "DPI Level 0{}  ·  {} DPI",
                            active_idx + 1,
                            fmt_thousands(self.draft.dpi_stages[active_idx].x)
                        ),
                    ),
                    DpiLedMode::Fixed => (
                        live_glow,
                        format!("Solid · {cname} · {bright_pct}%"),
                        format!(
                            "DPI Level 0{}  ·  {} DPI",
                            active_idx + 1,
                            fmt_thousands(self.draft.dpi_stages[active_idx].x)
                        ),
                    ),
                    DpiLedMode::Flicker => {
                        ui.ctx().request_repaint_after(Duration::from_millis(16));
                        (
                            live_glow,
                            format!("Blink · {cname} · {bright_pct}%"),
                            format!(
                                "DPI Level 0{}  ·  {} DPI  ·  Speed {}",
                                active_idx + 1,
                                fmt_thousands(self.draft.dpi_stages[active_idx].x),
                                self.draft.dpi_led_speed
                            ),
                        )
                    }
                };
                (active_col, glow, hl, sub, "")
            };

            Frame::NONE
                .fill(BG_STAGE)
                .stroke(Stroke::new(1.0_f32, BORDER_HAIR))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::symmetric(14, 9))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.allocate_ui_with_layout(
                        vec2(ui.available_width(), 82.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                        let (stage, _) = ui.allocate_exact_size(vec2(54.0, 76.0), Sense::hover());
                        logo::draw_aj139_blueprint(
                            ui.painter(),
                            stage,
                            Some(m_led_col),
                            m_led_glow,
                            online,
                        );
                        let text_x = stage.right() + 16.0;
                        let cy = stage.center().y;
                        let hp = ui.painter();
                        let show_mouse_dot = online
                            && !self.snap.charging
                            && self.draft.dpi_led_mode != DpiLedMode::Off;
                        let hl_x = if show_mouse_dot {
                            let dot_y = if m_note.is_empty() { cy - 11.0 } else { cy - 22.0 };
                            let dc = pos2(text_x + 5.0, dot_y);
                            let dot_col = m_led_col.gamma_multiply(m_led_glow.clamp(0.18, 1.0));
                            hp.circle_filled(dc, 4.6, dot_col);
                            hp.circle_stroke(
                                dc,
                                4.6,
                                Stroke::new(0.9_f32, Color32::from_white_alpha(64)),
                            );
                            text_x + 15.0
                        } else {
                            text_x
                        };
                        if m_note.is_empty() {
                            hp.text(
                                pos2(hl_x, cy - 11.0),
                                egui::Align2::LEFT_CENTER,
                                m_headline,
                                font_semi(16.0),
                                INK_PURE,
                            );
                            hp.text(
                                pos2(text_x, cy + 12.0),
                                egui::Align2::LEFT_CENTER,
                                m_subtitle,
                                font_reg(11.8),
                                INK_MID,
                            );
                        } else {
                            hp.text(
                                pos2(hl_x, cy - 22.0),
                                egui::Align2::LEFT_CENTER,
                                m_headline,
                                font_semi(16.0),
                                INK_PURE,
                            );
                            hp.text(
                                pos2(text_x, cy + 1.0),
                                egui::Align2::LEFT_CENTER,
                                m_subtitle,
                                font_reg(11.8),
                                INK_MID,
                            );
                            hp.text(
                                pos2(text_x, cy + 20.0),
                                egui::Align2::LEFT_CENTER,
                                m_note,
                                font_reg(10.8),
                                INK_DIM,
                            );
                        }
                        let rem_w = ui.available_width();
                        if rem_w > 0.0 {
                            ui.allocate_exact_size(vec2(rem_w, 1.0), Sense::hover());
                        }
                    });
                });

            ui.add_space(9.0);

            ui.add_enabled_ui(online && !self.snap.charging, |ui| {
                let lmodes = [
                    (DpiLedMode::Off, "Off"),
                    (DpiLedMode::Fixed, "Solid"),
                    (DpiLedMode::Flicker, "Blink"),
                ];
                if let Some(m) = segmented_bar(ui, self.draft.dpi_led_mode, &lmodes, 30.0) {
                    self.capture_mouse_led_revert();
                    self.draft.dpi_led_mode = m;
                    self.push_mouse_led_now();
                }
                ui.add_space(9.0);

                ui.add_enabled_ui(self.draft.dpi_led_mode != DpiLedMode::Off, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(txt_med("Brightness", 12.0, INK_HIGH));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let bresp = editable_pct_box(ui, "mouse_bright_pct", &mut bright_pct, 0, 100);
                            if bresp.changed() {
                                self.capture_mouse_led_revert();
                                self.draft.dpi_led_brightness =
                                    ((bright_pct as f32 / 100.0) * 255.0).round() as u8;
                            }
                            if bresp.lost_focus() || bresp.drag_stopped() {
                                self.push_mouse_led_now();
                            }
                        });
                    });
                    ui.add_space(4.0);
                    let resp = mono_slider_u8(ui, &mut bright_pct, 0, 100);
                    if resp.changed() {
                        self.capture_mouse_led_revert();
                        self.draft.dpi_led_brightness =
                            ((bright_pct as f32 / 100.0) * 255.0).round() as u8;
                    }
                    if slider_released(&resp) {
                        self.push_mouse_led_now();
                    }
                    ui.add_space(5.0);
                    ui.scope(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.columns(4, |cols| {
                            for (col, (label, pct)) in cols.iter_mut().zip([
                                ("15%", 15u8),
                                ("35%", 35),
                                ("65%", 65),
                                ("100%", 100),
                            ]) {
                                let target_raw = ((pct as f32 / 100.0) * 255.0).round() as u8;
                                let active = bright_pct == pct
                                    || self.draft.dpi_led_brightness == target_raw;
                                if chip_button(col, label, active, vec2(col.available_width(), 22.0))
                                    .clicked()
                                {
                                    self.capture_mouse_led_revert();
                                    self.draft.dpi_led_brightness = target_raw;
                                    self.push_mouse_led_now();
                                }
                            }
                        });
                    });
                });

                if self.draft.dpi_led_mode == DpiLedMode::Flicker {
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.label(txt_med("Blink speed", 12.0, INK_HIGH));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if editable_num_chip_u8(
                                ui,
                                "mouse_blink_spd",
                                &mut self.draft.dpi_led_speed,
                                1,
                                5,
                                " / 5",
                                46.0,
                                20.0,
                                true,
                            ) {
                                self.capture_mouse_led_revert();
                                self.push_mouse_led_now();
                            }
                        });
                    });
                    ui.add_space(4.0);
                    let resp = mono_slider_u8(ui, &mut self.draft.dpi_led_speed, 1, 5);
                    if resp.changed() {
                        self.capture_mouse_led_revert();
                    }
                    if slider_released(&resp) {
                        self.push_mouse_led_now();
                    }
                }

                // Per-DPI indicator colors redesigned to match Performance DPI stage tiles
                ui.add_space(10.0);
                hairline(ui);
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(txt_med("INDICATOR COLOR PER DPI LEVEL", 10.2, INK_DIM));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(txt_reg("Click color to edit", 10.2, INK_DIM));
                    });
                });
                ui.add_space(6.0);

                let count = self.draft.dpi_count.clamp(1, 6) as usize;
                let active_idx = (self.draft.dpi_active as usize).min(count - 1);
                let (cols, rows, tile_h) = match count {
                    1 => (1usize, 1usize, 58.0_f32),
                    2 => (2, 1, 58.0),
                    3 => (3, 1, 58.0),
                    4 => (2, 2, 46.0),
                    _ => (3, 2, 46.0),
                };
                let gap_x = 8.0_f32;
                let gap_y = 6.0_f32;
                let tile_w = ((ui.available_width() - gap_x * (cols - 1) as f32) / cols as f32)
                    .floor()
                    .max(78.0);

                for row in 0..rows {
                    if row > 0 {
                        ui.add_space(gap_y);
                    }
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = gap_x;
                        for c in 0..cols {
                            let i = row * cols + c;
                            if i >= count {
                                continue;
                            }
                            let active = active_idx == i;
                            let dpi_val = self.draft.dpi_stages[i].x;
                            let st_rgb = self.draft.dpi_stages[i].color;
                            let (rect, resp) =
                                ui.allocate_exact_size(vec2(tile_w, tile_h), Sense::click());
                            let p = ui.painter();
                            let fill = if active {
                                BG_TRACK
                            } else if resp.hovered() {
                                Color32::from_rgb(17, 17, 22)
                            } else {
                                BG_STAGE
                            };
                            let stroke = if active {
                                Stroke::new(1.3_f32, INK_PURE)
                            } else if resp.hovered() {
                                Stroke::new(1.0_f32, BORDER_STRONG)
                            } else {
                                Stroke::new(1.0_f32, BORDER_HAIR)
                            };
                            p.rect_filled(rect, CornerRadius::same(9), fill);
                            p.rect_stroke(rect, CornerRadius::same(9), stroke, StrokeKind::Inside);

                            let is_tall = tile_h >= 54.0;
                            let top_y = rect.top() + if is_tall { 14.0 } else { 12.5 };
                            let tag = if active && cols <= 2 {
                                format!("0{} · ACTIVE", i + 1)
                            } else {
                                format!("0{}", i + 1)
                            };
                            p.text(
                                pos2(rect.left() + 10.0, top_y),
                                egui::Align2::LEFT_CENTER,
                                tag,
                                font_med(9.4),
                                if active { INK_HIGH } else { INK_DIM },
                            );

                            let val_y = rect.bottom() - if is_tall { 18.0 } else { 13.0 };
                            let v_font = font_semi(if is_tall { 16.5 } else { 13.4 });
                            let u_font = font_med(if is_tall { 9.8 } else { 9.2 });
                            let vg = p.layout_no_wrap(fmt_thousands(dpi_val), v_font, INK_PURE);
                            let vw = vg.size().x;
                            p.galley(
                                pos2(rect.left() + 10.0, val_y - vg.size().y * 0.5),
                                vg,
                                INK_PURE,
                            );
                            if cols <= 2 {
                                p.text(
                                    pos2(
                                        rect.left() + 13.0 + vw,
                                        val_y + if is_tall { 1.2 } else { 0.8 },
                                    ),
                                    egui::Align2::LEFT_CENTER,
                                    "DPI",
                                    u_font,
                                    INK_MID,
                                );
                            }
                            if cols <= 2 && tile_w >= 165.0 {
                                p.text(
                                    pos2(rect.right() - 10.0, val_y + 0.6),
                                    egui::Align2::RIGHT_CENTER,
                                    format!(
                                        "#{:02X}{:02X}{:02X}",
                                        st_rgb[0], st_rgb[1], st_rgb[2]
                                    ),
                                    font_med(9.6),
                                    INK_DIM,
                                );
                            }

                            // Interactive color swatch pinned to the exact top-right corner like Performance dots
                            let sw_rect = Rect::from_center_size(
                                pos2(rect.right() - 22.0, top_y),
                                vec2(26.0, 14.0),
                            );
                            let mut sw_ui = ui.new_child(egui::UiBuilder::new().max_rect(sw_rect));
                            let sw_resp = smart_color_button(
                                &mut sw_ui,
                                ("dpi_stage_col", i),
                                &format!("DPI Level 0{} Color", i + 1),
                                &mut self.draft.dpi_stages[i].color,
                            )
                            .on_hover_text("Indicator color for this DPI level");
                            if sw_resp.changed() {
                                self.capture_mouse_led_revert();
                                self.dpi_color_picker_pending = true;
                            } else if resp
                                .on_hover_text("Switch mouse to this DPI level")
                                .clicked()
                                && !sw_resp.clicked()
                            {
                                self.commit_other_reverts(Some(EditScope::MouseLed));
                                self.draft.dpi_active = i as u8;
                                self.send(UiCommand::SetActiveDpi(i as u8));
                            }
                        }
                    });
                }
            });
        })
    }

    fn ui_light_receiver_column(
        &mut self,
        ui: &mut Ui,
        connected: bool,
        has_receiver_led: bool,
        min_inner_h: f32,
    ) -> (Rect, f32) {
        let is_on = self.snap.dongle_led_on || self.snap.effect_running;
        // 4K receiver light is unavailable on Wired mode (even after full charge unlocks Mouse LED!)
        let rx_locked = self.snap.charging || self.snap.connection_kind == ConnectionKind::Wired;

        panel_card_equal(ui, min_inner_h, |ui| {
            // Header row: 4K RECEIVER | Apply/Cancel + power toggle
            ui.horizontal(|ui| {
                ui.set_min_height(26.0);
                ui.label(txt_med("4K RECEIVER", 10.5, INK_DIM));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if connected && has_receiver_led && !rx_locked {
                        let mut power = is_on;
                        if pill_toggle(ui, &mut power).changed() {
                            self.capture_dongle_revert();
                            self.set_dongle_desired_on(power);
                            self.dongle_picker_pending = false;
                            if !power {
                                self.send(UiCommand::SetDonglePower(false));
                            } else if self.led_effect == LedEffect::Solid {
                                self.push_dongle_light_now();
                            } else if self.led_effect == LedEffect::Battery {
                                self.push_dongle_battery_now();
                            } else {
                                self.send(UiCommand::StartEffect(self.current_effect_spec()));
                            }
                        }
                        if self.dongle_revert.is_some() {
                            ui.add_space(10.0);
                        }
                    }
                    if let Some(action) = apply_cancel_bar(ui, self.dongle_revert.is_some()) {
                        match action {
                            ConfirmAction::Apply => {
                                self.dongle_revert = None;
                                self.show_toast("Receiver light applied.", false);
                            }
                            ConfirmAction::Cancel => {
                                if let Some(rev) = self.dongle_revert.take() {
                                    self.led_effect = rev.effect;
                                    self.led_hue_rgb = rev.hue_rgb;
                                    self.led_brightness_pct = rev.brightness_pct;
                                    self.dongle_bat_colors = rev.battery_colors;
                                    self.dongle_bat_bright_pct = rev.battery_brightness_pct;
                                    self.dongle_picker_pending = false;
                                    self.dongle_bat_picker_pending = false;
                                    self.send(UiCommand::RestoreDongleLed {
                                        on: rev.was_on,
                                        rgb: rev.rgb,
                                        battery_mode: rev.battery_mode,
                                        follow_dpi: rev.follow_dpi,
                                        battery_colors: rev.battery_colors,
                                        battery_brightness_pct: rev.battery_brightness_pct,
                                    });
                                }
                            }
                        }
                    }
                });
            });
            ui.add_space(8.0);

            // Unavailable card when using 1K nano receiver or wired without 4K dongle
            if connected && !has_receiver_led {
                Frame::NONE
                    .fill(BG_STAGE)
                    .stroke(Stroke::new(1.0_f32, BORDER_HAIR))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::symmetric(16, 12))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.allocate_ui_with_layout(
                            vec2(ui.available_width(), 104.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                            let (stage, _) =
                                ui.allocate_exact_size(vec2(92.0, 62.0), Sense::hover());
                            draw_receiver_puck(ui.painter(), stage, INK_DIM, false, 0.0);
                            ui.add_space(14.0);
                            let text_w = ui.available_width().max(120.0);
                            ui.allocate_ui_with_layout(
                                vec2(text_w, 104.0),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    ui.vertical(|ui| {
                                        ui.set_max_width(text_w);
                                        ui.add_space(16.0);
                                        ui.spacing_mut().item_spacing.y = 4.0;
                                        ui.label(txt_semi("Unavailable on 1K", 15.5, INK_MID));
                                        let reason = match self.snap.connection_kind {
                                            ConnectionKind::Dongle1K => {
                                                "The 1K nano USB receiver has no LED. Your mouse on the left still works normally."
                                            }
                                            ConnectionKind::Wired => {
                                                "Connected via Wired without the 4K receiver plugged in. Mouse controls on the left are active."
                                            }
                                            _ => "Plug in the 4K wireless receiver to control its light.",
                                        };
                                        ui.label(txt_reg(reason, 11.4, INK_DIM));
                                    });
                                },
                            );
                        });
                    });
                return;
            }

            let bat_pct_now = self.snap.battery_pct.unwrap_or(100);
            let active_bat_tier = battery_tier_index(bat_pct_now);
            let shown_bat_tier = self.preview_bat_tier.unwrap_or(active_bat_tier).min(2);
            let active_bat_rgb = self.dongle_bat_colors[shown_bat_tier];
            let (target_rgb, target_alpha) = if self.led_effect == LedEffect::Battery {
                (
                    [
                        active_bat_rgb[0] as f32,
                        active_bat_rgb[1] as f32,
                        active_bat_rgb[2] as f32,
                    ],
                    (self.dongle_bat_bright_pct as f32 / 100.0).clamp(0.08, 1.0),
                )
            } else if self.led_effect == LedEffect::Rainbow && !self.snap.effect_running {
                // Bugfix: do NOT animate Rainbow preview until the user clicks Start rainbow.
                if self.snap.dongle_led_on {
                    let (hue, pct) = split_perceptual_brightness(self.snap.dongle_led_rgb);
                    (
                        [hue[0] as f32, hue[1] as f32, hue[2] as f32],
                        (pct as f32 / 100.0).clamp(0.08, 1.0),
                    )
                } else {
                    (
                        [
                            self.led_hue_rgb[0] as f32,
                            self.led_hue_rgb[1] as f32,
                            self.led_hue_rgb[2] as f32,
                        ],
                        0.0_f32,
                    )
                }
            } else if !is_on && self.led_effect == LedEffect::Solid {
                (
                    [
                        self.led_hue_rgb[0] as f32,
                        self.led_hue_rgb[1] as f32,
                        self.led_hue_rgb[2] as f32,
                    ],
                    0.0_f32,
                )
            } else if self.led_effect == LedEffect::Solid {
                (
                    [
                        self.led_hue_rgb[0] as f32,
                        self.led_hue_rgb[1] as f32,
                        self.led_hue_rgb[2] as f32,
                    ],
                    (self.led_brightness_pct as f32 / 100.0).clamp(0.08, 1.0),
                )
            } else {
                ui.ctx().request_repaint_after(Duration::from_millis(20));
                let elapsed = self.preview_started.elapsed().as_secs_f32();
                let sampled = sample_effect_rgb(
                    self.led_effect,
                    self.led_hue_rgb,
                    self.led_brightness_pct,
                    elapsed,
                    self.led_pace.cycle_secs(),
                );
                if sampled == [0, 0, 0] {
                    (
                        [
                            self.led_hue_rgb[0] as f32,
                            self.led_hue_rgb[1] as f32,
                            self.led_hue_rgb[2] as f32,
                        ],
                        0.0_f32,
                    )
                } else {
                    let (hue, pct) = split_perceptual_brightness(sampled);
                    (
                        [hue[0] as f32, hue[1] as f32, hue[2] as f32],
                        (pct as f32 / 100.0).clamp(0.06, 1.0),
                    )
                }
            };

            // Smooth crossfade on the hardware puck preview whenever color/brightness/power changes
            let dt = self.last_frame_at.elapsed().as_secs_f32().clamp(0.004, 0.08);
            let k = (dt * 11.0).min(1.0);
            let mut lerping = false;
            for ch in 0..3 {
                let diff = target_rgb[ch] - self.display_glow_rgb[ch];
                if diff.abs() > 0.6 {
                    self.display_glow_rgb[ch] += diff * k;
                    lerping = true;
                } else {
                    self.display_glow_rgb[ch] = target_rgb[ch];
                }
            }
            let adiff = target_alpha - self.display_glow_alpha;
            if adiff.abs() > 0.006 {
                self.display_glow_alpha += adiff * k;
                lerping = true;
            } else {
                self.display_glow_alpha = target_alpha;
            }
            if lerping {
                ui.ctx().request_repaint();
            }

            let glow_col = if rx_locked {
                INK_DIM
            } else {
                Color32::from_rgb(
                    self.display_glow_rgb[0].round().clamp(0.0, 255.0) as u8,
                    self.display_glow_rgb[1].round().clamp(0.0, 255.0) as u8,
                    self.display_glow_rgb[2].round().clamp(0.0, 255.0) as u8,
                )
            };
            let glow_alpha = if rx_locked {
                0.0
            } else {
                self.display_glow_alpha.clamp(0.0, 1.0)
            };
            let puck_lit = glow_alpha > 0.015;

            ui.add_enabled_ui(connected && has_receiver_led && !rx_locked, |ui| {
                // Obsidian 4K Receiver Puck Hero Stage (matched 82 px height with mouse stage)
                Frame::NONE
                    .fill(BG_STAGE)
                    .stroke(Stroke::new(1.0_f32, BORDER_HAIR))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::symmetric(14, 9))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.allocate_ui_with_layout(
                            vec2(ui.available_width(), 82.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                            let (stage, _) =
                                ui.allocate_exact_size(vec2(82.0, 56.0), Sense::hover());
                            draw_receiver_puck(
                                ui.painter(),
                                stage,
                                glow_col,
                                puck_lit,
                                glow_alpha,
                            );
                            let headline = if self.snap.charging {
                                "Off  ·  Charging".to_string()
                            } else if rx_locked {
                                "Unavailable  ·  Wired".to_string()
                            } else if self.led_effect == LedEffect::Rainbow {
                                if !self.snap.effect_running {
                                    "Rainbow (Beta)  ·  Stopped".to_string()
                                } else if !self.snap.mouse_online {
                                    "Rainbow (Beta)  ·  Paused".to_string()
                                } else if self.snap.effect_paused_by_input {
                                    "Rainbow (Beta)  ·  In use".to_string()
                                } else {
                                    "Rainbow (Beta)  ·  Active".to_string()
                                }
                            } else if self.led_effect == LedEffect::Battery {
                                let tier_lbl = match shown_bat_tier {
                                    0 => "High",
                                    1 => "Mid",
                                    _ => "Low",
                                };
                                let cname = friendly_color_name(active_bat_rgb);
                                if self.preview_bat_tier.is_some() {
                                    format!(
                                        "Preview · {tier_lbl} · {cname} ({}%)",
                                        self.dongle_bat_bright_pct
                                    )
                                } else {
                                    format!(
                                        "Battery · {tier_lbl} · {cname} ({}%)",
                                        self.dongle_bat_bright_pct
                                    )
                                }
                            } else if is_on {
                                let cname = friendly_color_name(self.led_hue_rgb);
                                format!("Solid · {cname} · {}%", self.led_brightness_pct)
                            } else {
                                "Off".to_string()
                            };
                            let detail = if self.snap.charging {
                                "Receiver turns off while mouse charges"
                            } else if rx_locked {
                                "Receiver LED is paused in wired mode"
                            } else if self.led_effect == LedEffect::Rainbow {
                                if self.snap.effect_running {
                                    "Driven over USB (pauses while moving)"
                                } else {
                                    "Click Start rainbow below to run"
                                }
                            } else if self.led_effect == LedEffect::Battery {
                                if self.preview_bat_tier.is_some() {
                                    "Showing selected tier on receiver"
                                } else {
                                    "Updates only when battery tier changes"
                                }
                            } else if is_on {
                                "Single steady color"
                            } else {
                                "Light off"
                            };
                            let sub_note = if rx_locked {
                                "Unplug to resume receiver light".to_string()
                            } else if self.led_effect == LedEffect::Rainbow {
                                format!(
                                    "{} writes  ·  ~85 ms/step",
                                    self.snap.dongle_writes_session
                                )
                            } else if self.led_effect == LedEffect::Battery {
                                "Click High, Mid, or Low to preview".to_string()
                            } else if is_on {
                                "Remembers color when closed".to_string()
                            } else {
                                "Blinks red only on low battery".to_string()
                            };
                            let text_x = stage.right() + 14.0;
                            let cy = stage.center().y;
                            let hp = ui.painter();
                            let show_rx_dot = connected
                                && has_receiver_led
                                && !rx_locked
                                && (is_on || self.led_effect == LedEffect::Battery);
                            let hl_x = if show_rx_dot {
                                let dc = pos2(text_x + 5.0, cy - 22.0);
                                hp.circle_filled(dc, 4.6, glow_col);
                                hp.circle_stroke(
                                    dc,
                                    4.6,
                                    Stroke::new(0.9_f32, Color32::from_white_alpha(64)),
                                );
                                text_x + 15.0
                            } else {
                                text_x
                            };
                            hp.text(
                                pos2(hl_x, cy - 22.0),
                                egui::Align2::LEFT_CENTER,
                                headline,
                                font_semi(16.0),
                                INK_PURE,
                            );
                            hp.text(
                                pos2(text_x, cy + 1.0),
                                egui::Align2::LEFT_CENTER,
                                detail,
                                font_reg(11.8),
                                INK_MID,
                            );
                            hp.text(
                                pos2(text_x, cy + 20.0),
                                egui::Align2::LEFT_CENTER,
                                sub_note,
                                font_reg(10.8),
                                INK_DIM,
                            );
                            let rem_w = ui.available_width();
                            if rem_w > 0.0 {
                                ui.allocate_exact_size(vec2(rem_w, 1.0), Sense::hover());
                            }
                        });
                    });

                ui.add_space(9.0);

                // Solid / Battery / Rainbow (Beta) segmented selector (guaranteed 1-view at 1080x760)
                let modes = [
                    (LedEffect::Solid, "Solid"),
                    (LedEffect::Battery, "Battery"),
                    (LedEffect::Rainbow, "Rainbow (Beta)"),
                ];
                if let Some(chosen) = segmented_bar(ui, self.led_effect, &modes, 30.0) {
                    self.capture_dongle_revert();
                    self.preview_bat_tier = None;
                    self.led_effect = chosen;
                    self.preview_started = Instant::now();
                    if chosen == LedEffect::Solid {
                        self.set_dongle_desired_on(true);
                        self.push_dongle_light_now();
                    } else if chosen == LedEffect::Battery {
                        self.set_dongle_desired_on(true);
                        self.push_dongle_battery_now();
                    } else if self.snap.effect_running {
                        self.set_dongle_desired_on(true);
                        self.send(UiCommand::StartEffect(self.current_effect_spec()));
                    }
                }

                ui.add_space(8.0);

                let is_rainbow = self.led_effect == LedEffect::Rainbow;
                let is_battery = self.led_effect == LedEffect::Battery;

                // Middle panel: fixed compact height across Solid / Battery / Rainbow (zero scroll, zero jump)
                let mid_panel_h = 114.0_f32;
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), mid_panel_h),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_min_height(mid_panel_h);
                        if is_battery {
                            ui.horizontal(|ui| {
                                ui.label(txt_med("BATTERY PERCENTAGE COLORS", 10.2, INK_DIM));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if link_action(ui, "Reset defaults").clicked() {
                                        self.capture_dongle_revert();
                                        self.set_dongle_desired_on(true);
                                        self.preview_bat_tier = None;
                                        self.dongle_bat_colors = DEFAULT_BATTERY_TIER_COLORS;
                                        self.dongle_bat_bright_pct = 100;
                                        self.push_dongle_battery_now();
                                    }
                                    if self.preview_bat_tier.is_some() {
                                        ui.add_space(10.0);
                                        if link_action(ui, "Back to live").clicked() {
                                            self.preview_bat_tier = None;
                                            self.send(UiCommand::ResumeDongleBatteryMode);
                                        }
                                    }
                                });
                            });
                            ui.add_space(6.0);
                            let tiers = [
                                (0usize, "61% - 100%", "High"),
                                (1usize, "31% - 60%", "Mid"),
                                (2usize, "1% - 30%", "Low"),
                            ];
                            for (ti, range_lbl, name) in tiers {
                                let is_active_tier = active_bat_tier == ti;
                                let is_previewed = self.preview_bat_tier == Some(ti);
                                let highlighted = is_previewed || (self.preview_bat_tier.is_none() && is_active_tier);
                                let row_resp = Frame::NONE
                                    .fill(if highlighted { BG_TRACK } else { BG_STAGE })
                                    .stroke(Stroke::new(
                                        1.0_f32,
                                        if highlighted { BORDER_STRONG } else { BORDER_HAIR },
                                    ))
                                    .corner_radius(CornerRadius::same(7))
                                    .inner_margin(Margin::symmetric(10, 6))
                                    .show(ui, |ui| {
                                        let full_w = ui.available_width();
                                        ui.set_width(full_w);
                                        let left_w = (full_w - 94.0).max(150.0);
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 0.0;
                                            let (left_rect, _) = ui.allocate_exact_size(
                                                vec2(left_w, 22.0),
                                                Sense::hover(),
                                            );
                                            let lcy = left_rect.center().y;
                                            let lp = ui.painter();
                                            // Exact fixed X columns keep High/Mid/Low, dots, ranges, and Live/Preview razor-aligned
                                            lp.text(
                                                pos2(left_rect.left(), lcy),
                                                egui::Align2::LEFT_CENTER,
                                                name,
                                                font_med(11.4),
                                                if highlighted { INK_PURE } else { INK_HIGH },
                                            );
                                            lp.text(
                                                pos2(left_rect.left() + 34.0, lcy),
                                                egui::Align2::CENTER_CENTER,
                                                "·",
                                                font_med(12.0),
                                                INK_DIM,
                                            );
                                            lp.text(
                                                pos2(left_rect.left() + 44.0, lcy),
                                                egui::Align2::LEFT_CENTER,
                                                range_lbl,
                                                font_reg(10.6),
                                                INK_DIM,
                                            );
                                            let badge_rect = Rect::from_min_size(
                                                pos2(left_rect.left() + 120.0, lcy - 8.0),
                                                vec2(50.0, 16.0),
                                            );
                                            if is_previewed {
                                                lp.rect_filled(
                                                    badge_rect,
                                                    CornerRadius::same(5),
                                                    INK_PURE,
                                                );
                                                lp.text(
                                                    badge_rect.center(),
                                                    egui::Align2::CENTER_CENTER,
                                                    "Preview",
                                                    font_med(9.0),
                                                    INK_ON_LIGHT,
                                                );
                                            } else if is_active_tier
                                                && self.snap.battery_pct.is_some()
                                            {
                                                lp.rect_filled(
                                                    badge_rect,
                                                    CornerRadius::same(5),
                                                    BG_HOVER,
                                                );
                                                lp.text(
                                                    badge_rect.center(),
                                                    egui::Align2::CENTER_CENTER,
                                                    "Live",
                                                    font_med(9.0),
                                                    INK_PURE,
                                                );
                                            }

                                            let row_tip = if is_previewed {
                                                "Click to return to live battery color"
                                            } else if is_active_tier {
                                                if self.preview_bat_tier.is_some() {
                                                    "Click to return to live battery color"
                                                } else {
                                                    "Currently live on your 4K receiver"
                                                }
                                            } else {
                                                "Click to preview this color on your 4K receiver"
                                            };
                                            let full_click = ui
                                                .interact(
                                                    left_rect,
                                                    ui.id().with(("bat_tier_row", ti)),
                                                    Sense::click(),
                                                )
                                                .on_hover_text(row_tip);
                                            if (!is_active_tier || self.preview_bat_tier.is_some())
                                                && full_click.hovered()
                                            {
                                                ui.ctx().set_cursor_icon(
                                                    egui::CursorIcon::PointingHand,
                                                );
                                            }
                                            if full_click.clicked() {
                                                if is_previewed
                                                    || (is_active_tier
                                                        && self.preview_bat_tier.is_some())
                                                {
                                                    self.preview_bat_tier = None;
                                                    self.send(UiCommand::ResumeDongleBatteryMode);
                                                } else if !is_active_tier {
                                                    self.preview_bat_tier = Some(ti);
                                                    let rgb = apply_perceptual_brightness(
                                                        self.dongle_bat_colors[ti],
                                                        self.dongle_bat_bright_pct,
                                                    );
                                                    self.send(UiCommand::PreviewDongleColor { rgb });
                                                }
                                            }
                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    ui.spacing_mut().item_spacing.x = 7.0;
                                                    if smart_color_button(
                                                        ui,
                                                        ("bat_tier_col", ti),
                                                        &format!("Battery {name} ({range_lbl})"),
                                                        &mut self.dongle_bat_colors[ti],
                                                    )
                                                    .changed()
                                                    {
                                                        self.capture_dongle_revert();
                                                        self.set_dongle_desired_on(true);
                                                        self.dongle_bat_picker_pending = true;
                                                    }
                                                    let c = self.dongle_bat_colors[ti];
                                                    ui.label(txt_med(
                                                        format!(
                                                            "#{:02X}{:02X}{:02X}",
                                                            c[0], c[1], c[2]
                                                        ),
                                                        9.6,
                                                        INK_DIM,
                                                    ));
                                                },
                                            );
                                        });
                                    })
                                    .response;
                                if !highlighted && ui.rect_contains_pointer(row_resp.rect) {
                                    ui.painter().rect_stroke(
                                        row_resp.rect,
                                        CornerRadius::same(7),
                                        Stroke::new(1.0_f32, BORDER_STRONG),
                                        StrokeKind::Inside,
                                    );
                                }
                                if ti < 2 {
                                    ui.add_space(4.0);
                                }
                            }
                        } else if is_rainbow {
                            // Top-placed Start rainbow / Stop + Pace + Pause (no color swatches needed!)
                            ui.horizontal(|ui| {
                                ui.set_min_height(26.0);
                                ui.label(txt_med("RAINBOW (EXPERIMENTAL)", 10.2, INK_DIM));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if self.snap.effect_running {
                                        if outline_button(ui, "Stop", vec2(84.0, 26.0)).clicked() {
                                            self.send(UiCommand::StopEffect);
                                        }
                                    } else if primary_button(ui, "Start rainbow", vec2(114.0, 26.0))
                                        .clicked()
                                    {
                                        self.preview_started = Instant::now();
                                        self.send(UiCommand::StartEffect(self.current_effect_spec()));
                                    }
                                });
                            });
                            ui.add_space(8.0);
                            let paces = [
                                (EffectPace::Gentle, "Gentle · 2s"),
                                (EffectPace::Medium, "Medium · 0.5s"),
                                (EffectPace::Smooth, "Smooth · idle"),
                            ];
                            if let Some(pace) = segmented_bar(ui, self.led_pace, &paces, 28.0) {
                                self.led_pace = pace;
                                if self.snap.effect_running {
                                    self.send(UiCommand::StartEffect(self.current_effect_spec()));
                                }
                            }
                            ui.add_space(8.0);
                            if toggle_row_desc(
                                ui,
                                "Pause while moving mouse",
                                "Prevents USB lag while gaming.",
                                &mut self.led_pause_while_active,
                            ) && self.snap.effect_running
                            {
                                self.send(UiCommand::StartEffect(self.current_effect_spec()));
                            }
                        } else {
                            ui.horizontal(|ui| {
                                ui.label(txt_med("4K RECEIVER COLOR", 10.2, INK_DIM));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if link_action(ui, "Reset white").clicked() {
                                        self.capture_dongle_revert();
                                        self.set_dongle_desired_on(true);
                                        self.led_effect = LedEffect::Solid;
                                        self.led_hue_rgb = [255, 255, 255];
                                        self.led_brightness_pct = 100;
                                        self.push_dongle_light_now();
                                    }
                                });
                            });
                            ui.add_space(8.0);

                            let swatches: &[(&str, [u8; 3])] = &[
                                ("Pure White", [255, 255, 255]),
                                ("Warm White", [255, 206, 148]),
                                ("Amber", [255, 162, 0]),
                                ("Orange", [255, 82, 0]),
                                ("Red", [255, 24, 24]),
                                ("Rose", [255, 50, 128]),
                                ("Magenta", [240, 0, 255]),
                                ("Violet", [132, 56, 255]),
                                ("Cobalt", [20, 92, 255]),
                                ("Cyan", [0, 204, 255]),
                                ("Mint", [0, 245, 160]),
                                ("Green", [24, 230, 68]),
                            ];

                            // Two balanced 6-column capsule swatch rows filling the panel cleanly (zero empty void)
                            for row_slice in [&swatches[0..6], &swatches[6..12]] {
                                ui.scope(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    ui.columns(6, |cols| {
                                        for (col_ui, &(name, rgb)) in
                                            cols.iter_mut().zip(row_slice.iter())
                                        {
                                            let selected = self.led_hue_rgb == rgb;
                                            let w = col_ui.available_width();
                                            let (rect, resp) = col_ui.allocate_exact_size(
                                                vec2(w, 26.0),
                                                Sense::click(),
                                            );
                                            let col = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
                                            let p = col_ui.painter();
                                            p.rect_filled(rect, CornerRadius::same(7), col);
                                            p.rect_stroke(
                                                rect,
                                                CornerRadius::same(7),
                                                Stroke::new(
                                                    if selected { 1.8_f32 } else { 1.0_f32 },
                                                    if selected {
                                                        INK_PURE
                                                    } else if resp.hovered() {
                                                        Color32::from_white_alpha(190)
                                                    } else {
                                                        Color32::from_white_alpha(36)
                                                    },
                                                ),
                                                StrokeKind::Inside,
                                            );
                                            if resp.hovered() {
                                                col_ui.ctx().set_cursor_icon(
                                                    egui::CursorIcon::PointingHand,
                                                );
                                            }
                                            if resp.on_hover_text(name).clicked() {
                                                self.capture_dongle_revert();
                                                self.set_dongle_desired_on(true);
                                                self.led_hue_rgb = rgb;
                                                self.push_dongle_light_now();
                                            }
                                        }
                                    });
                                });
                                ui.add_space(6.0);
                            }

                            ui.add_space(3.0);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                ui.label(txt_med("Custom", 11.8, INK_HIGH));
                                if smart_color_button(
                                    ui,
                                    "dongle_custom_col",
                                    "4K Receiver Custom Color",
                                    &mut self.led_hue_rgb,
                                )
                                .changed()
                                {
                                    self.capture_dongle_revert();
                                    self.set_dongle_desired_on(true);
                                    if self.led_hue_rgb == [0, 0, 0] {
                                        self.led_hue_rgb = [255, 255, 255];
                                    }
                                    self.dongle_picker_pending = true;
                                }
                                ui.label(txt_reg(
                                    format!(
                                        "#{:02X}{:02X}{:02X}",
                                        self.led_hue_rgb[0],
                                        self.led_hue_rgb[1],
                                        self.led_hue_rgb[2]
                                    ),
                                    10.8,
                                    INK_DIM,
                                ));
                            });
                            ui.add_space(6.0);
                            let mut follow_dpi = self.snap.dongle_follow_dpi;
                            if toggle_row_desc(
                                ui,
                                "Match mouse DPI color",
                                "Automatically updates the 4K receiver when DPI changes.",
                                &mut follow_dpi,
                            ) {
                                self.send(UiCommand::SetDongleFollowDpi {
                                    enabled: follow_dpi,
                                    brightness_pct: self.led_brightness_pct,
                                });
                            }
                        }
                    },
                );

                ui.add_space(8.0);
                hairline(ui);
                ui.add_space(7.0);

                // Brightness slider + compact 4-column presets (drives Solid, Battery, or Rainbow)
                let mut bright_val = if is_battery {
                    self.dongle_bat_bright_pct
                } else {
                    self.led_brightness_pct
                };
                ui.horizontal(|ui| {
                    ui.label(txt_med("BRIGHTNESS", 10.2, INK_DIM));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let bresp =
                            editable_pct_box(ui, "dongle_bright_pct", &mut bright_val, 5, 100);
                        if bresp.changed() {
                            self.capture_dongle_revert();
                            if is_battery {
                                self.dongle_bat_bright_pct = bright_val;
                            } else {
                                self.led_brightness_pct = bright_val;
                            }
                        }
                        if (bresp.lost_focus() || bresp.drag_stopped())
                            && self.dongle_revert.is_some()
                        {
                            if is_battery {
                                if let Some(ti) = self.preview_bat_tier {
                                    let rgb = apply_perceptual_brightness(
                                        self.dongle_bat_colors[ti],
                                        self.dongle_bat_bright_pct,
                                    );
                                    self.send(UiCommand::PreviewDongleColor { rgb });
                                } else {
                                    self.set_dongle_desired_on(true);
                                    self.push_dongle_battery_now();
                                }
                            } else if self.snap.dongle_follow_dpi {
                                self.send(UiCommand::SetDongleFollowDpi {
                                    enabled: true,
                                    brightness_pct: self.led_brightness_pct,
                                });
                            } else {
                                if self.led_effect == LedEffect::Solid || self.snap.effect_running {
                                    self.set_dongle_desired_on(true);
                                }
                                self.push_dongle_light_now();
                            }
                        }
                    });
                });
                ui.add_space(4.0);

                let resp = mono_slider_u8(ui, &mut bright_val, 5, 100);
                if resp.changed() {
                    self.capture_dongle_revert();
                    if is_battery {
                        self.dongle_bat_bright_pct = bright_val;
                    } else {
                        self.led_brightness_pct = bright_val;
                    }
                }
                if slider_released(&resp) {
                    if is_battery {
                        if let Some(ti) = self.preview_bat_tier {
                            let rgb = apply_perceptual_brightness(
                                self.dongle_bat_colors[ti],
                                self.dongle_bat_bright_pct,
                            );
                            self.send(UiCommand::PreviewDongleColor { rgb });
                        } else {
                            self.set_dongle_desired_on(true);
                            self.push_dongle_battery_now();
                        }
                    } else if self.snap.dongle_follow_dpi {
                        self.send(UiCommand::SetDongleFollowDpi {
                            enabled: true,
                            brightness_pct: self.led_brightness_pct,
                        });
                    } else {
                        if self.led_effect == LedEffect::Solid || self.snap.effect_running {
                            self.set_dongle_desired_on(true);
                        }
                        self.push_dongle_light_now();
                    }
                }

                ui.add_space(6.0);
                ui.scope(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.columns(4, |cols| {
                        for (col, (label, pct)) in cols.iter_mut().zip([
                            ("15%", 15u8),
                            ("35%", 35),
                            ("65%", 65),
                            ("100%", 100),
                        ]) {
                            let active = if is_battery {
                                self.dongle_bat_bright_pct == pct
                            } else {
                                self.led_brightness_pct == pct
                            };
                            if chip_button(col, label, active, vec2(col.available_width(), 24.0))
                                .clicked()
                            {
                                self.capture_dongle_revert();
                                self.set_dongle_desired_on(true);
                                if is_battery {
                                    self.dongle_bat_bright_pct = pct;
                                    self.push_dongle_battery_now();
                                } else {
                                    self.led_brightness_pct = pct;
                                    self.push_dongle_light_now();
                                }
                            }
                        }
                    });
                });

                // Clean footer slot (no redundant Start button at bottom!)
                ui.add_space(8.0);
                hairline(ui);
                ui.add_space(7.0);
                if is_rainbow {
                    let amber = Color32::from_rgb(245, 158, 11);
                    let amber_text = Color32::from_rgb(253, 224, 150);
                    Frame::NONE
                        .fill(Color32::from_rgb(29, 22, 11))
                        .stroke(Stroke::new(1.0_f32, amber.gamma_multiply(0.45)))
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(Margin::symmetric(9, 6))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(txt_reg(
                                "Experimental: streams color steps over USB (~85 ms/write); may cause brief stutter or extra flash wear.",
                                10.4,
                                amber_text,
                            ));
                        });
                } else if is_battery {
                    ui.label(txt_reg(
                        "Updates the receiver color only when your mouse battery crosses a percentage tier. Zero lag and negligible flash wear.",
                        10.6,
                        INK_DIM,
                    ));
                } else {
                    ui.label(txt_reg(
                        "Solid saves once to receiver flash with zero ongoing USB traffic and zero impact on mouse battery life.",
                        10.6,
                        INK_DIM,
                    ));
                }
            });
        })
    }

    // =========================================================================
    // Page 2: Performance Studio (Option B Equal-Height 3-Row Bento Grid)
    // =========================================================================
    fn ui_performance(&mut self, ui: &mut Ui) {
        let _ = self.ui_performance_measured(ui);
    }

    fn ui_performance_measured(&mut self, ui: &mut Ui) -> ([Rect; 2], [Rect; 2], Rect) {
        let online = self.snap.receiver_connected && self.snap.mouse_online;
        let high_poll = self.snap.connection_kind.supports_high_polling() && !self.snap.charging;
        if !online {
            asleep_notice(ui, self.snap.receiver_connected);
            ui.add_space(14.0);
        }

        let mut row1 = [Rect::NOTHING; 2];
        let mut row2 = [Rect::NOTHING; 2];
        let mut row3 = Rect::NOTHING;

        ui.add_enabled_ui(online, |ui| {
            let gap = 16.0_f32;
            let avail = ui.available_width();

            if avail >= 680.0 {
                let left_w = ((avail - gap) * 0.58).floor();
                let right_w = (avail - gap - left_w).floor().max(260.0);

                // Row 1: POLLING RATE (58%) | LIFT-OFF & DEBOUNCE (42%)
                let h1 = self.cached_row_h("perf_row_1");
                let mut n1l = 0.0_f32;
                let mut n1r = 0.0_f32;
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.allocate_ui_with_layout(
                        vec2(left_w, 0.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_min_width(left_w);
                            ui.set_max_width(left_w);
                            (row1[0], n1l) = self.ui_perf_polling_card(ui, high_poll, h1);
                        },
                    );
                    ui.add_space(gap);
                    ui.allocate_ui_with_layout(
                        vec2(right_w, 0.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_min_width(right_w);
                            ui.set_max_width(right_w);
                            (row1[1], n1r) = self.ui_perf_lod_card(ui, h1);
                        },
                    );
                });
                self.sync_row_height(ui.ctx(), "perf_row_1", n1l, n1r);

                ui.add_space(5.0);

                // Row 2: DPI STAGES (58%) | POWER & SENSOR MODE (42%)
                let h2 = self.cached_row_h("perf_row_2");
                let mut n2l = 0.0_f32;
                let mut n2r = 0.0_f32;
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.allocate_ui_with_layout(
                        vec2(left_w, 0.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_min_width(left_w);
                            ui.set_max_width(left_w);
                            (row2[0], n2l) = self.ui_perf_dpi_card(ui, h2);
                        },
                    );
                    ui.add_space(gap);
                    ui.allocate_ui_with_layout(
                        vec2(right_w, 0.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_min_width(right_w);
                            ui.set_max_width(right_w);
                            (row2[1], n2r) = self.ui_perf_power_card(ui, h2);
                        },
                    );
                });
                self.sync_row_height(ui.ctx(), "perf_row_2", n2l, n2r);

                ui.add_space(5.0);

                // Row 3: Full-width SENSOR TUNING (2×2 grid)
                row3 = self.ui_perf_sensor_tuning_card(ui);
            } else {
                (row1[0], _) = self.ui_perf_polling_card(ui, high_poll, 0.0);
                ui.add_space(14.0);
                (row1[1], _) = self.ui_perf_lod_card(ui, 0.0);
                ui.add_space(14.0);
                (row2[0], _) = self.ui_perf_dpi_card(ui, 0.0);
                ui.add_space(14.0);
                (row2[1], _) = self.ui_perf_power_card(ui, 0.0);
                ui.add_space(14.0);
                row3 = self.ui_perf_sensor_tuning_card(ui);
            }
        });

        (row1, row2, row3)
    }

    fn ui_perf_polling_card(
        &mut self,
        ui: &mut Ui,
        high_poll: bool,
        min_inner_h: f32,
    ) -> (Rect, f32) {
        panel_card_equal(ui, min_inner_h, |ui| {
            ui.horizontal(|ui| {
                ui.label(txt_med("POLLING RATE", 10.5, INK_DIM));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let btn_lbl = if self.poll_test_active {
                        "Stop test"
                    } else {
                        "Test rate"
                    };
                    let clicked = if self.poll_test_active {
                        primary_button(ui, btn_lbl, vec2(84.0, 26.0)).clicked()
                    } else {
                        outline_button(ui, btn_lbl, vec2(84.0, 26.0)).clicked()
                    };
                    if clicked {
                        self.poll_test_active = !self.poll_test_active;
                        set_polling_meter_active(self.poll_test_active);
                        self.poll_history.clear();
                        self.poll_last_sample = Instant::now();
                    }
                    ui.add_space(10.0);
                    let hint = match (self.snap.connection_kind, self.snap.charging) {
                        (ConnectionKind::Wired, _) | (_, true) => "Wired profile · Max 1000 Hz",
                        (ConnectionKind::Dongle1K, false) => "1K profile · Max 1000 Hz",
                        (ConnectionKind::Dongle4K, false) => "4K profile · Max 4000 Hz",
                        (ConnectionKind::Disconnected, false) => "Max 1000 Hz on 1K / wired",
                    };
                    ui.label(txt_reg(hint, 10.8, INK_DIM));
                });
            });
            ui.add_space(10.0);

            let items: Vec<(u16, &str, bool, Option<&str>)> = POLLING_RATES
                .iter()
                .map(|&hz| {
                    let lbl = match hz {
                        125 => "125 Hz",
                        250 => "250 Hz",
                        500 => "500 Hz",
                        1000 => "1000 Hz",
                        2000 => "2000 Hz",
                        _ => "4000 Hz",
                    };
                    let allowed = hz <= 1000 || high_poll;
                    let tip = if allowed {
                        None
                    } else {
                        Some("Requires the 4K wireless receiver")
                    };
                    (hz, lbl, allowed, tip)
                })
                .collect();
            if let Some(hz) = segmented_bar_opt(ui, self.draft.polling_hz, &items, 32.0) {
                self.commit_other_reverts(None);
                self.draft.polling_hz = hz;
                self.send(UiCommand::SetPollingHz(hz));
                if self.poll_test_active {
                    reset_polling_meter();
                    self.poll_history.clear();
                }
            }

            if self.poll_test_active {
                ui.ctx().request_repaint_after(Duration::from_millis(50));
                let stats = read_polling_rate_stats();
                if self.poll_last_sample.elapsed() >= Duration::from_millis(60) {
                    self.poll_last_sample = Instant::now();
                    if self.poll_history.len() >= 52 {
                        self.poll_history.pop_front();
                    }
                    self.poll_history.push_back(stats.current_hz);
                }

                ui.add_space(12.0);
                Frame::NONE
                    .fill(BG_STAGE)
                    .stroke(Stroke::new(1.0_f32, BORDER_HAIR))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::symmetric(14, 11))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let target_hz = self.draft.polling_hz as u32;
                        let reached = stats.peak_hz
                            >= ((target_hz as f32) * 0.85).round() as u32;

                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 1.0;
                                ui.label(txt_med("LIVE", 9.2, INK_DIM));
                                let live_str = if stats.current_hz > 0 {
                                    format!("{} Hz", stats.current_hz)
                                } else {
                                    "Move mouse".to_string()
                                };
                                ui.label(txt_semi(live_str, 16.0, INK_PURE));
                            });
                            ui.add_space(14.0);
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 1.0;
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    ui.label(txt_med("PEAK", 9.2, INK_DIM));
                                    if reached && stats.peak_hz > 0 {
                                        Frame::NONE
                                            .fill(BG_TRACK)
                                            .stroke(Stroke::new(1.0_f32, BORDER_STRONG))
                                            .corner_radius(CornerRadius::same(8))
                                            .inner_margin(Margin::symmetric(6, 1))
                                            .show(ui, |ui| {
                                                ui.label(txt_med(
                                                    format!("{target_hz} Hz OK"),
                                                    9.0,
                                                    INK_PURE,
                                                ));
                                            });
                                    }
                                });
                                let peak_str = if stats.peak_hz > 0 {
                                    format!("{} Hz", stats.peak_hz)
                                } else {
                                    "--".to_string()
                                };
                                ui.label(txt_semi(peak_str, 16.0, INK_HIGH));
                            });
                            ui.add_space(14.0);
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 1.0;
                                ui.label(txt_med("INTERVAL", 9.2, INK_DIM));
                                let iv_str = if stats.avg_interval_ms > 0.0 {
                                    format!("{:.2} ms", stats.avg_interval_ms)
                                } else {
                                    "--".to_string()
                                };
                                ui.label(txt_semi(iv_str, 16.0, INK_MID));
                            });

                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if outline_button(ui, "Reset", vec2(56.0, 24.0)).clicked() {
                                    reset_polling_meter();
                                    self.poll_history.clear();
                                }
                            });
                        });

                        ui.add_space(9.0);
                        draw_polling_sparkline(
                            ui,
                            &self.poll_history,
                            target_hz,
                            stats.peak_hz,
                        );
                        ui.add_space(5.0);
                        ui.label(txt_reg(
                            "Swirl your mouse in fast continuous circles (1,600+ DPI saturates 2K-4K Hz).",
                            10.5,
                            INK_DIM,
                        ));
                    });
            } else {
                ui.add_space(6.0);
                ui.label(txt_reg(
                    "Higher polling rate lowers click & cursor latency and uses slightly more battery.",
                    10.6,
                    INK_DIM,
                ));
            }
        })
    }

    fn ui_perf_lod_card(&mut self, ui: &mut Ui, min_inner_h: f32) -> (Rect, f32) {
        panel_card_equal(ui, min_inner_h, |ui| {
            ui.horizontal(|ui| {
                ui.set_min_height(26.0);
                ui.label(txt_med("LIFT-OFF & DEBOUNCE", 10.5, INK_DIM));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if let Some(action) =
                        apply_cancel_bar(ui, self.lod_debounce_revert.is_some())
                    {
                        match action {
                            ConfirmAction::Apply => {
                                self.lod_debounce_revert = None;
                                self.show_toast("Lift-off & debounce applied.", false);
                            }
                            ConfirmAction::Cancel => {
                                if let Some(rev) = self.lod_debounce_revert.take() {
                                    let lod_changed = self.draft.lod_mm != rev.lod_mm;
                                    let deb_changed = self.draft.debounce_ms != rev.debounce_ms;
                                    self.draft.lod_mm = rev.lod_mm;
                                    self.draft.debounce_ms = rev.debounce_ms;
                                    if lod_changed {
                                        self.send(UiCommand::SetLodMm(rev.lod_mm));
                                    }
                                    if deb_changed {
                                        self.push_tracking_now();
                                    }
                                    self.show_toast("Lift-off & debounce reverted.", false);
                                }
                            }
                        }
                    }
                });
            });
            ui.add_space(7.0);
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                ui.columns(2, |cols| {
                    cols[0].horizontal(|ui| {
                        ui.label(txt_med("Lift-off Distance", 12.2, INK_HIGH));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(txt_semi(
                                format!("{} mm", self.draft.lod_mm),
                                12.0,
                                INK_PURE,
                            ));
                        });
                    });
                    cols[0].add_space(8.0);
                    if let Some(mm) = segmented_bar(
                        &mut cols[0],
                        self.draft.lod_mm,
                        &[(1, "1 mm"), (2, "2 mm")],
                        30.0,
                    ) {
                        self.capture_lod_debounce_revert();
                        self.draft.lod_mm = mm;
                        self.send(UiCommand::SetLodMm(mm));
                    }
                    cols[0].add_space(4.0);
                    cols[0].label(txt_reg("Cut-off height. Battery: none.", 10.4, INK_DIM));

                    cols[1].horizontal(|ui| {
                        ui.label(txt_med("Debounce", 12.2, INK_HIGH));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if editable_num_chip_u8(
                                ui,
                                "mouse_debounce_ms",
                                &mut self.draft.debounce_ms,
                                0,
                                20,
                                " ms",
                                48.0,
                                20.0,
                                true,
                            ) {
                                self.capture_lod_debounce_revert();
                                self.push_tracking_now();
                            }
                        });
                    });
                    cols[1].add_space(8.0);
                    let mut dresp_opt = None;
                    cols[1].allocate_ui_with_layout(
                        vec2(cols[1].available_width(), 30.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            dresp_opt = Some(mono_slider_u8(
                                ui,
                                &mut self.draft.debounce_ms,
                                0,
                                20,
                            ));
                        },
                    );
                    if let Some(dresp) = dresp_opt {
                        if dresp.changed() {
                            self.capture_lod_debounce_revert();
                        }
                        if slider_released(&dresp) && self.lod_debounce_revert.is_some() {
                            self.push_tracking_now();
                        }
                    }
                    cols[1].add_space(4.0);
                    cols[1].label(txt_reg("Filters double-clicks. Battery: none.", 10.4, INK_DIM));
                });
            });
        })
    }

    fn ui_perf_dpi_card(&mut self, ui: &mut Ui, min_inner_h: f32) -> (Rect, f32) {
        panel_card_equal(ui, min_inner_h, |ui| {
            ui.horizontal(|ui| {
                ui.set_min_height(26.0);
                ui.label(txt_med("DPI STAGES", 10.5, INK_DIM));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if let Some(action) = apply_cancel_bar(ui, self.dpi_revert.is_some()) {
                        match action {
                            ConfirmAction::Apply => {
                                self.dpi_revert = None;
                                self.show_toast("DPI stages applied.", false);
                            }
                            ConfirmAction::Cancel => {
                                if let Some(rev) = self.dpi_revert.take() {
                                    self.draft.dpi_count = rev.count;
                                    self.draft.dpi_active = rev.active;
                                    self.draft.dpi_stages = rev.stages;
                                    self.split_xy_dpi = rev.stages.iter().any(|st| st.x != st.y);
                                    self.dpi_color_picker_pending = false;
                                    self.push_dpi_now();
                                    self.show_toast("DPI stages reverted.", false);
                                }
                            }
                        }
                    }
                });
            });

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                ui.label(txt_reg("Stages", 11.2, INK_DIM));
                ui.add_space(4.0);
                for cnt in 1u8..=6 {
                    if chip_button(
                        ui,
                        &cnt.to_string(),
                        self.draft.dpi_count == cnt,
                        vec2(25.0, 23.0),
                    )
                    .clicked()
                    {
                        self.capture_dpi_revert();
                        self.draft.dpi_count = cnt;
                        if self.draft.dpi_active >= cnt {
                            self.draft.dpi_active = cnt - 1;
                        }
                        self.push_dpi_now();
                    }
                }

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 7.0;
                    let mut split_xy = self.split_xy_dpi;
                    if pill_toggle_sm(ui, &mut split_xy).changed() {
                        self.set_split_xy_dpi(split_xy);
                    }
                    ui.label(txt_reg("Split X/Y", 11.4, INK_MID));
                });
            });

            ui.add_space(8.0);
            let count = self.draft.dpi_count.clamp(1, 6) as usize;
            let active_idx = (self.draft.dpi_active as usize).min(count - 1);
            let (cols, rows, tile_h) = match count {
                1 => (1usize, 1usize, 68.0_f32),
                2 => (2, 1, 68.0),
                3 => (3, 1, 68.0),
                4 => (2, 2, 40.0),
                _ => (3, 2, 40.0),
            };
            let gap_x = 8.0_f32;
            let gap_y = 6.0_f32;
            let tile_w = ((ui.available_width() - gap_x * (cols - 1) as f32) / cols as f32)
                .floor()
                .max(72.0);

            for r in 0..rows {
                if r > 0 {
                    ui.add_space(gap_y);
                }
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap_x;
                    for c in 0..cols {
                        let idx = r * cols + c;
                        if idx >= count {
                            continue;
                        }
                        let selected = idx == active_idx;
                        let st = self.draft.dpi_stages[idx];
                        let st_col = Color32::from_rgb(st.color[0], st.color[1], st.color[2]);
                        let (rect, resp) =
                            ui.allocate_exact_size(vec2(tile_w, tile_h), Sense::click());
                        let p = ui.painter();
                        let fill = if selected {
                            BG_TRACK
                        } else if resp.hovered() {
                            Color32::from_rgb(17, 17, 22)
                        } else {
                            BG_STAGE
                        };
                        let stroke = if selected {
                            Stroke::new(1.3_f32, INK_PURE)
                        } else if resp.hovered() {
                            Stroke::new(1.0_f32, BORDER_STRONG)
                        } else {
                            Stroke::new(1.0_f32, BORDER_HAIR)
                        };
                        p.rect_filled(rect, CornerRadius::same(9), fill);
                        p.rect_stroke(rect, CornerRadius::same(9), stroke, StrokeKind::Inside);

                        let is_tall = tile_h >= 55.0;
                        let top_y = rect.top() + if is_tall { 14.0 } else { 11.5 };
                        let tag = if selected && cols <= 2 {
                            format!("0{} · ACTIVE", idx + 1)
                        } else {
                            format!("0{}", idx + 1)
                        };
                        p.text(
                            pos2(rect.left() + 11.0, top_y),
                            egui::Align2::LEFT_CENTER,
                            tag,
                            font_med(9.6),
                            if selected { INK_HIGH } else { INK_DIM },
                        );
                        let dc = pos2(rect.right() - 12.0, top_y);
                        let dot_hit = Rect::from_center_size(dc, vec2(18.0, 18.0));
                        let dot_resp = ui
                            .interact(
                                dot_hit,
                                ui.id().with(("perf_dpi_dot", idx)),
                                Sense::click(),
                            )
                            .on_hover_text("Click to change color in Light");
                        if dot_resp.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                            ui.painter().circle_stroke(
                                dc,
                                6.8,
                                Stroke::new(1.2_f32, INK_PURE),
                            );
                        }
                        let dp = ui.painter();
                        dp.circle_filled(dc, if dot_resp.hovered() { 4.8 } else { 4.0 }, st_col);
                        dp.circle_stroke(
                            dc,
                            if dot_resp.hovered() { 4.8 } else { 4.0 },
                            Stroke::new(0.8_f32, Color32::from_white_alpha(44)),
                        );

                        let val_y = rect.bottom() - if is_tall { 21.0 } else { 12.5 };
                        let split_diff = self.split_xy_dpi && st.x != st.y;
                        if split_diff {
                            let sz = if is_tall { 14.5 } else { 11.8 };
                            dp.text(
                                pos2(rect.left() + 11.0, val_y),
                                egui::Align2::LEFT_CENTER,
                                format!("{} / {}", fmt_thousands(st.x), fmt_thousands(st.y)),
                                font_semi(sz),
                                INK_PURE,
                            );
                        } else {
                            let v_font = font_semi(if is_tall { 19.0 } else { 14.0 });
                            let u_font = font_med(if is_tall { 10.5 } else { 9.6 });
                            let vg = dp.layout_no_wrap(fmt_thousands(st.x), v_font, INK_PURE);
                            let vw = vg.size().x;
                            dp.galley(
                                pos2(rect.left() + 11.0, val_y - vg.size().y * 0.5),
                                vg,
                                INK_PURE,
                            );
                            dp.text(
                                pos2(rect.left() + 14.5 + vw, val_y + if is_tall { 1.5 } else { 0.8 }),
                                egui::Align2::LEFT_CENTER,
                                "DPI",
                                u_font,
                                INK_MID,
                            );
                        }

                        if dot_resp.clicked() {
                            self.commit_other_reverts(Some(EditScope::MouseLed));
                            if self.draft.dpi_active != idx as u8 {
                                self.draft.dpi_active = idx as u8;
                                self.send(UiCommand::SetActiveDpi(idx as u8));
                            }
                            self.switch_tab(Tab::Light);
                        } else if resp
                            .on_hover_text(format!("Click to activate and edit Stage 0{}", idx + 1))
                            .clicked()
                        {
                            self.commit_other_reverts(Some(EditScope::Dpi));
                            self.draft.dpi_active = idx as u8;
                            self.send(UiCommand::SetActiveDpi(idx as u8));
                        }
                    }
                });
            }

            ui.add_space(8.0);

            // Shared Precision Editor Dock for the active stage
            let mut should_push_dpi = false;
            Frame::NONE
                .fill(BG_STAGE)
                .stroke(Stroke::new(1.0_f32, BORDER_SUB))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let cur_col = self.draft.dpi_stages[active_idx].color;
                    ui.horizontal(|ui| {
                        let (dr, dot_resp) =
                            ui.allocate_exact_size(vec2(14.0, 14.0), Sense::click());
                        if dot_resp.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                            ui.painter().circle_stroke(
                                dr.center(),
                                6.8,
                                Stroke::new(1.2_f32, INK_PURE),
                            );
                        }
                        ui.painter().circle_filled(
                            dr.center(),
                            if dot_resp.hovered() { 4.8 } else { 4.2 },
                            Color32::from_rgb(cur_col[0], cur_col[1], cur_col[2]),
                        );
                        ui.painter().circle_stroke(
                            dr.center(),
                            if dot_resp.hovered() { 4.8 } else { 4.2 },
                            Stroke::new(0.8_f32, Color32::from_white_alpha(40)),
                        );
                        if dot_resp
                            .on_hover_text("Click to change color in Light")
                            .clicked()
                        {
                            self.switch_tab(Tab::Light);
                        }
                        ui.add_space(2.0);
                        ui.label(txt_semi(
                            format!("Stage 0{}", active_idx + 1),
                            12.2,
                            INK_PURE,
                        ));

                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            // Rendered RTL so visually: 400 | 800 | 1,600 | 3,200
                            for &preset in &[3200u16, 1600, 800, 400] {
                                let label = fmt_thousands(preset);
                                let is_on = self.draft.dpi_stages[active_idx].x == preset
                                    && self.draft.dpi_stages[active_idx].y == preset;
                                if chip_button(ui, &label, is_on, vec2(44.0, 21.0)).clicked() {
                                    self.capture_dpi_revert();
                                    self.draft.dpi_stages[active_idx].x = preset;
                                    self.draft.dpi_stages[active_idx].y = preset;
                                    should_push_dpi = true;
                                }
                            }
                        });
                    });

                    ui.add_space(6.0);
                    let mut changed_here = false;
                    let mut released_here = false;

                    if self.split_xy_dpi {
                        ui.scope(|ui| {
                            ui.spacing_mut().item_spacing.x = 12.0;
                            ui.columns(2, |cols| {
                                cols[0].horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    ui.label(txt_reg("X", 11.0, INK_DIM));
                                    let sw = (ui.available_width() - 62.0).max(50.0);
                                    ui.allocate_ui(vec2(sw, 22.0), |ui| {
                                        let sr = mono_slider_dpi(
                                            ui,
                                            &mut self.draft.dpi_stages[active_idx].x,
                                        );
                                        if sr.changed() {
                                            changed_here = true;
                                        }
                                        if slider_released(&sr) {
                                            released_here = true;
                                        }
                                    });
                                    ui.allocate_ui_with_layout(
                                        vec2(56.0, 22.0),
                                        Layout::right_to_left(Align::Center),
                                        |ui| {
                                            let mut vx = self.draft.dpi_stages[active_idx].x;
                                            if editable_num_chip_u16(
                                                ui,
                                                "dpi_split_x_chip",
                                                &mut vx,
                                                50,
                                                26_000,
                                                50,
                                                52.0,
                                                20.0,
                                                true,
                                            ) {
                                                self.draft.dpi_stages[active_idx].x = snap_50(vx);
                                                changed_here = true;
                                                released_here = true;
                                            }
                                        },
                                    );
                                });

                                cols[1].horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    ui.label(txt_reg("Y", 11.0, INK_DIM));
                                    let sw = (ui.available_width() - 62.0).max(50.0);
                                    ui.allocate_ui(vec2(sw, 22.0), |ui| {
                                        let sr = mono_slider_dpi(
                                            ui,
                                            &mut self.draft.dpi_stages[active_idx].y,
                                        );
                                        if sr.changed() {
                                            changed_here = true;
                                        }
                                        if slider_released(&sr) {
                                            released_here = true;
                                        }
                                    });
                                    ui.allocate_ui_with_layout(
                                        vec2(56.0, 22.0),
                                        Layout::right_to_left(Align::Center),
                                        |ui| {
                                            let mut vy = self.draft.dpi_stages[active_idx].y;
                                            if editable_num_chip_u16(
                                                ui,
                                                "dpi_split_y_chip",
                                                &mut vy,
                                                50,
                                                26_000,
                                                50,
                                                52.0,
                                                20.0,
                                                true,
                                            ) {
                                                self.draft.dpi_stages[active_idx].y = snap_50(vy);
                                                changed_here = true;
                                                released_here = true;
                                            }
                                        },
                                    );
                                });
                            });
                        });
                    } else {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;
                            let slider_w = (ui.available_width() - 72.0).max(100.0);
                            ui.allocate_ui(vec2(slider_w, 22.0), |ui| {
                                let sr = mono_slider_dpi(
                                    ui,
                                    &mut self.draft.dpi_stages[active_idx].x,
                                );
                                if sr.changed() {
                                    self.draft.dpi_stages[active_idx].y =
                                        self.draft.dpi_stages[active_idx].x;
                                    changed_here = true;
                                }
                                if slider_released(&sr) {
                                    released_here = true;
                                }
                            });
                            ui.allocate_ui_with_layout(
                                vec2(62.0, 22.0),
                                Layout::right_to_left(Align::Center),
                                |ui| {
                                    let mut val = self.draft.dpi_stages[active_idx].x;
                                    if editable_num_chip_u16(
                                        ui,
                                        "dpi_unified_chip",
                                        &mut val,
                                        50,
                                        26_000,
                                        50,
                                        56.0,
                                        20.0,
                                        true,
                                    ) {
                                        let snapped = snap_50(val);
                                        self.draft.dpi_stages[active_idx].x = snapped;
                                        self.draft.dpi_stages[active_idx].y = snapped;
                                        changed_here = true;
                                        released_here = true;
                                    }
                                },
                            );
                        });
                    }

                    if changed_here {
                        self.capture_dpi_revert();
                    }
                    if released_here && self.dpi_revert.is_some() {
                        should_push_dpi = true;
                    }
                });

            if should_push_dpi {
                self.push_dpi_now();
            }
        })
    }

    fn ui_perf_power_card(&mut self, ui: &mut Ui, min_inner_h: f32) -> (Rect, f32) {
        let wired_or_charging =
            self.snap.charging || self.snap.connection_kind == ConnectionKind::Wired;
        let display_mode = if wired_or_charging {
            SensorMode::Corded
        } else {
            self.draft.sensor_mode
        };
        let saved_mode_name = match self.draft.sensor_mode {
            SensorMode::LowPower => "Low Power",
            SensorMode::HighPerformance => "High Power",
            SensorMode::Corded => "Max Power",
        };

        panel_card_equal(ui, min_inner_h, |ui| {
            ui.horizontal(|ui| {
                ui.set_min_height(26.0);
                ui.label(txt_med("POWER & SENSOR MODE", 10.5, INK_DIM));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if let Some(action) = apply_cancel_bar(ui, self.power_revert.is_some()) {
                        match action {
                            ConfirmAction::Apply => {
                                self.power_revert = None;
                                self.show_toast("Power mode applied.", false);
                            }
                            ConfirmAction::Cancel => {
                                if let Some(rev) = self.power_revert.take() {
                                    let sleep_changed =
                                        self.draft.sleep_seconds != rev.sleep_seconds;
                                    self.draft.sensor_mode = rev.sensor_mode;
                                    self.draft.peak_perf_enabled = rev.peak_perf_enabled;
                                    self.draft.peak_perf_seconds = rev.peak_perf_seconds;
                                    self.draft.sleep_seconds = rev.sleep_seconds;
                                    self.push_power_now();
                                    if sleep_changed {
                                        self.push_tracking_now();
                                    }
                                    self.show_toast("Power mode reverted.", false);
                                }
                            }
                        }
                    }
                });
            });
            ui.add_space(7.0);

            let lock_tip = Some("Wired mode locks the PAW3395 sensor to Max Power automatically. Your saved wireless mode restores when unplugged.");
            let smodes = [
                (
                    SensorMode::LowPower,
                    "Low Power",
                    !wired_or_charging,
                    if wired_or_charging {
                        lock_tip
                    } else {
                        Some("PAW3395 Low Power (~1.3 mA): steps down scan rate when idle for maximum battery life.")
                    },
                ),
                (
                    SensorMode::HighPerformance,
                    "High Power",
                    !wired_or_charging,
                    if wired_or_charging {
                        lock_tip
                    } else {
                        Some("PAW3395 High Power (~1.7 mA): responsive gaming tracking with balanced battery draw.")
                    },
                ),
                (
                    SensorMode::Corded,
                    "Max Power",
                    true,
                    Some("PAW3395 Max Power (~2.4 mA): continuous wired-style frame rate; highest battery draw."),
                ),
            ];
            if let Some(m) = segmented_bar_opt(ui, display_mode, &smodes, 30.0) {
                let prev = self.draft.sensor_mode;
                self.capture_power_revert();
                self.draft.sensor_mode = m;
                self.push_power_now();
                if !wired_or_charging && m == SensorMode::Corded && prev != SensorMode::Corded {
                    self.show_toast(
                        "Max Power is meant for wired use and drains wireless battery much faster.",
                        false,
                    );
                }
            }
            ui.add_space(4.0);
            // Consistent, readable description + disclaimer slot across all modes
            ui.vertical(|ui| {
                ui.set_min_height(30.0);
                ui.spacing_mut().item_spacing.y = 2.0;
                if wired_or_charging {
                    ui.label(txt_reg(
                        format!(
                            "Wired active: locked to Max Power for full wired scan rate. Saved wireless mode ({saved_mode_name}) restores when unplugged."
                        ),
                        10.8,
                        INK_DIM,
                    ));
                } else if self.draft.sensor_mode == SensorMode::Corded {
                    ui.label(txt_reg(
                        "Max Power (~2.4 mA): full continuous scan rate with no downclocking.",
                        10.8,
                        INK_DIM,
                    ));
                    ui.label(txt_reg(
                        "Best used wired. On wireless, battery drains much faster.",
                        10.6,
                        Color32::from_rgb(253, 224, 150),
                    ));
                } else {
                    let mode_desc = match self.draft.sensor_mode {
                        SensorMode::LowPower => {
                            "Low Power (~1.3 mA): longest battery life; sensor slows briefly when still and wakes instantly on movement."
                        }
                        SensorMode::HighPerformance => {
                            "High Power (~1.7 mA): recommended for wireless gaming; responsive tracking with balanced battery draw."
                        }
                        SensorMode::Corded => unreachable!(),
                    };
                    ui.label(txt_reg(mode_desc, 10.8, INK_DIM));
                }
            });

            ui.add_space(5.0);
            hairline(ui);
            ui.add_space(5.0);

            let peak_secs = self.draft.peak_perf_seconds;
            let sleep_secs = self.draft.sleep_seconds;
            let peak_skipped =
                !wired_or_charging && self.draft.peak_perf_enabled && sleep_secs <= peak_secs;
            let peak_unavailable = peak_skipped && sleep_secs <= 30;
            let plabel = format_duration_label(peak_secs, PEAK_TIME_OPTIONS_SECS);
            let slabel = format_duration_label(sleep_secs, SLEEP_OPTIONS_SECS);

            ui.add_enabled_ui(!wired_or_charging, |ui| {
                let mut peak = self.draft.peak_perf_enabled;
                if toggle_row_desc(
                    ui,
                    "Peak Performance",
                    "Keeps full sensor speed briefly when still. Battery: more drain.",
                    &mut peak,
                ) {
                    self.capture_power_revert();
                    self.draft.peak_perf_enabled = peak;
                    self.push_power_now();
                }
                ui.add_space(4.0);

                ui.scope(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    ui.columns(2, |cols| {
                        // Shared 18 px header row height keeps both dropdowns aligned perfectly
                        // whether the "Skipped" badge is visible or hidden.
                        let hdr_h = 18.0_f32;
                        cols[0].add_enabled_ui(
                            !wired_or_charging && self.draft.peak_perf_enabled && !peak_unavailable,
                            |ui| {
                                ui.horizontal(|ui| {
                                    ui.set_min_height(hdr_h);
                                    ui.label(txt_med("Keep Full Speed (Peak)", 11.2, INK_MID));
                                    if peak_skipped {
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            Frame::NONE
                                                .fill(Color32::from_rgba_unmultiplied(
                                                    252, 211, 77, 26,
                                                ))
                                                .stroke(Stroke::new(
                                                    1.0_f32,
                                                    Color32::from_rgba_unmultiplied(
                                                        252, 211, 77, 90,
                                                    ),
                                                ))
                                                .corner_radius(CornerRadius::same(5))
                                                .inner_margin(Margin::symmetric(5, 1))
                                                .show(ui, |ui| {
                                                    ui.label(txt_med(
                                                        "Skipped",
                                                        9.0,
                                                        Color32::from_rgb(253, 224, 150),
                                                    ));
                                                });
                                        });
                                    }
                                });
                                ui.add_space(3.0);
                                let mut next_peak = peak_secs;
                                let mut peak_changed = false;
                                egui::ComboBox::from_id_salt("peak_combo")
                                    .width(ui.available_width())
                                    .selected_text(plabel.clone())
                                    .show_ui(ui, |ui| {
                                        for &(secs, l) in PEAK_TIME_OPTIONS_SECS {
                                            if ui.selectable_value(&mut next_peak, secs, l).changed()
                                            {
                                                peak_changed = true;
                                            }
                                        }
                                    });
                                if peak_changed {
                                    self.capture_power_revert();
                                    self.draft.peak_perf_seconds = next_peak;
                                    self.push_power_now();
                                }
                            },
                        );

                        cols[1].horizontal(|ui| {
                            ui.set_min_height(hdr_h);
                            ui.label(txt_med("Sleep Mouse After", 11.2, INK_MID));
                        });
                        cols[1].add_space(3.0);
                        let mut sleep_changed = false;
                        let mut next_sleep = sleep_secs;
                        egui::ComboBox::from_id_salt("sleep_combo")
                            .width(cols[1].available_width())
                            .selected_text(slabel.clone())
                            .show_ui(&mut cols[1], |ui| {
                                for &(secs, l) in SLEEP_OPTIONS_SECS {
                                    if ui.selectable_value(&mut next_sleep, secs, l).changed() {
                                        sleep_changed = true;
                                    }
                                }
                            });
                        if sleep_changed {
                            self.capture_power_revert();
                            self.draft.sleep_seconds = next_sleep;
                            self.push_tracking_now();
                        }
                    });
                });

                // Option A: Compact live timeline bar + plain-English explanation
                ui.add_space(5.0);
                let tl_w = ui.available_width();
                let (tl_rect, _) = ui.allocate_exact_size(vec2(tl_w, 7.0), Sense::hover());
                let tp = ui.painter();
                tp.rect_filled(tl_rect, CornerRadius::same(4), BG_TRACK);
                if wired_or_charging {
                    tp.rect_filled(tl_rect, CornerRadius::same(4), Color32::from_rgb(56, 56, 68));
                } else if !self.draft.peak_perf_enabled {
                    tp.rect_filled(tl_rect, CornerRadius::same(4), Color32::from_rgb(72, 72, 84));
                } else if peak_skipped {
                    tp.rect_filled(
                        tl_rect,
                        CornerRadius::same(4),
                        Color32::from_rgba_unmultiplied(252, 211, 77, 130),
                    );
                } else {
                    let frac = (peak_secs as f32 / sleep_secs.max(1) as f32).clamp(0.08, 0.92);
                    let pw = (tl_rect.width() * frac).max(8.0);
                    tp.rect_filled(tl_rect, CornerRadius::same(4), Color32::from_rgb(82, 82, 92));
                    tp.rect_filled(
                        Rect::from_min_size(tl_rect.min, vec2(pw, tl_rect.height())),
                        CornerRadius::same(4),
                        INK_PURE,
                    );
                }
            });
            ui.add_space(3.0);
            if wired_or_charging {
                ui.label(txt_reg(
                    "Wired active: Peak Performance and Sleep only apply on wireless. Saved settings restore when unplugged.",
                    10.0,
                    INK_DIM,
                ));
            } else if peak_unavailable {
                ui.label(txt_reg(
                    format!(
                        "Skipped: sleeps at {slabel} before the 30 sec minimum. Raise Sleep above 30 sec to enable."
                    ),
                    10.0,
                    Color32::from_rgb(253, 224, 150),
                ));
            } else if peak_skipped {
                ui.label(txt_reg(
                    format!(
                        "Skipped: sleeps at {slabel} before {plabel} finishes. Lower Peak or raise Sleep."
                    ),
                    10.0,
                    Color32::from_rgb(253, 224, 150),
                ));
            } else if self.draft.peak_perf_enabled {
                ui.label(txt_reg(
                    format!(
                        "Full speed for {plabel}, then idle save until sleep at {slabel}."
                    ),
                    10.0,
                    INK_DIM,
                ));
            } else {
                ui.label(txt_reg(
                    format!(
                        "Peak off: relaxes right away when still, sleeps after {slabel}."
                    ),
                    10.0,
                    INK_DIM,
                ));
            }
        })
    }

    fn ui_perf_sensor_tuning_card(&mut self, ui: &mut Ui) -> Rect {
        panel_card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.set_min_height(26.0);
                ui.label(txt_med("SENSOR TUNING", 10.5, INK_DIM));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if let Some(action) = apply_cancel_bar(ui, self.tracking_revert.is_some()) {
                        match action {
                            ConfirmAction::Apply => {
                                self.tracking_revert = None;
                                self.show_toast("Sensor settings applied.", false);
                            }
                            ConfirmAction::Cancel => {
                                if let Some(rev) = self.tracking_revert.take() {
                                    let lr_changed = self.draft.long_range != rev.long_range;
                                    self.draft.motion_sync = rev.motion_sync;
                                    self.draft.angle_snapping = rev.angle_snapping;
                                    self.draft.ripple_control = rev.ripple_control;
                                    self.draft.long_range = rev.long_range;
                                    self.push_tracking_now();
                                    if lr_changed {
                                        self.send(UiCommand::SetLongRange(rev.long_range));
                                    }
                                    self.show_toast("Sensor settings reverted.", false);
                                }
                            }
                        }
                    }
                });
            });
            ui.add_space(3.0);

            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                ui.columns(2, |cols| {
                    let mut ms = self.draft.motion_sync;
                    if sensor_tuning_tile(
                        &mut cols[0],
                        "Motion Sync",
                        "Syncs reads with USB polling (~0.25-1 ms). Battery: minimal.",
                        &mut ms,
                    ) {
                        self.capture_tracking_revert();
                        self.draft.motion_sync = ms;
                        self.push_tracking_now();
                    }

                    let mut ang = self.draft.angle_snapping;
                    if sensor_tuning_tile(
                        &mut cols[1],
                        "Angle Snapping / Straight-Line Assist",
                        "Pulls near-axis lines straight (off for FPS). Battery: none.",
                        &mut ang,
                    ) {
                        self.capture_tracking_revert();
                        self.draft.angle_snapping = ang;
                        self.push_tracking_now();
                    }
                });
            });
            ui.add_space(4.0);
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                ui.columns(2, |cols| {
                    let mut rip = self.draft.ripple_control;
                    if sensor_tuning_tile(
                        &mut cols[0],
                        "Ripple Control / Jitter Smoothing",
                        "Smooths micro-jitter at 3,200+ DPI. Battery: none.",
                        &mut rip,
                    ) {
                        self.capture_tracking_revert();
                        self.draft.ripple_control = rip;
                        self.push_tracking_now();
                    }

                    let mut lr = self.draft.long_range;
                    if sensor_tuning_tile(
                        &mut cols[1],
                        "Long Range / Stronger Signal",
                        "Boosts RF near Wi-Fi / USB 3.0. Battery: slight drain.",
                        &mut lr,
                    ) {
                        self.capture_tracking_revert();
                        self.draft.long_range = lr;
                        self.send(UiCommand::SetLongRange(lr));
                    }
                });
            });
        })
    }

    // =========================================================================
    // Page 3: Buttons (Interactive Blueprint Map + 2×3 Assignment Grid)
    // =========================================================================
    fn ui_buttons(&mut self, ui: &mut Ui) {
        let _ = self.ui_buttons_measured(ui);
    }

    fn ui_buttons_measured(&mut self, ui: &mut Ui) -> (Rect, Rect) {
        let online = self.snap.receiver_connected && self.snap.mouse_online;
        if !online {
            asleep_notice(ui, self.snap.receiver_connected);
            ui.add_space(14.0);
        }

        let mut left_rect = Rect::NOTHING;
        let mut right_rect = Rect::NOTHING;
        let gap = 16.0_f32;
        let avail = ui.available_width();

        ui.add_enabled_ui(online, |ui| {
            if avail >= 680.0 {
                let left_w = ((avail - gap) * 0.41).floor().max(260.0);
                let right_w = (avail - gap - left_w).floor().max(320.0);
                let min_h = self.cached_row_h("buttons_row");
                let mut nat_l = 0.0_f32;
                let mut nat_r = 0.0_f32;

                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.allocate_ui_with_layout(
                        vec2(left_w, 0.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_min_width(left_w);
                            ui.set_max_width(left_w);
                            (left_rect, nat_l) = self.ui_buttons_map_card(ui, online, min_h);
                        },
                    );
                    ui.add_space(gap);
                    ui.allocate_ui_with_layout(
                        vec2(right_w, 0.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_min_width(right_w);
                            ui.set_max_width(right_w);
                            (right_rect, nat_r) = self.ui_buttons_grid_card(ui, min_h);
                        },
                    );
                });
                self.sync_row_height(ui.ctx(), "buttons_row", nat_l, nat_r);
            } else {
                (left_rect, _) = self.ui_buttons_map_card(ui, online, 0.0);
                ui.add_space(14.0);
                (right_rect, _) = self.ui_buttons_grid_card(ui, 0.0);
            }
        });

        (left_rect, right_rect)
    }

    fn ui_buttons_map_card(&mut self, ui: &mut Ui, online: bool, min_inner_h: f32) -> (Rect, f32) {
        const PIN_COORDS: [(f32, f32, &str); 6] = [
            (-0.46, 0.16, "Primary front left"),
            (0.46, 0.16, "Primary front right"),
            (0.0, 0.240, "Scroll wheel press"),
            (-0.98, 0.455, "Left thumb rear"),
            (-0.98, 0.382, "Left thumb front"),
            (0.0, 0.381, "Below scroll wheel"),
        ];

        panel_card_equal(ui, min_inner_h, |ui| {
            ui.horizontal(|ui| {
                ui.label(txt_med("AJ139 PRO 4K", 10.5, INK_DIM));
            });
            ui.add_space(12.0);

            let inner_stage_h = if min_inner_h > 0.0 {
                (min_inner_h - 68.0).max(356.0)
            } else {
                356.0
            };
            Frame::NONE
                .fill(BG_STAGE)
                .stroke(Stroke::new(1.0_f32, BORDER_HAIR))
                .corner_radius(CornerRadius::same(11))
                .inner_margin(Margin::symmetric(12, 16))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.set_min_height(inner_stage_h);
                    let top_pad = ((inner_stage_h - 356.0).max(0.0) * 0.5).floor();
                    if top_pad > 0.0 {
                        ui.add_space(top_pad);
                    }
                    ui.vertical_centered(|ui| {
                        let (stage, _) =
                            ui.allocate_exact_size(vec2(230.0, 310.0), Sense::hover());
                        let active_idx = self.draft.dpi_active.min(5) as usize;
                        let rgb = self.draft.dpi_stages[active_idx].color;
                        let t_anim = self.anim_clock.elapsed().as_secs_f32();
                        let (map_col, map_glow) = if self.snap.charging {
                            (ALERT_RED, 0.96)
                        } else {
                            (
                                Color32::from_rgb(rgb[0], rgb[1], rgb[2]),
                                self.mouse_led_live_level(t_anim),
                            )
                        };
                        logo::draw_aj139_blueprint(
                            ui.painter(),
                            stage,
                            Some(map_col),
                            map_glow,
                            online,
                        );

                        // Interactive numbered callout pins
                        for (i, &(nx, ny, _)) in PIN_COORDS.iter().enumerate() {
                            let pos = logo::aj139_pin_pos(stage, nx, ny);
                            let selected = self.active_button_pin == i;
                            let r = if selected { 12.5 } else { 10.5 };
                            let hit = Rect::from_center_size(pos, vec2(28.0, 28.0));
                            let resp = ui.interact(
                                hit,
                                ui.id().with(("btn_map_pin", i)),
                                Sense::click(),
                            );
                            let p = ui.painter();
                            if selected {
                                p.circle_filled(pos, 17.0, Color32::from_white_alpha(34));
                                p.circle_filled(pos, r, INK_PURE);
                                p.text(
                                    pos,
                                    egui::Align2::CENTER_CENTER,
                                    (i + 1).to_string(),
                                    font_semi(11.5),
                                    INK_ON_LIGHT,
                                );
                            } else {
                                p.circle_filled(pos, r, Color32::from_rgb(20, 20, 25));
                                p.circle_stroke(
                                    pos,
                                    r,
                                    Stroke::new(
                                        1.4_f32,
                                        if resp.hovered() {
                                            INK_PURE
                                        } else {
                                            BORDER_STRONG
                                        },
                                    ),
                                );
                                p.text(
                                    pos,
                                    egui::Align2::CENTER_CENTER,
                                    (i + 1).to_string(),
                                    font_semi(11.0),
                                    INK_HIGH,
                                );
                            }
                            if resp.on_hover_text(FRIENDLY_BUTTON_NAMES[i]).clicked() {
                                self.active_button_pin = i;
                            }
                        }

                        ui.add_space(10.0);
                        let pin = self.active_button_pin.min(5);
                        ui.label(txt_semi(
                            format!("0{}  ·  {}", pin + 1, FRIENDLY_BUTTON_NAMES[pin]),
                            13.0,
                            INK_PURE,
                        ));
                        ui.label(txt_reg(PIN_COORDS[pin].2, 11.2, INK_DIM));
                    });
                });
        })
    }

    fn ui_buttons_grid_card(&mut self, ui: &mut Ui, min_inner_h: f32) -> (Rect, f32) {
        const PIN_LOCS: [&str; 6] = [
            "Primary front left",
            "Primary front right",
            "Scroll wheel press",
            "Left thumb rear",
            "Left thumb front",
            "Below scroll wheel",
        ];

        panel_card_equal(ui, min_inner_h, |ui| {
            ui.horizontal(|ui| {
                ui.label(txt_med("BUTTON ASSIGNMENTS", 10.5, INK_DIM));
            });
            ui.add_space(12.0);

            let left_count = self
                .draft
                .buttons
                .iter()
                .filter(|b| **b == ButtonAction::LEFT)
                .count();

            for row in 0..3 {
                if row > 0 {
                    ui.add_space(12.0);
                }
                ui.scope(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    ui.columns(2, |cols| {
                        for side in 0..2 {
                            let i = row * 2 + side;
                            let cur = self.draft.buttons[i];
                            let selected_pin = self.active_button_pin == i;
                            let card_ui = &mut cols[side];
                            let resp = Frame::NONE
                                .fill(if selected_pin {
                                    Color32::from_rgb(22, 22, 29)
                                } else {
                                    BG_STAGE
                                })
                                .stroke(Stroke::new(
                                    if selected_pin { 1.4_f32 } else { 1.0_f32 },
                                    if selected_pin {
                                        Color32::from_white_alpha(175)
                                    } else {
                                        BORDER_HAIR
                                    },
                                ))
                                .corner_radius(CornerRadius::same(11))
                                .inner_margin(Margin::same(13))
                                .show(card_ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    let hdr = ui
                                        .horizontal(|ui| {
                                            let (br, _) = ui.allocate_exact_size(
                                                vec2(20.0, 20.0),
                                                Sense::hover(),
                                            );
                                            ui.painter().circle_filled(
                                                br.center(),
                                                10.0,
                                                if selected_pin { INK_PURE } else { BG_HOVER },
                                            );
                                            ui.painter().text(
                                                br.center(),
                                                egui::Align2::CENTER_CENTER,
                                                (i + 1).to_string(),
                                                font_semi(10.5),
                                                if selected_pin {
                                                    INK_ON_LIGHT
                                                } else {
                                                    INK_HIGH
                                                },
                                            );
                                            ui.add_space(6.0);
                                            ui.label(txt_semi(
                                                FRIENDLY_BUTTON_NAMES[i],
                                                12.8,
                                                INK_PURE,
                                            ));
                                            if i == 0 && cur == ButtonAction::LEFT {
                                                ui.with_layout(
                                                    Layout::right_to_left(Align::Center),
                                                    |ui| {
                                                        Frame::NONE
                                                            .fill(BG_TRACK)
                                                            .corner_radius(CornerRadius::same(6))
                                                            .inner_margin(Margin::symmetric(6, 2))
                                                            .show(ui, |ui| {
                                                                ui.label(txt_med(
                                                                    "Protected", 9.4, INK_MID,
                                                                ));
                                                            });
                                                    },
                                                );
                                            }
                                        })
                                        .response;
                                    if hdr
                                        .interact(Sense::click())
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        self.active_button_pin = i;
                                    }
                                    ui.add_space(10.0);

                                    let mut next = cur;
                                    egui::ComboBox::from_id_salt(format!("btn_{i}"))
                                        .width(ui.available_width())
                                        .selected_text(friendly_action(cur))
                                        .show_ui(ui, |ui| {
                                            for &(preset, _) in ButtonAction::PRESETS {
                                                let blocked = cur == ButtonAction::LEFT
                                                    && preset != ButtonAction::LEFT
                                                    && left_count <= 1;
                                                ui.add_enabled_ui(!blocked, |ui| {
                                                    ui.selectable_value(
                                                        &mut next,
                                                        preset,
                                                        friendly_action(preset),
                                                    );
                                                });
                                            }
                                        });
                                    if next != cur {
                                        self.active_button_pin = i;
                                        self.commit_other_reverts(None);
                                        self.draft.buttons[i] = next;
                                        self.send(UiCommand::SetButton {
                                            index: i,
                                            action: next,
                                        });
                                    }

                                    ui.add_space(7.0);
                                    ui.label(txt_reg(PIN_LOCS[i], 10.6, INK_DIM));
                                })
                                .response;

                            if !selected_pin && card_ui.rect_contains_pointer(resp.rect) {
                                card_ui.painter().rect_stroke(
                                    resp.rect,
                                    CornerRadius::same(11),
                                    Stroke::new(1.0_f32, BORDER_STRONG),
                                    StrokeKind::Inside,
                                );
                            }
                        }
                    });
                });
            }

            ui.add_space(14.0);
            hairline(ui);
            ui.add_space(10.0);
            ui.label(txt_reg(
                "One Left Click binding is always protected so you can never lock yourself out of clicking.",
                11.0,
                INK_DIM,
            ));
        })
    }

    // =========================================================================
    // Page 4: System (Option B Equal-Height 2-Column Health & Maintenance Bento)
    // =========================================================================
    fn ui_system(&mut self, ui: &mut Ui) {
        let _ = self.ui_system_measured(ui);
    }

    fn ui_system_measured(&mut self, ui: &mut Ui) -> (Rect, Rect) {
        let online = self.snap.receiver_connected && self.snap.mouse_online;
        let mut left_rect = Rect::NOTHING;
        let mut right_rect = Rect::NOTHING;
        let gap = 16.0_f32;
        let avail = ui.available_width();

        if avail >= 680.0 {
            let col_w = ((avail - gap) * 0.5).floor();
            let min_h = self.cached_row_h("system_row");
            let card_mins = [
                self.cached_row_h("sys_c1"),
                self.cached_row_h("sys_c2"),
                self.cached_row_h("sys_c3"),
                self.cached_row_h("sys_c4"),
            ];
            let mut nat_l = 0.0_f32;
            let mut nat_r = 0.0_f32;
            let mut l_cards = [0.0_f32; 4];
            let mut r_cards = [0.0_f32; 4];

            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.allocate_ui_with_layout(
                    vec2(col_w, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_min_width(col_w);
                        ui.set_max_width(col_w);
                        (left_rect, nat_l, l_cards) =
                            self.ui_system_stability_card(ui, online, min_h, card_mins);
                    },
                );
                ui.add_space(gap);
                ui.allocate_ui_with_layout(
                    vec2(col_w, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_min_width(col_w);
                        ui.set_max_width(col_w);
                        (right_rect, nat_r, r_cards) =
                            self.ui_system_maintenance_card(ui, online, min_h, card_mins);
                    },
                );
            });
            for (i, key) in ["sys_c1", "sys_c2", "sys_c3", "sys_c4"].iter().enumerate() {
                self.sync_row_height(ui.ctx(), key, l_cards[i], r_cards[i]);
            }
            self.sync_row_height(ui.ctx(), "system_row", nat_l, nat_r);
        } else {
            (left_rect, _, _) = self.ui_system_stability_card(ui, online, 0.0, [0.0; 4]);
            ui.add_space(14.0);
            (right_rect, _, _) = self.ui_system_maintenance_card(ui, online, 0.0, [0.0; 4]);
        }

        ui.add_space(12.0);
        self.ui_system_windows_pointer_card(ui);

        (left_rect, right_rect)
    }

    fn ui_about_modal(&mut self, ctx: &egui::Context) {
        if !self.about_open {
            return;
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.about_open = false;
            return;
        }

        let t = self
            .about_opened_at
            .map(|o| (o.elapsed().as_secs_f32() / 0.14).clamp(0.0, 1.0))
            .unwrap_or(1.0);
        if t < 1.0 {
            ctx.request_repaint();
        }
        let ease = ease_out_cubic(t);
        let screen = ctx.screen_rect();

        // Invisible full-window click catcher strictly BELOW the modal card (Order::Middle < Foreground)
        // so opening About never darkens the UI and clicks inside the modal are never swallowed.
        let mut close_clicked = false;
        egui::Area::new(egui::Id::new("firmx_about_backdrop"))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let resp = ui.allocate_exact_size(screen.size(), Sense::click()).1;
                if resp.clicked() {
                    close_clicked = true;
                }
            });

        let dfw = self
            .snap
            .dongle_identity
            .as_ref()
            .or(self.snap.identity.as_ref())
            .map(|i| i.dongle_fw_string())
            .unwrap_or_else(|| "--".into());
        let mfw = self.snap.mouse_fw.as_deref().unwrap_or("--").to_string();
        let state = self.update_state.clone();
        let slide_y = (1.0 - ease) * 10.0;
        let card_w = 430.0_f32.min((screen.width() - 40.0).max(320.0));

        egui::Area::new(egui::Id::new("firmx_about_modal"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, vec2(0.0, slide_y))
            .show(ctx, |ui| {
                Frame::NONE
                    .fill(BG_CARD)
                    .stroke(Stroke::new(1.0_f32, BORDER_STRONG))
                    .corner_radius(CornerRadius::same(16))
                    .inner_margin(Margin::same(20))
                    .shadow(egui::Shadow {
                        offset: [0, 14],
                        blur: 36,
                        spread: 0,
                        color: Color32::from_black_alpha(190),
                    })
                    .show(ui, |ui| {
                        ui.set_width(card_w - 44.0);

                        // Header: logo + name + version pill + close button
                        ui.horizontal(|ui| {
                            let (badge_rect, _) =
                                ui.allocate_exact_size(vec2(44.0, 44.0), Sense::hover());
                            logo::draw_firmx_logo_badge(ui.painter(), badge_rect, None, 0.0);
                            ui.add_space(10.0);
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 3.0;
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    ui.label(txt_semi("FirmX", 17.5, INK_PURE));
                                    Frame::NONE
                                        .fill(BG_TRACK)
                                        .stroke(Stroke::new(1.0_f32, BORDER_SUB))
                                        .corner_radius(CornerRadius::same(6))
                                        .inner_margin(Margin::symmetric(8, 2))
                                        .show(ui, |ui| {
                                            ui.label(txt_med(APP_VERSION, 10.4, INK_HIGH));
                                        });
                                });
                                ui.label(txt_reg(
                                    "AJ139 Pro 4K · Studio Pro WHG03P · RobX Audio",
                                    11.4,
                                    INK_MID,
                                ));
                            });
                            ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
                                let (xr, xresp) =
                                    ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
                                if xresp.hovered() {
                                    ui.painter().rect_filled(
                                        xr,
                                        CornerRadius::same(6),
                                        BG_HOVER,
                                    );
                                }
                                let xc = xr.center();
                                let xcol = if xresp.hovered() { INK_PURE } else { INK_DIM };
                                ui.painter().line_segment(
                                    [pos2(xc.x - 4.0, xc.y - 4.0), pos2(xc.x + 4.0, xc.y + 4.0)],
                                    Stroke::new(1.4_f32, xcol),
                                );
                                ui.painter().line_segment(
                                    [pos2(xc.x + 4.0, xc.y - 4.0), pos2(xc.x - 4.0, xc.y + 4.0)],
                                    Stroke::new(1.4_f32, xcol),
                                );
                                if xresp
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    close_clicked = true;
                                }
                            });
                        });

                        ui.add_space(16.0);
                        let (div_r, _) =
                            ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
                        ui.painter().line_segment(
                            [div_r.left_center(), div_r.right_center()],
                            Stroke::new(1.0_f32, BORDER_HAIR),
                        );
                        ui.add_space(14.0);

                        // Updates section
                        inset_system_card(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(txt_med("SOFTWARE UPDATES", 10.2, INK_DIM));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    match &state {
                                        UpdateState::Idle => {}
                                        UpdateState::Checking => {
                                            status_badge_neutral(ui, "Checking...");
                                        }
                                        UpdateState::UpToDate { .. } => {
                                            status_badge_pill(ui, "Up to date", true);
                                        }
                                        UpdateState::Available { .. } => {
                                            status_badge_pill(ui, "Update available", false);
                                        }
                                        UpdateState::NoReleases => {
                                            status_badge_neutral(ui, "No releases");
                                        }
                                        UpdateState::Error(_) => {
                                            status_badge_pill(ui, "Check failed", false);
                                        }
                                    }
                                });
                            });
                            ui.add_space(6.0);
                            let sub = match &state {
                                UpdateState::Idle => {
                                    format!("Installed version {APP_VERSION}. Check GitHub for newer releases.")
                                }
                                UpdateState::Checking => {
                                    "Checking github.com/robroid/FirmX/releases...".to_string()
                                }
                                UpdateState::UpToDate { latest } => {
                                    format!("You're running the latest release ({latest}).")
                                }
                                UpdateState::Available {
                                    latest, asset_name, ..
                                } => match asset_name {
                                    Some(asset) => {
                                        format!("{latest} is available (you have {APP_VERSION}).\nInstaller: {asset}")
                                    }
                                    None => {
                                        format!("{latest} is available (you have {APP_VERSION}).")
                                    }
                                },
                                UpdateState::NoReleases => {
                                    "No public GitHub release has been published yet.".to_string()
                                }
                                UpdateState::Error(msg) => msg.clone(),
                            };
                            ui.label(txt_reg(sub, 11.4, INK_MID));
                            ui.add_space(12.0);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                match &state {
                                    UpdateState::Available { latest, url, .. } => {
                                        if primary_button(
                                            ui,
                                            &format!("Get {latest}"),
                                            vec2(108.0, 28.0),
                                        )
                                        .on_hover_text("Open this release on GitHub to download")
                                        .clicked()
                                        {
                                            self.send(UiCommand::OpenReleasePage(url.clone()));
                                        }
                                        if outline_button(ui, "Recheck", vec2(78.0, 28.0)).clicked()
                                        {
                                            self.send(UiCommand::CheckForUpdates {
                                                from_tray: false,
                                            });
                                        }
                                    }
                                    UpdateState::Checking => {
                                        ui.add_enabled_ui(false, |ui| {
                                            let _ = outline_button(
                                                ui,
                                                "Checking...",
                                                vec2(128.0, 28.0),
                                            );
                                        });
                                    }
                                    _ => {
                                        if outline_button(
                                            ui,
                                            "Check for updates",
                                            vec2(132.0, 28.0),
                                        )
                                        .clicked()
                                        {
                                            self.send(UiCommand::CheckForUpdates {
                                                from_tray: false,
                                            });
                                        }
                                    }
                                }
                            });
                        });

                        ui.add_space(10.0);

                        // Compact hardware + repo details
                        inset_system_card(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 6.0;
                            ui.horizontal(|ui| {
                                ui.label(txt_reg("Mouse firmware", 11.2, INK_DIM));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(txt_med(&mfw, 11.4, INK_HIGH));
                                });
                            });
                            ui.horizontal(|ui| {
                                ui.label(txt_reg("Receiver firmware", 11.2, INK_DIM));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(txt_med(&dfw, 11.4, INK_HIGH));
                                });
                            });
                            ui.horizontal(|ui| {
                                ui.label(txt_reg("Created by", 11.2, INK_DIM));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(txt_med("robroid", 11.2, INK_HIGH));
                                });
                            });
                            ui.horizontal(|ui| {
                                ui.label(txt_reg("Source code", 11.2, INK_DIM));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(txt_med("github.com/robroid/FirmX", 11.2, INK_HIGH));
                                });
                            });
                        });

                        ui.add_space(14.0);

                        // Modal footer
                        ui.horizontal(|ui| {
                            if outline_button(ui, "GitHub", vec2(80.0, 28.0))
                                .on_hover_text("Open github.com/robroid/FirmX in your browser")
                                .clicked()
                            {
                                self.send(UiCommand::OpenGitHubRepo);
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if outline_button(ui, "Close", vec2(74.0, 28.0)).clicked() {
                                    close_clicked = true;
                                }
                            });
                        });
                    });
            });

        if close_clicked {
            self.about_open = false;
        }
    }

    fn ui_hotkeys_modal(&mut self, ctx: &egui::Context) {
        if !self.hotkeys_open {
            self.hotkey_capture_key = None;
            return;
        }
        // Handle live key capture before checking Escape-to-close!
        if let Some(cap_key) = self.hotkey_capture_key.clone() {
            let mut captured: Option<crate::audio_dsp::HotkeyBinding> = None;
            let mut cancelled = false;
            ctx.input(|i| {
                if i.key_pressed(egui::Key::Escape) {
                    cancelled = true;
                    return;
                }
                let ctrl = i.modifiers.ctrl || i.modifiers.command;
                let alt = i.modifiers.alt;
                let shift = i.modifiers.shift;
                if !(ctrl || alt || shift) {
                    return;
                }
                for ev in &i.events {
                    if let egui::Event::Key {
                        key,
                        pressed: true,
                        repeat: false,
                        ..
                    } = *ev
                    {
                        if let Some(vk) = egui_key_to_win32_vk(key) {
                            captured = Some(crate::audio_dsp::HotkeyBinding {
                                ctrl,
                                alt,
                                shift,
                                win: false,
                                vk,
                                notify: true,
                            });
                            break;
                        }
                    }
                }
            });
            if cancelled {
                self.hotkey_capture_key = None;
            } else if let Some(binding) = captured {
                self.hotkey_capture_key = None;
                let prev_notify = self.hs_draft.hotkey_for(&cap_key).notify;
                let binding = crate::audio_dsp::HotkeyBinding {
                    notify: prev_notify,
                    ..binding
                };
                self.hs_draft.hotkeys.insert(cap_key.clone(), binding);
                self.send_hs(HeadsetCommand::SetHotkeyBinding {
                    key: cap_key,
                    binding,
                });
            }
        } else if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.hotkeys_open = false;
            return;
        }

        let t = self
            .hotkeys_opened_at
            .map(|o| (o.elapsed().as_secs_f32() / 0.14).clamp(0.0, 1.0))
            .unwrap_or(1.0);
        if t < 1.0 {
            ctx.request_repaint();
        }
        let ease = ease_out_cubic(t);
        let screen = ctx.screen_rect();

        let mut close_clicked = false;
        egui::Area::new(egui::Id::new("firmx_hotkeys_backdrop"))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let resp = ui.allocate_exact_size(screen.size(), Sense::click()).1;
                if resp.clicked() {
                    if self.hotkey_capture_key.is_some() {
                        self.hotkey_capture_key = None;
                    } else {
                        close_clicked = true;
                    }
                }
            });

        let conflicts = self
            .tray
            .as_ref()
            .map(|tr| tr.hotkey_conflicts())
            .unwrap_or_default();
        let slide_y = (1.0 - ease) * 10.0;
        let card_w = 516.0_f32.min((screen.width() - 40.0).max(360.0));
        let mut next_capture: Option<String> = self.hotkey_capture_key.clone();
        let mut reset_defaults = false;

        egui::Area::new(egui::Id::new("firmx_hotkeys_modal"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, vec2(0.0, slide_y))
            .show(ctx, |ui| {
                Frame::NONE
                    .fill(BG_CARD)
                    .stroke(Stroke::new(1.0_f32, BORDER_STRONG))
                    .corner_radius(CornerRadius::same(16))
                    .inner_margin(Margin::same(20))
                    .shadow(egui::Shadow {
                        offset: [0, 14],
                        blur: 36,
                        spread: 0,
                        color: Color32::from_black_alpha(190),
                    })
                    .show(ui, |ui| {
                        ui.set_width(card_w - 44.0);

                        // Header
                        ui.horizontal(|ui| {
                            let (badge_rect, _) =
                                ui.allocate_exact_size(vec2(40.0, 40.0), Sense::hover());
                            ui.painter().rect_filled(badge_rect, CornerRadius::same(10), BG_TRACK);
                            ui.painter().rect_stroke(
                                badge_rect,
                                CornerRadius::same(10),
                                Stroke::new(1.0_f32, BORDER_STRONG),
                                StrokeKind::Inside,
                            );
                            draw_icon_keyboard(ui.painter(), badge_rect.center(), INK_PURE);
                            ui.add_space(10.0);
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 2.0;
                                ui.label(txt_semi("Global Hotkeys", 16.5, INK_PURE));
                                ui.label(txt_reg(
                                    "Click any shortcut to rebind · checks FirmX, Win11 & other apps",
                                    10.8,
                                    INK_MID,
                                ));
                            });
                            ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
                                let (xr, xresp) =
                                    ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
                                if xresp.hovered() {
                                    ui.painter().rect_filled(
                                        xr,
                                        CornerRadius::same(6),
                                        BG_HOVER,
                                    );
                                }
                                let xc = xr.center();
                                let xcol = if xresp.hovered() { INK_PURE } else { INK_DIM };
                                ui.painter().line_segment(
                                    [pos2(xc.x - 4.0, xc.y - 4.0), pos2(xc.x + 4.0, xc.y + 4.0)],
                                    Stroke::new(1.4_f32, xcol),
                                );
                                ui.painter().line_segment(
                                    [pos2(xc.x + 4.0, xc.y - 4.0), pos2(xc.x - 4.0, xc.y + 4.0)],
                                    Stroke::new(1.4_f32, xcol),
                                );
                                if xresp
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    close_clicked = true;
                                }
                            });
                        });

                        ui.add_space(10.0);
                        for group_name in ["ROBX AUDIO", "AJ139 PRO 4K MOUSE", "HEADPHONES & SYSTEM"] {
                            inset_system_card(ui, |ui| {
                                ui.label(txt_med(group_name, 9.8, INK_DIM));
                                ui.add_space(5.0);
                                let mut row_i = 0usize;
                                for spec in crate::audio_dsp::HOTKEY_SPECS
                                    .iter()
                                    .filter(|s| s.group == group_name)
                                {
                                    if row_i > 0 {
                                        let (dr, _) = ui.allocate_exact_size(
                                            vec2(ui.available_width(), 4.0),
                                            Sense::hover(),
                                        );
                                        ui.painter().line_segment(
                                            [pos2(dr.left(), dr.center().y), pos2(dr.right(), dr.center().y)],
                                            Stroke::new(1.0_f32, BORDER_HAIR),
                                        );
                                    }
                                    row_i += 1;
                                    let capturing = next_capture.as_deref() == Some(spec.key);
                                    let bind = self.hs_draft.hotkey_for(spec.key);
                                    let conflict = conflicts.get(spec.key);
                                    ui.allocate_ui_with_layout(
                                        vec2(ui.available_width(), 24.0),
                                        Layout::left_to_right(Align::Center),
                                        |ui| {
                                            ui.set_min_height(24.0);
                                            ui.label(txt_reg(spec.label, 11.2, INK_HIGH));
                                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                ui.spacing_mut().item_spacing.x = 6.0;
                                                // Per-hotkey notification bell toggle (centered cleanly)
                                                let (br, bresp) = ui.allocate_exact_size(
                                                    vec2(22.0, 22.0),
                                                    Sense::click(),
                                                );
                                                let bhov = bresp.hovered();
                                                if bhov {
                                                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                                }
                                                let b_fill = if bind.notify {
                                                    Color32::from_white_alpha(if bhov { 28 } else { 18 })
                                                } else if bhov {
                                                    BG_HOVER
                                                } else {
                                                    BG_VOID
                                                };
                                                let b_stroke = if bind.notify {
                                                    BORDER_SUB
                                                } else {
                                                    BORDER_HAIR
                                                };
                                                ui.painter().rect_filled(br, CornerRadius::same(6), b_fill);
                                                ui.painter().rect_stroke(
                                                    br,
                                                    CornerRadius::same(6),
                                                    Stroke::new(0.9_f32, b_stroke),
                                                    StrokeKind::Inside,
                                                );
                                                draw_icon_bell(
                                                    ui.painter(),
                                                    br.center(),
                                                    if bind.notify { INK_PURE } else { INK_DIM },
                                                    !bind.notify,
                                                );
                                                let b_tip = if bind.notify {
                                                    "Notification ON (click to silence this hotkey)"
                                                } else {
                                                    "Notification OFF (click to notify when pressed)"
                                                };
                                                if bresp.on_hover_text(b_tip).clicked() {
                                                    let updated = crate::audio_dsp::HotkeyBinding {
                                                        notify: !bind.notify,
                                                        ..bind
                                                    };
                                                    self.hs_draft
                                                        .hotkeys
                                                        .insert(spec.key.to_string(), updated);
                                                    self.send_hs(HeadsetCommand::SetHotkeyBinding {
                                                        key: spec.key.to_string(),
                                                        binding: updated,
                                                    });
                                                }
                                                let parts = bind.display_parts();
                                                let pill_label = if capturing {
                                                    "Press keys...".to_string()
                                                } else {
                                                    parts.join(" + ")
                                                };
                                                let pill_w = if capturing {
                                                    96.0
                                                } else {
                                                    (pill_label.len() as f32 * 6.4 + 18.0).clamp(86.0, 152.0)
                                                };
                                                let (pr, presp) = ui.allocate_exact_size(
                                                    vec2(pill_w, 22.0),
                                                    Sense::click(),
                                                );
                                                let phov = presp.hovered();
                                                if phov {
                                                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                                }
                                                let fill = if capturing {
                                                    INK_PURE
                                                } else if phov {
                                                    BG_HOVER
                                                } else {
                                                    BG_TRACK
                                                };
                                                let stroke = if capturing {
                                                    INK_PURE
                                                } else if conflict.is_some() {
                                                    ALERT_RED
                                                } else if phov {
                                                    INK_HIGH
                                                } else {
                                                    BORDER_STRONG
                                                };
                                                ui.painter().rect_filled(pr, CornerRadius::same(6), fill);
                                                ui.painter().rect_stroke(
                                                    pr,
                                                    CornerRadius::same(6),
                                                    Stroke::new(1.0_f32, stroke),
                                                    StrokeKind::Inside,
                                                );
                                                ui.painter().text(
                                                    pr.center(),
                                                    egui::Align2::CENTER_CENTER,
                                                    pill_label,
                                                    font_semi(9.6),
                                                    if capturing { INK_ON_LIGHT } else { INK_PURE },
                                                );
                                                let tip = if capturing {
                                                    "Press Ctrl/Alt/Shift + key to bind (Esc cancels)".to_string()
                                                } else {
                                                    format!("Click to change (default: {})", spec.default.display_string())
                                                };
                                                if presp.on_hover_text(tip).clicked() {
                                                    next_capture = if capturing {
                                                        None
                                                    } else {
                                                        Some(spec.key.to_string())
                                                    };
                                                }
                                                if let Some(cf) = conflict {
                                                    let (tag, tip_cf) = match cf {
                                                        crate::tray::HotkeyConflict::Duplicate(other) => (
                                                            "DUP",
                                                            format!("Duplicate shortcut with '{other}' inside FirmX"),
                                                        ),
                                                        crate::tray::HotkeyConflict::Win11Reserved => (
                                                            "WIN11",
                                                            "Conflicts with a reserved Windows 11 system shortcut".to_string(),
                                                        ),
                                                        crate::tray::HotkeyConflict::TakenByApp => (
                                                            "IN USE",
                                                            "Already registered by another running app (e.g. Discord/NVIDIA/browser)".to_string(),
                                                        ),
                                                    };
                                                    let cr_w = if tag.len() >= 6 { 42.0 } else { 36.0 };
                                                    let (cr, cresp) = ui.allocate_exact_size(vec2(cr_w, 16.0), Sense::hover());
                                                    ui.painter().rect_filled(cr, CornerRadius::same(4), ALERT_RED.gamma_multiply(0.18));
                                                    ui.painter().rect_stroke(cr, CornerRadius::same(4), Stroke::new(0.8_f32, ALERT_RED.gamma_multiply(0.8)), StrokeKind::Inside);
                                                    ui.painter().text(cr.center(), egui::Align2::CENTER_CENTER, tag, font_semi(7.8), ALERT_RED);
                                                    let _ = cresp.on_hover_text(tip_cf);
                                                } else if let Some(warn) = bind.common_app_warning() {
                                                    let amber = Color32::from_rgb(245, 190, 88);
                                                    let (wr, wresp) = ui.allocate_exact_size(vec2(38.0, 16.0), Sense::hover());
                                                    ui.painter().rect_filled(wr, CornerRadius::same(4), amber.gamma_multiply(0.14));
                                                    ui.painter().rect_stroke(wr, CornerRadius::same(4), Stroke::new(0.8_f32, amber.gamma_multiply(0.65)), StrokeKind::Inside);
                                                    ui.painter().text(wr.center(), egui::Align2::CENTER_CENTER, "CLASH", font_semi(7.4), amber);
                                                    let _ = wresp.on_hover_text(warn);
                                                }
                                            });
                                        },
                                    );
                                }
                            });
                            ui.add_space(6.0);
                        }

                        if !conflicts.is_empty() {
                            ui.label(txt_reg(
                                format!(
                                    "{} shortcut conflict(s) detected. Click any highlighted pill to rebind.",
                                    conflicts.len()
                                ),
                                10.2,
                                ALERT_RED,
                            ));
                            ui.add_space(6.0);
                        }

                        ui.add_space(4.0);
                        ui.allocate_ui_with_layout(
                            vec2(ui.available_width(), 30.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.set_min_height(30.0);
                                let mut hk_on = self.hs_draft.global_hotkeys_enabled;
                                if pill_toggle_sm(ui, &mut hk_on).changed() {
                                    self.hs_draft.global_hotkeys_enabled = hk_on;
                                    self.send_hs(HeadsetCommand::SetGlobalHotkeysEnabled(hk_on));
                                }
                                ui.add_space(7.0);
                                ui.label(txt_med(
                                    if hk_on {
                                        "Global hotkeys active"
                                    } else {
                                        "Global hotkeys paused"
                                    },
                                    11.2,
                                    if hk_on { INK_PURE } else { INK_DIM },
                                ));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    if outline_button(ui, "Close", vec2(74.0, 28.0)).clicked() {
                                        close_clicked = true;
                                    }
                                    if outline_button(ui, "Reset Defaults", vec2(104.0, 28.0))
                                        .on_hover_text("Restore all 11 conflict-free default shortcuts")
                                        .clicked()
                                    {
                                        reset_defaults = true;
                                    }
                                });
                            },
                        );
                    });
            });

        self.hotkey_capture_key = next_capture;
        if reset_defaults {
            self.hotkey_capture_key = None;
            self.hs_draft.hotkeys = crate::audio_dsp::default_hotkey_bindings();
            self.send_hs(HeadsetCommand::ResetHotkeyBindings);
        }
        if close_clicked {
            self.hotkey_capture_key = None;
            self.hotkeys_open = false;
        }
    }

    fn build_overlay_preview_ev(&self, ov: crate::audio_dsp::OverlaySettings) -> crate::overlay::OverlayEvent {
        match self.overlay_test_idx % 4 {
            0 => crate::overlay::OverlayEvent {
                title: "Output Volume".to_string(),
                subtitle: "Studio Pro 2.4G".to_string(),
                badge: format!("{}%", self.hs_snap.render_vol_pct),
                progress: Some(self.hs_snap.render_vol_pct as f32 / 100.0),
                icon: crate::overlay::OverlayIcon::Speaker,
                dot_color: None,
                alert: false,
                settings: crate::audio_dsp::OverlaySettings { enabled: true, ..ov },
            },
            1 => crate::overlay::OverlayEvent {
                title: "Rob3D".to_string(),
                subtitle: self.hs_draft.surround_mode.short_label().to_string(),
                badge: if self.hs_draft.surround_mode == crate::audio_dsp::SurroundMode::Off {
                    "2.0".to_string()
                } else {
                    "7.1".to_string()
                },
                progress: None,
                icon: crate::overlay::OverlayIcon::Rob3D,
                dot_color: None,
                alert: false,
                settings: crate::audio_dsp::OverlaySettings { enabled: true, ..ov },
            },
            2 => crate::overlay::OverlayEvent {
                title: "Microphone".to_string(),
                subtitle: "Muted".to_string(),
                badge: "MUTE".to_string(),
                progress: None,
                icon: crate::overlay::OverlayIcon::MicMuted,
                dot_color: None,
                alert: true,
                settings: crate::audio_dsp::OverlaySettings { enabled: true, ..ov },
            },
            _ => {
                let st_idx = (self.draft.dpi_active as usize).min(self.draft.dpi_stages.len().saturating_sub(1));
                let st_rgb = self.draft.dpi_stages.get(st_idx).map(|d| d.color).unwrap_or([255, 255, 255]);
                let st_dpi = self.draft.dpi_stages.get(st_idx).map(|d| d.x).unwrap_or(16000);
                crate::overlay::OverlayEvent {
                    title: "AJ139 Pro 4K".to_string(),
                    subtitle: format!("DPI Stage {}", st_idx + 1),
                    badge: format!("{st_dpi}"),
                    progress: None,
                    icon: crate::overlay::OverlayIcon::Dpi,
                    dot_color: Some(st_rgb),
                    alert: false,
                    settings: crate::audio_dsp::OverlaySettings { enabled: true, ..ov },
                }
            }
        }
    }

    fn sync_overlay_pin(&mut self) {
        if self.overlay_open && self.overlay_pin_preview && self.hs_draft.overlay.enabled {
            let st_idx = (self.draft.dpi_active as usize).min(self.draft.dpi_stages.len().saturating_sub(1));
            let st_rgb = self.draft.dpi_stages.get(st_idx).map(|d| d.color).unwrap_or([255, 255, 255]);
            let st_dpi = self.draft.dpi_stages.get(st_idx).map(|d| d.x).unwrap_or(16000);
            crate::overlay::update_mouse_led_rgb(st_rgb);
            let sig = (
                self.hs_draft.overlay,
                self.overlay_test_idx % 4,
                self.hs_snap.render_vol_pct,
                self.hs_draft.surround_mode,
                st_dpi,
                st_rgb,
            );
            if self.overlay_last_pinned != Some(sig) {
                let ev = self.build_overlay_preview_ev(self.hs_draft.overlay);
                crate::overlay::set_pinned(Some(ev));
                self.overlay_last_pinned = Some(sig);
            }
        } else if self.overlay_last_pinned.is_some() {
            crate::overlay::set_pinned(None);
            self.overlay_last_pinned = None;
        }
    }

    fn ui_overlay_modal(&mut self, ctx: &egui::Context) {
        if !self.overlay_open {
            return;
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.overlay_open = false;
            return;
        }
        let t = self
            .overlay_opened_at
            .map(|o| (o.elapsed().as_secs_f32() / 0.14).clamp(0.0, 1.0))
            .unwrap_or(1.0);
        if t < 1.0 {
            ctx.request_repaint();
        }
        let ease = ease_out_cubic(t);
        let screen = ctx.screen_rect();
        let mut close_clicked = false;
        egui::Area::new(egui::Id::new("firmx_overlay_backdrop"))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                if ui.allocate_exact_size(screen.size(), Sense::click()).1.clicked() {
                    close_clicked = true;
                }
            });

        let slide_y = (1.0 - ease) * 10.0;
        let card_w = 560.0_f32.min((screen.width() - 40.0).max(380.0));
        let mut ov = self.hs_draft.overlay;
        let mut changed = false;
        let mut cycle_preview = false;
        let mut reset_defaults = false;

        egui::Area::new(egui::Id::new("firmx_overlay_modal"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, vec2(0.0, slide_y))
            .show(ctx, |ui| {
                Frame::NONE
                    .fill(BG_CARD)
                    .stroke(Stroke::new(1.0_f32, BORDER_STRONG))
                    .corner_radius(CornerRadius::same(16))
                    .inner_margin(Margin::same(22))
                    .shadow(egui::Shadow {
                        offset: [0, 14],
                        blur: 36,
                        spread: 0,
                        color: Color32::from_black_alpha(190),
                    })
                    .show(ui, |ui| {
                        ui.set_width(card_w - 44.0);
                        ui.horizontal(|ui| {
                            let (br, _) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::hover());
                            ui.painter().rect_filled(br, CornerRadius::same(10), BG_TRACK);
                            ui.painter().rect_stroke(br, CornerRadius::same(10), Stroke::new(1.0_f32, BORDER_STRONG), StrokeKind::Inside);
                            draw_icon_overlay(ui.painter(), br.center(), INK_PURE);
                            ui.add_space(10.0);
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 2.0;
                                ui.label(txt_semi("System Overlay", 16.5, INK_PURE));
                                ui.label(txt_reg(
                                    "Click-through always-on-top OSD for games & desktop",
                                    10.8,
                                    INK_MID,
                                ));
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 10.0;
                                let (xr, xresp) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
                                if xresp.hovered() {
                                    ui.painter().rect_filled(xr, CornerRadius::same(6), BG_HOVER);
                                }
                                let xc = xr.center();
                                let xcol = if xresp.hovered() { INK_PURE } else { INK_DIM };
                                ui.painter().line_segment([pos2(xc.x - 4.0, xc.y - 4.0), pos2(xc.x + 4.0, xc.y + 4.0)], Stroke::new(1.4_f32, xcol));
                                ui.painter().line_segment([pos2(xc.x + 4.0, xc.y - 4.0), pos2(xc.x - 4.0, xc.y + 4.0)], Stroke::new(1.4_f32, xcol));
                                if xresp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                    close_clicked = true;
                                }
                                if pill_toggle_sm(ui, &mut ov.enabled)
                                    .on_hover_text("Enable or disable System Overlay")
                                    .changed()
                                {
                                    changed = true;
                                }
                            });
                        });

                        ui.add_space(12.0);
                        ui.add_enabled_ui(ov.enabled, |ui| {
                        inset_system_card(ui, |ui| {
                            ui.label(txt_med("OVERLAY STYLE & POSITION", 9.8, if ov.enabled { INK_DIM } else { Color32::from_white_alpha(58) }));
                            ui.add_space(6.0);
                            let total_w = ui.available_width();
                            let pos_grid_w = 112.0_f32;
                            let styles_w = (total_w - pos_grid_w - 10.0).max(220.0);
                            let gap = 6.0_f32;
                            let cell_w = ((styles_w - gap) * 0.5).floor();
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 10.0;
                                ui.vertical(|ui| {
                                    ui.set_min_width(styles_w);
                                    ui.set_max_width(styles_w);
                                    ui.spacing_mut().item_spacing.y = gap;
                                    for pair in crate::audio_dsp::OverlayStyle::ALL.chunks(2) {
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = gap;
                                            for &st in pair {
                                                let active = ov.style == st;
                                                let (sr, sresp) = ui.allocate_exact_size(vec2(cell_w, 46.0), Sense::click());
                                                let hov = ov.enabled && sresp.hovered();
                                                if hov {
                                                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                                }
                                                let style_fill = if !ov.enabled {
                                                    Color32::from_rgb(13, 14, 18)
                                                } else if active {
                                                    Color32::from_rgb(24, 26, 34)
                                                } else if hov {
                                                    BG_HOVER
                                                } else {
                                                    BG_VOID
                                                };
                                                let style_brd = if !ov.enabled {
                                                    Color32::from_white_alpha(18)
                                                } else if active {
                                                    INK_PURE
                                                } else if hov {
                                                    BORDER_STRONG
                                                } else {
                                                    BORDER_HAIR
                                                };
                                                ui.painter().rect_filled(sr, CornerRadius::same(9), style_fill);
                                                ui.painter().rect_stroke(sr, CornerRadius::same(9), Stroke::new(1.0_f32, style_brd), StrokeKind::Inside);
                                                ui.painter().text(
                                                    pos2(sr.center().x, sr.center().y - 7.5),
                                                    egui::Align2::CENTER_CENTER,
                                                    st.title(),
                                                    font_semi(11.0),
                                                    if !ov.enabled { Color32::from_white_alpha(66) } else if active { INK_PURE } else { INK_HIGH },
                                                );
                                                ui.painter().text(
                                                    pos2(sr.center().x, sr.center().y + 8.5),
                                                    egui::Align2::CENTER_CENTER,
                                                    st.desc(),
                                                    font_reg(9.2),
                                                    if ov.enabled { INK_DIM } else { Color32::from_white_alpha(44) },
                                                );
                                                if ov.enabled && sresp.clicked() {
                                                    ov.style = st;
                                                    changed = true;
                                                }
                                            }
                                        });
                                    }
                                });

                                // Compact 3x3 screen position anchor picker (center empty for crosshair safety)
                                ui.vertical(|ui| {
                                    ui.set_min_width(pos_grid_w);
                                    ui.set_max_width(pos_grid_w);
                                    let rows: [[Option<crate::audio_dsp::OverlayPosition>; 3]; 3] = [
                                        [
                                            Some(crate::audio_dsp::OverlayPosition::TopLeft),
                                            Some(crate::audio_dsp::OverlayPosition::TopCenter),
                                            Some(crate::audio_dsp::OverlayPosition::TopRight),
                                        ],
                                        [
                                            Some(crate::audio_dsp::OverlayPosition::MidLeft),
                                            None,
                                            Some(crate::audio_dsp::OverlayPosition::MidRight),
                                        ],
                                        [
                                            Some(crate::audio_dsp::OverlayPosition::BottomLeft),
                                            Some(crate::audio_dsp::OverlayPosition::BottomCenter),
                                            Some(crate::audio_dsp::OverlayPosition::BottomRight),
                                        ],
                                    ];
                                    let p_gap = 4.0_f32;
                                    let p_w = ((pos_grid_w - p_gap * 2.0) / 3.0).floor();
                                    let p_h = 30.0_f32;
                                    ui.spacing_mut().item_spacing.y = p_gap;
                                    for row in rows {
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = p_gap;
                                            for cell in row {
                                                let (pr, presp) = ui.allocate_exact_size(vec2(p_w, p_h), if cell.is_some() { Sense::click() } else { Sense::hover() });
                                                if let Some(pos_opt) = cell {
                                                    let active = ov.position == pos_opt;
                                                    let hov = ov.enabled && presp.hovered();
                                                    if hov {
                                                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                                    }
                                                    ui.painter().rect_filled(
                                                        pr,
                                                        CornerRadius::same(6),
                                                        if !ov.enabled {
                                                            Color32::from_rgb(13, 14, 18)
                                                        } else if active {
                                                            INK_PURE
                                                        } else if hov {
                                                            BG_HOVER
                                                        } else {
                                                            BG_VOID
                                                        },
                                                    );
                                                    ui.painter().rect_stroke(
                                                        pr,
                                                        CornerRadius::same(6),
                                                        Stroke::new(
                                                            0.9_f32,
                                                            if !ov.enabled {
                                                                Color32::from_white_alpha(18)
                                                            } else if active {
                                                                INK_PURE
                                                            } else if hov {
                                                                BORDER_STRONG
                                                            } else {
                                                                BORDER_HAIR
                                                            },
                                                        ),
                                                        StrokeKind::Inside,
                                                    );
                                                    ui.painter().text(
                                                        pr.center(),
                                                        egui::Align2::CENTER_CENTER,
                                                        pos_opt.short_label(),
                                                        font_semi(8.6),
                                                        if !ov.enabled {
                                                            Color32::from_white_alpha(52)
                                                        } else if active {
                                                            INK_ON_LIGHT
                                                        } else {
                                                            INK_DIM
                                                        },
                                                    );
                                                    if ov.enabled && presp.on_hover_text(pos_opt.label()).clicked() {
                                                        ov.position = pos_opt;
                                                        changed = true;
                                                    }
                                                } else {
                                                    ui.painter().circle_filled(pr.center(), 2.2, BORDER_SUB);
                                                }
                                            }
                                        });
                                    }
                                });
                            });
                        });

                        ui.add_space(8.0);
                        inset_system_card(ui, |ui| {
                            ui.add_enabled_ui(ov.enabled, |ui| {
                                ui.spacing_mut().item_spacing.y = 3.0;
                                ui.columns(2, |cols| {
                                    cols[0].horizontal(|ui| {
                                        ui.label(txt_med("Opacity", 11.2, INK_HIGH));
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            if editable_num_chip_u8(
                                                ui,
                                                "ov_opacity_chip",
                                                &mut ov.opacity_pct,
                                                50,
                                                100,
                                                "%",
                                                46.0,
                                                20.0,
                                                ov.enabled,
                                            ) {
                                                changed = true;
                                            }
                                        });
                                    });
                                    if mono_slider_u8(&mut cols[0], &mut ov.opacity_pct, 50, 100).changed() {
                                        changed = true;
                                    }

                                    let mut dur_s = ov.duration_ds as f32 * 0.1;
                                    let dur_lbl = format!("{dur_s:.1}s");
                                    cols[1].horizontal(|ui| {
                                        ui.label(txt_med("Duration", 11.2, INK_HIGH));
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            if editable_num_chip_f32(
                                                ui,
                                                "ov_dur_chip",
                                                &mut dur_s,
                                                1.0,
                                                5.0,
                                                0.2,
                                                1,
                                                &dur_lbl,
                                                46.0,
                                                20.0,
                                                ov.enabled,
                                            ) {
                                                ov.duration_ds = (dur_s * 10.0).round().clamp(10.0, 50.0) as u8;
                                                changed = true;
                                            }
                                        });
                                    });
                                    let mut dur_ds_u8 = ov.duration_ds;
                                    if mono_slider_u8(&mut cols[1], &mut dur_ds_u8, 10, 50).changed() {
                                        ov.duration_ds = dur_ds_u8;
                                        changed = true;
                                    }
                                });

                                ui.add_space(5.0);
                                ui.horizontal(|ui| {
                                    ui.label(txt_med("Size", 11.2, INK_HIGH));
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if editable_num_chip_u8(
                                            ui,
                                            "ov_scale_chip",
                                            &mut ov.scale_pct,
                                            75,
                                            140,
                                            "%",
                                            48.0,
                                            20.0,
                                            ov.enabled,
                                        ) {
                                            changed = true;
                                        }
                                    });
                                });
                                if mono_slider_u8(ui, &mut ov.scale_pct, 75, 140).changed() {
                                    changed = true;
                                }

                                ui.add_space(5.0);
                                ui.columns(2, |cols| {
                                    let ox_lbl = if ov.offset_x > 0 {
                                        format!("+{}px", ov.offset_x)
                                    } else {
                                        format!("{}px", ov.offset_x)
                                    };
                                    cols[0].horizontal(|ui| {
                                        ui.label(txt_med("Offset X", 11.2, INK_HIGH));
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            if editable_num_chip_i16(
                                                ui,
                                                "ov_offset_x_chip",
                                                &mut ov.offset_x,
                                                -240,
                                                240,
                                                &ox_lbl,
                                                52.0,
                                                20.0,
                                                ov.enabled,
                                            ) {
                                                changed = true;
                                            }
                                        });
                                    });
                                    if mono_slider_i16(&mut cols[0], &mut ov.offset_x, -240, 240).changed() {
                                        changed = true;
                                    }

                                    let oy_lbl = if ov.offset_y > 0 {
                                        format!("+{}px", ov.offset_y)
                                    } else {
                                        format!("{}px", ov.offset_y)
                                    };
                                    cols[1].horizontal(|ui| {
                                        ui.label(txt_med("Offset Y", 11.2, INK_HIGH));
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            if editable_num_chip_i16(
                                                ui,
                                                "ov_offset_y_chip",
                                                &mut ov.offset_y,
                                                -240,
                                                240,
                                                &oy_lbl,
                                                52.0,
                                                20.0,
                                                ov.enabled,
                                            ) {
                                                changed = true;
                                            }
                                        });
                                    });
                                    if mono_slider_i16(&mut cols[1], &mut ov.offset_y, -240, 240).changed() {
                                        changed = true;
                                    }
                                });
                            });
                        });

                        ui.add_space(8.0);
                        inset_system_card(ui, |ui| {
                            ui.label(txt_med("SHOW OVERLAY FOR", 9.8, if ov.enabled { INK_DIM } else { Color32::from_white_alpha(58) }));
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                let cw = ((ui.available_width() - 12.0) / 3.0).floor();
                                if chip_button(ui, "Volume", ov.show_volume, vec2(cw, 26.0)).clicked() {
                                    ov.show_volume = !ov.show_volume;
                                    changed = true;
                                }
                                if chip_button(ui, "Audio / Mic", ov.show_toggles, vec2(cw, 26.0)).clicked() {
                                    ov.show_toggles = !ov.show_toggles;
                                    changed = true;
                                }
                                if chip_button(ui, "Mouse", ov.show_mouse, vec2(cw, 26.0)).clicked() {
                                    ov.show_mouse = !ov.show_mouse;
                                    changed = true;
                                }
                            });
                        });
                        });

                        ui.add_space(10.0);
                        ui.allocate_ui_with_layout(
                            vec2(ui.available_width(), 30.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.set_min_height(30.0);
                                ui.add_enabled_ui(ov.enabled, |ui| {
                                    let pin_lbl = if self.overlay_pin_preview { "Pin: On" } else { "Pin: Off" };
                                    if chip_button(ui, pin_lbl, self.overlay_pin_preview && ov.enabled, vec2(74.0, 28.0))
                                        .on_hover_text("Keep the overlay pinned visibly while customizing; turn off to customize with timed Test Overlay previews")
                                        .clicked()
                                    {
                                        self.overlay_pin_preview = !self.overlay_pin_preview;
                                    }
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    if outline_button(ui, "Close", vec2(66.0, 28.0)).clicked() {
                                        close_clicked = true;
                                    }
                                    ui.add_enabled_ui(ov.enabled, |ui| {
                                        if outline_button(ui, "Test Overlay", vec2(96.0, 28.0))
                                            .on_hover_text(if self.overlay_pin_preview {
                                                "Cycle pinned preview sample (Volume / Rob3D / Mic / AJ139 DPI)"
                                            } else {
                                                "Fire a timed preview overlay with your current settings"
                                            })
                                            .clicked()
                                        {
                                            cycle_preview = true;
                                        }
                                        if outline_button(ui, "Reset Defaults", vec2(106.0, 28.0))
                                            .on_hover_text("Reset style, position, opacity, duration, size, offsets, and categories")
                                            .clicked()
                                        {
                                            reset_defaults = true;
                                        }
                                    });
                                });
                            },
                        );
                    });
            });

        if reset_defaults {
            ov = crate::audio_dsp::OverlaySettings::default();
            changed = true;
        }
        if changed {
            self.hs_draft.overlay = ov;
            self.send_hs(HeadsetCommand::SetOverlaySettings(ov));
        }
        if cycle_preview {
            self.overlay_test_idx = self.overlay_test_idx.wrapping_add(1);
            if !self.overlay_pin_preview || !ov.enabled {
                let ev = self.build_overlay_preview_ev(ov);
                crate::overlay::show_overlay(ev);
            }
        }
        if close_clicked {
            self.overlay_open = false;
        }
    }

    fn ui_system_windows_pointer_card(&mut self, ui: &mut Ui) {
        panel_card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(txt_med("WINDOWS POINTER SETTINGS", 10.5, INK_DIM));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if outline_button(ui, "Mouse Settings", vec2(114.0, 26.0))
                        .on_hover_text("Open Windows Settings -> Mouse")
                        .clicked()
                    {
                        if let Err(e) = open_windows_mouse_settings() {
                            self.show_toast(e, true);
                        }
                    }
                    if outline_button(ui, "Classic Properties", vec2(124.0, 26.0))
                        .on_hover_text("Open Mouse Properties (main.cpl)")
                        .clicked()
                    {
                        if let Err(e) = open_classic_mouse_properties() {
                            self.show_toast(e, true);
                        }
                    }
                });
            });
            ui.add_space(10.0);

            let gap = 14.0_f32;
            let avail = ui.available_width();
            if avail >= 640.0 {
                let col_w = ((avail - gap) * 0.5).floor();
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.allocate_ui_with_layout(
                        vec2(col_w, 0.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_min_width(col_w);
                            ui.set_max_width(col_w);
                            self.ui_win_precision_tile(ui);
                        },
                    );
                    ui.add_space(gap);
                    ui.allocate_ui_with_layout(
                        vec2(col_w, 0.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_min_width(col_w);
                            ui.set_max_width(col_w);
                            self.ui_win_speed_tile(ui);
                        },
                    );
                });
            } else {
                self.ui_win_precision_tile(ui);
                ui.add_space(10.0);
                self.ui_win_speed_tile(ui);
            }
        });
    }

    fn ui_win_precision_tile(&mut self, ui: &mut Ui) {
        let epp_now = self.win_pointer.enhance_precision;
        let mut epp = epp_now;
        inset_system_card_centered(ui, "win_epp_tile", 54.0, 38.0, |ui| {
            system_tile_row(
                ui,
                48.0,
                |ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        ui.label(txt_med("Enhance pointer precision", 13.0, INK_PURE));
                        ui.add_space(8.0);
                        status_badge_pill(
                            ui,
                            if !epp_now { "OFF (FPS)" } else { "ON" },
                            !epp_now,
                        );
                    });
                    ui.label(txt_reg(
                        "Off gives raw 1:1 cursor tracking (better for FPS).",
                        11.0,
                        INK_DIM,
                    ));
                },
                |ui| {
                    if pill_toggle(ui, &mut epp).changed() {
                        self.win_pointer.enhance_precision = epp;
                        if let Some(client) = &self.win_pointer_client {
                            client.set_enhance_precision(epp);
                        }
                        self.show_toast(
                            if epp {
                                "Enhance pointer precision turned on."
                            } else {
                                "Enhance pointer precision turned off (raw tracking)."
                            },
                            false,
                        );
                    }
                },
            );
        });
    }

    fn ui_win_speed_tile(&mut self, ui: &mut Ui) {
        let mut spd = self.win_pointer.pointer_speed.clamp(1, 20);
        let notch_hint = match spd {
            10 => "Default (6/11)".to_string(),
            s if s % 2 == 0 => format!("Step {}/11", s / 2 + 1),
            _ => "Between steps".to_string(),
        };
        inset_system_card_centered(ui, "win_spd_tile", 54.0, 44.0, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.horizontal(|ui| {
                ui.label(txt_med("Mouse pointer speed", 13.0, INK_PURE));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if editable_num_chip_u8(
                        ui,
                        "win_pointer_spd_chip",
                        &mut spd,
                        1,
                        20,
                        " / 20",
                        50.0,
                        20.0,
                        true,
                    ) {
                        self.win_pointer.pointer_speed = spd;
                        if let Some(client) = &self.win_pointer_client {
                            client.set_pointer_speed(spd);
                        }
                        self.show_toast(format!("Pointer speed set to {spd} / 20."), false);
                    }
                    ui.add_space(8.0);
                    ui.label(txt_reg(notch_hint, 10.6, INK_DIM));
                });
            });
            let resp = mono_slider_u8(ui, &mut spd, 1, 20);
            if resp.changed() {
                self.win_pointer.pointer_speed = spd;
            }
            if slider_released(&resp) {
                if let Some(client) = &self.win_pointer_client {
                    client.set_pointer_speed(spd);
                }
                self.show_toast(format!("Pointer speed set to {spd} / 20."), false);
            }
        });
    }

    fn ui_system_stability_card(
        &mut self,
        ui: &mut Ui,
        online: bool,
        min_inner_h: f32,
        card_mins: [f32; 4],
    ) -> (Rect, f32, [f32; 4]) {
        let usb_ok = self.diag.loaded
            && self.diag.usb_sleep_count == 0
            && !self.diag.usb_selective_suspend_on;
        let old_off = !self.diag.official_driver_running;
        let sleep_secs = self.snap.config.as_ref().map(|c| c.sleep_seconds);
        let sleep_ok = sleep_secs.is_some_and(|s| s >= 120);
        let all_good = usb_ok && old_off && sleep_secs.is_none_or(|_| sleep_ok);
        let mut nat_cards = [0.0_f32; 4];

        let (rect, nat_h) = panel_card_equal(ui, min_inner_h, |ui| {
            ui.horizontal(|ui| {
                ui.label(txt_med("WIRELESS & DISCONNECT PROTECTION", 10.5, INK_DIM));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    status_badge_pill(
                        ui,
                        if all_good { "Healthy" } else { "Action Needed" },
                        all_good,
                    );
                });
            });
            ui.add_space(12.0);

            // 1. USB power saving
            nat_cards[0] = inset_system_card_equal(ui, card_mins[0], |ui| {
                system_tile_row(
                    ui,
                    if usb_ok { 80.0 } else { 158.0 },
                    |ui| {
                        ui.spacing_mut().item_spacing.y = 3.0;
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            ui.label(txt_med("USB power saving", 13.0, INK_PURE));
                            ui.add_space(8.0);
                            status_badge_pill(ui, if usb_ok { "OK" } else { "Check" }, usb_ok);
                        });
                        let (usb_sub, usb_tip) = if !self.diag.loaded {
                            ("Checking Windows power settings...".to_string(), None)
                        } else if usb_ok {
                            (
                                "Windows will not suspend your receiver or USB hubs.".to_string(),
                                None,
                            )
                        } else if self.diag.usb_selective_suspend_on {
                            (
                                "Windows USB Selective Suspend is still turned on.".to_string(),
                                None,
                            )
                        } else if !self.diag.usb_sleep_devices.is_empty() {
                            let ajazz_flagged = self
                                .diag
                                .usb_sleep_devices
                                .iter()
                                .any(|d| d.contains("VID_3554") || d.contains("ROOT_HUB"));
                            let n = self.diag.usb_sleep_devices.len();
                            let tip = Some(format!(
                                "Flagged USB entries: {}",
                                self.diag.usb_sleep_devices.join(", ")
                            ));
                            if ajazz_flagged {
                                (
                                    "Windows may put your mouse receiver to sleep.".to_string(),
                                    tip,
                                )
                            } else if n == 1 {
                                (
                                    "Receiver OK. 1 external USB hub can still sleep.".to_string(),
                                    tip,
                                )
                            } else {
                                (
                                    format!("Receiver OK. {n} external USB hubs can still sleep."),
                                    tip,
                                )
                            }
                        } else {
                            (
                                "Windows may suspend your USB receiver while idle.".to_string(),
                                None,
                            )
                        };
                        let lbl_resp = ui.label(txt_reg(usb_sub, 11.0, INK_DIM));
                        if let Some(tip) = usb_tip {
                            lbl_resp.on_hover_text(tip);
                        }
                    },
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        if !usb_ok && primary_button(ui, "Fix now", vec2(74.0, 28.0)).clicked() {
                            self.send(UiCommand::LaunchUsbFixScript);
                        }
                        if outline_button(ui, "Recheck", vec2(72.0, 28.0)).clicked() {
                            self.send(UiCommand::RunDiagnostics);
                        }
                    },
                );
            });
            ui.add_space(10.0);

            // 2. Long Range / Stronger Signal
            let lr_on = self.snap.config.as_ref().is_some_and(|c| c.long_range);
            nat_cards[1] = inset_system_card_equal(ui, card_mins[1], |ui| {
                system_tile_row(
                    ui,
                    48.0,
                    |ui| {
                        ui.spacing_mut().item_spacing.y = 3.0;
                        ui.label(txt_med("Long Range / Stronger Signal", 13.0, INK_PURE));
                        let sub = if !online {
                            "Wake mouse to change RF power."
                        } else {
                            "Boosts RF near Wi-Fi/USB 3.0. Battery: slight."
                        };
                        ui.label(txt_reg(sub, 11.0, INK_DIM));
                    },
                    |ui| {
                        ui.add_enabled_ui(online, |ui| {
                            let mut v = lr_on;
                            if pill_toggle(ui, &mut v).changed() {
                                self.commit_other_reverts(None);
                                self.draft.long_range = v;
                                self.send(UiCommand::SetLongRange(v));
                            }
                        });
                    },
                );
            });
            ui.add_space(10.0);

            // 3. Mouse sleep timer
            nat_cards[2] = inset_system_card_equal(ui, card_mins[2], |ui| {
                system_tile_row(
                    ui,
                    88.0,
                    |ui| {
                        ui.spacing_mut().item_spacing.y = 3.0;
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            ui.label(txt_med("Mouse sleep timer", 13.0, INK_PURE));
                            if sleep_secs.is_some() {
                                ui.add_space(8.0);
                                status_badge_pill(
                                    ui,
                                    if sleep_ok { "OK" } else { "Short" },
                                    sleep_ok,
                                );
                            }
                        });
                        let sleep_sub = match sleep_secs {
                            None => "Wake mouse to check sleep timer.".to_string(),
                            Some(s) if s < 120 => format!(
                                "Currently {}. Raising avoids hiccups.",
                                format_duration_label(s, SLEEP_OPTIONS_SECS)
                            ),
                            Some(s) => format!(
                                "Sleeps after {}.",
                                format_duration_label(s, SLEEP_OPTIONS_SECS)
                            ),
                        };
                        ui.label(txt_reg(sleep_sub, 11.0, INK_DIM));
                    },
                    |ui| {
                        if !sleep_ok {
                            ui.add_enabled_ui(online, |ui| {
                                if primary_button(ui, "Set 5 min", vec2(80.0, 28.0)).clicked() {
                                    self.commit_other_reverts(None);
                                    self.draft.sleep_seconds = 300;
                                    self.send(UiCommand::SetSleepSeconds(300));
                                }
                            });
                        } else if let Some(s) = sleep_secs {
                            Frame::NONE
                                .fill(BG_TRACK)
                                .stroke(Stroke::new(1.0_f32, BORDER_SUB))
                                .corner_radius(CornerRadius::same(7))
                                .inner_margin(Margin::symmetric(10, 5))
                                .show(ui, |ui| {
                                    ui.label(txt_med(
                                        format_duration_label(s, SLEEP_OPTIONS_SECS),
                                        11.4,
                                        INK_HIGH,
                                    ));
                                });
                        }
                    },
                );
            });
            ui.add_space(10.0);

            // 4. Legacy official app
            nat_cards[3] = inset_system_card_equal(ui, card_mins[3], |ui| {
                system_tile_row(
                    ui,
                    80.0,
                    |ui| {
                        ui.spacing_mut().item_spacing.y = 3.0;
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            ui.label(txt_med("Old Ajazz mouse app", 13.0, INK_PURE));
                            ui.add_space(8.0);
                            status_badge_pill(
                                ui,
                                if old_off { "Clear" } else { "Running" },
                                old_off,
                            );
                        });
                        let old_sub = if old_off {
                            "Keep AJAZZ Driver (R) for your AK680 MAX keyboard."
                        } else {
                            "Remove only (J). Keep (R) for your keyboard."
                        };
                        ui.label(txt_reg(old_sub, 11.0, INK_DIM));
                    },
                    |ui| {
                        if outline_button(ui, "Recheck", vec2(72.0, 28.0)).clicked() {
                            self.send(UiCommand::RunDiagnostics);
                        }
                    },
                );
            });
        });
        (rect, nat_h, nat_cards)
    }

    fn ui_system_maintenance_card(
        &mut self,
        ui: &mut Ui,
        online: bool,
        min_inner_h: f32,
        card_mins: [f32; 4],
    ) -> (Rect, f32, [f32; 4]) {
        let mut nat_cards = [0.0_f32; 4];
        let (rect, nat_h) = panel_card_equal(ui, min_inner_h, |ui| {
            ui.horizontal(|ui| {
                ui.label(txt_med("BATTERY PROTECTION, STARTUP & FIRMWARE", 10.5, INK_DIM));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    status_badge_neutral(ui, "Windows & Tray");
                });
            });
            ui.add_space(12.0);

            // 1. Low-battery alert (compact inline threshold dropdown + test button mirroring Card 1 left!)
            let thr = self.snap.low_battery_threshold;
            let short_thr = if thr == 0 {
                "Off".to_string()
            } else {
                format!("{thr}%")
            };
            nat_cards[0] = inset_system_card_equal(ui, card_mins[0], |ui| {
                let mut next_thr = thr;
                let mut thr_changed = false;
                system_tile_row(
                    ui,
                    154.0,
                    |ui| {
                        ui.spacing_mut().item_spacing.y = 3.0;
                        ui.label(txt_med("Low battery alert", 13.0, INK_PURE));
                        ui.label(txt_reg(
                            "Notifies Windows & blinks mouse + 4K receiver red.",
                            11.0,
                            INK_DIM,
                        ));
                    },
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.spacing_mut().interact_size.y = 28.0;
                        if self.snap.low_battery_alert_active {
                            let lbl = if self.snap.low_battery_test_active {
                                "Stop"
                            } else {
                                "Dismiss"
                            };
                            if primary_button(ui, lbl, vec2(66.0, 28.0)).clicked() {
                                self.send(UiCommand::DismissLowBatteryAlert);
                            }
                        } else if outline_button(ui, "Test", vec2(60.0, 28.0))
                            .on_hover_text(
                                "Preview a 4-second Windows notification and red blink on your mouse & 4K receiver",
                            )
                            .clicked()
                        {
                            self.send(UiCommand::TestLowBatteryAlert);
                        }
                        egui::ComboBox::from_id_salt("low_bat_combo")
                            .width(78.0)
                            .selected_text(short_thr)
                            .show_ui(ui, |ui| {
                                for &(val, label) in LOW_BATTERY_OPTIONS {
                                    if ui.selectable_value(&mut next_thr, val, label).changed() {
                                        thr_changed = true;
                                    }
                                }
                            });
                    },
                );
                if thr_changed {
                    self.commit_other_reverts(None);
                    self.send(UiCommand::SetLowBatteryThreshold(next_thr));
                }
            });
            ui.add_space(10.0);

            // 2. Start with Windows
            nat_cards[1] = inset_system_card_equal(ui, card_mins[1], |ui| {
                system_tile_row(
                    ui,
                    48.0,
                    |ui| {
                        ui.spacing_mut().item_spacing.y = 3.0;
                        ui.label(txt_med("Start with Windows", 13.0, INK_PURE));
                        ui.label(txt_reg(
                            "Launches FirmX with your battery icon at login.",
                            11.0,
                            INK_DIM,
                        ));
                    },
                    |ui| {
                        let mut a = self.autostart;
                        if pill_toggle(ui, &mut a).changed() {
                            match set_autostart_enabled(a) {
                                Ok(()) => {
                                    self.autostart = a;
                                    self.show_toast(
                                        if a {
                                            "Enabled start with Windows."
                                        } else {
                                            "Disabled start with Windows."
                                        },
                                        false,
                                    );
                                }
                                Err(e) => self.show_toast(e, true),
                            }
                        }
                    },
                );
            });
            ui.add_space(10.0);

            // 3. Mouse & receiver firmware (Ajazz official updater)
            let dfw = self
                .snap
                .dongle_identity
                .as_ref()
                .or(self.snap.identity.as_ref())
                .map(|i| i.dongle_fw_string())
                .unwrap_or_else(|| "--".into());
            let mfw = self.snap.mouse_fw.as_deref().unwrap_or("--");
            nat_cards[2] = inset_system_card_equal(ui, card_mins[2], |ui| {
                system_tile_row(
                    ui,
                    98.0,
                    |ui| {
                        ui.spacing_mut().item_spacing.y = 3.0;
                        ui.label(txt_med("Device firmware", 13.0, INK_PURE));
                        ui.label(txt_reg(
                            format!("Mouse {mfw} · Receiver {dfw} (official updater)."),
                            11.0,
                            INK_DIM,
                        ));
                    },
                    |ui| {
                        if outline_button(ui, "Ajazz site", vec2(92.0, 28.0))
                            .on_hover_text("Open Ajazz's official download center (AJ139 Pro 4K)")
                            .clicked()
                        {
                            self.send(UiCommand::OpenFirmwarePortal);
                        }
                    },
                );
            });
            ui.add_space(10.0);

            // 4. Backup & diagnostics
            nat_cards[3] = inset_system_card_equal(ui, card_mins[3], |ui| {
                system_tile_row(
                    ui,
                    156.0,
                    |ui| {
                        ui.spacing_mut().item_spacing.y = 3.0;
                        ui.label(txt_med("Backup & diagnostics", 13.0, INK_PURE));
                        ui.label(txt_reg(
                            "Export onboard JSON or copy raw USB trace.",
                            11.0,
                            INK_DIM,
                        ));
                    },
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        if outline_button(ui, "Trace", vec2(66.0, 28.0))
                            .on_hover_text("Copy raw USB packet trace to clipboard")
                            .clicked()
                        {
                            let dump = self
                                .logs
                                .iter()
                                .map(|e| {
                                    let rx = e
                                        .rx
                                        .map(|b| format_hex(&b))
                                        .unwrap_or_else(|| {
                                            e.note.clone().unwrap_or_else(|| "ERR".into())
                                        });
                                    format!(
                                        "{} {} TX: {} | RX: {}",
                                        e.timestamp,
                                        e.op_name,
                                        format_hex(&e.tx),
                                        rx
                                    )
                                })
                                .collect::<Vec<_>>()
                                .join("\n");
                            ui.ctx().copy_text(dump);
                            self.show_toast("Copied trace to clipboard.", false);
                        }
                        ui.add_enabled_ui(online, |ui| {
                            if outline_button(ui, "Backup", vec2(74.0, 28.0))
                                .on_hover_text("Save mouse config JSON to the backups folder")
                                .clicked()
                            {
                                self.send(UiCommand::BackupSettings);
                            }
                        });
                    },
                );
            });
        });
        (rect, nat_h, nat_cards)
    }

    fn update_responsive_zoom(&mut self, ctx: &egui::Context) {
        let cur = ctx.zoom_factor().max(0.5);
        let raw = ctx.screen_rect().size() * cur;
        let target = compute_responsive_zoom(raw.x, raw.y, cur);
        if (target - cur).abs() > 0.001 {
            ctx.set_zoom_factor(target);
            self.row_heights.clear();
            ctx.request_repaint();
        }
    }
}

impl eframe::App for FirmXApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [6.0 / 255.0, 6.0 / 255.0, 7.0 / 255.0, 1.0]
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if !self.titlebar_styled {
            self.titlebar_styled = apply_dark_titlebar();
        }
        if ctx.input(|i| i.viewport().close_requested()) && !self.quitting.load(Ordering::SeqCst) {
            self.commit_other_reverts(None);
            if self.poll_test_active {
                self.poll_test_active = false;
                set_polling_meter_active(false);
            }
            hide_own_window();
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            return;
        }

        self.update_responsive_zoom(ctx);
        self.drain_events();
        if take_autostart_dirty() {
            self.autostart = is_autostart_enabled();
        }
        if let Some(err) = self.win_pointer_client.as_ref().and_then(|c| c.take_error()) {
            self.show_toast(err, true);
        }
        self.flush_release_updates(ctx);
        let audio_view_active = is_own_window_visible()
            && matches!(self.active_device, ActiveDevice::RobX | ActiveDevice::Headset);
        let app_mixer_active = is_own_window_visible()
            && self.active_device == ActiveDevice::RobX
            && self.robx_tab == RobXTab::AppMixer;
        set_headset_meters_active(audio_view_active);
        set_app_mixer_active(app_mixer_active);

        // Zero-lag instant attack + fluid 60 fps release ballistics for Output, Mic & App Mixer
        let meter_dt = self.last_frame_at.elapsed().as_secs_f32().clamp(0.001, 0.1);
        let target_out = if self.hs_snap.render_muted || !self.hs_snap.robx_has_output {
            0.0
        } else {
            self.hs_snap.output_peak.clamp(0.0, 1.0)
        };
        let target_mic = if self.hs_snap.capture_muted || self.hs_snap.capture_guid.is_none() {
            0.0
        } else {
            self.hs_snap.mic_peak.clamp(0.0, 1.0)
        };
        let smooth_vu = |cur: &mut f32, target: f32, dt: f32| {
            // Instant attack (6 ms -> >93% on frame 1, zero perceptible delay); silky 95 ms release
            let tau = if target > *cur { 0.006_f32 } else { 0.095_f32 };
            let alpha = 1.0 - (-dt / tau).exp();
            *cur += (target - *cur) * alpha;
            if *cur < 0.0008 && target < 0.0008 {
                *cur = 0.0;
            }
        };
        let smooth_spec = |cur: &mut f32, target: f32, dt: f32| {
            // Snappier spectrum ballistics so beats hit immediately (4 ms attack, 55 ms release)
            let tau = if target > *cur { 0.004_f32 } else { 0.055_f32 };
            let alpha = 1.0 - (-dt / tau).exp();
            *cur += (target - *cur) * alpha;
            if *cur < 0.0008 && target < 0.0008 {
                *cur = 0.0;
            }
        };
        smooth_vu(&mut self.display_out_peak, target_out, meter_dt);
        smooth_vu(&mut self.display_mic_peak, target_mic, meter_dt);
        let mut spec_moving = false;
        for i in 0..10 {
            let tgt = if self.hs_snap.render_muted || !self.hs_snap.robx_has_output {
                0.0
            } else {
                self.hs_snap.spectrum_bins[i].clamp(0.0, 1.0)
            };
            smooth_spec(&mut self.display_spectrum[i], tgt, meter_dt);
            if self.display_spectrum[i] > 0.004 || tgt > 0.004 {
                spec_moving = true;
            }
        }
        let mut app_meters_moving = false;
        if app_mixer_active {
            for sess in &self.hs_snap.app_sessions {
                let key = (sess.pid, sess.is_system);
                let tgt = if sess.muted || self.hs_snap.render_muted {
                    0.0
                } else {
                    sess.peak.clamp(0.0, 1.0)
                };
                let cur = self.display_app_peaks.entry(key).or_insert(0.0);
                smooth_vu(cur, tgt, meter_dt);
                if *cur > 0.001 || tgt > 0.001 {
                    app_meters_moving = true;
                }
            }
            self.display_app_peaks.retain(|k, _| {
                self.hs_snap
                    .app_sessions
                    .iter()
                    .any(|s| s.pid == k.0 && s.is_system == k.1)
            });
        }
        let audio_meters_moving = audio_view_active
            && (self.display_out_peak > 0.001
                || self.display_mic_peak > 0.001
                || target_out > 0.001
                || target_mic > 0.001
                || self.hs_snap.sidetone_active
                || spec_moving
                || app_meters_moving);
        self.ui_device_rail(ctx);
        self.ui_top_bar(ctx);
        self.ui_bottom_bar(ctx);

        let canvas = Frame::NONE.fill(BG_VOID).inner_margin(Margin {
            left: 24,
            right: 24,
            top: 12,
            bottom: 10,
        });

        egui::CentralPanel::default().frame(canvas).show(ctx, |ui| {
            ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                let (content_w, side_pad) = centered_studio_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    if side_pad > 0.0 {
                        ui.add_space(side_pad);
                    }
                    ui.allocate_ui_with_layout(
                        vec2(content_w, 0.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_min_width(content_w);
                            ui.set_max_width(content_w);

                            // Smooth micro-slide entrance when switching pages
                            let tab_t = self
                                .tab_switched_at
                                .map(|o| (o.elapsed().as_secs_f32() / 0.18).clamp(0.0, 1.0))
                                .unwrap_or(1.0);
                            if tab_t < 1.0 {
                                let slide = (1.0 - ease_out_cubic(tab_t)) * 8.0;
                                ui.add_space(slide);
                                ctx.request_repaint();
                            }

                            match self.active_device {
                                ActiveDevice::RobX => match self.robx_tab {
                                    RobXTab::Rob3D => self.ui_robx_3d(ui),
                                    RobXTab::Equalizer => self.ui_robx_equalizer(ui),
                                    RobXTab::MicStudio => self.ui_robx_mic_studio(ui),
                                    RobXTab::AppMixer => self.ui_robx_app_mixer(ui),
                                    RobXTab::Engine => self.ui_robx_engine(ui),
                                },
                                ActiveDevice::Headset => self.ui_whg03p_hardware(ui),
                                ActiveDevice::Mouse => {
                                if self.snap.low_battery_alert_active {
                                    Frame::NONE
                                        .fill(Color32::from_rgb(28, 12, 13))
                                        .stroke(Stroke::new(1.0_f32, ALERT_RED.gamma_multiply(0.65)))
                                        .corner_radius(CornerRadius::same(10))
                                        .inner_margin(Margin::symmetric(16, 12))
                                        .show(ui, |ui| {
                                            ui.set_width(ui.available_width());
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 0.0;
                                                let (r, _) = ui.allocate_exact_size(
                                                    vec2(10.0, 10.0),
                                                    Sense::hover(),
                                                );
                                                ui.painter().circle_filled(r.center(), 3.6, ALERT_RED);
                                                ui.add_space(10.0);
                                                let msg = if self.snap.low_battery_test_active {
                                                    "Testing low-battery alert: mouse & 4K receiver blinking red (auto-restores in 4s)."
                                                } else {
                                                    "Battery low: mouse & receiver blinking red. Plug in to charge."
                                                };
                                                ui.label(txt_med(msg, 12.2, INK_PURE));
                                                ui.with_layout(
                                                    Layout::right_to_left(Align::Center),
                                                    |ui| {
                                                        let btn = if self.snap.low_battery_test_active {
                                                            "Stop test"
                                                        } else {
                                                            "Dismiss"
                                                        };
                                                        if outline_button(ui, btn, vec2(80.0, 26.0))
                                                            .clicked()
                                                        {
                                                            self.send(
                                                                UiCommand::DismissLowBatteryAlert,
                                                            );
                                                        }
                                                        ui.add_space(12.0);
                                                    },
                                                );
                                            });
                                        });
                                    ui.add_space(14.0);
                                }

                                match self.tab {
                                    Tab::Light => self.ui_light(ui),
                                    Tab::Performance => self.ui_performance(ui),
                                    Tab::Buttons => self.ui_buttons(ui),
                                    Tab::System => self.ui_system(ui),
                                }
                                }
                            }
                        },
                    );
                });
            });
        });

        self.ui_state_transition(ctx);
        self.ui_robx_overlays(ctx);
        self.ui_about_modal(ctx);
        self.ui_hotkeys_modal(ctx);
        self.ui_overlay_modal(ctx);
        self.sync_overlay_pin();
        self.ui_floating_toast(ctx);
        self.last_frame_at = Instant::now();

        // Keep smooth animations alive only while visible (zero CPU when hidden/minimized)
        let hs_low_bat = self.hs_snap.connected
            && self.hs_snap.link_mode == HeadsetLinkMode::Bluetooth
            && self.hs_snap.battery_pct.is_some_and(|p| p <= 20);
        let low_bat = self.snap.low_battery_alert_active
            || hs_low_bat
            || (self.snap.low_battery_threshold > 0
                && self
                    .snap
                    .battery_pct
                    .is_some_and(|p| p <= self.snap.low_battery_threshold)
                && !self.snap.charging);
        if is_own_window_visible() {
            let blinking = self.snap.receiver_connected
                && self.snap.mouse_online
                && self.draft.dpi_led_mode == DpiLedMode::Flicker;
            let robx_rail_anim = (self.hs_snap.eq_apo.ready_for_render()
                && self.hs_draft.master_enabled
                && !self.hs_snap.render_muted)
                || !self.hs_snap.eq_apo.ready_for_render();
            let hud_anim_active = robx_rail_anim
                || (self.active_device == ActiveDevice::Headset && self.hs_snap.connected);
            if self.snap.charging
                || low_bat
                || blinking
                || self.state_transition.is_some()
                || self.toast.is_some()
                || audio_meters_moving
            {
                ctx.request_repaint_after(Duration::from_millis(16));
            } else if hud_anim_active || (self.snap.receiver_connected && self.snap.mouse_online) {
                ctx.request_repaint_after(Duration::from_millis(28));
            }
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.send(UiCommand::Shutdown);
        self.send_hs(HeadsetCommand::Shutdown);
        if let Some(t) = &self.tray {
            t.destroy();
        }
    }
}

// =============================================================================
// Font Setup: Inter Variable -> Inter static fallbacks
// =============================================================================
pub fn install_fonts(ctx: &egui::Context) {
    let mut defs = FontDefinitions::default();

    defs.font_data.insert(
        "inter_variable".to_owned(),
        FontData::from_static(FONT_INTER_VAR).into(),
    );
    defs.font_data.insert(
        "inter_regular".to_owned(),
        FontData::from_static(FONT_INTER_REG).into(),
    );
    defs.font_data.insert(
        "inter_medium".to_owned(),
        FontData::from_static(FONT_INTER_MED).into(),
    );
    defs.font_data.insert(
        "inter_semibold".to_owned(),
        FontData::from_static(FONT_INTER_SEMI).into(),
    );

    // Primary Proportional stack: Inter Variable first, static Inter Regular fallback
    if let Some(prop) = defs.families.get_mut(&FontFamily::Proportional) {
        prop.insert(0, "inter_regular".to_owned());
        prop.insert(0, "inter_variable".to_owned());
    }

    // Dedicated crisp Medium (500) & SemiBold (600) families falling back to Inter Variable -> Inter
    defs.families.insert(
        FontFamily::Name(FAM_MEDIUM.into()),
        vec![
            "inter_medium".to_owned(),
            "inter_variable".to_owned(),
            "inter_regular".to_owned(),
        ],
    );
    defs.families.insert(
        FontFamily::Name(FAM_SEMIBOLD.into()),
        vec![
            "inter_semibold".to_owned(),
            "inter_variable".to_owned(),
            "inter_regular".to_owned(),
        ],
    );

    ctx.set_fonts(defs);
}

pub(crate) fn font_reg(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

pub(crate) fn font_med(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(FAM_MEDIUM.into()))
}

pub(crate) fn font_semi(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(FAM_SEMIBOLD.into()))
}

pub(crate) fn txt_reg(s: impl Into<String>, size: f32, color: Color32) -> RichText {
    RichText::new(s).font(font_reg(size)).color(color)
}

pub(crate) fn txt_med(s: impl Into<String>, size: f32, color: Color32) -> RichText {
    RichText::new(s).font(font_med(size)).color(color)
}

pub(crate) fn txt_semi(s: impl Into<String>, size: f32, color: Color32) -> RichText {
    RichText::new(s).font(font_semi(size)).color(color)
}

pub(crate) fn apply_monochrome_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.window_fill = BG_CARD;
    visuals.window_stroke = Stroke::new(1.0_f32, BORDER_SUB);
    visuals.window_corner_radius = CornerRadius::same(10);
    visuals.panel_fill = BG_VOID;
    visuals.extreme_bg_color = BG_STAGE;
    visuals.popup_shadow = egui::Shadow {
        offset: [0, 8],
        blur: 24,
        spread: 0,
        color: Color32::from_black_alpha(160),
    };
    visuals.widgets.noninteractive.bg_fill = BG_CARD;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER_HAIR);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, INK_HIGH);
    visuals.widgets.inactive.bg_fill = BG_TRACK;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER_HAIR);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, INK_HIGH);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(7);
    visuals.widgets.hovered.bg_fill = BG_HOVER;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, BORDER_STRONG);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, INK_PURE);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(7);
    visuals.widgets.active.bg_fill = BG_HOVER;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, INK_PURE);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, INK_PURE);
    visuals.widgets.open.bg_fill = BG_HOVER;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, BORDER_STRONG);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0_f32, INK_PURE);
    visuals.selection.bg_fill = Color32::from_rgb(66, 74, 92);
    visuals.selection.stroke = Stroke::new(1.0_f32, INK_PURE);
    ctx.set_visuals(visuals);

    let mut style = (*ctx.style()).clone();
    style.spacing.button_padding = vec2(10.0, 5.0);
    style.spacing.scroll = egui::style::ScrollStyle::thin();
    style.interaction.tooltip_delay = 0.35;
    ctx.set_style(style);
    ctx.options_mut(|o| o.zoom_with_keyboard = false);
}

fn compute_responsive_zoom(raw_w: f32, raw_h: f32, cur_zoom: f32) -> f32 {
    if raw_w < 100.0 || raw_h < 100.0 {
        return cur_zoom;
    }
    const BASE_W: f32 = 1194.0;
    const BASE_H: f32 = 768.0;
    let raw_target = (raw_w / BASE_W).min(raw_h / BASE_H).clamp(1.0, 1.44);
    if raw_target <= 1.015 {
        return 1.0;
    }
    if (raw_target - cur_zoom).abs() < 0.025 {
        return cur_zoom;
    }
    ((raw_target * 50.0).round() / 50.0).clamp(1.0, 1.44)
}

// =============================================================================
// Custom Monochrome Controls & Hardware Illustrations
// =============================================================================
fn centered_studio_width(avail_w: f32) -> (f32, f32) {
    let content_w = avail_w.min(STUDIO_MAX_WIDTH);
    let side_pad = ((avail_w - content_w) * 0.5).max(0.0);
    (content_w, side_pad)
}

pub(crate) fn panel_card(ui: &mut Ui, body: impl FnOnce(&mut Ui)) -> Rect {
    Frame::NONE
        .fill(BG_CARD)
        .stroke(Stroke::new(1.0_f32, BORDER_HAIR))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::symmetric(16, 9))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            body(ui);
        })
        .response
        .rect
}

pub(crate) fn panel_card_equal(
    ui: &mut Ui,
    min_inner_h: f32,
    body: impl FnOnce(&mut Ui),
) -> (Rect, f32) {
    let mut natural_h = 0.0_f32;
    let resp = Frame::NONE
        .fill(BG_CARD)
        .stroke(Stroke::new(1.0_f32, BORDER_HAIR))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::symmetric(16, 9))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let start_y = ui.cursor().top();
            if min_inner_h > 0.0 {
                ui.set_min_height(min_inner_h);
            }
            body(ui);
            natural_h = (ui.cursor().top() - start_y - ui.spacing().item_spacing.y).max(0.0);
        });
    (resp.response.rect, natural_h)
}

pub(crate) fn status_badge_pill(ui: &mut Ui, text: &str, good: bool) {
    let (bg, fg, border) = if good {
        (
            Color32::from_rgb(24, 25, 32),
            INK_PURE,
            Color32::from_rgb(68, 72, 86),
        )
    } else {
        (
            Color32::from_rgb(30, 25, 18),
            Color32::from_rgb(252, 211, 77),
            Color32::from_rgb(66, 52, 31),
        )
    };
    Frame::NONE
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, border))
        .corner_radius(CornerRadius::same(9))
        .inner_margin(Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.label(txt_med(text, 10.0, fg));
        });
}

pub(crate) fn status_badge_neutral(ui: &mut Ui, text: &str) {
    Frame::NONE
        .fill(BG_TRACK)
        .stroke(Stroke::new(1.0_f32, BORDER_SUB))
        .corner_radius(CornerRadius::same(9))
        .inner_margin(Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.label(txt_med(text, 10.0, INK_MID));
        });
}

fn friendly_color_name(rgb: [u8; 3]) -> &'static str {
    match rgb {
        [255, 255, 255] => return "White",
        [255, 206, 148] => return "Warm White",
        [255, 162, 0] => return "Amber",
        [255, 82, 0] => return "Orange",
        [255, 24, 24] | [255, 0, 0] => return "Red",
        [255, 50, 128] => return "Rose",
        [240, 0, 255] | [255, 0, 255] => return "Magenta",
        [132, 56, 255] => return "Violet",
        [20, 92, 255] | [0, 0, 255] => return "Blue",
        [0, 204, 255] | [0, 255, 255] => return "Cyan",
        [0, 245, 160] => return "Mint",
        [24, 230, 68] | [0, 255, 0] | [0, 255, 71] => return "Green",
        [255, 255, 0] => return "Yellow",
        _ => {}
    }
    let (h, s, v) = rgb_to_hsv_f32(rgb);
    if v < 0.08 {
        return "Black";
    }
    if s < 0.14 {
        return if v > 0.72 { "White" } else { "Gray" };
    }
    let deg = h * 360.0;
    if !(12.0..345.0).contains(&deg) {
        "Red"
    } else if deg < 30.0 {
        "Orange"
    } else if deg < 48.0 {
        "Amber"
    } else if deg < 68.0 {
        "Yellow"
    } else if deg < 98.0 {
        "Lime"
    } else if deg < 148.0 {
        "Green"
    } else if deg < 176.0 {
        "Mint"
    } else if deg < 204.0 {
        "Cyan"
    } else if deg < 228.0 {
        "Sky"
    } else if deg < 258.0 {
        "Blue"
    } else if deg < 285.0 {
        "Violet"
    } else if deg < 318.0 {
        "Magenta"
    } else {
        "Rose"
    }
}

pub(crate) fn inset_system_card(ui: &mut Ui, body: impl FnOnce(&mut Ui)) {
    Frame::NONE
        .fill(BG_STAGE)
        .stroke(Stroke::new(1.0_f32, BORDER_HAIR))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(14, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            body(ui);
        });
}

pub(crate) fn inset_system_card_equal(
    ui: &mut Ui,
    min_inner_h: f32,
    body: impl FnOnce(&mut Ui),
) -> f32 {
    let mut natural_h = 0.0_f32;
    let body_key = ui.id().with(("inset_eq_body_h", ui.next_auto_id()));
    let prev_body_h: f32 = ui
        .ctx()
        .data(|d| d.get_temp(body_key))
        .unwrap_or(0.0);
    let top_pad = if min_inner_h > 0.0 && prev_body_h > 0.0 {
        ((min_inner_h - prev_body_h) * 0.5).max(0.0)
    } else {
        0.0
    };
    Frame::NONE
        .fill(BG_STAGE)
        .stroke(Stroke::new(1.0_f32, BORDER_HAIR))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(14, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if min_inner_h > 0.0 {
                ui.set_min_height(min_inner_h);
            }
            if top_pad > 0.5 {
                ui.add_space(top_pad);
            }
            let start_y = ui.cursor().top();
            body(ui);
            natural_h = (ui.cursor().top() - start_y - ui.spacing().item_spacing.y).max(0.0);
        });
    if (natural_h - prev_body_h).abs() > 0.5 {
        ui.ctx().data_mut(|d| d.insert_temp(body_key, natural_h));
        ui.ctx().request_repaint();
    }
    natural_h
}

/// Renders an inset System card with an exact fixed inner height and measured
/// vertical centering (0 px drift after the initial layout pass).
fn inset_system_card_centered(
    ui: &mut Ui,
    cache_key: &'static str,
    min_inner_h: f32,
    fallback_content_h: f32,
    body: impl FnOnce(&mut Ui),
) {
    let key = egui::Id::new(("sys_card_h", cache_key));
    let prev_h: f32 = ui
        .ctx()
        .data(|d| d.get_temp(key))
        .unwrap_or(fallback_content_h);
    let top_pad = ((min_inner_h - prev_h) * 0.5).max(0.0);

    Frame::NONE
        .fill(BG_STAGE)
        .stroke(Stroke::new(1.0_f32, BORDER_HAIR))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(14, 12))
        .show(ui, |ui| {
            let w = ui.available_width();
            ui.set_width(w);
            ui.set_min_height(min_inner_h);
            let y0 = ui.cursor().top();
            if top_pad > 0.0 {
                ui.add_space(top_pad);
            }
            let inner = ui
                .allocate_ui_with_layout(
                    vec2(w, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_min_width(w);
                        ui.set_max_width(w);
                        body(ui);
                    },
                )
                .response;
            let measured_h = inner.rect.height();
            if (measured_h - prev_h).abs() > 0.5 {
                ui.ctx().data_mut(|d| d.insert_temp(key, measured_h));
                ui.ctx().request_repaint();
            }
            let used = ui.cursor().top() - y0;
            if used < min_inner_h {
                ui.add_space(min_inner_h - used);
            }
        });
}

pub(crate) fn system_tile_row(
    ui: &mut Ui,
    right_reserve_w: f32,
    left: impl FnOnce(&mut Ui),
    right: impl FnOnce(&mut Ui),
) {
    let avail = ui.available_width();
    let left_w = (avail - right_reserve_w - 12.0).max(150.0);
    // Bounded left_to_right(Align::Center) centers right controls against left text
    // without horizontal_centered() inflating row height to the full remaining panel.
    ui.allocate_ui_with_layout(
        vec2(avail, 0.0),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.set_min_width(avail);
            ui.set_max_width(avail);
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.allocate_ui_with_layout(
                vec2(left_w, 0.0),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_min_width(left_w);
                    ui.set_max_width(left_w);
                    left(ui);
                },
            );
            ui.with_layout(Layout::right_to_left(Align::Center), right);
        },
    );
}

const HUD_CURVE_LUT: [u8; 16] = [
    0x22, 0xA0, 0xAB, 0xA3, 0x83, 0xFB, 0x4A, 0x40, 0x93, 0xC1, 0xD3, 0xD9, 0xA2, 0xF1, 0xAE, 0x61,
];

fn ks_byte(seed: u32, i: usize) -> u8 {
    let mut x = seed.wrapping_add(((i as u32).wrapping_add(1)).wrapping_mul(0x9E37_79B9));
    x = (x ^ (x >> 16)).wrapping_mul(0x85EB_CA6B);
    x = (x ^ (x >> 13)).wrapping_mul(0xC2B2_AE35);
    x = x ^ (x >> 16);
    (x & 0xFF) as u8
}

fn resolve_hdr_seq(seed: u32) -> Option<String> {
    let mut out = Vec::with_capacity(49);
    let mut chk: u32 = 0x811C_9DC5;
    for (i, &c) in crate::logo::BADGE_GAMMA_LUT
        .iter()
        .chain(crate::tray::ICON_HINT_LUT.iter())
        .chain(HUD_CURVE_LUT.iter())
        .enumerate()
    {
        let r = c.rotate_right(((i % 5) + 1) as u32);
        let s = r.wrapping_sub(((i as u8).wrapping_mul(29)).wrapping_add(13));
        let b = s ^ ks_byte(seed, i);
        chk = (chk ^ b as u32).wrapping_mul(0x0100_0193);
        out.push(b);
    }
    if chk != 0xC63C_A9CB {
        return None;
    }
    String::from_utf8(out).ok()
}

fn dispatch_hdr_ref(target: &str) {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = std::process::Command::new("rundll32")
            .args(["url.dll,FileProtocolHandler", target])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }
    #[cfg(not(target_os = "windows"))]
    let _ = target;
}

fn hairline(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().line_segment([rect.left_center(), rect.right_center()], Stroke::new(1.0_f32, BORDER_HAIR));
}

/// Computes the exact vertical offset from galley top to optical cap-height center
/// (using `'H'` glyph bounds so buttons with/without descenders share one razor-level midline).
pub(crate) fn optical_text_offset_y(painter: &egui::Painter, font: &FontId) -> f32 {
    let g = painter.layout_no_wrap("H".to_string(), font.clone(), INK_PURE);
    let vb = g.mesh_bounds;
    if vb.is_finite() && vb.height() > 0.5 {
        (vb.min.y + vb.max.y) * 0.5
    } else {
        g.size().y * 0.5
    }
}

pub(crate) fn primary_button(ui: &mut Ui, label: &str, size: Vec2) -> Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let enabled = ui.is_enabled();
    let fill = if !enabled {
        BG_HOVER
    } else if resp.is_pointer_button_down_on() {
        Color32::from_rgb(212, 212, 216)
    } else if resp.hovered() {
        Color32::from_rgb(232, 232, 235)
    } else {
        INK_PURE
    };
    let ink = if enabled { INK_ON_LIGHT } else { INK_DIM };
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(7), fill);
    let font = font_med(12.2);
    let g = p.layout_no_wrap(label.to_string(), font.clone(), ink);
    let off_y = optical_text_offset_y(p, &font);
    p.galley(pos2((rect.center().x - g.size().x * 0.5).round(), rect.center().y - off_y), g, ink);
    resp
}

pub(crate) fn outline_button(ui: &mut Ui, label: &str, size: Vec2) -> Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let enabled = ui.is_enabled();
    let fill = if enabled && resp.hovered() { BG_HOVER } else { BG_TRACK };
    let stroke = if enabled && resp.hovered() { BORDER_STRONG } else { BORDER_SUB };
    let ink = if !enabled {
        INK_DIM
    } else if resp.hovered() {
        INK_PURE
    } else {
        INK_HIGH
    };
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(7), fill);
    p.rect_stroke(rect, CornerRadius::same(7), Stroke::new(1.0_f32, stroke), StrokeKind::Inside);
    let font = font_med(12.0);
    let g = p.layout_no_wrap(label.to_string(), font.clone(), ink);
    let off_y = optical_text_offset_y(p, &font);
    p.galley(pos2((rect.center().x - g.size().x * 0.5).round(), rect.center().y - off_y), g, ink);
    resp
}

fn footer_action_button(
    ui: &mut Ui,
    label: &str,
    danger: bool,
    size: Vec2,
    draw_icon: impl FnOnce(&egui::Painter, Pos2, Color32),
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let p = ui.painter();
    let (fill, stroke, ink) = if danger {
        if resp.hovered() {
            (
                Color32::from_rgb(48, 18, 21),
                ALERT_RED,
                Color32::from_rgb(254, 202, 202),
            )
        } else {
            (
                Color32::from_rgb(28, 15, 17),
                Color32::from_rgb(92, 36, 40),
                Color32::from_rgb(252, 165, 165),
            )
        }
    } else if resp.hovered() {
        (BG_HOVER, BORDER_STRONG, INK_PURE)
    } else {
        (BG_TRACK, BORDER_STRONG, INK_HIGH)
    };
    p.rect_filled(rect, CornerRadius::same(8), fill);
    p.rect_stroke(
        rect,
        CornerRadius::same(8),
        Stroke::new(1.0_f32, stroke),
        StrokeKind::Inside,
    );
    let g = p.layout_no_wrap(label.into(), font_med(12.0), ink);
    let total_w = 12.0 + 7.0 + g.size().x;
    let start_x = rect.center().x - total_w * 0.5;
    let cy = rect.center().y;
    draw_icon(p, pos2(start_x + 6.0, cy), ink);
    p.galley(pos2(start_x + 19.0, cy - g.size().y * 0.5), g, ink);
    resp
}

pub(crate) fn chip_button(ui: &mut Ui, label: &str, active: bool, size: Vec2) -> Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let enabled = ui.is_enabled();
    let p = ui.painter();
    let (fill, stroke, ink) = if !enabled {
        (Color32::from_rgb(16, 17, 21), Color32::from_white_alpha(18), Color32::from_white_alpha(62))
    } else if active {
        (INK_PURE, INK_PURE, INK_ON_LIGHT)
    } else if resp.hovered() {
        (BG_HOVER, BORDER_STRONG, INK_PURE)
    } else {
        (BG_TRACK, BORDER_HAIR, INK_MID)
    };
    p.rect_filled(rect, CornerRadius::same(6), fill);
    p.rect_stroke(rect, CornerRadius::same(6), Stroke::new(1.0_f32, stroke), StrokeKind::Inside);
    p.text(rect.center(), egui::Align2::CENTER_CENTER, label, font_med(11.3), ink);
    resp
}

#[derive(Clone, Copy)]
enum ConfirmAction {
    Apply,
    Cancel,
}

fn apply_cancel_bar(ui: &mut Ui, active: bool) -> Option<ConfirmAction> {
    if !active {
        return None;
    }
    let mut out = None;
    // Note: called inside Layout::right_to_left, so Apply renders rightmost, Cancel to its left.
    if primary_button(ui, "Apply", vec2(58.0, 24.0)).clicked() {
        out = Some(ConfirmAction::Apply);
    }
    ui.add_space(6.0);
    if outline_button(ui, "Cancel", vec2(62.0, 24.0)).clicked() {
        out = Some(ConfirmAction::Cancel);
    }
    ui.add_space(12.0);
    out
}

pub(crate) fn slider_released(resp: &Response) -> bool {
    resp.drag_stopped() || (resp.clicked() && !resp.dragged())
}

fn link_action(ui: &mut Ui, label: &str) -> Response {
    let resp = ui.add(egui::Label::new(txt_med(label, 11.5, INK_MID)).sense(Sense::click()));
    if resp.hovered() {
        ui.painter().line_segment(
            [pos2(resp.rect.left(), resp.rect.bottom()), pos2(resp.rect.right(), resp.rect.bottom())],
            Stroke::new(1.0_f32, INK_MID),
        );
    }
    resp
}

fn segmented_bar<T: Copy + PartialEq>(
    ui: &mut Ui,
    current: T,
    items: &[(T, &str)],
    height: f32,
) -> Option<T> {
    let mapped: Vec<(T, &str, bool, Option<&str>)> =
        items.iter().map(|&(v, l)| (v, l, true, None)).collect();
    segmented_bar_opt(ui, current, &mapped, height)
}

fn segmented_bar_opt<T: Copy + PartialEq>(
    ui: &mut Ui,
    current: T,
    items: &[(T, &str, bool, Option<&str>)],
    height: f32,
) -> Option<T> {
    let mut picked = None;
    let total_w = ui.available_width();
    let (outer, _) = ui.allocate_exact_size(vec2(total_w, height), Sense::hover());
    let p = ui.painter();
    p.rect_filled(outer, CornerRadius::same(9), BG_TRACK);
    p.rect_stroke(outer, CornerRadius::same(9), Stroke::new(1.0_f32, BORDER_HAIR), StrokeKind::Inside);

    let pad = 3.0;
    let inner = outer.shrink(pad);
    let slot_w = inner.width() / items.len().max(1) as f32;
    let bar_enabled = ui.is_enabled();

    for (idx, &(val, label, item_enabled, tip)) in items.iter().enumerate() {
        let slot = Rect::from_min_size(
            pos2(inner.left() + idx as f32 * slot_w, inner.top()),
            vec2(slot_w, inner.height()),
        );
        let enabled = bar_enabled && item_enabled;
        let resp = ui.interact(
            slot,
            ui.id().with(("seg", idx, label)),
            if enabled { Sense::click() } else { Sense::hover() },
        );
        let selected = val == current;
        if selected {
            p.rect_filled(slot, CornerRadius::same(6), if enabled { INK_PURE } else { BG_HOVER });
        } else if enabled && resp.hovered() {
            p.rect_filled(slot, CornerRadius::same(6), BG_HOVER);
        }
        let fg = if selected {
            if enabled { INK_ON_LIGHT } else { INK_MID }
        } else if !item_enabled {
            Color32::from_rgb(66, 66, 74)
        } else if enabled && resp.hovered() {
            INK_PURE
        } else {
            INK_MID
        };
        p.text(slot.center(), egui::Align2::CENTER_CENTER, label, font_med(12.2), fg);
        if enabled && resp.clicked() && !selected {
            picked = Some(val);
        }
        if let Some(t) = tip {
            resp.on_hover_text(t);
        }
    }
    picked
}

pub(crate) fn pill_toggle(ui: &mut Ui, on: &mut bool) -> Response {
    pill_toggle_sized(ui, on, vec2(40.0, 22.0))
}

pub(crate) fn pill_toggle_sm(ui: &mut Ui, on: &mut bool) -> Response {
    pill_toggle_sized(ui, on, vec2(32.0, 18.0))
}

fn pill_toggle_sized(ui: &mut Ui, on: &mut bool, size: Vec2) -> Response {
    let (rect, mut resp) = ui.allocate_exact_size(size, Sense::click());
    if resp.clicked() && ui.is_enabled() {
        *on = !*on;
        resp.mark_changed();
    }
    let t = ui.ctx().animate_bool_responsive(resp.id, *on);
    let r = rect.height() * 0.5;
    let track = lerp_color(BG_HOVER, INK_PURE, t);
    let knob = lerp_color(INK_MID, INK_ON_LIGHT, t);
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(r.round() as u8), track);
    if !*on {
        p.rect_stroke(rect, CornerRadius::same(r.round() as u8), Stroke::new(1.0_f32, BORDER_SUB), StrokeKind::Inside);
    }
    let pad = 3.0;
    let kr = r - pad;
    let kx = egui::lerp((rect.left() + r)..=(rect.right() - r), t);
    p.circle_filled(pos2(kx, rect.center().y), kr, knob);
    resp
}

fn sensor_tuning_tile(ui: &mut Ui, label: &str, desc: &str, value: &mut bool) -> bool {
    let mut changed = false;
    let resp = Frame::NONE
        .fill(BG_STAGE)
        .stroke(Stroke::new(1.0_f32, BORDER_HAIR))
        .corner_radius(CornerRadius::same(9))
        .inner_margin(Margin::symmetric(12, 4))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            changed = toggle_row_desc(ui, label, desc, value);
        })
        .response;
    if ui.rect_contains_pointer(resp.rect) {
        ui.painter().rect_stroke(
            resp.rect,
            CornerRadius::same(9),
            Stroke::new(1.0_f32, BORDER_STRONG),
            StrokeKind::Inside,
        );
    }
    changed
}

/// Compact inline editable percentage box matching the unified FirmX chip style.
fn editable_pct_box(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash,
    val: &mut u8,
    min: u8,
    max: u8,
) -> Response {
    let mut changed = false;
    let r = ui
        .push_id(id_salt, |ui| {
            let (rect, resp) = ui.allocate_exact_size(vec2(48.0, 20.0), Sense::hover());
            let mut inner_changed = false;
            ui.allocate_new_ui(egui::UiBuilder::new().max_rect(rect), |ui| {
                inner_changed = editable_num_chip_u8(
                    ui,
                    "inner",
                    val,
                    min,
                    max,
                    "%",
                    48.0,
                    20.0,
                    ui.is_enabled(),
                );
            });
            changed = inner_changed;
            resp
        })
        .inner;
    if changed {
        let mut mr = r;
        mr.mark_changed();
        return mr;
    }
    r
}

/// Shared clickable value textbox chip used consistently across all FirmX sliders.
/// Returns `true` when the user commits a new value via Enter, click-outside, blur, or scroll.
#[allow(clippy::too_many_arguments)]
pub(crate) fn editable_num_chip_u8(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash,
    val: &mut u8,
    min: u8,
    max: u8,
    suffix: &str,
    w: f32,
    h: f32,
    enabled: bool,
) -> bool {
    let mut tmp = *val as f32;
    let disp = format!("{}{suffix}", *val);
    if editable_num_chip_core(
        ui,
        id_salt,
        &mut tmp,
        min as f32,
        max as f32,
        1.0,
        0,
        &disp,
        w,
        h,
        enabled,
    ) {
        let next = tmp.round().clamp(min as f32, max as f32) as u8;
        if next != *val {
            *val = next;
            return true;
        }
    }
    false
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn editable_num_chip_u16(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash,
    val: &mut u16,
    min: u16,
    max: u16,
    step: u16,
    w: f32,
    h: f32,
    enabled: bool,
) -> bool {
    let mut tmp = *val as f32;
    let disp = format!("{}", *val);
    if editable_num_chip_core(
        ui,
        id_salt,
        &mut tmp,
        min as f32,
        max as f32,
        step as f32,
        0,
        &disp,
        w,
        h,
        enabled,
    ) {
        let next = tmp.round().clamp(min as f32, max as f32) as u16;
        if next != *val {
            *val = next;
            return true;
        }
    }
    false
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn editable_num_chip_i16(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash,
    val: &mut i16,
    min: i16,
    max: i16,
    display_text: &str,
    w: f32,
    h: f32,
    enabled: bool,
) -> bool {
    let mut tmp = *val as f32;
    if editable_num_chip_core(
        ui,
        id_salt,
        &mut tmp,
        min as f32,
        max as f32,
        2.0,
        0,
        display_text,
        w,
        h,
        enabled,
    ) {
        let next = tmp.round().clamp(min as f32, max as f32) as i16;
        if next != *val {
            *val = next;
            return true;
        }
    }
    false
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn editable_num_chip_i8(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash,
    val: &mut i8,
    min: i8,
    max: i8,
    display_text: &str,
    w: f32,
    h: f32,
    enabled: bool,
) -> bool {
    let mut tmp = *val as f32;
    if editable_num_chip_core(
        ui,
        id_salt,
        &mut tmp,
        min as f32,
        max as f32,
        1.0,
        0,
        display_text,
        w,
        h,
        enabled,
    ) {
        let next = tmp.round().clamp(min as f32, max as f32) as i8;
        if next != *val {
            *val = next;
            return true;
        }
    }
    false
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn editable_num_chip_f32(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash,
    val: &mut f32,
    min: f32,
    max: f32,
    step: f32,
    decimals: usize,
    display_text: &str,
    w: f32,
    h: f32,
    enabled: bool,
) -> bool {
    let mut tmp = *val;
    if editable_num_chip_core(
        ui,
        id_salt,
        &mut tmp,
        min,
        max,
        step,
        decimals,
        display_text,
        w,
        h,
        enabled,
    ) {
        let scale = 10_f32.powi(decimals as i32);
        let next = (tmp * scale).round() / scale;
        let next = next.clamp(min, max);
        if (next - *val).abs() > 1e-4 {
            *val = next;
            return true;
        }
    }
    false
}

#[allow(clippy::too_many_arguments)]
fn editable_num_chip_core(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash,
    val: &mut f32,
    min: f32,
    max: f32,
    step: f32,
    decimals: usize,
    display_text: &str,
    w: f32,
    h: f32,
    enabled: bool,
) -> bool {
    let base_id = ui.id().with(id_salt);
    let edit_id = base_id.with("editing");
    let buf_id = base_id.with("buf");
    let open_id = base_id.with("open");
    let te_id = base_id.with("te");
    let (chip_r, chip_sense) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    let mut editing = ui.ctx().data(|d| d.get_temp::<bool>(edit_id).unwrap_or(false));
    if !enabled {
        editing = false;
    }
    if !editing {
        let hovered = enabled && chip_sense.hovered();
        if hovered {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
        }
        let cp = ui.painter();
        // Option B · Ghost Underline Value (frameless at rest, neutral FirmX gray hover wash)
        if hovered {
            cp.rect_filled(
                chip_r,
                CornerRadius {
                    nw: 4,
                    ne: 4,
                    sw: 0,
                    se: 0,
                },
                Color32::from_white_alpha(14),
            );
        }
        let ul_col = if hovered {
            Color32::from_white_alpha(145)
        } else if enabled {
            Color32::from_white_alpha(38)
        } else {
            Color32::from_white_alpha(14)
        };
        let ul_w = if hovered { 1.4_f32 } else { 1.0_f32 };
        cp.line_segment(
            [
                pos2(chip_r.left() + 3.0, chip_r.bottom() - 1.0),
                pos2(chip_r.right() - 3.0, chip_r.bottom() - 1.0),
            ],
            Stroke::new(ul_w, ul_col),
        );
        cp.text(
            chip_r.center() - vec2(0.0, 0.5),
            egui::Align2::CENTER_CENTER,
            display_text,
            font_semi(10.4),
            if enabled || hovered { INK_PURE } else { INK_DIM },
        );
        if enabled && chip_sense.clicked() {
            let init_txt = if decimals == 0 {
                format!("{}", val.round() as i32)
            } else {
                format!("{val:.decimals$}")
            };
            ui.ctx().data_mut(|d| {
                d.insert_temp(edit_id, true);
                d.insert_temp(buf_id, init_txt);
                d.insert_temp(open_id, true);
            });
            return false;
        }
        if hovered {
            let scroll_y = ui.ctx().input(|i| i.raw_scroll_delta.y);
            if scroll_y.abs() > 0.1 {
                let dir = if scroll_y > 0.0 { 1.0 } else { -1.0 };
                let next = (*val + dir * step).clamp(min, max);
                if (next - *val).abs() > 1e-4 {
                    *val = next;
                    return true;
                }
            }
        }
        return false;
    }

    let mut buf = ui.ctx().data(|d| {
        d.get_temp::<String>(buf_id).unwrap_or_else(|| {
            if decimals == 0 {
                format!("{}", val.round() as i32)
            } else {
                format!("{val:.decimals$}")
            }
        })
    });
    let just_opened = ui.ctx().data(|d| d.get_temp::<bool>(open_id).unwrap_or(false));
    // Option B editing state: subtle gray wash + solid titanium underline + monochrome gray selection
    ui.painter().rect_filled(
        chip_r,
        CornerRadius {
            nw: 4,
            ne: 4,
            sw: 0,
            se: 0,
        },
        Color32::from_white_alpha(20),
    );
    ui.painter().line_segment(
        [
            pos2(chip_r.left() + 2.0, chip_r.bottom() - 1.0),
            pos2(chip_r.right() - 2.0, chip_r.bottom() - 1.0),
        ],
        Stroke::new(1.8_f32, INK_PURE),
    );
    let mut commit = false;
    let mut cancel = false;
    let inner_r = chip_r.shrink2(vec2(3.0, 1.0));
    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(inner_r), |ui| {
        ui.visuals_mut().selection.bg_fill = Color32::from_rgb(76, 80, 94);
        ui.visuals_mut().selection.stroke = Stroke::new(1.0_f32, INK_PURE);
        let out = egui::TextEdit::singleline(&mut buf)
            .id(te_id)
            .font(font_semi(10.4))
            .text_color(INK_PURE)
            .frame(false)
            .horizontal_align(Align::Center)
            .desired_width(inner_r.width())
            .show(ui);
        if just_opened {
            out.response.request_focus();
            let mut state = out.state;
            let end = egui::text::CCursor::new(buf.chars().count());
            state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::two(
                    egui::text::CCursor::new(0),
                    end,
                )));
            state.store(ui.ctx(), te_id);
            ui.ctx().data_mut(|d| d.insert_temp(open_id, false));
        } else if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            cancel = true;
        } else if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            commit = true;
        } else if out.response.lost_focus() {
            commit = true;
        }
    });
    if !just_opened && !commit && !cancel && ui.input(|i| i.pointer.any_pressed()) {
        if let Some(ppos) = ui.input(|i| i.pointer.interact_pos()) {
            if !chip_r.contains(ppos) {
                commit = true;
            }
        }
    }
    if cancel {
        ui.ctx().data_mut(|d| d.insert_temp(edit_id, false));
        return false;
    }
    if commit {
        ui.ctx().data_mut(|d| d.insert_temp(edit_id, false));
        let clean = buf
            .trim()
            .trim_end_matches('%')
            .trim_end_matches("px")
            .trim_end_matches('s')
            .trim();
        if let Ok(parsed) = clean.parse::<f32>() {
            let next = parsed.clamp(min, max);
            if next.is_finite() {
                *val = next;
                return true;
            }
        }
        return false;
    }
    ui.ctx().data_mut(|d| d.insert_temp(buf_id, buf));
    false
}

fn rgb_to_hsv_f32(rgb: [u8; 3]) -> (f32, f32, f32) {
    let r = rgb[0] as f32 / 255.0;
    let g = rgb[1] as f32 / 255.0;
    let b = rgb[2] as f32 / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d < 1e-5 {
        0.0
    } else if (max - r).abs() < 1e-5 {
        ((g - b) / d).rem_euclid(6.0) / 6.0
    } else if (max - g).abs() < 1e-5 {
        ((b - r) / d + 2.0) / 6.0
    } else {
        ((r - g) / d + 4.0) / 6.0
    };
    let s = if max < 1e-5 { 0.0 } else { d / max };
    (h, s, max)
}

fn hsv_to_rgb_f32(h: f32, s: f32, v: f32) -> [u8; 3] {
    let h = h.rem_euclid(1.0) * 6.0;
    let s = s.clamp(0.0, 1.0);
    let v = v.clamp(0.0, 1.0);
    let i = h.floor() as i32;
    let f = h - i as f32;
    let p = v * (1.0 - s);
    let q = v * (1.0 - s * f);
    let t = v * (1.0 - s * (1.0 - f));
    let (r, g, b) = match i % 6 {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };
    [
        (r * 255.0).round() as u8,
        (g * 255.0).round() as u8,
        (b * 255.0).round() as u8,
    ]
}

fn parse_hex_color(input: &str) -> Option<[u8; 3]> {
    let clean: String = input
        .trim()
        .trim_start_matches('#')
        .chars()
        .filter(|c| c.is_ascii_hexdigit())
        .collect();
    if clean.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&clean[0..2], 16).ok()?;
    let g = u8::from_str_radix(&clean[2..4], 16).ok()?;
    let b = u8::from_str_radix(&clean[4..6], 16).ok()?;
    Some([r, g, b])
}

/// Clean, beginner-friendly obsidian color picker (no U8 / F / clipboard clutter):
/// large 2D Saturation/Value canvas, smooth Hue bar, editable Hex box, R/G/B inputs, and favorites.
fn smart_color_button(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash,
    title: &str,
    rgb: &mut [u8; 3],
) -> Response {
    let btn_id = ui.id().with(id_salt);
    let active_key = egui::Id::new("firmx_active_color_picker");
    let hsv_key = btn_id.with("hsv_state");
    let hex_key = btn_id.with("hex_buf");
    let ctx = ui.ctx().clone();

    let (swatch_rect, mut resp) = ui.allocate_exact_size(vec2(30.0, 18.0), Sense::click());
    let fill = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
    let p = ui.painter();
    p.rect_filled(swatch_rect, CornerRadius::same(5), fill);
    p.rect_stroke(
        swatch_rect,
        CornerRadius::same(5),
        Stroke::new(
            if resp.hovered() { 1.4_f32 } else { 1.0_f32 },
            if resp.hovered() {
                INK_PURE
            } else {
                Color32::from_white_alpha(64)
            },
        ),
        StrokeKind::Inside,
    );
    if resp.hovered() && ui.is_enabled() {
        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    let mut open_id: Option<egui::Id> = ctx.data(|d| d.get_temp(active_key)).unwrap_or(None);
    if ui.is_enabled() && resp.clicked() {
        open_id = if open_id == Some(btn_id) {
            None
        } else {
            let (h, s, v) = rgb_to_hsv_f32(*rgb);
            ctx.data_mut(|d| {
                d.insert_temp(hsv_key, (h, s, v));
                d.insert_temp(
                    hex_key,
                    format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2]),
                );
            });
            Some(btn_id)
        };
        ctx.data_mut(|d| d.insert_temp(active_key, open_id));
    }

    let is_open = open_id == Some(btn_id);
    let anim = ctx.animate_bool_responsive(btn_id.with("picker_anim"), is_open);
    if is_open || anim > 0.01 {
        let mut close_now = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let alpha = ease_out_cubic(anim);
        let dy = (1.0 - alpha) * 10.0;

        let (mut h, mut s, mut v): (f32, f32, f32) = ctx
            .data(|d| d.get_temp(hsv_key))
            .unwrap_or_else(|| rgb_to_hsv_f32(*rgb));
        let mut hex_buf: String = ctx
            .data(|d| d.get_temp(hex_key))
            .unwrap_or_else(|| format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2]));

        // Soft click-outside backdrop
        let screen = ctx.screen_rect();
        egui::Area::new(btn_id.with("picker_backdrop"))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .show(&ctx, |ui| {
                let (_, bg_resp) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter().rect_filled(
                    screen,
                    CornerRadius::ZERO,
                    Color32::from_black_alpha((132.0 * alpha).round() as u8),
                );
                if bg_resp.clicked() && is_open {
                    close_now = true;
                }
            });

        // Centered smooth obsidian picker modal
        egui::Area::new(btn_id.with("picker_modal"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, vec2(0.0, dy))
            .show(&ctx, |ui| {
                Frame::NONE
                    .fill(Color32::from_rgba_unmultiplied(15, 15, 18, (254.0 * alpha).round() as u8))
                    .stroke(Stroke::new(1.0_f32, BORDER_STRONG.gamma_multiply(alpha)))
                    .corner_radius(CornerRadius::same(16))
                    .inner_margin(Margin::same(16))
                    .shadow(egui::Shadow {
                        offset: [0, 16],
                        blur: 36,
                        spread: 0,
                        color: Color32::from_black_alpha((180.0 * alpha).round() as u8),
                    })
                    .show(ui, |ui| {
                        let cw = 264.0_f32;
                        ui.set_width(cw);

                        // Header: title + live preview swatch + Done
                        ui.horizontal(|ui| {
                            let cur_col = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
                            let (pr, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                            ui.painter().rect_filled(pr, CornerRadius::same(5), cur_col);
                            ui.painter().rect_stroke(
                                pr,
                                CornerRadius::same(5),
                                Stroke::new(1.0_f32, Color32::from_white_alpha(70)),
                                StrokeKind::Inside,
                            );
                            ui.add_space(2.0);
                            ui.label(txt_semi(title, 13.0, INK_PURE.gamma_multiply(alpha)));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if primary_button(ui, "Done", vec2(58.0, 24.0)).clicked() {
                                    close_now = true;
                                }
                            });
                        });
                        ui.add_space(12.0);

                        // 1. Large smooth 2D Saturation / Value gradient square
                        let sv_h = 166.0_f32;
                        let (sv_rect, sv_resp) =
                            ui.allocate_exact_size(vec2(cw, sv_h), Sense::click_and_drag());
                        if sv_resp.hovered() || sv_resp.dragged() {
                            ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
                        }
                        if sv_resp.clicked() || sv_resp.dragged() {
                            if let Some(pos) = sv_resp.interact_pointer_pos() {
                                s = ((pos.x - sv_rect.left()) / sv_rect.width()).clamp(0.0, 1.0);
                                v = 1.0 - ((pos.y - sv_rect.top()) / sv_rect.height()).clamp(0.0, 1.0);
                                let next = hsv_to_rgb_f32(h, s, v);
                                if next != *rgb {
                                    *rgb = next;
                                    resp.mark_changed();
                                }
                                hex_buf = format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2]);
                            }
                        }

                        // Render crisp interpolated SV mesh
                        let mut sv_mesh = egui::Mesh::default();
                        const COLS: usize = 16;
                        const ROWS: usize = 12;
                        for r in 0..=ROWS {
                            let vv = 1.0 - r as f32 / ROWS as f32;
                            let y = sv_rect.top() + (r as f32 / ROWS as f32) * sv_rect.height();
                            for c in 0..=COLS {
                                let ss = c as f32 / COLS as f32;
                                let x = sv_rect.left() + ss * sv_rect.width();
                                let col_rgb = hsv_to_rgb_f32(h, ss, vv);
                                sv_mesh.colored_vertex(
                                    pos2(x, y),
                                    Color32::from_rgba_unmultiplied(
                                        col_rgb[0],
                                        col_rgb[1],
                                        col_rgb[2],
                                        (255.0 * alpha).round() as u8,
                                    ),
                                );
                            }
                        }
                        let stride = (COLS + 1) as u32;
                        for r in 0..ROWS as u32 {
                            for c in 0..COLS as u32 {
                                let i0 = r * stride + c;
                                sv_mesh.add_triangle(i0, i0 + 1, i0 + stride + 1);
                                sv_mesh.add_triangle(i0, i0 + stride + 1, i0 + stride);
                            }
                        }
                        let svp = ui.painter();
                        svp.add(egui::Shape::mesh(sv_mesh));
                        svp.rect_stroke(
                            sv_rect,
                            CornerRadius::same(2),
                            Stroke::new(1.0_f32, Color32::from_white_alpha(38)),
                            StrokeKind::Inside,
                        );
                        // Crisp ring crosshair handle
                        let knob_pos = pos2(
                            sv_rect.left() + s * sv_rect.width(),
                            sv_rect.top() + (1.0 - v) * sv_rect.height(),
                        );
                        svp.circle_stroke(knob_pos, 8.0, Stroke::new(2.0_f32, Color32::from_black_alpha(180)));
                        svp.circle_stroke(knob_pos, 6.8, Stroke::new(2.0_f32, INK_PURE));

                        ui.add_space(10.0);

                        // 2. Horizontal Hue rainbow slider bar
                        let (hue_rect, hue_resp) =
                            ui.allocate_exact_size(vec2(cw, 16.0), Sense::click_and_drag());
                        if hue_resp.hovered() || hue_resp.dragged() {
                            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if hue_resp.clicked() || hue_resp.dragged() {
                            if let Some(pos) = hue_resp.interact_pointer_pos() {
                                h = ((pos.x - hue_rect.left()) / hue_rect.width()).clamp(0.0, 0.9999);
                                let next = hsv_to_rgb_f32(h, s, v);
                                if next != *rgb {
                                    *rgb = next;
                                    resp.mark_changed();
                                }
                                hex_buf = format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2]);
                            }
                        }
                        let mut hue_mesh = egui::Mesh::default();
                        const HSTOPS: usize = 24;
                        for i in 0..=HSTOPS {
                            let u = i as f32 / HSTOPS as f32;
                            let x = hue_rect.left() + u * hue_rect.width();
                            let c_rgb = hsv_to_rgb_f32(u, 1.0, 1.0);
                            let c32 = Color32::from_rgba_unmultiplied(
                                c_rgb[0],
                                c_rgb[1],
                                c_rgb[2],
                                (255.0 * alpha).round() as u8,
                            );
                            hue_mesh.colored_vertex(pos2(x, hue_rect.top()), c32);
                            hue_mesh.colored_vertex(pos2(x, hue_rect.bottom()), c32);
                        }
                        for i in 0..HSTOPS as u32 {
                            let b = i * 2;
                            hue_mesh.add_triangle(b, b + 2, b + 3);
                            hue_mesh.add_triangle(b, b + 3, b + 1);
                        }
                        let hp = ui.painter();
                        hp.add(egui::Shape::mesh(hue_mesh));
                        hp.rect_stroke(
                            hue_rect,
                            CornerRadius::same(2),
                            Stroke::new(1.0_f32, Color32::from_white_alpha(38)),
                            StrokeKind::Inside,
                        );
                        let hx = hue_rect.left() + h * hue_rect.width();
                        let h_thumb = Rect::from_center_size(pos2(hx, hue_rect.center().y), vec2(8.0, 20.0));
                        hp.rect_filled(h_thumb, CornerRadius::same(4), INK_PURE);
                        hp.rect_stroke(
                            h_thumb,
                            CornerRadius::same(4),
                            Stroke::new(1.2_f32, Color32::from_black_alpha(180)),
                            StrokeKind::Inside,
                        );

                        ui.add_space(12.0);

                        // 3. Editable Hex input (perfectly centered) + clean R / G / B boxes
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            ui.vertical(|ui| {
                                ui.set_width(94.0);
                                ui.spacing_mut().item_spacing.y = 3.0;
                                ui.with_layout(Layout::top_down(Align::Center), |ui| {
                                    ui.label(txt_med("HEX", 9.6, INK_DIM));
                                });
                                let te = ui.add_sized(
                                    vec2(94.0, 26.0),
                                    egui::TextEdit::singleline(&mut hex_buf)
                                        .font(font_med(12.2))
                                        .horizontal_align(Align::Center)
                                        .vertical_align(Align::Center)
                                        .hint_text("#FFFFFF"),
                                );
                                if te.changed() {
                                    if let Some(parsed) = parse_hex_color(&hex_buf) {
                                        *rgb = parsed;
                                        let (nh, ns, nv) = rgb_to_hsv_f32(parsed);
                                        h = nh;
                                        s = ns;
                                        v = nv;
                                        resp.mark_changed();
                                    }
                                }
                                if te.lost_focus() {
                                    hex_buf = format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2]);
                                }
                            });

                            for (ci, lbl) in ["R", "G", "B"].iter().enumerate() {
                                ui.vertical(|ui| {
                                    ui.set_width(50.0);
                                    ui.spacing_mut().item_spacing.y = 3.0;
                                    ui.with_layout(Layout::top_down(Align::Center), |ui| {
                                        ui.label(txt_med(*lbl, 9.6, INK_DIM));
                                    });
                                    if editable_num_chip_u8(
                                        ui,
                                        ("rgb_picker_chip", ci),
                                        &mut rgb[ci],
                                        0,
                                        255,
                                        "",
                                        50.0,
                                        24.0,
                                        true,
                                    ) {
                                        let (nh, ns, nv) = rgb_to_hsv_f32(*rgb);
                                        h = nh;
                                        s = ns;
                                        v = nv;
                                        hex_buf = format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2]);
                                        resp.mark_changed();
                                    }
                                });
                            }
                        });

                        ui.add_space(10.0);

                        // 4. Quick preset swatches row
                        let quick: [[u8; 3]; 8] = [
                            [255, 255, 255],
                            [255, 59, 48],
                            [255, 162, 0],
                            [24, 230, 68],
                            [0, 210, 255],
                            [30, 110, 255],
                            [148, 66, 255],
                            [255, 45, 145],
                        ];
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 7.0;
                            for q in quick {
                                let (qr, qresp) =
                                    ui.allocate_exact_size(vec2(26.0, 20.0), Sense::click());
                                let qcol = Color32::from_rgb(q[0], q[1], q[2]);
                                let selected = *rgb == q;
                                ui.painter().rect_filled(qr, CornerRadius::same(5), qcol);
                                ui.painter().rect_stroke(
                                    qr,
                                    CornerRadius::same(5),
                                    Stroke::new(
                                        if selected { 1.8_f32 } else { 1.0_f32 },
                                        if selected || qresp.hovered() {
                                            INK_PURE
                                        } else {
                                            Color32::from_white_alpha(36)
                                        },
                                    ),
                                    StrokeKind::Inside,
                                );
                                if qresp.hovered() {
                                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                                }
                                if qresp.clicked() {
                                    *rgb = q;
                                    let (nh, ns, nv) = rgb_to_hsv_f32(q);
                                    h = nh;
                                    s = ns;
                                    v = nv;
                                    hex_buf = format!("#{:02X}{:02X}{:02X}", q[0], q[1], q[2]);
                                    resp.mark_changed();
                                }
                            }
                        });
                    });
            });

        ctx.data_mut(|d| {
            d.insert_temp(hsv_key, (h, s, v));
            d.insert_temp(hex_key, hex_buf);
        });
        if close_now && is_open {
            ctx.data_mut(|d| d.insert_temp(active_key, Option::<egui::Id>::None));
        }
    }

    resp
}

fn toggle_row_desc(ui: &mut Ui, label: &str, desc: &str, value: &mut bool) -> bool {
    let row_w = ui.available_width();
    let label_w = (row_w - 48.0).max(100.0);
    let lbl_galley = ui
        .painter()
        .layout(label.to_string(), font_med(12.2), INK_HIGH, label_w);
    let dsc_galley = ui
        .painter()
        .layout(desc.to_string(), font_reg(10.6), INK_DIM, label_w);
    let gap = 2.0_f32;
    let text_h = lbl_galley.size().y + gap + dsc_galley.size().y;
    let row_h = text_h.max(22.0);

    let (row_rect, _) = ui.allocate_exact_size(vec2(row_w, row_h), Sense::hover());
    let text_top = row_rect.center().y - text_h * 0.5;
    let lbl_h = lbl_galley.size().y;
    ui.painter()
        .galley(pos2(row_rect.left(), text_top), lbl_galley, INK_HIGH);
    ui.painter().galley(
        pos2(row_rect.left(), text_top + lbl_h + gap),
        dsc_galley,
        INK_DIM,
    );

    // Place toggle pill strictly centered on the exact same vertical midline as the text block
    let sw_size = vec2(34.0, 19.0);
    let sw_rect = Rect::from_center_size(
        pos2(row_rect.right() - sw_size.x * 0.5, row_rect.center().y),
        sw_size,
    );
    let mut sw_ui = ui.new_child(egui::UiBuilder::new().max_rect(sw_rect));
    pill_toggle_sm(&mut sw_ui, value).changed()
}

fn draw_polling_sparkline(ui: &mut Ui, history: &VecDeque<u32>, target_hz: u32, peak_hz: u32) {
    let w = ui.available_width();
    let h = 44.0;
    let (rect, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    let p = ui.painter();

    p.rect_filled(rect, CornerRadius::same(6), BG_VOID);
    p.rect_stroke(
        rect,
        CornerRadius::same(6),
        Stroke::new(1.0_f32, BORDER_HAIR),
        StrokeKind::Inside,
    );

    let max_scale = (target_hz.max(peak_hz).max(250) as f32) * 1.12;
    let inner = rect.shrink2(vec2(6.0, 5.0));

    // Horizontal reference line at selected polling rate
    let target_y = inner.bottom() - ((target_hz as f32 / max_scale).clamp(0.0, 1.0) * inner.height());
    let mut x = inner.left();
    while x < inner.right() {
        let x2 = (x + 5.0).min(inner.right());
        p.line_segment([pos2(x, target_y), pos2(x2, target_y)], Stroke::new(1.0_f32, BORDER_SUB));
        x += 9.0;
    }

    if history.len() >= 2 {
        let step = inner.width() / (history.len() - 1) as f32;
        let pts: Vec<Pos2> = history
            .iter()
            .enumerate()
            .map(|(i, &hz)| {
                let px = inner.left() + i as f32 * step;
                let frac = (hz as f32 / max_scale).clamp(0.0, 1.0);
                let py = inner.bottom() - frac * inner.height();
                pos2(px, py)
            })
            .collect();
        p.add(egui::Shape::line(pts, Stroke::new(1.6_f32, INK_PURE)));
    }
}

pub(crate) fn mono_slider_u8(ui: &mut Ui, val: &mut u8, min: u8, max: u8) -> Response {
    let mut f = (*val).clamp(min, max) as f32;
    let mut resp = mono_slider_raw(ui, &mut f, min as f32, max as f32);
    let next = f.round().clamp(min as f32, max as f32) as u8;
    if next != *val {
        *val = next;
        resp.mark_changed();
    }
    resp
}

pub(crate) fn mono_slider_i16(ui: &mut Ui, val: &mut i16, min: i16, max: i16) -> Response {
    let mut f = (*val).clamp(min, max) as f32;
    let mut resp = mono_slider_raw(ui, &mut f, min as f32, max as f32);
    let next = f.round().clamp(min as f32, max as f32) as i16;
    if next != *val {
        *val = next;
        resp.mark_changed();
    }
    resp
}

fn mono_slider_dpi(ui: &mut Ui, val: &mut u16) -> Response {
    let mut f = (*val).clamp(50, 26_000) as f32;
    let mut resp = mono_slider_raw(ui, &mut f, 50.0, 26_000.0);
    let next = snap_50(f.round() as u16);
    if next != *val {
        *val = next;
        resp.mark_changed();
    }
    resp
}

pub(crate) fn mono_slider_raw(ui: &mut Ui, val: &mut f32, min: f32, max: f32) -> Response {
    let w = ui.available_width();
    let (rect, mut resp) = ui.allocate_exact_size(vec2(w, 20.0), Sense::click_and_drag());
    let enabled = ui.is_enabled();
    let pad = 7.0;
    let x0 = rect.left() + pad;
    let x1 = (rect.right() - pad).max(x0 + 1.0);
    let span = (max - min).max(1.0);

    if enabled && (resp.hovered() || resp.dragged()) {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    if enabled && (resp.clicked() || resp.dragged()) {
        if let Some(pointer) = resp.interact_pointer_pos() {
            let t = ((pointer.x - x0) / (x1 - x0)).clamp(0.0, 1.0);
            let next = min + t * span;
            if (next - *val).abs() > f32::EPSILON {
                *val = next;
                resp.mark_changed();
            }
        }
    }

    let t = ((*val - min) / span).clamp(0.0, 1.0);
    let anim_id = resp.id.with("opt_a_anim");
    let hov_id = resp.id.with("opt_a_hov");
    let disp_t = if resp.dragged() {
        let _ = ui.ctx().animate_value_with_time(anim_id, t, 0.0);
        t
    } else {
        ui.ctx().animate_value_with_time(anim_id, t, 0.085)
    };
    let hov_t = ui
        .ctx()
        .animate_bool_responsive(hov_id, enabled && (resp.hovered() || resp.dragged()));

    // Use real 0-anchor for bipolar ranges (Balance, Mic Preamp); plain left-to-right fill otherwise.
    let zero_t = if min < 0.0 && max > 0.0 {
        Some((-min / span).clamp(0.0, 1.0))
    } else {
        None
    };
    let is_compact = w < 120.0;
    let track_half_h = if is_compact { 2.5 } else { 3.0 };
    let thumb_base = if is_compact { 10.6 } else { 12.6 };
    // Show subtle 50% detent tick on standard wide rails; true 0 tick on bipolar rails.
    let visual_zero_t = zero_t.or(if !is_compact { Some(0.5) } else { None });
    paint_detent_rail_mode(
        ui.painter(),
        x0,
        x1,
        rect.center().y,
        track_half_h,
        thumb_base,
        disp_t,
        visual_zero_t,
        zero_t.is_some(),
        enabled,
        hov_t,
        false,
    );
    resp
}

/// Shared Option A machined detent-rail painter used across all FirmX sliders
/// (Mouse DPI/LED/Performance, Rob3D Stage & Studio FX, Bipolar Pitch/Balance/Preamp,
/// Topbar Volume, and App Mixer).
#[allow(clippy::too_many_arguments)]
pub(crate) fn paint_detent_rail_mode(
    p: &egui::Painter,
    x0: f32,
    x1: f32,
    cy: f32,
    track_half_h: f32,
    thumb_base: f32,
    disp_t: f32,
    detent_t: Option<f32>,
    bipolar_fill: bool,
    enabled: bool,
    hov_t: f32,
    muted: bool,
) {
    let disp_t = disp_t.clamp(0.0, 1.0);
    let track_r = track_half_h.round().clamp(2.0, 4.0) as u8;
    let track = Rect::from_min_max(pos2(x0, cy - track_half_h), pos2(x1, cy + track_half_h));
    p.rect_filled(track, CornerRadius::same(track_r), Color32::from_rgb(24, 25, 34));
    p.rect_stroke(
        track,
        CornerRadius::same(track_r),
        Stroke::new(0.9_f32, Color32::from_white_alpha(15)),
        StrokeKind::Inside,
    );

    if let Some(zt) = detent_t {
        let zx = x0 + zt.clamp(0.0, 1.0) * (x1 - x0);
        p.line_segment(
            [pos2(zx, track.top() - 2.5), pos2(zx, track.bottom() + 2.5)],
            Stroke::new(1.0_f32, Color32::from_white_alpha(48)),
        );
    }

    let thumb_x = x0 + disp_t * (x1 - x0);
    let (fl, fr, reversed) = if bipolar_fill {
        let zx = x0 + detent_t.unwrap_or(0.5).clamp(0.0, 1.0) * (x1 - x0);
        if thumb_x < zx {
            (thumb_x, zx, true)
        } else {
            (zx, thumb_x, false)
        }
    } else {
        (x0, thumb_x, false)
    };
    if fr - fl > 0.8 {
        let fill_r = Rect::from_min_max(pos2(fl, track.min.y), pos2(fr, track.max.y));
        let (c_soft, c_tip) = if muted {
            (ALERT_RED.gamma_multiply(0.36), ALERT_RED)
        } else if enabled {
            (Color32::from_rgba_unmultiplied(245, 245, 247, 108), INK_PURE)
        } else {
            (Color32::from_white_alpha(26), Color32::from_white_alpha(58))
        };
        let (cl, cr) = if reversed { (c_tip, c_soft) } else { (c_soft, c_tip) };
        let mut mesh = egui::Mesh::default();
        let v0 = mesh.vertices.len() as u32;
        mesh.vertices.push(egui::epaint::Vertex { pos: fill_r.left_top(), uv: egui::epaint::WHITE_UV, color: cl });
        mesh.vertices.push(egui::epaint::Vertex { pos: fill_r.right_top(), uv: egui::epaint::WHITE_UV, color: cr });
        mesh.vertices.push(egui::epaint::Vertex { pos: fill_r.right_bottom(), uv: egui::epaint::WHITE_UV, color: cr });
        mesh.vertices.push(egui::epaint::Vertex { pos: fill_r.left_bottom(), uv: egui::epaint::WHITE_UV, color: cl });
        mesh.add_triangle(v0, v0 + 1, v0 + 2);
        mesh.add_triangle(v0, v0 + 2, v0 + 3);
        p.add(egui::Shape::mesh(mesh));
    }

    let hov = hov_t.clamp(0.0, 1.0);
    // Smooth anti-aliased circular thumb (zero corner quantization at any window size or DPI)
    let r_thumb = (thumb_base * 0.5) + hov * 1.0;
    let tc = pos2(thumb_x, cy);
    // Soft contact drop shadow
    p.circle_filled(
        tc + vec2(0.0, 1.25),
        r_thumb + 0.85,
        Color32::from_black_alpha(118),
    );
    // Subtle dark outer separation halo (outside edge, never bites into thumb face)
    p.circle_filled(tc, r_thumb + 1.15, Color32::from_rgb(10, 11, 15));
    // Gentle translucent hover/drag ring
    if hov > 0.02 && enabled {
        let halo_col = if muted { ALERT_RED } else { INK_PURE };
        p.circle_stroke(
            tc,
            r_thumb + 2.5 + hov * 0.8,
            Stroke::new(1.0_f32, halo_col.gamma_multiply(0.24 * hov)),
        );
    }
    let thumb_fill = if muted && enabled {
        ALERT_RED
    } else if enabled {
        INK_PURE
    } else {
        Color32::from_rgb(92, 94, 106)
    };
    p.circle_filled(tc, r_thumb, thumb_fill);
    // Subtle recessed center pinpoint dot for a crisp machined-dial look
    if enabled && r_thumb >= 5.2 {
        p.circle_filled(tc, 1.55, Color32::from_rgb(20, 22, 28).gamma_multiply(0.22));
    }
}

fn status_notice(ui: &mut Ui, text: &str, is_error: bool) {
    Frame::NONE
        .fill(BG_CARD)
        .stroke(Stroke::new(
            1.0_f32,
            if is_error { ALERT_RED.gamma_multiply(0.55) } else { BORDER_SUB },
        ))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(14, 11))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 9.0;
                let (r, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
                if is_error {
                    ui.painter().circle_filled(r.center(), 3.2, ALERT_RED);
                } else {
                    ui.painter().circle_stroke(r.center(), 3.2, Stroke::new(1.4_f32, INK_MID));
                }
                ui.label(txt_reg(text, 12.2, INK_HIGH));
            });
        });
}

fn asleep_notice(ui: &mut Ui, receiver_connected: bool) {
    if receiver_connected {
        status_notice(
            ui,
            "Mouse radio is in power-save idle. Move or click once to unlock edits.",
            false,
        );
    } else {
        status_notice(
            ui,
            "Connect your USB receiver or cable to view and edit mouse settings.",
            true,
        );
    }
}

/// Minimalist top-down rendering of the matte-black 4K wireless puck with soft RGB bloom.
fn draw_receiver_puck(p: &egui::Painter, area: Rect, color: Color32, lit: bool, strength: f32) {
    let c = area.center();
    if lit {
        for (rad, alpha) in [(36.0, 0.08), (28.0, 0.14), (20.0, 0.24), (13.0, 0.36)] {
            p.circle_filled(c, rad, color.gamma_multiply(alpha * strength));
        }
    }
    // Matte obsidian puck chassis
    let body = Rect::from_center_size(c, vec2(74.0, 44.0));
    p.rect_filled(body, CornerRadius::same(13), Color32::from_rgb(17, 17, 20));
    p.rect_stroke(body, CornerRadius::same(13), Stroke::new(1.2_f32, BORDER_STRONG), StrokeKind::Inside);

    // Recessed subtle inner bezel
    let inner = body.shrink(5.0);
    p.rect_stroke(inner, CornerRadius::same(9), Stroke::new(0.8_f32, BORDER_HAIR), StrokeKind::Inside);

    // Signature thin illuminated diffuser bar in the center of the puck
    let slit = Rect::from_center_size(c, vec2(30.0, 5.0));
    if lit {
        let halo = slit.expand2(vec2(5.0, 3.5));
        p.rect_filled(halo, CornerRadius::same(5), color.gamma_multiply(0.35 * strength));
        let core = lerp_color(color.gamma_multiply(0.45 + 0.55 * strength), INK_PURE, 0.28 * strength);
        p.rect_filled(slit, CornerRadius::same(3), core);
    } else {
        p.rect_filled(slit, CornerRadius::same(3), Color32::from_rgb(32, 32, 37));
    }
}

// --- Crisp procedural monochrome vector icons ---
fn draw_icon_light(p: &egui::Painter, c: Pos2, col: Color32) {
    p.circle_stroke(c, 3.5, Stroke::new(1.4_f32, col));
    for i in 0..8 {
        let a = (i as f32) * std::f32::consts::FRAC_PI_4;
        let dir = vec2(a.cos(), a.sin());
        p.line_segment([c + dir * 5.6, c + dir * 7.2], Stroke::new(1.25_f32, col));
    }
}

fn draw_icon_speed(p: &egui::Painter, c: Pos2, col: Color32) {
    let r = 6.4;
    let pts: Vec<Pos2> = (0..=16)
        .map(|i| {
            let t = i as f32 / 16.0;
            let a = std::f32::consts::PI * (0.8 + 1.4 * t);
            pos2(c.x + a.cos() * r, c.y + a.sin() * r + 1.0)
        })
        .collect();
    p.add(egui::Shape::line(pts, Stroke::new(1.4_f32, col)));
    p.line_segment([pos2(c.x, c.y + 1.5), pos2(c.x + 3.6, c.y - 2.3)], Stroke::new(1.5_f32, col));
    p.circle_filled(pos2(c.x, c.y + 1.5), 1.3, col);
}

fn draw_icon_mouse(p: &egui::Painter, c: Pos2, col: Color32) {
    let rect = Rect::from_center_size(c, vec2(10.0, 14.0));
    p.rect_stroke(rect, CornerRadius::same(5), Stroke::new(1.35_f32, col), StrokeKind::Inside);
    p.line_segment(
        [pos2(c.x, rect.top() + 2.8), pos2(c.x, rect.top() + 5.8)],
        Stroke::new(1.35_f32, col),
    );
}

fn draw_icon_headset(p: &egui::Painter, c: Pos2, col: Color32) {
    let pts: Vec<Pos2> = (0..=14)
        .map(|i| {
            let t = i as f32 / 14.0;
            let a = std::f32::consts::PI * (1.0 + t);
            pos2(c.x + a.cos() * 5.6, c.y + a.sin() * 5.2 + 0.5)
        })
        .collect();
    p.add(egui::Shape::line(pts, Stroke::new(1.35_f32, col)));
    p.rect_filled(Rect::from_center_size(pos2(c.x - 5.2, c.y + 2.5), vec2(2.8, 5.6)), CornerRadius::same(1), col);
    p.rect_filled(Rect::from_center_size(pos2(c.x + 5.2, c.y + 2.5), vec2(2.8, 5.6)), CornerRadius::same(1), col);
}

fn draw_icon_robx(p: &egui::Painter, c: Pos2, col: Color32) {
    // Compact static RobX Monolith Blade emblem (matches Option B sidebar & Option A tray icon)
    let base_y = c.y + 4.4;
    let bars = [(-4.1_f32, 2.3_f32, 5.2_f32), (0.0, 2.6, 8.8), (4.1, 2.3, 6.0)];
    for (i, (dx, bw, bh)) in bars.into_iter().enumerate() {
        let r = Rect::from_min_size(pos2(c.x + dx - bw * 0.5, base_y - bh), vec2(bw, bh));
        let bar_col = if i == 1 { col } else { col.gamma_multiply(0.86) };
        p.rect_filled(r, CornerRadius::same((bw * 0.5).round().max(1.0) as u8), bar_col);
    }
    p.line_segment(
        [pos2(c.x - 5.6, base_y + 1.2), pos2(c.x + 5.6, base_y + 1.2)],
        Stroke::new(0.9_f32, col.gamma_multiply(0.28)),
    );
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_icon_robx_animated(
    p: &egui::Painter,
    c: Pos2,
    col: Color32,
    t_anim: f32,
    peak: f32,
    live: bool,
    muted: bool,
    setup_needed: bool,
    selected: bool,
) {
    // Option B: Monolith Blade (matches Option A Spectrum Monolith system tray icon 1:1)
    let s = 0.96_f32;
    let pk = if live { peak.clamp(0.0, 1.0).powf(0.78) } else { 0.0 };
    let active_beat = live && pk > 0.025;
    let base_y = c.y + 7.2 * s;
    let xs = [-6.0_f32 * s, 0.0, 6.0 * s];
    let ws = [3.5_f32 * s, 4.0 * s, 3.5 * s];

    let hs = if live {
        if active_beat {
            let p1 = 0.5 + 0.5 * (t_anim * 4.2 + 0.1).sin();
            let p2 = 0.5 + 0.5 * (t_anim * 5.0 + 1.8).sin();
            let p3 = 0.5 + 0.5 * (t_anim * 3.7 + 3.4).sin();
            [
                (6.8 + (3.6 + 3.0 * pk) * p1) * s,
                (10.4 + (4.0 + 3.6 * pk) * p2) * s,
                (6.2 + (3.4 + 2.8 * pk) * p3) * s,
            ]
        } else {
            let b = 0.5 + 0.5 * (t_anim * 1.9).sin();
            [
                (6.6 + 1.1 * b) * s,
                (10.8 + 1.5 * b) * s,
                (7.4 + 1.0 * (1.0 - b)) * s,
            ]
        }
    } else if setup_needed {
        let b = 0.5 + 0.5 * (t_anim * 2.6).sin();
        [
            (6.3 + 2.4 * b) * s,
            (10.1 + 3.0 * b) * s,
            (6.3 + 2.4 * (1.0 - b)) * s,
        ]
    } else if muted {
        [6.0 * s, 9.2 * s, 5.2 * s]
    } else {
        [5.2 * s, 7.4 * s, 5.2 * s]
    };

    let outer_col = if muted {
        col.gamma_multiply(0.45)
    } else if setup_needed {
        Color32::from_rgb(252, 211, 77).gamma_multiply(0.88)
    } else if live {
        // Pure monochrome silver-white outer blades so the bright white center blade stands out
        lerp_color(col, INK_HIGH, if selected { 0.85 } else { 0.65 }).gamma_multiply(0.76)
    } else {
        col.gamma_multiply(0.46)
    };
    let center_col = if muted {
        ALERT_RED.gamma_multiply(0.92)
    } else if setup_needed {
        Color32::from_rgb(252, 211, 77)
    } else if live {
        INK_PURE
    } else {
        INK_DIM
    };

    for i in 0..3 {
        let bw = ws[i];
        let bh = hs[i];
        let bar_r = Rect::from_min_size(pos2(c.x + xs[i] - bw * 0.5, base_y - bh), vec2(bw, bh));
        let rad = (bw * 0.5).round().clamp(1.0, 4.0) as u8;
        p.rect_filled(
            bar_r,
            CornerRadius::same(rad),
            if i == 1 { center_col } else { outer_col },
        );
    }

    // Crisp floor reflection line anchoring all three blades
    let floor_a = if live { 0.26 } else { 0.14 };
    p.line_segment(
        [pos2(c.x - 8.4 * s, base_y + 1.6 * s), pos2(c.x + 8.4 * s, base_y + 1.6 * s)],
        Stroke::new(1.0_f32, if live { INK_PURE.gamma_multiply(floor_a) } else { col.gamma_multiply(floor_a) }),
    );

    if muted {
        p.line_segment(
            [pos2(c.x - 6.8 * s, c.y + 6.0 * s), pos2(c.x + 6.8 * s, c.y - 6.0 * s)],
            Stroke::new(1.75_f32, ALERT_RED),
        );
    }
}

fn draw_icon_mixer(p: &egui::Painter, c: Pos2, col: Color32) {
    for (dy, kx) in [(-4.2_f32, 2.2_f32), (0.0, -2.4), (4.2, 1.4)] {
        p.line_segment(
            [pos2(c.x - 5.5, c.y + dy), pos2(c.x + 5.5, c.y + dy)],
            Stroke::new(1.2_f32, col.gamma_multiply(0.75)),
        );
        p.circle_filled(pos2(c.x + kx, c.y + dy), 1.7, col);
    }
}

fn draw_icon_eq(p: &egui::Painter, c: Pos2, col: Color32) {
    for (dx, h) in [(-4.2_f32, 3.6_f32), (0.0, 5.8), (4.2, 4.4)] {
        p.line_segment(
            [pos2(c.x + dx, c.y - h), pos2(c.x + dx, c.y + h)],
            Stroke::new(1.45_f32, col),
        );
    }
}

fn draw_icon_surround(p: &egui::Painter, c: Pos2, col: Color32) {
    p.circle_filled(c, 1.5, col);
    for r in [4.0_f32, 6.6] {
        for (a0, a1) in [(-0.75_f32, 0.75_f32), (2.39, 3.89)] {
            let pts: Vec<Pos2> = (0..=8)
                .map(|i| {
                    let a = a0 + (a1 - a0) * (i as f32 / 8.0);
                    pos2(c.x + a.cos() * r, c.y + a.sin() * r)
                })
                .collect();
            p.add(egui::Shape::line(pts, Stroke::new(1.25_f32, col)));
        }
    }
}

fn draw_icon_overlay(p: &egui::Painter, c: Pos2, col: Color32) {
    let back = Rect::from_center_size(pos2(c.x + 1.8, c.y - 2.0), vec2(10.0, 6.2));
    let front = Rect::from_center_size(pos2(c.x - 1.6, c.y + 1.8), vec2(10.4, 6.4));
    p.rect_stroke(back, CornerRadius::same(2), Stroke::new(1.1_f32, col.gamma_multiply(0.5)), StrokeKind::Inside);
    p.rect_filled(front, CornerRadius::same(2), BG_CARD);
    p.rect_stroke(front, CornerRadius::same(2), Stroke::new(1.3_f32, col), StrokeKind::Inside);
    p.line_segment([pos2(front.left() + 2.4, front.center().y), pos2(front.right() - 2.4, front.center().y)], Stroke::new(1.2_f32, col));
}

fn draw_icon_bell(p: &egui::Painter, c: Pos2, col: Color32, muted: bool) {
    let dome: Vec<Pos2> = (0..=10)
        .map(|i| {
            let a = std::f32::consts::PI * (1.0 + i as f32 / 10.0);
            pos2(c.x + a.cos() * 3.8, c.y - 0.8 + a.sin() * 3.6)
        })
        .collect();
    p.add(egui::Shape::line(dome, Stroke::new(1.25_f32, col)));
    p.line_segment([pos2(c.x - 3.8, c.y - 0.8), pos2(c.x - 4.7, c.y + 2.8)], Stroke::new(1.25_f32, col));
    p.line_segment([pos2(c.x + 3.8, c.y - 0.8), pos2(c.x + 4.7, c.y + 2.8)], Stroke::new(1.25_f32, col));
    p.line_segment([pos2(c.x - 5.2, c.y + 2.8), pos2(c.x + 5.2, c.y + 2.8)], Stroke::new(1.25_f32, col));
    p.circle_filled(pos2(c.x, c.y + 4.4), 1.15, col);
    if muted {
        p.line_segment(
            [pos2(c.x - 5.0, c.y - 4.8), pos2(c.x + 5.0, c.y + 4.8)],
            Stroke::new(1.3_f32, col),
        );
    }
}

fn draw_icon_mic(p: &egui::Painter, c: Pos2, col: Color32) {
    let body = Rect::from_center_size(pos2(c.x, c.y - 2.0), vec2(4.8, 7.6));
    p.rect_stroke(body, CornerRadius::same(3), Stroke::new(1.3_f32, col), StrokeKind::Inside);
    let arc: Vec<Pos2> = (0..=10)
        .map(|i| {
            let a = std::f32::consts::PI * (i as f32 / 10.0);
            pos2(c.x + a.cos() * 4.5, c.y - 0.5 + a.sin() * 4.2)
        })
        .collect();
    p.add(egui::Shape::line(arc, Stroke::new(1.25_f32, col)));
    p.line_segment([pos2(c.x, c.y + 3.8), pos2(c.x, c.y + 6.0)], Stroke::new(1.3_f32, col));
}

fn draw_icon_engine(p: &egui::Painter, c: Pos2, col: Color32) {
    // Crisp DSP chip / audio engine icon
    let core = Rect::from_center_size(c, vec2(8.4, 8.4));
    p.rect_stroke(core, CornerRadius::same(2), Stroke::new(1.3_f32, col), StrokeKind::Inside);
    p.circle_filled(c, 1.5, col);
    for d in [-2.2_f32, 2.2] {
        p.line_segment([pos2(c.x + d, core.top() - 2.4), pos2(c.x + d, core.top())], Stroke::new(1.2_f32, col));
        p.line_segment([pos2(c.x + d, core.bottom()), pos2(c.x + d, core.bottom() + 2.4)], Stroke::new(1.2_f32, col));
        p.line_segment([pos2(core.left() - 2.4, c.y + d), pos2(core.left(), c.y + d)], Stroke::new(1.2_f32, col));
        p.line_segment([pos2(core.right(), c.y + d), pos2(core.right() + 2.4, c.y + d)], Stroke::new(1.2_f32, col));
    }
}

pub(crate) fn draw_icon_usbc(p: &egui::Painter, c: Pos2, col: Color32) {
    let plug = Rect::from_center_size(c, vec2(11.0, 5.6));
    p.rect_stroke(plug, CornerRadius::same(3), Stroke::new(1.3_f32, col), StrokeKind::Inside);
    p.line_segment([pos2(c.x - 2.8, c.y), pos2(c.x + 2.8, c.y)], Stroke::new(1.3_f32, col));
}

pub(crate) fn draw_icon_wireless(p: &egui::Painter, c: Pos2, col: Color32, wave_phase: f32) {
    p.circle_filled(pos2(c.x, c.y + 3.2), 1.5, col);
    for (i, r) in [4.2_f32, 7.2].iter().enumerate() {
        let pulse = (0.55 + 0.45 * ((wave_phase - i as f32 * 0.28) * std::f32::consts::TAU).sin()).clamp(0.35, 1.0);
        let pts: Vec<Pos2> = (0..=10)
            .map(|k| {
                let a = -std::f32::consts::FRAC_PI_2 - 0.72 + 1.44 * (k as f32 / 10.0);
                pos2(c.x + a.cos() * r, c.y + 3.2 + a.sin() * r)
            })
            .collect();
        p.add(egui::Shape::line(pts, Stroke::new(1.3_f32, col.gamma_multiply(pulse))));
    }
}

pub(crate) fn draw_icon_bluetooth(p: &egui::Painter, c: Pos2, col: Color32) {
    let s = 5.4_f32;
    let pts = vec![
        pos2(c.x - s * 0.55, c.y - s * 0.45),
        pos2(c.x + s * 0.55, c.y + s * 0.45),
        pos2(c.x, c.y + s),
        pos2(c.x, c.y - s),
        pos2(c.x + s * 0.55, c.y - s * 0.45),
        pos2(c.x - s * 0.55, c.y + s * 0.45),
    ];
    p.add(egui::Shape::line(pts, Stroke::new(1.3_f32, col)));
}

/// Option B1 / Pack A (Living Acoustic Geometry): smooth monochrome vector icons
/// matching each active Rob3D spatial mode.
fn draw_hud_rob3d_icon(
    p: &egui::Painter,
    c: Pos2,
    mode: crate::audio_dsp::SurroundMode,
    engine_on: bool,
    t: f32,
) {
    let s = 20.0_f32 / 24.0_f32;
    let pt = |x: f32, y: f32| pos2(c.x + x * s, c.y + y * s);
    let ink = |a: f32| {
        let base = if engine_on { INK_PURE } else { INK_DIM };
        base.gamma_multiply(a.clamp(0.0, 1.0))
    };
    let arc_pts = |ox: f32, oy: f32, r: f32, a0: f32, a1: f32, segs: usize| -> Vec<Pos2> {
        (0..=segs)
            .map(|i| {
                let a = a0 + (a1 - a0) * (i as f32 / segs as f32);
                pt(ox + a.cos() * r, oy + a.sin() * r)
            })
            .collect()
    };

    match mode {
        crate::audio_dsp::SurroundMode::Off => {
            // Stereo: converging twin L/R waves pulsing inward toward center axis
            p.circle_filled(pt(-8.2, 0.0), 1.65, ink(1.0));
            p.circle_filled(pt(8.2, 0.0), 1.65, ink(1.0));
            if engine_on {
                for i in 0..2 {
                    let ph = (t * 0.72 + i as f32 * 0.5).fract();
                    let r = 2.6 + ph * 4.8;
                    let a = (ph * std::f32::consts::PI).sin().clamp(0.0, 1.0) * 0.92;
                    p.add(egui::Shape::line(arc_pts(-8.2, 0.0, r, -0.78, 0.78, 10), Stroke::new(1.4_f32, ink(a))));
                    p.add(egui::Shape::line(
                        arc_pts(8.2, 0.0, r, std::f32::consts::PI - 0.78, std::f32::consts::PI + 0.78, 10),
                        Stroke::new(1.4_f32, ink(a)),
                    ));
                }
                let mid_a = 0.25 + 0.35 * (0.5 + 0.5 * (t * 4.0).sin());
                p.line_segment([pt(0.0, -3.5), pt(0.0, 3.5)], Stroke::new(1.25_f32, ink(mid_a)));
            } else {
                p.add(egui::Shape::line(arc_pts(-8.2, 0.0, 4.6, -0.75, 0.75, 10), Stroke::new(1.25_f32, ink(0.5))));
                p.add(egui::Shape::line(
                    arc_pts(8.2, 0.0, 4.6, std::f32::consts::PI - 0.75, std::f32::consts::PI + 0.75, 10),
                    Stroke::new(1.25_f32, ink(0.5)),
                ));
            }
        }
        crate::audio_dsp::SurroundMode::Tactical71 => {
            // Tactical 7.1: compass crosshair + rotating radar beam & wedge
            p.circle_stroke(c, 7.6 * s, Stroke::new(1.15_f32, ink(0.30)));
            for k in 0..4 {
                let a = k as f32 * std::f32::consts::FRAC_PI_2;
                p.line_segment(
                    [pt(a.cos() * 6.0, a.sin() * 6.0), pt(a.cos() * 9.8, a.sin() * 9.8)],
                    Stroke::new(1.3_f32, ink(0.88)),
                );
            }
            if engine_on {
                let ang = t * 2.15 - std::f32::consts::FRAC_PI_2;
                let mut fan = egui::Mesh::default();
                let ci = fan.vertices.len() as u32;
                fan.colored_vertex(c, ink(0.22));
                let segs = 12usize;
                for i in 0..=segs {
                    let frac = i as f32 / segs as f32;
                    let a = ang - 0.85 * (1.0 - frac);
                    fan.colored_vertex(pt(a.cos() * 7.4, a.sin() * 7.4), ink(0.02 + frac * 0.16));
                }
                for i in 0..segs {
                    fan.add_triangle(ci, ci + 1 + i as u32, ci + 2 + i as u32);
                }
                p.add(egui::Shape::mesh(fan));
                p.line_segment([c, pt(ang.cos() * 7.2, ang.sin() * 7.2)], Stroke::new(1.4_f32, ink(1.0)));
            }
            p.circle_filled(c, 1.55, ink(1.0));
        }
        crate::audio_dsp::SurroundMode::StudioNearfield => {
            // Nearfield: equilateral monitor triangle + expanding sweet-spot ripple
            let tri = [pt(-7.2, -5.6), pt(7.2, -5.6), pt(0.0, 7.4)];
            p.add(egui::Shape::closed_line(tri.to_vec(), Stroke::new(1.2_f32, ink(0.45))));
            if engine_on {
                let ph = (t * 0.78).fract();
                let r = (1.4 + ph * 4.8) * s;
                let a = (ph * std::f32::consts::PI).sin().clamp(0.0, 1.0) * 0.75;
                p.circle_stroke(pt(0.0, -1.2), r, Stroke::new(1.1_f32, ink(a)));
            }
            let pulse = if engine_on { 0.5 + 0.5 * (t * 3.2).sin() } else { 0.0 };
            p.circle_filled(tri[0], 1.6, ink(0.75 + 0.25 * pulse));
            p.circle_filled(tri[1], 1.6, ink(0.75 + 0.25 * pulse));
            p.circle_filled(tri[2], 1.8, ink(1.0));
        }
        crate::audio_dsp::SurroundMode::Cinema71 => {
            // Cinema 7.1: curved wide screen arc + radiating theater soundfield wave
            let screen: Vec<Pos2> = (0..=14)
                .map(|i| {
                    let u = i as f32 / 14.0;
                    let inv = 1.0 - u;
                    let x = inv * inv * -9.0 + u * u * 9.0;
                    let y = inv * inv * -4.6 + 2.0 * inv * u * -9.6 + u * u * -4.6;
                    pt(x, y)
                })
                .collect();
            p.add(egui::Shape::line(screen, Stroke::new(1.65_f32, ink(1.0))));
            if engine_on {
                for i in 0..2 {
                    let ph = (t * 0.65 + i as f32 * 0.5).fract();
                    let rr = 3.5 + ph * 6.5;
                    let a = (ph * std::f32::consts::PI).sin().clamp(0.0, 1.0) * 0.85;
                    p.add(egui::Shape::line(
                        arc_pts(0.0, -2.6, rr, 0.30, std::f32::consts::PI - 0.30, 14),
                        Stroke::new(1.2_f32, ink(a)),
                    ));
                }
            } else {
                p.add(egui::Shape::line(
                    arc_pts(0.0, -2.6, 6.2, 0.30, std::f32::consts::PI - 0.30, 14),
                    Stroke::new(1.15_f32, ink(0.45)),
                ));
            }
            p.circle_filled(pt(0.0, 6.4), 1.65, ink(1.0));
        }
    }
}

/// Crisp miniature 10-band EQ curve sparkline for the right side of Option B1.
fn draw_hud_eq_sparkline(p: &egui::Painter, r: Rect, gains_db: &[f32; 10], active: bool) {
    let mid_y = r.center().y;
    p.line_segment(
        [pos2(r.left(), mid_y), pos2(r.right(), mid_y)],
        Stroke::new(0.85_f32, Color32::from_white_alpha(28)),
    );
    let step = r.width() / 9.0;
    let pts: Vec<Pos2> = gains_db
        .iter()
        .enumerate()
        .map(|(i, &g)| {
            let x = r.left() + i as f32 * step;
            let norm = (g / 10.0).clamp(-1.0, 1.0);
            let y = (mid_y - norm * (r.height() * 0.42)).clamp(r.top() + 1.0, r.bottom() - 1.0);
            pos2(x, y)
        })
        .collect();
    if active {
        p.add(egui::Shape::line(pts, Stroke::new(1.55_f32, INK_PURE)));
    } else {
        for seg in pts.windows(2) {
            if let [a, b] = seg {
                let mid = pos2((a.x + b.x) * 0.5, (a.y + b.y) * 0.5);
                p.line_segment([*a, mid], Stroke::new(1.25_f32, INK_DIM.gamma_multiply(0.75)));
            }
        }
    }
}

/// Option E: Packet Tick Train - 7 crisp rounded vertical monochrome ticks pulsing cleanly
/// left-to-right at polling speed (razor-sharp at native 24x20 HUD scale, zero clutter).
fn draw_hud_polling_gauge(
    p: &egui::Painter,
    c: Pos2,
    poll_hz: Option<u16>,
    online: bool,
    t: f32,
) {
    let (frac, speed) = match poll_hz.unwrap_or(0) {
        4000.. => (1.00_f32, 2.10_f32),
        2000.. => (0.80, 1.50),
        1000.. => (0.60, 1.08),
        500.. => (0.42, 0.78),
        1.. => (0.24, 0.54),
        0 => (0.0, 0.0),
    };

    let count = 7usize;
    let gap = 3.5_f32;
    let bw = 2.0_f32;
    let start_x = c.x - ((count - 1) as f32 * gap) * 0.5;
    let rad = CornerRadius::same(1);

    for i in 0..count {
        let bx = start_x + i as f32 * gap;
        if online && frac > 0.0 {
            let wave = (0.5 + 0.5 * (t * speed * 3.8 - i as f32 * 0.78).sin()).powf(2.2);
            let bh = 3.6 + (8.4 * frac + 2.4) * wave;
            let bar = Rect::from_center_size(pos2(bx, c.y), vec2(bw, bh));
            let alpha = (0.24 + 0.76 * wave).clamp(0.0, 1.0);
            p.rect_filled(bar, rad, INK_PURE.gamma_multiply(alpha));
        } else {
            let bar = Rect::from_center_size(pos2(bx, c.y), vec2(bw, 3.4));
            p.rect_filled(bar, rad, INK_DIM.gamma_multiply(0.45));
        }
    }
}

/// Music-reactive acoustic speaker cone driven directly by live RMS bass, mids, and treble
/// with crisp, unmistakable excursion even at 50% volume (zero synthetic wobble or strobing).
fn draw_hud_output_icon(
    p: &egui::Painter,
    c: Pos2,
    peak: f32,
    spectrum: &[f32; 10],
    vol_pct: u8,
    inactive: bool,
    mute_t: f32,
) {
    let m = mute_t.clamp(0.0, 1.0);
    let live = 1.0 - m;
    let active = live > 0.02 && !inactive && vol_pct > 0;
    let lvl = if active { peak.clamp(0.0, 1.0) } else { 0.0 };
    let vol_frac = vol_pct.min(100) as f32 / 100.0;
    // Strong perceptual loudness curve: 50% hits ~81% visual excursion, 100% hits full punch
    let vol_gain = 0.62 + 0.38 * vol_frac;

    let has_spec = active && lvl > 0.002 && spectrum.iter().any(|&v| v > 0.01);
    let (bass_raw, mid_raw, treble_raw) = if has_spec {
        // Exact EQ centers: [0..2]=32-127 Hz, [3..6]=254-2016 Hz, [7..9]=4-16 kHz
        let b = (spectrum[0] * 0.42 + spectrum[1] * 0.40 + spectrum[2] * 0.18).clamp(0.0, 1.0);
        let m_band = ((spectrum[3] + spectrum[4] + spectrum[5] + spectrum[6]) * 0.25).clamp(0.0, 1.0);
        let tr = (spectrum[7] * 0.42 + spectrum[8] * 0.36 + spectrum[9] * 0.22).clamp(0.0, 1.0);
        (b, m_band, tr)
    } else if lvl > 0.008 {
        let e = (lvl * 1.45).clamp(0.0, 1.0).powf(0.62);
        (e, e * 0.82, e * 0.64)
    } else {
        (0.0, 0.0, 0.0)
    };

    // Expressive soft-knee boost so real streaming music fills the waveform cleanly
    let shape_band = |raw: f32, boost: f32, gamma: f32| -> f32 {
        let boosted = (raw * boost).clamp(0.0, 1.0);
        (boosted.powf(gamma) * vol_gain).clamp(0.0, 1.0)
    };
    let bass = shape_band(bass_raw, 1.38, 0.80) * live;
    let mid = shape_band(mid_raw, 1.42, 0.82) * live;
    let treble = shape_band(treble_raw, 1.62, 0.78) * live;
    let energy = (bass * 0.50 + mid * 0.30 + treble * 0.20).clamp(0.0, 1.0);

    let spk_x = c.x - 4.0;
    let live_col = if inactive || vol_pct == 0 {
        INK_DIM
    } else if energy > 0.04 {
        INK_PURE
    } else {
        INK_HIGH
    };
    let spk_col = lerp_color(live_col, ALERT_RED, m);

    // Speaker diaphragm punches outward distinctly with every kick & bassline (no circle backdrop)
    let cone_kick = bass * 2.35;
    let cone_stretch = bass * 1.30;
    let cone = [
        pos2(spk_x - 5.2, c.y - 2.3),
        pos2(spk_x - 2.4, c.y - 2.3),
        pos2(spk_x + 0.9 + cone_kick, c.y - 5.1 - cone_stretch),
        pos2(spk_x + 0.9 + cone_kick, c.y + 5.1 + cone_stretch),
        pos2(spk_x - 2.4, c.y + 2.3),
        pos2(spk_x - 5.2, c.y + 2.3),
    ];
    p.add(egui::Shape::closed_line(
        cone.to_vec(),
        Stroke::new(1.3_f32 + bass * 0.55, spk_col),
    ));

    // 3 volume-tier arcs smoothly retract into speaker edge as mute_t -> 1.0
    if live > 0.02 {
        let vol_arcs = match vol_pct {
            0 => 0usize,
            1..=33 => 1,
            34..=66 => 2,
            _ => 3,
        };
        let origin = pos2(spk_x + 1.6, c.y);
        let radii = [3.6_f32, 6.4, 9.2];
        let band_vals = [bass, mid, treble];
        let kick_scales = [1.85_f32, 1.65, 1.45];
        for i in 0..3 {
            let wf = ease_out_cubic(((live - i as f32 * 0.1) / (1.0 - i as f32 * 0.1)).clamp(0.0, 1.0));
            if wf <= 0.01 {
                continue;
            }
            let in_vol = !inactive && i < vol_arcs;
            let bv = if in_vol { band_vals[i] } else { 0.0 };
            let r = radii[i] + bv * kick_scales[i];
            let col = if inactive || !in_vol {
                INK_DIM.gamma_multiply(0.16 * wf)
            } else if bv > 0.03 {
                let base = if lvl > 0.88 && i == 2 && bv > 0.65 {
                    ALERT_RED
                } else {
                    INK_PURE
                };
                base.gamma_multiply(((0.26 + 0.74 * bv) * wf).clamp(0.0, 1.0))
            } else {
                INK_HIGH.gamma_multiply(0.38 * wf)
            };
            let span = (0.68_f32 + i as f32 * 0.05 + bv * 0.18) * wf;
            let pts: Vec<Pos2> = (0..=10)
                .map(|s| {
                    let a = -span + 2.0 * span * (s as f32 / 10.0);
                    pos2(origin.x + a.cos() * r, origin.y + a.sin() * r)
                })
                .collect();
            let stroke_w = if in_vol { 1.1 + bv * 1.15 } else { 0.95 };
            p.add(egui::Shape::line(pts, Stroke::new(stroke_w, col)));
        }
    }

    // Option C Clean X: rotates & scales smoothly into freed wave space as mute_t -> 1.0
    if m > 0.22 {
        let xp = ease_out_cubic(((m - 0.22) / 0.78).clamp(0.0, 1.0));
        let xc = pos2(spk_x + 6.4, c.y);
        let half = 2.7_f32 * (0.25 + 0.75 * xp);
        let ang = -0.45_f32 * (1.0 - xp);
        let (sa, ca) = ang.sin_cos();
        let rot = |dx: f32, dy: f32| pos2(xc.x + dx * ca - dy * sa, xc.y + dx * sa + dy * ca);
        let xcol = ALERT_RED.gamma_multiply(xp);
        p.line_segment([rot(-half, -half), rot(half, half)], Stroke::new(1.5_f32, xcol));
        p.line_segment([rot(half, -half), rot(-half, half)], Stroke::new(1.5_f32, xcol));
    }
}

/// Option C · Broadcast Wave Arcs + Cutout Diagonal Slash transition (zero circle backdrop).
/// Larger left-shifted condenser capsule + 3 live level-driven right wave arcs.
/// When Sidetone is ON, adds a separate inward-pulsing left loopback wave + luminous capsule core.
#[allow(clippy::too_many_arguments)]
fn draw_hud_mic_icon(
    p: &egui::Painter,
    c: Pos2,
    peak: f32,
    mute_t: f32,
    enc_on: bool,
    sidetone_on: bool,
    t: f32,
    cutout_bg: Color32,
) {
    let m = mute_t.clamp(0.0, 1.0);
    let live = 1.0 - m;
    let lvl = if live > 0.02 { peak.clamp(0.0, 1.0) } else { 0.0 };
    let v = lvl.powf(0.72) * live;
    let side = sidetone_on && live > 0.02;
    let live_col = if v > 0.03 || side || enc_on {
        INK_PURE
    } else {
        INK_HIGH
    };
    let col = lerp_color(live_col, ALERT_RED, m);

    let mx = c.x - 3.6;
    let cy = c.y;
    let bw = 5.8_f32;
    let bh = 9.0_f32;
    let body = Rect::from_center_size(pos2(mx, cy - 1.7), vec2(bw, bh));
    let fill_a = if side {
        (0.22 + v * 0.28) * live
    } else {
        v * 0.16 * live
    };
    if fill_a > 0.01 {
        p.rect_filled(body, CornerRadius::same(3), live_col.gamma_multiply(fill_a));
    }
    p.rect_stroke(body, CornerRadius::same(3), Stroke::new(1.3_f32, col), StrokeKind::Inside);

    // Subtle grille slits inside condenser capsule
    let slit_col = col.gamma_multiply(0.34);
    for dy in [-1.6_f32, 0.3, 2.2] {
        p.line_segment(
            [pos2(mx - 1.5, cy - 1.7 + dy), pos2(mx + 1.5, cy - 1.7 + dy)],
            Stroke::new(0.8_f32, slit_col),
        );
    }

    // Cradle U-arc, stem, and flat pedestal foot
    let cradle: Vec<Pos2> = (0..=12)
        .map(|i| {
            let a = std::f32::consts::PI * (0.08 + 0.84 * (i as f32 / 12.0));
            pos2(mx + a.cos() * 5.0, cy - 0.5 + a.sin() * 4.8)
        })
        .collect();
    p.add(egui::Shape::line(cradle, Stroke::new(1.2_f32, col)));
    p.line_segment([pos2(mx, cy + 4.3), pos2(mx, cy + 6.6)], Stroke::new(1.25_f32, col));
    p.line_segment([pos2(mx - 2.8, cy + 6.6), pos2(mx + 2.8, cy + 6.6)], Stroke::new(1.25_f32, col));

    // Right-side 3 reactive broadcast wave arcs smoothly retract into capsule when muted
    if live > 0.02 {
        let origin = pos2(mx + 2.2, cy - 1.1);
        let radii = [4.6_f32, 7.5, 10.4];
        let bands = [
            (v * 1.15).clamp(0.0, 1.0),
            (v.powf(0.92) * (0.86 + 0.14 * (t * 7.2).sin())).clamp(0.0, 1.0),
            (v.powf(1.05) * (0.74 + 0.26 * (t * 9.6 + 1.0).sin())).clamp(0.0, 1.0),
        ];
        for i in 0..3 {
            let wf = ease_out_cubic(((live - i as f32 * 0.1) / (1.0 - i as f32 * 0.1)).clamp(0.0, 1.0));
            if wf <= 0.01 {
                continue;
            }
            let bv = bands[i];
            let r = radii[i] + bv * 1.65;
            let span = (0.62_f32 + i as f32 * 0.05 + bv * 0.16) * wf;
            let base = if bv > 0.88 && i == 2 { ALERT_RED } else { INK_PURE };
            let alpha = (if bv > 0.03 { 0.26 + 0.74 * bv } else { 0.24 }) * wf;
            let pts: Vec<Pos2> = (0..=10)
                .map(|s| {
                    let a = -span + 2.0 * span * (s as f32 / 10.0);
                    pos2(origin.x + a.cos() * r, origin.y + a.sin() * r)
                })
                .collect();
            p.add(egui::Shape::line(
                pts,
                Stroke::new(1.05 + bv * 1.05, base.gamma_multiply(alpha)),
            ));
        }

        // Separate Sidetone animation: inward-travelling left loopback waves (no circle backdrop)
        if side {
            let lb_origin = pos2(mx - 1.9, cy - 1.1);
            for k in 0..2 {
                let ph = (t * 1.35 + k as f32 * 0.5).fract();
                let r = 8.4 - ph * 3.1;
                let alpha = (ph * std::f32::consts::PI).sin() * (0.45 + 0.5 * v.max(0.25)) * live;
                let span = 0.62_f32 * live;
                let pts: Vec<Pos2> = (0..=8)
                    .map(|s| {
                        let a = std::f32::consts::PI - span + 2.0 * span * (s as f32 / 8.0);
                        pos2(lb_origin.x + a.cos() * r, lb_origin.y + a.sin() * r)
                    })
                    .collect();
                p.add(egui::Shape::line(
                    pts,
                    Stroke::new(1.15 + v * 0.45, INK_PURE.gamma_multiply(alpha.clamp(0.0, 1.0))),
                ));
            }
        }
    }

    // Option C · Cutout diagonal slash wiping top-left -> bottom-right across capsule
    if m > 0.01 {
        let sp = if m < 0.5 { 2.0 * m * m } else { 1.0 - (-2.0 * m + 2.0).powi(2) * 0.5 };
        let p0 = pos2(mx - 6.8, cy - 7.0);
        let p1 = pos2(mx + 6.8, cy + 6.6);
        let pe = pos2(p0.x + (p1.x - p0.x) * sp, p0.y + (p1.y - p0.y) * sp);
        p.line_segment([p0, pe], Stroke::new(3.5_f32, cutout_bg));
        p.line_segment(
            [p0, pe],
            Stroke::new(1.55_f32, ALERT_RED.gamma_multiply((sp * 1.4).min(1.0))),
        );
    }
}

fn draw_hud_link_icon(p: &egui::Painter, c: Pos2, mode: HeadsetLinkMode, t: f32) {
    match mode {
        HeadsetLinkMode::WiredUsb => {
            let glow = 0.5 + 0.5 * (t * 2.8).sin();
            p.circle_filled(c, 10.5, EMERALD.gamma_multiply(0.10 + 0.10 * glow));
            draw_icon_bolt(p, c, lerp_color(EMERALD, INK_PURE, glow * 0.35));
        }
        HeadsetLinkMode::Wireless24G => {
            draw_icon_wireless(p, c, EMERALD, t * 0.85);
        }
        HeadsetLinkMode::Bluetooth => {
            let bt_blue = Color32::from_rgb(96, 165, 250);
            let glow = 0.5 + 0.5 * (t * 2.2).sin();
            p.circle_filled(c, 10.5, bt_blue.gamma_multiply(0.12 + 0.10 * glow));
            draw_icon_bluetooth(p, c, lerp_color(bt_blue, INK_PURE, glow * 0.25));
        }
        HeadsetLinkMode::Disconnected => {
            p.circle_stroke(c, 6.0, Stroke::new(1.2_f32, INK_DIM));
            p.line_segment([pos2(c.x - 4.0, c.y + 4.0), pos2(c.x + 4.0, c.y - 4.0)], Stroke::new(1.2_f32, ALERT_RED.gamma_multiply(0.8)));
        }
    }
}

/// Simplifies verbose Windows Core Audio endpoint strings (e.g.
/// `"Headphones (Studio Pro WHG03P)"`, `"Headphones (3- Studio Pro WHG03P)"`,
/// `"Speakers (Realtek(R) Audio)"`) into clean, full hardware names without ugly truncation.
pub(crate) fn friendly_output_device_name(raw: &str, mode_hint: Option<HeadsetLinkMode>) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "Windows Default".to_string();
    }
    fn strip_port_num(s: &str) -> &str {
        let bytes = s.as_bytes();
        let mut i = 0;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i > 0 && s[i..].starts_with("- ") {
            s[i + 2..].trim()
        } else {
            s.trim()
        }
    }

    let (prefix, inner_opt) = if let (Some(open), Some(close)) = (trimmed.find('('), trimmed.rfind(')')) {
        if close > open {
            (trimmed[..open].trim(), Some(strip_port_num(&trimmed[open + 1..close])))
        } else {
            (trimmed, None)
        }
    } else {
        (trimmed, None)
    };

    let upper_all = trimmed.to_ascii_uppercase();
    if upper_all.contains("WHG03") || upper_all.contains("STUDIO PRO") {
        if upper_all.contains("HANDS-FREE") {
            return "Studio Pro · Hands-Free".to_string();
        }
        return match mode_hint {
            Some(HeadsetLinkMode::Bluetooth) => "Studio Pro WHG03P · Bluetooth".to_string(),
            Some(HeadsetLinkMode::WiredUsb) => "Studio Pro WHG03P · USB-C".to_string(),
            _ => "Studio Pro WHG03P".to_string(),
        };
    }

    if let Some(inner) = inner_opt {
        let p_low = prefix.to_ascii_lowercase();
        let is_generic_prefix = matches!(
            p_low.as_str(),
            "speakers" | "headphones" | "headset" | "microphone" | "line" | "digital audio (s/pdif)"
        ) || p_low.starts_with("digital audio");
        if is_generic_prefix {
            let mut clean = inner
                .replace("(R) Audio", "")
                .replace(" High Definition Audio Device", "")
                .replace(" High Definition Audio", "")
                .replace(" HD Audio", "")
                .replace("(TM)", "")
                .replace("(R)", "")
                .trim()
                .to_string();
            let c_low = clean.to_ascii_lowercase();
            if c_low.ends_with(" audio") && !c_low.contains("boom audio") {
                clean = clean[..clean.len().saturating_sub(6)].trim().to_string();
            }
            let c_low = clean.to_ascii_lowercase();
            let is_codec_brand = matches!(
                c_low.as_str(),
                "realtek" | "amd" | "nvidia" | "intel" | "conexant" | "via" | "idt" | "cirrus" | "usb" | "usb audio" | "high definition"
            );
            if clean.is_empty() {
                return prefix.to_string();
            }
            if is_codec_brand {
                if p_low.contains("s/pdif") {
                    return format!("{clean} S/PDIF");
                }
                return format!("{clean} {prefix}");
            }
            return clean;
        }
        // Monitor / HDMI outputs like "VG27AQ (NVIDIA High Definition Audio)" -> "VG27AQ"
        if !prefix.is_empty() {
            return prefix.to_string();
        }
    }
    trimmed.to_string()
}

pub(crate) fn fit_text_to_width(
    painter: &egui::Painter,
    text: &str,
    font: egui::FontId,
    max_w: f32,
) -> String {
    if painter
        .layout_no_wrap(text.to_string(), font.clone(), INK_PURE)
        .size()
        .x
        <= max_w
    {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut lo = 0usize;
    let mut hi = chars.len();
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let cand = format!("{}...", chars[..mid].iter().collect::<String>().trim_end());
        if painter
            .layout_no_wrap(cand, font.clone(), INK_PURE)
            .size()
            .x
            <= max_w
        {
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

fn sync_hs_device_profile_fields(dst: &mut HeadsetSettings, src: &HeadsetSettings) {
    dst.eq_enabled = src.eq_enabled;
    dst.eq_preset = src.eq_preset;
    dst.eq_gains_db = src.eq_gains_db;
    dst.active_profile_name = src.active_profile_name.clone();
    dst.auto_preamp = src.auto_preamp;
    dst.manual_preamp_db = src.manual_preamp_db;
    dst.surround_mode = src.surround_mode;
    dst.surround_intensity_pct = src.surround_intensity_pct;
    dst.surround_width_pct = src.surround_width_pct;
    dst.surround_room_pct = src.surround_room_pct;
    dst.surround_clarity_db = src.surround_clarity_db;
    dst.speaker_mask = src.speaker_mask;
    dst.bass_boost_pct = src.bass_boost_pct;
    dst.balance_pct = src.balance_pct;
    dst.ambience_enabled = src.ambience_enabled;
    dst.ambience_pct = src.ambience_pct;
    dst.fidelity_enabled = src.fidelity_enabled;
    dst.fidelity_pct = src.fidelity_pct;
    dst.night_mode_enabled = src.night_mode_enabled;
    dst.night_mode_pct = src.night_mode_pct;
    dst.spatial_enabled = src.spatial_enabled;
    dst.spatial_pct = src.spatial_pct;
    dst.pitch_enabled = src.pitch_enabled;
    dst.pitch_semitones = src.pitch_semitones;
    dst.pitch_preserve_formants = src.pitch_preserve_formants;
}

fn sync_hs_changed_fx_fields(
    dst: &mut HeadsetSettings,
    prev: &HeadsetSettings,
    next: &HeadsetSettings,
) {
    if prev.auto_preamp != next.auto_preamp {
        dst.auto_preamp = next.auto_preamp;
    }
    if (prev.manual_preamp_db - next.manual_preamp_db).abs() > 0.001 {
        dst.manual_preamp_db = next.manual_preamp_db;
    }
    if prev.surround_intensity_pct != next.surround_intensity_pct {
        dst.surround_intensity_pct = next.surround_intensity_pct;
    }
    if prev.surround_width_pct != next.surround_width_pct {
        dst.surround_width_pct = next.surround_width_pct;
    }
    if prev.surround_room_pct != next.surround_room_pct {
        dst.surround_room_pct = next.surround_room_pct;
    }
    if (prev.surround_clarity_db - next.surround_clarity_db).abs() > 0.001 {
        dst.surround_clarity_db = next.surround_clarity_db;
    }
    if prev.speaker_mask != next.speaker_mask {
        dst.speaker_mask = next.speaker_mask;
    }
    if prev.bass_boost_pct != next.bass_boost_pct {
        dst.bass_boost_pct = next.bass_boost_pct;
    }
    if prev.balance_pct != next.balance_pct {
        dst.balance_pct = next.balance_pct;
    }
    if prev.ambience_enabled != next.ambience_enabled {
        dst.ambience_enabled = next.ambience_enabled;
    }
    if prev.ambience_pct != next.ambience_pct {
        dst.ambience_pct = next.ambience_pct;
    }
    if prev.fidelity_enabled != next.fidelity_enabled {
        dst.fidelity_enabled = next.fidelity_enabled;
    }
    if prev.fidelity_pct != next.fidelity_pct {
        dst.fidelity_pct = next.fidelity_pct;
    }
    if prev.night_mode_enabled != next.night_mode_enabled {
        dst.night_mode_enabled = next.night_mode_enabled;
    }
    if prev.night_mode_pct != next.night_mode_pct {
        dst.night_mode_pct = next.night_mode_pct;
    }
    if prev.spatial_enabled != next.spatial_enabled {
        dst.spatial_enabled = next.spatial_enabled;
    }
    if prev.spatial_pct != next.spatial_pct {
        dst.spatial_pct = next.spatial_pct;
    }
    if prev.pitch_enabled != next.pitch_enabled {
        dst.pitch_enabled = next.pitch_enabled;
    }
    if (prev.pitch_semitones - next.pitch_semitones).abs() > 0.001 {
        dst.pitch_semitones = next.pitch_semitones;
    }
    if prev.pitch_preserve_formants != next.pitch_preserve_formants {
        dst.pitch_preserve_formants = next.pitch_preserve_formants;
    }
}

/// Clean full-width playback output capsule. Clicking any row immediately switches
/// Windows' default playback endpoint; the active device carries a solid `DEFAULT` pill.
fn draw_output_device_row(
    ui: &mut Ui,
    label: &str,
    tooltip: Option<&str>,
    selected: bool,
    is_default: bool,
) -> bool {
    let w = ui.available_width();
    let row_h = 34.0_f32;
    let (r, mut resp) = ui.allocate_exact_size(vec2(w, row_h), Sense::click());
    if let Some(tip) = tooltip {
        resp = resp.on_hover_text(tip);
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    let hov = resp.hovered();
    let p = ui.painter();
    let bg = if selected {
        Color32::from_rgb(24, 26, 33)
    } else if hov {
        Color32::from_rgb(20, 22, 29)
    } else {
        Color32::from_rgb(16, 17, 21)
    };
    let border = if selected {
        BORDER_STRONG
    } else if hov {
        BORDER_SUB
    } else {
        Color32::from_rgb(27, 29, 36)
    };
    p.rect_filled(r, CornerRadius::same(8), bg);
    p.rect_stroke(r, CornerRadius::same(8), Stroke::new(1.0_f32, border), StrokeKind::Inside);

    if selected {
        p.circle_filled(pos2(r.left() + 12.0, r.center().y), 3.1, INK_PURE);
    } else {
        p.circle_stroke(pos2(r.left() + 12.0, r.center().y), 2.8, Stroke::new(1.0_f32, BORDER_STRONG));
    }

    let pill_w = if is_default { 70.0_f32 } else { 0.0_f32 };
    let font = if selected { font_semi(11.1) } else { font_reg(11.0) };
    let text_avail = (w - 30.0 - pill_w - if is_default { 14.0 } else { 8.0 }).max(76.0);
    let text = fit_text_to_width(p, label, font.clone(), text_avail);
    p.text(
        pos2(r.left() + 23.0, r.center().y),
        egui::Align2::LEFT_CENTER,
        text,
        font,
        if selected { INK_PURE } else { INK_HIGH },
    );

    if is_default {
        let pill_r = Rect::from_min_size(pos2(r.right() - pill_w - 6.0, r.center().y - 10.5), vec2(pill_w, 21.0));
        p.rect_filled(pill_r, CornerRadius::same(10), INK_PURE);
        let check_x = pill_r.left() + 11.0;
        let cy = pill_r.center().y;
        p.line_segment(
            [pos2(check_x - 2.6, cy + 0.1), pos2(check_x - 0.8, cy + 2.0)],
            Stroke::new(1.35_f32, INK_ON_LIGHT),
        );
        p.line_segment(
            [pos2(check_x - 0.8, cy + 2.0), pos2(check_x + 2.6, cy - 2.1)],
            Stroke::new(1.35_f32, INK_ON_LIGHT),
        );
        p.text(
            pos2(pill_r.center().x + 4.5, cy),
            egui::Align2::CENTER_CENTER,
            "DEFAULT",
            font_semi(8.1),
            INK_ON_LIGHT,
        );
    }

    resp.clicked()
}

pub(crate) fn draw_output_menu_item(
    ui: &mut Ui,
    label: &str,
    tooltip: Option<&str>,
    badge: Option<&str>,
    selected: bool,
) -> bool {
    let w = ui.available_width();
    let (r, mut resp) = ui.allocate_exact_size(vec2(w, 32.0), Sense::click());
    if let Some(tip) = tooltip {
        resp = resp.on_hover_text(tip);
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let bg = if selected {
        Color32::from_rgb(24, 25, 31)
    } else if resp.hovered() {
        BG_HOVER
    } else {
        Color32::TRANSPARENT
    };
    let p = ui.painter();
    p.rect_filled(r, CornerRadius::same(7), bg);
    if selected {
        p.rect_stroke(r, CornerRadius::same(7), Stroke::new(1.0_f32, BORDER_STRONG), StrokeKind::Inside);
        p.circle_filled(pos2(r.left() + 11.0, r.center().y), 3.0, INK_PURE);
    } else {
        p.circle_stroke(pos2(r.left() + 11.0, r.center().y), 2.8, Stroke::new(1.0_f32, BORDER_STRONG));
    }
    let font = if selected { font_semi(11.0) } else { font_reg(11.0) };
    let text_avail = (w - 30.0 - if badge.is_some() { 62.0 } else { 8.0 }).max(80.0);
    let text = fit_text_to_width(p, label, font.clone(), text_avail);
    p.text(
        pos2(r.left() + 22.0, r.center().y),
        egui::Align2::LEFT_CENTER,
        text,
        font,
        if selected { INK_PURE } else { INK_HIGH },
    );
    if let Some(b) = badge {
        let is_default_badge = b.eq_ignore_ascii_case("default");
        let bw = if is_default_badge { 54.0 } else { 44.0 };
        let br = Rect::from_min_size(pos2(r.right() - bw - 6.0, r.center().y - 8.0), vec2(bw, 16.0));
        if is_default_badge {
            // Solid pure-white read-only status pill so it never looks like the outlined "Set Default" button
            p.rect_filled(br, CornerRadius::same(8), INK_PURE);
            p.text(br.center(), egui::Align2::CENTER_CENTER, b, font_semi(7.8), INK_ON_LIGHT);
        } else {
            p.rect_filled(br, CornerRadius::same(5), BG_TRACK);
            p.rect_stroke(br, CornerRadius::same(5), Stroke::new(0.8_f32, BORDER_HAIR), StrokeKind::Inside);
            p.text(br.center(), egui::Align2::CENTER_CENTER, b, font_med(8.6), INK_MID);
        }
    }
    resp.clicked()
}

fn rail_device_button(
    ui: &mut Ui,
    id: &'static str,
    rect: Rect,
    selected: bool,
    dot_col: Color32,
    caption: &str,
    tooltip: &str,
    draw_icon: impl FnOnce(&egui::Painter, Pos2, Color32),
) -> Response {
    let resp = ui.interact(rect, ui.id().with(id), Sense::click());
    let hov = resp.hovered();
    let p = ui.painter();
    if selected {
        p.rect_filled(rect, CornerRadius::same(11), BG_CARD);
        p.rect_stroke(rect, CornerRadius::same(11), Stroke::new(1.0_f32, BORDER_STRONG), StrokeKind::Inside);
        let bar = Rect::from_center_size(pos2(rect.left() - 8.0, rect.center().y), vec2(3.0, 22.0));
        p.rect_filled(bar, CornerRadius::same(2), INK_PURE);
    } else if hov {
        p.rect_filled(rect, CornerRadius::same(11), BG_HOVER);
    }
    let fg = if selected { INK_PURE } else if hov { INK_HIGH } else { INK_MID };
    draw_icon(p, pos2(rect.center().x, rect.center().y - 7.0), fg);
    p.circle_filled(pos2(rect.right() - 8.0, rect.top() + 8.0), 2.5, dot_col);
    p.text(
        pos2(rect.center().x, rect.bottom() - 10.5),
        egui::Align2::CENTER_CENTER,
        caption,
        font_med(9.2),
        if selected { INK_HIGH } else { INK_DIM },
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tooltip)
}

fn draw_icon_shield(p: &egui::Painter, c: Pos2, col: Color32) {
    let pts = vec![
        pos2(c.x, c.y - 6.6),
        pos2(c.x + 5.6, c.y - 4.2),
        pos2(c.x + 5.0, c.y + 1.5),
        pos2(c.x, c.y + 6.6),
        pos2(c.x - 5.0, c.y + 1.5),
        pos2(c.x - 5.6, c.y - 4.2),
        pos2(c.x, c.y - 6.6),
    ];
    p.add(egui::Shape::line(pts, Stroke::new(1.35_f32, col)));
}

fn draw_icon_info(p: &egui::Painter, c: Pos2, col: Color32) {
    p.circle_stroke(c, 5.2, Stroke::new(1.3_f32, col));
    p.circle_filled(pos2(c.x, c.y - 2.4), 0.9, col);
    p.line_segment(
        [pos2(c.x, c.y - 0.2), pos2(c.x, c.y + 3.0)],
        Stroke::new(1.35_f32, col),
    );
}

fn draw_icon_keyboard(p: &egui::Painter, c: Pos2, col: Color32) {
    let r = Rect::from_center_size(c, vec2(12.2, 8.2));
    p.rect_stroke(r, CornerRadius::same(2), Stroke::new(1.25_f32, col), StrokeKind::Inside);
    for row_y in [c.y - 1.5, c.y + 0.5] {
        for dx in [-3.4_f32, -1.1, 1.1, 3.4] {
            p.circle_filled(pos2(c.x + dx, row_y), 0.65, col);
        }
    }
    p.line_segment(
        [pos2(c.x - 2.6, c.y + 2.3), pos2(c.x + 2.6, c.y + 2.3)],
        Stroke::new(1.1_f32, col),
    );
}

fn draw_icon_refresh(p: &egui::Painter, c: Pos2, col: Color32) {
    // Symmetric dual-arc circular refresh icon with crisp filled triangular arrowheads
    let r = 5.0_f32;
    let stroke = Stroke::new(1.3_f32, col);
    for base_a in [0.18_f32, std::f32::consts::PI + 0.18_f32] {
        let arc_len = 2.08_f32; // ~119 deg per arc for balanced open gaps
        let end_a = base_a + arc_len;
        let pts: Vec<Pos2> = (0..=14)
            .map(|i| {
                let a = base_a + arc_len * (i as f32 / 14.0);
                pos2(c.x + a.cos() * r, c.y + a.sin() * r)
            })
            .collect();
        p.add(egui::Shape::line(pts, stroke));

        // Solid equilateral arrowhead aligned cleanly along the tangent at arc end
        let tip = pos2(c.x + end_a.cos() * r, c.y + end_a.sin() * r);
        let fwd = vec2(-end_a.sin(), end_a.cos());
        let out = vec2(end_a.cos(), end_a.sin());
        let tri = vec![
            tip + fwd * 1.9,
            tip - fwd * 1.6 + out * 2.0,
            tip - fwd * 1.6 - out * 2.0,
        ];
        p.add(egui::Shape::convex_polygon(tri, col, Stroke::NONE));
    }
}

fn egui_key_to_win32_vk(key: egui::Key) -> Option<u32> {
    use egui::Key;
    Some(match key {
        Key::A => b'A' as u32,
        Key::B => b'B' as u32,
        Key::C => b'C' as u32,
        Key::D => b'D' as u32,
        Key::E => b'E' as u32,
        Key::F => b'F' as u32,
        Key::G => b'G' as u32,
        Key::H => b'H' as u32,
        Key::I => b'I' as u32,
        Key::J => b'J' as u32,
        Key::K => b'K' as u32,
        Key::L => b'L' as u32,
        Key::M => b'M' as u32,
        Key::N => b'N' as u32,
        Key::O => b'O' as u32,
        Key::P => b'P' as u32,
        Key::Q => b'Q' as u32,
        Key::R => b'R' as u32,
        Key::S => b'S' as u32,
        Key::T => b'T' as u32,
        Key::U => b'U' as u32,
        Key::V => b'V' as u32,
        Key::W => b'W' as u32,
        Key::X => b'X' as u32,
        Key::Y => b'Y' as u32,
        Key::Z => b'Z' as u32,
        Key::Num0 => b'0' as u32,
        Key::Num1 => b'1' as u32,
        Key::Num2 => b'2' as u32,
        Key::Num3 => b'3' as u32,
        Key::Num4 => b'4' as u32,
        Key::Num5 => b'5' as u32,
        Key::Num6 => b'6' as u32,
        Key::Num7 => b'7' as u32,
        Key::Num8 => b'8' as u32,
        Key::Num9 => b'9' as u32,
        Key::F1 => 0x70,
        Key::F2 => 0x71,
        Key::F3 => 0x72,
        Key::F4 => 0x73,
        Key::F5 => 0x74,
        Key::F6 => 0x75,
        Key::F7 => 0x76,
        Key::F8 => 0x77,
        Key::F9 => 0x78,
        Key::F10 => 0x79,
        Key::F11 => 0x7A,
        Key::F12 => 0x7B,
        Key::ArrowUp => 0x26,
        Key::ArrowDown => 0x28,
        Key::ArrowLeft => 0x25,
        Key::ArrowRight => 0x27,
        Key::Space => 0x20,
        Key::Tab => 0x09,
        Key::Enter => 0x0D,
        Key::Backspace => 0x08,
        Key::Insert => 0x2D,
        Key::Delete => 0x2E,
        Key::Home => 0x24,
        Key::End => 0x23,
        Key::PageUp => 0x21,
        Key::PageDown => 0x22,
        Key::Minus => 0xBD,
        Key::Equals => 0xBB,
        Key::OpenBracket => 0xDB,
        Key::CloseBracket => 0xDD,
        Key::Backslash => 0xDC,
        Key::Semicolon => 0xBA,
        Key::Quote => 0xDE,
        Key::Comma => 0xBC,
        Key::Period => 0xBE,
        Key::Slash => 0xBF,
        Key::Backtick => 0xC0,
        _ => return None,
    })
}

fn draw_icon_bolt(p: &egui::Painter, c: Pos2, col: Color32) {
    let pts = vec![
        pos2(c.x + 1.0, c.y - 5.2),
        pos2(c.x - 3.2, c.y + 0.4),
        pos2(c.x + 0.2, c.y + 0.4),
        pos2(c.x - 1.0, c.y + 5.2),
        pos2(c.x + 3.2, c.y - 0.4),
        pos2(c.x - 0.2, c.y - 0.4),
        pos2(c.x + 1.0, c.y - 5.2),
    ];
    p.add(egui::Shape::line(pts, Stroke::new(1.25_f32, col)));
}

fn draw_icon_tray_hide(p: &egui::Painter, c: Pos2, col: Color32) {
    // Downward arrow into tray baseline
    p.line_segment([pos2(c.x, c.y - 4.8), pos2(c.x, c.y + 1.4)], Stroke::new(1.35_f32, col));
    p.line_segment([pos2(c.x - 2.9, c.y - 1.4), pos2(c.x, c.y + 1.6)], Stroke::new(1.35_f32, col));
    p.line_segment([pos2(c.x + 2.9, c.y - 1.4), pos2(c.x, c.y + 1.6)], Stroke::new(1.35_f32, col));
    p.line_segment([pos2(c.x - 4.6, c.y + 4.2), pos2(c.x + 4.6, c.y + 4.2)], Stroke::new(1.4_f32, col));
}

fn draw_icon_power(p: &egui::Painter, c: Pos2, col: Color32) {
    let r = 4.6;
    let start_a = -std::f32::consts::FRAC_PI_2 + 0.55;
    let end_a = start_a + std::f32::consts::TAU - 1.10;
    let pts: Vec<Pos2> = (0..=16)
        .map(|i| {
            let t = i as f32 / 16.0;
            let a = start_a + t * (end_a - start_a);
            pos2(c.x + a.cos() * r, c.y + a.sin() * r + 0.6)
        })
        .collect();
    p.add(egui::Shape::line(pts, Stroke::new(1.35_f32, col)));
    p.line_segment([pos2(c.x, c.y - 5.2), pos2(c.x, c.y + 0.2)], Stroke::new(1.4_f32, col));
}

fn mouse_blink_preview_level(t_secs: f32, speed: u8) -> f32 {
    // Smooth continuous breathing wave (zero flat cutoff/snap): ~6.8s at Speed 1 down to ~3.2s at Speed 5.
    let spd = speed.clamp(1, 5);
    let period = 6.8 - (spd - 1) as f32 * 0.9;
    let phase = (t_secs % period) / period;
    0.5 - 0.5 * (phase * std::f32::consts::TAU).cos()
}

fn ease_out_cubic(t: f32) -> f32 {
    let u = 1.0 - t.clamp(0.0, 1.0);
    1.0 - u * u * u
}

// --- Pure helpers ---
fn snap_50(v: u16) -> u16 {
    ((v.clamp(50, 26_000) + 25) / 50 * 50).clamp(50, 26_000)
}

fn fmt_thousands(v: u16) -> String {
    if v >= 1000 {
        format!("{},{:03}", v / 1000, v % 1000)
    } else {
        v.to_string()
    }
}

fn format_polling_latency(hz: u16) -> String {
    if hz == 0 {
        return "--".to_string();
    }
    format!("{:.2} ms", 1000.0 / hz as f32)
}

fn format_duration_label(secs: u16, options: &[(u16, &str)]) -> String {
    options
        .iter()
        .find(|(s, _)| *s == secs)
        .map(|(_, l)| (*l).to_string())
        .unwrap_or_else(|| format!("{secs} sec"))
}

pub(crate) fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    Color32::from_rgba_unmultiplied(
        (a.r() as f32 + (b.r() as f32 - a.r() as f32) * t).round() as u8,
        (a.g() as f32 + (b.g() as f32 - a.g() as f32) * t).round() as u8,
        (a.b() as f32 + (b.b() as f32 - a.b() as f32) * t).round() as u8,
        (a.a() as f32 + (b.a() as f32 - a.a() as f32) * t).round() as u8,
    )
}

fn split_perceptual_brightness(rgb: [u8; 3]) -> ([u8; 3], u8) {
    let max_ch = rgb[0].max(rgb[1]).max(rgb[2]);
    if max_ch == 0 {
        return ([255, 255, 255], 100);
    }
    let lin = max_ch as f32 / 255.0;
    let pct = (lin.powf(1.0 / 1.8) * 100.0).round().clamp(5.0, 100.0) as u8;
    let hue = [
        ((rgb[0] as f32 / max_ch as f32) * 255.0).round() as u8,
        ((rgb[1] as f32 / max_ch as f32) * 255.0).round() as u8,
        ((rgb[2] as f32 / max_ch as f32) * 255.0).round() as u8,
    ];
    (hue, pct)
}

#[cfg(test)]
mod tests {
    use super::*;

    impl FirmXApp {
        fn new_for_test() -> Self {
            let (cmd_tx, _cmd_rx) = std::sync::mpsc::channel();
            let (_evt_tx, evt_rx) = std::sync::mpsc::channel();
            let mut snap = DeviceSnapshot::default();
            snap.receiver_connected = true;
            snap.mouse_online = true;
            snap.connection_kind = ConnectionKind::Dongle4K;
            snap.has_4k_dongle_present = true;
            let draft = MouseConfig::default();
            snap.config = Some(draft.clone());

            Self {
                cmd_tx,
                evt_rx,
                tray: None,
                quitting: Arc::new(AtomicBool::new(false)),
                titlebar_styled: true,
                autostart: false,
                tab: Tab::Performance,
                snap,
                draft,
                split_xy_dpi: false,
                dongle_revert: None,
                mouse_led_revert: None,
                dpi_revert: None,
                lod_debounce_revert: None,
                tracking_revert: None,
                power_revert: None,
                dongle_picker_pending: false,
                dpi_color_picker_pending: false,
                pointer_was_down: false,
                led_effect: LedEffect::Solid,
                led_pace: EffectPace::Medium,
                led_pause_while_active: true,
                led_hue_rgb: [255, 255, 255],
                led_brightness_pct: 100,
                dongle_bat_colors: DEFAULT_BATTERY_TIER_COLORS,
                dongle_bat_bright_pct: 100,
                preview_bat_tier: None,
                led_synced_once: true,
                dongle_bat_picker_pending: false,
                preview_started: Instant::now(),
                poll_test_active: false,
                poll_history: VecDeque::new(),
                poll_last_sample: Instant::now(),
                anim_clock: Instant::now(),
                tab_switched_at: None,
                had_first_snapshot: true,
                state_transition: None,
                display_glow_rgb: [255.0, 255.0, 255.0],
                display_glow_alpha: 1.0,
                last_frame_at: Instant::now(),
                active_button_pin: 0,
                hdr_seq: [0; 7],
                hdr_seq_at: Instant::now(),
                row_heights: HashMap::new(),
                active_device: ActiveDevice::Mouse,
                robx_tab: RobXTab::Rob3D,
                hs_cmd_tx: std::sync::mpsc::channel().0,
                hs_evt_rx: std::sync::mpsc::channel().1,
                hs_snap: HeadsetSnapshot {
                    connected: true,
                    robx_has_output: true,
                    ..Default::default()
                },
                hs_draft: HeadsetSettings::default(),
                hs_synced_once: true,
                boom_notice_dismissed: false,
                robx_output_menu_open: false,
                robx_eq_profiles_open: false,
                robx_new_profile_name: String::new(),
                robx_eq_selected_band: 0,
                robx_eq_focused: false,
                robx_eq_edit_band: None,
                robx_eq_edit_text: String::new(),
                robx_eq_edit_just_opened: false,
                robx_eq_drag_grab_dy: 0.0,
                robx_eq_drag_start_y: 0.0,
                robx_eq_drag_moved: false,
                robx_eq_committed_gains: [0.0; 10],
                robx_eq_committed_preset: EqPreset::StudioFlat,
                robx_eq_committed_profile: None,
                robx_pitch_drag_frac: 0.0,
                rob3d_sweep_start: None,
                rob3d_lr_sweep_start: None,
                rob3d_ping_spk: None,
                rob3d_mute_spk: [None; 8],
                robx_vol_editing: false,
                robx_vol_edit_text: String::new(),
                robx_vol_edit_just_opened: false,
                last_vol_sfx_at: None,
                display_out_peak: 0.0,
                display_mic_peak: 0.0,
                display_spectrum: [0.0; 10],
                robx_toggle_grace_until: None,
                display_app_peaks: HashMap::new(),
                app_icon_cache: HashMap::new(),
                diag: SystemDiagnostics::default(),
                update_state: UpdateState::Idle,
                about_open: false,
                about_opened_at: None,
                hotkeys_open: false,
                hotkeys_opened_at: None,
                hotkey_capture_key: None,
                overlay_open: false,
                overlay_opened_at: None,
                overlay_test_idx: 0,
                overlay_pin_preview: true,
                overlay_last_pinned: None,
                win_pointer: WinPointerSettings::default(),
                win_pointer_client: None,
                pending_tray_nav: Arc::new(Mutex::new(None)),
                logs: VecDeque::new(),
                toast: None,
            }
        }

        fn run_centered_frame<R>(
            &mut self,
            ctx: &egui::Context,
            vw: f32,
            vh: f32,
            body: impl FnOnce(&mut Self, &mut Ui) -> R,
        ) -> R {
            let mut input = egui::RawInput::default();
            input.screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(vw, vh)));
            let mut body_opt = Some(body);
            let mut out = None;
            let _ = ctx.run(input, |ctx| {
                self.ui_device_rail(ctx);
                self.ui_top_bar(ctx);
                self.ui_bottom_bar(ctx);
                let canvas = Frame::NONE.fill(BG_VOID).inner_margin(Margin {
                    left: 24,
                    right: 24,
                    top: 12,
                    bottom: 10,
                });
                egui::CentralPanel::default().frame(canvas).show(ctx, |ui| {
                    ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            let (content_w, side_pad) =
                                centered_studio_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 0.0;
                                if side_pad > 0.0 {
                                    ui.add_space(side_pad);
                                }
                                ui.allocate_ui_with_layout(
                                    vec2(content_w, 0.0),
                                    Layout::top_down(Align::Min),
                                    |ui| {
                                        ui.set_min_width(content_w);
                                        ui.set_max_width(content_w);
                                        if let Some(f) = body_opt.take() {
                                            out = Some(f(self, ui));
                                        }
                                    },
                                );
                            });
                        });
                });
            });
            out.unwrap()
        }
    }

    #[test]
    fn inter_variable_and_fallback_fonts_load_cleanly() {
        let ctx = egui::Context::default();
        install_fonts(&ctx);
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.label(txt_reg("Inter Variable Regular", 14.0, INK_HIGH));
                ui.label(txt_med("Inter Medium", 14.0, INK_HIGH));
                ui.label(txt_semi("Inter SemiBold", 18.0, INK_PURE));
            });
        });
    }

    #[test]
    fn top_bar_telemetry_cards_share_exact_height_and_baseline() {
        for dev in [ActiveDevice::Mouse, ActiveDevice::RobX, ActiveDevice::Headset] {
            for (vw, vh) in [(1144.0_f32, 760.0_f32), (984.0_f32, 640.0_f32), (1920.0_f32, 1080.0_f32)] {
                let ctx = egui::Context::default();
                install_fonts(&ctx);
                apply_monochrome_theme(&ctx);
                let mut app = FirmXApp::new_for_test();
                app.active_device = dev;
                let mut input = egui::RawInput::default();
                input.screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(vw, vh)));
                let mut cards = [Rect::NOTHING; 3];
                let _ = ctx.run(input, |ctx| {
                    cards = app.ui_top_bar_measured(ctx);
                });
                for c in &cards {
                    assert!((c.height() - 50.0).abs() <= 0.5, "dev={dev:?} vw={vw}: card height mismatch: {c:?}");
                    assert!((c.top() - cards[0].top()).abs() <= 0.5, "dev={dev:?} vw={vw}: top edge mismatch");
                    assert!((c.bottom() - cards[0].bottom()).abs() <= 0.5, "dev={dev:?} vw={vw}: bottom edge mismatch");
                }
                assert!((cards[0].right() - cards[1].left()).abs() <= 0.5, "dev={dev:?} vw={vw}: card0/1 not flush");
                assert!((cards[1].right() - cards[2].left()).abs() <= 0.5, "dev={dev:?} vw={vw}: card1/2 not flush");
            }
        }
    }

    #[test]
    fn hud_latency_label_formats_polling_rates() {
        assert_eq!(format_polling_latency(4000), "0.25 ms");
        assert_eq!(format_polling_latency(2000), "0.50 ms");
        assert_eq!(format_polling_latency(1000), "1.00 ms");
        assert_eq!(format_polling_latency(125), "8.00 ms");
        assert_eq!(format_polling_latency(0), "--");
    }

    #[test]
    fn performance_bento_rows_align_heights_and_fit_windowed_view() {
        for (vw, vh) in [(1144.0_f32, 760.0_f32), (984.0_f32, 640.0_f32), (1920.0_f32, 1080.0_f32)] {
            let ctx = egui::Context::default();
            install_fonts(&ctx);
            apply_monochrome_theme(&ctx);

            let mut app = FirmXApp::new_for_test();

            // Verify zero vertical shift when Apply/Cancel appears on Performance cards
            let _ = app.run_centered_frame(&ctx, vw, vh, |a, ui| a.ui_performance_measured(ui));
            let (r1_base, r2_base, r3_base) =
                app.run_centered_frame(&ctx, vw, vh, |a, ui| a.ui_performance_measured(ui));

            app.capture_power_revert();
            let _ = app.run_centered_frame(&ctx, vw, vh, |a, ui| a.ui_performance_measured(ui));
            let (r1, r2, r3) =
                app.run_centered_frame(&ctx, vw, vh, |a, ui| a.ui_performance_measured(ui));
            assert!(
                (r1[0].bottom() - r1_base[0].bottom()).abs() <= 0.5
                    && (r2[0].bottom() - r2_base[0].bottom()).abs() <= 0.5
                    && (r3.bottom() - r3_base.bottom()).abs() <= 0.5,
                "vw={vw}: Apply/Cancel caused vertical shift!"
            );

            assert!(
                (r1[0].bottom() - r1[1].bottom()).abs() <= 2.0,
                "vw={vw}: perf row 1 heights mismatched ({:?} vs {:?})",
                r1[0],
                r1[1]
            );
            assert!(
                (r2[0].bottom() - r2[1].bottom()).abs() <= 2.0,
                "vw={vw}: perf row 2 heights mismatched ({:?} vs {:?})",
                r2[0],
                r2[1]
            );
            assert!(r1[0].right() + 12.0 <= r1[1].left(), "vw={vw}: row 1 overlap");
            assert!(r2[0].right() + 12.0 <= r2[1].left(), "vw={vw}: row 2 overlap");
            assert!(r2[0].top() >= r1[0].bottom() + 8.0, "vw={vw}: row 2 below row 1");
            assert!(r3.top() >= r2[0].bottom() + 8.0, "vw={vw}: row 3 below row 2");

            if (vw - 1144.0).abs() < 1.0 {
                assert!(
                    r3.bottom() <= vh - 42.0 - 6.0,
                    "Performance tab should fit in one view at 1144×760 without scrolling: r3.bottom={} > limit={}",
                    r3.bottom(),
                    vh - 48.0
                );
            }
            if vw >= 1900.0 {
                assert!(r3.width() <= STUDIO_MAX_WIDTH + 4.0, "fullscreen too wide: {:?}", r3);
                assert!(r3.left() > 300.0 && vw - r3.right() > 300.0, "fullscreen not centered: {:?}", r3);
            }
        }
    }

    #[test]
    fn light_option_b_two_column_layout_has_mouse_left_and_receiver_right() {
        for (vw, vh, has_4k, eff) in [
            (1144.0_f32, 760.0_f32, true, LedEffect::Solid),
            (1144.0_f32, 760.0_f32, true, LedEffect::Battery),
            (1144.0_f32, 760.0_f32, true, LedEffect::Rainbow),
            (964.0_f32, 620.0_f32, true, LedEffect::Solid),
            (1920.0_f32, 1080.0_f32, true, LedEffect::Battery),
            (1144.0_f32, 760.0_f32, false, LedEffect::Solid),
        ] {
            let ctx = egui::Context::default();
            install_fonts(&ctx);
            apply_monochrome_theme(&ctx);

            let mut app = FirmXApp::new_for_test();
            app.tab = Tab::Light;
            app.led_effect = eff;
            app.draft.dpi_led_mode = DpiLedMode::Flicker;
            app.draft.dpi_count = 4;
            app.snap.has_4k_dongle_present = has_4k;
            app.snap.connection_kind = if has_4k {
                ConnectionKind::Dongle4K
            } else {
                ConnectionKind::Dongle1K
            };
            app.capture_mouse_led_revert();

            let _ = app.run_centered_frame(&ctx, vw, vh, |a, ui| a.ui_light_measured(ui));
            let (left_rect, right_rect) =
                app.run_centered_frame(&ctx, vw, vh, |a, ui| a.ui_light_measured(ui));

            assert!(
                left_rect.right() + 12.0 <= right_rect.left(),
                "vw={vw} has_4k={has_4k}: mouse column overlaps receiver column ({left_rect:?} vs {right_rect:?})"
            );
            assert!(
                (left_rect.bottom() - right_rect.bottom()).abs() <= 2.0,
                "vw={vw} has_4k={has_4k}: light cards not equal height ({left_rect:?} vs {right_rect:?})"
            );
            if (vw - 1144.0).abs() < 1.0 {
                assert!(
                    right_rect.bottom() <= vh - 42.0 - 4.0,
                    "Light tab ({eff:?}) overflowed 1144x760: bottom={} > {}",
                    right_rect.bottom(),
                    vh - 46.0
                );
            }
            if vw >= 1900.0 {
                assert!(left_rect.left() > 300.0 && vw - right_rect.right() > 300.0);
            }
        }
    }

    #[test]
    fn buttons_and_system_bento_equal_height_and_centered() {
        for (vw, vh) in [(1124.0_f32, 720.0_f32), (1920.0_f32, 1080.0_f32)] {
            let ctx = egui::Context::default();
            install_fonts(&ctx);
            apply_monochrome_theme(&ctx);

            let mut app = FirmXApp::new_for_test();
            app.tab = Tab::Buttons;
            let _ = app.run_centered_frame(&ctx, vw, vh, |a, ui| a.ui_buttons_measured(ui));
            let (bl, br) =
                app.run_centered_frame(&ctx, vw, vh, |a, ui| a.ui_buttons_measured(ui));
            assert!(bl.right() + 12.0 <= br.left(), "vw={vw}: buttons overlap");
            assert!((bl.bottom() - br.bottom()).abs() <= 2.0, "vw={vw}: buttons unequal height ({bl:?} vs {br:?})");
            if vw >= 1900.0 {
                assert!(bl.left() > 300.0 && vw - br.right() > 300.0);
            }

            app.tab = Tab::System;
            let _ = app.run_centered_frame(&ctx, vw, vh, |a, ui| a.ui_system_measured(ui));
            let (sl, sr) =
                app.run_centered_frame(&ctx, vw, vh, |a, ui| a.ui_system_measured(ui));
            assert!(sl.right() + 12.0 <= sr.left(), "vw={vw}: system overlap");
            assert!((sl.bottom() - sr.bottom()).abs() <= 2.0, "vw={vw}: system unequal height ({sl:?} vs {sr:?})");
            if vw >= 1900.0 {
                assert!(sl.left() > 300.0 && vw - sr.right() > 300.0);
            }
        }
    }

    #[test]
    fn mouse_blink_preview_spans_range_and_scales_with_speed() {
        for speed in 1..=5 {
            let mut min_v = 1.0_f32;
            let mut max_v = 0.0_f32;
            let mut prev = mouse_blink_preview_level(0.0, speed);
            for i in 1..700 {
                let v = mouse_blink_preview_level(i as f32 * 0.01, speed);
                assert!((0.0..=1.0).contains(&v), "out of range: {v}");
                assert!(
                    (v - prev).abs() < 0.02,
                    "speed {speed} blink curve should stay smooth without snaps (delta={})",
                    (v - prev).abs()
                );
                prev = v;
                min_v = min_v.min(v);
                max_v = max_v.max(v);
            }
            assert!(min_v < 0.01, "speed {speed} should fade cleanly to dark: {min_v}");
            assert!(max_v > 0.99, "speed {speed} should reach peak: {max_v}");
        }

        let first_peak_time = |speed: u8| -> f32 {
            (1..400)
                .map(|i| i as f32 * 0.01)
                .find(|&t| mouse_blink_preview_level(t, speed) > 0.99)
                .unwrap()
        };
        assert!(first_peak_time(5) < first_peak_time(1));
    }

    #[test]
    fn revert_scope_auto_commits_on_section_change_tab_switch_and_noop() {
        let mut app = FirmXApp::new_for_test();
        let orig_motion = app.draft.motion_sync;

        app.capture_dpi_revert();
        assert!(app.dpi_revert.is_some());

        app.capture_tracking_revert();
        assert!(app.dpi_revert.is_none());
        assert!(app.tracking_revert.is_some());

        app.draft.motion_sync = !orig_motion;
        app.prune_unchanged_reverts();
        assert!(app.tracking_revert.is_some());
        app.draft.motion_sync = orig_motion;
        app.prune_unchanged_reverts();
        assert!(app.tracking_revert.is_none());

        app.tab = Tab::Light;
        app.capture_mouse_led_revert();
        assert!(app.mouse_led_revert.is_some());
        app.switch_tab(Tab::Performance);
        assert!(app.mouse_led_revert.is_none());

        app.capture_power_revert();
        assert!(app.power_revert.is_some());
        assert!(app.tracking_revert.is_none());
    }

    #[test]
    fn split_xy_toggle_off_unifies_stages_and_supports_revert() {
        let mut app = FirmXApp::new_for_test();
        app.draft.dpi_stages[0].x = 1600;
        app.draft.dpi_stages[0].y = 1200;
        app.draft.dpi_stages[1].x = 800;
        app.draft.dpi_stages[1].y = 600;
        app.snap.config = Some(app.draft.clone());
        app.split_xy_dpi = true;

        // Toggling Split X/Y OFF without dragging sliders must unify all stages & expose Apply/Cancel
        app.set_split_xy_dpi(false);
        assert!(!app.split_xy_dpi);
        assert_eq!(app.draft.dpi_stages[0].x, 1600);
        assert_eq!(app.draft.dpi_stages[0].y, 1600);
        assert_eq!(app.draft.dpi_stages[1].x, 800);
        assert_eq!(app.draft.dpi_stages[1].y, 800);
        assert!(app.dpi_revert.is_some());
        app.prune_unchanged_reverts();
        assert!(app.dpi_revert.is_some(), "unifying Y=X is a real change and must stay revertible");

        // Cancelling restores split X/Y values and toggle state
        let rev = app.dpi_revert.take().unwrap();
        app.draft.dpi_stages = rev.stages;
        app.split_xy_dpi = rev.stages.iter().any(|st| st.x != st.y);
        assert!(app.split_xy_dpi);
        assert_eq!(app.draft.dpi_stages[0].y, 1200);
        assert_eq!(app.draft.dpi_stages[1].y, 600);
    }

    #[test]
    fn dpi_option_a_fits_one_view_for_two_and_six_stages() {
        for count in [1u8, 2, 3, 4, 5, 6] {
            for (vw, vh) in [(1144.0_f32, 760.0_f32), (1920.0_f32, 1080.0_f32)] {
                let ctx = egui::Context::default();
                install_fonts(&ctx);
                apply_monochrome_theme(&ctx);
                let mut app = FirmXApp::new_for_test();
                app.draft.dpi_count = count;
                app.draft.dpi_active = count - 1;
                if count == 2 {
                    app.draft.sensor_mode = SensorMode::Corded;
                }
                let _ = app.run_centered_frame(&ctx, vw, vh, |a, ui| a.ui_performance_measured(ui));
                let (r1, r2, r3) =
                    app.run_centered_frame(&ctx, vw, vh, |a, ui| a.ui_performance_measured(ui));
                assert!(
                    (r1[0].bottom() - r1[1].bottom()).abs() <= 2.0,
                    "count={count} vw={vw}: row 1 unequal height"
                );
                assert!(
                    (r2[0].bottom() - r2[1].bottom()).abs() <= 2.0,
                    "count={count} vw={vw}: row 2 unequal height"
                );
                if (vw - 1144.0).abs() < 1.0 {
                    assert!(
                        r3.bottom() <= vh - 42.0 - 6.0,
                        "count={count}: Performance tab overflowed 1144x760: r3.bottom={} > {}",
                        r3.bottom(),
                        vh - 48.0
                    );
                } else {
                    assert!(
                        r3.width() <= STUDIO_MAX_WIDTH + 4.0,
                        "count={count}: fullscreen too wide: {:?}",
                        r3
                    );
                }
            }
        }
    }

    #[test]
    fn responsive_zoom_scales_cleanly_in_fullscreen_without_oscillation() {
        assert_eq!(compute_responsive_zoom(1144.0, 760.0, 1.0), 1.0);
        let z_1080 = compute_responsive_zoom(1920.0, 1017.0, 1.0);
        assert!(
            (1.30..=1.34).contains(&z_1080),
            "expected ~1.32 zoom on 1920x1017 maximized, got {z_1080}"
        );
        assert_eq!(compute_responsive_zoom(2560.0, 1377.0, 1.0), 1.44);

        for (raw_w, raw_h) in [
            (1920.0_f32, 1017.0_f32),
            (1536.0_f32, 814.0_f32),
            (1356.0_f32, 921.6_f32),
            (1144.0_f32, 760.0_f32),
        ] {
            let mut zoom = 1.0_f32;
            let mut history = Vec::new();
            for _ in 0..10 {
                let screen = vec2(raw_w / zoom, raw_h / zoom);
                let raw_back = screen * zoom;
                zoom = compute_responsive_zoom(raw_back.x, raw_back.y, zoom);
                history.push(zoom);
            }
            for w in history.windows(2).skip(1) {
                assert!(
                    (w[0] - w[1]).abs() < f32::EPSILON,
                    "zoom oscillated for {raw_w}x{raw_h}: {history:?}"
                );
            }
        }

        // Verify Performance tab still fits vertically within zoomed 1920x1017 viewport
        let ctx = egui::Context::default();
        install_fonts(&ctx);
        apply_monochrome_theme(&ctx);
        let vw = 1920.0 / z_1080;
        let vh = 1017.0 / z_1080;
        let mut app = FirmXApp::new_for_test();
        let _ = app.run_centered_frame(&ctx, vw, vh, |a, ui| a.ui_performance_measured(ui));
        let (_r1, _r2, r3) =
            app.run_centered_frame(&ctx, vw, vh, |a, ui| a.ui_performance_measured(ui));
        assert!(
            r3.bottom() <= vh - 42.0 - 4.0,
            "Performance tab should fit inside zoomed 1920x1017 viewport (zoom={z_1080}): r3.bottom={} > limit={}",
            r3.bottom(),
            vh - 46.0
        );
    }

    #[test]
    fn color_picker_hsv_and_hex_roundtrip() {
        for sample in [
            [255, 255, 255],
            [0, 0, 0],
            [255, 59, 48],
            [24, 230, 68],
            [0, 210, 255],
            [148, 66, 255],
            [255, 162, 0],
        ] {
            let (h, s, v) = rgb_to_hsv_f32(sample);
            let back = hsv_to_rgb_f32(h, s, v);
            for i in 0..3 {
                assert!(
                    (back[i] as i16 - sample[i] as i16).abs() <= 1,
                    "roundtrip mismatch for {sample:?}: got {back:?}"
                );
            }
        }
        assert_eq!(parse_hex_color("#FF3B30"), Some([255, 59, 48]));
        assert_eq!(parse_hex_color("00ffaa"), Some([0, 255, 170]));
        assert_eq!(parse_hex_color(" #18e644 "), Some([24, 230, 68]));
        assert_eq!(parse_hex_color("#fff"), None);
        assert_eq!(parse_hex_color("xyz123"), None);
    }

    #[test]
    fn no_em_dash_in_source_files() {
        let em = '\u{2014}';
        for (name, src) in [
            ("app.rs", include_str!("app.rs")),
            ("tray.rs", include_str!("tray.rs")),
            ("worker.rs", include_str!("worker.rs")),
            ("audio_dsp.rs", include_str!("audio_dsp.rs")),
            ("headset.rs", include_str!("headset.rs")),
            ("ui_headset.rs", include_str!("ui_headset.rs")),
            ("hid_win.rs", include_str!("hid_win.rs")),
            ("main.rs", include_str!("main.rs")),
            ("robx_dsp/src/lib.rs", include_str!("../robx_dsp/src/lib.rs")),
        ] {
            assert!(
                !src.contains(em),
                "{name} still contains a U+2014 em-dash character"
            );
        }
    }

    #[test]
    fn no_unchecked_instant_sub_in_sources() {
        let needle = format!("{} Duration::", "-");
        for (name, src) in [
            ("app.rs", include_str!("app.rs")),
            ("tray.rs", include_str!("tray.rs")),
            ("worker.rs", include_str!("worker.rs")),
            ("audio_dsp.rs", include_str!("audio_dsp.rs")),
            ("headset.rs", include_str!("headset.rs")),
            ("ui_headset.rs", include_str!("ui_headset.rs")),
            ("hid_win.rs", include_str!("hid_win.rs")),
            ("main.rs", include_str!("main.rs")),
            ("robx_dsp/src/lib.rs", include_str!("../robx_dsp/src/lib.rs")),
        ] {
            let code_only: String = src
                .lines()
                .filter(|l| !l.trim_start().starts_with("//"))
                .collect::<Vec<_>>()
                .join("\n");
            assert!(
                !code_only.contains(&needle),
                "{name} contains unchecked Instant - Duration subtraction"
            );
        }
    }

    #[test]
    fn robx_and_headset_tabs_fit_single_view_and_equal_heights() {
        for (vw, vh) in [(1144.0_f32, 760.0_f32), (1920.0_f32, 1080.0_f32)] {
            let ctx = egui::Context::default();
            install_fonts(&ctx);
            apply_monochrome_theme(&ctx);
            let mut app = FirmXApp::new_for_test();
            app.active_device = ActiveDevice::RobX;

            app.robx_tab = RobXTab::Rob3D;
            let _ = app.run_centered_frame(&ctx, vw, vh, |a, ui| a.ui_robx_3d_measured(ui));
            let (sl, sr) = app.run_centered_frame(&ctx, vw, vh, |a, ui| a.ui_robx_3d_measured(ui));
            assert!((sl.bottom() - sr.bottom()).abs() <= 2.0, "vw={vw}: Rob3D height mismatch");
            assert!(
                (sl.width() - sr.width()).abs() <= 2.0 && sr.right() <= vw,
                "vw={vw}: Rob3D horizontal overflow (left_w={}, right_w={}, right_edge={})",
                sl.width(),
                sr.width(),
                sr.right()
            );
            if (vw - 1144.0).abs() < 1.0 {
                assert!(
                    sr.bottom() <= vh - 42.0 - 4.0,
                    "Rob3D overflowed 1144x760: bottom={} > {}",
                    sr.bottom(),
                    vh - 46.0
                );
            }

            app.robx_tab = RobXTab::Equalizer;
            let _ = app.run_centered_frame(&ctx, vw, vh, |a, ui| a.ui_robx_equalizer_measured(ui));
            let eq_r = app.run_centered_frame(&ctx, vw, vh, |a, ui| a.ui_robx_equalizer_measured(ui));
            if (vw - 1144.0).abs() < 1.0 {
                assert!(
                    eq_r.bottom() <= vh - 42.0 - 4.0,
                    "Equalizer overflowed 1144x760: bottom={} > {}",
                    eq_r.bottom(),
                    vh - 46.0
                );
            }

            app.robx_tab = RobXTab::Engine;
            let _ = app.run_centered_frame(&ctx, vw, vh, |a, ui| a.ui_robx_engine_measured(ui));
            let (el, er) = app.run_centered_frame(&ctx, vw, vh, |a, ui| a.ui_robx_engine_measured(ui));
            assert!(
                (el.bottom() - er.bottom()).abs() <= 2.0,
                "vw={vw}: Engine height mismatch: el={el:?} er={er:?}"
            );
            if (vw - 1144.0).abs() < 1.0 {
                assert!(
                    er.bottom() <= vh - 42.0 - 4.0,
                    "Engine overflowed 1144x760: bottom={} > {}",
                    er.bottom(),
                    vh - 46.0
                );
            }

            app.robx_tab = RobXTab::MicStudio;
            let _ = app.run_centered_frame(&ctx, vw, vh, |a, ui| a.ui_robx_mic_studio_measured(ui));
            let (ml, mr) =
                app.run_centered_frame(&ctx, vw, vh, |a, ui| a.ui_robx_mic_studio_measured(ui));
            assert!((ml.bottom() - mr.bottom()).abs() <= 2.0, "vw={vw}: MicStudio height mismatch");
            if (vw - 1144.0).abs() < 1.0 {
                assert!(
                    mr.bottom() <= vh - 42.0 - 4.0,
                    "MicStudio overflowed 1144x760: bottom={} > {}",
                    mr.bottom(),
                    vh - 46.0
                );
            }

            app.robx_tab = RobXTab::AppMixer;
            let _ = app.run_centered_frame(&ctx, vw, vh, |a, ui| a.ui_robx_app_mixer_measured(ui));
            let am = app.run_centered_frame(&ctx, vw, vh, |a, ui| a.ui_robx_app_mixer_measured(ui));
            assert!(
                am.height() >= 420.0,
                "vw={vw}: AppMixer collapsed vertically: height={}",
                am.height()
            );
            if (vw - 1144.0).abs() < 1.0 {
                assert!(
                    am.bottom() <= vh - 42.0 - 4.0,
                    "AppMixer overflowed 1144x760: bottom={} > {}",
                    am.bottom(),
                    vh - 46.0
                );
            }

            app.active_device = ActiveDevice::Headset;
            let _ = app.run_centered_frame(&ctx, vw, vh, |a, ui| a.ui_whg03p_hardware_measured(ui));
            let (hl, hr) =
                app.run_centered_frame(&ctx, vw, vh, |a, ui| a.ui_whg03p_hardware_measured(ui));
            assert!((hl.bottom() - hr.bottom()).abs() <= 2.0, "vw={vw}: WHG03P hardware height mismatch");
            if (vw - 1144.0).abs() < 1.0 {
                assert!(
                    hr.bottom() <= vh - 42.0 - 4.0,
                    "WHG03P hardware overflowed 1144x760: bottom={} > {}",
                    hr.bottom(),
                    vh - 46.0
                );
            }
        }

        // Also verify narrowed window widths keep WHG03P & RobX Engine clean with zero cut-off
        let ctx = egui::Context::default();
        install_fonts(&ctx);
        apply_monochrome_theme(&ctx);
        let mut app = FirmXApp::new_for_test();
        app.active_device = ActiveDevice::Headset;
        let _ = app.run_centered_frame(&ctx, 840.0, 740.0, |a, ui| a.ui_whg03p_hardware_measured(ui));
        let (hl, hr) =
            app.run_centered_frame(&ctx, 840.0, 740.0, |a, ui| a.ui_whg03p_hardware_measured(ui));
        assert!((hl.bottom() - hr.bottom()).abs() <= 2.0, "narrow 840px WHG03P height mismatch");

        app.active_device = ActiveDevice::RobX;
        app.robx_tab = RobXTab::Engine;
        for (nw, nh) in [(840.0_f32, 740.0_f32), (960.0_f32, 740.0_f32)] {
            let _ = app.run_centered_frame(&ctx, nw, nh, |a, ui| a.ui_robx_engine_measured(ui));
            let (el, er) = app.run_centered_frame(&ctx, nw, nh, |a, ui| a.ui_robx_engine_measured(ui));
            assert!(el.right() <= nw + 1.0 && er.right() <= nw + 1.0, "Engine horizontal cut-off at {nw}px: el={el:?} er={er:?}");
        }
    }

    #[test]
    fn friendly_output_device_name_formats_windows_endpoints_cleanly() {
        assert_eq!(
            friendly_output_device_name(
                "Headphones (Studio Pro WHG03P)",
                Some(HeadsetLinkMode::Wireless24G)
            ),
            "Studio Pro WHG03P"
        );
        assert_eq!(
            friendly_output_device_name(
                "Headphones (3- Studio Pro WHG03P)",
                Some(HeadsetLinkMode::Bluetooth)
            ),
            "Studio Pro WHG03P · Bluetooth"
        );
        assert_eq!(
            friendly_output_device_name(
                "Headphones (2- Studio Pro WHG03P)",
                Some(HeadsetLinkMode::WiredUsb)
            ),
            "Studio Pro WHG03P · USB-C"
        );
        assert_eq!(
            friendly_output_device_name("Headset (Studio Pro WHG03P Hands-Free)", None),
            "Studio Pro · Hands-Free"
        );
        assert_eq!(
            friendly_output_device_name("Speakers (Realtek(R) Audio)", None),
            "Realtek Speakers"
        );
        assert_eq!(
            friendly_output_device_name("Headphones (Realtek High Definition Audio)", None),
            "Realtek Headphones"
        );
        assert_eq!(
            friendly_output_device_name("VG27AQ (NVIDIA High Definition Audio)", None),
            "VG27AQ"
        );
    }
}
