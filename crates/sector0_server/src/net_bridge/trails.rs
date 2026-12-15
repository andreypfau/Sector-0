//! Surface-authoritative boot contacts. Only nearby subscribers get the
//! footprint itself, never a player id or a remote movement stream.
use crate::{
    medical_plugin::{PlayerMedical, PlayerPostureState},
    vehicle_plugin::VehicleOccupant,
    weapon_plugin::PlayerStanceServerState,
    weather_plugin::ServerWeatherState,
};
use bevy_ecs::prelude::*;
use glam::DVec3;
use mcrs_minecraft_block::definition::Blocks;
use mcrs_minecraft_engine_shared::{OutboundPlayerPacket, PacketPayload, to};
use mcrs_minecraft_engine_world::{
    entity::{physics::Transform, player::Player},
    session::Owner,
    world::{dimension::Dimension, storage::view::WorldView},
};
use mcrs_minecraft_resource::{ResourceLocation, rl};
use mcrs_minecraft_volume::BlockVolume;
use mcrs_voxel::{BlockPos, BlockStateId};
use sector0_medical::body_pose::gait::{Stride, sole_height};
use sector0_protocol::{
    Footprint, TrailDelta,
    codec::trails::{LIFETIME, MAX_ID, encode},
    limits::MAX_FOOTPRINTS,
};
use sector0_weapons::PlayerStance;
use std::collections::{HashMap, HashSet, VecDeque};

pub(super) const CHANNEL: ResourceLocation<'static> = rl!("sector0:footprints_v1");

#[derive(Component)]
pub(crate) struct TrailSubscriber {
    generation: u32,
    last: Option<u32>,
    known: HashSet<u32>,
}

impl TrailSubscriber {
    pub(super) fn new(generation: u32) -> Self {
        Self {
            generation,
            last: None,
            known: HashSet::new(),
        }
    }

    fn delta(&mut self, ledger: &Ledger, pos: DVec3) -> Option<TrailDelta> {
        let reset = self.last.is_none();
        if !reset && self.known.is_empty() && ledger.entries.is_empty() {
            return None;
        }
        let mut add = Vec::new();
        let mut visible = HashSet::with_capacity(self.known.len());
        for (f, _) in &ledger.entries {
            if DVec3::from_array(f.pos).distance_squared(pos) > 80. * 80. {
                continue;
            }
            visible.insert(f.id);
            if !self.known.contains(&f.id) {
                add.push(*f);
            }
        }
        let remove: Vec<u32> = self.known.difference(&visible).copied().collect();
        if !reset
            && add.is_empty()
            && remove.is_empty()
            && (visible.is_empty()
                || self.last == Some(ledger.tick)
                || !ledger
                    .tick
                    .is_multiple_of(if ledger.fading { 2 } else { 5 }))
        {
            return None;
        }
        self.known = visible;
        self.last = Some(ledger.tick);
        Some(TrailDelta {
            generation: self.generation,
            sequence: ledger.tick,
            clock: ledger.clock,
            reset,
            add,
            remove,
        })
    }
}

#[derive(Resource, Default)]
pub(crate) struct Ledger {
    tick: u32,
    clock: u32,
    // Observers joining on different ticks must see the same fade samples.
    fading: bool,
    next: u32,
    entries: VecDeque<(Footprint, BlockStateId)>,
    walkers: HashMap<Entity, Stride>,
}

impl Ledger {
    fn advance(&mut self, snow: bool) {
        self.tick = self.tick.wrapping_add(1);
        self.clock = self.clock.wrapping_add(if snow { 9 } else { 2 });
        while self
            .entries
            .front()
            .is_some_and(|(p, _)| self.clock.wrapping_sub(p.born) >= LIFETIME)
        {
            self.entries.pop_front();
        }
        self.fading = self
            .entries
            .front()
            .is_some_and(|(p, _)| self.clock.wrapping_sub(p.born) >= LIFETIME / 2);
    }

    fn push(
        &mut self,
        pos: [f64; 3],
        yaw: f32,
        right: bool,
        ground_y: i32,
        partial: bool,
        state: BlockStateId,
    ) {
        if self.entries.len() >= MAX_FOOTPRINTS {
            self.entries.pop_front();
        }
        self.next = self.next % MAX_ID + 1;
        self.entries.push_back((
            Footprint {
                id: self.next,
                pos,
                yaw,
                ground_y,
                right,
                partial,
                born: self.clock,
            },
            state,
        ));
    }
}

fn support(p: &Footprint) -> BlockPos {
    let [x, _, z] = p.pos;
    BlockPos::new(x.floor() as i32, p.ground_y, z.floor() as i32)
}

fn snowy(blocks: &Blocks, id: BlockStateId) -> Option<f32> {
    let entry = blocks.owner(id)?;
    let name = entry.identifier.as_str();
    match name.rsplit(':').next()? {
        "snow" => {
            let prop = entry.value_of(id, "layers")?;
            (1u8..=8)
                .find(|&n| std::str::from_utf8(&[b'0' + n]).is_ok_and(|s| prop.renders_to(s)))
                .map(|n| f32::from(n) / 8.)
        }
        "snow_block" | "powder_snow" => Some(1.),
        _ => entry
            .value_of(id, "snowy")
            .is_some_and(|v| v.renders_to("true"))
            .then_some(1.),
    }
}

fn floor(
    view: &impl BlockVolume,
    blocks: &Blocks,
    pos: DVec3,
) -> Option<(i32, f64, bool, BlockStateId)> {
    let x = pos.x.floor() as i32;
    let z = pos.z.floor() as i32;
    let base = pos.y.floor() as i32;
    let mut best = None;
    let mut nearest = 0.501;
    for y in [base, base - 1] {
        let Ok(id) = view.block(BlockPos::new(x, y, z)) else {
            continue;
        };
        if id == BlockStateId::AIR {
            continue;
        }
        let snow = snowy(blocks, id);
        let shape = blocks.shape(blocks.state(id).collision_shape);
        let height = sole_height(
            (pos.x - f64::from(x)) as f32,
            (pos.z - f64::from(z)) as f32,
            shape.iter().map(|b| (b.min.to_array(), b.max.to_array())),
        )
        .max(snow.unwrap_or_default());
        let top = f64::from(y) + f64::from(height);
        let error = (top - pos.y).abs();
        if height <= 0. || height > 1.5 || error >= nearest {
            continue;
        }
        let partial = height < 0.995 || shape.len() > 1;
        // A bare slab indoors is not snow. A tread must itself be snow or
        // meet the edge of a bank at that height.
        if snow.is_none()
            && !(partial
                && [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|&(dx, dz)| {
                    [y, y - 1].into_iter().any(|by| {
                        view.block(BlockPos::new(x + dx, by, z + dz))
                            .ok()
                            .and_then(|v| snowy(blocks, v))
                            .is_some_and(|h| (top - f64::from(by) - f64::from(h)).abs() <= 0.51)
                    })
                }))
        {
            continue;
        }
        nearest = error;
        best = Some((y, top, partial, id));
    }
    best
}

type Walkers<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Owner,
        &'static Transform,
        Option<&'static PlayerStanceServerState>,
        Option<&'static PlayerMedical>,
        Option<&'static PlayerPostureState>,
    ),
    (With<Player>, Without<VehicleOccupant>),
>;

#[allow(clippy::too_many_arguments)]
pub(crate) fn publish(
    world: WorldView,
    dimension: Option<Single<Entity, With<Dimension>>>,
    blocks: Option<Res<Blocks>>,
    weather: Option<Res<ServerWeatherState>>,
    mut ledger: ResMut<Ledger>,
    players: Walkers<'_, '_>,
    bodies: Option<Res<crate::medical_plugin::pose::TreatmentBodies>>,
    mut clients: Query<(&Owner, &Transform, &mut TrailSubscriber)>,
    mut writer: MessageWriter<OutboundPlayerPacket>,
) {
    let (Some(view), Some(blocks)) = (dimension.and_then(|d| world.get(*d)), blocks) else {
        return;
    };
    ledger.advance(weather.is_some_and(|w| w.rain_level() > 0.08));
    ledger
        .entries
        .retain(|(f, b)| view.block(support(f)).is_ok_and(|id| id == *b));
    let mut live = HashSet::new();
    for (actor, owner, tf, stance, health, posture) in &players {
        if stance.is_some_and(|s| s.is_rolling() || s.controller.current == PlayerStance::Prone)
            || health.is_some_and(|m| m.0.life_state != sector0_medical::LifeState::Alive)
            || posture.is_some_and(|p| p.is_immobilized())
        {
            continue;
        }
        live.insert(actor);
        let pose = bodies.as_deref().and_then(|b| b.trail_sample(*owner));
        let (pos, yaw, clock) = if let Some(p) = pose {
            (
                DVec3::from_array(p.feet),
                p.yaw - std::f32::consts::PI,
                Some((p.phase, p.sprint)),
            )
        } else {
            (
                DVec3::from_array(tf.translation.to_array()),
                -tf.rotation.yaw().to_radians(),
                None,
            )
        };
        let Some(step) = ledger
            .walkers
            .entry(actor)
            .or_default()
            .sample(pos, yaw, 0.05, clock)
        else {
            continue;
        };
        if stance.is_some_and(|s| s.steady_ground_ticks == 0 && s.last_vert_speed_mps.abs() > 1.5) {
            continue;
        }
        if let Some((y, height, partial, block)) = floor(&view, &blocks, step.sole) {
            ledger.push(
                step.sole.with_y(height).to_array(),
                step.yaw,
                step.right,
                y,
                partial,
                block,
            );
        }
    }
    ledger.walkers.retain(|actor, _| live.contains(actor));
    for (&Owner(session), tf, mut sub) in &mut clients {
        let pos = DVec3::from_array(tf.translation.to_array());
        if !pos.is_finite() {
            continue;
        }
        let Some(delta) = sub.delta(&ledger, pos) else {
            continue;
        };
        if let Some(data) = encode(&delta)
            .ok()
            .and_then(|payload| super::wrap_payload(CHANNEL, &payload))
        {
            writer.write(to(session, PacketPayload::OwnEntityState(data)));
        } else {
            // The next successful transmission must be a complete baseline.
            *sub = TrailSubscriber::new(sub.generation);
            bevy_log::warn!("Rejected local footprint delta");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_nearby_changes_are_sent_and_rejoining_includes_a_lived_stamp() {
        let mut s = TrailSubscriber::new(1);
        let mut l = Ledger::default();
        l.advance(false);
        let spawn = s.delta(&l, DVec3::ZERO).unwrap();
        assert!(spawn.reset && spawn.add.is_empty());
        assert!(s.delta(&l, DVec3::ZERO).is_none());
        l.push([0.3, 1., 2.], 0., false, 0, false, BlockStateId::AIR);
        l.push([500.3, 1., 2.], 0., false, 0, false, BlockStateId::AIR);
        l.advance(false);
        let step = s.delta(&l, DVec3::ZERO).unwrap();
        assert!(!step.reset);
        assert_eq!(step.add.len(), 1);
        assert!(s.delta(&l, DVec3::ZERO).is_none());
        let joined = TrailSubscriber::new(2).delta(&l, DVec3::ZERO).unwrap();
        assert!(joined.reset);
        assert_eq!(joined.add, step.add);
        assert_eq!(joined.clock.wrapping_sub(joined.add[0].born), 2);
        l.advance(true);
        let far = s.delta(&l, DVec3::X * 500.).unwrap();
        assert_eq!(far.remove, [step.add[0].id]);
        assert_eq!(far.add.len(), 1);
        assert_ne!(far.add[0].id, step.add[0].id);
        l.entries.clear();
        assert_eq!(
            s.delta(&l, DVec3::X * 500.).unwrap().remove,
            [far.add[0].id]
        );
    }

    #[test]
    fn new_observers_and_walkers_share_the_same_fade_tick() {
        let mut ledger = Ledger::default();
        ledger.push([1., 0.5, 2.], 0., true, 0, true, BlockStateId::AIR);
        let mut walker = TrailSubscriber::new(1);
        let mut observer = TrailSubscriber::new(2);
        ledger.advance(false);
        walker.delta(&ledger, DVec3::ZERO).unwrap();
        ledger.advance(false);
        ledger.advance(false);
        observer.delta(&ledger, DVec3::ZERO).unwrap();
        ledger.advance(false);
        ledger.advance(false);
        let a = walker.delta(&ledger, DVec3::ZERO).unwrap();
        let b = observer.delta(&ledger, DVec3::ZERO).unwrap();
        assert_eq!(a.clock, b.clock);
        assert!(a.add.is_empty() && b.add.is_empty());
        assert!(walker.delta(&ledger, DVec3::ZERO).is_none());
    }

    #[test]
    fn lifetime_cap_wrap_and_fast_snow() {
        let mut trail = Ledger {
            clock: u32::MAX - 4,
            ..Default::default()
        };
        for _ in 0..MAX_FOOTPRINTS + 17 {
            trail.push([1., 0.5, 2.], 0., true, 0, true, BlockStateId::AIR);
        }
        assert_eq!(trail.entries.len(), MAX_FOOTPRINTS);
        for _ in 0..199 {
            trail.advance(true);
        }
        assert_eq!(trail.entries.len(), MAX_FOOTPRINTS);
        trail.advance(true);
        assert!(trail.entries.is_empty());
        trail.push([1., 0.5, 2.], 0., true, 0, true, BlockStateId::AIR);
        for _ in 0..899 {
            trail.advance(false);
        }
        assert_eq!(trail.entries.len(), 1);
        trail.advance(false);
        assert!(trail.entries.is_empty());
    }
}
