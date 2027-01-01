//! Background worker thread owning the Windows HID device handle.
//! Keeps the UI smooth and avoids freezing or crashing when the mouse
//! goes to sleep or the receiver is unplugged.

use crate::hid_win::{find_all_devices, DeviceIdentity, HidDevice};
use crate::protocol::{
    build_frame, code_to_polling, decode_paw3395_dpi, encode_dpi_led, encode_paw3395_dpi,
    format_hex, opcode_name, polling_to_code, sum55_word, val_pair, verify_checksum, ButtonAction,
    ConnectionKind, DpiLedMode, MouseConfig, SensorMode, ADDR_ADV_PARAMS, ADDR_BUTTONS,
    ADDR_DPI_ACTIVE, ADDR_DPI_COLORS, ADDR_DPI_COUNT, ADDR_DPI_LED, ADDR_DPI_TABLE, ADDR_LOD,
    ADDR_PERF_PARAMS, ADDR_POLLING_RATE, CHECKSUM_TARGET, OP_GET_DONGLE_LED, OP_GET_LONG_RANGE,
    OP_PC_DRIVER_STATUS, OP_READ_BATTERY, OP_READ_FLASH, OP_READ_ONLINE, OP_READ_VERSION,
    OP_SET_DONGLE_LED, OP_SET_LONG_RANGE, OP_WRITE_FLASH, REPORT_LEN,
};
use crate::tray::{is_own_window_visible, ms_since_last_mouse_input, TrayHandle, APP_VERSION};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
pub const FACTORY_WHITE_RGB: [u8; 3] = [0xFF, 0xFF, 0xFF];
pub const GITHUB_REPO_URL: &str = "https://github.com/robroid/FirmX";
const GITHUB_RELEASES_API_URL: &str = "https://api.github.com/repos/robroid/FirmX/releases/latest";
const AJAZZ_PORTAL_URL: &str = "https://www.a-jazz.com/en/h-col-118.html";

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum UpdateState {
    #[default]
    Idle,
    Checking,
    UpToDate {
        latest: String,
    },
    Available {
        latest: String,
        name: String,
        url: String,
        asset_name: Option<String>,
    },
    NoReleases,
    Error(String),
}

pub const DEFAULT_BATTERY_TIER_COLORS: [[u8; 3]; 3] = [
    [24, 230, 68], // 61-100% High: Green
    [255, 162, 0], // 31-60% Mid: Amber
    [255, 24, 24], // 1-30% Low: Red
];

pub fn battery_tier_index(pct: u8) -> usize {
    if pct >= 61 {
        0
    } else if pct >= 31 {
        1
    } else {
        2
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LedEffect {
    Solid,
    Battery,
    Rainbow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EffectPace {
    Gentle, // every 2000 ms (lowest flash wear)
    Medium, // every 500 ms
    Smooth, // every 120 ms (hardware limit is ~85 ms/write)
}

const IDLE_RESUME_MS: u64 = 1000;

impl EffectPace {
    /// Quiet wait duration *after* the previous ~85 ms receiver write finishes.
    pub fn interval_ms(self) -> u64 {
        match self {
            Self::Gentle => 2000,
            Self::Medium => 500,
            Self::Smooth => 140,
        }
    }

    pub fn cycle_secs(self) -> f32 {
        match self {
            Self::Gentle => 6.0,
            Self::Medium => 2.4,
            Self::Smooth => 1.2,
        }
    }

    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            Self::Gentle => "Gentle (2s)",
            Self::Medium => "Medium (0.5s)",
            Self::Smooth => "Smooth (idle)",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActiveEffect {
    pub kind: LedEffect,
    pub pace: EffectPace,
    pub hue_rgb: [u8; 3],
    pub max_brightness_pct: u8,
    pub pause_while_active: bool,
}

#[derive(Debug, Clone)]
pub struct PacketLogEntry {
    pub timestamp: String,
    #[allow(dead_code)]
    pub op: u8,
    pub op_name: &'static str,
    pub tx: [u8; REPORT_LEN],
    pub rx: Option<[u8; REPORT_LEN]>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct SystemDiagnostics {
    pub loaded: bool,
    pub usb_sleep_count: usize,
    pub usb_sleep_devices: Vec<String>,
    pub usb_selective_suspend_on: bool,
    pub official_driver_running: bool,
}

#[derive(Debug, Clone)]
pub struct DeviceSnapshot {
    pub receiver_connected: bool,
    pub connection_kind: ConnectionKind,
    pub has_4k_dongle_present: bool,
    pub identity: Option<DeviceIdentity>,
    pub dongle_identity: Option<DeviceIdentity>,
    pub mouse_online: bool,
    pub mouse_idle_secs: u32,
    pub mouse_fw: Option<String>,
    pub battery_pct: Option<u8>,
    pub fw_battery_pct: Option<u8>,
    pub battery_mv: Option<u16>,
    pub battery_settling: bool,
    pub charging: bool,
    pub learned_full_mv: Option<u16>,
    pub dongle_led_on: bool,
    pub dongle_led_rgb: [u8; 3],
    pub dongle_battery_mode: bool,
    pub dongle_follow_dpi: bool,
    pub dongle_battery_colors: [[u8; 3]; 3],
    pub dongle_battery_brightness_pct: u8,
    pub effect_running: bool,
    pub effect_paused_by_input: bool,
    pub dongle_writes_session: u32,
    pub low_battery_threshold: u8,
    pub low_battery_alert_active: bool,
    pub low_battery_test_active: bool,
    pub config: Option<MouseConfig>,
}

impl Default for DeviceSnapshot {
    fn default() -> Self {
        Self {
            receiver_connected: false,
            connection_kind: ConnectionKind::Disconnected,
            has_4k_dongle_present: false,
            identity: None,
            dongle_identity: None,
            mouse_online: false,
            mouse_idle_secs: 0,
            mouse_fw: None,
            battery_pct: None,
            fw_battery_pct: None,
            battery_mv: None,
            battery_settling: false,
            charging: false,
            learned_full_mv: None,
            dongle_led_on: false,
            dongle_led_rgb: FACTORY_WHITE_RGB,
            dongle_battery_mode: false,
            dongle_follow_dpi: false,
            dongle_battery_colors: DEFAULT_BATTERY_TIER_COLORS,
            dongle_battery_brightness_pct: 100,
            effect_running: false,
            effect_paused_by_input: false,
            dongle_writes_session: 0,
            low_battery_threshold: DEFAULT_LOW_BATTERY_THRESHOLD,
            low_battery_alert_active: false,
            low_battery_test_active: false,
            config: None,
        }
    }
}

pub const DEFAULT_LOW_BATTERY_THRESHOLD: u8 = 20;

pub enum UiCommand {
    RefreshAll,
    /// `quiet = true` avoids popping a toast banner on release-to-update edits.
    SetDongleColor { rgb: [u8; 3], quiet: bool },
    /// Temporarily displays a color on the 4K receiver without exiting Battery mode.
    PreviewDongleColor { rgb: [u8; 3] },
    /// Re-syncs the 4K receiver back to the live Battery tier color.
    ResumeDongleBatteryMode,
    /// Switches back to Battery mode preserving the user's saved tier colors & brightness.
    EnableDongleSolidMode,
    EnableDongleBatteryMode,
    ApplyDongleBatteryMode {
        colors: [[u8; 3]; 3],
        brightness_pct: u8,
        quiet: bool,
    },
    SetDongleFollowDpi {
        enabled: bool,
        brightness_pct: u8,
    },
    RestoreDongleLed {
        on: bool,
        rgb: [u8; 3],
        battery_mode: bool,
        follow_dpi: bool,
        battery_colors: [[u8; 3]; 3],
        battery_brightness_pct: u8,
    },
    SetDonglePower(bool),
    StartEffect(ActiveEffect),
    StopEffect,
    SetLongRange(bool),
    SetPollingHz(u16),
    SetLodMm(u8),
    SetActiveDpi(u8),
    SetSleepSeconds(u16),
    ApplyDpiSettings {
        count: u8,
        active: u8,
        stages: [crate::protocol::DpiStage; 6],
        quiet: bool,
    },
    SetMouseLedMode(DpiLedMode),
    ApplyDpiLed {
        mode: DpiLedMode,
        brightness: u8,
        speed: u8,
        quiet: bool,
    },
    ApplyAdvParams {
        debounce_ms: u8,
        motion_sync: bool,
        sleep_seconds: u16,
        angle_snapping: bool,
        ripple_control: bool,
        quiet: bool,
    },
    ApplyPerfParams {
        peak_enabled: bool,
        peak_seconds: u16,
        sensor_mode: SensorMode,
        quiet: bool,
    },
    SetButton {
        index: usize,
        action: ButtonAction,
    },
    SetLowBatteryThreshold(u8),
    TestLowBatteryAlert,
    DismissLowBatteryAlert,
    CheckForUpdates { from_tray: bool },
    OpenGitHubRepo,
    OpenReleasePage(String),
    OpenFirmwarePortal,
    BackupSettings,
    RunDiagnostics,
    LaunchUsbFixScript,
    Shutdown,
}

pub enum WorkerEvent {
    Snapshot(Box<DeviceSnapshot>),
    Packet(PacketLogEntry),
    Diagnostics(SystemDiagnostics),
    UpdateStatus(UpdateState),
    Toast { text: String, is_error: bool },
}

pub fn spawn_worker(
    ctx: eframe::egui::Context,
    tray: TrayHandle,
) -> (Sender<UiCommand>, Receiver<WorkerEvent>) {
    let (cmd_tx, cmd_rx) = mpsc::channel::<UiCommand>();
    let (evt_tx, evt_rx) = mpsc::channel::<WorkerEvent>();

    std::thread::Builder::new()
        .name("FirmX-hid-worker".to_string())
        .spawn(move || {
            let mut worker = WorkerState::new(ctx, evt_tx, tray);
            worker.run(cmd_rx);
        })
        .expect("failed to spawn HID worker thread");

    (cmd_tx, evt_rx)
}

struct LowBatterySavedLed {
    dongle_on: bool,
    dongle_rgb: [u8; 3],
    had_effect: Option<ActiveEffect>,
    mouse_dpi_idx: u8,
    mouse_dpi_color: [u8; 3],
    mouse_led_mode: DpiLedMode,
    mouse_led_brightness: u8,
    mouse_led_speed: u8,
    mouse_led_modified: bool,
}

struct WorkerState {
    ctx: eframe::egui::Context,
    evt_tx: Sender<WorkerEvent>,
    tray: TrayHandle,
    dev: Option<HidDevice>,
    /// Secondary handle to the 4K receiver when the mouse is simultaneously plugged in via USB-C cable.
    dongle_dev: Option<HidDevice>,
    snap: DeviceSnapshot,
    last_nonzero_rgb: [u8; 3],
    active_effect: Option<ActiveEffect>,
    effect_phase_secs: f32,
    last_phase_advance: Instant,
    last_effect_done: Option<Instant>,
    last_dongle_poll: Option<Instant>,
    last_battery_poll: Option<Instant>,
    last_dpi_poll: Option<Instant>,
    last_sync_scan: Option<Instant>,
    driver_mode_sent: bool,
    smoothed_mv: Option<f32>,
    last_charging_state: Option<bool>,
    last_unplug_at: Option<Instant>,
    radio_idle_since: Option<Instant>,
    settings: AppSettings,
    last_applied_conn: Option<ConnectionKind>,
    pending_profile_hz: Option<(ConnectionKind, u16, u8)>,
    low_bat_saved: Option<LowBatterySavedLed>,
    low_bat_dismissed_cycle: bool,
    low_bat_test_until: Option<Instant>,
    low_bat_blink_phase: bool,
    last_low_bat_blink: Instant,
    update_check_in_flight: Arc<AtomicBool>,
}

impl WorkerState {
    fn new(ctx: eframe::egui::Context, evt_tx: Sender<WorkerEvent>, tray: TrayHandle) -> Self {
        let now = Instant::now();
        let settings = load_app_settings();
        let threshold = settings.low_battery_threshold;
        let bat_mode = settings.dongle_battery_mode;
        let follow_dpi = settings.dongle_follow_dpi && !bat_mode;
        let bat_colors = settings.dongle_battery_colors;
        let bat_bright = settings.dongle_battery_brightness_pct;
        Self {
            ctx,
            evt_tx,
            tray,
            dev: None,
            dongle_dev: None,
            snap: DeviceSnapshot {
                dongle_led_rgb: FACTORY_WHITE_RGB,
                dongle_battery_mode: bat_mode,
                dongle_follow_dpi: follow_dpi,
                dongle_battery_colors: bat_colors,
                dongle_battery_brightness_pct: bat_bright,
                low_battery_threshold: threshold,
                learned_full_mv: settings.learned_full_mv,
                ..Default::default()
            },
            last_nonzero_rgb: FACTORY_WHITE_RGB,
            active_effect: None,
            effect_phase_secs: 0.0,
            last_phase_advance: now,
            last_effect_done: None,
            last_dongle_poll: None,
            last_battery_poll: None,
            last_dpi_poll: None,
            last_sync_scan: None,
            driver_mode_sent: false,
            smoothed_mv: None,
            last_charging_state: None,
            last_unplug_at: None,
            radio_idle_since: None,
            settings,
            last_applied_conn: None,
            pending_profile_hz: None,
            low_bat_saved: None,
            low_bat_dismissed_cycle: false,
            low_bat_test_until: None,
            low_bat_blink_phase: false,
            last_low_bat_blink: now,
            update_check_in_flight: Arc::new(AtomicBool::new(false)),
        }
    }

    fn emit(&self, evt: WorkerEvent) {
        let _ = self.evt_tx.send(evt);
        self.ctx.request_repaint();
    }

    fn emit_snapshot(&self) {
        self.tray.update_mouse(|v| {
            v.receiver_connected = self.snap.receiver_connected;
            v.has_receiver_led = self.snap.has_4k_dongle_present;
            v.mouse_online = self.snap.mouse_online;
            v.battery_pct = self.snap.battery_pct;
            v.battery_mv = self.snap.battery_mv;
            v.charging = self.snap.charging;
            v.battery_updating = self.snap.battery_settling && !self.snap.charging;
            v.dongle_led_on = self.snap.dongle_led_on;
            v.dongle_battery_mode = self.snap.dongle_battery_mode;
            v.dongle_follow_dpi = self.snap.dongle_follow_dpi;
            v.supports_4k_polling = self.snap.connection_kind.supports_high_polling();
            if let Some(cfg) = self.snap.config.as_ref() {
                v.mouse_led_mode = cfg.dpi_led_mode as u8;
                v.polling_hz = cfg.polling_hz;
                v.dpi_active = cfg.dpi_active;
                let cnt = cfg.dpi_count.clamp(1, 6) as usize;
                v.dpi_stages = (0..cnt)
                    .map(|i| {
                        let st = cfg.dpi_stages[i];
                        let val_txt = if st.x == st.y {
                            format!("{} DPI", st.x)
                        } else {
                            format!("{}/{} DPI", st.x, st.y)
                        };
                        (format!("Stage {} · {val_txt}", i + 1), i == cfg.dpi_active as usize)
                    })
                    .collect();
            } else {
                v.mouse_led_mode = 0;
                v.polling_hz = 0;
                v.dpi_active = 0;
                v.dpi_stages.clear();
            }
            v.low_battery_alert = self.snap.low_battery_alert_active;
        });
        self.emit(WorkerEvent::Snapshot(Box::new(self.snap.clone())));
    }

    fn toast(&self, text: impl Into<String>, is_error: bool) {
        self.emit(WorkerEvent::Toast {
            text: text.into(),
            is_error,
        });
    }

    fn run(&mut self, cmd_rx: Receiver<UiCommand>) {
        self.refresh_all(true);
        self.emit(WorkerEvent::Diagnostics(collect_diagnostics()));

        loop {
            let wait = if self.snap.low_battery_alert_active {
                Duration::from_millis(120)
            } else {
                match self.active_effect {
                    Some(eff)
                        if self.snap.receiver_connected
                            && self.snap.has_4k_dongle_present
                            && self.snap.mouse_online =>
                    {
                        let idle_ms = ms_since_last_mouse_input();
                        if eff.pause_while_active && idle_ms < IDLE_RESUME_MS {
                            Duration::from_millis((IDLE_RESUME_MS - idle_ms).min(100).max(20))
                        } else {
                            let period = Duration::from_millis(eff.pace.interval_ms());
                            self.last_effect_done
                                .map(|t| period.saturating_sub(t.elapsed()))
                                .unwrap_or(Duration::ZERO)
                                .min(Duration::from_millis(120))
                        }
                    }
                    _ => {
                        if is_own_window_visible()
                            && self.snap.receiver_connected
                            && self.snap.mouse_online
                            && ms_since_last_mouse_input() < 30_000
                        {
                            Duration::from_millis(85)
                        } else {
                            Duration::from_millis(250)
                        }
                    }
                }
            };

            let mut pending_color: Option<([u8; 3], bool)> = None;
            let first = match cmd_rx.recv_timeout(wait) {
                Ok(UiCommand::Shutdown) | Err(RecvTimeoutError::Disconnected) => {
                    if self.snap.low_battery_alert_active {
                        self.stop_low_battery_alert(true, false);
                    }
                    break;
                }
                Ok(cmd) => Some(cmd),
                Err(RecvTimeoutError::Timeout) => None,
            };

            for cmd in first.into_iter().chain(std::iter::from_fn(|| cmd_rx.try_recv().ok())) {
                match cmd {
                    UiCommand::Shutdown => {
                        if self.snap.low_battery_alert_active {
                            self.stop_low_battery_alert(true, false);
                        }
                        if self.driver_mode_sent {
                            if let Some(d) = self.dev.as_ref() {
                                let _ = d.xfer(&build_frame(OP_PC_DRIVER_STATUS, 0, &[0x00], None), 0);
                            }
                            self.driver_mode_sent = false;
                        }
                        return;
                    }
                    UiCommand::SetDongleColor { rgb, quiet } => {
                        let prev_loud = pending_color.is_some_and(|(_, q)| !q);
                        pending_color = Some((rgb, quiet && !prev_loud));
                    }
                    other => {
                        if let Some((rgb, quiet)) = pending_color.take() {
                            self.set_battery_mode_flag(false);
                            self.apply_dongle_color(rgb, quiet, true);
                        }
                        self.handle_command(other);
                    }
                }
            }
            if let Some((rgb, quiet)) = pending_color {
                self.set_battery_mode_flag(false);
                self.apply_dongle_color(rgb, quiet, true);
            }

            self.tick_driver_mode();
            self.tick_background_poll();
            self.tick_dpi_poll();
            self.tick_low_battery_alert();
            self.tick_effect();
        }
        if self.driver_mode_sent {
            if let Some(d) = self.dev.as_ref() {
                let _ = d.xfer(&build_frame(OP_PC_DRIVER_STATUS, 0, &[0x00], None), 0);
            }
            self.driver_mode_sent = false;
        }
    }

    /// Scans all present Compx VID_3554 endpoints so plugging in the USB-C charging cable
    /// immediately hot-switches primary control to the wired mouse (PID_F566) while keeping
    /// a secondary handle to the 4K receiver (PID_F567) for its LED. Returns `true` if the
    /// active primary device or 4K dongle attachment state changed.
    fn sync_devices(&mut self) -> bool {
        let all = find_all_devices();
        let primary_info = all.first().cloned();
        let dongle4k_info = all
            .iter()
            .find(|d| d.connection_kind() == ConnectionKind::Dongle4K)
            .cloned();

        let mut changed = false;

        match primary_info {
            Some(p_info) => {
                let need_open = self
                    .dev
                    .as_ref()
                    .map(|d| d.info.path != p_info.path)
                    .unwrap_or(true);
                if need_open {
                    self.dev = None;
                    self.driver_mode_sent = false;
                    match HidDevice::open_identity(p_info, 450) {
                        Ok(d) => {
                            // Never force OP_PC_DRIVER_STATUS(1) on connect when hidden or idle:
                            // tick_driver_mode() enables it strictly while actively using the open UI.
                            self.snap.receiver_connected = true;
                            self.snap.connection_kind = d.info.connection_kind();
                            self.snap.identity = Some(d.info.clone());
                            if self.snap.connection_kind != ConnectionKind::Wired {
                                self.snap.charging = false;
                            }
                            self.dev = Some(d);
                            changed = true;
                        }
                        Err(_) => {
                            if self.snap.receiver_connected {
                                changed = true;
                            }
                            self.snap.receiver_connected = false;
                            self.snap.connection_kind = ConnectionKind::Disconnected;
                            self.snap.identity = None;
                            self.snap.mouse_online = false;
                            self.snap.mouse_idle_secs = 0;
                            self.radio_idle_since = None;
                            self.snap.charging = false;
                        }
                    }
                }
            }
            None => {
                if self.dev.is_some() || self.snap.receiver_connected {
                    changed = true;
                }
                self.dev = None;
                self.snap.receiver_connected = false;
                self.snap.connection_kind = ConnectionKind::Disconnected;
                self.snap.identity = None;
                self.snap.mouse_online = false;
                self.snap.mouse_idle_secs = 0;
                self.radio_idle_since = None;
                self.snap.charging = false;
            }
        }

        // Maintain secondary 4K dongle handle when primary is wired USB-C
        let had_4k = self.snap.has_4k_dongle_present;
        if self.snap.connection_kind == ConnectionKind::Wired {
            match dongle4k_info {
                Some(d4k) => {
                    let need_dongle = self
                        .dongle_dev
                        .as_ref()
                        .map(|d| d.info.path != d4k.path)
                        .unwrap_or(true);
                    if need_dongle {
                        self.dongle_dev = HidDevice::open_identity(d4k.clone(), 450).ok();
                    }
                    self.snap.has_4k_dongle_present = self.dongle_dev.is_some();
                    self.snap.dongle_identity = self.dongle_dev.as_ref().map(|d| d.info.clone());
                }
                None => {
                    self.dongle_dev = None;
                    self.snap.has_4k_dongle_present = false;
                    self.snap.dongle_identity = None;
                }
            }
        } else {
            self.dongle_dev = None;
            self.snap.has_4k_dongle_present =
                self.dev.is_some() && self.snap.connection_kind.has_receiver_led();
            self.snap.dongle_identity = if self.snap.has_4k_dongle_present {
                self.snap.identity.clone()
            } else {
                None
            };
        }

        if had_4k != self.snap.has_4k_dongle_present {
            changed = true;
        }
        changed
    }

    fn ensure_open(&mut self) -> bool {
        if self.dev.is_some() {
            return true;
        }
        self.sync_devices();
        self.dev.is_some()
    }

    fn xfer_dongle(
        &mut self,
        frame: [u8; REPORT_LEN],
        retries: usize,
        log: bool,
    ) -> Result<[u8; REPORT_LEN], String> {
        if self.dongle_dev.is_some() {
            match self.dongle_dev.as_ref().unwrap().xfer(&frame, retries) {
                Ok((rx, _ms)) => {
                    if log {
                        let note = if verify_checksum(&rx) {
                            None
                        } else {
                            Some("bad checksum".to_string())
                        };
                        self.emit(WorkerEvent::Packet(PacketLogEntry {
                            timestamp: now_hms(),
                            op: frame[1],
                            op_name: opcode_name(frame[1]),
                            tx: frame,
                            rx: Some(rx),
                            note,
                        }));
                    }
                    Ok(rx)
                }
                Err((err, fatal)) => {
                    if fatal {
                        self.dongle_dev = None;
                        self.snap.has_4k_dongle_present = false;
                        self.snap.dongle_identity = None;
                        self.active_effect = None;
                        self.snap.effect_running = false;
                        self.emit_snapshot();
                    }
                    Err(format!("4K receiver didn't respond ({err})."))
                }
            }
        } else if self.snap.connection_kind.has_receiver_led() {
            self.xfer(frame, retries, log)
        } else {
            Err("4K receiver is not plugged in.".to_string())
        }
    }

    fn xfer(&mut self, frame: [u8; REPORT_LEN], retries: usize, log: bool) -> Result<[u8; REPORT_LEN], String> {
        if !self.ensure_open() {
            return Err("Receiver is not plugged in.".to_string());
        }
        match self.dev.as_ref().unwrap().xfer(&frame, retries) {
            Ok((rx, _ms)) => {
                if log {
                    let note = if verify_checksum(&rx) {
                        None
                    } else {
                        Some("bad checksum".to_string())
                    };
                    self.emit(WorkerEvent::Packet(PacketLogEntry {
                        timestamp: now_hms(),
                        op: frame[1],
                        op_name: opcode_name(frame[1]),
                        tx: frame,
                        rx: Some(rx),
                        note,
                    }));
                }
                Ok(rx)
            }
            Err((err, fatal)) => {
                if log {
                    self.emit(WorkerEvent::Packet(PacketLogEntry {
                        timestamp: now_hms(),
                        op: frame[1],
                        op_name: opcode_name(frame[1]),
                        tx: frame,
                        rx: None,
                        note: Some(err.clone()),
                    }));
                }
                if fatal {
                    self.dev = None;
                    self.snap.receiver_connected = false;
                    self.snap.connection_kind = ConnectionKind::Disconnected;
                    self.snap.identity = None;
                    self.snap.mouse_online = false;
                    self.snap.mouse_idle_secs = 0;
                    self.radio_idle_since = None;
                    if self.snap.charging {
                        self.last_unplug_at = Some(Instant::now());
                        self.snap.battery_settling = true;
                    }
                    self.snap.charging = false;
                    self.smoothed_mv = None;
                    self.last_charging_state = None;
                    self.active_effect = None;
                    self.snap.effect_running = false;
                    self.low_bat_saved = None;
                    self.low_bat_test_until = None;
                    self.snap.low_battery_alert_active = false;
                    self.snap.low_battery_test_active = false;
                    // Immediately check if a 4K/1K receiver is still plugged in (e.g., USB-C cable unplugged)
                    self.sync_devices();
                    self.emit_snapshot();
                }
                Err("Mouse didn't respond. Move it to wake it up and try again.".to_string())
            }
        }
    }

    fn read_flash(&mut self, addr: u16, len: u8) -> Result<Vec<u8>, String> {
        let rx = self.xfer(build_frame(OP_READ_FLASH, addr, &[], Some(len)), 1, true)?;
        Ok(rx[6..6 + len as usize].to_vec())
    }

    fn write_flash(&mut self, addr: u16, data: &[u8]) -> Result<(), String> {
        self.xfer(build_frame(OP_WRITE_FLASH, addr, data, None), 1, true)?;
        std::thread::sleep(Duration::from_millis(8));
        Ok(())
    }

    fn refresh_all(&mut self, quiet: bool) {
        self.last_dongle_poll = Some(Instant::now());
        self.last_dpi_poll = Some(Instant::now());
        self.sync_devices();
        if self.dev.is_none() {
            self.emit_snapshot();
            if !quiet {
                self.toast("Mouse or receiver not found. Plug in your USB cable or receiver.", true);
            }
            return;
        }

        match self.xfer(build_frame(OP_READ_ONLINE, 0, &[], None), 1, true) {
            Ok(r) => {
                let online = r[6] != 0 || self.snap.connection_kind == ConnectionKind::Wired;
                self.snap.mouse_online = online;
                self.update_radio_idle(online);
            }
            Err(e) => {
                self.emit_snapshot();
                if !quiet {
                    self.toast(e, true);
                }
                return;
            }
        }

        if self.snap.has_4k_dongle_present {
            if let Ok(r) = self.xfer_dongle(build_frame(OP_GET_DONGLE_LED, 0, &[], None), 1, true) {
                let mode = r[6];
                let rgb = [r[7], r[8], r[9]];
                let has_light = rgb[0] > 0 || rgb[1] > 0 || rgb[2] > 0;
                if has_light {
                    self.last_nonzero_rgb = rgb;
                    self.snap.dongle_led_rgb = rgb;
                }
                self.snap.dongle_led_on = matches!(mode, 1 | 2) && has_light;
            }
        } else {
            self.active_effect = None;
            self.snap.effect_running = false;
            self.snap.dongle_led_on = false;
        }

        if !self.snap.mouse_online {
            self.emit_snapshot();
            if !quiet {
                self.toast("Mouse is asleep. Move it a little to load its settings.", false);
            }
            return;
        }

        self.read_mouse_telemetry(true);
        match self.read_full_mouse_config() {
            Ok(mut cfg) => {
                let conn = self.snap.connection_kind;
                let prev_conn = self.last_applied_conn;
                if let Some((target_hz, toast_msg)) = resolve_profile_polling_hz(
                    &mut self.settings,
                    conn,
                    prev_conn,
                    cfg.polling_hz,
                ) {
                    if target_hz == cfg.polling_hz {
                        self.pending_profile_hz = None;
                        self.last_applied_conn = Some(conn);
                    } else if self
                        .write_flash(ADDR_POLLING_RATE, &val_pair(polling_to_code(target_hz)))
                        .is_ok()
                    {
                        cfg.polling_hz = target_hz;
                        self.pending_profile_hz = None;
                        self.last_applied_conn = Some(conn);
                        if let Some(msg) = toast_msg {
                            self.toast(msg, false);
                        }
                    } else {
                        // Mouse radio may still be waking after unplugging Wired: retry cleanly
                        self.pending_profile_hz = Some((conn, target_hz, 4));
                    }
                    save_app_settings(&self.settings);
                } else {
                    self.pending_profile_hz = None;
                    self.last_applied_conn = Some(conn);
                    save_app_settings(&self.settings);
                }
                self.snap.config = Some(cfg);
                if !quiet {
                    self.toast("Settings refreshed.", false);
                }
            }
            Err(e) => {
                if !quiet {
                    self.toast(e, true);
                }
            }
        }
        self.check_low_battery_alert();
        self.sync_battery_dongle_led(true);
        self.sync_dpi_dongle_led(true, false);
        self.emit_snapshot();
    }

    fn read_mouse_telemetry(&mut self, log: bool) {
        self.last_battery_poll = Some(Instant::now());
        if let Ok(r) = self.xfer(build_frame(OP_READ_BATTERY, 0, &[], None), 1, log) {
            let fw_pct = r[6].min(100);
            let charging = r[7] != 0;
            let raw_mv = u16::from_be_bytes([r[8], r[9]]);
            self.snap.fw_battery_pct = Some(fw_pct);
            self.snap.charging = charging;
            self.snap.battery_mv = Some(raw_mv);

            if raw_mv > 0 {
                let was_charging = self.last_charging_state == Some(true);
                if charging {
                    self.last_unplug_at = None;
                } else if was_charging {
                    // Preserve unplug moment so we compensate for surface-charge decay over ~60s
                    self.last_unplug_at = Some(Instant::now());
                    // Auto-learn the exact termination voltage when the mouse IC finishes charging on USB-C
                    // (the exact moment the physical mouse LED flips from solid red back to DPI color!).
                    if self.snap.connection_kind == ConnectionKind::Wired
                        && (4080..=4230).contains(&raw_mv)
                    {
                        let learned = match self.settings.learned_full_mv {
                            Some(prev_mv) => ((prev_mv as u32 + raw_mv as u32) / 2) as u16,
                            None => raw_mv,
                        };
                        self.settings.learned_full_mv = Some(learned);
                        self.snap.learned_full_mv = Some(learned);
                        save_app_settings(&self.settings);
                        self.toast(
                            format!(
                                "Full charge detected (LED flipped to DPI color). Calibrated at {:.3} V.",
                                learned as f32 / 1000.0
                            ),
                            false,
                        );
                    }
                }
                // Reset voltage smoothing immediately when plugging/unplugging USB-C
                let prev = if self.last_charging_state == Some(charging) {
                    self.smoothed_mv
                } else {
                    None
                };
                self.last_charging_state = Some(charging);
                let secs_since_unplug = if charging {
                    None
                } else {
                    self.last_unplug_at.and_then(|t| {
                        let s = t.elapsed().as_secs_f32();
                        if s < 35.0 {
                            Some(s)
                        } else {
                            None
                        }
                    })
                };
                if !charging && secs_since_unplug.is_none() {
                    self.last_unplug_at = None;
                }
                self.snap.battery_settling = secs_since_unplug.is_some();

                let alpha = if secs_since_unplug.is_some() { 0.50 } else { 0.35 };
                let filtered_mv = match prev {
                    Some(p) => p * (1.0 - alpha) + (raw_mv as f32) * alpha,
                    None => raw_mv as f32,
                };
                self.smoothed_mv = Some(filtered_mv);
                self.snap.battery_pct = Some(estimate_battery_pct_with_calibration(
                    fw_pct,
                    filtered_mv.round() as u16,
                    charging,
                    secs_since_unplug,
                    self.settings.learned_full_mv,
                ));
            } else {
                self.snap.battery_settling = false;
                self.snap.battery_pct = Some(fw_pct);
            }
        }
        if self.snap.mouse_fw.is_none() {
            if let Ok(r) = self.xfer(build_frame(OP_READ_VERSION, 0, &[], None), 1, true) {
                self.snap.mouse_fw = Some(format!("v{}.{:02X}", r[6], r[7]));
            }
        }
    }

    fn read_full_mouse_config(&mut self) -> Result<MouseConfig, String> {
        let mut cfg = self.snap.config.clone().unwrap_or_default();

        let lr = self.xfer(build_frame(OP_GET_LONG_RANGE, 0, &[], None), 1, true)?;
        cfg.long_range = lr[6] != 0;

        let sys = self.read_flash(ADDR_POLLING_RATE, 6)?;
        cfg.polling_hz = code_to_polling(sys[0]);
        cfg.dpi_count = sys[2].clamp(1, 6);
        cfg.dpi_active = sys[4].min(cfg.dpi_count.saturating_sub(1));

        let lod = self.read_flash(ADDR_LOD, 2)?;
        cfg.lod_mm = if lod[0] == 2 { 2 } else { 1 };

        for pair in 0..3 {
            let raw = self.read_flash(ADDR_DPI_TABLE + (pair as u16) * 8, 8)?;
            let (x0, y0) = decode_paw3395_dpi(&raw[0..4]);
            let (x1, y1) = decode_paw3395_dpi(&raw[4..8]);
            cfg.dpi_stages[pair * 2].x = x0;
            cfg.dpi_stages[pair * 2].y = y0;
            cfg.dpi_stages[pair * 2 + 1].x = x1;
            cfg.dpi_stages[pair * 2 + 1].y = y1;
        }

        for pair in 0..3 {
            let raw = self.read_flash(ADDR_DPI_COLORS + (pair as u16) * 8, 8)?;
            cfg.dpi_stages[pair * 2].color = [raw[0], raw[1], raw[2]];
            cfg.dpi_stages[pair * 2 + 1].color = [raw[4], raw[5], raw[6]];
        }

        let led = self.read_flash(ADDR_DPI_LED, 8)?;
        cfg.dpi_led_mode = DpiLedMode::from_u8(led[0], led[6] != 0);
        cfg.dpi_led_brightness = led[2];
        cfg.dpi_led_speed = led[4].clamp(1, 5);

        // If Blink dimming is active, keep the true unscaled colors visible in the UI
        if cfg.dpi_led_mode == DpiLedMode::Flicker {
            if let Some(base) = self.settings.dpi_unscaled_colors {
                for i in 0..6 {
                    cfg.dpi_stages[i].color = base[i];
                }
            }
        } else if self.settings.dpi_unscaled_colors.is_some() {
            self.settings.dpi_unscaled_colors = None;
            save_app_settings(&self.settings);
        }

        for pair in 0..3 {
            let raw = self.read_flash(ADDR_BUTTONS + (pair as u16) * 8, 8)?;
            cfg.buttons[pair * 2] = ButtonAction::decode(&raw[0..4]);
            cfg.buttons[pair * 2 + 1] = ButtonAction::decode(&raw[4..8]);
        }

        let adv = self.read_flash(ADDR_ADV_PARAMS, 10)?;
        cfg.debounce_ms = adv[0].min(20);
        cfg.motion_sync = adv[2] != 0;
        cfg.sleep_seconds = (adv[4].max(1) as u16) * 10;
        cfg.angle_snapping = adv[6] != 0;
        cfg.ripple_control = adv[8] != 0;

        let perf = self.read_flash(ADDR_PERF_PARAMS, 6)?;
        cfg.peak_perf_enabled = perf[0] != 0;
        cfg.peak_perf_seconds = (perf[2].max(3) as u16) * 10;
        cfg.sensor_mode = SensorMode::from_u8(perf[4]);

        Ok(cfg)
    }

    fn update_radio_idle(&mut self, online: bool) {
        if online || !self.snap.receiver_connected {
            self.radio_idle_since = None;
            self.snap.mouse_idle_secs = 0;
        } else {
            let since = self.radio_idle_since.get_or_insert_with(Instant::now);
            self.snap.mouse_idle_secs = since.elapsed().as_secs().min(u32::MAX as u64) as u32;
        }
    }

    fn tick_driver_mode(&mut self) {
        let Some(d) = self.dev.as_ref() else {
            self.driver_mode_sent = false;
            return;
        };
        // Match the 4K receiver standby strictly to the mouse's configured Deep Sleep timer
        // so both the mouse LED and receiver LED stay awake together and sleep together.
        let sleep_ms = self
            .snap
            .config
            .as_ref()
            .map(|c| (c.sleep_seconds as u64).max(10) * 1000)
            .unwrap_or(60_000);
        let want = self.snap.receiver_connected
            && self.snap.connection_kind != ConnectionKind::Wired
            && ms_since_last_mouse_input() < sleep_ms;
        if want != self.driver_mode_sent {
            let flag = if want { 0x01 } else { 0x00 };
            if d.xfer(&build_frame(OP_PC_DRIVER_STATUS, 0, &[flag], None), 0).is_ok() {
                self.driver_mode_sent = want;
            }
        }
    }

    fn set_battery_mode_flag(&mut self, enabled: bool) {
        if self.snap.dongle_battery_mode != enabled || self.settings.dongle_battery_mode != enabled {
            self.snap.dongle_battery_mode = enabled;
            self.settings.dongle_battery_mode = enabled;
            save_app_settings(&self.settings);
        }
    }

    fn set_follow_dpi_flag(&mut self, enabled: bool) {
        if self.snap.dongle_follow_dpi != enabled || self.settings.dongle_follow_dpi != enabled {
            self.snap.dongle_follow_dpi = enabled;
            self.settings.dongle_follow_dpi = enabled;
            save_app_settings(&self.settings);
        }
    }

    fn sync_dpi_dongle_led(&mut self, quiet: bool, ignore_off: bool) {
        if !self.snap.dongle_follow_dpi
            || (!ignore_off && !self.snap.dongle_led_on)
            || self.snap.dongle_battery_mode
            || !self.snap.has_4k_dongle_present
            || self.snap.charging
            || self.snap.low_battery_alert_active
            || self.active_effect.is_some()
        {
            return;
        }
        let Some(cfg) = self.snap.config.as_ref() else {
            return;
        };
        let stage_rgb = cfg.dpi_stages[cfg.dpi_active.min(5) as usize].color;
        let base_rgb = if stage_rgb == [0, 0, 0] {
            FACTORY_WHITE_RGB
        } else {
            stage_rgb
        };
        let rgb = apply_perceptual_brightness(base_rgb, self.settings.dongle_follow_dpi_bright_pct);
        self.apply_dongle_color(rgb, quiet, false);
    }

    fn sync_battery_dongle_led(&mut self, quiet: bool) {
        if !self.snap.dongle_battery_mode
            || !self.snap.has_4k_dongle_present
            || self.snap.low_battery_alert_active
            || self.active_effect.is_some()
        {
            return;
        }
        let Some(pct) = self.snap.battery_pct else {
            return;
        };
        let tier = battery_tier_index(pct);
        let rgb = apply_perceptual_brightness(
            self.snap.dongle_battery_colors[tier],
            self.snap.dongle_battery_brightness_pct,
        );
        self.apply_dongle_color(rgb, quiet, false);
    }

    fn tick_dpi_poll(&mut self) {
        // Zero RF flash reads when hidden/minimized in tray or idle >= 60s (battery protection)
        if !is_own_window_visible()
            || ms_since_last_mouse_input() >= 60_000
            || !self.snap.receiver_connected
            || !self.snap.mouse_online
            || self.snap.low_battery_alert_active
            || self.dev.is_none()
            || self.snap.config.is_none()
        {
            return;
        }
        if self.last_dpi_poll.is_some_and(|t| t.elapsed() < Duration::from_millis(180)) {
            return;
        }
        self.last_dpi_poll = Some(Instant::now());

        // Single 6-byte flash read covers polling rate (0x0000), DPI count (0x0002), and active DPI (0x0004)
        // with fast ~180 ms response when FirmX is visible & active (paused when minimized or idle >= 60s).
        let Ok(rx) = self.xfer(
            build_frame(OP_READ_FLASH, ADDR_POLLING_RATE, &[], Some(6)),
            0,
            false,
        ) else {
            return;
        };
        if !verify_checksum(&rx) {
            return;
        }
        let Some((polled_hz, polled_count, polled_active)) = parse_sys_regs_poll(&rx[6..12]) else {
            return;
        };

        let mut changed = false;
        let mut dpi_changed = false;
        let mut hz_changed_to: Option<u16> = None;
        if let Some(cfg) = self.snap.config.as_mut() {
            if let Some(hz) = polled_hz {
                if cfg.polling_hz != hz {
                    cfg.polling_hz = hz;
                    hz_changed_to = Some(hz);
                    changed = true;
                }
            }
            if let Some(cnt) = polled_count {
                if cfg.dpi_count != cnt {
                    cfg.dpi_count = cnt;
                    changed = true;
                }
            }
            if let Some(idx) = polled_active {
                if idx < cfg.dpi_count && cfg.dpi_active != idx {
                    cfg.dpi_active = idx;
                    dpi_changed = true;
                    changed = true;
                }
            }
        }
        if dpi_changed {
            self.sync_dpi_dongle_led(true, false);
        }
        if let Some(hz) = hz_changed_to {
            // Never let a stale Wired/boot polling rate overwrite the saved 4K wireless profile
            // while a profile restore retry or initial sync is still pending.
            if self.pending_profile_hz.is_none()
                && self.last_applied_conn == Some(self.snap.connection_kind)
            {
                match self.snap.connection_kind {
                    ConnectionKind::Dongle4K => self.settings.polling_hz_4k = Some(hz),
                    ConnectionKind::Dongle1K => self.settings.polling_hz_1k = hz.min(1000),
                    ConnectionKind::Wired => self.settings.polling_hz_wired = hz.min(1000),
                    ConnectionKind::Disconnected => {}
                }
                save_app_settings(&self.settings);
            }
        }
        if changed {
            self.emit_snapshot();
        }
    }

    fn tick_background_poll(&mut self) {
        let was_connected = self.snap.receiver_connected;
        let was_online = self.snap.mouse_online;

        // Local PnP scan (zero wireless RF packets) stays responsive every 1.5s for USB-C hot-plug
        if self.last_sync_scan.is_none_or(|t| t.elapsed() >= Duration::from_millis(1500)) {
            self.last_sync_scan = Some(Instant::now());
            if self.sync_devices() {
                self.refresh_all(true);
                return;
            }
        }

        if self.dev.is_none() {
            if was_connected {
                self.emit_snapshot();
            }
            return;
        }

        self.tick_driver_mode();

        let visible = is_own_window_visible();
        let idle_ms = ms_since_last_mouse_input();
        // Adaptive RF poll rate: fast only while open & active (or USB-C powered), ultra-quiet in tray / AFK
        let online_interval = if self.snap.charging || (visible && idle_ms < 30_000) {
            Duration::from_millis(2000)
        } else {
            Duration::from_millis(8000)
        };
        if self.last_dongle_poll.is_some_and(|t| t.elapsed() < online_interval) {
            return;
        }
        self.last_dongle_poll = Some(Instant::now());

        match self.xfer(build_frame(OP_READ_ONLINE, 0, &[], None), 0, false) {
            Ok(r) => {
                let now_online = r[6] != 0 || self.snap.connection_kind == ConnectionKind::Wired;
                self.snap.mouse_online = now_online;
                let prev_idle = self.snap.mouse_idle_secs;
                self.update_radio_idle(now_online);

                if !was_connected || self.snap.config.is_none() {
                    self.refresh_all(true);
                    return;
                }
                if now_online && !was_online {
                    let sleep_thr = self
                        .snap
                        .config
                        .as_ref()
                        .map(|c| c.sleep_seconds as u32)
                        .unwrap_or(60);
                    if prev_idle >= sleep_thr {
                        self.refresh_all(true);
                    } else {
                        self.read_mouse_telemetry(false);
                        self.check_low_battery_alert();
                        self.sync_battery_dongle_led(true);
                        self.emit_snapshot();
                    }
                    return;
                }
                if now_online {
                    if let Some((target_conn, target_hz, retries)) = self.pending_profile_hz {
                        if self.snap.connection_kind != target_conn {
                            self.pending_profile_hz = None;
                        } else if self
                            .write_flash(ADDR_POLLING_RATE, &val_pair(polling_to_code(target_hz)))
                            .is_ok()
                        {
                            if let Some(cfg) = self.snap.config.as_mut() {
                                cfg.polling_hz = target_hz;
                            }
                            self.last_applied_conn = Some(target_conn);
                            self.pending_profile_hz = None;
                            let lbl = match target_conn {
                                ConnectionKind::Dongle4K => "4K Wireless",
                                ConnectionKind::Dongle1K => "1K Wireless",
                                ConnectionKind::Wired => "Wired",
                                ConnectionKind::Disconnected => "Device",
                            };
                            self.toast(format!("{lbl} profile: {target_hz} Hz"), false);
                            self.emit_snapshot();
                        } else if retries > 1 {
                            self.pending_profile_hz = Some((target_conn, target_hz, retries - 1));
                        } else {
                            self.pending_profile_hz = None;
                        }
                    }
                }
                let settling = self
                    .last_unplug_at
                    .is_some_and(|t| t.elapsed() < Duration::from_secs(45));
                let bat_interval = if self.snap.charging {
                    Duration::from_secs(6)
                } else if settling {
                    Duration::from_secs(10)
                } else if visible {
                    Duration::from_secs(30)
                } else {
                    Duration::from_secs(90)
                };
                if now_online != was_online {
                    self.emit_snapshot();
                } else if !now_online && self.snap.mouse_idle_secs != prev_idle {
                    let sleep_thr = self
                        .snap
                        .config
                        .as_ref()
                        .map(|c| c.sleep_seconds as u32)
                        .unwrap_or(60);
                    if prev_idle < sleep_thr && self.snap.mouse_idle_secs >= sleep_thr {
                        self.emit_snapshot();
                    }
                } else if now_online && self.last_battery_poll.is_none_or(|t| t.elapsed() >= bat_interval) {
                    self.read_mouse_telemetry(false);
                    self.check_low_battery_alert();
                    self.sync_battery_dongle_led(true);
                    self.emit_snapshot();
                }
            }
            Err(_) => {
                // If cable/dongle just vanished, refresh onto whatever device remains
                if self.dev.is_some() {
                    self.refresh_all(true);
                }
            }
        }
    }

    fn apply_dongle_color(&mut self, rgb: [u8; 3], quiet: bool, stop_effect: bool) {
        if !self.snap.has_4k_dongle_present {
            self.active_effect = None;
            self.snap.effect_running = false;
            self.snap.dongle_led_on = false;
            if !quiet {
                self.toast("Receiver light is only available on the 4K receiver.", false);
            }
            self.emit_snapshot();
            return;
        }
        if stop_effect && self.active_effect.is_some() {
            self.active_effect = None;
            self.snap.effect_running = false;
        }
        let has_light = rgb[0] > 0 || rgb[1] > 0 || rgb[2] > 0;
        if has_light && self.snap.dongle_led_on && self.snap.dongle_led_rgb == rgb {
            if stop_effect {
                self.emit_snapshot();
            }
            return;
        }
        if !has_light && !self.snap.dongle_led_on {
            if stop_effect {
                self.emit_snapshot();
            }
            return;
        }
        let payload = if has_light {
            [0x01, rgb[0], rgb[1], rgb[2], 0, 0, 0, 0, 0, 0]
        } else {
            [0x03, 0, 0, 0, 0, 0, 0, 0, 0, 0]
        };
        match self.xfer_dongle(build_frame(OP_SET_DONGLE_LED, 0, &payload, None), 0, !quiet) {
            Ok(_) => {
                self.snap.dongle_writes_session = self.snap.dongle_writes_session.saturating_add(1);
                if has_light {
                    self.last_nonzero_rgb = rgb;
                    self.snap.dongle_led_rgb = rgb;
                    self.snap.dongle_led_on = true;
                    if !quiet {
                        self.toast("Receiver light updated.", false);
                    }
                } else {
                    self.snap.dongle_led_on = false;
                    if !quiet {
                        self.toast("Receiver light turned off.", false);
                    }
                }
                self.emit_snapshot();
            }
            Err(e) => {
                if !stop_effect {
                    self.active_effect = None;
                    self.snap.effect_running = false;
                    self.emit_snapshot();
                }
                self.toast(e, true);
            }
        }
    }

    fn set_paused_flag(&mut self, paused: bool) {
        if self.snap.effect_paused_by_input != paused {
            self.snap.effect_paused_by_input = paused;
            self.emit_snapshot();
        }
    }

    fn check_low_battery_alert(&mut self) {
        if self.low_bat_test_until.is_some() {
            return;
        }
        let threshold = self.snap.low_battery_threshold;
        let recovered = threshold == 0
            || self.snap.charging
            || self
                .snap
                .battery_pct
                .is_some_and(|p| p > threshold.saturating_add(5));

        if recovered {
            self.low_bat_dismissed_cycle = false;
            if self.snap.low_battery_alert_active {
                self.stop_low_battery_alert(true, false);
            }
            return;
        }

        if self.snap.receiver_connected
            && self.snap.mouse_online
            && !self.snap.charging
            && !self.snap.low_battery_alert_active
            && !self.low_bat_dismissed_cycle
            && self.snap.battery_pct.is_some_and(|p| p <= threshold)
        {
            self.start_low_battery_alert(false);
        }
    }

    fn start_low_battery_alert(&mut self, is_test: bool) {
        if self.snap.low_battery_alert_active {
            return;
        }
        let had_effect = self.active_effect.take();
        if had_effect.is_some() {
            self.snap.effect_running = false;
            self.snap.effect_paused_by_input = false;
        }

        let (dpi_idx, dpi_color, led_mode, led_bright, led_speed) =
            if let Some(cfg) = &self.snap.config {
                let idx = cfg.dpi_active.min(5);
                (
                    idx,
                    cfg.dpi_stages[idx as usize].color,
                    cfg.dpi_led_mode,
                    cfg.dpi_led_brightness,
                    cfg.dpi_led_speed,
                )
            } else {
                (0, [255, 255, 255], DpiLedMode::Fixed, 255, 3)
            };

        let mut saved = LowBatterySavedLed {
            dongle_on: self.snap.dongle_led_on,
            dongle_rgb: self.snap.dongle_led_rgb,
            had_effect,
            mouse_dpi_idx: dpi_idx,
            mouse_dpi_color: dpi_color,
            mouse_led_mode: led_mode,
            mouse_led_brightness: led_bright,
            mouse_led_speed: led_speed,
            mouse_led_modified: false,
        };

        // 1. Native Windows desktop notification + synthesized glass chime
        crate::tray::play_low_battery_chime();
        if is_test {
            self.tray.notify_with_icon(
                "Ajazz AJ139 Pro: Low Battery Alert Test",
                "Blinking red on your mouse and 4K receiver for 4 seconds. Your lights will restore automatically.",
                true,
                crate::tray::NotifIcon::LowBattery,
            );
        } else {
            let pct = self.snap.battery_pct.unwrap_or(self.snap.low_battery_threshold);
            let volts = self
                .snap
                .battery_mv
                .filter(|&v| v > 0)
                .map(|v| format!(" ({:.3} V)", v as f32 / 1000.0))
                .unwrap_or_default();
            self.tray.notify_with_icon(
                &format!("Mouse Battery Low ({pct}%)"),
                &format!(
                    "Ajazz AJ139 Pro is at {pct}%{volts}. Plug in to charge and keep battery health strong."
                ),
                true,
                crate::tray::NotifIcon::LowBattery,
            );
        }

        // 2. Blink mouse body LED red (hardware blink, zero USB lag)
        if self.snap.receiver_connected && self.snap.mouse_online && self.snap.config.is_some() {
            let col_addr = ADDR_DPI_COLORS + (dpi_idx as u16) * 4;
            let red = sum55_word(255, 0, 0);
            let flicker = encode_dpi_led(DpiLedMode::Flicker, 255, 5);
            if self.write_flash(col_addr, &red).is_ok()
                && self.write_flash(ADDR_DPI_LED, &flicker).is_ok()
            {
                saved.mouse_led_modified = true;
            }
        }

        // 3. Initial bright red flash on 4K receiver (if 4K receiver present)
        if self.snap.has_4k_dongle_present {
            let red_frame = [0x01, 255, 0, 0, 0, 0, 0, 0, 0, 0];
            if self
                .xfer_dongle(build_frame(OP_SET_DONGLE_LED, 0, &red_frame, None), 0, false)
                .is_ok()
            {
                self.snap.dongle_writes_session = self.snap.dongle_writes_session.saturating_add(1);
            }
        }

        self.low_bat_saved = Some(saved);
        self.low_bat_blink_phase = true;
        self.last_low_bat_blink = Instant::now();
        self.low_bat_test_until = is_test.then(|| Instant::now() + Duration::from_secs(4));
        self.snap.low_battery_alert_active = true;
        self.snap.low_battery_test_active = is_test;
        self.emit_snapshot();
    }

    fn tick_low_battery_alert(&mut self) {
        if !self.snap.low_battery_alert_active {
            return;
        }
        if let Some(until) = self.low_bat_test_until {
            if Instant::now() >= until {
                self.stop_low_battery_alert(true, true);
                return;
            }
        }

        if !self.snap.receiver_connected
            || !self.snap.mouse_online
            || !self.snap.has_4k_dongle_present
        {
            return;
        }

        let is_test = self.low_bat_test_until.is_some();
        let period = Duration::from_millis(if is_test { 650 } else { 1500 });
        if self.last_low_bat_blink.elapsed() < period {
            return;
        }
        // During real usage, pause 4K receiver flash blinks while moving the mouse (mouse body LED still blinks red)
        if !is_test && ms_since_last_mouse_input() < IDLE_RESUME_MS {
            return;
        }

        self.low_bat_blink_phase = !self.low_bat_blink_phase;
        let payload = if self.low_bat_blink_phase {
            [0x01, 255, 0, 0, 0, 0, 0, 0, 0, 0]
        } else {
            [0x03, 0, 0, 0, 0, 0, 0, 0, 0, 0]
        };
        if self
            .xfer_dongle(build_frame(OP_SET_DONGLE_LED, 0, &payload, None), 0, false)
            .is_ok()
        {
            self.snap.dongle_writes_session = self.snap.dongle_writes_session.saturating_add(1);
        }
        self.last_low_bat_blink = Instant::now();
    }

    fn stop_low_battery_alert(&mut self, restore_hardware: bool, notify_done: bool) {
        let was_test = self.snap.low_battery_test_active;
        let saved = self.low_bat_saved.take();
        self.low_bat_test_until = None;
        self.snap.low_battery_alert_active = false;
        self.snap.low_battery_test_active = false;

        if restore_hardware && self.snap.receiver_connected {
            if let Some(s) = saved {
                if s.mouse_led_modified && self.snap.mouse_online {
                    let col_addr = ADDR_DPI_COLORS + (s.mouse_dpi_idx as u16) * 4;
                    let restore_rgb = effective_stage_color(
                        s.mouse_dpi_color,
                        s.mouse_led_mode,
                        s.mouse_led_brightness,
                    );
                    let col = sum55_word(restore_rgb[0], restore_rgb[1], restore_rgb[2]);
                    let _ = self.write_flash(col_addr, &col);
                    let led = encode_dpi_led(
                        s.mouse_led_mode,
                        s.mouse_led_brightness,
                        s.mouse_led_speed,
                    );
                    let _ = self.write_flash(ADDR_DPI_LED, &led);
                }

                if self.snap.has_4k_dongle_present {
                    let payload = if s.dongle_on {
                        [0x01, s.dongle_rgb[0], s.dongle_rgb[1], s.dongle_rgb[2], 0, 0, 0, 0, 0, 0]
                    } else {
                        [0x03, 0, 0, 0, 0, 0, 0, 0, 0, 0]
                    };
                    if self
                        .xfer_dongle(build_frame(OP_SET_DONGLE_LED, 0, &payload, None), 1, false)
                        .is_ok()
                    {
                        self.snap.dongle_writes_session =
                            self.snap.dongle_writes_session.saturating_add(1);
                        self.snap.dongle_led_on = s.dongle_on;
                        self.snap.dongle_led_rgb = s.dongle_rgb;
                    }
                    if let Some(eff) = s.had_effect {
                        self.active_effect = Some(eff);
                        self.snap.effect_running = true;
                        self.last_phase_advance = Instant::now();
                        self.last_effect_done = Some(Instant::now());
                    }
                }
            }
        }

        self.emit_snapshot();
        if notify_done {
            if was_test {
                self.toast("Low-battery test finished. Lights restored.", false);
            } else {
                self.toast("Low-battery alert dismissed. Lights restored.", false);
            }
        }
    }

    fn tick_effect(&mut self) {
        if self.snap.low_battery_alert_active {
            return;
        }
        let Some(eff) = self.active_effect else {
            self.set_paused_flag(false);
            return;
        };
        // Auto-pause while receiver is unplugged, lacks an LED, or mouse is asleep
        if !self.snap.receiver_connected
            || !self.snap.has_4k_dongle_present
            || !self.snap.mouse_online
        {
            self.set_paused_flag(false);
            self.last_phase_advance = Instant::now();
            return;
        }
        // Hold off whenever the user is moving, clicking, or scrolling the mouse (zero active lag)
        if eff.pause_while_active && ms_since_last_mouse_input() < IDLE_RESUME_MS {
            self.set_paused_flag(true);
            self.last_phase_advance = Instant::now();
            return;
        }
        self.set_paused_flag(false);

        let period = Duration::from_millis(eff.pace.interval_ms());
        if self.last_effect_done.is_some_and(|t| t.elapsed() < period) {
            return;
        }
        let dt = self.last_phase_advance.elapsed().as_secs_f32().min(eff.pace.cycle_secs());
        self.last_phase_advance = Instant::now();
        self.effect_phase_secs = (self.effect_phase_secs + dt) % eff.pace.cycle_secs().max(0.5);

        // Final check right before kicking off the ~85 ms dongle flash write
        if eff.pause_while_active && ms_since_last_mouse_input() < IDLE_RESUME_MS {
            self.set_paused_flag(true);
            return;
        }
        let rgb = sample_effect_rgb(
            eff.kind,
            eff.hue_rgb,
            eff.max_brightness_pct,
            self.effect_phase_secs,
            eff.pace.cycle_secs(),
        );
        self.apply_dongle_color(rgb, true, false);
        // Pace the quiet gap *after* the ~85 ms write finishes instead of overlapping it
        self.last_effect_done = Some(Instant::now());
    }

    fn handle_command(&mut self, cmd: UiCommand) {
        match cmd {
            UiCommand::RefreshAll => self.refresh_all(false),

            UiCommand::SetDongleColor { rgb, quiet } => {
                self.set_battery_mode_flag(false);
                self.set_follow_dpi_flag(false);
                self.apply_dongle_color(rgb, quiet, true);
            }

            UiCommand::PreviewDongleColor { rgb } => {
                if !self.snap.has_4k_dongle_present {
                    return;
                }
                self.apply_dongle_color(rgb, true, false);
            }

            UiCommand::ResumeDongleBatteryMode => {
                self.sync_battery_dongle_led(true);
            }

            UiCommand::EnableDongleSolidMode => {
                if !self.snap.has_4k_dongle_present {
                    self.toast("Receiver light is only available on the 4K receiver.", false);
                    return;
                }
                self.set_battery_mode_flag(false);
                if self.snap.dongle_follow_dpi {
                    // Restore remembered Match DPI Color automatically when returning to Solid Mode.
                    self.sync_dpi_dongle_led(false, true);
                    self.emit_snapshot();
                } else {
                    let target = if self.last_nonzero_rgb == [0, 0, 0] {
                        FACTORY_WHITE_RGB
                    } else {
                        self.last_nonzero_rgb
                    };
                    self.apply_dongle_color(target, false, true);
                }
            }

            UiCommand::EnableDongleBatteryMode => {
                let colors = self.settings.dongle_battery_colors;
                let brightness_pct = self.settings.dongle_battery_brightness_pct;
                self.handle_command(UiCommand::ApplyDongleBatteryMode {
                    colors,
                    brightness_pct,
                    quiet: false,
                });
            }

            UiCommand::ApplyDongleBatteryMode {
                colors,
                brightness_pct,
                quiet,
            } => {
                if !self.snap.has_4k_dongle_present {
                    if !quiet {
                        self.toast("Receiver light is only available on the 4K receiver.", false);
                    }
                    return;
                }
                self.active_effect = None;
                self.snap.effect_running = false;
                self.snap.effect_paused_by_input = false;
                self.snap.dongle_battery_mode = true;
                self.snap.dongle_battery_colors = colors;
                self.snap.dongle_battery_brightness_pct = brightness_pct.clamp(5, 100);
                self.settings.dongle_battery_mode = true;
                self.settings.dongle_battery_colors = colors;
                self.settings.dongle_battery_brightness_pct = self.snap.dongle_battery_brightness_pct;
                save_app_settings(&self.settings);
                self.sync_battery_dongle_led(quiet);
                self.emit_snapshot();
            }

            UiCommand::SetDongleFollowDpi {
                enabled,
                brightness_pct,
            } => {
                if enabled && !self.snap.has_4k_dongle_present {
                    self.toast("Receiver light is only available on the 4K receiver.", false);
                    return;
                }
                self.active_effect = None;
                self.snap.effect_running = false;
                self.snap.effect_paused_by_input = false;
                self.snap.dongle_follow_dpi = enabled;
                self.settings.dongle_follow_dpi = enabled;
                if brightness_pct > 0 {
                    self.settings.dongle_follow_dpi_bright_pct = brightness_pct.clamp(5, 100);
                }
                if enabled {
                    self.snap.dongle_battery_mode = false;
                    self.settings.dongle_battery_mode = false;
                }
                save_app_settings(&self.settings);
                if enabled {
                    self.sync_dpi_dongle_led(false, true);
                }
                self.emit_snapshot();
            }

            UiCommand::RestoreDongleLed {
                on,
                rgb,
                battery_mode,
                follow_dpi,
                battery_colors,
                battery_brightness_pct,
            } => {
                if !self.snap.has_4k_dongle_present {
                    return;
                }
                self.active_effect = None;
                self.snap.effect_running = false;
                self.snap.dongle_battery_mode = battery_mode;
                self.snap.dongle_follow_dpi = follow_dpi;
                self.snap.dongle_battery_colors = battery_colors;
                self.snap.dongle_battery_brightness_pct = battery_brightness_pct.clamp(5, 100);
                self.settings.dongle_battery_mode = battery_mode;
                self.settings.dongle_follow_dpi = follow_dpi;
                self.settings.dongle_battery_colors = battery_colors;
                self.settings.dongle_battery_brightness_pct = self.snap.dongle_battery_brightness_pct;
                save_app_settings(&self.settings);
                if battery_mode && on {
                    self.sync_battery_dongle_led(true);
                    self.toast("Receiver light reverted.", false);
                } else if follow_dpi && on {
                    self.sync_dpi_dongle_led(true, true);
                    self.toast("Receiver light reverted.", false);
                } else if on {
                    let target = if rgb == [0, 0, 0] { FACTORY_WHITE_RGB } else { rgb };
                    self.apply_dongle_color(target, true, true);
                    self.toast("Receiver light reverted.", false);
                } else {
                    let payload = [0x03, 0, 0, 0, 0, 0, 0, 0, 0, 0];
                    match self.xfer_dongle(build_frame(OP_SET_DONGLE_LED, 0, &payload, None), 1, true) {
                        Ok(_) => {
                            self.snap.dongle_writes_session =
                                self.snap.dongle_writes_session.saturating_add(1);
                            self.snap.dongle_led_on = false;
                            if rgb != [0, 0, 0] {
                                self.last_nonzero_rgb = rgb;
                                self.snap.dongle_led_rgb = rgb;
                            }
                            self.emit_snapshot();
                            self.toast("Receiver light reverted.", false);
                        }
                        Err(e) => self.toast(e, true),
                    }
                }
            }

            UiCommand::SetDonglePower(on) => {
                if !self.snap.has_4k_dongle_present {
                    self.toast("Receiver light is only available on the 4K receiver.", false);
                    return;
                }
                self.active_effect = None;
                self.snap.effect_running = false;
                if on {
                    if self.snap.dongle_battery_mode {
                        self.sync_battery_dongle_led(false);
                        self.emit_snapshot();
                    } else if self.snap.dongle_follow_dpi {
                        self.sync_dpi_dongle_led(false, true);
                        self.emit_snapshot();
                    } else {
                        let rgb = self.last_nonzero_rgb;
                        let target = if rgb == [0, 0, 0] { FACTORY_WHITE_RGB } else { rgb };
                        self.apply_dongle_color(target, false, true);
                    }
                } else {
                    self.set_battery_mode_flag(false);
                    let payload = [0x03, 0, 0, 0, 0, 0, 0, 0, 0, 0];
                    match self.xfer_dongle(build_frame(OP_SET_DONGLE_LED, 0, &payload, None), 1, true) {
                        Ok(_) => {
                            self.snap.dongle_writes_session = self.snap.dongle_writes_session.saturating_add(1);
                            self.snap.dongle_led_on = false;
                            self.emit_snapshot();
                            self.toast("Receiver light turned off (blinks red only if battery is low).", false);
                        }
                        Err(e) => self.toast(e, true),
                    }
                }
            }

            UiCommand::StartEffect(eff) => {
                if !self.snap.has_4k_dongle_present {
                    self.toast("Receiver light is only available on the 4K receiver.", false);
                    return;
                }
                if eff.kind != LedEffect::Rainbow {
                    self.active_effect = None;
                    self.snap.effect_running = false;
                    self.emit_snapshot();
                    return;
                }
                self.set_battery_mode_flag(false);
                let restarting_kind = self.active_effect.map(|e| e.kind) != Some(eff.kind);
                self.active_effect = Some(eff);
                self.snap.effect_running = true;
                self.snap.effect_paused_by_input = false;
                let now = Instant::now();
                if restarting_kind {
                    self.effect_phase_secs = 0.0;
                }
                self.last_phase_advance = now;
                self.last_effect_done = None;
                self.emit_snapshot();
                self.tick_effect();
            }

            UiCommand::StopEffect => {
                if self.active_effect.is_some() {
                    self.active_effect = None;
                    self.snap.effect_running = false;
                    self.snap.effect_paused_by_input = false;
                    self.emit_snapshot();
                    self.toast("Animation stopped.", false);
                }
            }

            UiCommand::SetLongRange(enabled) => {
                let mut payload = [0u8; 10];
                payload[0] = u8::from(enabled);
                match self.xfer(build_frame(OP_SET_LONG_RANGE, 0, &payload, None), 1, true) {
                    Ok(_) => {
                        if let Some(cfg) = self.snap.config.as_mut() {
                            cfg.long_range = enabled;
                        }
                        self.emit_snapshot();
                        self.toast(
                            if enabled {
                                "Stronger wireless signal turned on."
                            } else {
                                "Stronger wireless signal turned off."
                            },
                            false,
                        );
                    }
                    Err(e) => self.toast(e, true),
                }
            }

            UiCommand::SetPollingHz(hz) => {
                let max_hz = if self.snap.connection_kind.supports_high_polling()
                    && !self.snap.charging
                {
                    4000
                } else {
                    1000
                };
                let applied_hz = hz.min(max_hz);
                match self.write_flash(ADDR_POLLING_RATE, &val_pair(polling_to_code(applied_hz))) {
                    Ok(()) => {
                        if let Some(cfg) = self.snap.config.as_mut() {
                            cfg.polling_hz = applied_hz;
                        }
                        match self.snap.connection_kind {
                            ConnectionKind::Dongle4K => {
                                self.settings.polling_hz_4k = Some(applied_hz);
                            }
                            ConnectionKind::Dongle1K => {
                                self.settings.polling_hz_1k = applied_hz.min(1000);
                            }
                            ConnectionKind::Wired => {
                                self.settings.polling_hz_wired = applied_hz.min(1000);
                            }
                            ConnectionKind::Disconnected => {}
                        }
                        save_app_settings(&self.settings);
                        self.emit_snapshot();
                        self.toast(format!("Polling rate changed to {applied_hz} Hz."), false);
                    }
                    Err(e) => self.toast(e, true),
                }
            }

            UiCommand::SetLodMm(mm) => match self.write_flash(ADDR_LOD, &val_pair(mm)) {
                Ok(()) => {
                    if let Some(cfg) = self.snap.config.as_mut() {
                        cfg.lod_mm = mm;
                    }
                    self.emit_snapshot();
                    self.toast(format!("Lift-off distance set to {mm} mm."), false);
                }
                Err(e) => self.toast(e, true),
            },

            UiCommand::SetActiveDpi(idx) => {
                let max_idx = self
                    .snap
                    .config
                    .as_ref()
                    .map(|c| c.dpi_count.clamp(1, 6) - 1)
                    .unwrap_or(5);
                let idx = idx.min(max_idx);
                match self.write_flash(ADDR_DPI_ACTIVE, &val_pair(idx)) {
                    Ok(()) => {
                        self.last_dpi_poll = Some(Instant::now());
                        if let Some(cfg) = self.snap.config.as_mut() {
                            cfg.dpi_active = idx;
                        }
                        self.sync_dpi_dongle_led(true, false);
                        self.emit_snapshot();
                        self.toast(format!("Switched to DPI Level {}.", idx + 1), false);
                    }
                    Err(e) => self.toast(e, true),
                }
            }

            UiCommand::SetSleepSeconds(secs) => {
                let Some(cfg) = self.snap.config.clone() else {
                    self.toast("Move your mouse first so its settings can sync.", true);
                    return;
                };
                self.handle_command(UiCommand::ApplyAdvParams {
                    debounce_ms: cfg.debounce_ms,
                    motion_sync: cfg.motion_sync,
                    sleep_seconds: secs,
                    angle_snapping: cfg.angle_snapping,
                    ripple_control: cfg.ripple_control,
                    quiet: false,
                });
            }

            UiCommand::ApplyDpiSettings {
                count,
                active,
                stages,
                quiet,
            } => {
                let (led_mode, led_bright) = self
                    .snap
                    .config
                    .as_ref()
                    .map(|c| (c.dpi_led_mode, c.dpi_led_brightness))
                    .unwrap_or((DpiLedMode::Fixed, 255));
                let unscaled: [[u8; 3]; 6] = std::array::from_fn(|i| stages[i].color);
                let res: Result<(), String> = (|| {
                    for pair in 0..3 {
                        let s0 = stages[pair * 2];
                        let s1 = stages[pair * 2 + 1];
                        let mut dpi_buf = [0u8; 8];
                        dpi_buf[0..4].copy_from_slice(&encode_paw3395_dpi(s0.x, s0.y));
                        dpi_buf[4..8].copy_from_slice(&encode_paw3395_dpi(s1.x, s1.y));
                        self.write_flash(ADDR_DPI_TABLE + (pair as u16) * 8, &dpi_buf)?;

                        let c0 = effective_stage_color(s0.color, led_mode, led_bright);
                        let c1 = effective_stage_color(s1.color, led_mode, led_bright);
                        let mut col_buf = [0u8; 8];
                        col_buf[0..4].copy_from_slice(&sum55_word(c0[0], c0[1], c0[2]));
                        col_buf[4..8].copy_from_slice(&sum55_word(c1[0], c1[1], c1[2]));
                        self.write_flash(ADDR_DPI_COLORS + (pair as u16) * 8, &col_buf)?;
                    }
                    self.write_flash(ADDR_DPI_COUNT, &val_pair(count.clamp(1, 6)))?;
                    self.write_flash(ADDR_DPI_ACTIVE, &val_pair(active.min(count.saturating_sub(1))))?;
                    Ok(())
                })();
                match res {
                    Ok(()) => {
                        self.last_dpi_poll = Some(Instant::now());
                        if led_mode == DpiLedMode::Flicker {
                            self.settings.dpi_unscaled_colors = Some(unscaled);
                            save_app_settings(&self.settings);
                        } else if self.settings.dpi_unscaled_colors.is_some() {
                            self.settings.dpi_unscaled_colors = None;
                            save_app_settings(&self.settings);
                        }
                        if let Some(cfg) = self.snap.config.as_mut() {
                            cfg.dpi_count = count;
                            cfg.dpi_active = active;
                            cfg.dpi_stages = stages;
                        }
                        self.sync_dpi_dongle_led(true, false);
                        self.emit_snapshot();
                        if !quiet {
                            self.toast("DPI levels saved.", false);
                        }
                    }
                    Err(e) => self.toast(e, true),
                }
            }

            UiCommand::SetMouseLedMode(mode) => {
                let (brightness, speed) = self
                    .snap
                    .config
                    .as_ref()
                    .map(|c| (c.dpi_led_brightness, c.dpi_led_speed))
                    .unwrap_or((255, 3));
                self.handle_command(UiCommand::ApplyDpiLed {
                    mode,
                    brightness,
                    speed,
                    quiet: false,
                });
            }

            UiCommand::ApplyDpiLed {
                mode,
                brightness,
                speed,
                quiet,
            } => {
                // Workaround for AJ139 Pro 4K firmware ignoring byte 0x004E (brightness) in Flicker/Blink:
                // scale the stage RGB bytes written to flash while keeping true unscaled colors in settings.
                let base_colors: Option<[[u8; 3]; 6]> = self
                    .settings
                    .dpi_unscaled_colors
                    .or_else(|| {
                        self.snap
                            .config
                            .as_ref()
                            .map(|c| std::array::from_fn(|i| c.dpi_stages[i].color))
                    });

                let buf = encode_dpi_led(mode, brightness, speed);
                let res: Result<(), String> = (|| {
                    self.write_flash(ADDR_DPI_LED, &buf)?;
                    if let Some(base) = base_colors {
                        if mode == DpiLedMode::Flicker {
                            let scaled: [[u8; 3]; 6] =
                                std::array::from_fn(|i| effective_stage_color(base[i], mode, brightness));
                            for pair in 0..3 {
                                let c0 = scaled[pair * 2];
                                let c1 = scaled[pair * 2 + 1];
                                let mut col_buf = [0u8; 8];
                                col_buf[0..4].copy_from_slice(&sum55_word(c0[0], c0[1], c0[2]));
                                col_buf[4..8].copy_from_slice(&sum55_word(c1[0], c1[1], c1[2]));
                                self.write_flash(ADDR_DPI_COLORS + (pair as u16) * 8, &col_buf)?;
                            }
                            self.settings.dpi_unscaled_colors = Some(base);
                            save_app_settings(&self.settings);
                        } else if self.settings.dpi_unscaled_colors.is_some() {
                            for pair in 0..3 {
                                let c0 = base[pair * 2];
                                let c1 = base[pair * 2 + 1];
                                let mut col_buf = [0u8; 8];
                                col_buf[0..4].copy_from_slice(&sum55_word(c0[0], c0[1], c0[2]));
                                col_buf[4..8].copy_from_slice(&sum55_word(c1[0], c1[1], c1[2]));
                                self.write_flash(ADDR_DPI_COLORS + (pair as u16) * 8, &col_buf)?;
                            }
                            self.settings.dpi_unscaled_colors = None;
                            save_app_settings(&self.settings);
                        }
                    }
                    Ok(())
                })();
                match res {
                    Ok(()) => {
                        if let Some(cfg) = self.snap.config.as_mut() {
                            cfg.dpi_led_mode = mode;
                            cfg.dpi_led_brightness = brightness;
                            cfg.dpi_led_speed = speed;
                            if let Some(base) = base_colors {
                                for i in 0..6 {
                                    cfg.dpi_stages[i].color = base[i];
                                }
                            }
                        }
                        self.emit_snapshot();
                        if !quiet {
                            self.toast("Mouse light updated.", false);
                        }
                    }
                    Err(e) => self.toast(e, true),
                }
            }

            UiCommand::ApplyAdvParams {
                debounce_ms,
                motion_sync,
                sleep_seconds,
                angle_snapping,
                ripple_control,
                quiet,
            } => {
                let units = (sleep_seconds / 10).clamp(1, 240) as u8;
                let mut buf = [0u8; 10];
                buf[0..2].copy_from_slice(&val_pair(debounce_ms.min(20)));
                buf[2..4].copy_from_slice(&val_pair(u8::from(motion_sync)));
                buf[4..6].copy_from_slice(&val_pair(units));
                buf[6..8].copy_from_slice(&val_pair(u8::from(angle_snapping)));
                buf[8..10].copy_from_slice(&val_pair(u8::from(ripple_control)));
                match self.write_flash(ADDR_ADV_PARAMS, &buf) {
                    Ok(()) => {
                        if let Some(cfg) = self.snap.config.as_mut() {
                            cfg.debounce_ms = debounce_ms.min(20);
                            cfg.motion_sync = motion_sync;
                            cfg.sleep_seconds = (units as u16) * 10;
                            cfg.angle_snapping = angle_snapping;
                            cfg.ripple_control = ripple_control;
                        }
                        self.emit_snapshot();
                        if !quiet {
                            self.toast("Sensor & sleep settings updated.", false);
                        }
                    }
                    Err(e) => self.toast(e, true),
                }
            }

            UiCommand::ApplyPerfParams {
                peak_enabled,
                peak_seconds,
                sensor_mode,
                quiet,
            } => {
                let units = (peak_seconds / 10).clamp(3, 90) as u8;
                let mut buf = [0u8; 6];
                buf[0..2].copy_from_slice(&val_pair(u8::from(peak_enabled)));
                buf[2..4].copy_from_slice(&val_pair(units));
                buf[4..6].copy_from_slice(&val_pair(sensor_mode as u8));
                match self.write_flash(ADDR_PERF_PARAMS, &buf) {
                    Ok(()) => {
                        if let Some(cfg) = self.snap.config.as_mut() {
                            cfg.peak_perf_enabled = peak_enabled;
                            cfg.peak_perf_seconds = (units as u16) * 10;
                            cfg.sensor_mode = sensor_mode;
                        }
                        self.emit_snapshot();
                        if !quiet {
                            self.toast("Power mode updated.", false);
                        }
                    }
                    Err(e) => self.toast(e, true),
                }
            }

            UiCommand::SetButton { index, action } => {
                if index >= 6 {
                    return;
                }
                let addr = ADDR_BUTTONS + (index as u16) * 4;
                match self.write_flash(addr, &action.encode()) {
                    Ok(()) => {
                        if let Some(cfg) = self.snap.config.as_mut() {
                            cfg.buttons[index] = action;
                        }
                        self.emit_snapshot();
                        self.toast(
                            format!(
                                "{} set to {}.",
                                crate::protocol::BUTTON_SLOT_NAMES[index],
                                friendly_action(action)
                            ),
                            false,
                        );
                    }
                    Err(e) => self.toast(e, true),
                }
            }

            UiCommand::SetLowBatteryThreshold(pct) => {
                let clean = if pct == 0 { 0 } else { pct.clamp(5, 50) };
                self.snap.low_battery_threshold = clean;
                self.settings.low_battery_threshold = clean;
                self.low_bat_dismissed_cycle = false;
                save_app_settings(&self.settings);
                self.check_low_battery_alert();
                self.emit_snapshot();
                if clean == 0 {
                    self.toast("Low-battery alert turned off.", false);
                } else {
                    self.toast(format!("Low-battery alert set to {clean}%."), false);
                }
            }

            UiCommand::TestLowBatteryAlert => {
                if self.snap.low_battery_alert_active {
                    self.stop_low_battery_alert(true, true);
                } else {
                    self.start_low_battery_alert(true);
                }
            }

            UiCommand::DismissLowBatteryAlert => {
                self.low_bat_dismissed_cycle = true;
                self.stop_low_battery_alert(true, true);
            }

            UiCommand::CheckForUpdates { from_tray } => {
                if self
                    .update_check_in_flight
                    .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                    .is_err()
                {
                    if from_tray {
                        self.tray.notify_with_icon(
                            "FirmX Updates",
                            "Already checking for updates...",
                            false,
                            crate::tray::NotifIcon::Update,
                        );
                    }
                    return;
                }
                self.emit(WorkerEvent::UpdateStatus(UpdateState::Checking));
                let evt_tx = self.evt_tx.clone();
                let ctx = self.ctx.clone();
                let tray = self.tray.clone();
                let in_flight = Arc::clone(&self.update_check_in_flight);
                spawn_update_check(evt_tx, ctx, tray, in_flight, from_tray);
            }

            UiCommand::OpenGitHubRepo => match open_external_url(GITHUB_REPO_URL) {
                Ok(()) => {}
                Err(e) => self.toast(e, true),
            },

            UiCommand::OpenReleasePage(url) => match open_external_url(&url) {
                Ok(()) => {}
                Err(e) => self.toast(e, true),
            },

            UiCommand::OpenFirmwarePortal => match open_firmware_portal() {
                Ok(()) => self.toast(
                    "Opened Ajazz downloads. Quit this app before running any official firmware updater.",
                    false,
                ),
                Err(e) => self.toast(e, true),
            },

            UiCommand::BackupSettings => match self.export_backup() {
                Ok(path) => self.toast(format!("Backup saved to {}", path.display()), false),
                Err(e) => self.toast(format!("Couldn't save backup: {e}"), true),
            },

            UiCommand::RunDiagnostics => {
                self.emit(WorkerEvent::Diagnostics(collect_diagnostics()));
                self.toast("Health check updated.", false);
            }

            UiCommand::LaunchUsbFixScript => {
                let evt_tx = self.evt_tx.clone();
                let ctx = self.ctx.clone();
                match launch_usb_fix_script_and_watch(evt_tx, ctx) {
                    Ok(()) => self.toast(
                        "Click Yes on the Windows prompt to apply. Status will refresh automatically.",
                        false,
                    ),
                    Err(e) => self.toast(e, true),
                }
            }

            UiCommand::Shutdown => {
                if let Some(d) = self.dev.as_ref() {
                    let _ = d.xfer(&build_frame(OP_PC_DRIVER_STATUS, 0, &[0x00], None), 0);
                }
            }
        }
    }

    fn export_backup(&mut self) -> Result<PathBuf, String> {
        let mut raw = Vec::with_capacity(0xC0);
        for chunk in 0..(0xC0 / 8) {
            raw.extend_from_slice(&self.read_flash((chunk * 8) as u16, 8)?);
        }
        let dir = user_data_dir().join("backups");
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let file = dir.join(format!("ajazz_backup_{ts}.json"));
        let doc = serde_json::json!({
            "timestamp_unix": ts,
            "dongle_led_on": self.snap.dongle_led_on,
            "dongle_led_rgb": self.snap.dongle_led_rgb,
            "mouse_fw": self.snap.mouse_fw,
            "flash_backup": format_hex(&raw),
            "settings": self.snap.config,
        });
        let json = serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())?;
        std::fs::write(&file, json).map_err(|e| e.to_string())?;
        Ok(file)
    }
}

/// Scales a DPI stage RGB color linearly during Flicker/Blink mode to match the mouse
/// firmware's 0x004E Solid PWM register 1:1 (which firmware ignores while blinking).
pub fn effective_stage_color(base: [u8; 3], mode: DpiLedMode, brightness: u8) -> [u8; 3] {
    if mode != DpiLedMode::Flicker {
        return base;
    }
    if brightness == 0 {
        return [0, 0, 0];
    }
    let scale = brightness as f32 / 255.0;
    let max_in = base[0].max(base[1]).max(base[2]);
    let mut out = [
        (base[0] as f32 * scale).round() as u8,
        (base[1] as f32 * scale).round() as u8,
        (base[2] as f32 * scale).round() as u8,
    ];
    if max_in > 0 && out == [0, 0, 0] {
        for i in 0..3 {
            if base[i] == max_in {
                out[i] = 1;
            }
        }
    }
    out
}

pub fn apply_perceptual_brightness(hue_rgb: [u8; 3], pct: u8) -> [u8; 3] {
    if pct == 0 {
        return [0, 0, 0];
    }
    let scale = (pct.min(100) as f32 / 100.0).powf(1.8);
    let max_in = hue_rgb[0].max(hue_rgb[1]).max(hue_rgb[2]);
    let mut out = [
        (hue_rgb[0] as f32 * scale).round() as u8,
        (hue_rgb[1] as f32 * scale).round() as u8,
        (hue_rgb[2] as f32 * scale).round() as u8,
    ];
    if max_in > 0 && out == [0, 0, 0] {
        for i in 0..3 {
            if hue_rgb[i] == max_in {
                out[i] = 1;
            }
        }
    }
    out
}

pub fn sample_effect_rgb(
    kind: LedEffect,
    hue_rgb: [u8; 3],
    max_brightness_pct: u8,
    elapsed_secs: f32,
    cycle_secs: f32,
) -> [u8; 3] {
    let phase = (elapsed_secs / cycle_secs.max(0.5)) % 1.0;
    match kind {
        LedEffect::Solid | LedEffect::Battery => {
            apply_perceptual_brightness(hue_rgb, max_brightness_pct)
        }
        LedEffect::Rainbow => {
            let base = hsv_to_rgb(phase);
            apply_perceptual_brightness(base, max_brightness_pct.max(5))
        }
    }
}

fn hsv_to_rgb(h: f32) -> [u8; 3] {
    let h = ((h % 1.0) + 1.0) % 1.0 * 6.0;
    let i = h.floor() as i32;
    let f = h - i as f32;
    let q = ((1.0 - f) * 255.0).round() as u8;
    let t = (f * 255.0).round() as u8;
    match i % 6 {
        0 => [255, t, 0],
        1 => [q, 255, 0],
        2 => [0, 255, t],
        3 => [0, q, 255],
        4 => [t, 0, 255],
        _ => [255, 0, q],
    }
}

pub fn friendly_action(a: ButtonAction) -> String {
    match (a.kind, a.code) {
        (0x01, 0x01) => "Left Click".into(),
        (0x01, 0x02) => "Right Click".into(),
        (0x01, 0x04) => "Middle Click".into(),
        (0x01, 0x08) => "Back".into(),
        (0x01, 0x10) => "Forward".into(),
        (0x02, 0x01) => "Cycle DPI".into(),
        (0x02, 0x02) => "DPI Up".into(),
        (0x02, 0x03) => "DPI Down".into(),
        (0x07, 0x00) => "Switch Speed (Hz)".into(),
        (0x00, 0x00) => "Disabled".into(),
        (0x04, _) => "Rapid Fire (saved on mouse)".into(),
        (0x05, _) => "Shortcut / Media (saved on mouse)".into(),
        (0x06, _) => "Macro (saved on mouse)".into(),
        (0x0A, _) => "DPI Lock (saved on mouse)".into(),
        _ => "Custom (saved on mouse)".into(),
    }
}

fn default_low_bat() -> u8 {
    DEFAULT_LOW_BATTERY_THRESHOLD
}

fn default_hz_1k() -> u16 {
    1000
}

fn default_bat_tier_colors() -> [[u8; 3]; 3] {
    DEFAULT_BATTERY_TIER_COLORS
}

fn default_bat_bright() -> u8 {
    100
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct AppSettings {
    #[serde(default = "default_low_bat")]
    low_battery_threshold: u8,
    #[serde(default)]
    polling_hz_4k: Option<u16>,
    #[serde(default = "default_hz_1k")]
    polling_hz_1k: u16,
    #[serde(default = "default_hz_1k")]
    polling_hz_wired: u16,
    #[serde(default)]
    dpi_unscaled_colors: Option<[[u8; 3]; 6]>,
    #[serde(default)]
    dongle_battery_mode: bool,
    #[serde(default)]
    dongle_follow_dpi: bool,
    #[serde(default = "default_bat_bright")]
    dongle_follow_dpi_bright_pct: u8,
    #[serde(default = "default_bat_tier_colors")]
    dongle_battery_colors: [[u8; 3]; 3],
    #[serde(default = "default_bat_bright")]
    dongle_battery_brightness_pct: u8,
    #[serde(default)]
    learned_full_mv: Option<u16>,
    #[serde(default)]
    headset: crate::audio_dsp::HeadsetSettings,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            low_battery_threshold: DEFAULT_LOW_BATTERY_THRESHOLD,
            polling_hz_4k: None,
            polling_hz_1k: 1000,
            polling_hz_wired: 1000,
            dpi_unscaled_colors: None,
            dongle_battery_mode: false,
            dongle_follow_dpi: false,
            dongle_follow_dpi_bright_pct: 100,
            dongle_battery_colors: DEFAULT_BATTERY_TIER_COLORS,
            dongle_battery_brightness_pct: 100,
            learned_full_mv: None,
            headset: crate::audio_dsp::HeadsetSettings::default(),
        }
    }
}

/// Decides which polling rate should be applied when connecting or switching between
/// 4K wireless, 1K wireless, and wired USB-C profiles.
fn parse_sys_regs_poll(bytes: &[u8]) -> Option<(Option<u16>, Option<u8>, Option<u8>)> {
    if bytes.len() < 6 {
        return None;
    }
    let valid_pair = |v: u8, c: u8| v.wrapping_add(c) == CHECKSUM_TARGET;
    let hz = if valid_pair(bytes[0], bytes[1])
        && matches!(bytes[0], 0x08 | 0x04 | 0x02 | 0x01 | 0x10 | 0x20 | 0x40)
    {
        Some(code_to_polling(bytes[0]))
    } else {
        None
    };
    let count = if valid_pair(bytes[2], bytes[3]) && (1..=6).contains(&bytes[2]) {
        Some(bytes[2])
    } else {
        None
    };
    let active = if valid_pair(bytes[4], bytes[5]) {
        Some(bytes[4])
    } else {
        None
    };
    if hz.is_none() && count.is_none() && active.is_none() {
        return None;
    }
    Some((hz, count, active))
}

fn resolve_profile_polling_hz(
    settings: &mut AppSettings,
    conn: ConnectionKind,
    prev_conn: Option<ConnectionKind>,
    current_hw_hz: u16,
) -> Option<(u16, Option<String>)> {
    let first_or_switched = prev_conn != Some(conn);
    let switched = prev_conn.is_some() && prev_conn != Some(conn);
    match conn {
        ConnectionKind::Dongle4K => {
            if let Some(target) = settings.polling_hz_4k {
                // Enforce saved 4K profile both on fresh PC boot/startup AND when unplugging USB-C!
                if (first_or_switched && target != current_hw_hz) || switched {
                    return Some((
                        target,
                        Some(format!("4K Wireless profile: {target} Hz")),
                    ));
                }
                return None;
            }
            settings.polling_hz_4k = Some(current_hw_hz);
            Some((current_hw_hz, None))
        }
        ConnectionKind::Dongle1K => {
            let target = settings.polling_hz_1k.min(1000);
            if (first_or_switched && target != current_hw_hz) || switched || current_hw_hz > 1000 {
                return Some((target, Some(format!("1K Wireless profile: {target} Hz"))));
            }
            None
        }
        ConnectionKind::Wired => {
            let target = settings.polling_hz_wired.min(1000);
            if (first_or_switched && target != current_hw_hz) || switched || current_hw_hz > 1000 {
                return Some((target, Some(format!("Wired profile: {target} Hz"))));
            }
            None
        }
        ConnectionKind::Disconnected => None,
    }
}

static SETTINGS_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn settings_file_path() -> PathBuf {
    user_data_dir().join("settings.json")
}

pub(crate) fn crash_log_path() -> PathBuf {
    user_data_dir().join("crash.log")
}

fn load_app_settings_unlocked() -> AppSettings {
    let Ok(raw) = std::fs::read_to_string(settings_file_path()) else {
        return AppSettings::default();
    };
    let mut s = serde_json::from_str::<AppSettings>(&raw).unwrap_or_default();
    s.low_battery_threshold = if s.low_battery_threshold == 0 {
        0
    } else {
        s.low_battery_threshold.clamp(5, 50)
    };
    s.polling_hz_1k = s.polling_hz_1k.min(1000).max(125);
    s.polling_hz_wired = s.polling_hz_wired.min(1000).max(125);
    s.headset.sanitize();
    s
}

fn load_app_settings() -> AppSettings {
    let _g = SETTINGS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    load_app_settings_unlocked()
}

fn save_app_settings(settings: &AppSettings) {
    let _g = SETTINGS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // Preserve any latest headset settings written by the headset worker thread
    let mut merged = settings.clone();
    if let Ok(raw) = std::fs::read_to_string(settings_file_path()) {
        if let Ok(disk) = serde_json::from_str::<AppSettings>(&raw) {
            merged.headset = disk.headset;
        }
    }
    if let Ok(json) = serde_json::to_string_pretty(&merged) {
        let _ = std::fs::write(settings_file_path(), json);
    }
}

pub(crate) fn load_headset_settings() -> crate::audio_dsp::HeadsetSettings {
    let _g = SETTINGS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    load_app_settings_unlocked().headset
}

pub(crate) fn save_headset_settings(hs: &crate::audio_dsp::HeadsetSettings) {
    let _g = SETTINGS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut disk = load_app_settings_unlocked();
    let mut clean = hs.clone();
    clean.sanitize();
    disk.headset = clean;
    if let Ok(json) = serde_json::to_string_pretty(&disk) {
        let _ = std::fs::write(settings_file_path(), json);
    }
}

fn resolve_dev_repo_dir(exe: &std::path::Path) -> Option<PathBuf> {
    for ancestor in exe.ancestors().skip(1).take(3) {
        if ancestor.join("Cargo.toml").exists() && ancestor.join("fix_usb_disconnects.ps1").exists()
        {
            return Some(ancestor.to_path_buf());
        }
    }
    None
}

/// Returns a writable per-user directory for `settings.json`, `crash.log`, and `backups\`
/// so installing `FirmX.exe` into read-only `C:\Program Files\FirmX\` never fails writes.
/// Preserves the repo folder during local dev runs and migrates legacy `settings.json` once.
fn user_data_dir() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dev_dir) = resolve_dev_repo_dir(&exe) {
            return dev_dir;
        }
    }
    let dir = std::env::var_os("APPDATA")
        .map(|p| PathBuf::from(p).join("FirmX"))
        .unwrap_or_else(|| {
            std::env::var_os("LOCALAPPDATA")
                .map(|p| PathBuf::from(p).join("FirmX"))
                .unwrap_or_else(locate_project_dir)
        });
    let _ = std::fs::create_dir_all(&dir);
    let dst = dir.join("settings.json");
    if !dst.exists() {
        let mut candidates = Vec::new();
        if let Ok(exe) = std::env::current_exe() {
            if let Some(parent) = exe.parent() {
                candidates.push(parent.join("settings.json"));
            }
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            candidates.push(
                PathBuf::from(local)
                    .join("Programs")
                    .join("FirmX")
                    .join("settings.json"),
            );
        }
        for src in candidates {
            if src != dst && src.exists() {
                if std::fs::copy(&src, &dst).is_ok() {
                    break;
                }
            }
        }
    }
    dir
}

fn locate_project_dir() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        for ancestor in exe.ancestors().skip(1).take(3) {
            if ancestor.join("fix_usb_disconnects.ps1").exists() {
                return ancestor.to_path_buf();
            }
        }
        if let Some(parent) = exe.parent() {
            return parent.to_path_buf();
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn open_external_url(url: &str) -> Result<(), String> {
    let allowed = url == AJAZZ_PORTAL_URL
        || url == GITHUB_REPO_URL
        || url == "https://sourceforge.net/projects/equalizerapo/"
        || url.starts_with("https://github.com/robroid/FirmX/");
    if !allowed {
        return Err("Refused to open an unexpected URL.".to_string());
    }
    Command::new("cmd")
        .args(["/C", "start", "", url])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("Couldn't open browser: {e}"))?;
    Ok(())
}

fn open_firmware_portal() -> Result<(), String> {
    open_external_url(AJAZZ_PORTAL_URL)
}

fn system_curl_exe() -> PathBuf {
    if let Some(root) = std::env::var_os("SystemRoot") {
        let p = PathBuf::from(root).join("System32").join("curl.exe");
        if p.exists() {
            return p;
        }
    }
    PathBuf::from("curl.exe")
}

fn parse_semver(tag: &str) -> Option<(u32, u32, u32, Option<String>)> {
    let trimmed = tag.trim();
    let stripped = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    let (core, pre) = match stripped.split_once('-') {
        Some((c, p)) => (c, Some(p.to_string())),
        None => (stripped, None),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next()?.parse::<u32>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u32>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch, pre))
}

fn compare_prerelease(a: &str, b: &str) -> std::cmp::Ordering {
    let mut ia = a.split('.');
    let mut ib = b.split('.');
    loop {
        match (ia.next(), ib.next()) {
            (None, None) => return std::cmp::Ordering::Equal,
            (None, Some(_)) => return std::cmp::Ordering::Less,
            (Some(_), None) => return std::cmp::Ordering::Greater,
            (Some(pa), Some(pb)) => {
                let ord = match (pa.parse::<u64>(), pb.parse::<u64>()) {
                    (Ok(na), Ok(nb)) => na.cmp(&nb),
                    (Ok(_), Err(_)) => std::cmp::Ordering::Less,
                    (Err(_), Ok(_)) => std::cmp::Ordering::Greater,
                    (Err(_), Err(_)) => pa.cmp(pb),
                };
                if ord != std::cmp::Ordering::Equal {
                    return ord;
                }
            }
        }
    }
}

fn is_newer_version(current: &str, latest: &str) -> bool {
    let (Some(cur), Some(lat)) = (parse_semver(current), parse_semver(latest)) else {
        return false;
    };
    match (cur.0, cur.1, cur.2).cmp(&(lat.0, lat.1, lat.2)) {
        std::cmp::Ordering::Less => true,
        std::cmp::Ordering::Greater => false,
        std::cmp::Ordering::Equal => match (cur.3.as_deref(), lat.3.as_deref()) {
            (Some(_), None) => true,
            (None, Some(_)) | (None, None) => false,
            (Some(a), Some(b)) => compare_prerelease(a, b) == std::cmp::Ordering::Less,
        },
    }
}

fn parse_release_response(status: u16, body: &str, current_version: &str) -> UpdateState {
    match status {
        200 => {
            let Ok(json) = serde_json::from_str::<serde_json::Value>(body) else {
                return UpdateState::Error("Received an invalid response from GitHub.".to_string());
            };
            let Some(tag) = json.get("tag_name").and_then(|v| v.as_str()).map(str::trim) else {
                return UpdateState::Error("Latest GitHub release is missing a tag.".to_string());
            };
            if parse_semver(tag).is_none() {
                return UpdateState::Error(format!("Unrecognized release version: {tag}"));
            }
            let normalized = if tag.starts_with('v') || tag.starts_with('V') {
                format!("v{}", &tag[1..])
            } else {
                format!("v{tag}")
            };
            if is_newer_version(current_version, &normalized) {
                let name = json
                    .get("name")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&normalized)
                    .to_string();
                let url = json
                    .get("html_url")
                    .and_then(|v| v.as_str())
                    .filter(|u| u.starts_with("https://github.com/robroid/FirmX/"))
                    .unwrap_or("https://github.com/robroid/FirmX/releases/latest")
                    .to_string();
                let asset_name = json
                    .get("assets")
                    .and_then(|v| v.as_array())
                    .and_then(|arr| {
                        arr.iter()
                            .filter_map(|a| a.get("name").and_then(|n| n.as_str()))
                            .find(|n| n.ends_with(".exe"))
                            .map(str::to_string)
                    });
                UpdateState::Available {
                    latest: normalized,
                    name,
                    url,
                    asset_name,
                }
            } else {
                UpdateState::UpToDate { latest: normalized }
            }
        }
        404 => UpdateState::NoReleases,
        403 | 429 => {
            UpdateState::Error("GitHub rate limit reached. Try again in a bit.".to_string())
        }
        code => UpdateState::Error(format!("GitHub returned HTTP {code}.")),
    }
}

fn fetch_latest_release(current_version: &str) -> UpdateState {
    let ua = format!("FirmX/{}", current_version.trim_start_matches(['v', 'V']));
    let out = Command::new(system_curl_exe())
        .args([
            "-sS",
            "-L",
            "--max-time",
            "10",
            "-H",
            "Accept: application/vnd.github+json",
            "-H",
            &format!("User-Agent: {ua}"),
            "-w",
            "\n%{http_code}",
            GITHUB_RELEASES_API_URL,
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output();

    let out = match out {
        Ok(o) => o,
        Err(e) => {
            return UpdateState::Error(format!("Couldn't start update check: {e}"));
        }
    };
    if !out.status.success() {
        return UpdateState::Error(
            "Couldn't reach GitHub. Check your internet connection.".to_string(),
        );
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let Some((body, code_str)) = text.rsplit_once('\n') else {
        return UpdateState::Error("Couldn't read update response from GitHub.".to_string());
    };
    let Ok(status) = code_str.trim().parse::<u16>() else {
        return UpdateState::Error("Couldn't parse GitHub status code.".to_string());
    };
    parse_release_response(status, body, current_version)
}

fn spawn_update_check(
    evt_tx: Sender<WorkerEvent>,
    ctx: eframe::egui::Context,
    tray: TrayHandle,
    in_flight: Arc<AtomicBool>,
    from_tray: bool,
) {
    struct ResetGuard(Arc<AtomicBool>);
    impl Drop for ResetGuard {
        fn drop(&mut self) {
            self.0.store(false, Ordering::SeqCst);
        }
    }

    let t_evt_tx = evt_tx.clone();
    let t_ctx = ctx.clone();
    let t_in_flight = Arc::clone(&in_flight);
    let spawned = std::thread::Builder::new()
        .name("FirmX-update-check".to_string())
        .spawn(move || {
            let _guard = ResetGuard(t_in_flight);
            let state = fetch_latest_release(APP_VERSION);
            let (title, msg, is_err) = match &state {
                UpdateState::Available { latest, .. } => (
                    "FirmX Update Available",
                    format!("{latest} is available (you have {APP_VERSION}). Open About in FirmX to download."),
                    false,
                ),
                UpdateState::UpToDate { .. } => (
                    "FirmX is Up to Date",
                    format!("You're running the latest version ({APP_VERSION})."),
                    false,
                ),
                UpdateState::NoReleases => (
                    "FirmX Updates",
                    "No public GitHub release has been published yet.".to_string(),
                    false,
                ),
                UpdateState::Error(err) => ("FirmX Update Check Failed", err.clone(), true),
                UpdateState::Idle | UpdateState::Checking => return,
            };

            let _ = t_evt_tx.send(WorkerEvent::UpdateStatus(state));
            if from_tray {
                tray.notify_with_icon(title, msg.clone(), is_err, crate::tray::NotifIcon::Update);
            }
            let _ = t_evt_tx.send(WorkerEvent::Toast {
                text: msg,
                is_error: is_err,
            });
            t_ctx.request_repaint();
        });

    if let Err(e) = spawned {
        in_flight.store(false, Ordering::SeqCst);
        let msg = format!("Couldn't start update check: {e}");
        let _ = evt_tx.send(WorkerEvent::UpdateStatus(UpdateState::Error(msg.clone())));
        let _ = evt_tx.send(WorkerEvent::Toast {
            text: msg,
            is_error: true,
        });
        ctx.request_repaint();
    }
}

fn launch_usb_fix_script_and_watch(
    evt_tx: Sender<WorkerEvent>,
    ctx: eframe::egui::Context,
) -> Result<(), String> {
    let script = locate_project_dir().join("fix_usb_disconnects.ps1");
    if !script.exists() {
        return Err(format!("Could not find {}", script.display()));
    }
    let escaped = script.to_string_lossy().replace('\'', "''");
    let ps_cmd = format!(
        "Start-Process powershell -Verb RunAs -Wait -ArgumentList '-ExecutionPolicy','Bypass','-File','{escaped}'"
    );
    std::thread::Builder::new()
        .name("ajazz-usb-fix".to_string())
        .spawn(move || {
            let status = Command::new("powershell")
                .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps_cmd])
                .creation_flags(CREATE_NO_WINDOW)
                .status();
            let diag = collect_diagnostics();
            let _ = evt_tx.send(WorkerEvent::Diagnostics(diag.clone()));
            let ok = diag.usb_sleep_count == 0 && !diag.usb_selective_suspend_on;
            let (msg, is_err) = match status {
                Ok(s) if s.success() && ok => (
                    "USB power saving disabled across all Ajazz interfaces & hubs.".to_string(),
                    false,
                ),
                Ok(_) if ok => (
                    "USB power saving verified OK.".to_string(),
                    false,
                ),
                Ok(_) => (
                    format!(
                        "USB check still found {} interface(s) with power saving enabled.",
                        diag.usb_sleep_count
                    ),
                    true,
                ),
                Err(e) => (format!("USB fix prompt could not finish: {e}"), true),
            };
            let _ = evt_tx.send(WorkerEvent::Toast {
                text: msg,
                is_error: is_err,
            });
            ctx.request_repaint();
        })
        .map_err(|e| format!("Couldn't start USB fix watcher: {e}"))?;
    Ok(())
}

fn collect_diagnostics() -> SystemDiagnostics {
    let mut diag = SystemDiagnostics {
        loaded: true,
        ..Default::default()
    };

    let ps_script = r#"
$hubIds = @(
  Get-PnpDevice -Class USB -Status OK -ErrorAction SilentlyContinue |
    Where-Object { $_.FriendlyName -match 'Hub' } |
    ForEach-Object { $_.InstanceId }
)
Get-CimInstance -Namespace root\wmi -ClassName MSPower_DeviceEnable -ErrorAction SilentlyContinue |
  Where-Object {
    $name = $_.InstanceName
    $_.Enable -eq $true -and (
      ($name -match 'VID_3554|ROOT_HUB') -or
      ($hubIds | Where-Object { $name.StartsWith($_, [System.StringComparison]::OrdinalIgnoreCase) })
    )
  } |
  ForEach-Object {
    if ($_.InstanceName -match '(VID_[0-9A-F]{4}&PID_[0-9A-F]{4}|ROOT_HUB\w*)') {
      "SLEEP:" + $Matches[1]
    } else {
      "SLEEP:" + $_.InstanceName
    }
  }
$q = powercfg /query SCHEME_CURRENT 2a737441-1930-4402-8d77-b2bebba308a3 48e6b7a6-50f5-4782-a5d4-53bb8f07e226 2>$null
foreach ($line in $q) {
  if ($line -match 'Current (AC|DC) Power Setting Index:\s*0x([0-9a-fA-F]+)') {
    if ([Convert]::ToInt32($Matches[2], 16) -ne 0) { "SUSPEND" }
  }
}
if (Get-Process -Name 'Mouse Drive Beta' -ErrorAction SilentlyContinue) { "OFFICIAL" }
"#;

    if let Ok(out) = Command::new("powershell")
        .args(["-NoProfile", "-Command", ps_script])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    {
        for line in String::from_utf8_lossy(&out.stdout).lines().map(str::trim) {
            if let Some(dev) = line.strip_prefix("SLEEP:") {
                diag.usb_sleep_count += 1;
                if !diag.usb_sleep_devices.contains(&dev.to_string()) {
                    diag.usb_sleep_devices.push(dev.to_string());
                }
            } else {
                match line {
                    "SUSPEND" => diag.usb_selective_suspend_on = true,
                    "OFFICIAL" => diag.official_driver_running = true,
                    _ => {}
                }
            }
        }
    }

    diag
}

/// Computes a smooth 1%-resolution battery estimate from the live cell millivolts
/// (`OP_READ_BATTERY` bytes 8..10) so the readout doesn't get stuck or drop in
/// chunky 5% firmware steps (`95%` -> `100%` -> `95%`).
#[cfg(test)]
pub fn estimate_battery_pct(fw_pct: u8, mv: u16, charging: bool) -> u8 {
    estimate_battery_pct_with_relaxation(fw_pct, mv, charging, None)
}

/// Estimates battery percentage from cell voltage calibrated for an upgraded
/// 2000 mAh 1S Li-ion/LiPo cell (low internal resistance: ~15-20 mV CC charge
/// rise at ~0.18C tapering to ~8 mV in CV, and gentle ~12 mV post-unplug decay).
#[cfg(test)]
pub fn estimate_battery_pct_with_relaxation(
    fw_pct: u8,
    mv: u16,
    charging: bool,
    secs_since_unplug: Option<f32>,
) -> u8 {
    estimate_battery_pct_with_calibration(fw_pct, mv, charging, secs_since_unplug, None)
}

pub fn estimate_battery_pct_with_calibration(
    fw_pct: u8,
    mv: u16,
    charging: bool,
    secs_since_unplug: Option<f32>,
    learned_full_mv: Option<u16>,
) -> u8 {
    if mv == 0 {
        return fw_pct.min(100);
    }
    // Scale upper curve end dynamically from auto-calibrated full-charge voltage (when learned on USB-C)
    let full_mv = learned_full_mv
        .map(|v| v.clamp(4115, 4220))
        .unwrap_or(4155);
    let full_shift = full_mv as i32 - 4155;

    // While the AJ139 Pro charging IC asserts `charging == true`, the mouse LED stays solid red
    // throughout CC & CV taper saturation (especially noticeable on an upgraded 2000 mAh cell).
    // Never falsely report 100% until the hardware finishes CV termination and drops `charging`.
    if !charging && fw_pct == 100 && mv >= (4115_i32 + full_shift / 2).clamp(4090, 4195) as u16 {
        return 100;
    }

    let ocv_mv = if charging {
        // Real CC/CV terminal voltage rise: ~20 mV during CC (<=4050 mV), rising smoothly
        // to ~55 mV at 4210 mV in CV taper where voltage sits high before SoC hits 100%.
        let offset = if mv <= 4050 {
            20.0
        } else if mv <= 4130 {
            20.0 + ((mv - 4050) as f32 / 80.0) * 2.0
        } else if mv >= 4210 {
            55.0
        } else {
            22.0 + ((mv - 4130) as f32 / 80.0) * 33.0
        };
        mv.saturating_sub(offset.round() as u16)
    } else if let Some(secs) = secs_since_unplug.filter(|&s| s < 35.0) {
        let cv_scale = if mv >= 4100 { 0.5 } else { 1.0 };
        let relax = (12.0 * (1.0 - (secs / 35.0).clamp(0.0, 1.0)) * cv_scale).round() as u16;
        mv.saturating_sub(relax)
    } else {
        mv
    };

    let curve: [(u16, u8); 14] = [
        (3350, 0),
        (3500, 5),
        (3600, 10),
        (3690, 20),
        (3740, 30),
        (3775, 40),
        (3810, 50),
        (3860, 60),
        (3920, 70),
        (3985, 80),
        (4055, 90),
        ((4097_i32 + full_shift / 3).clamp(4075, 4140) as u16, 95),
        ((4135_i32 + (full_shift * 2) / 3).clamp(4100, 4195) as u16, 99),
        (full_mv, 100),
    ];

    let pct = if ocv_mv <= curve[0].0 {
        0
    } else if ocv_mv >= curve[curve.len() - 1].0 {
        100
    } else {
        let mut out = fw_pct.min(100);
        for w in curve.windows(2) {
            let (v0, p0) = w[0];
            let (v1, p1) = w[1];
            if ocv_mv >= v0 && ocv_mv <= v1 {
                let frac = (ocv_mv - v0) as f32 / (v1 - v0).max(1) as f32;
                out = (p0 as f32 + frac * (p1 - p0) as f32).round().clamp(0.0, 100.0) as u8;
                break;
            }
        }
        out
    };
    if charging {
        pct.min(99)
    } else {
        pct
    }
}

fn now_hms() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        % 86_400;
    format!("{:02}:{:02}:{:02}", secs / 3600, (secs % 3600) / 60, secs % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voltage_battery_curve_is_smooth_and_monotonic() {
        // Observed live readings from user's upgraded 2000 mAh cell
        assert_eq!(estimate_battery_pct(95, 4097, false), 95);
        assert_eq!(estimate_battery_pct(95, 4113, true), 94);
        assert_eq!(estimate_battery_pct(100, 4135, false), 100);
        // Active CV charging keeps readout capped at 99% while the physical mouse LED is still red
        assert_eq!(estimate_battery_pct(100, 4180, true), 99);
        assert_eq!(estimate_battery_pct(100, 4210, true), 99);
        assert_eq!(estimate_battery_pct(20, 3690, false), 20);
        assert_eq!(estimate_battery_pct(95, 0, false), 95);

        // 76% resting (~3959 mV) plugged in (+~20 mV rise on low-IR 2000 mAh cell) stays at 76%
        let resting_76 = estimate_battery_pct(75, 3959, false);
        let charging_76 = estimate_battery_pct(75, 3979, true);
        let unplug_76 = estimate_battery_pct_with_relaxation(75, 3971, false, Some(2.0));
        assert_eq!(resting_76, 76);
        assert_eq!(charging_76, 76);
        assert_eq!(unplug_76, 76);
    }

    #[test]
    fn parse_sys_regs_poll_extracts_rate_count_and_active_safely() {
        // 500 Hz (0x02, chk 0x53), 4 stages (0x04, chk 0x51), active index 2 (0x02, chk 0x53)
        let bytes = [0x02, 0x53, 0x04, 0x51, 0x02, 0x53];
        assert_eq!(
            parse_sys_regs_poll(&bytes),
            Some((Some(500), Some(4), Some(2)))
        );
        // 4000 Hz (0x20, chk 0x35), bad count checksum, valid active 0
        let partial = [0x20, 0x35, 0x04, 0x00, 0x00, 0x55];
        assert_eq!(
            parse_sys_regs_poll(&partial),
            Some((Some(4000), None, Some(0)))
        );
        // All corrupt -> None
        assert_eq!(parse_sys_regs_poll(&[0xFF, 0xFF, 0x00, 0x00, 0xAA, 0xAA]), None);
        // Invalid polling code with valid checksum -> ignored
        let bogus = [0x03, 0x52, 0x02, 0x53, 0x01, 0x54];
        assert_eq!(
            parse_sys_regs_poll(&bogus),
            Some((None, Some(2), Some(1)))
        );
    }

    #[test]
    fn polling_profiles_separate_4k_1k_and_wired() {
        let mut s = AppSettings::default();
        // First connect on 4K saves 2000 Hz without rewriting hardware
        let r1 = resolve_profile_polling_hz(&mut s, ConnectionKind::Dongle4K, None, 2000);
        assert_eq!(r1.unwrap().0, 2000);
        assert_eq!(s.polling_hz_4k, Some(2000));
        // Switch to Wired -> applies highest wired profile (1000 Hz)
        let r2 = resolve_profile_polling_hz(
            &mut s,
            ConnectionKind::Wired,
            Some(ConnectionKind::Dongle4K),
            2000,
        );
        assert_eq!(r2.unwrap().0, 1000);
        // Switch back to 4K -> restores saved 2000 Hz
        let r3 = resolve_profile_polling_hz(
            &mut s,
            ConnectionKind::Dongle4K,
            Some(ConnectionKind::Wired),
            1000,
        );
        assert_eq!(r3.unwrap().0, 2000);
        // Switch to 1K -> caps at 1000 Hz
        let r4 = resolve_profile_polling_hz(
            &mut s,
            ConnectionKind::Dongle1K,
            Some(ConnectionKind::Dongle4K),
            2000,
        );
        assert_eq!(r4.unwrap().0, 1000);
        // Fresh PC reboot (prev_conn = None) while mouse woke at 1000 Hz -> restores saved 2000 Hz!
        let r5 = resolve_profile_polling_hz(&mut s, ConnectionKind::Dongle4K, None, 1000);
        assert_eq!(r5.unwrap().0, 2000);
    }

    #[test]
    fn blink_dimming_scales_rgb_only_in_flicker_mode() {
        let base = [255, 100, 0];
        assert_eq!(effective_stage_color(base, DpiLedMode::Fixed, 50), base);
        assert_eq!(effective_stage_color(base, DpiLedMode::Off, 0), base);
        assert_eq!(effective_stage_color(base, DpiLedMode::Flicker, 255), base);
        // 25% (raw 64/255) must match Solid 0x004E linear PWM duty cycle 1:1
        let dim = effective_stage_color(base, DpiLedMode::Flicker, 64);
        assert_eq!(dim, [64, 25, 0]);
        assert_eq!(effective_stage_color(base, DpiLedMode::Flicker, 0), [0, 0, 0]);
        // Non-zero tiny brightness stays visible (at least 1 on dominant channel)
        assert_eq!(effective_stage_color([100, 0, 0], DpiLedMode::Flicker, 1), [1, 0, 0]);
    }

    #[test]
    fn battery_tier_indices_and_defaults_are_valid() {
        assert_eq!(battery_tier_index(100), 0);
        assert_eq!(battery_tier_index(61), 0);
        assert_eq!(battery_tier_index(60), 1);
        assert_eq!(battery_tier_index(31), 1);
        assert_eq!(battery_tier_index(30), 2);
        assert_eq!(battery_tier_index(1), 2);
        assert_eq!(battery_tier_index(0), 2);
        // Default colors are green (high), amber (mid), red (low)
        assert!(DEFAULT_BATTERY_TIER_COLORS[0][1] > DEFAULT_BATTERY_TIER_COLORS[0][0]);
        assert!(DEFAULT_BATTERY_TIER_COLORS[1][0] > DEFAULT_BATTERY_TIER_COLORS[1][2]);
        assert!(DEFAULT_BATTERY_TIER_COLORS[2][0] > DEFAULT_BATTERY_TIER_COLORS[2][1]);
    }

    #[test]
    fn semver_comparison_handles_prefixes_multi_digit_and_prerelease() {
        assert_eq!(parse_semver("v1.0.0"), Some((1, 0, 0, None)));
        assert_eq!(parse_semver("1.2.10"), Some((1, 2, 10, None)));
        assert_eq!(parse_semver("V2.0"), Some((2, 0, 0, None)));
        assert_eq!(
            parse_semver("v1.1.0-beta.1"),
            Some((1, 1, 0, Some("beta.1".to_string())))
        );
        assert_eq!(parse_semver("not-a-version"), None);

        assert!(!is_newer_version("v1.0.0", "v1.0.0"));
        assert!(!is_newer_version("v1.0.2", "v1.0.1"));
        assert!(is_newer_version("v1.0.2", "v1.0.10"));
        assert!(is_newer_version("v1.0.9", "v1.1.0"));
        assert!(is_newer_version("v1.9.9", "v2.0.0"));
        assert!(is_newer_version("v1.1.0-beta.1", "v1.1.0"));
        assert!(!is_newer_version("v1.1.0", "v1.1.0-beta.1"));
        assert!(is_newer_version("v1.1.0-alpha.1", "v1.1.0-beta.1"));
        assert!(is_newer_version("v1.1.0-beta.2", "v1.1.0-beta.10"));
        assert!(!is_newer_version("v1.1.0-beta.10", "v1.1.0-beta.2"));
    }

    #[test]
    fn parse_release_response_handles_all_github_states() {
        assert_eq!(
            parse_release_response(404, "{}", "v1.0.0"),
            UpdateState::NoReleases
        );
        assert!(matches!(
            parse_release_response(403, "{}", "v1.0.0"),
            UpdateState::Error(_)
        ));
        let same_json = r#"{"tag_name":"v1.0.0","html_url":"https://github.com/robroid/FirmX/releases/tag/v1.0.0","assets":[]}"#;
        assert_eq!(
            parse_release_response(200, same_json, "v1.0.0"),
            UpdateState::UpToDate {
                latest: "v1.0.0".to_string()
            }
        );
        let newer_json = r#"{
            "tag_name": "v1.2.0",
            "name": "FirmX v1.2.0",
            "html_url": "https://github.com/robroid/FirmX/releases/tag/v1.2.0",
            "assets": [{"name": "FirmX-Setup-v1.2.0.exe"}]
        }"#;
        assert_eq!(
            parse_release_response(200, newer_json, "v1.0.0"),
            UpdateState::Available {
                latest: "v1.2.0".to_string(),
                name: "FirmX v1.2.0".to_string(),
                url: "https://github.com/robroid/FirmX/releases/tag/v1.2.0".to_string(),
                asset_name: Some("FirmX-Setup-v1.2.0.exe".to_string()),
            }
        );
        let bad_url_json = r#"{"tag_name":"v2.0.0","html_url":"https://evil.example/x"}"#;
        assert_eq!(
            parse_release_response(200, bad_url_json, "v1.0.0"),
            UpdateState::Available {
                latest: "v2.0.0".to_string(),
                name: "v2.0.0".to_string(),
                url: "https://github.com/robroid/FirmX/releases/latest".to_string(),
                asset_name: None,
            }
        );
    }
}
