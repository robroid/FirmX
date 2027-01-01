//! Native Windows system tray (taskbar notification area) icon rendered with
//! dynamic crisp battery percentage digits, hover tooltip with exact voltage,
//! right-click menu, single-instance wakeup, and HKCU startup registration.

use core::ffi::c_void;
use std::collections::VecDeque;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, BOOL, ERROR_ALREADY_EXISTS, ERROR_SUCCESS, FALSE, HANDLE, HWND,
    LPARAM, LRESULT, POINT, RECT, TRUE, WPARAM,
};
use windows_sys::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR,
    DWMWA_USE_IMMERSIVE_DARK_MODE,
};
use windows_sys::Win32::Graphics::Gdi::{
    AddFontMemResourceEx, CreateBitmap, CreateCompatibleDC, CreateDIBSection, CreateFontW,
    CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, GdiFlush, SelectObject, SetBkMode,
    SetTextColor, ANTIALIASED_QUALITY, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CLIP_DEFAULT_PRECIS,
    DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_TOP,
    FW_BOLD, FW_SEMIBOLD, HBITMAP, OUT_TT_PRECIS, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_DWORD, REG_SZ,
};
use windows_sys::Win32::System::Threading::{CreateMutexW, GetCurrentProcessId};
use windows_sys::Win32::UI::Input::{
    GetRawInputData, RegisterRawInputDevices, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER,
    RIDEV_INPUTSINK, RID_INPUT, RIM_TYPEMOUSE,
};
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIIF_WARNING, NIM_ADD,
    NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
};
use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, AppendMenuW, BringWindowToTop, CreateIconIndirect, CreatePopupMenu,
    CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW,
    EnumWindows, FindWindowW, GetCursorPos, GetForegroundWindow, GetMessageW, GetSystemMetrics,
    GetWindowLongPtrW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, IsZoomed, KillTimer,
    LoadImageW, PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW,
    SendMessageW, SetClassLongPtrW, SetForegroundWindow, SetMenuDefaultItem,
    SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow, SystemParametersInfoW, TrackPopupMenu,
    TranslateMessage, ASFW_ANY, GCLP_HBRBACKGROUND, GWLP_USERDATA, HICON, HWND_NOTOPMOST,
    HWND_TOPMOST, ICONINFO, ICON_BIG, ICON_SMALL, IMAGE_ICON, LR_DEFAULTCOLOR, MF_CHECKED,
    MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG, SM_CXICON, SM_CXSMICON,
    SPIF_SENDCHANGE, SPIF_UPDATEINIFILE, SPI_GETMOUSE, SPI_GETMOUSESPEED, SPI_SETMOUSE,
    SPI_SETMOUSESPEED, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_HIDE, SW_RESTORE, SW_SHOW,
    SW_SHOWMAXIMIZED, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP, WM_DESTROY, WM_INPUT,
    WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_MBUTTONUP, WM_NULL, WM_RBUTTONUP, WM_SETICON, WM_TIMER,
    WNDCLASSW, WS_POPUP,
};

static MONO_EPOCH: OnceLock<Instant> = OnceLock::new();
static LAST_MOUSE_INPUT_MS: AtomicU64 = AtomicU64::new(0);
static POLL_METER_ACTIVE: AtomicBool = AtomicBool::new(false);
static AUTOSTART_DIRTY: AtomicBool = AtomicBool::new(false);

pub fn take_autostart_dirty() -> bool {
    AUTOSTART_DIRTY.swap(false, Ordering::Relaxed)
}
static POLL_PEAK_HZ: AtomicU32 = AtomicU32::new(0);
static POLL_TIMESTAMPS_US: OnceLock<Mutex<VecDeque<u64>>> = OnceLock::new();

fn mono_now_us() -> u64 {
    let origin = MONO_EPOCH.get_or_init(Instant::now);
    origin.elapsed().as_micros().max(1) as u64
}

fn mono_now_ms() -> u64 {
    (mono_now_us() / 1000).max(1)
}

#[derive(Debug, Clone, Copy, Default)]
pub struct PollingRateStats {
    pub current_hz: u32,
    pub peak_hz: u32,
    pub avg_interval_ms: f32,
}

pub fn set_polling_meter_active(active: bool) {
    if active {
        reset_polling_meter();
    }
    POLL_METER_ACTIVE.store(active, Ordering::Relaxed);
}

pub fn reset_polling_meter() {
    POLL_PEAK_HZ.store(0, Ordering::Relaxed);
    if let Some(buf) = POLL_TIMESTAMPS_US.get() {
        if let Ok(mut q) = buf.lock() {
            q.clear();
        }
    }
}

/// Computes live hardware polling rate directly from high-frequency Win32 `WM_INPUT`
/// timestamps (unaffected by UI frame rate / monitor refresh rate).
pub fn read_polling_rate_stats() -> PollingRateStats {
    let peak = POLL_PEAK_HZ.load(Ordering::Relaxed);
    let Some(buf) = POLL_TIMESTAMPS_US.get() else {
        return PollingRateStats {
            peak_hz: peak,
            ..Default::default()
        };
    };
    let Ok(mut q) = buf.lock() else {
        return PollingRateStats {
            peak_hz: peak,
            ..Default::default()
        };
    };

    let now = mono_now_us();
    while let Some(&front) = q.front() {
        if now.saturating_sub(front) > 500_000 {
            q.pop_front();
        } else {
            break;
        }
    }

    let Some(&newest) = q.back() else {
        return PollingRateStats {
            peak_hz: peak,
            ..Default::default()
        };
    };
    if now.saturating_sub(newest) > 220_000 {
        return PollingRateStats {
            peak_hz: peak,
            ..Default::default()
        };
    }

    // Walk back through the active contiguous movement burst (max 300 ms window, gap <= 25 ms)
    let mut prev = newest;
    let mut oldest = newest;
    let mut count = 1usize;
    for &ts in q.iter().rev().skip(1) {
        if newest.saturating_sub(ts) > 300_000 || prev.saturating_sub(ts) > 25_000 {
            break;
        }
        oldest = ts;
        prev = ts;
        count += 1;
    }

    let span_us = newest.saturating_sub(oldest);
    if count < 10 || span_us < 40_000 {
        return PollingRateStats {
            peak_hz: peak,
            ..Default::default()
        };
    }

    let hz = (((count - 1) as f64) * 1_000_000.0 / (span_us as f64)).round() as u32;
    let mut new_peak = peak;
    if count >= 20 && span_us >= 120_000 && hz > peak {
        POLL_PEAK_HZ.store(hz, Ordering::Relaxed);
        new_peak = hz;
    }

    PollingRateStats {
        current_hz: hz,
        peak_hz: new_peak,
        avg_interval_ms: if hz > 0 { 1000.0 / hz as f32 } else { 0.0 },
    }
}

/// Returns how many milliseconds have elapsed since the last physical mouse
/// move, click, or scroll event (including inside raw-input fullscreen games).
pub fn ms_since_last_mouse_input() -> u64 {
    let last = LAST_MOUSE_INPUT_MS.load(Ordering::Relaxed);
    if last == 0 {
        return u64::MAX;
    }
    mono_now_ms().saturating_sub(last)
}

unsafe fn register_mouse_raw_input(hwnd: HWND) {
    let _ = MONO_EPOCH.get_or_init(Instant::now);
    let rid = RAWINPUTDEVICE {
        usUsagePage: 0x01, // Generic Desktop Controls
        usUsage: 0x02,     // Mouse
        dwFlags: RIDEV_INPUTSINK,
        hwndTarget: hwnd,
    };
    RegisterRawInputDevices(&rid, 1, size_of::<RAWINPUTDEVICE>() as u32);
}

unsafe fn record_if_real_mouse_activity(lparam: LPARAM) {
    let mut raw: RAWINPUT = zeroed();
    let mut size = size_of::<RAWINPUT>() as u32;
    let got = GetRawInputData(
        lparam as HRAWINPUT,
        RID_INPUT,
        &mut raw as *mut RAWINPUT as *mut c_void,
        &mut size,
        size_of::<RAWINPUTHEADER>() as u32,
    );
    if got != u32::MAX && raw.header.dwType == RIM_TYPEMOUSE {
        let m = raw.data.mouse;
        let moved = m.lLastX != 0 || m.lLastY != 0;
        if moved || m.Anonymous.Anonymous.usButtonFlags != 0 {
            let now_us = mono_now_us();
            LAST_MOUSE_INPUT_MS.store((now_us / 1000).max(1), Ordering::Relaxed);
            if moved && POLL_METER_ACTIVE.load(Ordering::Relaxed) {
                let q_mutex =
                    POLL_TIMESTAMPS_US.get_or_init(|| Mutex::new(VecDeque::with_capacity(4096)));
                if let Ok(mut q) = q_mutex.try_lock() {
                    if q.len() >= 4096 {
                        q.pop_front();
                    }
                    q.push_back(now_us);
                }
            }
        }
    }
}

pub const APP_WINDOW_TITLE: &str = "FirmX";
pub const APP_VERSION: &str = concat!("v", env!("CARGO_PKG_VERSION"));
pub const APP_USER_MODEL_ID: &str = "FirmX.App";
const TRAY_CLASS_NAME: &str = "FirmXTrayHostClass";
const RUN_SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_VALUE_NAME: &str = "FirmX";
const LEGACY_RUN_VALUE_NAME: &str = "AjazzAJ139Pro4K";
const MUTEX_NAME: &str = "Local\\FirmXDriverSingleInstance";

const WM_TRAY_CALLBACK: u32 = WM_APP + 1;
const WM_TRAY_UPDATE: u32 = WM_APP + 2;
const WM_TRAY_EXIT: u32 = WM_APP + 3;
const WM_TRAY_NOTIFY: u32 = WM_APP + 4;
const WM_TRAY_SHOW: u32 = WM_APP + 5;
const WM_ROBX_TRAY_CALLBACK: u32 = WM_APP + 6;
const WM_ROBX_TRAY_UPDATE: u32 = WM_APP + 7;
const WM_TRAY_HOTKEYS: u32 = WM_APP + 8;
const TRAY_ANIM_TIMER_ID: usize = 1;
const ROBX_TRAY_ANIM_TIMER_ID: usize = 2;

const WM_HOTKEY_MSG: u32 = 0x0312;
const WM_CLOSE_MSG: u32 = 0x0010;
const WM_QUERYENDSESSION_MSG: u32 = 0x0011;
const WM_ENDSESSION_MSG: u32 = 0x0016;
static END_SESSION_QUIT_SENT: AtomicBool = AtomicBool::new(false);
const NIIF_USER_ICON: u32 = 0x0000_0004;
const NIIF_LARGE_ICON_FLAG: u32 = 0x0000_0020;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NotifIcon {
    #[default]
    FirmX,
    LowBattery,
    Rob3D,
    MicOn,
    MicMuted,
    Update,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HotkeyConflict {
    /// Two FirmX actions share the exact same shortcut.
    Duplicate(String),
    /// Known Windows 10/11 system-reserved combination.
    Win11Reserved,
    /// `RegisterHotKey` failed because another running app owns this combo.
    TakenByApp,
}

extern "system" {
    fn RegisterHotKey(hwnd: HWND, id: i32, fs_modifiers: u32, vk: u32) -> BOOL;
    fn UnregisterHotKey(hwnd: HWND, id: i32) -> BOOL;
    fn LoadLibraryA(lp_lib_file_name: *const u8) -> *mut core::ffi::c_void;
    fn GetProcAddress(
        h_module: *mut core::ffi::c_void,
        lp_proc_name: *const u8,
    ) -> *mut core::ffi::c_void;
}

/// Enables native Windows 10 (1903+) / Windows 11 dark-mode Win32 tray context menus
/// via `uxtheme.dll` ordinals 135 (`SetPreferredAppMode`), 133 (`AllowDarkModeForWindow`),
/// and 136 (`FlushMenuThemes`). Safely no-ops on older Windows builds.
unsafe fn enable_dark_tray_menus(hwnd: HWND) {
    let h_ux = LoadLibraryA(b"uxtheme.dll\0".as_ptr());
    if h_ux.is_null() {
        return;
    }
    let p_pref = GetProcAddress(h_ux, 135usize as *const u8);
    if !p_pref.is_null() {
        let set_preferred_app_mode: extern "system" fn(i32) -> i32 =
            core::mem::transmute(p_pref);
        // 2 = ForceDark so tray menus always match FirmX's obsidian aesthetic
        set_preferred_app_mode(2);
    }
    if !hwnd.is_null() {
        let p_allow = GetProcAddress(h_ux, 133usize as *const u8);
        if !p_allow.is_null() {
            let allow_dark_mode_for_window: extern "system" fn(HWND, i32) -> i32 =
                core::mem::transmute(p_allow);
            allow_dark_mode_for_window(hwnd, 1);
        }
    }
    let p_flush = GetProcAddress(h_ux, 136usize as *const u8);
    if !p_flush.is_null() {
        let flush_menu_themes: extern "system" fn() = core::mem::transmute(p_flush);
        flush_menu_themes();
    }
}

#[link(name = "shell32")]
extern "system" {
    fn SetCurrentProcessExplicitAppUserModelID(app_id: *const u16) -> i32;
}

fn find_app_icon_ico_path() -> Option<std::path::PathBuf> {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let direct = dir.join("assets").join("app_icon.ico");
            if direct.exists() {
                return Some(direct);
            }
        }
        for anc in exe.ancestors().skip(1).take(3) {
            let cand = anc.join("assets").join("app_icon.ico");
            if cand.exists() {
                return Some(cand);
            }
        }
        if exe.exists() {
            return Some(exe);
        }
    }
    None
}

/// Registers an explicit Windows `AppUserModelID` (`FirmX.App`) and HKCU icon metadata so
/// Windows 10/11 toast notifications display the crisp FirmX logo in the small top-left header
/// as well as the large body icon across all FirmX notifications.
pub fn init_windows_app_identity() {
    let aumid_w = wide(APP_USER_MODEL_ID);
    unsafe {
        let _ = SetCurrentProcessExplicitAppUserModelID(aumid_w.as_ptr());

        let subkey = wide(&format!("Software\\Classes\\AppUserModelId\\{APP_USER_MODEL_ID}"));
        let mut hkey: HKEY = null_mut();
        let rc = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            null(),
            0,
            KEY_SET_VALUE,
            null(),
            &mut hkey,
            null_mut(),
        );
        if rc == ERROR_SUCCESS && !hkey.is_null() {
            let name_val = wide("DisplayName");
            let name_data = wide("FirmX");
            let _ = RegSetValueExW(
                hkey,
                name_val.as_ptr(),
                0,
                REG_SZ,
                name_data.as_ptr() as *const u8,
                (name_data.len() * 2) as u32,
            );
            if let Some(ico) = find_app_icon_ico_path() {
                let uri_val = wide("IconUri");
                let uri_data = wide(&ico.to_string_lossy());
                let _ = RegSetValueExW(
                    hkey,
                    uri_val.as_ptr(),
                    0,
                    REG_SZ,
                    uri_data.as_ptr() as *const u8,
                    (uri_data.len() * 2) as u32,
                );
            }
            let bg_val = wide("IconBackgroundColor");
            let bg_data = wide("FF060607");
            let _ = RegSetValueExW(
                hkey,
                bg_val.as_ptr(),
                0,
                REG_SZ,
                bg_data.as_ptr() as *const u8,
                (bg_data.len() * 2) as u32,
            );
            let show_val = wide("ShowInSettings");
            let show_on: u32 = 1;
            let _ = RegSetValueExW(
                hkey,
                show_val.as_ptr(),
                0,
                REG_DWORD,
                &show_on as *const u32 as *const u8,
                size_of::<u32>() as u32,
            );
            RegCloseKey(hkey);
        }
    }
}

unsafe fn set_win_hotkeys(
    hwnd: HWND,
    enabled: bool,
    bindings: &std::collections::BTreeMap<String, crate::audio_dsp::HotkeyBinding>,
) -> std::collections::BTreeMap<String, HotkeyConflict> {
    for spec in crate::audio_dsp::HOTKEY_SPECS {
        UnregisterHotKey(hwnd, spec.id);
    }
    let mut conflicts = std::collections::BTreeMap::new();
    // Detect duplicates within FirmX itself regardless of enabled toggle
    let mut seen: std::collections::HashMap<(u32, u32), (String, String)> =
        std::collections::HashMap::new();
    let mut dup_keys = std::collections::HashSet::new();
    for spec in crate::audio_dsp::HOTKEY_SPECS {
        let b = bindings.get(spec.key).copied().unwrap_or(spec.default);
        let sig = (b.win32_mods(), b.vk);
        if let Some((prev_key, prev_lbl)) = seen.get(&sig) {
            dup_keys.insert(spec.key.to_string());
            dup_keys.insert(prev_key.clone());
            conflicts.insert(
                spec.key.to_string(),
                HotkeyConflict::Duplicate(prev_lbl.clone()),
            );
            conflicts
                .entry(prev_key.clone())
                .or_insert_with(|| HotkeyConflict::Duplicate(spec.label.to_string()));
        } else {
            seen.insert(sig, (spec.key.to_string(), spec.label.to_string()));
        }
    }
    for spec in crate::audio_dsp::HOTKEY_SPECS {
        let b = bindings.get(spec.key).copied().unwrap_or(spec.default);
        if dup_keys.contains(spec.key) {
            continue;
        }
        if b.is_win11_reserved() {
            conflicts.insert(spec.key.to_string(), HotkeyConflict::Win11Reserved);
            continue;
        }
        if enabled {
            if RegisterHotKey(hwnd, spec.id, b.win32_mods(), b.vk) == 0 {
                conflicts.insert(spec.key.to_string(), HotkeyConflict::TakenByApp);
            }
        }
    }
    conflicts
}

pub(crate) const ICON_HINT_LUT: [u8; 16] = [
    0x02, 0x0F, 0x66, 0x3E, 0x4F, 0x07, 0x74, 0x90, 0x08, 0x02, 0x03, 0xB8, 0x29, 0x7C, 0x83, 0x86,
];

const IDM_HEADER: usize = 1003;
const IDM_LED_SOLID: usize = 1012;
const IDM_LED_OFF: usize = 1013;
const IDM_LED_BATTERY: usize = 1014;
const IDM_LED_FOLLOW_DPI: usize = 1015;
const IDM_AUTOSTART: usize = 1018;
const IDM_REFRESH: usize = 1020;
const IDM_CHECK_UPDATES: usize = 1021;
const IDM_MOUSE_OPEN: usize = 1023;
const IDM_MOUSE_REFRESH: usize = 1024;
const IDM_MOUSE_LED_SEC_HDR: usize = 1030;
const IDM_MOUSE_LED_SOLID: usize = 1031;
const IDM_MOUSE_LED_BLINK: usize = 1032;
const IDM_MOUSE_LED_OFF: usize = 1033;
const IDM_MOUSE_DPI_BASE: usize = 1300;
const IDM_MOUSE_POLL_BASE: usize = 1320;
const IDM_MOUSE_SEC_HDR: usize = 1340;
const IDM_ROBX_OPEN: usize = 1101;
const IDM_ROBX_MASTER: usize = 1102;
const IDM_ROBX_EQ: usize = 1103;
const IDM_ROBX_SURROUND: usize = 1104;
const IDM_ROBX_MIXER: usize = 1105;
const IDM_ROBX_MUTE: usize = 1106;
const IDM_ROBX_ENG_ROBX: usize = 1107;
const IDM_ROBX_ENG_BOOM: usize = 1108;
const IDM_ROBX_MIC_MUTE: usize = 1109;
const IDM_ROBX_SEC_HDR: usize = 1190;
const IDM_ROBX_OUT_BASE: usize = 1201;
const IDM_ROBX_SURR_BASE: usize = 1260;
const IDM_ROBX_PROF_BASE: usize = 1400;
const IDM_QUIT: usize = 1099;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TrayView {
    pub receiver_connected: bool,
    pub has_receiver_led: bool,
    pub mouse_online: bool,
    pub battery_pct: Option<u8>,
    pub battery_mv: Option<u16>,
    pub charging: bool,
    pub battery_updating: bool,
    pub dongle_led_on: bool,
    pub dongle_battery_mode: bool,
    pub dongle_follow_dpi: bool,
    /// `0 = Off`, `1 = Solid (Fixed)`, `2 = Blink (Flicker)`
    pub mouse_led_mode: u8,
    pub dpi_active: u8,
    /// `(label, is_active)` for each enabled DPI stage
    pub dpi_stages: Vec<(String, bool)>,
    pub polling_hz: u16,
    pub supports_4k_polling: bool,
    pub low_battery_alert: bool,
    pub headset_connected: bool,
    pub headset_vol_pct: u8,
    pub headset_muted: bool,
    pub headset_battery_pct: Option<u8>,
    pub headset_charging: bool,
    pub headset_mode: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RobxTrayView {
    pub apo_ready: bool,
    pub has_output: bool,
    pub master_enabled: bool,
    pub engine_is_robx: bool,
    pub eq_enabled: bool,
    pub surround_label: String,
    pub active_profile: String,
    pub output_name: String,
    pub vol_pct: u8,
    pub muted: bool,
    pub has_mic: bool,
    pub mic_muted: bool,
    pub is_auto_output: bool,
    /// `(device_id, friendly_name, is_selected)`
    pub output_devices: Vec<(String, String, bool)>,
    /// `(profile_name, is_active)`
    pub eq_profiles: Vec<(String, bool)>,
}

#[derive(Debug, Clone)]
pub enum TrayAction {
    ShowWindow,
    OpenMouse,
    OpenRobX,
    OpenRobXTab(u8),
    SetDongleLedOn(bool),
    SetDongleModeSolid,
    SetDongleModeFollowDpi(bool),
    SetDongleModeBattery,
    SetMouseLedMode(u8),
    SetMouseDpiStage(u8),
    SetMousePollingHz(u16),
    ToggleHeadsetMute,
    SetSurroundModeIdx(u8),
    HotkeyPressed { key: &'static str, notify: bool },
    SelectDspEngine(bool),
    SelectOutputDevice(Option<String>),
    SelectEqProfile(String),
    RefreshMouse,
    Refresh,
    CheckUpdates,
    Quit,
}

pub struct SingleInstanceGuard(HANDLE);

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

/// Ensures only one tray instance runs. If another instance is already alive,
/// signals its tray window to wake eframe + bring the window to the front, and returns `None`.
pub fn acquire_single_instance() -> Option<SingleInstanceGuard> {
    let name = wide(MUTEX_NAME);
    unsafe {
        let h = CreateMutexW(null(), FALSE, name.as_ptr());
        if h.is_null() {
            return Some(SingleInstanceGuard(null_mut()));
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            AllowSetForegroundWindow(ASFW_ANY);

            // Preferred path: wake the existing instance through its tray window so eframe
            // restores ViewportCommand::Visible(true), repaints, and raises cleanly.
            let tray_cls = wide(TRAY_CLASS_NAME);
            let tray_hwnd = FindWindowW(tray_cls.as_ptr(), null());
            if !tray_hwnd.is_null() {
                PostMessageW(tray_hwnd, WM_TRAY_SHOW, 0, 0);
            }

            // Fallback direct raise on the main window handle if already visible/minimized
            let title = wide(APP_WINDOW_TITLE);
            let existing = FindWindowW(null(), title.as_ptr());
            if !existing.is_null() {
                raise_window(existing);
            }

            CloseHandle(h);
            return None;
        }
        Some(SingleInstanceGuard(h))
    }
}

static DARK_BG_BRUSH: OnceLock<isize> = OnceLock::new();

unsafe fn raise_window(hwnd: HWND) {
    // Windows 11 ignores SetForegroundWindow when FirmX is open behind another app unless
    // the calling thread temporarily shares the foreground/target input queue.
    let _ = AllowSetForegroundWindow(ASFW_ANY);
    let fg_hwnd = GetForegroundWindow();
    let cur_tid = GetCurrentThreadId();
    let fg_tid = if !fg_hwnd.is_null() {
        GetWindowThreadProcessId(fg_hwnd, null_mut())
    } else {
        0
    };
    let target_tid = GetWindowThreadProcessId(hwnd, null_mut());
    let attach_fg = fg_tid != 0 && fg_tid != cur_tid;
    let attach_tgt = target_tid != 0 && target_tid != cur_tid && target_tid != fg_tid;
    if attach_fg {
        AttachThreadInput(cur_tid, fg_tid, 1);
    }
    if attach_tgt {
        AttachThreadInput(cur_tid, target_tid, 1);
    }

    if IsIconic(hwnd) != 0 {
        ShowWindow(hwnd, SW_RESTORE);
    } else if IsZoomed(hwnd) != 0 {
        ShowWindow(hwnd, SW_SHOWMAXIMIZED);
    } else {
        ShowWindow(hwnd, SW_SHOW);
    }
    SetWindowPos(
        hwnd,
        HWND_TOPMOST,
        0,
        0,
        0,
        0,
        SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
    );
    SetWindowPos(
        hwnd,
        HWND_NOTOPMOST,
        0,
        0,
        0,
        0,
        SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
    );
    BringWindowToTop(hwnd);
    SetForegroundWindow(hwnd);

    if attach_tgt {
        AttachThreadInput(cur_tid, target_tid, 0);
    }
    if attach_fg {
        AttachThreadInput(cur_tid, fg_tid, 0);
    }
}

pub fn is_own_window_minimized() -> bool {
    find_own_app_window().is_some_and(|hwnd| unsafe { IsIconic(hwnd) != 0 })
}

pub fn is_own_window_visible() -> bool {
    find_own_app_window()
        .is_some_and(|hwnd| unsafe { IsWindowVisible(hwnd) != 0 && IsIconic(hwnd) == 0 })
}

pub fn is_own_window_maximized() -> bool {
    find_own_app_window().is_some_and(|hwnd| unsafe { IsZoomed(hwnd) != 0 })
}

pub fn show_own_window() {
    if let Some(hwnd) = find_own_app_window() {
        unsafe {
            raise_window(hwnd);
        }
    }
}

/// Applies a seamless obsidian dark caption bar AND obsidian background brush
/// on Windows 10/11 to eliminate any white flash when showing, hiding, or resizing.
pub fn apply_dark_titlebar() -> bool {
    let Some(hwnd) = find_own_app_window() else {
        return false;
    };
    unsafe {
        let brush = *DARK_BG_BRUSH.get_or_init(|| CreateSolidBrush(0x00_07_06_06) as isize); // #060607
        if brush != 0 {
            SetClassLongPtrW(hwnd, GCLP_HBRBACKGROUND, brush);
        }
        let dark: BOOL = TRUE;
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            &dark as *const _ as *const c_void,
            size_of::<BOOL>() as u32,
        );
        // Win32 COLORREF is 0x00BBGGRR
        let caption: u32 = 0x00_0C_0A_0A; // #0A0A0C
        let border: u32 = 0x00_24_1F_1F;  // #1F1F24
        let text: u32 = 0x00_F5_F4_F4;    // #F4F4F5
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_CAPTION_COLOR as u32,
            &caption as *const _ as *const c_void,
            size_of::<u32>() as u32,
        );
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR as u32,
            &border as *const _ as *const c_void,
            size_of::<u32>() as u32,
        );
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_TEXT_COLOR as u32,
            &text as *const _ as *const c_void,
            size_of::<u32>() as u32,
        );
        // Bind exact native mipmaps from embedded app_icon.ico resource #1 to eliminate taskbar blur
        // Cache icon handles so repeated tray restores never leak USER/GDI resources.
        static APP_WINDOW_ICONS: OnceLock<(isize, isize)> = OnceLock::new();
        let (h_small, h_big) = *APP_WINDOW_ICONS.get_or_init(|| {
            let hinst = GetModuleHandleW(null());
            let sm_sz = GetSystemMetrics(SM_CXSMICON).clamp(16, 64);
            let big_sz = GetSystemMetrics(SM_CXICON).clamp(24, 128);
            let sm = LoadImageW(hinst, 1 as *const u16, IMAGE_ICON, sm_sz, sm_sz, LR_DEFAULTCOLOR);
            let bg = LoadImageW(hinst, 1 as *const u16, IMAGE_ICON, big_sz, big_sz, LR_DEFAULTCOLOR);
            (sm as isize, bg as isize)
        });
        if h_small != 0 {
            SendMessageW(hwnd, WM_SETICON, ICON_SMALL as usize, h_small);
        }
        if h_big != 0 {
            SendMessageW(hwnd, WM_SETICON, ICON_BIG as usize, h_big);
        }
    }
    true
}

pub fn hide_own_window() {
    if let Some(hwnd) = find_own_app_window() {
        unsafe {
            ShowWindow(hwnd, SW_HIDE);
        }
    }
}

fn find_own_app_window() -> Option<HWND> {
    struct Search {
        pid: u32,
        found: HWND,
    }
    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let state = &mut *(lparam as *mut Search);
        let mut wpid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut wpid);
        if wpid == state.pid {
            // Match our exact main window by title (FindWindowW checks all windows including hidden)
            let title = wide(APP_WINDOW_TITLE);
            let by_title = FindWindowW(null(), title.as_ptr());
            if by_title == hwnd {
                state.found = hwnd;
                return FALSE;
            }
        }
        TRUE
    }
    unsafe {
        let title = wide(APP_WINDOW_TITLE);
        let direct = FindWindowW(null(), title.as_ptr());
        if !direct.is_null() {
            let mut wpid = 0u32;
            GetWindowThreadProcessId(direct, &mut wpid);
            if wpid == GetCurrentProcessId() {
                return Some(direct);
            }
        }
        let mut search = Search {
            pid: GetCurrentProcessId(),
            found: null_mut(),
        };
        EnumWindows(Some(enum_proc), &mut search as *mut Search as LPARAM);
        if search.found.is_null() {
            None
        } else {
            Some(search.found)
        }
    }
}

pub fn is_autostart_enabled() -> bool {
    let subkey = wide(RUN_SUBKEY);
    let val = wide(RUN_VALUE_NAME);
    unsafe {
        let mut hkey: HKEY = null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut hkey) != ERROR_SUCCESS
        {
            return false;
        }
        let mut len = 0u32;
        let exists = RegQueryValueExW(hkey, val.as_ptr(), null(), null_mut(), null_mut(), &mut len)
            == ERROR_SUCCESS
            && len > 0;
        RegCloseKey(hkey);
        exists
    }
}

pub fn set_autostart_enabled(enabled: bool) -> Result<(), String> {
    let subkey = wide(RUN_SUBKEY);
    let val = wide(RUN_VALUE_NAME);
    unsafe {
        let mut hkey: HKEY = null_mut();
        let rc = RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_SET_VALUE, &mut hkey);
        if rc != ERROR_SUCCESS {
            return Err(format!("Could not open Windows startup registry key (error {rc})."));
        }
        let res = if enabled {
            let exe = std::env::current_exe()
                .map_err(|e| e.to_string())?
                .to_string_lossy()
                .to_string();
            let cmd = wide(&format!("\"{exe}\" --minimized"));
            let byte_len = (cmd.len() * 2) as u32;
            let wrc = RegSetValueExW(
                hkey,
                val.as_ptr(),
                0,
                REG_SZ,
                cmd.as_ptr() as *const u8,
                byte_len,
            );
            if wrc == ERROR_SUCCESS {
                let old_val = wide(LEGACY_RUN_VALUE_NAME);
                let _ = RegDeleteValueW(hkey, old_val.as_ptr());
                Ok(())
            } else {
                Err(format!("Could not save startup entry (error {wrc})."))
            }
        } else {
            let drc = RegDeleteValueW(hkey, val.as_ptr());
            if drc == ERROR_SUCCESS || drc == 2 {
                Ok(())
            } else {
                Err(format!("Could not remove startup entry (error {drc})."))
            }
        };
        RegCloseKey(hkey);
        res
    }
}

struct SharedTray {
    hwnd: isize,
    view: TrayView,
    robx_view: RobxTrayView,
    robx_peak_bits: std::sync::atomic::AtomicU32,
    pending_notif: Option<(String, String, bool, NotifIcon)>,
    hotkeys_enabled: bool,
    hotkey_bindings: std::collections::BTreeMap<String, crate::audio_dsp::HotkeyBinding>,
    hotkey_conflicts: std::collections::BTreeMap<String, HotkeyConflict>,
}

#[derive(Clone)]
pub struct TrayHandle {
    shared: Arc<Mutex<SharedTray>>,
}

impl TrayHandle {
    pub fn spawn<F>(on_action: F) -> Self
    where
        F: Fn(TrayAction) + Send + 'static,
    {
        let shared = Arc::new(Mutex::new(SharedTray {
            hwnd: 0,
            view: TrayView::default(),
            robx_view: RobxTrayView::default(),
            robx_peak_bits: std::sync::atomic::AtomicU32::new(0.0_f32.to_bits()),
            pending_notif: None,
            hotkeys_enabled: true,
            hotkey_bindings: crate::audio_dsp::default_hotkey_bindings(),
            hotkey_conflicts: std::collections::BTreeMap::new(),
        }));
        let thread_shared = Arc::clone(&shared);

        let _ = std::thread::Builder::new()
            .name("FirmX-tray".to_string())
            .spawn(move || run_tray_loop(thread_shared, Box::new(on_action)));

        Self { shared }
    }

    pub fn update_mouse(&self, update_fn: impl FnOnce(&mut TrayView)) {
        let hwnd = {
            let mut guard = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            let prev = guard.view.clone();
            update_fn(&mut guard.view);
            if guard.view == prev {
                return;
            }
            guard.hwnd
        };
        if hwnd != 0 {
            unsafe {
                PostMessageW(hwnd as HWND, WM_TRAY_UPDATE, 0, 0);
            }
        }
    }

    pub fn update_headset(
        &self,
        connected: bool,
        vol_pct: u8,
        muted: bool,
        battery_pct: Option<u8>,
        charging: bool,
        mode: &str,
    ) {
        let mode_s = mode.to_string();
        self.update_mouse(|v| {
            v.headset_connected = connected;
            v.headset_vol_pct = vol_pct;
            v.headset_muted = muted;
            v.headset_battery_pct = battery_pct;
            v.headset_charging = charging;
            v.headset_mode = mode_s;
        });
    }

    pub fn update_robx(&self, robx: RobxTrayView) {
        let hwnd = {
            let mut guard = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            if guard.robx_view == robx {
                return;
            }
            guard.robx_view = robx;
            guard.hwnd
        };
        if hwnd != 0 {
            unsafe {
                PostMessageW(hwnd as HWND, WM_ROBX_TRAY_UPDATE, 0, 0);
            }
        }
    }

    #[allow(dead_code)]
    pub fn update(&self, view: TrayView) {
        let hwnd = {
            let mut guard = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            if guard.view == view {
                return;
            }
            guard.view = view;
            guard.hwnd
        };
        if hwnd != 0 {
            unsafe {
                PostMessageW(hwnd as HWND, WM_TRAY_UPDATE, 0, 0);
            }
        }
    }

    pub fn set_robx_output_peak(&self, peak: f32) {
        if let Ok(guard) = self.shared.lock() {
            guard
                .robx_peak_bits
                .store(peak.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
        }
    }

    pub fn mouse_dongle_led_on(&self) -> bool {
        self.shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .view
            .dongle_led_on
    }

    pub fn notify_with_icon(
        &self,
        title: impl Into<String>,
        body: impl Into<String>,
        warning: bool,
        icon: NotifIcon,
    ) {
        self.push_notification(title, body, warning, icon);
    }

    pub fn set_hotkey_bindings(
        &self,
        enabled: bool,
        bindings: std::collections::BTreeMap<String, crate::audio_dsp::HotkeyBinding>,
    ) {
        let hwnd = {
            let mut guard = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            guard.hotkeys_enabled = enabled;
            guard.hotkey_bindings = bindings;
            guard.hwnd
        };
        if hwnd != 0 {
            unsafe {
                PostMessageW(hwnd as HWND, WM_TRAY_HOTKEYS, enabled as usize, 0);
            }
        }
    }

    pub fn hotkey_conflicts(&self) -> std::collections::BTreeMap<String, HotkeyConflict> {
        self.shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .hotkey_conflicts
            .clone()
    }

    fn push_notification(
        &self,
        title: impl Into<String>,
        body: impl Into<String>,
        warning: bool,
        icon: NotifIcon,
    ) {
        let hwnd = {
            let mut guard = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            guard.pending_notif = Some((title.into(), body.into(), warning, icon));
            guard.hwnd
        };
        if hwnd != 0 {
            unsafe {
                PostMessageW(hwnd as HWND, WM_TRAY_NOTIFY, 0, 0);
            }
        }
    }

    pub fn destroy(&self) {
        let hwnd = self.shared.lock().unwrap_or_else(|e| e.into_inner()).hwnd;
        if hwnd != 0 {
            unsafe {
                PostMessageW(hwnd as HWND, WM_TRAY_EXIT, 0, 0);
            }
            for _ in 0..20 {
                if self.shared.lock().unwrap_or_else(|e| e.into_inner()).hwnd == 0 {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
    }
}

struct WindowCtx {
    shared: Arc<Mutex<SharedTray>>,
    on_action: Box<dyn Fn(TrayAction) + Send>,
    current_icon: HICON,
    robx_icon: HICON,
    firmx_icon: HICON,
    notif_icons: [HICON; 5],
    taskbar_created_msg: u32,
    anim_origin: Instant,
    timer_interval_ms: u32,
    robx_timer_interval_ms: u32,
    prev_view: TrayView,
    burst_until: Option<Instant>,
}

fn desired_robx_timer_ms(rv: &RobxTrayView, peak: f32) -> u32 {
    if rv.muted {
        0
    } else if rv.apo_ready && rv.master_enabled {
        // Mirror FirmX sidebar RobX icon: energetic ~22 fps when audio plays,
        // calm slow breathing (~9 fps) when idle / no music playing.
        if peak > 0.025 {
            45
        } else {
            110
        }
    } else if !rv.apo_ready {
        95
    } else {
        0
    }
}

fn desired_timer_ms(v: &TrayView, burst_active: bool) -> u32 {
    if v.charging {
        85
    } else if !v.receiver_connected {
        140
    } else if v.mouse_online && (v.low_battery_alert || v.battery_pct.is_some_and(|p| p <= 20)) {
        110
    } else if !v.mouse_online {
        0
    } else if v.battery_updating || burst_active {
        85
    } else {
        0
    }
}

impl WindowCtx {
    fn build_nid(&self, hwnd: HWND, view: &TrayView, icon: HICON) -> NOTIFYICONDATAW {
        let mut nid: NOTIFYICONDATAW = zeroed_nid();
        nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = 1;
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY_CALLBACK;
        nid.hIcon = icon;

        let tip = format_tooltip(view);
        let tip_w: Vec<u16> = tip.encode_utf16().take(nid.szTip.len() - 1).collect();
        nid.szTip[..tip_w.len()].copy_from_slice(&tip_w);
        nid.szTip[tip_w.len()] = 0;
        nid
    }

    fn sync_anim_timer(&mut self, hwnd: HWND, interval_ms: u32) {
        if self.timer_interval_ms == interval_ms {
            return;
        }
        unsafe {
            if interval_ms == 0 {
                if self.timer_interval_ms != 0 {
                    KillTimer(hwnd, TRAY_ANIM_TIMER_ID);
                }
            } else {
                SetTimer(hwnd, TRAY_ANIM_TIMER_ID, interval_ms, None);
            }
        }
        self.timer_interval_ms = interval_ms;
    }

    fn apply_icon(&mut self, hwnd: HWND, add: bool) {
        let view = self
            .shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .view
            .clone();
        let now = Instant::now();
        let woke_up = !self.prev_view.mouse_online && view.mouse_online && view.receiver_connected;
        let unplugged = self.prev_view.charging && !view.charging && view.mouse_online;
        if (woke_up || unplugged) && self.prev_view != view {
            self.burst_until = Some(now + Duration::from_millis(900));
        }
        self.prev_view = view.clone();

        let burst_t = if let Some(until) = self.burst_until {
            if now < until {
                let rem = until.saturating_duration_since(now).as_secs_f32();
                Some((1.0 - rem / 0.9).clamp(0.0, 1.0))
            } else {
                self.burst_until = None;
                None
            }
        } else {
            None
        };

        let want_ms = desired_timer_ms(&view, burst_t.is_some());
        self.sync_anim_timer(hwnd, want_ms);

        let phase_secs = self.anim_origin.elapsed().as_secs_f32();
        let new_icon = render_battery_icon(&view, phase_secs, burst_t);
        if new_icon.is_null() {
            return;
        }
        let nid = self.build_nid(hwnd, &view, new_icon);
        unsafe {
            Shell_NotifyIconW(if add { NIM_ADD } else { NIM_MODIFY }, &nid);
            if !self.current_icon.is_null() {
                DestroyIcon(self.current_icon);
            }
        }
        self.current_icon = new_icon;
    }

    fn build_robx_nid(&self, hwnd: HWND, rv: &RobxTrayView, icon: HICON) -> NOTIFYICONDATAW {
        let mut nid: NOTIFYICONDATAW = zeroed_nid();
        nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = 2;
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_ROBX_TRAY_CALLBACK;
        nid.hIcon = icon;

        let tip = format_robx_tooltip(rv);
        let tip_w: Vec<u16> = tip.encode_utf16().take(nid.szTip.len() - 1).collect();
        nid.szTip[..tip_w.len()].copy_from_slice(&tip_w);
        nid.szTip[tip_w.len()] = 0;
        nid
    }

    fn sync_robx_anim_timer(&mut self, hwnd: HWND, interval_ms: u32) {
        if self.robx_timer_interval_ms == interval_ms {
            return;
        }
        unsafe {
            if interval_ms == 0 {
                if self.robx_timer_interval_ms != 0 {
                    KillTimer(hwnd, ROBX_TRAY_ANIM_TIMER_ID);
                }
            } else {
                SetTimer(hwnd, ROBX_TRAY_ANIM_TIMER_ID, interval_ms, None);
            }
        }
        self.robx_timer_interval_ms = interval_ms;
    }

    fn apply_robx_icon(&mut self, hwnd: HWND, add: bool) {
        let (rv, raw_peak) = {
            let guard = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            let pk = f32::from_bits(guard.robx_peak_bits.load(Ordering::Relaxed)).clamp(0.0, 1.0);
            (guard.robx_view.clone(), pk)
        };
        let want_ms = desired_robx_timer_ms(&rv, raw_peak);
        self.sync_robx_anim_timer(hwnd, want_ms);

        let phase_secs = self.anim_origin.elapsed().as_secs_f32();
        let new_icon = render_robx_icon(&rv, phase_secs, raw_peak);
        if new_icon.is_null() {
            return;
        }
        let nid = self.build_robx_nid(hwnd, &rv, new_icon);
        unsafe {
            Shell_NotifyIconW(if add { NIM_ADD } else { NIM_MODIFY }, &nid);
            if !self.robx_icon.is_null() {
                DestroyIcon(self.robx_icon);
            }
        }
        self.robx_icon = new_icon;
    }

    fn remove_icon(&mut self, hwnd: HWND) {
        if self.timer_interval_ms != 0 {
            unsafe {
                KillTimer(hwnd, TRAY_ANIM_TIMER_ID);
            }
            self.timer_interval_ms = 0;
        }
        if self.robx_timer_interval_ms != 0 {
            unsafe {
                KillTimer(hwnd, ROBX_TRAY_ANIM_TIMER_ID);
            }
            self.robx_timer_interval_ms = 0;
        }
        let mut nid = zeroed_nid();
        nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = 1;
        unsafe {
            Shell_NotifyIconW(NIM_DELETE, &nid);
            if !self.current_icon.is_null() {
                DestroyIcon(self.current_icon);
                self.current_icon = null_mut();
            }
        }
        let mut nid2 = zeroed_nid();
        nid2.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        nid2.hWnd = hwnd;
        nid2.uID = 2;
        unsafe {
            Shell_NotifyIconW(NIM_DELETE, &nid2);
            if !self.robx_icon.is_null() {
                DestroyIcon(self.robx_icon);
                self.robx_icon = null_mut();
            }
            if !self.firmx_icon.is_null() {
                DestroyIcon(self.firmx_icon);
                self.firmx_icon = null_mut();
            }
            for icon in &mut self.notif_icons {
                if !icon.is_null() {
                    DestroyIcon(*icon);
                    *icon = null_mut();
                }
            }
        }
    }

    fn show_notification(&mut self, hwnd: HWND) {
        let notif = self
            .shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pending_notif
            .take();
        let Some((title, body, is_warning, kind)) = notif else {
            return;
        };
        let mut nid = zeroed_nid();
        nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        // Route info/update notifications via main RobX icon (uID = 2); keep warnings on mouse icon (uID = 1)
        nid.uID = if is_warning { 1 } else { 2 };
        nid.uFlags = NIF_INFO;
        let chosen = match kind {
            NotifIcon::FirmX => self.firmx_icon,
            NotifIcon::LowBattery => self.notif_icons[0],
            NotifIcon::Rob3D => self.notif_icons[1],
            NotifIcon::MicOn => self.notif_icons[2],
            NotifIcon::MicMuted => self.notif_icons[3],
            NotifIcon::Update => self.notif_icons[4],
        };
        let icon_handle = if !chosen.is_null() {
            chosen
        } else {
            self.firmx_icon
        };
        if !icon_handle.is_null() {
            nid.dwInfoFlags = NIIF_USER_ICON | NIIF_LARGE_ICON_FLAG;
            nid.hBalloonIcon = icon_handle;
        } else {
            nid.dwInfoFlags = if is_warning { NIIF_WARNING } else { NIIF_INFO };
        }
        let tw: Vec<u16> = title.encode_utf16().take(nid.szInfoTitle.len() - 1).collect();
        nid.szInfoTitle[..tw.len()].copy_from_slice(&tw);
        nid.szInfoTitle[tw.len()] = 0;
        let bw: Vec<u16> = body.encode_utf16().take(nid.szInfo.len() - 1).collect();
        nid.szInfo[..bw.len()].copy_from_slice(&bw);
        nid.szInfo[bw.len()] = 0;
        unsafe {
            Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }

    fn show_context_menu(&self, hwnd: HWND) {
        // Side Tray Icon: Option C Grouped Sections for AJ139 Pro 4K
        let view = self
            .shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .view
            .clone();
        unsafe {
            let menu = CreatePopupMenu();
            if menu.is_null() {
                return;
            }

            // Top default bold item
            let open_lbl = wide("Open Mouse Settings");
            AppendMenuW(menu, MF_STRING, IDM_MOUSE_OPEN, open_lbl.as_ptr());
            SetMenuDefaultItem(menu, IDM_MOUSE_OPEN as u32, FALSE as u32);
            AppendMenuW(menu, MF_SEPARATOR, 0, null());

            // Section: AJ139 PRO 4K · Battery % · Voltage
            let hdr_txt = if !view.receiver_connected {
                "AJ139 PRO 4K · Offline".to_string()
            } else {
                let mut parts = vec!["AJ139 PRO 4K".to_string()];
                if let Some(p) = view.battery_pct {
                    if view.charging {
                        parts.push(format!("{p}% (Charging)"));
                    } else {
                        parts.push(format!("{p}%"));
                    }
                }
                if let Some(mv) = view.battery_mv.filter(|&v| v > 0) {
                    parts.push(format!("{:.3} V", mv as f32 / 1000.0));
                }
                parts.join(" · ")
            };
            let hdr_w = wide(&hdr_txt);
            AppendMenuW(menu, MF_STRING | MF_GRAYED, IDM_HEADER, hdr_w.as_ptr());

            // DPI Stage submenu
            if !view.dpi_stages.is_empty() {
                let dpi_sub = CreatePopupMenu();
                if !dpi_sub.is_null() {
                    let mut active_lbl = format!("Stage {}", view.dpi_active + 1);
                    for (idx, (lbl, is_act)) in view.dpi_stages.iter().take(6).enumerate() {
                        if *is_act {
                            active_lbl = lbl.clone();
                        }
                        let w = wide(lbl);
                        AppendMenuW(
                            dpi_sub,
                            MF_STRING
                                | if *is_act { MF_CHECKED } else { MF_UNCHECKED }
                                | if !view.mouse_online { MF_GRAYED } else { 0 },
                            IDM_MOUSE_DPI_BASE + idx,
                            w.as_ptr(),
                        );
                    }
                    let dpi_hdr = wide(&format!("DPI Stage ({active_lbl})"));
                    AppendMenuW(menu, MF_POPUP, dpi_sub as usize, dpi_hdr.as_ptr());
                }
            }

            // Polling Rate submenu
            let poll_rates: &[u16] = if view.supports_4k_polling {
                &[125, 250, 500, 1000, 2000, 4000]
            } else {
                &[125, 250, 500, 1000]
            };
            let poll_sub = CreatePopupMenu();
            if !poll_sub.is_null() {
                for (idx, &hz) in poll_rates.iter().enumerate() {
                    let w = wide(&format!("{hz} Hz"));
                    AppendMenuW(
                        poll_sub,
                        MF_STRING
                            | if view.polling_hz == hz {
                                MF_CHECKED
                            } else {
                                MF_UNCHECKED
                            }
                            | if !view.mouse_online || view.charging {
                                MF_GRAYED
                            } else {
                                0
                            },
                        IDM_MOUSE_POLL_BASE + idx,
                        w.as_ptr(),
                    );
                }
                let poll_hdr_txt = if view.polling_hz > 0 {
                    format!("Polling Rate ({} Hz)", view.polling_hz)
                } else {
                    "Polling Rate".to_string()
                };
                let poll_hdr = wide(&poll_hdr_txt);
                AppendMenuW(menu, MF_POPUP, poll_sub as usize, poll_hdr.as_ptr());
            }

            AppendMenuW(menu, MF_SEPARATOR, 0, null());

            // Section: MOUSE LIGHT
            let sec_mouse = wide("MOUSE LIGHT");
            AppendMenuW(menu, MF_STRING | MF_GRAYED, IDM_MOUSE_LED_SEC_HDR, sec_mouse.as_ptr());
            let m_dis = if view.mouse_online { 0 } else { MF_GRAYED };
            let m_solid_chk = if view.mouse_online && view.mouse_led_mode == 1 {
                MF_CHECKED
            } else {
                MF_UNCHECKED
            };
            let m_blink_chk = if view.mouse_online && view.mouse_led_mode == 2 {
                MF_CHECKED
            } else {
                MF_UNCHECKED
            };
            let m_off_chk = if view.mouse_online && view.mouse_led_mode == 0 {
                MF_CHECKED
            } else {
                MF_UNCHECKED
            };
            let ms_w = wide("Solid Mode");
            let mb_w = wide("Blink Mode");
            let mo_w = wide("Off");
            AppendMenuW(menu, MF_STRING | m_solid_chk | m_dis, IDM_MOUSE_LED_SOLID, ms_w.as_ptr());
            AppendMenuW(menu, MF_STRING | m_blink_chk | m_dis, IDM_MOUSE_LED_BLINK, mb_w.as_ptr());
            AppendMenuW(menu, MF_STRING | m_off_chk | m_dis, IDM_MOUSE_LED_OFF, mo_w.as_ptr());

            AppendMenuW(menu, MF_SEPARATOR, 0, null());

            // Section: 4K RECEIVER LIGHT
            let sec_rx = wide("4K RECEIVER LIGHT");
            AppendMenuW(menu, MF_STRING | MF_GRAYED, IDM_MOUSE_SEC_HDR, sec_rx.as_ptr());
            let rx_ok = view.receiver_connected && view.has_receiver_led && !view.charging;
            if view.has_receiver_led {
                let dis = if rx_ok { 0 } else { MF_GRAYED };
                let solid_active = rx_ok && view.dongle_led_on && !view.dongle_battery_mode;
                let solid_chk = if solid_active {
                    MF_CHECKED
                } else {
                    MF_UNCHECKED
                };
                let bat_chk = if rx_ok && view.dongle_battery_mode {
                    MF_CHECKED
                } else {
                    MF_UNCHECKED
                };
                let off_chk = if rx_ok && !view.dongle_led_on && !view.dongle_battery_mode {
                    MF_CHECKED
                } else {
                    MF_UNCHECKED
                };
                let follow_dis = if solid_active { 0 } else { MF_GRAYED };
                let follow_chk = if solid_active && view.dongle_follow_dpi {
                    MF_CHECKED
                } else {
                    MF_UNCHECKED
                };
                let solid_w = wide("Solid Mode");
                let bat_w = wide("Battery Mode");
                let off_w = wide("Off");
                let follow_w = wide("Match DPI Color");
                AppendMenuW(menu, MF_STRING | solid_chk | dis, IDM_LED_SOLID, solid_w.as_ptr());
                AppendMenuW(menu, MF_STRING | bat_chk | dis, IDM_LED_BATTERY, bat_w.as_ptr());
                AppendMenuW(menu, MF_STRING | off_chk | dis, IDM_LED_OFF, off_w.as_ptr());
                AppendMenuW(
                    menu,
                    MF_STRING | follow_chk | follow_dis,
                    IDM_LED_FOLLOW_DPI,
                    follow_w.as_ptr(),
                );
            } else {
                let na_lbl = wide("Unavailable");
                AppendMenuW(menu, MF_STRING | MF_GRAYED, IDM_LED_SOLID, na_lbl.as_ptr());
            }

            AppendMenuW(menu, MF_SEPARATOR, 0, null());
            let ref_lbl = wide("Refresh Mouse");
            AppendMenuW(menu, MF_STRING, IDM_MOUSE_REFRESH, ref_lbl.as_ptr());
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
            let quit_lbl = wide("Quit FirmX");
            AppendMenuW(menu, MF_STRING, IDM_QUIT, quit_lbl.as_ptr());

            let mut pt: POINT = zeroed();
            GetCursorPos(&mut pt);
            enable_dark_tray_menus(hwnd);
            SetForegroundWindow(hwnd);
            let chosen = TrackPopupMenu(
                menu,
                TPM_RIGHTBUTTON | TPM_NONOTIFY | TPM_RETURNCMD,
                pt.x,
                pt.y,
                0,
                hwnd,
                null(),
            ) as usize;
            PostMessageW(hwnd, WM_NULL, 0, 0);
            DestroyMenu(menu);

            match chosen {
                IDM_MOUSE_OPEN => (self.on_action)(TrayAction::OpenMouse),
                IDM_MOUSE_REFRESH => (self.on_action)(TrayAction::RefreshMouse),
                IDM_MOUSE_LED_SOLID => (self.on_action)(TrayAction::SetMouseLedMode(1)),
                IDM_MOUSE_LED_BLINK => (self.on_action)(TrayAction::SetMouseLedMode(2)),
                IDM_MOUSE_LED_OFF => (self.on_action)(TrayAction::SetMouseLedMode(0)),
                IDM_LED_SOLID => (self.on_action)(TrayAction::SetDongleModeSolid),
                IDM_LED_FOLLOW_DPI => {
                    (self.on_action)(TrayAction::SetDongleModeFollowDpi(!view.dongle_follow_dpi))
                }
                IDM_LED_BATTERY => (self.on_action)(TrayAction::SetDongleModeBattery),
                IDM_LED_OFF => (self.on_action)(TrayAction::SetDongleLedOn(false)),
                IDM_QUIT => (self.on_action)(TrayAction::Quit),
                id if id >= IDM_MOUSE_DPI_BASE && id < IDM_MOUSE_DPI_BASE + 8 => {
                    let idx = (id - IDM_MOUSE_DPI_BASE) as u8;
                    (self.on_action)(TrayAction::SetMouseDpiStage(idx));
                }
                id if id >= IDM_MOUSE_POLL_BASE && id < IDM_MOUSE_POLL_BASE + 8 => {
                    let idx = id - IDM_MOUSE_POLL_BASE;
                    if let Some(&hz) = poll_rates.get(idx) {
                        (self.on_action)(TrayAction::SetMousePollingHz(hz));
                    }
                }
                _ => {}
            }
        }
    }

    fn show_robx_context_menu(&self, hwnd: HWND) {
        // Main Tray Icon: RobX Audio Engine + global FirmX lifecycle items
        let rv = self
            .shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .robx_view
            .clone();
        let autostart_on = is_autostart_enabled();
        unsafe {
            let menu = CreatePopupMenu();
            if menu.is_null() {
                return;
            }

            // Top default bold item: Open FirmX <version>
            let open_lbl = wide(&format!("Open FirmX {APP_VERSION}"));
            AppendMenuW(menu, MF_STRING, IDM_ROBX_OPEN, open_lbl.as_ptr());
            SetMenuDefaultItem(menu, IDM_ROBX_OPEN as u32, FALSE as u32);
            AppendMenuW(menu, MF_SEPARATOR, 0, null());

            // Section: PLAYBACK OUTPUT (inline devices; active row shows Vol/Muted inline)
            let sec_out = wide("PLAYBACK OUTPUT");
            AppendMenuW(menu, MF_STRING | MF_GRAYED, IDM_ROBX_SEC_HDR, sec_out.as_ptr());
            if !rv.output_devices.is_empty() {
                for (idx, (_, name, sel)) in rv.output_devices.iter().take(24).enumerate() {
                    let row_txt = if *sel && rv.has_output {
                        if rv.muted {
                            format!("{name} · Muted")
                        } else {
                            format!("{name} · Vol {}", rv.vol_pct)
                        }
                    } else {
                        name.clone()
                    };
                    let w = wide(&row_txt);
                    AppendMenuW(
                        menu,
                        MF_STRING | if *sel { MF_CHECKED } else { MF_UNCHECKED },
                        IDM_ROBX_OUT_BASE + idx,
                        w.as_ptr(),
                    );
                }
            } else {
                let none_w = wide("No playback devices");
                AppendMenuW(menu, MF_STRING | MF_GRAYED, IDM_ROBX_SEC_HDR + 1, none_w.as_ptr());
            }
            AppendMenuW(menu, MF_SEPARATOR, 0, null());

            // Section: ROBX AUDIO
            let sec_robx = wide("ROBX AUDIO");
            AppendMenuW(menu, MF_STRING | MF_GRAYED, IDM_ROBX_SEC_HDR + 2, sec_robx.as_ptr());
            let master_lbl = wide(if rv.master_enabled && rv.apo_ready {
                "RobX Enabled"
            } else {
                "RobX Disabled"
            });
            let master_flags = MF_STRING
                | if rv.master_enabled && rv.apo_ready {
                    MF_CHECKED
                } else {
                    MF_UNCHECKED
                }
                | if !rv.apo_ready { MF_GRAYED } else { 0 };
            AppendMenuW(menu, master_flags, IDM_ROBX_MASTER, master_lbl.as_ptr());

            let robx_active = rv.apo_ready && rv.master_enabled;
            let eq_lbl_txt = if rv.active_profile.is_empty() {
                "Equalizer".to_string()
            } else {
                format!("Equalizer ({})", rv.active_profile)
            };
            let eq_lbl = wide(&eq_lbl_txt);
            let eq_flags = MF_STRING
                | if rv.eq_enabled && robx_active {
                    MF_CHECKED
                } else {
                    MF_UNCHECKED
                }
                | if !robx_active { MF_GRAYED } else { 0 };
            AppendMenuW(menu, eq_flags, IDM_ROBX_EQ, eq_lbl.as_ptr());

            // Rob3D submenu (Studio 2.0 / Tactical 7.1 / Nearfield 7.1 / Cinema 7.1)
            let surr_sub = CreatePopupMenu();
            if !surr_sub.is_null() {
                for (idx, mode) in crate::audio_dsp::SurroundMode::ALL.iter().enumerate() {
                    let lbl = mode.short_label();
                    let active = rv.surround_label.eq_ignore_ascii_case(lbl)
                        || (idx == 0 && (rv.surround_label.is_empty() || rv.surround_label == "Off"));
                    let w = wide(lbl);
                    AppendMenuW(
                        surr_sub,
                        MF_STRING
                            | if active && robx_active { MF_CHECKED } else { MF_UNCHECKED }
                            | if !robx_active { MF_GRAYED } else { 0 },
                        IDM_ROBX_SURR_BASE + idx,
                        w.as_ptr(),
                    );
                }
                let surr_disp = if rv.surround_label.is_empty() || rv.surround_label == "Off" {
                    "Studio 2.0"
                } else {
                    rv.surround_label.as_str()
                };
                let surr_hdr = wide(&format!("Rob3D: {surr_disp}"));
                AppendMenuW(
                    menu,
                    MF_POPUP | if !robx_active { MF_GRAYED } else { 0 },
                    surr_sub as usize,
                    surr_hdr.as_ptr(),
                );
            }

            // EQ Profile submenu
            if !rv.eq_profiles.is_empty() {
                let prof_sub = CreatePopupMenu();
                if !prof_sub.is_null() {
                    for (idx, (name, active)) in rv.eq_profiles.iter().take(32).enumerate() {
                        let w = wide(name);
                        AppendMenuW(
                            prof_sub,
                            MF_STRING
                                | if *active && robx_active { MF_CHECKED } else { MF_UNCHECKED }
                                | if !robx_active { MF_GRAYED } else { 0 },
                            IDM_ROBX_PROF_BASE + idx,
                            w.as_ptr(),
                        );
                    }
                    let prof_hdr = wide("EQ Profile");
                    AppendMenuW(
                        menu,
                        MF_POPUP | if !robx_active { MF_GRAYED } else { 0 },
                        prof_sub as usize,
                        prof_hdr.as_ptr(),
                    );
                }
            }

            // DSP Engine submenu
            let eng_sub = CreatePopupMenu();
            if !eng_sub.is_null() {
                let robx_w = wide("RobX Engine (HD Studio FX)");
                AppendMenuW(
                    eng_sub,
                    MF_STRING
                        | if rv.engine_is_robx && robx_active { MF_CHECKED } else { MF_UNCHECKED }
                        | if !robx_active { MF_GRAYED } else { 0 },
                    IDM_ROBX_ENG_ROBX,
                    robx_w.as_ptr(),
                );
                let boom_w = wide("Boom3D Engine (Classic FX)");
                AppendMenuW(
                    eng_sub,
                    MF_STRING
                        | if !rv.engine_is_robx && robx_active { MF_CHECKED } else { MF_UNCHECKED }
                        | if !robx_active { MF_GRAYED } else { 0 },
                    IDM_ROBX_ENG_BOOM,
                    boom_w.as_ptr(),
                );
                let eng_hdr = wide(if rv.engine_is_robx {
                    "DSP Engine (RobX)"
                } else {
                    "DSP Engine (Boom3D)"
                });
                AppendMenuW(
                    menu,
                    MF_POPUP | if !robx_active { MF_GRAYED } else { 0 },
                    eng_sub as usize,
                    eng_hdr.as_ptr(),
                );
            }
            AppendMenuW(menu, MF_SEPARATOR, 0, null());

            // Dedicated section: App Volume Mixer -> Mute Output -> Mute Mic
            let mixer_lbl = wide("App Volume Mixer");
            AppendMenuW(menu, MF_STRING, IDM_ROBX_MIXER, mixer_lbl.as_ptr());
            let mute_lbl = if rv.muted {
                wide("Unmute Output")
            } else {
                wide("Mute Output")
            };
            AppendMenuW(
                menu,
                MF_STRING | if !rv.has_output { MF_GRAYED } else { 0 },
                IDM_ROBX_MUTE,
                mute_lbl.as_ptr(),
            );
            let mic_mute_lbl = if rv.mic_muted {
                wide("Unmute Mic")
            } else {
                wide("Mute Mic")
            };
            AppendMenuW(
                menu,
                MF_STRING | if !rv.has_mic { MF_GRAYED } else { 0 },
                IDM_ROBX_MIC_MUTE,
                mic_mute_lbl.as_ptr(),
            );
            AppendMenuW(menu, MF_SEPARATOR, 0, null());

            // Section: APP
            let sec_app = wide("APP");
            AppendMenuW(menu, MF_STRING | MF_GRAYED, IDM_ROBX_SEC_HDR + 3, sec_app.as_ptr());
            let auto_lbl = wide("Start with Windows");
            AppendMenuW(
                menu,
                MF_STRING | if autostart_on { MF_CHECKED } else { MF_UNCHECKED },
                IDM_AUTOSTART,
                auto_lbl.as_ptr(),
            );
            let upd_lbl = wide("Check for Updates");
            AppendMenuW(menu, MF_STRING, IDM_CHECK_UPDATES, upd_lbl.as_ptr());
            let ref_lbl = wide("Refresh Devices");
            AppendMenuW(menu, MF_STRING, IDM_REFRESH, ref_lbl.as_ptr());

            AppendMenuW(menu, MF_SEPARATOR, 0, null());
            let quit_lbl = wide("Quit FirmX");
            AppendMenuW(menu, MF_STRING, IDM_QUIT, quit_lbl.as_ptr());

            let mut pt: POINT = zeroed();
            GetCursorPos(&mut pt);
            enable_dark_tray_menus(hwnd);
            SetForegroundWindow(hwnd);
            let chosen = TrackPopupMenu(
                menu,
                TPM_RIGHTBUTTON | TPM_NONOTIFY | TPM_RETURNCMD,
                pt.x,
                pt.y,
                0,
                hwnd,
                null(),
            ) as usize;
            PostMessageW(hwnd, WM_NULL, 0, 0);
            DestroyMenu(menu);

            let hk_notify = |key: &'static str| -> bool {
                let guard = self.shared.lock().unwrap_or_else(|e| e.into_inner());
                guard
                    .hotkey_bindings
                    .get(key)
                    .map(|b| b.notify)
                    .unwrap_or_else(|| {
                        crate::audio_dsp::HOTKEY_SPECS
                            .iter()
                            .find(|s| s.key == key)
                            .map(|s| s.default.notify)
                            .unwrap_or(true)
                    })
            };
            match chosen {
                IDM_ROBX_OPEN => (self.on_action)(TrayAction::OpenRobX),
                IDM_ROBX_MASTER => (self.on_action)(TrayAction::HotkeyPressed {
                    key: "toggle_master",
                    notify: hk_notify("toggle_master"),
                }),
                IDM_ROBX_EQ => (self.on_action)(TrayAction::HotkeyPressed {
                    key: "toggle_eq",
                    notify: hk_notify("toggle_eq"),
                }),
                IDM_ROBX_SURROUND => (self.on_action)(TrayAction::HotkeyPressed {
                    key: "cycle_surround",
                    notify: hk_notify("cycle_surround"),
                }),
                IDM_ROBX_MIXER => (self.on_action)(TrayAction::OpenRobXTab(3)),
                IDM_ROBX_MUTE => (self.on_action)(TrayAction::HotkeyPressed {
                    key: "output_mute",
                    notify: hk_notify("output_mute"),
                }),
                IDM_ROBX_MIC_MUTE => (self.on_action)(TrayAction::HotkeyPressed {
                    key: "mic_mute",
                    notify: hk_notify("mic_mute"),
                }),
                IDM_ROBX_ENG_ROBX => (self.on_action)(TrayAction::SelectDspEngine(true)),
                IDM_ROBX_ENG_BOOM => (self.on_action)(TrayAction::SelectDspEngine(false)),
                IDM_AUTOSTART => {
                    let _ = set_autostart_enabled(!autostart_on);
                    AUTOSTART_DIRTY.store(true, Ordering::Relaxed);
                }
                IDM_CHECK_UPDATES => (self.on_action)(TrayAction::CheckUpdates),
                IDM_REFRESH => (self.on_action)(TrayAction::Refresh),
                IDM_QUIT => (self.on_action)(TrayAction::Quit),
                id if id >= IDM_ROBX_SURR_BASE && id < IDM_ROBX_SURR_BASE + 8 => {
                    let idx = (id - IDM_ROBX_SURR_BASE) as u8;
                    (self.on_action)(TrayAction::SetSurroundModeIdx(idx));
                }
                id if id >= IDM_ROBX_OUT_BASE && id < IDM_ROBX_OUT_BASE + 24 => {
                    let idx = id - IDM_ROBX_OUT_BASE;
                    if let Some((dev_id, _, _)) = rv.output_devices.get(idx) {
                        (self.on_action)(TrayAction::SelectOutputDevice(Some(dev_id.clone())));
                    }
                }
                id if id >= IDM_ROBX_PROF_BASE && id < IDM_ROBX_PROF_BASE + 32 => {
                    let idx = id - IDM_ROBX_PROF_BASE;
                    if let Some((prof_name, _)) = rv.eq_profiles.get(idx) {
                        (self.on_action)(TrayAction::SelectEqProfile(prof_name.clone()));
                    }
                }
                _ => {}
            }
        }
    }
}

fn run_tray_loop(shared: Arc<Mutex<SharedTray>>, on_action: Box<dyn Fn(TrayAction) + Send>) {
    unsafe {
        let hinst = GetModuleHandleW(null());
        let class_name = wide(TRAY_CLASS_NAME);

        let mut wc: WNDCLASSW = zeroed();
        wc.lpfnWndProc = Some(tray_wnd_proc);
        wc.hInstance = hinst;
        wc.lpszClassName = class_name.as_ptr();
        RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            null(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            hinst,
            null(),
        );
        if hwnd.is_null() {
            return;
        }
        enable_dark_tray_menus(hwnd);

        let firmx_icon = {
            let mut rgba = crate::logo::render_app_icon_rgba(64);
            for chunk in rgba.chunks_exact_mut(4) {
                chunk.swap(0, 2); // RGBA -> BGRA premultiplied-safe Win32 DIB
            }
            bgra_pixels_to_hicon(&rgba, 64)
        };
        let notif_icons = [
            bgra_pixels_to_hicon(&render_notif_icon_bgra(NotifIcon::LowBattery, 64), 64),
            bgra_pixels_to_hicon(&render_notif_icon_bgra(NotifIcon::Rob3D, 64), 64),
            bgra_pixels_to_hicon(&render_notif_icon_bgra(NotifIcon::MicOn, 64), 64),
            bgra_pixels_to_hicon(&render_notif_icon_bgra(NotifIcon::MicMuted, 64), 64),
            bgra_pixels_to_hicon(&render_notif_icon_bgra(NotifIcon::Update, 64), 64),
        ];
        let tb_msg_name = wide("TaskbarCreated");
        let mut ctx = Box::new(WindowCtx {
            shared: Arc::clone(&shared),
            on_action,
            current_icon: null_mut(),
            robx_icon: null_mut(),
            firmx_icon,
            notif_icons,
            taskbar_created_msg: RegisterWindowMessageW(tb_msg_name.as_ptr()),
            anim_origin: Instant::now(),
            timer_interval_ms: 0,
            robx_timer_interval_ms: 0,
            prev_view: TrayView::default(),
            burst_until: None,
        });
        // Add main RobX tray icon first, then mouse battery as side tray icon
        ctx.apply_robx_icon(hwnd, true);
        ctx.apply_icon(hwnd, true);

        let raw_ctx = Box::into_raw(ctx);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw_ctx as isize);
        register_mouse_raw_input(hwnd);
        let (hk_on, hk_binds) = {
            let g = shared.lock().unwrap_or_else(|e| e.into_inner());
            (g.hotkeys_enabled, g.hotkey_bindings.clone())
        };
        let conflicts = set_win_hotkeys(hwnd, hk_on, &hk_binds);
        {
            let mut g = shared.lock().unwrap_or_else(|e| e.into_inner());
            g.hotkey_conflicts = conflicts;
            g.hwnd = hwnd as isize;
        }

        // Pick up any update posted while the window was being created
        PostMessageW(hwnd, WM_TRAY_UPDATE, 0, 0);
        PostMessageW(hwnd, WM_ROBX_TRAY_UPDATE, 0, 0);

        let mut msg: MSG = zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        shared.lock().unwrap_or_else(|e| e.into_inner()).hwnd = 0;
        let _ = Box::from_raw(raw_ctx);
    }
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut WindowCtx;
    if !ptr.is_null() {
        let ctx = &mut *ptr;
        if msg == ctx.taskbar_created_msg && ctx.taskbar_created_msg != 0 {
            ctx.apply_robx_icon(hwnd, true);
            ctx.apply_icon(hwnd, true);
            return 0;
        }
        match msg {
            WM_INPUT => {
                record_if_real_mouse_activity(lparam);
                return 0;
            }
            WM_TRAY_UPDATE => {
                ctx.apply_icon(hwnd, false);
                return 0;
            }
            WM_ROBX_TRAY_UPDATE => {
                ctx.apply_robx_icon(hwnd, false);
                return 0;
            }
            WM_TIMER => {
                if wparam == TRAY_ANIM_TIMER_ID {
                    ctx.apply_icon(hwnd, false);
                } else if wparam == ROBX_TRAY_ANIM_TIMER_ID {
                    ctx.apply_robx_icon(hwnd, false);
                }
                return 0;
            }
            WM_TRAY_NOTIFY => {
                ctx.show_notification(hwnd);
                return 0;
            }
            WM_TRAY_SHOW => {
                (ctx.on_action)(TrayAction::ShowWindow);
                return 0;
            }
            WM_TRAY_HOTKEYS => {
                let binds = ctx
                    .shared
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .hotkey_bindings
                    .clone();
                let conflicts = set_win_hotkeys(hwnd, wparam != 0, &binds);
                ctx.shared
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .hotkey_conflicts = conflicts;
                return 0;
            }
            WM_HOTKEY_MSG => {
                let hk_id = wparam as i32;
                if let Some(spec) = crate::audio_dsp::HOTKEY_SPECS.iter().find(|s| s.id == hk_id) {
                    let notify = {
                        let guard = ctx.shared.lock().unwrap_or_else(|e| e.into_inner());
                        guard
                            .hotkey_bindings
                            .get(spec.key)
                            .map(|b| b.notify)
                            .unwrap_or(spec.default.notify)
                    };
                    (ctx.on_action)(TrayAction::HotkeyPressed {
                        key: spec.key,
                        notify,
                    });
                }
                return 0;
            }
            WM_QUERYENDSESSION_MSG => {
                // Allow Windows Restart Manager / Inno Setup updates and logoff to close FirmX cleanly.
                return 1;
            }
            WM_ENDSESSION_MSG => {
                if wparam != 0 && !END_SESSION_QUIT_SENT.swap(true, Ordering::AcqRel) {
                    (ctx.on_action)(TrayAction::Quit);
                }
                return 0;
            }
            WM_CLOSE_MSG => {
                // Sent directly to the hidden tray window by installers / task shutdown (not the UI X button).
                if !END_SESSION_QUIT_SENT.swap(true, Ordering::AcqRel) {
                    (ctx.on_action)(TrayAction::Quit);
                }
                return 0;
            }
            WM_TRAY_EXIT => {
                let empty = std::collections::BTreeMap::new();
                set_win_hotkeys(hwnd, false, &empty);
                ctx.remove_icon(hwnd);
                DestroyWindow(hwnd);
                return 0;
            }
            WM_TRAY_CALLBACK => {
                let evt = (lparam & 0xFFFF) as u32;
                match evt {
                    WM_LBUTTONUP | WM_LBUTTONDBLCLK => (ctx.on_action)(TrayAction::OpenMouse),
                    WM_RBUTTONUP => ctx.show_context_menu(hwnd),
                    _ => {}
                }
                return 0;
            }
            WM_ROBX_TRAY_CALLBACK => {
                let evt = (lparam & 0xFFFF) as u32;
                match evt {
                    WM_LBUTTONUP | WM_LBUTTONDBLCLK => (ctx.on_action)(TrayAction::OpenRobX),
                    WM_MBUTTONUP => (ctx.on_action)(TrayAction::ToggleHeadsetMute),
                    WM_RBUTTONUP => ctx.show_robx_context_menu(hwnd),
                    _ => {}
                }
                return 0;
            }
            WM_DESTROY => {
                let empty = std::collections::BTreeMap::new();
                set_win_hotkeys(hwnd, false, &empty);
                ctx.remove_icon(hwnd);
                PostQuitMessage(0);
                return 0;
            }
            _ => {}
        }
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

fn format_volts(mv: u16) -> String {
    format!("{:.3} V", mv as f32 / 1000.0)
}

fn format_tooltip(v: &TrayView) -> String {
    let mouse_line = if !v.receiver_connected {
        format!("FirmX {APP_VERSION} · AJ139 Pro 4K\nReceiver unplugged")
    } else {
        match (v.mouse_online, v.battery_pct, v.battery_mv) {
            (true, Some(pct), Some(mv)) if mv > 0 => {
                let state = if v.charging {
                    "Charging"
                } else if v.battery_updating {
                    "Updating"
                } else {
                    "On battery"
                };
                format!(
                    "FirmX {APP_VERSION} · AJ139 Pro 4K\n{state}: {pct}% ({})",
                    format_volts(mv)
                )
            }
            (true, Some(pct), _) => {
                let state = if v.charging {
                    "Charging"
                } else if v.battery_updating {
                    "Updating"
                } else {
                    "On battery"
                };
                format!("FirmX {APP_VERSION} · AJ139 Pro 4K\n{state}: {pct}%")
            }
            (false, Some(pct), Some(mv)) if mv > 0 => {
                format!(
                    "FirmX {APP_VERSION} · AJ139 Pro 4K\nAsleep · Last: {pct}% ({})",
                    format_volts(mv)
                )
            }
            (false, Some(pct), _) => {
                format!("FirmX {APP_VERSION} · AJ139 Pro 4K\nAsleep · Last: {pct}%")
            }
            (false, None, _) => {
                format!("FirmX {APP_VERSION} · AJ139 Pro 4K\nAsleep · Move mouse to read battery")
            }
            _ => format!("FirmX {APP_VERSION} · AJ139 Pro 4K\nConnected"),
        }
    };
    if v.headset_connected {
        let vol = if v.headset_muted {
            "Muted".to_string()
        } else {
            format!("{}%", v.headset_vol_pct)
        };
        let mode = if v.headset_mode.is_empty() {
            "2.4G"
        } else {
            v.headset_mode.as_str()
        };
        if let Some(bp) = v.headset_battery_pct {
            format!("{mouse_line}\nWHG03P ({mode}): {vol} · {bp}%")
        } else if v.headset_charging {
            format!("{mouse_line}\nWHG03P ({mode}): {vol} · Charging")
        } else {
            format!("{mouse_line}\nWHG03P ({mode}): {vol}")
        }
    } else {
        mouse_line
    }
}

// --- Smooth Anti-Aliased Inter SemiBold Animated Taskbar Tray Battery Icon ---

fn ensure_tray_inter_font() -> bool {
    static FONT_READY: OnceLock<bool> = OnceLock::new();
    *FONT_READY.get_or_init(|| {
        let mut count: u32 = 0;
        let handle = unsafe {
            AddFontMemResourceEx(
                crate::app::FONT_INTER_SEMI.as_ptr() as *const c_void,
                crate::app::FONT_INTER_SEMI.len() as u32,
                null(),
                &mut count,
            )
        };
        !handle.is_null() && count > 0
    })
}

/// Renders `text` with embedded `Inter SemiBold` (fallback: `Segoe UI` Bold) onto a
/// tight cropped floating-point alpha coverage mask `(w, h, alpha)` at high resolution.
fn rasterize_text_mask(text: &str, font_px: i32) -> Option<(usize, usize, Vec<f32>)> {
    let font_px = font_px.max(16);
    let w = (text.chars().count().max(1) * (font_px as usize) * 5 / 4) + font_px as usize;
    let h = (font_px as usize * 3) / 2 + 16;
    let w_txt = wide(text);
    let has_inter = ensure_tray_inter_font();
    let face = wide(if has_inter { "Inter SemiBold" } else { "Segoe UI" });
    let weight = if has_inter { FW_SEMIBOLD } else { FW_BOLD } as i32;

    unsafe {
        let hdc = CreateCompatibleDC(null_mut());
        if hdc.is_null() {
            return None;
        }
        let mut bmi: BITMAPINFO = zeroed();
        bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = w as i32;
        bmi.bmiHeader.biHeight = -(h as i32); // top-down
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;

        let mut bits_ptr: *mut c_void = null_mut();
        let hbm: HBITMAP =
            CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut bits_ptr, null_mut(), 0);
        if hbm.is_null() || bits_ptr.is_null() {
            if !hbm.is_null() {
                DeleteObject(hbm as _);
            }
            DeleteDC(hdc);
            return None;
        }
        let old_bm = SelectObject(hdc, hbm as _);
        let hfont = CreateFontW(
            -font_px,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_TT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            ANTIALIASED_QUALITY as u32,
            DEFAULT_PITCH as u32,
            face.as_ptr(),
        );
        let old_font = if !hfont.is_null() {
            SelectObject(hdc, hfont as _)
        } else {
            null_mut()
        };
        SetBkMode(hdc, TRANSPARENT as i32);
        SetTextColor(hdc, 0x00FF_FFFF);
        let mut rc = RECT {
            left: 8,
            top: 8,
            right: w as i32,
            bottom: h as i32,
        };
        DrawTextW(
            hdc,
            w_txt.as_ptr(),
            (w_txt.len() - 1) as i32,
            &mut rc,
            DT_LEFT | DT_TOP | DT_SINGLELINE | DT_NOPREFIX,
        );
        GdiFlush();

        let bytes = std::slice::from_raw_parts(bits_ptr as *const u8, w * h * 4);
        let mut min_x = w;
        let mut min_y = h;
        let mut max_x = 0usize;
        let mut max_y = 0usize;
        for y in 0..h {
            for x in 0..w {
                if bytes[(y * w + x) * 4 + 2] >= 6 {
                    min_x = min_x.min(x);
                    min_y = min_y.min(y);
                    max_x = max_x.max(x);
                    max_y = max_y.max(y);
                }
            }
        }
        let result = if max_x >= min_x && max_y >= min_y {
            let cw = max_x - min_x + 1;
            let ch = max_y - min_y + 1;
            let mut mask = vec![0.0_f32; cw * ch];
            for y in 0..ch {
                for x in 0..cw {
                    let i = ((min_y + y) * w + (min_x + x)) * 4;
                    let cov = (bytes[i] as f32 + bytes[i + 1] as f32 + bytes[i + 2] as f32)
                        / (3.0 * 255.0);
                    mask[y * cw + x] = cov.clamp(0.0, 1.0);
                }
            }
            Some((cw, ch, mask))
        } else {
            None
        };

        if !old_font.is_null() {
            SelectObject(hdc, old_font);
        }
        if !hfont.is_null() {
            DeleteObject(hfont as _);
        }
        SelectObject(hdc, old_bm);
        DeleteObject(hbm as _);
        DeleteDC(hdc);
        result
    }
}

fn sample_mask_bilinear(mask: &[f32], mw: usize, mh: usize, u: f32, v: f32) -> f32 {
    if u < -0.5 || v < -0.5 || u >= mw as f32 - 0.5 || v >= mh as f32 - 0.5 {
        return 0.0;
    }
    let x = u.clamp(0.0, (mw - 1) as f32);
    let y = v.clamp(0.0, (mh - 1) as f32);
    let x0 = x.floor() as usize;
    let y0 = y.floor() as usize;
    let x1 = (x0 + 1).min(mw - 1);
    let y1 = (y0 + 1).min(mh - 1);
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;
    let a = mask[y0 * mw + x0];
    let b = mask[y0 * mw + x1];
    let c = mask[y1 * mw + x0];
    let d = mask[y1 * mw + x1];
    (a * (1.0 - fx) + b * fx) * (1.0 - fy) + (c * (1.0 - fx) + d * fx) * fy
}

fn sd_rounded_box(px: f32, py: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let qx = (px - cx).abs() - (hw - r);
    let qy = (py - cy).abs() - (hh - r);
    let ox = qx.max(0.0);
    let oy = qy.max(0.0);
    (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r
}

fn stamp_mask_into(
    dst: &mut [f32],
    hr: usize,
    mask: &[f32],
    mw: usize,
    mh: usize,
    x0: f32,
    y0: f32,
    draw_w: f32,
    draw_h: f32,
) {
    if draw_w <= 0.0 || draw_h <= 0.0 {
        return;
    }
    let sx = mw as f32 / draw_w;
    let sy = mh as f32 / draw_h;
    let y_start = y0.floor().max(0.0) as usize;
    let y_end = (y0 + draw_h).ceil().min(hr as f32) as usize;
    let x_start = x0.floor().max(0.0) as usize;
    let x_end = (x0 + draw_w).ceil().min(hr as f32) as usize;
    for y in y_start..y_end {
        let vm = (y as f32 + 0.5 - y0) * sy - 0.5;
        for x in x_start..x_end {
            let um = (x as f32 + 0.5 - x0) * sx - 0.5;
            let cov = sample_mask_bilinear(mask, mw, mh, um, vm);
            let idx = y * hr + x;
            if cov > dst[idx] {
                dst[idx] = cov;
            }
        }
    }
}

fn lerp_u8(a: u8, b: u8, t: f32) -> u8 {
    let t = t.clamp(0.0, 1.0);
    (a as f32 + (b as f32 - a as f32) * t).round().clamp(0.0, 255.0) as u8
}

fn lerp_rgb(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    [lerp_u8(a[0], b[0], t), lerp_u8(a[1], b[1], t), lerp_u8(a[2], b[2], t)]
}

fn blend_over_rgba(dst: &mut [f32; 4], r: f32, g: f32, b: f32, a: f32) {
    let sa = a.clamp(0.0, 1.0);
    if sa <= 1e-5 {
        return;
    }
    let out_a = sa + dst[3] * (1.0 - sa);
    if out_a > 1e-6 {
        dst[0] = (r * sa + dst[0] * dst[3] * (1.0 - sa)) / out_a;
        dst[1] = (g * sa + dst[1] * dst[3] * (1.0 - sa)) / out_a;
        dst[2] = (b * sa + dst[2] * dst[3] * (1.0 - sa)) / out_a;
        dst[3] = out_a;
    }
}

#[cfg(test)]
fn render_battery_bitmap(v: &TrayView, phase_secs: f32, burst_t: Option<f32>) -> Vec<u8> {
    render_battery_bitmap_sized(v, phase_secs, burst_t, 32)
}

fn native_tray_icon_size() -> usize {
    let raw = unsafe { GetSystemMetrics(SM_CXSMICON) };
    raw.clamp(16, 64) as usize
}

fn render_battery_bitmap_sized(
    v: &TrayView,
    phase_secs: f32,
    burst_t: Option<f32>,
    size: usize,
) -> Vec<u8> {
    let size = size.clamp(16, 64);
    let ss: usize = if size <= 24 { 8 } else { 4 };
    let hr = size * ss;
    let coord_scale = 32.0_f32 / hr as f32;

    let is_low = v.receiver_connected
        && v.mouse_online
        && !v.charging
        && (v.low_battery_alert || v.battery_pct.is_some_and(|p| p <= 20));
    let is_asleep = v.receiver_connected && !v.mouse_online;
    let is_disconnected = !v.receiver_connected;

    let (text, bar_pct): (String, Option<u8>) = if is_disconnected {
        ("--".to_string(), None)
    } else if let Some(pct) = v.battery_pct {
        (format!("{pct}"), Some(pct.min(100)))
    } else {
        ("ZZ".to_string(), None)
    };

    // Palettes with a clearly dimmed look when the mouse is idle / asleep
    let (digit_rgb, digit_alpha, bar_rgb, bar_alpha, trough_alpha, halo_rgb, halo_alpha) =
        if is_disconnected {
            let wave = 0.5 - 0.5 * (phase_secs / 2.2 * std::f32::consts::TAU).cos();
            let c = lerp_rgb([225, 68, 68], [252, 152, 152], wave);
            (c, 1.0_f32, c, 1.0_f32, 0.24_f32, [24, 6, 8], 0.65_f32)
        } else if v.charging {
            let pulse = 0.5 - 0.5 * (phase_secs / 1.6 * std::f32::consts::TAU).cos();
            let bar_c = lerp_rgb([52, 211, 128], [134, 247, 178], pulse * 0.45);
            ([255, 255, 255], 1.0, bar_c, 1.0, 0.28, [6, 18, 12], 0.65)
        } else if is_low {
            let wave = 0.5 - 0.5 * (phase_secs / 1.1 * std::f32::consts::TAU).cos();
            let c = lerp_rgb([239, 68, 68], [252, 165, 165], wave);
            (
                c,
                1.0,
                c,
                1.0,
                0.28,
                lerp_rgb([30, 6, 6], [120, 16, 16], wave * 0.55),
                0.68,
            )
        } else if is_asleep {
            // Solid muted slate gray: unmistakably dimmer than awake white, never invisible on dark taskbars
            ([138, 144, 156], 0.96, [118, 124, 136], 0.92, 0.22, [6, 6, 10], 0.56)
        } else if v.battery_updating {
            // Calm subtle pulse on the gauge bar while updating battery reading after unplug
            let wave = 0.5 - 0.5 * (phase_secs / 1.8 * std::f32::consts::TAU).cos();
            let bar_c = lerp_rgb([152, 158, 170], [238, 240, 246], wave);
            ([255, 255, 255], 1.0, bar_c, 1.0, 0.28, [6, 6, 10], 0.64)
        } else {
            ([255, 255, 255], 1.0, [255, 255, 255], 1.0, 0.28, [6, 6, 10], 0.64)
        };

    // Option B: Full-height Inter SemiBold digits (NO top green line, NO side bolt shrinking digits).
    // Charging is shown clearly via the thick sweeping emerald bottom bar.
    let font_px = (hr as f32 * 0.78).round() as i32;
    let mut digit_buf = vec![0.0_f32; hr * hr];
    let target_h = hr as f32 * 0.70;
    let dst_y0 = hr as f32 * 0.04;

    if text == "100" {
        // Lay out '1', '0', '0' individually at FULL height so 100% matches 2-digit readability
        let g1 = rasterize_text_mask("1", font_px);
        let g0 = rasterize_text_mask("0", font_px);
        if let (Some((w1, h1, m1)), Some((w0, h0, m0))) = (g1, g0) {
            let x1 = hr as f32 * 0.02;
            let dw1 = ((w1 as f32 / h1 as f32) * target_h).clamp(hr as f32 * 0.17, hr as f32 * 0.21);
            stamp_mask_into(&mut digit_buf, hr, &m1, w1, h1, x1, dst_y0, dw1, target_h);

            let dw0 = hr as f32 * 0.32;
            let x0_a = hr as f32 * 0.27;
            let x0_b = hr as f32 * 0.64;
            stamp_mask_into(&mut digit_buf, hr, &m0, w0, h0, x0_a, dst_y0, dw0, target_h);
            stamp_mask_into(&mut digit_buf, hr, &m0, w0, h0, x0_b, dst_y0, dw0, target_h);
        }
    } else if let Some((mw, mh, mask)) = rasterize_text_mask(&text, font_px) {
        let max_w = hr as f32 * 0.94;
        let fit = (max_w / mw as f32).min(target_h / mh as f32);
        let draw_w = mw as f32 * fit;
        let draw_h = mh as f32 * fit;
        let dst_x0 = (hr as f32 - draw_w) * 0.5;
        let y0 = dst_y0 + (target_h - draw_h) * 0.5;
        stamp_mask_into(&mut digit_buf, hr, &mask, mw, mh, dst_x0, y0, draw_w, draw_h);
    }

    let charge_sweep_pos = (phase_secs / 1.5) % 1.0;

    // Thick, crisp full-width gauge bar along bottom edge (3 px tall on 16x16)
    let bar_x0 = 0.8_f32;
    let bar_x1 = 31.2_f32;
    let bar_w = bar_x1 - bar_x0;
    let bar_cx = (bar_x0 + bar_x1) * 0.5;
    let bar_cy = 28.0_f32;
    let bar_hh = 2.8_f32;
    let halo_off = ((hr as f32 * 0.026).round() as isize).max(1);
    let aa_edge = (coord_scale * 0.65).max(0.18);

    // Composite into premultiplied RGBA float buffer at hr x hr
    let mut hi = vec![0.0_f32; hr * hr * 4];
    for y in 0..hr {
        let py = (y as f32 + 0.5) * coord_scale;
        for x in 0..hr {
            let px_f = (x as f32 + 0.5) * coord_scale;
            let mut col = [0.0_f32; 4];

            // Subtle tight dark contrast shadow/halo sampled from digit mask (keeps edges razor crisp)
            let d_cov = digit_buf[y * hr + x];
            if d_cov < 0.99 {
                let mut h_max = 0.0_f32;
                for &(ox, oy) in &[
                    (-halo_off, 0),
                    (halo_off, 0),
                    (0, -halo_off),
                    (0, halo_off),
                    (0, halo_off + 1),
                ] {
                    let sx = x as isize + ox;
                    let sy = y as isize + oy;
                    if sx >= 0 && sy >= 0 && (sx as usize) < hr && (sy as usize) < hr {
                        let m = digit_buf[sy as usize * hr + sx as usize];
                        if m > h_max {
                            h_max = m;
                        }
                    }
                }
                if h_max > 0.05 {
                    blend_over_rgba(
                        &mut col,
                        halo_rgb[0] as f32 / 255.0,
                        halo_rgb[1] as f32 / 255.0,
                        halo_rgb[2] as f32 / 255.0,
                        h_max * halo_alpha,
                    );
                }
            }

            // Bottom rounded progress gauge bar
            let d_bar_outer = sd_rounded_box(px_f, py, bar_cx, bar_cy, bar_w * 0.5, bar_hh, bar_hh);
            if d_bar_outer <= aa_edge {
                let edge_a = ((aa_edge - d_bar_outer) / (aa_edge * 1.4)).clamp(0.0, 1.0);
                blend_over_rgba(&mut col, 0.92, 0.93, 0.96, trough_alpha * edge_a);

                if let Some(pct) = bar_pct {
                    let fill_w = (bar_w * (pct as f32 / 100.0)).max(if pct > 0 { 4.6 } else { 0.0 });
                    if fill_w > 0.0 {
                        let d_fill = sd_rounded_box(
                            px_f,
                            py,
                            bar_x0 + fill_w * 0.5,
                            bar_cy,
                            fill_w * 0.5,
                            bar_hh,
                            bar_hh.min(fill_w * 0.5),
                        );
                        if d_fill <= aa_edge {
                            let fa = ((aa_edge - d_fill) / (aa_edge * 1.4)).clamp(0.0, 1.0)
                                * bar_alpha;
                            let mut fr = bar_rgb[0] as f32 / 255.0;
                            let mut fg = bar_rgb[1] as f32 / 255.0;
                            let mut fb = bar_rgb[2] as f32 / 255.0;

                            if v.charging {
                                let wave_x = bar_x0 - 5.0 + charge_sweep_pos * (fill_w + 10.0);
                                let dist = ((px_f - wave_x) / 5.2).abs();
                                let glow = (1.0 - dist).clamp(0.0, 1.0);
                                let g2 = glow * glow * 0.85;
                                fr += (1.0 - fr) * g2;
                                fg += (1.0 - fg) * g2;
                                fb += (1.0 - fb) * g2;
                            }
                            if let Some(bt) = burst_t {
                                let sweep_x = bar_x0 - 4.0 + bt * (bar_w + 8.0);
                                let dist = ((px_f - sweep_x) / 5.5).abs();
                                let glow = (1.0 - dist).clamp(0.0, 1.0) * (1.0 - bt * 0.6);
                                fr += (1.0 - fr) * glow;
                                fg += (1.0 - fg) * glow;
                                fb += (1.0 - fb) * glow;
                            }
                            blend_over_rgba(&mut col, fr, fg, fb, fa);
                        }
                    }
                } else if is_disconnected {
                    let pulse = 0.5 - 0.5 * (phase_secs / 2.2 * std::f32::consts::TAU).cos();
                    let d_dot = ((px_f - bar_cx).powi(2) + (py - bar_cy).powi(2)).sqrt()
                        - (2.1 + pulse * 0.7);
                    if d_dot <= aa_edge {
                        let da = ((aa_edge - d_dot) / (aa_edge * 1.4)).clamp(0.0, 1.0)
                            * (0.65 + 0.35 * pulse);
                        blend_over_rgba(
                            &mut col,
                            bar_rgb[0] as f32 / 255.0,
                            bar_rgb[1] as f32 / 255.0,
                            bar_rgb[2] as f32 / 255.0,
                            da,
                        );
                    }
                }
            }

            // Smooth anti-aliased Inter SemiBold digits on top (full width even while charging)
            if d_cov > 0.004 {
                blend_over_rgba(
                    &mut col,
                    digit_rgb[0] as f32 / 255.0,
                    digit_rgb[1] as f32 / 255.0,
                    digit_rgb[2] as f32 / 255.0,
                    d_cov * digit_alpha,
                );
            }

            let idx = (y * hr + x) * 4;
            hi[idx] = col[0] * col[3];
            hi[idx + 1] = col[1] * col[3];
            hi[idx + 2] = col[2] * col[3];
            hi[idx + 3] = col[3];
        }
    }

    // High-quality premultiplied box downsample hr x hr -> size x size (Win32 BGRA)
    let mut px = vec![0u8; size * size * 4];
    let inv_area = 1.0 / ((ss * ss) as f32);
    for dy in 0..size {
        for dx in 0..size {
            let mut r = 0.0_f32;
            let mut g = 0.0_f32;
            let mut b = 0.0_f32;
            let mut a = 0.0_f32;
            for sy in 0..ss {
                let row = (dy * ss + sy) * hr;
                for sx in 0..ss {
                    let idx = (row + dx * ss + sx) * 4;
                    r += hi[idx];
                    g += hi[idx + 1];
                    b += hi[idx + 2];
                    a += hi[idx + 3];
                }
            }
            let out_i = (dy * size + dx) * 4;
            px[out_i] = ((b * inv_area).clamp(0.0, 1.0) * 255.0).round() as u8;
            px[out_i + 1] = ((g * inv_area).clamp(0.0, 1.0) * 255.0).round() as u8;
            px[out_i + 2] = ((r * inv_area).clamp(0.0, 1.0) * 255.0).round() as u8;
            px[out_i + 3] = ((a * inv_area).clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    }
    px
}

#[link(name = "winmm")]
extern "system" {
    fn PlaySoundW(psz_sound: *const u16, hmod: isize, fdw_sound: u32) -> i32;
}

const SND_ASYNC: u32 = 0x0001;
const SND_NODEFAULT: u32 = 0x0002;
const SND_MEMORY: u32 = 0x0004;

static LOW_BAT_WAV: OnceLock<Vec<u8>> = OnceLock::new();

/// Synthesizes a calm, unmistakable triple descending glass chime (3x A5 -> E5)
/// as a 22,050 Hz 16-bit mono PCM WAV buffer with soft cosine attacks and smooth decay.
fn build_low_battery_chime_wav() -> Vec<u8> {
    const SAMPLE_RATE: u32 = 22_050;
    const REPEATS: usize = 3;
    const SPACING_SECS: f32 = 0.85;
    const TOTAL_SECS: f32 = 2.55;
    let num_samples = (SAMPLE_RATE as f32 * TOTAL_SECS).round() as usize;
    let data_bytes = (num_samples * 2) as u32;

    let mut wav = Vec::with_capacity(44 + data_bytes as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes()); // PCM chunk size
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM format
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    wav.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes()); // byte rate
    wav.extend_from_slice(&2u16.to_le_bytes()); // block align
    wav.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());

    let note_env = |t: f32, start: f32, attack: f32, decay: f32| -> f32 {
        if t < start {
            return 0.0;
        }
        let dt = t - start;
        let att = if dt < attack {
            0.5 - 0.5 * (std::f32::consts::PI * dt / attack).cos()
        } else {
            1.0
        };
        att * (-dt / decay).exp()
    };

    for i in 0..num_samples {
        let t = i as f32 / SAMPLE_RATE as f32;
        let tau = std::f32::consts::TAU;
        let mut mix = 0.0_f32;

        for r in 0..REPEATS {
            let t0 = r as f32 * SPACING_SECS;
            if t < t0 {
                continue;
            }
            let lt = t - t0;
            // Subtle clarity lift across the 3 chimes without feeling harsh
            let gain = 0.90 + 0.08 * (r as f32);

            // First note: warm A5 (880 Hz) with subtle airy octave harmonic
            let e1 = note_env(lt, 0.0, 0.010, 0.16);
            let n1 = ((tau * 880.0 * lt).sin() + 0.14 * (tau * 1760.0 * lt).sin()) * e1 * 0.30;

            // Second note: calm E5 (659.25 Hz) trailing smoothly with soft shimmer
            let e2 = note_env(lt, 0.17, 0.012, 0.24);
            let n2 = ((tau * 659.25 * (lt - 0.17)).sin()
                + 0.12 * (tau * 1318.5 * (lt - 0.17)).sin())
                * e2
                * 0.32;

            mix += (n1 + n2) * gain;
        }

        // Gentle tail fade so the final sample lands cleanly on zero
        let tail = ((TOTAL_SECS - t) / 0.06).clamp(0.0, 1.0);
        let sample = (mix * tail).clamp(-0.98, 0.98);
        let pcm = (sample * i16::MAX as f32).round() as i16;
        wav.extend_from_slice(&pcm.to_le_bytes());
    }

    wav
}

/// Plays the synthesized low-battery chime asynchronously from memory.
pub fn play_low_battery_chime() {
    let wav = LOW_BAT_WAV.get_or_init(build_low_battery_chime_wav);
    unsafe {
        PlaySoundW(
            wav.as_ptr() as *const u16,
            0,
            SND_ASYNC | SND_NODEFAULT | SND_MEMORY,
        );
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WinPointerSettings {
    pub enhance_precision: bool,
    pub pointer_speed: u8,
}

impl Default for WinPointerSettings {
    fn default() -> Self {
        Self {
            enhance_precision: false,
            pointer_speed: 10,
        }
    }
}

/// Reads live Windows "Enhance pointer precision" and pointer speed (`1..=20`, default `10`).
pub fn read_win_pointer_settings() -> WinPointerSettings {
    let mut mouse_params = [0i32; 3];
    let mut speed: i32 = 10;
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETMOUSE,
            0,
            mouse_params.as_mut_ptr() as *mut c_void,
            0,
        );
        let _ = SystemParametersInfoW(
            SPI_GETMOUSESPEED,
            0,
            (&mut speed as *mut i32) as *mut c_void,
            0,
        );
    }
    WinPointerSettings {
        enhance_precision: mouse_params[2] != 0,
        pointer_speed: speed.clamp(1, 20) as u8,
    }
}

/// Sets Windows "Enhance pointer precision" immediately and persists it to the user profile.
pub fn set_win_enhance_precision(enabled: bool) -> Result<(), String> {
    let mut params = if enabled { [6i32, 10, 1] } else { [0i32, 0, 0] };
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_SETMOUSE,
            0,
            params.as_mut_ptr() as *mut c_void,
            SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
        )
    };
    if ok != 0 {
        Ok(())
    } else {
        Err("Windows rejected the pointer precision update.".to_string())
    }
}

/// Sets Windows pointer speed (`1..=20`, where `10` is neutral 6/11 raw scaling).
pub fn set_win_pointer_speed(speed: u8) -> Result<(), String> {
    let clamped = speed.clamp(1, 20);
    // Win32 quirk: SPI_SETMOUSESPEED expects the integer value cast directly to pvParam.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_SETMOUSESPEED,
            0,
            clamped as usize as *mut c_void,
            SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
        )
    };
    if ok != 0 {
        Ok(())
    } else {
        Err("Windows rejected the pointer speed update.".to_string())
    }
}

/// Opens Windows Settings -> Bluetooth & devices -> Mouse.
pub fn open_windows_mouse_settings() -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    std::process::Command::new("cmd")
        .args(["/C", "start", "", "ms-settings:mousetouchpad"])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Failed to open Windows Mouse Settings: {e}"))
}

/// Opens classic Control Panel Mouse Properties (`main.cpl`), which shows Enhance pointer precision.
pub fn open_classic_mouse_properties() -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    std::process::Command::new("control")
        .arg("main.cpl")
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Failed to open Mouse Properties: {e}"))
}

enum WinPointerMsg {
    SetPrecision(bool),
    SetSpeed(u8),
}

/// Dedicated background dispatcher so `SystemParametersInfoW(..., SPIF_SENDCHANGE)`
/// never blocks the UI thread or the HID worker thread.
pub struct WinPointerClient {
    tx: std::sync::mpsc::Sender<WinPointerMsg>,
    last_err: Arc<Mutex<Option<String>>>,
}

impl WinPointerClient {
    pub fn spawn() -> Self {
        let (tx, rx) = std::sync::mpsc::channel::<WinPointerMsg>();
        let last_err: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let err_slot = Arc::clone(&last_err);

        let _ = std::thread::Builder::new()
            .name("win-pointer-worker".to_string())
            .spawn(move || {
                while let Ok(first) = rx.recv() {
                    // Coalesce burst changes so only the latest state broadcasts WM_SETTINGCHANGE
                    let mut next_prec = None;
                    let mut next_speed = None;
                    for msg in std::iter::once(first).chain(std::iter::from_fn(|| rx.try_recv().ok()))
                    {
                        match msg {
                            WinPointerMsg::SetPrecision(v) => next_prec = Some(v),
                            WinPointerMsg::SetSpeed(s) => next_speed = Some(s),
                        }
                    }
                    if let Some(v) = next_prec {
                        if let Err(e) = set_win_enhance_precision(v) {
                            if let Ok(mut slot) = err_slot.lock() {
                                *slot = Some(e);
                            }
                        }
                    }
                    if let Some(s) = next_speed {
                        if let Err(e) = set_win_pointer_speed(s) {
                            if let Ok(mut slot) = err_slot.lock() {
                                *slot = Some(e);
                            }
                        }
                    }
                }
            });

        Self { tx, last_err }
    }

    pub fn set_enhance_precision(&self, enabled: bool) {
        let _ = self.tx.send(WinPointerMsg::SetPrecision(enabled));
    }

    pub fn set_pointer_speed(&self, speed: u8) {
        let _ = self.tx.send(WinPointerMsg::SetSpeed(speed.clamp(1, 20)));
    }

    pub fn take_error(&self) -> Option<String> {
        self.last_err.lock().ok().and_then(|mut s| s.take())
    }
}

fn format_robx_tooltip(rv: &RobxTrayView) -> String {
    let dev = if rv.output_name.is_empty() {
        "No Output".to_string()
    } else {
        rv.output_name.clone()
    };
    let status = if !rv.apo_ready {
        "Setup Needed".to_string()
    } else if rv.muted {
        "Muted".to_string()
    } else if !rv.master_enabled {
        format!("Vol {} · Bypassed", rv.vol_pct)
    } else {
        let eq_part = if rv.eq_enabled {
            if rv.active_profile.is_empty() {
                "EQ: On".to_string()
            } else {
                format!("EQ: {}", rv.active_profile)
            }
        } else {
            "EQ: Off".to_string()
        };
        let surr_part = if rv.surround_label.is_empty() || rv.surround_label == "Off" {
            "Rob3D: Off".to_string()
        } else {
            format!("Rob3D: {}", rv.surround_label)
        };
        let eng = if rv.engine_is_robx { "RobX" } else { "Boom3D" };
        format!("{eng} · Vol {} · {eq_part} · {surr_part}", rv.vol_pct)
    };
    format!("RobX · {dev}\n{status}")
}

/// Option A: Supersampled transparent monochrome Spectrum Monolith (3-bar acoustic equalizer)
/// with silky 22 fps fluid animation: pure white center blade & silver outer blades when live,
/// amber center when setup needed, calm low slate when bypassed, and crisp red slash when muted.
fn render_robx_bitmap_sized(rv: &RobxTrayView, phase_secs: f32, peak: f32, size: usize) -> Vec<u8> {
    let size = size.clamp(16, 64);
    let ss: usize = 4;
    let hr = size * ss;
    let coord_scale = 32.0_f32 / hr as f32;

    let sdf_rrect = |px: f32, py: f32, cx: f32, cy: f32, hx: f32, hy: f32, r: f32| -> f32 {
        let qx = (px - cx).abs() - (hx - r);
        let qy = (py - cy).abs() - (hy - r);
        let ox = qx.max(0.0);
        let oy = qy.max(0.0);
        (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r
    };

    let sdf_seg = |px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32, r: f32| -> f32 {
        let pax = px - ax;
        let pay = py - ay;
        let bax = bx - ax;
        let bay = by - ay;
        let h = ((pax * bax + pay * bay) / (bax * bax + bay * bay).max(1e-6)).clamp(0.0, 1.0);
        let dx = pax - bax * h;
        let dy = pay - bay * h;
        (dx * dx + dy * dy).sqrt() - r
    };

    let live = rv.apo_ready && rv.master_enabled && !rv.muted;
    let bypassed = rv.apo_ready && !rv.master_enabled && !rv.muted;
    let setup_needed = !rv.apo_ready && !rv.muted;
    let pk = if live { peak.clamp(0.0, 1.0).powf(0.78) } else { 0.0 };
    let active_beat = live && pk > 0.025;
    let pulse = 0.5 + 0.5 * (phase_secs * 2.6).sin();

    // Exact Option A bottom-anchored 3-bar geometry (in 32x32 logical coordinate space)
    let bot = 27.6_f32;
    let max_h = 22.8_f32;
    let bar_hx = 3.05_f32;
    let bar_rad = 2.65_f32;
    let xs: [f32; 3] = [6.5, 16.0, 25.5];

    // Matches FirmX sidebar `draw_icon_robx_animated` 1:1: energetic reactive blades
    // while music plays, calm slow breathing when idle with no audio playing.
    let fracs: [f32; 3] = if live {
        if active_beat {
            let p1 = 0.5 + 0.5 * (phase_secs * 4.2 + 0.1).sin();
            let p2 = 0.5 + 0.5 * (phase_secs * 5.0 + 1.8).sin();
            let p3 = 0.5 + 0.5 * (phase_secs * 3.7 + 3.4).sin();
            [
                0.40 + (0.24 + 0.22 * pk) * p1,
                0.60 + (0.24 + 0.22 * pk) * p2,
                0.38 + (0.22 + 0.22 * pk) * p3,
            ]
        } else {
            let b = 0.5 + 0.5 * (phase_secs * 1.9).sin();
            [
                0.40 + 0.08 * b,
                0.64 + 0.10 * b,
                0.44 + 0.07 * (1.0 - b),
            ]
        }
    } else if bypassed {
        [0.34, 0.34, 0.34]
    } else if setup_needed {
        [0.54, 0.72 + 0.16 * pulse, 0.62]
    } else {
        // Muted: clear iconic heights under crisp diagonal slash
        [0.56, 0.84, 0.64]
    };

    let primary_rgb = [182.0 / 255.0, 186.0 / 255.0, 196.0 / 255.0];
    let center_white_rgb = [1.0_f32, 1.0_f32, 1.0_f32];
    let amber_rgb = [252.0 / 255.0, 211.0 / 255.0, 77.0 / 255.0];
    let slate_rgb = [138.0 / 255.0, 144.0 / 255.0, 164.0 / 255.0];
    let red_rgb = [248.0 / 255.0, 113.0 / 255.0, 113.0 / 255.0];

    let bar_styles: [([f32; 3], f32); 3] = if rv.muted {
        [(red_rgb, 0.48), (red_rgb, 0.48), (red_rgb, 0.48)]
    } else if bypassed {
        [(slate_rgb, 0.94), (slate_rgb, 0.94), (slate_rgb, 0.94)]
    } else if setup_needed {
        let ab = 0.78 + 0.22 * pulse;
        let a_col = [amber_rgb[0] * ab, amber_rgb[1] * ab, amber_rgb[2] * ab];
        [(primary_rgb, 0.96), (a_col, 1.0), (primary_rgb, 0.96)]
    } else {
        [(primary_rgb, 0.96), (center_white_rgb, 1.0), (primary_rgb, 0.96)]
    };

    let mut rects: [(f32, f32, f32); 3] = [(0.0, 0.0, 0.0); 3];
    for i in 0..3 {
        let bh = (max_h * fracs[i]).max(bar_hx * 2.0);
        let hy = bh * 0.5;
        let cy = bot - hy;
        rects[i] = (xs[i], cy, hy);
    }

    let aa = (coord_scale * 1.15).max(0.12);
    let mut hi = vec![0.0_f32; hr * hr * 4];
    for y in 0..hr {
        let py = (y as f32 + 0.5) * coord_scale;
        for x in 0..hr {
            let px = (x as f32 + 0.5) * coord_scale;
            let mut col = [0.0_f32; 4];

            for i in 0..3 {
                let (bx, bcy, bhy) = rects[i];
                let d = sdf_rrect(px, py, bx, bcy, bar_hx, bhy, bar_rad.min(bhy));
                let cov = ((aa - d) / (2.0 * aa)).clamp(0.0, 1.0);
                if cov > 0.001 {
                    let (rgb, alpha) = bar_styles[i];
                    blend_over_rgba(&mut col, rgb[0], rgb[1], rgb[2], cov * alpha);
                }
            }

            if rv.muted {
                let d_slash = sdf_seg(px, py, 5.2, 26.8, 26.8, 5.2, 1.70);
                let cov_s = ((aa - d_slash) / (2.0 * aa)).clamp(0.0, 1.0);
                if cov_s > 0.001 {
                    blend_over_rgba(&mut col, red_rgb[0], red_rgb[1], red_rgb[2], cov_s);
                }
            }

            let idx = (y * hr + x) * 4;
            hi[idx] = col[0] * col[3];
            hi[idx + 1] = col[1] * col[3];
            hi[idx + 2] = col[2] * col[3];
            hi[idx + 3] = col[3];
        }
    }

    let mut px = vec![0u8; size * size * 4];
    let inv_area = 1.0 / ((ss * ss) as f32);
    for dy in 0..size {
        for dx in 0..size {
            let mut r = 0.0_f32;
            let mut g = 0.0_f32;
            let mut b = 0.0_f32;
            let mut a = 0.0_f32;
            for sy in 0..ss {
                let row = (dy * ss + sy) * hr;
                for sx in 0..ss {
                    let idx = (row + dx * ss + sx) * 4;
                    r += hi[idx];
                    g += hi[idx + 1];
                    b += hi[idx + 2];
                    a += hi[idx + 3];
                }
            }
            let out_i = (dy * size + dx) * 4;
            px[out_i] = ((b * inv_area).clamp(0.0, 1.0) * 255.0).round() as u8;
            px[out_i + 1] = ((g * inv_area).clamp(0.0, 1.0) * 255.0).round() as u8;
            px[out_i + 2] = ((r * inv_area).clamp(0.0, 1.0) * 255.0).round() as u8;
            px[out_i + 3] = ((a * inv_area).clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    }
    px
}

fn render_robx_icon(rv: &RobxTrayView, phase_secs: f32, peak: f32) -> HICON {
    let size = native_tray_icon_size();
    let px = render_robx_bitmap_sized(rv, phase_secs, peak, size);
    bgra_pixels_to_hicon(&px, size)
}

/// Renders context-aware 64x64 BGRA notification badges for Windows' large far-left toast slot
/// while the small top-left header stays the official FirmX logo via `AppUserModelID`.
fn render_notif_icon_bgra(kind: NotifIcon, size: usize) -> Vec<u8> {
    let mut buf = vec![0u8; size * size * 4];
    let blend = |buf: &mut [u8], x: usize, y: usize, r: u8, g: u8, b: u8, a: f32| {
        if x >= size || y >= size || a <= 0.0 {
            return;
        }
        let a = a.clamp(0.0, 1.0);
        let idx = (y * size + x) * 4;
        let da = buf[idx + 3] as f32 / 255.0;
        let out_a = a + da * (1.0 - a);
        if out_a <= 0.0001 {
            return;
        }
        let mix = |sc: u8, dc: u8| -> u8 {
            (((sc as f32 * a) + (dc as f32 * da * (1.0 - a))) / out_a)
                .round()
                .clamp(0.0, 255.0) as u8
        };
        buf[idx] = mix(b, buf[idx]);
        buf[idx + 1] = mix(g, buf[idx + 1]);
        buf[idx + 2] = mix(r, buf[idx + 2]);
        buf[idx + 3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
    };
    let sd_rbox = |px: f32, py: f32, cx: f32, cy: f32, hw: f32, hh: f32, rad: f32| -> f32 {
        let qx = (px - cx).abs() - (hw - rad);
        let qy = (py - cy).abs() - (hh - rad);
        qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - rad
    };
    let sd_seg = |px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32| -> f32 {
        let vx = bx - ax;
        let vy = by - ay;
        let wx = px - ax;
        let wy = py - ay;
        let h = ((wx * vx + wy * vy) / (vx * vx + vy * vy).max(1e-5)).clamp(0.0, 1.0);
        (wx - vx * h).hypot(wy - vy * h)
    };
    let s = size as f32;
    let is_red = matches!(kind, NotifIcon::LowBattery | NotifIcon::MicMuted);
    let (br, bg, bb) = if is_red {
        (248u8, 113u8, 113u8)
    } else {
        (245u8, 245u8, 247u8)
    };

    for y in 0..size {
        for x in 0..size {
            let px = (x as f32 + 0.5) / s;
            let py = (y as f32 + 0.5) / s;
            // Rounded obsidian badge backdrop
            let d_bg = sd_rbox(px, py, 0.5, 0.5, 0.45, 0.45, 0.22);
            let bg_a = (0.5 - d_bg * s).clamp(0.0, 1.0);
            if bg_a > 0.0 {
                if is_red {
                    blend(&mut buf, x, y, 28, 14, 16, bg_a);
                } else {
                    blend(&mut buf, x, y, 16, 17, 22, bg_a);
                }
            }
            let d_bd = (d_bg + 0.022).abs() - 0.014;
            let bd_a = (0.5 - d_bd * s).clamp(0.0, 1.0) * if is_red { 0.72 } else { 0.26 };
            if bd_a > 0.0 {
                blend(&mut buf, x, y, br, bg, bb, bd_a);
            }

            match kind {
                NotifIcon::LowBattery => {
                    // Battery outline + terminal cap + low red bar
                    let body = sd_rbox(px, py, 0.47, 0.5, 0.25, 0.145, 0.04);
                    let stroke_a = (0.5 - (body.abs() - 0.022) * s).clamp(0.0, 1.0);
                    blend(&mut buf, x, y, 248, 113, 113, stroke_a);
                    let cap = sd_rbox(px, py, 0.755, 0.5, 0.028, 0.06, 0.018);
                    blend(&mut buf, x, y, 248, 113, 113, (0.5 - cap * s).clamp(0.0, 1.0));
                    let fill = sd_rbox(px, py, 0.345, 0.5, 0.065, 0.088, 0.018);
                    blend(&mut buf, x, y, 239, 68, 68, (0.5 - fill * s).clamp(0.0, 1.0));
                }
                NotifIcon::Rob3D => {
                    let r = (px - 0.5).hypot(py - 0.5);
                    let dot = (0.5 - (r - 0.075) * s).clamp(0.0, 1.0);
                    blend(&mut buf, x, y, 245, 245, 247, dot);
                    for (rad, al) in [(0.195f32, 0.85f32), (0.31f32, 0.52f32)] {
                        let ring = (0.5 - ((r - rad).abs() - 0.022) * s).clamp(0.0, 1.0) * al;
                        blend(&mut buf, x, y, 245, 245, 247, ring);
                    }
                }
                NotifIcon::MicOn | NotifIcon::MicMuted => {
                    let (mr, mg, mb) = if kind == NotifIcon::MicMuted {
                        (161u8, 161u8, 170u8)
                    } else {
                        (245u8, 245u8, 247u8)
                    };
                    let cap = sd_rbox(px, py, 0.5, 0.39, 0.09, 0.16, 0.09);
                    blend(&mut buf, x, y, mr, mg, mb, (0.5 - cap * s).clamp(0.0, 1.0));
                    let dr = (px - 0.5).hypot(py - 0.44);
                    let arc = if py >= 0.44 {
                        (0.5 - ((dr - 0.175).abs() - 0.022) * s).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    blend(&mut buf, x, y, mr, mg, mb, arc);
                    let stem = sd_seg(px, py, 0.5, 0.62, 0.5, 0.74) - 0.022;
                    let base = sd_seg(px, py, 0.38, 0.74, 0.62, 0.74) - 0.022;
                    blend(&mut buf, x, y, mr, mg, mb, (0.5 - stem.min(base) * s).clamp(0.0, 1.0));
                    if kind == NotifIcon::MicMuted {
                        let sl = sd_seg(px, py, 0.25, 0.24, 0.75, 0.76) - 0.03;
                        blend(&mut buf, x, y, 248, 113, 113, (0.5 - sl * s).clamp(0.0, 1.0));
                    }
                }
                NotifIcon::Update => {
                    let shaft = sd_seg(px, py, 0.5, 0.24, 0.5, 0.60) - 0.03;
                    let l_arr = sd_seg(px, py, 0.35, 0.47, 0.5, 0.62) - 0.03;
                    let r_arr = sd_seg(px, py, 0.65, 0.47, 0.5, 0.62) - 0.03;
                    let tray = sd_seg(px, py, 0.29, 0.73, 0.71, 0.73) - 0.028;
                    let d = shaft.min(l_arr).min(r_arr).min(tray);
                    blend(&mut buf, x, y, 245, 245, 247, (0.5 - d * s).clamp(0.0, 1.0));
                }
                NotifIcon::FirmX => {}
            }
        }
    }
    buf
}

fn bgra_pixels_to_hicon(px: &[u8], size: usize) -> HICON {
    unsafe {
        let mut bmi: BITMAPINFO = zeroed();
        bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = size as i32;
        bmi.bmiHeader.biHeight = -(size as i32); // top-down
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;

        let mut bits_ptr: *mut c_void = null_mut();
        let hbm_color: HBITMAP =
            CreateDIBSection(null_mut(), &bmi, DIB_RGB_COLORS, &mut bits_ptr, null_mut(), 0);
        if !hbm_color.is_null() && !bits_ptr.is_null() {
            std::ptr::copy_nonoverlapping(px.as_ptr(), bits_ptr as *mut u8, px.len());
        }

        // Win32 monochrome mask rows must be WORD-aligned (safe for 16, 20, 24, 32, ...)
        let mask_stride = ((size + 15) / 16) * 2;
        let mask_bytes = vec![0u8; mask_stride * size];
        let hbm_mask: HBITMAP =
            CreateBitmap(size as i32, size as i32, 1, 1, mask_bytes.as_ptr() as *const c_void);

        let ii = ICONINFO {
            fIcon: TRUE,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: hbm_mask,
            hbmColor: hbm_color,
        };
        let icon = CreateIconIndirect(&ii);
        if !hbm_color.is_null() {
            DeleteObject(hbm_color as _);
        }
        if !hbm_mask.is_null() {
            DeleteObject(hbm_mask as _);
        }
        icon
    }
}

fn render_battery_icon(v: &TrayView, phase_secs: f32, burst_t: Option<f32>) -> HICON {
    let size = native_tray_icon_size();
    let px = render_battery_bitmap_sized(v, phase_secs, burst_t, size);
    bgra_pixels_to_hicon(&px, size)
}

fn zeroed_nid() -> NOTIFYICONDATAW {
    unsafe { zeroed() }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn battery_100_icon_fills_full_width_and_keeps_open_zeros() {
        let view = TrayView {
            receiver_connected: true,
            mouse_online: true,
            battery_pct: Some(100),
            ..Default::default()
        };
        let px = render_battery_bitmap(&view, 0.0, None);
        let alpha = |x: usize, y: usize| -> u8 { px[(y * 32 + x) * 4 + 3] };
        let is_bright = |x: usize, y: usize| -> bool {
            let idx = (y * 32 + x) * 4;
            px[idx + 2] > 180 && px[idx + 3] > 180
        };
        // Fully transparent corners (no opaque black background square)
        assert_eq!(alpha(0, 0), 0, "top-left corner must be transparent");
        assert_eq!(alpha(31, 0), 0, "top-right corner must be transparent");
        // '1' spans left side, second '0' reaches right edge, inner zero centers stay open
        assert!(is_bright(4, 11) || is_bright(5, 11) || is_bright(6, 11), "'1' stem should be bright on left side");
        assert!(is_bright(29, 11));
        assert!(!is_bright(13, 11), "first 0 center should stay open");
        assert!(!is_bright(25, 11), "second 0 center should stay open");
    }

    #[test]
    fn tray_icon_charging_and_low_battery_animate_smoothly() {
        let chg = TrayView {
            receiver_connected: true,
            mouse_online: true,
            battery_pct: Some(72),
            charging: true,
            ..Default::default()
        };
        let f0 = render_battery_bitmap(&chg, 0.0, None);
        let f1 = render_battery_bitmap(&chg, 0.55, None);
        assert_ne!(f0, f1, "charging animation frames should differ");
        // Verify emerald bar pixels exist on row y=27
        let has_emerald = (2..22).any(|x| {
            let i = (27 * 32 + x) * 4;
            let (b, g, r, a) = (f0[i], f0[i + 1], f0[i + 2], f0[i + 3]);
            a > 200 && g > r + 40 && g > b
        });
        assert!(has_emerald, "charging bar should render emerald pixels");

        let low = TrayView {
            receiver_connected: true,
            mouse_online: true,
            battery_pct: Some(12),
            low_battery_alert: true,
            ..Default::default()
        };
        let l0 = render_battery_bitmap(&low, 0.0, None);
        let l1 = render_battery_bitmap(&low, 0.55, None);
        assert_ne!(l0, l1, "low-battery alert animation should pulse");
        let max_g = |buf: &[u8]| -> u8 {
            (0..32)
                .map(|x| buf[(27 * 32 + x) * 4 + 1])
                .max()
                .unwrap_or(0)
        };
        assert_ne!(
            max_g(&l0),
            max_g(&l1),
            "low-battery pulse should modulate bar tint"
        );
    }

    #[test]
    fn notification_icons_render_distinct_crisp_bitmaps() {
        let lb = render_notif_icon_bgra(NotifIcon::LowBattery, 64);
        let r3 = render_notif_icon_bgra(NotifIcon::Rob3D, 64);
        let mo = render_notif_icon_bgra(NotifIcon::MicOn, 64);
        let mm = render_notif_icon_bgra(NotifIcon::MicMuted, 64);
        let up = render_notif_icon_bgra(NotifIcon::Update, 64);
        assert_eq!(lb.len(), 64 * 64 * 4);
        assert_ne!(lb, r3);
        assert_ne!(r3, mo);
        assert_ne!(mo, mm);
        assert_ne!(mo, up);
        assert!(lb[3] < 20, "corner must remain transparent");
    }

    #[test]
    fn native_sized_tray_bitmaps_stay_transparent_and_crisp() {
        let view = TrayView {
            receiver_connected: true,
            mouse_online: true,
            battery_pct: Some(50),
            ..Default::default()
        };
        for sz in [16usize, 20, 24, 32] {
            let px = render_battery_bitmap_sized(&view, 0.0, None, sz);
            assert_eq!(px.len(), sz * sz * 4);
            // Corners remain clear (no opaque box background or clipped glyph corners)
            assert!(px[3] < 40, "size={sz} top-left should stay transparent, got {}", px[3]);
            assert!(
                px[(sz - 1) * 4 + 3] < 40,
                "size={sz} top-right should stay transparent, got {}",
                px[(sz - 1) * 4 + 3]
            );
            // Bottom gauge bar has solid opaque pixels on the row around y=27.6/32
            let bar_y = ((27.6_f32 / 32.0) * sz as f32).floor() as usize;
            let bar_mid = (bar_y * sz + sz / 4) * 4;
            assert!(px[bar_mid + 3] > 200, "size={sz} gauge bar should be crisp & opaque");
        }
        // Check awake vs asleep dimming (idle icon must be clearly dimmer in RGB while staying solid & readable)
        let asleep = TrayView {
            receiver_connected: true,
            mouse_online: false,
            battery_pct: Some(50),
            ..Default::default()
        };
        let awake_px = render_battery_bitmap_sized(&view, 0.0, None, 16);
        let asleep_px = render_battery_bitmap_sized(&asleep, 0.0, None, 16);
        let max_red = |buf: &[u8]| buf.chunks_exact(4).map(|p| p[2]).max().unwrap_or(0);
        let max_alpha = |buf: &[u8]| buf.chunks_exact(4).map(|p| p[3]).max().unwrap_or(0);
        assert!(
            max_red(&asleep_px) < (max_red(&awake_px) as f32 * 0.65) as u8,
            "asleep icon should be visibly darker than awake: asleep_r={} awake_r={}",
            max_red(&asleep_px),
            max_red(&awake_px)
        );
        assert!(
            max_alpha(&asleep_px) >= 200,
            "asleep icon must stay solid and visible, not faded invisible: alpha={}",
            max_alpha(&asleep_px)
        );
        // Check 100% keeps open zero centers even at native 16x16
        let full = TrayView {
            receiver_connected: true,
            mouse_online: true,
            battery_pct: Some(100),
            ..Default::default()
        };
        let px16 = render_battery_bitmap_sized(&full, 0.0, None, 16);
        assert_eq!(px16[3], 0);
        let any_left_bright = (0..4).any(|x| (2..10).any(|y| px16[(y * 16 + x) * 4 + 2] > 140));
        let any_right_bright = (12..16).any(|x| (2..10).any(|y| px16[(y * 16 + x) * 4 + 2] > 140));
        assert!(any_left_bright, "16x16 '1' stroke should be visible");
        assert!(any_right_bright, "16x16 right '0' edge should be visible");
    }

    #[test]
    fn low_battery_chime_wav_is_valid_and_gentle() {
        let wav = build_low_battery_chime_wav();
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(&wav[12..16], b"fmt ");
        assert_eq!(&wav[36..40], b"data");
        let riff_len = u32::from_le_bytes([wav[4], wav[5], wav[6], wav[7]]) as usize;
        assert_eq!(riff_len + 8, wav.len());
        let data_len = u32::from_le_bytes([wav[40], wav[41], wav[42], wav[43]]) as usize;
        assert_eq!(data_len, wav.len() - 44);
        assert!(data_len > 90_000, "triple chime should span ~2.55s at 22.05 kHz");

        let mut peak = 0i32;
        for chunk in wav[44..].chunks_exact(2) {
            let s = i16::from_le_bytes([chunk[0], chunk[1]]) as i32;
            peak = peak.max(s.abs());
        }
        assert!(peak > 4_000, "chime peak should be clearly audible ({peak})");
        assert!(peak < 22_000, "chime should stay gentle without clipping ({peak})");
    }

    #[test]
    fn robx_option_a_tray_icon_renders_transparent_monolith_bars_and_animates_smoothly() {
        let live = RobxTrayView {
            apo_ready: true,
            has_output: true,
            master_enabled: true,
            engine_is_robx: true,
            eq_enabled: true,
            surround_label: "Off".to_string(),
            active_profile: "robroidx".to_string(),
            output_name: "Studio Pro WHG03P".to_string(),
            vol_pct: 84,
            muted: false,
            is_auto_output: true,
            ..Default::default()
        };
        let tip = format_robx_tooltip(&live);
        assert!(tip.contains("RobX · Studio Pro WHG03P"));
        assert!(tip.contains("Vol 84"));
        assert!(tip.contains("EQ: robroidx"));

        // Verify live Option A icon slows down calmly when idle and runs 45 ms (~22 fps) with audio
        let f0 = render_robx_bitmap_sized(&live, 0.0, 0.65, 32);
        let f1 = render_robx_bitmap_sized(&live, 0.35, 0.65, 32);
        assert_ne!(f0, f1, "live Option A RobX tray icon should animate smoothly across frames");
        assert_eq!(desired_robx_timer_ms(&live, 0.0), 110);
        assert_eq!(desired_robx_timer_ms(&live, 0.65), 45);

        for sz in [16usize, 20, 24, 32] {
            let px = render_robx_bitmap_sized(&live, 0.0, 0.65, sz);
            assert_eq!(px.len(), sz * sz * 4);
            // Fully transparent corners (no squircle background box!)
            assert_eq!(px[3], 0, "size={sz} top-left corner should be fully transparent");
            assert_eq!(px[(sz - 1) * 4 + 3], 0, "size={sz} top-right corner should be transparent");
            // Center pillar is crisp pure white (brighter than outer silver pillars)
            let mid_y = ((20.0_f32 / 32.0) * sz as f32).floor() as usize;
            let c_idx = (mid_y * sz + (sz / 2)) * 4;
            assert!(
                px[c_idx] > 235 && px[c_idx + 1] > 235 && px[c_idx + 2] > 235 && px[c_idx + 3] > 220,
                "size={sz} center Option A pillar should be pure monochrome white"
            );
            // Left pillar is crisp monochrome silver-white (slightly softer than pure white center blade)
            let left_x = ((6.5_f32 / 32.0) * sz as f32).floor() as usize;
            let l_idx = (mid_y * sz + left_x) * 4;
            assert!(
                px[l_idx] >= 160
                    && px[l_idx + 1] >= 160
                    && px[l_idx + 2] >= 160
                    && px[l_idx + 3] >= 210
                    && px[c_idx + 2] > px[l_idx + 2],
                "size={sz} left Option A pillar should be crisp monochrome silver"
            );
        }

        // Muted renders crimson diagonal slash and stops timer
        let mut muted = live.clone();
        muted.muted = true;
        assert_eq!(desired_robx_timer_ms(&muted, 0.0), 0);
        let m_px = render_robx_bitmap_sized(&muted, 0.0, 0.0, 32);
        let c_idx = (16 * 32 + 16) * 4;
        assert!(
            m_px[c_idx + 2] > m_px[c_idx + 1].saturating_add(60) && m_px[c_idx + 3] > 200,
            "muted Option A diagonal slash should be crimson"
        );
        assert!(format_robx_tooltip(&muted).contains("Muted"));

        // Bypassed renders calm low slate bars and stays static
        let mut bypass = live.clone();
        bypass.master_enabled = false;
        assert_eq!(desired_robx_timer_ms(&bypass, 0.0), 0);
        let b_px = render_robx_bitmap_sized(&bypass, 0.0, 0.0, 32);
        assert_ne!(b_px, render_robx_bitmap_sized(&live, 0.0, 0.0, 32));
        assert!(format_robx_tooltip(&bypass).contains("Bypassed"));
    }
}
