//! Remote presentation is a client-side replacement for the world view only.
//! Gameplay, collisions and the inventory figure stay with the native entity.
use super::{EntityMotion, JoinedGame, NetworkEntities, Sector0ClientWorldState};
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
    BODY_ACTION_INSPECT, BODY_ACTION_NONE, BODY_ACTION_RELOAD_DRY, BODY_ACTION_RELOAD_TAC,
    BODY_FLAG_SPRINTING, BODY_FLAG_TAC_SPRINTING, PlayerBodyAnimSyncMsg, ServerMessage,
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
    pub roll: Option<Roll>,
    pub native_body: bool,
    pub pitch: f32,
    pub blocked: f32,
    pub action: u8,
    pub progress: f32,
    pub kick: f32,
    pub ready: f32,
    pub lower: f32,
}

pub(super) fn approach(x: &mut f32, target: f32, dt: f32, rate: f32) {
    *x += (target - *x) * (1. - (-dt * rate).exp());
}

// Cache planted feet in absolute coordinates. Use the same interpolated root
// as extraction, so a render frame between server ticks doesn't drag a boot.
#[derive(Default)]
pub(super) struct Footwork {
    last: Option<glam::DVec3>,
    contact: [Option<glam::DVec3>; 2],
    travel: glam::Vec3,
    travel_speed: f32,
    preview: bool,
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
            let next = self.last.unwrap_or(pos) + (forward * speed * dt).as_dvec3();
            self.step(p, next, yaw, speed, dt, Some(phase));
            return;
        }
        let delta = (pos - self.last.unwrap_or(pos)).as_vec3().with_y(0.);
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
        use std::f32::consts::{PI, TAU};
        let last = self.last.replace(pos).unwrap_or(pos);
        let delta = (pos - last).as_vec3();
        // A position correction can span many short render frames. Reject
        // the tick displacement even when each visual delta looks plausible.
        let correction = phase.is_none() && speed >= 20.;
        if correction || !delta.is_finite() || delta.length_squared() > 1.44 {
            // Rebase on the first normal tick, which can still contain the
            // remaining fraction of the interpolation from a correction.
            self.last = None;
            self.contact = [None; 2];
            self.travel = glam::Vec3::ZERO;
            self.travel_speed = 0.;
            p.steps = [glam::Vec3::ZERO; 2];
            return;
        }
        let flat = delta.with_y(0.);
        let facing = glam::Quat::from_rotation_y(yaw);
        // A remote root moves across render frames even when the last pair
        // of packets reported no delta. Count the distance exactly once and
        // smooth only the speed used to cap cadence on fast strides.
        let speed = if phase.is_none() {
            let measured = (flat.length() / dt.max(0.0001)).min(12.);
            approach(&mut self.travel_speed, measured, dt, 10.);
            self.travel_speed
        } else {
            speed
        };
        let cadence_speed = speed.max(0.2);
        let rate = stride_rate(cadence_speed, p.prone);
        if let Some(dir) = flat.try_normalize() {
            self.travel = self.travel.lerp(dir, 1. - (-16. * dt).exp());
        }
        // A reversal must pass through zero. Normalising a near-zero vector
        // used to move the swinging boot across its entire arc in one frame.
        let dir = facing.inverse() * self.travel;
        let radians_per_metre = rate / cadence_speed;
        p.phase = phase
            .unwrap_or(p.phase + flat.length() * radians_per_metre)
            .rem_euclid(TAU);
        let reach = (0.28 + 0.065 * p.sprint - 0.09 * p.crouch) * p.moving;
        let limit = reach * radians_per_metre;
        for (i, foot) in p.steps.iter_mut().enumerate() {
            let a = (p.phase + PI * (i as f32 + 1.)).rem_euclid(TAU) - PI;
            let side = if i == 0 { 1. } else { -1. };
            let hip = glam::Vec3::X * (0.13 * side);
            let t = ((a.abs() - limit) / (PI - limit)).clamp(0., 1.);
            let swing = (t * PI * 0.5).sin();
            let extent = reach * (t * PI * 0.5).cos();
            let travel = -a.signum() * extent * dir;
            let mut target = travel.with_y(swing * swing * (0.105 + p.sprint * 0.10) * p.moving);
            let Some(contact) = self.contact.get_mut(i) else {
                continue;
            };
            if a.abs() <= limit && speed > 0.1 && p.prone < 0.1 && delta.y.abs() < 0.05 {
                let at = hip - dir * (a / radians_per_metre.max(0.01));
                let anchor = contact.get_or_insert_with(|| pos + (facing * at).as_dvec3());
                target = (facing.inverse() * (*anchor - pos).as_vec3() - hip).with_y(0.);
                if target.length() > 0.42 {
                    *contact = None;
                    target = travel;
                }
            } else {
                *contact = None;
            }
            // Settle a stopped foot without snapping it to the opposite end
            // of its arc; narrow lateral steps so the boots cannot cross.
            target.x = target.x.clamp(-0.094, 0.094);
            *foot = if speed <= 0.1 {
                *foot * (-15. * dt).exp()
            } else {
                *foot + (target - *foot).clamp_length_max(10. * dt)
            };
        }
    }
}

// Cache the lip once, in world space. A two-block climb can start at any
// point in a jump. A fixed shoulder-relative height would float above it.
fn find_lip(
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
    seq: Option<u16>,
    running: bool,
    correction: f32,
    last_inspect_sample: Option<u8>,
    generation: u32,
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
            && self.pose.item.is_none()
            && self.pose.treatment.is_none()
            && self.pose.operator.held.is_none()
    }

    fn select_weapon(&mut self, weapon: &str) {
        if weapon != self.weapon {
            weapon.clone_into(&mut self.weapon);
            self.pose.lower = 1.;
            self.pose.action = BODY_ACTION_NONE;
            self.pose.progress = 0.;
            self.pose.kick = 0.;
            self.pose.ready = 0.;
            self.last_inspect_sample = None;
            self.correction = 0.;
        }
    }

    fn receive(&mut self, anim: &PlayerBodyAnimSyncMsg, catalog: &ClientWeaponCatalog, yaw: f32) {
        Roll::receive(
            &mut self.pose.roll,
            anim,
            crate::vehicle::control::mc_look_dir(yaw, 0.),
        );
        self.running = anim.locomotion_flags & (BODY_FLAG_SPRINTING | BODY_FLAG_TAC_SPRINTING) != 0;
        if self.seq.is_some_and(|seq| seq != anim.fire_seq) {
            self.pose.kick = 1.;
        }
        self.seq = Some(anim.fire_seq);
        let sample = f32::from(anim.action_progress_q) / 255.;
        // The server announces inspection for 2.4 s. Continue an authored
        // presentation locally until its own end or a different action.
        if anim.action_kind == BODY_ACTION_INSPECT {
            let start = self
                .last_inspect_sample
                .is_none_or(|old| anim.action_progress_q.saturating_add(12) < old);
            self.last_inspect_sample = Some(anim.action_progress_q);
            if start && let Some(duration) = catalog.authored_inspections.get(&self.weapon) {
                self.pose.action = BODY_ACTION_INSPECT;
                self.pose.progress = sample * 2.40 / duration.max(0.1);
                self.correction = 0.;
            }
            return;
        }
        self.last_inspect_sample = None;
        if self.pose.action == BODY_ACTION_INSPECT && anim.action_kind == BODY_ACTION_NONE {
            return;
        }
        if anim.action_kind != self.pose.action || sample + 0.4 < self.pose.progress {
            self.lip = None;
            self.pose.action = anim.action_kind;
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
        let weapon = vis.map_or("", |v| v.weapon_id.as_str());
        let p = &mut self.pose;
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
        approach(&mut p.moving, (speed / 3.8).min(1.), dt, 14.);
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
        approach(&mut p.pitch, -motion.current.pitch.to_radians(), dt, 30.);
        let interrupted = p.kick >= 0.99;
        if interrupted {
            p.ready = 1.;
        }
        approach(&mut p.kick, 0., dt, 9.5);
        approach(&mut p.ready, 0., dt, 3.2);
        approach(&mut p.lower, 0., dt, 9.);
        if p.action == BODY_ACTION_INSPECT {
            if let Some(duration) = catalog.authored_inspections.get(weapon) {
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
        let yaw = std::f32::consts::PI
            - (motion.previous.yaw + dy * partial + self.aid_turn).to_radians();
        self.feet.update(p, pos, yaw, tick_speed, dt);
        (p.treatment_wall, p.space) =
            super::medicine::body_space(pos, yaw, terrain, p.treatment.is_some());
        self.stumble.advance(
            super::fall::Stumble::state(world, self.eid),
            *p,
            self.skin.slim,
            pos,
            yaw,
            dt,
            terrain,
        );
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
                // Release once the torso clears the ledge. Avoid pulling
                // either elbow back towards the old anchor after a jump.
                p.palm_side = Some(facing.inverse() * self.palm_side);
                (local.y > -0.30 && local.z < 0.28 && local.length_squared() < 5.).then_some(local)
            });
            let delta = self.correction * (1. - (-dt * 12.).exp());
            self.correction -= delta;
            p.progress = (p.progress + (dt / duration + delta).max(0.)).min(1.);
        }
        if matches!(p.action, BODY_ACTION_RELOAD_TAC | BODY_ACTION_RELOAD_DRY)
            && let Some(d) = catalog.weapon_def(weapon)
        {
            let duration = if p.action == BODY_ACTION_RELOAD_DRY {
                d.reload_dry_s
            } else {
                d.reload_tactical_s
            };
            let delta = self.correction * (1. - (-dt * 12.).exp());
            self.correction -= delta;
            p.progress = (p.progress + (dt / duration.max(0.1) + delta).max(0.)).min(1.);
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
            if let Ok((_, mut rig)) = rigs.get_mut(entity) {
                was_shadow_only = rig.empty_hands() && rig.pose.native_body;
                rig.pose.native_body = native && treatment.is_none();
                rig.pose.treatment = treatment;
                rig.pose.treatment_ns = treatment_ns;
                rig.pose.dressings = dressings;
                rig.pose.operator.advance(device, visual, dt);
                if !weapon.is_empty() {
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
                show_item = rig.pose.item.is_some();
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
                rig.select_weapon(weapon);
                if let Some(msg) = updates.get(&eid) {
                    rig.receive(msg, &catalog, motion.current.yaw);
                }
                if shots.contains(&eid) {
                    rig.pose.kick = 1.;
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
                    seq: None,
                    running: false,
                    correction: 0.,
                    last_inspect_sample: None,
                };
                if let Some(msg) = updates.get(&eid) {
                    rig.receive(msg, &catalog, motion.current.yaw);
                }
                rig.advance(dt, motion, partial, terrain, &world, &catalog);
                rig.pose.operator.advance(device, visual, dt);
                carrying = rig.pose.operator.held.is_some();
                rig.pose.item = uses.get(&eid).copied().flatten();
                show_item = rig.pose.item.is_some();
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
}
