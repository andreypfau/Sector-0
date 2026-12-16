pub(super) mod assist;
mod contact;
mod front;
mod props;
pub(super) mod wrap;
use super::{avatar, peer::Pose, pose};
use crate::infantry::anim::{
    ActiveWeaponClip, WeaponAnimPlayback, WeaponAnimSet, parse_weapon_animation_json,
};
use glam::{Mat4, Quat, Vec3};
use sector0_medical::body_pose::Winding;
use sector0_medical::{BodyZone, MedItemKind, body_pose::TreatmentMotion};
use std::path::Path;
#[derive(Clone, Copy, Debug)]
pub(super) struct Action {
    pub motion: TreatmentMotion,
    pub(super) duration: f32,
    pub(super) steps: u8,
}

pub(super) fn crouch_rate(action: Option<Action>) -> f32 {
    if action.is_some() {
        sector0_medical::body_pose::TREATMENT_CROUCH_RATE
    } else {
        15.
    }
}

#[cfg(test)]
const KINDS: [MedItemKind; 10] = {
    use MedItemKind::*;
    [
        FieldPlaster,
        AsepticBandage,
        TourniquetCat,
        AluSplint,
        IfakMedkit,
        CmsKit,
        AnalginBlister,
        CharcoalBlister,
        AdrenalineSyringe,
        MorphineSyringe,
    ]
};

pub(super) fn item_id(kind: MedItemKind) -> &'static str {
    use MedItemKind::*;
    match kind {
        FieldPlaster => "field_plaster",
        AsepticBandage => "aseptic_bandage",
        TourniquetCat => "tourniquet_cat",
        AluSplint => "alu_splint",
        IfakMedkit => "ifak_medkit",
        CmsKit => "cms_kit",
        AnalginBlister => "analgin_blister",
        CharcoalBlister => "charcoal_blister",
        AdrenalineSyringe => "adrenaline_syringe",
        MorphineSyringe => "morphine_syringe",
    }
}

pub(super) fn load_clips(dir: &Path, id: &str) -> WeaponAnimSet {
    let mut set = std::fs::read_to_string(dir.join(format!("{id}.animation.json")))
        .ok()
        .and_then(|s| parse_weapon_animation_json(&s))
        .unwrap_or_default();
    match id {
        "ifak_medkit" => {
            // Keep the zip at the end of its opening track while the pouch is open.
            let open = set.clips.get("animation.ifak_medkit.open_pouch");
            let zip = open.and_then(|clip| clip.bones.get("zipper_tab")).cloned();
            let pad = open
                .and_then(|clip| clip.bones.get("gauze_pad"))
                .and_then(|track| track.position.last())
                .map(|k| k.value)
                .unwrap_or_default();
            if let Some(work) = set.clips.get_mut("animation.ifak_medkit.dab_loop") {
                if let Some(mut track) = zip {
                    for keys in [&mut track.position, &mut track.rotation] {
                        if let Some(mut end) = keys.last().cloned() {
                            end.time_s = 0.;
                            *keys = vec![end];
                        }
                    }
                    work.bones.insert("zipper_tab".into(), track);
                }
                finish_track(work, "gauze_pad", pad);
            }
        }
        "cms_kit" => {
            if let Some(clip) = set.clips.get_mut("animation.cms_kit.forceps_grip") {
                for part in ["forceps_l", "forceps_r"] {
                    finish_track(clip, part, Vec3::ZERO);
                }
            }
            if let Some(clip) = set.clips.get_mut("animation.cms_kit.staple_click") {
                for part in ["stapler_body", "stapler_lever"] {
                    finish_track(clip, part, Vec3::ZERO);
                }
            }
        }
        _ => {}
    }
    set
}

/// Preserve the authored middle of an interaction. Its first and last
/// samples must meet the open kit, including in a one-step hold.
fn finish_track(clip: &mut crate::infantry::anim::WeaponAnimClip, part: &str, rest: Vec3) {
    use crate::infantry::anim::AnimKeyframe;
    let Some(track) = clip.bones.get_mut(part) else {
        return;
    };
    let end = clip.length_s;
    for (keys, value) in [
        (&mut track.position, rest),
        (&mut track.rotation, Vec3::ZERO),
    ] {
        let Some(first) = keys.first() else { continue };
        let gap = (end * 0.25).min(0.13);
        let start = if first.value.abs_diff_eq(value, 0.001) {
            0.
        } else {
            gap
        };
        let finish = if keys
            .last()
            .is_some_and(|k| k.value.abs_diff_eq(value, 0.001))
        {
            end
        } else {
            end - gap
        };
        let duration = keys.last().map_or(end, |k| k.time_s).max(0.001);
        for k in keys.iter_mut() {
            k.time_s = start + k.time_s * (finish - start) / duration;
        }
        if start > 0. {
            keys.insert(
                0,
                AnimKeyframe {
                    time_s: 0.,
                    value,
                    smooth: true,
                },
            );
        }
        if finish < end {
            keys.push(AnimKeyframe {
                time_s: end,
                value,
                smooth: true,
            });
        }
    }
}

/// Probe the loaded cells in the swept space in front of the chest. Keep
/// world coordinates in f64 until the small relative offset is known.
pub(super) fn body_space(
    feet: glam::DVec3,
    yaw: f32,
    terrain: Option<(
        &mcrs_minecraft_client_world::column_store::ColumnStore,
        &mcrs_minecraft_block::definition::Blocks,
    )>,
    treating: bool,
) -> (f32, BodySpace) {
    let Some((columns, blocks)) = terrain else {
        return (0., BodySpace::default());
    };
    use mcrs_minecraft_volume::BlockVolume;
    use mcrs_voxel::BlockPos;
    let solid = |x, y, z| {
        columns.block(BlockPos::new(x, y, z)).is_ok_and(|id| {
            let shapes = blocks.shape(blocks.state(id).collision_shape);
            sector0_medical::body_pose::above_support(feet.y, y, shapes.iter().map(|b| b.max.y))
        })
    };
    let wall = if treating {
        front_obstruction(feet, yaw, solid)
    } else {
        0.
    };
    (wall, BodySpace::sample(feet, yaw, solid))
}

use sector0_medical::body_pose::{BodySpace, front_obstruction};

pub(super) fn for_entity(
    world: &crate::protocol_bridge::Sector0ClientWorldState,
    id: u32,
    at: i64,
) -> Option<Action> {
    let state = world.sample_medical_pose(id, at)?;
    let item = MedItemKind::from_item_id(state.item_id)?;
    let zone = *BodyZone::ALL.get(state.zone as usize)?;
    Some(Action {
        motion: TreatmentMotion {
            item,
            zone,
            progress: state.progress_01,
            weight: state.weight_01,
            other: state.target_kind != 0,
        },
        duration: state.duration_ticks as f32 * 0.05,
        steps: state.steps,
    })
}

pub(super) fn dressings(
    world: &crate::protocol_bridge::Sector0ClientWorldState,
    id: u32,
) -> [u8; 7] {
    if let Some(detail) = world.player_medical_detailed.get(&id) {
        return std::array::from_fn(|i| {
            let mut mask = detail.zones[i].dressings_mask;
            if detail.zones[i]
                .wounds
                .iter()
                .any(|w| w.kind == sector0_medical::WoundKind::LodgedShrapnel as u8)
            {
                mask |= SHRAPNEL_BIT;
            }
            mask
        });
    }
    world
        .peer_medical_visuals
        .get(&id)
        .map_or([0; 7], |s| s.zone_dressings)
}

const ROLL_CORE: Vec3 = Vec3::new(0., 1.38 / 24., 0.);
impl Action {
    fn grip_fraction(self, tool_right: bool) -> f32 {
        if self.motion.item == MedItemKind::AsepticBandage
            && !self.motion.other
            && matches!(self.motion.zone, BodyZone::LeftLeg | BodyZone::RightLeg)
        {
            let at = Winding::at(self.motion.zone, Winding::progress(self.motion.progress));
            // Move across both palms before releasing the first one. Keep
            // this continuous when the discrete tool hand changes sides.
            0.5 + 0.5 * (at.corner.x * std::f32::consts::FRAC_PI_2).sin()
        } else if tool_right {
            1.
        } else {
            0.
        }
    }

    fn own_wrap(self) -> bool {
        !self.motion.other
            && self.motion.item == MedItemKind::AsepticBandage
            && matches!(
                self.motion.zone,
                BodyZone::LeftArm | BodyZone::RightArm | BodyZone::LeftLeg | BodyZone::RightLeg
            )
    }

    /// The local elbow changes the wrist basis. Place the core against the
    /// eye-facing rim of that same palm instead of the centre of its far face.
    pub(super) fn eye_prop(
        self,
        body: &avatar::Palette,
        p: Pose,
        slim: bool,
        mut prop: Mat4,
    ) -> Mat4 {
        if !self.own_wrap() {
            return prop;
        }
        let sample = self.motion.sample(p.crouch, p.prone, slim);
        let pass = self.grip_fraction(sample.tool_right);
        let stance = -0.35 * p.crouch - 1.20 * p.prone;
        let drop = if self.raised_wrap() { 0.025 } else { 0.28 };
        let eye = Vec3::Y * (1.62 + stance - drop * (1. + stance).clamp(0., 1.))
            - self.eye_offset(p, slim);
        let grip = |hand: Mat4| {
            let view = hand.inverse().transform_point3(eye);
            let edge = Vec3::new(view.x, 0., view.z);
            let radius = if slim { 0.094 } else { 0.12 };
            let rim = edge * radius / (edge.length_squared() + 0.014).sqrt();
            hand.transform_point3(rim - Vec3::Y * 0.042)
        };
        let center = grip(body[10]).lerp(grip(body[7]), pass);
        let delta = center - prop.transform_point3(ROLL_CORE);
        prop.w_axis += (delta * sample.blend).extend(0.);
        prop
    }

    /// Pivot the whole close-up around the raised knee. Looking straight
    /// down the shin hides the far side of the wrap behind the thigh.
    pub(super) fn present_knee(
        self,
        body: &mut avatar::Palette,
        prop: &mut Mat4,
        p: Pose,
        slim: bool,
    ) {
        if !self.motion.presents_leg() {
            return;
        }
        let (index, side) = if self.motion.zone == BodyZone::LeftLeg {
            (15, -1.)
        } else {
            (12, 1.)
        };
        let w = self.motion.sample(p.crouch, p.prone, slim).blend * (1. - p.prone);
        let pivot = body[index].w_axis.truncate();
        let rot = Quat::from_rotation_x(0.65 * w) * Quat::from_rotation_z(0.33 * w * side);
        let shift = if matches!(
            self.motion.item,
            MedItemKind::TourniquetCat | MedItemKind::AluSplint
        ) {
            Vec3::new(-side * 0.095, 0.125, -0.022)
        } else {
            Vec3::new(-side * 0.095, -0.05, 0.12)
        } * w;
        let local = Mat4::from_rotation_translation(rot, pivot + shift - rot * pivot);
        *prop = local * *prop;
        for frame in body.iter_mut() {
            *frame = local * *frame;
        }
    }

    pub(super) fn roll(self, prop: Mat4) -> Option<(usize, Vec3, f32)> {
        if !self.own_wrap() {
            return None;
        }
        let progress = Winding::progress(self.motion.progress);
        let weight = (progress.min(1. - progress) * 18.).clamp(0., 1.) * self.motion.weight;
        (weight > 0.).then(|| {
            (
                usize::from(self.motion.zone.wire_index()),
                prop.transform_point3(ROLL_CORE),
                weight,
            )
        })
    }

    pub fn id(self) -> &'static str {
        item_id(self.motion.item)
    }
    pub fn clip(self) -> WeaponAnimPlayback {
        use MedItemKind::*;
        let total = self.duration.max(0.01);
        let elapsed = self.motion.progress.clamp(0., 1.) * total;
        // Reserve the end of the authoritative hold for putting the kit
        // away. Play the actual lid/flap track backwards, without adding
        // server ticks or dropping any of the middle interactions.
        let opening = match self.motion.item {
            IfakMedkit => 0.5,
            CmsKit => 0.55,
            _ => 0.,
        };
        let t = if opening > 0. && elapsed >= opening {
            let close = (0.32_f32).min((total - opening) * 0.4);
            let work_end = total - close;
            if elapsed >= work_end {
                opening * ((total - elapsed) / close.max(0.001)).clamp(0., 0.99999)
            } else {
                opening + (elapsed - opening) * (total - opening) / (work_end - opening).max(0.001)
            }
        } else {
            elapsed
        };
        let repeat = |start: f32, period: f32| ((t - start).max(0.) % period).min(period);
        let (key, seconds) = match self.motion.item {
            FieldPlaster if t < 0.55 => ("animation.field_plaster.peel_open", t),
            FieldPlaster => ("animation.field_plaster.press_apply", (t - 0.55).min(0.65)),
            // Draw the bare roll in its rest pose. Keep the existing 13-tick lead-in.
            AsepticBandage => ("animation.aseptic_bandage.unwrap_step", repeat(0.65, 0.6)),
            TourniquetCat if t < 0.6 => ("animation.tourniquet_cat.deploy_loop", t),
            TourniquetCat if t < total - 0.45 => {
                ("animation.tourniquet_cat.twist_turn", repeat(0.6, 0.65))
            }
            TourniquetCat => (
                "animation.tourniquet_cat.lock_clip",
                (t - total + 0.45).clamp(0., 0.45),
            ),
            AluSplint if t < 0.6 => ("animation.alu_splint.unfold", t),
            AluSplint if t < 1.15 => ("animation.alu_splint.fasten_strap_1", t - 0.6),
            AluSplint if t < 1.7 || self.steps <= 2 => {
                ("animation.alu_splint.fasten_strap_2", (t - 1.15).min(0.55))
            }
            AluSplint => ("animation.alu_splint.fasten_strap_3", (t - 1.7).min(0.55)),
            IfakMedkit if t < 0.5 => ("animation.ifak_medkit.open_pouch", t),
            IfakMedkit => ("animation.ifak_medkit.dab_loop", repeat(0.5, 0.9)),
            CmsKit if t < 0.55 => ("animation.cms_kit.open_case", t),
            // The server can skip the middle clip. Duration alone is ambiguous
            // at 26 ticks, when the two layouts have 1 and 3 actions.
            CmsKit if (total * 20.).round() as u16 == 11 + 5 * u16::from(self.steps) => {
                ("animation.cms_kit.staple_click", repeat(0.55, 0.25))
            }
            CmsKit if t < 1.3 || self.steps == 1 => {
                ("animation.cms_kit.forceps_grip", (t - 0.55).min(0.75))
            }
            CmsKit => ("animation.cms_kit.staple_click", repeat(1.3, 0.25)),
            AnalginBlister if t < 0.55 => ("animation.analgin_blister.pop_cells", t),
            AnalginBlister => (
                "animation.analgin_blister.swallow_hand",
                (t - 0.55).min(1.2),
            ),
            CharcoalBlister if t < 0.55 => ("animation.charcoal_blister.pop_cells", t),
            CharcoalBlister => (
                "animation.charcoal_blister.swallow_hand",
                (t - 0.55).min(1.2),
            ),
            // Play full authored dial_dose (1.0s) + uncap_inject (1.9s) = 2.9s scaled smoothly
            // onto the 20%-faster authoritative duration (2.30s = 46 ticks) without truncation.
            AdrenalineSyringe => {
                let st = self.motion.progress.clamp(0., 1.) * 2.9;
                if st < 1. {
                    ("animation.adrenaline_syringe.dial_dose", st)
                } else {
                    (
                        "animation.adrenaline_syringe.uncap_inject",
                        (st - 1.).min(1.9),
                    )
                }
            }
            MorphineSyringe => {
                let st = self.motion.progress.clamp(0., 1.) * 2.9;
                if st < 1. {
                    ("animation.morphine_syringe.dial_dose", st)
                } else {
                    (
                        "animation.morphine_syringe.uncap_inject",
                        (st - 1.).min(1.9),
                    )
                }
            }
        };
        WeaponAnimPlayback {
            clip: ActiveWeaponClip::Use(key),
            time_s: seconds,
            ..Default::default()
        }
    }

    fn raised_wrap(self) -> bool {
        self.motion.presents_arm()
    }

    pub fn eye_offset(self, p: Pose, slim: bool) -> Vec3 {
        let blend = self.motion.sample(p.crouch, p.prone, slim).blend;
        if self.motion.other {
            return Vec3::Z * 0.39 * (1. - blend);
        }
        // Move the entire close-up, including the prop and cloth, along
        // the eye ray. Keep the world rig and its shadow at their feet.
        let working = if self.motion.item.is_blister() {
            Vec3::new(0., -0.18, -0.23)
        } else if self.raised_wrap() {
            Vec3::new(0., -0.14, if self.own_wrap() { -0.102 } else { -0.305 })
                - self.motion.sleeve_offset(p.prone, p.treatment_wall)
        } else {
            Vec3::Z * 0.045
        };
        (Vec3::Z * 0.39).lerp(working, blend) + Vec3::Z * 0.36 * p.prone
    }

    /// During a deep bend the eye ray would see the upper back before the knee.
    /// Keep the chest behind the near plane in the local eye pass only. The
    /// authoritative wrists, knees, prop, shadow and observer never move here.
    pub fn fit_to_eye(self, body: &mut avatar::Palette, p: Pose) {
        if self.motion.central_dressing() {
            return self.fit_front(body, p);
        }
        let w = self.motion.sample(p.crouch, p.prone, false).blend;
        let sleeve = self.motion.sleeve_offset(p.prone, p.treatment_wall);
        self.blister_eye(body, w * (1. - p.prone));
        let old_pelvis_z = body[4].w_axis.z;
        for ring in &mut body[2..5] {
            // Account for the rotated outer skin (plus vest bulk margin), not just its centre.
            // A corner of the chest can otherwise cross the bottom of the view.
            let clearance = if self.raised_wrap() || self.motion.item.is_blister() {
                0.35 + sleeve.z + ring.x_axis.z.abs() * 0.266 + ring.z_axis.z.abs() * 0.141
            } else {
                0.174
            };
            ring.w_axis.z += (clearance - ring.w_axis.z).max(0.) * w;
        }
        // Keep hips & legs physically attached to the shifted pelvis during arm/blister
        // close-ups so looking down never tears the torso apart from the legs!
        // Leg treatments (`presents_leg`) deliberately leave the raised knee in front of the chest.
        if self.raised_wrap() || self.motion.item.is_blister() {
            let pelvis_dz = body[4].w_axis.z - old_pelvis_z;
            for leg_joint in &mut body[11..17] {
                leg_joint.w_axis.z += pelvis_dz;
            }
        }
        for i in [5, 8] {
            let original = body[i].w_axis.truncate();
            let diff = (0.051 + sleeve.z - original.z).max(0.) * w;
            let root = original + Vec3::new(0., -0.09 * diff, diff);
            let side = if i == 5 { 1. } else { -1. };
            let mut wrist = body[i + 2].w_axis.truncate();
            if matches!(
                self.motion.item,
                MedItemKind::TourniquetCat | MedItemKind::AluSplint
            ) && self.motion.presents_leg()
                && (i == 5) == (self.motion.zone == BodyZone::LeftLeg)
            {
                // In the knee close-up, the inner edge of the palm can mask
                // the entire small prop. Expose that edge before solving IK.
                let pull = if self.motion.item == MedItemKind::AluSplint {
                    0.062
                } else {
                    0.041
                };
                wrist += Vec3::new(side * pull, -0.024, 0.022)
                    * (w * (1. - p.prone) * (1. - p.treatment_wall));
            }
            let pole = root
                + if self.motion.presents_leg() {
                    Vec3::new(side * 1.52, -0.36, -0.38)
                } else {
                    Vec3::new(side * 0.52, -1., 0.18)
                };
            let mid =
                crate::render::viewmodel_pass::solve_two_bone_ik(root, wrist, pole, 0.375, 0.375);
            // Keep the presented arm in its winding plane. The working
            // elbow opens toward the nearest side of the image, so that
            // the square shoulder cap exits below the near field.
            let wrap = self.own_wrap() && self.raised_wrap();
            let original_mid = body[i + 1].w_axis.truncate();
            let mid = if wrap {
                if (i == 5) == (self.motion.zone == BodyZone::LeftArm) {
                    let toward = Vec3::new(side * 0.91, -0.26, 0.87).normalize();
                    let plane = original_mid - wrist;
                    let ray = plane.normalize_or(toward).lerp(toward, w * 0.73);
                    wrist + ray.normalize_or(toward) * 0.375
                } else {
                    original_mid
                }
            } else {
                original_mid.lerp(mid, w)
            };
            if p.aid.is_some() {
                // In the close-up the shoulder can be more than two bone
                // lengths from the patient. Fit from the fixed wrist back
                // toward the camera instead of stretching the forearm.
                let lower = (mid - wrist).normalize_or(Vec3::Y);
                let low = w * ((1.05 - wrist.y) / 0.49).clamp(0., 1.);
                let lower = lower
                    .lerp(Vec3::new(side * 0.68, 0.16, 0.76), low)
                    .normalize_or(lower);
                let elbow = wrist + lower * 0.375;
                let upper = (root - elbow).normalize_or(lower);
                let shoulder = elbow
                    + upper
                        .lerp(Vec3::new(side * 0.26, -0.23, 0.94), low)
                        .normalize_or(upper)
                        * 0.375;
                body[i..i + 3].copy_from_slice(&avatar::limb(shoulder, elbow, wrist));
                continue;
            }
            // The first-person shoulder must leave the image through its
            // lower edge. Pivot the upper arm around the solved elbow,
            // keeping both the hand contact and rigid segment length.
            // Screen-space offsets can put the wrist outside the reach of
            // the fitted root. Reconstruct from the contact backwards so
            // neither interpolation nor the IK reach cap scales a forearm.
            let mid = wrist + (mid - wrist).normalize_or(Vec3::Y) * 0.375;
            let root = if self.raised_wrap() || self.motion.item.is_blister() {
                let outward = if i == 5 { 1. } else { -1. };
                let toward = if wrap {
                    Vec3::new(outward * 0.10, -0.51, 1.0)
                } else {
                    Vec3::new(outward * 0.32, -0.56, 0.86)
                };
                let direction = (root - mid)
                    .normalize_or(Vec3::Y)
                    .lerp(toward.normalize(), w);
                mid + direction.normalize_or(Vec3::Z) * 0.375
            } else {
                mid + (root - mid).normalize_or(Vec3::Y) * 0.375
            };
            body[i..i + 3].copy_from_slice(&avatar::limb(root, mid, wrist));
        }
    }

    pub fn solve(self, mut p: Pose, slim: bool) -> (avatar::Palette, Mat4) {
        p.free_hand = None;
        let space = std::mem::take(&mut p.space);
        let mut body = pose::unarmed(p, slim);
        let tool_right = self
            .motion
            .apply_to(&mut body, p.crouch, p.prone, slim, p.treatment_wall);
        self.work_hands(&mut body, p, slim);
        if let Some(face) = p.aid {
            self.motion.reach_moving_patient(
                &mut body,
                face,
                self.motion.sample(p.crouch, p.prone, slim).blend,
                p.aid_step,
            );
        }
        space.constrain(&mut body, p.prone);
        let pass = self.grip_fraction(tool_right);
        let direction = 2. * pass - 1.;
        let accent = self.motion.gesture() * self.motion.weight.clamp(0., 1.);
        let rotation = Quat::from_rotation_y(direction * (0.94 + 0.15 * accent))
            * Quat::from_rotation_x(-0.2 + 0.18 * accent)
            * Quat::from_rotation_z(direction * 0.16 * accent);
        let prop = if self.motion.item == MedItemKind::AsepticBandage {
            let grip = |i: usize| {
                let wrist = body[i].w_axis.truncate();
                let forward = (wrist - body[i - 1].w_axis.truncate()).normalize_or(Vec3::NEG_Y);
                wrist + forward * 0.043
            };
            grip(10).lerp(grip(7), pass) - rotation * ROLL_CORE
        } else {
            let hand = body[if tool_right { 7 } else { 10 }].w_axis.truncate();
            hand + Vec3::new(-direction * 0.068, 0.064, -0.058)
        };
        (body, Mat4::from_rotation_translation(rotation, prop))
    }
}

use sector0_medical::{
    DRESS_BANDAGE, DRESS_PLASTER, DRESS_SPLINT, DRESS_TAMPONADE, DRESS_TOURNIQUET,
};

const WRAP: &str = wrap::KEY;
const BODY_WRAP: &str = "dressing:applied_bandage_wrap";
fn bandage(zone: usize) -> &'static str {
    if zone >= 3 { WRAP } else { BODY_WRAP }
}
const STRAP: &str = "dressing:applied_tourniquet";
const PATCH: &str = "dressing:applied_plaster";
const SPLINT: &str = "dressing:applied_splint";
const PAD: &str = "dressing:applied_tamponade_pad";
const SHRAPNEL: &str = "dressing:wound_shrapnel_shard";
const SHRAPNEL_BIT: u8 = 1 << 6;

pub(super) fn visit_layers(p: Pose, mut show: impl FnMut(usize, &'static str, f32)) {
    for (zone, mask) in p.dressings.iter().copied().enumerate() {
        for (flag, key) in [
            (DRESS_BANDAGE, bandage(zone)),
            (DRESS_PLASTER, PATCH),
            (DRESS_TOURNIQUET, STRAP),
            (DRESS_SPLINT, SPLINT),
            (DRESS_TAMPONADE, PAD),
            (SHRAPNEL_BIT, SHRAPNEL),
        ] {
            if mask & flag != 0 {
                show(zone, key, 1.);
            }
        }
    }
    if let Some(action) = p.treatment {
        let motion = action.motion;
        let zone = usize::from(motion.zone.wire_index());
        if let Some((flag, key, w)) = action.transfer_layer()
            && w > 0.001
            && p.dressings.get(zone).is_some_and(|mask| mask & flag == 0)
        {
            show(zone, key, w);
        }
        if !motion.other
            && motion.item == MedItemKind::AsepticBandage
            && p.dressings
                .get(zone)
                .is_some_and(|mask| mask & DRESS_BANDAGE == 0)
        {
            let w = Winding::progress(motion.progress) * motion.weight;
            if w > 0.001 {
                show(zone, bandage(zone), w);
            }
        }
    }
}

/// Project the layer along the lower segment instead of using the elbow's
/// halfway orientation. Its top follows the wrist as the joint bends.
pub(super) fn layer_frame(
    body: &avatar::Palette,
    zone: usize,
    key: &str,
    w: f32,
    slim: bool,
) -> Mat4 {
    if let Some(face) = front::surface(body, zone) {
        if key == PATCH {
            let x = if zone == 0 { 0.094 } else { 0. };
            return face
                * Mat4::from_rotation_translation(
                    Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2),
                    Vec3::new(x, 0., -0.004),
                );
        }
        if key == SHRAPNEL {
            let x = if zone == 0 { -0.062 } else { 0.045 };
            return face
                * Mat4::from_rotation_translation(
                    Quat::from_rotation_x(0.45) * Quat::from_rotation_z(0.28),
                    Vec3::new(x, -0.02, -0.008),
                );
        }
        if key == BODY_WRAP {
            let depth = if zone == 0 { 4.5 / 16. } else { 2.25 / 16. };
            let width = if zone == 0 { 4.5 / 16. } else { 4.25 / 16. };
            let height = 0.235 * w;
            return face
                * Mat4::from_translation(Vec3::new(0., -height * 0.5, depth))
                * Mat4::from_scale(Vec3::new(
                    (width + 0.006) * 16. / 2.18,
                    height * 16. / 4.8,
                    (depth + 0.006) * 16. / 2.18,
                ));
        }
    }
    let (a, b) = match zone {
        0 => (0, 1),
        1 => (2, 3),
        2 => (3, 4),
        3 => (9, 10),
        4 => (6, 7),
        5 => (15, 16),
        _ => (12, 13),
    };
    let start = body[a].w_axis.truncate();
    let end = body[b].w_axis.truncate();
    let segment = (end - start).try_normalize().unwrap_or(Vec3::NEG_Y);
    let align = Quat::from_rotation_arc(Vec3::NEG_Y, segment);
    let center = start.lerp(end, if key == STRAP { 0.25 } else { 0.52 });
    let width = if zone <= 2 {
        1.97
    } else if (zone == 3 || zone == 4) && slim {
        0.82
    } else {
        1.
    };
    let depth = if zone == 0 { 1.97 } else { 1. };
    if matches!(key, STRAP | SPLINT | PATCH | SHRAPNEL) && zone >= 3 {
        // The overlay follows the same square skin frame as the moving item.
        let side = if zone == 3 || zone == 5 { 1. } else { -1. };
        let aim = if zone >= 5 {
            Vec3::new(side * 0.52, 0., -1.)
        } else {
            Vec3::new(side, 0.92, 0.57)
        };
        let normal = (aim - segment * aim.dot(segment)).normalize_or(Vec3::NEG_Z);
        let x = (body[a].x_axis + body[b].x_axis).truncate();
        let x = (x - segment * x.dot(segment)).normalize_or(Vec3::X);
        let z = segment.cross(x).normalize_or(Vec3::Z);
        let face = if zone >= 5 {
            -z
        } else if normal.dot(x).abs() > normal.dot(z).abs() {
            x * normal.dot(x).signum()
        } else {
            z * normal.dot(z).signum()
        };
        let at = start.lerp(
            end,
            if key == STRAP {
                0.25
            } else if key == SPLINT {
                0.48
            } else if key == SHRAPNEL {
                0.42
            } else {
                0.52
            },
        );
        let radial = if (zone == 3 || zone == 4) && slim && face.dot(x).abs() > 0.7 {
            0.112
        } else {
            0.143
        };
        let turn = |x: Vec3, y: Vec3, z: Vec3| Quat::from_mat3(&glam::Mat3::from_cols(x, y, z));
        let height = w.clamp(0., 1.);
        if key == STRAP {
            let rot = turn(segment.cross(face), -segment, -face);
            let span = if face.dot(x).abs() > 0.7 {
                Vec3::new(1.055, height, width * 1.055)
            } else {
                Vec3::new(width * 1.055, height, 1.055)
            };
            return Mat4::from_scale_rotation_translation(
                span,
                rot,
                at + segment * 0.0375 * height,
            );
        }
        if key == SPLINT {
            let rot = turn(face, -segment, segment.cross(face));
            return Mat4::from_scale_rotation_translation(
                Vec3::new(0.94, 0.84 * height, 0.91),
                rot,
                at + face * (radial + 0.019) + segment * 0.19687 * height,
            );
        }
        if key == SHRAPNEL {
            let rot = turn(face.cross(segment), face, segment)
                * Quat::from_rotation_x(-0.55)
                * Quat::from_rotation_z(0.32);
            return Mat4::from_scale_rotation_translation(
                Vec3::splat(height.max(0.5)),
                rot,
                at + face * (radial - 0.006),
            );
        }
        let rot = turn(face.cross(segment), face, segment);
        return Mat4::from_scale_rotation_translation(
            Vec3::new(height, 1., height),
            rot,
            at + face * (radial + 0.002),
        );
    }
    let (scale, offset, rotation) = match key {
        BODY_WRAP => (
            Vec3::new(width, 0.87 * w, depth),
            Vec3::Y * (-0.129),
            Quat::IDENTITY,
        ),
        STRAP => (
            Vec3::new(width, 1., depth),
            Vec3::Y * (-0.038),
            Quat::IDENTITY,
        ),
        SPLINT => (
            Vec3::splat(0.9),
            Vec3::new(0., -0.21, -0.15),
            Quat::IDENTITY,
        ),
        PATCH => (
            Vec3::ONE,
            Vec3::new(0., 0., -0.147 * depth),
            Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2),
        ),
        _ => (
            Vec3::ONE,
            Vec3::new(0., -0.12, -0.15 * depth),
            Quat::IDENTITY,
        ),
    };
    Mat4::from_scale_rotation_translation(scale, align * rotation, center + align * offset)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn deployed_layers_replace_one_prop_and_cancel_cleanly() {
        for (item, zone, flag, key) in [
            (
                MedItemKind::TourniquetCat,
                BodyZone::RightLeg,
                DRESS_TOURNIQUET,
                STRAP,
            ),
            (
                MedItemKind::AluSplint,
                BodyZone::LeftLeg,
                DRESS_SPLINT,
                SPLINT,
            ),
            (
                MedItemKind::FieldPlaster,
                BodyZone::RightArm,
                DRESS_PLASTER,
                PATCH,
            ),
        ] {
            let (mesh, set) = material(item);
            let mut action = Action {
                motion: TreatmentMotion {
                    item,
                    zone,
                    progress: 0.93,
                    weight: 1.,
                    other: false,
                },
                duration: 3.,
                steps: 3,
            };
            let mut pose = Pose {
                treatment: Some(action),
                ..Default::default()
            };
            let mut found = Vec::new();
            visit_layers(pose, |z, k, w| found.push((z, k, w)));
            let z = zone.wire_index() as usize;
            assert_eq!(found, vec![(z, key, 1.)]);
            pose.dressings[z] = flag;
            found.clear();
            visit_layers(pose, |z, k, w| found.push((z, k, w)));
            assert_eq!(found, vec![(z, key, 1.)]);
            let (body, prop) = action.solve(pose, false);
            let mut bones =
                crate::infantry::anim::evaluate_weapon_bones(&mesh, &set, action.clip());
            let grip = action.held_prop(&body, false, prop, &mesh, &bones);
            action.held_detail(&body, grip, &mesh, &mut bones);
            assert!(mesh.vertices.iter().all(|v| {
                bones[v.bone_idx as usize]
                    .transform_point3(v.pos.into())
                    .length()
                    < 0.0001
            }));
            action.motion.weight = 0.;
            pose.treatment = Some(action);
            pose.dressings[z] = 0;
            visit_layers(pose, |_, _, _| {
                panic!("interrupted preview must release the layer")
            });
        }
    }

    #[test]
    fn small_parts_touch_the_palm_during_the_close_up() {
        for (item, zone, name, phases) in [
            (
                MedItemKind::CmsKit,
                BodyZone::Stomach,
                "forceps_l",
                [0.385, 0.41, 0.435],
            ),
            (
                MedItemKind::CmsKit,
                BodyZone::Stomach,
                "stapler_body",
                [0.62, 0.65, 0.70],
            ),
            (
                MedItemKind::FieldPlaster,
                BodyZone::RightArm,
                "pad_body",
                [0.13, 0.26, 0.32],
            ),
            (
                MedItemKind::IfakMedkit,
                BodyZone::Stomach,
                "gauze_pad",
                [0.48, 0.54, 0.65],
            ),
        ] {
            let (mesh, set) = material(item);
            let idx = mesh.bone_by_name[name];
            for progress in phases {
                let a = Action {
                    motion: TreatmentMotion {
                        item,
                        zone,
                        progress,
                        weight: 1.,
                        other: false,
                    },
                    duration: if item == MedItemKind::FieldPlaster {
                        1.20
                    } else {
                        2.55
                    },
                    steps: 6,
                };
                for first in [true, false] {
                    let p = Pose::default();
                    let (mut body, root) = a.solve(p, false);
                    if first {
                        a.fit_to_eye(&mut body, p);
                    }
                    let mut bones =
                        crate::infantry::anim::evaluate_weapon_bones(&mesh, &set, a.clip());
                    let prop = a.held_prop(&body, false, root, &mesh, &bones);
                    a.held_detail(&body, prop, &mesh, &mut bones);
                    let local = body[10].inverse() * prop * bones[idx];
                    // Test the visible part against the square palm end, not a
                    // sphere centred on the wrist (which can miss a floating tool).
                    let gap = mesh
                        .vertices
                        .iter()
                        .filter(|v| v.bone_idx as usize == idx)
                        .map(|v| {
                            let q = local.transform_point3(v.pos.into());
                            q.distance(q.clamp(
                                Vec3::new(-0.129, -0.008, -0.129),
                                Vec3::new(0.129, 0.13, 0.129),
                            ))
                        })
                        .fold(f32::MAX, f32::min);
                    assert!(
                        gap < 0.010,
                        "{item:?} {name} progress={progress} first={first} gap={gap}"
                    );
                }
            }
        }
    }

    #[test]
    fn kits_only_move_the_part_in_the_free_hand() {
        for (item, progress, carried, rest) in [
            (MedItemKind::IfakMedkit, 0.56, "gauze_pad", "pouch_base"),
            (MedItemKind::CmsKit, 0.41, "forceps_l", "stapler_body"),
            (MedItemKind::CmsKit, 0.65, "stapler_body", "forceps_r"),
        ] {
            let (mesh, set) = material(item);
            let action = Action {
                motion: TreatmentMotion {
                    item,
                    zone: BodyZone::Stomach,
                    progress,
                    weight: 1.,
                    other: false,
                },
                duration: 2.55,
                steps: 6,
            };
            for first in [false, true] {
                let pose = Pose::default();
                let (mut body, prop) = action.solve(pose, false);
                if first {
                    action.fit_to_eye(&mut body, pose);
                }
                let mut bones =
                    crate::infantry::anim::evaluate_weapon_bones(&mesh, &set, action.clip());
                let grip = action.held_prop(&body, false, prop, &mesh, &bones);
                action.held_detail(&body, grip, &mesh, &mut bones);
                let idx = mesh.bone_by_name[carried];
                let axis = grip * bones[idx];
                let wrist = body[10].w_axis.truncate();
                assert!(
                    mesh.vertices
                        .iter()
                        .filter(|v| v.bone_idx as usize == idx)
                        .any(|v| axis.transform_point3(v.pos.into()).distance(wrist) < 0.135)
                );
                assert!(bones[mesh.bone_by_name[rest]].abs_diff_eq(Mat4::IDENTITY, 0.0001));
            }
        }
    }

    #[test]
    fn blister_card_does_not_follow_the_free_hand_or_reseal() {
        for item in [MedItemKind::AnalginBlister, MedItemKind::CharcoalBlister] {
            let (mesh, set) = material(item);
            for t in [0., 0.6, 0.78] {
                let action = Action {
                    motion: TreatmentMotion {
                        item,
                        zone: BodyZone::Head,
                        progress: t,
                        weight: 1.,
                        other: false,
                    },
                    duration: 1.75,
                    steps: 1,
                };
                let pose = Pose::default();
                let (mut body, prop) = action.solve(pose, false);
                action.fit_to_eye(&mut body, pose);
                let mut bones =
                    crate::infantry::anim::evaluate_weapon_bones(&mesh, &set, action.clip());
                let grip = action.held_prop(&body, false, prop, &mesh, &bones);
                action.held_detail(&body, grip, &mesh, &mut bones);
                assert!(bones[mesh.bone_by_name["foil_card"]].abs_diff_eq(Mat4::IDENTITY, 0.001));
                let foil = bones[mesh.bone_by_name["foil_tear_1"]];
                assert_eq!(foil.abs_diff_eq(Mat4::IDENTITY, 0.001), t == 0.);
                if t == 0.6 {
                    let hand = body[10].w_axis.truncate() + action.eye_offset(pose, false);
                    assert!(hand.distance(Vec3::Y * 1.62) < 0.44);
                }
            }
        }
    }

    #[test]
    fn wall_probe_respects_facing_and_ignores_the_floor() {
        let wall = |z: f64, yaw| {
            front_obstruction(glam::DVec3::new(0.5, -60., z), yaw, |_, y, z| {
                y < -60 || z == 25
            })
        };
        let toward = std::f32::consts::PI;
        assert_eq!(wall(24.62, toward), 1.);
        assert_eq!(wall(24.62, 0.), 0.);
        assert_eq!(wall(24.62, toward / 2.), 0.);
        assert!((0.2..0.8).contains(&wall(24.2, toward)));
        assert_eq!(wall(23.8, toward), 0.);
    }

    #[test]
    fn eye_pass_preserves_forearms_across_entry_contact_and_cancel() {
        for slim in [false, true] {
            for item in KINDS {
                for zone in [BodyZone::LeftArm, BodyZone::RightLeg, BodyZone::Stomach] {
                    for step in 0..=96 {
                        for weight in [1., 0.42] {
                            let action = Action {
                                motion: TreatmentMotion {
                                    item,
                                    zone,
                                    progress: step as f32 / 96.,
                                    weight,
                                    other: false,
                                },
                                duration: 3.,
                                steps: 3,
                            };
                            let p = Pose::default();
                            let (mut body, mut prop) = action.solve(p, slim);
                            action.fit_to_eye(&mut body, p);
                            action.present_knee(&mut body, &mut prop, p, slim);
                            for j in [5, 6, 8, 9] {
                                let len = body[j].w_axis.distance(body[j + 1].w_axis);
                                assert!(
                                    (len - 0.375).abs() < 0.001,
                                    "{item:?} {zone:?} {step} {j} {len}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn closeup_does_not_snap_between_block_faces() {
        use MedItemKind::*;
        for (item, zone, steps, duration) in [
            (AluSplint, BodyZone::LeftLeg, 3, 2.25),
            (TourniquetCat, BodyZone::RightLeg, 4, 3.),
        ] {
            let (mesh, set) = material(item);
            let mut last = None::<Quat>;
            for step in 0..=240 {
                let action = Action {
                    motion: TreatmentMotion {
                        item,
                        zone,
                        progress: step as f32 / 240.,
                        weight: 1.,
                        other: false,
                    },
                    duration,
                    steps,
                };
                let p = Pose::default();
                let (mut body, mut prop) = action.solve(p, false);
                action.fit_to_eye(&mut body, p);
                action.present_knee(&mut body, &mut prop, p, false);
                let bones =
                    crate::infantry::anim::evaluate_weapon_bones(&mesh, &set, action.clip());
                let current = Quat::from_mat4(&action.held_prop(&body, false, prop, &mesh, &bones));
                if let Some(q) = last {
                    let step_deg = q.angle_between(current).to_degrees();
                    assert!(step_deg < 15., "{item:?} step {step}, jump {step_deg}");
                }
                last = Some(current);
            }
        }
    }

    #[test]
    fn knee_closeup_keeps_the_small_prop_visible_past_the_sleeve() {
        let item = MedItemKind::TourniquetCat;
        let (mesh, set) = material(item);
        for slim in [false, true] {
            for zone in [BodyZone::LeftLeg, BodyZone::RightLeg] {
                for progress in [0.30, 0.46, 0.59, 0.72] {
                    let a = Action {
                        motion: TreatmentMotion {
                            zone,
                            item,
                            progress,
                            weight: 1.,
                            other: false,
                        },
                        duration: 3.,
                        steps: 4,
                    };
                    let p = Pose::default();
                    let (mut body, mut prop) = a.solve(p, slim);
                    a.fit_to_eye(&mut body, p);
                    a.present_knee(&mut body, &mut prop, p, slim);
                    let bones = crate::infantry::anim::evaluate_weapon_bones(&mesh, &set, a.clip());
                    let prop = a.held_prop(&body, slim, prop, &mesh, &bones);
                    // The player's own head is omitted from the eye pass.
                    body[0].w_axis.y += 10.;
                    body[1].w_axis.y += 10.;
                    let eye = Vec3::Y * 1.34 - a.eye_offset(p, slim);
                    let visible = mesh
                        .vertices
                        .iter()
                        .filter(|v| {
                            let point =
                                (prop * bones[v.bone_idx as usize]).transform_point3(v.pos.into());
                            sector0_medical::body_pose::skin_contact(&body, slim, eye, point)
                                .is_none()
                        })
                        .count();
                    assert!(
                        visible * 20 > mesh.vertices.len(),
                        "{zone:?} at {progress}: {visible} clear rays"
                    );
                }
            }
        }
    }

    #[test]
    fn roll_sits_on_the_visible_edge_of_the_fitted_palm_during_winding() {
        for zone in [
            BodyZone::LeftArm,
            BodyZone::RightArm,
            BodyZone::LeftLeg,
            BodyZone::RightLeg,
        ] {
            for slim in [false, true] {
                let mut last = None::<Vec3>;
                for step in 0..=300 {
                    let t = step as f32 / 300.;
                    let action = Action {
                        motion: TreatmentMotion {
                            item: MedItemKind::AsepticBandage,
                            zone,
                            progress: t,
                            weight: 1.,
                            other: false,
                        },
                        duration: 3.05,
                        steps: 3,
                    };
                    let pose = Pose::default();
                    let (mut body, mut prop) = action.solve(pose, slim);
                    action.fit_to_eye(&mut body, pose);
                    action.present_knee(&mut body, &mut prop, pose, slim);
                    let center = action
                        .eye_prop(&body, pose, slim, prop)
                        .transform_point3(ROLL_CORE);
                    if let Some(prev) = last {
                        assert!(
                            prev.distance(center) < 0.05,
                            "{zone:?} jump at {t}: {}",
                            prev.distance(center)
                        );
                    }
                    last = Some(center);
                    if !(0.26..=0.8).contains(&t) {
                        continue;
                    }
                    let pass = action.grip_fraction(action.motion.sample(0., 0., slim).tool_right);
                    if pass > 0.02 && pass < 0.98 {
                        continue;
                    }
                    let hand = if pass >= 0.5 { body[7] } else { body[10] };
                    let local = hand.inverse().transform_point3(center);
                    let eye = hand.inverse().transform_point3(
                        Vec3::Y * (if action.raised_wrap() { 1.595 } else { 1.34 })
                            - action.eye_offset(pose, slim),
                    );
                    let toward = Vec3::new(eye.x, 0., eye.z);
                    if toward.length() > 0.25 {
                        assert!(
                            local.dot(toward.normalize()) > 0.069,
                            "{zone:?} palm hides roll at {t}: {local:?}"
                        );
                    }
                    assert!(
                        local.y < 0.
                            && local.y >= -0.058
                            && local.x.abs() <= (if slim { 0.10 } else { 0.13 })
                            && local.z.abs() < 0.13,
                        "{zone:?} lost contact at {t}: {local:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn bandage_is_continuous_during_handoffs_and_does_not_skip_to_the_other_hand() {
        for zone in [BodyZone::LeftLeg, BodyZone::RightLeg] {
            let mut last: Option<Vec3> = None;
            for step in 0..=300 {
                let action = Action {
                    motion: TreatmentMotion {
                        zone,
                        item: MedItemKind::AsepticBandage,
                        progress: step as f32 / 300.,
                        weight: 1.,
                        other: false,
                    },
                    duration: 3.,
                    steps: 3,
                };
                let (body, prop) = action.solve(Pose::default(), false);
                let centre = prop.transform_point3(Vec3::Y * (1.38 / 24.));
                let gap = centre
                    .distance(body[7].w_axis.truncate())
                    .min(centre.distance(body[10].w_axis.truncate()));
                assert!(gap < 0.177, "loose roll {step} {gap}");
                if let Some(prev) = last {
                    assert!(
                        prev.distance(centre) < 0.036,
                        "roll jumped {step}: {}",
                        prev.distance(centre)
                    );
                }
                last = Some(centre);
            }
        }
    }

    #[test]
    fn preview_lays_fabric_from_the_first_turn_and_tracks_the_roll() {
        for t in [0.26, 0.38, 0.55, 0.8] {
            let p = Pose {
                treatment: Some(Action {
                    motion: TreatmentMotion {
                        zone: BodyZone::RightLeg,
                        item: MedItemKind::AsepticBandage,
                        progress: t,
                        weight: 1.,
                        other: false,
                    },
                    duration: 3.,
                    steps: 3,
                }),
                ..Default::default()
            };
            let mut shown = None;
            visit_layers(p, |_, _, w| shown = Some(w));
            assert_eq!(
                shown,
                Some(sector0_medical::body_pose::Winding::progress(t))
            );
        }
    }

    #[test]
    fn bandage_core_stays_in_the_working_hand_through_wrap_and_release() {
        for slim in [false, true] {
            for zone in [
                BodyZone::RightLeg,
                BodyZone::LeftLeg,
                BodyZone::RightArm,
                BodyZone::LeftArm,
            ] {
                for (progress, weight) in [(0.22, 1.), (0.54, 1.), (0.72, 1.), (0.72, 0.4)] {
                    let action = Action {
                        motion: TreatmentMotion {
                            item: MedItemKind::AsepticBandage,
                            zone,
                            progress,
                            weight,
                            other: false,
                        },
                        duration: 3.,
                        steps: 3,
                    };
                    let (body, prop) = action.solve(Pose::default(), slim);
                    let tip = if action.motion.sample(0., 0., slim).tool_right {
                        7
                    } else {
                        10
                    };
                    let hand = body[tip].w_axis.truncate();
                    let centre = prop.transform_point3(Vec3::Y * (1.38 / 24.));
                    let reach = centre.distance(hand);
                    assert!(
                        (0.025..=0.055).contains(&reach),
                        "{zone:?} wrist gap {reach}"
                    );
                    assert!((centre - hand).dot(hand - body[tip - 1].w_axis.truncate()) > 0.);
                }
            }
        }
    }

    #[test]
    fn falling_player_keeps_the_current_treatment_pose() {
        for zone in [BodyZone::RightLeg, BodyZone::LeftArm] {
            let action = Action {
                motion: TreatmentMotion {
                    item: MedItemKind::AsepticBandage,
                    zone,
                    progress: 0.54,
                    weight: 1.,
                    other: false,
                },
                duration: 3.,
                steps: 3,
            };
            let p = Pose {
                treatment: Some(action),
                ..Default::default()
            };
            let expected = action.solve(p, false).0;
            let fallen = super::super::fall::starting_palette(p);
            for joint in [2, 4, 7, 10, 13, 16] {
                assert!((expected[joint].w_axis - fallen[joint].w_axis).length() < 0.0001);
            }
        }
    }

    #[test]
    fn short_cms_session_skips_the_unused_clip() {
        let q = Action {
            motion: TreatmentMotion {
                item: MedItemKind::CmsKit,
                zone: BodyZone::RightArm,
                progress: 0.6,
                weight: 1.,
                other: false,
            },
            duration: 1.3,
            steps: 3,
        };
        assert_eq!(q.clip().clip.clip_name(), "animation.cms_kit.staple_click");
        let p = Action { steps: 1, ..q };
        assert_eq!(p.clip().clip.clip_name(), "animation.cms_kit.forceps_grip");
    }

    #[test]
    fn both_wrists_and_their_corners_clear_the_eye_throughout_each_turn() {
        for zone in [BodyZone::RightArm, BodyZone::LeftArm] {
            for slim in [false, true] {
                for step in 0..=120 {
                    let t = 0.22 + step as f32 / 120. * 0.62;
                    let action = Action {
                        motion: TreatmentMotion {
                            zone,
                            item: MedItemKind::AsepticBandage,
                            progress: t,
                            weight: 1.,
                            other: false,
                        },
                        duration: 3.,
                        steps: 3,
                    };
                    let p = Pose::default();
                    let eye = Vec3::Y * 1.595;
                    let (mut body, _) = action.solve(p, slim);
                    action.fit_to_eye(&mut body, p);
                    for ring in &body[2..5] {
                        for x in [-0.266, 0.266] {
                            for z in [-0.141, 0.141] {
                                let front = ring.transform_point3(Vec3::new(x, 0., z))
                                    + action.eye_offset(p, slim);
                                assert!(front.z > 0., "torso entered the camera: {front:?}");
                            }
                        }
                    }
                    for i in [5, 8] {
                        let root = body[i].w_axis.truncate();
                        let mid = body[i + 1].w_axis.truncate();
                        let offset = root + action.eye_offset(p, slim) - eye;
                        assert!(
                            offset.z > -0.175 || offset.y < -0.46,
                            "floating sleeve {offset:?}"
                        );
                        assert!((root.distance(mid) - 0.375).abs() < 0.001);
                    }
                    for i in [6, 7, 9, 10] {
                        for x in [-1., 1.] {
                            for z in [-1., 1.] {
                                let half = if slim { 1.75 } else { 2.25 };
                                let corner = Vec3::new(x * half, 0., z * 2.25) / 16.;
                                let v = body[i].transform_point3(corner)
                                    + action.eye_offset(p, slim)
                                    - eye;
                                assert!(
                                    v.length() > 0.26,
                                    "{zone:?} {t} joint {i} too close: {v:?}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn first_person_knee_is_in_front_of_the_chest() {
        for zone in [BodyZone::RightLeg, BodyZone::LeftArm] {
            let a = Action {
                motion: TreatmentMotion {
                    item: MedItemKind::AsepticBandage,
                    zone,
                    progress: 0.54,
                    weight: 1.,
                    other: false,
                },
                duration: 3.,
                steps: 3,
            };
            let p = Pose::default();
            let (mut body, _) = a.solve(p, false);
            let joints = body;
            a.fit_to_eye(&mut body, p);
            for b in &body[2..5] {
                assert!(b.w_axis.z >= 0.15);
            }
            // Contact positions stay exact. Leg treatments leave the raised knee in
            // front of the chest; arm treatments keep hips/legs attached to the pelvis.
            for i in [7, 10] {
                assert_eq!(body[i].w_axis, joints[i].w_axis);
                assert!((body[i].determinant() - 1.).abs() < 1e-4);
            }
            if zone == BodyZone::RightLeg {
                assert_eq!(body[11..], joints[11..]);
            } else {
                assert!(
                    (body[11].w_axis.z - body[4].w_axis.z).abs() < 0.08,
                    "arm treatment must not split hips from pelvis"
                );
            }
        }
    }

    #[test]
    fn previews_wrap_on_the_selected_arm_and_do_not_replace_confirmed_dressings() {
        let mut p = Pose {
            treatment: Some(Action {
                motion: TreatmentMotion {
                    item: MedItemKind::AsepticBandage,
                    zone: BodyZone::LeftArm,
                    progress: 0.55,
                    weight: 1.,
                    other: false,
                },
                duration: 3.,
                steps: 3,
            }),
            ..Default::default()
        };
        let mut visible = Vec::new();
        visit_layers(p, |z, key, w| visible.push((z, key, w)));
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].0, 3);
        assert!(visible[0].2 > 0. && visible[0].2 < 1.);
        p.dressings[3] = sector0_medical::DRESS_BANDAGE;
        visible.clear();
        visit_layers(p, |z, key, w| visible.push((z, key, w)));
        assert_eq!(visible, vec![(3, WRAP, 1.)]);
        p.treatment = None;
        p.dressings[3] = 0;
        visit_layers(p, |_, _, _| panic!("cancelled wrap"));
    }

    fn material(item: MedItemKind) -> (crate::geo_mesh::BakedGeoMesh, WeaponAnimSet) {
        let id = item_id(item);
        let dir = crate::vehicle::catalog::default_assets_root()
            .join("medical")
            .join(id);
        let raw = std::fs::read_to_string(dir.join(format!("{id}.geo.json"))).unwrap();
        let geometry = sector0_data::geo::parse_geo_json(&raw).unwrap();
        (
            crate::geo_mesh::bake_geo_model(&geometry, 24.),
            load_clips(&dir, id),
        )
    }

    #[test]
    fn bandage_is_unboxed_in_the_hand_and_stays_anchored_during_draw() {
        let item = MedItemKind::AsepticBandage;
        let (mesh, set) = material(item);
        let roll = mesh.bone_by_name["roll_core"];
        let tail = mesh.bone_by_name["tail_strip"];
        let visible = |id: usize| mesh.vertices.iter().any(|v| v.bone_idx as usize == id);
        assert!(visible(roll) && visible(tail));
        for part in ["pouch_body", "pouch_top"] {
            assert!(
                !visible(mesh.bone_by_name[part]),
                "visible packaging: {part}"
            );
        }
        for frame in 0..=39 {
            let a = Action {
                motion: TreatmentMotion {
                    item,
                    zone: BodyZone::LeftArm,
                    progress: frame as f32 / 219.,
                    weight: 1.,
                    other: false,
                },
                duration: 3.65,
                steps: 5,
            };
            let bones = crate::infantry::anim::evaluate_weapon_bones(&mesh, &set, a.clip());
            for i in [roll, tail] {
                assert!(
                    bones[i].abs_diff_eq(Mat4::IDENTITY, 0.0001),
                    "frame {frame}"
                );
            }
        }
    }

    #[test]
    fn assisting_at_ground_level_keeps_eye_pass_forearms_rigid() {
        for slim in [false, true] {
            for i in 0..=100 {
                let act = Action {
                    motion: TreatmentMotion {
                        zone: BodyZone::LeftArm,
                        item: MedItemKind::AsepticBandage,
                        other: true,
                        progress: i as f32 / 100.,
                        weight: 1.,
                    },
                    duration: 3.05,
                    steps: 4,
                };
                let face = Mat4::from_rotation_translation(
                    Quat::from_rotation_x(std::f32::consts::FRAC_PI_2),
                    Vec3::new(0.01, 0.28, -0.87),
                );
                let pose = Pose {
                    aid: Some(face),
                    ..Default::default()
                };
                let (mut body, _) = act.solve(pose, slim);
                let old = body;
                act.fit_to_eye(&mut body, pose);
                for j in [5, 6, 8, 9] {
                    let len = body[j].w_axis.distance(body[j + 1].w_axis);
                    assert!(
                        (len - 0.375).abs() < 0.0001,
                        "phase {i} ring {j} length {len}"
                    );
                }
                for j in [7, 10] {
                    assert_eq!(body[j].w_axis, old[j].w_axis);
                }
            }
        }
    }

    #[test]
    fn assisting_player_tracks_nearby_chest_and_does_not_stretch_to_a_distant_one() {
        for item in [MedItemKind::AsepticBandage, MedItemKind::FieldPlaster] {
            let (mesh, set) = material(item);
            let wrap = item == MedItemKind::AsepticBandage;
            let act = Action {
                motion: TreatmentMotion {
                    item,
                    zone: BodyZone::Thorax,
                    progress: 0.6,
                    weight: 1.,
                    other: true,
                },
                duration: if wrap { 3.05 } else { 1.2 },
                steps: if wrap { 4 } else { 1 },
            };
            for distance in [0.83, 1.05, 2.4] {
                let face = Mat4::from_rotation_translation(
                    Quat::from_rotation_y(std::f32::consts::PI),
                    Vec3::new(0., 1.28, -distance + 0.14),
                );
                let pose = Pose {
                    aid: Some(face),
                    ..Default::default()
                };
                let (body, prop) = act.solve(pose, false);
                let bones = crate::infantry::anim::evaluate_weapon_bones(&mesh, &set, act.clip());
                let held = act.on_surface(&body, prop, &mesh, &bones, face);
                let (bone, point) = if wrap {
                    ("roll_core", ROLL_CORE)
                } else {
                    ("pad_body", Vec3::Y * (0.11 / 24.))
                };
                let center = (held * bones[mesh.bone_by_name[bone]]).transform_point3(point);
                let gap = center.distance(body[7].w_axis.truncate());
                assert!(gap <= 0.20, "{distance} {item:?} floating {gap}");
                for (i, j) in [(5, 6), (6, 7), (8, 9), (9, 10)] {
                    assert!(((body[i].w_axis - body[j].w_axis).length() - 0.375).abs() < 0.001);
                }
                if distance < 1.1 {
                    let local = face.inverse().transform_point3(center);
                    let d = if wrap { 0.062 } else { 0.004 };
                    assert!((local.z + d).abs() < 0.005, "{distance} {item:?} {local:?}");
                }
            }
        }
    }

    #[test]
    fn torso_closeup_stays_in_frame_when_the_camera_limits_its_dip() {
        for zone in [BodyZone::Thorax, BodyZone::Stomach] {
            let action = Action {
                motion: TreatmentMotion {
                    item: MedItemKind::FieldPlaster,
                    zone,
                    progress: 0.65,
                    weight: 1.,
                    other: false,
                },
                duration: 1.2,
                steps: 1,
            };
            for (crouch, prone) in [(0., 0.), (1., 0.), (0., 1.)] {
                for pitch in [0_f32, 35., 80.] {
                    let p = Pose {
                        crouch,
                        prone,
                        pitch: -pitch.to_radians(),
                        ..Default::default()
                    };
                    let (mut body, _) = action.solve(p, false);
                    action.fit_to_eye(&mut body, p);
                    let stance = -0.35 * crouch - 1.20 * prone;
                    let dip = crate::infantry::camera::treatment_view(
                        zone.wire_index(),
                        true,
                        pitch,
                        0.65,
                        1.,
                        stance,
                    )
                    .0;
                    let point = layer_frame(&body, zone.wire_index() as usize, PATCH, 1., false)
                        .w_axis
                        .truncate();
                    let ray = Quat::from_rotation_x((pitch + dip).to_radians())
                        * (point + action.eye_offset(p, false) - Vec3::Y * (1.62 + stance));
                    assert!(
                        ray.z < -0.24 && ray.y.abs() < -ray.z * 0.35,
                        "{zone:?} {prone} {crouch} {pitch}: {ray:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn central_dressings_follow_front_skin_and_the_applying_hand() {
        for item in [MedItemKind::AsepticBandage, MedItemKind::FieldPlaster] {
            let (mesh, set) = material(item);
            let wrap = item == MedItemKind::AsepticBandage;
            for (zone, i) in [
                (BodyZone::Head, 0),
                (BodyZone::Thorax, 2),
                (BodyZone::Stomach, 3),
            ] {
                for (crouch, prone) in [(0., 0.), (1., 0.), (0., 1.)] {
                    for first in [false, true] {
                        for progress in [0.55, 0.65, 0.76] {
                            let action = Action {
                                motion: TreatmentMotion {
                                    item,
                                    zone,
                                    progress,
                                    weight: 1.,
                                    other: false,
                                },
                                duration: if wrap { 3.05 } else { 1.2 },
                                steps: if wrap { 4 } else { 1 },
                            };
                            let pose = Pose {
                                crouch,
                                prone,
                                ..Default::default()
                            };
                            let (mut body, prop) = action.solve(pose, false);
                            if first {
                                action.fit_to_eye(&mut body, pose);
                            }
                            let bones = crate::infantry::anim::evaluate_weapon_bones(
                                &mesh,
                                &set,
                                action.clip(),
                            );
                            let held = action.held_prop(&body, false, prop, &mesh, &bones);
                            let k = zone.wire_index() as usize;
                            let overlay = layer_frame(
                                &body,
                                k,
                                if wrap { BODY_WRAP } else { PATCH },
                                1.,
                                false,
                            );
                            let (bone, point) = if wrap {
                                ("roll_core", ROLL_CORE)
                            } else {
                                ("pad_body", Vec3::Y * (0.11 / 24.))
                            };
                            let center =
                                (held * bones[mesh.bone_by_name[bone]]).transform_point3(point);
                            // Measure against the real front triangle. The hip has
                            // a different rotation to the waist in prone poses.
                            let depth = if i == 0 { 4.5 / 16. } else { 2.25 / 16. };
                            let a = body[i].transform_point3(Vec3::new(0.25, 0., -depth));
                            let b = body[i].transform_point3(Vec3::new(-0.25, 0., -depth));
                            let c = body[i + 1].transform_point3(Vec3::new(-0.25, 0., -depth));
                            let n = (b - c).cross(a - b).normalize();
                            let margin = n.dot(center - b);
                            let gap = center.distance(body[7].w_axis.truncate());
                            assert!(
                                gap < 0.205,
                                "{zone:?} {item:?} {progress} {prone} gap {gap}"
                            );
                            if wrap {
                                assert!((0.045..0.085).contains(&margin), "{zone:?} roll {margin}");
                                let edge = overlay.transform_point3(Vec3::NEG_Z * (2.18 / 16.));
                                assert!(n.dot(edge - b) > 0., "{zone:?} buried");
                            } else {
                                assert!(margin.abs() < 0.008, "{zone:?} adhesive {margin}");
                                assert!(
                                    center.distance(overlay.w_axis.truncate()) < 0.006,
                                    "{zone:?} patch moved"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn both_syringes_rest_on_the_palm_before_and_after_contact() {
        for item in [MedItemKind::AdrenalineSyringe, MedItemKind::MorphineSyringe] {
            let (mesh, set) = material(item);
            let h = if item == MedItemKind::AdrenalineSyringe {
                0.70
            } else {
                0.75
            };
            for (zone, j) in [
                (BodyZone::LeftArm, 7),
                (BodyZone::RightArm, 10),
                (BodyZone::LeftLeg, 7),
                (BodyZone::RightLeg, 10),
            ] {
                for slim in [false, true] {
                    for first in [false, true] {
                        for progress in [0.21, 0.40, 0.97] {
                            let action = Action {
                                motion: TreatmentMotion {
                                    item,
                                    zone,
                                    progress,
                                    weight: 1.,
                                    other: false,
                                },
                                duration: 2.3,
                                steps: 1,
                            };
                            let pose = Pose::default();
                            let (mut body, mut prop) = action.solve(pose, slim);
                            if first {
                                action.fit_to_eye(&mut body, pose);
                                action.present_knee(&mut body, &mut prop, pose, slim);
                            }
                            let bones = crate::infantry::anim::evaluate_weapon_bones(
                                &mesh,
                                &set,
                                action.clip(),
                            );
                            let held = action.held_prop(&body, slim, prop, &mesh, &bones);
                            let barrel = held * bones[mesh.bone_by_name["barrel_glass"]];
                            let center = barrel.transform_point3(Vec3::Y * h / 24.);
                            let local = body[j].inverse().transform_point3(center);
                            assert!(
                                local.y.abs() < 0.035
                                    && local.x.abs() < 0.09
                                    && local.z.abs() < 0.12,
                                "{item:?} {zone:?} {progress} {local:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn animated_contacts_touch_the_surface_after_fitting_either_view() {
        use MedItemKind::*;
        for (item, name, point) in [
            (FieldPlaster, "pad_body", Vec3::new(0., 0.11, 0.)),
            (AdrenalineSyringe, "needle", Vec3::new(0., 0.7, -2.88)),
            (MorphineSyringe, "needle", Vec3::new(0., 0.75, -2.88)),
        ] {
            let (mesh, set) = material(item);
            for (zone, j) in [
                (BodyZone::LeftArm, 9),
                (BodyZone::RightArm, 6),
                (BodyZone::LeftLeg, 15),
                (BodyZone::RightLeg, 12),
            ] {
                for slim in [false, true] {
                    for first in [false, true] {
                        for progress in [0.65, 0.70, 0.77] {
                            let action = Action {
                                motion: TreatmentMotion {
                                    item,
                                    zone,
                                    progress,
                                    weight: 1.,
                                    other: false,
                                },
                                duration: if item == FieldPlaster { 1.2 } else { 2.3 },
                                steps: 1,
                            };
                            let pose = Pose::default();
                            let (mut body, mut prop) = action.solve(pose, slim);
                            if first {
                                action.fit_to_eye(&mut body, pose);
                                action.present_knee(&mut body, &mut prop, pose, slim);
                            }
                            let bones = crate::infantry::anim::evaluate_weapon_bones(
                                &mesh,
                                &set,
                                action.clip(),
                            );
                            let prop = action.held_prop(&body, slim, prop, &mesh, &bones);
                            let tip = (prop * bones[mesh.bone_by_name[name]])
                                .transform_point3(point / 24.);
                            let start = body[j];
                            let end = body[j + 1];
                            let delta = tip
                                - start
                                    .w_axis
                                    .truncate()
                                    .lerp(end.w_axis.truncate(), action.motion.contact_along());
                            let x = start
                                .x_axis
                                .truncate()
                                .lerp(end.x_axis.truncate(), action.motion.contact_along());
                            let z = start
                                .z_axis
                                .truncate()
                                .lerp(end.z_axis.truncate(), action.motion.contact_along());
                            let axis = (end.w_axis - start.w_axis).truncate().normalize();
                            let local = glam::Mat3::from_cols(x, axis, z).inverse() * delta;
                            let width = if slim && j < 12 { 1.75 } else { 2.25 };
                            let edge =
                                (local.x.abs() - width / 16.).max(local.z.abs() - 2.25 / 16.);
                            assert!(
                                edge.abs() < 0.004 && local.y.abs() < 0.004,
                                "{item:?} {zone:?} slim={slim} first={first} {progress} {local:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn kits_face_the_player_and_do_not_drop_content_between_clips() {
        use MedItemKind::*;
        for (item, ticks, steps) in [
            (IfakMedkit, 28, 1),
            (CmsKit, 26, 1),
            (CmsKit, 26, 3),
            (CmsKit, 41, 4),
        ] {
            let (mesh, set) = material(item);
            let mut last = None;
            for step in 0..=ticks * 12 {
                let action = Action {
                    motion: TreatmentMotion {
                        item,
                        zone: BodyZone::RightArm,
                        progress: step as f32 / (ticks * 12) as f32,
                        weight: 1.,
                        other: false,
                    },
                    duration: ticks as f32 * 0.05,
                    steps,
                };
                let bones =
                    crate::infantry::anim::evaluate_weapon_bones(&mesh, &set, action.clip());
                let (body, prop) = action.solve(Pose::default(), false);
                let held = action.held_prop(&body, false, prop, &mesh, &bones);
                let front = if item == IfakMedkit {
                    Vec3::NEG_Z
                } else {
                    Vec3::Y
                };
                let eye = Vec3::new(0., 1.62, 0.) - held.w_axis.truncate();
                assert!(
                    held.transform_vector3(front).dot(eye) > 0.,
                    "{item:?} opening faces away"
                );
                if let Some(prev) = last.as_ref() {
                    let old: &[Mat4; crate::infantry::anim::MAX_WEAPON_BONES] = prev;
                    for v in &mesh.vertices {
                        let j = v.bone_idx as usize;
                        let p = Vec3::from_array(v.pos);
                        let d = bones[j]
                            .transform_point3(p)
                            .distance(old[j].transform_point3(p));
                        assert!(d < 0.035, "{item:?} {ticks}t step {step} bone {j} gap {d}");
                    }
                }
                last = Some(bones);
            }
        }
    }

    #[test]
    fn kits_open_use_contents_and_close_within_the_server_hold() {
        use MedItemKind::*;
        for (item, ticks, steps, lid, tool) in [
            (IfakMedkit, 28, 1, "pouch_flap", "gauze_pad"),
            (IfakMedkit, 118, 6, "pouch_flap", "gauze_pad"),
            (CmsKit, 26, 1, "case_lid", "forceps_l"),
            (CmsKit, 26, 3, "case_lid", "stapler_body"),
            (CmsKit, 41, 4, "case_lid", "stapler_body"),
        ] {
            let (mesh, set) = material(item);
            let at = |t| {
                let a = Action {
                    motion: TreatmentMotion {
                        item,
                        zone: BodyZone::LeftArm,
                        progress: t,
                        weight: 1.,
                        other: false,
                    },
                    duration: ticks as f32 * 0.05,
                    steps,
                };
                crate::infantry::anim::evaluate_weapon_bones(&mesh, &set, a.clip())
            };
            let first = at(0.);
            let last = at(1.);
            assert!(
                first[mesh.bone_by_name[lid]].abs_diff_eq(last[mesh.bone_by_name[lid]], 0.001),
                "{item:?} {ticks} lid stayed open"
            );
            for bone in [lid, tool] {
                let id = mesh.bone_by_name[bone];
                assert!(
                    first[id].abs_diff_eq(last[id], 0.001),
                    "{item:?} {bone} not put away"
                );
                assert!(
                    (1..ticks)
                        .any(|s| !at(s as f32 / ticks as f32)[id].abs_diff_eq(first[id], 0.002)),
                    "{item:?} {bone} stationary"
                );
            }
        }
    }

    #[test]
    fn authored_item_clips_move_real_geometry_on_both_sides() {
        use MedItemKind::*;
        for (item, ticks, steps) in [
            (FieldPlaster, 24, 1),
            (AsepticBandage, 61, 4),
            (TourniquetCat, 73, 5),
            (AluSplint, 34, 2),
            (AluSplint, 45, 3),
            (IfakMedkit, 28, 1),
            (CmsKit, 26, 1),
            (CmsKit, 26, 3),
            (CmsKit, 41, 4),
            (AnalginBlister, 35, 1),
            (CharcoalBlister, 35, 1),
            (AdrenalineSyringe, 46, 1),
            (MorphineSyringe, 46, 1),
        ] {
            let (mesh, set) = material(item);
            assert!(!mesh.indices.is_empty());
            for zone in [BodyZone::LeftArm, BodyZone::RightArm] {
                let mut tracks = std::collections::BTreeMap::new();
                for step in 0..=ticks * 3 {
                    let a = Action {
                        motion: TreatmentMotion {
                            item,
                            zone,
                            progress: step as f32 / (ticks * 3) as f32,
                            weight: 1.,
                            other: false,
                        },
                        duration: ticks as f32 * 0.05,
                        steps,
                    };
                    let playback = a.clip();
                    let key = playback.clip.clip_name();
                    let clip = &set.clips[key];
                    for name in clip.bones.keys() {
                        assert!(
                            mesh.bone_by_name.contains_key(name),
                            "{key} unknown bone {name}"
                        );
                    }
                    let bones = crate::infantry::anim::evaluate_weapon_bones(&mesh, &set, playback);
                    let (first, moved) = tracks.entry(key).or_insert((bones, false));
                    for v in &mesh.vertices {
                        let j = v.bone_idx as usize;
                        let pos = Vec3::from_array(v.pos);
                        let pt = bones[j].transform_point3(pos);
                        assert!(pt.is_finite(), "{key} vertex");
                        *moved |= pt.distance(first[j].transform_point3(pos)) > 0.0001;
                    }
                }
                for (key, (_, moved)) in tracks {
                    assert!(moved, "{key} no visible vertex motion");
                }
            }
        }
    }

    #[test]
    fn clips_match_all_item_assets_and_boundaries() {
        let root = crate::vehicle::catalog::default_assets_root();
        for kind in KINDS {
            let item = item_id(kind);
            let dir = root.join("medical").join(item);
            let set = load_clips(&dir, item);
            assert!(dir.join(format!("{item}.png")).is_file());
            for n in 0..=120 {
                let action = Action {
                    motion: TreatmentMotion {
                        item: kind,
                        zone: BodyZone::LeftArm,
                        progress: n as f32 / 120.,
                        weight: 1.,
                        other: false,
                    },
                    duration: 3.2,
                    steps: 3,
                };
                let playback = action.clip();
                let clip = &set.clips[playback.clip.clip_name()];
                assert!(
                    playback.time_s >= 0. && playback.time_s <= clip.length_s + 0.001,
                    "{item} t={}",
                    playback.time_s
                );
            }
        }
    }

    #[test]
    fn cancellation_keeps_rigid_segments_through_crouch_and_standing() {
        for zone in [
            BodyZone::RightArm,
            BodyZone::LeftArm,
            BodyZone::RightLeg,
            BodyZone::LeftLeg,
        ] {
            for slim in [false, true] {
                for step in 0..=20 {
                    let t = step as f32 / 20.;
                    let p = Pose {
                        crouch: t,
                        ..Default::default()
                    };
                    let a = Action {
                        motion: TreatmentMotion {
                            item: MedItemKind::AsepticBandage,
                            zone,
                            progress: 0.54,
                            weight: 1. - t,
                            other: false,
                        },
                        duration: 3.05,
                        steps: 4,
                    };
                    let (body, _) = a.solve(p, slim);
                    for i in [5, 6, 8, 9, 11, 12, 14, 15] {
                        let length = body[i].w_axis.distance(body[i + 1].w_axis);
                        assert!(
                            (length - 0.375).abs() < 0.006,
                            "{zone:?} slim={slim} step={step} segment {i} length {length}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn two_views_share_the_same_pose_and_no_cancel_pop() {
        let p = Pose::default();
        for slim in [false, true] {
            for zone in BodyZone::ALL {
                let mut a = Action {
                    motion: TreatmentMotion {
                        item: MedItemKind::AsepticBandage,
                        zone,
                        progress: 0.54,
                        weight: 1.,
                        other: false,
                    },
                    duration: 2.,
                    steps: 3,
                };
                let (body, prop) = a.solve(p, slim);
                let reference = a.motion.sample(0., 0., slim);
                assert!(body[7].w_axis.truncate().distance(reference.right.tip) < 0.001);
                assert!(body[10].w_axis.truncate().distance(reference.left.tip) < 0.001);
                assert!(body.iter().all(|m| m.is_finite()) && prop.is_finite());
                a.motion.weight = 0.;
                let (end, _) = a.solve(p, slim);
                for (m, orig) in end.iter().zip(pose::unarmed(p, slim)) {
                    assert!(m.abs_diff_eq(orig, 0.0001));
                }
            }
        }
    }

    #[test]
    fn wound_shrapnel_shard_registers_and_loads_cleanly() {
        use sector0_protocol::messages::{
            DetailedZoneEntry, LifeStateKind, MedicalDetailedStateMsg, WeaponModsWire,
            WoundWireEntry,
        };
        let root = crate::vehicle::catalog::default_assets_root();
        let path = root.join("medical/_overlays/wound_shrapnel_shard.geo.json");
        let raw = std::fs::read_to_string(&path).expect("read wound_shrapnel_shard.geo.json");
        let model = sector0_data::geo::parse_geo_json(&raw).expect("parse shrapnel geo");
        let baked = crate::geo_mesh::bake_geo_model(&model, 16.0);
        assert!(!baked.vertices.is_empty());
        assert!(!baked.indices.is_empty());

        let mut zones = std::array::from_fn(|i| DetailedZoneEntry {
            zone: sector0_protocol::BodyZone::try_from(i as u8).unwrap(),
            hp: 40.0,
            max_hp_cap: 65.0,
            base_max_hp: 65.0,
            dressings_mask: 0,
            wounds: Vec::new(),
        });
        zones[3].wounds.push(WoundWireEntry {
            wound_id: 1,
            kind: sector0_medical::WoundKind::LodgedShrapnel as u8,
            severity_01: 0.7,
            surface_side: 0,
            surface_u: 0.5,
            surface_v: 0.5,
        });
        zones[5].wounds.push(WoundWireEntry {
            wound_id: 2,
            kind: sector0_medical::WoundKind::LodgedShrapnel as u8,
            severity_01: 0.6,
            surface_side: 0,
            surface_u: 0.5,
            surface_v: 0.5,
        });
        let mut world = crate::protocol_bridge::Sector0ClientWorldState::default();
        world.player_medical_detailed.insert(
            77,
            MedicalDetailedStateMsg {
                entity_id: 77,
                life_state: LifeStateKind::Alive,
                bleedout_s: 0.0,
                death_elapsed_s: 0.0,
                posture: 0,
                knockdown_impulse: [0.0; 3],
                energy: 100.0,
                hydration: 100.0,
                pain_01: 0.0,
                effective_pain_01: 0.0,
                painkiller_s: 0.0,
                painkiller_strength: 0.0,
                toxicity_01: 0.0,
                nausea_01: 0.0,
                adrenaline_s: 0.0,
                vomit_event_seq: 0,
                cough_event_seq: 0,
                limp_mode: 0,
                movement_speed_mult: 1.0,
                weapon_mods: WeaponModsWire {
                    aim_sway_mult: 1.0,
                    recoil_mult: 1.0,
                    ads_speed_mult: 1.0,
                    reload_speed_mult: 1.0,
                    med_procedure_speed_mult: 1.0,
                    impaired_arm_flags: 0,
                },
                zones,
            },
        );
        let mask = dressings(&world, 77);
        assert_ne!(mask[3] & SHRAPNEL_BIT, 0);
        assert_ne!(mask[5] & SHRAPNEL_BIT, 0);
        assert_eq!(mask[1] & SHRAPNEL_BIT, 0);

        let pose = Pose {
            dressings: mask,
            ..Default::default()
        };
        let mut emitted = Vec::new();
        visit_layers(pose, |zone, key, _| emitted.push((zone, key)));
        assert!(emitted.contains(&(3, "dressing:wound_shrapnel_shard")));
        assert!(emitted.contains(&(5, "dressing:wound_shrapnel_shard")));

        let body = pose::unarmed(pose, false);
        for zone in 0..7 {
            let mat = layer_frame(&body, zone, SHRAPNEL, 1.0, false);
            assert!(mat.is_finite(), "shrapnel layer_frame finite for zone {zone}");
        }
    }
}
