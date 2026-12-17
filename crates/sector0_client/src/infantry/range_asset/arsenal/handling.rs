//! Camera and grip poses shared by the foreground and avatar. Movement is
//! sampled from step phase, never from time inside a hand action.
use super::*;

fn unit(x: f32) -> f32 {
    if x.is_finite() { x.clamp(0., 1.) } else { 0. }
}

fn yxz(pitch: f32, yaw: f32, roll: f32) -> Quat {
    Quat::from_euler(glam::EulerRot::YXZ, yaw, pitch, roll)
}

#[inline]
fn mirror_joint(j: RangeJoint) -> RangeJoint {
    RangeJoint {
        p: Vec3::new(-j.p.x, j.p.y, j.p.z),
        q: Quat::from_xyzw(j.q.x, -j.q.y, -j.q.z, j.q.w).normalize(),
        scale: j.scale,
    }
}

/// True YZ-plane anatomical mirror of a Studio frame: reflects positions and orientations across
/// `X = 0` and swaps all paired right/left limbs and bipod legs so left-shoulder play uses genuine
/// mirrored animations instead of a linear hand swap.
pub(super) fn mirror_frame(frame: &mut Frame) {
    for j in frame.iter_mut() {
        *j = mirror_joint(*j);
    }
    for (r, l) in [
        (bone::SHOULDER_R, bone::SHOULDER_L),
        (bone::ELBOW_R, bone::ELBOW_L),
        (bone::WRIST_R, bone::WRIST_L),
        (bone::HIP_R, bone::HIP_L),
        (bone::KNEE_R, bone::KNEE_L),
        (bone::FOOT_R, bone::FOOT_L),
        (bone::UPPER_R_END, bone::UPPER_L_END),
        (bone::LOWER_R_START, bone::LOWER_L_START),
        (ROOT + 1, ROOT + 2),
    ] {
        frame.swap(r, l);
    }
}

fn mirrored_frame(mut frame: Frame) -> Frame {
    mirror_frame(&mut frame);
    frame
}

/// Keep the palm exactly on the animated prop. The shoulder travels for
/// long fore-ends, leaving the elbow a little bend at maximum extension.
pub(super) fn fit_arm(frame: &mut Frame, left: bool, wrist: Vec3) {
    let (base, end, pole) = if left {
        (
            bone::SHOULDER_L,
            bone::UPPER_L_END,
            Vec3::new(-0.45, -1., 0.14),
        )
    } else {
        (
            bone::SHOULDER_R,
            bone::UPPER_R_END,
            Vec3::new(0.72, -1., 0.27),
        )
    };
    let Some(shoulder) = frame.get_mut(base) else {
        return;
    };
    let delta = wrist - shoulder.p;
    shoulder.p += delta.normalize_or_zero() * (delta.length() - 0.738).max(0.);
    let elbow = shoulder.p + pole;
    if let Some(mid) = frame.get_mut(base + 1) {
        mid.p = elbow;
    }
    if let Some(tip) = frame.get_mut(base + 2) {
        tip.p = wrist;
    }
    align_limb(frame, base, end);
}

fn palms(frame: &Frame) -> Option<[Vec3; 2]> {
    let root = frame.get(ROOT)?;
    let inv = root.q.conjugate();
    Some([
        inv * (frame.get(bone::WRIST_R)?.p - root.p),
        inv * (frame.get(bone::WRIST_L)?.p - root.p),
    ])
}

fn place_palms(frame: &mut Frame, [right, left]: [Vec3; 2]) {
    let Some(root) = frame.get(ROOT).copied() else {
        return;
    };
    fit_arm(frame, false, root.p + root.q * right);
    fit_arm(frame, true, root.p + root.q * left);
}

/// The glove follows an arc around the moving gun, not a straight line
/// through the receiver when switching from a tilted pose to the shoulder.
fn dissolve(dst: &mut Frame, src: Frame, weight: f32) {
    if weight <= 0. {
        return;
    }
    if weight >= 1. {
        *dst = src;
        return;
    }
    let both = palms(dst).zip(palms(&src));
    mix(dst, src, weight);
    if let Some(([r0, l0], [r1, l1])) = both {
        place_palms(dst, [r0.lerp(r1, weight), l0.lerp(l1, weight)]);
    }
}

struct Stride {
    heft: f32,
    travel: f32,
    run: f32,
    angle: f32,
    shift: Vec3,
    swing: Quat,
}

impl Stride {
    fn new(set: &RangeMotionSet, input: RangeEvalInput) -> Self {
        // The studio bakes each item's mass into its draw duration.
        let mass = (set.clip(RangeClip::Draw).duration_s / 0.84).powf(1. / 0.72);
        let heft = unit((mass - 0.92) / 0.46);
        let moving = unit(input.motion);
        let run = unit(input.sprint) * moving;
        let angle = unit(input.step) * std::f32::consts::TAU;
        let beat = angle - (0.48 + 0.53 * heft);
        let travel = 0.53 * moving + 0.47 * run;
        let sway = travel * (0.037 - 0.008 * heft) * beat.sin();
        let lift = travel
            * (0.025 + 0.004 * heft)
            * (0.82 * (2. * beat - 0.26).sin() + 0.18 * (beat + 0.86).sin());
        let roll = travel * (0.064 - 0.013 * heft) * beat.cos();
        Self {
            heft,
            travel,
            run,
            angle,
            shift: Vec3::new(sway, lift, 0.30 * lift),
            swing: yxz(0.68 * lift, 0.45 * sway, roll),
        }
    }

    fn sway(&self, frame: &mut Frame, weight: f32) {
        if self.travel <= 0. || weight <= 0. {
            return;
        }
        let Some([r, l]) = palms(frame) else { return };
        if let Some(root) = frame.get_mut(ROOT) {
            root.p += self.shift * weight;
            root.q = (root.q * Quat::IDENTITY.slerp(self.swing, weight)).normalize();
        }
        // Keep camera follow minimal so eye motion doesn't subtract out weapon stride sway.
        if let Some(eye) = frame.get_mut(CAMERA) {
            let gain = self.travel * weight;
            eye.p.y += gain * 0.004 * (2. * self.angle - 0.92).sin();
            eye.p.x += gain * 0.004 * (self.angle - 0.29).sin();
            eye.q = (eye.q
                * yxz(
                    gain * 0.0022 * (2. * self.angle - 1.42).sin(),
                    0.,
                    gain * 0.0035 * (self.angle - 0.48).sin(),
                ))
            .normalize();
        }
        place_palms(frame, [r, l]);
    }

    fn hand_action(&self, frame: &mut Frame) {
        // The separate eye translation used to cancel most of the step
        // when working a magazine. Let the load trail the heel strike, then
        // catch it with the elbows. Both wrists stay on their local contacts.
        let beat = self.angle - 0.62 - 0.45 * self.heft;
        let foot = 2. * beat;
        let recoil = (foot - 0.44).sin() - 0.18 * (foot * 2. - 0.8).cos();
        let shift = Vec3::new(
            (beat - 0.29).sin() * (0.014 + 0.006 * self.run),
            recoil * (0.013 + 0.006 * self.run),
            (foot - 1.05).sin() * (0.009 + 0.006 * self.run),
        );
        let turn = yxz(
            0.013 * (foot - 0.96).sin() * self.travel,
            0.008 * (beat - 0.7).sin() * self.travel,
            0.011 * (beat + 0.17).cos() * self.travel,
        );
        Self {
            shift: self.shift + shift * self.travel,
            swing: (self.swing * turn).normalize(),
            ..*self
        }
        .sway(frame, 0.94);
    }

    fn carry(&self, set: &RangeMotionSet, ads: f32, ready: f32) -> Frame {
        let mut frame = sample(set.clip(RangeClip::Idle), 0.);
        let pistol = set.visual_tip.z > -0.4;
        let length = unit((-set.visual_tip.z - 0.64) / 0.34);
        let weight = self.heft;
        // fire_ready already rises exponentially. Ease into the brace so
        // the first frame does not also shove the stock forward several cm.
        let ready = ready * ready * (2. - ready);
        let run = self.run * (1. - ready);
        let loose_amount = 1. - ready;
        let eye = if pistol {
            Vec3::new(0.165, 1.601, -0.141)
        } else {
            Vec3::new(0.252, 1.627, -0.143)
        } + Vec3::new(-0.010, 0.002, 0.002) * loose_amount;
        let shoulder = if pistol {
            Vec3::new(0.234, 1.411, -0.604)
        } else {
            Vec3::new(
                0.338 + 0.009 * weight,
                1.376 - 0.008 * weight,
                -0.436 - 0.033 * length,
            )
        };
        let mut pos = shoulder + Vec3::new(-0.006, -0.013 - 0.005 * weight, -0.005) * loose_amount;
        pos += Vec3::new(0.012, -0.090 - 0.018 * weight, 0.052 - 0.035 * length) * run;
        if let Some(root) = frame.get_mut(ROOT) {
            root.p = pos;
            let loose = yxz(-0.024 - 0.006 * weight, 0.012, -0.052 - 0.015 * weight);
            let aligned = yxz(0.009, 0., -0.021);
            let running = yxz(-0.138, 0.292 - 0.061 * weight, -0.228 + 0.033 * weight);
            root.q = loose.slerp(aligned, ready).slerp(running, run).normalize();
        }
        if let Some(camera) = frame.get_mut(CAMERA) {
            camera.p = eye;
            camera.q = Quat::from_rotation_x(-0.026 * (1. - ready) - 0.07 * run);
        }
        place_palms(&mut frame, [set.rest_wrist_r_body, set.rest_wrist_l_body]);
        self.sway(&mut frame, 1. - 0.37 * ready);
        if ads > 0. {
            let mut target = sample(set.clip(RangeClip::Aim), 0.31);
            self.sway(&mut target, 0.155);
            dissolve(&mut frame, target, ease(ads));
        }
        frame
    }
}

impl Library {
    fn action_pose(
        &self,
        set: &RangeMotionSet,
        carry: Frame,
        stride: &Stride,
        input: RangeEvalInput,
        live: Live,
    ) -> (Frame, f32) {
        let clip = input.clip;
        let t = unit(input.phase);
        let (mut gesture, amount) = if let Some(sec) = live.check
            && let Some(src) = self.extra.get("check")
        {
            let f = unit(sec / COUNT_GESTURE_S);
            (
                check_frame(src, sec),
                ease(f * src.duration_s / 0.22) * ease((1. - f) * src.duration_s / 0.26),
            )
        } else {
            let time = set.clip(clip).duration_s;
            // Each per-round loop starts and ends at the pouch. Only enter
            // from carry on the first stage and leave on the final stage.
            let enter = ease(t * time / 0.25);
            let leave = ease((1. - t) * time / 0.28);
            let amount = match clip {
                RangeClip::Holster => ease(t / 0.30),
                RangeClip::Draw => ease((1. - t) / 0.32),
                RangeClip::Inspect => enter * leave,
                RangeClip::ReloadTactical | RangeClip::ReloadEmpty => match live.reload {
                    RELOAD_PHASE_CYCLIC_START | RELOAD_PHASE_CYCLIC_EMPTY_START => ease(t / 0.31),
                    RELOAD_PHASE_CYCLIC_LOOP => 1.,
                    RELOAD_PHASE_CYCLIC_END | RELOAD_PHASE_CYCLIC_CANCEL => ease((1. - t) / 0.36),
                    _ => enter * leave,
                },
                _ => return (carry, input.ads),
            };
            (self.action(set, clip, live.reload, t), amount)
        };
        // Apply in the character frame so loose rounds, boxes and both hands
        // inherit the same step. Keep the final seating motion legible.
        if live.check.is_some()
            || matches!(
                clip,
                RangeClip::ReloadTactical | RangeClip::ReloadEmpty | RangeClip::Inspect
            )
        {
            stride.hand_action(&mut gesture);
        } else {
            stride.sway(&mut gesture, 0.71);
        }
        let mut result = carry;
        dissolve(&mut result, gesture, amount);
        (result, input.ads * (1. - amount))
    }

    pub(super) fn live_pose(
        &self,
        set: &RangeMotionSet,
        input: RangeEvalInput,
        exit: Option<HandReturn>,
        live: Live,
    ) -> (Frame, f32, f32) {
        let ads = unit(input.ads);
        let stride = Stride::new(set, input);
        let carry = stride.carry(set, ads, unit(live.ready));
        let support = match live.support {
            BODY_ACTION_BIPOD_DEPLOY => Some(("deploy", unit(live.progress))),
            BODY_ACTION_BIPOD_REST => Some(("deploy", 1.)),
            BODY_ACTION_BIPOD_FOLD => Some(("fold", unit(live.progress))),
            _ => None,
        };
        let (mut joints, mut focus, mut moving) = (carry, ads, unit(input.motion));
        let reloading_or_check = live.check.is_some()
            || matches!(
                input.clip,
                RangeClip::ReloadEmpty | RangeClip::ReloadTactical
            );
        if let Some((swap_u, to_left)) = live.swap
            && support.is_none()
            && let Some(src) = self.extra.get("swap")
        {
            let u = unit(swap_u);
            let mut gesture = sample(src, u);
            if !to_left {
                mirror_frame(&mut gesture);
            }
            stride.sway(&mut gesture, 0.72);
            let start_carry = if to_left { carry } else { mirrored_frame(carry) };
            let end_carry = if to_left { mirrored_frame(carry) } else { carry };
            let enter = ease(u / 0.14);
            let leave = ease((1. - u) / 0.16);
            if u < 0.14 {
                joints = start_carry;
                dissolve(&mut joints, gesture, enter);
            } else if u > 0.84 {
                joints = gesture;
                dissolve(&mut joints, end_carry, 1. - leave);
            } else {
                joints = gesture;
            }
            focus *= 1. - enter * leave * 0.92;
            return (joints, focus, moving);
        }
        if let Some((track, t)) = support
            && let Some(src) = self.extra.get(track)
        {
            let u = if track == "fold" { 1. - t } else { t };
            dissolve(&mut joints, sample(src, t), ease(u / 0.14));
            let seated = ease((u - 0.59) / 0.38);
            let reload_on_bipod = live.support == BODY_ACTION_BIPOD_REST && reloading_or_check;
            let low = seated * if reload_on_bipod { 1.0 } else { 1. - ease(ads) };
            if let Some(eye) = joints.get_mut(CAMERA) {
                eye.p += Vec3::new(-0.15, 0.091, 0.078) * low;
                eye.q = eye.q.slerp(Quat::from_rotation_x(-0.060), low);
            }
            if reload_on_bipod {
                // Keep the weapon & deployed bipod legs (ROOT+1, ROOT+2) anchored on the ledge
                // while retargeting animated reload hands and non-leg weapon parts (lid, belt, mag, bolt).
                let (anim, _) = self.action_pose(set, carry, &stride, input, live);
                if let (Some(live_root), Some(anim_root)) = (joints.get(ROOT), anim.get(ROOT)) {
                    let to_planted = live_root.rigid_mat4() * anim_root.rigid_mat4().inverse();
                    for idx in [
                        ROOT + 3,
                        ROOT + 4,
                        ROOT + 5,
                        ROOT + 6,
                        ROOT + 8,
                        ROOT + 9,
                        ROOT + 10,
                    ] {
                        if let (Some(dst), Some(src_j)) = (joints.get_mut(idx), anim.get(idx)) {
                            *dst = *src_j;
                        }
                    }
                    for (left, elbow_idx, wrist_idx) in [
                        (false, bone::ELBOW_R, bone::WRIST_R),
                        (true, bone::ELBOW_L, bone::WRIST_L),
                    ] {
                        if let Some(aw) = anim.get(wrist_idx) {
                            let target_w = to_planted.transform_point3(aw.p);
                            if let Some(ae) = anim.get(elbow_idx)
                                && let Some(dst_e) = joints.get_mut(elbow_idx)
                            {
                                dst_e.p = dst_e.p.lerp(to_planted.transform_point3(ae.p), 0.72);
                            }
                            fit_arm(&mut joints, left, target_w);
                        }
                    }
                }
                focus = 0.;
            } else {
                focus *= seated;
            }
            moving = 0.;
        } else if let Some(t) = live.melee
            && let Some(src) = self.extra.get("bash")
        {
            let t = unit(t);
            let mut gesture = sample(src, t);
            stride.sway(&mut gesture, 0.45);
            let amount = ease(t / 0.08) * ease((1. - t) / 0.16);
            dissolve(&mut joints, gesture, amount);
            focus *= 1. - amount;
        } else if live.check.is_some()
            || matches!(
                input.clip,
                RangeClip::Draw
                    | RangeClip::Holster
                    | RangeClip::Inspect
                    | RangeClip::ReloadEmpty
                    | RangeClip::ReloadTactical
            )
        {
            (joints, focus) = self.action_pose(set, carry, &stride, input, live);
        } else if input.clip != RangeClip::Idle {
            joints = self.action(set, input.clip, live.reload, unit(input.phase));
        }
        // Apply true mirrored left-shoulder posture across all clips and actions.
        // Belt-fed LMGs (`self.belt.is_some()`) keep asymmetric feed-tray reloads on their real side
        // with smooth entry/exit transitions so brass belt links stay seated on the feed tray.
        let mirror_active = live.left_hand && support.is_none();
        if mirror_active {
            let belt_reload_suppress = if self.belt.is_some() && reloading_or_check {
                if let Some(sec) = live.check {
                    let f = unit(sec / COUNT_GESTURE_S);
                    ease(f * 3.8) * ease((1. - f) * 3.8)
                } else {
                    let t = unit(input.phase);
                    ease(t * 4.5) * ease((1. - t) * 4.5)
                }
            } else {
                0.0
            };
            let mirror_w = (1.0 - belt_reload_suppress).clamp(0.0, 1.0);
            if mirror_w >= 0.999 {
                mirror_frame(&mut joints);
            } else if mirror_w > 1e-4 {
                let mir = mirrored_frame(joints);
                dissolve(&mut joints, mir, mirror_w);
            }
        }
        let resting = live.support == BODY_ACTION_BIPOD_REST;
        if (input.clip == RangeClip::Idle
            && support.is_none()
            && live.check.is_none()
            && live.melee.is_none())
            || (resting && !reloading_or_check && live.melee.is_none())
        {
            self.mechanism(set, &mut joints, input, live, resting);
        }
        if let Some(end) = exit {
            let (clip, phase, reload, check) = match end.from {
                ReturnPose::Check(t) => (RangeClip::Idle, 0., 0, Some(t)),
                ReturnPose::Inspect(t) => (
                    RangeClip::Inspect,
                    t / set.clip(RangeClip::Inspect).duration_s,
                    0,
                    None,
                ),
                ReturnPose::Reload {
                    phase,
                    empty,
                    stage,
                } => (
                    if empty {
                        RangeClip::ReloadEmpty
                    } else {
                        RangeClip::ReloadTactical
                    },
                    phase,
                    stage,
                    None,
                ),
            };
            let (mut prev, old_ads) = self.action_pose(
                set,
                carry,
                &stride,
                RangeEvalInput {
                    clip,
                    phase,
                    ..input
                },
                Live {
                    check,
                    reload,
                    ..live
                },
            );
            if mirror_active && self.belt.is_none() {
                mirror_frame(&mut prev);
            }
            let w = unit(end.weight());
            dissolve(&mut joints, prev, w);
            focus += (old_ads - focus) * w;
        }
        (joints, focus, moving)
    }
}

#[cfg(test)]
#[test]
fn handling_keeps_distinct_footsteps_during_reload_and_a_soft_first_shot() {
    let root = crate::vehicle::catalog::default_assets_root();
    for id in ["ak12_2023", "s0_pkm", "s0_rift", "s0_m82", "glock17"] {
        let rig = load_range10_weapon(&root, id).unwrap().motion;
        let at = |input: RangeEvalInput, live: Live| {
            let p = rig.live(input, None, live);
            p.view_rotation() * (p.joints[ROOT].p - p.eye_pos_1p())
        };
        let idle = at(Default::default(), Default::default());
        let trigger = at(
            Default::default(),
            Live {
                ready: 1. - (-27_f32 / 60.).exp(),
                shot_age: Some(0.),
                ..Default::default()
            },
        );
        assert!(
            trigger.distance(idle) < 0.008,
            "{id} first frame {idle} -> {trigger}"
        );
        for check in [false, true] {
            let travel = |motion, sprint| {
                let mut low = Vec3::splat(f32::INFINITY);
                let mut high = Vec3::splat(f32::NEG_INFINITY);
                for n in 0..32 {
                    let pos = at(
                        RangeEvalInput {
                            clip: if check {
                                RangeClip::Idle
                            } else {
                                RangeClip::ReloadTactical
                            },
                            phase: 0.5,
                            motion,
                            sprint,
                            step: n as f32 / 32.,
                            ..Default::default()
                        },
                        Live {
                            check: check.then_some(COUNT_GESTURE_S * 0.5),
                            ..Default::default()
                        },
                    );
                    low = low.min(pos);
                    high = high.max(pos);
                }
                high - low
            };
            let walk = travel(0.64, 0.);
            let run = travel(1., 1.);
            assert!(
                walk.x > 0.014 && walk.y > 0.006,
                "{id} check={check}: {walk}"
            );
            assert!(
                run.y > walk.y * 2. && run.length() < 0.13,
                "{id} check={check}: {run}"
            );
            assert!(travel(0., 0.).length() < 1e-5);
        }
    }
}
