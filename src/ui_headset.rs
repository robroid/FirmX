//! Obsidian monochrome studio UI for **RobX Audio Engine** (`Rob3D`, `Equalizer`,
//! `Mic Studio`, `App Mixer`, `Engine`) and the dedicated **Fantech Studio Pro WHG03P** hardware view.
//! Shares exact typography, spacing, colors, and equal-height Bento helpers with `app.rs`.

use crate::app::{
    draw_icon_bluetooth, draw_icon_usbc, draw_icon_wireless, font_med, font_reg, font_semi,
    inset_system_card, outline_button, panel_card, panel_card_equal, pill_toggle, pill_toggle_sm,
    primary_button, slider_released, status_badge_neutral, status_badge_pill,
    txt_med, txt_reg, txt_semi, ActiveDevice, FirmXApp, RobXTab, ALERT_RED, BG_HOVER, BG_STAGE,
    BG_TRACK, BG_VOID, BORDER_HAIR, BORDER_STRONG, BORDER_SUB, EMERALD, INK_DIM, INK_HIGH,
    INK_MID, INK_ON_LIGHT, INK_PURE,
};
use crate::audio_dsp::{
    DspEngineMode, EqPreset, MicEffect, SurroundMode, VolumeSfxKind, EQ_BAND_LABELS,
    SURROUND_TEST_CHANNELS, SURROUND_TEST_STEP_SECS,
};
use crate::headset::{
    extract_exe_icon_rgba, is_mic_fix_running, is_robx_engine_installing, HeadsetCommand,
    HeadsetLinkMode,
};
use eframe::egui::{
    self, pos2, vec2, Align, Align2, Color32, CornerRadius, Frame, Layout, Margin, Pos2, Rect,
    ScrollArea, Sense, Stroke, StrokeKind, Ui,
};
use robx_dsp::{SPK_ALL, SPK_LFE};
use std::time::Instant;

impl FirmXApp {
    pub(crate) fn send_hs(&self, cmd: HeadsetCommand) {
        let _ = self.hs_cmd_tx.send(cmd);
    }

    pub(crate) fn push_hs_dsp(&self, quiet: bool) {
        self.send_hs(HeadsetCommand::ApplyDspSettings {
            settings: self.hs_draft.clone(),
            quiet,
        });
    }

    pub(crate) fn push_hs_live(&self) {
        self.send_hs(HeadsetCommand::UpdateLiveDsp(self.hs_draft.clone()));
    }

    pub(crate) fn emit_volume_sfx(&mut self, prev_v: u8, next_v: u8) {
        if next_v == prev_v {
            return;
        }
        if next_v == 0 {
            self.last_vol_sfx_at = Some(Instant::now());
            self.send_hs(HeadsetCommand::PlayVolumeSfx(VolumeSfxKind::FloorZero));
            return;
        }
        if next_v == 100 {
            self.last_vol_sfx_at = Some(Instant::now());
            self.send_hs(HeadsetCommand::PlayVolumeSfx(VolumeSfxKind::CeilingMax));
            return;
        }
        let allow_tick = self
            .last_vol_sfx_at
            .map(|t| t.elapsed().as_millis() >= 52)
            .unwrap_or(true);
        if allow_tick {
            self.last_vol_sfx_at = Some(Instant::now());
            let kind = if next_v > prev_v {
                VolumeSfxKind::StepUp
            } else {
                VolumeSfxKind::StepDown
            };
            self.send_hs(HeadsetCommand::PlayVolumeSfx(kind));
        }
    }

    // =========================================================================
    // Scoped RobX Overlays (Boom 3D Conflict + Engine Setup Required)
    // =========================================================================
    pub(crate) fn ui_robx_overlays(&mut self, ctx: &egui::Context) {
        if self.active_device != ActiveDevice::RobX || self.about_open || self.hotkeys_open {
            return;
        }
        let show_boom = self.hs_snap.boom_audio_present && !self.boom_notice_dismissed;
        let apo = self.hs_snap.eq_apo.clone();
        let show_setup = !show_boom
            && !apo.ready_for_render()
            && !matches!(self.robx_tab, RobXTab::AppMixer | RobXTab::Engine);
        if !show_boom && !show_setup {
            return;
        }

        // Cover ONLY the RobX central canvas (leave left rail, top bar + Output selector & footer clickable!)
        let screen = ctx.screen_rect();
        let content_rect = Rect::from_min_max(
            pos2(screen.left() + 64.0, screen.top() + 107.0),
            pos2(screen.right(), screen.bottom() - 42.0),
        );
        if content_rect.width() < 240.0 || content_rect.height() < 200.0 {
            return;
        }

        // Subtle frosted-obsidian scrim over locked controls
        egui::Area::new(egui::Id::new("robx_scrim"))
            .order(egui::Order::Middle)
            .fixed_pos(content_rect.min)
            .show(ctx, |ui| {
                let (_, _) = ui.allocate_exact_size(content_rect.size(), Sense::click());
                ui.painter().rect_filled(
                    content_rect,
                    CornerRadius::ZERO,
                    Color32::from_rgba_unmultiplied(6, 6, 8, 198),
                );
            });

        egui::Area::new(egui::Id::new("robx_overlay_card"))
            .order(egui::Order::Foreground)
            .anchor(Align2::CENTER_CENTER, vec2(32.0, 31.0))
            .show(ctx, |ui| {
                let card_w = (content_rect.width() - 64.0).clamp(320.0, 460.0);
                Frame::NONE
                    .fill(Color32::from_rgb(14, 14, 17))
                    .stroke(Stroke::new(
                        1.0_f32,
                        if show_boom {
                            Color32::from_rgb(138, 98, 42)
                        } else {
                            BORDER_STRONG
                        },
                    ))
                    .corner_radius(CornerRadius::same(16))
                    .inner_margin(Margin::symmetric(24, 22))
                    .show(ui, |ui| {
                        ui.set_width(card_w - 48.0);
                        ui.spacing_mut().item_spacing.y = 10.0;

                        if show_boom {
                            ui.horizontal(|ui| {
                                status_badge_pill(ui, "Conflict Detected", false);
                            });
                            ui.label(txt_semi("Boom 3D Detected", 18.0, INK_PURE));
                            ui.label(txt_reg(
                                "Boom 3D's virtual audio driver is active on this PC. Uninstall or disable Boom 3D for the best sound quality and clean Rob3D / EQ processing. Running two audio engines together causes muddy audio and conflicts.",
                                12.0,
                                INK_MID,
                            ));
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                if primary_button(ui, "Uninstall Boom 3D", vec2(138.0, 30.0))
                                    .on_hover_text("Remove Boom 3D, its virtual audio driver (boomvad.inf), and leftover files (requires Admin)")
                                    .clicked()
                                {
                                    self.send_hs(HeadsetCommand::UninstallBoom3D);
                                }
                                if outline_button(ui, "Sound Settings", vec2(114.0, 30.0))
                                    .on_hover_text("Disable Boom Audio in Windows Sound")
                                    .clicked()
                                {
                                    self.send_hs(HeadsetCommand::OpenWindowsSoundSettings);
                                }
                                if outline_button(ui, "Dismiss", vec2(82.0, 30.0))
                                    .on_hover_text("Hide this notice for this session")
                                    .clicked()
                                {
                                    self.boom_notice_dismissed = true;
                                }
                            });
                        } else if !apo.installed {
                            let busy = is_robx_engine_installing();
                            ui.horizontal(|ui| {
                                status_badge_pill(ui, "Setup Required", false);
                            });
                            ui.label(txt_semi("RobX Audio Engine Setup", 18.0, INK_PURE));
                            ui.label(txt_reg(
                                "One-click setup installs the anti-cheat-safe audio engine (free, open-source Equalizer APO), attaches it to your active device, and activates Rob3D, EQ, and Mic Studio automatically. App Mixer works without it.",
                                12.0,
                                INK_MID,
                            ));
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                let lbl = if busy {
                                    "Installing..."
                                } else {
                                    "Install RobX Engine"
                                };
                                ui.add_enabled_ui(!busy, |ui| {
                                    if primary_button(ui, lbl, vec2(154.0, 30.0)).clicked() {
                                        self.send_hs(HeadsetCommand::InstallRobXEngine);
                                    }
                                });
                                if outline_button(ui, "Refresh Status", vec2(114.0, 30.0)).clicked() {
                                    self.send_hs(HeadsetCommand::Refresh);
                                }
                            });
                        } else {
                            let busy = is_robx_engine_installing();
                            ui.horizontal(|ui| {
                                status_badge_pill(ui, "Device Not Attached", false);
                            });
                            ui.label(txt_semi("Attach RobX to Your Audio Device", 18.0, INK_PURE));
                            ui.label(txt_reg(
                                "RobX Audio Engine is installed, but not attached to your active playback device yet. Click below to attach it automatically (one Administrator prompt).",
                                12.0,
                                INK_MID,
                            ));
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                let lbl = if busy {
                                    "Attaching..."
                                } else {
                                    "Attach to Device"
                                };
                                ui.add_enabled_ui(!busy, |ui| {
                                    if primary_button(ui, lbl, vec2(142.0, 30.0)).clicked() {
                                        self.send_hs(HeadsetCommand::InstallRobXEngine);
                                    }
                                });
                                if outline_button(ui, "Refresh Status", vec2(114.0, 30.0)).clicked() {
                                    self.send_hs(HeadsetCommand::Refresh);
                                }
                            });
                        }
                    });
            });
    }

    // =========================================================================
    // RobX Tab 1: Rob3D (Clean Binaural 7.1 Stage + Studio FX)
    // =========================================================================
    pub(crate) fn ui_robx_3d(&mut self, ui: &mut Ui) {
        let _ = self.ui_robx_3d_measured(ui);
    }

    pub(crate) fn ui_robx_3d_measured(&mut self, ui: &mut Ui) -> (Rect, Rect) {
        let gap = 16.0_f32;
        let avail = ui.available_width();
        let mut left = Rect::NOTHING;
        let mut right = Rect::NOTHING;
        let dsp_ready = self.hs_snap.eq_apo.ready_for_render();

        ui.add_enabled_ui(dsp_ready, |ui| {
            if avail >= 680.0 {
                let col_w = ((avail - gap) * 0.5).floor();
                let min_h = self.cached_row_h("robx_3d_row");
                let mut nat_l = 0.0_f32;
                let mut nat_r = 0.0_f32;

                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.allocate_ui_with_layout(
                        vec2(col_w, 0.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_min_width(col_w);
                            ui.set_max_width(col_w);
                            (left, nat_l) = self.ui_rob3d_stage_card(ui, min_h);
                        },
                    );
                    ui.add_space(gap);
                    ui.allocate_ui_with_layout(
                        vec2(col_w, 0.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_min_width(col_w);
                            ui.set_max_width(col_w);
                            (right, nat_r) = self.ui_rob3d_effects_card(ui, min_h);
                        },
                    );
                });
                self.sync_row_height(ui.ctx(), "robx_3d_row", nat_l, nat_r);
                self.sync_row_height(ui.ctx(), "robx_3d_stage_nat", nat_l, 0.0);
            } else {
                (left, _) = self.ui_rob3d_stage_card(ui, 0.0);
                ui.add_space(12.0);
                (right, _) = self.ui_rob3d_effects_card(ui, 0.0);
            }
        });
        (left, right)
    }

    fn ui_rob3d_stage_card(&mut self, ui: &mut Ui, min_h: f32) -> (Rect, f32) {
        let mode = self.hs_draft.surround_mode;
        let width_pct = self.hs_draft.surround_width_pct;
        let active = mode != SurroundMode::Off;

        // Evaluate active 8-channel Test 7.1 sweep, 2-step Stereo Test L/R sweep, OR single-speaker ping
        let mut active_test: Option<(usize, f32, bool)> = None; // (channel_idx, progress 0..1, is_sweep)
        if !active {
            if let Some(t0) = self.rob3d_lr_sweep_start {
                let elapsed = t0.elapsed().as_secs_f32();
                const LR_STEP: f32 = 0.68;
                if elapsed < LR_STEP {
                    active_test = Some((0, (elapsed / LR_STEP).clamp(0.0, 1.0), true)); // L (FL)
                    ui.ctx().request_repaint();
                } else if elapsed < LR_STEP * 2.0 {
                    // Trigger R ear cue right as step 1 crosses into step 2!
                    let prev_done = ui.ctx().data(|d| d.get_temp::<bool>(egui::Id::new("lr_r_fired"))).unwrap_or(false);
                    if !prev_done {
                        ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("lr_r_fired"), true));
                        self.send_hs(HeadsetCommand::PlaySurroundChannel(SURROUND_TEST_CHANNELS[2].6));
                    }
                    active_test = Some((2, ((elapsed - LR_STEP) / LR_STEP).clamp(0.0, 1.0), true)); // R (FR)
                    ui.ctx().request_repaint();
                } else {
                    self.rob3d_lr_sweep_start = None;
                    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("lr_r_fired"), false));
                }
            } else if let Some((bit, t0)) = self.rob3d_ping_spk {
                let elapsed = t0.elapsed().as_secs_f32();
                if elapsed >= 0.72 {
                    self.rob3d_ping_spk = None;
                } else if let Some(idx) = SURROUND_TEST_CHANNELS.iter().position(|c| c.6 == bit) {
                    active_test = Some((idx, (elapsed / 0.72).clamp(0.0, 1.0), false));
                    ui.ctx().request_repaint();
                }
            }
        } else if let Some(t0) = self.rob3d_sweep_start {
            let elapsed = t0.elapsed().as_secs_f32();
            let idx = (elapsed / SURROUND_TEST_STEP_SECS).floor() as usize;
            if idx >= SURROUND_TEST_CHANNELS.len() {
                self.rob3d_sweep_start = None;
            } else {
                let prog = (elapsed % SURROUND_TEST_STEP_SECS) / SURROUND_TEST_STEP_SECS;
                active_test = Some((idx, prog.clamp(0.0, 1.0), true));
                ui.ctx().request_repaint();
            }
        } else if let Some((bit, t0)) = self.rob3d_ping_spk {
            let elapsed = t0.elapsed().as_secs_f32();
            if elapsed >= 0.72 {
                self.rob3d_ping_spk = None;
            } else if let Some(idx) = SURROUND_TEST_CHANNELS.iter().position(|c| c.6 == bit) {
                active_test = Some((idx, (elapsed / 0.72).clamp(0.0, 1.0), false));
                ui.ctx().request_repaint();
            }
        }

        // Evaluate smooth non-pulsing mute fade animations per speaker (0.45 s ease-out)
        const MUTE_ANIM_SECS: f32 = 0.45;
        let mut mute_prog: [Option<f32>; 8] = [None; 8];
        for idx in 0..8 {
            if let Some(t0) = self.rob3d_mute_spk[idx] {
                let elapsed = t0.elapsed().as_secs_f32();
                if elapsed >= MUTE_ANIM_SECS {
                    self.rob3d_mute_spk[idx] = None;
                } else {
                    mute_prog[idx] = Some((elapsed / MUTE_ANIM_SECS).clamp(0.0, 1.0));
                    ui.ctx().request_repaint();
                }
            }
        }

        let base_stage_h = 166.0_f32;
        let cached_stage_nat = self.cached_row_h("robx_3d_stage_nat");
        let extra_stage = if min_h > 0.0 && cached_stage_nat > 0.0 {
            (min_h - cached_stage_nat).clamp(0.0, 120.0)
        } else {
            0.0
        };
        let stage_h = base_stage_h + extra_stage;

        let (card_rect, actual_h) = panel_card_equal(ui, min_h, |ui| {
            // Header + plain-English subtitle + live mode badge (exact 28 px height matching FX card)
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), 28.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.set_min_height(28.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.label(txt_med("ROB3D VIRTUAL 7.1 STAGE", 10.5, INK_DIM));
                        ui.label(txt_reg("360 deg directional surround for headsets.", 9.8, INK_DIM));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if mode == SurroundMode::Off {
                            status_badge_neutral(ui, "2.0 Direct");
                        } else {
                            let en_cnt = SURROUND_TEST_CHANNELS
                                .iter()
                                .filter(|c| (self.hs_draft.speaker_mask & c.6) != 0)
                                .count();
                            let lbl = format!("{en_cnt}/8 Ch");
                            if en_cnt == 8 {
                                status_badge_pill(ui, &lbl, true);
                            } else {
                                status_badge_neutral(ui, &lbl);
                            }
                        }
                    });
                },
            );
            ui.add_space(8.0);

            // 2.0 | 7.1 Surround Mode selector with crisp separator between Studio 2.0 and 7.1 modes
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                let sep_space = 11.0_f32;
                let avail_w = ui.available_width();
                let cw = ((avail_w - 15.0 - sep_space) / 4.0).floor().max(72.0);
                for (i, m) in SurroundMode::ALL.iter().copied().enumerate() {
                    if i == 1 {
                        let (sr, _) = ui.allocate_exact_size(vec2(1.0, 24.0), Sense::hover());
                        ui.painter().line_segment(
                            [pos2(sr.center().x, sr.top() + 3.0), pos2(sr.center().x, sr.bottom() - 3.0)],
                            Stroke::new(1.0_f32, BORDER_STRONG),
                        );
                    }
                    let sel = self.hs_draft.surround_mode == m;
                    let lbl = match m {
                        SurroundMode::Off => "Studio 2.0",
                        SurroundMode::Tactical71 => "Tactical 7.1",
                        SurroundMode::StudioNearfield => "Nearfield 7.1",
                        SurroundMode::Cinema71 => "Cinema 7.1",
                    };
                    if crate::app::chip_button(ui, lbl, sel, vec2(cw, 24.0))
                        .on_hover_text(m.description())
                        .clicked()
                        && !sel
                    {
                        self.rob3d_sweep_start = None;
                        self.rob3d_lr_sweep_start = None;
                        self.rob3d_ping_spk = None;
                        self.hs_draft.surround_mode = m;
                        self.push_hs_dsp(false);
                    }
                }
            });
            ui.add_space(4.0);
            ui.label(txt_reg(mode.description(), 9.7, if active { INK_MID } else { INK_DIM }));

            ui.add_space(5.0);

            // 7.1 modes: Option A (True X-Width + Radial Depth Field) over fixed reference compass.
            // Stereo mode: Option A (Focused Ear Beam + Ripple, zero flicker).
            let (rect, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), stage_h), Sense::hover());
            let depth_pct = self.hs_draft.surround_intensity_pct;
            let df = depth_pct as f32 / 100.0;
            let wf = width_pct as f32 / 100.0;
            let c = rect.center();
            let max_rx = (rect.width() * 0.36).min(176.0).max(80.0);
            let max_ry = (rect.height() * 0.35).min(80.0).max(48.0);
            let min_rx = 48.0_f32.min(max_rx - 12.0);
            let min_ry = 36.0_f32.min(max_ry - 10.0);
            let stage_rx = min_rx + wf * (max_rx - min_rx);
            let stage_ry = min_ry + df * (max_ry - min_ry);
            let lr_span = (rect.width() * 0.28).clamp(88.0, 148.0);

            // Pre-compute 7.1 speaker centers mapped cleanly to true (Width = X, Depth = Y) ellipse
            let mut spk_pts = [Pos2::ZERO; 8];
            for (idx, &(_, _, _, _, deg, _, bit)) in SURROUND_TEST_CHANNELS.iter().enumerate() {
                let rad = deg.to_radians();
                let sx = if bit == SPK_LFE { stage_rx * 0.62 } else { stage_rx };
                let sy = if bit == SPK_LFE { stage_ry * 0.66 } else { stage_ry };
                spk_pts[idx] = pos2(c.x + rad.cos() * sx, c.y + rad.sin() * sy);
            }

            // Compute smooth zero-flicker envelopes for Stereo (L / R) and 7.1 modes
            let (l_prog, r_prog) = if !active {
                if let Some((t_idx, prog, _)) = active_test {
                    let pan = SURROUND_TEST_CHANNELS[t_idx].5;
                    (
                        if pan <= 0.0 { prog.clamp(0.0, 1.0) } else { 0.0 },
                        if pan >= 0.0 { prog.clamp(0.0, 1.0) } else { 0.0 },
                    )
                } else {
                    (0.0, 0.0)
                }
            } else {
                (0.0, 0.0)
            };
            let env_smooth = |prog: f32| -> f32 {
                if prog <= 0.0 || prog >= 1.0 {
                    0.0
                } else {
                    (prog * std::f32::consts::PI).sin().clamp(0.0, 1.0).powf(0.72)
                }
            };
            let l_env = env_smooth(l_prog);
            let r_env = env_smooth(r_prog);
            let dim_l = r_env * (1.0 - l_env);
            let dim_r = l_env * (1.0 - r_env);

            let (l_glow, r_glow) = if !active {
                let base = 0.22_f32;
                (
                    (base + l_env * (1.0 - base)).clamp(0.0, 1.0),
                    (base + r_env * (1.0 - base)).clamp(0.0, 1.0),
                )
            } else if let Some((t_idx, prog, _)) = active_test {
                let env = env_smooth(prog);
                let pan = SURROUND_TEST_CHANNELS[t_idx].5;
                let lg = env * if pan <= 0.0 { 1.0 } else { (1.0 - pan).max(0.15) };
                let rg = env * if pan >= 0.0 { 1.0 } else { (1.0 + pan).max(0.15) };
                (lg, rg)
            } else {
                (0.0, 0.0)
            };

            let mut stereo_hover: Option<bool> = None; // Some(false) = L, Some(true) = R
            let mut spk_changed = false;
            let mut hovered_idx: Option<usize> = None;

            {
                let p = ui.painter();
                p.rect_filled(rect, CornerRadius::same(11), BG_VOID);
                p.rect_stroke(
                    rect,
                    CornerRadius::same(11),
                    Stroke::new(1.0_f32, BORDER_HAIR),
                    StrokeKind::Inside,
                );

                let ellipse_pts = |erx: f32, ery: f32, segs: usize| -> Vec<Pos2> {
                    (0..=segs)
                        .map(|i| {
                            let a = (i as f32 / segs as f32) * std::f32::consts::TAU;
                            pos2(c.x + a.cos() * erx, c.y + a.sin() * ery)
                        })
                        .collect()
                };

                if !active {
                    // Option A Stereo: Focused Ear Beam + Ripple (zero flicker + opposite-ear focus dim)
                    let lx = c.x - lr_span;
                    let rxp = c.x + lr_span;
                    let dash_w = 4.5_f32;
                    let gap_w = 5.0_f32;
                    let mut x = lx + 18.0;
                    while x < rxp - 18.0 {
                        let x2 = (x + dash_w).min(rxp - 18.0);
                        p.line_segment(
                            [pos2(x, c.y), pos2(x2, c.y)],
                            Stroke::new(1.0_f32, Color32::from_white_alpha(28)),
                        );
                        x += dash_w + gap_w;
                    }
                    let wave_max = (lr_span - 44.0).max(26.0);
                    let sides = [
                        (-1.0_f32, lx, c.x - 22.0, dim_l, l_env, l_prog),
                        (1.0_f32, rxp, c.x + 22.0, dim_r, r_env, r_prog),
                    ];
                    for (dir, ox, target_x, dim, env, prog) in sides {
                        for i in 1..=3 {
                            let r_arc = wave_max * (i as f32 / 3.0);
                            let base_a = ((0.14 - i as f32 * 0.025) * (1.0 - dim * 0.65) + env * 0.26)
                                .clamp(0.02, 0.85);
                            let a_mid = if dir < 0.0 { 0.0 } else { std::f32::consts::PI };
                            let pts: Vec<Pos2> = (0..=14)
                                .map(|s| {
                                    let a = a_mid - 0.78 + (s as f32 / 14.0) * 1.56;
                                    pos2(ox + a.cos() * r_arc, c.y + a.sin() * r_arc)
                                })
                                .collect();
                            p.add(egui::Shape::line(
                                pts,
                                Stroke::new(1.25_f32, INK_PURE.gamma_multiply(base_a)),
                            ));
                        }
                        if prog > 0.0 && prog < 1.0 {
                            // Horizontal glowing beam straight from clicked pill into earcup
                            let mut beam = egui::Mesh::default();
                            let half_h = 1.1_f32;
                            let c0 = INK_PURE.gamma_multiply((env * 0.78).clamp(0.0, 1.0));
                            let c1 = INK_PURE.gamma_multiply((env * 0.22).clamp(0.0, 1.0));
                            beam.colored_vertex(pos2(ox, c.y - half_h), c0);
                            beam.colored_vertex(pos2(target_x, c.y - half_h), c1);
                            beam.colored_vertex(pos2(target_x, c.y + half_h), c1);
                            beam.colored_vertex(pos2(ox, c.y + half_h), c0);
                            beam.add_triangle(0, 1, 2);
                            beam.add_triangle(0, 2, 3);
                            p.add(egui::Shape::mesh(beam));

                            // Dual staggered expanding ripple rings around the clicked pill
                            for k in 0..2 {
                                let rp2 = prog * 1.25 - k as f32 * 0.28;
                                if rp2 > 0.0 && rp2 < 1.0 {
                                    let al = ((1.0 - rp2) * 0.65).clamp(0.0, 1.0);
                                    p.circle_stroke(
                                        pos2(ox, c.y),
                                        12.0 + rp2 * 36.0,
                                        Stroke::new(1.5_f32, INK_PURE.gamma_multiply(al)),
                                    );
                                }
                            }

                            // Ease-out traveling white energy packet dot racing into the earcup
                            let tp = (prog * 1.25).min(1.0);
                            let eased = 1.0 - (1.0 - tp).powi(2);
                            let px = ox + (target_x - ox) * eased;
                            p.circle_filled(pos2(px, c.y), 4.0 * (1.0 - tp * 0.30), Color32::WHITE);
                        }
                    }
                } else {
                    // Option A: True X-Width + Radial Depth Field over fixed reference compass
                    let ref_rx = max_rx * 1.02;
                    let ref_ry = max_ry * 1.02;

                    // Soft Depth-scaled ambient acoustic room halo (nested translucent ellipses)
                    let peak_halo = 0.018 + df * 0.068;
                    for layer in 0..4 {
                        let f = 1.18 - layer as f32 * 0.19;
                        let al = peak_halo * (0.45 + layer as f32 * 0.18);
                        let pts = ellipse_pts(stage_rx * f, stage_ry * f, 44);
                        p.add(egui::Shape::convex_polygon(pts, INK_PURE.gamma_multiply(al * 0.38), Stroke::NONE));
                    }

                    // Fixed reference outer compass ellipse + 24 degree ticks
                    p.add(egui::Shape::closed_line(
                        ellipse_pts(ref_rx, ref_ry, 64),
                        Stroke::new(1.0_f32, Color32::from_white_alpha(26)),
                    ));
                    for step in 0..24 {
                        let rad = (step as f32 * 15.0).to_radians();
                        let major = step % 6 == 0;
                        let mid = step % 3 == 0;
                        let f1 = if mid { 0.94 } else { 0.98 };
                        let f2 = 1.05;
                        let alpha = if major { 68 } else if mid { 36 } else { 18 };
                        p.line_segment(
                            [
                                pos2(c.x + rad.cos() * ref_rx * f1, c.y + rad.sin() * ref_ry * f1),
                                pos2(c.x + rad.cos() * ref_rx * f2, c.y + rad.sin() * ref_ry * f2),
                            ],
                            Stroke::new(if major { 1.2_f32 } else { 0.85_f32 }, Color32::from_white_alpha(alpha)),
                        );
                    }

                    // Ghost dashed recommended sweet-spot ellipse for the active mode
                    if let Some((rec_d, rec_w)) = mode.recommended_depth_width() {
                        let rec_rx = min_rx + (rec_w as f32 / 100.0) * (max_rx - min_rx);
                        let rec_ry = min_ry + (rec_d as f32 / 100.0) * (max_ry - min_ry);
                        let segs = 36usize;
                        for s in 0..segs {
                            let a0 = (s as f32 / segs as f32) * std::f32::consts::TAU;
                            let a1 = ((s as f32 + 0.52) / segs as f32) * std::f32::consts::TAU;
                            p.line_segment(
                                [
                                    pos2(c.x + a0.cos() * rec_rx, c.y + a0.sin() * rec_ry),
                                    pos2(c.x + a1.cos() * rec_rx, c.y + a1.sin() * rec_ry),
                                ],
                                Stroke::new(1.0_f32, Color32::from_white_alpha(52)),
                            );
                        }
                    }

                    // Live active stage ellipse (Width = horizontal radius, Depth = vertical radius)
                    p.add(egui::Shape::closed_line(
                        ellipse_pts(stage_rx, stage_ry, 64),
                        Stroke::new(1.3_f32, Color32::from_white_alpha(118)),
                    ));

                    // Cardinal crosshairs across full reference frame
                    let ch_col = Color32::from_white_alpha(20);
                    p.line_segment([pos2(c.x - ref_rx - 10.0, c.y), pos2(c.x + ref_rx + 10.0, c.y)], Stroke::new(0.9_f32, ch_col));
                    p.line_segment([pos2(c.x, c.y - ref_ry - 8.0), pos2(c.x, c.y + ref_ry + 8.0)], Stroke::new(0.9_f32, ch_col));

                    // Crisp azimuth & axis readouts clear of speaker pills
                    let az_col = Color32::from_rgb(102, 108, 126);
                    p.text(
                        pos2(c.x, rect.top() + 8.5),
                        Align2::CENTER_CENTER,
                        format!("0° · D {depth_pct}%"),
                        font_semi(8.2),
                        az_col,
                    );
                    p.text(
                        pos2(c.x, rect.bottom() - 8.5),
                        Align2::CENTER_CENTER,
                        "180°",
                        font_semi(8.2),
                        az_col,
                    );
                    p.text(
                        pos2(c.x - ref_rx - 22.0, c.y),
                        Align2::CENTER_CENTER,
                        "-90°",
                        font_semi(8.2),
                        az_col,
                    );
                    p.text(
                        pos2(c.x + ref_rx + 22.0, c.y),
                        Align2::CENTER_CENTER,
                        "+90°",
                        font_semi(8.2),
                        az_col,
                    );
                    p.text(
                        pos2((c.x - stage_rx - 24.0).max(rect.left() + 12.0), c.y - 16.0),
                        Align2::CENTER_CENTER,
                        "W",
                        font_semi(8.0),
                        Color32::from_white_alpha(86),
                    );
                    p.text(
                        pos2((c.x + stage_rx + 24.0).min(rect.right() - 12.0), c.y - 16.0),
                        Align2::CENTER_CENTER,
                        "W",
                        font_semi(8.0),
                        Color32::from_white_alpha(86),
                    );

                    // Glowing elliptical sector wedge cone during active Test 7.1 sweep / click ping
                    if let Some((t_idx, prog, _)) = active_test {
                        let (_, _, _, _, deg, _, bit) = SURROUND_TEST_CHANNELS[t_idx];
                        let env = (prog * std::f32::consts::PI).sin().clamp(0.0, 1.0);
                        let is_lfe = bit == SPK_LFE;
                        let cone_rx = stage_rx * 1.12;
                        let cone_ry = stage_ry * 1.12;
                        let (cr, cg, cb) = if is_lfe { (251u8, 191u8, 36u8) } else { (247u8, 248u8, 250u8) };
                        let center_a = (env * if is_lfe { 96.0 } else { 70.0 }).round() as u8;
                        let spread = if is_lfe { std::f32::consts::PI } else { 0.44 };
                        let rad_mid = deg.to_radians();
                        let segs = if is_lfe { 32 } else { 14 };

                        let mut fan = egui::Mesh::default();
                        let c_idx = fan.vertices.len() as u32;
                        fan.colored_vertex(c, Color32::from_rgba_unmultiplied(cr, cg, cb, center_a));
                        for s in 0..=segs {
                            let t = s as f32 / segs as f32;
                            let a = rad_mid - spread + t * (2.0 * spread);
                            let pt = pos2(c.x + a.cos() * cone_rx, c.y + a.sin() * cone_ry);
                            fan.colored_vertex(pt, Color32::from_rgba_unmultiplied(cr, cg, cb, 0));
                        }
                        for s in 0..segs {
                            fan.add_triangle(c_idx, c_idx + 1 + s as u32, c_idx + 2 + s as u32);
                        }
                        p.add(egui::Shape::mesh(fan));
                    }

                    // Spokes, expanding acoustic wavefront rings (unmute/sweep), and smooth collapsing mute fade
                    for (idx, &(_, _, _, _, _, _, bit)) in SURROUND_TEST_CHANNELS.iter().enumerate() {
                        let np = spk_pts[idx];
                        let enabled = (self.hs_draft.speaker_mask & bit) != 0;
                        let is_testing = active_test.map(|(ti, _, _)| ti == idx).unwrap_or(false);
                        if enabled {
                            let col = if is_testing {
                                if bit == SPK_LFE {
                                    Color32::from_rgba_unmultiplied(251, 191, 36, 165)
                                } else {
                                    Color32::from_rgba_unmultiplied(247, 248, 250, 185)
                                }
                            } else {
                                Color32::from_white_alpha(20)
                            };
                            p.line_segment([c, np], Stroke::new(if is_testing { 1.8_f32 } else { 0.8_f32 }, col));
                        } else if let Some(mp) = mute_prog[idx] {
                            let eased = 1.0 - (1.0 - mp).powi(3);
                            let rem = (1.0 - eased).clamp(0.0, 1.0);
                            if rem > 0.02 {
                                let end = pos2(c.x + (np.x - c.x) * rem, c.y + (np.y - c.y) * rem);
                                p.line_segment(
                                    [c, end],
                                    Stroke::new(0.85_f32, Color32::from_white_alpha((rem * 28.0).round() as u8)),
                                );
                            }
                            let ring_r = 21.0 - eased * 9.0;
                            let ring_a = (rem * 68.0).round() as u8;
                            if ring_a > 2 {
                                p.circle_stroke(
                                    np,
                                    ring_r,
                                    Stroke::new(1.1_f32, Color32::from_white_alpha(ring_a)),
                                );
                            }
                        }
                        if let Some((t_idx, prog, _)) = active_test {
                            if t_idx == idx {
                                let is_lfe = bit == SPK_LFE;
                                let (cr, cg, cb) = if is_lfe { (251u8, 191u8, 36u8) } else { (247u8, 248u8, 250u8) };
                                for ring in 0..3 {
                                    let rp = prog * 1.45 - ring as f32 * 0.28;
                                    if rp > 0.0 && rp < 1.0 {
                                        let rad_ring = 13.0 + rp * if is_lfe { 58.0 } else { 42.0 };
                                        let al = ((1.0 - rp) * 190.0).round() as u8;
                                        p.circle_stroke(
                                            np,
                                            rad_ring,
                                            Stroke::new(
                                                1.9 * (1.0 - rp * 0.45),
                                                Color32::from_rgba_unmultiplied(cr, cg, cb, al),
                                            ),
                                        );
                                    }
                                }
                                let tp = (prog * 1.35).min(1.0);
                                let px = np.x + (c.x - np.x) * tp;
                                let py = np.y + (c.y - np.y) * tp;
                                p.circle_filled(
                                    pos2(px, py),
                                    4.0 * (1.0 - tp * 0.35),
                                    Color32::from_rgb(cr, cg, cb),
                                );
                            }
                        }
                    }
                }

                // Stylized center headphones silhouette with smooth flicker-free earcup glow & focus dim
                let head_a = if !active {
                    (1.0 - dim_l.max(dim_r) * 0.22).clamp(0.45, 1.0)
                } else {
                    1.0
                };
                p.circle_filled(c, 28.0, Color32::from_white_alpha(if active { 14 } else { 11 }));
                let band_pts: Vec<Pos2> = (0..=20)
                    .map(|i| {
                        let t = i as f32 / 20.0;
                        let a = std::f32::consts::PI * (1.0 + t);
                        pos2(c.x + a.cos() * 20.0, c.y + a.sin() * 12.0 - 2.0)
                    })
                    .collect();
                p.add(egui::Shape::line(band_pts, Stroke::new(2.5_f32, INK_PURE.gamma_multiply(head_a))));
                let draw_cup = |cx_cup: f32, glow: f32, dim: f32| {
                    let g = glow.clamp(0.0, 1.0);
                    let cup_a = (1.0 - dim * 0.38).clamp(0.48, 1.0);
                    let cup = Rect::from_center_size(pos2(cx_cup, c.y + 2.0), vec2(10.5, 22.0));
                    let fill = crate::app::lerp_color(BG_HOVER, INK_PURE, g * 0.90).gamma_multiply(cup_a);
                    let stroke = crate::app::lerp_color(INK_HIGH, INK_PURE, g).gamma_multiply(cup_a);
                    if g > 0.20 {
                        p.rect_filled(
                            cup.expand(3.0),
                            CornerRadius::same(7),
                            INK_PURE.gamma_multiply(((g - 0.20) * 0.28).clamp(0.0, 0.28)),
                        );
                    }
                    p.rect_filled(cup, CornerRadius::same(4), fill);
                    p.rect_stroke(cup, CornerRadius::same(4), Stroke::new(1.25_f32, stroke), StrokeKind::Inside);
                };
                draw_cup(c.x - 19.5, l_glow, if !active { dim_l } else { 0.0 });
                draw_cup(c.x + 19.5, r_glow, if !active { dim_r } else { 0.0 });
                p.line_segment([pos2(c.x - 4.2, c.y - 20.0), pos2(c.x, c.y - 24.5)], Stroke::new(1.4_f32, INK_PURE));
                p.line_segment([pos2(c.x, c.y - 24.5), pos2(c.x + 4.2, c.y - 20.0)], Stroke::new(1.4_f32, INK_PURE));
            }

            if !active {
                // Interactive Stereo L / R pills with smooth scale-up + outer halo + opposite dim
                let stereo_nodes = [
                    (false, "L", pos2(c.x - lr_span, c.y), l_env, dim_l, SURROUND_TEST_CHANNELS[0].6, "Left Channel (L): Direct stereo left ear\nClick to play test cue"),
                    (true, "R", pos2(c.x + lr_span, c.y), r_env, dim_r, SURROUND_TEST_CHANNELS[2].6, "Right Channel (R): Direct stereo right ear\nClick to play test cue"),
                ];
                for (is_r, code, np, env, dim, bit, tip) in stereo_nodes {
                    let sc = 1.0 + env * 0.08;
                    let node_r = Rect::from_center_size(np, vec2(34.0 * sc, 22.0 * sc));
                    let resp = ui
                        .interact(node_r, ui.id().with(("rob3d_stereo_lr", code)), Sense::click())
                        .on_hover_text(tip);
                    if resp.hovered() {
                        stereo_hover = Some(is_r);
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if resp.clicked() {
                        self.rob3d_sweep_start = None;
                        self.rob3d_lr_sweep_start = None;
                        self.rob3d_mute_spk = [None; 8];
                        self.rob3d_ping_spk = Some((bit, Instant::now()));
                        self.send_hs(HeadsetCommand::PlaySurroundChannel(bit));
                        ui.ctx().request_repaint();
                    }
                    let alpha = (1.0 - dim * 0.48).clamp(0.42, 1.0);
                    let p = ui.painter();
                    if env > 0.05 {
                        p.rect_filled(
                            node_r.expand(4.0),
                            CornerRadius::same(9),
                            INK_PURE.gamma_multiply(env * 0.22),
                        );
                    }
                    p.rect_filled(node_r, CornerRadius::same(6), INK_PURE.gamma_multiply(alpha));
                    p.rect_stroke(
                        node_r,
                        CornerRadius::same(6),
                        Stroke::new(if env > 0.1 || resp.hovered() { 1.6_f32 } else { 1.0_f32 }, INK_PURE.gamma_multiply(alpha)),
                        StrokeKind::Inside,
                    );
                    p.text(np, Align2::CENTER_CENTER, code, font_semi(10.0), INK_ON_LIGHT);
                }
            } else {
                // Interactive 7.1 Speaker Nodes
                for (idx, &(code, full_name, role, _, _, _, bit)) in SURROUND_TEST_CHANNELS.iter().enumerate() {
                    let np = spk_pts[idx];
                    let is_testing = active_test.map(|(ti, _, _)| ti == idx).unwrap_or(false);
                    let mut node_sz = if is_testing { vec2(37.0, 23.0) } else { vec2(33.0, 20.5) };
                    if let Some(mp) = mute_prog[idx] {
                        let tuck = 1.0 - (mp * std::f32::consts::PI).sin() * 0.065;
                        node_sz *= tuck;
                    }
                    let node_r = Rect::from_center_size(np, node_sz);
                    let enabled = (self.hs_draft.speaker_mask & bit) != 0;
                    let resp = ui
                        .interact(node_r, ui.id().with(("rob3d_spk", code)), Sense::click())
                        .on_hover_text(format!("{full_name} ({code}): {role}\nClick to toggle channel"));
                    if resp.hovered() {
                        hovered_idx = Some(idx);
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if resp.clicked() {
                        let was_enabled = enabled;
                        self.hs_draft.speaker_mask ^= bit;
                        self.rob3d_sweep_start = None;
                        if was_enabled {
                            if self.rob3d_ping_spk.map(|(b, _)| b == bit).unwrap_or(false) {
                                self.rob3d_ping_spk = None;
                            }
                            self.rob3d_mute_spk[idx] = Some(Instant::now());
                        } else {
                            self.rob3d_mute_spk[idx] = None;
                            self.rob3d_ping_spk = Some((bit, Instant::now()));
                            self.send_hs(HeadsetCommand::PlaySurroundChannel(bit));
                        }
                        spk_changed = true;
                        ui.ctx().request_repaint();
                    }
                    let p = ui.painter();
                    let is_lfe = bit == SPK_LFE;
                    let test_fill = if is_lfe { Color32::from_rgb(251, 191, 36) } else { INK_PURE };
                    let (fill_col, stroke_col, text_col, stroke_w) = if is_testing {
                        (test_fill, INK_PURE, INK_ON_LIGHT, 1.6_f32)
                    } else if let Some(mp) = mute_prog[idx] {
                        let eased = 1.0 - (1.0 - mp).powi(3);
                        (
                            crate::app::lerp_color(INK_PURE, BG_STAGE, eased),
                            crate::app::lerp_color(INK_PURE, BORDER_HAIR, eased),
                            crate::app::lerp_color(INK_ON_LIGHT, INK_DIM, eased),
                            1.0_f32,
                        )
                    } else if enabled {
                        (INK_PURE, INK_PURE, INK_ON_LIGHT, 1.0_f32)
                    } else {
                        (BG_STAGE, if resp.hovered() { BORDER_STRONG } else { BORDER_HAIR }, INK_DIM, 1.0_f32)
                    };
                    p.rect_filled(node_r, CornerRadius::same(6), fill_col);
                    p.rect_stroke(
                        node_r,
                        CornerRadius::same(6),
                        Stroke::new(stroke_w, stroke_col),
                        StrokeKind::Inside,
                    );
                    p.text(np, Align2::CENTER_CENTER, code, font_semi(9.4), text_col);
                }
            }
            if spk_changed {
                self.push_hs_dsp(true);
            }

            ui.add_space(7.0);

            // Active Speaker Detail Strip (Stereo L/R in Off mode, 7.1 node details in Radar modes)
            let (strip_title, strip_role, f_az, f_playing, f_enabled) = if !active {
                match stereo_hover {
                    Some(false) => ("Left Channel (L)".to_string(), "Direct stereo output to left ear", "-90°", false, true),
                    Some(true) => ("Right Channel (R)".to_string(), "Direct stereo output to right ear", "+90°", false, true),
                    None => ("Stereo (L / R)".to_string(), "Direct left & right audio with zero surround processing", "L / R", active_test.is_some(), true),
                }
            } else {
                let focus_idx = active_test
                    .map(|(ti, _, _)| ti)
                    .or(hovered_idx)
                    .unwrap_or(1);
                let (f_code, f_name, f_role, f_az, _, _, f_bit) = SURROUND_TEST_CHANNELS[focus_idx];
                let playing = active_test.map(|(ti, _, sw)| ti == focus_idx && sw).unwrap_or(false);
                let en = (self.hs_draft.speaker_mask & f_bit) != 0;
                (format!("{f_name} ({f_code})"), f_role, f_az, playing, en)
            };
            Frame::NONE
                .fill(BG_STAGE)
                .stroke(Stroke::new(
                    1.0_f32,
                    if f_playing { BORDER_STRONG } else { BORDER_HAIR },
                ))
                .corner_radius(CornerRadius::same(9))
                .inner_margin(Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 1.0;
                            ui.label(txt_semi(strip_title, 11.0, INK_PURE));
                            ui.label(txt_reg(strip_role, 9.8, INK_DIM));
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let tag = if f_playing {
                                format!("PLAYING · {f_az}")
                            } else if !f_enabled {
                                format!("MUTED · {f_az}")
                            } else {
                                f_az.to_string()
                            };
                            let (bg, brd, fg) = if f_playing {
                                (INK_PURE, INK_PURE, INK_ON_LIGHT)
                            } else if f_enabled {
                                (Color32::from_rgb(24, 25, 32), Color32::from_rgb(68, 72, 86), INK_PURE)
                            } else {
                                (BG_VOID, BORDER_SUB, INK_DIM)
                            };
                            let badge_w = if f_playing { 92.0 } else if !f_enabled { 84.0 } else { 52.0 };
                            let (br, _) = ui.allocate_exact_size(vec2(badge_w, 20.0), Sense::hover());
                            let bp = ui.painter();
                            bp.rect_filled(br, CornerRadius::same(6), bg);
                            bp.rect_stroke(br, CornerRadius::same(6), Stroke::new(0.9_f32, brd), StrokeKind::Inside);
                            bp.text(br.center(), Align2::CENTER_CENTER, tag, font_semi(9.0), fg);
                        });
                    });
                });

            ui.add_space(7.0);

            // Option 1B Compact 2-Column Spatial Sliders (Depth | Width) with per-mode Recommended markers
            let rec_dw = mode.recommended_depth_width();
            let draw_rec_notch = |ui: &Ui, resp: &egui::Response, rec_pct: u8| {
                let r = resp.rect;
                let pad = 7.0_f32;
                let x0 = r.left() + pad;
                let x1 = (r.right() - pad).max(x0 + 1.0);
                let nx = x0 + (rec_pct as f32 / 100.0) * (x1 - x0);
                let cy = r.center().y;
                ui.painter().line_segment(
                    [pos2(nx, cy - 5.5), pos2(nx, cy + 5.5)],
                    Stroke::new(1.25_f32, Color32::from_white_alpha(120)),
                );
            };
            ui.add_enabled_ui(active, |ui| {
                let avail_w = ui.available_width();
                let half_w = ((avail_w - 8.0) * 0.5).floor().max(110.0);
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    // Depth tile (explicit vertical layout inside horizontal row!)
                    ui.allocate_ui_with_layout(
                        vec2(half_w, 0.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_min_width(half_w);
                            ui.set_max_width(half_w);
                            Frame::NONE
                                .fill(BG_VOID)
                                .stroke(Stroke::new(1.0_f32, BORDER_HAIR))
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::symmetric(9, 6))
                                .show(ui, |ui| {
                                    ui.vertical(|ui| {
                                        let iw = (half_w - 18.0).max(80.0);
                                        ui.set_min_width(iw);
                                        ui.set_max_width(iw);
                                        ui.spacing_mut().item_spacing.y = 2.0;
                                        ui.horizontal(|ui| {
                                            ui.label(txt_med("Depth", 10.6, INK_HIGH))
                                                .on_hover_text("Controls how strong the 3D surround, rear wrap & room sound feel (0% = dry, 100% = full 7.1).");
                                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                if crate::app::editable_num_chip_u8(
                                                    ui,
                                                    "rob3d_depth_chip",
                                                    &mut self.hs_draft.surround_intensity_pct,
                                                    0,
                                                    100,
                                                    "%",
                                                    42.0,
                                                    19.0,
                                                    active,
                                                ) {
                                                    self.push_hs_live();
                                                    self.push_hs_dsp(true);
                                                }
                                                if let Some((rec_d, _)) = rec_dw {
                                                    let at_rec = self.hs_draft.surround_intensity_pct == rec_d;
                                                    ui.add_space(5.0);
                                                    let rec_resp = ui.add(
                                                        egui::Label::new(txt_reg(
                                                            format!("Rec {rec_d}%"),
                                                            8.9,
                                                            if at_rec { INK_DIM } else { INK_MID },
                                                        ))
                                                        .sense(Sense::click()),
                                                    )
                                                    .on_hover_text(format!("Click to snap Depth to recommended {rec_d}% for {}", mode.short_label()));
                                                    if rec_resp.hovered() && active {
                                                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                                    }
                                                    if rec_resp.clicked() && active {
                                                        self.hs_draft.surround_intensity_pct = rec_d;
                                                        self.push_hs_dsp(true);
                                                    }
                                                }
                                            });
                                        });
                                        let ri = crate::app::mono_slider_u8(
                                            ui,
                                            &mut self.hs_draft.surround_intensity_pct,
                                            0,
                                            100,
                                        );
                                        if let Some((rec_d, _)) = rec_dw {
                                            draw_rec_notch(ui, &ri, rec_d);
                                        }
                                        if ri.changed() {
                                            self.push_hs_live();
                                        }
                                        if slider_released(&ri) {
                                            self.push_hs_dsp(true);
                                        }
                                    });
                                });
                        },
                    );
                    ui.add_space(8.0);
                    // Width tile (explicit vertical layout inside horizontal row!)
                    ui.allocate_ui_with_layout(
                        vec2(half_w, 0.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_min_width(half_w);
                            ui.set_max_width(half_w);
                            Frame::NONE
                                .fill(BG_VOID)
                                .stroke(Stroke::new(1.0_f32, BORDER_HAIR))
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::symmetric(9, 6))
                                .show(ui, |ui| {
                                    ui.vertical(|ui| {
                                        let iw = (half_w - 18.0).max(80.0);
                                        ui.set_min_width(iw);
                                        ui.set_max_width(iw);
                                        ui.spacing_mut().item_spacing.y = 2.0;
                                        ui.horizontal(|ui| {
                                            ui.label(txt_med("Width", 10.6, INK_HIGH))
                                                .on_hover_text("Controls how far left & right speakers spread away from your ears (0% = close/centered, 100% = wide).");
                                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                if crate::app::editable_num_chip_u8(
                                                    ui,
                                                    "rob3d_width_chip",
                                                    &mut self.hs_draft.surround_width_pct,
                                                    0,
                                                    100,
                                                    "%",
                                                    42.0,
                                                    19.0,
                                                    active,
                                                ) {
                                                    self.push_hs_live();
                                                    self.push_hs_dsp(true);
                                                }
                                                if let Some((_, rec_w)) = rec_dw {
                                                    let at_rec = self.hs_draft.surround_width_pct == rec_w;
                                                    ui.add_space(5.0);
                                                    let rec_resp = ui.add(
                                                        egui::Label::new(txt_reg(
                                                            format!("Rec {rec_w}%"),
                                                            8.9,
                                                            if at_rec { INK_DIM } else { INK_MID },
                                                        ))
                                                        .sense(Sense::click()),
                                                    )
                                                    .on_hover_text(format!("Click to snap Width to recommended {rec_w}% for {}", mode.short_label()));
                                                    if rec_resp.hovered() && active {
                                                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                                    }
                                                    if rec_resp.clicked() && active {
                                                        self.hs_draft.surround_width_pct = rec_w;
                                                        self.push_hs_dsp(true);
                                                    }
                                                }
                                            });
                                        });
                                        let rw = crate::app::mono_slider_u8(
                                            ui,
                                            &mut self.hs_draft.surround_width_pct,
                                            0,
                                            100,
                                        );
                                        if let Some((_, rec_w)) = rec_dw {
                                            draw_rec_notch(ui, &rw, rec_w);
                                        }
                                        if rw.changed() {
                                            self.push_hs_live();
                                        }
                                        if slider_released(&rw) {
                                            self.push_hs_dsp(true);
                                        }
                                    });
                                });
                        },
                    );
                });
            });

            ui.add_space(6.0);

            // Full-width Sub-Bass Punch inset card (optional per headphones & taste)
            Frame::NONE
                .fill(BG_VOID)
                .stroke(Stroke::new(1.0_f32, BORDER_HAIR))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.horizontal(|ui| {
                            ui.label(txt_med("Sub-Bass Punch", 10.8, INK_HIGH));
                            ui.add_space(4.0);
                            ui.label(txt_reg("Optional · low-end weight", 9.6, INK_DIM));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if crate::app::editable_num_chip_u8(
                                    ui,
                                    "rob3d_bass_chip",
                                    &mut self.hs_draft.bass_boost_pct,
                                    0,
                                    100,
                                    "%",
                                    44.0,
                                    19.0,
                                    ui.is_enabled(),
                                ) {
                                    self.push_hs_live();
                                    self.push_hs_dsp(true);
                                }
                            });
                        });
                        let rb = crate::app::mono_slider_u8(ui, &mut self.hs_draft.bass_boost_pct, 0, 100);
                        if rb.changed() {
                            self.push_hs_live();
                        }
                        if slider_released(&rb) {
                            self.push_hs_dsp(true);
                        }
                    });
                });

            ui.add_space(7.0);
            // Matching bottom inset footer strip (48 px min height locks pixel-for-pixel symmetry with Stereo balance!)
            Frame::NONE
                .fill(BG_VOID)
                .stroke(Stroke::new(1.0_f32, BORDER_HAIR))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::symmetric(10, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.set_min_height(30.0);
                    ui.horizontal_centered(|ui| {
                        ui.set_min_height(30.0);
                        if !active {
                            let lr_lbl = if let Some((ti, _, true)) = active_test {
                                if ti == 0 { "Playing L..." } else { "Playing R..." }
                            } else {
                                "Test L/R"
                            };
                            if primary_button(ui, lr_lbl, vec2(102.0, 28.0))
                                .on_hover_text("Play Left -> Right stereo cue with Focused Ear Beam animation")
                                .clicked()
                            {
                                self.rob3d_sweep_start = None;
                                self.rob3d_ping_spk = None;
                                ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("lr_r_fired"), false));
                                self.rob3d_lr_sweep_start = Some(Instant::now());
                                self.send_hs(HeadsetCommand::PlaySurroundChannel(SURROUND_TEST_CHANNELS[0].6));
                                ui.ctx().request_repaint();
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(txt_reg("Click L or R to test", 9.4, INK_DIM));
                            });
                        } else {
                            let sweep_lbl = if let Some((ti, _, true)) = active_test {
                                format!("Playing {}...", SURROUND_TEST_CHANNELS[ti].0)
                            } else {
                                "Test 7.1".to_string()
                            };
                            if primary_button(ui, &sweep_lbl, vec2(102.0, 28.0))
                                .on_hover_text("Play animated 8-channel surround sweep (FL -> C -> FR -> SR -> RR -> RL -> SL -> LFE)")
                                .clicked()
                            {
                                self.rob3d_ping_spk = None;
                                self.rob3d_lr_sweep_start = None;
                                self.rob3d_mute_spk = [None; 8];
                                self.rob3d_sweep_start = Some(Instant::now());
                                self.send_hs(HeadsetCommand::PlaySurroundTest);
                                ui.ctx().request_repaint();
                            }
                            ui.add_space(6.0);
                            if outline_button(ui, "All On", vec2(62.0, 28.0))
                                .on_hover_text("Re-enable all 8 virtual 7.1 speaker channels")
                                .clicked()
                            {
                                self.hs_draft.speaker_mask = SPK_ALL;
                                self.push_hs_dsp(false);
                            }
                            if let Some((rec_d, rec_w)) = rec_dw {
                                let is_diff = self.hs_draft.surround_intensity_pct != rec_d
                                    || self.hs_draft.surround_width_pct != rec_w;
                                if is_diff {
                                    ui.add_space(6.0);
                                    if outline_button(ui, "Use Rec", vec2(68.0, 28.0))
                                        .on_hover_text(format!(
                                            "Apply recommended Depth {rec_d}% & Width {rec_w}% for {}",
                                            mode.short_label()
                                        ))
                                        .clicked()
                                    {
                                        self.hs_draft.surround_intensity_pct = rec_d;
                                        self.hs_draft.surround_width_pct = rec_w;
                                        self.push_hs_dsp(true);
                                    }
                                }
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(txt_reg("Click speaker to toggle", 9.4, INK_DIM));
                            });
                        }
                    });
                });
        });
        (card_rect, (actual_h - extra_stage).max(0.0))
    }

    fn ui_rob3d_effects_card(&mut self, ui: &mut Ui, min_h: f32) -> (Rect, f32) {
        let fx_cnt = self.hs_draft.active_fx_count();
        let is_robx_eng = self.hs_draft.dsp_engine == DspEngineMode::RobX;
        panel_card_equal(ui, min_h, |ui| {
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), 28.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.set_min_height(28.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.label(txt_med("ROB3D STUDIO EFFECTS", 10.5, INK_DIM));
                        ui.label(txt_reg(
                            "Shape room feel, clarity, loudness & pitch.",
                            9.8,
                            INK_DIM,
                        ));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if fx_cnt > 0 {
                            status_badge_pill(ui, &format!("{fx_cnt} Active"), true);
                        } else {
                            status_badge_neutral(ui, "Clean Pass");
                        }
                        ui.add_space(6.0);
                        let eng_lbl = self.hs_draft.dsp_engine.label();
                        if channel_action_pill_tone(
                            ui,
                            ChannelPillIcon::Bolt,
                            eng_lbl,
                            vec2(if is_robx_eng { 96.0 } else { 108.0 }, 21.0),
                            ChannelPillTone::Subtle,
                        )
                        .on_hover_text("Click to switch between RobX Engine and Boom3D Engine in the Engine tab")
                        .clicked()
                        {
                            self.switch_robx_tab(RobXTab::Engine);
                        }
                    });
                },
            );
            ui.add_space(8.0);

            // Option 2B: 2x2 Studio Bento Grid with Custom 2D Vector Icons & Fill-Bar Sliders
            let avail_w = ui.available_width();
            let tile_w = ((avail_w - 8.0) * 0.5).floor().max(130.0);

            // Row 1: Ambience | Fidelity (explicit top-down sub-columns inside horizontal_top!)
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.allocate_ui_with_layout(
                    vec2(tile_w, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_min_width(tile_w);
                        ui.set_max_width(tile_w);
                        let mut amb_on = self.hs_draft.ambience_enabled;
                        let mut amb_pct = self.hs_draft.ambience_pct;
                        let (t1, c1, r1) = fx_bento_tile(
                            ui,
                            tile_w,
                            FxIconKind::Ambience,
                            "Ambience",
                            "Adds natural room depth around your audio",
                            &mut amb_on,
                            &mut amb_pct,
                        );
                        if t1 || c1 {
                            self.hs_draft.ambience_enabled = amb_on;
                            self.hs_draft.ambience_pct = amb_pct;
                            self.push_hs_live();
                        }
                        if t1 || r1 {
                            self.push_hs_dsp(true);
                        }
                    },
                );
                ui.add_space(8.0);
                ui.allocate_ui_with_layout(
                    vec2(tile_w, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_min_width(tile_w);
                        ui.set_max_width(tile_w);
                        let mut fid_on = self.hs_draft.fidelity_enabled;
                        let mut fid_pct = self.hs_draft.fidelity_pct;
                        let (t2, c2, r2) = fx_bento_tile(
                            ui,
                            tile_w,
                            FxIconKind::Fidelity,
                            "Fidelity",
                            "Boosts crisp highs and tight low-end punch",
                            &mut fid_on,
                            &mut fid_pct,
                        );
                        if t2 || c2 {
                            self.hs_draft.fidelity_enabled = fid_on;
                            self.hs_draft.fidelity_pct = fid_pct;
                            self.push_hs_live();
                        }
                        if t2 || r2 {
                            self.push_hs_dsp(true);
                        }
                    },
                );
            });

            ui.add_space(8.0);

            // Row 2: Night Mode | Spatial (explicit top-down sub-columns inside horizontal_top!)
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.allocate_ui_with_layout(
                    vec2(tile_w, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_min_width(tile_w);
                        ui.set_max_width(tile_w);
                        let mut nm_on = self.hs_draft.night_mode_enabled;
                        let mut nm_pct = self.hs_draft.night_mode_pct;
                        let (t3, c3, r3) = fx_bento_tile(
                            ui,
                            tile_w,
                            FxIconKind::NightMode,
                            "Night Mode",
                            "Balances loud peaks for quieter listening",
                            &mut nm_on,
                            &mut nm_pct,
                        );
                        if t3 || c3 {
                            self.hs_draft.night_mode_enabled = nm_on;
                            self.hs_draft.night_mode_pct = nm_pct;
                            self.push_hs_live();
                        }
                        if t3 || r3 {
                            self.push_hs_dsp(true);
                        }
                    },
                );
                ui.add_space(8.0);
                ui.allocate_ui_with_layout(
                    vec2(tile_w, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_min_width(tile_w);
                        ui.set_max_width(tile_w);
                        let mut sp_on = self.hs_draft.spatial_enabled;
                        let mut sp_pct = self.hs_draft.spatial_pct;
                        let (t4, c4, r4) = fx_bento_tile(
                            ui,
                            tile_w,
                            FxIconKind::Spatial,
                            "Spatial",
                            "Widens stereo separation and openness",
                            &mut sp_on,
                            &mut sp_pct,
                        );
                        if t4 || c4 {
                            self.hs_draft.spatial_enabled = sp_on;
                            self.hs_draft.spatial_pct = sp_pct;
                            self.push_hs_live();
                        }
                        if t4 || r4 {
                            self.push_hs_dsp(true);
                        }
                    },
                );
            });

            ui.add_space(8.0);

            // Full-Width Pitch Deck with Vector Icon Badge + Clean -12.00..+12.00 Readout
            let p_on_cur = self.hs_draft.pitch_enabled;
            Frame::NONE
                .fill(if p_on_cur { Color32::from_rgb(20, 21, 27) } else { BG_STAGE })
                .stroke(Stroke::new(
                    1.0_f32,
                    if p_on_cur { Color32::from_rgb(66, 70, 84) } else { BORDER_HAIR },
                ))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::symmetric(11, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 5.0;
                    let mut p_on = self.hs_draft.pitch_enabled;
                    let mut p_st = self.hs_draft.pitch_semitones;
                    let mut pitch_commit = false;

                    // Row 1: Vector Icon Badge + Title + Direct-type readout (-12.00..+12.00) + Toggle
                    ui.horizontal(|ui| {
                        draw_fx_icon_badge(ui, FxIconKind::Pitch, p_on);
                        ui.add_space(6.0);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            ui.label(txt_med("Pitch", 11.6, if p_on { INK_PURE } else { INK_HIGH }));
                            let pitch_sub = "Shifts key up or down (-12.00 to +12.00)";
                            ui.label(txt_reg(pitch_sub, 9.6, INK_DIM));
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if pill_toggle_sm(ui, &mut p_on).changed() {
                                self.hs_draft.pitch_enabled = p_on;
                                self.push_hs_live();
                                pitch_commit = true;
                            }
                            ui.add_space(6.0);
                            ui.add_enabled_ui(p_on, |ui| {
                                let pitch_lbl = if p_st > 0.004 {
                                    format!("+{p_st:.2}")
                                } else if p_st.abs() < 0.004 {
                                    "0.00".to_string()
                                } else {
                                    format!("{p_st:.2}")
                                };
                                if crate::app::editable_num_chip_f32(
                                    ui,
                                    "robx_pitch_chip",
                                    &mut p_st,
                                    -12.0,
                                    12.0,
                                    0.1,
                                    2,
                                    &pitch_lbl,
                                    58.0,
                                    20.0,
                                    p_on,
                                ) {
                                    self.hs_draft.pitch_semitones =
                                        ((p_st * 100.0).round() * 0.01).clamp(-12.0, 12.0);
                                    self.push_hs_live();
                                    pitch_commit = true;
                                }
                            });
                        });
                    });

                    // Row 2: Center-zero bipolar studio pitch slider (-12.00..0.00..+12.00)
                    // Normal drag steps by 1.00 preserving decimals (-1.53 -> -0.53 -> +0.47);
                    // Hold Shift + drag to adjust freely at 0.01 precision!
                    ui.add_enabled_ui(p_on, |ui| {
                        let mut sld_st = self.hs_draft.pitch_semitones;
                        let shift_free = ui.ctx().input(|i| i.modifiers.shift);
                        let mut drag_frac = self.robx_pitch_drag_frac;
                        let r = draw_bipolar_slider_snapped(
                            ui,
                            "robx_pitch_sld",
                            &mut sld_st,
                            -12.0,
                            12.0,
                            0.0,
                            |raw, is_drag_start, is_dragged| {
                                if is_drag_start {
                                    drag_frac = (self.hs_draft.pitch_semitones
                                        - self.hs_draft.pitch_semitones.floor())
                                    .clamp(0.0, 0.9999);
                                }
                                if shift_free {
                                    let v = ((raw * 100.0).round() * 0.01).clamp(-12.0, 12.0);
                                    let v = if v.abs() < 0.02 { 0.0 } else { v };
                                    drag_frac = (v - v.floor()).clamp(0.0, 0.9999);
                                    v
                                } else {
                                    let f = if is_dragged || is_drag_start {
                                        drag_frac
                                    } else {
                                        (self.hs_draft.pitch_semitones
                                            - self.hs_draft.pitch_semitones.floor())
                                        .clamp(0.0, 0.9999)
                                    };
                                    let stepped = ((raw - f).round() + f).clamp(-12.0, 12.0);
                                    let v = (stepped * 100.0).round() * 0.01;
                                    if v.abs() < 0.005 { 0.0 } else { v }
                                }
                            },
                        )
                        .on_hover_text(
                            "Drag: step by 1.00 keeping decimals (e.g. -1.53 -> -0.53 -> +0.47)\nShift + Drag: free 0.01 precision · Double-click: reset 0.00",
                        );
                        self.robx_pitch_drag_frac = drag_frac;
                        if r.changed() {
                            if (sld_st - self.hs_draft.pitch_semitones).abs() >= 0.001 {
                                self.hs_draft.pitch_semitones = sld_st;
                                self.push_hs_live();
                            }
                        }
                        if slider_released(&r) {
                            pitch_commit = true;
                        }
                    });

                    // Row 3: Centered pitch step buttons (-1.00, -0.10, 0.00, +0.10, +1.00)
                    // (Natural Voice button intentionally archived until future DSP revisit.)
                    ui.add_enabled_ui(p_on, |ui| {
                        ui.horizontal(|ui| {
                            let chip_h = 21.0_f32;
                            let gap = 4.0_f32;
                            let w_step = 48.0_f32;
                            let w_fine = 46.0_f32;
                            let w_zero = 44.0_f32;
                            let total_w = w_step * 2.0 + w_fine * 2.0 + w_zero + gap * 4.0;
                            let pad_l = ((ui.available_width() - total_w) * 0.5).max(0.0);
                            ui.add_space(pad_l);
                            ui.spacing_mut().item_spacing.x = gap;
                            let cur = self.hs_draft.pitch_semitones;
                            let steps: [(&str, f32, f32, bool, &str); 5] = [
                                ("-1.00", -1.0, w_step, false, "Decrease pitch by 1.00 (keeps decimals)"),
                                ("-0.10", -0.1, w_fine, false, "Decrease pitch by 0.10"),
                                ("0.00", 0.0, w_zero, cur.abs() < 0.005, "Reset pitch to 0.00"),
                                ("+0.10", 0.1, w_fine, false, "Increase pitch by 0.10"),
                                ("+1.00", 1.0, w_step, false, "Increase pitch by 1.00 (keeps decimals)"),
                            ];
                            for (lbl, delta, w, active, tip) in steps {
                                if crate::app::chip_button(ui, lbl, active, vec2(w, chip_h))
                                    .on_hover_text(tip)
                                    .clicked()
                                {
                                    let next = if delta == 0.0 {
                                        0.0
                                    } else {
                                        (((cur + delta) * 100.0).round() * 0.01).clamp(-12.0, 12.0)
                                    };
                                    self.hs_draft.pitch_semitones = if next.abs() < 0.005 { 0.0 } else { next };
                                    self.push_hs_live();
                                    pitch_commit = true;
                                }
                            }
                        });
                    });

                    if pitch_commit {
                        self.push_hs_dsp(true);
                    }
                });

            ui.add_space(7.0);

            // Stereo Balance compact inset footer (exact 46 px outer match with left stage footer)
            Frame::NONE
                .fill(BG_VOID)
                .stroke(Stroke::new(1.0_f32, BORDER_HAIR))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::symmetric(10, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.set_min_height(30.0);
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.horizontal(|ui| {
                        ui.label(txt_med("Stereo balance", 10.8, INK_HIGH));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let b = self.hs_draft.balance_pct;
                            let lbl = if b == 0 {
                                "Center".to_string()
                            } else if b < 0 {
                                format!("L {}%", -b)
                            } else {
                                format!("R {}%", b)
                            };
                            if b != 0 {
                                if outline_button(ui, "Center", vec2(52.0, 18.0)).clicked() {
                                    self.hs_draft.balance_pct = 0;
                                    self.push_hs_dsp(true);
                                }
                                ui.add_space(6.0);
                            }
                            let mut b_edit = b;
                            if crate::app::editable_num_chip_i8(
                                ui,
                                "rob3d_balance_chip",
                                &mut b_edit,
                                -100,
                                100,
                                &lbl,
                                56.0,
                                19.0,
                                ui.is_enabled(),
                            ) {
                                self.hs_draft.balance_pct = b_edit;
                                self.push_hs_live();
                                self.push_hs_dsp(true);
                            }
                        });
                    });
                    let mut bal_f = self.hs_draft.balance_pct as f32;
                    let rbal = crate::app::mono_slider_raw(ui, &mut bal_f, -100.0, 100.0);
                    if rbal.changed() {
                        let mut v = bal_f.round() as i8;
                        if v.abs() <= 3 {
                            v = 0;
                        }
                        self.hs_draft.balance_pct = v;
                        self.push_hs_live();
                    }
                    if slider_released(&rbal) {
                        self.push_hs_dsp(true);
                    }
                });
        })
    }

    // =========================================================================
    // RobX Tab 2: Equalizer (Full-Studio 10-Band Parametric EQ + Preamp Headroom)
    // =========================================================================
    pub(crate) fn ui_robx_equalizer(&mut self, ui: &mut Ui) {
        let _ = self.ui_robx_equalizer_measured(ui);
    }

    pub(crate) fn ui_robx_equalizer_measured(&mut self, ui: &mut Ui) -> Rect {
        let dsp_ready = self.hs_snap.eq_apo.ready_for_render();
        panel_card(ui, |ui| {
            ui.add_enabled_ui(dsp_ready, |ui| {
                let eq_profile_modified = self.hs_draft.active_custom_profile_modified();
                let eq_gains_dirty = (0..10).any(|i| {
                    (self.hs_draft.eq_gains_db[i] - self.robx_eq_committed_gains[i]).abs() >= 0.05
                });
                let eq_dirty = eq_profile_modified || eq_gains_dirty;

                // Header: Equalizer toggle + Cancel/Apply when editing + Net Gain + Reset Flat
                ui.horizontal(|ui| {
                    ui.set_min_height(24.0);
                    ui.label(txt_med("EQUALIZER 10-BANDS", 10.5, INK_DIM));
                    ui.add_space(10.0);
                    let mut eq_on = self.hs_draft.eq_enabled;
                    if pill_toggle(ui, &mut eq_on).changed() {
                        self.hs_draft.eq_enabled = eq_on;
                        self.push_hs_live();
                        self.push_hs_dsp(false);
                    }
                    ui.add_space(6.0);
                    ui.label(txt_reg(
                        if eq_on { "On" } else { "Bypassed" },
                        11.0,
                        if eq_on { INK_HIGH } else { INK_DIM },
                    ));

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if eq_dirty {
                            if primary_button(ui, "Apply", vec2(66.0, 24.0))
                                .on_hover_text("Save your equalizer edits cleanly")
                                .clicked()
                            {
                                self.robx_eq_edit_band = None;
                                if let Some(name) = self.hs_draft.active_profile_name.clone() {
                                    self.hs_draft.save_custom_profile(&name);
                                    self.robx_eq_committed_gains = self.hs_draft.eq_gains_db;
                                    self.robx_eq_committed_preset = self.hs_draft.eq_preset;
                                    self.robx_eq_committed_profile = self.hs_draft.active_profile_name.clone();
                                    self.push_hs_live();
                                    self.push_hs_dsp(true);
                                    self.show_toast(format!("Applied changes to '{name}'."), false);
                                } else {
                                    self.robx_eq_committed_gains = self.hs_draft.eq_gains_db;
                                    self.robx_eq_committed_preset = self.hs_draft.eq_preset;
                                    self.robx_eq_committed_profile = None;
                                    self.push_hs_live();
                                    self.push_hs_dsp(true);
                                    self.show_toast("Applied Custom EQ changes.", false);
                                }
                            }
                            ui.add_space(6.0);
                            if outline_button(ui, "Cancel", vec2(66.0, 24.0))
                                .on_hover_text("Discard edits and restore your previous EQ curve")
                                .clicked()
                            {
                                self.robx_eq_edit_band = None;
                                if let Some(name) = self.hs_draft.active_profile_name.clone() {
                                    if self.hs_draft.select_custom_profile(&name) {
                                        self.robx_eq_committed_gains = self.hs_draft.eq_gains_db;
                                        self.robx_eq_committed_preset = self.hs_draft.eq_preset;
                                        self.robx_eq_committed_profile = Some(name.clone());
                                        self.push_hs_live();
                                        self.push_hs_dsp(true);
                                        self.show_toast(format!("Reverted '{name}'."), false);
                                    } else {
                                        self.hs_draft.eq_gains_db = self.robx_eq_committed_gains;
                                        self.hs_draft.eq_preset = self.robx_eq_committed_preset;
                                        self.hs_draft.active_profile_name = self.robx_eq_committed_profile.clone();
                                        self.push_hs_live();
                                        self.push_hs_dsp(true);
                                    }
                                } else {
                                    self.hs_draft.eq_gains_db = self.robx_eq_committed_gains;
                                    self.hs_draft.eq_preset = self.robx_eq_committed_preset;
                                    self.hs_draft.active_profile_name = self.robx_eq_committed_profile.clone();
                                    self.push_hs_live();
                                    self.push_hs_dsp(true);
                                    self.show_toast("Reverted EQ changes.", false);
                                }
                            }
                            ui.add_space(8.0);
                            status_badge_pill(ui, "Unsaved", false);
                            ui.add_space(8.0);
                        } else {
                            if outline_button(ui, "Reset Flat", vec2(84.0, 24.0)).clicked() {
                                self.hs_draft.apply_preset(EqPreset::StudioFlat);
                                self.robx_eq_committed_gains = self.hs_draft.eq_gains_db;
                                self.robx_eq_committed_preset = self.hs_draft.eq_preset;
                                self.robx_eq_committed_profile = self.hs_draft.active_profile_name.clone();
                                self.robx_eq_edit_band = None;
                                self.push_hs_live();
                                self.push_hs_dsp(false);
                            }
                            ui.add_space(6.0);
                            if outline_button(ui, "Import", vec2(58.0, 24.0))
                                .on_hover_text("Import FirmX (.json) or Boom 3D (BoomDB.sqlite / Boom.json) profiles")
                                .clicked()
                            {
                                self.send_hs(HeadsetCommand::ImportProfilesJson);
                            }
                            ui.add_space(5.0);
                            if outline_button(ui, "Export", vec2(58.0, 24.0))
                                .on_hover_text("Export EQ & per-device profiles to a JSON backup file")
                                .clicked()
                            {
                                self.send_hs(HeadsetCommand::ExportProfilesJson);
                            }
                            ui.add_space(10.0);
                            ui.label(txt_reg("Click to focus · Drag · Scroll · Arrows", 9.6, INK_DIM));
                        }
                    });
                });

                ui.add_space(8.0);

                // Built-in quick presets left + unified Profiles & Custom manager dropdown right
                let ctx = ui.ctx().clone();
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    for preset in EqPreset::BUILTINS {
                        let selected = self.hs_draft.eq_preset == preset;
                        let w = match preset {
                            EqPreset::FpsFootsteps => 100.0,
                            EqPreset::WarmMusic => 88.0,
                            EqPreset::StudioFlat => 82.0,
                            EqPreset::Cinema => 64.0,
                            EqPreset::VocalClarity => 58.0,
                            _ => 72.0,
                        };
                        if crate::app::chip_button(ui, preset.label(), selected, vec2(w, 26.0))
                            .clicked()
                        {
                            self.hs_draft.apply_preset(preset);
                            self.robx_eq_committed_gains = self.hs_draft.eq_gains_db;
                            self.robx_eq_committed_preset = self.hs_draft.eq_preset;
                            self.robx_eq_committed_profile = self.hs_draft.active_profile_name.clone();
                            self.robx_eq_profiles_open = false;
                            self.robx_eq_edit_band = None;
                            self.push_hs_live();
                            self.push_hs_dsp(false);
                        }
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let is_custom_mode = self.hs_draft.eq_preset == EqPreset::Custom;
                        let modified = self.hs_draft.active_custom_profile_modified();
                        let open = self.robx_eq_profiles_open;
                        let btn_label = if is_custom_mode {
                            match self.hs_draft.active_profile_name.as_deref() {
                                Some(name) if modified => format!("{}*", truncate_name(name, 14)),
                                Some(name) => truncate_name(name, 15),
                                None => "Custom".to_string(),
                            }
                        } else {
                            format!("Profiles ({})", self.hs_draft.custom_profiles.len())
                        };
                        let btn_w = 152.0_f32;
                        let btn_h = 26.0_f32;
                        let (btn_r, btn_resp) =
                            ui.allocate_exact_size(vec2(btn_w, btn_h), Sense::click());
                        if btn_resp.hovered() {
                            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if btn_resp.clicked() {
                            self.robx_eq_profiles_open = !self.robx_eq_profiles_open;
                        }
                        let fill = if is_custom_mode || open {
                            Color32::from_rgb(24, 25, 31)
                        } else if btn_resp.hovered() {
                            BG_HOVER
                        } else {
                            BG_STAGE
                        };
                        let stroke_col = if open {
                            BORDER_STRONG
                        } else if is_custom_mode || btn_resp.hovered() {
                            INK_MID
                        } else {
                            BORDER_SUB
                        };
                        let p = ui.painter();
                        p.rect_filled(btn_r, CornerRadius::same(8), fill);
                        p.rect_stroke(
                            btn_r,
                            CornerRadius::same(8),
                            Stroke::new(1.0_f32, stroke_col),
                            StrokeKind::Inside,
                        );
                        p.circle_filled(
                            pos2(btn_r.left() + 12.0, btn_r.center().y),
                            2.8,
                            if is_custom_mode { INK_PURE } else { INK_DIM },
                        );
                        p.text(
                            pos2(btn_r.left() + 21.0, btn_r.center().y),
                            Align2::LEFT_CENTER,
                            &btn_label,
                            if is_custom_mode { font_semi(10.8) } else { font_med(10.8) },
                            if is_custom_mode || btn_resp.hovered() || open {
                                INK_PURE
                            } else {
                                INK_HIGH
                            },
                        );
                        let ch_c = pos2(btn_r.right() - 12.0, btn_r.center().y);
                        let dy = if open { -2.0_f32 } else { 2.0_f32 };
                        let ch_col = if btn_resp.hovered() || open { INK_PURE } else { INK_DIM };
                        p.line_segment(
                            [pos2(ch_c.x - 3.6, ch_c.y - dy * 0.6), pos2(ch_c.x, ch_c.y + dy)],
                            Stroke::new(1.3_f32, ch_col),
                        );
                        p.line_segment(
                            [pos2(ch_c.x + 3.6, ch_c.y - dy * 0.6), pos2(ch_c.x, ch_c.y + dy)],
                            Stroke::new(1.3_f32, ch_col),
                        );

                        if self.robx_eq_profiles_open {
                            let menu_w = 264.0_f32;
                            let menu_pos = pos2(btn_r.right() - menu_w, btn_r.bottom() + 6.0);
                            let mut close_menu = ctx.input(|i| i.key_pressed(egui::Key::Escape));
                            let mut select_name: Option<String> = None;
                            let mut delete_name: Option<String> = None;
                            let mut update_active = false;
                            let mut add_new = false;
                            let mut enter_custom = false;

                            let area_resp = egui::Area::new(egui::Id::new("robx_eq_profiles_popup"))
                                .order(egui::Order::Foreground)
                                .fixed_pos(menu_pos)
                                .show(&ctx, |ui| {
                                    Frame::NONE
                                        .fill(Color32::from_rgb(13, 13, 16))
                                        .stroke(Stroke::new(1.0_f32, BORDER_STRONG))
                                        .corner_radius(CornerRadius::same(11))
                                        .inner_margin(Margin::symmetric(10, 10))
                                        .shadow(egui::Shadow {
                                            offset: [0, 8],
                                            blur: 22,
                                            spread: 0,
                                            color: Color32::from_black_alpha(165),
                                        })
                                        .show(ui, |ui| {
                                            ui.set_width(menu_w - 20.0);
                                            ui.spacing_mut().item_spacing.y = 4.0;
                                            ui.horizontal(|ui| {
                                                ui.label(txt_med("CUSTOM PROFILES", 9.2, INK_DIM));
                                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                    ui.label(txt_reg(
                                                        format!("{} saved", self.hs_draft.custom_profiles.len()),
                                                        9.2,
                                                        INK_DIM,
                                                    ));
                                                });
                                            });

                                            // Unsaved Custom scratchpad option
                                            let scratch_sel = is_custom_mode
                                                && self.hs_draft.active_profile_name.is_none();
                                            if crate::app::draw_output_menu_item(
                                                ui,
                                                "Custom (Unsaved)",
                                                None,
                                                None,
                                                scratch_sel,
                                            ) {
                                                enter_custom = true;
                                                close_menu = true;
                                            }

                                            if !self.hs_draft.custom_profiles.is_empty() {
                                                let (hr, _) = ui.allocate_exact_size(
                                                    vec2(ui.available_width(), 4.0),
                                                    Sense::hover(),
                                                );
                                                ui.painter().line_segment(
                                                    [pos2(hr.left(), hr.center().y), pos2(hr.right(), hr.center().y)],
                                                    Stroke::new(1.0_f32, BORDER_HAIR),
                                                );

                                                ScrollArea::vertical()
                                                    .id_salt("robx_profiles_scroll")
                                                    .max_height(164.0)
                                                    .auto_shrink([false, true])
                                                    .show(ui, |ui| {
                                                        ui.spacing_mut().item_spacing.y = 3.0;
                                                        for prof in &self.hs_draft.custom_profiles {
                                                            let sel = is_custom_mode
                                                                && self.hs_draft.active_profile_name.as_deref()
                                                                    == Some(prof.name.as_str());
                                                            let peak = prof
                                                                .gains_db
                                                                .iter()
                                                                .copied()
                                                                .fold(0.0_f32, |a, g| a.max(g));
                                                            let row_w = ui.available_width();
                                                            let (rr, _) = ui.allocate_exact_size(
                                                                vec2(row_w, 28.0),
                                                                Sense::hover(),
                                                            );
                                                            let del_r = Rect::from_min_size(
                                                                pos2(rr.right() - 24.0, rr.center().y - 10.0),
                                                                vec2(20.0, 20.0),
                                                            );
                                                            let main_r = Rect::from_min_max(
                                                                rr.min,
                                                                pos2(del_r.left() - 4.0, rr.bottom()),
                                                            );
                                                            let m_resp = ui.interact(
                                                                main_r,
                                                                ui.id().with(("eq_prof_sel", &prof.name)),
                                                                Sense::click(),
                                                            );
                                                            let d_resp = ui
                                                                .interact(
                                                                    del_r,
                                                                    ui.id().with(("eq_prof_del", &prof.name)),
                                                                    Sense::click(),
                                                                )
                                                                .on_hover_text(format!("Delete '{}'", prof.name));
                                                            if m_resp.hovered() || d_resp.hovered() {
                                                                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                                                            }
                                                            let rp = ui.painter();
                                                            let bg = if sel {
                                                                Color32::from_rgb(24, 25, 31)
                                                            } else if m_resp.hovered() {
                                                                BG_HOVER
                                                            } else {
                                                                Color32::TRANSPARENT
                                                            };
                                                            rp.rect_filled(rr, CornerRadius::same(7), bg);
                                                            if sel {
                                                                rp.rect_stroke(
                                                                    rr,
                                                                    CornerRadius::same(7),
                                                                    Stroke::new(1.0_f32, BORDER_SUB),
                                                                    StrokeKind::Inside,
                                                                );
                                                                rp.circle_filled(
                                                                    pos2(rr.left() + 10.0, rr.center().y),
                                                                    2.8,
                                                                    INK_PURE,
                                                                );
                                                            } else {
                                                                rp.circle_stroke(
                                                                    pos2(rr.left() + 10.0, rr.center().y),
                                                                    2.6,
                                                                    Stroke::new(1.0_f32, BORDER_STRONG),
                                                                );
                                                            }
                                                            rp.text(
                                                                pos2(rr.left() + 20.0, rr.center().y),
                                                                Align2::LEFT_CENTER,
                                                                truncate_name(&prof.name, 16),
                                                                if sel { font_semi(11.0) } else { font_reg(11.0) },
                                                                if sel { INK_PURE } else { INK_HIGH },
                                                            );
                                                            // Peak boost tag
                                                            let pk_r = Rect::from_min_size(
                                                                pos2(del_r.left() - 44.0, rr.center().y - 8.0),
                                                                vec2(38.0, 16.0),
                                                            );
                                                            rp.rect_filled(pk_r, CornerRadius::same(4), BG_TRACK);
                                                            rp.text(
                                                                pk_r.center(),
                                                                Align2::CENTER_CENTER,
                                                                format!("+{peak:.1}"),
                                                                font_med(8.8),
                                                                INK_MID,
                                                            );
                                                            // Crisp 'x' delete icon
                                                            if d_resp.hovered() {
                                                                rp.rect_filled(
                                                                    del_r,
                                                                    CornerRadius::same(5),
                                                                    Color32::from_rgb(56, 22, 24),
                                                                );
                                                            }
                                                            let dc = del_r.center();
                                                            let xcol = if d_resp.hovered() { ALERT_RED } else { INK_DIM };
                                                            rp.line_segment(
                                                                [pos2(dc.x - 3.2, dc.y - 3.2), pos2(dc.x + 3.2, dc.y + 3.2)],
                                                                Stroke::new(1.3_f32, xcol),
                                                            );
                                                            rp.line_segment(
                                                                [pos2(dc.x + 3.2, dc.y - 3.2), pos2(dc.x - 3.2, dc.y + 3.2)],
                                                                Stroke::new(1.3_f32, xcol),
                                                            );

                                                            if d_resp.clicked() {
                                                                delete_name = Some(prof.name.clone());
                                                            } else if m_resp.clicked() {
                                                                select_name = Some(prof.name.clone());
                                                                close_menu = true;
                                                            }
                                                        }
                                                    });
                                            }

                                            // Update modified saved profile button
                                            if modified {
                                                if let Some(ref aname) = self.hs_draft.active_profile_name {
                                                    ui.add_space(2.0);
                                                    if outline_button(
                                                        ui,
                                                        &format!("Save changes to '{}'", truncate_name(aname, 14)),
                                                        vec2(ui.available_width(), 24.0),
                                                    )
                                                    .clicked()
                                                    {
                                                        update_active = true;
                                                    }
                                                }
                                            }

                                            // Divider + Save New Profile row
                                            let (hr2, _) = ui.allocate_exact_size(
                                                vec2(ui.available_width(), 6.0),
                                                Sense::hover(),
                                            );
                                            ui.painter().line_segment(
                                                [pos2(hr2.left(), hr2.center().y), pos2(hr2.right(), hr2.center().y)],
                                                Stroke::new(1.0_f32, BORDER_HAIR),
                                            );
                                            ui.label(txt_med("SAVE CURRENT CURVE AS", 8.8, INK_DIM));
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 6.0;
                                                let te_w = (ui.available_width() - 62.0).max(110.0);
                                                let te = ui.add_sized(
                                                    vec2(te_w, 24.0),
                                                    egui::TextEdit::singleline(&mut self.robx_new_profile_name)
                                                        .hint_text("Profile name...")
                                                        .char_limit(28),
                                                );
                                                let enter_hit = te.lost_focus()
                                                    && ui.input(|i| i.key_pressed(egui::Key::Enter));
                                                let can_add = !self.robx_new_profile_name.trim().is_empty();
                                                ui.add_enabled_ui(can_add, |ui| {
                                                    if primary_button(ui, "+ Add", vec2(56.0, 24.0)).clicked()
                                                        || (enter_hit && can_add)
                                                    {
                                                        add_new = true;
                                                    }
                                                });
                                            });
                                        });
                                });

                            if enter_custom {
                                self.hs_draft.eq_preset = EqPreset::Custom;
                                self.hs_draft.active_profile_name = None;
                                self.robx_eq_committed_gains = self.hs_draft.eq_gains_db;
                                self.robx_eq_committed_preset = self.hs_draft.eq_preset;
                                self.robx_eq_committed_profile = None;
                                self.push_hs_dsp(true);
                            }
                            if let Some(name) = select_name {
                                if self.hs_draft.select_custom_profile(&name) {
                                    self.robx_eq_committed_gains = self.hs_draft.eq_gains_db;
                                    self.robx_eq_committed_preset = self.hs_draft.eq_preset;
                                    self.robx_eq_committed_profile = self.hs_draft.active_profile_name.clone();
                                    self.push_hs_live();
                                    self.push_hs_dsp(false);
                                }
                            }
                            if let Some(name) = delete_name {
                                if self.hs_draft.delete_custom_profile(&name) {
                                    self.robx_eq_committed_gains = self.hs_draft.eq_gains_db;
                                    self.robx_eq_committed_preset = self.hs_draft.eq_preset;
                                    self.robx_eq_committed_profile = self.hs_draft.active_profile_name.clone();
                                    self.push_hs_dsp(true);
                                    self.show_toast(format!("Deleted EQ profile '{name}'."), false);
                                }
                            }
                            if update_active {
                                if let Some(name) = self.hs_draft.active_profile_name.clone() {
                                    self.hs_draft.save_custom_profile(&name);
                                    self.robx_eq_committed_gains = self.hs_draft.eq_gains_db;
                                    self.robx_eq_committed_preset = self.hs_draft.eq_preset;
                                    self.robx_eq_committed_profile = self.hs_draft.active_profile_name.clone();
                                    self.push_hs_dsp(true);
                                    self.show_toast(format!("Updated EQ profile '{name}'."), false);
                                }
                            }
                            if add_new {
                                let name_in = self.robx_new_profile_name.clone();
                                if let Some(saved) = self.hs_draft.save_custom_profile(&name_in) {
                                    self.robx_new_profile_name.clear();
                                    self.robx_eq_committed_gains = self.hs_draft.eq_gains_db;
                                    self.robx_eq_committed_preset = self.hs_draft.eq_preset;
                                    self.robx_eq_committed_profile = self.hs_draft.active_profile_name.clone();
                                    self.push_hs_dsp(true);
                                    self.show_toast(format!("Saved EQ profile '{saved}'."), false);
                                }
                            }

                            if !btn_resp.clicked() && ctx.input(|i| i.pointer.any_pressed()) {
                                if let Some(pos) = ctx.input(|i| i.pointer.interact_pos()) {
                                    if !area_resp.response.rect.contains(pos)
                                        && !btn_r.contains(pos)
                                    {
                                        close_menu = true;
                                    }
                                }
                            }
                            if close_menu {
                                self.robx_eq_profiles_open = false;
                            }
                        }
                    });
                });

                ui.add_space(8.0);

                // Option 3C: Ring-Outline Halo Circle EQ Graph with dedicated left dB ruler gutter,
                // aligned bottom frequency axis (32 Hz .. 16 kHz directly under each EQ circle line),
                // click-to-focus (never moves on single click!), zero-jump drag, scrollwheel & arrow keys
                self.robx_eq_selected_band = self.robx_eq_selected_band.min(9);
                let canvas_h = 284.0_f32;
                let (rect, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), canvas_h), Sense::hover());
                let eq_enabled = self.hs_draft.eq_enabled && self.hs_draft.master_enabled;

                // Dedicated 50 px left dB gutter + 34 px bottom frequency axis ruler (net height unchanged!)
                let axis_w = 50.0_f32;
                let axis_x = rect.left() + axis_w;
                let footer_h = 34.0_f32;
                let footer_y = rect.bottom() - footer_h;
                let pad_l = axis_w + 30.0;
                let pad_r = 30.0_f32;
                let pad_t = 24.0_f32;
                let pad_b = footer_h + 22.0;
                let plot = Rect::from_min_max(
                    pos2(rect.left() + pad_l, rect.top() + pad_t),
                    pos2(rect.right() - pad_r, rect.bottom() - pad_b),
                );
                let zero_y = plot.top() + plot.height() * 0.5;
                let step_x = plot.width() / 9.0;

                {
                    let p = ui.painter();
                    p.rect_filled(rect, CornerRadius::same(11), BG_VOID);

                    // Clean dedicated left dB ruler gutter so circles NEVER overlap -12/-6/0/+6/+12!
                    let gutter = Rect::from_min_max(
                        pos2(rect.left() + 1.0, rect.top() + 1.0),
                        pos2(axis_x, footer_y),
                    );
                    p.rect_filled(
                        gutter,
                        CornerRadius { nw: 10, sw: 0, ne: 0, se: 0 },
                        Color32::from_rgb(11, 12, 16),
                    );

                    // Dedicated bottom frequency ruler band (matches left gutter visually)
                    let footer = Rect::from_min_max(
                        pos2(rect.left() + 1.0, footer_y),
                        pos2(rect.right() - 1.0, rect.bottom() - 1.0),
                    );
                    p.rect_filled(
                        footer,
                        CornerRadius { nw: 0, ne: 0, sw: 10, se: 10 },
                        Color32::from_rgb(11, 12, 16),
                    );
                    // Vertical dB axis line & straight horizontal frequency axis line
                    p.line_segment(
                        [pos2(axis_x, rect.top() + 1.0), pos2(axis_x, rect.bottom() - 1.0)],
                        Stroke::new(1.0_f32, BORDER_HAIR),
                    );
                    p.line_segment(
                        [pos2(rect.left() + 1.0, footer_y), pos2(rect.right() - 1.0, footer_y)],
                        Stroke::new(1.0_f32, BORDER_SUB),
                    );
                    p.text(
                        pos2(rect.left() + axis_w * 0.5, footer_y + footer_h * 0.5),
                        Align2::CENTER_CENTER,
                        "FREQ",
                        font_med(8.2),
                        INK_DIM,
                    );

                    p.rect_stroke(
                        rect,
                        CornerRadius::same(11),
                        Stroke::new(1.0_f32, BORDER_HAIR),
                        StrokeKind::Inside,
                    );

                    for db_mark in [-12.0_f32, -6.0, 0.0, 6.0, 12.0] {
                        let frac = (12.0 - db_mark) / 24.0;
                        let y = plot.top() + frac * plot.height();
                        let is_zero = db_mark.abs() < 0.1;
                        // Grid line spans from axis hairline all the way to right margin
                        p.line_segment(
                            [pos2(axis_x, y), pos2(rect.right() - 10.0, y)],
                            Stroke::new(
                                if is_zero { 1.3_f32 } else { 0.8_f32 },
                                if is_zero { BORDER_STRONG } else { Color32::from_rgb(20, 21, 27) },
                            ),
                        );
                        // Crisp ruler tick mark
                        p.line_segment(
                            [pos2(axis_x - 4.0, y), pos2(axis_x, y)],
                            Stroke::new(
                                if is_zero { 1.3_f32 } else { 1.0_f32 },
                                if is_zero { BORDER_STRONG } else { BORDER_SUB },
                            ),
                        );
                        if is_zero {
                            let pill = Rect::from_center_size(
                                pos2(rect.left() + (axis_w - 4.0) * 0.5, y),
                                vec2(34.0, 16.0),
                            );
                            p.rect_filled(pill, CornerRadius::same(4), BG_HOVER);
                            p.rect_stroke(
                                pill,
                                CornerRadius::same(4),
                                Stroke::new(0.8_f32, BORDER_SUB),
                                StrokeKind::Inside,
                            );
                            p.text(pill.center(), Align2::CENTER_CENTER, "0 dB", font_semi(9.0), INK_HIGH);
                        } else {
                            let lbl = if db_mark > 0.0 {
                                format!("+{db_mark:.0}")
                            } else {
                                format!("{db_mark:.0}")
                            };
                            p.text(
                                pos2(axis_x - 7.5, y),
                                Align2::RIGHT_CENTER,
                                lbl,
                                font_med(10.2),
                                INK_MID,
                            );
                        }
                    }

                    for i in 0..10 {
                        let x = plot.left() + i as f32 * step_x;
                        let is_sel = self.robx_eq_focused && self.robx_eq_selected_band == i;
                        // Extend vertical band guide cleanly all the way down to the bottom axis line
                        p.line_segment(
                            [pos2(x, plot.top()), pos2(x, footer_y)],
                            Stroke::new(
                                if is_sel { 1.15_f32 } else { 0.8_f32 },
                                if is_sel {
                                    Color32::from_white_alpha(68)
                                } else {
                                    Color32::from_rgb(18, 19, 25)
                                },
                            ),
                        );
                        // Crisp descending ruler tick mark locking each Hz/kHz label to its circle line
                        p.line_segment(
                            [pos2(x, footer_y), pos2(x, footer_y + 4.5)],
                            Stroke::new(
                                if is_sel { 1.6_f32 } else { 1.0_f32 },
                                if is_sel && eq_enabled { INK_PURE } else { BORDER_STRONG },
                            ),
                        );
                    }
                }

                let mut hovered_band: Option<usize> = None;

                // Keyboard Arrow Keys + 0/Delete reset + Enter inline edit + Esc unfocus when a band is focused
                if dsp_ready
                    && self.robx_eq_focused
                    && self.robx_eq_edit_band.is_none()
                    && !self.robx_eq_profiles_open
                    && !self.about_open
                    && !self.hotkeys_open
                    && !ctx.wants_keyboard_input()
                {
                    let (left_k, right_k, up_k, down_k, reset_k, enter_k, esc_k, shift_k) = ctx.input(|i| {
                        (
                            i.key_pressed(egui::Key::ArrowLeft),
                            i.key_pressed(egui::Key::ArrowRight),
                            i.key_pressed(egui::Key::ArrowUp),
                            i.key_pressed(egui::Key::ArrowDown),
                            i.key_pressed(egui::Key::Delete)
                                || i.key_pressed(egui::Key::Backspace)
                                || i.key_pressed(egui::Key::Num0),
                            i.key_pressed(egui::Key::Enter),
                            i.key_pressed(egui::Key::Escape),
                            i.modifiers.shift,
                        )
                    });
                    if esc_k {
                        self.robx_eq_focused = false;
                    } else {
                        if left_k {
                            self.robx_eq_selected_band = (self.robx_eq_selected_band + 9) % 10;
                        }
                        if right_k {
                            self.robx_eq_selected_band = (self.robx_eq_selected_band + 1) % 10;
                        }
                        let sel = self.robx_eq_selected_band;
                        let step = if shift_k { 0.1_f32 } else { 0.5_f32 };
                        if up_k || down_k {
                            let delta = if up_k { step } else { -step };
                            let next = ((self.hs_draft.eq_gains_db[sel] + delta) * 10.0).round() * 0.1;
                            self.hs_draft.eq_gains_db[sel] = next.clamp(-12.0, 12.0);
                            self.hs_draft.eq_preset = EqPreset::Custom;
                            self.push_hs_live();
                        } else if reset_k {
                            self.hs_draft.eq_gains_db[sel] = 0.0;
                            self.hs_draft.eq_preset = EqPreset::Custom;
                            self.push_hs_live();
                        } else if enter_k {
                            self.robx_eq_edit_band = Some(sel);
                            self.robx_eq_edit_text = format!("{:.1}", self.hs_draft.eq_gains_db[sel]);
                            self.robx_eq_edit_just_opened = true;
                        }
                    }
                }

                // Precompute current band circle centers before interaction so click-to-focus
                // NEVER moves the band and drag starts smoothly from the exact grabbed offset!
                let band_pt = |idx: usize, gain: f32| -> Pos2 {
                    let x = plot.left() + idx as f32 * step_x;
                    let frac = (12.0 - gain.clamp(-12.0, 12.0)) / 24.0;
                    pos2(x, plot.top() + frac * plot.height())
                };
                let pre_pts: Vec<Pos2> = (0..10)
                    .map(|i| band_pt(i, self.hs_draft.eq_gains_db[i]))
                    .collect();

                let (raw_scroll_y, smooth_scroll_y, shift_mod, press_origin, any_pressed) = ctx.input(|i| {
                    (
                        i.raw_scroll_delta.y,
                        i.smooth_scroll_delta.y,
                        i.modifiers.shift,
                        i.pointer.press_origin(),
                        i.pointer.any_pressed(),
                    )
                });
                let scroll_y = if raw_scroll_y.abs() > 0.1 {
                    raw_scroll_y
                } else if smooth_scroll_y.abs() > 4.0 {
                    smooth_scroll_y
                } else {
                    0.0
                };
                let mut pointer_on_eq_ctrl = false;
                let lbl_w = (step_x - 6.0).clamp(40.0, 56.0);
                let lbl_cy = footer_y + footer_h * 0.5 + 2.0;
                if any_pressed {
                    if let Some(orig) = press_origin {
                        for i in 0..10 {
                            let fr = Rect::from_center_size(pos2(plot.left() + i as f32 * step_x, lbl_cy), vec2(lbl_w, 20.0));
                            if (orig - pre_pts[i]).length() <= 24.0 || fr.contains(orig) {
                                pointer_on_eq_ctrl = true;
                                break;
                            }
                        }
                    }
                }

                for i in 0..10 {
                    let x = plot.left() + i as f32 * step_x;
                    let hit = Rect::from_min_max(
                        pos2(x - (step_x * 0.44).min(34.0), plot.top() - 18.0),
                        pos2(x + (step_x * 0.44).min(34.0), plot.bottom() + 18.0),
                    );
                    let resp = ui
                        .interact(
                            hit,
                            ui.id().with(("robx_eq_band", i)),
                            Sense::click_and_drag(),
                        )
                        .on_hover_text(format!(
                            "{} ({:+.1} dB)\nClick to focus · Drag to move · Scroll (±0.5, Shift ±0.1) · Arrows · Double-click to type",
                            EQ_BAND_LABELS[i], self.hs_draft.eq_gains_db[i]
                        ));
                    if resp.hovered() || resp.dragged() {
                        hovered_band = Some(i);
                        ctx.set_cursor_icon(if resp.dragged() && self.robx_eq_drag_moved {
                            egui::CursorIcon::ResizeVertical
                        } else {
                            egui::CursorIcon::PointingHand
                        });
                    }
                    if resp.hovered() && scroll_y.abs() > 0.1 && self.robx_eq_edit_band.is_none() {
                        self.robx_eq_selected_band = i;
                        self.robx_eq_focused = true;
                        let step = if shift_mod { 0.1_f32 } else { 0.5_f32 };
                        let dir = if scroll_y > 0.0 { 1.0 } else { -1.0 };
                        let next =
                            ((self.hs_draft.eq_gains_db[i] + dir * step) * 10.0).round() * 0.1;
                        self.hs_draft.eq_gains_db[i] = next.clamp(-12.0, 12.0);
                        self.hs_draft.eq_preset = EqPreset::Custom;
                        self.push_hs_live();
                    }
                    if resp.drag_started() {
                        self.robx_eq_edit_band = None;
                        self.robx_eq_drag_moved = false;
                        if let Some(orig) = press_origin {
                            self.robx_eq_drag_start_y = orig.y;
                            // Preserve grab offset inside the circle so dragging never snaps!
                            if (orig - pre_pts[i]).length() <= 24.0 {
                                self.robx_eq_selected_band = i;
                                self.robx_eq_focused = true;
                                self.robx_eq_drag_grab_dy = orig.y - pre_pts[i].y;
                            } else {
                                self.robx_eq_drag_grab_dy = 0.0;
                            }
                        } else {
                            self.robx_eq_selected_band = i;
                            self.robx_eq_focused = true;
                            self.robx_eq_drag_start_y = pre_pts[i].y;
                            self.robx_eq_drag_grab_dy = 0.0;
                        }
                    }
                    if resp.double_clicked() {
                        self.robx_eq_selected_band = i;
                        self.robx_eq_focused = true;
                        self.robx_eq_edit_band = Some(i);
                        self.robx_eq_edit_text = format!("{:.1}", self.hs_draft.eq_gains_db[i]);
                        self.robx_eq_edit_just_opened = true;
                    } else if resp.clicked() {
                        let on_circle = press_origin.is_none_or(|orig| (orig - pre_pts[i]).length() <= 24.0);
                        if on_circle {
                            // Single click on circle ONLY focuses it - never moves its dB value!
                            self.robx_eq_selected_band = i;
                            self.robx_eq_focused = true;
                            self.robx_eq_edit_band = None;
                        } else {
                            // Clicking blank plot space outside any circle unfocuses cleanly
                            self.robx_eq_focused = false;
                            self.robx_eq_edit_band = None;
                        }
                    } else if resp.dragged() {
                        if let Some(pos) = resp.interact_pointer_pos() {
                            if !self.robx_eq_drag_moved
                                && (pos.y - self.robx_eq_drag_start_y).abs() >= 3.5
                            {
                                self.robx_eq_drag_moved = true;
                            }
                            if self.robx_eq_drag_moved {
                                self.robx_eq_selected_band = i;
                                self.robx_eq_focused = true;
                                let target_y = pos.y - self.robx_eq_drag_grab_dy;
                                let frac =
                                    ((target_y - plot.top()) / plot.height()).clamp(0.0, 1.0);
                                let raw_db = 12.0 - frac * 24.0;
                                let snapped = ((raw_db * 10.0).round() * 0.1).clamp(-12.0, 12.0);
                                if (snapped - self.hs_draft.eq_gains_db[i]).abs() >= 0.01 {
                                    self.hs_draft.eq_gains_db[i] = snapped;
                                    self.hs_draft.eq_preset = EqPreset::Custom;
                                    self.push_hs_live();
                                }
                            }
                        }
                    }
                    if resp.drag_stopped() {
                        self.robx_eq_drag_moved = false;
                        self.robx_eq_drag_grab_dy = 0.0;
                    }
                }
                if any_pressed && !pointer_on_eq_ctrl && self.robx_eq_edit_band.is_none() {
                    self.robx_eq_focused = false;
                }

                let mut disp_gains = [0.0_f32; 10];
                let mut eq_animating = false;
                for i in 0..10 {
                    let tgt = self.hs_draft.eq_gains_db[i];
                    let anim_id = ui.id().with(("robx_eq_band_anim", i));
                    let is_dragging_this = self.robx_eq_drag_moved
                        && self.robx_eq_selected_band == i
                        && ctx.input(|inp| inp.pointer.any_down());
                    let cur = if is_dragging_this {
                        ctx.animate_value_with_time(anim_id, tgt, 0.0)
                    } else {
                        ctx.animate_value_with_time(anim_id, tgt, 0.22)
                    };
                    if (cur - tgt).abs() > 0.008 {
                        eq_animating = true;
                    }
                    disp_gains[i] = cur;
                }
                let eq_on_t = ctx.animate_bool_with_time(
                    ui.id().with("robx_eq_enabled_fade"),
                    eq_enabled,
                    0.18,
                );
                if eq_animating {
                    ctx.request_repaint();
                }

                let pts: Vec<Pos2> = (0..10)
                    .map(|i| band_pt(i, disp_gains[i]))
                    .collect();
                let mut curve: Vec<Pos2> = Vec::with_capacity(110);
                for i in 0..9 {
                    let p0 = if i == 0 { pts[0] } else { pts[i - 1] };
                    let p1 = pts[i];
                    let p2 = pts[i + 1];
                    let p3 = if i + 2 >= 10 { pts[9] } else { pts[i + 2] };
                    for s in 0..12 {
                        let t = s as f32 / 12.0;
                        let t2 = t * t;
                        let t3 = t2 * t;
                        let cx = 0.5
                            * ((2.0 * p1.x)
                                + (-p0.x + p2.x) * t
                                + (2.0 * p0.x - 5.0 * p1.x + 4.0 * p2.x - p3.x) * t2
                                + (-p0.x + 3.0 * p1.x - 3.0 * p2.x + p3.x) * t3);
                        let cy = 0.5
                            * ((2.0 * p1.y)
                                + (-p0.y + p2.y) * t
                                + (2.0 * p0.y - 5.0 * p1.y + 4.0 * p2.y - p3.y) * t2
                                + (-p0.y + 3.0 * p1.y - 3.0 * p2.y + p3.y) * t3);
                        curve.push(pos2(cx, cy.clamp(plot.top(), plot.bottom())));
                    }
                }
                curve.push(pts[9]);

                {
                    let p = ui.painter();
                    // Live 10-band monochrome FFT spectrum silhouette glowing softly behind the EQ curve
                    let has_spec = self.display_spectrum.iter().any(|&v| v > 0.008);
                    if has_spec {
                        let sp_pts: Vec<Pos2> = (0..10)
                            .map(|i| {
                                let x = plot.left() + i as f32 * step_x;
                                let v = self.display_spectrum[i].clamp(0.0, 1.0);
                                let y = footer_y - 2.0 - v * (plot.height() * 0.90);
                                pos2(x, y.max(plot.top() + 4.0))
                            })
                            .collect();
                        let mut sp_curve: Vec<Pos2> = Vec::with_capacity(110);
                        for i in 0..9 {
                            let p0 = if i == 0 { sp_pts[0] } else { sp_pts[i - 1] };
                            let p1 = sp_pts[i];
                            let p2 = sp_pts[i + 1];
                            let p3 = if i + 2 >= 10 { sp_pts[9] } else { sp_pts[i + 2] };
                            for s in 0..12 {
                                let t = s as f32 / 12.0;
                                let t2 = t * t;
                                let t3 = t2 * t;
                                let cx = 0.5
                                    * ((2.0 * p1.x)
                                        + (-p0.x + p2.x) * t
                                        + (2.0 * p0.x - 5.0 * p1.x + 4.0 * p2.x - p3.x) * t2
                                        + (-p0.x + 3.0 * p1.x - 3.0 * p2.x + p3.x) * t3);
                                let cy = 0.5
                                    * ((2.0 * p1.y)
                                        + (-p0.y + p2.y) * t
                                        + (2.0 * p0.y - 5.0 * p1.y + 4.0 * p2.y - p3.y) * t2
                                        + (-p0.y + 3.0 * p1.y - 3.0 * p2.y + p3.y) * t3);
                                sp_curve.push(pos2(cx, cy.clamp(plot.top(), footer_y - 2.0)));
                            }
                        }
                        sp_curve.push(sp_pts[9]);
                        let mut sp_mesh = egui::Mesh::default();
                        let base_y = footer_y - 1.0;
                        for seg in 0..(sp_curve.len().saturating_sub(1)) {
                            let a = sp_curve[seg];
                            let b = sp_curve[seg + 1];
                            let i0 = sp_mesh.vertices.len() as u32;
                            sp_mesh.colored_vertex(a, Color32::from_white_alpha(26));
                            sp_mesh.colored_vertex(b, Color32::from_white_alpha(26));
                            sp_mesh.colored_vertex(pos2(a.x, base_y), Color32::from_white_alpha(2));
                            sp_mesh.colored_vertex(pos2(b.x, base_y), Color32::from_white_alpha(2));
                            sp_mesh.add_triangle(i0, i0 + 1, i0 + 2);
                            sp_mesh.add_triangle(i0 + 1, i0 + 3, i0 + 2);
                        }
                        p.add(egui::Shape::mesh(sp_mesh));
                        p.add(egui::Shape::line(sp_curve, Stroke::new(1.0_f32, Color32::from_white_alpha(46))));
                        // Crisp faint peak bars aligned to every EQ frequency column
                        for (i, &sp_pt) in sp_pts.iter().enumerate() {
                            let v = self.display_spectrum[i];
                            if v > 0.02 {
                                let bar_r = Rect::from_min_max(
                                    pos2(sp_pt.x - 4.0, sp_pt.y),
                                    pos2(sp_pt.x + 4.0, base_y),
                                );
                                p.rect_filled(bar_r, CornerRadius::same(2), Color32::from_white_alpha((v * 20.0).round() as u8));
                            }
                        }
                    }

                    // FirmX Monochrome dual titanium-boost / cool-slate-cut shaded curve fill (animated fade)
                    let mut fill_mesh = egui::Mesh::default();
                    for seg in 0..(curve.len().saturating_sub(1)) {
                        let a = curve[seg];
                        let b = curve[seg + 1];
                        let col_for = |y: f32| -> Color32 {
                            let active_col = if y <= zero_y {
                                Color32::from_white_alpha(38)
                            } else {
                                Color32::from_rgba_unmultiplied(110, 118, 138, 28)
                            };
                            crate::app::lerp_color(Color32::from_white_alpha(10), active_col, eq_on_t)
                        };
                        let idx0 = fill_mesh.vertices.len() as u32;
                        fill_mesh.colored_vertex(a, col_for(a.y));
                        fill_mesh.colored_vertex(b, col_for(b.y));
                        fill_mesh.colored_vertex(pos2(a.x, zero_y), Color32::TRANSPARENT);
                        fill_mesh.colored_vertex(pos2(b.x, zero_y), Color32::TRANSPARENT);
                        fill_mesh.add_triangle(idx0, idx0 + 1, idx0 + 2);
                        fill_mesh.add_triangle(idx0 + 1, idx0 + 3, idx0 + 2);
                    }
                    p.add(egui::Shape::mesh(fill_mesh));

                    let curve_col = crate::app::lerp_color(INK_DIM, INK_PURE, eq_on_t);
                    let glow_col = crate::app::lerp_color(
                        Color32::from_white_alpha(8),
                        Color32::from_white_alpha(32),
                        eq_on_t,
                    );
                    p.add(egui::Shape::line(curve.clone(), Stroke::new(5.5_f32, glow_col)));
                    p.add(egui::Shape::line(curve, Stroke::new(1.9_f32, curve_col)));

                    // Vertical stems + Ring-Outline Halo Circle Nodes with smooth animated radii & live dB numbers!
                    for i in 0..10 {
                        let g = disp_gains[i];
                        let pt = pts[i];
                        let is_sel = self.robx_eq_focused && self.robx_eq_selected_band == i;
                        let is_hov = hovered_band == Some(i);
                        let is_nonzero = g.abs() >= 0.05;
                        let r_target = if is_sel || is_hov { 17.4_f32 } else { 15.8_f32 };
                        let r_circle = ctx.animate_value_with_time(
                            ui.id().with(("robx_eq_node_r", i)),
                            r_target,
                            0.12,
                        );

                        if is_nonzero {
                            p.line_segment(
                                [pos2(pt.x, zero_y), pt],
                                Stroke::new(
                                    1.8_f32,
                                    if !eq_enabled {
                                        BORDER_SUB
                                    } else if is_sel {
                                        Color32::from_white_alpha(160)
                                    } else {
                                        Color32::from_white_alpha(65)
                                    },
                                ),
                            );
                        }

                        if is_sel && eq_enabled {
                            p.circle_filled(
                                pt,
                                r_circle + 5.0,
                                Color32::from_white_alpha(26),
                            );
                            p.circle_stroke(
                                pt,
                                r_circle + 5.0,
                                Stroke::new(1.0_f32, Color32::from_white_alpha(115)),
                            );
                        } else if is_hov && eq_enabled {
                            p.circle_filled(pt, r_circle + 3.5, Color32::from_white_alpha(20));
                        }

                        let stroke_col = if !eq_enabled {
                            BORDER_SUB
                        } else if is_sel {
                            INK_PURE
                        } else if is_nonzero {
                            INK_HIGH
                        } else {
                            Color32::from_rgb(66, 72, 92)
                        };
                        let text_col = if !eq_enabled {
                            INK_DIM
                        } else if is_sel || is_nonzero {
                            INK_PURE
                        } else {
                            INK_MID
                        };

                        p.circle_filled(pt, r_circle, Color32::from_rgb(12, 14, 20));
                        p.circle_stroke(
                            pt,
                            r_circle,
                            Stroke::new(if is_sel { 2.0_f32 } else { 1.5_f32 }, stroke_col),
                        );

                        if self.robx_eq_edit_band != Some(i) {
                            let val_txt = if g > 0.04 {
                                format!("+{g:.1}")
                            } else if g.abs() < 0.04 {
                                "0.0".to_string()
                            } else {
                                format!("{g:.1}")
                            };
                            p.text(pt, Align2::CENTER_CENTER, val_txt, font_semi(9.4), text_col);
                        }
                    }
                }

                // Inline Floating Circle Text Editor (when user double-clicks a circle or presses Enter)
                if let Some(edit_idx) = self.robx_eq_edit_band {
                    let pt = pts[edit_idx];
                    let mut commit_edit = false;
                    let mut cancel_edit = false;
                    let area_resp = egui::Area::new(egui::Id::new("robx_eq_circle_edit"))
                        .order(egui::Order::Foreground)
                        .fixed_pos(pos2(pt.x - 24.0, pt.y - 13.0))
                        .show(&ctx, |ui| {
                            Frame::NONE
                                .fill(Color32::from_rgb(20, 22, 29))
                                .stroke(Stroke::new(1.8_f32, INK_PURE))
                                .corner_radius(CornerRadius::same(13))
                                .inner_margin(Margin::symmetric(4, 2))
                                .show(ui, |ui| {
                                    let te = ui.add_sized(
                                        vec2(40.0, 20.0),
                                        egui::TextEdit::singleline(&mut self.robx_eq_edit_text)
                                            .horizontal_align(Align::Center)
                                            .frame(false)
                                            .text_color(INK_PURE)
                                            .char_limit(6),
                                    );
                                    if self.robx_eq_edit_just_opened {
                                        te.request_focus();
                                        self.robx_eq_edit_just_opened = false;
                                    }
                                    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                        cancel_edit = true;
                                    } else if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                        commit_edit = true;
                                    } else if te.lost_focus() {
                                        commit_edit = true;
                                    }
                                });
                        });
                    if !cancel_edit && !commit_edit && ctx.input(|i| i.pointer.any_pressed()) {
                        if let Some(ppos) = ctx.input(|i| i.pointer.interact_pos()) {
                            if !area_resp.response.rect.contains(ppos) {
                                commit_edit = true;
                            }
                        }
                    }
                    if commit_edit {
                        let cleaned = self.robx_eq_edit_text.trim().replace(',', ".");
                        if let Ok(parsed) = cleaned.parse::<f32>() {
                            if parsed.is_finite() {
                                let sn = ((parsed * 10.0).round() * 0.1).clamp(-12.0, 12.0);
                                self.hs_draft.eq_gains_db[edit_idx] = sn;
                                self.hs_draft.eq_preset = EqPreset::Custom;
                                self.push_hs_live();
                            }
                        }
                        self.robx_eq_edit_band = None;
                    } else if cancel_edit {
                        self.robx_eq_edit_band = None;
                    }
                }

                // Exact Pixel-Aligned Frequency Labels (32 Hz .. 16 kHz) centered straight under
                // every EQ circle line inside the bottom ruler strip!
                for i in 0..10 {
                    let x = plot.left() + i as f32 * step_x;
                    let is_sel = self.robx_eq_focused && self.robx_eq_selected_band == i;
                    let fr = Rect::from_center_size(pos2(x, lbl_cy), vec2(lbl_w, 20.0));
                    let fresp = ui.interact(fr, ui.id().with(("robx_eq_lbl", i)), Sense::click());
                    let f_hov = fresp.hovered();
                    if f_hov {
                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if fresp
                        .on_hover_text(format!(
                            "{} ({:+.1} dB) - Click to focus for arrow keys",
                            EQ_BAND_LABELS[i], self.hs_draft.eq_gains_db[i]
                        ))
                        .clicked()
                    {
                        self.robx_eq_selected_band = i;
                        self.robx_eq_focused = true;
                        self.robx_eq_edit_band = None;
                    }
                    let fp = ui.painter();
                    if is_sel {
                        fp.rect_filled(fr, CornerRadius::same(5), Color32::from_rgb(26, 28, 36));
                        fp.rect_stroke(
                            fr,
                            CornerRadius::same(5),
                            Stroke::new(1.0_f32, Color32::from_rgb(86, 90, 106)),
                            StrokeKind::Inside,
                        );
                    } else if f_hov {
                        fp.rect_filled(fr, CornerRadius::same(5), BG_HOVER);
                    }
                    let lbl_font = if step_x < 60.0 {
                        if is_sel { font_semi(8.8) } else { font_med(8.8) }
                    } else if is_sel {
                        font_semi(9.6)
                    } else {
                        font_med(9.5)
                    };
                    fp.text(
                        fr.center(),
                        Align2::CENTER_CENTER,
                        EQ_BAND_LABELS[i],
                        lbl_font,
                        if is_sel && eq_enabled {
                            INK_PURE
                        } else if f_hov {
                            INK_PURE
                        } else if eq_enabled {
                            INK_MID
                        } else {
                            INK_DIM
                        },
                    );
                }

                ui.add_space(8.0);

                // Symmetrical, Optically Centered Auto Volume Protection & Output Gain Cards
                let mut auto = self.hs_draft.auto_preamp;
                let mut trim = self.hs_draft.manual_preamp_db;
                let mut preamp_commit = false;
                let avail_w = ui.available_width();
                let gap_w = 10.0_f32;
                let half_w = ((avail_w - gap_w) * 0.5).floor().max(180.0);
                let card_inner_h = 56.0_f32;
                let eq_l_key = egui::Id::new("eq_auto_prot_content_h");
                let eq_r_key = egui::Id::new("eq_out_gain_content_h");
                let prev_lh: f32 = ui.ctx().data(|d| d.get_temp(eq_l_key)).unwrap_or(30.0);
                let prev_rh: f32 = ui.ctx().data(|d| d.get_temp(eq_r_key)).unwrap_or(46.0);

                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;

                    // Left Card: Auto Volume Protection (measured 0-drift vertical centering)
                    ui.allocate_ui_with_layout(
                        vec2(half_w, 0.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_min_width(half_w);
                            ui.set_max_width(half_w);
                            Frame::NONE
                                .fill(if auto { Color32::from_rgb(20, 21, 27) } else { BG_STAGE })
                                .stroke(Stroke::new(
                                    1.0_f32,
                                    if auto { Color32::from_rgb(66, 70, 84) } else { BORDER_HAIR },
                                ))
                                .corner_radius(CornerRadius::same(10))
                                .inner_margin(Margin::symmetric(12, 8))
                                .show(ui, |ui| {
                                    let iw = (half_w - 24.0).max(120.0);
                                    ui.allocate_ui_with_layout(
                                        vec2(iw, card_inner_h),
                                        Layout::left_to_right(Align::Center),
                                        |ui| {
                                            ui.set_min_height(card_inner_h);
                                            draw_fx_icon_badge(ui, FxIconKind::Shield, auto);
                                            ui.add_space(10.0);
                                            let mid_w = (iw - 38.0 - 46.0).max(110.0);
                                            let top_pad = ((card_inner_h - prev_lh) * 0.5).max(0.0);
                                            ui.allocate_ui_with_layout(
                                                vec2(mid_w, card_inner_h),
                                                Layout::top_down(Align::Min),
                                                |ui| {
                                                    ui.set_min_width(mid_w);
                                                    ui.set_max_width(mid_w);
                                                    ui.spacing_mut().item_spacing.y = 0.0;
                                                    if top_pad > 0.0 {
                                                        ui.add_space(top_pad);
                                                    }
                                                    let y0 = ui.cursor().top();
                                                    ui.horizontal(|ui| {
                                                        ui.label(txt_semi("Auto Volume Protection", 11.4, INK_PURE));
                                                        ui.add_space(6.0);
                                                        if auto {
                                                            status_badge_pill(ui, "Safe · Limiter", true);
                                                        } else {
                                                            status_badge_neutral(ui, "Direct · 0 dB");
                                                        }
                                                    });
                                                    ui.add_space(2.5);
                                                    ui.label(txt_reg(
                                                        if auto {
                                                            if self.hs_draft.dsp_engine == DspEngineMode::RobX {
                                                                "RobX 0-latency peak limiter keeps highs clean & punchy."
                                                            } else {
                                                                "Boom 3D peak limiter prevents clipping at full volume."
                                                            }
                                                        } else {
                                                            "Full unity gain with safety ceiling only."
                                                        },
                                                        9.4,
                                                        INK_DIM,
                                                    ));
                                                    let h = (ui.cursor().top() - y0).max(12.0);
                                                    if (h - prev_lh).abs() > 0.5 {
                                                        ui.ctx().data_mut(|d| d.insert_temp(eq_l_key, h));
                                                        ui.ctx().request_repaint();
                                                    }
                                                },
                                            );
                                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                if pill_toggle(ui, &mut auto).changed() {
                                                    self.hs_draft.auto_preamp = auto;
                                                    self.push_hs_live();
                                                    preamp_commit = true;
                                                }
                                            });
                                        },
                                    );
                                });
                        },
                    );

                    ui.add_space(gap_w);

                    // Right Card: Output Gain (measured 0-drift vertical centering mirroring Left card)
                    ui.allocate_ui_with_layout(
                        vec2(half_w, 0.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_min_width(half_w);
                            ui.set_max_width(half_w);
                            let trim_active = self.hs_draft.manual_preamp_db.abs() >= 0.05;
                            Frame::NONE
                                .fill(if trim_active { Color32::from_rgb(20, 21, 27) } else { BG_STAGE })
                                .stroke(Stroke::new(
                                    1.0_f32,
                                    if trim_active { Color32::from_rgb(66, 70, 84) } else { BORDER_HAIR },
                                ))
                                .corner_radius(CornerRadius::same(10))
                                .inner_margin(Margin::symmetric(12, 8))
                                .show(ui, |ui| {
                                    let iw = (half_w - 24.0).max(120.0);
                                    ui.allocate_ui_with_layout(
                                        vec2(iw, card_inner_h),
                                        Layout::left_to_right(Align::Center),
                                        |ui| {
                                            ui.set_min_height(card_inner_h);
                                            draw_fx_icon_badge(ui, FxIconKind::Gain, trim_active);
                                            ui.add_space(10.0);
                                            let right_inner = (iw - 38.0).max(100.0);
                                            let top_pad = ((card_inner_h - prev_rh) * 0.5).max(0.0);
                                            ui.allocate_ui_with_layout(
                                                vec2(right_inner, card_inner_h),
                                                Layout::top_down(Align::Min),
                                                |ui| {
                                                    ui.set_min_width(right_inner);
                                                    ui.set_max_width(right_inner);
                                                    ui.spacing_mut().item_spacing.y = 0.0;
                                                    if top_pad > 0.0 {
                                                        ui.add_space(top_pad);
                                                    }
                                                    let y0 = ui.cursor().top();
                                                    ui.allocate_ui_with_layout(
                                                        vec2(right_inner, 0.0),
                                                        Layout::left_to_right(Align::Center),
                                                        |ui| {
                                                            ui.set_min_width(right_inner);
                                                            ui.set_max_width(right_inner);
                                                            ui.vertical(|ui| {
                                                                ui.spacing_mut().item_spacing.y = 2.0;
                                                                ui.label(txt_semi("Output Gain", 11.4, INK_PURE));
                                                                ui.label(txt_reg(
                                                                    "Adjusts overall EQ loudness (-12 to +6 dB).",
                                                                    9.4,
                                                                    INK_DIM,
                                                                ));
                                                            });
                                                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                                let trim_lbl = format!("{trim:+.1} dB");
                                                                if crate::app::editable_num_chip_f32(
                                                                    ui,
                                                                    "robx_eq_gain_chip",
                                                                    &mut trim,
                                                                    -12.0,
                                                                    6.0,
                                                                    0.5,
                                                                    1,
                                                                    &trim_lbl,
                                                                    58.0,
                                                                    20.0,
                                                                    ui.is_enabled(),
                                                                ) {
                                                                    self.hs_draft.manual_preamp_db =
                                                                        ((trim * 10.0).round() * 0.1).clamp(-12.0, 6.0);
                                                                    self.push_hs_live();
                                                                    preamp_commit = true;
                                                                }
                                                                if trim_active {
                                                                    ui.add_space(4.0);
                                                                    if channel_action_pill_tone(
                                                                        ui,
                                                                        ChannelPillIcon::Reset,
                                                                        "0.0",
                                                                        vec2(46.0, 20.0),
                                                                        ChannelPillTone::Subtle,
                                                                    )
                                                                    .on_hover_text("Reset Output Gain to 0.0 dB")
                                                                    .clicked()
                                                                    {
                                                                        self.hs_draft.manual_preamp_db = 0.0;
                                                                        self.push_hs_live();
                                                                        preamp_commit = true;
                                                                    }
                                                                }
                                                            });
                                                        },
                                                    );
                                                    ui.add_space(4.0);
                                                    let mut sld_g = self.hs_draft.manual_preamp_db;
                                                    let resp = draw_bipolar_slider_height(
                                                        ui,
                                                        "robx_eq_gain_sld",
                                                        &mut sld_g,
                                                        -12.0,
                                                        6.0,
                                                        0.0,
                                                        14.0,
                                                        |v, _, _| v,
                                                    );
                                                    if resp.changed() {
                                                        let sn = ((sld_g * 10.0).round() * 0.1).clamp(-12.0, 6.0);
                                                        self.hs_draft.manual_preamp_db =
                                                            if sn.abs() < 0.15 { 0.0 } else { sn };
                                                        self.push_hs_live();
                                                    }
                                                    if slider_released(&resp) {
                                                        preamp_commit = true;
                                                    }
                                                    let h = (ui.cursor().top() - y0).max(16.0);
                                                    if (h - prev_rh).abs() > 0.5 {
                                                        ui.ctx().data_mut(|d| d.insert_temp(eq_r_key, h));
                                                        ui.ctx().request_repaint();
                                                    }
                                                },
                                            );
                                        },
                                    );
                                });
                        },
                    );
                });

                if preamp_commit {
                    self.push_hs_dsp(true);
                }
            });
        })
    }

    // =========================================================================
    // RobX Tab 5: Engine (Dedicated Audio Engine Control, Setup & Diagnostics)
    // =========================================================================
    pub(crate) fn ui_robx_engine(&mut self, ui: &mut Ui) {
        let _ = self.ui_robx_engine_measured(ui);
    }

    pub(crate) fn ui_robx_engine_measured(&mut self, ui: &mut Ui) -> (Rect, Rect) {
        let gap = 16.0_f32;
        let avail = ui.available_width();
        let mut left = Rect::NOTHING;
        let mut right = Rect::NOTHING;

        if avail >= 740.0 {
            let col_w = ((avail - gap) * 0.5).floor();
            let min_h = self.cached_row_h("robx_eng_row");
            let hero_min = self.cached_row_h("robx_eng_hero");
            let diag_min = self.cached_row_h("robx_eng_diag");
            let mut nat_l = 0.0_f32;
            let mut nat_r = 0.0_f32;
            let mut hero_l = 0.0_f32;
            let mut hero_r = 0.0_f32;
            let mut diag_l = 0.0_f32;
            let mut diag_r = 0.0_f32;

            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.allocate_ui_with_layout(
                    vec2(col_w, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_min_width(col_w);
                        ui.set_max_width(col_w);
                        (left, nat_l, hero_l, diag_l) =
                            self.ui_robx_engine_status_card(ui, min_h, hero_min, diag_min);
                    },
                );
                ui.add_space(gap);
                ui.allocate_ui_with_layout(
                    vec2(col_w, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_min_width(col_w);
                        ui.set_max_width(col_w);
                        (right, nat_r, hero_r, diag_r) =
                            self.ui_robx_engine_output_card(ui, min_h, hero_min, diag_min);
                    },
                );
            });
            self.sync_row_height(ui.ctx(), "robx_eng_hero", hero_l, hero_r);
            self.sync_row_height(ui.ctx(), "robx_eng_diag", diag_l, diag_r);
            self.sync_row_height(ui.ctx(), "robx_eng_row", nat_l, nat_r);
        } else {
            (left, _, _, _) = self.ui_robx_engine_status_card(ui, 0.0, 0.0, 0.0);
            ui.add_space(12.0);
            (right, _, _, _) = self.ui_robx_engine_output_card(ui, 0.0, 0.0, 0.0);
        }

        // Slim monochrome utility bar beneath Engine cards: Per-Device Auto Profiles, Global Hotkeys & JSON Backup
        ui.add_space(10.0);
        let util_r = Frame::NONE
            .fill(crate::app::BG_CARD)
            .stroke(Stroke::new(1.0_f32, BORDER_HAIR))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::symmetric(14, 8))
            .show(ui, |ui| {
                let row_w = ui.available_width();
                ui.set_width(row_w);
                ui.allocate_ui_with_layout(
                    vec2(row_w, 26.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.set_min_height(26.0);
                        ui.spacing_mut().item_spacing.x = 0.0;
                        let mut pd_on = self.hs_draft.per_device_profiles_enabled;
                        if pill_toggle_sm(ui, &mut pd_on).changed() {
                            self.hs_draft.per_device_profiles_enabled = pd_on;
                            self.send_hs(HeadsetCommand::SetPerDeviceProfilesEnabled(pd_on));
                        }
                        ui.add_space(7.0);
                        let dev_cnt = self.hs_draft.device_profiles.len();
                        ui.label(txt_med("Per-Device Profiles", 10.6, INK_PURE))
                            .on_hover_text(format!(
                                "Automatically saves & restores EQ, 2.0/7.1 mode, and Studio FX per playback endpoint ({dev_cnt} saved)"
                            ));

                        ui.add_space(14.0);
                        let (sep1, _) = ui.allocate_exact_size(vec2(1.0, 16.0), Sense::hover());
                        ui.painter().line_segment(
                            [pos2(sep1.center().x, sep1.top()), pos2(sep1.center().x, sep1.bottom())],
                            Stroke::new(1.0_f32, BORDER_HAIR),
                        );
                        ui.add_space(14.0);

                        let mut hk_on = self.hs_draft.global_hotkeys_enabled;
                        if pill_toggle_sm(ui, &mut hk_on).changed() {
                            self.hs_draft.global_hotkeys_enabled = hk_on;
                            self.send_hs(HeadsetCommand::SetGlobalHotkeysEnabled(hk_on));
                        }
                        ui.add_space(7.0);
                        ui.label(txt_med("Global Hotkeys", 10.6, INK_PURE))
                            .on_hover_text("Customize or pause all 10 global shortcuts via the Hotkeys button in the bottom bar.");
                        ui.add_space(6.0);
                        ui.label(txt_reg("10 customizable", 9.2, INK_DIM));

                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            if outline_button(ui, "Import JSON", vec2(84.0, 24.0))
                                .on_hover_text("Import EQ custom profiles & per-device profiles from JSON")
                                .clicked()
                            {
                                self.send_hs(HeadsetCommand::ImportProfilesJson);
                            }
                            if outline_button(ui, "Export JSON", vec2(84.0, 24.0))
                                .on_hover_text("Export EQ custom profiles & per-device profiles to JSON")
                                .clicked()
                            {
                                self.send_hs(HeadsetCommand::ExportProfilesJson);
                            }
                        });
                    },
                );
            })
            .response
            .rect;

        // Extend reported bottom slightly to include utility bar inside single-view regression check
        let left_out = Rect::from_min_max(left.min, pos2(left.right(), util_r.bottom()));
        let right_out = Rect::from_min_max(right.min, pos2(right.right(), util_r.bottom()));
        (left_out, right_out)
    }

    fn ui_robx_engine_status_card(
        &mut self,
        ui: &mut Ui,
        min_h: f32,
        hero_min_h: f32,
        diag_min_h: f32,
    ) -> (Rect, f32, f32, f32) {
        let apo = self.hs_snap.eq_apo.clone();
        let ready = apo.ready_for_render();
        let mut hero_nat = 0.0_f32;
        let mut diag_nat = 0.0_f32;

        let (card_rect, card_nat) = panel_card_equal(ui, min_h, |ui| {
            // Band 1: Panel header (fixed 22 px min-height to align identically with right column)
            let cur_eng = self.hs_draft.dsp_engine;
            ui.horizontal(|ui| {
                ui.set_min_height(22.0);
                ui.label(txt_med("ROBX AUDIO ENGINE", 10.5, INK_DIM));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if !ready {
                        if apo.installed {
                            status_badge_pill(ui, "Setup Needed", false);
                        } else {
                            status_badge_neutral(ui, "Not Installed");
                        }
                    } else if !self.hs_draft.master_enabled {
                        status_badge_neutral(ui, "Bypassed");
                    } else if apo.dsp_dll_deployed {
                        status_badge_pill(
                            ui,
                            if cur_eng == DspEngineMode::RobX {
                                "RobX Engine Live"
                            } else {
                                "Boom3D Engine Live"
                            },
                            true,
                        );
                    } else {
                        status_badge_pill(ui, "APO Active", true);
                    }
                });
            });
            ui.add_space(10.0);

            // Band 2: Top Hero Card (Master Processing + Live RobX vs Boom3D DSP Engine Selector)
            let hero_key = egui::Id::new("robx_eng_hero_left_nat");
            let prev_hero_h: f32 = ui.ctx().data(|d| d.get_temp(hero_key)).unwrap_or(110.0);
            let top_pad = if hero_min_h > prev_hero_h + 1.0 {
                (hero_min_h - prev_hero_h) * 0.5
            } else {
                0.0
            };
            hero_nat = crate::app::inset_system_card_equal(ui, hero_min_h, |ui| {
                let w = ui.available_width();
                ui.spacing_mut().item_spacing.y = 0.0;
                if top_pad > 0.0 {
                    ui.add_space(top_pad);
                }
                let y0 = ui.cursor().top();
                // Optically centered Master Audio Processing row (exact 0.0 px drift between badge, text & toggle)
                {
                    let mut m_on = self.hs_draft.master_enabled;
                    let (row_r, _) = ui.allocate_exact_size(vec2(w, 34.0), Sense::hover());
                    let rcy = row_r.center().y;
                    let badge_r = Rect::from_min_size(pos2(row_r.left(), rcy - 14.0), vec2(28.0, 28.0));
                    {
                        let p = ui.painter();
                        let t_anim = self.anim_clock.elapsed().as_secs_f32();
                        let (fill, border, ic_col) = if !ready {
                            (
                                Color32::from_rgba_unmultiplied(245, 158, 11, 22),
                                Color32::from_rgba_unmultiplied(245, 158, 11, 110),
                                Color32::from_rgb(252, 211, 77),
                            )
                        } else if m_on {
                            (BG_TRACK, BORDER_STRONG, INK_PURE)
                        } else {
                            (BG_VOID, BORDER_HAIR, INK_DIM)
                        };
                        p.rect_filled(badge_r, CornerRadius::same(7), fill);
                        p.rect_stroke(badge_r, CornerRadius::same(7), Stroke::new(1.0_f32, border), StrokeKind::Inside);
                        crate::app::draw_icon_robx_animated(
                            p,
                            badge_r.center(),
                            ic_col,
                            t_anim,
                            self.display_out_peak,
                            ready && m_on && !self.hs_snap.render_muted,
                            ready && m_on && self.hs_snap.render_muted,
                            !ready,
                            ready && m_on,
                        );
                        if ready && !m_on {
                            // Crisp diagonal slash signifying RobX Disabled
                            let sc = badge_r.center();
                            p.line_segment(
                                [pos2(sc.x - 8.5, sc.y + 7.5), pos2(sc.x + 8.5, sc.y - 7.5)],
                                Stroke::new(1.7_f32, BG_VOID),
                            );
                            p.line_segment(
                                [pos2(sc.x - 8.5, sc.y + 7.5), pos2(sc.x + 8.5, sc.y - 7.5)],
                                Stroke::new(1.2_f32, INK_DIM),
                            );
                        }
                    }
                    let text_l = row_r.left() + 38.0;
                    let text_max_w = (w - 38.0 - 48.0).max(100.0);
                    let p = ui.painter();
                    let title_f = font_semi(12.0);
                    let desc_f = font_reg(9.6);
                    let title_txt = if !ready {
                        "RobX Audio"
                    } else if m_on {
                        "RobX Enabled"
                    } else {
                        "RobX Disabled"
                    };
                    let t_str = crate::app::fit_text_to_width(p, title_txt, title_f.clone(), text_max_w);
                    let d_str = crate::app::fit_text_to_width(p, "Controls Rob3D, Equalizer, ENC & Voice FX.", desc_f.clone(), text_max_w);
                    let tg = p.layout_no_wrap(t_str, title_f.clone(), if ready { INK_PURE } else { INK_DIM });
                    let dg = p.layout_no_wrap(d_str, desc_f.clone(), INK_DIM);
                    let t_off = crate::app::optical_text_offset_y(p, &title_f);
                    let d_off = crate::app::optical_text_offset_y(p, &desc_f);
                    p.galley(pos2(text_l, rcy - 6.8 - t_off), tg, if ready { INK_PURE } else { INK_DIM });
                    p.galley(pos2(text_l, rcy + 7.2 - d_off), dg, INK_DIM);

                    let tog_r = Rect::from_min_size(pos2(row_r.right() - 44.0, rcy - 12.0), vec2(44.0, 24.0));
                    {
                        let mut tog_ui = ui.new_child(
                            egui::UiBuilder::new()
                                .id_salt("eng_master_tog")
                                .max_rect(tog_r)
                                .layout(Layout::right_to_left(Align::Center)),
                        );
                        tog_ui.add_enabled_ui(ready, |ui| {
                            if pill_toggle(ui, &mut m_on).changed() {
                                self.hs_draft.master_enabled = m_on;
                                self.push_hs_dsp(false);
                            }
                        });
                    }
                }

                ui.add_space(9.0);
                let (sep, _) = ui.allocate_exact_size(vec2(w, 1.0), Sense::hover());
                ui.painter().line_segment(
                    [pos2(sep.left(), sep.center().y), pos2(sep.right(), sep.center().y)],
                    Stroke::new(1.0_f32, BORDER_HAIR),
                );
                ui.add_space(8.0);

                // Dual Studio DSP Engine Switcher (RobX Engine vs Boom3D Engine, click-free live A/B!)
                ui.horizontal(|ui| {
                    ui.label(txt_med("AUDIO DSP ENGINE", 8.6, INK_DIM));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(txt_reg("Live click-free switch", 8.8, INK_DIM));
                    });
                });
                ui.add_space(6.0);

                let card_gap = 8.0_f32;
                let opt_w = ((w - card_gap) * 0.5).floor().max(112.0);
                let opt_h = 44.0_f32;
                let mut pick_engine: Option<DspEngineMode> = None;

                ui.add_enabled_ui(ready, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = card_gap;
                        let specs = [
                            (
                                DspEngineMode::RobX,
                                "RobX Engine",
                                "Hi-Fi Boom3D Base · HD FX",
                                "HD",
                                "RobX Engine (Built on Exact Boom 3D Foundation + Hi-Fi Upgrades):\n\
                                 - Equalizer & Fidelity: Exact Boom 3D curves via 64-bit Vicanek de-cramped EQ + linear air polish\n\
                                 - Ambience: Exact Boom 3D immersion + LR4 95 Hz sub-bass protection & centered vocals\n\
                                 - Spatial: Sample-rate-exact bass-clean Freeverb + silky damping + symmetric L/R cross-delay\n\
                                 - Night Mode: Stereo-linked soft-knee 3.2:1 DRC with fast musical recovery\n\
                                 - Pitch: 16-tap Kaiser-Sinc + 64-tap Kaiser FIR on exact 82 ms WSOLA (flat to 19.5 kHz)",
                            ),
                            (
                                DspEngineMode::Boom3D,
                                "Boom3D Engine",
                                "Original Boom 3D FX · EQ",
                                "CLASSIC",
                                "Boom3D Engine (Original 1:1 Boom 3D Signal Chain):\n\
                                 - Exact Boom 3D Ambience, Fidelity, Night Mode & Spatial\n\
                                 - Stock SoundTouch WSOLA Pitch & 10-Band RBJ Equalizer\n\
                                 - Switch anytime to A/B compare live against RobX Engine",
                            ),
                        ];

                        for (mode, title, sub, tag, tip) in specs {
                            let selected = self.hs_draft.dsp_engine == mode;
                            let (r, resp) =
                                ui.allocate_exact_size(vec2(opt_w, opt_h), Sense::click());
                            let hov = resp.hovered();
                            if hov && ui.is_enabled() {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                            }
                            if resp.on_hover_text(tip).clicked() && !selected {
                                pick_engine = Some(mode);
                            }
                            let p = ui.painter();
                            let bg = if selected {
                                Color32::from_rgb(24, 26, 34)
                            } else if hov {
                                BG_HOVER
                            } else {
                                BG_VOID
                            };
                            let brd = if selected {
                                if mode == DspEngineMode::RobX {
                                    Color32::from_rgb(96, 100, 118)
                                } else {
                                    BORDER_STRONG
                                }
                            } else if hov {
                                BORDER_SUB
                            } else {
                                BORDER_HAIR
                            };
                            p.rect_filled(r, CornerRadius::same(8), bg);
                            p.rect_stroke(r, CornerRadius::same(8), Stroke::new(1.0_f32, brd), StrokeKind::Inside);

                            let dot_c = pos2(r.left() + 12.0, r.top() + 15.0);
                            if selected {
                                let accent = INK_PURE;
                                p.circle_filled(dot_c, 5.2, accent.gamma_multiply(0.18));
                                p.circle_filled(dot_c, 2.8, accent);
                            } else {
                                p.circle_stroke(dot_c, 2.6, Stroke::new(1.0_f32, BORDER_STRONG));
                            }

                            let tag_w = if tag.len() <= 2 { 24.0 } else { 44.0 };
                            let title_max_w = (r.width() - 22.0 - tag_w - 14.0).max(48.0);
                            let fitted_title = crate::app::fit_text_to_width(p, title, font_semi(10.8), title_max_w);
                            p.text(
                                pos2(r.left() + 21.0, r.top() + 15.0),
                                Align2::LEFT_CENTER,
                                fitted_title,
                                font_semi(10.8),
                                if selected { INK_PURE } else { INK_HIGH },
                            );

                            let tag_r = Rect::from_min_size(
                                pos2(r.right() - tag_w - 8.0, r.top() + 8.0),
                                vec2(tag_w, 14.0),
                            );
                            p.rect_filled(
                                tag_r,
                                CornerRadius::same(4),
                                if selected && mode == DspEngineMode::RobX {
                                    Color32::from_rgb(34, 37, 48)
                                } else {
                                    BG_TRACK
                                },
                            );
                            p.text(
                                tag_r.center(),
                                Align2::CENTER_CENTER,
                                tag,
                                font_semi(7.8),
                                if selected {
                                    INK_PURE
                                } else {
                                    INK_DIM
                                },
                            );

                            let fitted_sub = crate::app::fit_text_to_width(
                                p,
                                sub,
                                font_reg(8.8),
                                (r.width() - 28.0).max(60.0),
                            );
                            p.text(
                                pos2(r.left() + 21.0, r.bottom() - 12.0),
                                Align2::LEFT_CENTER,
                                fitted_sub,
                                font_reg(8.8),
                                if selected { INK_MID } else { INK_DIM },
                            );
                        }
                    });
                });

                if let Some(next_eng) = pick_engine {
                    self.hs_draft.dsp_engine = next_eng;
                    self.push_hs_live();
                    self.push_hs_dsp(true);
                    self.show_toast(
                        match next_eng {
                            DspEngineMode::RobX => "Switched live to RobX Engine (upgraded HD Studio FX).",
                            DspEngineMode::Boom3D => "Switched live to Boom3D Engine (original Boom 3D FX).",
                        },
                        false,
                    );
                }

                let nat_h = (ui.cursor().top() - y0).max(60.0);
                if (nat_h - prev_hero_h).abs() > 0.5 {
                    ui.ctx().data_mut(|d| d.insert_temp(hero_key, nat_h));
                    ui.ctx().request_repaint();
                }
            });
            // Report unpadded natural height so hero_min_h never feedback-grows!
            hero_nat = ui.ctx().data(|d| d.get_temp(hero_key)).unwrap_or(hero_nat);

            ui.add_space(10.0);

            // Band 3: Middle Diagnostics Card (4 structured rows mirroring right column)
            diag_nat = crate::app::inset_system_card_equal(ui, diag_min_h, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.label(txt_med("ENGINE PIPELINE", 9.8, INK_DIM));
                ui.add_space(6.0);
                health_row(
                    ui,
                    "RobX Audio Host",
                    if apo.installed {
                        "Equalizer APO host installed (anti-cheat safe)"
                    } else {
                        "Installs and attaches all devices in one click"
                    },
                    apo.installed,
                    if apo.installed { "Installed" } else { "Missing" },
                    false,
                );
                health_row(
                    ui,
                    "Output Device Hook",
                    if apo.render_attached && apo.render_needs_premix {
                        "Bluetooth active via pre-mix (Attach All for SFX/MFX)"
                    } else if apo.render_attached {
                        "Attached to your currently selected playback device"
                    } else {
                        "Click Attach All Devices to enable live playback DSP"
                    },
                    apo.render_attached,
                    if apo.render_attached { "Attached" } else { "Unbound" },
                    true,
                );
                health_row(
                    ui,
                    "RobX_DSP.dll Plugin",
                    if apo.dsp_dll_deployed {
                        if self.hs_draft.dsp_engine == DspEngineMode::RobX {
                            "RobX Engine active (HD Studio FX + 10-Band EQ)"
                        } else {
                            "Boom3D Engine active (Original Boom 3D FX + EQ)"
                        }
                    } else {
                        "Deploys automatically once RobX Engine is installed"
                    },
                    apo.dsp_dll_deployed,
                    if apo.dsp_dll_deployed {
                        self.hs_draft.dsp_engine.short_label()
                    } else {
                        "Standby"
                    },
                    true,
                );
                health_row(
                    ui,
                    "Microphone Hook",
                    if apo.capture_attached {
                        "Attached to mic for ENC, Low-Cut & Voice Changer"
                    } else {
                        "Optional: attaches automatically with Attach All Devices"
                    },
                    apo.capture_attached,
                    if apo.capture_attached { "Attached" } else { "Optional" },
                    true,
                );
            });

            ui.add_space(10.0);

            // Band 4: Equal-width sleek icon-pill footer bar mirroring right column
            let busy = is_robx_engine_installing();
            let show_selector = apo.installed && !ready;
            let avail_btn = ui.available_width();
            let n_btns = if show_selector { 3.0_f32 } else { 2.0_f32 };
            let bw = ((avail_btn - 8.0 * (n_btns - 1.0)) / n_btns).floor().max(84.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if !apo.installed {
                    let lbl = if busy { "Installing..." } else { "Install RobX Engine" };
                    ui.add_enabled_ui(!busy, |ui| {
                        if channel_action_pill_tone(ui, ChannelPillIcon::Plug, lbl, vec2(bw, 28.0), ChannelPillTone::Primary)
                            .on_hover_text("Deploys the DLL-only Equalizer APO (GPLv2) hook engine into C:\\Program Files\\FirmX\\engine and attaches all audio devices (no GUI apps)")
                            .clicked()
                        {
                            self.send_hs(HeadsetCommand::InstallRobXEngine);
                        }
                    });
                    if channel_action_pill_tone(ui, ChannelPillIcon::Reset, "Refresh Status", vec2(bw, 28.0), ChannelPillTone::Subtle).clicked() {
                        self.send_hs(HeadsetCommand::Refresh);
                    }
                } else if !ready {
                    let lbl = if busy { "Attaching..." } else { "Attach All Devices" };
                    ui.add_enabled_ui(!busy, |ui| {
                        if channel_action_pill_tone(ui, ChannelPillIcon::Plug, lbl, vec2(bw, 28.0), ChannelPillTone::Primary)
                            .on_hover_text("Attach RobX Audio Engine to all speakers, headphones, Bluetooth & mics on this PC")
                            .clicked()
                        {
                            self.send_hs(HeadsetCommand::InstallRobXEngine);
                        }
                    });
                    let has_selector = self
                        .hs_snap
                        .eq_apo
                        .install_path
                        .as_ref()
                        .is_some_and(|d| {
                            d.join("DeviceSelector.exe").exists()
                                || d.join("Configurator.exe").exists()
                        });
                    if has_selector
                        && channel_action_pill_tone(
                            ui,
                            ChannelPillIcon::Sliders,
                            if bw < 122.0 { "Selector" } else { "Device Selector" },
                            vec2(bw, 28.0),
                            ChannelPillTone::Subtle,
                        )
                        .on_hover_text("Open Equalizer APO Device Selector for manual endpoint overrides")
                        .clicked()
                    {
                        self.send_hs(HeadsetCommand::LaunchEqApoConfigurator);
                    }
                    if channel_action_pill_tone(ui, ChannelPillIcon::Reset, "Refresh", vec2(bw, 28.0), ChannelPillTone::Subtle).clicked() {
                        self.send_hs(HeadsetCommand::Refresh);
                    }
                } else {
                    if channel_action_pill_tone(ui, ChannelPillIcon::Bolt, "Reapply Live DSP", vec2(bw, 28.0), ChannelPillTone::Primary).clicked() {
                        self.push_hs_dsp(false);
                    }
                    let attach_lbl = if busy { "Attaching..." } else { "Attach All Devices" };
                    ui.add_enabled_ui(!busy, |ui| {
                        if channel_action_pill_tone(ui, ChannelPillIcon::Plug, attach_lbl, vec2(bw, 28.0), ChannelPillTone::Subtle)
                            .on_hover_text("Attach RobX to ALL audio devices on this PC (including Bluetooth SFX/MFX, Wired USB-C, Realtek & mics)")
                            .clicked()
                        {
                            self.send_hs(HeadsetCommand::InstallRobXEngine);
                        }
                    });
                }
            });
        });

        (card_rect, card_nat, hero_nat, diag_nat)
    }

    fn ui_robx_engine_output_card(
        &mut self,
        ui: &mut Ui,
        min_h: f32,
        hero_min_h: f32,
        diag_min_h: f32,
    ) -> (Rect, f32, f32, f32) {
        let has_out = self.hs_snap.robx_has_output;
        let apo = self.hs_snap.eq_apo.clone();
        let mode_hint = self
            .hs_snap
            .render_guid
            .as_deref()
            .and_then(|gid| self.hs_snap.render_devices.iter().find(|d| d.id == gid))
            .map(|d| d.mode);
        let dev_name = if self.hs_snap.render_name.is_empty() {
            "No Active Output".to_string()
        } else {
            crate::app::friendly_output_device_name(&self.hs_snap.render_name, mode_hint)
        };
        let mut hero_nat = 0.0_f32;
        let mut diag_nat = 0.0_f32;

        let (card_rect, card_nat) = panel_card_equal(ui, min_h, |ui| {
            // Band 1: Panel header (fixed 22 px min-height to align identically with left column)
            ui.horizontal(|ui| {
                ui.set_min_height(22.0);
                ui.label(txt_med("ACTIVE OUTPUT & DIAGNOSTICS", 10.5, INK_DIM));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if self.hs_snap.render_is_default {
                        status_badge_pill(ui, "Default", true);
                    } else if has_out {
                        if channel_action_pill(
                            ui,
                            ChannelPillIcon::SetDefault,
                            "Set Default",
                            vec2(84.0, 21.0),
                            false,
                        )
                        .clicked()
                        {
                            self.send_hs(HeadsetCommand::SetDefaultRender);
                        }
                    } else {
                        status_badge_neutral(ui, "No Output");
                    }
                });
            });
            ui.add_space(10.0);

            // Band 2: Top Hero Card (height synchronized with Master Audio Processing hero card)
            hero_nat = crate::app::inset_system_card_equal(ui, hero_min_h, |ui| {
                ui.spacing_mut().item_spacing.y = 5.0;
                let max_name_w = (ui.available_width() - 84.0).max(90.0);
                let fitted_dev = crate::app::fit_text_to_width(ui.painter(), &dev_name, font_semi(11.6), max_name_w);
                ui.horizontal(|ui| {
                    ui.label(txt_semi(&fitted_dev, 11.6, INK_PURE))
                        .on_hover_text(&self.hs_snap.render_name);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(txt_reg(
                            format!(
                                "{:.0} kHz · {}ch",
                                self.hs_snap.sample_rate_hz as f32 / 1000.0,
                                self.hs_snap.channels
                            ),
                            10.0,
                            INK_DIM,
                        ));
                    });
                });
                let mut vol_pct = self.hs_snap.render_vol_pct as f32;
                let muted = self.hs_snap.render_muted;
                let db = self.hs_snap.render_vol_db;
                ui.horizontal(|ui| {
                    if !has_out || muted {
                        let big = if !has_out { "--" } else { "MUTED" };
                        ui.label(txt_semi(big, 20.0, INK_DIM));
                    } else {
                        let mut v_chip = self.hs_snap.render_vol_pct;
                        if crate::app::editable_num_chip_u8(
                            ui,
                            "hs_sound_vol_chip",
                            &mut v_chip,
                            0,
                            100,
                            "%",
                            56.0,
                            24.0,
                            has_out,
                        ) {
                            let prev_v = self.hs_snap.render_vol_pct;
                            self.emit_volume_sfx(prev_v, v_chip);
                            self.hs_snap.render_vol_pct = v_chip;
                            self.send_hs(HeadsetCommand::SetRenderVolume(v_chip as f32 / 100.0));
                        }
                    }
                    ui.add_space(8.0);
                    ui.label(txt_reg(format!("{db:+.1} dB"), 10.6, INK_MID));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_enabled_ui(has_out, |ui| {
                            let lbl = if muted { "Unmute" } else { "Mute" };
                            let icon = if muted {
                                ChannelPillIcon::SpeakerMuted
                            } else {
                                ChannelPillIcon::Speaker
                            };
                            if channel_action_pill(ui, icon, lbl, vec2(74.0, 23.0), muted)
                                .clicked()
                            {
                                self.send_hs(HeadsetCommand::SetRenderMute(!muted));
                            }
                        });
                    });
                });
                ui.add_enabled_ui(has_out, |ui| {
                    let resp = crate::app::mono_slider_raw(ui, &mut vol_pct, 0.0, 100.0);
                    if resp.changed() {
                        let prev_v = self.hs_snap.render_vol_pct;
                        let v = vol_pct.round().clamp(0.0, 100.0) as u8;
                        if v != prev_v {
                            self.emit_volume_sfx(prev_v, v);
                            self.hs_snap.render_vol_pct = v;
                            self.send_hs(HeadsetCommand::SetRenderVolume(v as f32 / 100.0));
                        }
                    }
                });
                draw_level_meter(
                    ui,
                    "Output Level",
                    self.display_out_peak,
                    muted || !has_out,
                    if muted { "Muted" } else { "Quiet" },
                );
            });

            ui.add_space(10.0);

            // Band 3: Middle Diagnostics Card (4 structured rows mirroring Engine Pipeline)
            diag_nat = crate::app::inset_system_card_equal(ui, diag_min_h, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.label(txt_med("SIGNAL & ENVIRONMENT", 9.8, INK_DIM));
                ui.add_space(6.0);
                let sr_ok = has_out && self.hs_snap.sample_rate_hz == 48_000;
                let sr_desc = if has_out {
                    format!(
                        "{:.0} kHz · {}ch · {}-bit Windows shared audio format",
                        self.hs_snap.sample_rate_hz as f32 / 1000.0,
                        self.hs_snap.channels,
                        self.hs_snap.bits_per_sample
                    )
                } else {
                    "No active playback endpoint detected".to_string()
                };
                let sr_badge = if !has_out {
                    "Offline".to_string()
                } else {
                    format!("{:.0} kHz", self.hs_snap.sample_rate_hz as f32 / 1000.0)
                };
                health_row(ui, "Playback Format", &sr_desc, sr_ok, &sr_badge, false);

                let boom = self.hs_snap.boom_audio_present;
                health_row(
                    ui,
                    "Boom 3D Virtual Driver",
                    if boom {
                        "Detected on this PC; uninstall for cleanest RobX audio"
                    } else {
                        "Not detected (clean single-engine signal chain)"
                    },
                    !boom,
                    if boom { "Conflict" } else { "Clear" },
                    true,
                );
                health_row(
                    ui,
                    "Legacy Vendor Filter",
                    if apo.legacy_apo_detected {
                        "Old headset filter detected in Windows audio stack"
                    } else {
                        "No conflicting headset APO filter detected"
                    },
                    !apo.legacy_apo_detected,
                    if apo.legacy_apo_detected { "Check" } else { "Clean" },
                    true,
                );
                let sync_ok = apo.ready_for_render() && apo.dsp_dll_deployed;
                health_row(
                    ui,
                    "Live Sync Bridge",
                    if sync_ok {
                        "Lock-free real-time DSP parameter sync active"
                    } else {
                        "Waiting for RobX Audio Engine installation"
                    },
                    sync_ok,
                    if sync_ok { "Synced" } else { "Standby" },
                    true,
                );
            });

            ui.add_space(10.0);

            // Band 4: Equal-width sleek icon-pill footer bar mirroring left column
            let boom = self.hs_snap.boom_audio_present;
            let n_btns = if boom { 3.0_f32 } else { 2.0_f32 };
            let bw = ((ui.available_width() - 8.0 * (n_btns - 1.0)) / n_btns).floor().max(84.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if boom {
                    let b_lbl = if bw < 130.0 { "Remove Boom 3D" } else { "Uninstall Boom 3D" };
                    if channel_action_pill_tone(ui, ChannelPillIcon::Trash, b_lbl, vec2(bw, 28.0), ChannelPillTone::Danger)
                        .on_hover_text("Remove Boom 3D, its virtual audio driver (boomvad.inf), and leftover files (requires Admin)")
                        .clicked()
                    {
                        self.send_hs(HeadsetCommand::UninstallBoom3D);
                    }
                }
                if channel_action_pill_tone(ui, ChannelPillIcon::Sliders, "Sound Panel", vec2(bw, 28.0), ChannelPillTone::Subtle).clicked() {
                    self.send_hs(HeadsetCommand::OpenSoundControlPanel);
                }
                if channel_action_pill_tone(
                    ui,
                    ChannelPillIcon::Settings,
                    if bw < 116.0 { "Win Sound" } else { "Windows Sound" },
                    vec2(bw, 28.0),
                    ChannelPillTone::Subtle,
                )
                .clicked()
                {
                    self.send_hs(HeadsetCommand::OpenWindowsSoundSettings);
                }
            });
        });

        (card_rect, card_nat, hero_nat, diag_nat)
    }

    // =========================================================================
    // RobX Tab 3: Mic Studio (ENC Noise Cancellation + 11 Voice Effects + Sidetone)
    // =========================================================================
    pub(crate) fn ui_robx_mic_studio(&mut self, ui: &mut Ui) {
        let _ = self.ui_robx_mic_studio_measured(ui);
    }

    pub(crate) fn ui_robx_mic_studio_measured(&mut self, ui: &mut Ui) -> (Rect, Rect) {
        let gap = 16.0_f32;
        let avail = ui.available_width();
        let mut left = Rect::NOTHING;
        let mut right = Rect::NOTHING;

        if avail >= 680.0 {
            let col_w = ((avail - gap) * 0.5).floor();
            let min_h = self.cached_row_h("robx_mic_row");
            let mut nat_l = 0.0_f32;
            let mut nat_r = 0.0_f32;

            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.allocate_ui_with_layout(
                    vec2(col_w, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_min_width(col_w);
                        ui.set_max_width(col_w);
                        (left, nat_l) = self.ui_robx_mic_control_card(ui, min_h);
                    },
                );
                ui.add_space(gap);
                ui.allocate_ui_with_layout(
                    vec2(col_w, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_min_width(col_w);
                        ui.set_max_width(col_w);
                        (right, nat_r) = self.ui_robx_mic_fx_card(ui, min_h);
                    },
                );
            });
            self.sync_row_height(ui.ctx(), "robx_mic_row", nat_l, nat_r);
        } else {
            (left, _) = self.ui_robx_mic_control_card(ui, 0.0);
            ui.add_space(12.0);
            (right, _) = self.ui_robx_mic_fx_card(ui, 0.0);
        }
        (left, right)
    }

    fn ui_robx_mic_control_card(&mut self, ui: &mut Ui, min_h: f32) -> (Rect, f32) {
        let has_mic = self.hs_snap.capture_guid.is_some();
        let muted = self.hs_snap.capture_muted;
        let capture_devices = self.hs_snap.capture_devices.clone();

        panel_card_equal(ui, min_h, |ui| {
            ui.horizontal(|ui| {
                ui.set_min_height(22.0);
                ui.label(txt_med("MICROPHONE & SIDETONE", 10.5, INK_DIM));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if self.hs_snap.capture_is_default {
                        status_badge_pill(ui, "Default Mic", true);
                    } else if has_mic {
                        if channel_action_pill(
                            ui,
                            ChannelPillIcon::SetDefault,
                            "Set Default",
                            vec2(84.0, 21.0),
                            false,
                        )
                        .clicked()
                        {
                            self.send_hs(HeadsetCommand::SetDefaultCapture);
                        }
                    } else {
                        status_badge_neutral(ui, "No Mic");
                    }
                });
            });
            ui.add_space(6.0);

            let active_cap_id = self.hs_snap.capture_guid.clone().or_else(|| self.hs_draft.target_capture_id.clone());
            let cur_cap = active_cap_id
                .as_deref()
                .and_then(|id| capture_devices.iter().find(|d| d.id == id))
                .map(|d| truncate_name(&d.name, 36))
                .or_else(|| {
                    if self.hs_snap.capture_name.is_empty() {
                        None
                    } else {
                        Some(truncate_name(&self.hs_snap.capture_name, 36))
                    }
                })
                .unwrap_or_else(|| "No Microphone Found".to_string());
            let mut chosen = active_cap_id.clone();
            egui::ComboBox::from_id_salt("robx_target_capture_combo")
                .width(ui.available_width())
                .selected_text(txt_med(cur_cap, 11.2, INK_HIGH))
                .show_ui(ui, |ui| {
                    for d in &capture_devices {
                        let tag = if d.is_default {
                            format!("{} [Default]", d.name)
                        } else {
                            d.name.clone()
                        };
                        ui.selectable_value(&mut chosen, Some(d.id.clone()), tag);
                    }
                });
            if chosen != active_cap_id {
                if let Some(cid) = chosen {
                    self.hs_draft.target_capture_id = Some(cid.clone());
                    self.send_hs(HeadsetCommand::SelectCaptureDevice(Some(cid)));
                }
            }

            ui.add_space(8.0);
            inset_system_card(ui, |ui| {
                ui.horizontal(|ui| {
                    if muted || !has_mic {
                        let big = if !has_mic { "--" } else { "MUTED" };
                        ui.label(txt_semi(big, 20.0, INK_DIM));
                    } else {
                        let mut m_chip = self.hs_snap.capture_vol_pct;
                        if crate::app::editable_num_chip_u8(
                            ui,
                            "mic_studio_vol_chip",
                            &mut m_chip,
                            0,
                            100,
                            "%",
                            56.0,
                            24.0,
                            has_mic,
                        ) {
                            self.hs_snap.capture_vol_pct = m_chip;
                            self.send_hs(HeadsetCommand::SetCaptureVolume(m_chip as f32 / 100.0));
                        }
                    }
                    ui.add_space(8.0);
                    ui.label(txt_reg(
                        format!("{:+.1} dB", self.hs_snap.capture_vol_db),
                        11.2,
                        INK_MID,
                    ));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_enabled_ui(has_mic, |ui| {
                            let lbl = if muted { "Unmute" } else { "Mute" };
                            let icon = if muted {
                                ChannelPillIcon::MicMuted
                            } else {
                                ChannelPillIcon::Mic
                            };
                            if channel_action_pill(ui, icon, lbl, vec2(74.0, 23.0), muted)
                                .clicked()
                            {
                                self.send_hs(HeadsetCommand::SetCaptureMute(!muted));
                            }
                            ui.add_space(6.0);
                            if channel_action_pill(
                                ui,
                                ChannelPillIcon::Reset,
                                "Reset",
                                vec2(66.0, 23.0),
                                false,
                            )
                            .on_hover_text(
                                "Reset the USB microphone stream (cycles USB mute & capture pipe if your mic ever goes silent)",
                            )
                            .clicked()
                            {
                                self.send_hs(HeadsetCommand::ResetCaptureStream);
                            }
                        });
                    });
                });
                let mut mvol = self.hs_snap.capture_vol_pct as f32;
                ui.add_enabled_ui(has_mic, |ui| {
                    let resp = crate::app::mono_slider_raw(ui, &mut mvol, 0.0, 100.0);
                    if resp.changed() {
                        let v = mvol.round().clamp(0.0, 100.0) as u8;
                        self.hs_snap.capture_vol_pct = v;
                        self.send_hs(HeadsetCommand::SetCaptureVolume(v as f32 / 100.0));
                    }
                });
                ui.add_space(6.0);
                draw_level_meter(
                    ui,
                    "Mic Level",
                    self.display_mic_peak,
                    muted || !has_mic,
                    if muted { "Muted" } else { "Quiet" },
                );
            });

            ui.add_space(8.0);
            inset_system_card(ui, |ui| {
                let mut st_on = self.hs_draft.sidetone_enabled;
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.label(txt_med("Sidetone (Live Mic Monitor)", 12.0, INK_PURE));
                        ui.label(txt_reg("Hear your voice & FX live in your headphones.", 10.2, INK_DIM));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if pill_toggle(ui, &mut st_on).changed() {
                            self.hs_draft.sidetone_enabled = st_on;
                            self.send_hs(HeadsetCommand::SetSidetone {
                                enabled: st_on,
                                gain_pct: self.hs_draft.sidetone_gain_pct,
                            });
                        }
                    });
                });
                ui.add_space(4.0);
                ui.add_enabled_ui(st_on, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(txt_reg("Monitor volume", 10.8, INK_MID));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if crate::app::editable_num_chip_u8(
                                ui,
                                "mic_sidetone_chip",
                                &mut self.hs_draft.sidetone_gain_pct,
                                5,
                                100,
                                "%",
                                46.0,
                                20.0,
                                st_on,
                            ) && self.hs_snap.sidetone_active
                            {
                                self.send_hs(HeadsetCommand::SetSidetone {
                                    enabled: true,
                                    gain_pct: self.hs_draft.sidetone_gain_pct,
                                });
                            }
                        });
                    });
                    let rg = crate::app::mono_slider_u8(
                        ui,
                        &mut self.hs_draft.sidetone_gain_pct,
                        5,
                        100,
                    );
                    if rg.changed() && self.hs_snap.sidetone_active {
                        self.send_hs(HeadsetCommand::SetSidetone {
                            enabled: true,
                            gain_pct: self.hs_draft.sidetone_gain_pct,
                        });
                    }
                });
            });

            ui.add_space(7.0);
            let dsp_ready = self.hs_snap.eq_apo.ready_for_render();
            inset_system_card(ui, |ui| {
                ui.add_enabled_ui(dsp_ready, |ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    let mut hpf = self.hs_draft.mic_high_pass;
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 1.0;
                            ui.label(txt_med("Low-Cut Filter", 11.6, INK_HIGH));
                            ui.label(txt_reg(
                                "Steep 110 Hz cut for bumps, AC hum & pops.",
                                9.8,
                                INK_DIM,
                            ));
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if pill_toggle_sm(ui, &mut hpf).changed() {
                                self.hs_draft.mic_high_pass = hpf;
                                self.push_hs_dsp(false);
                            }
                        });
                    });
                    let mut vc = self.hs_draft.mic_voice_clarity;
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 1.0;
                            ui.label(txt_med("Clear Voice", 11.6, INK_HIGH));
                            ui.label(txt_reg(
                                "Cuts mud, lifts clarity & levels Discord voice.",
                                9.8,
                                INK_DIM,
                            ));
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if pill_toggle_sm(ui, &mut vc).changed() {
                                self.hs_draft.mic_voice_clarity = vc;
                                self.push_hs_dsp(false);
                            }
                        });
                    });
                    ui.horizontal(|ui| {
                        ui.label(txt_reg("Mic volume boost", 10.6, INK_DIM));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let mp_lbl = format!("{:+.1} dB", self.hs_draft.mic_preamp_db);
                            if crate::app::editable_num_chip_f32(
                                ui,
                                "mic_preamp_db_chip",
                                &mut self.hs_draft.mic_preamp_db,
                                -6.0,
                                12.0,
                                0.5,
                                1,
                                &mp_lbl,
                                56.0,
                                20.0,
                                ui.is_enabled(),
                            ) {
                                self.hs_draft.mic_preamp_db =
                                    (self.hs_draft.mic_preamp_db * 2.0).round() * 0.5;
                                self.push_hs_live();
                                self.push_hs_dsp(false);
                            }
                        });
                    });
                    let mut mp = self.hs_draft.mic_preamp_db;
                    let rm = crate::app::mono_slider_raw(ui, &mut mp, -6.0, 12.0);
                    if rm.changed() {
                        self.hs_draft.mic_preamp_db = (mp * 2.0).round() * 0.5;
                        self.push_hs_live();
                    }
                    if slider_released(&rm) {
                        self.push_hs_dsp(false);
                    }
                });
            });
        })
    }

    fn ui_robx_mic_fx_card(&mut self, ui: &mut Ui, min_h: f32) -> (Rect, f32) {
        let enc_on = self.hs_draft.mic_enc_enabled;
        let cur_fx = self.hs_draft.mic_effect;
        let dsp_ready = self.hs_snap.eq_apo.ready_for_render();

        panel_card_equal(ui, min_h, |ui| {
            ui.add_enabled_ui(dsp_ready, |ui| {
            ui.horizontal(|ui| {
                ui.label(txt_med("ENC & MIC SOUND EFFECTS", 10.5, INK_DIM));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if cur_fx != MicEffect::Normal {
                        status_badge_pill(ui, cur_fx.label(), true);
                    } else if enc_on {
                        status_badge_pill(ui, "ENC Active", true);
                    } else {
                        status_badge_neutral(ui, "Natural");
                    }
                });
            });
            ui.add_space(8.0);

            // Real-time 4-Band Adaptive ENC card
            inset_system_card(ui, |ui| {
                let mut e_on = self.hs_draft.mic_enc_enabled;
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.label(txt_med("ENC (Noise Cancellation)", 12.2, INK_PURE));
                        ui.label(txt_reg(
                            "4-band adaptive denoiser for fans, AC & keyboard clicks.",
                            10.2,
                            INK_DIM,
                        ));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if pill_toggle(ui, &mut e_on).changed() {
                            self.hs_draft.mic_enc_enabled = e_on;
                            self.push_hs_dsp(false);
                        }
                    });
                });
                ui.add_space(5.0);
                ui.add_enabled_ui(e_on, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(txt_reg("Suppression strength", 10.8, INK_MID));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if crate::app::editable_num_chip_u8(
                                ui,
                                "mic_enc_pct_chip",
                                &mut self.hs_draft.mic_enc_pct,
                                10,
                                100,
                                "%",
                                46.0,
                                20.0,
                                e_on,
                            ) {
                                self.push_hs_live();
                                self.push_hs_dsp(true);
                            }
                        });
                    });
                    let re = crate::app::mono_slider_u8(ui, &mut self.hs_draft.mic_enc_pct, 10, 100);
                    if re.changed() {
                        self.push_hs_live();
                    }
                    if slider_released(&re) {
                        self.push_hs_dsp(true);
                    }
                });
            });

            ui.add_space(10.0);

            // 11 Mic Sound Effects / Voice Changer grid (matching & upgrading Fantech Studio 7.1)
            inset_system_card(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(txt_med("VOICE CHANGER & MIC FX", 10.2, INK_DIM));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if cur_fx != MicEffect::Normal {
                            if channel_action_pill(
                                ui,
                                ChannelPillIcon::Reset,
                                "Reset Normal",
                                vec2(96.0, 21.0),
                                false,
                            )
                            .clicked()
                            {
                                self.hs_draft.mic_effect = MicEffect::Normal;
                                self.push_hs_dsp(false);
                            }
                        }
                    });
                });
                ui.add_space(8.0);

                let cols = 3usize;
                let gap = 6.0_f32;
                let chip_w = ((ui.available_width() - gap * (cols as f32 - 1.0)) / cols as f32)
                    .floor()
                    .max(76.0);
                for row in MicEffect::ALL.chunks(cols) {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        for &fx in row {
                            let selected = self.hs_draft.mic_effect == fx;
                            if crate::app::chip_button(ui, fx.label(), selected, vec2(chip_w, 27.0))
                                .clicked()
                                && !selected
                            {
                                self.hs_draft.mic_effect = fx;
                                self.push_hs_dsp(false);
                            }
                        }
                    });
                    ui.add_space(6.0);
                }

                ui.add_space(2.0);
                ui.add_enabled_ui(cur_fx != MicEffect::Normal, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(txt_reg("Effect wet/dry mix", 10.8, INK_MID));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if crate::app::editable_num_chip_u8(
                                ui,
                                "mic_fx_mix_chip",
                                &mut self.hs_draft.mic_effect_mix_pct,
                                10,
                                100,
                                "%",
                                46.0,
                                20.0,
                                cur_fx != MicEffect::Normal,
                            ) {
                                self.push_hs_live();
                                self.push_hs_dsp(true);
                            }
                        });
                    });
                    let rm = crate::app::mono_slider_u8(
                        ui,
                        &mut self.hs_draft.mic_effect_mix_pct,
                        10,
                        100,
                    );
                    if rm.changed() {
                        self.push_hs_live();
                    }
                    if slider_released(&rm) {
                        self.push_hs_dsp(true);
                    }
                });

                ui.add_space(4.0);
                ui.label(txt_reg(
                    "Powered live by RobX_DSP.dll on your microphone (works in Discord, OBS & games).",
                    10.0,
                    INK_DIM,
                ));
            });
            });
        })
    }

    // =========================================================================
    // RobX Tab 4: App Mixer (Strict Fixed-Column Per-App Volume Controller)
    // =========================================================================
    pub(crate) fn ui_robx_app_mixer(&mut self, ui: &mut Ui) {
        let _ = self.ui_robx_app_mixer_measured(ui);
    }

    pub(crate) fn ui_robx_app_mixer_measured(&mut self, ui: &mut Ui) -> Rect {
        let sessions = self.hs_snap.app_sessions.clone();
        let has_out = self.hs_snap.robx_has_output;
        let mode_hint = self
            .hs_snap
            .render_guid
            .as_deref()
            .and_then(|gid| self.hs_snap.render_devices.iter().find(|d| d.id == gid))
            .map(|d| d.mode);
        let dev_name = if self.hs_snap.render_name.is_empty() {
            "No Active Output".to_string()
        } else {
            crate::app::friendly_output_device_name(&self.hs_snap.render_name, mode_hint)
        };

        // Pre-warm GPU texture cache once per unique running app executable (0 disk bytes!)
        let ctx = ui.ctx().clone();
        for sess in &sessions {
            if let Some(ref path) = sess.exe_path {
                if !self.app_icon_cache.contains_key(path) {
                    if self.app_icon_cache.len() > 128 {
                        self.app_icon_cache.clear();
                    }
                    let tex = extract_exe_icon_rgba(path).map(|(w, h, rgba)| {
                        let img = egui::ColorImage::from_rgba_premultiplied([w, h], &rgba);
                        ctx.load_texture(
                            format!("app_ico_{path}"),
                            img,
                            egui::TextureOptions::LINEAR,
                        )
                    });
                    self.app_icon_cache.insert(path.clone(), tex);
                }
            }
        }

        panel_card(ui, |ui| {
            // Card header (matches Ajazz & Fantech card header height & bottom gap)
            ui.horizontal(|ui| {
                ui.set_min_height(22.0);
                ui.label(txt_med("APP VOLUME MIXER", 10.5, INK_DIM));
                ui.add_space(8.0);
                status_badge_neutral(ui, &truncate_name(&dev_name, 36));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if channel_action_pill(
                        ui,
                        ChannelPillIcon::Reset,
                        "Refresh Apps",
                        vec2(102.0, 24.0),
                        false,
                    )
                    .clicked()
                    {
                        self.send_hs(HeadsetCommand::Refresh);
                    }
                    ui.add_space(6.0);
                    ui.add_enabled_ui(!sessions.is_empty(), |ui| {
                        if outline_button(ui, "Reset All", vec2(74.0, 24.0))
                            .on_hover_text("Reset all active app volumes to 100% and unmute them")
                            .clicked()
                        {
                            self.send_hs(HeadsetCommand::ResetAllAppVolumes);
                        }
                    });
                    ui.add_space(8.0);
                    let cnt_lbl = if sessions.len() == 1 {
                        "1 active app".to_string()
                    } else {
                        format!("{} active apps", sessions.len())
                    };
                    ui.label(txt_reg(cnt_lbl, 10.4, INK_DIM));
                });
            });
            ui.add_space(10.0);

            let full_w = ui.available_width().max(420.0);
            let viewport_h = ui.ctx().screen_rect().height();
            let list_h = (viewport_h - 368.0).clamp(260.0, 520.0);
            let app_row_h = 62.0_f32;
            let scroll_gutter = if (sessions.len() as f32 * app_row_h) > list_h {
                12.0_f32
            } else {
                0.0_f32
            };

            // Single Unified Console Table (generous padding, zero nested clutter, 100% locked columns!)
            Frame::NONE
                .fill(BG_VOID)
                .stroke(Stroke::new(1.0_f32, BORDER_HAIR))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::ZERO)
                .show(ui, |ui| {
                    ui.set_min_width(full_w);
                    ui.set_max_width(full_w);
                    ui.spacing_mut().item_spacing.y = 0.0;

                    // Row 0: Pinned Master Output Row (flush top band of the unified console table)
                    let master_vol = self.hs_snap.render_vol_pct;
                    let master_muted = self.hs_snap.render_muted;
                    let master_sub = if !has_out {
                        "No playback device".to_string()
                    } else if master_muted {
                        format!("{:.0} kHz · Muted", self.hs_snap.sample_rate_hz as f32 / 1000.0)
                    } else {
                        format!(
                            "{:.0} kHz · {:+.1} dB",
                            self.hs_snap.sample_rate_hz as f32 / 1000.0,
                            self.hs_snap.render_vol_db
                        )
                    };
                    if let Some((new_vol, toggle_mute)) = draw_mixer_row(
                        ui,
                        "master_row",
                        full_w,
                        scroll_gutter,
                        true,
                        false,
                        None,
                        "Master Output",
                        &master_sub,
                        master_vol,
                        master_muted,
                        self.display_out_peak,
                        has_out,
                        has_out,
                        false,
                        "Windows master output volume for the selected RobX device",
                    ) {
                        if let Some(v) = new_vol {
                            self.hs_snap.render_vol_pct = v;
                            self.send_hs(HeadsetCommand::SetRenderVolume(v as f32 / 100.0));
                        }
                        if toggle_mute {
                            self.send_hs(HeadsetCommand::SetRenderMute(!master_muted));
                        }
                    }

                    // Clean Column Header Strip (exact 1:1 coordinate match with Master & every app row!)
                    let (hdr_r, _) = ui.allocate_exact_size(vec2(full_w, 28.0), Sense::hover());
                    let hp = ui.painter();
                    hp.rect_filled(hdr_r, CornerRadius::ZERO, Color32::from_rgb(11, 12, 16));
                    hp.line_segment(
                        [pos2(hdr_r.left() + 1.0, hdr_r.top()), pos2(hdr_r.right() - 1.0, hdr_r.top())],
                        Stroke::new(1.0_f32, BORDER_SUB),
                    );
                    hp.line_segment(
                        [pos2(hdr_r.left() + 1.0, hdr_r.bottom()), pos2(hdr_r.right() - 1.0, hdr_r.bottom())],
                        Stroke::new(1.0_f32, BORDER_HAIR),
                    );
                    let cols = mixer_row_columns(hdr_r, scroll_gutter);
                    hp.text(pos2(cols.name_x0, hdr_r.center().y), Align2::LEFT_CENTER, "APPLICATION", font_med(9.0), INK_DIM);
                    hp.text(pos2(cols.track_x0, hdr_r.center().y), Align2::LEFT_CENTER, "VOLUME & LIVE LEVEL", font_med(9.0), INK_DIM);
                    hp.text(pos2(cols.pct_x1, hdr_r.center().y), Align2::RIGHT_CENTER, "LEVEL", font_med(9.0), INK_DIM);
                    hp.text(pos2(cols.btn_cx, hdr_r.center().y), Align2::CENTER_CENTER, "AUDIO", font_med(9.0), INK_DIM);

                    // Clean Flat Scrollable Table Body (System Sounds pinned first, inset hairline dividers)
                    ScrollArea::vertical()
                        .id_salt("robx_app_mixer_scroll")
                        .min_scrolled_height(list_h)
                        .max_height(list_h)
                        .auto_shrink([false, false])
                        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            let row_w = ui.available_width().max(360.0);
                            if sessions.is_empty() {
                                let (empty_r, _) = ui.allocate_exact_size(
                                    vec2(row_w, (list_h - 4.0).max(160.0)),
                                    Sense::hover(),
                                );
                                let ep = ui.painter();
                                let ec = empty_r.center();
                                ep.text(
                                    pos2(ec.x, ec.y - 10.0),
                                    Align2::CENTER_CENTER,
                                    "No active app audio streams detected yet",
                                    font_med(12.6),
                                    INK_HIGH,
                                );
                                ep.text(
                                    pos2(ec.x, ec.y + 12.0),
                                    Align2::CENTER_CENTER,
                                    "Play music, open Discord, or launch a game and its live fader will appear here.",
                                    font_reg(10.6),
                                    INK_DIM,
                                );
                            } else {
                                let last_idx = sessions.len().saturating_sub(1);
                                for (idx, sess) in sessions.into_iter().enumerate() {
                                    let live_peak = if sess.muted || self.hs_snap.render_muted {
                                        0.0
                                    } else {
                                        self.display_app_peaks
                                            .get(&(sess.pid, sess.is_system))
                                            .copied()
                                            .unwrap_or(sess.peak)
                                    };
                                    let truly_playing = !sess.muted && (sess.active || live_peak > 0.01);
                                    let status_sub = if sess.muted {
                                        "Muted"
                                    } else if live_peak > 0.015 {
                                        "Playing · Live"
                                    } else if sess.active {
                                        "Active"
                                    } else if sess.is_system {
                                        "Windows system alerts"
                                    } else {
                                        "Idle"
                                    };
                                    let tip = if sess.is_system {
                                        "Windows System Sounds".to_string()
                                    } else {
                                        format!("{} (PID {})", sess.name, sess.pid)
                                    };
                                    let icon_tex = sess
                                        .exe_path
                                        .as_deref()
                                        .and_then(|p| self.app_icon_cache.get(p))
                                        .and_then(|opt| opt.as_ref())
                                        .map(|h| h.id());
                                    if let Some((new_vol, toggle_mute)) = draw_mixer_row(
                                        ui,
                                        ("app_row", sess.pid, sess.is_system),
                                        row_w,
                                        0.0,
                                        false,
                                        sess.is_system,
                                        icon_tex,
                                        &sess.name,
                                        status_sub,
                                        sess.vol_pct,
                                        sess.muted,
                                        live_peak,
                                        truly_playing,
                                        true,
                                        idx < last_idx,
                                        &tip,
                                    ) {
                                        if let Some(v) = new_vol {
                                            if let Some(entry) = self
                                                .hs_snap
                                                .app_sessions
                                                .iter_mut()
                                                .find(|x| {
                                                    x.pid == sess.pid && x.is_system == sess.is_system
                                                })
                                            {
                                                entry.vol_pct = v;
                                            }
                                            self.send_hs(HeadsetCommand::SetAppVolume {
                                                pid: sess.pid,
                                                is_system: sess.is_system,
                                                vol: v as f32 / 100.0,
                                            });
                                        }
                                        if toggle_mute {
                                            self.send_hs(HeadsetCommand::SetAppMute {
                                                pid: sess.pid,
                                                is_system: sess.is_system,
                                                muted: !sess.muted,
                                            });
                                        }
                                    }
                                }
                            }
                        });
                });
        })
    }

    // =========================================================================
    // Peripheral Page: Fantech Studio Pro WHG03P Hardware, Sound & Mic
    // =========================================================================
    pub(crate) fn ui_whg03p_hardware(&mut self, ui: &mut Ui) {
        let _ = self.ui_whg03p_hardware_measured(ui);
    }

    pub(crate) fn ui_whg03p_hardware_measured(&mut self, ui: &mut Ui) -> (Rect, Rect) {
        let gap = 16.0_f32;
        let avail = ui.available_width();
        let mut left = Rect::NOTHING;
        let mut right = Rect::NOTHING;

        if avail >= 680.0 {
            let col_w = ((avail - gap) * 0.5).floor();
            let min_h = self.cached_row_h("whg_hw_row");
            let mut nat_l = 0.0_f32;
            let mut nat_r = 0.0_f32;

            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.allocate_ui_with_layout(
                    vec2(col_w, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_min_width(col_w);
                        ui.set_max_width(col_w);
                        (left, nat_l) = self.ui_whg_hero_card(ui, min_h);
                    },
                );
                ui.add_space(gap);
                ui.allocate_ui_with_layout(
                    vec2(col_w, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_min_width(col_w);
                        ui.set_max_width(col_w);
                        (right, nat_r) = self.ui_whg_controls_card(ui, min_h);
                    },
                );
            });
            self.sync_row_height(ui.ctx(), "whg_hw_row", nat_l, nat_r);
        } else {
            (left, _) = self.ui_whg_hero_card(ui, 0.0);
            ui.add_space(12.0);
            (right, _) = self.ui_whg_controls_card(ui, 0.0);
        }
        (left, right)
    }

    fn ui_whg_hero_card(&mut self, ui: &mut Ui, min_h: f32) -> (Rect, f32) {
        let connected = self.hs_snap.connected;
        let mode = self.hs_snap.link_mode;
        let sr_khz = self.hs_snap.sample_rate_hz as f32 / 1000.0;
        let fw_summary = match (
            self.hs_snap.headset_fw.as_deref(),
            self.hs_snap.dongle_fw.as_deref(),
        ) {
            (Some(h), Some(d)) => format!("FW {h} · {d}"),
            (Some(h), None) => format!("FW {h}"),
            (None, Some(d)) => format!("Dongle {d}"),
            (None, None) => self
                .hs_snap
                .fw_version
                .clone()
                .unwrap_or_else(|| "Tri-Mode".to_string()),
        };

        let bt_blue = Color32::from_rgb(96, 165, 250);
        let charge_red = Color32::from_rgb(248, 113, 113);
        let (led_col, led_glow) = if !connected {
            (None, 0.0_f32)
        } else {
            match mode {
                HeadsetLinkMode::WiredUsb => (Some(charge_red), 0.95),
                HeadsetLinkMode::Wireless24G => (Some(EMERALD), 0.92),
                HeadsetLinkMode::Bluetooth => (Some(bt_blue), 0.92),
                HeadsetLinkMode::Disconnected => (None, 0.0),
            }
        };

        let base_stage_h = 214.0_f32;
        let cached_left_nat = self.cached_row_h("whg_left_nat");
        let extra_stage = if min_h > 0.0 && cached_left_nat > 0.0 {
            (min_h - cached_left_nat).clamp(0.0, 150.0)
        } else {
            0.0
        };
        let stage_h = base_stage_h + extra_stage;

        let (card_rect, actual_h) = panel_card_equal(ui, min_h, |ui| {
            ui.horizontal(|ui| {
                ui.label(txt_med("STUDIO PRO WHG03P", 10.5, INK_DIM));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if connected {
                        status_badge_pill(ui, mode.short_tag(), true);
                    } else {
                        status_badge_neutral(ui, "Unplugged");
                    }
                });
            });
            ui.add_space(10.0);

            // Clean Obsidian CAD Stage featuring the smoothed 2D WHG03P blueprint (no circle halo)
            let (stage_r, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), stage_h), Sense::hover());
            let sp = ui.painter();
            sp.rect_filled(stage_r, CornerRadius::same(12), BG_VOID);
            sp.rect_stroke(
                stage_r,
                CornerRadius::same(12),
                Stroke::new(1.0_f32, BORDER_HAIR),
                StrokeKind::Inside,
            );
            let draw_area = stage_r.shrink2(vec2(30.0, 14.0));
            crate::logo::draw_whg03p_blueprint(sp, draw_area, led_col, led_glow, connected);

            // Minimal corner status tags (zero overlap with headset arch)
            let (top_l_txt, top_l_col) = if !connected {
                ("Offline", INK_DIM)
            } else {
                match mode {
                    HeadsetLinkMode::WiredUsb => ("USB-C · Charging", charge_red),
                    HeadsetLinkMode::Wireless24G => ("2.4GHz Wireless", EMERALD),
                    HeadsetLinkMode::Bluetooth => ("Bluetooth", bt_blue),
                    HeadsetLinkMode::Disconnected => ("Offline", INK_DIM),
                }
            };
            sp.circle_filled(pos2(stage_r.left() + 14.0, stage_r.top() + 15.0), 3.0, top_l_col);
            sp.text(
                pos2(stage_r.left() + 23.0, stage_r.top() + 15.0),
                Align2::LEFT_CENTER,
                top_l_txt,
                font_med(10.0),
                if connected { INK_HIGH } else { INK_DIM },
            );

            let top_r_txt = if let Some(bp) = self.hs_snap.battery_pct {
                format!("{bp}% Battery")
            } else if connected {
                format!("{sr_khz:.0} kHz · {}ch", self.hs_snap.channels)
            } else {
                "Tri-Mode".to_string()
            };
            sp.text(
                pos2(stage_r.right() - 14.0, stage_r.top() + 15.0),
                Align2::RIGHT_CENTER,
                top_r_txt,
                font_med(9.8),
                if self.hs_snap.battery_pct.is_some() { bt_blue } else { INK_MID },
            );
            sp.text(
                pos2(stage_r.right() - 14.0, stage_r.bottom() - 12.0),
                Align2::RIGHT_CENTER,
                fw_summary,
                font_reg(9.2),
                INK_DIM,
            );

            ui.add_space(10.0);

            // Machined 3-Segment Tri-Mode Connection Track (USB-C · 2.4GHz · Bluetooth)
            let track_w = ui.available_width();
            let track_h = 48.0_f32;
            let (track_r, _) = ui.allocate_exact_size(vec2(track_w, track_h), Sense::hover());
            let tp = ui.painter();
            tp.rect_filled(track_r, CornerRadius::same(11), BG_VOID);
            tp.rect_stroke(track_r, CornerRadius::same(11), Stroke::new(1.0_f32, BORDER_HAIR), StrokeKind::Inside);

            let inner_t = track_r.shrink(3.0);
            let seg_w = inner_t.width() / 3.0;
            let t_wave = ui.ctx().input(|i| i.time as f32);
            let usb_sub = if connected && mode == HeadsetLinkMode::WiredUsb {
                "Charging".to_string()
            } else {
                "Unplugged".to_string()
            };
            let g24_sub = if connected && mode == HeadsetLinkMode::Wireless24G {
                "Connected".to_string()
            } else if self.hs_snap.dongle_24g_present {
                "Ready".to_string()
            } else {
                "No Dongle".to_string()
            };
            let bt_sub = if connected && mode == HeadsetLinkMode::Bluetooth {
                match self.hs_snap.battery_pct {
                    Some(p) => format!("{p}% Battery"),
                    None => "Connected".to_string(),
                }
            } else {
                "Ready".to_string()
            };

            let modes = [
                (0usize, "USB-C", usb_sub, connected && mode == HeadsetLinkMode::WiredUsb, charge_red),
                (1usize, "2.4GHz", g24_sub, connected && mode == HeadsetLinkMode::Wireless24G, EMERALD),
                (2usize, "Bluetooth", bt_sub, connected && mode == HeadsetLinkMode::Bluetooth, bt_blue),
            ];
            for (idx, title, sub, active, accent) in modes {
                let seg = Rect::from_min_size(
                    pos2(inner_t.left() + idx as f32 * seg_w, inner_t.top()),
                    vec2(seg_w, inner_t.height()),
                )
                .shrink2(vec2(1.5, 0.0));

                if active {
                    tp.rect_filled(seg, CornerRadius::same(8), Color32::from_rgb(22, 23, 29));
                    tp.rect_stroke(
                        seg,
                        CornerRadius::same(8),
                        Stroke::new(1.0_f32, accent.gamma_multiply(0.55)),
                        StrokeKind::Inside,
                    );
                    tp.line_segment(
                        [pos2(seg.left() + 14.0, seg.top() + 1.2), pos2(seg.right() - 14.0, seg.top() + 1.2)],
                        Stroke::new(1.8_f32, accent),
                    );
                }

                let ic_col = if active { accent } else { INK_DIM };
                let ic_pos = pos2(seg.left() + 17.0, seg.center().y);
                match idx {
                    0 => draw_icon_usbc(tp, ic_pos, ic_col),
                    1 => draw_icon_wireless(tp, ic_pos, ic_col, if active { t_wave * 0.85 } else { 0.0 }),
                    _ => draw_icon_bluetooth(tp, ic_pos, ic_col),
                }
                let tx = seg.left() + 31.0;
                tp.text(
                    pos2(tx, seg.center().y - 6.5),
                    Align2::LEFT_CENTER,
                    title,
                    if active { font_semi(10.8) } else { font_med(10.6) },
                    if active { INK_PURE } else { INK_MID },
                );
                tp.text(
                    pos2(tx, seg.center().y + 7.0),
                    Align2::LEFT_CENTER,
                    sub,
                    font_reg(9.3),
                    if active { accent } else { INK_DIM },
                );
            }

            ui.add_space(10.0);

            // Friendly Status LED & On-Ear Controls Guide
            inset_system_card(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 7.0;
                ui.label(txt_med("HEADSET LIGHT & BUTTONS", 9.8, INK_DIM));

                // 3 visual glowing LED indicator pills with friendly explanations
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.spacing_mut().item_spacing.y = 5.0;
                    for (col, title, tip) in [
                        (
                            charge_red,
                            "Red: Charging",
                            "Glows solid red while charging via USB-C cable.",
                        ),
                        (
                            EMERALD,
                            "Green: 2.4G / Full",
                            "Glows green when connected over 2.4GHz wireless or fully charged.",
                        ),
                        (
                            bt_blue,
                            "Blue: Bluetooth",
                            "Blinks blue while pairing; solid when connected via Bluetooth.",
                        ),
                    ] {
                        Frame::NONE
                            .fill(Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), 16))
                            .stroke(Stroke::new(0.8_f32, col.gamma_multiply(0.38)))
                            .corner_radius(CornerRadius::same(7))
                            .inner_margin(Margin::symmetric(8, 3))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 5.0;
                                    let (dr, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
                                    ui.painter().circle_filled(dr.center(), 4.2, col.gamma_multiply(0.28));
                                    ui.painter().circle_filled(dr.center(), 2.6, col);
                                    ui.label(txt_med(title, 9.6, INK_HIGH));
                                });
                            })
                            .response
                            .on_hover_text(tip);
                    }
                });

                guide_row(ui, "Power 1x", "Switch Game / Music sound (Music is cleanest)");
                guide_row(ui, "Power 2x", "Mute or unmute the headset microphone");
                guide_row(ui, "Vol + / -", "Turn Windows volume up or down");
                guide_row(ui, "Switch", "Slide between 2.4GHz wireless and Bluetooth");
            });
        });

        let nat_left = (actual_h - extra_stage).max(0.0);
        self.sync_row_height(ui.ctx(), "whg_left_nat", nat_left, 0.0);
        (card_rect, nat_left)
    }

    fn ui_whg_controls_card(&mut self, ui: &mut Ui, min_h: f32) -> (Rect, f32) {
        let apo = self.hs_snap.eq_apo.clone();
        let connected = self.hs_snap.connected;
        let has_out = self.hs_snap.robx_has_output;
        let has_mic = self.hs_snap.capture_guid.is_some();

        panel_card_equal(ui, min_h, |ui| {
            ui.horizontal(|ui| {
                ui.label(txt_med("SOUND & MICROPHONE", 10.5, INK_DIM));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let clean = connected && !apo.legacy_apo_detected;
                    status_badge_pill(
                        ui,
                        if !connected {
                            "Offline"
                        } else if clean {
                            "Clean Path"
                        } else {
                            "Check APO"
                        },
                        clean,
                    );
                });
            });
            ui.add_space(7.0);

            // 1. Sound (Sleek channel strip with bespoke icon pills)
            inset_system_card(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                ui.horizontal(|ui| {
                    ui.label(txt_semi("SOUND", 10.0, INK_HIGH));
                    ui.add_space(6.0);
                    if self.hs_snap.render_is_default {
                        status_badge_pill(ui, "Default", true);
                    } else if connected {
                        if channel_action_pill(
                            ui,
                            ChannelPillIcon::SetDefault,
                            "Set Default",
                            vec2(82.0, 21.0),
                            false,
                        )
                        .clicked()
                        {
                            self.send_hs(HeadsetCommand::SetDefaultWhg03pRender);
                        }
                    } else {
                        status_badge_neutral(ui, "Offline");
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if connected {
                            ui.label(txt_reg(
                                format!(
                                    "{:.0} kHz · {}ch",
                                    self.hs_snap.sample_rate_hz as f32 / 1000.0,
                                    self.hs_snap.channels
                                ),
                                9.8,
                                INK_DIM,
                            ));
                        }
                    });
                });
                let muted = self.hs_snap.render_muted;
                let mut vol_pct = self.hs_snap.render_vol_pct as f32;
                ui.horizontal(|ui| {
                    if !has_out || muted {
                        let big = if !has_out { "--" } else { "MUTED" };
                        ui.label(txt_semi(big, 19.0, INK_DIM));
                    } else {
                        let mut v_chip = self.hs_snap.render_vol_pct;
                        if crate::app::editable_num_chip_u8(
                            ui,
                            "eng_out_vol_chip",
                            &mut v_chip,
                            0,
                            100,
                            "%",
                            54.0,
                            23.0,
                            has_out,
                        ) {
                            let prev_v = self.hs_snap.render_vol_pct;
                            self.emit_volume_sfx(prev_v, v_chip);
                            self.hs_snap.render_vol_pct = v_chip;
                            self.send_hs(HeadsetCommand::SetRenderVolume(v_chip as f32 / 100.0));
                        }
                    }
                    ui.add_space(6.0);
                    ui.label(txt_reg(format!("{:+.1} dB", self.hs_snap.render_vol_db), 10.4, INK_MID));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_enabled_ui(has_out, |ui| {
                            let lbl = if muted { "Unmute" } else { "Mute" };
                            let icon = if muted {
                                ChannelPillIcon::SpeakerMuted
                            } else {
                                ChannelPillIcon::Speaker
                            };
                            if channel_action_pill(ui, icon, lbl, vec2(74.0, 23.0), muted)
                                .clicked()
                            {
                                self.send_hs(HeadsetCommand::SetRenderMute(!muted));
                            }
                        });
                    });
                });
                ui.add_enabled_ui(has_out, |ui| {
                    let r = crate::app::mono_slider_raw(ui, &mut vol_pct, 0.0, 100.0);
                    if r.changed() {
                        let prev_v = self.hs_snap.render_vol_pct;
                        let v = vol_pct.round().clamp(0.0, 100.0) as u8;
                        if v != prev_v {
                            self.emit_volume_sfx(prev_v, v);
                            self.hs_snap.render_vol_pct = v;
                            self.send_hs(HeadsetCommand::SetRenderVolume(v as f32 / 100.0));
                        }
                    }
                });
                draw_level_meter(
                    ui,
                    "Output Level",
                    self.display_out_peak,
                    muted || !has_out,
                    if muted { "Muted" } else { "Quiet" },
                );
            });

            ui.add_space(7.0);

            // 2. Microphone (Matching sleek channel strip + refined "Advanced" shortcut)
            inset_system_card(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                ui.horizontal(|ui| {
                    ui.label(txt_semi("MICROPHONE", 10.0, INK_HIGH));
                    ui.add_space(6.0);
                    if self.hs_snap.capture_is_default {
                        status_badge_pill(ui, "Default", true);
                    } else if connected {
                        if channel_action_pill(
                            ui,
                            ChannelPillIcon::SetDefault,
                            "Set Default",
                            vec2(82.0, 21.0),
                            false,
                        )
                        .clicked()
                        {
                            self.send_hs(HeadsetCommand::SetDefaultWhg03pCapture);
                        }
                    } else {
                        status_badge_neutral(ui, "Offline");
                    }
                    if apo.ready_for_render() && self.hs_draft.mic_enc_enabled {
                        ui.add_space(4.0);
                        status_badge_pill(ui, "ENC", true);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if channel_action_pill(
                            ui,
                            ChannelPillIcon::ChevronRight,
                            "Advanced",
                            vec2(80.0, 21.0),
                            false,
                        )
                        .on_hover_text("Open RobX Mic Studio for ENC, Voice Changer, Low-Cut Filter, Clear Voice & Sidetone")
                        .clicked()
                        {
                            self.switch_device(ActiveDevice::RobX);
                            self.switch_robx_tab(RobXTab::MicStudio);
                        }
                    });
                });
                let mic_muted = self.hs_snap.capture_muted;
                let mut mic_pct = self.hs_snap.capture_vol_pct as f32;
                ui.horizontal(|ui| {
                    if !has_mic || mic_muted {
                        let big = if !has_mic { "--" } else { "MUTED" };
                        ui.label(txt_semi(big, 19.0, INK_DIM));
                    } else {
                        let mut m_chip = self.hs_snap.capture_vol_pct;
                        if crate::app::editable_num_chip_u8(
                            ui,
                            "eng_mic_vol_chip",
                            &mut m_chip,
                            0,
                            100,
                            "%",
                            54.0,
                            23.0,
                            has_mic,
                        ) {
                            self.hs_snap.capture_vol_pct = m_chip;
                            self.send_hs(HeadsetCommand::SetCaptureVolume(m_chip as f32 / 100.0));
                        }
                    }
                    ui.add_space(6.0);
                    ui.label(txt_reg(format!("{:+.1} dB", self.hs_snap.capture_vol_db), 10.4, INK_MID));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_enabled_ui(has_mic, |ui| {
                            let lbl = if mic_muted { "Unmute" } else { "Mute" };
                            let icon = if mic_muted {
                                ChannelPillIcon::MicMuted
                            } else {
                                ChannelPillIcon::Mic
                            };
                            if channel_action_pill(ui, icon, lbl, vec2(74.0, 23.0), mic_muted)
                                .clicked()
                            {
                                self.send_hs(HeadsetCommand::SetCaptureMute(!mic_muted));
                            }
                            ui.add_space(6.0);
                            if channel_action_pill(
                                ui,
                                ChannelPillIcon::Reset,
                                "Reset",
                                vec2(66.0, 23.0),
                                false,
                            )
                            .on_hover_text(
                                "Reset the WHG03P USB microphone stream (cycles USB mute & capture pipe if your mic ever goes silent)",
                            )
                            .clicked()
                            {
                                self.send_hs(HeadsetCommand::ResetCaptureStream);
                            }
                        });
                    });
                });
                ui.add_enabled_ui(has_mic, |ui| {
                    let r = crate::app::mono_slider_raw(ui, &mut mic_pct, 0.0, 100.0);
                    if r.changed() {
                        let v = mic_pct.round().clamp(0.0, 100.0) as u8;
                        self.hs_snap.capture_vol_pct = v;
                        self.send_hs(HeadsetCommand::SetCaptureVolume(v as f32 / 100.0));
                    }
                });
                draw_level_meter(
                    ui,
                    "Mic Level",
                    self.display_mic_peak,
                    mic_muted || !has_mic,
                    if mic_muted { "Muted" } else { "Quiet" },
                );
            });

            ui.add_space(7.0);

            // 3. Clean Structured Audio Health Card (centered dots, hairline dividers, distinct tip)
            inset_system_card(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.label(txt_med("AUDIO HEALTH", 9.8, INK_DIM));
                ui.add_space(4.0);
                health_row(
                    ui,
                    "USB Audio Driver",
                    "Clean Windows driver (no vendor bloat)",
                    !apo.legacy_apo_detected,
                    if apo.legacy_apo_detected { "Legacy" } else { "Clean" },
                    false,
                );
                health_row(
                    ui,
                    "Sample Rate",
                    "48 kHz native clock, zero resampling",
                    self.hs_snap.sample_rate_hz == 48_000,
                    if self.hs_snap.sample_rate_hz == 48_000 { "48 kHz" } else { "Check" },
                    true,
                );
                health_row(
                    ui,
                    "RobX Audio Engine",
                    if apo.ready_for_render() && apo.dsp_dll_deployed {
                        "Live Rob3D, EQ, ENC & Voice FX"
                    } else if apo.ready_for_render() {
                        "Equalizer APO attached (open RobX)"
                    } else if apo.installed {
                        "Click Attach RobX to hook WHG03P"
                    } else {
                        "Click Install RobX for live effects"
                    },
                    apo.ready_for_render(),
                    if apo.ready_for_render() { "Active" } else { "Setup" },
                    true,
                );

                let mic_risk = self.hs_snap.mic_voice_clarity_conflict
                    || self.hs_snap.mic_usb_suspend_risk;
                let mic_health_desc = if self.hs_snap.mic_voice_clarity_conflict
                    && self.hs_snap.mic_usb_suspend_risk
                {
                    "Voice Clarity APO & USB idle suspend active (causes cutouts)"
                } else if self.hs_snap.mic_voice_clarity_conflict {
                    "Windows Voice Clarity APO active (can gate mic to silence)"
                } else if self.hs_snap.mic_usb_suspend_risk {
                    "USB idle suspend active on WHG03P receiver"
                } else {
                    "Voice Clarity disabled & USB idle suspend off"
                };
                health_row(
                    ui,
                    "Mic Stability",
                    mic_health_desc,
                    !mic_risk,
                    if mic_risk { "Fix" } else { "Stable" },
                    true,
                );

                ui.add_space(7.0);
                // Equal-width 3-button sleek icon-pill utility row
                let bw = ((ui.available_width() - 16.0) / 3.0).floor().max(84.0);
                let mic_fixing = is_mic_fix_running();
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if channel_action_pill_tone(ui, ChannelPillIcon::Sliders, "Sound Panel", vec2(bw, 26.0), ChannelPillTone::Subtle).clicked() {
                        self.send_hs(HeadsetCommand::OpenSoundControlPanel);
                    }
                    if mic_risk {
                        let lbl = if mic_fixing { "Fixing..." } else { "Fix Mic Cutout" };
                        ui.add_enabled_ui(!mic_fixing, |ui| {
                            if channel_action_pill_tone(ui, ChannelPillIcon::Bolt, lbl, vec2(bw, 26.0), ChannelPillTone::Primary)
                                .on_hover_text(
                                    "Disable Windows 11 Voice Clarity conflict (keeping Equalizer APO intact) & turn off USB idle suspend on WHG03P (1 Admin prompt)",
                                )
                                .clicked()
                            {
                                self.send_hs(HeadsetCommand::FixWhg03pMicDropouts);
                            }
                        });
                    } else if channel_action_pill_tone(
                        ui,
                        ChannelPillIcon::Settings,
                        if bw < 114.0 { "Win Sound" } else { "Windows Sound" },
                        vec2(bw, 26.0),
                        ChannelPillTone::Subtle,
                    )
                    .on_hover_text("Open Windows Sound Settings")
                    .clicked()
                    {
                        self.send_hs(HeadsetCommand::OpenWindowsSoundSettings);
                    }
                    let busy = is_robx_engine_installing();
                    if !apo.installed {
                        let lbl = if busy { "Installing..." } else { "Install RobX" };
                        ui.add_enabled_ui(!busy, |ui| {
                            if channel_action_pill_tone(ui, ChannelPillIcon::Plug, lbl, vec2(bw, 26.0), ChannelPillTone::Subtle).clicked() {
                                self.send_hs(HeadsetCommand::InstallRobXEngine);
                            }
                        });
                    } else if !apo.ready_for_render() {
                        let lbl = if busy { "Attaching..." } else { "Attach RobX" };
                        ui.add_enabled_ui(!busy, |ui| {
                            if channel_action_pill_tone(ui, ChannelPillIcon::Plug, lbl, vec2(bw, 26.0), ChannelPillTone::Subtle).clicked() {
                                self.send_hs(HeadsetCommand::InstallRobXEngine);
                            }
                        });
                    } else if channel_action_pill_tone(ui, ChannelPillIcon::ChevronRight, "Open RobX", vec2(bw, 26.0), ChannelPillTone::Subtle)
                        .on_hover_text("Open RobX Audio Engine for Rob3D, 10-Band EQ & Mic Studio")
                        .clicked()
                    {
                        self.switch_device(ActiveDevice::RobX);
                    }
                });
            });
        })
    }
}

struct MixerRowColumns {
    badge_x0: f32,
    name_x0: f32,
    name_x1: f32,
    slider_x0: f32,
    slider_x1: f32,
    track_x0: f32,
    track_x1: f32,
    pct_x1: f32,
    btn_x0: f32,
    btn_x1: f32,
    btn_cx: f32,
}

fn mixer_row_columns(row_r: Rect, right_gutter: f32) -> MixerRowColumns {
    let inner_l = row_r.left() + 20.0;
    let inner_r = row_r.right() - 20.0 - right_gutter;
    let badge_x0 = inner_l;
    let name_x0 = badge_x0 + 50.0; // 36px socket + 14px generous gap past activity pip
    let name_w = ((inner_r - inner_l) * 0.24).clamp(150.0, 224.0);
    let name_x1 = name_x0 + name_w;
    let btn_w = 84.0_f32;
    let btn_x1 = inner_r;
    let btn_x0 = btn_x1 - btn_w;
    let btn_cx = (btn_x0 + btn_x1) * 0.5;
    let pct_x1 = btn_x0 - 20.0;
    let slider_x0 = name_x1 + 22.0;
    let slider_x1 = (pct_x1 - 54.0).max(slider_x0 + 96.0);
    // Exact track bounds matching mono_slider_raw's internal pad = 7.0 px
    let track_x0 = slider_x0 + 7.0;
    let track_x1 = (slider_x1 - 7.0).max(track_x0 + 24.0);
    MixerRowColumns {
        badge_x0,
        name_x0,
        name_x1,
        slider_x0,
        slider_x1,
        track_x0,
        track_x1,
        pct_x1,
        btn_x0,
        btn_x1,
        btn_cx,
    }
}

fn app_monogram(name: &str) -> String {
    let words: Vec<&str> = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    if words.len() >= 2 {
        let a = words[0].chars().next().unwrap_or('A').to_ascii_uppercase();
        let b = words[1].chars().next().unwrap_or('P').to_ascii_uppercase();
        format!("{a}{b}")
    } else if let Some(w) = words.first() {
        w.chars().take(2).collect::<String>().to_ascii_uppercase()
    } else {
        "AP".to_string()
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_mixer_row(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash,
    row_w: f32,
    right_gutter: f32,
    is_master: bool,
    is_system: bool,
    icon_tex: Option<egui::TextureId>,
    title: &str,
    subtitle: &str,
    vol_pct: u8,
    muted: bool,
    activity_level: f32,
    active: bool,
    enabled: bool,
    divider_bottom: bool,
    hover_tip: &str,
) -> Option<(Option<u8>, bool)> {
    let row_h = if is_master { 66.0_f32 } else { 62.0_f32 };
    let (row_r, row_resp) = ui.allocate_exact_size(vec2(row_w, row_h), Sense::hover());
    let hovered = row_resp.hovered();
    if !hover_tip.is_empty() {
        row_resp.on_hover_text(hover_tip);
    }

    let live_lvl = if muted || !enabled {
        0.0
    } else {
        activity_level.clamp(0.0, 1.0)
    };
    let is_sounding = live_lvl > 0.012;
    let bg = if is_master {
        if is_sounding {
            Color32::from_rgb(21, 22, 29)
        } else {
            Color32::from_rgb(17, 18, 24)
        }
    } else if is_sounding {
        if hovered {
            Color32::from_rgb(20, 21, 28)
        } else {
            Color32::from_rgb(16, 17, 23)
        }
    } else if hovered {
        Color32::from_rgb(15, 16, 22)
    } else {
        Color32::TRANSPARENT
    };

    let p = ui.painter();
    let corner = if is_master {
        CornerRadius { nw: 11, ne: 11, sw: 0, se: 0 }
    } else {
        CornerRadius::ZERO
    };
    if bg != Color32::TRANSPARENT {
        let fill_r = if is_master {
            Rect::from_min_max(pos2(row_r.left() + 1.0, row_r.top() + 1.0), pos2(row_r.right() - 1.0, row_r.bottom()))
        } else {
            Rect::from_min_max(pos2(row_r.left() + 1.0, row_r.top()), pos2(row_r.right() - 1.0, row_r.bottom()))
        };
        p.rect_filled(fill_r, corner, bg);
    }

    // Crisp left titanium-white indicator bar when actively outputting audio
    if !is_master && is_sounding {
        let bar = Rect::from_min_max(
            pos2(row_r.left() + 1.0, row_r.top() + 11.0),
            pos2(row_r.left() + 3.5, row_r.bottom() - 11.0),
        );
        p.rect_filled(bar, CornerRadius::same(1), INK_PURE);
    }

    let cols = mixer_row_columns(row_r, right_gutter);

    // Clean inset hairline separator between flat rows (stronger under System Sounds to anchor it cleanly)
    if divider_bottom {
        let div_col = if is_system {
            BORDER_SUB
        } else {
            Color32::from_rgb(22, 23, 30)
        };
        p.line_segment(
            [
                pos2(cols.badge_x0, row_r.bottom() - 0.5),
                pos2(cols.btn_x1, row_r.bottom() - 0.5),
            ],
            Stroke::new(1.0_f32, div_col),
        );
    }

    let cy = row_r.center().y;

    // Column 1: Clickable Real Program Icon (22x22 inside roomy 36x36 socket -> quick mute/unmute!)
    let badge_r = Rect::from_min_size(pos2(cols.badge_x0, cy - 18.0), vec2(36.0, 36.0));
    let ico_resp = ui
        .interact(badge_r, ui.id().with(("mix_ico_mute", &id_salt)), Sense::click())
        .on_hover_text(if muted { "Click icon to unmute" } else { "Click icon to mute" });
    let ico_hov = ico_resp.hovered() && enabled;
    if ico_hov {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let mut toggle_mute = ico_resp.clicked() && enabled;
    let p = ui.painter();
    let (badge_bg, badge_brd, badge_fg) = if !enabled {
        (BG_STAGE, BORDER_HAIR, INK_DIM)
    } else if muted {
        (Color32::from_rgb(36, 16, 20), if ico_hov { ALERT_RED } else { Color32::from_rgb(90, 36, 42) }, Color32::from_rgb(252, 165, 165))
    } else if is_sounding {
        (Color32::from_rgb(26, 28, 36), if ico_hov { INK_PURE } else { Color32::from_rgb(80, 84, 100) }, INK_PURE)
    } else if is_master {
        (Color32::from_rgb(23, 25, 33), if ico_hov { INK_PURE } else { BORDER_STRONG }, INK_PURE)
    } else {
        (Color32::from_rgb(17, 18, 24), if ico_hov { BORDER_STRONG } else { BORDER_SUB }, INK_MID)
    };
    p.rect_filled(badge_r, CornerRadius::same(9), badge_bg);
    p.rect_stroke(badge_r, CornerRadius::same(9), Stroke::new(0.95_f32, badge_brd), StrokeKind::Inside);

    if let Some(tid) = icon_tex {
        let img_r = Rect::from_center_size(badge_r.center(), vec2(22.0, 22.0));
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        let tint = if muted || !enabled {
            Color32::from_white_alpha(120)
        } else {
            Color32::WHITE
        };
        p.image(tid, img_r, uv, tint);
    } else if is_master || is_system {
        let ic = badge_r.center();
        let pts = [
            pos2(ic.x - 5.4, ic.y - 2.2),
            pos2(ic.x - 2.5, ic.y - 2.2),
            pos2(ic.x + 0.9, ic.y - 4.9),
            pos2(ic.x + 0.9, ic.y + 4.9),
            pos2(ic.x - 2.5, ic.y + 2.2),
            pos2(ic.x - 5.4, ic.y + 2.2),
        ];
        p.add(egui::Shape::closed_line(pts.to_vec(), Stroke::new(1.3_f32, badge_fg)));
        if muted {
            p.line_segment([pos2(ic.x + 2.8, ic.y - 2.7), pos2(ic.x + 6.3, ic.y + 2.7)], Stroke::new(1.35_f32, badge_fg));
            p.line_segment([pos2(ic.x + 6.3, ic.y - 2.7), pos2(ic.x + 2.8, ic.y + 2.7)], Stroke::new(1.35_f32, badge_fg));
        } else {
            p.line_segment([pos2(ic.x + 3.4, ic.y - 2.5), pos2(ic.x + 4.7, ic.y)], Stroke::new(1.25_f32, badge_fg));
            p.line_segment([pos2(ic.x + 4.7, ic.y), pos2(ic.x + 3.4, ic.y + 2.5)], Stroke::new(1.25_f32, badge_fg));
        }
    } else {
        let mono = app_monogram(title);
        p.text(badge_r.center(), Align2::CENTER_CENTER, mono, font_semi(10.4), badge_fg);
    }

    // Crisp bottom-right activity pip tucked cleanly on the icon corner
    let pip_col = if !enabled {
        INK_DIM
    } else if muted {
        ALERT_RED
    } else if is_sounding || active {
        EMERALD
    } else {
        Color32::from_rgb(76, 80, 96)
    };
    let pip_c = pos2(badge_r.right() - 1.5, badge_r.bottom() - 1.5);
    let halo_bg = if bg == Color32::TRANSPARENT { BG_VOID } else { bg };
    p.circle_filled(pip_c, 4.4, halo_bg);
    p.circle_filled(pip_c, 2.7, pip_col);

    // Column 2: Application Name + Status Subtitle (generous vertical separation around cy)
    let name_max_w = (cols.name_x1 - cols.name_x0 - 2.0).max(80.0);
    let title_font = font_semi(if is_master { 12.2 } else { 11.6 });
    let sub_font = font_reg(9.6);
    let fitted_title = crate::app::fit_text_to_width(p, title, title_font.clone(), name_max_w);
    let fitted_sub = crate::app::fit_text_to_width(p, subtitle, sub_font.clone(), name_max_w);
    let t_col = if muted || !enabled { INK_DIM } else { INK_PURE };
    let s_col = if muted {
        ALERT_RED.gamma_multiply(0.88)
    } else if is_sounding {
        INK_HIGH
    } else {
        INK_DIM
    };
    let tg = p.layout_no_wrap(fitted_title, title_font.clone(), t_col);
    let sg = p.layout_no_wrap(fitted_sub, sub_font.clone(), s_col);
    let t_off = crate::app::optical_text_offset_y(p, &title_font);
    let s_off = crate::app::optical_text_offset_y(p, &sub_font);
    p.galley(pos2(cols.name_x0, cy - 8.2 - t_off), tg, t_col);
    p.galley(pos2(cols.name_x0, cy + 8.6 - s_off), sg, s_col);

    // Column 3: Roomy Volume Slider (top) + Clear 8px Gap + Pixel-Aligned 4.5px Live VU Bar (bottom)
    // IMPORTANT: use `new_child` (NOT `scope_builder`) so the parent vertical cursor stays at
    // `row_r.bottom()` and never rewinds into the middle of this row!
    let slider_r = Rect::from_min_max(pos2(cols.slider_x0, cy - 17.5), pos2(cols.slider_x1, cy + 2.5));
    let mut new_vol = None;
    let mut vol_f = vol_pct as f32;
    {
        let mut sld_ui = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(("mix_sld", &id_salt))
                .max_rect(slider_r)
                .layout(Layout::left_to_right(Align::Center)),
        );
        sld_ui.add_enabled_ui(enabled, |ui| {
            let r = crate::app::mono_slider_raw(ui, &mut vol_f, 0.0, 100.0);
            if r.changed() {
                new_vol = Some(vol_f.round().clamp(0.0, 100.0) as u8);
            }
        });
    }

    // Live animated VU bar aligned flush with the slider's exact track_x0..track_x1!
    let vu_rect = Rect::from_min_max(pos2(cols.track_x0, cy + 8.5), pos2(cols.track_x1, cy + 13.0));
    let p = ui.painter();
    p.rect_filled(vu_rect, CornerRadius::same(2), BG_TRACK);
    p.rect_stroke(vu_rect, CornerRadius::same(2), Stroke::new(0.6_f32, BORDER_HAIR), StrokeKind::Inside);
    if is_sounding {
        let boosted = live_lvl.powf(0.68).clamp(0.0, 1.0);
        let fill_w = (vu_rect.width() * boosted).max(3.0);
        let fill_r = Rect::from_min_size(vu_rect.min, vec2(fill_w, vu_rect.height()));
        let vu_col = if boosted > 0.88 {
            ALERT_RED
        } else if boosted > 0.68 {
            Color32::from_rgb(252, 211, 77)
        } else {
            EMERALD
        };
        p.rect_filled(fill_r, CornerRadius::same(2), vu_col);
        let tip_x = (vu_rect.left() + fill_w).clamp(vu_rect.left() + 1.5, vu_rect.right() - 1.0);
        p.line_segment(
            [pos2(tip_x, vu_rect.top()), pos2(tip_x, vu_rect.bottom())],
            Stroke::new(1.5_f32, INK_PURE.gamma_multiply(0.88)),
        );
    }

    // Column 4: Clickable editable percentage chip (aligned right at cols.pct_x1, centered at cy)
    let pct_r = Rect::from_min_max(pos2(cols.pct_x1 - 44.0, cy - 10.0), pos2(cols.pct_x1, cy + 10.0));
    let mut chip_vol = vol_pct;
    {
        let mut pct_ui = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(("mix_pct", &id_salt))
                .max_rect(pct_r)
                .layout(Layout::right_to_left(Align::Center)),
        );
        if crate::app::editable_num_chip_u8(
            &mut pct_ui,
            "val",
            &mut chip_vol,
            0,
            100,
            "%",
            44.0,
            20.0,
            enabled && !muted,
        ) {
            new_vol = Some(chip_vol);
        }
    }

    // Column 5: Fixed 84x28 sleek icon-pill Mute / Unmute button (`new_child` preserves parent cursor!)
    let btn_r = Rect::from_min_max(pos2(cols.btn_x0, cy - 14.0), pos2(cols.btn_x1, cy + 14.0));
    {
        let mut btn_ui = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(("mix_btn", &id_salt))
                .max_rect(btn_r)
                .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
        );
        btn_ui.add_enabled_ui(enabled, |ui| {
            let lbl = if muted { "Unmute" } else { "Mute" };
            let icon = if muted {
                ChannelPillIcon::SpeakerMuted
            } else {
                ChannelPillIcon::Speaker
            };
            if channel_action_pill(ui, icon, lbl, vec2(84.0, 28.0), muted).clicked() {
                toggle_mute = true;
            }
        });
    }

    if new_vol.is_some() || toggle_mute {
        Some((new_vol, toggle_mute))
    } else {
        None
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ChannelPillTone {
    Subtle,
    Primary,
    Danger,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ChannelPillIcon {
    Speaker,
    SpeakerMuted,
    Mic,
    MicMuted,
    Reset,
    ChevronRight,
    SetDefault,
    Bolt,
    Plug,
    Sliders,
    Settings,
    Trash,
}

/// Sleek low-profile hardware-console action pill with crisp vector micro-icon
/// and optical cap-height centering across Headphones, Engine, Mic Studio & App Mixer.
fn channel_action_pill(
    ui: &mut Ui,
    icon: ChannelPillIcon,
    label: &str,
    size: egui::Vec2,
    danger_active: bool,
) -> egui::Response {
    channel_action_pill_tone(
        ui,
        icon,
        label,
        size,
        if danger_active {
            ChannelPillTone::Danger
        } else {
            ChannelPillTone::Subtle
        },
    )
}

fn channel_action_pill_tone(
    ui: &mut Ui,
    icon: ChannelPillIcon,
    label: &str,
    size: egui::Vec2,
    tone: ChannelPillTone,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let enabled = ui.is_enabled();
    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let hov = if enabled && resp.hovered() { 1.0_f32 } else { 0.0_f32 };
    let (bg, brd, fg) = if !enabled {
        (Color32::from_rgb(16, 17, 21), BORDER_HAIR, INK_DIM)
    } else {
        match tone {
            ChannelPillTone::Danger => (
                crate::app::lerp_color(Color32::from_rgb(44, 17, 21), Color32::from_rgb(58, 22, 27), hov),
                crate::app::lerp_color(Color32::from_rgb(112, 42, 48), ALERT_RED, hov),
                Color32::from_rgb(252, 165, 165),
            ),
            ChannelPillTone::Primary => (
                crate::app::lerp_color(INK_PURE, Color32::from_rgb(228, 230, 236), hov),
                crate::app::lerp_color(INK_PURE, Color32::from_rgb(228, 230, 236), hov),
                Color32::from_rgb(11, 12, 15),
            ),
            ChannelPillTone::Subtle => (
                crate::app::lerp_color(Color32::from_rgb(20, 21, 27), Color32::from_rgb(30, 32, 41), hov),
                crate::app::lerp_color(BORDER_HAIR, BORDER_STRONG, hov),
                crate::app::lerp_color(INK_MID, INK_PURE, hov),
            ),
        }
    };

    let p = ui.painter();
    let rad = if size.y >= 26.0 { 7 } else { 6 };
    p.rect_filled(rect, CornerRadius::same(rad), bg);
    p.rect_stroke(rect, CornerRadius::same(rad), Stroke::new(0.95_f32, brd), StrokeKind::Inside);

    let font_sz = if size.y >= 26.0 { 11.2 } else { 10.2 };
    let font = font_med(font_sz);
    let galley = p.layout_no_wrap(label.to_string(), font.clone(), fg);
    let gw = galley.size().x;
    let cy = rect.center().y;
    let off_y = crate::app::optical_text_offset_y(p, &font);

    if icon == ChannelPillIcon::ChevronRight {
        let gap = 5.0_f32;
        let chev_w = 4.0_f32;
        let total_w = gw + gap + chev_w;
        let sx = (rect.center().x - total_w * 0.5).round();
        p.galley(pos2(sx, cy - off_y), galley, fg);
        let ax = sx + gw + gap;
        p.line_segment([pos2(ax, cy - 3.0), pos2(ax + 3.2, cy)], Stroke::new(1.25_f32, fg));
        p.line_segment([pos2(ax + 3.2, cy), pos2(ax, cy + 3.0)], Stroke::new(1.25_f32, fg));
    } else {
        let icon_w = 11.0_f32;
        let gap = 5.5_f32;
        let total_w = icon_w + gap + gw;
        let sx = (rect.center().x - total_w * 0.5).round();
        let ic = pos2(sx + icon_w * 0.5, cy);
        match icon {
            ChannelPillIcon::Speaker | ChannelPillIcon::SpeakerMuted => {
                let pts = [
                    pos2(ic.x - 4.4, ic.y - 1.8),
                    pos2(ic.x - 2.0, ic.y - 1.8),
                    pos2(ic.x + 0.6, ic.y - 4.0),
                    pos2(ic.x + 0.6, ic.y + 4.0),
                    pos2(ic.x - 2.0, ic.y + 1.8),
                    pos2(ic.x - 4.4, ic.y + 1.8),
                ];
                p.add(egui::Shape::closed_line(pts.to_vec(), Stroke::new(1.15_f32, fg)));
                if icon == ChannelPillIcon::SpeakerMuted {
                    p.line_segment([pos2(ic.x + 2.2, ic.y - 2.4), pos2(ic.x + 5.2, ic.y + 2.4)], Stroke::new(1.2_f32, fg));
                    p.line_segment([pos2(ic.x + 5.2, ic.y - 2.4), pos2(ic.x + 2.2, ic.y + 2.4)], Stroke::new(1.2_f32, fg));
                } else {
                    p.line_segment([pos2(ic.x + 2.8, ic.y - 2.2), pos2(ic.x + 3.8, ic.y)], Stroke::new(1.15_f32, fg));
                    p.line_segment([pos2(ic.x + 3.8, ic.y), pos2(ic.x + 2.8, ic.y + 2.2)], Stroke::new(1.15_f32, fg));
                }
            }
            ChannelPillIcon::Mic | ChannelPillIcon::MicMuted => {
                let cap = Rect::from_center_size(pos2(ic.x, ic.y - 1.4), vec2(4.0, 5.8));
                p.rect_stroke(cap, CornerRadius::same(2), Stroke::new(1.15_f32, fg), StrokeKind::Inside);
                p.line_segment([pos2(ic.x - 3.4, ic.y + 0.5), pos2(ic.x - 2.4, ic.y + 2.6)], Stroke::new(1.1_f32, fg));
                p.line_segment([pos2(ic.x - 2.4, ic.y + 2.6), pos2(ic.x + 2.4, ic.y + 2.6)], Stroke::new(1.1_f32, fg));
                p.line_segment([pos2(ic.x + 2.4, ic.y + 2.6), pos2(ic.x + 3.4, ic.y + 0.5)], Stroke::new(1.1_f32, fg));
                p.line_segment([pos2(ic.x, ic.y + 2.6), pos2(ic.x, ic.y + 4.4)], Stroke::new(1.1_f32, fg));
                if icon == ChannelPillIcon::MicMuted {
                    // Option C · Top-left -> bottom-right cutout diagonal slash matching HUD & Overlay
                    let p0 = pos2(ic.x - 4.4, ic.y - 4.2);
                    let p1 = pos2(ic.x + 4.4, ic.y + 4.0);
                    p.line_segment([p0, p1], Stroke::new(2.7_f32, bg));
                    p.line_segment([p0, p1], Stroke::new(1.3_f32, fg));
                }
            }
            ChannelPillIcon::Reset => {
                // Crisp Lucide-style circular refresh/reset arc with clean 90-degree top-right arrowhead
                let r = 3.9_f32;
                let a_start = 0.45_f32; // bottom-right open gap
                let a_end = std::f32::consts::TAU - 0.65_f32; // ends cleanly at top-right (-37 deg)
                let steps = 18;
                let pts: Vec<Pos2> = (0..=steps)
                    .map(|i| {
                        let a = a_start + (a_end - a_start) * (i as f32 / steps as f32);
                        pos2(ic.x + a.cos() * r, ic.y + a.sin() * r)
                    })
                    .collect();
                p.add(egui::Shape::line(pts, Stroke::new(1.25_f32, fg)));
                let tip = pos2(ic.x + a_end.cos() * r, ic.y + a_end.sin() * r);
                p.line_segment([pos2(tip.x, tip.y - 2.9), tip], Stroke::new(1.25_f32, fg));
                p.line_segment([pos2(tip.x - 2.9, tip.y), tip], Stroke::new(1.25_f32, fg));
            }
            ChannelPillIcon::SetDefault => {
                p.line_segment([pos2(ic.x - 3.4, ic.y + 0.2), pos2(ic.x - 0.8, ic.y + 2.8)], Stroke::new(1.25_f32, fg));
                p.line_segment([pos2(ic.x - 0.8, ic.y + 2.8), pos2(ic.x + 3.8, ic.y - 2.6)], Stroke::new(1.25_f32, fg));
            }
            ChannelPillIcon::Bolt => {
                let pts = [
                    pos2(ic.x + 1.0, ic.y - 4.6),
                    pos2(ic.x - 3.2, ic.y + 0.4),
                    pos2(ic.x - 0.2, ic.y + 0.4),
                    pos2(ic.x - 1.0, ic.y + 4.6),
                    pos2(ic.x + 3.2, ic.y - 0.4),
                    pos2(ic.x + 0.2, ic.y - 0.4),
                ];
                p.add(egui::Shape::closed_line(pts.to_vec(), Stroke::new(1.2_f32, fg)));
            }
            ChannelPillIcon::Plug => {
                // Crisp audio/device plug icon
                p.line_segment([pos2(ic.x - 1.6, ic.y - 4.4), pos2(ic.x - 1.6, ic.y - 1.8)], Stroke::new(1.2_f32, fg));
                p.line_segment([pos2(ic.x + 1.6, ic.y - 4.4), pos2(ic.x + 1.6, ic.y - 1.8)], Stroke::new(1.2_f32, fg));
                let body = Rect::from_min_max(pos2(ic.x - 3.2, ic.y - 1.8), pos2(ic.x + 3.2, ic.y + 1.8));
                p.rect_stroke(body, CornerRadius { nw: 1, ne: 1, sw: 3, se: 3 }, Stroke::new(1.2_f32, fg), StrokeKind::Inside);
                p.line_segment([pos2(ic.x, ic.y + 1.8), pos2(ic.x, ic.y + 4.6)], Stroke::new(1.2_f32, fg));
            }
            ChannelPillIcon::Sliders => {
                p.line_segment([pos2(ic.x - 4.2, ic.y - 2.3), pos2(ic.x + 4.2, ic.y - 2.3)], Stroke::new(1.1_f32, fg));
                p.circle_filled(pos2(ic.x + 1.4, ic.y - 2.3), 1.6, fg);
                p.line_segment([pos2(ic.x - 4.2, ic.y + 2.3), pos2(ic.x + 4.2, ic.y + 2.3)], Stroke::new(1.1_f32, fg));
                p.circle_filled(pos2(ic.x - 1.6, ic.y + 2.3), 1.6, fg);
            }
            ChannelPillIcon::Settings => {
                // Clean minimalist gear ring + center hole + 4 cardinal ticks
                p.circle_stroke(ic, 2.7, Stroke::new(1.2_f32, fg));
                for (dx, dy) in [(0.0, -4.4), (0.0, 4.4), (-4.4, 0.0), (4.4, 0.0)] {
                    p.line_segment(
                        [pos2(ic.x + dx * 0.68, ic.y + dy * 0.68), pos2(ic.x + dx, ic.y + dy)],
                        Stroke::new(1.3_f32, fg),
                    );
                }
            }
            ChannelPillIcon::Trash => {
                p.line_segment([pos2(ic.x - 4.0, ic.y - 2.6), pos2(ic.x + 4.0, ic.y - 2.6)], Stroke::new(1.2_f32, fg));
                p.line_segment([pos2(ic.x - 1.5, ic.y - 4.2), pos2(ic.x + 1.5, ic.y - 4.2)], Stroke::new(1.2_f32, fg));
                let bin = Rect::from_min_max(pos2(ic.x - 2.9, ic.y - 2.2), pos2(ic.x + 2.9, ic.y + 4.2));
                p.rect_stroke(bin, CornerRadius::same(1), Stroke::new(1.15_f32, fg), StrokeKind::Inside);
            }
            ChannelPillIcon::ChevronRight => {}
        }
        p.galley(pos2(sx + icon_w + gap, cy - off_y), galley, fg);
    }
    resp
}

fn guide_row(ui: &mut Ui, key: &str, desc: &str) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 9.0;
        let (badge_r, _) = ui.allocate_exact_size(vec2(62.0, 17.0), Sense::hover());
        let p = ui.painter();
        p.rect_filled(badge_r, CornerRadius::same(4), BG_TRACK);
        p.rect_stroke(badge_r, CornerRadius::same(4), Stroke::new(0.8_f32, BORDER_SUB), StrokeKind::Inside);
        p.text(badge_r.center(), Align2::CENTER_CENTER, key, font_semi(9.2), INK_HIGH);
        ui.add(egui::Label::new(txt_reg(desc, 9.8, INK_MID)).wrap());
    });
}

fn health_row(
    ui: &mut Ui,
    title: &str,
    desc: &str,
    good: bool,
    badge: &str,
    divider_top: bool,
) {
    let w = ui.available_width();
    if divider_top {
        let (sep, _) = ui.allocate_exact_size(vec2(w, 7.0), Sense::hover());
        ui.painter().line_segment(
            [pos2(sep.left(), sep.center().y), pos2(sep.right(), sep.center().y)],
            Stroke::new(1.0_f32, BORDER_HAIR),
        );
    }
    let dot_col = if good { EMERALD } else { Color32::from_rgb(252, 211, 77) };
    let badge_w = 64.0_f32;
    let dot_col_w = 18.0_f32;
    let gap_w = 12.0_f32;
    let text_w = (w - dot_col_w - badge_w - gap_w).max(110.0);

    // Measure wrapped title & description galleys first so the entire text block
    // (1-line or multi-line) sits at exact optical vertical center alongside the dot & pill!
    let title_f = font_med(10.6);
    let desc_f = font_reg(9.2);
    let badge_f = font_semi(9.0);
    let (tg, dg, t_top, t_bot, d_top, d_bot, b_off) = {
        let p = ui.painter();
        let tg = p.layout(title.to_string(), title_f.clone(), INK_PURE, text_w);
        let dg = p.layout(desc.to_string(), desc_f.clone(), INK_DIM, text_w);
        let tb = tg.mesh_bounds;
        let db = dg.mesh_bounds;
        let (t_top, t_bot) = if tb.is_finite() && tb.height() > 0.5 {
            (tb.min.y, tb.max.y)
        } else {
            (0.0, tg.size().y)
        };
        let (d_top, d_bot) = if db.is_finite() && db.height() > 0.5 {
            (db.min.y, db.max.y)
        } else {
            (0.0, dg.size().y)
        };
        let b_off = crate::app::optical_text_offset_y(p, &badge_f);
        (tg, dg, t_top, t_bot, d_top, d_bot, b_off)
    };

    let line_gap = 4.0_f32;
    let text_stack_h = (t_bot - t_top) + line_gap + (d_bot - d_top);
    let row_h = (text_stack_h + 11.0).max(30.0);
    let (row_rect, _) = ui.allocate_exact_size(vec2(w, row_h), Sense::hover());
    let cy = row_rect.center().y;
    let p = ui.painter();

    // Vertically centered glowing status dot on the left
    p.circle_filled(pos2(row_rect.left() + 6.0, cy), 4.6, dot_col.gamma_multiply(0.16));
    p.circle_filled(pos2(row_rect.left() + 6.0, cy), 2.6, dot_col);

    // Optically centered title + description stack (0.0 px drift against dot & pill!)
    let stack_top = cy - text_stack_h * 0.5;
    let tx = row_rect.left() + dot_col_w;
    let title_y = stack_top - t_top;
    let desc_y = stack_top + (t_bot - t_top) + line_gap - d_top;
    p.galley(pos2(tx, title_y), tg, INK_PURE);
    p.galley(pos2(tx, desc_y), dg, INK_DIM);

    // Uniform right-aligned status pill pinned flush to row_rect.right(), optically centered text
    let pill = Rect::from_min_size(
        pos2(row_rect.right() - badge_w, cy - 9.0),
        vec2(badge_w, 18.0),
    );
    p.rect_filled(
        pill,
        CornerRadius::same(6),
        if good {
            Color32::from_rgb(24, 25, 32)
        } else {
            Color32::from_rgb(30, 24, 16)
        },
    );
    p.rect_stroke(
        pill,
        CornerRadius::same(6),
        Stroke::new(
            0.8_f32,
            if good {
                Color32::from_rgb(68, 72, 86)
            } else {
                Color32::from_rgb(76, 58, 30)
            },
        ),
        StrokeKind::Inside,
    );
    let badge_fg = if good { INK_PURE } else { dot_col };
    let bg = p.layout_no_wrap(badge.to_string(), badge_f, badge_fg);
    p.galley(pos2(pill.center().x - bg.size().x * 0.5, cy - b_off), bg, badge_fg);
}

fn truncate_name(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        format!(
            "{}...",
            s.chars()
                .take(max_chars.saturating_sub(2))
                .collect::<String>()
        )
    }
}

#[derive(Clone, Copy)]
enum FxIconKind {
    Ambience,
    Fidelity,
    NightMode,
    Spatial,
    Pitch,
    Shield,
    Gain,
}

fn draw_fx_icon_badge(ui: &mut Ui, kind: FxIconKind, active: bool) {
    let (r, _) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::hover());
    let p = ui.painter();
    let (bg, brd, ink) = if active {
        (
            Color32::from_rgb(28, 30, 38),
            Color32::from_rgb(82, 86, 102),
            INK_PURE,
        )
    } else {
        (Color32::from_rgb(20, 22, 30), BORDER_SUB, INK_DIM)
    };
    p.rect_filled(r, CornerRadius::same(7), bg);
    p.rect_stroke(r, CornerRadius::same(7), Stroke::new(1.0_f32, brd), StrokeKind::Inside);

    let c = r.center();
    let sw = 1.45_f32;
    let dim_ink = Color32::from_rgba_unmultiplied(ink.r(), ink.g(), ink.b(), 155);
    let arc_pts = |center: Pos2, rad: f32, a0: f32, a1: f32, steps: usize| -> Vec<Pos2> {
        (0..=steps)
            .map(|i| {
                let a = a0 + (a1 - a0) * (i as f32 / steps as f32);
                pos2(center.x + a.cos() * rad, center.y + a.sin() * rad)
            })
            .collect()
    };

    match kind {
        FxIconKind::Ambience => {
            // Acoustic room frame + concentric reverberation arcs + source dot
            let room = Rect::from_center_size(c, vec2(15.0, 13.0));
            p.rect_stroke(room, CornerRadius::same(3), Stroke::new(1.1_f32, dim_ink), StrokeKind::Inside);
            p.add(egui::Shape::line(
                arc_pts(pos2(c.x, c.y + 3.2), 3.6, -2.55, -0.59, 10),
                Stroke::new(sw, ink),
            ));
            p.add(egui::Shape::line(
                arc_pts(pos2(c.x, c.y + 3.2), 6.2, -2.45, -0.69, 12),
                Stroke::new(1.15_f32, dim_ink),
            ));
            p.circle_filled(pos2(c.x, c.y + 3.4), 1.4, ink);
        }
        FxIconKind::Fidelity => {
            // Crisp 4-point HD sparkle star + secondary micro sparkle
            let sc = pos2(c.x - 1.2, c.y - 0.5);
            let pts = [
                pos2(sc.x, sc.y - 6.6),
                pos2(sc.x + 1.9, sc.y - 1.9),
                pos2(sc.x + 6.6, sc.y),
                pos2(sc.x + 1.9, sc.y + 1.9),
                pos2(sc.x, sc.y + 6.6),
                pos2(sc.x - 1.9, sc.y + 1.9),
                pos2(sc.x - 6.6, sc.y),
                pos2(sc.x - 1.9, sc.y - 1.9),
            ];
            p.add(egui::Shape::closed_line(pts.to_vec(), Stroke::new(sw, ink)));
            let m = pos2(c.x + 5.6, c.y + 5.2);
            p.line_segment([pos2(m.x - 2.3, m.y), pos2(m.x + 2.3, m.y)], Stroke::new(1.2_f32, dim_ink));
            p.line_segment([pos2(m.x, m.y - 2.3), pos2(m.x, m.y + 2.3)], Stroke::new(1.2_f32, dim_ink));
        }
        FxIconKind::NightMode => {
            // Crescent moon + dual soft dynamic-range ceiling bars
            let mc = pos2(c.x - 1.0, c.y + 0.4);
            let outer = arc_pts(mc, 6.0, 0.35, 5.15, 18);
            p.add(egui::Shape::line(outer, Stroke::new(sw, ink)));
            let inner = arc_pts(pos2(mc.x + 3.2, mc.y - 2.2), 4.7, 1.35, 3.95, 14);
            p.add(egui::Shape::line(inner, Stroke::new(sw, ink)));
            p.line_segment([pos2(c.x + 1.5, c.y - 4.2), pos2(c.x + 6.8, c.y - 4.2)], Stroke::new(1.3_f32, dim_ink));
            p.line_segment([pos2(c.x + 3.0, c.y - 1.4), pos2(c.x + 6.8, c.y - 1.4)], Stroke::new(1.15_f32, dim_ink));
        }
        FxIconKind::Spatial => {
            // Center source dot + double opposing left/right soundstage expansion arcs
            p.circle_filled(c, 1.8, ink);
            p.add(egui::Shape::line(arc_pts(c, 4.4, 2.30, 3.98, 10), Stroke::new(sw, ink)));
            p.add(egui::Shape::line(arc_pts(c, 4.4, -0.84, 0.84, 10), Stroke::new(sw, ink)));
            p.add(egui::Shape::line(arc_pts(c, 7.2, 2.40, 3.88, 12), Stroke::new(1.2_f32, dim_ink)));
            p.add(egui::Shape::line(arc_pts(c, 7.2, -0.74, 0.74, 12), Stroke::new(1.2_f32, dim_ink)));
        }
        FxIconKind::Pitch => {
            // Studio tuning fork + precision up/down chevrons
            let fc = pos2(c.x - 2.0, c.y);
            p.line_segment([pos2(fc.x - 2.8, fc.y - 6.4), pos2(fc.x - 2.8, fc.y - 0.8)], Stroke::new(sw, ink));
            p.line_segment([pos2(fc.x + 2.8, fc.y - 6.4), pos2(fc.x + 2.8, fc.y - 0.8)], Stroke::new(sw, ink));
            p.add(egui::Shape::line(arc_pts(pos2(fc.x, fc.y - 0.8), 2.8, 0.0, std::f32::consts::PI, 10), Stroke::new(sw, ink)));
            p.line_segment([pos2(fc.x, fc.y + 2.0), pos2(fc.x, fc.y + 6.4)], Stroke::new(sw, ink));
            p.line_segment([pos2(fc.x - 2.4, fc.y + 6.4), pos2(fc.x + 2.4, fc.y + 6.4)], Stroke::new(sw, ink));
            // Up/down pitch chevrons on right
            let ax = c.x + 5.2;
            p.line_segment([pos2(ax - 2.0, c.y - 2.6), pos2(ax, c.y - 4.8)], Stroke::new(1.2_f32, dim_ink));
            p.line_segment([pos2(ax, c.y - 4.8), pos2(ax + 2.0, c.y - 2.6)], Stroke::new(1.2_f32, dim_ink));
            p.line_segment([pos2(ax - 2.0, c.y + 2.6), pos2(ax, c.y + 4.8)], Stroke::new(1.2_f32, dim_ink));
            p.line_segment([pos2(ax, c.y + 4.8), pos2(ax + 2.0, c.y + 2.6)], Stroke::new(1.2_f32, dim_ink));
        }
        FxIconKind::Shield => {
            // Crisp safety shield + subtle check mark (Auto Volume Protection)
            let pts = [
                pos2(c.x, c.y - 6.8),
                pos2(c.x + 5.6, c.y - 4.4),
                pos2(c.x + 5.2, c.y + 1.2),
                pos2(c.x, c.y + 6.8),
                pos2(c.x - 5.2, c.y + 1.2),
                pos2(c.x - 5.6, c.y - 4.4),
            ];
            p.add(egui::Shape::closed_line(pts.to_vec(), Stroke::new(sw, ink)));
            p.line_segment([pos2(c.x - 2.4, c.y + 0.2), pos2(c.x - 0.5, c.y + 2.2)], Stroke::new(1.4_f32, ink));
            p.line_segment([pos2(c.x - 0.5, c.y + 2.2), pos2(c.x + 2.8, c.y - 2.0)], Stroke::new(1.4_f32, ink));
        }
        FxIconKind::Gain => {
            // Clean dual horizontal studio faders (Output Gain trim)
            p.line_segment([pos2(c.x - 6.2, c.y - 3.2), pos2(c.x + 6.2, c.y - 3.2)], Stroke::new(1.2_f32, dim_ink));
            p.circle_filled(pos2(c.x + 2.0, c.y - 3.2), 2.2, ink);
            p.line_segment([pos2(c.x - 6.2, c.y + 3.2), pos2(c.x + 6.2, c.y + 3.2)], Stroke::new(1.2_f32, dim_ink));
            p.circle_filled(pos2(c.x - 2.2, c.y + 3.2), 2.2, ink);
        }
    }
}

/// Option D studio bento tile: custom 2D vector icon badge, toggle switch,
/// plain-English description, smooth detent-rail slider, and clickable `%` input chip.
fn fx_bento_tile(
    ui: &mut Ui,
    tile_w: f32,
    icon: FxIconKind,
    title: &str,
    desc: &str,
    on: &mut bool,
    val: &mut u8,
) -> (bool, bool, bool) {
    let mut toggled = false;
    let mut changed = false;
    let mut released = false;

    let edit_id = ui.id().with(("fx_pct_edit_on", title));
    let buf_id = ui.id().with(("fx_pct_edit_buf", title));
    let open_id = ui.id().with(("fx_pct_edit_open", title));
    let anim_id = ui.id().with(("fx_slider_anim", title));
    let hov_id = ui.id().with(("fx_slider_hov", title));

    Frame::NONE
        .fill(if *on { Color32::from_rgb(20, 21, 27) } else { BG_STAGE })
        .stroke(Stroke::new(
            1.0_f32,
            if *on { Color32::from_rgb(66, 70, 84) } else { BORDER_HAIR },
        ))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.vertical(|ui| {
                let inner_w = (tile_w - 20.0).max(96.0);
                ui.set_min_width(inner_w);
                ui.set_max_width(inner_w);
                ui.spacing_mut().item_spacing.y = 5.0;

                // Row 1: Vector icon badge + power toggle
                ui.horizontal(|ui| {
                    draw_fx_icon_badge(ui, icon, *on);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if pill_toggle_sm(ui, on).changed() {
                            toggled = true;
                        }
                    });
                });

                // Row 2: Name + plain-English description (% lives beside slider in Option D chip)
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.label(txt_semi(title, 11.4, if *on { INK_PURE } else { INK_HIGH }));
                    ui.label(txt_reg(desc, 9.4, INK_DIM));
                });

                // Row 3 (Option D): Detent Rail Slider + Permanent Clickable % Input Chip
                let chip_w = 46.0_f32;
                let gap = 8.0_f32;
                let row_h = 21.0_f32;
                let slider_w = (inner_w - chip_w - gap).max(48.0);
                let enabled = ui.is_enabled();

                let (row_rect, _) = ui.allocate_exact_size(vec2(inner_w, row_h), Sense::hover());
                let bar = Rect::from_min_size(row_rect.min, vec2(slider_w, row_h));
                let chip_r = Rect::from_min_size(
                    pos2(row_rect.right() - chip_w, row_rect.top()),
                    vec2(chip_w, row_h),
                );

                // --- Slider interaction ---
                let resp = ui.interact(bar, ui.id().with(("fx_slider", title)), Sense::click_and_drag());
                if enabled && (resp.hovered() || resp.dragged()) {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                }
                if enabled && (resp.dragged() || resp.clicked()) {
                    if let Some(pos) = resp.interact_pointer_pos() {
                        let frac = ((pos.x - (bar.left() + 6.5)) / (bar.width() - 13.0).max(1.0))
                            .clamp(0.0, 1.0);
                        let next = (frac * 100.0).round() as u8;
                        if !*on {
                            *on = true;
                            toggled = true;
                        }
                        if next != *val {
                            *val = next;
                            changed = true;
                        }
                    }
                }
                if enabled && resp.double_clicked() {
                    *val = 50;
                    changed = true;
                    released = true;
                }
                if enabled && resp.hovered() {
                    let raw_y = ui.ctx().input(|i| i.raw_scroll_delta.y);
                    if raw_y.abs() > 0.1 {
                        let delta: i16 = if raw_y > 0.0 { 5 } else { -5 };
                        let next = (*val as i16 + delta).clamp(0, 100) as u8;
                        if !*on {
                            *on = true;
                            toggled = true;
                        }
                        if next != *val {
                            *val = next;
                            changed = true;
                            released = true;
                        }
                    }
                }
                if resp.drag_stopped() || (resp.clicked() && !resp.dragged()) {
                    released = true;
                }

                // --- Detent Rail visual (0 ms latency when dragging, smooth ease on click/scroll/type) ---
                let target_frac = (*val as f32 / 100.0).clamp(0.0, 1.0);
                let disp_frac = if resp.dragged() {
                    let _ = ui.ctx().animate_value_with_time(anim_id, target_frac, 0.0);
                    target_frac
                } else {
                    ui.ctx().animate_value_with_time(anim_id, target_frac, 0.09)
                };
                let hov_t = ui
                    .ctx()
                    .animate_bool_responsive(hov_id, enabled && (resp.hovered() || resp.dragged()));

                let rail_l = bar.left() + 6.5;
                let rail_r = (bar.right() - 6.5).max(rail_l + 8.0);
                crate::app::paint_detent_rail_mode(
                    ui.painter(),
                    rail_l,
                    rail_r,
                    bar.center().y,
                    3.0,
                    12.6,
                    disp_frac,
                    Some(0.5),
                    false,
                    *on,
                    hov_t,
                    false,
                );

                // --- Permanent clickable % input chip ---
                let mut is_editing = ui
                    .ctx()
                    .data(|d| d.get_temp::<bool>(edit_id).unwrap_or(false));
                if !is_editing {
                    let chip_resp = ui
                        .interact(chip_r, ui.id().with(("fx_pct_chip", title)), Sense::click())
                        .on_hover_text("Click to type percentage (0-100)");
                    if enabled && chip_resp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
                    }
                    let cp = ui.painter();
                    let hovered = enabled && chip_resp.hovered();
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
                    } else if *on {
                        Color32::from_white_alpha(38)
                    } else {
                        Color32::from_white_alpha(14)
                    };
                    cp.line_segment(
                        [
                            pos2(chip_r.left() + 3.0, chip_r.bottom() - 1.0),
                            pos2(chip_r.right() - 3.0, chip_r.bottom() - 1.0),
                        ],
                        Stroke::new(if hovered { 1.4_f32 } else { 1.0_f32 }, ul_col),
                    );
                    cp.text(
                        chip_r.center() - vec2(0.0, 0.5),
                        Align2::CENTER_CENTER,
                        format!("{val}%"),
                        font_semi(10.5),
                        if *on || hovered { INK_PURE } else { INK_DIM },
                    );
                    if enabled && chip_resp.clicked() {
                        ui.ctx().data_mut(|d| {
                            d.insert_temp(edit_id, true);
                            d.insert_temp(buf_id, format!("{val}"));
                            d.insert_temp(open_id, true);
                        });
                    }
                } else {
                    let mut buf = ui
                        .ctx()
                        .data(|d| d.get_temp::<String>(buf_id).unwrap_or_else(|| format!("{val}")));
                    let just_opened = ui
                        .ctx()
                        .data(|d| d.get_temp::<bool>(open_id).unwrap_or(false));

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
                    let inner_r = chip_r.shrink2(vec2(3.0, 1.5));
                    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(inner_r), |ui| {
                        ui.visuals_mut().selection.bg_fill = Color32::from_rgb(76, 80, 94);
                        ui.visuals_mut().selection.stroke = Stroke::new(1.0_f32, INK_PURE);
                        let te_id = ui.id().with(("fx_pct_te", title));
                        let out = egui::TextEdit::singleline(&mut buf)
                            .id(te_id)
                            .font(font_semi(10.5))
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
                    if !cancel && !commit && !just_opened && ui.ctx().input(|i| i.pointer.any_pressed()) {
                        if let Some(ppos) = ui.ctx().input(|i| i.pointer.interact_pos()) {
                            if !chip_r.contains(ppos) {
                                commit = true;
                            }
                        }
                    }

                    if commit {
                        let trimmed = buf.trim().trim_end_matches('%').trim();
                        if let Ok(parsed) = trimmed.parse::<i32>() {
                            let next = parsed.clamp(0, 100) as u8;
                            if !*on {
                                *on = true;
                                toggled = true;
                            }
                            if next != *val {
                                *val = next;
                                changed = true;
                                released = true;
                            }
                        }
                        is_editing = false;
                    } else if cancel {
                        is_editing = false;
                    }

                    ui.ctx().data_mut(|d| {
                        d.insert_temp(edit_id, is_editing);
                        d.insert_temp(buf_id, buf);
                    });
                }
            });
        });

    (toggled, changed, released)
}

fn draw_bipolar_slider_snapped(
    ui: &mut Ui,
    id_salt: &str,
    val: &mut f32,
    min: f32,
    max: f32,
    zero: f32,
    snap: impl FnMut(f32, bool, bool) -> f32,
) -> egui::Response {
    draw_bipolar_slider_height(ui, id_salt, val, min, max, zero, 20.0, snap)
}

#[allow(clippy::too_many_arguments)]
fn draw_bipolar_slider_height(
    ui: &mut Ui,
    id_salt: &str,
    val: &mut f32,
    min: f32,
    max: f32,
    zero: f32,
    h: f32,
    mut snap: impl FnMut(f32, bool, bool) -> f32,
) -> egui::Response {
    let w = ui.available_width().max(80.0);
    let (rect, mut resp) = ui.allocate_exact_size(vec2(w, h), Sense::click_and_drag());
    let enabled = ui.is_enabled();
    let pad = 7.0_f32;
    let track_l = rect.left() + pad;
    let track_r = (rect.right() - pad).max(track_l + 10.0);
    let track_w = track_r - track_l;
    let cy = rect.center().y;

    if enabled && (resp.hovered() || resp.dragged()) {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if enabled && (resp.drag_started() || resp.dragged() || resp.clicked()) {
        if let Some(pos) = resp.interact_pointer_pos() {
            let t = ((pos.x - track_l) / track_w).clamp(0.0, 1.0);
            let raw = min + t * (max - min);
            let next = snap(raw, resp.drag_started(), resp.dragged()).clamp(min, max);
            if (next - *val).abs() >= 1e-4 {
                *val = next;
                resp.mark_changed();
            }
        }
    }
    if enabled && resp.double_clicked() {
        *val = zero;
        resp.mark_changed();
    }

    let t_val = ((*val - min) / (max - min)).clamp(0.0, 1.0);
    let t_zero = ((zero - min) / (max - min)).clamp(0.0, 1.0);
    let anim_id = ui.id().with(("bip_anim", id_salt));
    let hov_id = ui.id().with(("bip_hov", id_salt));
    let disp_t = if resp.dragged() {
        let _ = ui.ctx().animate_value_with_time(anim_id, t_val, 0.0);
        t_val
    } else {
        ui.ctx().animate_value_with_time(anim_id, t_val, 0.085)
    };
    let hov_t = ui
        .ctx()
        .animate_bool_responsive(hov_id, enabled && (resp.hovered() || resp.dragged()));

    crate::app::paint_detent_rail_mode(
        ui.painter(),
        track_l,
        track_r,
        cy,
        3.0,
        12.6,
        disp_t,
        Some(t_zero),
        true,
        enabled,
        hov_t,
        false,
    );
    resp
}

fn draw_level_meter(ui: &mut Ui, label: &str, peak: f32, muted: bool, status: &str) {
    let lvl = if muted { 0.0 } else { peak.clamp(0.0, 1.0) };
    ui.horizontal(|ui| {
        ui.label(txt_med(label, 9.6, INK_DIM));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let db_str = if muted || lvl < 0.001 {
                status.to_string()
            } else {
                let db = (20.0 * lvl.log10()).clamp(-48.0, 0.0);
                format!("{db:.0} dB")
            };
            ui.label(txt_reg(db_str, 9.8, if muted { INK_DIM } else { INK_MID }));
        });
    });
    ui.add_space(3.0);
    let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 7.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(bar, CornerRadius::same(4), BG_TRACK);
    if lvl > 0.001 {
        let fill_w = (bar.width() * lvl).clamp(2.0, bar.width());
        let fill_r = Rect::from_min_size(bar.min, vec2(fill_w, bar.height()));
        let col = if lvl > 0.88 {
            ALERT_RED
        } else if lvl > 0.65 {
            EMERALD
        } else {
            INK_PURE
        };
        p.rect_filled(fill_r, CornerRadius::same(4), col);
    }
    p.rect_stroke(
        bar,
        CornerRadius::same(4),
        Stroke::new(0.8_f32, BORDER_SUB),
        StrokeKind::Inside,
    );
}

#[allow(dead_code)]
fn _keep_unused_imports_calm() {
    let _ = (
        font_med,
        font_semi,
        INK_ON_LIGHT,
        BG_STAGE,
        BG_VOID,
        BORDER_HAIR,
        HeadsetLinkMode::Disconnected,
    );
}

#[cfg(test)]
mod layout_regression_tests {
    use super::*;

    #[test]
    fn app_mixer_rows_never_overlap_or_rewind_cursor() {
        let ctx = egui::Context::default();
        crate::app::install_fonts(&ctx);
        crate::app::apply_monochrome_theme(&ctx);
        let mut raw = egui::RawInput::default();
        raw.screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 600.0)));
        let _ = ctx.run(raw, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let y0 = ui.cursor().top();
                let _ = draw_mixer_row(
                    ui,
                    "master_t",
                    780.0,
                    0.0,
                    true,
                    false,
                    None,
                    "Master Output",
                    "48 kHz · 0.0 dB",
                    80,
                    false,
                    0.4,
                    true,
                    true,
                    false,
                    "",
                );
                let y_after_master = ui.cursor().top();
                assert!(
                    (y_after_master - (y0 + 66.0)).abs() <= 0.5,
                    "Master row cursor rewound! expected {}, got {y_after_master}",
                    y0 + 66.0
                );

                let (hdr_r, _) = ui.allocate_exact_size(vec2(780.0, 28.0), Sense::hover());
                assert!(
                    hdr_r.top() >= y_after_master - 0.5,
                    "Header strip overlaps Master Output! hdr_top={} < master_bot={y_after_master}",
                    hdr_r.top()
                );

                let y_sys0 = ui.cursor().top();
                let _ = draw_mixer_row(
                    ui,
                    "sys_t",
                    780.0,
                    0.0,
                    false,
                    true,
                    None,
                    "System Sounds",
                    "Windows system alerts",
                    100,
                    false,
                    0.0,
                    false,
                    true,
                    true,
                    "",
                );
                let y_after_sys = ui.cursor().top();
                assert!(
                    (y_after_sys - (y_sys0 + 62.0)).abs() <= 0.5,
                    "System Sounds row cursor rewound! expected {}, got {y_after_sys}",
                    y_sys0 + 62.0
                );

                let y_yt0 = ui.cursor().top();
                assert!(
                    y_yt0 >= y_after_sys - 0.5,
                    "YouTube Music row overlaps System Sounds! yt_top={y_yt0} < sys_bot={y_after_sys}"
                );
                let _ = draw_mixer_row(
                    ui,
                    "yt_t",
                    780.0,
                    0.0,
                    false,
                    false,
                    None,
                    "YouTube Music",
                    "Playing · Live",
                    100,
                    false,
                    0.5,
                    true,
                    true,
                    false,
                    "",
                );
                let y_after_yt = ui.cursor().top();
                assert!(
                    (y_after_yt - (y_yt0 + 62.0)).abs() <= 0.5,
                    "YouTube Music row cursor rewound! expected {}, got {y_after_yt}",
                    y_yt0 + 62.0
                );
            });
        });
    }

    #[test]
    fn health_row_centers_single_and_wrapped_rows_cleanly() {
        let ctx = egui::Context::default();
        crate::app::install_fonts(&ctx);
        crate::app::apply_monochrome_theme(&ctx);
        let mut raw = egui::RawInput::default();
        raw.screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(420.0, 400.0)));
        let _ = ctx.run(raw, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.set_max_width(360.0);
                ui.spacing_mut().item_spacing.y = 0.0;
                let y0 = ui.cursor().top();
                health_row(
                    ui,
                    "RobX Audio Host",
                    "Equalizer APO host installed (anti-cheat safe)",
                    true,
                    "Installed",
                    false,
                );
                let y1 = ui.cursor().top();
                assert!(y1 - y0 >= 30.0, "single-line health_row too tight: {}", y1 - y0);
                health_row(
                    ui,
                    "Mic Stability",
                    "Voice Clarity APO & USB idle suspend active on WHG03P wireless receiver (causes cutouts)",
                    false,
                    "Fix",
                    true,
                );
                let y2 = ui.cursor().top();
                assert!(y2 - y1 >= 44.0, "wrapped health_row should grow cleanly: {}", y2 - y1);
            });
        });
    }
}
