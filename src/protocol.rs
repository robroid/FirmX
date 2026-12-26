//! Compx 0x3554 / WCH CH32V305 17-byte HID wire protocol codec
//! for the Ajazz AJ139 Pro 4K (nRF52840 + PAW3395).

#![allow(dead_code)]

use serde::{Deserialize, Serialize};

pub const VID_COMPX: u16 = 0x3554;
pub const WIRED_PIDS: &[u16] = &[0xF500, 0xF566, 0xF546];
pub const DONGLE_4K_PIDS: &[u16] = &[0xF567, 0xF5D5];
pub const KNOWN_PIDS: &[u16] = &[
    0xF567, // AJAZZ 2.4G 4K receiver
    0xF501, 0xF564, 0xF545, 0xF547, 0xF5D5, // Other Compx Ajazz dongles (1K & 4K/8K)
    0xF500, 0xF566, 0xF546, // Wired mode PIDs
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ConnectionKind {
    #[default]
    Disconnected,
    Wired,
    Dongle1K,
    Dongle4K,
}

impl ConnectionKind {
    pub fn has_receiver_led(self) -> bool {
        matches!(self, Self::Dongle4K)
    }

    pub fn supports_high_polling(self) -> bool {
        matches!(self, Self::Dongle4K)
    }

    pub fn badge(self) -> &'static str {
        match self {
            Self::Disconnected => "NO RECEIVER",
            Self::Wired => "WIRED USB",
            Self::Dongle1K => "1K RECEIVER",
            Self::Dongle4K => "4K RECEIVER",
        }
    }
}

pub const USAGE_PAGE_VENDOR: u16 = 0xFF02;
pub const USAGE_VENDOR: u16 = 0x0002;
pub const REPORT_ID: u8 = 0x08;
pub const REPORT_LEN: usize = 17;
pub const CHECKSUM_TARGET: u8 = 0x55;

// Verified opcodes (0x09 factory reset and 0x0D DFU bootloader intentionally omitted for safety)
pub const OP_PC_DRIVER_STATUS: u8 = 0x02;
pub const OP_READ_ONLINE: u8 = 0x03;
pub const OP_READ_BATTERY: u8 = 0x04;
pub const OP_WRITE_FLASH: u8 = 0x07;
pub const OP_READ_FLASH: u8 = 0x08;
pub const OP_READ_VERSION: u8 = 0x12;
pub const OP_SET_DONGLE_LED: u8 = 0x14;
pub const OP_GET_DONGLE_LED: u8 = 0x15;
pub const OP_SET_LONG_RANGE: u8 = 0x16;
pub const OP_GET_LONG_RANGE: u8 = 0x17;

// Verified flash addresses (AJ139 Pro 4K / PAW3395)
pub const ADDR_POLLING_RATE: u16 = 0x0000;
pub const ADDR_DPI_COUNT: u16 = 0x0002;
pub const ADDR_DPI_ACTIVE: u16 = 0x0004;
pub const ADDR_LOD: u16 = 0x000A;
pub const ADDR_DPI_TABLE: u16 = 0x000C; // 6/8 x 4 bytes
pub const ADDR_DPI_COLORS: u16 = 0x002C; // 6/8 x 4 bytes
pub const ADDR_DPI_LED: u16 = 0x004C; // 8 bytes
pub const ADDR_BUTTONS: u16 = 0x0060; // 6 x 4 bytes (up to 16)
pub const ADDR_ADV_PARAMS: u16 = 0x00A9; // 10 bytes: debounce, motion_sync, sleep, angle_snap, ripple
pub const ADDR_PERF_PARAMS: u16 = 0x00B5; // 6 bytes: peak_en, peak_time, sensor_mode

pub const POLLING_RATES: &[u16] = &[125, 250, 500, 1000, 2000, 4000];

pub const SLEEP_OPTIONS_SECS: &[(u16, &str)] = &[
    (10, "10 sec"),
    (30, "30 sec"),
    (60, "1 min"),
    (300, "5 min"),
    (600, "10 min"),
    (900, "15 min"),
    (1200, "20 min"),
    (1800, "30 min"),
    (2400, "40 min"),
];

pub const PEAK_TIME_OPTIONS_SECS: &[(u16, &str)] = &[
    (30, "30 sec"),
    (60, "1 min"),
    (120, "2 min"),
    (300, "5 min"),
    (600, "10 min"),
    (900, "15 min"),
];

pub const BUTTON_SLOT_NAMES: &[&str; 6] = &[
    "Left Click",
    "Right Click",
    "Middle Click",
    "Side Back",
    "Side Forward",
    "DPI Button",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ButtonAction {
    pub kind: u8,
    pub code: u8,
}

impl ButtonAction {
    pub const LEFT: Self = Self { kind: 0x01, code: 0x01 };

    pub const PRESETS: &'static [(Self, &'static str)] = &[
        (Self { kind: 0x01, code: 0x01 }, "Left Click"),
        (Self { kind: 0x01, code: 0x02 }, "Right Click"),
        (Self { kind: 0x01, code: 0x04 }, "Middle Click"),
        (Self { kind: 0x01, code: 0x08 }, "Back"),
        (Self { kind: 0x01, code: 0x10 }, "Forward"),
        (Self { kind: 0x02, code: 0x01 }, "DPI Loop"),
        (Self { kind: 0x02, code: 0x02 }, "DPI +"),
        (Self { kind: 0x02, code: 0x03 }, "DPI -"),
        (Self { kind: 0x07, code: 0x00 }, "Polling Rate Switch"),
        (Self { kind: 0x00, code: 0x00 }, "Disabled"),
    ];

    pub fn label(self) -> String {
        for (preset, name) in Self::PRESETS {
            if *preset == self {
                return (*name).to_string();
            }
        }
        match self.kind {
            0x04 => format!("Fire Key (0x{:02X})", self.code),
            0x05 => format!("Key / Media (0x{:02X})", self.code),
            0x06 => format!("Macro #{}", self.code),
            0x0A => format!("DPI Lock (0x{:02X})", self.code),
            _ => format!("Custom (0x{:02X}:0x{:02X})", self.kind, self.code),
        }
    }

    pub fn encode(self) -> [u8; 4] {
        sum55_word(self.kind, self.code, 0x00)
    }

    pub fn decode(bytes: &[u8]) -> Self {
        Self {
            kind: bytes.first().copied().unwrap_or(0),
            code: bytes.get(1).copied().unwrap_or(0),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DpiStage {
    pub x: u16,
    pub y: u16,
    pub color: [u8; 3],
}

impl Default for DpiStage {
    fn default() -> Self {
        Self {
            x: 800,
            y: 800,
            color: [0, 255, 0],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DpiLedMode {
    Off = 0,
    Fixed = 1,
    Flicker = 2,
}

impl DpiLedMode {
    pub fn from_u8(v: u8, enabled: bool) -> Self {
        if !enabled {
            return Self::Off;
        }
        match v {
            1 => Self::Fixed,
            2 => Self::Flicker,
            _ => Self::Off,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Fixed => "Fixed",
            Self::Flicker => "Flicker",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SensorMode {
    LowPower = 0,
    HighPerformance = 1,
    Corded = 2,
}

impl SensorMode {
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::HighPerformance,
            2 => Self::Corded,
            _ => Self::LowPower,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::LowPower => "Low Power (LP)",
            Self::HighPerformance => "High Power (HP)",
            Self::Corded => "Max Power",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MouseConfig {
    pub polling_hz: u16,
    pub dpi_count: u8,
    pub dpi_active: u8,
    pub dpi_stages: [DpiStage; 6],
    pub dpi_led_mode: DpiLedMode,
    pub dpi_led_brightness: u8,
    pub dpi_led_speed: u8,
    pub lod_mm: u8,
    pub debounce_ms: u8,
    pub motion_sync: bool,
    pub sleep_seconds: u16,
    pub angle_snapping: bool,
    pub ripple_control: bool,
    pub peak_perf_enabled: bool,
    pub peak_perf_seconds: u16,
    pub sensor_mode: SensorMode,
    pub long_range: bool,
    pub buttons: [ButtonAction; 6],
}

impl Default for MouseConfig {
    fn default() -> Self {
        Self {
            polling_hz: 1000,
            dpi_count: 4,
            dpi_active: 0,
            dpi_stages: [
                DpiStage { x: 400, y: 400, color: [255, 0, 0] },
                DpiStage { x: 800, y: 800, color: [0, 255, 0] },
                DpiStage { x: 1600, y: 1600, color: [0, 0, 255] },
                DpiStage { x: 3200, y: 3200, color: [0, 255, 255] },
                DpiStage { x: 2400, y: 2400, color: [255, 255, 0] },
                DpiStage { x: 3200, y: 3200, color: [255, 0, 255] },
            ],
            dpi_led_mode: DpiLedMode::Fixed,
            dpi_led_brightness: 60,
            dpi_led_speed: 5,
            lod_mm: 1,
            debounce_ms: 8,
            motion_sync: false,
            sleep_seconds: 60,
            angle_snapping: false,
            ripple_control: false,
            peak_perf_enabled: false,
            peak_perf_seconds: 60,
            sensor_mode: SensorMode::HighPerformance,
            long_range: false,
            buttons: [
                ButtonAction { kind: 0x01, code: 0x01 },
                ButtonAction { kind: 0x01, code: 0x02 },
                ButtonAction { kind: 0x01, code: 0x04 },
                ButtonAction { kind: 0x01, code: 0x08 },
                ButtonAction { kind: 0x01, code: 0x10 },
                ButtonAction { kind: 0x02, code: 0x01 },
            ],
        }
    }
}

pub fn opcode_name(op: u8) -> &'static str {
    match op {
        OP_PC_DRIVER_STATUS => "SetPCDriverStatus",
        OP_READ_ONLINE => "ReadOnline",
        OP_READ_BATTERY => "ReadBattery",
        OP_WRITE_FLASH => "WriteFlash",
        OP_READ_FLASH => "ReadFlash",
        OP_READ_VERSION => "ReadVersion",
        OP_SET_DONGLE_LED => "Set4KDongleRGB",
        OP_GET_DONGLE_LED => "Get4KDongleRGB",
        OP_SET_LONG_RANGE => "SetLongRangeMode",
        OP_GET_LONG_RANGE => "GetLongRangeMode",
        _ => "Unknown",
    }
}

pub fn dongle_mode_name(mode: u8) -> &'static str {
    match mode {
        1 => "Connection & Polling Rate",
        2 => "Battery State",
        3 => "OFF (Low-Battery Warning Only)",
        _ => "Custom / Undocumented",
    }
}

pub fn frame_checksum(frame: &[u8; REPORT_LEN]) -> u8 {
    let sum: u8 = frame[..16].iter().fold(0u8, |acc, &b| acc.wrapping_add(b));
    CHECKSUM_TARGET.wrapping_sub(sum)
}

pub fn verify_checksum(frame: &[u8; REPORT_LEN]) -> bool {
    let sum: u8 = frame.iter().fold(0u8, |acc, &b| acc.wrapping_add(b));
    sum == CHECKSUM_TARGET
}

pub fn build_frame(op: u8, addr: u16, data: &[u8], expect_len: Option<u8>) -> [u8; REPORT_LEN] {
    let mut frame = [0u8; REPORT_LEN];
    frame[0] = REPORT_ID;
    frame[1] = op;
    frame[2] = 0x00;
    frame[3] = (addr >> 8) as u8;
    frame[4] = (addr & 0xFF) as u8;
    let copy_len = data.len().min(10);
    frame[5] = expect_len.unwrap_or(copy_len as u8);
    frame[6..6 + copy_len].copy_from_slice(&data[..copy_len]);
    frame[16] = frame_checksum(&frame);
    frame
}

pub fn val_pair(val: u8) -> [u8; 2] {
    [val, CHECKSUM_TARGET.wrapping_sub(val)]
}

pub fn sum55_word(b0: u8, b1: u8, b2: u8) -> [u8; 4] {
    let sum = b0.wrapping_add(b1).wrapping_add(b2);
    [b0, b1, b2, CHECKSUM_TARGET.wrapping_sub(sum)]
}

pub fn polling_to_code(hz: u16) -> u8 {
    match hz {
        125 => 0x08,
        250 => 0x04,
        500 => 0x02,
        1000 => 0x01,
        2000 => 0x10,
        4000 => 0x20,
        8000 => 0x40,
        _ => 0x01,
    }
}

pub fn code_to_polling(code: u8) -> u16 {
    match code {
        0x08 => 125,
        0x04 => 250,
        0x02 => 500,
        0x01 => 1000,
        0x10 => 2000,
        0x20 => 4000,
        0x40 => 8000,
        _ => 1000,
    }
}

/// PAW3395 DPI encoding (50..=26000 in steps of 50).
/// Verified against live AJ139 Pro 4K flash dump (e.g. 1200 -> 17 17 00 27, 26000 -> 07 07 88 BF).
pub fn encode_paw3395_dpi(x_dpi: u16, y_dpi: u16) -> [u8; 4] {
    let clamp_code = |d: u16| -> u16 {
        let clamped = d.clamp(50, 26_000);
        ((clamped + 25) / 50).saturating_sub(1).min(519)
    };
    let xc = clamp_code(x_dpi);
    let yc = clamp_code(y_dpi);
    let x_lo = (xc & 0xFF) as u8;
    let y_lo = (yc & 0xFF) as u8;
    let x_hi = ((xc >> 8) & 0x03) as u8;
    let y_hi = ((yc >> 8) & 0x03) as u8;
    let mode = ((y_hi << 2) << 4) | (x_hi << 2);
    sum55_word(x_lo, y_lo, mode)
}

pub fn decode_paw3395_dpi(word: &[u8]) -> (u16, u16) {
    if word.len() < 3 {
        return (800, 800);
    }
    let x_lo = word[0] as u16;
    let y_lo = word[1] as u16;
    let mode = word[2];
    let x_hi = (((mode & 0x0F) >> 2) & 0x03) as u16;
    let y_hi = (((mode >> 4) >> 2) & 0x03) as u16;
    let x = (((x_hi << 8) | x_lo) + 1) * 50;
    let y = (((y_hi << 8) | y_lo) + 1) * 50;
    (x.clamp(50, 26_000), y.clamp(50, 26_000))
}

pub fn encode_dpi_led(mode: DpiLedMode, brightness: u8, speed: u8) -> [u8; 8] {
    let m = val_pair(mode as u8);
    let b = val_pair(brightness);
    let s = val_pair(speed.clamp(1, 5));
    let e = val_pair(if mode == DpiLedMode::Off { 0 } else { 1 });
    [m[0], m[1], b[0], b[1], s[0], s[1], e[0], e[1]]
}

pub fn format_hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn parse_hex_10(input: &str) -> Result<[u8; 10], String> {
    let clean: String = input.chars().filter(|c| !c.is_whitespace() && *c != ',' && *c != ':').collect();
    if clean.len() != 20 {
        return Err(format!("Expected 20 hex characters (10 bytes), got {}", clean.len()));
    }
    let mut out = [0u8; 10];
    for i in 0..10 {
        out[i] = u8::from_str_radix(&clean[i * 2..i * 2 + 2], 16)
            .map_err(|_| format!("Invalid hex byte at index {i}"))?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksum_matches_live_captures() {
        let online_reply = [0x08, 0x03, 0x00, 0x00, 0x00, 0x01, 0x01, 0x1b, 0xa1, 0x83, 0, 0, 0, 0, 0, 0, 0x09];
        assert!(verify_checksum(&online_reply));

        let led_reply = [0x08, 0x15, 0x00, 0x00, 0x00, 0x0a, 0x02, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00, 0xff, 0x00, 0x00, 0x32];
        assert!(verify_checksum(&led_reply));

        let bat_req = build_frame(OP_READ_BATTERY, 0, &[], None);
        assert_eq!(bat_req[16], 0x49);
        assert!(verify_checksum(&bat_req));
    }

    #[test]
    fn paw3395_dpi_roundtrip_matches_flash_dump() {
        assert_eq!(encode_paw3395_dpi(1200, 1200), [0x17, 0x17, 0x00, 0x27]);
        assert_eq!(decode_paw3395_dpi(&[0x17, 0x17, 0x00, 0x27]), (1200, 1200));

        assert_eq!(encode_paw3395_dpi(26000, 26000), [0x07, 0x07, 0x88, 0xBF]);
        assert_eq!(decode_paw3395_dpi(&[0x07, 0x07, 0x88, 0xBF]), (26000, 26000));

        assert_eq!(encode_paw3395_dpi(400, 400), [0x07, 0x07, 0x00, 0x47]);
        assert_eq!(encode_paw3395_dpi(2400, 2400), [0x2F, 0x2F, 0x00, 0xF7]);
        assert_eq!(encode_paw3395_dpi(800, 1600), [0x0F, 0x1F, 0x00, 0x27]);
        assert_eq!(decode_paw3395_dpi(&[0x0F, 0x1F, 0x00, 0x27]), (800, 1600));
    }

    #[test]
    fn parse_hex_works() {
        let parsed = parse_hex_10("02 ff ff ff ff ff 00 ff 00 00").unwrap();
        assert_eq!(parsed, [0x02, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00, 0xff, 0x00, 0x00]);
    }
}
