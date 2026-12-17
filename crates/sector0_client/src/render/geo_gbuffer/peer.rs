//! Remote presentation is a client-side replacement for the world view only.
//! Gameplay, collisions and the inventory figure stay with the native entity.
use super::{EntityMotion, JoinedGame, NetworkEntities, Sector0ClientWorldState};
#[cfg(test)]
use crate::infantry::camera::stride_rate;
use crate::infantry::catalog::ClientWeaponCatalog;
use crate::infantry::roll::Roll;
use crate::protocol_bridge::Sector0ServerEvent;
use bevy::prelude::*;
use mcrs_minecraft_block::definition::Blocks;
use mcrs_minecraft_client_world::column_store::ColumnStore;
use mcrs_minecraft_entity_render::{
    EntityAssets, EntitySlot, EntityViews, PlayerModel, PlayerSkin, SlotArena,
};
use mcrs_minecraft_entity_visual::SyncedData;
use sector0_protocol::messages::{
    BODY_ACTION_DRAW, BODY_ACTION_DRAW_FIRST, PlayerWeaponVisualSyncMsg,
};
use sector0_protocol::messages::{
    BODY_ACTION_INSPECT, BODY_ACTION_MAG_CHECK, BODY_ACTION_MELEE_BASH, BODY_ACTION_NONE,
    BODY_ACTION_RELOAD_CANCEL,
    BODY_ACTION_RELOAD_DRY, BODY_ACTION_RELOAD_EMPTY_START, BODY_ACTION_RELOAD_END,
    BODY_ACTION_RELOAD_LOOP, BODY_ACTION_RELOAD_START, BODY_ACTION_RELOAD_TAC, BODY_FLAG_AIRBORNE,
    BODY_FLAG_SPRINTING, BODY_FLAG_TAC_SPRINTING, PlayerBodyAnimSyncMsg,
    RELOAD_PHASE_CYCLIC_CANCEL, RELOAD_PHASE_CYCLIC_EMPTY_START, RELOAD_PHASE_CYCLIC_END,
    RELOAD_PHASE_CYCLIC_LOOP, RELOAD_PHASE_CYCLIC_START, RELOAD_PHASE_DRY, RELOAD_PHASE_TACTICAL,
    ServerMessage, unpack_body_action_cycle,
};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

#[derive(Clone, Debug)]
pub(super) struct Skin {
    pub key: String,
    pub pixels: Arc<[u8]>,
    pub slim: bool,
}
impl Skin {
    pub(super) fn resolve(
        assets: &EntityAssets,
        skin: Option<&PlayerSkin>,
        slim: bool,
    ) -> Option<Self> {
        let pixels: Arc<[u8]> = if let Some(s) = skin {
            s.0.rgba().into()
        } else {
            let library = &assets.library;
            let name = if slim {
                "minecraft:entity/player/slim/alex"
            } else {
                "minecraft:entity/player/wide/steve"
            };
            let idx = library.textures.get(name)?;
            let id = library.variants.get(*idx as usize)?.array_layer;
            let array = library.arrays.get((id >> 16) as usize)?;
            let rgba = array.layers.get((id & 65535) as usize)?;
            if array.side < 64 {
                return None;
            }
            rgba.chunks_exact(array.side as usize * 4)
                .take(64)
                .flat_map(|row| row.iter().take(256).copied())
                .collect::<Vec<_>>()
                .into()
        };
        if pixels.len() != 64 * 64 * 4 {
            return None;
        }
        let mut h = std::collections::hash_map::DefaultHasher::new();
        pixels.hash(&mut h);
        Some(Self {
            key: format!("skin:{slim}:{}", h.finish()),
            pixels,
            slim,
        })
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Pose {
    pub gear_gesture: Option<super::local::gear_gesture::Playback>,
    pub stamp: Option<super::movement::Stamp>,
    pub cab: Option<super::cab::Rider>,
    pub operator: crate::tactical::presentation::Operator,
    pub device_time: f32,
    pub item: Option<crate::infantry::item_use::Use>,
    pub treatment: Option<super::medicine::Action>,
    pub treatment_ns: i64,
    pub treatment_wall: f32,
    pub space: sector0_medical::body_pose::BodySpace,
    pub aid: Option<glam::Mat4>,
    pub aid_step: sector0_medical::body_pose::PatientStep,
    pub dressings: [u8; 7],
    /// Camera-relative rest target in model space, only for the free right arm.
    pub free_hand: Option<glam::Vec3>,
    pub free_hand_force_raise: bool,
    pub ads: f32,
    pub crouch: f32,
    pub prone: f32,
    pub sprint: f32,
    pub carry_sprint: Option<f32>,
    pub moving: f32,
    pub phase: f32,
    pub steps: [glam::Vec3; 2],
    pub ledge: Option<glam::Vec3>,
    pub palm_side: Option<glam::Vec3>,
    pub carry_profile: crate::infantry::traversal::Carry,
    pub check_elapsed: Option<f32>,
    pub shot_age: Option<f32>,
    pub last_round: bool,
    pub belt_remaining: Option<u8>,
    pub empty_feed: bool,
    pub stow: Option<f32>,
    pub hand_return: Option<crate::infantry::state::HandReturn>,
    pub roll: Option<Roll>,
    pub native_body: bool,
    pub pitch: f32,
    pub head_yaw_rel: f32,
    pub lean_lat: f32,
    pub airborne: f32,
    pub vy_mps: f32,
    pub landing_01: f32,
    pub blocked: f32,
    pub clearance: f32,
    pub action: u8,
    pub reload_cycle: u8,
    pub progress: f32,
    pub kick: f32,
    pub bolt_cycle_t: f32,
    pub ready: f32,
    pub lower: f32,
    pub left_shoulder: bool,
    pub shoulder_swap: Option<(f32, bool)>,
}

/// Retain the outgoing grip and the start of an interrupted gesture, while
/// allowing the torso and legs to continue following live movement.
#[derive(Clone, Copy, Default)]
pub(super) struct StowSource {
    partial_draw: Option<f32>,
    focus: f32,
    hand: Option<crate::infantry::state::HandReturn>,
}

impl StowSource {
    pub(super) fn capture(p: Pose, id: &str, catalog: &ClientWeaponCatalog) -> Self {
        use crate::infantry::state::{HandReturn, ReturnPose};
        let hand = p.hand_return.or_else(|| {
            let from = if let Some(t) = p.check_elapsed {
                ReturnPose::Check(t)
            } else if p.action == BODY_ACTION_INSPECT {
                ReturnPose::Inspect(p.progress * catalog.inspection_duration_s(id)?)
            } else {
                let stage = match p.action {
                    BODY_ACTION_RELOAD_DRY => RELOAD_PHASE_DRY,
                    BODY_ACTION_RELOAD_TAC => RELOAD_PHASE_TACTICAL,
                    BODY_ACTION_RELOAD_START => RELOAD_PHASE_CYCLIC_START,
                    BODY_ACTION_RELOAD_EMPTY_START => RELOAD_PHASE_CYCLIC_EMPTY_START,
                    BODY_ACTION_RELOAD_LOOP => RELOAD_PHASE_CYCLIC_LOOP,
                    BODY_ACTION_RELOAD_END => RELOAD_PHASE_CYCLIC_END,
                    BODY_ACTION_RELOAD_CANCEL => RELOAD_PHASE_CYCLIC_CANCEL,
                    _ => return None,
                };
                ReturnPose::Reload {
                    phase: p.progress,
                    stage,
                    empty: p.empty_feed
                        || matches!(
                            p.action,
                            BODY_ACTION_RELOAD_DRY | BODY_ACTION_RELOAD_EMPTY_START
                        ),
                }
            };
            Some(HandReturn { from, age: 0. })
        });
        Self {
            focus: p.ads,
            hand,
            partial_draw: (p.lower > 0.).then(|| 1. - p.lower.cbrt()),
        }
    }

    pub(super) fn apply(self, p: &mut Pose, phase: f32, duration_s: f32) {
        p.stow = Some(phase);
        p.action = BODY_ACTION_NONE;
        p.progress = 0.;
        p.lower = self
            .partial_draw
            .map_or(0., |draw| (1. - draw * (1. - phase)).powi(3));
        p.ads = self.focus * (1. - phase);
        p.check_elapsed = None;
        p.shot_age = None;
        p.kick = 0.;
        p.hand_return = self.hand.and_then(|mut exit| {
            exit.age += duration_s * phase;
            (exit.weight() > 0.).then_some(exit)
        });
    }
}

pub(super) fn approach(x: &mut f32, target: f32, dt: f32, rate: f32) {
    *x += (target - *x) * (1. - (-dt * rate).exp());
}

fn advance_draw(lower: &mut f32, dt: f32, clip_s: Option<f32>) {
    if let Some(duration) = clip_s {
        // Local and remote use the same cubic lowering envelope. Advance
        // the clip in linear time and reach zero instead of decaying forever.
        *lower = (lower.cbrt() - dt / duration).clamp(0.0, 1.0).powi(3);
    } else {
        approach(lower, 0., dt, 9.);
    }
}

#[derive(Default)]
pub(super) struct Footwork {
    preview: bool,
    common: sector0_medical::body_pose::footwork::Footwork,
}

impl Footwork {
    pub(super) fn update(&mut self, p: &mut Pose, pos: glam::DVec3, yaw: f32, speed: f32, dt: f32) {
        self.step(p, pos, yaw, speed, dt, None);
    }

    pub(super) fn local(
        &mut self,
        p: &mut Pose,
        pos: glam::DVec3,
        yaw: f32,
        dt: f32,
        phase: f32,
        preview_speed: Option<f32>,
    ) {
        // The QA preview exercises the same contacts on a moving reference
        // frame while the local player stays in place.
        if self.preview != preview_speed.is_some() {
            *self = Self {
                preview: preview_speed.is_some(),
                ..Default::default()
            };
        }
        if let Some(speed) = preview_speed {
            let forward = glam::Quat::from_rotation_y(yaw) * glam::Vec3::NEG_Z;
            let next = self.common.last().unwrap_or(pos) + (forward * speed * dt).as_dvec3();
            self.step(p, next, yaw, speed, dt, Some(phase));
            return;
        }
        let delta = (pos - self.common.last().unwrap_or(pos))
            .as_vec3()
            .with_y(0.);
        let speed = (delta.length() / dt.max(0.0001)).min(7.);
        self.step(p, pos, yaw, speed, dt, Some(phase));
    }

    fn step(
        &mut self,
        p: &mut Pose,
        pos: glam::DVec3,
        yaw: f32,
        speed: f32,
        dt: f32,
        phase: Option<f32>,
    ) {
        let mut sample = super::pose::base_motion(*p, false);
        self.common.step(&mut sample, pos, yaw, speed, dt, phase);
        p.phase = sample.phase;
        p.steps = sample.steps;
    }
}

// Cache the lip once, in world space. A two-block climb can start at any
// point in a jump. A fixed shoulder-relative height would float above it.
pub(super) fn find_lip(
    feet: glam::DVec3,
    forward: glam::DVec3,
    solid: impl Fn(i32, i32, i32) -> bool,
) -> Option<glam::DVec3> {
    for distance in [0.68, 0.96, 0.36, 1.24] {
        let probe = feet + forward * distance;
        let x = probe.x.floor() as i32;
        let z = probe.z.floor() as i32;
        let y = feet.y.floor() as i32;
        for top in (y..=y + 2).rev() {
            let dy = f64::from(top) - feet.y;
            // The first probe can still be on the approach during interpolation.
            if !(0.12..=1.75).contains(&dy) || !solid(x, top - 1, z) || solid(x, top, z) {
                continue;
            }
            return Some(crate::infantry::state::palm_center(
                feet, forward, x, top, z,
            ));
        }
    }
    None
}

#[derive(Component)]
pub(crate) struct Rig {
    pub eid: u32,
    pub(super) aid_turn: f32,
    pub(super) aid_shift: glam::DVec3,
    weapon: String,
    pub(super) skin: Skin,
    pub(super) pose: Pose,
    pub(super) stumble: super::fall::Stumble,
    feet: Footwork,
    lip: Option<glam::DVec3>,
    palm_side: glam::Vec3,
    /// Seen by the world pass, including the last frame of the outgoing gun.
    pub(super) displayed: Option<PlayerWeaponVisualSyncMsg>,
    stow_source: StowSource,
    running: bool,
    airborne_flag: bool,
    air_time_s: f32,
    peak_fall_mps: f32,
    landing_vel: f32,
    bolt_cycle_delay_s: f32,
    bolt_cycle_s: f32,
    puma_launch_s: f32,
    pub(super) yaw_state: sector0_medical::body_pose::footwork::BodyYawState,
    correction: f32,
    last_inspect_sample: Option<u8>,
    generation: u32,
}

// Returns the throwing peer's entity id for hand-launched RQ-20 Puma spawns (`owner_launcher_id == 0`).
pub(super) fn puma_hand_launch_owner(msg: &ServerMessage) -> Option<u32> {
    match msg {
        ServerMessage::UavSpawn(spawn)
            if spawn.spec_id == "rq20_puma" && spawn.owner_launcher_id == 0 =>
        {
            Some(spawn.owner_entity_id)
        }
        _ => None,
    }
}

fn advance_remote_puma_launch(
    timer_s: &mut f32,
    operator: &mut crate::tactical::presentation::Operator,
    dt: f32,
    triggered: bool,
    blocked: bool,
    resting_device: Option<crate::tactical::presentation::Device>,
    visual: Option<&sector0_protocol::messages::PeerUavVisualEntry>,
) {
    if blocked {
        *timer_s = 0.0;
    } else {
        if *timer_s > 0.0 {
            *timer_s = (*timer_s - dt.clamp(0.0, 0.25)).max(0.0);
        }
        if triggered {
            *timer_s = crate::tactical::presentation::PUMA_LAUNCH_DUR_S;
        }
    }
    let puma_u = if timer_s.is_finite() && *timer_s > 0.0 {
        (1.0 - *timer_s / crate::tactical::presentation::PUMA_LAUNCH_DUR_S).clamp(0.0001, 1.0)
    } else {
        0.0
    };
    let wanted = if puma_u > 0.0 {
        Some(crate::tactical::presentation::Device::Puma)
    } else {
        resting_device
    };
    operator.advance(wanted, visual, dt);
    operator.sync_puma_launch(puma_u, resting_device);
}

// During assisted treatment a second full interpolation delay can put the
// rendered sleeve behind the helper's hands. Ease toward the last received
// angle without predicting past it. Keep the change local to this interaction.
fn aid_turn(previous: f32, shown: f32, received: f32, aided: bool, dt: f32) -> f32 {
    if !shown.is_finite() || !received.is_finite() || !dt.is_finite() {
        return 0.;
    }
    let gap = (received - shown + 180.).rem_euclid(360.) - 180.;
    let target = if aided { gap.clamp(-12., 12.) } else { 0. };
    let mut next = previous;
    approach(&mut next, target, dt.clamp(0., 0.1), 29.);
    if aided {
        next = next.clamp(gap.min(0.), gap.max(0.));
    }
    if next.abs() < 0.0001 { 0. } else { next }
}

// Match the patient's whole visible body to the latest replicated path.
// The helper must never follow an extrapolated point beyond the sleeve.
fn assisted_shift(previous: glam::DVec3, gap: glam::DVec3, aided: bool, dt: f32) -> glam::DVec3 {
    if !gap.is_finite() || !previous.is_finite() || !dt.is_finite() || gap.length_squared() > 1. {
        return glam::DVec3::ZERO;
    }
    let dt = f64::from(dt.clamp(0., 0.1));
    if !aided && previous == glam::DVec3::ZERO {
        return previous;
    }
    let Some(axis) = gap.try_normalize() else {
        return glam::DVec3::ZERO;
    };
    let limit = gap.length().min(0.55);
    let at = previous.dot(axis).clamp(0., limit);
    if aided {
        axis * (limit + (at - limit) * (-38. * dt).exp())
    } else {
        // Fade only along the remaining path. Stop at a reversal or once
        // normal interpolation reaches the patient, even with no new packet.
        let left = at * (-22. * dt).exp();
        if left < 0.0001 {
            glam::DVec3::ZERO
        } else {
            axis * left
        }
    }
}

impl Rig {
    pub(crate) fn stride_audio(&self) -> (f32, f32, bool) {
        let p = &self.pose;
        let walking = p.roll.is_none()
            && !self.stumble.active()
            && sector0_protocol::parkour::Move::from_body_action(p.action).is_none();
        (p.phase, p.sprint, walking)
    }

    /// Called only on Shift + inspect, for nearby players. Return None for a
    /// native skin whose palette isn't available to this renderer.
    pub(crate) fn inspection_skin(&self, yaw: f32) -> Option<(super::avatar::Palette, bool)> {
        let p = self.pose;
        let yaw = yaw - self.aid_turn.to_radians();
        let slim = self.skin.slim;
        if let Some(body) = self.stumble.palette(yaw, slim) {
            // Stumble produces frames that already include world rotation.
            return Some((*body, slim));
        }
        let body = if let Some(action) = p.treatment {
            action.solve(p, slim).0
        } else if let Some(item) = p.item {
            super::pose::using_item(p, slim, item).0
        } else if let Some(device) = p.operator.held {
            super::pose::carrying_device(p, slim, device).0
        } else if self.empty_hands() && !p.native_body {
            super::pose::unarmed(p, slim)
        } else {
            return None;
        };
        let turn = glam::Mat4::from_rotation_y(yaw);
        Some((body.map(|m| turn * m), slim))
    }

    pub fn empty_hands(&self) -> bool {
        self.weapon.is_empty()
            && self.pose.stow.is_none()
            && self.pose.item.is_none()
            && self.pose.treatment.is_none()
            && self.pose.operator.held.is_none()
    }

    fn select_weapon(&mut self, weapon: &str, repeat: bool, catalog: &ClientWeaponCatalog) {
        if weapon != self.weapon || repeat {
            if self.pose.stow.is_none() && !self.weapon.is_empty() && self.displayed.is_some() {
                self.stow_source = StowSource::capture(self.pose, &self.weapon, catalog);
                self.pose.stow = Some(0.);
            }
            weapon.clone_into(&mut self.weapon);
            self.pose.lower = 1.;
            self.pose.action = BODY_ACTION_NONE;
            self.pose.progress = 0.;
            self.pose.check_elapsed = None;
            self.pose.kick = 0.;
            self.pose.shot_age = None;
            self.pose.last_round = false;
            self.pose.empty_feed = false;
            self.pose.bolt_cycle_t = 0.;
            self.bolt_cycle_delay_s = 0.;
            self.bolt_cycle_s = -1.;
            self.pose.ready = 0.;
            self.last_inspect_sample = None;
            self.correction = 0.;
        }
    }

    fn show_shot(&mut self, catalog: &ClientWeaponCatalog) {
        // The shot broadcast arrives for every round. A later body heartbeat
        // carries a cumulative sequence number and must never replay it.
        self.pose.stow = None;
        self.pose.lower = 0.;
        self.pose.kick = 1.;
        self.pose.shot_age = Some(0.);
        self.pose.check_elapsed = None;
        if matches!(
            self.pose.action,
            BODY_ACTION_MAG_CHECK | BODY_ACTION_INSPECT
        ) {
            self.pose.action = BODY_ACTION_NONE;
        }
        if catalog.is_bolt_action(&self.weapon) {
            self.bolt_cycle_delay_s = 0.22;
            self.bolt_cycle_s = -1.;
        }
    }

    fn advance_weapon(
        &mut self,
        dt: f32,
        vis: Option<&PlayerWeaponVisualSyncMsg>,
        catalog: &ClientWeaponCatalog,
    ) {
        if let Some(t) = self.pose.stow
            && let Some(old) = &self.displayed
        {
            let duration = crate::infantry::control::empty_stow_duration_s(catalog, &old.weapon_id);
            let next = t + dt / duration.max(0.01);
            self.pose.stow = (next < 1.).then_some(next);
            // First frame of the incoming draw is always phase zero.
        } else {
            advance_draw(
                &mut self.pose.lower,
                dt,
                catalog
                    .range_durations
                    .get(&self.weapon)
                    .map(|c| c.draw_s)
                    .or_else(|| sector0_protocol::arsenal::draw_s(&self.weapon)),
            );
        }
        if self.pose.stow.is_none() {
            if self.displayed.as_ref() != vis {
                self.displayed = vis.cloned();
            }
            self.pose.last_round = vis.is_some_and(|v| v.bolt_locked_open);
        }
    }

    pub(super) fn displayed_pose(&self) -> Pose {
        let mut p = self.pose;
        if let Some(t) = p.stow
            && let Some(vis) = &self.displayed
        {
            let duration = sector0_protocol::arsenal::stow_s(&vis.weapon_id).unwrap_or(0.19);
            self.stow_source.apply(&mut p, t, duration);
        }
        p
    }

    fn receive(&mut self, anim: &PlayerBodyAnimSyncMsg, catalog: &ClientWeaponCatalog, yaw: f32) {
        Roll::receive(
            &mut self.pose.roll,
            anim,
            crate::vehicle::control::mc_look_dir(yaw, 0.),
        );
        self.running = anim.locomotion_flags & (BODY_FLAG_SPRINTING | BODY_FLAG_TAC_SPRINTING) != 0;
        self.airborne_flag = anim.locomotion_flags & BODY_FLAG_AIRBORNE != 0;
        let sample = f32::from(anim.action_progress_q) / 255.;
        // Late joins start at the server's normalized inspection phase.
        // Only legacy items still use the fixed 2.4 second announcement.
        if anim.action_kind == BODY_ACTION_INSPECT {
            let start = self
                .last_inspect_sample
                .is_none_or(|old| anim.action_progress_q.saturating_add(12) < old);
            self.last_inspect_sample = Some(anim.action_progress_q);
            if start && let Some(duration) = catalog.inspection_duration_s(&self.weapon) {
                self.pose.action = BODY_ACTION_INSPECT;
                let announced = sector0_protocol::arsenal::inspect_s(&self.weapon).unwrap_or(2.40);
                self.pose.progress = sample * announced / duration.max(0.1);
                self.correction = 0.;
            }
            return;
        }
        self.last_inspect_sample = None;
        match anim.action_kind {
            BODY_ACTION_RELOAD_EMPTY_START => self.pose.empty_feed = true,
            BODY_ACTION_RELOAD_LOOP | BODY_ACTION_RELOAD_END | BODY_ACTION_RELOAD_CANCEL => {}
            _ => self.pose.empty_feed = false,
        }
        if self.pose.action == BODY_ACTION_INSPECT && anim.action_kind == BODY_ACTION_NONE {
            return;
        }
        let cycle = unpack_body_action_cycle(anim.locomotion_flags);
        if anim.action_kind == BODY_ACTION_MAG_CHECK
            || anim.action_kind != self.pose.action
            || cycle != self.pose.reload_cycle
            || sample + 0.4 < self.pose.progress
        {
            self.lip = None;
            self.pose.action = anim.action_kind;
            self.pose.reload_cycle = cycle;
            self.pose.progress = sample;
            self.correction = 0.;
        } else {
            self.correction = sample - self.pose.progress;
        }
    }
    fn advance(
        &mut self,
        dt: f32,
        motion: &EntityMotion,
        partial: f32,
        terrain: Option<(&ColumnStore, &Blocks)>,
        world: &Sector0ClientWorldState,
        catalog: &ClientWeaponCatalog,
    ) {
        let vis = world.remote_weapon_visuals.get(&self.eid);
        self.advance_weapon(dt, vis, catalog);
        let weapon = vis.map_or("", |v| v.weapon_id.as_str());
        let p = &mut self.pose;
        p.carry_profile = crate::infantry::traversal::Carry::from_item(catalog, weapon);
        Roll::advance(&mut p.roll, dt);
        let stance = world.player_stances.get(&self.eid).map_or(0, |s| s.stance);
        let tick_speed = motion.movement().xz().length() as f32 * 20.;
        let speed = if tick_speed >= 20. {
            0.
        } else {
            tick_speed.min(7.)
        };
        approach(&mut p.prone, f32::from(stance == 2), dt, 6.7);
        approach(
            &mut p.crouch,
            f32::from(stance == 1),
            dt,
            super::medicine::crouch_rate(p.treatment),
        );
        approach(
            &mut p.moving,
            sector0_medical::body_pose::gait::strength(speed, p.prone),
            dt,
            14.,
        );
        approach(
            &mut p.sprint,
            f32::from(self.running || speed > 5.2),
            dt,
            12.,
        );
        approach(
            &mut p.ads,
            vis.map_or(0., |v| f32::from(v.ads_01_q) / 255.),
            dt,
            22.,
        );
        approach(
            &mut p.blocked,
            vis.map_or(0., |v| f32::from(v.obstruction_q) / 255.),
            dt,
            18.,
        );
        let target_lean = vis.map_or(0.0, |v| {
            sector0_protocol::messages::unpack_tactical_lean(v.tactical_flags) * (1.0 - p.prone)
        });
        approach(&mut p.lean_lat, target_lean, dt, 16.0);
        let vy = (motion.movement().y * 20.0) as f32;
        let air_now = self.airborne_flag || vy.abs() > 1.8;
        let was_in_air = self.air_time_s > 0.08;
        if air_now {
            self.air_time_s = (self.air_time_s + dt).min(8.0);
            if vy < 0.0 {
                self.peak_fall_mps = self.peak_fall_mps.max(-vy);
            }
        } else {
            if was_in_air {
                let impact = ((self.peak_fall_mps - 1.2) / 10.0)
                    .clamp(0.0, 1.0)
                    .max((self.air_time_s * 1.1).clamp(0.32, 0.72));
                p.landing_01 = p.landing_01.max(impact);
                self.landing_vel = self.landing_vel.max(impact * 5.2);
            }
            self.air_time_s = 0.0;
            self.peak_fall_mps = 0.0;
        }
        approach(&mut p.airborne, f32::from(air_now), dt, 16.0);
        p.vy_mps = vy.clamp(-30.0, 20.0);
        // Critically damped 3P landing knee-compression spring.
        let sub_dt = dt.min(0.025);
        let acc = -85.0 * p.landing_01 - 15.0 * self.landing_vel;
        self.landing_vel += acc * sub_dt;
        p.landing_01 = (p.landing_01 + self.landing_vel * sub_dt).clamp(0.0, 1.15);
        if p.landing_01 < 0.004 && self.landing_vel.abs() < 0.02 {
            p.landing_01 = 0.0;
            self.landing_vel = 0.0;
        }
        // Advance 3P bolt-action cycling (AWM) after shot recoil window.
        if self.bolt_cycle_delay_s > 0.0 {
            self.bolt_cycle_delay_s = (self.bolt_cycle_delay_s - dt).max(0.0);
            if self.bolt_cycle_delay_s <= 0.0 {
                self.bolt_cycle_s = 0.0;
            }
        }
        if self.bolt_cycle_s >= 0.0 {
            let dur = catalog.bolt_cycle_duration(&self.weapon).max(0.1);
            self.bolt_cycle_s += dt;
            if self.bolt_cycle_s >= dur || p.action != BODY_ACTION_NONE {
                self.bolt_cycle_s = -1.0;
                p.bolt_cycle_t = 0.0;
            } else {
                p.bolt_cycle_t = (self.bolt_cycle_s / dur).clamp(0.0, 1.0);
            }
        } else {
            p.bolt_cycle_t = 0.0;
        }
        p.operator.grenade_throw = if p.action == sector0_protocol::messages::BODY_ACTION_ITEM_THROW
        {
            (1.0 - p.progress).clamp(0.0, 1.0)
        } else {
            (p.operator.grenade_throw - dt * 3.0).max(0.0)
        };
        p.operator.grenade_underhand =
            p.action == sector0_protocol::messages::BODY_ACTION_GRENADE_WINDUP_UNDERHAND;
        approach(&mut p.pitch, -motion.current.pitch.to_radians(), dt, 30.);
        let interrupted = p.kick >= 0.99;
        if let Some(age) = p.shot_age {
            p.shot_age = (age + dt < 3.).then_some(age + dt);
        }
        let shooting = p.shot_age.is_some_and(|age| age < 0.24);
        approach(&mut p.kick, 0., dt, 9.5);
        approach(
            &mut p.ready,
            f32::from(shooting),
            dt,
            if shooting { 28. } else { 7. },
        );
        if p.action == BODY_ACTION_INSPECT {
            if let Some(duration) = catalog.inspection_duration_s(weapon) {
                p.progress += dt / duration.max(0.1);
            } else {
                p.progress = 1.;
            }
            if p.progress >= 1. || interrupted || p.ads > 0.35 || self.weapon.is_empty() {
                p.action = BODY_ACTION_NONE;
                p.progress = 0.;
            }
        }
        let pos =
            glam::DVec3::from_array(motion.frame_position(partial).to_array()) + self.aid_shift;
        let dy = (motion.current.yaw - motion.previous.yaw + 180.).rem_euclid(360.) - 180.;
        let look_yaw = std::f32::consts::PI
            - (motion.previous.yaw + dy * partial + self.aid_turn).to_radians();
        let balance = super::fall::Stumble::state(world, self.eid);
        let sample = world
            .motion_pose(self.eid, p.treatment_ns)
            .filter(|_| balance.0 == 0 && !self.stumble.active())
            .filter(|s| {
                !p.native_body
                    && self.aid_shift.length_squared() < 1e-8
                    && glam::DVec3::from_array(s.packet.feet).distance_squared(pos) <= 4.
            });
        let target_look = sample.map_or(look_yaw, |s| s.packet.yaw);
        let (yaw, head_yaw_rel, _) =
            self.yaw_state
                .update(target_look, p.moving, p.ads, p.prone, dt);
        p.head_yaw_rel = head_yaw_rel;
        self.feet.update(p, pos, yaw, tick_speed, dt);
        (p.treatment_wall, p.space) =
            super::medicine::body_space(pos, yaw, terrain, p.treatment.is_some());
        self.stumble
            .advance(balance, *p, self.skin.slim, pos, yaw, dt, terrain);
        let duration = sector0_protocol::parkour::Move::from_body_action(p.action).map(|kind| {
            let kg = world
                .player_gear
                .get(&self.eid)
                .map_or(0., |g| f32::from(g.total_gear_kg_q) * 0.01);
            kind.duration_with_gear_kg(kg)
        });
        p.ledge = None;
        p.palm_side = None;
        if let Some(duration) = duration {
            let facing = glam::Quat::from_rotation_y(yaw);
            if self.lip.is_none()
                && p.progress < 0.4
                && let Some((columns, blocks)) = terrain
            {
                let fwd = (facing * glam::Vec3::NEG_Z).as_dvec3();
                self.palm_side = facing * glam::Vec3::X;
                self.lip = find_lip(pos, fwd, |x, y, z| {
                    crate::infantry::control::is_solid_voxel(columns, blocks, x, y, z)
                });
            }
            p.ledge = self.lip.and_then(|at| {
                let local = facing.inverse() * (at - pos).as_vec3();
                // The shared full-body solver releases the grip continuously
                // as the torso passes. Don't discard the anchor mid-stride.
                p.palm_side = Some(facing.inverse() * self.palm_side);
                (local.is_finite() && local.length_squared() < 9.).then_some(local)
            });
            let delta = self.correction * (1. - (-dt * 12.).exp());
            self.correction -= delta;
            p.progress = (p.progress + (dt / duration + delta).max(0.)).min(1.);
        }
        if let Some((deploy, fold)) = sector0_protocol::arsenal::bipod_timing(weapon) {
            use sector0_protocol::messages::{
                BODY_ACTION_BIPOD_DEPLOY, BODY_ACTION_BIPOD_FOLD, BODY_ACTION_BIPOD_REST,
            };
            match p.action {
                BODY_ACTION_BIPOD_DEPLOY | BODY_ACTION_BIPOD_FOLD => {
                    let duration = if p.action == BODY_ACTION_BIPOD_DEPLOY {
                        deploy
                    } else {
                        fold
                    };
                    let delta = self.correction * (1. - (-dt * 12.).exp());
                    self.correction -= delta;
                    p.progress = (p.progress + (dt / duration + delta).max(0.)).min(1.);
                }
                BODY_ACTION_BIPOD_REST => p.progress = 1.,
                _ => {}
            }
        }
        let reload_phase = match p.action {
            BODY_ACTION_RELOAD_TAC => Some(RELOAD_PHASE_TACTICAL),
            BODY_ACTION_RELOAD_DRY => Some(RELOAD_PHASE_DRY),
            BODY_ACTION_RELOAD_START => Some(RELOAD_PHASE_CYCLIC_START),
            BODY_ACTION_RELOAD_EMPTY_START => Some(RELOAD_PHASE_CYCLIC_EMPTY_START),
            BODY_ACTION_RELOAD_LOOP => Some(RELOAD_PHASE_CYCLIC_LOOP),
            BODY_ACTION_RELOAD_END => Some(RELOAD_PHASE_CYCLIC_END),
            BODY_ACTION_RELOAD_CANCEL => Some(RELOAD_PHASE_CYCLIC_CANCEL),
            _ => None,
        };
        if let Some(phase) = reload_phase {
            let duration = catalog.reload_stage_duration(weapon, phase);
            let delta = self.correction * (1. - (-dt * 12.).exp());
            self.correction -= delta;
            p.progress = (p.progress + (dt / duration.max(0.08) + delta).max(0.)).min(1.);
        } else if p.action == BODY_ACTION_MELEE_BASH {
            let delta = self.correction * (1. - (-dt * 12.).exp());
            self.correction -= delta;
            p.progress = (p.progress
                + (dt / crate::infantry::state::MELEE_BASH_DURATION_S + delta).max(0.))
            .min(1.);
        } else if matches!(
            p.action,
            sector0_protocol::messages::BODY_ACTION_GRENADE_PIN
                | sector0_protocol::messages::BODY_ACTION_ITEM_THROW
        ) {
            let dur = if p.action == sector0_protocol::messages::BODY_ACTION_GRENADE_PIN {
                crate::tactical::presentation::GRENADE_PIN_DURATION_S
            } else {
                crate::tactical::presentation::GRENADE_THROW_DURATION_S
            };
            let delta = self.correction * (1. - (-dt * 12.).exp());
            self.correction -= delta;
            p.progress = (p.progress + (dt / dur + delta).max(0.)).min(1.);
            if p.action == sector0_protocol::messages::BODY_ACTION_ITEM_THROW
                && p.operator.held.is_some_and(|d| d.is_grenade())
            {
                p.operator.grenade_throw = (1.0 - p.progress).clamp(0.0, 1.0);
            }
        }
        // A native remote transform usually lags the custom pose stream.
        // Use the same timestamp for the body, lip, wall constraint and feet.
        let (at, turn) = sample.map_or((pos, yaw), |s| {
            (glam::DVec3::from_array(s.packet.feet), yaw)
        });
        super::pose::nearby_wall(
            p,
            catalog.render_spec(weapon).map(|w| w.length_m),
            at,
            turn,
            terrain,
            dt,
        );
        if sample.is_some() && p.treatment.is_none() {
            (p.treatment_wall, p.space) = super::medicine::body_space(at, turn, terrain, false);
        }
        // A rig can be created after the visual event, e.g. while its skin loads.
        // Recover the exact item only for a matching, active provision timeline.
        if sample.is_some_and(|s| {
            matches!(
                s.packet.action,
                sector0_protocol::motion::MEAL | sector0_protocol::motion::WATER
            )
        }) && let Some(view) = world.peer_medical_visuals.get(&self.eid)
            && view.anim_kind == 5
            && let Some(kind) = crate::infantry::item_use::Kind::from_id(&view.held_item_id)
            && kind != crate::infantry::item_use::Kind::Syringe
            && sample.is_some_and(|s| {
                (s.packet.action == sector0_protocol::motion::WATER) == kind.drink()
            })
            && p.item.is_none_or(|u| u.kind != kind)
        {
            p.item = Some(crate::infantry::item_use::Use::new(kind, 0));
        }
        p.playback(sample, at, turn, false);
        // Follow the server's normalized phase, including late joins. Smooth
        // between heartbeats without imposing the local check duration on a peer.
        if p.action == BODY_ACTION_MAG_CHECK && p.progress < 1. {
            let target = p.progress * crate::infantry::state::COUNT_GESTURE_S;
            approach(p.check_elapsed.get_or_insert(target), target, dt, 18.);
        } else {
            p.check_elapsed = None;
        }
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(super) fn animate(
    mut commands: Commands,
    time: Res<Time>,
    clock: Option<Res<mcrs_minecraft_entity_render::EntityClock>>,
    columns: Option<Res<ColumnStore>>,
    blocks: Option<Res<Blocks>>,
    mut events: MessageReader<Sector0ServerEvent>,
    assets: Option<Res<EntityAssets>>,
    catalog: Res<ClientWeaponCatalog>,
    world: Res<Sector0ClientWorldState>,
    network: Option<Res<NetworkEntities>>,
    mut arena: ResMut<SlotArena>,
    local: Query<&JoinedGame>,
    player_ids: Query<
        &mcrs_minecraft_entity_visual::ClientEntity,
        With<mcrs_minecraft_entity_visual::PlayerPoseTicks>,
    >,
    players: Query<(
        &EntityMotion,
        &SyncedData,
        Option<Ref<PlayerSkin>>,
        Option<&PlayerModel>,
        Option<&EntityViews>,
        &EntitySlot,
        Option<&mcrs_minecraft_entity_visual::Equipment>,
    )>,
    mut rigs: Query<(Entity, &mut Rig)>,
) {
    let local_id = local
        .iter()
        .next()
        .and_then(|j| u32::try_from(j.player_id).ok());
    let mut updates = std::collections::HashMap::new();
    let mut shots = std::collections::HashSet::new();
    let mut uses = std::collections::HashMap::new();
    let mut puma_launches = std::collections::HashSet::new();
    for event in events.read() {
        if let ServerMessage::PlayerBodyAnimSync(msg) = &event.message {
            updates.insert(msg.entity_id, msg);
        } else if let ServerMessage::WeaponShotBroadcast(shot) = &event.message {
            shots.insert(shot.shooter_entity_id);
        } else if let ServerMessage::PeerMedicalVisualSync(s) = &event.message {
            use crate::infantry::item_use::{Kind, Use};
            // The timed treatment timeline owns medical items, including syringes.
            let item = Kind::from_id(&s.held_item_id)
                .filter(|k| s.anim_kind == 5 && *k != Kind::Syringe)
                .map(|k| Use::new(k, 0));
            uses.insert(s.entity_id, item);
        } else if let Some(owner_eid) = puma_hand_launch_owner(&event.message) {
            puma_launches.insert(owner_eid);
        }
    }
    let dt = time.delta_secs().min(0.1);
    let partial = clock.as_deref().map_or(1., |c| c.partial_tick);
    let terrain = columns.as_deref().zip(blocks.as_deref());
    // Resolve each active timeline once, including its release. Stopped
    // timeline records are kept for sequencing and must not affect rotation.
    let patients: std::collections::HashSet<_> = world
        .medical_timelines
        .iter()
        .filter(|(_, timeline)| timeline.snapshot().target_kind == 1)
        .filter_map(|(&id, _)| world.medical_pose(id).map(|p| p.target_id))
        .collect();
    let mut keep = std::collections::HashSet::new();
    if let (Some(assets), Some(network)) = (assets, network) {
        // A newly joined, empty-handed peer might not have sent any Sector-0
        // equipment packets yet. Native player entities exist before that.
        for eid in player_ids
            .iter()
            .filter_map(|p| u32::try_from(p.network_id).ok())
        {
            let weapon = world
                .remote_weapon_visuals
                .get(&eid)
                .map_or("", |v| v.weapon_id.as_str());
            if Some(eid) == local_id
                || (!weapon.is_empty() && catalog.render_spec(weapon).is_none())
            {
                continue;
            }
            let Some(entity) = network.get(eid as i32) else {
                continue;
            };
            let Ok((motion, data, skin, model, views, slot, equipment)) = players.get(entity)
            else {
                continue;
            };
            if super::fall::dead(&world, eid) {
                if let Some(mut cull) = arena.cull(slot.slot).copied() {
                    cull.flags &= !EntityViews::WORLD.cull_flags();
                    arena.write_cull(slot.slot, cull);
                }
                if let Ok((_, mut rig)) = rigs.get_mut(entity) {
                    rig.pose.native_body = false;
                    rig.stumble = Default::default();
                    rig.puma_launch_s = 0.0;
                    rig.pose.operator.puma_launch = 0.0;
                }
                keep.insert(entity);
                continue;
            }
            if data.is_dying()
                || data.is_invisible()
                || views.is_some_and(|v| v.0 & EntityViews::WORLD.0 == 0)
            {
                continue;
            }
            let slim = matches!(model, Some(PlayerModel::Slim));
            // Keep the native equipment layers and special flight/swim
            // poses when we don't own the held item.
            let visual = world.peer_uav_visuals.get(&eid);
            let device = world
                .peer_uav_visuals
                .get(&eid)
                .filter(|_| weapon.is_empty())
                .and_then(|visual| {
                    crate::tactical::presentation::Device::for_id(&visual.held_item_id)
                });
            let treatment_ns = crate::protocol_bridge::monotonic_now_ns();
            let treatment = super::medicine::for_entity(&world, eid, treatment_ns);
            let dressings = super::medicine::dressings(&world, eid);
            let impaired = super::fall::Stumble::state(&world, eid).0 != 0
                || rigs.get(entity).is_ok_and(|(_, r)| r.stumble.active());
            let native = !impaired
                && (data.is_swimming()
                    || data.is_fall_flying()
                    || equipment.is_some_and(|e| *e != Default::default()));
            let mut was_shadow_only = true;
            let carrying;
            let show_item;
            let puma_triggered = puma_launches.contains(&eid);
            let puma_blocked = treatment.is_some() || shots.contains(&eid);
            if let Ok((_, mut rig)) = rigs.get_mut(entity) {
                was_shadow_only = rig.empty_hands() && rig.pose.native_body;
                rig.pose.native_body = native && treatment.is_none();
                rig.pose.treatment = treatment;
                rig.pose.treatment_ns = treatment_ns;
                rig.pose.dressings = dressings;
                let rig_ref = &mut *rig;
                advance_remote_puma_launch(
                    &mut rig_ref.puma_launch_s,
                    &mut rig_ref.pose.operator,
                    dt,
                    puma_triggered,
                    puma_blocked,
                    device,
                    visual,
                );
                if !weapon.is_empty() && rig.puma_launch_s <= 0.0 {
                    rig.pose.operator.held = None;
                }
                carrying = rig.pose.operator.held.is_some();
                rig.pose.device_time = time.elapsed_secs();
                if let Some(event) = uses.get(&eid) {
                    if let Some(next) = event {
                        if rig
                            .pose
                            .item
                            .is_none_or(|u| u.kind != next.kind || u.commit != next.commit)
                        {
                            rig.pose.item = Some(*next);
                        }
                    } else if let Some(u) = &mut rig.pose.item {
                        u.commit = true;
                        u.elapsed = u.elapsed.max(u.kind.duration() - 0.26);
                    }
                }
                if let Some(u) = &mut rig.pose.item {
                    u.elapsed += dt;
                    if !u.commit {
                        u.elapsed = u.elapsed.min(0.42);
                    }
                    if u.elapsed >= u.kind.duration() {
                        rig.pose.item = None;
                    }
                }
                if slim != rig.skin.slim
                    || rig.generation != assets.generation
                    || skin.as_ref().is_some_and(|s| s.is_changed())
                {
                    let Some(resolved) = Skin::resolve(&assets, skin.as_deref(), slim) else {
                        continue;
                    };
                    rig.skin = resolved;
                    rig.generation = assets.generation;
                }
                // Identical model IDs can occupy two different hotbar slots.
                // Only the start of a new draw is a change, never its heartbeat.
                let repeat = !weapon.is_empty()
                    && rig.pose.lower <= 0.0
                    && !matches!(rig.pose.action, BODY_ACTION_DRAW | BODY_ACTION_DRAW_FIRST)
                    && updates.get(&eid).is_some_and(|msg| {
                        matches!(msg.action_kind, BODY_ACTION_DRAW | BODY_ACTION_DRAW_FIRST)
                            && msg.action_progress_q <= 24
                    });
                rig.select_weapon(weapon, repeat, &catalog);
                if let Some(msg) = updates.get(&eid) {
                    rig.receive(msg, &catalog, motion.current.yaw);
                }
                if shots.contains(&eid) {
                    rig.show_shot(&catalog);
                }
                let aided = patients.contains(&eid) && !impaired && !rig.pose.native_body;
                let dy = (motion.current.yaw - motion.previous.yaw + 180.).rem_euclid(360.) - 180.;
                let shown = motion.previous.yaw + dy * partial;
                let received = motion.interpolation.reference(motion.current);
                rig.aid_turn = aid_turn(rig.aid_turn, shown, received.yaw, aided, dt);
                rig.aid_shift = if impaired || rig.pose.native_body {
                    glam::DVec3::ZERO
                } else {
                    let gap = received.position - motion.frame_position(partial);
                    assisted_shift(
                        rig.aid_shift,
                        glam::DVec3::from_array(gap.to_array()),
                        aided,
                        dt,
                    )
                };
                rig.advance(dt, motion, partial, terrain, &world, &catalog);
                show_item =
                    rig.pose.item.is_some() || rig.pose.ledge.is_some() || rig.pose.stow.is_some();
            } else {
                let Some(skin) = Skin::resolve(&assets, skin.as_deref(), slim) else {
                    continue;
                };
                let mut rig = Rig {
                    eid,
                    aid_turn: 0.,
                    aid_shift: glam::DVec3::ZERO,
                    skin,
                    feet: Footwork::default(),
                    stumble: Default::default(),
                    lip: None,
                    palm_side: glam::Vec3::X,
                    generation: assets.generation,
                    weapon: weapon.to_owned(),
                    pose: Pose {
                        device_time: time.elapsed_secs(),
                        native_body: native && treatment.is_none(),
                        treatment,
                        treatment_ns,
                        dressings,
                        lower: 1.,
                        ..Default::default()
                    },
                    displayed: None,
                    stow_source: StowSource::default(),
                    running: false,
                    airborne_flag: false,
                    air_time_s: 0.,
                    peak_fall_mps: 0.,
                    landing_vel: 0.,
                    bolt_cycle_delay_s: 0.,
                    bolt_cycle_s: -1.,
                    puma_launch_s: 0.,
                    yaw_state: Default::default(),
                    correction: 0.,
                    last_inspect_sample: None,
                };
                if let Some(msg) = updates.get(&eid) {
                    rig.receive(msg, &catalog, motion.current.yaw);
                }
                if shots.contains(&eid) {
                    rig.show_shot(&catalog);
                }
                advance_remote_puma_launch(
                    &mut rig.puma_launch_s,
                    &mut rig.pose.operator,
                    dt,
                    puma_triggered,
                    puma_blocked,
                    device,
                    visual,
                );
                if !weapon.is_empty() && rig.puma_launch_s <= 0.0 {
                    rig.pose.operator.held = None;
                }
                rig.pose.item = uses.get(&eid).copied().flatten();
                rig.advance(dt, motion, partial, terrain, &world, &catalog);
                carrying = rig.pose.operator.held.is_some();
                show_item = rig.pose.item.is_some() || rig.pose.ledge.is_some();
                commands.entity(entity).insert(rig);
            }
            // Only mask the mesh upload. EntityViews also controls labels and
            // figures, both of which must keep their native visibility.
            if let Some(mut cull) = arena.cull(slot.slot).copied() {
                if !weapon.is_empty() || show_item || carrying || !native || treatment.is_some() {
                    cull.flags &= !EntityViews::WORLD.cull_flags();
                    arena.write_cull(slot.slot, cull);
                } else if !was_shadow_only {
                    cull.flags |= views.copied().unwrap_or(EntityViews::WORLD).cull_flags();
                    arena.write_cull(slot.slot, cull);
                }
            }
            keep.insert(entity);
        }
    }
    for (entity, _) in &rigs {
        if !keep.contains(&entity) {
            if let Ok((_, _, _, _, views, slot, _)) = players.get(entity)
                && let Some(mut cull) = arena.cull(slot.slot).copied()
            {
                cull.flags |= views.copied().unwrap_or(EntityViews::WORLD).cull_flags();
                arena.write_cull(slot.slot, cull);
            }
            commands.entity(entity).remove::<Rig>();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn assisted_shift_stays_on_path_and_releases_at_all_rates() {
        use glam::DVec3;
        for fps in [30, 60, 144] {
            let frame = 1. / fps as f32;
            let mut offset = DVec3::ZERO;
            let gap = DVec3::new(-0.28, 0., 0.21);
            for _ in 0..fps / 4 {
                offset = assisted_shift(offset, gap, true, frame);
                assert!(offset.dot(gap) >= 0. && offset.length() <= gap.length() + 1e-8);
                assert!(offset.cross(gap).length() < 1e-8);
            }
            assert!(offset.distance(gap) < 0.001);
            let back = assisted_shift(offset, -gap, true, frame);
            assert!(back.dot(gap) <= 0.);
            let near = assisted_shift(offset, gap * 0.1, true, frame);
            assert!(near.length() <= gap.length() * 0.1 + 1e-8);
            assert_eq!(assisted_shift(offset, -gap, false, frame), DVec3::ZERO);
            assert_eq!(
                assisted_shift(offset, DVec3::ZERO, false, frame),
                DVec3::ZERO
            );
            let mut released = assisted_shift(offset, gap, false, frame);
            assert!(released.length() > 0. && released.length() < offset.length());
            for _ in 0..fps {
                released = assisted_shift(released, gap, false, frame);
            }
            assert!(released.length() < 0.001);
            assert_eq!(assisted_shift(offset, DVec3::NAN, true, frame), DVec3::ZERO);
            assert_eq!(
                assisted_shift(offset, DVec3::X * 5., true, frame),
                DVec3::ZERO
            );
            assert_eq!(
                assisted_shift(offset, DVec3::ZERO, true, frame),
                DVec3::ZERO
            );
        }
    }

    #[test]
    fn assisted_rotation_uses_short_arc_releases_and_never_overshoots() {
        for fps in [30, 60, 144] {
            let frame = 1. / fps as f32;
            let mut offset = 0.;
            for _ in 0..fps / 2 {
                offset = aid_turn(offset, 179., -176., true, frame);
                assert!((0. ..=5.).contains(&offset));
            }
            assert!(offset > 4.99);
            assert_eq!(aid_turn(offset, 181., -179., true, frame), 0.);
            let mut negative = 0.;
            for _ in 0..fps / 2 {
                negative = aid_turn(negative, 20., -100., true, frame);
            }
            assert!((-12. ..-11.9).contains(&negative));
            for _ in 0..fps / 2 {
                negative = aid_turn(negative, 20., -100., false, frame);
            }
            assert_eq!(negative, 0.);
            assert_eq!(aid_turn(0., 10., 20., false, frame), 0.);
        }
    }

    #[test]
    fn approach_skips_level_ground_before_the_raised_lip() {
        let feet = glam::DVec3::new(37.5, -60., 38.14);
        let forward = glam::DVec3::Z;
        assert!(find_lip(feet, forward, |_, y, _| y < -60).is_none());
        let ledge = find_lip(feet, forward, |_, y, z| y < -60 || y == -60 && z == 39).unwrap();
        assert!(ledge.abs_diff_eq(glam::DVec3::new(37.5, -59., 39.15), 1e-6));
    }

    #[test]
    fn lip_matches_the_same_edge_at_different_jump_heights() {
        for y in [-59.55, -59.0, -58.7] {
            let at = find_lip(
                glam::DVec3::new(37.5, y, 38.64),
                glam::DVec3::Z,
                |x, y, z| x == 37 && z == 39 && y < -58,
            )
            .unwrap();
            assert!(at.abs_diff_eq(glam::DVec3::new(37.5, -58., 39.15), 1e-6));
        }
    }
    #[test]
    fn both_hands_fit_on_a_single_block_at_a_corner() {
        let edge = find_lip(
            glam::DVec3::new(12.04, 55., 44.6),
            glam::DVec3::Z,
            |x, y, z| (x, y, z) == (12, 55, 45),
        )
        .unwrap();
        assert!((12.42..=12.58).contains(&edge.x));
        assert_eq!(edge.y, 56.);
    }
    #[test]
    fn interpolated_teleport_is_not_a_burst_of_steps() {
        let mut gait = Footwork::default();
        let mut p = Pose::default();
        for frame in 0..24 {
            let pos = glam::DVec3::Z * (f64::from(frame) * 0.6);
            gait.update(&mut p, pos, 0., 72., 1. / 120.);
        }
        // The last fraction of interpolation is sampled with a stationary tick.
        gait.update(&mut p, glam::DVec3::Z * 14.4, 0., 0., 1. / 120.);
        assert_eq!(p.phase, 0.);
        assert_eq!(p.steps, [glam::Vec3::ZERO; 2]);
    }

    #[test]
    fn uneven_packet_velocity_keeps_the_same_stride_over_a_walk() {
        for hz in [30, 60, 144] {
            let mut gait = Footwork::default();
            let mut p = Pose {
                moving: 1.,
                ..Default::default()
            };
            for i in 0..=hz * 4 {
                // A visual root can still move between updates with zero tick velocity.
                let pos = glam::DVec3::Z * (4.3 * f64::from(i) / f64::from(hz));
                let packet_speed = if (i * 20 / hz) % 2 == 0 { 0. } else { 7. };
                gait.update(&mut p, pos, 0., packet_speed, 1. / hz as f32);
            }
            let expected = (stride_rate(4.3, 0.) * 4.).rem_euclid(std::f32::consts::TAU);
            assert!(
                (p.phase - expected).abs() < 0.01,
                "{} vs {expected}",
                p.phase
            );
        }
    }

    #[test]
    fn planted_boot_holds_world_contact_and_resets_on_teleport() {
        let mut gait = Footwork::default();
        let mut pose = Pose {
            moving: 1.,
            ..Default::default()
        };
        let origin = glam::DVec3::new(1_000_000., 70., -2_000_000.);
        gait.update(&mut pose, origin, 0., 4., 1. / 60.);
        let mut samples = 0;
        let mut previous = None;
        for i in 1..=90 {
            let pos = origin - glam::DVec3::Z * (f64::from(i) / 15.);
            gait.update(&mut pose, pos, 0., 4., 1. / 60.);
            let foot = pose.steps[0];
            let world = pos + foot.as_dvec3();
            if foot.y.abs() < 1e-6 {
                if let Some(last) = previous {
                    assert!(world.distance(last) < 1e-4);
                    samples += 1;
                }
                previous = Some(world);
            } else {
                previous = None;
            }
        }
        assert!(samples >= 8);
        gait.update(&mut pose, origin + glam::DVec3::X * 100., 2., 0., 1. / 60.);
        assert_eq!(pose.steps, [glam::Vec3::ZERO; 2]);
    }

    #[test]
    fn sidestep_tracks_the_motion_instead_of_walking_forward() {
        let mut gait = Footwork::default();
        let mut pose = Pose {
            moving: 1.,
            ..Default::default()
        };
        let mut min_x = 0f32;
        let mut max_x = 0f32;
        for i in 0..=96 {
            gait.update(
                &mut pose,
                glam::DVec3::X * (f64::from(i) / 20.),
                0.,
                3.,
                1. / 60.,
            );
            min_x = min_x.min(pose.steps[0].x);
            max_x = max_x.max(pose.steps[0].x);
            assert!(pose.steps.iter().all(|f| f.z.abs() < 0.01));
        }
        assert!(min_x < -0.06 && max_x > 0.06);
    }
    #[test]
    fn preview_walk_uses_the_same_foot_phase_without_moving_the_player() {
        let mut gait = Footwork::default();
        let mut pose = Pose {
            moving: 1.,
            ..Default::default()
        };
        let origin = glam::DVec3::new(1_000_000., 63., -2_000_000.);
        let mut max_stride = 0_f32;
        for frame in 0..120 {
            let phase =
                (frame as f32 * stride_rate(4.3, 0.) / 60.).rem_euclid(std::f32::consts::TAU);
            gait.local(&mut pose, origin, 0., 1. / 60., phase, Some(4.3));
            assert!((pose.phase - phase).abs() < 0.0001);
            max_stride = max_stride.max((pose.steps[0] - pose.steps[1]).length());
        }
        assert!(max_stride > 0.3);
        for _ in 0..30 {
            gait.local(&mut pose, origin, 0., 1. / 60., 0., None);
        }
        assert!(pose.steps.iter().all(|f| f.length() < 0.001));
    }

    #[test]
    fn reversing_direction_does_not_teleport_the_swing_foot() {
        let mut gait = Footwork::default();
        let mut pose = Pose {
            moving: 1.,
            ..Default::default()
        };
        let mut pos = glam::DVec3::ZERO;
        for i in 0..180 {
            let previous = pose.steps;
            pos.z += if i % 45 < 23 { -0.025 } else { 0.025 };
            gait.update(&mut pose, pos, 0., 3.6, 1. / 144.);
            if i > 5 {
                for (foot, last) in pose.steps.iter().zip(previous) {
                    assert!(
                        foot.distance(last) < 0.080,
                        "frame {i}: {last:?} to {foot:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn movement_cycles_are_bounded_and_stop_at_rest() {
        for speed in [0., 1., 3., 5., 7., 50.] {
            assert!(stride_rate(speed, 1.) <= crate::infantry::state::CRAWL_PHASE);
            assert!(stride_rate(speed, 0.) <= crate::infantry::state::RUN_PHASE);
        }
        assert_eq!(stride_rate(0., 0.5), 0.);
    }
    #[test]
    fn presentation_clock_remote_draw_reaches_idle_at_the_clip_end() {
        for fps in [30, 60, 120] {
            let mut lower = 1.0;
            let dt = 1.0 / fps as f32;
            for frame in 1..=fps {
                advance_draw(&mut lower, dt, Some(0.8));
                let phase = 1.0 - lower.cbrt();
                let expected = (frame as f32 * dt / 0.8).min(1.0);
                assert!((phase - expected).abs() < 1e-5, "{fps} fps at {frame}");
            }
            assert_eq!(lower, 0.0);
        }
    }

    #[test]
    fn transitions_are_frame_rate_independent() {
        let sample = |fps| {
            let mut p = 0.;
            for _ in 0..fps / 4 {
                approach(&mut p, 1., 1. / fps as f32, 10.);
            }
            p
        };
        assert!((sample(60) - sample(144)).abs() < 0.00001);
    }

    #[test]
    fn remote_uav_spawn_triggers_puma_hand_launch_only_for_hand_launched_puma() {
        use crate::tactical::presentation::{Device, Operator, PUMA_LAUNCH_RELEASE_U};
        use sector0_protocol::messages::UavSpawnMsg;

        let make_spawn = |spec: &str, launcher_id: u32, owner_id: u32| {
            ServerMessage::UavSpawn(UavSpawnMsg {
                uav_id: 9,
                owner_launcher_id: launcher_id,
                owner_entity_id: owner_id,
                team_id: 1,
                spec_id: spec.to_owned(),
                payload_id: String::new(),
                flags: 0,
                pos: [0.0; 3],
                vel: [0.0; 3],
                yaw_rad: 0.0,
                pitch_rad: 0.0,
                roll_rad: 0.0,
                terminal_mode: 1,
                orbit_radius_m: 90.0,
                waypoints: Vec::new(),
                target_pos: [0.0; 3],
            })
        };

        assert_eq!(
            puma_hand_launch_owner(&make_spawn("rq20_puma", 0, 42)),
            Some(42)
        );
        // Catapult/rail-launched UAVs (owner_launcher_id != 0) must NOT trigger hand throw.
        assert_eq!(puma_hand_launch_owner(&make_spawn("rq20_puma", 5, 42)), None);
        // Non-Puma UAVs must NOT trigger Puma hand throw.
        for spec in ["shahed_136", "lancet_3", "mavic_3t", "fpv_quad_10"] {
            assert_eq!(puma_hand_launch_owner(&make_spawn(spec, 0, 42)), None);
            assert_eq!(puma_hand_launch_owner(&make_spawn(spec, 3, 42)), None);
        }

        // Verify remote timer progression drives Operator from 0 -> 1, hides prop at u >= 0.35,
        // and clears held cleanly without ghost-Puma pop when the throw ends.
        let mut timer_s = 0.0_f32;
        let mut op = Operator::default();
        op.held = Some(Device::Puma);
        op.raise = 1.0;
        let dt = 1.0 / 60.0;
        advance_remote_puma_launch(&mut timer_s, &mut op, dt, true, false, None, None);
        assert!(timer_s > 0.69 && op.held == Some(Device::Puma));
        assert!(op.puma_launch > 0.0 && !op.puma_launch_hides_prop());

        let mut prev_u = op.puma_launch;
        let mut hid_prop = false;
        for _ in 0..41 {
            advance_remote_puma_launch(&mut timer_s, &mut op, dt, false, false, None, None);
            assert!(op.puma_launch > prev_u);
            assert_eq!(op.held, Some(Device::Puma));
            if op.puma_launch >= PUMA_LAUNCH_RELEASE_U {
                assert!(op.puma_launch_hides_prop());
                hid_prop = true;
            }
            prev_u = op.puma_launch;
        }
        assert!(hid_prop);
        advance_remote_puma_launch(&mut timer_s, &mut op, dt, false, false, None, None);
        advance_remote_puma_launch(&mut timer_s, &mut op, dt, false, false, None, None);
        assert_eq!(timer_s, 0.0);
        assert_eq!(op.puma_launch, 0.0);
        assert_eq!(op.held, None);
        assert_eq!(op.raise, 0.0);
    }

    fn make_rig() -> Rig {
        Rig {
            eid: 99,
            aid_turn: 0.0,
            aid_shift: glam::DVec3::ZERO,
            weapon: "ak12_2023".into(),
            skin: Skin {
                key: "skin:test".into(),
                pixels: vec![255; 64 * 64 * 4].into(),
                slim: false,
            },
            pose: Pose::default(),
            stumble: Default::default(),
            feet: Footwork::default(),
            lip: None,
            palm_side: glam::Vec3::X,
            displayed: None,
            stow_source: StowSource::default(),
            running: false,
            airborne_flag: false,
            air_time_s: 0.0,
            peak_fall_mps: 0.0,
            landing_vel: 0.0,
            bolt_cycle_delay_s: 0.0,
            bolt_cycle_s: -1.0,
            puma_launch_s: 0.0,
            yaw_state: Default::default(),
            correction: 0.0,
            last_inspect_sample: None,
            generation: 0,
        }
    }

    #[test]
    fn presentation_clock_remote_swap_preserves_old_attachments_until_draw_zero() {
        let catalog = ClientWeaponCatalog::default();
        let mut rig = make_rig();
        let mut old = PlayerWeaponVisualSyncMsg {
            entity_id: 99,
            weapon_id: rig.weapon.clone(),
            equipped_attachments: Default::default(),
            tactical_flags: 0,
            obstruction_q: 0,
            ads_01_q: 0,
            heat_q: 0,
            bolt_locked_open: false,
        };
        old.equipped_attachments[0] = "old_optic".to_owned();
        let mut next = old.clone();
        next.equipped_attachments[0].clear();
        rig.advance_weapon(0., Some(&old), &catalog);
        rig.pose.check_elapsed = Some(0.7);
        rig.select_weapon(&next.weapon_id, true, &catalog);
        rig.advance_weapon(0.1, Some(&next), &catalog);
        assert_eq!(rig.displayed.as_ref(), Some(&old));
        assert!(rig.displayed_pose().hand_return.is_some());
        assert!(rig.displayed_pose().check_elapsed.is_none());
        next.weapon_id = "s0_m24".to_owned();
        rig.select_weapon(&next.weapon_id, false, &catalog);
        rig.advance_weapon(0.3, Some(&next), &catalog);
        assert_eq!(rig.displayed.as_ref(), Some(&old));
        assert!((rig.displayed_pose().stow.unwrap() - 0.4 / 0.76).abs() < 1e-4);
        rig.advance_weapon(0.37, Some(&next), &catalog);
        assert_eq!(rig.displayed.as_ref(), Some(&next));
        assert_eq!(rig.pose.lower, 1.);
        assert!(rig.pose.stow.is_none());
        rig.advance_weapon(0.9, Some(&next), &catalog);
        assert_eq!(rig.pose.lower, 0.);
    }

    #[test]
    fn presentation_clock_shot_does_not_repeat_on_a_late_body_heartbeat() {
        let mut rig = make_rig();
        let catalog = ClientWeaponCatalog::default();
        let mut sync = PlayerBodyAnimSyncMsg {
            entity_id: rig.eid,
            locomotion_flags: 0,
            action_kind: BODY_ACTION_NONE,
            action_progress_q: 0,
            roll_dir_x_q: 0,
            roll_dir_z_q: 0,
            roll_progress_q: 0,
            fire_seq: 10,
        };
        rig.receive(&sync, &catalog, 0.);
        rig.show_shot(&catalog);
        assert_eq!(rig.pose.shot_age, Some(0.));
        rig.pose.shot_age = Some(0.19);
        sync.fire_seq += 1;
        rig.receive(&sync, &catalog, 0.);
        assert_eq!(rig.pose.shot_age, Some(0.19));
    }

    #[test]
    fn presentation_clock_remote_check_follows_wire_phase_and_cancels() {
        use mcrs_minecraft_entity_visual::Placement;

        let mut rig = make_rig();
        let catalog = ClientWeaponCatalog::default();
        let world = Sector0ClientWorldState::default();
        let motion = EntityMotion::new(Placement::default(), Default::default());
        let step = |rig: &mut Rig| rig.advance(1. / 60., &motion, 1., None, &world, &catalog);
        let mut msg = PlayerBodyAnimSyncMsg {
            entity_id: rig.eid,
            locomotion_flags: 0,
            action_kind: BODY_ACTION_MAG_CHECK,
            action_progress_q: 0,
            roll_dir_x_q: 0,
            roll_dir_z_q: 0,
            roll_progress_q: 0,
            fire_seq: 0,
        };
        for sample in [32, 127, 224] {
            let previous = rig.pose.check_elapsed;
            msg.action_progress_q = sample;
            rig.receive(&msg, &catalog, 0.);
            step(&mut rig);
            let t = rig.pose.check_elapsed.unwrap();
            let target = crate::infantry::state::COUNT_GESTURE_S * f32::from(sample) / 255.;
            if let Some(old) = previous {
                assert!(old < t && t < target);
            } else {
                assert!((t - target).abs() < 1e-5);
            }
            for _ in 0..45 {
                step(&mut rig);
            }
            assert!((rig.pose.check_elapsed.unwrap() - target).abs() < 1e-5);
        }
        msg.action_kind = BODY_ACTION_NONE;
        rig.receive(&msg, &catalog, 0.);
        step(&mut rig);
        assert!(rig.pose.check_elapsed.is_none());
        msg.action_kind = BODY_ACTION_MAG_CHECK;
        rig.receive(&msg, &catalog, 0.);
        step(&mut rig);
        assert!(rig.pose.check_elapsed.is_some());
        rig.select_weapon("s0_ember", false, &catalog);
        assert!(rig.pose.check_elapsed.is_none());
    }

    #[test]
    fn remote_tactical_lean_unpacks_smoothly_and_suppresses_when_prone() {
        use mcrs_minecraft_entity_visual::Placement;
        use sector0_protocol::messages::{
            PlayerStanceSyncMsg, PlayerWeaponVisualSyncMsg, pack_tactical_lean,
        };

        let mut rig = make_rig();
        let motion = EntityMotion::new(Placement::default(), Default::default());
        let catalog = ClientWeaponCatalog::default();
        let mut world = Sector0ClientWorldState::default();
        world.remote_weapon_visuals.insert(
            99,
            PlayerWeaponVisualSyncMsg {
                entity_id: 99,
                weapon_id: "ak12_2023".into(),
                equipped_attachments: Default::default(),
                tactical_flags: 0x05 | pack_tactical_lean(1.0),
                obstruction_q: 0,
                ads_01_q: 0,
                heat_q: 0,
                bolt_locked_open: false,
            },
        );

        let dt = 1.0 / 60.0;
        rig.advance(dt, &motion, 1.0, None, &world, &catalog);
        // Smooth exponential approach at rate 16.0 (never snaps in 1 frame).
        let expected_step1 = 1.0 - (-16.0 * dt).exp();
        assert!(
            (rig.pose.lean_lat - expected_step1).abs() < 1e-4,
            "first step expected {expected_step1}, got {}",
            rig.pose.lean_lat
        );
        for _ in 0..30 {
            rig.advance(dt, &motion, 1.0, None, &world, &catalog);
        }
        assert!(rig.pose.lean_lat > 0.99, "lean_lat={}", rig.pose.lean_lat);

        // Flip to left lean (-1.0) and verify smooth dt-independent convergence across 60 vs 144 Hz.
        world.remote_weapon_visuals.get_mut(&99).unwrap().tactical_flags =
            0x03 | pack_tactical_lean(-1.0);
        let mut rig_60 = make_rig();
        let mut rig_144 = make_rig();
        for _ in 0..15 {
            rig_60.advance(1.0 / 60.0, &motion, 1.0, None, &world, &catalog);
        }
        for _ in 0..36 {
            rig_144.advance(1.0 / 144.0, &motion, 1.0, None, &world, &catalog);
        }
        assert!(
            (rig_60.pose.lean_lat - rig_144.pose.lean_lat).abs() < 1e-4,
            "remote lean must be dt-independent: 60Hz={} vs 144Hz={}",
            rig_60.pose.lean_lat,
            rig_144.pose.lean_lat
        );
        assert!(rig_60.pose.lean_lat < -0.95);

        // When prone == 1.0, remote lean is suppressed smoothly back to 0.0.
        world.player_stances.insert(
            99,
            PlayerStanceSyncMsg {
                entity_id: 99,
                stance: 2,
                transition_ms: 0,
                crawling: false,
            },
        );
        rig.pose.prone = 1.0;
        for _ in 0..35 {
            rig.advance(dt, &motion, 1.0, None, &world, &catalog);
        }
        assert!(
            rig.pose.lean_lat.abs() < 0.005,
            "prone must suppress remote lean_lat, got {}",
            rig.pose.lean_lat
        );
    }
}
