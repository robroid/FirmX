//! Pure-Rust DSP, RobX Audio Engine (`Rob3D` + `Mic Studio`), and Equalizer APO integration.
//! Synthesizes clean 48 kHz binaural 7.1 HRTF convolution kernels, deploys the native
//! `RobX_DSP.dll` 64-bit VST2 plugin into Equalizer APO's config folder, writes lock-free
//! `robx_live.bin` parameter updates, and scopes configs cleanly to the chosen devices.

use robx_dsp::{fnv1a_32, MicEffectId, RobXLiveParams, DSP_ENGINE_BOOM3D, DSP_ENGINE_ROBX, SPK_ALL};
use serde::{Deserialize, Serialize};
use std::f32::consts::PI;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Once, OnceLock};

pub const EQ_APO_INSTALLER_URL: &str =
    "https://sourceforge.net/projects/equalizerapo/files/1.4.2/EqualizerAPO-x64-1.4.2.exe/download";
pub const EQ_APO_PRE_MIX_CLSID: &str = "{EACD2258-FCAC-4FF4-B36D-419E924A6D79}";
pub const EQ_APO_POST_MIX_CLSID: &str = "{EC1CC9CE-FAED-4822-828A-82A81A6F018F}";
pub const EQ_APO_DEFAULT_MODE_CLSID: &str = "{C18E2F7E-933D-4965-B7D1-1EEF228D2AF3}";

pub const EQ_BAND_FREQS: [u32; 10] = [32, 63, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];
pub const EQ_BAND_LABELS: [&str; 10] = [
    "32 Hz", "63 Hz", "125 Hz", "250 Hz", "500 Hz", "1 kHz", "2 kHz", "4 kHz", "8 kHz", "16 kHz",
];
pub const EQ_BAND_Q: f32 = 1.01;

static LIVE_SEQ_COUNTER: OnceLock<AtomicU32> = OnceLock::new();

/// Seeds the live parameter sequence uniquely per FirmX launch so restarting FirmX
/// while `audiodg.exe` stays alive can never collide with a previous session's `seq`.
pub(crate) fn next_live_seq() -> u32 {
    let ctr = LIVE_SEQ_COUNTER.get_or_init(|| {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x5A5A_1234);
        let pid = std::process::id() as u64;
        let seed = ((nanos ^ nanos.rotate_right(17) ^ pid.wrapping_mul(0x9E37_79B9)) & 0x7FFF_FFFF)
            as u32;
        AtomicU32::new(seed.max(1))
    });
    loop {
        let v = ctr.fetch_add(1, Ordering::Relaxed);
        if v != 0 && v != u32::MAX {
            return v;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum EqPreset {
    #[default]
    StudioFlat,
    RobRoidX,
    RobRoid,
    RobRoidSoft,
    FpsFootsteps,
    WarmMusic,
    Cinema,
    VocalClarity,
    Custom,
}

impl EqPreset {
    #[allow(dead_code)]
    pub const ALL: [EqPreset; 9] = [
        EqPreset::StudioFlat,
        EqPreset::RobRoidX,
        EqPreset::RobRoid,
        EqPreset::RobRoidSoft,
        EqPreset::FpsFootsteps,
        EqPreset::WarmMusic,
        EqPreset::Cinema,
        EqPreset::VocalClarity,
        EqPreset::Custom,
    ];

    pub const BUILTINS: [EqPreset; 5] = [
        EqPreset::StudioFlat,
        EqPreset::FpsFootsteps,
        EqPreset::WarmMusic,
        EqPreset::Cinema,
        EqPreset::VocalClarity,
    ];

    pub fn is_legacy_robroid(self) -> bool {
        matches!(self, Self::RobRoidX | Self::RobRoid | Self::RobRoidSoft)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::StudioFlat => "Studio Flat",
            Self::RobRoidX => "robroidx",
            Self::RobRoid => "RobRoid",
            Self::RobRoidSoft => "robroid",
            Self::FpsFootsteps => "FPS Footsteps",
            Self::WarmMusic => "Warm Music",
            Self::Cinema => "Cinema",
            Self::VocalClarity => "Vocal",
            Self::Custom => "Custom",
        }
    }

    pub fn gains_db(self) -> [f32; 10] {
        match self {
            Self::StudioFlat => [0.0; 10],
            // Imported directly from user's personal Boom 3D 'My Presets' (BoomDB.sqlite)
            Self::RobRoidX => [2.7, 3.6, 6.1, -2.7, 3.0, -2.3, -1.4, 1.2, 8.9, 9.6],
            Self::RobRoid => [5.4, 2.5, -6.8, -1.2, -1.2, -0.7, -1.2, 4.0, 6.9, 12.0],
            Self::RobRoidSoft => [5.0, 2.5, -4.5, -1.0, -1.0, -0.5, -1.0, 4.0, 5.5, 8.0],
            // Tight sub/mud cut to declutter explosions, crisp 2k-8k lift for footsteps & reloads
            Self::FpsFootsteps => [-3.0, -2.5, -2.0, -1.0, 0.5, 1.5, 3.5, 4.5, 3.0, 1.0],
            // Clean V-curve tuned for 50 mm drivers without harsh sibilance
            Self::WarmMusic => [3.5, 3.0, 1.5, 0.0, -0.5, 0.0, 1.0, 2.0, 2.5, 2.0],
            // Deep sub-bass weight + wide theatrical presence
            Self::Cinema => [4.5, 4.0, 2.0, 0.0, -0.5, 0.5, 1.5, 2.5, 2.0, 1.5],
            // Podcast / Discord voice intelligibility
            Self::VocalClarity => [-4.0, -3.0, -1.0, 0.5, 2.0, 3.0, 3.5, 2.0, 0.5, -0.5],
            Self::Custom => [0.0; 10],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum MicEffect {
    #[default]
    Normal,
    Announcer,
    Radio,
    Deep,
    Monster,
    Kid,
    Minion,
    Female,
    Male,
    Electro,
    Magic,
}

impl MicEffect {
    pub const ALL: [MicEffect; 11] = [
        MicEffect::Normal,
        MicEffect::Announcer,
        MicEffect::Radio,
        MicEffect::Deep,
        MicEffect::Monster,
        MicEffect::Kid,
        MicEffect::Minion,
        MicEffect::Female,
        MicEffect::Male,
        MicEffect::Electro,
        MicEffect::Magic,
    ];

    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::Announcer => "Announcer",
            Self::Radio => "Radio",
            Self::Deep => "Deep",
            Self::Monster => "Monster",
            Self::Kid => "Kid",
            Self::Minion => "Minion",
            Self::Female => "Female",
            Self::Male => "Male",
            Self::Electro => "Electro",
            Self::Magic => "Magic",
        }
    }

    pub fn to_dsp_id(self) -> MicEffectId {
        match self {
            Self::Normal => MicEffectId::Normal,
            Self::Announcer => MicEffectId::Announcer,
            Self::Radio => MicEffectId::Radio,
            Self::Deep => MicEffectId::Deep,
            Self::Monster => MicEffectId::Monster,
            Self::Kid => MicEffectId::Kid,
            Self::Minion => MicEffectId::Minion,
            Self::Female => MicEffectId::Female,
            Self::Male => MicEffectId::Male,
            Self::Electro => MicEffectId::Electro,
            Self::Magic => MicEffectId::Magic,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum SurroundMode {
    #[default]
    Off,
    Tactical71,
    StudioNearfield,
    Cinema71,
}

impl SurroundMode {
    pub const ALL: [SurroundMode; 4] = [
        SurroundMode::Off,
        SurroundMode::Tactical71,
        SurroundMode::StudioNearfield,
        SurroundMode::Cinema71,
    ];

    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off (Stereo)",
            Self::Tactical71 => "Tactical 7.1",
            Self::StudioNearfield => "Studio Nearfield",
            Self::Cinema71 => "Cinema 7.1",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Off => "Studio 2.0",
            Self::Tactical71 => "Tactical 7.1",
            Self::StudioNearfield => "Nearfield 7.1",
            Self::Cinema71 => "Cinema 7.1",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Off => "Pure untouched direct 2.0 stereo sound.",
            Self::Tactical71 => "Dry, pinpoint cues & wide separation for FPS footsteps.",
            Self::StudioNearfield => "Warm studio monitors positioned right in front of you.",
            Self::Cinema71 => "Big wrap-around theater chamber with deep room & sub.",
        }
    }

    /// Recommended `(depth_pct, width_pct)` sweet spot for each active Virtual 7.1 mode.
    /// Sub-Bass Punch is intentionally optional per listener headphones & preference.
    pub fn recommended_depth_width(self) -> Option<(u8, u8)> {
        match self {
            Self::Off => None,
            Self::Tactical71 => Some((65, 85)),
            Self::StudioNearfield => Some((50, 55)),
            Self::Cinema71 => Some((85, 90)),
        }
    }

    /// Base interaural time delay (samples @ 48 kHz) and head-shadow LPF cutoff (Hz).
    pub fn acoustics(self, width_pct: u8) -> (usize, f32) {
        let wf = width_pct.min(100) as f32 / 100.0;
        match self {
            Self::Off => (0, 20000.0),
            Self::Tactical71 => ((13.0 + wf * 6.0).round() as usize, 1350.0 - wf * 180.0),
            Self::StudioNearfield => ((14.0 + wf * 7.0).round() as usize, 1150.0 - wf * 150.0),
            Self::Cinema71 => ((16.0 + wf * 8.0).round() as usize, 980.0 - wf * 130.0),
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_width_pct() -> u8 {
    70
}

fn default_room_pct() -> u8 {
    35
}

fn default_clarity_db() -> f32 {
    1.0
}

fn default_sidetone_gain() -> u8 {
    40
}

fn default_speaker_mask() -> u8 {
    SPK_ALL
}

fn default_intensity_pct() -> u8 {
    70
}

fn default_fx_pct() -> u8 {
    40
}

fn default_enc_pct() -> u8 {
    65
}

fn default_mix_pct() -> u8 {
    100
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CustomEqProfile {
    pub name: String,
    pub gains_db: [f32; 10],
}

pub fn default_custom_profiles() -> Vec<CustomEqProfile> {
    vec![
        CustomEqProfile {
            name: "robroidx".to_string(),
            gains_db: EqPreset::RobRoidX.gains_db(),
        },
        CustomEqProfile {
            name: "RobRoid".to_string(),
            gains_db: EqPreset::RobRoid.gains_db(),
        },
        CustomEqProfile {
            name: "robroid".to_string(),
            gains_db: EqPreset::RobRoidSoft.gains_db(),
        },
    ]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum DspEngineMode {
    #[default]
    RobX,
    Boom3D,
}

impl DspEngineMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::RobX => "RobX Engine",
            Self::Boom3D => "Boom3D Engine",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::RobX => "RobX",
            Self::Boom3D => "Boom3D",
        }
    }

    pub fn to_dsp_id(self) -> u8 {
        match self {
            Self::Boom3D => DSP_ENGINE_BOOM3D,
            Self::RobX => DSP_ENGINE_ROBX,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeviceAudioProfile {
    pub eq_enabled: bool,
    pub eq_preset: EqPreset,
    pub eq_gains_db: [f32; 10],
    #[serde(default)]
    pub active_profile_name: Option<String>,
    #[serde(default = "default_true")]
    pub auto_preamp: bool,
    #[serde(default)]
    pub manual_preamp_db: f32,
    #[serde(default)]
    pub surround_mode: SurroundMode,
    #[serde(default = "default_intensity_pct")]
    pub surround_intensity_pct: u8,
    #[serde(default = "default_width_pct")]
    pub surround_width_pct: u8,
    #[serde(default = "default_room_pct")]
    pub surround_room_pct: u8,
    #[serde(default = "default_clarity_db")]
    pub surround_clarity_db: f32,
    #[serde(default = "default_speaker_mask")]
    pub speaker_mask: u8,
    #[serde(default)]
    pub bass_boost_pct: u8,
    #[serde(default)]
    pub balance_pct: i8,
    #[serde(default)]
    pub ambience_enabled: bool,
    #[serde(default = "default_fx_pct")]
    pub ambience_pct: u8,
    #[serde(default)]
    pub fidelity_enabled: bool,
    #[serde(default = "default_fx_pct")]
    pub fidelity_pct: u8,
    #[serde(default)]
    pub night_mode_enabled: bool,
    #[serde(default = "default_fx_pct")]
    pub night_mode_pct: u8,
    #[serde(default)]
    pub spatial_enabled: bool,
    #[serde(default = "default_fx_pct")]
    pub spatial_pct: u8,
    #[serde(default)]
    pub pitch_enabled: bool,
    #[serde(default)]
    pub pitch_semitones: f32,
    #[serde(default)]
    pub pitch_preserve_formants: bool,
}

impl DeviceAudioProfile {
    pub fn from_settings(s: &HeadsetSettings) -> Self {
        Self {
            eq_enabled: s.eq_enabled,
            eq_preset: s.eq_preset,
            eq_gains_db: s.eq_gains_db,
            active_profile_name: s.active_profile_name.clone(),
            auto_preamp: s.auto_preamp,
            manual_preamp_db: s.manual_preamp_db,
            surround_mode: s.surround_mode,
            surround_intensity_pct: s.surround_intensity_pct,
            surround_width_pct: s.surround_width_pct,
            surround_room_pct: s.surround_room_pct,
            surround_clarity_db: s.surround_clarity_db,
            speaker_mask: s.speaker_mask,
            bass_boost_pct: s.bass_boost_pct,
            balance_pct: s.balance_pct,
            ambience_enabled: s.ambience_enabled,
            ambience_pct: s.ambience_pct,
            fidelity_enabled: s.fidelity_enabled,
            fidelity_pct: s.fidelity_pct,
            night_mode_enabled: s.night_mode_enabled,
            night_mode_pct: s.night_mode_pct,
            spatial_enabled: s.spatial_enabled,
            spatial_pct: s.spatial_pct,
            pitch_enabled: s.pitch_enabled,
            pitch_semitones: s.pitch_semitones,
            pitch_preserve_formants: s.pitch_preserve_formants,
        }
    }

    pub fn apply_to(&self, s: &mut HeadsetSettings) {
        s.eq_enabled = self.eq_enabled;
        s.eq_preset = self.eq_preset;
        s.eq_gains_db = self.eq_gains_db;
        s.active_profile_name = self.active_profile_name.clone();
        s.auto_preamp = self.auto_preamp;
        s.manual_preamp_db = self.manual_preamp_db;
        s.surround_mode = self.surround_mode;
        s.surround_intensity_pct = self.surround_intensity_pct;
        s.surround_width_pct = self.surround_width_pct;
        s.surround_room_pct = self.surround_room_pct;
        s.surround_clarity_db = self.surround_clarity_db;
        s.speaker_mask = self.speaker_mask;
        s.bass_boost_pct = self.bass_boost_pct;
        s.balance_pct = self.balance_pct;
        s.ambience_enabled = self.ambience_enabled;
        s.ambience_pct = self.ambience_pct;
        s.fidelity_enabled = self.fidelity_enabled;
        s.fidelity_pct = self.fidelity_pct;
        s.night_mode_enabled = self.night_mode_enabled;
        s.night_mode_pct = self.night_mode_pct;
        s.spatial_enabled = self.spatial_enabled;
        s.spatial_pct = self.spatial_pct;
        s.pitch_enabled = self.pitch_enabled;
        s.pitch_semitones = self.pitch_semitones;
        s.pitch_preserve_formants = self.pitch_preserve_formants;
        s.sanitize();
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HeadsetSettings {
    #[serde(default = "default_true")]
    pub master_enabled: bool,
    #[serde(default)]
    pub dsp_engine: DspEngineMode,
    #[serde(default)]
    pub target_render_id: Option<String>,
    #[serde(default)]
    pub target_capture_id: Option<String>,
    #[serde(default = "default_true")]
    pub eq_enabled: bool,
    #[serde(default)]
    pub eq_preset: EqPreset,
    #[serde(default)]
    pub eq_gains_db: [f32; 10],
    #[serde(default = "default_custom_profiles")]
    pub custom_profiles: Vec<CustomEqProfile>,
    #[serde(default)]
    pub active_profile_name: Option<String>,
    #[serde(default = "default_true")]
    pub auto_preamp: bool,
    #[serde(default)]
    pub manual_preamp_db: f32,
    #[serde(default)]
    pub surround_mode: SurroundMode,
    #[serde(default = "default_intensity_pct")]
    pub surround_intensity_pct: u8,
    #[serde(default = "default_width_pct")]
    pub surround_width_pct: u8,
    #[serde(default = "default_room_pct")]
    pub surround_room_pct: u8,
    #[serde(default = "default_clarity_db")]
    pub surround_clarity_db: f32,
    #[serde(default = "default_speaker_mask")]
    pub speaker_mask: u8,
    #[serde(default)]
    pub bass_boost_pct: u8,
    #[serde(default)]
    pub balance_pct: i8,
    // Rob3D Studio FX
    #[serde(default)]
    pub ambience_enabled: bool,
    #[serde(default = "default_fx_pct")]
    pub ambience_pct: u8,
    #[serde(default)]
    pub fidelity_enabled: bool,
    #[serde(default = "default_fx_pct")]
    pub fidelity_pct: u8,
    #[serde(default)]
    pub night_mode_enabled: bool,
    #[serde(default = "default_fx_pct")]
    pub night_mode_pct: u8,
    #[serde(default)]
    pub spatial_enabled: bool,
    #[serde(default = "default_fx_pct")]
    pub spatial_pct: u8,
    #[serde(default)]
    pub pitch_enabled: bool,
    #[serde(default)]
    pub pitch_semitones: f32,
    #[serde(default)]
    pub pitch_preserve_formants: bool,
    // Mic Studio (ENC + Voice Effects + Sidetone)
    #[serde(default)]
    pub mic_enc_enabled: bool,
    #[serde(default = "default_enc_pct")]
    pub mic_enc_pct: u8,
    #[serde(default)]
    pub mic_effect: MicEffect,
    #[serde(default = "default_mix_pct")]
    pub mic_effect_mix_pct: u8,
    #[serde(default = "default_true")]
    pub mic_high_pass: bool,
    #[serde(default)]
    pub mic_voice_clarity: bool,
    #[serde(default)]
    pub mic_preamp_db: f32,
    #[serde(default)]
    pub sidetone_enabled: bool,
    #[serde(default = "default_sidetone_gain")]
    pub sidetone_gain_pct: u8,
    // Per-device automatic audio profiles & global hotkeys
    #[serde(default = "default_true")]
    pub per_device_profiles_enabled: bool,
    #[serde(default)]
    pub device_profiles: std::collections::BTreeMap<String, DeviceAudioProfile>,
    #[serde(default = "default_true")]
    pub auto_switch_new_output: bool,
    #[serde(default = "default_true")]
    pub global_hotkeys_enabled: bool,
    #[serde(default = "default_hotkey_bindings")]
    pub hotkeys: std::collections::BTreeMap<String, HotkeyBinding>,
    #[serde(default)]
    pub overlay: OverlaySettings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum OverlayStyle {
    #[default]
    #[serde(alias = "TopPill")]
    CapsulePill,    // Dynamic compact rounded pill
    #[serde(alias = "BottomBar")]
    SegmentBar,     // Slim bar w/ 10-segment meter
    #[serde(alias = "TopRightCard")]
    TelemetryCard,  // Compact card w/ accent rail
    #[serde(alias = "LeftEdge")]
    CompactStrip,   // Vertical rocker strip; widens for text
}

impl OverlayStyle {
    pub const ALL: [OverlayStyle; 4] = [
        OverlayStyle::CapsulePill,
        OverlayStyle::SegmentBar,
        OverlayStyle::TelemetryCard,
        OverlayStyle::CompactStrip,
    ];

    pub fn title(self) -> &'static str {
        match self {
            OverlayStyle::CapsulePill => "Capsule Pill",
            OverlayStyle::SegmentBar => "Segment Bar",
            OverlayStyle::TelemetryCard => "Telemetry Card",
            OverlayStyle::CompactStrip => "Compact Strip",
        }
    }

    pub fn desc(self) -> &'static str {
        match self {
            OverlayStyle::CapsulePill => "Rounded pill w/ thin bar",
            OverlayStyle::SegmentBar => "Slim bar w/ 10-step meter",
            OverlayStyle::TelemetryCard => "Hardware card w/ rail",
            OverlayStyle::CompactStrip => "Vertical strip / wide text",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum OverlayPosition {
    TopLeft,
    #[default]
    TopCenter,
    TopRight,
    MidLeft,
    MidRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

impl OverlayPosition {
    pub fn short_label(self) -> &'static str {
        match self {
            OverlayPosition::TopLeft => "TL",
            OverlayPosition::TopCenter => "Top",
            OverlayPosition::TopRight => "TR",
            OverlayPosition::MidLeft => "Left",
            OverlayPosition::MidRight => "Right",
            OverlayPosition::BottomLeft => "BL",
            OverlayPosition::BottomCenter => "Bot",
            OverlayPosition::BottomRight => "BR",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            OverlayPosition::TopLeft => "Top Left",
            OverlayPosition::TopCenter => "Top Center",
            OverlayPosition::TopRight => "Top Right",
            OverlayPosition::MidLeft => "Middle Left",
            OverlayPosition::MidRight => "Middle Right",
            OverlayPosition::BottomLeft => "Bottom Left",
            OverlayPosition::BottomCenter => "Bottom Center",
            OverlayPosition::BottomRight => "Bottom Right",
        }
    }
}

fn default_overlay_opacity() -> u8 {
    88
}

fn default_overlay_duration_ds() -> u8 {
    22
}

fn default_overlay_scale_pct() -> u8 {
    100
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct OverlaySettings {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub style: OverlayStyle,
    #[serde(default)]
    pub position: OverlayPosition,
    #[serde(default = "default_overlay_opacity")]
    pub opacity_pct: u8,
    #[serde(default = "default_overlay_duration_ds")]
    pub duration_ds: u8,
    #[serde(default = "default_overlay_scale_pct")]
    pub scale_pct: u8,
    #[serde(default)]
    pub offset_x: i16,
    #[serde(default)]
    pub offset_y: i16,
    #[serde(default = "default_true")]
    pub show_volume: bool,
    #[serde(default = "default_true")]
    pub show_toggles: bool,
    #[serde(default = "default_true")]
    pub show_mouse: bool,
}

impl Default for OverlaySettings {
    fn default() -> Self {
        Self {
            enabled: true,
            style: OverlayStyle::CapsulePill,
            position: OverlayPosition::TopCenter,
            opacity_pct: default_overlay_opacity(),
            duration_ds: default_overlay_duration_ds(),
            scale_pct: default_overlay_scale_pct(),
            offset_x: 0,
            offset_y: 0,
            show_volume: true,
            show_toggles: true,
            show_mouse: true,
        }
    }
}

/// Customizable Windows global hotkey binding (persisted inside `HeadsetSettings`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HotkeyBinding {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    #[serde(default)]
    pub win: bool,
    pub vk: u32,
    #[serde(default = "default_true")]
    pub notify: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct HotkeySpec {
    pub id: i32,
    pub key: &'static str,
    pub group: &'static str,
    pub label: &'static str,
    pub default: HotkeyBinding,
}

pub const HOTKEY_SPECS: [HotkeySpec; 11] = [
    HotkeySpec {
        id: 5,
        key: "toggle_master",
        group: "ROBX AUDIO",
        label: "Toggle RobX Enabled / Disabled",
        default: HotkeyBinding { ctrl: true, alt: true, shift: true, win: false, vk: b'R' as u32, notify: true },
    },
    HotkeySpec {
        id: 3,
        key: "toggle_eq",
        group: "ROBX AUDIO",
        label: "Toggle Equalizer On / Off",
        default: HotkeyBinding { ctrl: true, alt: true, shift: true, win: false, vk: b'E' as u32, notify: true },
    },
    HotkeySpec {
        id: 2,
        key: "cycle_surround",
        group: "ROBX AUDIO",
        label: "Cycle Rob3D Mode (2.0 / 7.1)",
        default: HotkeyBinding { ctrl: true, alt: true, shift: true, win: false, vk: b'S' as u32, notify: true },
    },
    HotkeySpec {
        id: 11,
        key: "cycle_output",
        group: "ROBX AUDIO",
        label: "Change Output Device",
        default: HotkeyBinding { ctrl: true, alt: true, shift: false, win: false, vk: b'Q' as u32, notify: true },
    },
    HotkeySpec {
        id: 4,
        key: "output_mute",
        group: "ROBX AUDIO",
        label: "Toggle Output Mute",
        default: HotkeyBinding { ctrl: true, alt: false, shift: false, win: false, vk: 0x21, notify: true }, // Ctrl+PgUp
    },
    HotkeySpec {
        id: 1,
        key: "mic_mute",
        group: "ROBX AUDIO",
        label: "Toggle Mic Mute",
        default: HotkeyBinding { ctrl: true, alt: false, shift: false, win: false, vk: 0x22, notify: true }, // Ctrl+PgDn
    },
    HotkeySpec {
        id: 6,
        key: "mouse_led",
        group: "AJ139 PRO 4K MOUSE",
        label: "Toggle 4K Receiver Light",
        default: HotkeyBinding { ctrl: true, alt: true, shift: true, win: false, vk: b'L' as u32, notify: true },
    },
    HotkeySpec {
        id: 7,
        key: "mouse_refresh",
        group: "AJ139 PRO 4K MOUSE",
        label: "Refresh Mouse Telemetry",
        default: HotkeyBinding { ctrl: true, alt: true, shift: true, win: false, vk: b'D' as u32, notify: true },
    },
    HotkeySpec {
        id: 8,
        key: "vol_up",
        group: "HEADPHONES & SYSTEM",
        label: "Output Volume +5%",
        default: HotkeyBinding { ctrl: true, alt: true, shift: true, win: false, vk: 0x26, notify: false },
    },
    HotkeySpec {
        id: 9,
        key: "vol_down",
        group: "HEADPHONES & SYSTEM",
        label: "Output Volume -5%",
        default: HotkeyBinding { ctrl: true, alt: true, shift: true, win: false, vk: 0x28, notify: false },
    },
    HotkeySpec {
        id: 10,
        key: "show_app",
        group: "HEADPHONES & SYSTEM",
        label: "Show / Focus FirmX Window",
        default: HotkeyBinding { ctrl: true, alt: true, shift: true, win: false, vk: b'F' as u32, notify: false },
    },
];

pub fn default_hotkey_bindings() -> std::collections::BTreeMap<String, HotkeyBinding> {
    HOTKEY_SPECS
        .iter()
        .map(|s| (s.key.to_string(), s.default))
        .collect()
}

impl HotkeyBinding {
    pub fn win32_mods(self) -> u32 {
        let mut m = 0x4000_u32; // MOD_NOREPEAT
        if self.alt {
            m |= 0x0001;
        }
        if self.ctrl {
            m |= 0x0002;
        }
        if self.shift {
            m |= 0x0004;
        }
        if self.win {
            m |= 0x0008;
        }
        m
    }

    pub fn has_modifier(self) -> bool {
        self.ctrl || self.alt || self.shift || self.win
    }

    pub fn display_parts(self) -> Vec<String> {
        let mut parts = Vec::with_capacity(5);
        if self.ctrl {
            parts.push("Ctrl".to_string());
        }
        if self.alt {
            parts.push("Alt".to_string());
        }
        if self.shift {
            parts.push("Shift".to_string());
        }
        if self.win {
            parts.push("Win".to_string());
        }
        parts.push(vk_display_name(self.vk));
        parts
    }

    pub fn display_string(self) -> String {
        self.display_parts().join("+")
    }

    /// Detects common Windows 10/11 system-reserved shortcuts before RegisterHotKey.
    pub fn is_win11_reserved(self) -> bool {
        let c = self.ctrl;
        let a = self.alt;
        let s = self.shift;
        let w = self.win;
        let vk = self.vk;
        // Ctrl+Alt+Del, Alt+Tab, Alt+F4, Ctrl+Shift+Esc, Ctrl+Alt+Tab
        if c && a && !w && (vk == 0x2E || vk == 0x09) {
            return true;
        }
        if a && !c && !w && (vk == 0x09 || vk == 0x73) {
            return true;
        }
        if c && s && !a && !w && vk == 0x1B {
            return true;
        }
        if w && !c && !a {
            if !s
                && matches!(
                    vk,
                    0x4C | 0x44 | 0x45 | 0x52 | 0x53 | 0x56 | 0x49 | 0x58
                        | 0x47 | 0x41 | 0x4E | 0x50 | 0x4B | 0x57 | 0x5A | 0x51
                        | 0x09 | 0x20 | 0x25..=0x28
                )
            {
                return true;
            }
            if s && vk == 0x53 {
                return true;
            }
        }
        false
    }

    /// Returns a short warning when a combo is legal for Win32 but commonly collides with
    /// popular apps, drivers, or international AltGr layouts.
    pub fn common_app_warning(self) -> Option<&'static str> {
        let (c, a, s, w, vk) = (self.ctrl, self.alt, self.shift, self.win, self.vk);
        if c && a && !s && !w {
            if matches!(vk, 0x25..=0x28) {
                return Some("Intel Graphics drivers often use Ctrl+Alt+Arrow to rotate the screen.");
            }
            if vk == b'V' as u32 {
                return Some("Word, Excel, and Google Docs use Ctrl+Alt+V for Paste Special.");
            }
            if vk == 0x73 {
                return Some("Sits next to Alt+F4; releasing Ctrl early can close the active window.");
            }
            if matches!(vk, 0x45 | 0x4F | 0x4C | 0x52 | 0x53) {
                return Some("Ctrl+Alt acts as AltGr on international keyboards and may clash with overlays.");
            }
        }
        if c && s && !a && !w && matches!(vk, 0x4D | 0x44) {
            return Some("Commonly bound by Discord and Teams for mute / deafen.");
        }
        if a && !c && !s && !w && matches!(vk, 0x5A | 0x52 | 0x70 | 0x71 | 0x72 | 0x78 | 0x79) {
            return Some("Commonly bound by NVIDIA or AMD overlays.");
        }
        if a && s && !c && !w {
            return Some("Alt+Shift may trigger Windows keyboard layout switching.");
        }
        None
    }
}

pub fn vk_display_name(vk: u32) -> String {
    match vk {
        0x41..=0x5A => ((vk as u8) as char).to_string(),
        0x30..=0x39 => ((vk as u8) as char).to_string(),
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        0x60..=0x69 => format!("Num{}", vk - 0x60),
        0x26 => "Up".to_string(),
        0x28 => "Down".to_string(),
        0x25 => "Left".to_string(),
        0x27 => "Right".to_string(),
        0x20 => "Space".to_string(),
        0x09 => "Tab".to_string(),
        0x0D => "Enter".to_string(),
        0x08 => "Backspace".to_string(),
        0x2D => "Ins".to_string(),
        0x2E => "Del".to_string(),
        0x24 => "Home".to_string(),
        0x23 => "End".to_string(),
        0x21 => "PgUp".to_string(),
        0x22 => "PgDn".to_string(),
        0x13 => "Pause".to_string(),
        0x6A => "Num*".to_string(),
        0x6B => "Num+".to_string(),
        0x6D => "Num-".to_string(),
        0x6F => "Num/".to_string(),
        0xBA => ";".to_string(),
        0xBB => "=".to_string(),
        0xBC => ",".to_string(),
        0xBD => "-".to_string(),
        0xBE => ".".to_string(),
        0xBF => "/".to_string(),
        0xC0 => "`".to_string(),
        0xDB => "[".to_string(),
        0xDC => "\\".to_string(),
        0xDD => "]".to_string(),
        0xDE => "'".to_string(),
        _ => format!("0x{vk:X}"),
    }
}

impl Default for HeadsetSettings {
    fn default() -> Self {
        Self {
            master_enabled: true,
            dsp_engine: DspEngineMode::RobX,
            target_render_id: None,
            target_capture_id: None,
            eq_enabled: true,
            eq_preset: EqPreset::StudioFlat,
            eq_gains_db: [0.0; 10],
            custom_profiles: default_custom_profiles(),
            active_profile_name: None,
            auto_preamp: false,
            manual_preamp_db: 0.0,
            surround_mode: SurroundMode::Off,
            surround_intensity_pct: default_intensity_pct(),
            surround_width_pct: default_width_pct(),
            surround_room_pct: default_room_pct(),
            surround_clarity_db: default_clarity_db(),
            speaker_mask: default_speaker_mask(),
            bass_boost_pct: 0,
            balance_pct: 0,
            ambience_enabled: false,
            ambience_pct: default_fx_pct(),
            fidelity_enabled: false,
            fidelity_pct: default_fx_pct(),
            night_mode_enabled: false,
            night_mode_pct: default_fx_pct(),
            spatial_enabled: false,
            spatial_pct: default_fx_pct(),
            pitch_enabled: false,
            pitch_semitones: 0.0,
            pitch_preserve_formants: false,
            mic_enc_enabled: false,
            mic_enc_pct: default_enc_pct(),
            mic_effect: MicEffect::Normal,
            mic_effect_mix_pct: default_mix_pct(),
            mic_high_pass: true,
            mic_voice_clarity: false,
            mic_preamp_db: 0.0,
            sidetone_enabled: false,
            sidetone_gain_pct: default_sidetone_gain(),
            per_device_profiles_enabled: true,
            device_profiles: std::collections::BTreeMap::new(),
            auto_switch_new_output: true,
            global_hotkeys_enabled: true,
            hotkeys: default_hotkey_bindings(),
            overlay: OverlaySettings::default(),
        }
    }
}

impl HeadsetSettings {
    pub fn sanitize(&mut self) {
        for g in &mut self.eq_gains_db {
            if !g.is_finite() {
                *g = 0.0;
            }
            *g = (*g * 10.0).round() * 0.1;
            *g = g.clamp(-12.0, 12.0);
        }
        // Migrate legacy hardcoded RobRoid enum variants cleanly into unified custom_profiles
        if self.eq_preset.is_legacy_robroid() {
            let legacy_name = self.eq_preset.label().to_string();
            if !self.custom_profiles.iter().any(|p| p.name == legacy_name) {
                self.custom_profiles.push(CustomEqProfile {
                    name: legacy_name.clone(),
                    gains_db: self.eq_preset.gains_db(),
                });
            }
            self.eq_preset = EqPreset::Custom;
            self.active_profile_name = Some(legacy_name);
        }
        for prof in &mut self.custom_profiles {
            prof.name = prof.name.trim().chars().take(28).collect();
            for g in &mut prof.gains_db {
                if !g.is_finite() {
                    *g = 0.0;
                }
                *g = ((*g * 10.0).round() * 0.1).clamp(-12.0, 12.0);
            }
        }
        self.custom_profiles.retain(|p| !p.name.is_empty());
        if let Some(ref active) = self.active_profile_name {
            if !self.custom_profiles.iter().any(|p| &p.name == active) {
                self.active_profile_name = None;
            }
        }
        if !self.manual_preamp_db.is_finite() {
            self.manual_preamp_db = 0.0;
        }
        self.manual_preamp_db = ((self.manual_preamp_db * 10.0).round() * 0.1).clamp(-12.0, 6.0);
        self.surround_intensity_pct = self.surround_intensity_pct.min(100);
        self.surround_width_pct = self.surround_width_pct.min(100);
        self.surround_room_pct = self.surround_room_pct.min(100);
        if !self.surround_clarity_db.is_finite() {
            self.surround_clarity_db = 0.0;
        }
        self.surround_clarity_db = self.surround_clarity_db.clamp(0.0, 4.0);
        self.bass_boost_pct = self.bass_boost_pct.min(100);
        self.balance_pct = self.balance_pct.clamp(-100, 100);
        self.ambience_pct = self.ambience_pct.min(100);
        self.fidelity_pct = self.fidelity_pct.min(100);
        self.night_mode_pct = self.night_mode_pct.min(100);
        self.spatial_pct = self.spatial_pct.min(100);
        if !self.pitch_semitones.is_finite() {
            self.pitch_semitones = 0.0;
        }
        self.pitch_semitones = (self.pitch_semitones * 100.0).round() * 0.01;
        self.pitch_semitones = self.pitch_semitones.clamp(-12.0, 12.0);
        self.mic_enc_pct = self.mic_enc_pct.min(100);
        self.mic_effect_mix_pct = self.mic_effect_mix_pct.min(100);
        if !self.mic_preamp_db.is_finite() {
            self.mic_preamp_db = 0.0;
        }
        self.mic_preamp_db = self.mic_preamp_db.clamp(-6.0, 12.0);
        self.sidetone_gain_pct = self.sidetone_gain_pct.clamp(5, 100);
        for spec in HOTKEY_SPECS {
            let entry = self
                .hotkeys
                .entry(spec.key.to_string())
                .or_insert(spec.default);
            if !entry.has_modifier() || entry.vk == 0 {
                *entry = spec.default;
            }
        }
        self.hotkeys
            .retain(|k, _| HOTKEY_SPECS.iter().any(|s| s.key == k));
        self.overlay.opacity_pct = self.overlay.opacity_pct.clamp(50, 100);
        self.overlay.duration_ds = self.overlay.duration_ds.clamp(10, 50);
        self.overlay.scale_pct = self.overlay.scale_pct.clamp(75, 140);
        self.overlay.offset_x = self.overlay.offset_x.clamp(-240, 240);
        self.overlay.offset_y = self.overlay.offset_y.clamp(-240, 240);
    }

    pub fn hotkey_for(&self, key: &str) -> HotkeyBinding {
        self.hotkeys
            .get(key)
            .copied()
            .or_else(|| HOTKEY_SPECS.iter().find(|s| s.key == key).map(|s| s.default))
            .unwrap_or(HotkeyBinding {
                ctrl: true,
                alt: true,
                shift: true,
                win: false,
                vk: b'F' as u32,
                notify: false,
            })
    }

    pub fn apply_preset(&mut self, preset: EqPreset) {
        self.eq_preset = preset;
        if preset != EqPreset::Custom {
            self.eq_gains_db = preset.gains_db();
            self.active_profile_name = None;
        }
    }

    pub fn select_custom_profile(&mut self, name: &str) -> bool {
        if let Some(p) = self.custom_profiles.iter().find(|p| p.name == name) {
            self.eq_gains_db = p.gains_db;
            self.eq_preset = EqPreset::Custom;
            self.active_profile_name = Some(p.name.clone());
            true
        } else {
            false
        }
    }

    pub fn save_custom_profile(&mut self, raw_name: &str) -> Option<String> {
        let name: String = raw_name.trim().chars().take(28).collect();
        if name.is_empty() {
            return None;
        }
        let mut gains = self.eq_gains_db;
        for g in &mut gains {
            *g = ((*g * 10.0).round() * 0.1).clamp(-12.0, 12.0);
        }
        if let Some(existing) = self.custom_profiles.iter_mut().find(|p| p.name == name) {
            existing.gains_db = gains;
        } else {
            self.custom_profiles.push(CustomEqProfile {
                name: name.clone(),
                gains_db: gains,
            });
        }
        self.eq_preset = EqPreset::Custom;
        self.active_profile_name = Some(name.clone());
        Some(name)
    }

    pub fn delete_custom_profile(&mut self, name: &str) -> bool {
        let before = self.custom_profiles.len();
        self.custom_profiles.retain(|p| p.name != name);
        let removed = self.custom_profiles.len() < before;
        if removed && self.active_profile_name.as_deref() == Some(name) {
            self.active_profile_name = None;
        }
        removed
    }

    pub fn active_custom_profile_modified(&self) -> bool {
        if self.eq_preset != EqPreset::Custom {
            return false;
        }
        let Some(name) = self.active_profile_name.as_deref() else {
            return false;
        };
        let Some(saved) = self.custom_profiles.iter().find(|p| p.name == name) else {
            return false;
        };
        saved
            .gains_db
            .iter()
            .zip(self.eq_gains_db.iter())
            .any(|(a, b)| (a - b).abs() >= 0.05)
    }

    /// Returns Boom 3D's transparent headroom trim (`-1.3 dB` = `0.86x`) when Auto Volume
    /// Protection is ON (paired with BoomLimiter at `0 dBFS` instead of a static `-10 dB` cut).
    #[cfg(test)]
    pub fn auto_protection_cut_db(&self) -> f32 {
        if self.auto_preamp {
            -1.3
        } else {
            0.0
        }
    }

    pub fn active_fx_count(&self) -> usize {
        usize::from(self.ambience_enabled)
            + usize::from(self.fidelity_enabled)
            + usize::from(self.night_mode_enabled)
            + usize::from(self.spatial_enabled)
            + usize::from(self.pitch_enabled && self.pitch_semitones.abs() >= 0.005)
            + usize::from(self.bass_boost_pct > 0)
    }

    #[allow(dead_code)]
    pub fn any_rob3d_dsp_needed(&self) -> bool {
        self.master_enabled
            && (self.surround_mode != SurroundMode::Off
                || self.active_fx_count() > 0
                || self.balance_pct != 0)
    }

    pub fn any_mic_dsp_needed(&self) -> bool {
        self.master_enabled
            && (self.mic_enc_enabled
                || self.mic_effect != MicEffect::Normal
                || self.mic_high_pass
                || self.mic_voice_clarity
                || self.mic_preamp_db.abs() >= 0.05)
    }

    pub fn to_live_params(&self, seq: u32) -> RobXLiveParams {
        RobXLiveParams {
            seq,
            master_enabled: self.master_enabled,
            engine_mode: self.dsp_engine.to_dsp_id(),
            eq_enabled: self.eq_enabled,
            auto_protection: self.auto_preamp,
            eq_preamp_db: effective_preamp_db(self),
            eq_gains_db: self.eq_gains_db,
            surround_mode: match self.surround_mode {
                SurroundMode::Off => 0,
                SurroundMode::Tactical71 => 1,
                SurroundMode::StudioNearfield => 2,
                SurroundMode::Cinema71 => 3,
            },
            surround_intensity: self.surround_intensity_pct as f32 / 100.0,
            surround_width: self.surround_width_pct as f32 / 100.0,
            surround_room: self.surround_room_pct as f32 / 100.0,
            surround_clarity_db: self.surround_clarity_db,
            speaker_mask: self.speaker_mask,
            bass_boost: self.bass_boost_pct as f32 / 100.0,
            balance: self.balance_pct as f32 / 100.0,
            ambience_on: self.ambience_enabled,
            ambience_amt: self.ambience_pct as f32 / 100.0,
            fidelity_on: self.fidelity_enabled,
            fidelity_amt: self.fidelity_pct as f32 / 100.0,
            night_mode_on: self.night_mode_enabled,
            night_mode_amt: self.night_mode_pct as f32 / 100.0,
            spatial_on: self.spatial_enabled,
            spatial_amt: self.spatial_pct as f32 / 100.0,
            pitch_on: self.pitch_enabled,
            pitch_semitones: self.pitch_semitones,
            // Natural Voice UI is temporarily archived so Pitch stays 100% original RobX / Boom3D.
            pitch_preserve_formants: false,
            mic_enc_on: self.mic_enc_enabled,
            mic_enc_strength: self.mic_enc_pct as f32 / 100.0,
            mic_hpf_on: self.mic_high_pass,
            mic_clarity_on: self.mic_voice_clarity,
            mic_effect: self.mic_effect.to_dsp_id() as u8,
            mic_effect_mix: self.mic_effect_mix_pct as f32 / 100.0,
            mic_preamp_db: self.mic_preamp_db,
        }
    }
}

/// Returns the effective PreAmp gain (dB) matching Boom 3D (`PreAmp = 0.0 dB` default).
/// Dynamic clipping protection is handled transparently inside `RobX_DSP.dll` via
/// Boom 3D's exact `0.86x` (`-1.31 dB`) headroom + `BoomLimiter` (`0 dBFS`), avoiding the
/// heavy static `-10 dB` loudness loss of naive graphic EQ preamp cuts.
pub fn effective_preamp_db(s: &HeadsetSettings) -> f32 {
    s.manual_preamp_db.clamp(-12.0, 6.0)
}

pub struct HrtfKernels {
    pub ll: Vec<f32>,
    pub lr: Vec<f32>,
    pub rl: Vec<f32>,
    pub rr: Vec<f32>,
}

/// Generates physically-modeled 4-channel binaural impulse responses at 48 kHz
/// (length 1536 samples = 32 ms: ultra-tight, low-latency, zero hollow reverb).
pub fn synthesize_hrtf_kernels_48k(s: &HeadsetSettings) -> HrtfKernels {
    const SR: f32 = 48_000.0;
    const LEN: usize = 1536;

    let mut ll = vec![0.0_f32; LEN];
    let mut lr = vec![0.0_f32; LEN];
    let mut rl = vec![0.0_f32; LEN];
    let mut rr = vec![0.0_f32; LEN];

    if s.surround_mode == SurroundMode::Off {
        ll[0] = 1.0;
        rr[0] = 1.0;
        return HrtfKernels { ll, lr, rl, rr };
    }

    let wf = s.surround_width_pct.min(100) as f32 / 100.0;
    let rf = s.surround_room_pct.min(100) as f32 / 100.0;
    let (itd_samples, lpf_hz) = s.surround_mode.acoustics(s.surround_width_pct);

    let (base_cross, base_room, pinna_amp, decay_ms) = match s.surround_mode {
        SurroundMode::Off => (0.0, 0.0, 0.0, 10.0),
        SurroundMode::Tactical71 => (0.20 + 0.14 * wf, 0.05 + 0.08 * rf, 0.055 * wf, 7.5 + 8.0 * rf),
        SurroundMode::StudioNearfield => (0.30 + 0.12 * wf, 0.04 + 0.07 * rf, 0.035 * wf, 8.5 + 9.0 * rf),
        SurroundMode::Cinema71 => (0.26 + 0.16 * wf, 0.08 + 0.12 * rf, 0.060 * wf, 11.0 + 13.0 * rf),
    };

    // Direct signal + subtle outer-ear pinna cue for externalized soundstage
    ll[0] = 1.0;
    rr[0] = 1.0;
    let pinna_d_l = (9.0 + 4.0 * wf).round() as usize;
    let pinna_d_r = (10.0 + 4.0 * wf).round() as usize;
    if pinna_d_l < LEN {
        ll[pinna_d_l] -= pinna_amp;
    }
    if pinna_d_r < LEN {
        rr[pinna_d_r] -= pinna_amp;
    }

    // Opposite-ear crossfeed impulse delayed by ITD and shaped by 1st-order Butterworth head-shadow LPF
    let mut xfeed_l = vec![0.0_f32; LEN];
    let mut xfeed_r = vec![0.0_f32; LEN];
    let d_lr = itd_samples.clamp(8, 32);
    let d_rl = (itd_samples + 1).clamp(9, 34); // tiny micro-asymmetry sounds natural, not robotic
    xfeed_l[d_lr] = base_cross;
    xfeed_r[d_rl] = base_cross;

    apply_one_pole_lpf(&mut xfeed_l, lpf_hz, SR);
    apply_one_pole_lpf(&mut xfeed_r, lpf_hz, SR);
    for i in 0..LEN {
        lr[i] += xfeed_l[i];
        rl[i] += xfeed_r[i];
    }

    // Sparse, decorrelated early room reflections (exponentially damped, low-passed air absorption)
    // Delays in ms chosen to avoid comb-filter metallic ringing.
    let taps_direct_l: &[(f32, f32)] = &[
        (3.1, 0.62), (5.7, -0.44), (8.9, 0.34), (13.4, -0.25), (18.7, 0.17), (24.3, -0.10),
    ];
    let taps_direct_r: &[(f32, f32)] = &[
        (3.4, 0.60), (6.1, -0.42), (9.5, 0.32), (14.1, -0.23), (19.6, 0.15), (25.1, -0.09),
    ];
    let taps_cross_l: &[(f32, f32)] = &[
        (4.2, -0.52), (7.3, 0.38), (11.2, -0.28), (15.8, 0.19), (21.5, -0.12), (27.2, 0.08),
    ];
    let taps_cross_r: &[(f32, f32)] = &[
        (4.6, -0.50), (7.8, 0.36), (11.9, -0.26), (16.4, 0.18), (22.1, -0.11), (27.9, 0.07),
    ];

    let mut room_ll = vec![0.0_f32; LEN];
    let mut room_rr = vec![0.0_f32; LEN];
    let mut room_lr = vec![0.0_f32; LEN];
    let mut room_rl = vec![0.0_f32; LEN];

    let stamp_taps = |buf: &mut [f32], taps: &[(f32, f32)], scale: f32| {
        for &(ms, g) in taps {
            let idx = (ms * SR / 1000.0).round() as usize;
            if idx < buf.len() {
                let env = (-ms / decay_ms).exp();
                buf[idx] += g * env * scale;
            }
        }
    };

    stamp_taps(&mut room_ll, taps_direct_l, base_room * 0.72);
    stamp_taps(&mut room_rr, taps_direct_r, base_room * 0.72);
    stamp_taps(&mut room_lr, taps_cross_l, base_room * 0.85);
    stamp_taps(&mut room_rl, taps_cross_r, base_room * 0.85);

    // Gentle air absorption filter on early reflections so highs stay clean and unmuffled
    apply_one_pole_lpf(&mut room_ll, 4200.0, SR);
    apply_one_pole_lpf(&mut room_rr, 4200.0, SR);
    apply_one_pole_lpf(&mut room_lr, 3400.0, SR);
    apply_one_pole_lpf(&mut room_rl, 3400.0, SR);

    for i in 0..LEN {
        ll[i] += room_ll[i];
        rr[i] += room_rr[i];
        lr[i] += room_lr[i];
        rl[i] += room_rl[i];
    }

    // Worst-case DC/correlated mono-sum normalization to stay cleanly below 0 dBFS
    let sum_l: f32 = ll.iter().map(|v| v.abs()).sum::<f32>() + rl.iter().map(|v| v.abs()).sum::<f32>();
    let sum_r: f32 = rr.iter().map(|v| v.abs()).sum::<f32>() + lr.iter().map(|v| v.abs()).sum::<f32>();
    let max_sum = sum_l.max(sum_r).max(1.0);
    let norm = 0.94 / max_sum;
    for v in ll.iter_mut().chain(&mut lr).chain(&mut rl).chain(&mut rr) {
        *v *= norm;
    }

    HrtfKernels { ll, lr, rl, rr }
}

fn apply_one_pole_lpf(buf: &mut [f32], cutoff_hz: f32, sample_rate: f32) {
    let alpha = 1.0 - (-2.0 * PI * cutoff_hz / sample_rate).exp();
    let mut y = 0.0_f32;
    for s in buf.iter_mut() {
        y += alpha * (*s - y);
        *s = y;
    }
}

/// Encodes mono floating-point samples into a valid 32-bit IEEE Float WAV (`wFormatTag = 3`).
pub fn encode_wav_f32_mono(samples: &[f32], sample_rate: u32) -> Vec<u8> {
    let data_bytes = (samples.len() * 4) as u32;
    // RIFF(12) + fmt(24) + fact(12) + data(8 + data_bytes)
    let riff_size = 4 + 24 + 12 + 8 + data_bytes;
    let mut out = Vec::with_capacity((riff_size + 8) as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVE");

    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes()); // chunk size
    out.extend_from_slice(&3u16.to_le_bytes()); // WAVE_FORMAT_IEEE_FLOAT
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(sample_rate * 4).to_le_bytes()); // byte rate
    out.extend_from_slice(&4u16.to_le_bytes()); // block align
    out.extend_from_slice(&32u16.to_le_bytes()); // bits per sample

    out.extend_from_slice(b"fact");
    out.extend_from_slice(&4u32.to_le_bytes());
    out.extend_from_slice(&(samples.len() as u32).to_le_bytes());

    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for &s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

/// Per-speaker duration in seconds for the synchronized 8-channel Rob3D Test 7.1 sweep.
pub const SURROUND_TEST_STEP_SECS: f32 = 0.68;

/// Synchronized 8-channel surround test sequence shared between the audio sweep WAV
/// and the live animated Holographic Compass UI:
/// `(code, full_name, role_description, azimuth_label, compass_deg, stereo_pan, spk_bit)`.
pub const SURROUND_TEST_CHANNELS: &[(&str, &str, &str, &str, f32, f32, u8)] = &[
    ("FL",  "Front Left",  "Left music & front-left action",    "-35 deg",  -128.0, -0.65, robx_dsp::SPK_FL),
    ("C",   "Center",      "Dialogue, vocals & straight ahead", "0 deg",     -90.0,  0.00, robx_dsp::SPK_C),
    ("FR",  "Front Right", "Right music & front-right action",  "+35 deg",   -52.0,  0.65, robx_dsp::SPK_FR),
    ("SR",  "Side Right",  "Wide right flanks & footsteps",     "+90 deg",     0.0,  0.95, robx_dsp::SPK_SR),
    ("RR",  "Rear Right",  "Behind-right ambience & cues",      "+135 deg",   48.0,  0.72, robx_dsp::SPK_RR),
    ("RL",  "Rear Left",   "Behind-left ambience & cues",       "-135 deg",  132.0, -0.72, robx_dsp::SPK_RL),
    ("SL",  "Side Left",   "Wide left flanks & footsteps",      "-90 deg",   180.0, -0.95, robx_dsp::SPK_SL),
    ("LFE", "Subwoofer",   "Deep <115 Hz punch & explosions",   "SUB",        90.0,  0.00, robx_dsp::SPK_LFE),
];

const SURROUND_TEST_POSITIONS: &[(f32, f32, f32, bool)] = &[
    // (angle_deg from center, freq_hz, brightness, is_lfe)
    (-35.0, 523.25, 1.0, false),  // Front Left (C5)
    (0.0, 587.33, 1.0, false),    // Center (D5)
    (35.0, 659.25, 1.0, false),   // Front Right (E5)
    (90.0, 587.33, 0.85, false),  // Side Right (D5)
    (135.0, 493.88, 0.65, false), // Rear Right (B4)
    (-135.0, 493.88, 0.65, false),// Rear Left (B4)
    (-90.0, 587.33, 0.85, false), // Side Left (D5)
    (0.0, 96.0, 0.0, true),       // LFE Subwoofer thump (96 -> 52 Hz)
];

fn mix_surround_tone(
    left: &mut [f32],
    right: &mut [f32],
    sr: u32,
    start: usize,
    pos: (f32, f32, f32, bool),
) {
    let (angle_deg, freq, bright, is_lfe) = pos;
    let rad = angle_deg.to_radians();
    let sin_a = rad.sin();
    let cos_a = rad.cos();
    let pan = (sin_a + 1.0) * 0.5;
    let g_l = if is_lfe { 0.72 } else { (pan * PI * 0.5).cos() };
    let g_r = if is_lfe { 0.72 } else { (pan * PI * 0.5).sin() };
    let itd_frac = if is_lfe { 0.0 } else { sin_a.abs() * 22.0 };
    let delay_l = if sin_a > 0.0 { itd_frac } else { 0.0 };
    let delay_r = if sin_a < 0.0 { itd_frac } else { 0.0 };
    let is_rear = !is_lfe && cos_a < -0.1;

    // Silky 0.62 s audition cue: 24 ms raised-cosine attack + warm bell/pad decay
    // + 120 ms raised-cosine release fading strictly to EXACT 0.0000 (zero cut/pop!).
    let dur_secs = 0.62_f32;
    let att_secs = 0.024_f32;
    let rel_secs = 0.120_f32;
    let dur_frames = (dur_secs * sr as f32).round() as usize;
    let mut mono = vec![0.0_f32; dur_frames];
    let mut lfe_phase = 0.0_f32;
    for i in 0..dur_frames {
        let t = i as f32 / sr as f32;
        let att = if t < att_secs {
            0.5 - 0.5 * (PI * t / att_secs).cos()
        } else {
            1.0
        };
        let rel = if t > dur_secs - rel_secs {
            let u = ((t - (dur_secs - rel_secs)) / rel_secs).clamp(0.0, 1.0);
            0.5 + 0.5 * (PI * u).cos()
        } else {
            1.0
        };
        let tone = if is_lfe {
            let f_now = 50.0 + (freq - 50.0) * (-t / 0.15).exp();
            lfe_phase += 2.0 * PI * f_now / sr as f32;
            let env = att * rel * (-t / 0.25).exp();
            (lfe_phase.sin() + 0.18 * (lfe_phase * 2.0).sin()) * env * 0.56
        } else {
            // Smooth warm acoustic bell (gentle harmonics fade faster than fundamental)
            let rear_dark = if is_rear { 0.60 } else { 1.0 };
            let env = att * rel * (-t / 0.23).exp();
            let h2_env = (-t / 0.12).exp();
            let h3_env = (-t / 0.08).exp();
            ((2.0 * PI * freq * t).sin()
                + 0.20 * bright * rear_dark * h2_env * (2.0 * PI * freq * 2.0 * t).sin()
                + 0.06 * bright * rear_dark * h3_env * (2.0 * PI * freq * 3.0 * t).sin())
                * env
                * 0.40
        };
        mono[i] = tone;
    }

    let sample_at = |buf: &[f32], pos_f: f32| -> f32 {
        if pos_f < 0.0 {
            return 0.0;
        }
        let i0 = pos_f.floor() as usize;
        if i0 >= buf.len() {
            return 0.0;
        }
        let f = pos_f - i0 as f32;
        let a = buf[i0];
        let b = if i0 + 1 < buf.len() { buf[i0 + 1] } else { 0.0 };
        a + (b - a) * f
    };

    let refl_offset = if is_rear { 0.017 } else { 0.011 };
    let refl_gain = if is_lfe { 0.0 } else if is_rear { 0.16 } else { 0.08 };
    let refl_smp = refl_offset * sr as f32;
    let total_out = dur_frames + (0.045 * sr as f32).round() as usize;
    for i in 0..total_out {
        let idx = start + i;
        if idx >= left.len() || idx >= right.len() {
            break;
        }
        let i_f = i as f32;
        let d_l = sample_at(&mono, i_f - delay_l) * g_l;
        let d_r = sample_at(&mono, i_f - delay_r) * g_r;
        // Subtle opposite-ear spatial cue so front vs side vs rear stay smooth & distinct
        let rl_tail = sample_at(&mono, i_f - refl_smp) * refl_gain * g_r;
        let rr_tail = sample_at(&mono, i_f - refl_smp - 19.0) * refl_gain * g_l;
        left[idx] += d_l + rl_tail;
        right[idx] += d_r + rr_tail;
    }
}

fn encode_stereo_wav_48k(left: &[f32], right: &[f32]) -> Vec<u8> {
    const SR: u32 = 48_000;
    let frames = left.len().min(right.len());
    let data_bytes = (frames * 4) as u32;
    let mut wav = Vec::with_capacity(44 + data_bytes as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&2u16.to_le_bytes()); // stereo
    wav.extend_from_slice(&SR.to_le_bytes());
    wav.extend_from_slice(&(SR * 4).to_le_bytes());
    wav.extend_from_slice(&4u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());

    for i in 0..frames {
        let l = (left[i].clamp(-0.98, 0.98) * i16::MAX as f32).round() as i16;
        let r = (right[i].clamp(-0.98, 0.98) * i16::MAX as f32).round() as i16;
        wav.extend_from_slice(&l.to_le_bytes());
        wav.extend_from_slice(&r.to_le_bytes());
    }
    wav
}

/// Synthesizes a clean single-channel 48 kHz 16-bit stereo cue for one virtual 7.1 speaker
/// (matching the exact azimuth, ITD, and smooth decay tail of the full Test 7.1 sweep).
pub fn build_surround_channel_wav_stereo_48k(channel_idx: usize) -> Vec<u8> {
    const SR: u32 = 48_000;
    let pos = SURROUND_TEST_POSITIONS[channel_idx.min(SURROUND_TEST_POSITIONS.len() - 1)];
    // Extra 160 ms trailing zero silence eliminates Windows PlaySoundW end-of-buffer cut clicks!
    let frames = (0.82 * SR as f32).round() as usize;
    let mut left = vec![0.0_f32; frames];
    let mut right = vec![0.0_f32; frames];
    mix_surround_tone(&mut left, &mut right, SR, 0, pos);
    encode_stereo_wav_48k(&left, &right)
}

/// Synthesizes a smooth 5.9-second 48 kHz 16-bit stereo PCM test sweep across all
/// 8 virtual 7.1 channels: FL -> C -> FR -> SR -> RR -> RL -> SL -> LFE.
pub fn build_surround_test_wav_stereo_48k() -> Vec<u8> {
    const SR: u32 = 48_000;
    const STEP_SECS: f32 = SURROUND_TEST_STEP_SECS;
    // Extra trailing zero-silence cushion so PlaySoundW never clips the final LFE tail
    let total_secs = SURROUND_TEST_POSITIONS.len() as f32 * STEP_SECS + 0.36;
    let frames = (total_secs * SR as f32).round() as usize;
    let mut left = vec![0.0_f32; frames];
    let mut right = vec![0.0_f32; frames];

    for (idx, &pos) in SURROUND_TEST_POSITIONS.iter().enumerate() {
        let start = (idx as f32 * STEP_SECS * SR as f32).round() as usize;
        mix_surround_tone(&mut left, &mut right, SR, start, pos);
    }

    encode_stereo_wav_48k(&left, &right)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VolumeSfxKind {
    StepUp = 0,
    StepDown = 1,
    FloorZero = 2,
    CeilingMax = 3,
}

/// Synthesizes crisp, zero-click 48 kHz stereo tactile feedback sounds for the topbar
/// output volume slider: subtle upward tick, downward tick, distinct muted 0% floor thump,
/// and distinct bright 100% ceiling bell chime.
pub fn build_volume_sfx_wav_stereo_48k(kind: VolumeSfxKind) -> Vec<u8> {
    const SR: u32 = 48_000;
    let (tone_secs, pad_secs) = match kind {
        VolumeSfxKind::StepUp | VolumeSfxKind::StepDown => (0.042_f32, 0.055_f32),
        VolumeSfxKind::FloorZero => (0.145_f32, 0.075_f32),
        VolumeSfxKind::CeilingMax => (0.210_f32, 0.085_f32),
    };
    let tone_frames = (tone_secs * SR as f32).round() as usize;
    let total_frames = tone_frames + (pad_secs * SR as f32).round() as usize;
    let mut left = vec![0.0_f32; total_frames];
    let mut right = vec![0.0_f32; total_frames];

    let mut phase1 = 0.0_f32;
    let mut phase2 = 0.0_f32;
    let mut phase3 = 0.0_f32;
    for i in 0..tone_frames {
        let t = i as f32 / SR as f32;
        let sample = match kind {
            VolumeSfxKind::StepUp => {
                // Crisp subtle macOS-inspired upward glassy pop
                let att = if t < 0.003 { 0.5 - 0.5 * (PI * t / 0.003).cos() } else { 1.0 };
                let rel = if t > tone_secs - 0.018 {
                    let u = ((t - (tone_secs - 0.018)) / 0.018).clamp(0.0, 1.0);
                    0.5 + 0.5 * (PI * u).cos()
                } else {
                    1.0
                };
                let f = 700.0 + 130.0 * (t / tone_secs).min(1.0);
                phase1 += 2.0 * PI * f / SR as f32;
                phase2 += 2.0 * PI * (f * 2.0) / SR as f32;
                let env = att * rel * (-t / 0.016).exp();
                (phase1.sin() + 0.16 * phase2.sin()) * env * 0.20
            }
            VolumeSfxKind::StepDown => {
                // Slightly warmer, lower downward woody tick
                let att = if t < 0.003 { 0.5 - 0.5 * (PI * t / 0.003).cos() } else { 1.0 };
                let rel = if t > tone_secs - 0.018 {
                    let u = ((t - (tone_secs - 0.018)) / 0.018).clamp(0.0, 1.0);
                    0.5 + 0.5 * (PI * u).cos()
                } else {
                    1.0
                };
                let f = 560.0 - 95.0 * (t / tone_secs).min(1.0);
                phase1 += 2.0 * PI * f / SR as f32;
                phase2 += 2.0 * PI * (f * 1.5) / SR as f32;
                let env = att * rel * (-t / 0.018).exp();
                (phase1.sin() + 0.12 * phase2.sin()) * env * 0.20
            }
            VolumeSfxKind::FloorZero => {
                // Distinct low muted double-knock floor cue (clearly different from 100% chime!)
                let mut v = 0.0_f32;
                for (off, f0, f1, amp) in [(0.0_f32, 260.0_f32, 165.0_f32, 0.34_f32), (0.062, 190.0, 128.0, 0.24)] {
                    let lt = t - off;
                    if lt >= 0.0 && lt < 0.072 {
                        let att = if lt < 0.005 { 0.5 - 0.5 * (PI * lt / 0.005).cos() } else { 1.0 };
                        let rel = if lt > 0.044 {
                            let u = ((lt - 0.044) / 0.028).clamp(0.0, 1.0);
                            0.5 + 0.5 * (PI * u).cos()
                        } else {
                            1.0
                        };
                        let f = f1 + (f0 - f1) * (-lt / 0.024).exp();
                        if off == 0.0 {
                            phase1 += 2.0 * PI * f / SR as f32;
                            v += phase1.sin() * att * rel * (-lt / 0.032).exp() * amp;
                        } else {
                            phase2 += 2.0 * PI * f / SR as f32;
                            v += phase2.sin() * att * rel * (-lt / 0.030).exp() * amp;
                        }
                    }
                }
                v
            }
            VolumeSfxKind::CeilingMax => {
                // Distinct shimmering bright dual-note bell chime (A5 -> E6 fifth sparkle)
                let att = if t < 0.005 { 0.5 - 0.5 * (PI * t / 0.005).cos() } else { 1.0 };
                let rel = if t > tone_secs - 0.055 {
                    let u = ((t - (tone_secs - 0.055)) / 0.055).clamp(0.0, 1.0);
                    0.5 + 0.5 * (PI * u).cos()
                } else {
                    1.0
                };
                phase1 += 2.0 * PI * 880.0 / SR as f32;
                let e1 = att * rel * (-t / 0.085).exp();
                let mut v = phase1.sin() * e1 * 0.24;
                let lt = t - 0.048;
                if lt >= 0.0 {
                    let a2 = if lt < 0.005 { 0.5 - 0.5 * (PI * lt / 0.005).cos() } else { 1.0 };
                    phase2 += 2.0 * PI * 1318.51 / SR as f32;
                    phase3 += 2.0 * PI * 1760.0 / SR as f32;
                    let e2 = a2 * rel * (-lt / 0.090).exp();
                    v += (phase2.sin() * 0.22 + phase3.sin() * 0.08) * e2;
                }
                v
            }
        };
        left[i] = sample;
        right[i] = sample;
    }

    encode_stereo_wav_48k(&left, &right)
}

// =============================================================================
// Equalizer APO Detection, Config Generation & Deployment
// =============================================================================

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EqApoStatus {
    pub installed: bool,
    pub install_path: Option<PathBuf>,
    pub config_path: Option<PathBuf>,
    pub render_attached: bool,
    pub capture_attached: bool,
    pub render_needs_premix: bool,
    pub config_active: bool,
    pub dsp_dll_deployed: bool,
    pub legacy_apo_detected: bool,
    pub legacy_apo_name: Option<String>,
}

impl EqApoStatus {
    pub fn ready_for_render(&self) -> bool {
        self.installed && self.render_attached
    }
}

/// Locates compiled `robx_dsp.dll` / `RobX_DSP.dll` next to `FirmX.exe` so it can be
/// deployed automatically into Equalizer APO's `config\firmx\RobX_DSP.dll`.
pub fn find_bundled_robx_dsp_dll() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for name in ["RobX_DSP.dll", "robx_dsp.dll"] {
                let p = dir.join(name);
                if p.exists() {
                    return Some(p);
                }
            }
            // In cargo test / dev layouts, check parent target dir as well
            if let Some(pdir) = dir.parent() {
                for name in ["RobX_DSP.dll", "robx_dsp.dll"] {
                    let p = pdir.join(name);
                    if p.exists() {
                        return Some(p);
                    }
                }
            }
        }
    }
    None
}

static PROGRAMDATA_ACL_INIT: Once = Once::new();

fn ensure_programdata_firmx_readable(dir: &Path) {
    #[cfg(windows)]
    PROGRAMDATA_ACL_INIT.call_once(|| {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = std::process::Command::new("icacls")
            .args([
                &dir.to_string_lossy(),
                "/grant",
                "*S-1-5-19:(OI)(CI)(R)",
                "/grant",
                "*S-1-1-0:(OI)(CI)(R)",
                "/grant",
                "*S-1-15-2-1:(OI)(CI)(R)",
                "/C",
                "/Q",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    });
    #[cfg(not(windows))]
    let _ = dir;
}

/// Writes the 256-byte lock-free `robx_live.bin` parameter file exclusively to
/// `C:\ProgramData\FirmX\robx_live.bin` (OUTSIDE Equalizer APO's watched `config\` subtree)
/// so live slider drags NEVER trigger Equalizer APO filter-graph reloads or crackling.
pub fn write_robx_live_params(_status: &EqApoStatus, s: &HeadsetSettings) {
    use std::io::{Seek, SeekFrom, Write};

    let seq = next_live_seq();
    let bytes = s.to_live_params(seq).encode();

    let base = std::env::var("PROGRAMDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(r"C:\ProgramData"));
    let dir = base.join("FirmX");
    if std::fs::create_dir_all(&dir).is_ok() {
        ensure_programdata_firmx_readable(&dir);
        let path = dir.join("robx_live.bin");
        let tmp = dir.join("robx_live.bin.tmp");
        // Try atomic write-and-rename first so audiodg.exe never observes a torn 256-byte frame.
        let atomic_ok = std::fs::write(&tmp, &bytes)
            .and_then(|()| std::fs::rename(&tmp, &path))
            .is_ok();
        if !atomic_ok {
            let _ = std::fs::remove_file(&tmp);
            // Fallback to in-place overwrite (without truncate) on transient Windows read locks.
            for attempt in 0..3 {
                let res = std::fs::OpenOptions::new()
                    .write(true)
                    .create(true)
                    .open(&path)
                    .and_then(|mut f| {
                        f.seek(SeekFrom::Start(0))?;
                        f.write_all(&bytes)
                    });
                if res.is_ok() {
                    break;
                }
                if attempt < 2 {
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
            }
        }
    }
}

pub fn decode_fresh_spectrum_file(
    path: &Path,
    max_age: std::time::Duration,
) -> Option<(u32, [f32; 10])> {
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta.modified().ok()?;
    let age = std::time::SystemTime::now().duration_since(modified).ok()?;
    if age > max_age {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    robx_dsp::decode_spectrum_packet(&bytes)
}

pub fn read_robx_spectrum() -> Option<(u32, [f32; 10])> {
    let base = std::env::var("PROGRAMDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(r"C:\ProgramData"));
    let path = base.join("FirmX").join("robx_spectrum.bin");
    // Ignore stale spectrum snapshots left on disk from an earlier session or suspended stream.
    decode_fresh_spectrum_file(&path, std::time::Duration::from_millis(400))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FirmXProfileBundle {
    pub schema: String,
    pub custom_profiles: Vec<CustomEqProfile>,
    #[serde(default)]
    pub device_profiles: std::collections::BTreeMap<String, DeviceAudioProfile>,
    #[serde(default)]
    pub active_settings: Option<HeadsetSettings>,
}

pub fn export_profiles_json(s: &HeadsetSettings) -> Result<String, String> {
    let bundle = FirmXProfileBundle {
        schema: "firmx_audio_profiles_v1".to_string(),
        custom_profiles: s.custom_profiles.clone(),
        device_profiles: s.device_profiles.clone(),
        active_settings: Some(s.clone()),
    };
    serde_json::to_string_pretty(&bundle).map_err(|e| format!("Failed serializing profiles: {e}"))
}

/// Imports EQ custom profiles and per-device audio profiles from a FirmX JSON bundle,
/// or falls back cleanly to importing Boom 3D `Boom.json` Studio Effects settings.
/// Returns `(custom_profiles_imported, device_profiles_imported)`.
pub fn import_profiles_json(json: &str, s: &mut HeadsetSettings) -> Result<(usize, usize), String> {
    if let Ok(bundle) = serde_json::from_str::<FirmXProfileBundle>(json) {
        let mut eq_added = 0usize;
        for prof in bundle.custom_profiles {
            let nm = prof.name.trim().to_string();
            if nm.is_empty() {
                continue;
            }
            if let Some(existing) = s.custom_profiles.iter_mut().find(|p| p.name == nm) {
                existing.gains_db = prof.gains_db;
            } else {
                s.custom_profiles.push(CustomEqProfile {
                    name: nm,
                    gains_db: prof.gains_db,
                });
            }
            eq_added += 1;
        }
        let dev_added = bundle.device_profiles.len();
        for (k, v) in bundle.device_profiles {
            s.device_profiles.insert(k, v);
        }
        s.sanitize();
        return Ok((eq_added, dev_added));
    }

    // Fallback: Boom 3D `Boom.json` config file
    let val: serde_json::Value = serde_json::from_str(json)
        .map_err(|e| format!("Invalid FirmX or Boom 3D JSON file: {e}"))?;
    let Some(fx) = val.get("Effects").and_then(|v| v.as_object()) else {
        return Err("Unrecognized JSON file (expected FirmX profile bundle or Boom 3D Boom.json).".to_string());
    };
    let bool_of = |k: &str| fx.get(k).and_then(|v| v.as_bool());
    let f32_of = |k: &str| fx.get(k).and_then(|v| v.as_f64()).map(|n| n as f32);

    if let Some(b) = bool_of("IsAmbienceOn") {
        s.ambience_enabled = b;
    }
    if let Some(v) = f32_of("AmbienceValue") {
        s.ambience_pct = (v.clamp(0.0, 1.0) * 100.0).round() as u8;
    }
    if let Some(b) = bool_of("IsFidelityOn") {
        s.fidelity_enabled = b;
    }
    if let Some(v) = f32_of("FidelityValue") {
        s.fidelity_pct = (v.clamp(0.0, 1.0) * 100.0).round() as u8;
    }
    if let Some(b) = bool_of("IsNightModeOn") {
        s.night_mode_enabled = b;
    }
    if let Some(v) = f32_of("NightModeValue") {
        s.night_mode_pct = (v.clamp(0.0, 1.0) * 100.0).round() as u8;
    }
    if let Some(b) = bool_of("IsSpatialOn") {
        s.spatial_enabled = b;
    }
    if let Some(v) = f32_of("SpatialValue") {
        s.spatial_pct = (v.clamp(0.0, 1.0) * 100.0).round() as u8;
    }
    if let Some(b) = bool_of("IsPitchOn") {
        s.pitch_enabled = b;
    }
    if let Some(v) = f32_of("PitchValue") {
        s.pitch_semitones = v.clamp(-12.0, 12.0);
    }
    s.sanitize();
    Ok((0, 1))
}

/// Imports custom 10-band EQ presets directly from Boom 3D's `BoomDB.sqlite` database
/// using Windows' built-in `winsqlite3.dll` (read-only, zero extra crate dependencies).
#[cfg(windows)]
pub fn import_boom3d_sqlite(path: &Path, s: &mut HeadsetSettings) -> Result<(usize, usize), String> {
    use core::ffi::{c_char, c_void, CStr};
    use std::ffi::CString;
    use std::ptr::{null, null_mut};

    const SQLITE_OPEN_READONLY: i32 = 0x0000_0001;
    const SQLITE_ROW: i32 = 100;

    #[link(name = "winsqlite3")]
    extern "system" {
        fn sqlite3_open_v2(
            filename: *const c_char,
            pp_db: *mut *mut c_void,
            flags: i32,
            z_vfs: *const c_char,
        ) -> i32;
        fn sqlite3_prepare_v2(
            db: *mut c_void,
            z_sql: *const c_char,
            n_byte: i32,
            pp_stmt: *mut *mut c_void,
            pz_tail: *mut *const c_char,
        ) -> i32;
        fn sqlite3_step(stmt: *mut c_void) -> i32;
        fn sqlite3_column_text(stmt: *mut c_void, col: i32) -> *const u8;
        fn sqlite3_column_double(stmt: *mut c_void, col: i32) -> f64;
        fn sqlite3_finalize(stmt: *mut c_void) -> i32;
        fn sqlite3_close(db: *mut c_void) -> i32;
    }

    let path_str = path.to_string_lossy().to_string();
    let c_path = CString::new(path_str).map_err(|_| "Invalid BoomDB.sqlite path.".to_string())?;
    let mut db: *mut c_void = null_mut();
    unsafe {
        if sqlite3_open_v2(c_path.as_ptr(), &mut db, SQLITE_OPEN_READONLY, null()) != 0 || db.is_null() {
            if !db.is_null() {
                sqlite3_close(db);
            }
            return Err("Could not open BoomDB.sqlite read-only.".to_string());
        }
        let sql_custom = CString::new(
            "SELECT Title, S3, S6, S9, S12, S15, S18, S21, S24, S27, S30 FROM EQNormalData WHERE EQType = 'My Presets'",
        )
        .unwrap();
        let mut stmt: *mut c_void = null_mut();
        let mut rc = sqlite3_prepare_v2(db, sql_custom.as_ptr(), -1, &mut stmt, null_mut());
        if rc != 0 || stmt.is_null() {
            sqlite3_close(db);
            return Err("BoomDB.sqlite is missing the expected EQNormalData table.".to_string());
        }
        let mut imported = 0usize;
        let read_rows = |st: *mut c_void, out: &mut Vec<CustomEqProfile>| {
            while sqlite3_step(st) == SQLITE_ROW {
                let raw_t = sqlite3_column_text(st, 0);
                if raw_t.is_null() {
                    continue;
                }
                let title = CStr::from_ptr(raw_t as *const c_char)
                    .to_string_lossy()
                    .trim()
                    .chars()
                    .take(28)
                    .collect::<String>();
                if title.is_empty() {
                    continue;
                }
                let mut gains = [0.0_f32; 10];
                for i in 0..10 {
                    let g = sqlite3_column_double(st, (i + 1) as i32) as f32;
                    gains[i] = if g.is_finite() {
                        ((g * 10.0).round() * 0.1).clamp(-12.0, 12.0)
                    } else {
                        0.0
                    };
                }
                out.push(CustomEqProfile {
                    name: title,
                    gains_db: gains,
                });
            }
        };
        let mut rows = Vec::new();
        read_rows(stmt, &mut rows);
        let _ = sqlite3_finalize(stmt);

        if rows.is_empty() {
            let sql_all = CString::new(
                "SELECT Title, S3, S6, S9, S12, S15, S18, S21, S24, S27, S30 FROM EQNormalData",
            )
            .unwrap();
            let mut stmt2: *mut c_void = null_mut();
            rc = sqlite3_prepare_v2(db, sql_all.as_ptr(), -1, &mut stmt2, null_mut());
            if rc == 0 && !stmt2.is_null() {
                read_rows(stmt2, &mut rows);
                let _ = sqlite3_finalize(stmt2);
            }
        }
        let _ = sqlite3_close(db);

        for prof in rows {
            if let Some(existing) = s.custom_profiles.iter_mut().find(|p| p.name == prof.name) {
                existing.gains_db = prof.gains_db;
            } else {
                s.custom_profiles.push(prof);
            }
            imported += 1;
        }
        s.sanitize();
        if imported == 0 {
            Err("No custom EQ presets found inside BoomDB.sqlite.".to_string())
        } else {
            Ok((imported, 0))
        }
    }
}

#[cfg(not(windows))]
pub fn import_boom3d_sqlite(_path: &Path, _s: &mut HeadsetSettings) -> Result<(usize, usize), String> {
    Err("BoomDB.sqlite import is only supported on Windows.".to_string())
}

pub fn boom3d_default_dir() -> Option<PathBuf> {
    let base = std::env::var("LOCALAPPDATA").ok()?;
    let cand = PathBuf::from(base).join("Boom 3D");
    if cand.is_dir() {
        Some(cand)
    } else {
        None
    }
}

#[cfg(windows)]
mod win_file_dialog {
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::path::PathBuf;
    use std::ptr::{null, null_mut};

    #[repr(C)]
    #[allow(non_snake_case)]
    struct OPENFILENAMEW {
        lStructSize: u32,
        hwndOwner: *mut c_void,
        hInstance: *mut c_void,
        lpstrFilter: *const u16,
        lpstrCustomFilter: *mut u16,
        nMaxCustFilter: u32,
        nFilterIndex: u32,
        lpstrFile: *mut u16,
        nMaxFile: u32,
        lpstrFileTitle: *mut u16,
        nMaxFileTitle: u32,
        lpstrInitialDir: *const u16,
        lpstrTitle: *const u16,
        Flags: u32,
        nFileOffset: u16,
        nFileExtension: u16,
        lpstrDefExt: *const u16,
        lCustData: isize,
        lpfnHook: *const c_void,
        lpTemplateName: *const u16,
        pvReserved: *mut c_void,
        dwReserved: u32,
        FlagsEx: u32,
    }

    #[link(name = "comdlg32")]
    extern "system" {
        fn GetSaveFileNameW(ofn: *mut OPENFILENAMEW) -> i32;
        fn GetOpenFileNameW(ofn: *mut OPENFILENAMEW) -> i32;
    }

    const OFN_OVERWRITEPROMPT: u32 = 0x0000_0002;
    const OFN_FILEMUSTEXIST: u32 = 0x0000_1000;
    const OFN_PATHMUSTEXIST: u32 = 0x0000_0800;
    const OFN_NOCHANGEDIR: u32 = 0x0000_0008;

    fn wide_nul(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn save_json(default_name: &str) -> Option<PathBuf> {
        let mut buf = vec![0u16; 1024];
        let def_w: Vec<u16> = default_name.encode_utf16().collect();
        let n = def_w.len().min(buf.len() - 1);
        buf[..n].copy_from_slice(&def_w[..n]);
        let filter: Vec<u16> = "FirmX Profiles (*.json)\0*.json\0All Files (*.*)\0*.*\0\0"
            .encode_utf16()
            .collect();
        let title = wide_nul("Export FirmX Audio Profiles");
        let ext = wide_nul("json");
        let mut ofn = OPENFILENAMEW {
            lStructSize: size_of::<OPENFILENAMEW>() as u32,
            hwndOwner: null_mut(),
            hInstance: null_mut(),
            lpstrFilter: filter.as_ptr(),
            lpstrCustomFilter: null_mut(),
            nMaxCustFilter: 0,
            nFilterIndex: 1,
            lpstrFile: buf.as_mut_ptr(),
            nMaxFile: buf.len() as u32,
            lpstrFileTitle: null_mut(),
            nMaxFileTitle: 0,
            lpstrInitialDir: null(),
            lpstrTitle: title.as_ptr(),
            Flags: OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
            nFileOffset: 0,
            nFileExtension: 0,
            lpstrDefExt: ext.as_ptr(),
            lCustData: 0,
            lpfnHook: null(),
            lpTemplateName: null(),
            pvReserved: null_mut(),
            dwReserved: 0,
            FlagsEx: 0,
        };
        if unsafe { GetSaveFileNameW(&mut ofn) } != 0 {
            let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            Some(PathBuf::from(String::from_utf16_lossy(&buf[..end])))
        } else {
            None
        }
    }

    pub fn open_json() -> Option<PathBuf> {
        let mut buf = vec![0u16; 1024];
        let filter: Vec<u16> = "All Supported Profiles (*.json;*.sqlite)\0*.json;*.sqlite\0FirmX Profiles (*.json)\0*.json\0Boom 3D Database (*.sqlite)\0*.sqlite\0All Files (*.*)\0*.*\0\0"
            .encode_utf16()
            .collect();
        let title = wide_nul("Import FirmX or Boom 3D Audio Profiles");
        let init_dir_w = super::boom3d_default_dir().map(|p| wide_nul(&p.to_string_lossy()));
        let mut ofn = OPENFILENAMEW {
            lStructSize: size_of::<OPENFILENAMEW>() as u32,
            hwndOwner: null_mut(),
            hInstance: null_mut(),
            lpstrFilter: filter.as_ptr(),
            lpstrCustomFilter: null_mut(),
            nMaxCustFilter: 0,
            nFilterIndex: 1,
            lpstrFile: buf.as_mut_ptr(),
            nMaxFile: buf.len() as u32,
            lpstrFileTitle: null_mut(),
            nMaxFileTitle: 0,
            lpstrInitialDir: init_dir_w.as_ref().map_or(null(), |w| w.as_ptr()),
            lpstrTitle: title.as_ptr(),
            Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
            nFileOffset: 0,
            nFileExtension: 0,
            lpstrDefExt: null(),
            lCustData: 0,
            lpfnHook: null(),
            lpTemplateName: null(),
            pvReserved: null_mut(),
            dwReserved: 0,
            FlagsEx: 0,
        };
        if unsafe { GetOpenFileNameW(&mut ofn) } != 0 {
            let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            Some(PathBuf::from(String::from_utf16_lossy(&buf[..end])))
        } else {
            None
        }
    }
}

pub fn pick_save_profiles_path() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        win_file_dialog::save_json("firmx_audio_profiles.json")
    }
    #[cfg(not(windows))]
    {
        None
    }
}

pub fn pick_open_profiles_path() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        win_file_dialog::open_json()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

#[allow(dead_code)]
pub fn generate_eq_apo_txt(
    s: &HeadsetSettings,
    render_guid: Option<&str>,
    capture_guid: Option<&str>,
) -> String {
    generate_eq_apo_txt_with_dll(s, render_guid, capture_guid, None, None)
}

#[allow(dead_code)]
pub fn generate_eq_apo_txt_with_paths(
    s: &HeadsetSettings,
    render_guid: Option<&str>,
    capture_guid: Option<&str>,
    cfg_dir: Option<&Path>,
    use_robx_vst: bool,
) -> String {
    let dll_path = use_robx_vst.then(|| match cfg_dir {
        Some(dir) => dir.join("firmx").join("RobX_DSP.dll"),
        None => PathBuf::from(r"firmx\RobX_DSP.dll"),
    });
    generate_eq_apo_txt_with_dll(s, render_guid, capture_guid, cfg_dir, dll_path.as_deref())
}

pub fn generate_eq_apo_txt_with_dll(
    s: &HeadsetSettings,
    render_guid: Option<&str>,
    capture_guid: Option<&str>,
    cfg_dir: Option<&Path>,
    vst_dll_path: Option<&Path>,
) -> String {
    generate_eq_apo_txt_with_stage(s, render_guid, capture_guid, cfg_dir, vst_dll_path, false)
}

/// Generates Equalizer APO rules scoped strictly to each target endpoint `{GUID}`.
/// When `vst_dll_path` is present, `RobX_DSP` stays permanently loaded on the active
/// render & capture endpoints and handles Master Bypass, 64-bit 10-band EQ, SoundTouch/
/// Signalsmith Pitch, Rob3D 7.1, Studio FX, and Mic Studio smoothly via
/// `C:\ProgramData\FirmX\robx_live.bin` with ZERO Equalizer APO reload clicks or dropouts.
/// When `render_use_premix` is true (e.g. Windows 11 Bluetooth A2DP still hooked in SFX/EFX
/// mode where `BthA2dpSrc` ignores EFX `,7`), runs `Stage: pre-mix` so Bluetooth audio gets
/// full RobX DSP immediately without requiring an Admin prompt.
pub fn generate_eq_apo_txt_with_stage(
    s: &HeadsetSettings,
    render_guid: Option<&str>,
    capture_guid: Option<&str>,
    cfg_dir: Option<&Path>,
    vst_dll_path: Option<&Path>,
    render_use_premix: bool,
) -> String {
    let mut out = String::with_capacity(1280);
    out.push_str("# Managed automatically by FirmX / RobX Audio Engine\n");
    out.push_str("# Do not edit directly - changes will be overwritten by FirmX.\n\n");

    let render_stage = if render_use_premix { "pre-mix" } else { "post-mix" };
    let hrtf_prefix = match cfg_dir {
        Some(dir) => format!("{}\\", dir.join("firmx").to_string_lossy()),
        None => r"firmx\".to_string(),
    };

    if let Some(dll) = vst_dll_path {
        let dll_str = dll.to_string_lossy();
        if let Some(rguid) = render_guid {
            let dev_guid = extract_endpoint_guid(rguid);
            let dev_target = if dev_guid.is_empty() { rguid } else { dev_guid.as_str() };
            out.push_str(&format!("Device: {dev_target}\n"));
            out.push_str(&format!("Stage: {render_stage}\n"));
            out.push_str(&format!("VSTPlugin: Library \"{dll_str}\" Mode 0\n\n"));
        }
        if let Some(cguid) = capture_guid {
            let dev_guid = extract_endpoint_guid(cguid);
            let dev_target = if dev_guid.is_empty() { cguid } else { dev_guid.as_str() };
            out.push_str(&format!("Device: {dev_target}\n"));
            out.push_str("Stage: capture\n");
            out.push_str(&format!("VSTPlugin: Library \"{dll_str}\" Mode 1\n\n"));
        }
        out.push_str("Device: all\n");
        out.push_str("Channel: all\n");
        return out;
    }

    if !s.master_enabled {
        out.push_str("# RobX Audio Engine is currently bypassed.\n");
        out.push_str("Device: all\nChannel: all\n");
        return out;
    }

    if let Some(rguid) = render_guid {
        let dev_guid = extract_endpoint_guid(rguid);
        let dev_target = if dev_guid.is_empty() { rguid } else { dev_guid.as_str() };
        out.push_str(&format!("Device: {dev_target}\n"));
        out.push_str(&format!("Stage: {render_stage}\n"));
        let preamp = effective_preamp_db(s);
        out.push_str(&format!("Preamp: {preamp:.2} dB\n"));

        if s.eq_enabled {
            for (i, (&fc, &gain)) in EQ_BAND_FREQS.iter().zip(s.eq_gains_db.iter()).enumerate() {
                if gain.abs() >= 0.05 {
                    out.push_str(&format!(
                        "Filter {}: ON PK Fc {fc} Hz Gain {gain:.1} dB Q {EQ_BAND_Q:.2}\n",
                        i + 1
                    ));
                }
            }
        }

        if s.surround_mode != SurroundMode::Off {
            out.push_str("Copy: LL=L LR=L RL=R RR=R\n");
            out.push_str(&format!("Channel: LL\nConvolution: {hrtf_prefix}firmx_ll.wav\n"));
            out.push_str(&format!("Channel: LR\nConvolution: {hrtf_prefix}firmx_lr.wav\n"));
            out.push_str(&format!("Channel: RL\nConvolution: {hrtf_prefix}firmx_rl.wav\n"));
            out.push_str(&format!("Channel: RR\nConvolution: {hrtf_prefix}firmx_rr.wav\n"));
            out.push_str("Channel: all\n");
            out.push_str("Copy: L=LL+RL R=LR+RR\n");
            out.push_str("Channel: L R\n");
            if s.surround_clarity_db >= 0.05 {
                out.push_str(&format!(
                    "Filter: ON PK Fc 3200 Hz Gain {:.1} dB Q 1.10\n",
                    s.surround_clarity_db
                ));
            }
        }
        out.push('\n');
    }

    if let Some(cguid) = capture_guid {
        if s.any_mic_dsp_needed() {
            let dev_guid = extract_endpoint_guid(cguid);
            let dev_target = if dev_guid.is_empty() { cguid } else { dev_guid.as_str() };
            out.push_str(&format!("Device: {dev_target}\n"));
            out.push_str("Stage: capture\n");
            if s.mic_preamp_db.abs() >= 0.05 {
                out.push_str(&format!("Preamp: {:.1} dB\n", s.mic_preamp_db));
            }
            if s.mic_high_pass {
                out.push_str("Filter: ON HP Fc 110 Hz\n");
                out.push_str("Filter: ON HP Fc 110 Hz\n");
            }
            if s.mic_voice_clarity {
                out.push_str("Filter: ON PK Fc 260 Hz Gain -3.8 dB Q 1.10\n");
                out.push_str("Filter: ON PK Fc 3400 Hz Gain 4.5 dB Q 1.00\n");
                out.push_str("Filter: ON HSC Fc 7500 Hz Gain 3.2 dB\n");
            }
            out.push('\n');
        }
    }

    // Always restore global scope so rules never leak onto other speakers/mics.
    out.push_str("Device: all\n");
    out.push_str("Channel: all\n");
    out
}

/// Deploys the bundled `robx_dsp.dll` under a content-hashed filename (`RobX_DSP_<hash>.dll`)
/// so upgrading the DSP plugin hot-swaps cleanly inside `audiodg.exe` without Windows
/// `LoadLibrary` sharing violations, and sweeps older unused copies when unlocked.
fn deploy_robx_dsp_dll(firmx_dir: &Path) -> Option<PathBuf> {
    if let Some(src_dll) = find_bundled_robx_dsp_dll() {
        if let Ok(bytes) = std::fs::read(&src_dll) {
            let hash = fnv1a_32(&bytes);
            let target_name = format!("RobX_DSP_{hash:08x}.dll");
            let dst_dll = firmx_dir.join(&target_name);
            let needs_copy = std::fs::metadata(&dst_dll)
                .map(|m| m.len() != bytes.len() as u64)
                .unwrap_or(true);
            if needs_copy {
                let _ = std::fs::write(&dst_dll, &bytes);
            }
            if dst_dll.exists() {
                if let Ok(entries) = std::fs::read_dir(firmx_dir) {
                    for e in entries.flatten() {
                        let name = e.file_name().to_string_lossy().to_string();
                        if name.starts_with("RobX_DSP")
                            && name.ends_with(".dll")
                            && !name.eq_ignore_ascii_case(&target_name)
                        {
                            let _ = std::fs::remove_file(e.path());
                        }
                    }
                }
                return Some(dst_dll);
            }
        }
    }
    // Fallback to any already-deployed RobX_DSP*.dll in firmx_dir
    find_deployed_robx_dll(firmx_dir)
}

fn find_deployed_robx_dll(firmx_dir: &Path) -> Option<PathBuf> {
    let entries = std::fs::read_dir(firmx_dir).ok()?;
    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with("RobX_DSP") && name.ends_with(".dll") {
            let mtime = e
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .unwrap_or(std::time::UNIX_EPOCH);
            if best.as_ref().is_none_or(|(bt, _)| mtime >= *bt) {
                best = Some((mtime, e.path()));
            }
        }
    }
    best.map(|(_, p)| p)
}

/// Cleans Equalizer APO's stock demo `config.txt` lines (`Preamp: -6 dB`, `Include: example.txt`,
/// stock flat `GraphicEQ`) while preserving any custom user lines and ensuring `firmx_whg03p.txt`
/// is included once.
pub fn sanitize_main_eq_apo_config(existing: &str) -> (String, bool) {
    const INCLUDE_LINE: &str = "Include: firmx\\firmx_whg03p.txt";
    let mut lines: Vec<String> = Vec::new();
    let mut changed = false;
    let mut has_include = false;

    for raw in existing.lines() {
        let trimmed = raw.trim();
        let lower = trimmed.to_ascii_lowercase();
        if lower == "include: firmx\\firmx_whg03p.txt" || lower == "include: firmx/firmx_whg03p.txt" {
            has_include = true;
            lines.push(raw.to_string());
        } else if lower == "preamp: -6 db"
            || lower == "include: example.txt"
            || lower == "graphiceq: 25 0; 40 0; 63 0; 100 0; 160 0; 250 0; 400 0; 630 0; 1000 0; 1600 0; 2500 0; 4000 0; 6300 0; 10000 0; 16000 0"
        {
            lines.push(format!("# [Disabled by FirmX] {trimmed}"));
            changed = true;
        } else {
            lines.push(raw.to_string());
        }
    }

    if !has_include {
        lines.push(INCLUDE_LINE.to_string());
        changed = true;
    }

    let mut out = lines.join("\n");
    if !out.is_empty() {
        out.push('\n');
    }
    (out, changed)
}

pub fn apply_eq_apo_config(
    status: &EqApoStatus,
    s: &HeadsetSettings,
    render_guid: Option<&str>,
    capture_guid: Option<&str>,
) -> Result<bool, String> {
    write_robx_live_params(status, s);
    if !status.installed {
        return Err("Equalizer APO is not installed yet.".to_string());
    }
    let Some(cfg_dir) = &status.config_path else {
        return Err("Could not locate Equalizer APO config folder.".to_string());
    };
    let firmx_dir = cfg_dir.join("firmx");
    std::fs::create_dir_all(&firmx_dir)
        .map_err(|e| format!("Could not create {} (try running as admin once): {e}", firmx_dir.display()))?;

    // Remove any legacy robx_live.bin inside Equalizer APO's watched config\firmx subtree
    let legacy_live = firmx_dir.join("robx_live.bin");
    if legacy_live.exists() {
        let _ = std::fs::remove_file(&legacy_live);
    }

    // Deploy content-hashed RobX_DSP_<hash>.dll (zero LoadLibrary lock collisions on upgrades!)
    let deployed_dll = deploy_robx_dsp_dll(&firmx_dir);
    let dll_ready = deployed_dll.is_some();

    if !dll_ready && s.surround_mode != SurroundMode::Off {
        let k = synthesize_hrtf_kernels_48k(s);
        std::fs::write(firmx_dir.join("firmx_ll.wav"), encode_wav_f32_mono(&k.ll, 48_000))
            .map_err(|e| format!("Failed writing HRTF kernel LL: {e}"))?;
        std::fs::write(firmx_dir.join("firmx_lr.wav"), encode_wav_f32_mono(&k.lr, 48_000))
            .map_err(|e| format!("Failed writing HRTF kernel LR: {e}"))?;
        std::fs::write(firmx_dir.join("firmx_rl.wav"), encode_wav_f32_mono(&k.rl, 48_000))
            .map_err(|e| format!("Failed writing HRTF kernel RL: {e}"))?;
        std::fs::write(firmx_dir.join("firmx_rr.wav"), encode_wav_f32_mono(&k.rr, 48_000))
            .map_err(|e| format!("Failed writing HRTF kernel RR: {e}"))?;
    }

    let txt = generate_eq_apo_txt_with_stage(
        s,
        render_guid,
        capture_guid,
        Some(cfg_dir),
        deployed_dll.as_deref(),
        status.render_needs_premix,
    );
    let target_cfg = firmx_dir.join("firmx_whg03p.txt");
    // Only rewrite firmx_whg03p.txt when contents actually change (prevents Equalizer APO reload clicks!)
    if std::fs::read_to_string(&target_cfg).ok().as_deref() != Some(txt.as_str()) {
        std::fs::write(&target_cfg, txt)
            .map_err(|e| format!("Could not write {}: {e}", target_cfg.display()))?;
    }

    // Neutralize stock demo lines (Preamp: -6 dB, example.txt) and ensure our include exists
    let main_cfg = cfg_dir.join("config.txt");
    let existing = std::fs::read_to_string(&main_cfg).unwrap_or_default();
    let (updated, changed) = sanitize_main_eq_apo_config(&existing);
    if changed {
        std::fs::write(&main_cfg, updated)
            .map_err(|e| format!("Could not update {}: {e}", main_cfg.display()))?;
    }

    Ok(dll_ready)
}

#[cfg(windows)]
pub fn detect_eq_apo(render_guid: Option<&str>, capture_guid: Option<&str>) -> EqApoStatus {
    let mut st = EqApoStatus::default();

    let reg_install = read_reg_sz_hklm("SOFTWARE\\EqualizerAPO", "InstallPath");
    let reg_config = read_reg_sz_hklm("SOFTWARE\\EqualizerAPO", "ConfigPath");

    let install_path = reg_install
        .map(PathBuf::from)
        .filter(|p| p.join("EqualizerAPO.dll").exists())
        .or_else(|| {
            let p = PathBuf::from(r"C:\Program Files\FirmX\engine");
            p.join("EqualizerAPO.dll").exists().then_some(p)
        })
        .or_else(|| {
            let p = PathBuf::from(r"C:\Program Files\EqualizerAPO");
            p.join("EqualizerAPO.dll").exists().then_some(p)
        });

    if let Some(ip) = install_path {
        let cfg = reg_config
            .map(PathBuf::from)
            .filter(|p| p.exists())
            .unwrap_or_else(|| ip.join("config"));
        let expected_dll = ip.join("EqualizerAPO.dll");
        let com_pre = read_reg_sz_hklm(
            &format!("SOFTWARE\\Classes\\CLSID\\{EQ_APO_PRE_MIX_CLSID}\\InprocServer32"),
            "",
        );
        let com_post = read_reg_sz_hklm(
            &format!("SOFTWARE\\Classes\\CLSID\\{EQ_APO_POST_MIX_CLSID}\\InprocServer32"),
            "",
        );
        let com_ok = [com_pre, com_post].into_iter().all(|p| {
            p.as_deref()
                .map(|s| s.eq_ignore_ascii_case(&expected_dll.to_string_lossy()) && Path::new(s).exists())
                .unwrap_or(false)
        });
        st.installed = com_ok;
        st.config_active = com_ok && cfg.join("firmx").join("firmx_whg03p.txt").exists();
        st.dsp_dll_deployed = find_deployed_robx_dll(&cfg.join("firmx")).is_some();
        st.install_path = Some(ip);
        st.config_path = Some(cfg);
    }

    if let Some(rg) = render_guid {
        let (attached, legacy_name, needs_premix) = inspect_endpoint_fx("Render", rg);
        st.render_attached = attached;
        st.render_needs_premix = needs_premix;
        if let Some(name) = legacy_name {
            st.legacy_apo_detected = true;
            st.legacy_apo_name = Some(name);
        }
    }
    if let Some(cg) = capture_guid {
        let (attached, _, _) = inspect_endpoint_fx("Capture", cg);
        st.capture_attached = attached;
    }

    st
}

#[cfg(not(windows))]
pub fn detect_eq_apo(_render_guid: Option<&str>, _capture_guid: Option<&str>) -> EqApoStatus {
    EqApoStatus::default()
}

#[cfg(windows)]
fn read_reg_sz_hklm(subkey: &str, value_name: &str) -> Option<String> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ,
    };

    let sk: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
    let vn: Vec<u16> = value_name.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let mut hkey: HKEY = null_mut();
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, sk.as_ptr(), 0, KEY_READ, &mut hkey) != ERROR_SUCCESS {
            return None;
        }
        let mut size: u32 = 0;
        let q1 = RegQueryValueExW(hkey, vn.as_ptr(), null(), null_mut(), null_mut(), &mut size);
        if q1 != ERROR_SUCCESS || size < 2 {
            RegCloseKey(hkey);
            return None;
        }
        let mut buf = vec![0u16; (size as usize + 1) / 2];
        let q2 = RegQueryValueExW(
            hkey,
            vn.as_ptr(),
            null(),
            null_mut(),
            buf.as_mut_ptr() as *mut u8,
            &mut size,
        );
        RegCloseKey(hkey);
        if q2 != ERROR_SUCCESS {
            return None;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..len]))
    }
}

/// Extracts the trailing `{GUID}` segment from a Core Audio endpoint ID
/// such as `"{0.0.0.00000000}.{6f03b398-04a1-41db-b07f-4696aa80d009}"`.
pub fn extract_endpoint_guid(id: &str) -> String {
    let tail = id.rsplit('.').next().unwrap_or(id).trim();
    if tail.starts_with('{') && tail.ends_with('}') {
        tail.to_string()
    } else if !tail.is_empty() {
        format!("{{{}}}", tail.trim_matches(|c| c == '{' || c == '}'))
    } else {
        String::new()
    }
}

/// Decodes UTF-16LE bytes from either `REG_SZ` or `REG_MULTI_SZ` into non-empty strings.
#[cfg(any(windows, test))]
fn decode_reg_strings(data: &[u8], is_multi_sz: bool) -> Vec<String> {
    if data.len() < 2 {
        return Vec::new();
    }
    let u16s: Vec<u16> = data
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    if !is_multi_sz {
        let end = u16s.iter().position(|&c| c == 0).unwrap_or(u16s.len());
        let s = String::from_utf16_lossy(&u16s[..end]);
        return if s.is_empty() { Vec::new() } else { vec![s] };
    }
    let mut out = Vec::new();
    for part in u16s.split(|&c| c == 0) {
        if part.is_empty() {
            continue;
        }
        out.push(String::from_utf16_lossy(part));
    }
    out
}

#[cfg(windows)]
fn is_bluetooth_mm_endpoint(flow: &str, endpoint_guid: &str) -> bool {
    let props_key = format!(
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\MMDevices\\Audio\\{flow}\\{endpoint_guid}\\Properties"
    );
    if let Some(enumerator) = read_reg_sz_hklm(&props_key, "{a45c254e-df1c-4efd-8020-67d146a850e0},24") {
        if enumerator.eq_ignore_ascii_case("BTHENUM") || enumerator.eq_ignore_ascii_case("BTHHFENUM") {
            return true;
        }
    }
    if let Some(drv) = read_reg_sz_hklm(&props_key, "{a8b865dd-2e3d-4094-ad97-e593a70c75d6},6") {
        if drv.to_ascii_uppercase().contains("BTHA2DP") {
            return true;
        }
    }
    false
}

#[cfg(windows)]
fn inspect_endpoint_fx(flow: &str, guid: &str) -> (bool, Option<String>, bool) {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegEnumValueW, RegOpenKeyExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ,
        REG_MULTI_SZ, REG_SZ,
    };

    let endpoint_guid = extract_endpoint_guid(guid);
    if endpoint_guid.is_empty() {
        return (false, None, false);
    }
    let subkey = format!(
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\MMDevices\\Audio\\{flow}\\{endpoint_guid}\\FxProperties"
    );
    let sk: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
    let pre_upper = EQ_APO_PRE_MIX_CLSID.to_ascii_uppercase();
    let post_upper = EQ_APO_POST_MIX_CLSID.to_ascii_uppercase();

    let mut attached = false;
    let mut legacy: Option<String> = None;
    let mut has_sfx_premix = false;
    let mut has_mfx_postmix = false;

    unsafe {
        let mut hkey: HKEY = null_mut();
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, sk.as_ptr(), 0, KEY_READ, &mut hkey) != ERROR_SUCCESS {
            return (false, None, false);
        }

        let mut idx = 0u32;
        loop {
            let mut name_buf = [0u16; 256];
            let mut name_len = name_buf.len() as u32;
            let mut val_type = 0u32;
            let mut data_buf = [0u8; 2048];
            let mut data_len = data_buf.len() as u32;
            let rc = RegEnumValueW(
                hkey,
                idx,
                name_buf.as_mut_ptr(),
                &mut name_len,
                null(),
                &mut val_type,
                data_buf.as_mut_ptr(),
                &mut data_len,
            );
            if rc != ERROR_SUCCESS {
                break;
            }
            idx += 1;
            let val_name = String::from_utf16_lossy(&name_buf[..name_len as usize])
                .to_ascii_lowercase();
            if (val_type == REG_SZ || val_type == REG_MULTI_SZ) && data_len >= 2 {
                let strings = decode_reg_strings(
                    &data_buf[..data_len as usize],
                    val_type == REG_MULTI_SZ,
                );
                for val in strings {
                    let upper = val.to_ascii_uppercase();
                    if upper.contains(&post_upper) || upper.contains(&pre_upper) {
                        attached = true;
                    }
                    if val_name.ends_with(",5") && upper.contains(&pre_upper) {
                        has_sfx_premix = true;
                    }
                    if val_name.ends_with(",6") && upper.contains(&post_upper) {
                        has_mfx_postmix = true;
                    }
                    if legacy.is_none()
                        && (upper.contains("XEAR")
                            || upper.contains("FANTECH")
                            || upper.contains("C-MEDIA")
                            || upper.contains("CMEDIA"))
                    {
                        legacy = Some(val);
                    }
                }
            }
        }
        RegCloseKey(hkey);
    }

    // Windows 11 Bluetooth A2DP (BthA2dpSrc) only runs SFX (,5) + MFX (,6) and ignores EFX (,7).
    // If Bluetooth is currently hooked in SFX/EFX mode without MFX PostMix, run Stage: pre-mix
    // so RobX processes Bluetooth audio immediately even before re-attaching in SFX/MFX mode!
    let needs_premix = flow.eq_ignore_ascii_case("Render")
        && attached
        && has_sfx_premix
        && !has_mfx_postmix
        && is_bluetooth_mm_endpoint(flow, &endpoint_guid);

    (attached, legacy, needs_premix)
}

fn ps_single_quote(s: &str) -> String {
    s.replace('\'', "''")
}

/// Builds the single elevated PowerShell script that silently installs Equalizer APO
/// (if missing), disables its blocking Configurator/DeviceSelector popup, grants
/// Authenticated Users Modify permissions on `config\firmx` and `config.txt`, attaches
/// Equalizer APO directly to the given Render/Capture endpoints (handling both legacy
/// `,5`/`,7` `REG_SZ` and Realtek UAD composite `,13`/`,15` `REG_MULTI_SZ`), and restarts
/// Builds the single elevated PowerShell script that deploys the minimal DLL-only
/// Equalizer APO engine (`EqualizerAPO.dll`, `fftw3f.dll`, `sndfile.dll`, MSVC runtime)
/// into `C:\Program Files\FirmX\engine` (zero GUI apps, zero Qt6, zero UpdateChecker,
/// zero Start Menu clutter), removes any legacy standalone Equalizer APO install cleanly,
/// grants read-execute ACLs on engine DLLs and Modify ACLs on `config\firmx`, attaches
/// to all Render/Capture endpoints, and restarts `audiosrv`.
pub fn build_robx_engine_install_script(
    installer_path: Option<&Path>,
    render_guids: &[String],
    capture_guids: &[String],
    err_log_path: &Path,
) -> String {
    let installer_ps = match installer_path {
        Some(p) => format!("'{}'", ps_single_quote(&p.to_string_lossy())),
        None => "$null".to_string(),
    };
    let render_ps = render_guids
        .iter()
        .map(|g| format!("'{}'", ps_single_quote(g)))
        .collect::<Vec<_>>()
        .join(", ");
    let capture_ps = capture_guids
        .iter()
        .map(|g| format!("'{}'", ps_single_quote(g)))
        .collect::<Vec<_>>()
        .join(", ");
    let err_ps = ps_single_quote(&err_log_path.to_string_lossy());

    format!(
        r#"$ErrorActionPreference = 'Stop'
$errLog = '{err_ps}'
$preMix = '{EQ_APO_PRE_MIX_CLSID}'
$postMix = '{EQ_APO_POST_MIX_CLSID}'
$defMode = '{EQ_APO_DEFAULT_MODE_CLSID}'
$installerPath = {installer_ps}
$renderGuids = @({render_ps})
$captureGuids = @({capture_ps})

function Write-ErrAndExit($msg, $code) {{
    try {{ Set-Content -Path $errLog -Value $msg -Encoding UTF8 -NoNewline }} catch {{}}
    exit $code
}}

Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class FirmXPriv {{
    [DllImport("advapi32.dll", ExactSpelling = true, SetLastError = true)]
    static extern bool OpenProcessToken(IntPtr h, int acc, out IntPtr phtok);
    [DllImport("advapi32.dll", SetLastError = true)]
    static extern bool LookupPrivilegeValue(string host, string name, out long pluid);
    [DllImport("advapi32.dll", ExactSpelling = true, SetLastError = true)]
    static extern bool AdjustTokenPrivileges(IntPtr htok, bool disall, ref TokPriv1Luid newst, int len, IntPtr prev, IntPtr relen);
    [StructLayout(LayoutKind.Sequential, Pack = 1)]
    struct TokPriv1Luid {{ public int Count; public long Luid; public int Attr; }}
    public static bool EnableTakeOwnership() {{
        IntPtr htok;
        if (!OpenProcessToken(System.Diagnostics.Process.GetCurrentProcess().Handle, 0x28, out htok)) return false;
        TokPriv1Luid tp = new TokPriv1Luid();
        tp.Count = 1; tp.Attr = 0x2;
        if (!LookupPrivilegeValue(null, "SeTakeOwnershipPrivilege", out tp.Luid)) return false;
        return AdjustTokenPrivileges(htok, false, ref tp, 0, IntPtr.Zero, IntPtr.Zero);
    }}
}}
"@ -ErrorAction SilentlyContinue | Out-Null

function Grant-RegKeyAdminWrite($subKeyPath) {{
    try {{
        [FirmXPriv]::EnableTakeOwnership() | Out-Null
        $adminSid = New-Object System.Security.Principal.SecurityIdentifier('S-1-5-32-544')
        $key = [Microsoft.Win32.Registry]::LocalMachine.OpenSubKey(
            $subKeyPath,
            [Microsoft.Win32.RegistryKeyPermissionCheck]::ReadWriteSubTree,
            [System.Security.AccessControl.RegistryRights]::TakeOwnership
        )
        if ($key) {{
            $acl = $key.GetAccessControl([System.Security.AccessControl.AccessControlSections]::Owner)
            $acl.SetOwner($adminSid)
            $key.SetAccessControl($acl)
            $key.Close()
        }}
        $key2 = [Microsoft.Win32.Registry]::LocalMachine.OpenSubKey(
            $subKeyPath,
            [Microsoft.Win32.RegistryKeyPermissionCheck]::ReadWriteSubTree,
            [System.Security.AccessControl.RegistryRights]::ChangePermissions
        )
        if ($key2) {{
            $acl2 = $key2.GetAccessControl()
            $rule = New-Object System.Security.AccessControl.RegistryAccessRule(
                $adminSid,
                [System.Security.AccessControl.RegistryRights]::FullControl,
                [System.Security.AccessControl.InheritanceFlags]::ContainerInherit,
                [System.Security.AccessControl.PropagationFlags]::None,
                [System.Security.AccessControl.AccessControlType]::Allow
            )
            $acl2.SetAccessRule($rule)
            $key2.SetAccessControl($acl2)
            $key2.Close()
        }}
    }} catch {{}}
}}

function Open-WritableRegKey($subKeyPath, $create) {{
    $lm = [Microsoft.Win32.Registry]::LocalMachine
    try {{
        $k = if ($create) {{ $lm.CreateSubKey($subKeyPath, $true) }} else {{ $lm.OpenSubKey($subKeyPath, $true) }}
        if ($k) {{ return $k }}
    }} catch {{}}
    Grant-RegKeyAdminWrite $subKeyPath
    if ($create) {{
        $parent = Split-Path -Path $subKeyPath -Parent
        if ($parent) {{ Grant-RegKeyAdminWrite $parent }}
        return $lm.CreateSubKey($subKeyPath, $true)
    }}
    return $lm.OpenSubKey($subKeyPath, $true)
}}

function Attach-EqApoEndpoint($flow, $guid) {{
    $devSub = "SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\$flow\$guid"
    $fxSub = "$devSub\FxProperties"
    $childSub = "SOFTWARE\EqualizerAPO\Child APOs\$guid"

    $devCheck = [Microsoft.Win32.Registry]::LocalMachine.OpenSubKey($devSub, $false)
    if (-not $devCheck) {{ return $false }}
    $devCheck.Close()

    $fxExisted = $false
    $tmp = [Microsoft.Win32.Registry]::LocalMachine.OpenSubKey($fxSub, $false)
    if ($tmp) {{ $fxExisted = $true; $tmp.Close() }}

    $fxKey = Open-WritableRegKey $fxSub $true
    if (-not $fxKey) {{ return $false }}

    try {{
        if (-not $fxExisted) {{
            $fxKey.SetValue('{{b725f130-47ef-101a-a5f1-02608c9eebac}},10', 'Equalizer APO', [Microsoft.Win32.RegistryValueKind]::String)
        }}

        # Preserve original factory APO values once inside Equalizer APO's Child APOs backup key
        $childKey = [Microsoft.Win32.Registry]::LocalMachine.OpenSubKey($childSub, $true)
        $childExisted = $null -ne $childKey
        if (-not $childKey) {{
            $childKey = [Microsoft.Win32.Registry]::LocalMachine.CreateSubKey($childSub, $true)
        }}
        $apoNames = @(
            '{{d04e05a6-594b-4fb6-a80d-01af5eed7d1d}},1',
            '{{d04e05a6-594b-4fb6-a80d-01af5eed7d1d}},2',
            '{{d04e05a6-594b-4fb6-a80d-01af5eed7d1d}},5',
            '{{d04e05a6-594b-4fb6-a80d-01af5eed7d1d}},6',
            '{{d04e05a6-594b-4fb6-a80d-01af5eed7d1d}},7',
            '{{d04e05a6-594b-4fb6-a80d-01af5eed7d1d}},13',
            '{{d04e05a6-594b-4fb6-a80d-01af5eed7d1d}},14',
            '{{d04e05a6-594b-4fb6-a80d-01af5eed7d1d}},15'
        )
        if (-not $childExisted) {{
            foreach ($vn in $apoNames) {{
                $raw = $fxKey.GetValue($vn, $null)
                if (-not $fxExisted) {{
                    $childKey.SetValue($vn, '!KEY', [Microsoft.Win32.RegistryValueKind]::String)
                }} elseif ($null -eq $raw) {{
                    $childKey.SetValue($vn, '!VALUE', [Microsoft.Win32.RegistryValueKind]::String)
                }} elseif ($raw -is [string[]]) {{
                    $childKey.SetValue($vn, ($raw -join '|'), [Microsoft.Win32.RegistryValueKind]::String)
                }} else {{
                    $childKey.SetValue($vn, [string]$raw, [Microsoft.Win32.RegistryValueKind]::String)
                }}
            }}
        }}
        $childKey.SetValue('PreMixChild', '', [Microsoft.Win32.RegistryValueKind]::String)
        $childKey.SetValue('PostMixChild', '', [Microsoft.Win32.RegistryValueKind]::String)
        $childKey.SetValue('AllowSilentBufferModification', 'true', [Microsoft.Win32.RegistryValueKind]::String)
        $childKey.SetValue('Version', '2', [Microsoft.Win32.RegistryValueKind]::String)
        $childKey.Close()

        $sfxKey = '{{d04e05a6-594b-4fb6-a80d-01af5eed7d1d}},5'
        $mfxKey = '{{d04e05a6-594b-4fb6-a80d-01af5eed7d1d}},6'
        $efxKey = '{{d04e05a6-594b-4fb6-a80d-01af5eed7d1d}},7'
        $lfxKey = '{{d04e05a6-594b-4fb6-a80d-01af5eed7d1d}},1'
        $gfxKey = '{{d04e05a6-594b-4fb6-a80d-01af5eed7d1d}},2'
        $compSfx = '{{d04e05a6-594b-4fb6-a80d-01af5eed7d1d}},13'
        $compEfx = '{{d04e05a6-594b-4fb6-a80d-01af5eed7d1d}},15'
        $modeSfx = '{{d3993a3f-99c2-4402-b5ec-a92a0367664b}},5'
        $modeMfx = '{{d3993a3f-99c2-4402-b5ec-a92a0367664b}},6'
        $modeEfx = '{{d3993a3f-99c2-4402-b5ec-a92a0367664b}},7'
        $disableEnh = '{{1da5d803-d492-4edd-8c23-e0c0ffee7f0e}},5'

        $isBluetooth = $false
        $propKey = [Microsoft.Win32.Registry]::LocalMachine.OpenSubKey("$devSub\Properties", $false)
        if ($propKey) {{
            $enumName = [string]$propKey.GetValue('{{a45c254e-df1c-4efd-8020-67d146a850e0}},24', '')
            $drvSec = [string]$propKey.GetValue('{{a8b865dd-2e3d-4094-ad97-e593a70c75d6}},6', '')
            if ($enumName -eq 'BTHENUM' -or $drvSec -match 'BthA2dp') {{ $isBluetooth = $true }}
            $propKey.Close()
        }}

        $hasComposite = ($null -ne $fxKey.GetValue($compSfx, $null)) -or ($null -ne $fxKey.GetValue($compEfx, $null))
        if ($flow -eq 'Render') {{
            if ($isBluetooth) {{
                # Windows 11 Bluetooth A2DP (BthA2dpSrc) runs SFX (,5) + MFX (,6) and ignores EFX (,7).
                $fxKey.DeleteValue($lfxKey, $false)
                $fxKey.DeleteValue($gfxKey, $false)
                $fxKey.DeleteValue($efxKey, $false)
                $fxKey.SetValue($sfxKey, $preMix, [Microsoft.Win32.RegistryValueKind]::String)
                $fxKey.SetValue($mfxKey, $postMix, [Microsoft.Win32.RegistryValueKind]::String)
                if ($null -eq $fxKey.GetValue($modeSfx, $null)) {{
                    $fxKey.SetValue($modeSfx, [string[]]@($defMode), [Microsoft.Win32.RegistryValueKind]::MultiString)
                }}
                if ($null -eq $fxKey.GetValue($modeMfx, $null)) {{
                    $fxKey.SetValue($modeMfx, [string[]]@($defMode), [Microsoft.Win32.RegistryValueKind]::MultiString)
                }}
            }} elseif ($hasComposite) {{
                $fxKey.SetValue($compSfx, [string[]]@($preMix), [Microsoft.Win32.RegistryValueKind]::MultiString)
                $fxKey.SetValue($compEfx, [string[]]@($postMix), [Microsoft.Win32.RegistryValueKind]::MultiString)
            }} else {{
                $fxKey.DeleteValue($lfxKey, $false)
                $fxKey.DeleteValue($gfxKey, $false)
                $fxKey.SetValue($sfxKey, $preMix, [Microsoft.Win32.RegistryValueKind]::String)
                $fxKey.SetValue($efxKey, $postMix, [Microsoft.Win32.RegistryValueKind]::String)
            }}
            if (-not $isBluetooth) {{
                if ($null -eq $fxKey.GetValue($modeSfx, $null)) {{
                    $fxKey.SetValue($modeSfx, [string[]]@($defMode), [Microsoft.Win32.RegistryValueKind]::MultiString)
                }}
                if ($null -eq $fxKey.GetValue($modeEfx, $null)) {{
                    $fxKey.SetValue($modeEfx, [string[]]@($defMode), [Microsoft.Win32.RegistryValueKind]::MultiString)
                }}
            }}
        }} else {{
            if ($null -ne $fxKey.GetValue($compSfx, $null)) {{
                $fxKey.SetValue($compSfx, [string[]]@($preMix), [Microsoft.Win32.RegistryValueKind]::MultiString)
            }} else {{
                $fxKey.DeleteValue($lfxKey, $false)
                $fxKey.SetValue($sfxKey, $preMix, [Microsoft.Win32.RegistryValueKind]::String)
            }}
            if ($null -eq $fxKey.GetValue($modeSfx, $null)) {{
                $fxKey.SetValue($modeSfx, [string[]]@($defMode), [Microsoft.Win32.RegistryValueKind]::MultiString)
            }}
        }}
        $fxKey.DeleteValue($disableEnh, $false)
        return $true
    }} finally {{
        $fxKey.Close()
    }}
}}

function Collect-AllAudioEndpointGuids($flow, $seedGuids) {{
    $seen = New-Object 'System.Collections.Generic.HashSet[string]' ([System.StringComparer]::OrdinalIgnoreCase)
    $list = New-Object 'System.Collections.Generic.List[string]'
    foreach ($g in $seedGuids) {{
        if ($g -and $seen.Add($g)) {{ $list.Add($g) }}
    }}
    $basePath = "HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\$flow"
    foreach ($item in (Get-ChildItem -Path $basePath -ErrorAction SilentlyContinue)) {{
        $guid = $item.PSChildName
        if (-not $guid -or $seen.Contains($guid)) {{ continue }}
        $st = (Get-ItemProperty -Path $item.PSPath -Name 'DeviceState' -ErrorAction SilentlyContinue).DeviceState
        # Attach all Active (1), NotPresent/previously-plugged USB (4), and Unplugged/paired BT (8) endpoints
        if ($st -notin @(1, 4, 8)) {{ continue }}
        $props = Get-ItemProperty -Path "$($item.PSPath)\Properties" -ErrorAction SilentlyContinue
        $friendly = "$([string]$props.'{{a45c254e-df1c-4efd-8020-67d146a850e0}},2') $([string]$props.'{{b3f8fa53-0004-438e-9003-51a46e139bfc}},6')"
        if ($friendly -match 'Boom Audio') {{ continue }}
        if ($flow -eq 'Render' -and $friendly -match 'Hands-Free') {{ continue }}
        if ($seen.Add($guid)) {{ $list.Add($guid) }}
    }}
    return $list
}}

try {{
    # 1. Deploy minimal DLL-only Equalizer APO engine (GPLv2) into C:\Program Files\FirmX\engine
    #    with zero GUI apps (no Editor, DeviceSelector, Benchmark, UpdateChecker, or Qt6 DLLs).
    $engineDir = 'C:\Program Files\FirmX\engine'
    $engineCfg = Join-Path $engineDir 'config'
    $engineDll = Join-Path $engineDir 'EqualizerAPO.dll'
    $legacyDir = 'C:\Program Files\EqualizerAPO'
    $coreDlls = @('EqualizerAPO.dll', 'fftw3f.dll', 'sndfile.dll', 'msvcp140.dll', 'vcruntime140.dll', 'vcruntime140_1.dll')
    $haveCoreInEngine = (Test-Path $engineDll) -and (-not ($coreDlls | Where-Object {{ -not (Test-Path (Join-Path $engineDir $_)) }}))

    if (-not $haveCoreInEngine) {{
        New-Item -Path $engineDir -ItemType Directory -Force | Out-Null
        if (Test-Path (Join-Path $legacyDir 'EqualizerAPO.dll')) {{
            foreach ($dll in $coreDlls) {{
                $src = Join-Path $legacyDir $dll
                if (Test-Path $src) {{ Copy-Item -Path $src -Destination (Join-Path $engineDir $dll) -Force }}
            }}
        }} elseif ($installerPath -and (Test-Path $installerPath)) {{
            # NSIS /D= must be unquoted and last; use space-free staging path under ProgramData.
            $stageDir = Join-Path $env:ProgramData 'FirmX\eqapo_stage'
            if (Test-Path $stageDir) {{ Remove-Item -Path $stageDir -Recurse -Force -ErrorAction SilentlyContinue }}
            New-Item -Path $stageDir -ItemType Directory -Force | Out-Null
            $proc = Start-Process -FilePath $installerPath -ArgumentList "/S /D=$stageDir" -PassThru
            $deadline = (Get-Date).AddSeconds(45)
            while ((Get-Date) -lt $deadline) {{
                $selector = Get-Process | Where-Object {{ $_.ProcessName -match '^(Configurator|DeviceSelector)$' }}
                if ((Test-Path (Join-Path $stageDir 'EqualizerAPO.dll')) -and ($proc.HasExited -or $selector)) {{
                    Start-Sleep -Milliseconds 600
                    break
                }}
                if ($proc.HasExited -and -not (Test-Path (Join-Path $stageDir 'EqualizerAPO.dll'))) {{
                    Start-Sleep -Milliseconds 400
                    break
                }}
                Start-Sleep -Milliseconds 250
            }}
            Get-Process | Where-Object {{ $_.ProcessName -match '^(Configurator|DeviceSelector)$' }} | Stop-Process -Force -ErrorAction SilentlyContinue
            if (-not $proc.HasExited) {{
                if (-not $proc.WaitForExit(5000)) {{
                    Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
                }}
            }}
            foreach ($dll in $coreDlls) {{
                $src = Join-Path $stageDir $dll
                if (Test-Path $src) {{ Copy-Item -Path $src -Destination (Join-Path $engineDir $dll) -Force }}
            }}
            $stageUninst = Join-Path $stageDir 'Uninstall.exe'
            if (Test-Path $stageUninst) {{
                $up = Start-Process -FilePath $stageUninst -ArgumentList '/S' -PassThru -WindowStyle Hidden
                if (-not $up.WaitForExit(15000)) {{ Stop-Process -Id $up.Id -Force -ErrorAction SilentlyContinue }}
            }}
            Remove-Item -Path $stageDir -Recurse -Force -ErrorAction SilentlyContinue
        }} else {{
            Write-ErrAndExit 'RobX Audio Engine DLL installer was not found.' 2
        }}
    }}

    if (-not (Test-Path $engineDll)) {{
        Write-ErrAndExit 'Could not deploy EqualizerAPO.dll into C:\Program Files\FirmX\engine.' 3
    }}

    # Remove any legacy standalone Equalizer APO GUI install cleanly so only the DLL engine remains
    if (Test-Path (Join-Path $legacyDir 'Uninstall.exe')) {{
        Stop-Service -Name audiosrv -Force -ErrorAction SilentlyContinue
        $lu = Start-Process -FilePath (Join-Path $legacyDir 'Uninstall.exe') -ArgumentList '/S' -PassThru -WindowStyle Hidden
        if (-not $lu.WaitForExit(15000)) {{ Stop-Process -Id $lu.Id -Force -ErrorAction SilentlyContinue }}
        # NSIS Uninstall.exe spawns an async child (Au_.exe / Un_.exe) before exiting; wait for it to finish
        # so it cannot overwrite or remove our new COM InprocServer32 keys afterward.
        $nsDeadline = (Get-Date).AddSeconds(12)
        while ((Get-Date) -lt $nsDeadline) {{
            $child = Get-Process | Where-Object {{ $_.ProcessName -match '^(Au_|Un_)' }}
            if (-not $child) {{ break }}
            Start-Sleep -Milliseconds 250
        }}
    }}
    if (Test-Path $legacyDir) {{
        Remove-Item -Path $legacyDir -Recurse -Force -ErrorAction SilentlyContinue
    }}

    $installDir = $engineDir
    $apoDll = $engineDll
    $apoKey = 'HKLM:\SOFTWARE\EqualizerAPO'
    if (-not (Test-Path $apoKey)) {{ New-Item -Path $apoKey -Force | Out-Null }}
    New-ItemProperty -Path $apoKey -Name 'InstallPath' -PropertyType String -Value $engineDir -Force | Out-Null
    New-ItemProperty -Path $apoKey -Name 'ConfigPath' -PropertyType String -Value $engineCfg -Force | Out-Null
    New-ItemProperty -Path $apoKey -Name 'EnableTrace' -PropertyType String -Value 'false' -Force | Out-Null
    Start-Process -FilePath 'regsvr32.exe' -ArgumentList @('/s', $apoDll) -Wait -WindowStyle Hidden
    # Explicitly point both COM InprocServer32 entries directly to C:\Program Files\FirmX\engine\EqualizerAPO.dll
    # (prevents stale registrations pointing to a deleted legacy C:\Program Files\EqualizerAPO path).
    foreach ($clsid in @($preMix, $postMix)) {{
        $inproc = "HKLM:\SOFTWARE\Classes\CLSID\$clsid\InprocServer32"
        if (-not (Test-Path $inproc)) {{ New-Item -Path $inproc -Force | Out-Null }}
        Set-ItemProperty -Path $inproc -Name '(default)' -Value $apoDll -Force
        Set-ItemProperty -Path $inproc -Name 'ThreadingModel' -Value 'Both' -Force
        $actual = (Get-ItemProperty -Path $inproc -ErrorAction SilentlyContinue).'(default)'
        if (-not $actual -or ($actual -ine $apoDll)) {{
            Write-ErrAndExit "Failed to register COM InprocServer32 for $clsid -> $apoDll" 7
        }}
    }}

    # 2. Ensure Windows allows user-mode APO processing (DisableProtectedAudioDG = 1)
    $audioKey = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Audio'
    if (-not (Test-Path $audioKey)) {{ New-Item -Path $audioKey -Force | Out-Null }}
    New-ItemProperty -Path $audioKey -Name 'DisableProtectedAudioDG' -PropertyType DWord -Value 1 -Force | Out-Null

    # 3. Keep engine DLLs read-execute for audiodg.exe / AppContainer, and grant Authenticated
    #    Users (*S-1-5-11) Modify access ONLY on config\firmx and config.txt (zero future UAC prompts).
    $cfgDir = $engineCfg
    $firmxDir = Join-Path $cfgDir 'firmx'
    $mainCfg = Join-Path $cfgDir 'config.txt'
    if (-not (Test-Path $firmxDir)) {{ New-Item -Path $firmxDir -ItemType Directory -Force | Out-Null }}
    if (-not (Test-Path $mainCfg)) {{ Set-Content -Path $mainCfg -Value '' -Encoding ASCII -NoNewline }}
    & icacls $engineDir /grant '*S-1-5-19:(OI)(CI)RX' /grant '*S-1-1-0:(OI)(CI)RX' /grant '*S-1-15-2-1:(OI)(CI)RX' /C /Q | Out-Null
    & icacls $firmxDir /grant '*S-1-5-11:(OI)(CI)M' /T /C /Q | Out-Null
    & icacls $mainCfg /grant '*S-1-5-11:M' /C /Q | Out-Null
    $pdDir = Join-Path $env:ProgramData 'FirmX'
    if (-not (Test-Path $pdDir)) {{ New-Item -Path $pdDir -ItemType Directory -Force | Out-Null }}
    & icacls $pdDir /grant '*S-1-5-11:(OI)(CI)M' /grant '*S-1-5-19:(OI)(CI)R' /grant '*S-1-1-0:(OI)(CI)R' /grant '*S-1-15-2-1:(OI)(CI)R' /C /Q | Out-Null

    # 4. Attach Equalizer APO to ALL active, paired Bluetooth, and previously-connected
    #    Render and Capture endpoints on this PC (so switching USB-C / 2.4GHz / Bluetooth /
    #    Realtek / HDMI works seamlessly with zero extra prompts!)
    $allRenderGuids = Collect-AllAudioEndpointGuids 'Render' $renderGuids
    $allCaptureGuids = Collect-AllAudioEndpointGuids 'Capture' $captureGuids
    $renderAttached = 0
    foreach ($g in $allRenderGuids) {{
        if ($g -and (Attach-EqApoEndpoint 'Render' $g)) {{ $renderAttached++ }}
    }}
    foreach ($g in $allCaptureGuids) {{
        if ($g) {{ [void](Attach-EqApoEndpoint 'Capture' $g) }}
    }}
    if ($allRenderGuids.Count -gt 0 -and $renderAttached -eq 0) {{
        Write-ErrAndExit 'Could not attach Equalizer APO to any playback device.' 5
    }}

    # 4b. Silence & disable Equalizer APO's broken UpdateChecker logon task (SourceForge returns
    # HTTP 204 No Content for v1.4.2, causing Qt QJsonParseError "illegal value" on startup).
    try {{
        $ucKey = 'HKCU:\Software\EqualizerAPO\Update Checker'
        if (-not (Test-Path $ucKey)) {{ New-Item -Path $ucKey -Force | Out-Null }}
        New-ItemProperty -Path $ucKey -Name 'hideFailureMessage' -PropertyType String -Value 'true' -Force | Out-Null
    }} catch {{}}
    try {{
        Disable-ScheduledTask -TaskName 'EqualizerAPOUpdateChecker' -ErrorAction SilentlyContinue | Out-Null
    }} catch {{}}
    try {{
        & schtasks /Change /TN 'EqualizerAPOUpdateChecker' /DISABLE 2>$null | Out-Null
    }} catch {{}}
    # Remove redundant Equalizer APO Start Menu shortcuts so it stops cluttering Windows Search
    # while leaving the audio engine DLL, config, and uninstaller fully intact & transparent.
    foreach ($smRoot in @(
        (Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs'),
        (Join-Path $env:ProgramData 'Microsoft\Windows\Start Menu\Programs')
    )) {{
        if ($smRoot -and (Test-Path $smRoot)) {{
            Get-ChildItem -Path $smRoot -Directory -Filter 'Equalizer APO*' -ErrorAction SilentlyContinue |
                Remove-Item -Recurse -Force -ErrorAction SilentlyContinue
        }}
    }}

    # 5. Restart Windows Audio service so the new APO hooks load immediately
    Restart-Service -Name audiosrv -Force
    $svc = Get-Service -Name audiosrv
    $svc.WaitForStatus('Running', [TimeSpan]::FromSeconds(15))
    exit 0
}} catch {{
    Write-ErrAndExit ($_.Exception.Message) 6
}}
"#
    )
}

#[cfg(windows)]
pub fn install_and_attach_robx_engine(
    installer_needed: bool,
    render_ids: &[String],
    capture_ids: &[String],
    on_status: impl Fn(&str),
) -> Result<String, String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let tmp = std::env::temp_dir();
    let installer_path = tmp.join("EqualizerAPO-x64-1.4.2.exe");
    let script_path = tmp.join("firmx_install_robx_engine.ps1");
    let err_path = tmp.join("firmx_robx_engine_err.txt");
    let _ = std::fs::remove_file(&err_path);

    let mut unique_render: Vec<String> = Vec::new();
    for id in render_ids {
        let g = extract_endpoint_guid(id);
        if !g.is_empty() && !unique_render.iter().any(|x| x.eq_ignore_ascii_case(&g)) {
            unique_render.push(g);
        }
    }
    let mut unique_capture: Vec<String> = Vec::new();
    for id in capture_ids {
        let g = extract_endpoint_guid(id);
        if !g.is_empty() && !unique_capture.iter().any(|x| x.eq_ignore_ascii_case(&g)) {
            unique_capture.push(g);
        }
    }

    if installer_needed {
        on_status("Downloading RobX Audio Engine...");
        let _ = std::fs::remove_file(&installer_path);
        let dl = std::process::Command::new("curl.exe")
            .args([
                "-fsSL",
                "-L",
                "--retry",
                "2",
                "--max-time",
                "90",
                "-o",
                &installer_path.to_string_lossy(),
                EQ_APO_INSTALLER_URL,
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| format!("Couldn't start download: {e}"))?;
        if !dl.status.success() {
            let _ = std::fs::remove_file(&installer_path);
            return Err(
                "Couldn't download Equalizer APO installer. Check your internet connection and try again."
                    .to_string(),
            );
        }
        let bytes_len = std::fs::metadata(&installer_path)
            .map(|m| m.len())
            .unwrap_or(0);
        let mut magic = [0u8; 2];
        let valid_mz = std::fs::File::open(&installer_path)
            .and_then(|mut f| std::io::Read::read_exact(&mut f, &mut magic))
            .is_ok()
            && magic == *b"MZ";
        if bytes_len < 5_000_000 || !valid_mz {
            let _ = std::fs::remove_file(&installer_path);
            return Err("Downloaded audio engine installer was incomplete or invalid.".to_string());
        }
    }

    let script = build_robx_engine_install_script(
        installer_needed.then_some(installer_path.as_path()),
        &unique_render,
        &unique_capture,
        &err_path,
    );
    std::fs::write(&script_path, script)
        .map_err(|e| format!("Failed to prepare audio engine setup script: {e}"))?;

    on_status(if installer_needed {
        "Installing RobX Audio Engine (approve Administrator prompt)..."
    } else {
        "Attaching RobX Audio Engine to your device (approve Administrator prompt)..."
    });

    let escaped_script = ps_single_quote(&script_path.to_string_lossy());
    let launcher_cmd = format!(
        "try {{ $p = Start-Process powershell -ArgumentList @('-NoProfile','-ExecutionPolicy','Bypass','-WindowStyle','Hidden','-File','{escaped_script}') -Verb RunAs -Wait -PassThru -ErrorAction Stop; exit $p.ExitCode }} catch {{ exit 1223 }}"
    );
    let status = std::process::Command::new("powershell")
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &launcher_cmd])
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map_err(|e| format!("Couldn't launch setup helper: {e}"));

    let err_detail = std::fs::read_to_string(&err_path)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let _ = std::fs::remove_file(&err_path);
    let _ = std::fs::remove_file(&script_path);
    if installer_needed {
        let _ = std::fs::remove_file(&installer_path);
    }

    let status = status?;
    if !status.success() {
        return match status.code() {
            Some(1223) => Err(
                "Setup cancelled (Administrator permission required for RobX Audio Engine)."
                    .to_string(),
            ),
            _ => Err(err_detail.unwrap_or_else(|| {
                format!(
                    "RobX Audio Engine setup failed (exit code {:?}).",
                    status.code()
                )
            })),
        };
    }

    Ok(if installer_needed {
        "RobX Audio Engine installed and attached to all audio devices. Live DSP is now active.".to_string()
    } else {
        "RobX Audio Engine attached to all audio devices (including Bluetooth SFX/MFX). Live DSP is now active.".to_string()
    })
}

#[cfg(windows)]
pub fn launch_eq_apo_configurator(install_dir: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let exe = ["DeviceSelector.exe", "Configurator.exe"]
        .into_iter()
        .map(|name| install_dir.join(name))
        .find(|p| p.exists())
        .ok_or_else(|| "Could not find DeviceSelector.exe or Configurator.exe.".to_string())?;
    let escaped = exe.to_string_lossy().replace('\'', "''");
    let ps = format!("Start-Process -FilePath '{escaped}' -Verb RunAs");
    std::process::Command::new("powershell")
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Could not launch Equalizer APO selector: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_preamp_uses_boom3d_transparent_headroom_and_manual_trim() {
        let mut s = HeadsetSettings::default();
        assert!(!s.auto_preamp, "Auto Volume Protection must default OFF");
        assert_eq!(s.auto_protection_cut_db(), 0.0);
        assert_eq!(effective_preamp_db(&s), 0.0);

        s.auto_preamp = true;
        assert!((s.auto_protection_cut_db() - (-1.3)).abs() < 0.01);

        s.apply_preset(EqPreset::FpsFootsteps); // max +4.5 dB: no heavy static -5 dB slam
        assert_eq!(effective_preamp_db(&s), 0.0);

        s.manual_preamp_db = 2.0;
        assert!((effective_preamp_db(&s) - 2.0).abs() < 0.01);

        s.auto_preamp = false;
        assert_eq!(s.auto_protection_cut_db(), 0.0);
        assert!((effective_preamp_db(&s) - 2.0).abs() < 0.01);
    }

    #[test]
    fn hrtf_kernels_have_valid_wav_and_physical_itd() {
        let mut s = HeadsetSettings::default();
        s.surround_mode = SurroundMode::Tactical71;
        s.surround_width_pct = 75;
        s.surround_room_pct = 40;
        let k = synthesize_hrtf_kernels_48k(&s);
        assert_eq!(k.ll.len(), 1536);
        assert!(k.ll[0] > 0.2, "direct impulse must lead");
        // Crossfeed peak must arrive after direct sample 0 (ITD delay)
        let peak_lr = k
            .lr
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.abs().partial_cmp(&b.1.abs()).unwrap())
            .map(|(i, _)| i)
            .unwrap();
        assert!(peak_lr >= 10 && peak_lr <= 45, "unexpected ITD peak index: {peak_lr}");

        // Worst-case mono sum must stay under 1.0 (no clipping)
        let sum: f32 = k.ll.iter().map(|v| v.abs()).sum::<f32>() + k.rl.iter().map(|v| v.abs()).sum::<f32>();
        assert!(sum <= 0.99, "kernel energy sum too high: {sum}");

        let wav = encode_wav_f32_mono(&k.ll, 48_000);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(u16::from_le_bytes([wav[20], wav[21]]), 3); // IEEE float
        assert_eq!(u32::from_le_bytes([wav[24], wav[25], wav[26], wav[27]]), 48_000);

        let test_wav = build_surround_test_wav_stereo_48k();
        assert_eq!(&test_wav[0..4], b"RIFF");
        assert_eq!(u16::from_le_bytes([test_wav[22], test_wav[23]]), 2); // stereo
        assert!(test_wav.len() > 400_000);

        // Verify zero sharp cut at the end of the full 7.1 sweep and every individual cue
        let verify_smooth_tail = |wav: &[u8], tag: &str| {
            let pcm = &wav[44..];
            let frames = pcm.len() / 4;
            let sample_lr = |f: usize| -> (i16, i16) {
                let o = f * 4;
                (
                    i16::from_le_bytes([pcm[o], pcm[o + 1]]),
                    i16::from_le_bytes([pcm[o + 2], pcm[o + 3]]),
                )
            };
            // Trailing 100 ms must be exact zero silence so PlaySoundW never clicks on exit
            for f in (frames - 4800)..frames {
                let (l, r) = sample_lr(f);
                assert_eq!((l, r), (0, 0), "{tag}: non-zero trailing sample at frame {f}");
            }
            // No abrupt step anywhere in the final 220 ms release + silence tail
            let mut max_step = 0i32;
            for f in frames.saturating_sub(10_560)..(frames - 1) {
                let (l0, r0) = sample_lr(f);
                let (l1, r1) = sample_lr(f + 1);
                max_step = max_step.max((l1 as i32 - l0 as i32).abs()).max((r1 as i32 - r0 as i32).abs());
            }
            assert!(max_step < 40, "{tag}: sharp cut detected in tail (max_step={max_step})");
        };
        verify_smooth_tail(&test_wav, "full_sweep");
        for ch in 0..8 {
            let ch_wav = build_surround_channel_wav_stereo_48k(ch);
            verify_smooth_tail(&ch_wav, &format!("ch_{ch}"));
        }
    }

    #[test]
    fn volume_sfx_cues_are_smooth_zero_click_and_distinct() {
        let up = build_volume_sfx_wav_stereo_48k(VolumeSfxKind::StepUp);
        let dn = build_volume_sfx_wav_stereo_48k(VolumeSfxKind::StepDown);
        let fl = build_volume_sfx_wav_stereo_48k(VolumeSfxKind::FloorZero);
        let cl = build_volume_sfx_wav_stereo_48k(VolumeSfxKind::CeilingMax);

        let verify_sfx = |wav: &[u8], tag: &str| -> (f32, f32) {
            assert_eq!(&wav[0..4], b"RIFF", "{tag}");
            let pcm = &wav[44..];
            let frames = pcm.len() / 4;
            let sample = |f: usize| i16::from_le_bytes([pcm[f * 4], pcm[f * 4 + 1]]) as f32 / 32768.0;
            // Trailing 40 ms must be exact zero silence
            for f in (frames - 1920)..frames {
                assert_eq!(sample(f), 0.0, "{tag}: trailing non-zero sample at {f}");
            }
            // Measure RMS & zero-crossing rate (proxy for pitch brightness)
            let mut sum_sq = 0.0_f32;
            let mut zc = 0usize;
            for f in 1..frames {
                let s0 = sample(f - 1);
                let s1 = sample(f);
                sum_sq += s1 * s1;
                if (s0 <= 0.0 && s1 > 0.0) || (s0 >= 0.0 && s1 < 0.0) {
                    zc += 1;
                }
            }
            let rms = (sum_sq / frames as f32).sqrt();
            assert!(rms > 0.01 && rms < 0.5, "{tag}: unexpected rms={rms}");
            (rms, zc as f32 / (frames as f32 / 48_000.0))
        };

        let (_, zc_up) = verify_sfx(&up, "step_up");
        let (_, zc_dn) = verify_sfx(&dn, "step_down");
        let (_, zc_fl) = verify_sfx(&fl, "floor_zero");
        let (_, zc_cl) = verify_sfx(&cl, "ceiling_max");

        assert!(zc_up > zc_dn, "StepUp ({zc_up:.0}) should be brighter than StepDown ({zc_dn:.0})");
        assert!(
            zc_cl > zc_fl * 2.5,
            "CeilingMax ({zc_cl:.0}) must sound unmistakably higher than FloorZero ({zc_fl:.0})"
        );
        assert_ne!(fl, cl);
        assert_ne!(up, dn);
    }

    #[test]
    fn eq_apo_config_scopes_devices_and_resets_to_all() {
        let mut s = HeadsetSettings::default();
        s.apply_preset(EqPreset::WarmMusic);
        s.surround_mode = SurroundMode::Cinema71;
        s.mic_high_pass = true;
        s.mic_voice_clarity = true;

        let txt = generate_eq_apo_txt(
            &s,
            Some("{0.0.0.00000000}.{render-guid}"),
            Some("{0.0.1.00000000}.{capture-guid}"),
        );
        assert!(txt.contains("Device: {render-guid}"));
        assert!(!txt.contains("{0.0.0.00000000}."));
        assert!(txt.contains("Stage: post-mix"));
        assert!(txt.contains("Convolution: firmx\\firmx_ll.wav"));
        assert!(txt.contains("Filter 1: ON PK Fc 32 Hz Gain 3.5 dB"));
        assert!(txt.contains("Device: {capture-guid}"));
        assert!(txt.contains("Stage: capture"));
        assert!(txt.contains("Filter: ON HP Fc 110 Hz"));
        assert!(txt.contains("Filter: ON PK Fc 260 Hz Gain -3.8 dB"));
        assert!(txt.contains("Filter: ON PK Fc 3400 Hz Gain 4.5 dB"));
        assert!(txt.trim_end().ends_with("Device: all\nChannel: all"));
    }

    #[test]
    fn robx_vst_config_and_robroidx_preset_generate_cleanly() {
        let mut s = HeadsetSettings::default();
        s.apply_preset(EqPreset::RobRoidX);
        assert_eq!(
            s.eq_gains_db,
            [2.7, 3.6, 6.1, -2.7, 3.0, -2.3, -1.4, 1.2, 8.9, 9.6]
        );
        s.surround_mode = SurroundMode::Tactical71;
        s.ambience_enabled = true;
        s.pitch_enabled = true;
        s.pitch_semitones = -1.53;
        s.sanitize();
        assert!((s.pitch_semitones - (-1.53)).abs() < 1e-4);
        s.mic_enc_enabled = true;
        s.mic_effect = MicEffect::Announcer;

        let live = s.to_live_params(7);
        assert!(live.eq_enabled);
        assert_eq!(live.eq_gains_db, s.eq_gains_db);
        assert!((live.pitch_semitones - (-1.53)).abs() < 1e-4);
        assert!(!live.pitch_preserve_formants);

        // Legacy RobRoidX migrates cleanly into unified custom_profiles
        assert_eq!(s.eq_preset, EqPreset::Custom);
        assert_eq!(s.active_profile_name.as_deref(), Some("robroidx"));
        assert!(s.custom_profiles.len() >= 3);

        // Adding, modifying, selecting, and deleting custom EQ profiles
        s.eq_gains_db[0] = 6.5;
        assert!(s.active_custom_profile_modified());
        assert_eq!(s.save_custom_profile("My Bass"), Some("My Bass".to_string()));
        assert!(!s.active_custom_profile_modified());
        assert!(s.select_custom_profile("RobRoid"));
        assert_eq!(s.eq_gains_db[9], 12.0);
        assert!(s.delete_custom_profile("My Bass"));
        assert!(!s.custom_profiles.iter().any(|p| p.name == "My Bass"));
        assert_eq!(s.auto_protection_cut_db(), 0.0);
        s.auto_preamp = true;
        assert!((s.auto_protection_cut_db() - (-1.3)).abs() < 0.01);

        let txt = generate_eq_apo_txt_with_paths(
            &s,
            Some("{0.0.0.00000000}.{6f03b398-04a1-41db-b07f-4696aa80d009}"),
            Some("{0.0.1.00000000}.{8d9a0a30-0100-4ef2-9906-e02050657a67}"),
            Some(Path::new(r"C:\Program Files\EqualizerAPO\config")),
            true,
        );
        assert!(txt.contains("Device: {6f03b398-04a1-41db-b07f-4696aa80d009}"));
        assert!(txt.contains("Device: {8d9a0a30-0100-4ef2-9906-e02050657a67}"));
        assert!(txt.contains(r#"VSTPlugin: Library "C:\Program Files\EqualizerAPO\config\firmx\RobX_DSP.dll" Mode 0"#));
        assert!(txt.contains(r#"VSTPlugin: Library "C:\Program Files\EqualizerAPO\config\firmx\RobX_DSP.dll" Mode 1"#));
        assert!(txt.trim_end().ends_with("Device: all\nChannel: all"));

        let (clean, changed) = sanitize_main_eq_apo_config(
            "Preamp: -6 dB\nInclude: example.txt\nGraphicEQ: 25 0; 40 0; 63 0; 100 0; 160 0; 250 0; 400 0; 630 0; 1000 0; 1600 0; 2500 0; 4000 0; 6300 0; 10000 0; 16000 0\nInclude: custom.txt\n",
        );
        assert!(changed);
        assert!(clean.contains("# [Disabled by FirmX] Preamp: -6 dB"));
        assert!(clean.contains("# [Disabled by FirmX] Include: example.txt"));
        assert!(clean.contains("\nInclude: custom.txt\n"));
        assert!(clean.contains("Include: firmx\\firmx_whg03p.txt"));
    }

    #[test]
    fn robx_engine_install_script_and_reg_decoders_are_valid() {
        assert_eq!(
            extract_endpoint_guid("{0.0.0.00000000}.{6f03b398-04a1-41db-b07f-4696aa80d009}"),
            "{6f03b398-04a1-41db-b07f-4696aa80d009}"
        );
        assert_eq!(
            extract_endpoint_guid("6f03b398-04a1-41db-b07f-4696aa80d009"),
            "{6f03b398-04a1-41db-b07f-4696aa80d009}"
        );

        let multi_u16: Vec<u16> = "{EACD2258-FCAC-4FF4-B36D-419E924A6D79}\0{EC1CC9CE-FAED-4822-828A-82A81A6F018F}\0\0"
            .encode_utf16()
            .collect();
        let multi_bytes: Vec<u8> = multi_u16.iter().flat_map(|c| c.to_le_bytes()).collect();
        let decoded = decode_reg_strings(&multi_bytes, true);
        assert_eq!(
            decoded,
            vec![
                "{EACD2258-FCAC-4FF4-B36D-419E924A6D79}".to_string(),
                "{EC1CC9CE-FAED-4822-828A-82A81A6F018F}".to_string(),
            ]
        );

        let script = build_robx_engine_install_script(
            Some(Path::new(r"C:\Temp\EqualizerAPO-x64-1.4.2.exe")),
            &["{d1d863da-62ab-402e-8d35-72b9006c8f96}".to_string()],
            &["{6f03b398-04a1-41db-b07f-4696aa80d009}".to_string()],
            Path::new(r"C:\Temp\err.txt"),
        );
        assert!(script.contains(EQ_APO_PRE_MIX_CLSID));
        assert!(script.contains(EQ_APO_POST_MIX_CLSID));
        assert!(script.contains(EQ_APO_DEFAULT_MODE_CLSID));
        assert!(script.contains("DisableProtectedAudioDG"));
        assert!(script.contains("Child APOs"));
        assert!(script.contains("Stop-Process"));
        assert!(script.contains("Configurator|DeviceSelector"));
        assert!(script.contains("icacls"));
        assert!(script.contains("*S-1-5-11"));
        assert!(script.contains("Restart-Service -Name audiosrv -Force"));
        assert!(script.contains(",13"));
        assert!(script.contains(",15"));
        assert!(script.contains("Collect-AllAudioEndpointGuids"));
        assert!(script.contains("BTHENUM"));
        assert!(script.contains("$mfxKey"));
        assert!(script.contains("EqualizerAPOUpdateChecker"));
        assert!(script.contains("hideFailureMessage"));
        assert!(script.contains("Equalizer APO*"));
        assert!(script.contains(r"C:\Program Files\FirmX\engine"));
        assert!(script.contains("fftw3f.dll"));
        assert!(script.contains("sndfile.dll"));
        assert!(script.contains("regsvr32.exe"));
        assert!(script.contains("InprocServer32"));

        // Verify Bluetooth SFX/EFX fallback emits Stage: pre-mix cleanly
        let bt_txt = generate_eq_apo_txt_with_stage(
            &HeadsetSettings::default(),
            Some("{0.0.0.00000000}.{eab8b8b1-cc77-4021-8617-698ec98fc765}"),
            None,
            Some(Path::new(r"C:\Program Files\EqualizerAPO\config")),
            Some(Path::new(r"C:\Program Files\EqualizerAPO\config\firmx\RobX_DSP.dll")),
            true,
        );
        assert!(bt_txt.contains("Device: {eab8b8b1-cc77-4021-8617-698ec98fc765}"));
        assert!(bt_txt.contains("Stage: pre-mix"));
    }

    #[test]
    fn device_audio_profile_roundtrips_all_rob3d_fields() {
        let mut src = HeadsetSettings::default();
        src.surround_mode = SurroundMode::Cinema71;
        src.surround_intensity_pct = 84;
        src.surround_width_pct = 92;
        src.surround_room_pct = 67;
        src.surround_clarity_db = 2.5;
        src.speaker_mask = 0b0101_1011;
        src.bass_boost_pct = 45;
        src.balance_pct = -12;
        src.ambience_enabled = true;
        src.ambience_pct = 55;
        src.fidelity_enabled = true;
        src.fidelity_pct = 62;
        src.night_mode_enabled = true;
        src.night_mode_pct = 73;
        src.spatial_enabled = true;
        src.spatial_pct = 48;
        src.pitch_enabled = true;
        src.pitch_semitones = -1.53;
        src.pitch_preserve_formants = true;

        let prof = DeviceAudioProfile::from_settings(&src);
        let mut dst = HeadsetSettings::default();
        prof.apply_to(&mut dst);

        assert_eq!(dst.surround_mode, SurroundMode::Cinema71);
        assert_eq!(dst.surround_intensity_pct, 84);
        assert_eq!(dst.surround_width_pct, 92);
        assert_eq!(dst.surround_room_pct, 67);
        assert!((dst.surround_clarity_db - 2.5).abs() < 0.01);
        assert_eq!(dst.speaker_mask, 0b0101_1011);
        assert_eq!(dst.bass_boost_pct, 45);
        assert_eq!(dst.balance_pct, -12);
        assert!(dst.ambience_enabled);
        assert_eq!(dst.ambience_pct, 55);
        assert!(dst.fidelity_enabled);
        assert_eq!(dst.fidelity_pct, 62);
        assert!(dst.night_mode_enabled);
        assert_eq!(dst.night_mode_pct, 73);
        assert!(dst.spatial_enabled);
        assert_eq!(dst.spatial_pct, 48);
        assert!(dst.pitch_enabled);
        assert!((dst.pitch_semitones - (-1.53)).abs() < 0.001);
        assert!(dst.pitch_preserve_formants);
    }

    #[test]
    fn live_seq_and_default_live_params_are_safe() {
        let a = next_live_seq();
        let b = next_live_seq();
        assert_ne!(a, 0);
        assert_ne!(a, u32::MAX);
        assert_ne!(b, 0);
        assert_ne!(b, u32::MAX);
        assert_ne!(a, b);

        let d = RobXLiveParams::default();
        assert_eq!(d.surround_mode, 0);
        assert!(!d.ambience_on);
        assert!(!d.fidelity_on);
        assert!(!d.night_mode_on);
        assert!(!d.spatial_on);
        assert!(!d.pitch_on);
    }

    #[test]
    fn stale_spectrum_packet_is_ignored() {
        let dir = std::env::temp_dir().join(format!("firmx_spec_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("robx_spectrum.bin");
        let pkt = robx_dsp::encode_spectrum_packet(7, &[0.8; 10]);
        std::fs::write(&path, pkt).unwrap();
        assert!(decode_fresh_spectrum_file(&path, std::time::Duration::from_secs(5)).is_some());
        std::thread::sleep(std::time::Duration::from_millis(25));
        assert!(decode_fresh_spectrum_file(&path, std::time::Duration::from_millis(5)).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
