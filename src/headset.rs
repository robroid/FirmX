//! Background worker for the Fantech Studio Pro WHG03P (`VID_292B&PID_F112`).
//! Uses pure `windows-sys` Core Audio COM (zero extra crates) for hardware volume/mute,
//! live output/mic peak meters, default endpoint switching, native low-latency WASAPI
//! sidetone monitoring, and Equalizer APO deployment.

use crate::audio_dsp::{
    apply_eq_apo_config, build_surround_channel_wav_stereo_48k, build_surround_test_wav_stereo_48k,
    build_volume_sfx_wav_stereo_48k, detect_eq_apo, extract_endpoint_guid, VolumeSfxKind,
    SURROUND_TEST_CHANNELS,
    install_and_attach_robx_engine, launch_eq_apo_configurator, write_robx_live_params,
    DspEngineMode, EqApoStatus, EqPreset, HeadsetSettings,
};
use crate::tray::{is_own_window_visible, RobxTrayView, TrayHandle};
use crate::worker::{load_headset_settings, save_headset_settings};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

pub const VID_WHG03P: u16 = 0x292B;
pub const PID_WHG03P: u16 = 0xF112;
pub const VER_WHG03P_WIRED: u16 = 0x04E5;
pub const VER_WHG03P_DONGLE: u16 = 0x40D3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HeadsetLinkMode {
    #[default]
    Disconnected,
    WiredUsb,
    Wireless24G,
    Bluetooth,
}

impl HeadsetLinkMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Disconnected => "Disconnected",
            Self::WiredUsb => "Wired USB-C · Charging",
            Self::Wireless24G => "2.4GHz Wireless",
            Self::Bluetooth => "Bluetooth",
        }
    }

    pub fn short_tag(self) -> &'static str {
        match self {
            Self::Disconnected => "Off",
            Self::WiredUsb => "USB",
            Self::Wireless24G => "2.4G",
            Self::Bluetooth => "BT",
        }
    }
}

static HEADSET_METERS_ACTIVE: AtomicBool = AtomicBool::new(false);
static APP_MIXER_ACTIVE: AtomicBool = AtomicBool::new(false);
static ROBX_ENGINE_INSTALLING: AtomicBool = AtomicBool::new(false);
static MIC_FIX_RUNNING: AtomicBool = AtomicBool::new(false);

pub fn set_headset_meters_active(active: bool) {
    HEADSET_METERS_ACTIVE.store(active, Ordering::Relaxed);
}

pub fn set_app_mixer_active(active: bool) {
    APP_MIXER_ACTIVE.store(active, Ordering::Relaxed);
}

pub fn is_robx_engine_installing() -> bool {
    ROBX_ENGINE_INSTALLING.load(Ordering::Acquire)
}

pub fn is_mic_fix_running() -> bool {
    MIC_FIX_RUNNING.load(Ordering::Acquire)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioDeviceOption {
    pub id: String,
    pub name: String,
    pub is_default: bool,
    pub is_whg03p: bool,
    pub mode: HeadsetLinkMode,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AppAudioSession {
    pub pid: u32,
    pub is_system: bool,
    pub name: String,
    pub exe_path: Option<String>,
    pub vol_pct: u8,
    pub muted: bool,
    pub active: bool,
    pub peak: f32,
}

#[derive(Debug, Clone)]
pub struct HeadsetSnapshot {
    /// True when the Fantech Studio Pro WHG03P hardware itself is connected.
    pub connected: bool,
    /// True when RobX has ANY active Windows output device (WHG03P or any other headphones/speakers).
    pub robx_has_output: bool,
    pub link_mode: HeadsetLinkMode,
    pub wired_usb_present: bool,
    pub dongle_24g_present: bool,
    pub bluetooth_present: bool,
    pub product_name: String,
    pub fw_version: Option<String>,
    pub headset_fw: Option<String>,
    pub dongle_fw: Option<String>,
    pub connection_label: String,
    pub render_name: String,
    pub capture_name: String,
    pub battery_pct: Option<u8>,
    pub charging: bool,
    pub render_guid: Option<String>,
    pub capture_guid: Option<String>,
    pub whg03p_render_guid: Option<String>,
    pub whg03p_capture_guid: Option<String>,
    pub render_devices: Vec<AudioDeviceOption>,
    pub capture_devices: Vec<AudioDeviceOption>,
    pub app_sessions: Vec<AppAudioSession>,
    pub render_vol_pct: u8,
    pub render_vol_db: f32,
    pub render_muted: bool,
    pub render_is_default: bool,
    pub capture_vol_pct: u8,
    pub capture_vol_db: f32,
    pub capture_muted: bool,
    pub capture_is_default: bool,
    pub sample_rate_hz: u32,
    pub channels: u16,
    pub bits_per_sample: u16,
    pub output_peak: f32,
    pub mic_peak: f32,
    pub spectrum_bins: [f32; 10],
    pub eq_apo: EqApoStatus,
    pub has_ms_home_theater_apo: bool,
    pub mic_voice_clarity_conflict: bool,
    pub mic_usb_suspend_risk: bool,
    pub boom_audio_present: bool,
    pub sidetone_active: bool,
    pub settings: HeadsetSettings,
}

impl Default for HeadsetSnapshot {
    fn default() -> Self {
        Self {
            connected: false,
            robx_has_output: false,
            link_mode: HeadsetLinkMode::Disconnected,
            wired_usb_present: false,
            dongle_24g_present: false,
            bluetooth_present: false,
            product_name: "Studio Pro WHG03P".to_string(),
            fw_version: None,
            headset_fw: None,
            dongle_fw: None,
            connection_label: "Disconnected".to_string(),
            render_name: String::new(),
            capture_name: String::new(),
            battery_pct: None,
            charging: false,
            render_guid: None,
            capture_guid: None,
            whg03p_render_guid: None,
            whg03p_capture_guid: None,
            render_devices: Vec::new(),
            capture_devices: Vec::new(),
            app_sessions: Vec::new(),
            render_vol_pct: 50,
            render_vol_db: -9.8,
            render_muted: false,
            render_is_default: false,
            capture_vol_pct: 70,
            capture_vol_db: -5.0,
            capture_muted: false,
            capture_is_default: false,
            sample_rate_hz: 48_000,
            channels: 2,
            bits_per_sample: 16,
            output_peak: 0.0,
            mic_peak: 0.0,
            spectrum_bins: [0.0; 10],
            eq_apo: EqApoStatus::default(),
            has_ms_home_theater_apo: false,
            mic_voice_clarity_conflict: false,
            mic_usb_suspend_risk: false,
            boom_audio_present: false,
            sidetone_active: false,
            settings: HeadsetSettings::default(),
        }
    }
}

pub enum HeadsetCommand {
    Refresh,
    WakeRefresh,
    SetRenderVolume(f32),
    AdjustRenderVolume(i8),
    SetRenderMute(bool),
    ToggleRenderMute,
    ToggleMasterEnabled,
    ToggleEqEnabled,
    SetSurroundMode(crate::audio_dsp::SurroundMode),
    CycleSurroundMode,
    ToggleCaptureMute,
    HotkeyPressed {
        key: &'static str,
        notify: bool,
    },
    ResetAllAppVolumes,
    SetPerDeviceProfilesEnabled(bool),
    SetAutoSwitchNewOutput(bool),
    SetGlobalHotkeysEnabled(bool),
    SetHotkeyBinding {
        key: String,
        binding: crate::audio_dsp::HotkeyBinding,
    },
    ResetHotkeyBindings,
    SetOverlaySettings(crate::audio_dsp::OverlaySettings),
    ExportProfilesJson,
    ImportProfilesJson,
    SetDspEngine(DspEngineMode),
    SelectRenderDevice(Option<String>),
    SelectCaptureDevice(Option<String>),
    SelectEqProfileByName(String),
    SetCaptureVolume(f32),
    SetCaptureMute(bool),
    SetDefaultRender,
    SetDefaultCapture,
    SetDefaultWhg03pRender,
    SetDefaultWhg03pCapture,
    SetAppVolume {
        pid: u32,
        is_system: bool,
        vol: f32,
    },
    SetAppMute {
        pid: u32,
        is_system: bool,
        muted: bool,
    },
    UpdateLiveDsp(HeadsetSettings),
    ApplyDspSettings {
        settings: HeadsetSettings,
        quiet: bool,
    },
    SetSidetone {
        enabled: bool,
        gain_pct: u8,
    },
    PlaySurroundTest,
    PlaySurroundChannel(u8),
    PlayVolumeSfx(VolumeSfxKind),
    InstallRobXEngine,
    ResetCaptureStream,
    FixWhg03pMicDropouts,
    LaunchEqApoConfigurator,
    OpenSoundControlPanel,
    OpenWindowsSoundSettings,
    UninstallBoom3D,
    Shutdown,
}

pub enum HeadsetEvent {
    Snapshot(Box<HeadsetSnapshot>),
    Toast { text: String, is_error: bool },
}

pub fn spawn_headset_worker(
    ctx: eframe::egui::Context,
    tray: TrayHandle,
) -> (Sender<HeadsetCommand>, Receiver<HeadsetEvent>) {
    let (cmd_tx, cmd_rx) = mpsc::channel::<HeadsetCommand>();
    let (evt_tx, evt_rx) = mpsc::channel::<HeadsetEvent>();
    let wake_tx = cmd_tx.clone();

    let _ = std::thread::Builder::new()
        .name("firmx-headset-worker".to_string())
        .spawn(move || {
            let mut worker = HeadsetWorker::new(ctx, evt_tx, tray);
            worker.run(cmd_rx, wake_tx);
        });

    (cmd_tx, evt_rx)
}

#[link(name = "winmm")]
extern "system" {
    fn PlaySoundW(psz_sound: *const u16, hmod: isize, fdw_sound: u32) -> i32;
}

const SND_ASYNC: u32 = 0x0001;
const SND_NODEFAULT: u32 = 0x0002;
const SND_MEMORY: u32 = 0x0004;

static SURROUND_TEST_WAV: OnceLock<Vec<u8>> = OnceLock::new();
static SURROUND_CH_WAVS: OnceLock<[Vec<u8>; 8]> = OnceLock::new();
static VOLUME_SFX_WAVS: OnceLock<[Vec<u8>; 4]> = OnceLock::new();

fn volume_sfx_wav(kind: VolumeSfxKind) -> &'static [u8] {
    let wavs = VOLUME_SFX_WAVS.get_or_init(|| {
        [
            build_volume_sfx_wav_stereo_48k(VolumeSfxKind::StepUp),
            build_volume_sfx_wav_stereo_48k(VolumeSfxKind::StepDown),
            build_volume_sfx_wav_stereo_48k(VolumeSfxKind::FloorZero),
            build_volume_sfx_wav_stereo_48k(VolumeSfxKind::CeilingMax),
        ]
    });
    wavs[(kind as usize).min(3)].as_slice()
}

fn surround_test_wav() -> &'static [u8] {
    SURROUND_TEST_WAV
        .get_or_init(build_surround_test_wav_stereo_48k)
        .as_slice()
}

fn surround_channel_wav(bit: u8) -> Option<&'static [u8]> {
    let idx = SURROUND_TEST_CHANNELS.iter().position(|c| c.6 == bit)?;
    let wavs = SURROUND_CH_WAVS
        .get_or_init(|| std::array::from_fn(build_surround_channel_wav_stereo_48k));
    Some(wavs[idx].as_slice())
}

fn play_wav_fallback(wav: &'static [u8]) {
    unsafe {
        PlaySoundW(std::ptr::null(), 0, 0);
        PlaySoundW(
            wav.as_ptr() as *const u16,
            0,
            SND_ASYNC | SND_NODEFAULT | SND_MEMORY,
        );
    }
}

enum CueBytes {
    Static(&'static [u8]),
    #[cfg(test)]
    Owned(Vec<u8>),
}

impl CueBytes {
    fn as_slice(&self) -> &[u8] {
        match self {
            CueBytes::Static(s) => s,
            #[cfg(test)]
            CueBytes::Owned(v) => v.as_slice(),
        }
    }
}

struct CueVoice {
    src_sr: u32,
    src_ch: usize,
    frame_bytes: usize,
    total_src_frames: usize,
    pcm: CueBytes,
    lead_frames: usize,
    src_pos: f64,
    fade_in_pos: usize,
    fade_in_len: usize,
    fade_out_pos: Option<usize>,
    fade_out_len: usize,
}

impl CueVoice {
    fn rd_lr(&self, idx: usize) -> (f32, f32) {
        let bytes = self.pcm.as_slice();
        let fi = idx.min(self.total_src_frames.saturating_sub(1));
        let off = fi * self.frame_bytes;
        let l = i16::from_le_bytes([bytes[off], bytes[off + 1]]) as f32 / 32768.0;
        let r = if self.src_ch >= 2 {
            i16::from_le_bytes([bytes[off + 2], bytes[off + 3]]) as f32 / 32768.0
        } else {
            l
        };
        (l, r)
    }

    fn trigger_fade_out(&mut self, fade_frames: usize) {
        if self.fade_out_pos.is_none() {
            self.fade_out_pos = Some(0);
            self.fade_out_len = fade_frames.max(16);
        }
    }

    fn next_frame(&mut self, dst_sr: u32) -> Option<(f32, f32)> {
        if self.lead_frames > 0 {
            self.lead_frames -= 1;
            if let Some(ref mut fp) = self.fade_out_pos {
                *fp += 1;
                if *fp >= self.fade_out_len {
                    return None;
                }
            }
            return Some((0.0, 0.0));
        }

        let idx0 = self.src_pos.floor() as usize;
        if idx0 >= self.total_src_frames {
            return None;
        }
        let frac = (self.src_pos - idx0 as f64) as f32;
        let (l0, r0) = self.rd_lr(idx0);
        let (l1, r1) = self.rd_lr(idx0 + 1);
        let mut l = l0 + (l1 - l0) * frac;
        let mut r = r0 + (r1 - r0) * frac;
        self.src_pos += self.src_sr as f64 / dst_sr.max(8_000) as f64;

        let mut gain = 1.0_f32;
        if self.fade_in_pos < self.fade_in_len {
            let u = self.fade_in_pos as f32 / self.fade_in_len as f32;
            gain *= 0.5 - 0.5 * (std::f32::consts::PI * u).cos();
            self.fade_in_pos += 1;
        }
        if let Some(ref mut fp) = self.fade_out_pos {
            let u = (*fp as f32 / self.fade_out_len as f32).clamp(0.0, 1.0);
            gain *= 0.5 + 0.5 * (std::f32::consts::PI * u).cos();
            *fp += 1;
            l *= gain;
            r *= gain;
            if *fp >= self.fade_out_len {
                return None;
            }
            return Some((l, r));
        }
        Some((l * gain, r * gain))
    }
}

/// Smooth soft-knee ceiling preventing digital clipping when rapid cues crossfade.
#[inline]
fn soft_limit_cue(x: f32) -> f32 {
    const KNEE: f32 = 0.85;
    let ax = x.abs();
    if ax <= KNEE {
        x
    } else {
        let excess = ax - KNEE;
        let limited = KNEE + 0.13 * (1.0 - (-excess / 0.13).exp());
        limited.copysign(x).clamp(-0.98, 0.98)
    }
}

struct CueMixer {
    voices: Vec<CueVoice>,
}

impl CueMixer {
    fn new() -> Self {
        Self {
            voices: Vec::with_capacity(4),
        }
    }

    fn has_active(&self) -> bool {
        !self.voices.is_empty()
    }

    fn fade_out_all(&mut self, dst_sr: u32, fade_ms: u32) {
        let ff = (dst_sr as usize * fade_ms as usize) / 1000;
        for v in &mut self.voices {
            v.trigger_fade_out(ff);
        }
    }

    fn enqueue(&mut self, wav: CueBytes, dst_sr: u32, lead_ms: u32, is_crossfade: bool) -> bool {
        let Some((src_sr, src_ch, pcm_slice)) = core_audio::parse_pcm16_wav(wav.as_slice()) else {
            return false;
        };
        let src_ch = src_ch as usize;
        let frame_bytes = src_ch * 2;
        let total_src_frames = pcm_slice.len() / frame_bytes;
        if total_src_frames == 0 {
            return false;
        }
        // Locate PCM data offset once so `CueVoice` stays completely lifetime-free and zero-copy.
        let base_ptr = wav.as_slice().as_ptr() as usize;
        let pcm_off = pcm_slice.as_ptr() as usize - base_ptr;
        let pcm_len = pcm_slice.len();
        let data_bytes = match wav {
            CueBytes::Static(s) => CueBytes::Static(&s[pcm_off..pcm_off + pcm_len]),
            #[cfg(test)]
            CueBytes::Owned(v) => CueBytes::Owned(v[pcm_off..pcm_off + pcm_len].to_vec()),
        };

        // Smoothly crossfade out any currently playing voice (18 ms raised-cosine -> zero pop/buzz)
        let fade_out_frames = (dst_sr as usize * 18) / 1000;
        for v in &mut self.voices {
            v.trigger_fade_out(fade_out_frames);
        }
        // Bound max simultaneous fading voices during extreme rapid scrolling
        while self.voices.len() >= 4 {
            self.voices.remove(0);
        }
        let fade_in_frames = if is_crossfade {
            (dst_sr as usize * 4) / 1000
        } else {
            (dst_sr as usize * 2) / 1000
        };
        let lead_frames = if is_crossfade {
            0
        } else {
            (dst_sr as usize * lead_ms as usize) / 1000
        };
        self.voices.push(CueVoice {
            src_sr,
            src_ch,
            frame_bytes,
            total_src_frames,
            pcm: data_bytes,
            lead_frames,
            src_pos: 0.0,
            fade_in_pos: 0,
            fade_in_len: fade_in_frames.max(16),
            fade_out_pos: None,
            fade_out_len: fade_out_frames.max(16),
        });
        true
    }

    fn next_frame(&mut self, dst_sr: u32) -> (f32, f32) {
        let mut l = 0.0_f32;
        let mut r = 0.0_f32;
        let mut i = 0;
        while i < self.voices.len() {
            if let Some((vl, vr)) = self.voices[i].next_frame(dst_sr) {
                l += vl;
                r += vr;
                i += 1;
            } else {
                self.voices.remove(i);
            }
        }
        (soft_limit_cue(l), soft_limit_cue(r))
    }
}

struct SfxPlayJob {
    render_id: Option<String>,
    wav: &'static [u8],
    is_long_cue: bool,
}

/// Persistent shared-mode WASAPI SFX & 7.1 cue mixer targeting the exact active `render_guid`.
/// Eliminates crackling/buzzing on rapid volume ticks or rapid L/R speaker switching by keeping
/// a single stream warm (auto-closing after 2 s of silence) and raised-cosine crossfading voices
/// over 18 ms instead of tearing down `IAudioClient` mid-waveform.
struct SfxPlayer {
    state: Arc<(Mutex<VecDeque<SfxPlayJob>>, Condvar)>,
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl SfxPlayer {
    fn new() -> Self {
        let state = Arc::new((Mutex::new(VecDeque::<SfxPlayJob>::new()), Condvar::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let st_bg = Arc::clone(&state);
        let stop_bg = Arc::clone(&stop);

        let handle = std::thread::Builder::new()
            .name("firmx-sfx".to_string())
            .spawn(move || {
                let _com = core_audio::ComGuard::init();
                let (lock, cv) = &*st_bg;
                let mut stream: Option<(Option<String>, core_audio::PersistentSfxStream)> = None;
                let mut mixer = CueMixer::new();
                let mut silent_since: Option<Instant> = None;

                let drain_jobs = |lock: &Mutex<VecDeque<SfxPlayJob>>| -> Vec<SfxPlayJob> {
                    let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
                    g.drain(..).collect()
                };

                while !stop_bg.load(Ordering::Acquire) {
                    let jobs = {
                        let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
                        if g.is_empty() && stream.is_none() && !stop_bg.load(Ordering::Acquire) {
                            g = cv.wait(g).unwrap_or_else(|e| e.into_inner());
                        } else if g.is_empty() && stream.is_some() && !stop_bg.load(Ordering::Acquire) {
                            let (g2, _) = cv
                                .wait_timeout(g, Duration::from_millis(4))
                                .unwrap_or_else(|e| e.into_inner());
                            g = g2;
                        }
                        g.drain(..).collect::<Vec<_>>()
                    };
                    if stop_bg.load(Ordering::Acquire) {
                        break;
                    }

                    // Coalesce burst arrivals down to the newest cue (except keep the last endpoint)
                    let pending = jobs.into_iter().last();
                    if let Some(job) = pending {
                        let need_reopen = match &stream {
                            Some((cur_id, _)) => cur_id.as_deref() != job.render_id.as_deref(),
                            None => true,
                        };
                        if need_reopen {
                            // Gracefully fade out & close the previous endpoint stream before switching
                            if let Some((_, mut old_s)) = stream.take() {
                                if mixer.has_active() {
                                    mixer.fade_out_all(old_s.dst_sr, 12);
                                    let _ = old_s.flush_frames(&mut mixer, 18);
                                }
                                old_s.stop();
                                mixer = CueMixer::new();
                            }
                            let mut opened = core_audio::PersistentSfxStream::open(job.render_id.as_deref());
                            if opened.is_none() && !stop_bg.load(Ordering::Acquire) {
                                std::thread::sleep(Duration::from_millis(80));
                                opened = core_audio::PersistentSfxStream::open(job.render_id.as_deref());
                            }
                            if let Some(s) = opened {
                                let lead_ms = if job.is_long_cue { 12 } else { 30 };
                                let _ = mixer.enqueue(CueBytes::Static(job.wav), s.dst_sr, lead_ms, false);
                                silent_since = None;
                                stream = Some((job.render_id, s));
                            } else if drain_jobs(lock).is_empty() {
                                play_wav_fallback(job.wav);
                            }
                        } else if let Some((_, ref s)) = stream {
                            let is_xfade = mixer.has_active();
                            let lead_ms = if job.is_long_cue { 12 } else { 30 };
                            let _ = mixer.enqueue(CueBytes::Static(job.wav), s.dst_sr, lead_ms, is_xfade);
                            silent_since = None;
                        }
                    }

                    // Pump the warm persistent WASAPI render stream
                    let mut drop_stream = false;
                    if let Some((_, ref mut s)) = stream {
                        if !s.pump(&mut mixer) {
                            drop_stream = true;
                        } else if mixer.has_active() {
                            silent_since = None;
                        } else {
                            let since = *silent_since.get_or_insert_with(Instant::now);
                            if since.elapsed() >= Duration::from_secs(2) && s.is_drained() {
                                drop_stream = true;
                            }
                        }
                    }
                    if drop_stream {
                        if let Some((_, old_s)) = stream.take() {
                            old_s.stop();
                        }
                        mixer = CueMixer::new();
                        silent_since = None;
                    }
                }

                if let Some((_, old_s)) = stream.take() {
                    old_s.stop();
                }
            })
            .ok();

        Self {
            state,
            stop,
            handle,
        }
    }

    fn play(&self, render_id: Option<String>, wav: &'static [u8], is_long_cue: bool) {
        let (lock, cv) = &*self.state;
        {
            let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
            g.push_back(SfxPlayJob {
                render_id,
                wav,
                is_long_cue,
            });
        }
        cv.notify_one();
    }
}

impl Drop for SfxPlayer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.state.1.notify_all();
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn prepare_settings_for_apply(
    current: &mut HeadsetSettings,
    incoming: &HeadsetSettings,
) -> (bool, bool) {
    let render_target_changed = current.target_render_id != incoming.target_render_id;
    let target_changed =
        render_target_changed || current.target_capture_id != incoming.target_capture_id;
    if render_target_changed {
        // Only update endpoint target fields when switching output devices so the previous
        // device's active DSP profile is saved intact and never leaks onto the new device.
        current.target_render_id = incoming.target_render_id.clone();
        current.target_capture_id = incoming.target_capture_id.clone();
    } else {
        *current = incoming.clone();
    }
    (render_target_changed, target_changed)
}

fn apply_per_device_switch(
    settings: &mut HeadsetSettings,
    live_override: Option<&HeadsetSettings>,
    prev_id: Option<&str>,
    new_id: Option<&str>,
) -> bool {
    if !settings.per_device_profiles_enabled {
        return false;
    }
    if let Some(pid) = prev_id {
        let prof = crate::audio_dsp::DeviceAudioProfile::from_settings(
            live_override.unwrap_or(settings),
        );
        settings.device_profiles.insert(pid.to_string(), prof);
    }
    if let Some(nid) = new_id {
        if let Some(saved) = settings.device_profiles.get(nid).cloned() {
            saved.apply_to(settings);
        }
    }
    true
}

struct HeadsetWorker {
    ctx: eframe::egui::Context,
    evt_tx: Sender<HeadsetEvent>,
    tray: TrayHandle,
    snap: HeadsetSnapshot,
    sidetone: sidetone::SidetoneBridge,
    mic_meter: sidetone::MicMeterTap,
    sfx_player: SfxPlayer,
    last_full_poll: Option<Instant>,
    last_meter_poll: Option<Instant>,
    last_vol_watch_poll: Option<Instant>,
    last_apo_poll: Option<Instant>,
    last_os_default_render: Option<String>,
    last_known_render_vol: Option<(String, u8)>,
    last_ext_vol_sfx_at: Option<Instant>,
    last_spec_seq: Option<u32>,
    last_spec_change_at: Option<Instant>,
    known_render_ids: std::collections::HashSet<String>,
    known_renders_seeded: bool,
    live_dsp_override: Option<HeadsetSettings>,
    pending_refresh: Arc<AtomicBool>,
    pending_apply_after_install: Arc<AtomicBool>,
}

impl HeadsetWorker {
    fn new(ctx: eframe::egui::Context, evt_tx: Sender<HeadsetEvent>, tray: TrayHandle) -> Self {
        let settings = load_headset_settings();
        crate::overlay::set_settings(settings.overlay);
        Self {
            ctx,
            evt_tx,
            tray,
            snap: HeadsetSnapshot {
                settings,
                ..Default::default()
            },
            sidetone: sidetone::SidetoneBridge::new(),
            mic_meter: sidetone::MicMeterTap::new(),
            sfx_player: SfxPlayer::new(),
            last_full_poll: None,
            last_meter_poll: None,
            last_vol_watch_poll: None,
            last_apo_poll: None,
            last_os_default_render: None,
            last_known_render_vol: None,
            last_ext_vol_sfx_at: None,
            last_spec_seq: None,
            last_spec_change_at: None,
            known_render_ids: std::collections::HashSet::new(),
            known_renders_seeded: false,
            live_dsp_override: None,
            pending_refresh: Arc::new(AtomicBool::new(false)),
            pending_apply_after_install: Arc::new(AtomicBool::new(false)),
        }
    }

    fn sync_tray(&self) {
        self.tray.update_headset(
            self.snap.connected,
            self.snap.render_vol_pct,
            self.snap.render_muted,
            self.snap.battery_pct,
            self.snap.charging,
            self.snap.link_mode.short_tag(),
        );
        let active_mode_hint = self
            .snap
            .render_devices
            .iter()
            .find(|d| self.snap.render_guid.as_deref() == Some(d.id.as_str()))
            .map(|d| d.mode);
        let output_name = if self.snap.render_name.is_empty() {
            "No output".to_string()
        } else {
            crate::app::friendly_output_device_name(&self.snap.render_name, active_mode_hint)
        };
        let active_profile = if self.snap.settings.eq_preset == EqPreset::Custom {
            self.snap
                .settings
                .active_profile_name
                .clone()
                .unwrap_or_else(|| "Custom".to_string())
        } else {
            self.snap.settings.eq_preset.label().to_string()
        };
        let output_devices: Vec<(String, String, bool)> = self
            .snap
            .render_devices
            .iter()
            .map(|d| {
                let label = crate::app::friendly_output_device_name(&d.name, Some(d.mode));
                let selected = self
                    .snap
                    .settings
                    .target_render_id
                    .as_deref()
                    .map_or(d.is_default, |tid| tid == d.id.as_str());
                (d.id.clone(), label, selected)
            })
            .collect();
        let mut eq_profiles: Vec<(String, bool)> = Vec::with_capacity(
            self.snap.settings.custom_profiles.len() + EqPreset::BUILTINS.len(),
        );
        for p in &self.snap.settings.custom_profiles {
            let active = self.snap.settings.eq_preset == EqPreset::Custom
                && self.snap.settings.active_profile_name.as_deref() == Some(p.name.as_str());
            eq_profiles.push((p.name.clone(), active));
        }
        for &b in &EqPreset::BUILTINS {
            let active = self.snap.settings.eq_preset == b;
            eq_profiles.push((b.label().to_string(), active));
        }
        self.tray.update_robx(RobxTrayView {
            apo_ready: self.snap.eq_apo.ready_for_render(),
            has_output: self.snap.robx_has_output,
            master_enabled: self.snap.settings.master_enabled,
            engine_is_robx: self.snap.settings.dsp_engine == DspEngineMode::RobX,
            eq_enabled: self.snap.settings.eq_enabled,
            surround_label: self.snap.settings.surround_mode.short_label().to_string(),
            active_profile,
            output_name,
            vol_pct: self.snap.render_vol_pct,
            muted: self.snap.render_muted,
            has_mic: self.snap.capture_guid.is_some(),
            mic_muted: self.snap.capture_muted,
            is_auto_output: self.snap.settings.target_render_id.is_none(),
            output_devices,
            eq_profiles,
        });
    }

    fn emit_ui_snapshot(&self) {
        let _ = self
            .evt_tx
            .send(HeadsetEvent::Snapshot(Box::new(self.snap.clone())));
        self.ctx.request_repaint();
    }

    fn emit_snapshot(&self) {
        self.sync_tray();
        crate::overlay::update_dsp_telemetry(
            self.snap.render_vol_pct,
            self.snap.render_muted,
            self.snap.sidetone_active,
            self.snap.settings.mic_enc_enabled,
            self.snap.settings.surround_mode,
            self.snap.eq_apo.ready_for_render() && self.snap.settings.master_enabled,
            self.snap.settings.eq_gains_db,
            self.snap.settings.eq_enabled,
        );
        self.emit_ui_snapshot();
    }

    fn toast(&self, text: impl Into<String>, is_error: bool) {
        let _ = self.evt_tx.send(HeadsetEvent::Toast {
            text: text.into(),
            is_error,
        });
        self.ctx.request_repaint();
    }

    fn run(&mut self, cmd_rx: Receiver<HeadsetCommand>, wake_tx: Sender<HeadsetCommand>) {
        let _com = core_audio::ComGuard::init();
        // Register event-driven Core Audio endpoint notifications so BT <-> 2.4GHz <-> USB-C
        // and Windows default device changes wake the worker in <10 ms instead of polling.
        let _audio_notifier = core_audio::AudioEndpointNotifierGuard::register(
            Arc::clone(&self.pending_refresh),
            wake_tx,
        );
        self.tray.set_hotkey_bindings(
            self.snap.settings.global_hotkeys_enabled,
            self.snap.settings.hotkeys.clone(),
        );
        self.refresh_all(false);
        // Auto-sync live DSP files and sanitize stock demo config.txt on launch when installed
        if self.snap.eq_apo.installed {
            let live_ref = self.live_dsp_override.as_ref().unwrap_or(&self.snap.settings);
            if let Ok(dll_ready) = apply_eq_apo_config(
                &self.snap.eq_apo,
                live_ref,
                self.snap.render_guid.as_deref(),
                self.snap.capture_guid.as_deref(),
            ) {
                self.snap.eq_apo.config_active = true;
                self.snap.eq_apo.dsp_dll_deployed = dll_ready;
                self.emit_snapshot();
            }
        }

        loop {
            let ov_vis = crate::overlay::is_visible();
            let ui_meters_on = HEADSET_METERS_ACTIVE.load(Ordering::Relaxed) && is_own_window_visible();
            let meters_on = (ui_meters_on || ov_vis) && self.snap.robx_has_output;
            let wait = if meters_on {
                Duration::from_millis(16)
            } else {
                // Keep a lightweight 80 ms watch so external Win11 volume overlay changes still play SFX promptly
                Duration::from_millis(80)
            };

            let first = match cmd_rx.recv_timeout(wait) {
                Ok(HeadsetCommand::Shutdown) | Err(RecvTimeoutError::Disconnected) => {
                    self.sidetone.stop();
                    break;
                }
                Ok(cmd) => Some(cmd),
                Err(RecvTimeoutError::Timeout) => None,
            };

            let mut pending_render_vol: Option<f32> = None;
            let mut pending_capture_vol: Option<f32> = None;
            let mut pending_live_dsp: Option<HeadsetSettings> = None;
            for cmd in first.into_iter().chain(std::iter::from_fn(|| cmd_rx.try_recv().ok())) {
                match cmd {
                    HeadsetCommand::Shutdown => {
                        self.sidetone.stop();
                        return;
                    }
                    HeadsetCommand::WakeRefresh => {
                        self.pending_refresh.store(true, Ordering::Release);
                    }
                    HeadsetCommand::SetRenderVolume(v) => pending_render_vol = Some(v),
                    HeadsetCommand::SetCaptureVolume(v) => pending_capture_vol = Some(v),
                    HeadsetCommand::UpdateLiveDsp(s) => pending_live_dsp = Some(s),
                    other => {
                        if let Some(v) = pending_render_vol.take() {
                            self.apply_render_volume(v);
                        }
                        if let Some(v) = pending_capture_vol.take() {
                            self.apply_capture_volume(v);
                        }
                        if let Some(s) = pending_live_dsp.take() {
                            self.live_dsp_override = Some(s.clone());
                            write_robx_live_params(&self.snap.eq_apo, &s);
                        }
                        self.handle_command(other);
                    }
                }
            }
            if let Some(v) = pending_render_vol {
                self.apply_render_volume(v);
            }
            if let Some(v) = pending_capture_vol {
                self.apply_capture_volume(v);
            }
            if let Some(s) = pending_live_dsp {
                self.live_dsp_override = Some(s.clone());
                write_robx_live_params(&self.snap.eq_apo, &s);
            }

            let full_interval = if is_own_window_visible() {
                Duration::from_millis(350)
            } else {
                Duration::from_millis(1500)
            };
            if self.pending_refresh.swap(false, Ordering::AcqRel) {
                self.refresh_all(false);
                if self.pending_apply_after_install.swap(false, Ordering::AcqRel)
                    && self.snap.eq_apo.installed
                {
                    let live_ref = self.live_dsp_override.as_ref().unwrap_or(&self.snap.settings);
                    if let Ok(dll_ready) = apply_eq_apo_config(
                        &self.snap.eq_apo,
                        live_ref,
                        self.snap.render_guid.as_deref(),
                        self.snap.capture_guid.as_deref(),
                    ) {
                        self.snap.eq_apo.config_active = true;
                        self.snap.eq_apo.dsp_dll_deployed = dll_ready;
                        self.emit_snapshot();
                    }
                }
            } else if self.last_full_poll.is_none_or(|t| t.elapsed() >= full_interval) {
                self.refresh_all(true);
            } else if meters_on
                && self.last_meter_poll.is_none_or(|t| t.elapsed() >= Duration::from_millis(16))
            {
                self.last_meter_poll = Some(Instant::now());
                // Keep a lightweight silent capture stream open ONLY while FirmX or Mic overlay is visible
                // and Sidetone is off so Windows updates live mic peak without Sound Panel open.
                let need_mic_tap = !self.sidetone.is_running()
                    && (ui_meters_on || crate::overlay::is_mic_visible());
                if need_mic_tap {
                    if let Some(cid) = self.snap.capture_guid.as_deref() {
                        self.mic_meter.ensure_running(cid);
                    } else {
                        self.mic_meter.stop();
                    }
                } else {
                    self.mic_meter.stop();
                }
                let (out_p, core_mic_p) = core_audio::read_peaks(
                    self.snap.render_guid.as_deref(),
                    self.snap.capture_guid.as_deref(),
                );
                let mic_p = if self.sidetone.is_running() {
                    core_mic_p
                } else {
                    core_mic_p.max(self.mic_meter.peak())
                };
                let mut changed = (out_p - self.snap.output_peak).abs() > 0.0015
                    || (mic_p - self.snap.mic_peak).abs() > 0.0015
                    || (out_p == 0.0 && self.snap.output_peak > 0.0)
                    || (mic_p == 0.0 && self.snap.mic_peak > 0.0);
                self.snap.output_peak = out_p;
                self.snap.mic_peak = mic_p;
                self.tray.set_robx_output_peak(if self.snap.render_muted { 0.0 } else { out_p });

                if APP_MIXER_ACTIVE.load(Ordering::Relaxed) && !self.snap.app_sessions.is_empty() {
                    if let Some(rid) = self.snap.render_guid.as_deref() {
                        let live_peaks = core_audio::read_app_peaks(rid);
                        for sess in &mut self.snap.app_sessions {
                            let (np, na) = live_peaks
                                .iter()
                                .find(|&&(pid, is_sys, _, _)| {
                                    is_sys == sess.is_system && (is_sys || pid == sess.pid)
                                })
                                .map(|&(_, _, pk, act)| (pk, act))
                                .unwrap_or((0.0, sess.active));
                            if (np - sess.peak).abs() > 0.002
                                || (np == 0.0 && sess.peak > 0.0)
                                || na != sess.active
                            {
                                sess.peak = np;
                                sess.active = na;
                                changed = true;
                            }
                        }
                    }
                }
                let out_silent =
                    out_p <= 0.0005 || self.snap.render_muted || !self.snap.robx_has_output;
                let fresh_spec = if out_silent {
                    None
                } else {
                    crate::audio_dsp::read_robx_spectrum()
                };
                let mut clear_spec = out_silent;
                if let Some((seq, bins)) = fresh_spec {
                    let seq_advanced = self.last_spec_seq != Some(seq);
                    if seq_advanced {
                        self.last_spec_seq = Some(seq);
                        self.last_spec_change_at = Some(Instant::now());
                        let mut sp_changed = false;
                        for i in 0..10 {
                            if (bins[i] - self.snap.spectrum_bins[i]).abs() > 0.008
                                || (bins[i] == 0.0 && self.snap.spectrum_bins[i] > 0.0)
                            {
                                sp_changed = true;
                            }
                        }
                        if sp_changed {
                            self.snap.spectrum_bins = bins;
                            changed = true;
                        }
                    } else if self
                        .last_spec_change_at
                        .is_none_or(|t| t.elapsed() >= Duration::from_millis(250))
                    {
                        // Stream stopped flushing new packets (e.g. paused/suspended audio engine)
                        clear_spec = true;
                    }
                } else {
                    clear_spec = true;
                }
                if clear_spec && self.snap.spectrum_bins.iter().any(|&v| v > 0.0) {
                    self.snap.spectrum_bins = [0.0; 10];
                    changed = true;
                }
                crate::overlay::update_audio_telemetry(
                    if self.snap.render_muted { 0.0 } else { out_p },
                    if self.snap.render_muted { [0.0; 10] } else { self.snap.spectrum_bins },
                    if self.snap.capture_muted { 0.0 } else { mic_p },
                );
                if changed && ui_meters_on {
                    self.emit_ui_snapshot();
                }
            }

            // Fast Win11 external volume overlay / media-key watcher (works even when minimized to tray)
            if !meters_on {
                self.mic_meter.stop();
            }
            if self.snap.robx_has_output
                && self
                    .last_vol_watch_poll
                    .is_none_or(|t| t.elapsed() >= Duration::from_millis(if meters_on { 32 } else { 80 }))
            {
                self.last_vol_watch_poll = Some(Instant::now());
                if let Some(rid) = self.snap.render_guid.clone() {
                    if !meters_on {
                        let (out_p, _) = core_audio::read_peaks(Some(rid.as_str()), None);
                        self.tray.set_robx_output_peak(if self.snap.render_muted { 0.0 } else { out_p });
                    }
                    if let Some((pct, db, muted)) = core_audio::read_endpoint_vol_quick(&rid) {
                        let vol_changed = self.check_external_render_volume_sfx(&rid, pct);
                        if vol_changed || muted != self.snap.render_muted {
                            self.snap.render_vol_pct = pct;
                            self.snap.render_vol_db = db;
                            self.snap.render_muted = muted;
                            self.emit_snapshot();
                        }
                    }
                }
            }
        }
    }

    fn check_external_render_volume_sfx(&mut self, render_id: &str, new_pct: u8) -> bool {
        let changed = match &self.last_known_render_vol {
            Some((prev_id, prev_pct)) if prev_id == render_id => {
                if *prev_pct != new_pct {
                    let cooled = self
                        .last_ext_vol_sfx_at
                        .is_none_or(|t| t.elapsed() >= Duration::from_millis(55));
                    if cooled {
                        let kind = if new_pct == 0 {
                            VolumeSfxKind::FloorZero
                        } else if new_pct == 100 {
                            VolumeSfxKind::CeilingMax
                        } else if new_pct > *prev_pct {
                            VolumeSfxKind::StepUp
                        } else {
                            VolumeSfxKind::StepDown
                        };
                        self.sfx_player
                            .play(Some(render_id.to_string()), volume_sfx_wav(kind), false);
                        self.last_ext_vol_sfx_at = Some(Instant::now());
                        if self.snap.settings.overlay.enabled && self.snap.settings.overlay.show_volume {
                            let label = if self.snap.render_name.is_empty() {
                                "Output Volume".to_string()
                            } else {
                                crate::app::friendly_output_device_name(&self.snap.render_name, None)
                            };
                            crate::overlay::show_overlay(crate::overlay::OverlayEvent {
                                title: "Output Volume".to_string(),
                                subtitle: label,
                                badge: format!("{new_pct}%"),
                                progress: Some(new_pct as f32 / 100.0),
                                icon: if new_pct == 0 {
                                    crate::overlay::OverlayIcon::SpeakerMuted
                                } else {
                                    crate::overlay::OverlayIcon::Speaker
                                },
                                dot_color: None,
                                alert: false,
                                settings: self.snap.settings.overlay,
                            });
                        }
                    }
                    true
                } else {
                    false
                }
            }
            _ => false,
        };
        self.last_known_render_vol = Some((render_id.to_string(), new_pct));
        changed
    }

    fn refresh_all(&mut self, check_apo_slowly: bool) {
        self.last_full_poll = Some(Instant::now());

        let hid_info = probe_whg03p_hid();
        let bt_info = probe_whg03p_bluetooth();
        let audio = core_audio::probe_whg03p_endpoints(
            hid_info.wired_container,
            hid_info.dongle_container,
            bt_info.container,
        );

        let prev_connected = self.snap.connected;
        let prev_link_mode = self.snap.link_mode;
        let prev_whg_render = self.snap.whg03p_render_guid.clone();
        let prev_render_guid = self.snap.render_guid.clone();
        let bt_audio_active = audio.has_bt_endpoint;
        let wired_present = hid_info.wired_present || audio.has_wired_endpoint;
        let dongle_present = hid_info.dongle_present || audio.has_dongle_endpoint;
        let user_target_is_dongle = self
            .snap
            .settings
            .target_render_id
            .as_deref()
            .is_some_and(|tid| audio.dongle_render_id.as_deref() == Some(tid));
        let user_target_is_bt = self
            .snap
            .settings
            .target_render_id
            .as_deref()
            .is_some_and(|tid| audio.bt_render_id.as_deref() == Some(tid));

        // Resolve physical tri-mode link immediately:
        // Active Bluetooth Stereo A2DP (default or selected) always resolves to Bluetooth;
        // switching back to 2.4GHz snaps immediately via IMMNotificationClient when BT drops,
        // Windows default moves back to 2.4GHz, or live audio plays on 2.4GHz while BT is silent.
        let link_mode = resolve_whg03p_link_mode(Whg03pLinkSignals {
            wired_present,
            dongle_present,
            bt_audio_active,
            bt_pnp_connected: bt_info.connected,
            dongle_is_default: audio.dongle_is_default,
            bt_a2dp_is_default: audio.bt_a2dp_is_default,
            user_target_is_dongle,
            user_target_is_bt,
            dongle_audio_playing: audio.dongle_peak > 0.001,
            bt_audio_playing: audio.bt_a2dp_peak > 0.0005,
        });
        let bt_active = link_mode == HeadsetLinkMode::Bluetooth;
        let link_mode_changed = prev_link_mode != HeadsetLinkMode::Disconnected
            && link_mode != HeadsetLinkMode::Disconnected
            && prev_link_mode != link_mode;

        let connected = link_mode != HeadsetLinkMode::Disconnected;
        self.snap.connected = connected;
        self.snap.link_mode = link_mode;
        self.snap.wired_usb_present = wired_present;
        self.snap.dongle_24g_present = dongle_present;
        self.snap.bluetooth_present = bt_active;
        self.snap.charging = wired_present;
        self.snap.battery_pct = if bt_active { bt_info.battery_pct } else { None };

        if let Some(fw) = hid_info.headset_fw {
            self.snap.headset_fw = Some(fw);
        }
        if let Some(fw) = hid_info.dongle_fw {
            self.snap.dongle_fw = Some(fw);
        }
        self.snap.fw_version = match link_mode {
            HeadsetLinkMode::WiredUsb => self
                .snap
                .headset_fw
                .clone()
                .or_else(|| self.snap.dongle_fw.clone()),
            _ => self
                .snap
                .dongle_fw
                .clone()
                .or_else(|| self.snap.headset_fw.clone()),
        };
        if let Some(name) = hid_info.product_name {
            self.snap.product_name = name;
        }
        self.snap.connection_label = link_mode.label().to_string();
        self.snap.boom_audio_present = audio.boom_audio_present;

        let whg_render = audio.pick_render(link_mode);
        let whg_capture = audio.pick_capture(link_mode);
        self.snap.whg03p_render_guid = whg_render.as_ref().map(|e| e.id.clone());
        self.snap.whg03p_capture_guid = whg_capture.as_ref().map(|e| e.id.clone());

        // When the user flips the physical WHG03P mode (2.4GHz <-> Bluetooth <-> USB-C):
        // - If RobX Output was pinned to a WHG03P endpoint (not Realtek Speakers!), follow
        //   the newly active WHG03P mode automatically so output never stays stuck on old mode.
        // - If switching BT -> 2.4GHz in Auto mode while Windows is still lingering on BT HFP,
        //   snap Windows default cleanly back to 2.4GHz Stereo.
        let mut snapped_default_render = false;
        if link_mode_changed {
            if let Some(ref new_whg) = whg_render {
                let pinned_was_whg = self
                    .snap
                    .settings
                    .target_render_id
                    .as_deref()
                    .is_some_and(|tid| {
                        prev_whg_render.as_deref() == Some(tid)
                            || audio.renders.iter().any(|r| r.id == tid)
                    });
                if pinned_was_whg {
                    if self.snap.settings.target_render_id.as_deref() != Some(new_whg.id.as_str()) {
                        self.snap.settings.target_render_id = Some(new_whg.id.clone());
                        save_headset_settings(&self.snap.settings);
                    }
                    let _ = core_audio::set_default_endpoint(&new_whg.id);
                    snapped_default_render = true;
                } else if self.snap.settings.target_render_id.is_none()
                    && prev_link_mode == HeadsetLinkMode::Bluetooth
                    && link_mode == HeadsetLinkMode::Wireless24G
                {
                    let def_is_bt_hfp = audio
                        .pick_default_render()
                        .is_some_and(|d| d.is_whg03p && (d.is_hands_free || d.mode == HeadsetLinkMode::Bluetooth));
                    if def_is_bt_hfp {
                        let _ = core_audio::set_default_endpoint(&new_whg.id);
                        snapped_default_render = true;
                    }
                }
            }
        }

        self.snap.render_devices = audio
            .all_renders
            .iter()
            .map(|e| AudioDeviceOption {
                id: e.id.clone(),
                name: e.name.clone(),
                is_default: e.is_default,
                is_whg03p: e.is_whg03p,
                mode: e.mode,
            })
            .collect();
        self.snap.capture_devices = audio
            .all_captures
            .iter()
            .map(|e| AudioDeviceOption {
                id: e.id.clone(),
                name: e.name.clone(),
                is_default: e.is_default,
                is_whg03p: e.is_whg03p,
                mode: e.mode,
            })
            .collect();

        // Detect newly plugged / turned-on playback output devices (e.g. headset, USB DAC, BT speaker)
        let current_ids: std::collections::HashSet<String> = audio
            .all_renders
            .iter()
            .map(|e| e.id.clone())
            .collect();
        let newly_appeared_id = if self.known_renders_seeded {
            audio
                .all_renders
                .iter()
                .find(|e| !self.known_render_ids.contains(&e.id))
                .map(|e| e.id.clone())
        } else {
            None
        };
        if let Some(ref new_id) = newly_appeared_id {
            if self.snap.settings.auto_switch_new_output {
                let _ = core_audio::set_default_endpoint(new_id);
                self.snap.settings.target_render_id = Some(new_id.clone());
                save_headset_settings(&self.snap.settings);
                self.last_os_default_render = Some(new_id.clone());
                snapped_default_render = true;
            }
        }
        self.known_render_ids = current_ids;
        self.known_renders_seeded = true;

        // Follow Windows 11 external default-output switches automatically!
        // If auto_switch_new_output is OFF and a brand-new device just grabbed Windows default,
        // keep the user's pinned output untouched.
        let os_default_render_id = audio.pick_default_render().map(|d| d.id.clone());
        let prev_os_default = self.last_os_default_render.clone();
        let block_new_dev_steal = !self.snap.settings.auto_switch_new_output
            && newly_appeared_id.is_some()
            && os_default_render_id == newly_appeared_id;
        if !snapped_default_render
            && !block_new_dev_steal
            && prev_os_default.is_some()
            && os_default_render_id.is_some()
            && prev_os_default != os_default_render_id
            && self.snap.settings.target_render_id.is_some()
        {
            self.snap.settings.target_render_id = None;
            save_headset_settings(&self.snap.settings);
        }
        if os_default_render_id.is_some() {
            self.last_os_default_render = os_default_render_id;
        }

        // Universal RobX target selection:
        // 1) If we just snapped Windows default back to WHG03P on a tri-mode switch, use it immediately
        // 2) Explicit user device choice if present & active
        // 3) Current Windows default playback / capture device (so Auto follows Windows seamlessly!)
        // 4) Active WHG03P endpoint fallback if no Windows default reported
        let chosen_render = if snapped_default_render {
            whg_render
                .map(|mut ep| {
                    ep.is_default = true;
                    ep
                })
                .or_else(|| audio.pick_default_render())
        } else {
            self.snap
                .settings
                .target_render_id
                .as_deref()
                .and_then(|tid| audio.find_render_by_id(tid))
                .or_else(|| audio.pick_default_render())
                .or(whg_render)
        };
        let chosen_capture = self
            .snap
            .settings
            .target_capture_id
            .as_deref()
            .and_then(|tid| audio.find_capture_by_id(tid))
            .or_else(|| audio.pick_default_capture())
            .or(whg_capture);

        self.snap.robx_has_output = chosen_render.is_some();

        if let Some(r) = chosen_render {
            let rid_owned = r.id.clone();
            self.snap.render_guid = Some(r.id);
            self.snap.render_name = r.name;
            let new_pct = (r.vol_scalar * 100.0).round().clamp(0.0, 100.0) as u8;
            if prev_render_guid.as_deref() == Some(rid_owned.as_str()) {
                self.check_external_render_volume_sfx(&rid_owned, new_pct);
            } else {
                self.last_known_render_vol = Some((rid_owned, new_pct));
            }
            self.snap.render_vol_pct = new_pct;
            self.snap.render_vol_db = r.vol_db;
            self.snap.render_muted = r.muted;
            self.snap.render_is_default = r.is_default;
            self.snap.sample_rate_hz = r.sample_rate_hz;
            self.snap.channels = r.channels;
            self.snap.bits_per_sample = r.bits_per_sample;
            self.snap.has_ms_home_theater_apo = r.has_ms_home_theater_apo;
        } else {
            self.snap.render_guid = None;
            self.snap.render_name.clear();
            self.snap.render_is_default = false;
            self.snap.output_peak = 0.0;
        }

        if let Some(c) = chosen_capture {
            self.snap.capture_guid = Some(c.id);
            self.snap.capture_name = c.name;
            self.snap.capture_vol_pct = (c.vol_scalar * 100.0).round().clamp(0.0, 100.0) as u8;
            self.snap.capture_vol_db = c.vol_db;
            self.snap.capture_muted = c.muted;
            self.snap.capture_is_default = c.is_default;
        } else {
            self.snap.capture_guid = None;
            self.snap.capture_name.clear();
            self.snap.capture_is_default = false;
            self.snap.mic_peak = 0.0;
        }

        // Refresh Per-App Audio Sessions when window is visible
        if is_own_window_visible() {
            if let Some(rid) = self.snap.render_guid.as_deref() {
                self.snap.app_sessions = core_audio::list_app_sessions(rid);
            } else {
                self.snap.app_sessions.clear();
            }
        }

        if !self.snap.robx_has_output && self.sidetone.is_running() {
            self.sidetone.stop();
        }
        self.snap.sidetone_active = self.sidetone.is_running();

        let endpoint_changed = prev_render_guid != self.snap.render_guid;
        if endpoint_changed {
            self.snap.spectrum_bins = [0.0; 10];
            self.last_spec_seq = None;
            self.last_spec_change_at = None;
            unsafe {
                PlaySoundW(std::ptr::null(), 0, 0);
            }
            if apply_per_device_switch(
                &mut self.snap.settings,
                self.live_dsp_override.as_ref(),
                prev_render_guid.as_deref(),
                self.snap.render_guid.as_deref(),
            ) {
                self.live_dsp_override = None;
                save_headset_settings(&self.snap.settings);
            }
        }
        let should_scan_apo = !check_apo_slowly
            || (!prev_connected && connected)
            || endpoint_changed
            || self.last_apo_poll.is_none_or(|t| t.elapsed() >= Duration::from_secs(6));
        if should_scan_apo {
            self.last_apo_poll = Some(Instant::now());
            self.snap.eq_apo = detect_eq_apo(
                self.snap.render_guid.as_deref(),
                self.snap.capture_guid.as_deref(),
            );
            let (vc_conflict, usb_susp) = detect_whg03p_mic_health(
                self.snap
                    .whg03p_capture_guid
                    .as_deref()
                    .or(self.snap.capture_guid.as_deref()),
            );
            self.snap.mic_voice_clarity_conflict = vc_conflict;
            self.snap.mic_usb_suspend_risk = usb_susp;
            let live_ref = self.live_dsp_override.as_ref().unwrap_or(&self.snap.settings);
            if endpoint_changed && self.snap.eq_apo.installed {
                if let Ok(dll_ready) = apply_eq_apo_config(
                    &self.snap.eq_apo,
                    live_ref,
                    self.snap.render_guid.as_deref(),
                    self.snap.capture_guid.as_deref(),
                ) {
                    self.snap.eq_apo.config_active = true;
                    self.snap.eq_apo.dsp_dll_deployed = dll_ready;
                }
            } else {
                write_robx_live_params(&self.snap.eq_apo, live_ref);
            }
        }

        self.emit_snapshot();
    }

    fn apply_render_volume(&mut self, scalar: f32) {
        let clamped = scalar.clamp(0.0, 1.0);
        if let Some(id) = self.snap.render_guid.clone() {
            match core_audio::set_endpoint_volume(&id, clamped) {
                Ok(db) => {
                    let pct = (clamped * 100.0).round() as u8;
                    self.snap.render_vol_pct = pct;
                    self.snap.render_vol_db = db;
                    // Suppress duplicate external Win11 volume SFX for changes made inside FirmX
                    self.last_known_render_vol = Some((id, pct));
                    self.emit_snapshot();
                }
                Err(e) => self.toast(e, true),
            }
        }
    }

    fn apply_capture_volume(&mut self, scalar: f32) {
        let clamped = scalar.clamp(0.0, 1.0);
        if let Some(id) = self.snap.capture_guid.clone() {
            match core_audio::set_endpoint_volume(&id, clamped) {
                Ok(db) => {
                    self.snap.capture_vol_pct = (clamped * 100.0).round() as u8;
                    self.snap.capture_vol_db = db;
                    self.emit_snapshot();
                }
                Err(e) => self.toast(e, true),
            }
        }
    }

    fn handle_command(&mut self, cmd: HeadsetCommand) {
        match cmd {
            HeadsetCommand::Refresh => {
                self.refresh_all(false);
                self.toast("Headset status refreshed.", false);
            }
            HeadsetCommand::WakeRefresh => {
                self.pending_refresh.store(true, Ordering::Release);
            }
            HeadsetCommand::SetRenderVolume(v) => self.apply_render_volume(v),
            HeadsetCommand::AdjustRenderVolume(delta_pct) => {
                let prev = self.snap.render_vol_pct;
                let next = (prev as i16 + delta_pct as i16).clamp(0, 100) as u8;
                self.apply_render_volume(next as f32 / 100.0);
                let kind = if next == 0 {
                    VolumeSfxKind::FloorZero
                } else if next == 100 {
                    VolumeSfxKind::CeilingMax
                } else if delta_pct >= 0 {
                    VolumeSfxKind::StepUp
                } else {
                    VolumeSfxKind::StepDown
                };
                if let Some(rid) = self.snap.render_guid.clone() {
                    self.sfx_player.play(Some(rid), volume_sfx_wav(kind), false);
                }
            }
            HeadsetCommand::SetRenderMute(mute) => {
                if let Some(id) = self.snap.render_guid.clone() {
                    match core_audio::set_endpoint_mute(&id, mute) {
                        Ok(()) => {
                            self.snap.render_muted = mute;
                            self.emit_snapshot();
                        }
                        Err(e) => self.toast(e, true),
                    }
                }
            }
            HeadsetCommand::ToggleRenderMute => {
                let next = !self.snap.render_muted;
                self.handle_command(HeadsetCommand::SetRenderMute(next));
            }
            HeadsetCommand::ToggleMasterEnabled => {
                let mut next = self.snap.settings.clone();
                next.master_enabled = !next.master_enabled;
                self.handle_command(HeadsetCommand::ApplyDspSettings {
                    settings: next,
                    quiet: true,
                });
            }
            HeadsetCommand::ToggleEqEnabled => {
                let mut next = self.snap.settings.clone();
                next.eq_enabled = !next.eq_enabled;
                self.handle_command(HeadsetCommand::ApplyDspSettings {
                    settings: next,
                    quiet: true,
                });
            }
            HeadsetCommand::SetSurroundMode(mode) => {
                let mut next = self.snap.settings.clone();
                next.surround_mode = mode;
                self.handle_command(HeadsetCommand::ApplyDspSettings {
                    settings: next,
                    quiet: true,
                });
            }
            HeadsetCommand::CycleSurroundMode => {
                let modes = crate::audio_dsp::SurroundMode::ALL;
                let cur = modes
                    .iter()
                    .position(|m| *m == self.snap.settings.surround_mode)
                    .unwrap_or(0);
                let next_mode = modes[(cur + 1) % modes.len()];
                self.handle_command(HeadsetCommand::SetSurroundMode(next_mode));
                self.tray.notify_with_icon(
                    "Rob3D Mode",
                    format!("Switched to {}", next_mode.short_label()),
                    false,
                    crate::tray::NotifIcon::Rob3D,
                );
            }
            HeadsetCommand::ToggleCaptureMute => {
                let next = !self.snap.capture_muted;
                self.handle_command(HeadsetCommand::SetCaptureMute(next));
                self.tray.notify_with_icon(
                    "Microphone",
                    if next { "Microphone muted" } else { "Microphone unmuted" },
                    next,
                    if next {
                        crate::tray::NotifIcon::MicMuted
                    } else {
                        crate::tray::NotifIcon::MicOn
                    },
                );
            }
            HeadsetCommand::HotkeyPressed { key, notify } => match key {
                "toggle_master" => {
                    self.handle_command(HeadsetCommand::ToggleMasterEnabled);
                    let on = self.snap.settings.master_enabled;
                    if self.snap.settings.overlay.enabled && self.snap.settings.overlay.show_toggles {
                        crate::overlay::show_overlay(crate::overlay::OverlayEvent {
                            title: "RobX Audio".to_string(),
                            subtitle: if on { "Enabled".to_string() } else { "Disabled".to_string() },
                            badge: if on { "ON".to_string() } else { "OFF".to_string() },
                            progress: None,
                            icon: crate::overlay::OverlayIcon::Rob3D,
                            dot_color: None,
                            alert: !on,
                            settings: self.snap.settings.overlay,
                        });
                    }
                    if notify {
                        self.tray.notify_with_icon(
                            "RobX Audio",
                            if on { "RobX Enabled" } else { "RobX Disabled" },
                            !on,
                            crate::tray::NotifIcon::Rob3D,
                        );
                    }
                }
                "toggle_eq" => {
                    self.handle_command(HeadsetCommand::ToggleEqEnabled);
                    let on = self.snap.settings.eq_enabled;
                    if self.snap.settings.overlay.enabled && self.snap.settings.overlay.show_toggles {
                        let prof = if self.snap.settings.eq_preset == EqPreset::Custom {
                            self.snap
                                .settings
                                .active_profile_name
                                .clone()
                                .unwrap_or_else(|| "Custom".to_string())
                        } else {
                            self.snap.settings.eq_preset.label().to_string()
                        };
                        crate::overlay::show_overlay(crate::overlay::OverlayEvent {
                            title: "Equalizer".to_string(),
                            subtitle: if on { prof } else { "Bypassed".to_string() },
                            badge: if on { "ON".to_string() } else { "OFF".to_string() },
                            progress: None,
                            icon: crate::overlay::OverlayIcon::Eq,
                            dot_color: None,
                            alert: false,
                            settings: self.snap.settings.overlay,
                        });
                    }
                    if notify {
                        self.tray.notify_with_icon(
                            "Equalizer",
                            if on { "Equalizer enabled" } else { "Equalizer disabled" },
                            false,
                            crate::tray::NotifIcon::Rob3D,
                        );
                    }
                }
                "cycle_surround" => {
                    let modes = crate::audio_dsp::SurroundMode::ALL;
                    let cur = modes
                        .iter()
                        .position(|m| *m == self.snap.settings.surround_mode)
                        .unwrap_or(0);
                    let next_mode = modes[(cur + 1) % modes.len()];
                    self.handle_command(HeadsetCommand::SetSurroundMode(next_mode));
                    if self.snap.settings.overlay.enabled && self.snap.settings.overlay.show_toggles {
                        let badge = if next_mode == crate::audio_dsp::SurroundMode::Off {
                            "2.0"
                        } else {
                            "7.1"
                        };
                        crate::overlay::show_overlay(crate::overlay::OverlayEvent {
                            title: "Rob3D".to_string(),
                            subtitle: next_mode.short_label().to_string(),
                            badge: badge.to_string(),
                            progress: None,
                            icon: crate::overlay::OverlayIcon::Rob3D,
                            dot_color: None,
                            alert: false,
                            settings: self.snap.settings.overlay,
                        });
                    }
                    if notify {
                        self.tray.notify_with_icon(
                            "Rob3D",
                            format!("Switched to {}", next_mode.short_label()),
                            false,
                            crate::tray::NotifIcon::Rob3D,
                        );
                    }
                }
                "cycle_output" => {
                    if self.snap.render_devices.len() < 2 {
                        if self.snap.settings.overlay.enabled && self.snap.settings.overlay.show_toggles {
                            crate::overlay::show_overlay(crate::overlay::OverlayEvent {
                                title: "Output Device".to_string(),
                                subtitle: "Only one device".to_string(),
                                badge: "1".to_string(),
                                progress: None,
                                icon: crate::overlay::OverlayIcon::Output,
                                dot_color: None,
                                alert: false,
                                settings: self.snap.settings.overlay,
                            });
                        }
                        if notify {
                            self.tray.notify_with_icon(
                                "Output Device",
                                "Only one playback device is available",
                                false,
                                crate::tray::NotifIcon::FirmX,
                            );
                        }
                    } else {
                        let cur = self
                            .snap
                            .render_guid
                            .as_deref()
                            .and_then(|id| self.snap.render_devices.iter().position(|d| d.id == id))
                            .unwrap_or(0);
                        let next_dev = self.snap.render_devices
                            [(cur + 1) % self.snap.render_devices.len()]
                        .clone();
                        let next_label = crate::app::friendly_output_device_name(
                            &next_dev.name,
                            if next_dev.is_whg03p {
                                Some(next_dev.mode)
                            } else {
                                None
                            },
                        );
                        self.handle_command(HeadsetCommand::SelectRenderDevice(Some(next_dev.id)));
                        if self.snap.settings.overlay.enabled && self.snap.settings.overlay.show_toggles {
                            let badge = if next_dev.is_whg03p
                                && next_dev.mode == HeadsetLinkMode::Bluetooth
                            {
                                "BT"
                            } else if next_dev.is_whg03p
                                || next_label.to_ascii_lowercase().contains("head")
                            {
                                "HP"
                            } else {
                                "SPK"
                            };
                            crate::overlay::show_overlay(crate::overlay::OverlayEvent {
                                title: "Output Device".to_string(),
                                subtitle: next_label.clone(),
                                badge: badge.to_string(),
                                progress: None,
                                icon: crate::overlay::OverlayIcon::Output,
                                dot_color: None,
                                alert: false,
                                settings: self.snap.settings.overlay,
                            });
                        }
                        if notify {
                            self.tray.notify_with_icon(
                                "Output Device",
                                format!("Switched to {next_label}"),
                                false,
                                crate::tray::NotifIcon::FirmX,
                            );
                        }
                    }
                }
                "output_mute" => {
                    let next = !self.snap.render_muted;
                    self.handle_command(HeadsetCommand::SetRenderMute(next));
                    if self.snap.settings.overlay.enabled && self.snap.settings.overlay.show_toggles {
                        crate::overlay::show_overlay(crate::overlay::OverlayEvent {
                            title: "Output Audio".to_string(),
                            subtitle: if next { "Muted".to_string() } else { "Unmuted".to_string() },
                            badge: if next { "MUTE".to_string() } else { format!("{}%", self.snap.render_vol_pct) },
                            progress: if next { Some(0.0) } else { Some(self.snap.render_vol_pct as f32 / 100.0) },
                            icon: if next {
                                crate::overlay::OverlayIcon::SpeakerMuted
                            } else {
                                crate::overlay::OverlayIcon::Speaker
                            },
                            dot_color: None,
                            alert: next,
                            settings: self.snap.settings.overlay,
                        });
                    }
                    if notify {
                        self.tray.notify_with_icon(
                            "Output Audio",
                            if next { "Output muted" } else { "Output unmuted" },
                            next,
                            crate::tray::NotifIcon::FirmX,
                        );
                    }
                }
                "mic_mute" => {
                    let next = !self.snap.capture_muted;
                    self.handle_command(HeadsetCommand::SetCaptureMute(next));
                    if self.snap.settings.overlay.enabled && self.snap.settings.overlay.show_toggles {
                        crate::overlay::show_overlay(crate::overlay::OverlayEvent {
                            title: "Microphone".to_string(),
                            subtitle: if next { "Muted".to_string() } else { "Live".to_string() },
                            badge: if next { "MUTE".to_string() } else { "ON".to_string() },
                            progress: None,
                            icon: if next {
                                crate::overlay::OverlayIcon::MicMuted
                            } else {
                                crate::overlay::OverlayIcon::MicOn
                            },
                            dot_color: None,
                            alert: next,
                            settings: self.snap.settings.overlay,
                        });
                    }
                    if notify {
                        self.tray.notify_with_icon(
                            "Microphone",
                            if next { "Microphone muted" } else { "Microphone unmuted" },
                            next,
                            if next {
                                crate::tray::NotifIcon::MicMuted
                            } else {
                                crate::tray::NotifIcon::MicOn
                            },
                        );
                    }
                }
                "vol_up" | "vol_down" => {
                    let delta = if key == "vol_up" { 5 } else { -5 };
                    self.handle_command(HeadsetCommand::AdjustRenderVolume(delta));
                    let v = self.snap.render_vol_pct;
                    if self.snap.settings.overlay.enabled && self.snap.settings.overlay.show_volume {
                        let sub = if v == 100 {
                            "Max Ceiling".to_string()
                        } else if v == 0 {
                            "Floor Zero".to_string()
                        } else if self.snap.render_name.is_empty() {
                            "Master Volume".to_string()
                        } else {
                            crate::app::friendly_output_device_name(&self.snap.render_name, None)
                        };
                        crate::overlay::show_overlay(crate::overlay::OverlayEvent {
                            title: "Output Volume".to_string(),
                            subtitle: sub,
                            badge: format!("{v}%"),
                            progress: Some(v as f32 / 100.0),
                            icon: if v == 0 {
                                crate::overlay::OverlayIcon::SpeakerMuted
                            } else {
                                crate::overlay::OverlayIcon::Speaker
                            },
                            dot_color: None,
                            alert: false,
                            settings: self.snap.settings.overlay,
                        });
                    }
                    if notify {
                        self.tray.notify_with_icon(
                            "Output Volume",
                            format!("Volume {v}%"),
                            false,
                            crate::tray::NotifIcon::FirmX,
                        );
                    }
                }
                _ => {}
            },
            HeadsetCommand::ResetAllAppVolumes => {
                if let Some(rid) = self.snap.render_guid.clone() {
                    let mut count = 0usize;
                    for sess in &mut self.snap.app_sessions {
                        let _ = core_audio::set_app_session_volume(&rid, sess.pid, sess.is_system, 1.0);
                        let _ = core_audio::set_app_session_mute(&rid, sess.pid, sess.is_system, false);
                        sess.vol_pct = 100;
                        sess.muted = false;
                        count += 1;
                    }
                    self.emit_snapshot();
                    self.toast(
                        if count == 0 {
                            "No active apps to reset.".to_string()
                        } else {
                            format!("Reset {count} app stream(s) to 100%.")
                        },
                        false,
                    );
                }
            }
            HeadsetCommand::SetPerDeviceProfilesEnabled(on) => {
                self.snap.settings.per_device_profiles_enabled = on;
                if on {
                    if let Some(ref rid) = self.snap.render_guid {
                        self.snap.settings.device_profiles.insert(
                            rid.clone(),
                            crate::audio_dsp::DeviceAudioProfile::from_settings(&self.snap.settings),
                        );
                    }
                }
                save_headset_settings(&self.snap.settings);
                self.emit_snapshot();
            }
            HeadsetCommand::SetAutoSwitchNewOutput(on) => {
                self.snap.settings.auto_switch_new_output = on;
                save_headset_settings(&self.snap.settings);
                self.emit_snapshot();
            }
            HeadsetCommand::SetGlobalHotkeysEnabled(on) => {
                self.snap.settings.global_hotkeys_enabled = on;
                self.tray.set_hotkey_bindings(on, self.snap.settings.hotkeys.clone());
                save_headset_settings(&self.snap.settings);
                self.emit_snapshot();
            }
            HeadsetCommand::SetHotkeyBinding { key, binding } => {
                if binding.has_modifier() && binding.vk != 0 {
                    self.snap.settings.hotkeys.insert(key, binding);
                    self.snap.settings.sanitize();
                    self.tray.set_hotkey_bindings(
                        self.snap.settings.global_hotkeys_enabled,
                        self.snap.settings.hotkeys.clone(),
                    );
                    save_headset_settings(&self.snap.settings);
                    self.emit_snapshot();
                }
            }
            HeadsetCommand::ResetHotkeyBindings => {
                self.snap.settings.hotkeys = crate::audio_dsp::default_hotkey_bindings();
                self.tray.set_hotkey_bindings(
                    self.snap.settings.global_hotkeys_enabled,
                    self.snap.settings.hotkeys.clone(),
                );
                save_headset_settings(&self.snap.settings);
                self.emit_snapshot();
                self.toast("Restored default global hotkeys.", false);
            }
            HeadsetCommand::SetOverlaySettings(mut ov) => {
                ov.opacity_pct = ov.opacity_pct.clamp(50, 100);
                ov.duration_ds = ov.duration_ds.clamp(10, 50);
                ov.scale_pct = ov.scale_pct.clamp(75, 140);
                ov.offset_x = ov.offset_x.clamp(-240, 240);
                ov.offset_y = ov.offset_y.clamp(-240, 240);
                self.snap.settings.overlay = ov;
                crate::overlay::set_settings(ov);
                save_headset_settings(&self.snap.settings);
                self.emit_snapshot();
            }
            HeadsetCommand::ExportProfilesJson => {
                if let Some(path) = crate::audio_dsp::pick_save_profiles_path() {
                    match crate::audio_dsp::export_profiles_json(&self.snap.settings)
                        .and_then(|json| std::fs::write(&path, json).map_err(|e| e.to_string()))
                    {
                        Ok(()) => self.toast(
                            format!(
                                "Exported profiles to {}",
                                path.file_name().and_then(|n| n.to_str()).unwrap_or("JSON")
                            ),
                            false,
                        ),
                        Err(e) => self.toast(format!("Export failed: {e}"), true),
                    }
                }
            }
            HeadsetCommand::ImportProfilesJson => {
                if let Some(path) = crate::audio_dsp::pick_open_profiles_path() {
                    let is_sqlite = path
                        .extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("sqlite") || e.eq_ignore_ascii_case("db"));
                    let res = if is_sqlite {
                        crate::audio_dsp::import_boom3d_sqlite(&path, &mut self.snap.settings)
                    } else {
                        std::fs::read_to_string(&path)
                            .map_err(|e| e.to_string())
                            .and_then(|txt| crate::audio_dsp::import_profiles_json(&txt, &mut self.snap.settings))
                    };
                    match res {
                        Ok((eq_n, dev_n)) => {
                            if self.snap.settings.per_device_profiles_enabled {
                                if let Some(ref rid) = self.snap.render_guid {
                                    if let Some(saved) =
                                        self.snap.settings.device_profiles.get(rid).cloned()
                                    {
                                        saved.apply_to(&mut self.snap.settings);
                                        self.live_dsp_override = None;
                                    }
                                }
                            }
                            save_headset_settings(&self.snap.settings);
                            write_robx_live_params(&self.snap.eq_apo, &self.snap.settings);
                            self.emit_snapshot();
                            let msg = if is_sqlite {
                                format!("Imported {eq_n} Boom 3D EQ preset(s).")
                            } else if eq_n == 0 && dev_n == 1 {
                                "Imported Boom 3D Studio FX settings.".to_string()
                            } else {
                                format!("Imported {eq_n} EQ profile(s) & {dev_n} device profile(s).")
                            };
                            self.toast(msg, false);
                        }
                        Err(e) => self.toast(format!("Import failed: {e}"), true),
                    }
                }
            }
            HeadsetCommand::SetDspEngine(engine) => {
                let mut next = self.snap.settings.clone();
                next.dsp_engine = engine;
                self.handle_command(HeadsetCommand::ApplyDspSettings {
                    settings: next,
                    quiet: true,
                });
            }
            HeadsetCommand::SelectRenderDevice(target) => {
                let mut next = self.snap.settings.clone();
                next.target_render_id = target;
                self.handle_command(HeadsetCommand::ApplyDspSettings {
                    settings: next,
                    quiet: true,
                });
            }
            HeadsetCommand::SelectCaptureDevice(target) => {
                let mut next = self.snap.settings.clone();
                next.target_capture_id = target.clone();
                if let Some(ref cid) = target {
                    // Sets Windows Default Device, Multimedia, AND Default Communications.
                    if let Err(e) = core_audio::set_default_endpoint(cid) {
                        self.toast(e, true);
                    }
                }
                self.handle_command(HeadsetCommand::ApplyDspSettings {
                    settings: next,
                    quiet: true,
                });
            }
            HeadsetCommand::SelectEqProfileByName(name) => {
                let mut next = self.snap.settings.clone();
                if !next.select_custom_profile(&name) {
                    if let Some(&preset) = EqPreset::BUILTINS.iter().find(|p| p.label() == name) {
                        next.apply_preset(preset);
                    } else {
                        return;
                    }
                }
                self.handle_command(HeadsetCommand::ApplyDspSettings {
                    settings: next,
                    quiet: true,
                });
            }
            HeadsetCommand::SetCaptureVolume(v) => self.apply_capture_volume(v),
            HeadsetCommand::SetCaptureMute(mute) => {
                if let Some(id) = self.snap.capture_guid.clone() {
                    match core_audio::set_endpoint_mute(&id, mute) {
                        Ok(()) => {
                            self.snap.capture_muted = mute;
                            self.emit_snapshot();
                        }
                        Err(e) => self.toast(e, true),
                    }
                }
            }
            HeadsetCommand::SetDefaultRender => {
                if let Some(id) = self.snap.render_guid.clone() {
                    match core_audio::set_default_endpoint(&id) {
                        Ok(()) => {
                            self.last_os_default_render = Some(id);
                            self.snap.render_is_default = true;
                            self.refresh_all(true);
                            self.toast("Set as Windows default playback device.", false);
                        }
                        Err(e) => self.toast(e, true),
                    }
                }
            }
            HeadsetCommand::SetDefaultCapture => {
                if let Some(id) = self.snap.capture_guid.clone() {
                    match core_audio::set_default_endpoint(&id) {
                        Ok(()) => {
                            self.snap.capture_is_default = true;
                            self.emit_snapshot();
                            self.toast("Set as Windows default microphone.", false);
                        }
                        Err(e) => self.toast(e, true),
                    }
                }
            }
            HeadsetCommand::SetDefaultWhg03pRender => {
                if let Some(id) = self.snap.whg03p_render_guid.clone() {
                    match core_audio::set_default_endpoint(&id) {
                        Ok(()) => {
                            self.refresh_all(true);
                            self.toast("WHG03P set as default playback device.", false);
                        }
                        Err(e) => self.toast(e, true),
                    }
                }
            }
            HeadsetCommand::SetDefaultWhg03pCapture => {
                if let Some(id) = self.snap.whg03p_capture_guid.clone() {
                    match core_audio::set_default_endpoint(&id) {
                        Ok(()) => {
                            self.refresh_all(true);
                            self.toast("WHG03P set as default microphone.", false);
                        }
                        Err(e) => self.toast(e, true),
                    }
                }
            }
            HeadsetCommand::SetAppVolume {
                pid,
                is_system,
                vol,
            } => {
                if let Some(rid) = self.snap.render_guid.clone() {
                    if core_audio::set_app_session_volume(&rid, pid, is_system, vol).is_ok() {
                        if let Some(s) = self
                            .snap
                            .app_sessions
                            .iter_mut()
                            .find(|x| x.pid == pid && x.is_system == is_system)
                        {
                            s.vol_pct = (vol.clamp(0.0, 1.0) * 100.0).round() as u8;
                        }
                        self.emit_snapshot();
                    }
                }
            }
            HeadsetCommand::SetAppMute {
                pid,
                is_system,
                muted,
            } => {
                if let Some(rid) = self.snap.render_guid.clone() {
                    if core_audio::set_app_session_mute(&rid, pid, is_system, muted).is_ok() {
                        if let Some(s) = self
                            .snap
                            .app_sessions
                            .iter_mut()
                            .find(|x| x.pid == pid && x.is_system == is_system)
                        {
                            s.muted = muted;
                        }
                        self.emit_snapshot();
                    }
                }
            }
            HeadsetCommand::UpdateLiveDsp(s) => {
                self.live_dsp_override = Some(s.clone());
                write_robx_live_params(&self.snap.eq_apo, &s);
            }
            HeadsetCommand::ApplyDspSettings {
                mut settings,
                quiet,
            } => {
                settings.sanitize();
                let (render_target_changed, target_changed) =
                    prepare_settings_for_apply(&mut self.snap.settings, &settings);
                if !render_target_changed {
                    self.live_dsp_override = None;
                    if self.snap.settings.per_device_profiles_enabled {
                        if let Some(ref rid) = self.snap.render_guid {
                            self.snap.settings.device_profiles.insert(
                                rid.clone(),
                                crate::audio_dsp::DeviceAudioProfile::from_settings(
                                    &self.snap.settings,
                                ),
                            );
                        }
                    }
                }
                save_headset_settings(&self.snap.settings);

                // When the user explicitly picks a Playback Output Device (e.g. Realtek Speakers
                // or Studio Pro Headphones), actually switch Windows' default playback endpoint!
                let mut switched_os_default = false;
                if render_target_changed {
                    if let Some(ref new_id) = settings.target_render_id {
                        match core_audio::set_default_endpoint(new_id) {
                            Ok(()) => {
                                self.last_os_default_render = Some(new_id.clone());
                                switched_os_default = true;
                            }
                            Err(e) => self.toast(e, true),
                        }
                    }
                }
                if target_changed {
                    self.refresh_all(false);
                }

                // Always write the post-switch active device settings (never the stale incoming
                // `settings` from the previous device!).
                let applied_settings = self.snap.settings.clone();
                self.sidetone
                    .set_gain(applied_settings.sidetone_gain_pct as f32 / 100.0);

                if self.snap.eq_apo.installed {
                    match apply_eq_apo_config(
                        &self.snap.eq_apo,
                        &applied_settings,
                        self.snap.render_guid.as_deref(),
                        self.snap.capture_guid.as_deref(),
                    ) {
                        Ok(dll_ready) => {
                            self.snap.eq_apo.config_active = true;
                            self.snap.eq_apo.dsp_dll_deployed = dll_ready;
                            if !quiet {
                                if self.snap.eq_apo.render_attached {
                                    if switched_os_default {
                                        self.toast(
                                            format!(
                                                "Switched playback output to {} (RobX live).",
                                                self.snap.render_name
                                            ),
                                            false,
                                        );
                                    } else {
                                        let msg = if dll_ready {
                                            "RobX Audio Engine updated live (Rob3D + Mic FX)."
                                        } else {
                                            "RobX EQ & 7.1 applied live via Equalizer APO."
                                        };
                                        self.toast(msg, false);
                                    }
                                } else if switched_os_default {
                                    self.toast(
                                        format!(
                                            "Switched output to {}. Click 'Attach to Device' to enable RobX on it.",
                                            self.snap.render_name
                                        ),
                                        false,
                                    );
                                } else {
                                    self.toast(
                                        "Saved RobX profile. Attach Equalizer APO to your output device to activate.",
                                        false,
                                    );
                                }
                            }
                        }
                        Err(e) => self.toast(e, true),
                    }
                } else {
                    write_robx_live_params(&self.snap.eq_apo, &applied_settings);
                    if !quiet {
                        if switched_os_default {
                            self.toast(
                                format!("Switched Windows playback output to {}.", self.snap.render_name),
                                false,
                            );
                        } else {
                            self.toast(
                                "RobX settings saved. Click Install RobX Engine to activate live DSP.",
                                false,
                            );
                        }
                    }
                }
                self.emit_snapshot();
            }
            HeadsetCommand::SetSidetone { enabled, gain_pct } => {
                self.snap.settings.sidetone_enabled = enabled;
                self.snap.settings.sidetone_gain_pct = gain_pct.clamp(5, 100);
                save_headset_settings(&self.snap.settings);
                let gain = self.snap.settings.sidetone_gain_pct as f32 / 100.0;
                if enabled {
                    let (Some(rid), Some(cid)) = (
                        self.snap.render_guid.clone(),
                        self.snap.capture_guid.clone(),
                    ) else {
                        self.snap.sidetone_active = false;
                        self.snap.settings.sidetone_enabled = false;
                        save_headset_settings(&self.snap.settings);
                        self.toast("Connect WHG03P mic & headphones to enable sidetone.", true);
                        self.emit_snapshot();
                        return;
                    };
                    if self.sidetone.is_running() {
                        self.sidetone.set_gain(gain);
                        self.snap.sidetone_active = true;
                    } else {
                        match self.sidetone.start(cid, rid, gain) {
                            Ok(()) => {
                                self.snap.sidetone_active = true;
                                self.toast("Live sidetone enabled.", false);
                            }
                            Err(e) => {
                                self.snap.sidetone_active = false;
                                self.snap.settings.sidetone_enabled = false;
                                save_headset_settings(&self.snap.settings);
                                self.toast(e, true);
                            }
                        }
                    }
                } else {
                    self.sidetone.stop();
                    self.snap.sidetone_active = false;
                }
                self.emit_snapshot();
            }
            HeadsetCommand::PlaySurroundTest => {
                self.sfx_player
                    .play(self.snap.render_guid.clone(), surround_test_wav(), true);
                self.toast("Playing Rob3D 7.1 sweep (FL -> C -> FR -> SR -> RR -> RL -> SL -> LFE).", false);
            }
            HeadsetCommand::PlaySurroundChannel(bit) => {
                if let Some(wav) = surround_channel_wav(bit) {
                    self.sfx_player.play(self.snap.render_guid.clone(), wav, true);
                }
            }
            HeadsetCommand::PlayVolumeSfx(kind) => {
                self.sfx_player
                    .play(self.snap.render_guid.clone(), volume_sfx_wav(kind), false);
            }
            HeadsetCommand::InstallRobXEngine => {
                if ROBX_ENGINE_INSTALLING
                    .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                    .is_err()
                {
                    self.toast("RobX Audio Engine setup is already running...", false);
                    return;
                }
                let engine_dll_exists = std::path::Path::new(r"C:\Program Files\FirmX\engine\EqualizerAPO.dll").exists()
                    || std::path::Path::new(r"C:\Program Files\EqualizerAPO\EqualizerAPO.dll").exists();
                let installer_needed = !self.snap.eq_apo.installed && !engine_dll_exists;
                let mut render_ids = Vec::new();
                if let Some(id) = self.snap.render_guid.clone() {
                    render_ids.push(id);
                }
                if let Some(id) = self.snap.whg03p_render_guid.clone() {
                    if !render_ids.contains(&id) {
                        render_ids.push(id);
                    }
                }
                // Also attach all active playback devices (e.g. Realtek Speakers + Headphones)
                // so switching Output Devices works seamlessly with full RobX DSP!
                for dev in &self.snap.render_devices {
                    if !render_ids.contains(&dev.id) {
                        render_ids.push(dev.id.clone());
                    }
                }
                let mut capture_ids = Vec::new();
                if let Some(id) = self.snap.capture_guid.clone() {
                    capture_ids.push(id);
                }
                if let Some(id) = self.snap.whg03p_capture_guid.clone() {
                    capture_ids.push(id);
                }
                if render_ids.is_empty() {
                    ROBX_ENGINE_INSTALLING.store(false, Ordering::Release);
                    self.toast("No active playback device found to attach RobX to.", true);
                    return;
                }

                let evt_tx = self.evt_tx.clone();
                let ctx = self.ctx.clone();
                let pending_refresh = Arc::clone(&self.pending_refresh);
                let pending_apply = Arc::clone(&self.pending_apply_after_install);
                self.ctx.request_repaint();

                let _ = std::thread::Builder::new()
                    .name("firmx-robx-installer".to_string())
                    .spawn(move || {
                        let send_toast = |text: String, is_error: bool| {
                            let _ = evt_tx.send(HeadsetEvent::Toast { text, is_error });
                            ctx.request_repaint();
                        };
                        let res = install_and_attach_robx_engine(
                            installer_needed,
                            &render_ids,
                            &capture_ids,
                            |msg| send_toast(msg.to_string(), false),
                        );
                        ROBX_ENGINE_INSTALLING.store(false, Ordering::Release);
                        match res {
                            Ok(msg) => {
                                pending_apply.store(true, Ordering::Release);
                                pending_refresh.store(true, Ordering::Release);
                                send_toast(msg, false);
                            }
                            Err(e) => {
                                pending_refresh.store(true, Ordering::Release);
                                send_toast(e, true);
                            }
                        }
                    });
            }
            HeadsetCommand::ResetCaptureStream => {
                let target_mic = self
                    .snap
                    .whg03p_capture_guid
                    .clone()
                    .or_else(|| self.snap.capture_guid.clone());
                let Some(cid) = target_mic else {
                    self.toast("No active microphone found to reset.", true);
                    return;
                };
                let was_sidetone = self.sidetone.is_running();
                let gain = self.snap.settings.sidetone_gain_pct as f32 / 100.0;
                if was_sidetone {
                    self.sidetone.stop();
                }
                match core_audio::reset_capture_endpoint(&cid) {
                    Ok(()) => {
                        if was_sidetone {
                            if let Some(rid) = self.snap.render_guid.clone() {
                                let _ = self.sidetone.start(cid, rid, gain);
                            }
                        }
                        self.refresh_all(false);
                        self.toast(
                            "Microphone USB stream reset. Speak now to test!",
                            false,
                        );
                    }
                    Err(e) => {
                        if was_sidetone {
                            if let Some(rid) = self.snap.render_guid.clone() {
                                let _ = self.sidetone.start(cid, rid, gain);
                            }
                        }
                        self.toast(e, true);
                    }
                }
            }
            HeadsetCommand::FixWhg03pMicDropouts => {
                if MIC_FIX_RUNNING
                    .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                    .is_err()
                {
                    self.toast("Mic stability fix is already running...", false);
                    return;
                }
                let cap_guid = self
                    .snap
                    .whg03p_capture_guid
                    .clone()
                    .or_else(|| self.snap.capture_guid.clone());
                let evt_tx = self.evt_tx.clone();
                let ctx = self.ctx.clone();
                let pending_refresh = Arc::clone(&self.pending_refresh);
                self.ctx.request_repaint();

                let _ = std::thread::Builder::new()
                    .name("firmx-mic-fix".to_string())
                    .spawn(move || {
                        let send_toast = |text: String, is_error: bool| {
                            let _ = evt_tx.send(HeadsetEvent::Toast { text, is_error });
                            ctx.request_repaint();
                        };
                        send_toast(
                            "Disabling Windows Voice Clarity conflict & USB idle suspend...".to_string(),
                            false,
                        );
                        let res = fix_whg03p_mic_dropouts(cap_guid.as_deref());
                        MIC_FIX_RUNNING.store(false, Ordering::Release);
                        pending_refresh.store(true, Ordering::Release);
                        match res {
                            Ok(msg) => send_toast(msg, false),
                            Err(e) => send_toast(e, true),
                        }
                    });
            }
            HeadsetCommand::LaunchEqApoConfigurator => {
                if let Some(dir) = self.snap.eq_apo.install_path.clone() {
                    if !dir.join("DeviceSelector.exe").exists()
                        && !dir.join("Configurator.exe").exists()
                    {
                        self.toast(
                            "DLL-only RobX Engine active. Use 'Attach All Devices' to re-hook endpoints.",
                            false,
                        );
                    } else if let Err(e) = launch_eq_apo_configurator(&dir) {
                        self.toast(e, true);
                    } else {
                        self.toast(
                            "Select your playback device / mic in Device Selector, then click OK.",
                            false,
                        );
                    }
                } else {
                    self.toast("Install RobX Audio Engine first.", true);
                }
            }
            HeadsetCommand::OpenSoundControlPanel => {
                use std::os::windows::process::CommandExt;
                const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                if let Err(e) = std::process::Command::new("control")
                    .arg("mmsys.cpl")
                    .creation_flags(CREATE_NO_WINDOW)
                    .spawn()
                {
                    self.toast(format!("Couldn't open Sound panel: {e}"), true);
                }
            }
            HeadsetCommand::OpenWindowsSoundSettings => {
                use std::os::windows::process::CommandExt;
                const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                if let Err(e) = std::process::Command::new("cmd")
                    .args(["/C", "start", "", "ms-settings:sound"])
                    .creation_flags(CREATE_NO_WINDOW)
                    .spawn()
                {
                    self.toast(format!("Couldn't open Sound settings: {e}"), true);
                }
            }
            HeadsetCommand::UninstallBoom3D => {
                self.toast("Removing Boom 3D and Boom Audio driver...", false);
                match uninstall_boom3d_full() {
                    Ok(msg) => {
                        self.refresh_all(false);
                        self.toast(msg, false);
                    }
                    Err(e) => {
                        self.refresh_all(false);
                        self.toast(e, true);
                    }
                }
            }
            HeadsetCommand::Shutdown => {
                self.mic_meter.stop();
                self.sidetone.stop();
            }
        }
    }
}

/// Parses `pnputil /enum-drivers` output and returns published INF names (`oemXX.inf`)
/// belonging to Boom 3D / Global Delight's virtual audio driver (`boomvad.inf`).
#[cfg(test)]
fn parse_boom_driver_infs(enum_output: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut cur_oem: Option<String> = None;
    let mut cur_match = false;
    let flush = |oem: &mut Option<String>, matched: &mut bool, out: &mut Vec<String>| {
        if *matched {
            if let Some(name) = oem.take() {
                if !out.iter().any(|x| x.eq_ignore_ascii_case(&name)) {
                    out.push(name);
                }
            }
        }
        *oem = None;
        *matched = false;
    };

    for raw in enum_output.lines() {
        let line = raw.trim();
        if line.is_empty() {
            flush(&mut cur_oem, &mut cur_match, &mut found);
            continue;
        }
        let lower = line.to_ascii_lowercase();
        if lower.starts_with("published name") {
            flush(&mut cur_oem, &mut cur_match, &mut found);
            if let Some((_, val)) = line.split_once(':') {
                let candidate = val.trim();
                if candidate.to_ascii_lowercase().starts_with("oem")
                    && candidate.to_ascii_lowercase().ends_with(".inf")
                {
                    cur_oem = Some(candidate.to_string());
                }
            }
        } else if lower.contains("boomvad.inf") || lower.contains("global delight") {
            cur_match = true;
        }
    }
    flush(&mut cur_oem, &mut cur_match, &mut found);
    found
}

fn build_boom3d_uninstall_script(steam_marker: &std::path::Path) -> String {
    let marker_ps = steam_marker.display().to_string().replace('\'', "''");
    format!(
        r#"$ErrorActionPreference = 'SilentlyContinue'
# 1. Stop running Boom 3D / Boom Audio processes
Get-Process | Where-Object {{ $_.ProcessName -match '^Boom3D$|^Boom 3D$|^BoomAudio' }} | Stop-Process -Force

# 2. Remove Boom Audio PnP MEDIA device(s)
Get-PnpDevice -Class MEDIA | Where-Object {{ $_.FriendlyName -match 'Boom Audio' -or $_.InstanceId -match 'BOOM|GLOBALDELIGHT' }} | ForEach-Object {{
    & pnputil /remove-device $_.InstanceId | Out-Null
}}

# 3. Delete boomvad.inf / Global Delight driver packages from Windows Driver Store
$drvText = (& pnputil /enum-drivers 2>$null) -join "`n"
$blocks = $drvText -split "(?:\r?\n){{2,}}"
foreach ($blk in $blocks) {{
    if ($blk -match 'boomvad\.inf' -or $blk -match 'Global Delight') {{
        if ($blk -match 'Published Name\s*:\s*(oem\d+\.inf)') {{
            $oem = $Matches[1]
            & pnputil /delete-driver $oem /uninstall /force | Out-Null
        }}
    }}
}}

# 4. Run any standalone Windows uninstaller (skip steam:// entries)
$uninstallRoots = @(
    'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*',
    'HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*',
    'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*'
)
foreach ($entry in (Get-ItemProperty $uninstallRoots | Where-Object {{ $_.DisplayName -match 'Boom\s*3D' }})) {{
    $cmd = if ($entry.QuietUninstallString) {{ $entry.QuietUninstallString }} else {{ $entry.UninstallString }}
    if ($cmd -and $cmd -notmatch 'steam://') {{
        Start-Process -FilePath 'cmd.exe' -ArgumentList '/C', $cmd -Wait -WindowStyle Hidden
    }}
}}

# 5. Remove startup Run entries and scheduled tasks
foreach ($runKey in @('HKCU:\Software\Microsoft\Windows\CurrentVersion\Run', 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Run')) {{
    $props = (Get-ItemProperty $runKey).PSObject.Properties | Where-Object {{ $_.Name -match 'Boom\s*3D|Boom3D' }}
    foreach ($p in $props) {{
        Remove-ItemProperty -Path $runKey -Name $p.Name
    }}
}}
Get-ScheduledTask | Where-Object {{ $_.TaskName -match 'Boom\s*3D|Boom3D' }} | Unregister-ScheduledTask -Confirm:$false

# 6. Delete leftover AppData and ProgramData folders
$leftovers = @(
    (Join-Path $env:LOCALAPPDATA 'Boom 3D'),
    (Join-Path $env:LOCALAPPDATA 'Boom3D'),
    (Join-Path $env:APPDATA 'Boom 3D'),
    (Join-Path $env:APPDATA 'Global Delight'),
    'C:\ProgramData\Boom 3D',
    'C:\ProgramData\BoomLogs'
)
foreach ($dir in $leftovers) {{
    if (Test-Path $dir) {{
        Remove-Item -Path $dir -Recurse -Force
    }}
}}

# 7. Detect Steam manifest if installed via Steam, else clean common Steam folder
$steamAppId = ''
$commonSteamApps = 'C:\Program Files (x86)\Steam\steamapps'
if (Test-Path $commonSteamApps) {{
    Get-ChildItem -Path $commonSteamApps -Filter 'appmanifest_*.acf' | ForEach-Object {{
        $raw = Get-Content $_.FullName -Raw
        if ($raw -match 'Boom 3D' -and $raw -match '"appid"\s+"(\d+)"') {{
            $steamAppId = $Matches[1]
        }}
    }}
}}
if ($steamAppId) {{
    Set-Content -Path '{marker_ps}' -Value $steamAppId -NoNewline
}} else {{
    $steamCommon = Join-Path $commonSteamApps 'common\Boom 3D'
    if (Test-Path $steamCommon) {{
        Remove-Item -Path $steamCommon -Recurse -Force
    }}
}}
exit 0
"#
    )
}

/// Fully removes Boom 3D, its `boomvad.inf` virtual audio driver, startup entries,
/// leftover AppData/ProgramData folders, and triggers Steam uninstall if installed there.
fn uninstall_boom3d_full() -> Result<String, String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let tmp = std::env::temp_dir();
    let script_path = tmp.join("firmx_uninstall_boom3d.ps1");
    let marker_path = tmp.join("firmx_boom3d_steam_appid.txt");
    let _ = std::fs::remove_file(&marker_path);

    let script = build_boom3d_uninstall_script(&marker_path);
    std::fs::write(&script_path, script)
        .map_err(|e| format!("Failed to prepare Boom 3D uninstaller script: {e}"))?;

    let escaped_script = script_path.display().to_string().replace('\'', "''");
    let launcher_cmd = format!(
        "try {{ $p = Start-Process powershell -ArgumentList @('-NoProfile','-ExecutionPolicy','Bypass','-WindowStyle','Hidden','-File','{escaped_script}') -Verb RunAs -Wait -PassThru -ErrorAction Stop; exit $p.ExitCode }} catch {{ exit 1223 }}"
    );

    let status = std::process::Command::new("powershell")
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &launcher_cmd])
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map_err(|e| format!("Couldn't launch Boom 3D uninstaller: {e}"))?;

    let _ = std::fs::remove_file(&script_path);

    let steam_appid = std::fs::read_to_string(&marker_path)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()));
    let _ = std::fs::remove_file(&marker_path);

    if !status.success() {
        return Err(
            "Uninstall cancelled (Administrator permission required to remove Boom Audio driver)."
                .to_string(),
        );
    }

    if let Some(appid) = steam_appid {
        let uri = format!("steam://uninstall/{appid}");
        let _ = std::process::Command::new("cmd")
            .args(["/C", "start", "", &uri])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
        return Ok("Boom 3D driver & files removed. Finish Steam uninstall prompt if shown.".to_string());
    }

    Ok("Boom 3D and Boom Audio driver fully removed.".to_string())
}

// =============================================================================
// WHG03P Microphone Stability Guard (Voice Clarity APO & USB Idle Suspend)
// =============================================================================

/// Read-only registry scan checking the two real OS causes of WHG03P mic cutouts:
/// 1) Windows 11 Voice Clarity (`VocaEffectPack`) attached to the mic endpoint, which
///    aggressively gates wireless mics to pure silence mid-call.
/// 2) Per-device USB idle suspend (`DeviceSelectiveSuspended` / `EnhancedPowerManagementEnabled`
///    / `AllowIdleIrpInD3`) enabled on `USB\VID_292B&PID_F112`.
fn detect_whg03p_mic_health(capture_guid: Option<&str>) -> (bool, bool) {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_LOCAL_MACHINE,
        KEY_READ, REG_DWORD, REG_SZ,
    };

    let mut voca_conflict = false;
    if let Some(raw_id) = capture_guid {
        let ep_guid = extract_endpoint_guid(raw_id);
        if !ep_guid.is_empty() {
            let subkey = format!(
                "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\MMDevices\\Audio\\Capture\\{ep_guid}\\FxProperties"
            );
            let sk: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
            let val_name: Vec<u16> = "{9e6136e0-57ab-4949-b57a-3627be142855},100\0"
                .encode_utf16()
                .collect();
            unsafe {
                let mut hkey: HKEY = null_mut();
                if RegOpenKeyExW(HKEY_LOCAL_MACHINE, sk.as_ptr(), 0, KEY_READ, &mut hkey)
                    == ERROR_SUCCESS
                {
                    let mut vtype = 0u32;
                    let mut buf = [0u8; 512];
                    let mut len = buf.len() as u32;
                    if RegQueryValueExW(
                        hkey,
                        val_name.as_ptr(),
                        null(),
                        &mut vtype,
                        buf.as_mut_ptr(),
                        &mut len,
                    ) == ERROR_SUCCESS
                        && vtype == REG_SZ
                        && len >= 2
                    {
                        let u16s: Vec<u16> = buf[..len as usize]
                            .chunks_exact(2)
                            .map(|c| u16::from_le_bytes([c[0], c[1]]))
                            .collect();
                        let s = String::from_utf16_lossy(&u16s).to_ascii_uppercase();
                        if s.contains("VOCAEFFECTPACK") {
                            voca_conflict = true;
                        }
                    }
                    RegCloseKey(hkey);
                }
            }
        }
    }

    let mut usb_suspend_risk = false;
    let usb_roots = [
        "SYSTEM\\CurrentControlSet\\Enum\\USB\\VID_292B&PID_F112",
        "SYSTEM\\CurrentControlSet\\Enum\\USB\\VID_292B&PID_F112&MI_00",
        "SYSTEM\\CurrentControlSet\\Enum\\USB\\VID_292B&PID_F112&MI_03",
    ];
    let risk_names = [
        "DeviceSelectiveSuspended\0",
        "EnhancedPowerManagementEnabled\0",
        "AllowIdleIrpInD3\0",
    ];
    unsafe {
        for root in usb_roots {
            if usb_suspend_risk {
                break;
            }
            let rk: Vec<u16> = root.encode_utf16().chain(std::iter::once(0)).collect();
            let mut hroot: HKEY = null_mut();
            if RegOpenKeyExW(HKEY_LOCAL_MACHINE, rk.as_ptr(), 0, KEY_READ, &mut hroot)
                != ERROR_SUCCESS
            {
                continue;
            }
            let mut idx = 0u32;
            loop {
                let mut name_buf = [0u16; 256];
                let mut name_len = name_buf.len() as u32;
                let rc = RegEnumKeyExW(
                    hroot,
                    idx,
                    name_buf.as_mut_ptr(),
                    &mut name_len,
                    null(),
                    null_mut(),
                    null_mut(),
                    null_mut(),
                );
                if rc != ERROR_SUCCESS {
                    break;
                }
                idx += 1;
                let inst = String::from_utf16_lossy(&name_buf[..name_len as usize]);
                let dp_sub = format!("{inst}\\Device Parameters");
                let dpk: Vec<u16> = dp_sub.encode_utf16().chain(std::iter::once(0)).collect();
                let mut hdp: HKEY = null_mut();
                if RegOpenKeyExW(hroot, dpk.as_ptr(), 0, KEY_READ, &mut hdp) == ERROR_SUCCESS {
                    for &vn in &risk_names {
                        let vnw: Vec<u16> = vn.encode_utf16().collect();
                        let mut vtype = 0u32;
                        let mut val = 0u32;
                        let mut len = 4u32;
                        if RegQueryValueExW(
                            hdp,
                            vnw.as_ptr(),
                            null(),
                            &mut vtype,
                            (&mut val as *mut u32) as *mut u8,
                            &mut len,
                        ) == ERROR_SUCCESS
                            && vtype == REG_DWORD
                            && val != 0
                        {
                            usb_suspend_risk = true;
                            break;
                        }
                    }
                    RegCloseKey(hdp);
                }
                if usb_suspend_risk {
                    break;
                }
            }
            RegCloseKey(hroot);
        }
    }

    (voca_conflict, usb_suspend_risk)
}

fn build_whg03p_mic_fix_script(capture_guid: Option<&str>) -> String {
    let ep_guid = capture_guid
        .map(extract_endpoint_guid)
        .unwrap_or_default()
        .replace('\'', "''");
    format!(
        r#"$ErrorActionPreference = 'SilentlyContinue'
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class FirmXMicPriv {{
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

function Grant-RegFullControl([string]$subPath) {{
    try {{
        [FirmXMicPriv]::EnableTakeOwnership() | Out-Null
        $admins = New-Object System.Security.Principal.SecurityIdentifier('S-1-5-32-544')
        $key = [Microsoft.Win32.Registry]::LocalMachine.OpenSubKey($subPath, [Microsoft.Win32.RegistryKeyPermissionCheck]::ReadWriteSubTree, [System.Security.AccessControl.RegistryRights]::TakeOwnership)
        if ($key) {{
            $acl = $key.GetAccessControl([System.Security.AccessControl.AccessControlSections]::Owner)
            $acl.SetOwner($admins)
            $key.SetAccessControl($acl)
            $key.Close()
        }}
        $key2 = [Microsoft.Win32.Registry]::LocalMachine.OpenSubKey($subPath, [Microsoft.Win32.RegistryKeyPermissionCheck]::ReadWriteSubTree, [System.Security.AccessControl.RegistryRights]::ChangePermissions)
        if ($key2) {{
            $acl2 = $key2.GetAccessControl()
            $rule = New-Object System.Security.AccessControl.RegistryAccessRule($admins, [System.Security.AccessControl.RegistryRights]::FullControl, [System.Security.AccessControl.InheritanceFlags]::ContainerInherit, [System.Security.AccessControl.PropagationFlags]::None, [System.Security.AccessControl.AccessControlType]::Allow)
            $acl2.SetAccessRule($rule)
            $key2.SetAccessControl($acl2)
            $key2.Close()
        }}
    }} catch {{}}
}}

# 1. Disable per-device USB Idle / Selective Suspend on all WHG03P VID_292B&PID_F112 interfaces
$usbBases = @(
    'SYSTEM\CurrentControlSet\Enum\USB\VID_292B&PID_F112',
    'SYSTEM\CurrentControlSet\Enum\USB\VID_292B&PID_F112&MI_00',
    'SYSTEM\CurrentControlSet\Enum\USB\VID_292B&PID_F112&MI_03'
)
foreach ($b in $usbBases) {{
    $fullBase = "HKLM:\$b"
    if (Test-Path $fullBase) {{
        Get-ChildItem $fullBase | ForEach-Object {{
            $dpRel = "$b\$($_.PSChildName)\Device Parameters"
            $dp = "HKLM:\$dpRel"
            if (Test-Path $dp) {{
                Grant-RegFullControl $dpRel
                Set-ItemProperty -Path $dp -Name 'DeviceSelectiveSuspended' -Type DWord -Value 0 -Force
                Set-ItemProperty -Path $dp -Name 'EnhancedPowerManagementEnabled' -Type DWord -Value 0 -Force
                Set-ItemProperty -Path $dp -Name 'AllowIdleIrpInD3' -Type DWord -Value 0 -Force
                Set-ItemProperty -Path $dp -Name 'SelectiveSuspendOn' -Type DWord -Value 0 -Force
                Set-ItemProperty -Path $dp -Name 'SelectiveSuspendEnabled' -Type Binary -Value ([byte[]](0)) -Force
            }}
        }}
    }}
}}

# 2. Remove Windows 11 Voice Clarity (VocaEffectPack) conflict from WHG03P mic FxProperties
#    WITHOUT removing Equalizer APO ({{d04e05a6-...}},5) so RobX Mic Studio keeps working!
$vocaVal = '{{9e6136e0-57ab-4949-b57a-3627be142855}},100'
$capRoot = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\Capture'
$targets = @()
if ('{ep_guid}' -ne '') {{ $targets += '{ep_guid}' }}
if (Test-Path $capRoot) {{
    Get-ChildItem $capRoot | ForEach-Object {{
        $p = Get-ItemProperty "$($_.PSPath)\Properties"
        $devName = $p.'{{b3f8fa53-0004-438e-9003-51a46e139bfc}},6'
        if ($devName -match 'WHG03|Studio Pro' -and $targets -notcontains $_.PSChildName) {{
            $targets += $_.PSChildName
        }}
    }}
}}

foreach ($g in $targets) {{
    $rel = "SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\Capture\$g\FxProperties"
    $full = "HKLM:\$rel"
    if (Test-Path $full) {{
        $cur = (Get-ItemProperty -Path $full -Name $vocaVal).$vocaVal
        if ($cur -and ($cur -match 'VocaEffectPack')) {{
            Grant-RegFullControl $rel
            Remove-ItemProperty -Path $full -Name $vocaVal -Force
        }}
    }}
}}

# 3. Restart Windows Audio service cleanly so changes take effect immediately
Restart-Service -Name 'Audiosrv' -Force -ErrorAction SilentlyContinue
Start-Sleep -Milliseconds 700
exit 0
"#
    )
}

fn fix_whg03p_mic_dropouts(capture_guid: Option<&str>) -> Result<String, String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let tmp = std::env::temp_dir();
    let script_path = tmp.join("firmx_fix_whg03p_mic.ps1");
    let script = build_whg03p_mic_fix_script(capture_guid);
    std::fs::write(&script_path, script)
        .map_err(|e| format!("Failed to prepare mic fix script: {e}"))?;

    let escaped = script_path.display().to_string().replace('\'', "''");
    let launcher_cmd = format!(
        "try {{ $p = Start-Process powershell -ArgumentList @('-NoProfile','-ExecutionPolicy','Bypass','-WindowStyle','Hidden','-File','{escaped}') -Verb RunAs -Wait -PassThru -ErrorAction Stop; exit $p.ExitCode }} catch {{ exit 1223 }}"
    );
    let status = std::process::Command::new("powershell")
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &launcher_cmd])
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map_err(|e| format!("Couldn't launch mic stability fix: {e}"))?;
    let _ = std::fs::remove_file(&script_path);

    if !status.success() {
        return Err(
            "Mic stability fix cancelled (Administrator permission required).".to_string(),
        );
    }
    Ok(
        "Disabled Voice Clarity conflict & USB idle suspend on WHG03P. Replug dongle once for full USB effect."
            .to_string(),
    )
}

// =============================================================================
// Passive USB/HID & Bluetooth PnP probes for Studio Pro WHG03P (Tri-Mode)
// =============================================================================

#[repr(C)]
#[derive(Clone, Copy)]
struct DevPropKey {
    fmtid: windows_sys::core::GUID,
    pid: u32,
}

#[link(name = "setupapi")]
extern "system" {
    fn SetupDiGetDevicePropertyW(
        device_info_set: isize,
        device_info_data: *const windows_sys::Win32::Devices::DeviceAndDriverInstallation::SP_DEVINFO_DATA,
        property_key: *const DevPropKey,
        property_type: *mut u32,
        property_buffer: *mut u8,
        property_buffer_size: u32,
        required_size: *mut u32,
        flags: u32,
    ) -> i32;
}

const DEVPKEY_FRIENDLY_NAME: DevPropKey = DevPropKey {
    fmtid: windows_sys::core::GUID::from_u128(0xA45C254E_DF1C_4EFD_8020_67D146A850E0),
    pid: 14,
};
const DEVPKEY_CONTAINER_ID: DevPropKey = DevPropKey {
    fmtid: windows_sys::core::GUID::from_u128(0x8C7ED206_3F8A_4827_B3AB_AE9E1FAEFC6C),
    pid: 2,
};
const DEVPKEY_BLUETOOTH_BATTERY: DevPropKey = DevPropKey {
    fmtid: windows_sys::core::GUID::from_u128(0x104EA319_6EE2_4701_BD47_8DDBF425BBE5),
    pid: 2,
};
/// `DEVPKEY_Device_IsConnected` (`DEVPROP_TYPE_BOOLEAN`: 0xFF = connected, 0x00 = disconnected).
const DEVPKEY_DEVICE_IS_CONNECTED: DevPropKey = DevPropKey {
    fmtid: windows_sys::core::GUID::from_u128(0x83DA6326_97A6_4088_9453_A1923F573B29),
    pid: 15,
};

unsafe fn read_devprop_bool(
    dev_info: isize,
    dev_data: &windows_sys::Win32::Devices::DeviceAndDriverInstallation::SP_DEVINFO_DATA,
    key: &DevPropKey,
) -> Option<bool> {
    let mut prop_type = 0u32;
    let mut val = 0u8;
    let mut req = 0u32;
    let ok = SetupDiGetDevicePropertyW(
        dev_info,
        dev_data,
        key,
        &mut prop_type,
        &mut val,
        1,
        &mut req,
        0,
    );
    if ok != 0 && req == 1 {
        Some(val != 0)
    } else {
        None
    }
}

unsafe fn read_devprop_guid(
    dev_info: isize,
    dev_data: &windows_sys::Win32::Devices::DeviceAndDriverInstallation::SP_DEVINFO_DATA,
    key: &DevPropKey,
) -> Option<[u8; 16]> {
    let mut prop_type = 0u32;
    let mut buf = [0u8; 16];
    let mut req = 0u32;
    let ok = SetupDiGetDevicePropertyW(
        dev_info,
        dev_data,
        key,
        &mut prop_type,
        buf.as_mut_ptr(),
        buf.len() as u32,
        &mut req,
        0,
    );
    if ok != 0 && req == 16 {
        Some(buf)
    } else {
        None
    }
}

unsafe fn read_devprop_string(
    dev_info: isize,
    dev_data: &windows_sys::Win32::Devices::DeviceAndDriverInstallation::SP_DEVINFO_DATA,
    key: &DevPropKey,
) -> Option<String> {
    let mut prop_type = 0u32;
    let mut buf = [0u16; 256];
    let mut req = 0u32;
    let ok = SetupDiGetDevicePropertyW(
        dev_info,
        dev_data,
        key,
        &mut prop_type,
        buf.as_mut_ptr() as *mut u8,
        (buf.len() * 2) as u32,
        &mut req,
        0,
    );
    if ok != 0 && req >= 2 {
        let count = (req as usize / 2).min(buf.len());
        let nul = buf[..count].iter().position(|&c| c == 0).unwrap_or(count);
        let s = String::from_utf16_lossy(&buf[..nul]).trim().to_string();
        if !s.is_empty() {
            return Some(s);
        }
    }
    None
}

struct HidProbeResult {
    wired_present: bool,
    dongle_present: bool,
    headset_fw: Option<String>,
    dongle_fw: Option<String>,
    wired_container: Option<[u8; 16]>,
    dongle_container: Option<[u8; 16]>,
    product_name: Option<String>,
}

fn probe_whg03p_hid() -> HidProbeResult {
    use core::ffi::c_void;
    use std::mem::{size_of, zeroed};
    use std::ptr::{null, null_mut};
    use windows_sys::core::GUID;
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
        SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW,
        SetupDiGetDeviceInterfaceDetailW, DIGCF_DEVICEINTERFACE, DIGCF_PRESENT,
        SP_DEVICE_INTERFACE_DATA, SP_DEVINFO_DATA,
    };
    use windows_sys::Win32::Devices::HumanInterfaceDevice::{
        HidD_GetAttributes, HidD_GetHidGuid, HidD_GetProductString, HidD_GetSerialNumberString,
        HIDD_ATTRIBUTES,
    };
    use windows_sys::Win32::Foundation::{CloseHandle, FALSE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };

    let mut res = HidProbeResult {
        wired_present: false,
        dongle_present: false,
        headset_fw: None,
        dongle_fw: None,
        wired_container: None,
        dongle_container: None,
        product_name: None,
    };

    unsafe {
        let mut guid: GUID = zeroed();
        HidD_GetHidGuid(&mut guid);
        let dev_info = SetupDiGetClassDevsW(
            &guid,
            null(),
            null_mut(),
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        );
        if dev_info == INVALID_HANDLE_VALUE as isize || dev_info == 0 {
            return res;
        }
        let target_vid = format!("vid_{VID_WHG03P:04x}");
        let target_pid = format!("pid_{PID_WHG03P:04x}");
        let mut idx = 0u32;
        loop {
            let mut iface: SP_DEVICE_INTERFACE_DATA = zeroed();
            iface.cbSize = size_of::<SP_DEVICE_INTERFACE_DATA>() as u32;
            if SetupDiEnumDeviceInterfaces(dev_info, null(), &guid, idx, &mut iface) == FALSE {
                break;
            }
            idx += 1;
            let mut req_size = 0u32;
            SetupDiGetDeviceInterfaceDetailW(
                dev_info,
                &iface,
                null_mut(),
                0,
                &mut req_size,
                null_mut(),
            );
            if req_size <= 4 {
                continue;
            }
            let mut buf = vec![0u8; req_size as usize];
            let cb_size: u32 = if size_of::<usize>() == 8 { 8 } else { 6 };
            buf[..4].copy_from_slice(&cb_size.to_ne_bytes());
            let mut dev_data: SP_DEVINFO_DATA = zeroed();
            dev_data.cbSize = size_of::<SP_DEVINFO_DATA>() as u32;
            if SetupDiGetDeviceInterfaceDetailW(
                dev_info,
                &iface,
                buf.as_mut_ptr() as *mut _,
                req_size,
                null_mut(),
                &mut dev_data,
            ) == FALSE
            {
                continue;
            }
            let wide_slice = std::slice::from_raw_parts(
                buf.as_ptr().add(4) as *const u16,
                (req_size as usize - 4) / 2,
            );
            let nul_pos = wide_slice.iter().position(|&c| c == 0).unwrap_or(wide_slice.len());
            let path = String::from_utf16_lossy(&wide_slice[..nul_pos]);
            let low = path.to_ascii_lowercase();
            if !low.contains(&target_vid) || !low.contains(&target_pid) {
                continue;
            }
            let container = read_devprop_guid(dev_info, &dev_data, &DEVPKEY_CONTAINER_ID);
            let wide_z: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
            let h = CreateFileW(
                wide_z.as_ptr(),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                null(),
                OPEN_EXISTING,
                0,
                null_mut(),
            );
            if h != INVALID_HANDLE_VALUE && !h.is_null() {
                let mut attrs: HIDD_ATTRIBUTES = zeroed();
                attrs.Size = size_of::<HIDD_ATTRIBUTES>() as u32;
                let ver = if HidD_GetAttributes(h, &mut attrs) != 0 {
                    attrs.VersionNumber
                } else {
                    0
                };
                let mut ser_buf = [0u16; 128];
                let serial = if HidD_GetSerialNumberString(
                    h,
                    ser_buf.as_mut_ptr() as *mut c_void,
                    (ser_buf.len() * 2) as u32,
                ) != 0
                {
                    let len = ser_buf.iter().position(|&c| c == 0).unwrap_or(ser_buf.len());
                    String::from_utf16_lossy(&ser_buf[..len]).trim().to_string()
                } else {
                    String::new()
                };
                if res.product_name.is_none() {
                    let mut prod_buf = [0u16; 128];
                    if HidD_GetProductString(
                        h,
                        prod_buf.as_mut_ptr() as *mut c_void,
                        (prod_buf.len() * 2) as u32,
                    ) != 0
                    {
                        let len = prod_buf.iter().position(|&c| c == 0).unwrap_or(prod_buf.len());
                        let s = String::from_utf16_lossy(&prod_buf[..len]).trim().to_string();
                        if !s.is_empty() {
                            res.product_name = Some(s);
                        }
                    }
                }
                CloseHandle(h);

                let fw_str = if ver != 0 {
                    Some(format!("v{:02X}.{:02X}", (ver >> 8) & 0xFF, ver & 0xFF))
                } else {
                    None
                };
                let is_wired = ver == VER_WHG03P_WIRED
                    || serial == "20240515"
                    || (ver != VER_WHG03P_DONGLE && !serial.to_ascii_uppercase().contains("WHG03"));
                if is_wired {
                    res.wired_present = true;
                    if res.headset_fw.is_none() {
                        res.headset_fw = fw_str;
                    }
                    if res.wired_container.is_none() {
                        res.wired_container = container;
                    }
                } else {
                    res.dongle_present = true;
                    if res.dongle_fw.is_none() {
                        res.dongle_fw = fw_str;
                    }
                    if res.dongle_container.is_none() {
                        res.dongle_container = container;
                    }
                }
            }
        }
        SetupDiDestroyDeviceInfoList(dev_info);
    }
    res
}

#[derive(Debug, Clone, Copy, Default)]
struct Whg03pLinkSignals {
    wired_present: bool,
    dongle_present: bool,
    bt_audio_active: bool,
    bt_pnp_connected: bool,
    dongle_is_default: bool,
    bt_a2dp_is_default: bool,
    user_target_is_dongle: bool,
    user_target_is_bt: bool,
    dongle_audio_playing: bool,
    bt_audio_playing: bool,
}

/// Resolves the active physical WHG03P tri-mode link.
/// Priority:
/// 1) Wired USB-C plugged in -> WiredUsb (audio + charging).
/// 2) Active Bluetooth Stereo A2DP endpoint -> Bluetooth (ALWAYS wins when BT is Windows default
///    or selected by the user; snaps immediately back to 2.4GHz if BT is NOT default/selected
///    and Windows already switched default to 2.4GHz, user picked 2.4GHz, or 2.4GHz is playing).
/// 3) 2.4GHz USB dongle present -> Wireless24G (ignores stale ~15s Bluetooth HCI timeout).
/// 4) Fallback to raw BT PnP connected only if no dongle is present.
fn resolve_whg03p_link_mode(s: Whg03pLinkSignals) -> HeadsetLinkMode {
    if s.wired_present {
        return HeadsetLinkMode::WiredUsb;
    }
    if s.bt_audio_active {
        if s.bt_a2dp_is_default || s.user_target_is_bt {
            return HeadsetLinkMode::Bluetooth;
        }
        if s.dongle_present
            && (s.dongle_is_default
                || s.user_target_is_dongle
                || (s.dongle_audio_playing && !s.bt_audio_playing))
        {
            return HeadsetLinkMode::Wireless24G;
        }
        return HeadsetLinkMode::Bluetooth;
    }
    if s.dongle_present {
        HeadsetLinkMode::Wireless24G
    } else if s.bt_pnp_connected {
        HeadsetLinkMode::Bluetooth
    } else {
        HeadsetLinkMode::Disconnected
    }
}

struct BluetoothProbeResult {
    connected: bool,
    battery_pct: Option<u8>,
    container: Option<[u8; 16]>,
}

/// Reads live Windows Bluetooth connection state (`DEVPKEY_Device_IsConnected`),
/// Hands-Free AG battery (`DEVPKEY_Bluetooth_Battery`), and ContainerId for a
/// Studio Pro WHG03P over pure Win32 SetupAPI.
/// Note: Windows stores `DEVPKEY_Bluetooth_Battery` on the `{0000111E}` Hands-Free AG
/// child service node whose own `DEVPKEY_Device_IsConnected` can read `False` even
/// while the headset is actively connected over Bluetooth. Callers gate displaying
/// `battery_pct` on `link_mode == HeadsetLinkMode::Bluetooth` (active BT audio endpoint).
fn probe_whg03p_bluetooth() -> BluetoothProbeResult {
    use std::mem::{size_of, zeroed};
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
        SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo, SetupDiGetClassDevsW,
        DIGCF_ALLCLASSES, DIGCF_PRESENT, SP_DEVINFO_DATA,
    };
    use windows_sys::Win32::Foundation::{FALSE, INVALID_HANDLE_VALUE};

    let mut res = BluetoothProbeResult {
        connected: false,
        battery_pct: None,
        container: None,
    };

    unsafe {
        let enumerator: Vec<u16> = "BTHENUM\0".encode_utf16().collect();
        let dev_info = SetupDiGetClassDevsW(
            null(),
            enumerator.as_ptr(),
            null_mut(),
            DIGCF_ALLCLASSES | DIGCF_PRESENT,
        );
        if dev_info == INVALID_HANDLE_VALUE as isize || dev_info == 0 {
            return res;
        }
        // Collect matching container + battery across sibling BTHENUM service nodes.
        let mut candidates: Vec<(Option<[u8; 16]>, Option<u8>, bool)> = Vec::new();
        let mut idx = 0u32;
        loop {
            let mut dev_data: SP_DEVINFO_DATA = zeroed();
            dev_data.cbSize = size_of::<SP_DEVINFO_DATA>() as u32;
            if SetupDiEnumDeviceInfo(dev_info, idx, &mut dev_data) == FALSE {
                break;
            }
            idx += 1;
            let name = read_devprop_string(dev_info, &dev_data, &DEVPKEY_FRIENDLY_NAME);
            let cid = read_devprop_guid(dev_info, &dev_data, &DEVPKEY_CONTAINER_ID);
            let is_conn =
                read_devprop_bool(dev_info, &dev_data, &DEVPKEY_DEVICE_IS_CONNECTED).unwrap_or(false);
            let mut prop_type = 0u32;
            let mut bat_byte = 0u8;
            let mut req = 0u32;
            let ok = SetupDiGetDevicePropertyW(
                dev_info,
                &dev_data,
                &DEVPKEY_BLUETOOTH_BATTERY,
                &mut prop_type,
                &mut bat_byte,
                1,
                &mut req,
                0,
            );
            let bat = if ok != 0 && req == 1 && bat_byte <= 100 {
                Some(bat_byte)
            } else {
                None
            };

            let name_matches = name
                .as_deref()
                .map(|n| {
                    let u = n.to_ascii_uppercase();
                    u.contains("WHG03") || u.contains("STUDIO PRO")
                })
                .unwrap_or(false);
            if name_matches {
                if res.container.is_none() {
                    res.container = cid;
                }
                if is_conn {
                    res.connected = true;
                }
                if bat.is_some() {
                    res.battery_pct = bat;
                }
            } else if cid.is_some() && (bat.is_some() || is_conn) {
                candidates.push((cid, bat, is_conn));
            }
        }
        // Fallback: check any sibling BTHENUM service node sharing the same ContainerId
        if let Some(target_cid) = res.container {
            for (cid, bat, is_conn) in candidates {
                if cid == Some(target_cid) {
                    if is_conn {
                        res.connected = true;
                    }
                    if res.battery_pct.is_none() && bat.is_some() {
                        res.battery_pct = bat;
                    }
                }
            }
        }
        SetupDiDestroyDeviceInfoList(dev_info);
    }
    res
}

// =============================================================================
// Minimal pure-Rust Core Audio COM bindings (zero external dependencies)
// =============================================================================

mod core_audio {
    use core::ffi::c_void;
    use std::ptr::{null, null_mut};
    use windows_sys::core::GUID;
    use windows_sys::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
        COINIT_MULTITHREADED,
    };

    #[link(name = "ole32")]
    extern "system" {
        fn PropVariantClear(pvar: *mut PROPVARIANT) -> i32;
    }

    pub const E_RENDER: i32 = 0;
    pub const E_CAPTURE: i32 = 1;
    pub const DEVICE_STATE_ACTIVE: u32 = 1;
    pub const E_CONSOLE: i32 = 0;
    pub const E_MULTIMEDIA: i32 = 1;
    pub const E_COMMUNICATIONS: i32 = 2;

    const CLSID_MM_DEVICE_ENUMERATOR: GUID = GUID::from_u128(0xBCDE0395_E52F_467C_8E3D_C4579291692E);
    const IID_IMM_DEVICE_ENUMERATOR: GUID = GUID::from_u128(0xA95664D2_9614_4F35_A746_DE8DB63617E6);
    const IID_IUNKNOWN: GUID = GUID::from_u128(0x00000000_0000_0000_C000_000000000046);
    const IID_IMM_NOTIFICATION_CLIENT: GUID = GUID::from_u128(0x7991EEC9_7E89_4D85_8390_6C703CEC60C0);
    const IID_IAUDIO_ENDPOINT_VOLUME: GUID = GUID::from_u128(0x5CDF2C82_841E_4546_9722_0CF74078229A);
    const IID_IAUDIO_METER_INFO: GUID = GUID::from_u128(0xC02216F6_8C67_4B5B_9D00_D008E73E0064);
    pub const IID_IAUDIO_CLIENT: GUID = GUID::from_u128(0x1CB9AD4C_DBFA_4C32_B178_C2F568A703B2);
    pub const IID_IAUDIO_CAPTURE_CLIENT: GUID = GUID::from_u128(0xC8ADBD64_E71E_48A0_A4DE_185C395CD317);
    pub const IID_IAUDIO_RENDER_CLIENT: GUID = GUID::from_u128(0xF294ACFC_3146_4483_A7BF_ADDCA7C260E2);
    const CLSID_POLICY_CONFIG: GUID = GUID::from_u128(0x870AF99C_171D_4F9E_AF0D_E63DF40C2BC9);
    const IID_POLICY_CONFIG: GUID = GUID::from_u128(0xF8679F50_850A_41CF_9C72_430F290290C8);
    const IID_IAUDIO_SESSION_MANAGER2: GUID = GUID::from_u128(0x77AA99A0_1BD6_484F_8BC7_2C654C9A9B6F);
    const IID_IAUDIO_SESSION_CONTROL2: GUID = GUID::from_u128(0xBFB7FF88_7239_4FC9_8FA2_07C950BE9C6D);
    const IID_ISIMPLE_AUDIO_VOLUME: GUID = GUID::from_u128(0x87CE5498_68D6_44E5_9215_6DA47EF883D8);

    const PKEY_DEVICE_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0xA45C254E_DF1C_4EFD_8020_67D146A850E0),
        pid: 14,
    };
    const PKEY_DEVICE_CONTAINER_ID: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0x8C7ED206_3F8A_4827_B3AB_AE9E1FAEFC6C),
        pid: 2,
    };

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct PROPERTYKEY {
        pub fmtid: GUID,
        pub pid: u32,
    }

    #[repr(C)]
    pub struct PROPVARIANT {
        pub vt: u16,
        pub r1: u16,
        pub r2: u16,
        pub r3: u16,
        pub p1: *mut c_void,
        pub p2: *mut c_void,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct WAVEFORMATEX {
        pub w_format_tag: u16,
        pub n_channels: u16,
        pub n_samples_per_sec: u32,
        pub n_avg_bytes_per_sec: u32,
        pub n_block_align: u16,
        pub w_bits_per_sample: u16,
        pub cb_size: u16,
    }

    #[repr(C)]
    pub struct ComObj {
        pub vtbl: *const *const c_void,
    }

    pub struct ComPtr(pub *mut ComObj);

    impl ComPtr {
        pub unsafe fn from_raw(p: *mut c_void) -> Option<Self> {
            if p.is_null() {
                None
            } else {
                Some(Self(p as *mut ComObj))
            }
        }
        pub unsafe fn method(&self, idx: usize) -> *const c_void {
            *(*self.0).vtbl.add(idx)
        }
    }

    impl Drop for ComPtr {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    type ReleaseFn = unsafe extern "system" fn(*mut c_void) -> u32;
                    let f: ReleaseFn = std::mem::transmute(self.method(2));
                    f(self.0 as *mut c_void);
                }
                self.0 = null_mut();
            }
        }
    }

    pub struct ComGuard(bool);

    impl ComGuard {
        pub fn init() -> Self {
            let hr = unsafe { CoInitializeEx(null(), COINIT_MULTITHREADED as u32) };
            // S_OK (0) or S_FALSE (1) means we must balance with CoUninitialize.
            Self(hr == 0 || hr == 1)
        }
    }

    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.0 {
                unsafe {
                    CoUninitialize();
                }
            }
        }
    }

    pub struct EndpointInfo {
        pub id: String,
        pub name: String,
        pub mode: super::HeadsetLinkMode,
        pub is_whg03p: bool,
        pub is_hands_free: bool,
        pub vol_scalar: f32,
        pub vol_db: f32,
        pub muted: bool,
        pub is_default: bool,
        pub sample_rate_hz: u32,
        pub channels: u16,
        pub bits_per_sample: u16,
        pub has_ms_home_theater_apo: bool,
    }

    pub struct Whg03pAudioProbe {
        pub renders: Vec<EndpointInfo>,
        pub captures: Vec<EndpointInfo>,
        pub all_renders: Vec<EndpointInfo>,
        pub all_captures: Vec<EndpointInfo>,
        pub has_wired_endpoint: bool,
        pub has_dongle_endpoint: bool,
        pub has_bt_endpoint: bool,
        pub dongle_is_default: bool,
        pub bt_a2dp_is_default: bool,
        pub dongle_render_id: Option<String>,
        pub bt_render_id: Option<String>,
        pub dongle_peak: f32,
        pub bt_a2dp_peak: f32,
        pub boom_audio_present: bool,
    }

    impl Whg03pAudioProbe {
        pub fn pick_render(&self, preferred: super::HeadsetLinkMode) -> Option<EndpointInfo> {
            let mut best: Option<&EndpointInfo> = None;
            let mut best_score = i32::MIN;
            for ep in &self.renders {
                let mut score = 0i32;
                if ep.mode == preferred {
                    score += 100;
                }
                if !ep.is_hands_free {
                    score += 40;
                }
                if ep.is_default {
                    score += 15;
                }
                if score > best_score {
                    best_score = score;
                    best = Some(ep);
                }
            }
            best.map(clone_ep)
        }

        pub fn pick_capture(&self, preferred: super::HeadsetLinkMode) -> Option<EndpointInfo> {
            let mut best: Option<&EndpointInfo> = None;
            let mut best_score = i32::MIN;
            for ep in &self.captures {
                let mut score = 0i32;
                if ep.mode == preferred {
                    score += 100;
                }
                if ep.is_default {
                    score += 15;
                }
                if score > best_score {
                    best_score = score;
                    best = Some(ep);
                }
            }
            best.map(clone_ep)
        }

        pub fn find_render_by_id(&self, id: &str) -> Option<EndpointInfo> {
            self.all_renders.iter().find(|e| e.id == id).map(clone_ep)
        }

        pub fn find_capture_by_id(&self, id: &str) -> Option<EndpointInfo> {
            self.all_captures.iter().find(|e| e.id == id).map(clone_ep)
        }

        pub fn pick_default_render(&self) -> Option<EndpointInfo> {
            self.all_renders
                .iter()
                .find(|e| e.is_default)
                .or_else(|| self.all_renders.first())
                .map(clone_ep)
        }

        pub fn pick_default_capture(&self) -> Option<EndpointInfo> {
            self.all_captures
                .iter()
                .find(|e| e.is_default)
                .or_else(|| self.all_captures.first())
                .map(clone_ep)
        }
    }

    fn clone_ep(e: &EndpointInfo) -> EndpointInfo {
        EndpointInfo {
            id: e.id.clone(),
            name: e.name.clone(),
            mode: e.mode,
            is_whg03p: e.is_whg03p,
            is_hands_free: e.is_hands_free,
            vol_scalar: e.vol_scalar,
            vol_db: e.vol_db,
            muted: e.muted,
            is_default: e.is_default,
            sample_rate_hz: e.sample_rate_hz,
            channels: e.channels,
            bits_per_sample: e.bits_per_sample,
            has_ms_home_theater_apo: e.has_ms_home_theater_apo,
        }
    }

    pub unsafe fn create_enumerator() -> Option<ComPtr> {
        let mut raw: *mut c_void = null_mut();
        let hr = CoCreateInstance(
            &CLSID_MM_DEVICE_ENUMERATOR,
            null_mut(),
            CLSCTX_ALL,
            &IID_IMM_DEVICE_ENUMERATOR,
            &mut raw,
        );
        if hr == 0 {
            ComPtr::from_raw(raw)
        } else {
            None
        }
    }

    // Minimal COM IMMNotificationClient so Windows pushes endpoint state / default-device
    // transitions directly to HeadsetWorker within milliseconds.
    #[repr(C)]
    struct NotificationClientObj {
        vtbl: *const NotificationClientVtbl,
        ref_count: std::sync::atomic::AtomicU32,
        pending_refresh: std::sync::Arc<std::sync::atomic::AtomicBool>,
        wake_tx: std::sync::mpsc::Sender<super::HeadsetCommand>,
    }

    #[repr(C)]
    struct NotificationClientVtbl {
        query_interface: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32,
        add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
        release: unsafe extern "system" fn(*mut c_void) -> u32,
        on_device_state_changed: unsafe extern "system" fn(*mut c_void, *const u16, u32) -> i32,
        on_device_added: unsafe extern "system" fn(*mut c_void, *const u16) -> i32,
        on_device_removed: unsafe extern "system" fn(*mut c_void, *const u16) -> i32,
        on_default_device_changed: unsafe extern "system" fn(*mut c_void, i32, i32, *const u16) -> i32,
        on_property_value_changed: unsafe extern "system" fn(*mut c_void, *const u16, PROPERTYKEY) -> i32,
    }

    fn guid_eq(a: &GUID, b: &GUID) -> bool {
        a.data1 == b.data1 && a.data2 == b.data2 && a.data3 == b.data3 && a.data4 == b.data4
    }

    unsafe fn trigger_notify(this: *mut c_void) {
        if this.is_null() {
            return;
        }
        let obj = &*(this as *const NotificationClientObj);
        if !obj
            .pending_refresh
            .swap(true, std::sync::atomic::Ordering::AcqRel)
        {
            let _ = obj.wake_tx.send(super::HeadsetCommand::WakeRefresh);
        }
    }

    unsafe extern "system" fn nc_query_interface(
        this: *mut c_void,
        riid: *const GUID,
        ppv: *mut *mut c_void,
    ) -> i32 {
        if ppv.is_null() {
            return 0x8000_4003u32 as i32; // E_POINTER
        }
        if !riid.is_null()
            && (guid_eq(&*riid, &IID_IUNKNOWN) || guid_eq(&*riid, &IID_IMM_NOTIFICATION_CLIENT))
        {
            *ppv = this;
            nc_add_ref(this);
            0 // S_OK
        } else {
            *ppv = null_mut();
            0x8000_4002u32 as i32 // E_NOINTERFACE
        }
    }

    unsafe extern "system" fn nc_add_ref(this: *mut c_void) -> u32 {
        let obj = &*(this as *const NotificationClientObj);
        obj.ref_count
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            .saturating_add(1)
    }

    unsafe extern "system" fn nc_release(this: *mut c_void) -> u32 {
        let obj = &*(this as *const NotificationClientObj);
        let prev = obj
            .ref_count
            .fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
        let next = prev.saturating_sub(1);
        if next == 0 {
            drop(Box::from_raw(this as *mut NotificationClientObj));
        }
        next
    }

    unsafe extern "system" fn nc_on_device_state_changed(
        this: *mut c_void,
        _pwstr_device_id: *const u16,
        _dw_new_state: u32,
    ) -> i32 {
        trigger_notify(this);
        0
    }

    unsafe extern "system" fn nc_on_device_added(
        this: *mut c_void,
        _pwstr_device_id: *const u16,
    ) -> i32 {
        trigger_notify(this);
        0
    }

    unsafe extern "system" fn nc_on_device_removed(
        this: *mut c_void,
        _pwstr_device_id: *const u16,
    ) -> i32 {
        trigger_notify(this);
        0
    }

    unsafe extern "system" fn nc_on_default_device_changed(
        this: *mut c_void,
        _flow: i32,
        _role: i32,
        _pwstr_default_device_id: *const u16,
    ) -> i32 {
        trigger_notify(this);
        0
    }

    unsafe extern "system" fn nc_on_property_value_changed(
        _this: *mut c_void,
        _pwstr_device_id: *const u16,
        _key: PROPERTYKEY,
    ) -> i32 {
        0
    }

    static NOTIFICATION_CLIENT_VTBL: NotificationClientVtbl = NotificationClientVtbl {
        query_interface: nc_query_interface,
        add_ref: nc_add_ref,
        release: nc_release,
        on_device_state_changed: nc_on_device_state_changed,
        on_device_added: nc_on_device_added,
        on_device_removed: nc_on_device_removed,
        on_default_device_changed: nc_on_default_device_changed,
        on_property_value_changed: nc_on_property_value_changed,
    };

    pub struct AudioEndpointNotifierGuard {
        enumerator: ComPtr,
        client: *mut c_void,
    }

    impl AudioEndpointNotifierGuard {
        pub fn register(
            pending_refresh: std::sync::Arc<std::sync::atomic::AtomicBool>,
            wake_tx: std::sync::mpsc::Sender<super::HeadsetCommand>,
        ) -> Option<Self> {
            unsafe {
                let en = create_enumerator()?;
                let obj = Box::new(NotificationClientObj {
                    vtbl: &NOTIFICATION_CLIENT_VTBL,
                    ref_count: std::sync::atomic::AtomicU32::new(1),
                    pending_refresh,
                    wake_tx,
                });
                let raw = Box::into_raw(obj) as *mut c_void;
                type RegFn = unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32;
                let reg: RegFn = std::mem::transmute(en.method(6));
                if reg(en.0 as *mut c_void, raw) == 0 {
                    Some(Self {
                        enumerator: en,
                        client: raw,
                    })
                } else {
                    nc_release(raw);
                    None
                }
            }
        }
    }

    impl Drop for AudioEndpointNotifierGuard {
        fn drop(&mut self) {
            if !self.client.is_null() {
                unsafe {
                    type UnregFn = unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32;
                    let unreg: UnregFn = std::mem::transmute(self.enumerator.method(7));
                    let _ = unreg(self.enumerator.0 as *mut c_void, self.client);
                    nc_release(self.client);
                }
                self.client = null_mut();
            }
        }
    }

    unsafe fn get_default_id(en: &ComPtr, flow: i32) -> Option<String> {
        type GetDefaultFn =
            unsafe extern "system" fn(*mut c_void, i32, i32, *mut *mut c_void) -> i32;
        let f: GetDefaultFn = std::mem::transmute(en.method(4));
        let mut dev_raw: *mut c_void = null_mut();
        if f(en.0 as *mut c_void, flow, E_MULTIMEDIA, &mut dev_raw) != 0 {
            return None;
        }
        let dev = ComPtr::from_raw(dev_raw)?;
        get_device_id(&dev)
    }

    pub unsafe fn get_device_by_id(en: &ComPtr, id: &str) -> Option<ComPtr> {
        type GetDeviceFn = unsafe extern "system" fn(*mut c_void, *const u16, *mut *mut c_void) -> i32;
        let f: GetDeviceFn = std::mem::transmute(en.method(5));
        let w: Vec<u16> = id.encode_utf16().chain(std::iter::once(0)).collect();
        let mut raw: *mut c_void = null_mut();
        if f(en.0 as *mut c_void, w.as_ptr(), &mut raw) == 0 {
            ComPtr::from_raw(raw)
        } else {
            None
        }
    }

    unsafe fn get_device_id(dev: &ComPtr) -> Option<String> {
        type GetIdFn = unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> i32;
        let f: GetIdFn = std::mem::transmute(dev.method(5));
        let mut ptr: *mut u16 = null_mut();
        if f(dev.0 as *mut c_void, &mut ptr) != 0 || ptr.is_null() {
            return None;
        }
        let mut len = 0usize;
        while *ptr.add(len) != 0 {
            len += 1;
        }
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
        CoTaskMemFree(ptr as *const c_void);
        Some(s)
    }

    unsafe fn get_friendly_name_and_container(dev: &ComPtr) -> (Option<String>, Option<[u8; 16]>) {
        type OpenStoreFn = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32;
        let open: OpenStoreFn = std::mem::transmute(dev.method(4));
        let mut st_raw: *mut c_void = null_mut();
        if open(dev.0 as *mut c_void, 0, &mut st_raw) != 0 {
            return (None, None);
        }
        let Some(store) = ComPtr::from_raw(st_raw) else {
            return (None, None);
        };
        type GetValueFn =
            unsafe extern "system" fn(*mut c_void, *const PROPERTYKEY, *mut PROPVARIANT) -> i32;
        let gv: GetValueFn = std::mem::transmute(store.method(5));

        let mut pv: PROPVARIANT = std::mem::zeroed();
        let name = if gv(store.0 as *mut c_void, &PKEY_DEVICE_FRIENDLY_NAME, &mut pv) == 0 {
            let n = if pv.vt == 31 && !pv.p1.is_null() {
                let p = pv.p1 as *const u16;
                let mut len = 0usize;
                while *p.add(len) != 0 {
                    len += 1;
                }
                Some(String::from_utf16_lossy(std::slice::from_raw_parts(p, len)))
            } else {
                None
            };
            let _ = PropVariantClear(&mut pv);
            n
        } else {
            None
        };

        let mut pv2: PROPVARIANT = std::mem::zeroed();
        let container = if gv(store.0 as *mut c_void, &PKEY_DEVICE_CONTAINER_ID, &mut pv2) == 0 {
            // VT_CLSID = 72 -> p1 points to 16-byte GUID
            let g = if pv2.vt == 72 && !pv2.p1.is_null() {
                let mut bytes = [0u8; 16];
                std::ptr::copy_nonoverlapping(pv2.p1 as *const u8, bytes.as_mut_ptr(), 16);
                Some(bytes)
            } else {
                None
            };
            let _ = PropVariantClear(&mut pv2);
            g
        } else {
            None
        };
        (name, container)
    }

    pub unsafe fn activate(dev: &ComPtr, iid: &GUID) -> Option<ComPtr> {
        type ActivateFn =
            unsafe extern "system" fn(*mut c_void, *const GUID, u32, *const c_void, *mut *mut c_void) -> i32;
        let f: ActivateFn = std::mem::transmute(dev.method(3));
        let mut out: *mut c_void = null_mut();
        if f(dev.0 as *mut c_void, iid, CLSCTX_ALL, null(), &mut out) == 0 {
            ComPtr::from_raw(out)
        } else {
            None
        }
    }

    unsafe fn read_endpoint_volume(dev: &ComPtr) -> (f32, f32, bool) {
        let Some(vol) = activate(dev, &IID_IAUDIO_ENDPOINT_VOLUME) else {
            return (0.0, 0.0, false);
        };
        type GetScalarFn = unsafe extern "system" fn(*mut c_void, *mut f32) -> i32;
        type GetDbFn = unsafe extern "system" fn(*mut c_void, *mut f32) -> i32;
        type GetMuteFn = unsafe extern "system" fn(*mut c_void, *mut i32) -> i32;
        let gs: GetScalarFn = std::mem::transmute(vol.method(9));
        let gd: GetDbFn = std::mem::transmute(vol.method(8));
        let gm: GetMuteFn = std::mem::transmute(vol.method(15));
        let mut scalar = 0.0_f32;
        let mut db = 0.0_f32;
        let mut mute = 0i32;
        let _ = gs(vol.0 as *mut c_void, &mut scalar);
        let _ = gd(vol.0 as *mut c_void, &mut db);
        let _ = gm(vol.0 as *mut c_void, &mut mute);
        (scalar.clamp(0.0, 1.0), db, mute != 0)
    }

    unsafe fn read_mix_format_summary(dev: &ComPtr) -> (u32, u16, u16) {
        let Some(ac) = activate(dev, &IID_IAUDIO_CLIENT) else {
            return (48_000, 2, 16);
        };
        type GetMixFmtFn = unsafe extern "system" fn(*mut c_void, *mut *mut WAVEFORMATEX) -> i32;
        let f: GetMixFmtFn = std::mem::transmute(ac.method(8));
        let mut fmt_ptr: *mut WAVEFORMATEX = null_mut();
        if f(ac.0 as *mut c_void, &mut fmt_ptr) != 0 || fmt_ptr.is_null() {
            return (48_000, 2, 16);
        }
        let wf = *fmt_ptr;
        CoTaskMemFree(fmt_ptr as *const c_void);
        (wf.n_samples_per_sec, wf.n_channels, wf.w_bits_per_sample)
    }

    unsafe fn read_peak(dev: &ComPtr) -> f32 {
        let Some(meter) = activate(dev, &IID_IAUDIO_METER_INFO) else {
            return 0.0;
        };
        type GetPeakFn = unsafe extern "system" fn(*mut c_void, *mut f32) -> i32;
        let f: GetPeakFn = std::mem::transmute(meter.method(3));
        let mut peak = 0.0_f32;
        let _ = f(meter.0 as *mut c_void, &mut peak);
        peak.clamp(0.0, 1.0)
    }

    pub fn probe_whg03p_endpoints(
        wired_container: Option<[u8; 16]>,
        dongle_container: Option<[u8; 16]>,
        bt_container: Option<[u8; 16]>,
    ) -> Whg03pAudioProbe {
        let mut out = Whg03pAudioProbe {
            renders: Vec::new(),
            captures: Vec::new(),
            all_renders: Vec::new(),
            all_captures: Vec::new(),
            has_wired_endpoint: false,
            has_dongle_endpoint: false,
            has_bt_endpoint: false,
            dongle_is_default: false,
            bt_a2dp_is_default: false,
            dongle_render_id: None,
            bt_render_id: None,
            dongle_peak: 0.0,
            bt_a2dp_peak: 0.0,
            boom_audio_present: false,
        };
        unsafe {
            let Some(en) = create_enumerator() else {
                return out;
            };
            for flow in [E_RENDER, E_CAPTURE] {
                let default_id = get_default_id(&en, flow);
                type EnumFn =
                    unsafe extern "system" fn(*mut c_void, i32, u32, *mut *mut c_void) -> i32;
                let ef: EnumFn = std::mem::transmute(en.method(3));
                let mut col_raw: *mut c_void = null_mut();
                if ef(en.0 as *mut c_void, flow, DEVICE_STATE_ACTIVE, &mut col_raw) != 0 {
                    continue;
                }
                let Some(col) = ComPtr::from_raw(col_raw) else {
                    continue;
                };
                type GetCountFn = unsafe extern "system" fn(*mut c_void, *mut u32) -> i32;
                type ItemFn = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32;
                let gc: GetCountFn = std::mem::transmute(col.method(3));
                let gi: ItemFn = std::mem::transmute(col.method(4));
                let mut count = 0u32;
                let _ = gc(col.0 as *mut c_void, &mut count);
                for i in 0..count {
                    let mut dev_raw: *mut c_void = null_mut();
                    if gi(col.0 as *mut c_void, i, &mut dev_raw) != 0 {
                        continue;
                    }
                    let Some(dev) = ComPtr::from_raw(dev_raw) else {
                        continue;
                    };
                    let (name_opt, container) = get_friendly_name_and_container(&dev);
                    let name = name_opt.unwrap_or_default();
                    let upper = name.to_ascii_uppercase();
                    if flow == E_RENDER && upper.contains("BOOM AUDIO") {
                        out.boom_audio_present = true;
                    }
                    let Some(id) = get_device_id(&dev) else {
                        continue;
                    };
                    let is_whg03p = upper.contains("WHG03") || upper.contains("STUDIO PRO");
                    let is_hands_free = upper.contains("HANDS-FREE");
                    let mode = if !is_whg03p {
                        super::HeadsetLinkMode::Disconnected
                    } else if container.is_some() && container == wired_container {
                        super::HeadsetLinkMode::WiredUsb
                    } else if container.is_some() && container == bt_container {
                        super::HeadsetLinkMode::Bluetooth
                    } else if container.is_some() && container == dongle_container {
                        super::HeadsetLinkMode::Wireless24G
                    } else if is_hands_free || upper.starts_with("HEADSET (") {
                        super::HeadsetLinkMode::Bluetooth
                    } else {
                        super::HeadsetLinkMode::Wireless24G
                    };
                    let (vol_scalar, vol_db, muted) = read_endpoint_volume(&dev);
                    let (sample_rate_hz, channels, bits_per_sample) = read_mix_format_summary(&dev);
                    let is_default = default_id.as_deref() == Some(id.as_str());
                    if is_whg03p {
                        match mode {
                            super::HeadsetLinkMode::WiredUsb => out.has_wired_endpoint = true,
                            super::HeadsetLinkMode::Wireless24G => {
                                out.has_dongle_endpoint = true;
                                if flow == E_RENDER && !is_hands_free {
                                    out.dongle_is_default |= is_default;
                                    if out.dongle_render_id.is_none() {
                                        out.dongle_render_id = Some(id.clone());
                                    }
                                    out.dongle_peak = out.dongle_peak.max(read_peak(&dev));
                                }
                            }
                            // Require the Bluetooth Stereo A2DP speakers endpoint (NOT lingering
                            // Hands-Free HFP endpoints that stay active for ~15s after switching back!).
                            super::HeadsetLinkMode::Bluetooth
                                if flow == E_RENDER && !is_hands_free =>
                            {
                                out.has_bt_endpoint = true;
                                out.bt_a2dp_is_default |= is_default;
                                if out.bt_render_id.is_none() {
                                    out.bt_render_id = Some(id.clone());
                                }
                                out.bt_a2dp_peak = out.bt_a2dp_peak.max(read_peak(&dev));
                            }
                            _ => {}
                        }
                    }
                    let info = EndpointInfo {
                        id,
                        name,
                        mode,
                        is_whg03p,
                        is_hands_free,
                        vol_scalar,
                        vol_db,
                        muted,
                        is_default,
                        sample_rate_hz,
                        channels,
                        bits_per_sample,
                        has_ms_home_theater_apo: false,
                    };
                    if flow == E_RENDER {
                        if is_whg03p {
                            out.renders.push(clone_ep(&info));
                        }
                        out.all_renders.push(info);
                    } else {
                        if is_whg03p {
                            out.captures.push(clone_ep(&info));
                        }
                        out.all_captures.push(info);
                    }
                }
            }
        }
        out
    }

    pub fn read_peaks(render_id: Option<&str>, capture_id: Option<&str>) -> (f32, f32) {
        unsafe {
            let Some(en) = create_enumerator() else {
                return (0.0, 0.0);
            };
            let out_p = render_id
                .and_then(|id| get_device_by_id(&en, id))
                .map(|d| read_peak(&d))
                .unwrap_or(0.0);
            let mic_p = capture_id
                .and_then(|id| get_device_by_id(&en, id))
                .map(|d| read_peak(&d))
                .unwrap_or(0.0);
            (out_p, mic_p)
        }
    }

    pub fn read_endpoint_vol_quick(render_id: &str) -> Option<(u8, f32, bool)> {
        unsafe {
            let en = create_enumerator()?;
            let dev = get_device_by_id(&en, render_id)?;
            let (scalar, db, muted) = read_endpoint_volume(&dev);
            let pct = (scalar * 100.0).round().clamp(0.0, 100.0) as u8;
            Some((pct, db, muted))
        }
    }

    pub fn set_endpoint_volume(id: &str, scalar: f32) -> Result<f32, String> {
        unsafe {
            let en = create_enumerator().ok_or("Core Audio unavailable.")?;
            let dev = get_device_by_id(&en, id).ok_or("WHG03P audio endpoint not found.")?;
            let vol = activate(&dev, &IID_IAUDIO_ENDPOINT_VOLUME)
                .ok_or("Could not access volume control.")?;
            type SetScalarFn = unsafe extern "system" fn(*mut c_void, f32, *const GUID) -> i32;
            type GetDbFn = unsafe extern "system" fn(*mut c_void, *mut f32) -> i32;
            let ss: SetScalarFn = std::mem::transmute(vol.method(7));
            let gd: GetDbFn = std::mem::transmute(vol.method(8));
            let hr = ss(vol.0 as *mut c_void, scalar.clamp(0.0, 1.0), null());
            if hr != 0 {
                return Err(format!("Failed to set volume (HRESULT 0x{hr:08X})."));
            }
            let mut db = 0.0_f32;
            let _ = gd(vol.0 as *mut c_void, &mut db);
            Ok(db)
        }
    }

    pub fn set_endpoint_mute(id: &str, mute: bool) -> Result<(), String> {
        unsafe {
            let en = create_enumerator().ok_or("Core Audio unavailable.")?;
            let dev = get_device_by_id(&en, id).ok_or("WHG03P audio endpoint not found.")?;
            let vol = activate(&dev, &IID_IAUDIO_ENDPOINT_VOLUME)
                .ok_or("Could not access mute control.")?;
            type SetMuteFn = unsafe extern "system" fn(*mut c_void, i32, *const GUID) -> i32;
            let sm: SetMuteFn = std::mem::transmute(vol.method(14));
            let hr = sm(vol.0 as *mut c_void, i32::from(mute), null());
            if hr == 0 {
                Ok(())
            } else {
                Err(format!("Failed to update mute (HRESULT 0x{hr:08X})."))
            }
        }
    }

    /// Resets a stalled USB Audio capture endpoint by cycling its hardware Feature Unit
    /// mute (`SET_CUR(MUTE = 1 -> 0)`) and briefly reopening its shared WASAPI capture pipe.
    pub fn reset_capture_endpoint(id: &str) -> Result<(), String> {
        unsafe {
            let en = create_enumerator().ok_or("Core Audio unavailable.")?;
            let dev = get_device_by_id(&en, id).ok_or("Microphone audio endpoint not found.")?;
            if let Some(vol) = activate(&dev, &IID_IAUDIO_ENDPOINT_VOLUME) {
                type SetMuteFn = unsafe extern "system" fn(*mut c_void, i32, *const GUID) -> i32;
                let sm: SetMuteFn = std::mem::transmute(vol.method(14));
                let _ = sm(vol.0 as *mut c_void, 1, null());
                std::thread::sleep(std::time::Duration::from_millis(65));
                let _ = sm(vol.0 as *mut c_void, 0, null());
            }
            // Also poke the WASAPI capture pipe cleanly (re-initializes usbaudio.sys / APO)
            if let Some(ac) = activate(&dev, &IID_IAUDIO_CLIENT) {
                type GetMixFmtFn =
                    unsafe extern "system" fn(*mut c_void, *mut *mut WAVEFORMATEX) -> i32;
                type InitFn = unsafe extern "system" fn(
                    *mut c_void,
                    i32,
                    u32,
                    i64,
                    i64,
                    *const WAVEFORMATEX,
                    *const c_void,
                ) -> i32;
                type VoidFn = unsafe extern "system" fn(*mut c_void) -> i32;
                let get_mix: GetMixFmtFn = std::mem::transmute(ac.method(8));
                let init: InitFn = std::mem::transmute(ac.method(3));
                let start: VoidFn = std::mem::transmute(ac.method(10));
                let stop: VoidFn = std::mem::transmute(ac.method(11));
                let mut fmt_p: *mut WAVEFORMATEX = null_mut();
                if get_mix(ac.0 as *mut c_void, &mut fmt_p) == 0 && !fmt_p.is_null() {
                    if init(ac.0 as *mut c_void, 0, 0, 200_000, 0, fmt_p, null()) == 0 {
                        let _ = start(ac.0 as *mut c_void);
                        std::thread::sleep(std::time::Duration::from_millis(45));
                        let _ = stop(ac.0 as *mut c_void);
                    }
                    CoTaskMemFree(fmt_p as *const c_void);
                }
            }
            Ok(())
        }
    }

    pub fn parse_pcm16_wav(wav: &[u8]) -> Option<(u32, u16, &[u8])> {
        if wav.len() < 44 || &wav[0..4] != b"RIFF" || &wav[8..12] != b"WAVE" {
            return None;
        }
        let mut pos = 12usize;
        let mut sr = 0u32;
        let mut ch = 0u16;
        let mut bits = 0u16;
        let mut fmt_tag = 0u16;
        let mut data_slice: Option<&[u8]> = None;
        while pos + 8 <= wav.len() {
            let chunk_id = &wav[pos..pos + 4];
            let chunk_len = u32::from_le_bytes([
                wav[pos + 4],
                wav[pos + 5],
                wav[pos + 6],
                wav[pos + 7],
            ]) as usize;
            pos += 8;
            let end = pos.checked_add(chunk_len)?;
            if end > wav.len() {
                break;
            }
            if chunk_id == b"fmt " && chunk_len >= 16 {
                fmt_tag = u16::from_le_bytes([wav[pos], wav[pos + 1]]);
                ch = u16::from_le_bytes([wav[pos + 2], wav[pos + 3]]);
                sr = u32::from_le_bytes([
                    wav[pos + 4],
                    wav[pos + 5],
                    wav[pos + 6],
                    wav[pos + 7],
                ]);
                bits = u16::from_le_bytes([wav[pos + 14], wav[pos + 15]]);
            } else if chunk_id == b"data" {
                data_slice = Some(&wav[pos..end]);
            }
            pos = end + (chunk_len & 1);
        }
        if fmt_tag == 1 && bits == 16 && sr > 0 && ch > 0 {
            data_slice.map(|d| (sr, ch, d))
        } else {
            None
        }
    }

    /// Persistent shared-mode WASAPI render stream for zero-crackle crossfading cues.
    pub struct PersistentSfxStream {
        ac: ComPtr,
        rc: ComPtr,
        buf_frames: u32,
        pub dst_sr: u32,
        dst_ch: usize,
        is_float: bool,
        is_pcm16: bool,
    }

    impl PersistentSfxStream {
        pub fn open(render_id: Option<&str>) -> Option<Self> {
            unsafe {
                let en = create_enumerator()?;
                let dev = render_id
                    .and_then(|id| get_device_by_id(&en, id))
                    .or_else(|| {
                        type GetDefaultFn = unsafe extern "system" fn(
                            *mut c_void,
                            i32,
                            i32,
                            *mut *mut c_void,
                        ) -> i32;
                        let f: GetDefaultFn = std::mem::transmute(en.method(4));
                        let mut raw: *mut c_void = null_mut();
                        if f(en.0 as *mut c_void, E_RENDER, E_MULTIMEDIA, &mut raw) == 0 {
                            ComPtr::from_raw(raw)
                        } else {
                            None
                        }
                    })?;
                let ac = activate(&dev, &IID_IAUDIO_CLIENT)?;

                type GetMixFmtFn =
                    unsafe extern "system" fn(*mut c_void, *mut *mut WAVEFORMATEX) -> i32;
                type InitFn = unsafe extern "system" fn(
                    *mut c_void,
                    i32,
                    u32,
                    i64,
                    i64,
                    *const WAVEFORMATEX,
                    *const c_void,
                ) -> i32;
                type GetBufSizeFn = unsafe extern "system" fn(*mut c_void, *mut u32) -> i32;
                type VoidFn = unsafe extern "system" fn(*mut c_void) -> i32;
                type GetServiceFn =
                    unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32;
                type RenGetBufFn = unsafe extern "system" fn(*mut c_void, u32, *mut *mut u8) -> i32;
                type RenRelBufFn = unsafe extern "system" fn(*mut c_void, u32, u32) -> i32;

                let get_mix: GetMixFmtFn = std::mem::transmute(ac.method(8));
                let mut fmt_p: *mut WAVEFORMATEX = null_mut();
                if get_mix(ac.0 as *mut c_void, &mut fmt_p) != 0 || fmt_p.is_null() {
                    if !fmt_p.is_null() {
                        CoTaskMemFree(fmt_p as *const c_void);
                    }
                    return None;
                }
                let fmt = *fmt_p;
                let dst_ch = fmt.n_channels.max(1) as usize;
                let dst_sr = fmt.n_samples_per_sec.max(8_000);
                let bits = fmt.w_bits_per_sample;
                let is_float = match fmt.w_format_tag {
                    3 => bits == 32,
                    1 => false,
                    0xFFFE if fmt.cb_size >= 22 => {
                        let sub_ptr = (fmt_p as *const u8).add(24) as *const u32;
                        let sub_tag = std::ptr::read_unaligned(sub_ptr);
                        sub_tag == 3 && bits == 32
                    }
                    _ => false,
                };
                let is_pcm16 = !is_float && bits == 16;
                let is_pcm32 = !is_float && bits == 32;
                if !is_float && !is_pcm16 && !is_pcm32 {
                    CoTaskMemFree(fmt_p as *const c_void);
                    return None;
                }

                // 40 ms shared-mode buffer: rock-solid against underruns yet ~2.5x snappier than 100 ms
                let buf_hns: i64 = 400_000;
                let init_fn: InitFn = std::mem::transmute(ac.method(3));
                let hr = init_fn(ac.0 as *mut c_void, 0, 0, buf_hns, 0, fmt_p, null());
                CoTaskMemFree(fmt_p as *const c_void);
                if hr != 0 {
                    return None;
                }

                let gs: GetServiceFn = std::mem::transmute(ac.method(14));
                let mut rc_raw: *mut c_void = null_mut();
                if gs(ac.0 as *mut c_void, &IID_IAUDIO_RENDER_CLIENT, &mut rc_raw) != 0 {
                    return None;
                }
                let rc = ComPtr::from_raw(rc_raw)?;

                let get_bs: GetBufSizeFn = std::mem::transmute(ac.method(4));
                let mut buf_frames = 0u32;
                if get_bs(ac.0 as *mut c_void, &mut buf_frames) != 0 || buf_frames == 0 {
                    return None;
                }

                // Pre-fill initial buffer with silence so start never emits stale DAC noise
                let ren_get: RenGetBufFn = std::mem::transmute(rc.method(3));
                let ren_rel: RenRelBufFn = std::mem::transmute(rc.method(4));
                let mut data: *mut u8 = null_mut();
                if ren_get(rc.0 as *mut c_void, buf_frames, &mut data) == 0 && !data.is_null() {
                    let byte_sz = buf_frames as usize * dst_ch * (bits as usize / 8);
                    std::ptr::write_bytes(data, 0, byte_sz);
                    let _ = ren_rel(rc.0 as *mut c_void, buf_frames, 0);
                }

                let start_fn: VoidFn = std::mem::transmute(ac.method(10));
                if start_fn(ac.0 as *mut c_void) != 0 {
                    return None;
                }

                Some(Self {
                    ac,
                    rc,
                    buf_frames,
                    dst_sr,
                    dst_ch,
                    is_float,
                    is_pcm16,
                })
            }
        }

        pub fn pump(&mut self, mixer: &mut super::CueMixer) -> bool {
            unsafe {
                type GetPadFn = unsafe extern "system" fn(*mut c_void, *mut u32) -> i32;
                type RenGetBufFn = unsafe extern "system" fn(*mut c_void, u32, *mut *mut u8) -> i32;
                type RenRelBufFn = unsafe extern "system" fn(*mut c_void, u32, u32) -> i32;
                let get_pad: GetPadFn = std::mem::transmute(self.ac.method(6));
                let mut pad = 0u32;
                if get_pad(self.ac.0 as *mut c_void, &mut pad) != 0 {
                    return false;
                }
                let avail = self.buf_frames.saturating_sub(pad) as usize;
                if avail == 0 {
                    return true;
                }
                let ren_get: RenGetBufFn = std::mem::transmute(self.rc.method(3));
                let ren_rel: RenRelBufFn = std::mem::transmute(self.rc.method(4));
                let mut data: *mut u8 = null_mut();
                if ren_get(self.rc.0 as *mut c_void, avail as u32, &mut data) != 0 || data.is_null() {
                    return false;
                }
                self.write_mixed(data, avail, mixer);
                let _ = ren_rel(self.rc.0 as *mut c_void, avail as u32, 0);
                true
            }
        }

        pub fn flush_frames(&mut self, mixer: &mut super::CueMixer, ms: u32) -> bool {
            let start = std::time::Instant::now();
            while start.elapsed() < std::time::Duration::from_millis(ms as u64) {
                if !self.pump(mixer) {
                    return false;
                }
                std::thread::sleep(std::time::Duration::from_millis(4));
            }
            true
        }

        pub fn is_drained(&self) -> bool {
            unsafe {
                type GetPadFn = unsafe extern "system" fn(*mut c_void, *mut u32) -> i32;
                let get_pad: GetPadFn = std::mem::transmute(self.ac.method(6));
                let mut pad = 0u32;
                get_pad(self.ac.0 as *mut c_void, &mut pad) != 0 || pad == 0
            }
        }

        pub fn stop(self) {
            unsafe {
                type VoidFn = unsafe extern "system" fn(*mut c_void) -> i32;
                let stop_fn: VoidFn = std::mem::transmute(self.ac.method(11));
                let _ = stop_fn(self.ac.0 as *mut c_void);
            }
        }

        unsafe fn write_mixed(&self, dst_ptr: *mut u8, n: usize, mixer: &mut super::CueMixer) {
            let dst_ch = self.dst_ch;
            for i in 0..n {
                let (l, r) = mixer.next_frame(self.dst_sr);
                if self.is_float {
                    let out = std::slice::from_raw_parts_mut(dst_ptr as *mut f32, n * dst_ch);
                    if dst_ch == 1 {
                        out[i] = 0.5 * (l + r);
                    } else {
                        out[i * dst_ch] = l;
                        out[i * dst_ch + 1] = r;
                        for c in 2..dst_ch {
                            out[i * dst_ch + c] = 0.0;
                        }
                    }
                } else if self.is_pcm16 {
                    let out = std::slice::from_raw_parts_mut(dst_ptr as *mut i16, n * dst_ch);
                    if dst_ch == 1 {
                        out[i] = ((0.5 * (l + r)).clamp(-1.0, 1.0) * 32767.0).round() as i16;
                    } else {
                        out[i * dst_ch] = (l.clamp(-1.0, 1.0) * 32767.0).round() as i16;
                        out[i * dst_ch + 1] = (r.clamp(-1.0, 1.0) * 32767.0).round() as i16;
                        for c in 2..dst_ch {
                            out[i * dst_ch + c] = 0;
                        }
                    }
                } else {
                    let out = std::slice::from_raw_parts_mut(dst_ptr as *mut i32, n * dst_ch);
                    if dst_ch == 1 {
                        out[i] = ((0.5 * (l + r)).clamp(-1.0, 1.0) * 2_147_483_647.0).round() as i32;
                    } else {
                        out[i * dst_ch] = (l.clamp(-1.0, 1.0) * 2_147_483_647.0).round() as i32;
                        out[i * dst_ch + 1] = (r.clamp(-1.0, 1.0) * 2_147_483_647.0).round() as i32;
                        for c in 2..dst_ch {
                            out[i * dst_ch + c] = 0;
                        }
                    }
                }
            }
        }
    }

    pub fn set_default_endpoint(id: &str) -> Result<(), String> {
        unsafe {
            let mut raw: *mut c_void = null_mut();
            let hr = CoCreateInstance(
                &CLSID_POLICY_CONFIG,
                null_mut(),
                CLSCTX_ALL,
                &IID_POLICY_CONFIG,
                &mut raw,
            );
            if hr != 0 {
                return Err(format!("Windows PolicyConfig unavailable (0x{hr:08X})."));
            }
            let pc = ComPtr::from_raw(raw).ok_or("Windows PolicyConfig returned null.")?;
            // IPolicyConfig::SetDefaultEndpoint is vtable slot 13
            type SetDefaultFn = unsafe extern "system" fn(*mut c_void, *const u16, i32) -> i32;
            let f: SetDefaultFn = std::mem::transmute(pc.method(13));
            let w: Vec<u16> = id.encode_utf16().chain(std::iter::once(0)).collect();
            for role in [E_CONSOLE, E_MULTIMEDIA, E_COMMUNICATIONS] {
                let r = f(pc.0 as *mut c_void, w.as_ptr(), role);
                if r != 0 {
                    return Err(format!("Could not set default endpoint (0x{r:08X})."));
                }
            }
            Ok(())
        }
    }

    unsafe fn query_interface(obj: &ComPtr, iid: &GUID) -> Option<ComPtr> {
        type QiFn = unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32;
        let qi: QiFn = std::mem::transmute(obj.method(0));
        let mut out: *mut c_void = null_mut();
        if qi(obj.0 as *mut c_void, iid, &mut out) == 0 {
            ComPtr::from_raw(out)
        } else {
            None
        }
    }

    #[link(name = "version")]
    extern "system" {
        fn GetFileVersionInfoSizeW(lptstr_filename: *const u16, lpdw_handle: *mut u32) -> u32;
        fn GetFileVersionInfoW(
            lptstr_filename: *const u16,
            dw_handle: u32,
            dw_len: u32,
            lp_data: *mut c_void,
        ) -> i32;
        fn VerQueryValueW(
            p_block: *const c_void,
            lp_sub_block: *const u16,
            lplp_buffer: *mut *const c_void,
            pu_len: *mut u32,
        ) -> i32;
    }

    fn query_ver_str(block: &[u8], subblock: &str) -> Option<String> {
        let w: Vec<u16> = subblock.encode_utf16().chain(std::iter::once(0)).collect();
        let mut ptr: *const c_void = null();
        let mut len: u32 = 0;
        let ok = unsafe { VerQueryValueW(block.as_ptr() as *const c_void, w.as_ptr(), &mut ptr, &mut len) };
        if ok == 0 || ptr.is_null() || len == 0 {
            return None;
        }
        let slice = unsafe { std::slice::from_raw_parts(ptr as *const u16, len as usize) };
        let nul = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
        let s = String::from_utf16_lossy(&slice[..nul]).trim().to_string();
        if s.is_empty() { None } else { Some(s) }
    }

    fn read_pe_file_description_and_product(exe_path: &str) -> (Option<String>, Option<String>) {
        let w: Vec<u16> = exe_path.encode_utf16().chain(std::iter::once(0)).collect();
        let mut handle = 0u32;
        let size = unsafe { GetFileVersionInfoSizeW(w.as_ptr(), &mut handle) };
        if size == 0 || size > 4 * 1024 * 1024 {
            return (None, None);
        }
        let mut buf = vec![0u8; size as usize];
        let ok = unsafe { GetFileVersionInfoW(w.as_ptr(), 0, size, buf.as_mut_ptr() as *mut c_void) };
        if ok == 0 {
            return (None, None);
        }

        let mut prefixes: Vec<String> = Vec::with_capacity(4);
        let trans_q: Vec<u16> = "\\VarFileInfo\\Translation\0".encode_utf16().collect();
        let mut t_ptr: *const c_void = null();
        let mut t_len: u32 = 0;
        if unsafe { VerQueryValueW(buf.as_ptr() as *const c_void, trans_q.as_ptr(), &mut t_ptr, &mut t_len) } != 0
            && !t_ptr.is_null()
            && t_len >= 4
        {
            let pairs = unsafe { std::slice::from_raw_parts(t_ptr as *const u16, (t_len / 2) as usize) };
            for chunk in pairs.chunks_exact(2).take(2) {
                prefixes.push(format!("\\StringFileInfo\\{:04x}{:04x}", chunk[0], chunk[1]));
            }
        }
        for fallback in ["\\StringFileInfo\\040904b0", "\\StringFileInfo\\040904e4"] {
            if !prefixes.iter().any(|p| p.eq_ignore_ascii_case(fallback)) {
                prefixes.push(fallback.to_string());
            }
        }

        let mut file_desc = None;
        let mut product = None;
        for pfx in &prefixes {
            if file_desc.is_none() {
                file_desc = query_ver_str(&buf, &format!("{pfx}\\FileDescription"));
            }
            if product.is_none() {
                product = query_ver_str(&buf, &format!("{pfx}\\ProductName"));
            }
            if file_desc.is_some() && product.is_some() {
                break;
            }
        }
        (file_desc, product)
    }

    pub(crate) fn friendly_app_name_from_exe_and_desc(
        stem: &str,
        file_desc: Option<&str>,
        product_name: Option<&str>,
    ) -> String {
        let low = stem.trim().to_ascii_lowercase();
        let known = match low.as_str() {
            "msedgewebview2" => Some("Microsoft Edge WebView2"),
            "msedge" => Some("Microsoft Edge"),
            "chrome" => Some("Google Chrome"),
            "brave" => Some("Brave Browser"),
            "firefox" => Some("Mozilla Firefox"),
            "opera" => Some("Opera"),
            "opera_gx" => Some("Opera GX"),
            "vivaldi" => Some("Vivaldi"),
            "arc" => Some("Arc Browser"),
            "discord" | "discordptb" | "discordcanary" => Some("Discord"),
            "spotify" => Some("Spotify"),
            "steamwebhelper" | "steam" => Some("Steam"),
            "obs64" | "obs32" => Some("OBS Studio"),
            "vlc" => Some("VLC Media Player"),
            "wmplayer" => Some("Windows Media Player"),
            "music.ui" | "microsoft.media.player" => Some("Media Player"),
            "valorant-win64-shipping" => Some("VALORANT"),
            "cs2" => Some("Counter-Strike 2"),
            "r5apex" => Some("Apex Legends"),
            "fortniteclient-win64-shipping" => Some("Fortnite"),
            "league of legends" => Some("League of Legends"),
            "javaw" | "java" => Some("Minecraft / Java"),
            "nvcontainer" => Some("NVIDIA Container"),
            "nvidia share" => Some("NVIDIA Overlay"),
            "whatsapp" => Some("WhatsApp"),
            "telegram" => Some("Telegram"),
            "teams" | "ms-teams" => Some("Microsoft Teams"),
            "zoom" => Some("Zoom"),
            "slack" => Some("Slack"),
            "code" => Some("Visual Studio Code"),
            "explorer" => Some("Windows Explorer"),
            _ => None,
        };
        if let Some(k) = known {
            return k.to_string();
        }

        let is_generic_pe = |s: &str| {
            let u = s.trim().to_ascii_lowercase();
            u.is_empty()
                || u == "application"
                || u == "launcher"
                || u == "client"
                || u == "bootstrapper"
                || u == "host process"
                || u.ends_with(".exe")
        };

        if let Some(fd) = file_desc.map(str::trim).filter(|s| !is_generic_pe(s)) {
            return fd.to_string();
        }
        if let Some(pn) = product_name.map(str::trim).filter(|s| !is_generic_pe(s)) {
            return pn.to_string();
        }

        let mut chars = stem.chars();
        match chars.next() {
            Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
            None => stem.to_string(),
        }
    }

    static APP_NAME_CACHE: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, String>>> =
        std::sync::OnceLock::new();

    fn process_friendly_name_and_path(pid: u32) -> Option<(String, String)> {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{
            OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        if pid == 0 {
            return None;
        }
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                return None;
            }
            let mut buf = [0u16; 320];
            let mut len = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len);
            CloseHandle(h);
            if ok == 0 || len == 0 {
                return None;
            }
            let full = String::from_utf16_lossy(&buf[..len as usize]);
            let cache = APP_NAME_CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()));
            if let Ok(guard) = cache.lock() {
                if let Some(hit) = guard.get(&full) {
                    return Some((hit.clone(), full));
                }
            }
            let base = full.rsplit(['\\', '/']).next().unwrap_or(&full);
            let stem = base
                .strip_suffix(".exe")
                .or_else(|| base.strip_suffix(".EXE"))
                .unwrap_or(base);
            if stem.is_empty() {
                return None;
            }
            let (fd, pn) = read_pe_file_description_and_product(&full);
            let pretty = friendly_app_name_from_exe_and_desc(stem, fd.as_deref(), pn.as_deref());
            if let Ok(mut guard) = cache.lock() {
                if guard.len() > 256 {
                    guard.clear();
                }
                guard.insert(full.clone(), pretty.clone());
            }
            Some((pretty, full))
        }
    }

    /// Lightweight 60 fps peak reader for per-app sessions in App Mixer (zero OpenProcess / PE I/O).
    pub fn read_app_peaks(render_id: &str) -> Vec<(u32, bool, f32, bool)> {
        let mut out: Vec<(u32, bool, f32, bool)> = Vec::new();
        unsafe {
            let Some(en) = create_enumerator() else {
                return out;
            };
            let Some(dev) = get_device_by_id(&en, render_id) else {
                return out;
            };
            let Some(mgr) = activate(&dev, &IID_IAUDIO_SESSION_MANAGER2) else {
                return out;
            };
            type GetEnumFn = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32;
            let ge: GetEnumFn = std::mem::transmute(mgr.method(5));
            let mut se_raw: *mut c_void = null_mut();
            if ge(mgr.0 as *mut c_void, &mut se_raw) != 0 {
                return out;
            }
            let Some(se) = ComPtr::from_raw(se_raw) else {
                return out;
            };
            type CountFn = unsafe extern "system" fn(*mut c_void, *mut i32) -> i32;
            type ItemFn = unsafe extern "system" fn(*mut c_void, i32, *mut *mut c_void) -> i32;
            let gc: CountFn = std::mem::transmute(se.method(3));
            let gi: ItemFn = std::mem::transmute(se.method(4));
            let mut count = 0i32;
            if gc(se.0 as *mut c_void, &mut count) != 0 || count <= 0 {
                return out;
            }
            for i in 0..count {
                let mut ctl_raw: *mut c_void = null_mut();
                if gi(se.0 as *mut c_void, i, &mut ctl_raw) != 0 {
                    continue;
                }
                let Some(ctl) = ComPtr::from_raw(ctl_raw) else {
                    continue;
                };
                type GetStateFn = unsafe extern "system" fn(*mut c_void, *mut i32) -> i32;
                let gs: GetStateFn = std::mem::transmute(ctl.method(3));
                let mut state = 0i32;
                let _ = gs(ctl.0 as *mut c_void, &mut state);
                if state == 2 {
                    continue;
                }
                let Some(ctl2) = query_interface(&ctl, &IID_IAUDIO_SESSION_CONTROL2) else {
                    continue;
                };
                type GetPidFn = unsafe extern "system" fn(*mut c_void, *mut u32) -> i32;
                type IsSysFn = unsafe extern "system" fn(*mut c_void) -> i32;
                let gp: GetPidFn = std::mem::transmute(ctl2.method(14));
                let is_sys_fn: IsSysFn = std::mem::transmute(ctl2.method(15));
                let mut pid = 0u32;
                let _ = gp(ctl2.0 as *mut c_void, &mut pid);
                let is_system = is_sys_fn(ctl2.0 as *mut c_void) == 0;
                let peak = if let Some(meter) = query_interface(&ctl, &IID_IAUDIO_METER_INFO) {
                    type GetPeakFn = unsafe extern "system" fn(*mut c_void, *mut f32) -> i32;
                    let gpk: GetPeakFn = std::mem::transmute(meter.method(3));
                    let mut pk = 0.0_f32;
                    let _ = gpk(meter.0 as *mut c_void, &mut pk);
                    pk.clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let active = state == 1 || peak > 0.001;
                if let Some(ex) = out
                    .iter_mut()
                    .find(|x| x.1 == is_system && (is_system || x.0 == pid))
                {
                    ex.2 = ex.2.max(peak);
                    ex.3 |= active;
                } else {
                    out.push((pid, is_system, peak, active));
                }
            }
        }
        out
    }

    /// Lists active & inactive per-app WASAPI audio sessions on the given output endpoint
    /// (native Windows equivalent of Boom 3D's App Volume Controller, zero kernel driver).
    pub fn list_app_sessions(render_id: &str) -> Vec<super::AppAudioSession> {
        let mut sessions: Vec<super::AppAudioSession> = Vec::new();
        unsafe {
            let Some(en) = create_enumerator() else {
                return sessions;
            };
            let Some(dev) = get_device_by_id(&en, render_id) else {
                return sessions;
            };
            let Some(mgr) = activate(&dev, &IID_IAUDIO_SESSION_MANAGER2) else {
                return sessions;
            };
            type GetEnumFn = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32;
            let ge: GetEnumFn = std::mem::transmute(mgr.method(5));
            let mut se_raw: *mut c_void = null_mut();
            if ge(mgr.0 as *mut c_void, &mut se_raw) != 0 {
                return sessions;
            }
            let Some(se) = ComPtr::from_raw(se_raw) else {
                return sessions;
            };
            type CountFn = unsafe extern "system" fn(*mut c_void, *mut i32) -> i32;
            type ItemFn = unsafe extern "system" fn(*mut c_void, i32, *mut *mut c_void) -> i32;
            let gc: CountFn = std::mem::transmute(se.method(3));
            let gi: ItemFn = std::mem::transmute(se.method(4));
            let mut count = 0i32;
            if gc(se.0 as *mut c_void, &mut count) != 0 || count <= 0 {
                return sessions;
            }

            for i in 0..count {
                let mut ctl_raw: *mut c_void = null_mut();
                if gi(se.0 as *mut c_void, i, &mut ctl_raw) != 0 {
                    continue;
                }
                let Some(ctl) = ComPtr::from_raw(ctl_raw) else {
                    continue;
                };
                type GetStateFn = unsafe extern "system" fn(*mut c_void, *mut i32) -> i32;
                let gs: GetStateFn = std::mem::transmute(ctl.method(3));
                let mut state = 0i32;
                let _ = gs(ctl.0 as *mut c_void, &mut state);
                if state == 2 {
                    continue; // AudioSessionStateExpired
                }
                let Some(ctl2) = query_interface(&ctl, &IID_IAUDIO_SESSION_CONTROL2) else {
                    continue;
                };
                let Some(vol) = query_interface(&ctl, &IID_ISIMPLE_AUDIO_VOLUME) else {
                    continue;
                };
                type GetPidFn = unsafe extern "system" fn(*mut c_void, *mut u32) -> i32;
                type IsSysFn = unsafe extern "system" fn(*mut c_void) -> i32;
                let gp: GetPidFn = std::mem::transmute(ctl2.method(14));
                let is_sys_fn: IsSysFn = std::mem::transmute(ctl2.method(15));
                let mut pid = 0u32;
                let _ = gp(ctl2.0 as *mut c_void, &mut pid);
                let is_system = is_sys_fn(ctl2.0 as *mut c_void) == 0;

                // Skip FirmX itself from the mixer list
                if !is_system && pid == std::process::id() {
                    continue;
                }

                let (name, exe_path) = if is_system {
                    ("System Sounds".to_string(), None)
                } else if let Some((pn, path)) = process_friendly_name_and_path(pid) {
                    (pn, Some(path))
                } else {
                    type GetDispFn = unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> i32;
                    let gd: GetDispFn = std::mem::transmute(ctl.method(4));
                    let mut p_w: *mut u16 = null_mut();
                    let mut dn = String::new();
                    if gd(ctl.0 as *mut c_void, &mut p_w) == 0 && !p_w.is_null() {
                        let mut l = 0usize;
                        while *p_w.add(l) != 0 {
                            l += 1;
                        }
                        dn = String::from_utf16_lossy(std::slice::from_raw_parts(p_w, l));
                        CoTaskMemFree(p_w as *const c_void);
                    }
                    let fallback = if dn.trim().is_empty() || dn.starts_with('@') {
                        format!("App #{pid}")
                    } else {
                        dn
                    };
                    (fallback, None)
                };

                type GetVolFn = unsafe extern "system" fn(*mut c_void, *mut f32) -> i32;
                type GetMuteFn = unsafe extern "system" fn(*mut c_void, *mut i32) -> i32;
                let gv: GetVolFn = std::mem::transmute(vol.method(4));
                let gm: GetMuteFn = std::mem::transmute(vol.method(6));
                let mut scalar = 1.0_f32;
                let mut muted = 0i32;
                let _ = gv(vol.0 as *mut c_void, &mut scalar);
                let _ = gm(vol.0 as *mut c_void, &mut muted);

                let peak = if let Some(meter) = query_interface(&ctl, &IID_IAUDIO_METER_INFO) {
                    type GetPeakFn = unsafe extern "system" fn(*mut c_void, *mut f32) -> i32;
                    let gpk: GetPeakFn = std::mem::transmute(meter.method(3));
                    let mut pk = 0.0_f32;
                    let _ = gpk(meter.0 as *mut c_void, &mut pk);
                    pk.clamp(0.0, 1.0)
                } else {
                    0.0
                };

                let vol_pct = (scalar.clamp(0.0, 1.0) * 100.0).round() as u8;
                let active = state == 1;
                if let Some(existing) = sessions
                    .iter_mut()
                    .find(|s| s.is_system == is_system && (is_system || s.pid == pid))
                {
                    existing.active |= active;
                    existing.peak = existing.peak.max(peak);
                } else {
                    sessions.push(super::AppAudioSession {
                        pid,
                        is_system,
                        name,
                        exe_path,
                        vol_pct,
                        muted: muted != 0,
                        active,
                        peak,
                    });
                }
            }
        }
        // System Sounds pinned as the first application row (below Master Output),
        // followed by active apps first, then alphabetical
        sessions.sort_by(|a, b| {
            b.is_system
                .cmp(&a.is_system)
                .then_with(|| b.active.cmp(&a.active))
                .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
        });
        sessions
    }

    pub fn set_app_session_volume(
        render_id: &str,
        target_pid: u32,
        target_system: bool,
        scalar: f32,
    ) -> Result<(), String> {
        modify_app_sessions(render_id, target_pid, target_system, |vol| unsafe {
            type SetVolFn = unsafe extern "system" fn(*mut c_void, f32, *const GUID) -> i32;
            let sv: SetVolFn = std::mem::transmute(vol.method(3));
            let _ = sv(vol.0 as *mut c_void, scalar.clamp(0.0, 1.0), null());
        })
    }

    pub fn set_app_session_mute(
        render_id: &str,
        target_pid: u32,
        target_system: bool,
        muted: bool,
    ) -> Result<(), String> {
        modify_app_sessions(render_id, target_pid, target_system, |vol| unsafe {
            type SetMuteFn = unsafe extern "system" fn(*mut c_void, i32, *const GUID) -> i32;
            let sm: SetMuteFn = std::mem::transmute(vol.method(5));
            let _ = sm(vol.0 as *mut c_void, i32::from(muted), null());
        })
    }

    fn modify_app_sessions(
        render_id: &str,
        target_pid: u32,
        target_system: bool,
        mut apply: impl FnMut(&ComPtr),
    ) -> Result<(), String> {
        unsafe {
            let en = create_enumerator().ok_or("Core Audio unavailable.")?;
            let dev = get_device_by_id(&en, render_id).ok_or("Audio endpoint not found.")?;
            let mgr = activate(&dev, &IID_IAUDIO_SESSION_MANAGER2)
                .ok_or("Audio session manager unavailable.")?;
            type GetEnumFn = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32;
            let ge: GetEnumFn = std::mem::transmute(mgr.method(5));
            let mut se_raw: *mut c_void = null_mut();
            if ge(mgr.0 as *mut c_void, &mut se_raw) != 0 {
                return Err("Could not enumerate audio sessions.".to_string());
            }
            let se = ComPtr::from_raw(se_raw).ok_or("Null session enumerator.")?;
            type CountFn = unsafe extern "system" fn(*mut c_void, *mut i32) -> i32;
            type ItemFn = unsafe extern "system" fn(*mut c_void, i32, *mut *mut c_void) -> i32;
            let gc: CountFn = std::mem::transmute(se.method(3));
            let gi: ItemFn = std::mem::transmute(se.method(4));
            let mut count = 0i32;
            let _ = gc(se.0 as *mut c_void, &mut count);
            for i in 0..count {
                let mut ctl_raw: *mut c_void = null_mut();
                if gi(se.0 as *mut c_void, i, &mut ctl_raw) != 0 {
                    continue;
                }
                let Some(ctl) = ComPtr::from_raw(ctl_raw) else {
                    continue;
                };
                let Some(ctl2) = query_interface(&ctl, &IID_IAUDIO_SESSION_CONTROL2) else {
                    continue;
                };
                type GetPidFn = unsafe extern "system" fn(*mut c_void, *mut u32) -> i32;
                type IsSysFn = unsafe extern "system" fn(*mut c_void) -> i32;
                let gp: GetPidFn = std::mem::transmute(ctl2.method(14));
                let is_sys_fn: IsSysFn = std::mem::transmute(ctl2.method(15));
                let mut pid = 0u32;
                let _ = gp(ctl2.0 as *mut c_void, &mut pid);
                let is_system = is_sys_fn(ctl2.0 as *mut c_void) == 0;
                if is_system == target_system && (target_system || pid == target_pid) {
                    if let Some(vol) = query_interface(&ctl, &IID_ISIMPLE_AUDIO_VOLUME) {
                        apply(&vol);
                    }
                }
            }
            Ok(())
        }
    }
}

// =============================================================================
// Native Low-Latency WASAPI Sidetone (Mic -> Headphones monitor bridge)
// =============================================================================

mod sidetone {
    use super::core_audio::{
        activate, create_enumerator, get_device_by_id, ComGuard, ComPtr, IID_IAUDIO_CAPTURE_CLIENT,
        IID_IAUDIO_CLIENT, IID_IAUDIO_RENDER_CLIENT, WAVEFORMATEX,
    };
    use core::ffi::c_void;
    use std::ptr::{null, null_mut};
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::Arc;
    use std::thread::JoinHandle;
    use std::time::Duration;
    use windows_sys::Win32::System::Com::CoTaskMemFree;

    const AUDCLNT_SHAREMODE_SHARED: i32 = 0;
    const AUDCLNT_BUFFERFLAGS_SILENT: u32 = 0x2;

    pub struct SidetoneBridge {
        stop_flag: Arc<AtomicBool>,
        running_flag: Arc<AtomicBool>,
        gain_bits: Arc<AtomicU32>,
        thread: Option<JoinHandle<()>>,
    }

    impl SidetoneBridge {
        pub fn new() -> Self {
            Self {
                stop_flag: Arc::new(AtomicBool::new(false)),
                running_flag: Arc::new(AtomicBool::new(false)),
                gain_bits: Arc::new(AtomicU32::new(0.4_f32.to_bits())),
                thread: None,
            }
        }

        pub fn is_running(&self) -> bool {
            self.running_flag.load(Ordering::Relaxed)
        }

        pub fn set_gain(&self, gain: f32) {
            self.gain_bits
                .store(gain.clamp(0.0, 1.5).to_bits(), Ordering::Relaxed);
        }

        pub fn start(&mut self, capture_id: String, render_id: String, gain: f32) -> Result<(), String> {
            self.stop();
            self.stop_flag.store(false, Ordering::SeqCst);
            self.set_gain(gain);

            let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<(), String>>();
            let stop = Arc::clone(&self.stop_flag);
            let running = Arc::clone(&self.running_flag);
            let gain_bits = Arc::clone(&self.gain_bits);

            let handle = std::thread::Builder::new()
                .name("firmx-sidetone".to_string())
                .spawn(move || {
                    let _com = ComGuard::init();
                    let mut ready_opt = Some(ready_tx);
                    let mut retries = 0u32;
                    while !stop.load(Ordering::Relaxed) && retries < 6 {
                        let res = run_loop(
                            &capture_id,
                            &render_id,
                            &stop,
                            &running,
                            &gain_bits,
                            &mut ready_opt,
                        );
                        if stop.load(Ordering::Relaxed) {
                            break;
                        }
                        if res.is_err() && ready_opt.is_none() {
                            retries += 1;
                            std::thread::sleep(Duration::from_millis(180));
                        } else {
                            break;
                        }
                    }
                    running.store(false, Ordering::SeqCst);
                })
                .map_err(|e| format!("Failed to spawn sidetone thread: {e}"))?;

            match ready_rx.recv_timeout(Duration::from_secs(2)) {
                Ok(Ok(())) => {
                    self.thread = Some(handle);
                    Ok(())
                }
                Ok(Err(e)) => {
                    let _ = handle.join();
                    Err(e)
                }
                Err(_) => {
                    self.stop_flag.store(true, Ordering::SeqCst);
                    let _ = handle.join();
                    Err("Sidetone audio stream timed out while opening.".to_string())
                }
            }
        }

        pub fn stop(&mut self) {
            self.stop_flag.store(true, Ordering::SeqCst);
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
            self.running_flag.store(false, Ordering::SeqCst);
        }
    }

    impl Drop for SidetoneBridge {
        fn drop(&mut self) {
            self.stop();
        }
    }

    fn run_loop(
        capture_id: &str,
        render_id: &str,
        stop: &Arc<AtomicBool>,
        running: &Arc<AtomicBool>,
        gain_bits: &Arc<AtomicU32>,
        ready_tx: &mut Option<std::sync::mpsc::Sender<Result<(), String>>>,
    ) -> Result<(), String> {
        let notify = |ready: &mut Option<std::sync::mpsc::Sender<Result<(), String>>>,
                      res: Result<(), String>| {
            if let Some(tx) = ready.take() {
                let _ = tx.send(res);
            }
        };
        unsafe {
            let en = create_enumerator().ok_or_else(|| {
                let e = "Core Audio unavailable.".to_string();
                notify(ready_tx, Err(e.clone()));
                e
            })?;
            let cap_dev = get_device_by_id(&en, capture_id).ok_or_else(|| {
                let e = "WHG03P microphone endpoint not found.".to_string();
                notify(ready_tx, Err(e.clone()));
                e
            })?;
            let ren_dev = get_device_by_id(&en, render_id).ok_or_else(|| {
                let e = "WHG03P headphones endpoint not found.".to_string();
                notify(ready_tx, Err(e.clone()));
                e
            })?;

            let cap_ac = activate(&cap_dev, &IID_IAUDIO_CLIENT).ok_or_else(|| {
                let e = "Failed to open microphone audio client.".to_string();
                notify(ready_tx, Err(e.clone()));
                e
            })?;
            let ren_ac = activate(&ren_dev, &IID_IAUDIO_CLIENT).ok_or_else(|| {
                let e = "Failed to open headphones audio client.".to_string();
                notify(ready_tx, Err(e.clone()));
                e
            })?;

            type GetMixFmtFn = unsafe extern "system" fn(*mut c_void, *mut *mut WAVEFORMATEX) -> i32;
            type InitFn = unsafe extern "system" fn(*mut c_void, i32, u32, i64, i64, *const WAVEFORMATEX, *const c_void) -> i32;
            type GetBufSizeFn = unsafe extern "system" fn(*mut c_void, *mut u32) -> i32;
            type GetPadFn = unsafe extern "system" fn(*mut c_void, *mut u32) -> i32;
            type VoidFn = unsafe extern "system" fn(*mut c_void) -> i32;
            type GetServiceFn = unsafe extern "system" fn(*mut c_void, *const windows_sys::core::GUID, *mut *mut c_void) -> i32;

            let get_mix_c: GetMixFmtFn = std::mem::transmute(cap_ac.method(8));
            let get_mix_r: GetMixFmtFn = std::mem::transmute(ren_ac.method(8));
            let mut cap_fmt_p: *mut WAVEFORMATEX = null_mut();
            let mut ren_fmt_p: *mut WAVEFORMATEX = null_mut();
            if get_mix_c(cap_ac.0 as *mut c_void, &mut cap_fmt_p) != 0
                || get_mix_r(ren_ac.0 as *mut c_void, &mut ren_fmt_p) != 0
                || cap_fmt_p.is_null()
                || ren_fmt_p.is_null()
            {
                if !cap_fmt_p.is_null() {
                    CoTaskMemFree(cap_fmt_p as *const c_void);
                }
                if !ren_fmt_p.is_null() {
                    CoTaskMemFree(ren_fmt_p as *const c_void);
                }
                let e = "Could not query WASAPI mix formats.".to_string();
                notify(ready_tx, Err(e.clone()));
                return Err(e);
            }
            let cap_fmt = *cap_fmt_p;
            let ren_fmt = *ren_fmt_p;

            // Low-latency 25 ms shared-mode ring (stable with zero crackle)
            let buf_dur_hns: i64 = 250_000;
            let init_c: InitFn = std::mem::transmute(cap_ac.method(3));
            let init_r: InitFn = std::mem::transmute(ren_ac.method(3));
            let hr_c = init_c(cap_ac.0 as *mut c_void, AUDCLNT_SHAREMODE_SHARED, 0, buf_dur_hns, 0, cap_fmt_p, null());
            let hr_r = init_r(ren_ac.0 as *mut c_void, AUDCLNT_SHAREMODE_SHARED, 0, buf_dur_hns, 0, ren_fmt_p, null());
            CoTaskMemFree(cap_fmt_p as *const c_void);
            CoTaskMemFree(ren_fmt_p as *const c_void);
            if hr_c != 0 || hr_r != 0 {
                let e = format!("Could not initialize sidetone stream (cap=0x{hr_c:08X}, ren=0x{hr_r:08X}).");
                notify(ready_tx, Err(e.clone()));
                return Err(e);
            }

            let gs_c: GetServiceFn = std::mem::transmute(cap_ac.method(14));
            let gs_r: GetServiceFn = std::mem::transmute(ren_ac.method(14));
            let mut cc_raw: *mut c_void = null_mut();
            let mut rc_raw: *mut c_void = null_mut();
            let _ = gs_c(cap_ac.0 as *mut c_void, &IID_IAUDIO_CAPTURE_CLIENT, &mut cc_raw);
            let _ = gs_r(ren_ac.0 as *mut c_void, &IID_IAUDIO_RENDER_CLIENT, &mut rc_raw);
            let (Some(cap_client), Some(ren_client)) = (ComPtr::from_raw(cc_raw), ComPtr::from_raw(rc_raw)) else {
                let e = "Failed to acquire WASAPI capture/render clients.".to_string();
                notify(ready_tx, Err(e.clone()));
                return Err(e);
            };

            let get_r_bufsize: GetBufSizeFn = std::mem::transmute(ren_ac.method(4));
            let mut ren_buf_frames = 0u32;
            let _ = get_r_bufsize(ren_ac.0 as *mut c_void, &mut ren_buf_frames);

            let start_c: VoidFn = std::mem::transmute(cap_ac.method(10));
            let start_r: VoidFn = std::mem::transmute(ren_ac.method(10));
            let stop_c: VoidFn = std::mem::transmute(cap_ac.method(11));
            let stop_r: VoidFn = std::mem::transmute(ren_ac.method(11));
            if start_c(cap_ac.0 as *mut c_void) != 0 || start_r(ren_ac.0 as *mut c_void) != 0 {
                let e = "Failed to start WASAPI sidetone streams.".to_string();
                notify(ready_tx, Err(e.clone()));
                return Err(e);
            }

            running.store(true, Ordering::SeqCst);
            notify(ready_tx, Ok(()));

            type CapGetBufFn = unsafe extern "system" fn(*mut c_void, *mut *mut u8, *mut u32, *mut u32, *mut u64, *mut u64) -> i32;
            type CapRelBufFn = unsafe extern "system" fn(*mut c_void, u32) -> i32;
            type NextPktFn = unsafe extern "system" fn(*mut c_void, *mut u32) -> i32;
            type RenGetBufFn = unsafe extern "system" fn(*mut c_void, u32, *mut *mut u8) -> i32;
            type RenRelBufFn = unsafe extern "system" fn(*mut c_void, u32, u32) -> i32;

            let cap_get: CapGetBufFn = std::mem::transmute(cap_client.method(3));
            let cap_rel: CapRelBufFn = std::mem::transmute(cap_client.method(4));
            let cap_next: NextPktFn = std::mem::transmute(cap_client.method(5));
            let ren_pad: GetPadFn = std::mem::transmute(ren_ac.method(6));
            let ren_get: RenGetBufFn = std::mem::transmute(ren_client.method(3));
            let ren_rel: RenRelBufFn = std::mem::transmute(ren_client.method(4));

            let cap_ch = cap_fmt.n_channels.max(1) as usize;
            let ren_ch = ren_fmt.n_channels.max(1) as usize;
            let cap_is_f32 = cap_fmt.w_bits_per_sample == 32;
            let ren_is_f32 = ren_fmt.w_bits_per_sample == 32;
            let rate_ratio = cap_fmt.n_samples_per_sec as f32 / ren_fmt.n_samples_per_sec.max(1) as f32;
            let mut mono_buf: Vec<f32> = Vec::with_capacity(2048);

            let mut stream_err = false;
            while !stop.load(Ordering::Relaxed) {
                let mut pkt_frames = 0u32;
                if cap_next(cap_client.0 as *mut c_void, &mut pkt_frames) != 0 {
                    stream_err = true;
                    break;
                }
                while pkt_frames > 0 && !stop.load(Ordering::Relaxed) {
                    let mut data: *mut u8 = null_mut();
                    let mut got = 0u32;
                    let mut flags = 0u32;
                    if cap_get(
                        cap_client.0 as *mut c_void,
                        &mut data,
                        &mut got,
                        &mut flags,
                        null_mut(),
                        null_mut(),
                    ) != 0
                    {
                        stream_err = true;
                        break;
                    }
                    let gain = f32::from_bits(gain_bits.load(Ordering::Relaxed));
                    mono_buf.clear();
                    if flags & AUDCLNT_BUFFERFLAGS_SILENT != 0 || data.is_null() {
                        mono_buf.resize(got as usize, 0.0);
                    } else if cap_is_f32 {
                        let fslice = std::slice::from_raw_parts(data as *const f32, got as usize * cap_ch);
                        for i in 0..got as usize {
                            let mut sum = 0.0_f32;
                            for c in 0..cap_ch {
                                sum += fslice[i * cap_ch + c];
                            }
                            mono_buf.push((sum / cap_ch as f32) * gain);
                        }
                    } else {
                        let islice = std::slice::from_raw_parts(data as *const i16, got as usize * cap_ch);
                        for i in 0..got as usize {
                            let mut sum = 0.0_f32;
                            for c in 0..cap_ch {
                                sum += islice[i * cap_ch + c] as f32 / 32768.0;
                            }
                            mono_buf.push((sum / cap_ch as f32) * gain);
                        }
                    }
                    let _ = cap_rel(cap_client.0 as *mut c_void, got);

                    if !mono_buf.is_empty() {
                        let out_frames_want = ((mono_buf.len() as f32) / rate_ratio.max(0.25))
                            .round()
                            .max(1.0) as u32;
                        let mut padding = 0u32;
                        if ren_pad(ren_ac.0 as *mut c_void, &mut padding) == 0 {
                            let avail = ren_buf_frames.saturating_sub(padding);
                            let write_n = out_frames_want.min(avail);
                            if write_n > 0 {
                                let mut out_p: *mut u8 = null_mut();
                                if ren_get(ren_client.0 as *mut c_void, write_n, &mut out_p) == 0
                                    && !out_p.is_null()
                                {
                                    if ren_is_f32 {
                                        let out = std::slice::from_raw_parts_mut(
                                            out_p as *mut f32,
                                            write_n as usize * ren_ch,
                                        );
                                        for i in 0..write_n as usize {
                                            let src_i = ((i as f32 * rate_ratio).floor() as usize)
                                                .min(mono_buf.len() - 1);
                                            let s = mono_buf[src_i].clamp(-0.98, 0.98);
                                            for c in 0..ren_ch {
                                                out[i * ren_ch + c] = s;
                                            }
                                        }
                                    } else {
                                        let out = std::slice::from_raw_parts_mut(
                                            out_p as *mut i16,
                                            write_n as usize * ren_ch,
                                        );
                                        for i in 0..write_n as usize {
                                            let src_i = ((i as f32 * rate_ratio).floor() as usize)
                                                .min(mono_buf.len() - 1);
                                            let s = (mono_buf[src_i].clamp(-0.98, 0.98) * 32767.0)
                                                .round() as i16;
                                            for c in 0..ren_ch {
                                                out[i * ren_ch + c] = s;
                                            }
                                        }
                                    }
                                    let _ = ren_rel(ren_client.0 as *mut c_void, write_n, 0);
                                }
                            }
                        }
                    }

                    if cap_next(cap_client.0 as *mut c_void, &mut pkt_frames) != 0 {
                        stream_err = true;
                        break;
                    }
                }
                if stream_err {
                    break;
                }
                std::thread::sleep(Duration::from_millis(6));
            }

            let _ = stop_c(cap_ac.0 as *mut c_void);
            let _ = stop_r(ren_ac.0 as *mut c_void);
            if stream_err {
                Err("Sidetone stream interrupted; recovering.".to_string())
            } else {
                Ok(())
            }
        }
    }

    /// Lightweight read-only shared-mode WASAPI capture tap solely for keeping live
    /// microphone level meters active while FirmX is open and Sidetone is off.
    /// Never modifies endpoint volume, mute, format, or APO settings.
    pub struct MicMeterTap {
        active_id: Option<String>,
        stop_flag: Arc<AtomicBool>,
        peak_bits: Arc<AtomicU32>,
        last_fail_at: Option<std::time::Instant>,
        thread: Option<JoinHandle<()>>,
    }

    impl MicMeterTap {
        pub fn new() -> Self {
            Self {
                active_id: None,
                stop_flag: Arc::new(AtomicBool::new(false)),
                peak_bits: Arc::new(AtomicU32::new(0.0_f32.to_bits())),
                last_fail_at: None,
                thread: None,
            }
        }

        pub fn peak(&self) -> f32 {
            f32::from_bits(self.peak_bits.load(Ordering::Relaxed)).clamp(0.0, 1.0)
        }

        pub fn ensure_running(&mut self, capture_id: &str) {
            if self.active_id.as_deref() == Some(capture_id) {
                if self.thread.as_ref().is_some_and(|h| !h.is_finished()) {
                    return;
                }
                if self
                    .last_fail_at
                    .is_some_and(|t| t.elapsed() < Duration::from_millis(1500))
                {
                    return;
                }
            }
            self.stop();
            self.stop_flag.store(false, Ordering::SeqCst);
            self.peak_bits.store(0.0_f32.to_bits(), Ordering::Relaxed);
            let id_owned = capture_id.to_string();
            let id_thread = id_owned.clone();
            let stop = Arc::clone(&self.stop_flag);
            let peak_bits = Arc::clone(&self.peak_bits);
            match std::thread::Builder::new()
                .name("firmx-mic-meter".to_string())
                .spawn(move || {
                    let _com = ComGuard::init();
                    let _ = run_meter_loop(&id_thread, &stop, &peak_bits);
                    peak_bits.store(0.0_f32.to_bits(), Ordering::Relaxed);
                }) {
                Ok(h) => {
                    self.active_id = Some(id_owned);
                    self.last_fail_at = None;
                    self.thread = Some(h);
                }
                Err(_) => {
                    self.last_fail_at = Some(std::time::Instant::now());
                }
            }
        }

        pub fn stop(&mut self) {
            self.stop_flag.store(true, Ordering::SeqCst);
            if let Some(h) = self.thread.take() {
                let _ = h.join();
            }
            self.active_id = None;
            self.peak_bits.store(0.0_f32.to_bits(), Ordering::Relaxed);
        }
    }

    impl Drop for MicMeterTap {
        fn drop(&mut self) {
            self.stop();
        }
    }

    fn run_meter_loop(
        capture_id: &str,
        stop: &Arc<AtomicBool>,
        peak_bits: &Arc<AtomicU32>,
    ) -> Result<(), String> {
        unsafe {
            let en = create_enumerator().ok_or("Core Audio unavailable")?;
            let cap_dev = get_device_by_id(&en, capture_id).ok_or("Mic endpoint not found")?;
            let cap_ac = activate(&cap_dev, &IID_IAUDIO_CLIENT).ok_or("Mic client failed")?;

            type GetMixFmtFn = unsafe extern "system" fn(*mut c_void, *mut *mut WAVEFORMATEX) -> i32;
            type InitFn = unsafe extern "system" fn(*mut c_void, i32, u32, i64, i64, *const WAVEFORMATEX, *const c_void) -> i32;
            type VoidFn = unsafe extern "system" fn(*mut c_void) -> i32;
            type GetServiceFn = unsafe extern "system" fn(*mut c_void, *const windows_sys::core::GUID, *mut *mut c_void) -> i32;
            type CapGetBufFn = unsafe extern "system" fn(*mut c_void, *mut *mut u8, *mut u32, *mut u32, *mut u64, *mut u64) -> i32;
            type CapRelBufFn = unsafe extern "system" fn(*mut c_void, u32) -> i32;
            type NextPktFn = unsafe extern "system" fn(*mut c_void, *mut u32) -> i32;

            let get_mix_c: GetMixFmtFn = std::mem::transmute(cap_ac.method(8));
            let mut cap_fmt_p: *mut WAVEFORMATEX = null_mut();
            if get_mix_c(cap_ac.0 as *mut c_void, &mut cap_fmt_p) != 0 || cap_fmt_p.is_null() {
                return Err("Mix format failed".to_string());
            }
            let cap_fmt = *cap_fmt_p;
            let init_c: InitFn = std::mem::transmute(cap_ac.method(3));
            let hr_c = init_c(
                cap_ac.0 as *mut c_void,
                AUDCLNT_SHAREMODE_SHARED,
                0,
                400_000, // 40 ms lightweight passive monitoring buffer
                0,
                cap_fmt_p,
                null(),
            );
            CoTaskMemFree(cap_fmt_p as *const c_void);
            if hr_c != 0 {
                return Err(format!("Mic meter init failed: 0x{hr_c:08X}"));
            }

            let gs_c: GetServiceFn = std::mem::transmute(cap_ac.method(14));
            let mut cc_raw: *mut c_void = null_mut();
            let _ = gs_c(cap_ac.0 as *mut c_void, &IID_IAUDIO_CAPTURE_CLIENT, &mut cc_raw);
            let Some(cap_client) = ComPtr::from_raw(cc_raw) else {
                return Err("Capture client missing".to_string());
            };
            let start_c: VoidFn = std::mem::transmute(cap_ac.method(10));
            let stop_c: VoidFn = std::mem::transmute(cap_ac.method(11));
            if start_c(cap_ac.0 as *mut c_void) != 0 {
                return Err("Mic meter start failed".to_string());
            }

            let cap_get: CapGetBufFn = std::mem::transmute(cap_client.method(3));
            let cap_rel: CapRelBufFn = std::mem::transmute(cap_client.method(4));
            let cap_next: NextPktFn = std::mem::transmute(cap_client.method(5));
            let cap_ch = cap_fmt.n_channels.max(1) as usize;
            let cap_is_f32 = cap_fmt.w_bits_per_sample == 32;
            let mut cur_peak = 0.0_f32;

            while !stop.load(Ordering::Relaxed) {
                let mut pkt_frames = 0u32;
                if cap_next(cap_client.0 as *mut c_void, &mut pkt_frames) != 0 {
                    break;
                }
                let mut saw_packet = false;
                while pkt_frames > 0 && !stop.load(Ordering::Relaxed) {
                    saw_packet = true;
                    let mut data_p: *mut u8 = null_mut();
                    let mut got = 0u32;
                    let mut flags = 0u32;
                    let mut dev_pos = 0u64;
                    let mut qpc = 0u64;
                    if cap_get(
                        cap_client.0 as *mut c_void,
                        &mut data_p,
                        &mut got,
                        &mut flags,
                        &mut dev_pos,
                        &mut qpc,
                    ) != 0
                    {
                        break;
                    }
                    if got > 0 {
                        let mut pmax = 0.0_f32;
                        if (flags & AUDCLNT_BUFFERFLAGS_SILENT) == 0 && !data_p.is_null() {
                            let n = got as usize * cap_ch;
                            if cap_is_f32 {
                                let sl = std::slice::from_raw_parts(data_p as *const f32, n);
                                for &s in sl {
                                    let a = s.abs();
                                    if a.is_finite() && a > pmax {
                                        pmax = a;
                                    }
                                }
                            } else {
                                let sl = std::slice::from_raw_parts(data_p as *const i16, n);
                                for &s in sl {
                                    let a = (s as f32).abs() / 32768.0;
                                    if a > pmax {
                                        pmax = a;
                                    }
                                }
                            }
                        }
                        cur_peak = if pmax >= cur_peak {
                            pmax.min(1.0)
                        } else {
                            cur_peak * 0.72 + pmax * 0.28
                        };
                        peak_bits.store(cur_peak.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
                    }
                    let _ = cap_rel(cap_client.0 as *mut c_void, got);
                    if cap_next(cap_client.0 as *mut c_void, &mut pkt_frames) != 0 {
                        break;
                    }
                }
                if !saw_packet {
                    cur_peak *= 0.85;
                    peak_bits.store(cur_peak.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
                }
                std::thread::sleep(Duration::from_millis(12));
            }
            let _ = stop_c(cap_ac.0 as *mut c_void);
            Ok(())
        }
    }
}

/// Extracts a crisp `32x32` premultiplied-alpha RGBA icon directly from a running Windows
/// executable's embedded resources (zero disk storage; cached once per unique `.exe` path
/// in GPU texture memory). Uses two-pass black/white `DrawIconEx` so both modern 32-bit
/// alpha icons and legacy 24-bit masked icons render cleanly without black halos.
pub fn extract_exe_icon_rgba(exe_path: &str) -> Option<(usize, usize, Vec<u8>)> {
    use core::ffi::c_void;
    use std::mem::{size_of, zeroed};
    use std::ptr::null_mut;
    use windows_sys::Win32::Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, SelectObject,
        BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP,
    };
    use windows_sys::Win32::UI::Shell::{
        ExtractIconExW, SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyIcon, DrawIconEx, DI_NORMAL, HICON};

    if exe_path.is_empty() {
        return None;
    }
    let wide_path: Vec<u16> = exe_path.encode_utf16().chain(std::iter::once(0)).collect();
    const SZ: usize = 32;

    unsafe {
        // Safely initialize STA COM on calling thread before SHGetFileInfoW (Bug #5 fix)
        let hr = windows_sys::Win32::System::Com::CoInitializeEx(
            std::ptr::null(),
            (windows_sys::Win32::System::Com::COINIT_APARTMENTTHREADED
                | windows_sys::Win32::System::Com::COINIT_DISABLE_OLE1DDE) as u32,
        );
        struct CoUninit(bool);
        impl Drop for CoUninit {
            fn drop(&mut self) {
                if self.0 {
                    unsafe { windows_sys::Win32::System::Com::CoUninitialize() };
                }
            }
        }
        let _com_guard = CoUninit(hr == 0 || hr == 1);

        let mut hicon: HICON = null_mut();
        let mut shfi: SHFILEINFOW = zeroed();
        if SHGetFileInfoW(
            wide_path.as_ptr(),
            0,
            &mut shfi,
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        ) != 0
            && !shfi.hIcon.is_null()
        {
            hicon = shfi.hIcon;
        }
        if hicon.is_null() {
            let mut large: HICON = null_mut();
            let got = ExtractIconExW(wide_path.as_ptr(), 0, &mut large, null_mut(), 1);
            if got > 0 && !large.is_null() {
                hicon = large;
            }
        }
        if hicon.is_null() {
            return None;
        }

        let hdc = CreateCompatibleDC(null_mut());
        if hdc.is_null() {
            DestroyIcon(hicon);
            return None;
        }

        let mut bmi: BITMAPINFO = zeroed();
        bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = SZ as i32;
        bmi.bmiHeader.biHeight = -(SZ as i32); // top-down
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;

        let render_on = |bg: u8| -> Option<Vec<u8>> {
            let mut bits: *mut c_void = null_mut();
            let hbm: HBITMAP =
                CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if hbm.is_null() || bits.is_null() {
                if !hbm.is_null() {
                    DeleteObject(hbm as _);
                }
                return None;
            }
            let slice = std::slice::from_raw_parts_mut(bits as *mut u8, SZ * SZ * 4);
            slice.fill(bg);
            let old = SelectObject(hdc, hbm as _);
            let ok = DrawIconEx(
                hdc,
                0,
                0,
                hicon,
                SZ as i32,
                SZ as i32,
                0,
                null_mut(),
                DI_NORMAL,
            );
            GdiFlush();
            let copy = if ok != 0 { Some(slice.to_vec()) } else { None };
            SelectObject(hdc, old);
            DeleteObject(hbm as _);
            copy
        };

        let on_black = render_on(0);
        let on_white = render_on(255);
        DeleteDC(hdc);
        DestroyIcon(hicon);

        let (blk, wht) = (on_black?, on_white?);
        let mut rgba = vec![0u8; SZ * SZ * 4];
        let mut any_visible = false;
        for i in 0..(SZ * SZ) {
            let o = i * 4;
            // Two-pass exact alpha recovery: on black C_b = fg*a, on white C_w = fg*a + 255*(1-a)
            let db = wht[o].saturating_sub(blk[o]) as u16;
            let dg = wht[o + 1].saturating_sub(blk[o + 1]) as u16;
            let dr = wht[o + 2].saturating_sub(blk[o + 2]) as u16;
            let inv_a = ((dr + dg + db + 1) / 3).min(255) as u8;
            let a = 255u8.saturating_sub(inv_a);
            if a > 8 {
                any_visible = true;
            }
            // Premultiplied BGRA -> straight-ish premultiplied RGBA clamped to alpha
            rgba[o] = blk[o + 2].min(a);
            rgba[o + 1] = blk[o + 1].min(a);
            rgba[o + 2] = blk[o].min(a);
            rgba[o + 3] = a;
        }
        if any_visible {
            Some((SZ, SZ, rgba))
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::core_audio::{EndpointInfo, Whg03pAudioProbe};
    use super::HeadsetLinkMode;

    fn mk_ep(id: &str, mode: HeadsetLinkMode, is_hands_free: bool, is_default: bool) -> EndpointInfo {
        EndpointInfo {
            id: id.to_string(),
            name: id.to_string(),
            mode,
            is_whg03p: mode != HeadsetLinkMode::Disconnected,
            is_hands_free,
            vol_scalar: 0.5,
            vol_db: -10.0,
            muted: false,
            is_default,
            sample_rate_hz: 48_000,
            channels: 2,
            bits_per_sample: 16,
            has_ms_home_theater_apo: false,
        }
    }

    #[test]
    fn tri_mode_endpoint_picker_prioritizes_active_mode_and_stereo() {
        let probe = Whg03pAudioProbe {
            renders: vec![
                mk_ep("dongle_24g", HeadsetLinkMode::Wireless24G, false, true),
                mk_ep("wired_usb", HeadsetLinkMode::WiredUsb, false, false),
                mk_ep("bt_hfp_mono", HeadsetLinkMode::Bluetooth, true, false),
                mk_ep("bt_a2dp_stereo", HeadsetLinkMode::Bluetooth, false, false),
            ],
            captures: vec![
                mk_ep("mic_24g", HeadsetLinkMode::Wireless24G, false, true),
                mk_ep("mic_wired", HeadsetLinkMode::WiredUsb, false, false),
                mk_ep("mic_bt", HeadsetLinkMode::Bluetooth, true, false),
            ],
            all_renders: vec![
                mk_ep("other_speakers", HeadsetLinkMode::Disconnected, false, true),
            ],
            all_captures: vec![
                mk_ep("other_mic", HeadsetLinkMode::Disconnected, false, true),
            ],
            has_wired_endpoint: true,
            has_dongle_endpoint: true,
            has_bt_endpoint: true,
            dongle_is_default: true,
            bt_a2dp_is_default: false,
            dongle_render_id: Some("dongle_24g".to_string()),
            bt_render_id: Some("bt_a2dp_stereo".to_string()),
            dongle_peak: 0.0,
            bt_a2dp_peak: 0.0,
            boom_audio_present: false,
        };

        assert_eq!(
            probe.pick_render(HeadsetLinkMode::WiredUsb).unwrap().id,
            "wired_usb"
        );
        assert_eq!(
            probe.pick_capture(HeadsetLinkMode::WiredUsb).unwrap().id,
            "mic_wired"
        );
        assert_eq!(
            probe.pick_render(HeadsetLinkMode::Bluetooth).unwrap().id,
            "bt_a2dp_stereo"
        );
        assert_eq!(
            probe.pick_render(HeadsetLinkMode::Wireless24G).unwrap().id,
            "dongle_24g"
        );
        assert_eq!(
            probe.pick_default_render().unwrap().id,
            "other_speakers"
        );
    }

    #[test]
    fn exe_icon_extractor_decodes_real_windows_executable_icon() {
        let win_dir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".to_string());
        let explorer = format!(r"{win_dir}\explorer.exe");
        let (w, h, rgba) = super::extract_exe_icon_rgba(&explorer)
            .expect("explorer.exe should provide a valid 32x32 Windows icon");
        assert_eq!((w, h), (32, 32));
        assert_eq!(rgba.len(), 32 * 32 * 4);
        let opaque = rgba.chunks_exact(4).filter(|p| p[3] > 180).count();
        assert!(opaque >= 120, "extracted icon looks empty (opaque={opaque})");
    }

    #[test]
    fn bt_switch_to_24g_ignores_stale_pnp_connection() {
        use super::Whg03pLinkSignals;

        // Switching BT -> 2.4GHz drops BT audio endpoint immediately while BT PnP lingers ~15s.
        assert_eq!(
            super::resolve_whg03p_link_mode(Whg03pLinkSignals {
                dongle_present: true,
                bt_pnp_connected: true,
                ..Default::default()
            }),
            HeadsetLinkMode::Wireless24G
        );
        // Connecting Bluetooth while 2.4GHz dongle is plugged in immediately switches to Bluetooth
        // (both when Windows makes BT default and when user selects BT output, even if child PnP
        // service nodes report False).
        assert_eq!(
            super::resolve_whg03p_link_mode(Whg03pLinkSignals {
                dongle_present: true,
                bt_audio_active: true,
                bt_a2dp_is_default: true,
                ..Default::default()
            }),
            HeadsetLinkMode::Bluetooth
        );
        assert_eq!(
            super::resolve_whg03p_link_mode(Whg03pLinkSignals {
                dongle_present: true,
                bt_audio_active: true,
                dongle_is_default: true,
                user_target_is_bt: true,
                ..Default::default()
            }),
            HeadsetLinkMode::Bluetooth
        );
        // Even if neither WHG03P endpoint is Windows default (e.g. Realtek Speakers is default),
        // an active Bluetooth A2DP endpoint still reports Bluetooth mode.
        assert_eq!(
            super::resolve_whg03p_link_mode(Whg03pLinkSignals {
                dongle_present: true,
                bt_audio_active: true,
                ..Default::default()
            }),
            HeadsetLinkMode::Bluetooth
        );
        // When BT endpoint lingers after switching back to 2.4GHz, Windows moving default back
        // to 2.4GHz snaps immediately to Wireless24G!
        assert_eq!(
            super::resolve_whg03p_link_mode(Whg03pLinkSignals {
                dongle_present: true,
                bt_audio_active: true,
                dongle_is_default: true,
                bt_a2dp_is_default: false,
                ..Default::default()
            }),
            HeadsetLinkMode::Wireless24G
        );
        // Live audio playing on 2.4GHz while BT is silent and not default snaps immediately to 2.4GHz!
        assert_eq!(
            super::resolve_whg03p_link_mode(Whg03pLinkSignals {
                dongle_present: true,
                bt_audio_active: true,
                dongle_audio_playing: true,
                bt_audio_playing: false,
                ..Default::default()
            }),
            HeadsetLinkMode::Wireless24G
        );
        // Wired USB-C always wins when cable is plugged in.
        assert_eq!(
            super::resolve_whg03p_link_mode(Whg03pLinkSignals {
                wired_present: true,
                dongle_present: true,
                bt_audio_active: true,
                bt_pnp_connected: true,
                bt_a2dp_is_default: true,
                ..Default::default()
            }),
            HeadsetLinkMode::WiredUsb
        );
        // Without dongle, raw BT PnP connected still falls back to Bluetooth.
        assert_eq!(
            super::resolve_whg03p_link_mode(Whg03pLinkSignals {
                bt_pnp_connected: true,
                ..Default::default()
            }),
            HeadsetLinkMode::Bluetooth
        );
        assert_eq!(
            super::resolve_whg03p_link_mode(Whg03pLinkSignals::default()),
            HeadsetLinkMode::Disconnected
        );
    }

    #[test]
    fn core_audio_endpoint_notifier_registers_and_unregisters_cleanly() {
        let _com = super::core_audio::ComGuard::init();
        let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (tx, _rx) = std::sync::mpsc::channel();
        let guard = super::core_audio::AudioEndpointNotifierGuard::register(flag, tx);
        assert!(guard.is_some(), "IMMNotificationClient registration must succeed on Windows");
        drop(guard);
    }

    #[test]
    fn friendly_app_names_use_original_product_descriptions() {
        use super::core_audio::friendly_app_name_from_exe_and_desc;
        assert_eq!(
            friendly_app_name_from_exe_and_desc("msedgewebview2", None, None),
            "Microsoft Edge WebView2"
        );
        assert_eq!(
            friendly_app_name_from_exe_and_desc("msedge", Some("Microsoft Edge"), None),
            "Microsoft Edge"
        );
        assert_eq!(
            friendly_app_name_from_exe_and_desc("chrome", None, None),
            "Google Chrome"
        );
        assert_eq!(
            friendly_app_name_from_exe_and_desc("steamwebhelper", Some("Steam Client WebHelper"), None),
            "Steam"
        );
        assert_eq!(
            friendly_app_name_from_exe_and_desc("obs64", None, None),
            "OBS Studio"
        );
        assert_eq!(
            friendly_app_name_from_exe_and_desc(
                "custom_synth",
                Some("Serum Synthesizer"),
                Some("Xfer Records")
            ),
            "Serum Synthesizer"
        );
        assert_eq!(
            friendly_app_name_from_exe_and_desc("custom_synth", Some("Application"), Some("My Studio App")),
            "My Studio App"
        );
    }

    #[test]
    fn boom3d_driver_inf_parser_and_script_are_accurate() {
        let sample = "\
Published Name:     oem12.inf
Original Name:      realtek.inf
Provider Name:      Realtek
Class Name:         MEDIA

Published Name:     oem39.inf
Original Name:      boomvad.inf
Provider Name:      Global Delight
Class Name:         MEDIA
Driver Version:     03/09/2023 16.51.4.105
";
        assert_eq!(super::parse_boom_driver_infs(sample), vec!["oem39.inf"]);
        let script = super::build_boom3d_uninstall_script(std::path::Path::new("C:\\Temp\\m.txt"));
        assert!(script.contains("boomvad"));
        assert!(script.contains("pnputil /remove-device"));
        assert!(script.contains("pnputil /delete-driver"));
    }

    #[test]
    fn whg03p_mic_fix_script_targets_voca_and_usb_suspend_without_touching_eq_apo() {
        let script = super::build_whg03p_mic_fix_script(Some(
            "{0.0.1.00000000}.{8d9a0a30-0100-4ef2-9906-e02050657a67}",
        ));
        assert!(script.contains("VID_292B&PID_F112"));
        assert!(script.contains("DeviceSelectiveSuspended"));
        assert!(script.contains("VocaEffectPack"));
        assert!(script.contains("{9e6136e0-57ab-4949-b57a-3627be142855},100"));
        assert!(script.contains("{8d9a0a30-0100-4ef2-9906-e02050657a67}"));
        // Must NEVER remove Equalizer APO keys
        assert!(!script.contains("EACD2258-FCAC-4FF4-B36D-419E924A6D79"));
    }

    #[test]
    fn switching_output_device_isolates_per_device_rob3d_profiles() {
        let mut dev_a = crate::audio_dsp::HeadsetSettings::default();
        dev_a.target_render_id = Some("dev-a".to_string());
        dev_a.surround_mode = crate::audio_dsp::SurroundMode::Tactical71;
        dev_a.ambience_enabled = true;
        dev_a.pitch_enabled = true;
        dev_a.pitch_semitones = -1.53;
        dev_a.speaker_mask = 0b0011_1111;

        let mut dev_b = crate::audio_dsp::HeadsetSettings::default();
        dev_b.surround_mode = crate::audio_dsp::SurroundMode::Off;
        dev_b.ambience_enabled = false;
        dev_b.pitch_enabled = false;
        dev_b.pitch_semitones = 0.0;
        dev_b.speaker_mask = robx_dsp::SPK_ALL;
        dev_a.device_profiles.insert(
            "dev-b".to_string(),
            crate::audio_dsp::DeviceAudioProfile::from_settings(&dev_b),
        );

        // Simulate UI sending stale dev-a FX fields along with the new target_render_id = dev-b
        let mut incoming = dev_a.clone();
        incoming.target_render_id = Some("dev-b".to_string());
        incoming.ambience_enabled = true;
        let (render_changed, target_changed) =
            super::prepare_settings_for_apply(&mut dev_a, &incoming);
        assert!(render_changed);
        assert!(target_changed);
        assert_eq!(dev_a.target_render_id.as_deref(), Some("dev-b"));

        // Now refresh_all switches dev-a -> dev-b
        assert!(super::apply_per_device_switch(
            &mut dev_a,
            None,
            Some("dev-a"),
            Some("dev-b")
        ));
        assert_eq!(dev_a.surround_mode, crate::audio_dsp::SurroundMode::Off);
        assert!(!dev_a.ambience_enabled);
        assert!(!dev_a.pitch_enabled);
        assert_eq!(dev_a.speaker_mask, robx_dsp::SPK_ALL);
        // dev-a's original FX were preserved under dev-a!
        let saved_a = dev_a.device_profiles.get("dev-a").unwrap();
        assert_eq!(
            saved_a.surround_mode,
            crate::audio_dsp::SurroundMode::Tactical71
        );
        assert!(saved_a.ambience_enabled);
        assert!(saved_a.pitch_enabled);
        assert_eq!(saved_a.speaker_mask, 0b0011_1111);
    }

    #[test]
    fn cue_mixer_crossfades_rapid_interruptions_without_clicks_or_clipping() {
        let up = crate::audio_dsp::build_volume_sfx_wav_stereo_48k(
            crate::audio_dsp::VolumeSfxKind::StepUp,
        );
        let dn = crate::audio_dsp::build_volume_sfx_wav_stereo_48k(
            crate::audio_dsp::VolumeSfxKind::CeilingMax,
        );
        let mut mixer = super::CueMixer::new();
        assert!(mixer.enqueue(super::CueBytes::Owned(up.clone()), 48_000, 0, false));
        let mut prev_l = 0.0_f32;
        let mut prev_r = 0.0_f32;
        let mut max_step = 0.0_f32;
        let mut max_abs = 0.0_f32;

        // Interrupt rapidly 6 times right through the middle of active waveforms
        for step in 0..4800usize {
            if step == 400 || step == 850 || step == 1200 || step == 1600 || step == 2000 {
                let w = if step % 2 == 0 { dn.clone() } else { up.clone() };
                assert!(mixer.enqueue(super::CueBytes::Owned(w), 48_000, 0, true));
            }
            let (l, r) = mixer.next_frame(48_000);
            max_step = max_step.max((l - prev_l).abs()).max((r - prev_r).abs());
            max_abs = max_abs.max(l.abs()).max(r.abs());
            prev_l = l;
            prev_r = r;
        }
        assert!(max_abs <= 0.98, "soft limiter must prevent clipping: {max_abs}");
        assert!(
            max_step < 0.12,
            "rapid cue interruption must not jump/crackle (max_step={max_step})"
        );
    }

    #[test]
    fn parse_pcm16_wav_handles_volume_and_surround_cues() {
        let wav = crate::audio_dsp::build_volume_sfx_wav_stereo_48k(
            crate::audio_dsp::VolumeSfxKind::CeilingMax,
        );
        let parsed = super::core_audio::parse_pcm16_wav(&wav).expect("valid PCM16 WAV");
        assert_eq!(parsed.0, 48_000);
        assert_eq!(parsed.1, 2);
        assert!(parsed.2.len() > 1000);
    }

    #[test]
    #[ignore]
    fn live_probe_whg03p_tri_mode() {
        let _com = super::core_audio::ComGuard::init();
        let hid = super::probe_whg03p_hid();
        let bt = super::probe_whg03p_bluetooth();
        let audio = super::core_audio::probe_whg03p_endpoints(
            hid.wired_container,
            hid.dongle_container,
            bt.container,
        );
        println!(
            "LIVE HID: wired={} ({:?}) dongle={} ({:?})",
            hid.wired_present, hid.headset_fw, hid.dongle_present, hid.dongle_fw
        );
        println!(
            "LIVE BT: connected={} battery={:?}",
            bt.connected, bt.battery_pct
        );
        println!(
            "LIVE AUDIO: wired={} dongle={} bt={} renders={} captures={}",
            audio.has_wired_endpoint,
            audio.has_dongle_endpoint,
            audio.has_bt_endpoint,
            audio.renders.len(),
            audio.captures.len()
        );
        let mode = super::resolve_whg03p_link_mode(super::Whg03pLinkSignals {
            wired_present: hid.wired_present || audio.has_wired_endpoint,
            dongle_present: hid.dongle_present || audio.has_dongle_endpoint,
            bt_audio_active: audio.has_bt_endpoint,
            bt_pnp_connected: bt.connected,
            dongle_is_default: audio.dongle_is_default,
            bt_a2dp_is_default: audio.bt_a2dp_is_default,
            user_target_is_dongle: false,
            user_target_is_bt: false,
            dongle_audio_playing: audio.dongle_peak > 0.001,
            bt_audio_playing: audio.bt_a2dp_peak > 0.0005,
        });
        println!("RESOLVED MODE: {:?} ({})", mode, mode.label());
    }
}
