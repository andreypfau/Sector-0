//! Shared loader and 60 Hz absolute-character-space motion evaluator for the
//! Arsenal-20 and legacy Range-10 high-detail weapon bundles.
//!
//! Both 1P (`viewmodel_pass`) and 3P (`geo_gbuffer` / `pose`) consume the same
//! baked `BakedGeoMesh`, pixel-exact composite texture atlas, and `RangeMotionSet`
//! without modifying legacy `.geo.json`/`.animation.json` assets or other weapons.

mod arsenal;
pub(crate) use arsenal::Live;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use glam::{Mat4, Quat, Vec3};
use image::RgbaImage;
use serde::Deserialize;

use crate::geo_mesh::{BakedBone, BakedGeoMesh, GeoVertex};
use crate::infantry::anim::MAX_WEAPON_BONES;

pub const RANGE_BONE_COUNT: usize = 21;
pub const RANGE_PART_COUNT: usize = 11;
pub const RANGE_NODE_COUNT: usize = RANGE_BONE_COUNT + RANGE_PART_COUNT;

/// Fixed Range-10 body bone indices (`motion.bones`).
pub mod bone {
    pub const HEAD_TOP: usize = 0;
    pub const HEAD_BASE: usize = 1;
    pub const COLLAR: usize = 2;
    pub const SPINE: usize = 3;
    pub const PELVIS: usize = 4;
    pub const SHOULDER_R: usize = 5;
    pub const ELBOW_R: usize = 6;
    pub const WRIST_R: usize = 7;
    pub const SHOULDER_L: usize = 8;
    pub const ELBOW_L: usize = 9;
    pub const WRIST_L: usize = 10;
    pub const HIP_R: usize = 11;
    pub const KNEE_R: usize = 12;
    pub const FOOT_R: usize = 13;
    pub const HIP_L: usize = 14;
    pub const KNEE_L: usize = 15;
    pub const FOOT_L: usize = 16;
    pub const UPPER_R_END: usize = 17;
    pub const LOWER_R_START: usize = 18;
    pub const UPPER_L_END: usize = 19;
    pub const LOWER_L_START: usize = 20;
}

/// Fixed Range-10 weapon part indices (`motion.parts`, offset by `RANGE_BONE_COUNT`).
pub mod part {
    pub const BODY: usize = 0;
    pub const INSET: usize = 5;
    pub const SLIDER: usize = 8;
    pub const PIXEL_ROUND: usize = 9;
    pub const INSET_COLOUR: usize = 10;
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RangeClip {
    ReloadEmpty = 0,
    ReloadTactical = 1,
    Inspect = 2,
    Draw = 3,
    Aim = 4,
    Holster = 5,
    #[default]
    Idle = 6,
    Walk = 7,
    Run = 8,
    Fire = 9,
}

impl RangeClip {
    pub const ALL: [Self; 10] = [
        Self::ReloadEmpty,
        Self::ReloadTactical,
        Self::Inspect,
        Self::Draw,
        Self::Aim,
        Self::Holster,
        Self::Idle,
        Self::Walk,
        Self::Run,
        Self::Fire,
    ];

    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::ReloadEmpty => "reload_empty",
            Self::ReloadTactical => "reload_tactical",
            Self::Inspect => "inspect",
            Self::Draw => "draw",
            Self::Aim => "aim",
            Self::Holster => "holster",
            Self::Idle => "idle",
            Self::Walk => "walk",
            Self::Run => "run",
            Self::Fire => "fire",
        }
    }

    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "reload_empty" => Some(Self::ReloadEmpty),
            "reload_tactical" => Some(Self::ReloadTactical),
            "inspect" => Some(Self::Inspect),
            "draw" => Some(Self::Draw),
            "aim" => Some(Self::Aim),
            "holster" | "put_away" => Some(Self::Holster),
            "idle" => Some(Self::Idle),
            "walk" => Some(Self::Walk),
            "run" => Some(Self::Run),
            "fire" | "fire_ads" | "fire_last_round" => Some(Self::Fire),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct RangeJoint {
    pub p: Vec3,
    pub q: Quat,
    pub scale: f32,
}

impl Default for RangeJoint {
    fn default() -> Self {
        Self {
            p: Vec3::ZERO,
            q: Quat::IDENTITY,
            scale: 1.0,
        }
    }
}

impl RangeJoint {
    #[inline]
    #[must_use]
    pub fn mat4(self) -> Mat4 {
        Mat4::from_scale_rotation_translation(Vec3::splat(self.scale), self.q, self.p)
    }

    #[inline]
    #[must_use]
    pub fn rigid_mat4(self) -> Mat4 {
        Mat4::from_rotation_translation(self.q, self.p)
    }
}

#[derive(Clone, Debug)]
pub struct RangeMotionClip {
    pub id: String,
    pub duration_s: f32,
    pub frames: Vec<[RangeJoint; RANGE_NODE_COUNT]>,
}

#[derive(Clone, Debug)]
pub struct RangeMotionSet {
    arsenal: Option<arsenal::Library>,
    pub weapon_id: String,
    pub tag_scale: f32,
    pub clips: [RangeMotionClip; 10],
    /// Inverse of each part's `idle[0]` body-local rest matrix (maps live `body^-1 * part` to bind-pose delta).
    pub rest_local_inv: [Mat4; RANGE_PART_COUNT],
    /// Exact `body`-local rest positions of `wrist_r` and `wrist_l` at `idle[0]`.
    pub rest_wrist_r_body: Vec3,
    pub rest_wrist_l_body: Vec3,
    /// Positions in model space after baking the Range-10 mesh.
    pub visual_tip: Vec3,
    pub port_position: Vec3,
    /// Exact `body`-local iron-sight aim point (`sight_iron_aim`).
    pub iron_sight_body: Vec3,
    /// Exact `body`-local optic rail mount (`slot_optic`).
    pub optic_mount_body: Vec3,
}

#[derive(Clone, Copy, Debug)]
pub struct RangeEvalInput {
    pub clip: RangeClip,
    pub phase: f32,
    pub ads: f32,
    pub motion: f32,
    pub sprint: f32,
    pub step: f32,
    /// `[0.0, 1.0)` runs the 0.15 s `fire` clip for the `slider` bolt accent only; `>= 1.0` = inactive.
    pub fire_pulse: f32,
}

impl Default for RangeEvalInput {
    fn default() -> Self {
        Self {
            clip: RangeClip::Idle,
            phase: 0.0,
            ads: 0.0,
            motion: 0.0,
            sprint: 0.0,
            step: 0.0,
            fire_pulse: 1.0,
        }
    }
}

#[derive(Clone, Debug)]
pub struct RangeEvalPose {
    pub(crate) studio: bool,
    /// Leading cartridge centre in weapon space, supporting side and grip weight.
    pub(crate) feed_grip: Option<(Vec3, bool, f32)>,
    pub joints: [RangeJoint; RANGE_NODE_COUNT],
    pub bone_mats: [Mat4; MAX_WEAPON_BONES],
    pub clip: RangeClip,
    pub phase: f32,
    pub ads: f32,
    pub motion: f32,
    pitch_correction: f32,
}

impl RangeEvalPose {
    pub(crate) fn view_rotation(&self) -> Quat {
        if self.studio {
            self.joints[RANGE_BONE_COUNT + 7].q.conjugate()
        } else {
            Quat::from_rotation_x(self.frame_up_pitch_rad())
        }
    }

    #[inline]
    #[must_use]
    pub fn weapon_body_mat(&self) -> Mat4 {
        self.joints[RANGE_BONE_COUNT + part::BODY].rigid_mat4()
    }

    /// Reference 1P eye origin in Range-10 character space (`reference/range/render.js:161`).
    #[inline]
    #[must_use]
    pub fn eye_pos_1p(&self) -> Vec3 {
        if self.studio {
            return self.joints[RANGE_BONE_COUNT + 7].p;
        }
        let focus = ease(self.ads.clamp(0.0, 1.0));
        let amt = self.motion.clamp(0.0, 1.0) * (1.0 - 0.83 * focus);
        let collar = self.joints[bone::COLLAR].p;
        Vec3::new(
            0.187 * focus + 0.16 * amt * (collar.x - 0.01),
            1.643 + (collar.y - 1.496) * (0.22 + 0.16 * amt) - 0.098 * focus,
            -0.279 - 0.022 * focus,
        )
    }

    /// Subtle 1P action presentation lift matching `reference/range/render.js:168-170`.
    #[inline]
    #[must_use]
    pub fn frame_up_pitch_rad(&self) -> f32 {
        let focus = ease(self.ads.clamp(0.0, 1.0));
        let f = self.phase.clamp(0.0, 1.0);
        let frame_up = match self.clip {
            RangeClip::ReloadEmpty | RangeClip::ReloadTactical => {
                ease((f / 0.173).clamp(0.0, 1.0)) * ease(((1.0 - f) / 0.157).clamp(0.0, 1.0))
            }
            RangeClip::Inspect => {
                ease((f / 0.173).clamp(0.0, 1.0)) * ease(((1.0 - f) / 0.157).clamp(0.0, 1.0)) * 0.73
            }
            RangeClip::Draw | RangeClip::Holster => (f * std::f32::consts::PI).sin() * 0.52,
            _ => 0.0,
        };
        0.302 * frame_up * (1.0 - focus) + self.pitch_correction
    }
}

#[derive(Clone, Debug)]
pub struct LoadedRangeWeapon {
    pub baked: BakedGeoMesh,
    pub texture: RgbaImage,
    pub motion: Arc<RangeMotionSet>,
}

#[derive(Deserialize)]
struct RawModelFile {
    parts: Vec<RawPart>,
}

#[derive(Deserialize)]
struct RawPart {
    name: String,
    pos: Vec<f32>,
    uv: Vec<f32>,
    idx: Vec<u32>,
    texture: String,
}

#[derive(Deserialize)]
struct RawMotionFile {
    bones: Vec<String>,
    parts: Vec<String>,
    clips: Vec<RawClip>,
}

#[derive(Deserialize)]
struct RawClip {
    id: String,
    duration: f32,
    frames: Vec<Vec<f32>>,
}

#[inline]
#[must_use]
pub fn is_range10_weapon(weapon_id: &str) -> bool {
    matches!(
        weapon_id,
        "ak12_2023"
            | "s0_ember"
            | "s0_pkm"
            | "s0_m249"
            | "s0_m240b"
            | "s0_rpk74"
            | "s0_sv98"
            | "s0_m24"
            | "s0_m82"
            | "svds"
            | "awm_338"
            | "m4a1_block2"
            | "s0_ochre"
            | "s0_dune"
            | "s0_cinder"
            | "s0_slate"
            | "s0_nocturne"
            | "s0_storm"
            | "s0_rift"
            | "s0_taiga"
            | "glock17"
            | "deagle_50"
    )
}

#[inline]
fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn parse_frame(raw: &[f32]) -> Option<[RangeJoint; RANGE_NODE_COUNT]> {
    if raw.len() < RANGE_NODE_COUNT * 8 {
        return None;
    }
    let mut out = [RangeJoint::default(); RANGE_NODE_COUNT];
    for (i, slot) in out.iter_mut().enumerate() {
        let k = i * 8;
        let p = Vec3::new(raw[k], raw[k + 1], raw[k + 2]);
        let q = Quat::from_xyzw(raw[k + 3], raw[k + 4], raw[k + 5], raw[k + 6]).normalize();
        let scale = raw[k + 7];
        if !p.is_finite() || !q.is_finite() || !scale.is_finite() {
            return None;
        }
        *slot = RangeJoint { p, q, scale };
    }
    Some(out)
}

fn sample_clip_into(clip: &RangeMotionClip, phase: f32, out: &mut [RangeJoint; RANGE_NODE_COUNT]) {
    let len = clip.frames.len();
    if len == 0 {
        return;
    }
    if len == 1 {
        *out = clip.frames[0];
        return;
    }
    let ft = phase.clamp(0.0, 1.0) * (len - 1) as f32;
    let i0 = (ft.floor() as usize).min(len - 1);
    let i1 = (i0 + 1).min(len - 1);
    let w = (ft - i0 as f32).clamp(0.0, 1.0);
    let f0 = &clip.frames[i0];
    let f1 = &clip.frames[i1];
    for j in 0..RANGE_NODE_COUNT {
        out[j] = RangeJoint {
            p: f0[j].p.lerp(f1[j].p, w),
            q: f0[j].q.slerp(f1[j].q, w),
            scale: f0[j].scale + (f1[j].scale - f0[j].scale) * w,
        };
    }
}

/// Two-bone arm length-preserving alignment matching `reference/range/render.js:69-87`.
fn align_limb(joints: &mut [RangeJoint; RANGE_NODE_COUNT], root_i: usize, aux_i: usize) {
    let a_p = joints[root_i].p;
    let b_p = joints[root_i + 1].p;
    let mut c_p = joints[root_i + 2].p;
    let mut diff = c_p - a_p;
    let mut n = diff.length();
    if n < 0.001 {
        return;
    }
    diff /= n;
    if n > 0.742 {
        n = 0.742;
        c_p = a_p + diff * n;
        joints[root_i + 2].p = c_p;
    }
    let mut side = b_p - a_p;
    side -= diff * side.dot(diff);
    let side = if side.length_squared() > 1e-6 {
        side.normalize()
    } else {
        Vec3::NEG_Z
    };
    let bend = (0.375_f32 * 0.375 - 0.25 * n * n).max(0.0).sqrt();
    let mid_p = a_p.lerp(c_p, 0.5) + side * bend;
    joints[root_i + 1].p = mid_p;
    let ua = (mid_p - a_p).normalize_or_zero();
    let ub = (c_p - mid_p).normalize_or_zero();
    if ua.length_squared() < 1e-6 || ub.length_squared() < 1e-6 {
        return;
    }
    let a_q = Quat::from_rotation_arc(Vec3::NEG_Y, ua);
    let rot = Quat::from_rotation_arc(ua, ub);
    let half = Quat::IDENTITY.slerp(rot, 0.5);
    joints[root_i].q = a_q;
    joints[root_i + 1].q = (half * a_q).normalize();
    joints[root_i + 2].q = (rot * a_q).normalize();
    joints[aux_i].p = mid_p - ua * 0.038;
    joints[aux_i].q = joints[root_i].q;
    joints[aux_i + 1].p = mid_p + ub * 0.038;
    joints[aux_i + 1].q = joints[root_i + 2].q;
}

impl RangeMotionSet {
    pub(crate) fn integral_scope(&self) -> bool {
        self.arsenal.as_ref().is_some_and(|l| l.scoped)
    }

    pub(crate) fn support_height(&self) -> Option<f32> {
        self.arsenal
            .as_ref()
            .map(|lib| lib.surface)
            .filter(|height| *height > 0.)
    }

    pub(crate) fn studio(&self) -> bool {
        self.arsenal.is_some()
    }

    pub(crate) fn swap_duration_s(&self) -> f32 {
        self.arsenal
            .as_ref()
            .and_then(|lib| lib.swap_duration_s())
            .unwrap_or(0.56)
    }

    pub(crate) fn live(
        &self,
        input: RangeEvalInput,
        exit: Option<super::state::HandReturn>,
        layers: Live,
    ) -> RangeEvalPose {
        if let Some(lib) = &self.arsenal {
            return lib.evaluate(self, input, exit, layers);
        }
        self.returning(input, exit)
    }

    /// An interrupted inspection or reload can leave the entire rig rotated.
    /// Use the same hand-off for foreground, the external camera and effects.
    pub(crate) fn returning(
        &self,
        input: RangeEvalInput,
        exit: Option<super::state::HandReturn>,
    ) -> RangeEvalPose {
        use super::state::ReturnPose;
        let mut pose = self.evaluate(input);
        let Some(exit) = exit else { return pose };
        let (clip, phase) = match exit.from {
            ReturnPose::Check(_) => return pose,
            ReturnPose::Inspect(t) => (
                RangeClip::Inspect,
                (t / self.clip(RangeClip::Inspect).duration_s).clamp(0., 1.),
            ),
            ReturnPose::Reload { phase, empty, .. } => (
                if empty {
                    RangeClip::ReloadEmpty
                } else {
                    RangeClip::ReloadTactical
                },
                phase,
            ),
        };
        let w = exit.weight();
        if w <= 0. {
            return pose;
        }
        let source = self.evaluate(RangeEvalInput {
            clip,
            phase,
            ads: 0.,
            ..input
        });
        let pitch = pose.frame_up_pitch_rad();
        let lift = pitch + (source.frame_up_pitch_rad() - pitch) * w;
        pose.ads *= 1. - w;
        pose.pitch_correction = lift - pose.frame_up_pitch_rad();
        for (out, old) in pose.joints.iter_mut().zip(source.joints) {
            out.p = out.p.lerp(old.p, w);
            out.q = out.q.slerp(old.q, w);
        }
        // Blend attachments in model space. Hidden parts use ZERO as a flag,
        // never pass it to the matrix decomposition routine.
        for (out, old) in pose
            .bone_mats
            .iter_mut()
            .zip(source.bone_mats)
            .take(RANGE_PART_COUNT)
        {
            if *out == Mat4::ZERO || old == Mat4::ZERO {
                if w > 0.5 {
                    *out = old;
                }
            } else {
                let (s, q, p) = out.to_scale_rotation_translation();
                let (os, oq, op) = old.to_scale_rotation_translation();
                *out = Mat4::from_scale_rotation_translation(
                    s.lerp(os, w),
                    q.slerp(oq, w),
                    p.lerp(op, w),
                );
            }
        }
        pose
    }

    #[must_use]
    pub fn clip(&self, clip: RangeClip) -> &RangeMotionClip {
        &self.clips[clip as usize]
    }

    /// Evaluates the full 32-node pose in Range-10 absolute character space and
    /// computes `bone_mats` relative to the weapon's `body` bind pose.
    ///
    /// Note: `fire_pulse` drives ONLY the `slider` bolt group relative to `body`
    /// so Sector-0's procedural `RecoilSolverState` remains the single source of
    /// weapon recoil without clumsy polygon recoil or double bolt kick.
    #[must_use]
    pub fn evaluate(&self, input: RangeEvalInput) -> RangeEvalPose {
        if let Some(lib) = &self.arsenal {
            return lib.evaluate(self, input, None, Live::default());
        }
        let primary = self.clip(input.clip);
        let mut joints = [RangeJoint::default(); RANGE_NODE_COUNT];
        sample_clip_into(primary, input.phase, &mut joints);

        let ads = input.ads.clamp(0.0, 1.0);
        let overlay = ease(ads);
        let aim_clip = self.clip(RangeClip::Aim);
        if overlay > 0.0 && !aim_clip.frames.is_empty() {
            let aim_len = aim_clip.frames.len();
            let raised = &aim_clip.frames[aim_len / 2];
            let ref0 = &aim_clip.frames[0];
            let track = ads * (aim_len.saturating_sub(1)) as f32 * 0.30;
            let top = (track.floor() as usize).min(aim_len.saturating_sub(1));
            let top1 = (top + 1).min(aim_len.saturating_sub(1));
            let frac = (track - top as f32).clamp(0.0, 1.0);
            let ad0 = &aim_clip.frames[top];
            let ad1 = &aim_clip.frames[top1];

            for i in 0..RANGE_NODE_COUNT {
                joints[i].p = joints[i].p.lerp(raised[i].p, overlay);
                joints[i].q = joints[i].q.slerp(raised[i].q, overlay);
                if input.clip != RangeClip::Aim && overlay < 1.0 {
                    let aim_p = ad0[i].p.lerp(ad1[i].p, frac);
                    let base_p = ref0[i].p.lerp(raised[i].p, overlay);
                    joints[i].p += aim_p - base_p;

                    let aq = ad0[i].q.slerp(ad1[i].q, frac);
                    let bq = ref0[i].q.slerp(raised[i].q, overlay);
                    joints[i].q = ((aq * bq.conjugate()) * joints[i].q).normalize();
                }
            }
            if overlay < 1.0 {
                align_limb(&mut joints, bone::SHOULDER_R, bone::UPPER_R_END);
                align_limb(&mut joints, bone::SHOULDER_L, bone::UPPER_L_END);
            }
        }

        // Exact local attachment locks matching `reference/range/render.js:122-131`.
        let base = joints[RANGE_BONE_COUNT + part::BODY];
        let inset = joints[RANGE_BONE_COUNT + part::INSET];
        let tag = self.tag_scale;
        joints[RANGE_BONE_COUNT + part::PIXEL_ROUND].p =
            base.p + base.q * (Vec3::new(0.735, 4.89, -8.40) * tag);
        joints[RANGE_BONE_COUNT + part::INSET_COLOUR].p =
            inset.p + inset.q * Vec3::new(0.0, 4.18 * tag, 0.14 * tag);
        if overlay > 0.0 && !primary.frames.is_empty() {
            let len = primary.frames.len();
            let ft = input.phase.clamp(0.0, 1.0) * (len - 1) as f32;
            let i0 = (ft.floor() as usize).min(len - 1);
            let i1 = (i0 + 1).min(len - 1);
            let w = (ft - i0 as f32).clamp(0.0, 1.0);
            let g0 = (primary.frames[i0][RANGE_BONE_COUNT + part::SLIDER].p
                - primary.frames[i0][RANGE_BONE_COUNT + part::BODY].p)
                .length();
            let g1 = (primary.frames[i1][RANGE_BONE_COUNT + part::SLIDER].p
                - primary.frames[i1][RANGE_BONE_COUNT + part::BODY].p)
                .length();
            let gap = g0 + (g1 - g0) * w;
            joints[RANGE_BONE_COUNT + part::SLIDER].p =
                base.p + base.q * Vec3::new(0.0, 0.0, gap * (1.0 - overlay));
        }

        // Locomotion gait mixing (`reference/range/motion.js:37-79`) without overriding legs.
        let m = ease(input.motion.clamp(0.0, 1.0));
        let rest = &self.clip(RangeClip::Idle).frames[0];
        if m > 0.0 {
            let run = ease(input.sprint.clamp(0.0, 1.0));
            let step = input.step.rem_euclid(1.0);
            let mut gait = [RangeJoint::default(); RANGE_NODE_COUNT];
            let mut aux = [RangeJoint::default(); RANGE_NODE_COUNT];
            sample_clip_into(self.clip(RangeClip::Walk), step, &mut gait);
            sample_clip_into(self.clip(RangeClip::Run), step, &mut aux);
            for j in 0..RANGE_NODE_COUNT {
                gait[j].p = gait[j].p.lerp(aux[j].p, run);
                gait[j].q = gait[j].q.slerp(aux[j].q, run);
            }

            let action = input.clip != RangeClip::Idle;
            let sec = input
                .phase
                .clamp(0.0, 1.0)
                .min(1.0 - input.phase.clamp(0.0, 1.0))
                * primary.duration_s;
            let interrupt = if action {
                ease((sec / 0.17).clamp(0.0, 1.0))
            } else {
                0.0
            };
            let hold = m * (1.0 - interrupt) * (1.0 - 0.9 * overlay);
            let body_idx = RANGE_BONE_COUNT + part::BODY;
            let dq_full = (gait[body_idx].q * rest[body_idx].q.conjugate()).normalize();
            let dq = Quat::IDENTITY.slerp(dq_full, hold);
            let pivot = joints[body_idx].p;
            let mut offset = (gait[body_idx].p - rest[body_idx].p) * hold;
            let adjust = (gait[bone::COLLAR].p - rest[bone::COLLAR].p) * (m - hold);
            offset += adjust * (1.0 - 0.80 * overlay);

            for i in 0..RANGE_NODE_COUNT {
                if (bone::HIP_R..=bone::FOOT_L).contains(&i) {
                    continue;
                }
                if i < bone::SHOULDER_R {
                    let weight = m * if i < bone::COLLAR {
                        1.0 - 0.70 * overlay
                    } else {
                        1.0
                    };
                    joints[i].p += (gait[i].p - rest[i].p) * weight;
                    let turn_full = (gait[i].q * rest[i].q.conjugate()).normalize();
                    let turn = Quat::IDENTITY.slerp(turn_full, weight);
                    joints[i].q = (turn * joints[i].q).normalize();
                } else {
                    joints[i].p = dq * (joints[i].p - pivot) + pivot + offset;
                    joints[i].q = (dq * joints[i].q).normalize();
                }
            }
        }

        // Fire clip: apply ONLY the crisp `slider` bolt impulse relative to `body`
        // (NO polygon body/arm recoil kick; Sector-0's `RecoilSolverState` owns recoil).
        if input.fire_pulse >= 0.0 && input.fire_pulse < 1.0 {
            let mut fire_j = [RangeJoint::default(); RANGE_NODE_COUNT];
            sample_clip_into(self.clip(RangeClip::Fire), input.fire_pulse, &mut fire_j);
            let body_i = RANGE_BONE_COUNT + part::BODY;
            let slider_i = RANGE_BONE_COUNT + part::SLIDER;
            let rel_body = fire_j[body_i].q.conjugate() * (fire_j[slider_i].p - fire_j[body_i].p);
            joints[slider_i].p += joints[body_i].q * rel_body;
        }

        // Convert the 11 weapon parts into body-local bind-pose delta matrices.
        let mut bone_mats = [Mat4::IDENTITY; MAX_WEAPON_BONES];
        let body_world_inv = joints[RANGE_BONE_COUNT + part::BODY].rigid_mat4().inverse();
        for pi in 0..RANGE_PART_COUNT {
            let j = joints[RANGE_BONE_COUNT + pi];
            if j.scale <= 0.002 {
                bone_mats[pi] = Mat4::ZERO;
            } else {
                let rel = body_world_inv * j.mat4();
                bone_mats[pi] = rel * self.rest_local_inv[pi];
            }
        }

        RangeEvalPose {
            studio: false,
            feed_grip: None,
            joints,
            bone_mats,
            clip: input.clip,
            phase: input.phase.clamp(0.0, 1.0),
            ads,
            motion: input.motion.clamp(0.0, 1.0),
            pitch_correction: 0.,
        }
    }
}

fn load_composite_atlas(dir: &Path, weapon_id: &str) -> Option<(RgbaImage, u32, u32, u32)> {
    let main_img = image::open(dir.join(format!("{weapon_id}.png")))
        .ok()?
        .to_rgba8();
    let detail_img = image::open(dir.join(format!("{weapon_id}_detail.png")))
        .ok()?
        .to_rgba8();
    let (w, h) = main_img.dimensions();
    let (dw, dh) = detail_img.dimensions();
    if w == 0 || h == 0 || dw == 0 || dh == 0 {
        return None;
    }
    let total_h = h + dh;
    let mut atlas = RgbaImage::new(w, total_h);
    for y in 0..h {
        for x in 0..w {
            atlas.put_pixel(x, y, *main_img.get_pixel(x, y));
        }
    }
    for y in 0..dh {
        for x in 0..w {
            atlas.put_pixel(x, h + y, *detail_img.get_pixel(x % dw, y));
        }
    }
    Some((atlas, w, h, dh))
}

fn load_range10_uncached(assets_root: &Path, weapon_id: &str) -> Option<LoadedRangeWeapon> {
    if !is_range10_weapon(weapon_id) {
        return None;
    }
    let dir = assets_root.join("weapons").join(weapon_id).join("range10");
    let model_raw = std::fs::read_to_string(dir.join("model.json")).ok()?;
    let motion_raw = std::fs::read_to_string(dir.join("motion.json")).ok()?;
    let raw_model: RawModelFile = serde_json::from_str(&model_raw).ok()?;
    let raw_motion: RawMotionFile = serde_json::from_str(&motion_raw).ok()?;

    if raw_motion.bones.len() != RANGE_BONE_COUNT
        || raw_motion.parts.len() != RANGE_PART_COUNT
        || raw_model.parts.len() != RANGE_PART_COUNT
    {
        return None;
    }

    let mut clip_slots: [Option<RangeMotionClip>; 10] = std::array::from_fn(|_| None);
    for rc in raw_motion.clips {
        let Some(kind) = RangeClip::from_id(&rc.id) else {
            continue;
        };
        let mut frames = Vec::with_capacity(rc.frames.len());
        for fr in &rc.frames {
            frames.push(parse_frame(fr)?);
        }
        if frames.is_empty() {
            return None;
        }
        clip_slots[kind as usize] = Some(RangeMotionClip {
            id: rc.id,
            duration_s: rc.duration.max(0.01),
            frames,
        });
    }
    let clips: [RangeMotionClip; 10] = [
        clip_slots[0].take()?,
        clip_slots[1].take()?,
        clip_slots[2].take()?,
        clip_slots[3].take()?,
        clip_slots[4].take()?,
        clip_slots[5].take()?,
        clip_slots[6].take()?,
        clip_slots[7].take()?,
        clip_slots[8].take()?,
        clip_slots[9].take()?,
    ];

    let (texture, _w, main_h, detail_h) = load_composite_atlas(&dir, weapon_id)?;
    let total_h = (main_h + detail_h) as f32;
    let main_h_f = main_h as f32;
    let detail_h_f = detail_h as f32;

    let idle0 = &clips[RangeClip::Idle as usize].frames[0];
    let body0_inv = idle0[RANGE_BONE_COUNT + part::BODY].rigid_mat4().inverse();
    let mut rest_local = [Mat4::IDENTITY; RANGE_PART_COUNT];
    let mut rest_local_inv = [Mat4::IDENTITY; RANGE_PART_COUNT];
    for pi in 0..RANGE_PART_COUNT {
        let rel = body0_inv * idle0[RANGE_BONE_COUNT + pi].mat4();
        rest_local[pi] = rel;
        rest_local_inv[pi] = rel.inverse();
    }

    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    let mut bones = Vec::with_capacity(RANGE_PART_COUNT + 16);
    let mut bone_by_name = HashMap::new();

    for (pi, part_name) in raw_motion.parts.iter().enumerate() {
        let rp = raw_model
            .parts
            .iter()
            .find(|p| p.name == *part_name)
            .or_else(|| raw_model.parts.get(pi))?;
        let n_verts = rp.pos.len() / 3;
        if n_verts == 0 || rp.uv.len() < n_verts * 2 {
            continue;
        }
        let is_detail = rp.texture.contains("_detail");
        let base_v = vertices.len() as u32;
        let xform = rest_local[pi];

        // Compute flat-weighted vertex normals in part local space (matches BufferGeometry::computeVertexNormals).
        let mut norm_accum = vec![Vec3::ZERO; n_verts];
        for tri in rp.idx.chunks_exact(3) {
            let (i0, i1, i2) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
            if i0 >= n_verts || i1 >= n_verts || i2 >= n_verts {
                continue;
            }
            let p0 = Vec3::new(rp.pos[i0 * 3], rp.pos[i0 * 3 + 1], rp.pos[i0 * 3 + 2]);
            let p1 = Vec3::new(rp.pos[i1 * 3], rp.pos[i1 * 3 + 1], rp.pos[i1 * 3 + 2]);
            let p2 = Vec3::new(rp.pos[i2 * 3], rp.pos[i2 * 3 + 1], rp.pos[i2 * 3 + 2]);
            let fn_raw = (p1 - p0).cross(p2 - p0);
            norm_accum[i0] += fn_raw;
            norm_accum[i1] += fn_raw;
            norm_accum[i2] += fn_raw;
        }

        let heat = if part_name == "tip" || part_name == "fore" {
            0.78
        } else {
            0.52
        };

        for vi in 0..n_verts {
            let p_local = Vec3::new(rp.pos[vi * 3], rp.pos[vi * 3 + 1], rp.pos[vi * 3 + 2]);
            let p_body = xform.transform_point3(p_local);
            let n_local = norm_accum[vi].normalize_or_zero();
            let n_body = xform.transform_vector3(n_local).normalize_or_zero();
            let n_out = if n_body.length_squared() > 1e-6 {
                n_body
            } else {
                Vec3::Y
            };
            let u_in = rp.uv[vi * 2];
            let v_top = 1.0 - rp.uv[vi * 2 + 1];
            let v_atlas = if is_detail {
                (main_h_f + v_top * detail_h_f) / total_h
            } else {
                (v_top * main_h_f) / total_h
            };
            vertices.push(GeoVertex {
                pos: p_body.to_array(),
                normal: n_out.to_array(),
                uv: [u_in, v_atlas],
                bone_idx: pi as u32,
                deco_bit: -1,
                heat,
                _pad: 0.0,
            });
        }

        for tri in rp.idx.chunks_exact(3) {
            if (tri[0] as usize) < n_verts
                && (tri[1] as usize) < n_verts
                && (tri[2] as usize) < n_verts
            {
                indices.push(base_v + tri[0]);
                indices.push(base_v + tri[1]);
                indices.push(base_v + tri[2]);
            }
        }

        let bidx = bones.len();
        bone_by_name.insert(part_name.clone(), bidx);
        bones.push(BakedBone {
            name: part_name.clone(),
            parent: if pi == 0 { None } else { Some(0) },
            pivot_m: xform.w_axis.truncate(),
            rest_rot: Quat::IDENTITY,
        });
    }

    let rest_wrist_r_body = body0_inv.transform_point3(idle0[bone::WRIST_R].p);
    let rest_wrist_l_body = body0_inv.transform_point3(idle0[bone::WRIST_L].p);

    let (muzzle_p, iron_p, optic_p, tag_scale) = if weapon_id == "s0_ember" {
        (
            Vec3::new(0.0, 0.116, -0.808),
            Vec3::new(0.0, 0.2019, -0.050),
            Vec3::new(0.0, 0.172, -0.155),
            0.0269,
        )
    } else {
        (
            Vec3::new(0.0, 0.114, -0.791),
            Vec3::new(0.0, 0.2089, -0.050),
            Vec3::new(0.0, 0.168, -0.145),
            0.0265,
        )
    };

    let port_position = Vec3::new(0.043, 0.123, -0.204);
    let virtual_sockets: [(&str, Vec3); 16] = [
        ("weapon_body", Vec3::ZERO),
        ("receiver", Vec3::new(0.0, 0.110, -0.140)),
        ("top_cover", Vec3::new(0.0, 0.165, -0.140)),
        ("handguard", Vec3::new(0.0, 0.115, -0.450)),
        ("pistol_grip", Vec3::new(0.0, 0.010, -0.005)),
        ("muzzle_point", muzzle_p),
        ("slot_muzzle", muzzle_p),
        ("eject_port", port_position),
        ("sight_iron_aim", iron_p),
        ("slot_optic", optic_p),
        ("slot_underbarrel", Vec3::new(0.0, 0.071, -0.440)),
        ("slot_tactical_side", Vec3::new(0.031, 0.118, -0.510)),
        ("slot_mag", Vec3::new(0.0, 0.030, -0.200)),
        // Suppress external boxy `attach:mag_*` so Range-10's animated `inset` mag renders cleanly.
        ("s0_art_v3", Vec3::ZERO),
        ("hand_right_ik", rest_wrist_r_body),
        ("hand_left_ik", rest_wrist_l_body),
    ];
    for (name, pivot_m) in virtual_sockets {
        let bidx = bones.len();
        bone_by_name.insert(name.to_owned(), bidx);
        bones.push(BakedBone {
            name: name.to_owned(),
            parent: Some(0),
            pivot_m,
            rest_rot: Quat::IDENTITY,
        });
    }

    let baked = BakedGeoMesh {
        vertices,
        indices,
        bones,
        bone_by_name,
        units_per_meter: 1.0,
    };
    let motion = Arc::new(RangeMotionSet {
        arsenal: None,
        weapon_id: weapon_id.to_owned(),
        tag_scale,
        clips,
        rest_local_inv,
        rest_wrist_r_body,
        rest_wrist_l_body,
        visual_tip: muzzle_p,
        port_position,
        iron_sight_body: iron_p,
        optic_mount_body: optic_p,
    });

    Some(LoadedRangeWeapon {
        baked,
        texture,
        motion,
    })
}

/// Process-wide cache so 1P (`viewmodel_pass`) and 3P (`geo_gbuffer`) parse each
/// Range-10 bundle only once per run.
#[must_use]
pub fn load_range10_weapon(assets_root: &Path, weapon_id: &str) -> Option<LoadedRangeWeapon> {
    static CACHE: OnceLock<Mutex<HashMap<(String, String), Option<LoadedRangeWeapon>>>> =
        OnceLock::new();
    if !is_range10_weapon(weapon_id) {
        return None;
    }
    let key = (
        assets_root.to_string_lossy().into_owned(),
        weapon_id.to_owned(),
    );
    let map = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = map.lock()
        && let Some(hit) = guard.get(&key)
    {
        return hit.clone();
    }
    let loaded = arsenal::load(assets_root, weapon_id)
        .or_else(|| load_range10_uncached(assets_root, weapon_id));
    if let Ok(mut guard) = map.lock() {
        guard.insert(key, loaded.clone());
    }
    loaded
}

/// Anchor the count to the actual moving magazine (or the top feed on fixed magazines).
pub(crate) fn check_label(mesh: &BakedGeoMesh, matrices: &[Mat4]) -> Option<Vec3> {
    mesh.bone_by_name.get("arsenal20")?;
    let center = mesh.bones.get(*mesh.bone_by_name.get("slot_mag")?)?.pivot_m;
    Some(matrices.get(part::INSET)?.transform_point3(center) + Vec3::Y * 0.064)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vehicle::catalog::default_assets_root;

    #[test]
    fn cyclic_feed_keeps_both_wrists_and_mechanism_on_stage_changes() {
        use sector0_protocol::messages::*;
        let root = default_assets_root();
        for id in ["s0_m24", "s0_rift", "s0_taiga", "s0_nocturne"] {
            let m = load_range10_weapon(&root, id).unwrap().motion;
            for (clip, start) in [
                (RangeClip::ReloadEmpty, RELOAD_PHASE_CYCLIC_EMPTY_START),
                (RangeClip::ReloadTactical, RELOAD_PHASE_CYCLIC_START),
            ] {
                let pose = |reload, phase| {
                    m.live(
                        RangeEvalInput {
                            clip,
                            phase,
                            ..Default::default()
                        },
                        None,
                        Live {
                            reload,
                            ..Default::default()
                        },
                    )
                };
                let begin = pose(RELOAD_PHASE_CYCLIC_LOOP, 0.);
                for (stage, phase) in [
                    (start, 1.),
                    (RELOAD_PHASE_CYCLIC_LOOP, 1.),
                    (RELOAD_PHASE_CYCLIC_END, 0.),
                    (RELOAD_PHASE_CYCLIC_CANCEL, 0.),
                ] {
                    let edge = pose(stage, phase);
                    for i in [
                        bone::WRIST_R,
                        bone::WRIST_L,
                        RANGE_BONE_COUNT,
                        RANGE_BONE_COUNT + part::SLIDER,
                    ] {
                        assert!(
                            edge.joints[i].p.distance(begin.joints[i].p) < 0.001,
                            "{id} {stage} {i}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn arsenal20_all_items_have_live_motion_and_mesh() {
        let root = default_assets_root();
        for id in [
            "s0_pkm",
            "s0_m249",
            "s0_m240b",
            "s0_rpk74",
            "s0_m82",
            "s0_sv98",
            "s0_m24",
            "svds",
            "awm_338",
            "ak12_2023",
            "s0_ember",
            "s0_slate",
            "s0_ochre",
            "s0_cinder",
            "s0_dune",
            "m4a1_block2",
            "s0_rift",
            "s0_taiga",
            "s0_storm",
            "s0_nocturne",
            "glock17",
            "deagle_50",
        ] {
            let item = load_range10_weapon(&root, id).unwrap_or_else(|| panic!("missing {id}"));
            assert!(item.baked.bone_by_name.contains_key("arsenal20"), "{id}");
            assert!(item.baked.bones.len() <= MAX_WEAPON_BONES);
            assert!(item.baked.vertices.len() > 900);
            let motion = item.motion;
            let rest = motion.evaluate(RangeEvalInput::default());
            for clip in RangeClip::ALL {
                for phase in [0., 0.22, 0.5, 0.84, 1.] {
                    let p = motion.evaluate(RangeEvalInput {
                        clip,
                        phase,
                        ..Default::default()
                    });
                    assert!(p.bone_mats.iter().all(|m| m.is_finite()));
                    assert!(
                        p.joints
                            .iter()
                            .all(|j| j.p.is_finite() && j.q.is_normalized())
                    );
                }
            }
            let raised = motion.evaluate(RangeEvalInput {
                ads: 1.,
                ..Default::default()
            });
            let sight = raised
                .weapon_body_mat()
                .transform_point3(motion.iron_sight_body)
                - raised.eye_pos_1p();
            assert!(
                sight.truncate().length() < 0.001 && sight.z < 0.,
                "{id} {sight}"
            );
            assert!(rest.weapon_body_mat().is_finite());
        }
    }

    #[test]
    fn loads_both_range10_weapons_with_all_11_parts_10_clips_and_sockets() {
        let root = default_assets_root();
        for wid in ["ak12_2023", "s0_ember"] {
            let loaded = load_range10_weapon(&root, wid)
                .unwrap_or_else(|| panic!("Range-10 bundle must load for {wid}"));
            assert!(loaded.baked.vertices.len() > 8000, "{wid} verts");
            assert!(loaded.baked.indices.len() > 15000, "{wid} indices");
            assert_eq!(loaded.texture.dimensions(), (512, 272));
            assert_eq!(loaded.baked.units_per_meter, 1.0);
            assert!(loaded.baked.bones.len() <= MAX_WEAPON_BONES);
            for req in [
                "body",
                "inset",
                "slider",
                "pixel_round",
                "inset_colour",
                "muzzle_point",
                "slot_muzzle",
                "eject_port",
                "slot_optic",
                "sight_iron_aim",
                "s0_art_v3",
                "hand_right_ik",
                "hand_left_ik",
            ] {
                assert!(
                    loaded.baked.bone_by_name.contains_key(req),
                    "{wid} missing bone {req}"
                );
            }
            for clip in RangeClip::ALL {
                let c = loaded.motion.clip(clip);
                assert!(!c.frames.is_empty(), "{wid} empty clip {:?}", clip);
                let pose = loaded.motion.evaluate(RangeEvalInput {
                    clip,
                    phase: 0.5,
                    ..Default::default()
                });
                for m in &pose.bone_mats {
                    assert!(m.is_finite(), "{wid} non-finite mat in {:?}", clip);
                }
            }
        }
    }

    #[test]
    fn idle_frame_zero_is_identity_and_fire_moves_only_slider() {
        let root = default_assets_root();
        for wid in ["ak12_2023", "s0_ember"] {
            let loaded = load_range10_weapon(&root, wid).expect("load");
            let idle = loaded.motion.evaluate(RangeEvalInput::default());
            for pi in 0..RANGE_PART_COUNT {
                let diff = (idle.bone_mats[pi] - Mat4::IDENTITY).to_cols_array();
                let max_err = diff.iter().map(|v| v.abs()).fold(0.0_f32, f32::max);
                assert!(max_err < 1e-4, "{wid} part {pi} rest err {max_err}");
            }
            // Peak fire pulse (~frame 2 / 9 ≈ 0.222) must move ONLY slider relative to body.
            let fired = loaded.motion.evaluate(RangeEvalInput {
                fire_pulse: 2.0 / 9.0,
                ..Default::default()
            });
            let body_dp = (fired.joints[RANGE_BONE_COUNT + part::BODY].p
                - idle.joints[RANGE_BONE_COUNT + part::BODY].p)
                .length();
            let slider_dp = (fired.joints[RANGE_BONE_COUNT + part::SLIDER].p
                - idle.joints[RANGE_BONE_COUNT + part::SLIDER].p)
                .length();
            assert!(body_dp < 1e-5, "{wid} fire must NOT kick body: {body_dp}");
            assert!(
                slider_dp > 0.035 && slider_dp < 0.08,
                "{wid} fire must stroke slider ~5cm, got {slider_dp}"
            );
        }
    }
}
