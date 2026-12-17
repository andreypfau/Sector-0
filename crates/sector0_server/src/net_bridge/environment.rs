//! Per-dimension visual state. No client can create or relocate a cloud here.
mod voxel_fog;
use super::wrap_payload;
use crate::destruct_plugin::BlastWaveNotification;
use crate::vehicle_plugin::SmokeClouds;
use bevy_ecs::message::{MessageCursor, Messages};
use bevy_ecs::prelude::{Component, MessageWriter, Query, Res, ResMut, Resource};
use bevy_ecs::prelude::{Entity, Local, Single, With};
use glam::IVec3;
use mcrs_minecraft_block::definition::{BlockStateFlags, Blocks};
use mcrs_minecraft_engine_shared::{OutboundPlayerPacket, PacketPayload, to};
use mcrs_minecraft_engine_world::world::{dimension::Dimension, storage::view::WorldView};
use mcrs_minecraft_engine_world::{session::Owner, world_seed::WorldSeed};
use mcrs_minecraft_resource::{ResourceLocation, rl};
use mcrs_minecraft_volume::BlockVolume;
use mcrs_voxel::{BlockPos, BlockStateId};
use sector0_protocol::codec::environment::encode;
use sector0_protocol::{
    EnvironmentCloud, EnvironmentSnapshot, SmokeCloudMsg, limits::MAX_ENVIRONMENT_CLOUDS,
};
use std::collections::HashMap;
use voxel_fog::{Ripple, Volume};

/// Per-tick queue of bullet and heavy projectile segments recorded before same-tick despawn
/// so `environment::publish` carves CS2-style smoke tunnels even for close-range hits.
#[derive(Resource, Default)]
pub(crate) struct PendingSmokeRipples(pub Vec<(glam::DVec3, glam::DVec3)>);

impl PendingSmokeRipples {
    pub(crate) fn push_streak(&mut self, a: glam::DVec3, b: glam::DVec3) {
        if self.0.len() < 160 && a.is_finite() && b.is_finite() && a.distance_squared(b) > 1e-6 {
            self.0.push((a, b));
        }
    }
}

pub(super) const CHANNEL: ResourceLocation<'static> = rl!("sector0:environment_v1");

#[derive(Component)]
pub(crate) struct Subscriber {
    pub(crate) generation: u32,
    last: Option<(u32, u32)>,
}
impl Subscriber {
    pub(super) fn new(generation: u32) -> Self {
        Self {
            generation,
            last: None,
        }
    }

    fn due(&mut self, clock: &EnvironmentClock) -> bool {
        if let Some((tick, revision)) = self.last
            && revision == clock.revision
            && (clock.ages.is_empty() || clock.tick.wrapping_sub(tick) < 4)
        {
            return false;
        }
        self.last = Some((clock.tick, clock.revision));
        true
    }
}

// Fixed mixer and a domain tag keep the cosmetic field stable across processes.
// We only publish a 32-bit derivative, never the generator's u64.
fn decoration(seed: u64) -> u32 {
    let mut x = seed ^ u64::from_be_bytes(*b"s0/grove");
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
    ((x ^ (x >> 31)) >> 32) as u32
}

const BLAST_SMOKE_CLOUD_ID_BIT: u32 = 0x8000_0000;
const BLAST_SMOKE_BURST_IMMUNE_TICKS: u16 = 2;
#[cfg(test)]
const REPLENISHED_BLAST_SMOKE_MAX_AGE_TICKS: u16 = 20;

fn is_blast_smoke_cloud(cloud_id: u32, vehicle_id: u32) -> bool {
    (cloud_id & BLAST_SMOKE_CLOUD_ID_BIT) != 0 && vehicle_id == 0
}

#[derive(Resource, Default)]
pub(crate) struct EnvironmentClock {
    tick: u32,
    revision: u32,
    ages: HashMap<u32, u16>,
    fields: HashMap<u32, Volume>,
    burst_immune_ticks: HashMap<u32, u8>,
}

impl EnvironmentClock {
    /// Refreshes an existing explosion smoke cloud merged with a new overlapping detonation:
    /// clears prior carved holes, caps age so opacity/underglow refresh without shrinking,
    /// grants brief immunity to the replenishing detonation's own `Ripple::Burst`, and bumps revision.
    #[cfg(test)]
    pub(crate) fn replenish_blast_cloud(&mut self, cloud_id: u32) {
        self.fields.remove(&cloud_id);
        if let Some(age) = self.ages.get_mut(&cloud_id) {
            *age = (*age).min(REPLENISHED_BLAST_SMOKE_MAX_AGE_TICKS);
        }
        self.burst_immune_ticks
            .insert(cloud_id, BLAST_SMOKE_BURST_IMMUNE_TICKS as u8);
        self.revision = self.revision.wrapping_add(1);
    }
    /// Integrates optical depth along `[from, to]` against active 8×8×8 smoke volumes
    /// using the authoritative 8×8×8 density mask and thermal flag shared with the client renderer.
    pub(crate) fn smoke_optical_depth(
        &self,
        raw: &SmokeClouds,
        from: glam::DVec3,
        to: glam::DVec3,
        thermal: bool,
    ) -> f32 {
        let seg = to - from;
        let len = seg.length();
        if !len.is_finite() || len <= 1e-4 {
            return 0.0;
        }
        let dir = seg / len;
        let mut tau = 0.0_f32;
        for c in raw.0.iter().take(MAX_ENVIRONMENT_CLOUDS) {
            if c.remaining_s <= 0.0 || !c.center.is_finite() || c.radius_m <= 0.0 {
                continue;
            }
            if thermal && !c.blocks_thermal {
                continue;
            }
            // Match the 8x8x8 density envelope so freshly deployed smoke conceals immediately
            // while still honoring wall-occluded zero-density cells via `sample_density`.
            let r = f64::from(c.radius_m);
            let to_c = c.center - from;
            let mid = to_c.dot(dir);
            let lat = to_c - dir * mid;
            let chord = r * r - lat.length_squared();
            if chord <= 0.0 {
                continue;
            }
            let half = chord.sqrt();
            let t0 = (mid - half).max(0.0);
            let t1 = (mid + half).min(len);
            if t1 <= t0 {
                continue;
            }
            let weight = (c.remaining_s * 1.6).clamp(0.0, 1.0);
            let step = (t1 - t0) / 6.0;
            let vol = self.fields.get(&c.cloud_id);
            for j in 0..6 {
                let p = from + dir * (t0 + (j as f64 + 0.5) * step);
                let norm_r = ((p - c.center).length() / r) as f32;
                let falloff = (1.0 - ((norm_r - 0.37) / 0.50).clamp(0.0, 1.0)).powi(2);
                let mask = vol.map_or(1.0, |v| v.sample_density(c.center, c.radius_m, p));
                tau += weight * falloff * mask * step as f32 * 0.85;
            }
        }
        tau
    }

    /// Returns the earliest distance along `(origin, dir)` up to `max_dist` where smoke reaches
    /// opaque LRF/designator optical density (`tau >= 0.35`).
    pub(crate) fn first_smoke_hit(
        &self,
        raw: &SmokeClouds,
        origin: glam::DVec3,
        dir: glam::DVec3,
        max_dist: f64,
        thermal: bool,
    ) -> Option<f64> {
        let mut best: Option<f64> = None;
        for c in raw.0.iter().take(MAX_ENVIRONMENT_CLOUDS) {
            if c.remaining_s <= 0.0 || !c.center.is_finite() || c.radius_m <= 0.0 {
                continue;
            }
            if thermal && !c.blocks_thermal {
                continue;
            }
            // Match the 8x8x8 volume envelope so fresh defensive smoke blocks LRF immediately
            // while still honoring wall-occluded zero-density cells via `sample_density`.
            let r = f64::from(c.radius_m);
            let oc = c.center - origin;
            let mid = oc.dot(dir);
            if mid < -r {
                continue;
            }
            let lat = oc - dir * mid;
            let chord = r * r - lat.length_squared();
            if chord <= 0.0 {
                continue;
            }
            let half = chord.sqrt();
            let t0 = (mid - half).max(0.0);
            let t1 = (mid + half).min(max_dist);
            if t1 <= t0 {
                continue;
            }
            let vol = self.fields.get(&c.cloud_id);
            let step = (t1 - t0) / 6.0;
            let mut local_tau = 0.0_f32;
            for j in 0..6 {
                let at = t0 + (j as f64 + 0.5) * step;
                let p = origin + dir * at;
                let mask = vol.map_or(1.0, |v| v.sample_density(c.center, c.radius_m, p));
                local_tau += mask * step as f32 * 0.65;
                if local_tau >= 0.35 {
                    if best.is_none_or(|b| at < b) {
                        best = Some(at);
                    }
                    break;
                }
            }
        }
        best
    }

    fn advance(&mut self, raw: &SmokeClouds) {
        self.tick = self.tick.wrapping_add(1);
        let before = self.ages.len();
        self.ages.retain(|id, _| {
            raw.0
                .iter()
                .take(MAX_ENVIRONMENT_CLOUDS)
                .any(|c| c.cloud_id == *id)
        });
        let retained = self.ages.len();
        for cloud in raw.0.iter().take(MAX_ENVIRONMENT_CLOUDS) {
            let age = self.ages.entry(cloud.cloud_id).or_default();
            *age = age.saturating_add(1);
        }
        if before != retained || retained != self.ages.len() {
            self.revision = self.revision.wrapping_add(1);
        }
    }

    fn refresh(
        &mut self,
        raw: &SmokeClouds,
        mut solid: impl FnMut(IVec3) -> bool,
        ripples: &[Ripple],
        preview: bool,
    ) {
        self.fields.retain(|id, _| self.ages.contains_key(id));
        self.burst_immune_ticks
            .retain(|id, rem| self.ages.contains_key(id) && *rem > 0);
        let mut changed = false;
        for c in raw.0.iter().take(MAX_ENVIRONMENT_CLOUDS) {
            let Some(&age) = self.ages.get(&c.cloud_id) else {
                continue;
            };
            let mut freshly_created = false;
            let v = self.fields.entry(c.cloud_id).or_insert_with(|| {
                freshly_created = true;
                Volume::new(c.center)
            });
            changed |= v.recover();
            // Phase the small neighbourhood queries so a whole group does not
            // keep refreshing on the same tick.
            if freshly_created || age == 1 || self.tick.wrapping_add(c.cloud_id).is_multiple_of(6) {
                changed |= v.terrain(c.center, c.radius_m, &mut solid);
            }
            // Do not let an explosion's own BlastWaveNotification erase its freshly spawned
            // or just-replenished blast-smoke lobes while keeping older/grenade clouds clearable.
            let burst_immune = is_blast_smoke_cloud(c.cloud_id, c.vehicle_id)
                && (age <= BLAST_SMOKE_BURST_IMMUNE_TICKS
                    || self.burst_immune_ticks.contains_key(&c.cloud_id));
            for &ripple in ripples {
                if burst_immune && matches!(ripple, Ripple::Burst(_)) {
                    continue;
                }
                changed |= v.imprint(c.center, c.radius_m, ripple);
            }
            if let std::collections::hash_map::Entry::Occupied(mut e) =
                self.burst_immune_ticks.entry(c.cloud_id)
            {
                let rem = e.get_mut();
                *rem = rem.saturating_sub(1);
                if *rem == 0 {
                    e.remove();
                }
            }
            #[cfg(debug_assertions)]
            if preview {
                // Visual pulses in the private QA scene. No gameplay action
                // is synthesized, and these cannot be triggered by a client.
                if age == 120 {
                    let p = c.center;
                    changed |= v.imprint(
                        p,
                        c.radius_m,
                        Ripple::Streak(p - 5. * glam::DVec3::Z, p + 5. * glam::DVec3::Z),
                    );
                }
                if age == 200 {
                    changed |= v.imprint(c.center, c.radius_m, Ripple::Burst(c.center));
                }
            }
        }
        #[cfg(not(debug_assertions))]
        let _ = preview;
        if changed {
            self.revision = self.revision.wrapping_add(1);
        }
    }

    fn snapshot(&self, raw: &SmokeClouds, generation: u32, decor: u32) -> EnvironmentSnapshot {
        let clouds = raw
            .0
            .iter()
            .take(MAX_ENVIRONMENT_CLOUDS)
            .filter_map(|c| {
                let age_ticks = *self.ages.get(&c.cloud_id)?;
                let event = SmokeCloudMsg {
                    cloud_id: c.cloud_id,
                    vehicle_id: c.vehicle_id,
                    center: c.center.to_array(),
                    velocity: c.velocity.to_array(),
                    radius_m: c.radius_m,
                    duration_s: c.remaining_s + f32::from(age_ticks) * 0.05,
                    blocks_thermal: c.blocks_thermal,
                };
                Some(EnvironmentCloud {
                    event,
                    age_ticks,
                    density: self
                        .fields
                        .get(&c.cloud_id)
                        .and_then(Volume::grid)
                        .map(|g| Box::new(*g)),
                })
            })
            .collect();
        EnvironmentSnapshot {
            generation,
            sequence: self.tick,
            decor,
            clouds,
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn publish(
    seed: Option<Res<WorldSeed>>,
    world: WorldView,
    dimension: Option<Single<Entity, With<Dimension>>>,
    blocks: Option<Res<Blocks>>,
    bursts: Option<Res<Messages<BlastWaveNotification>>>,
    mut cursor: Local<MessageCursor<BlastWaveNotification>>,
    mut pending_ripples: Option<ResMut<PendingSmokeRipples>>,
    transients: Query<&crate::weapon_plugin::ActiveSmallArmsBullet>,
    mut seen: Local<HashMap<IVec3, bool>>,
    raw: Res<SmokeClouds>,
    mut clock: ResMut<EnvironmentClock>,
    mut subs: Query<(&Owner, &mut Subscriber)>,
    mut writer: MessageWriter<OutboundPlayerPacket>,
) {
    clock.advance(&raw);
    let mut ripples = Vec::new();
    if let Some(bursts) = bursts {
        for event in cursor.read(&bursts) {
            if !clock.ages.is_empty() && ripples.len() < 64 {
                ripples.push(Ripple::Burst(event.origin));
            }
        }
    }
    if let Some(pending) = pending_ripples.as_deref_mut() {
        if !clock.ages.is_empty() {
            for (a, b) in pending.0.drain(..) {
                if ripples.len() < 192 {
                    ripples.push(Ripple::Streak(a, b));
                }
            }
        } else {
            pending.0.clear();
        }
    }
    if !clock.ages.is_empty() {
        for trail in transients.iter().take(64) {
            let sample = &trail.state.proj;
            if ripples.len() < 224 {
                ripples.push(Ripple::Streak(sample.prev_pos, sample.pos));
            }
        }
    }
    let view = dimension.and_then(|d| world.get(*d));
    seen.clear();
    let solid = |p: IVec3| -> bool {
        *seen.entry(p).or_insert_with(|| {
            let (Some(view), Some(blocks)) = (view.as_ref(), blocks.as_deref()) else {
                return false;
            };
            let Ok(id) = view.block(BlockPos::new(p.x, p.y, p.z)) else {
                // Treat unloaded chunks as open air so distant smoke clouds stay intact
                // instead of zeroing out their 8x8x8 density grid.
                return false;
            };
            id != BlockStateId::AIR
                && blocks
                    .state(id)
                    .flags
                    .contains(BlockStateFlags::IS_SOLID_RENDER)
        })
    };
    #[cfg(debug_assertions)]
    let preview = !raw.0.is_empty() && crate::qa_local::Config::from_env().clouds > 0;
    #[cfg(not(debug_assertions))]
    let preview = false;
    clock.refresh(&raw, solid, &ripples, preview);
    let mut bodies = HashMap::new();
    for (&Owner(session), mut sub) in &mut subs {
        if !sub.due(&clock) {
            continue;
        }
        let generation = sub.generation;
        let body = bodies.entry(generation).or_insert_with(|| {
            let decor = seed.as_deref().map_or(0, |s| decoration(s.0));
            let snapshot = clock.snapshot(&raw, generation, decor);
            match encode(&snapshot) {
                Ok(bytes) => wrap_payload(CHANNEL, &bytes),
                Err(err) => {
                    bevy_log::warn!(%err,"invalid environment snapshot");
                    None
                }
            }
        });
        if let Some(body) = body {
            writer.write(to(session, PacketPayload::OwnEntityState(body.clone())));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vehicle_plugin::SmokeCloudEntry;
    use glam::{DVec3, Vec3};

    #[test]
    fn idle_sends_once_and_active_clouds_correct_on_join_and_clear() {
        let mut clock = EnvironmentClock::default();
        let mut sub = Subscriber::new(4);
        let mut raw = SmokeClouds::default();
        clock.advance(&raw);
        assert!(sub.due(&clock));
        assert!(!sub.due(&clock));
        raw.0.push(SmokeCloudEntry {
            cloud_id: 8,
            vehicle_id: 9,
            center: DVec3::new(2., 3., 4.),
            velocity: Vec3::ZERO,
            radius_m: 2.,
            remaining_s: 9.95,
            blocks_thermal: true,
        });
        clock.advance(&raw);
        assert!(sub.due(&clock));
        raw.0[0].remaining_s = 9.9;
        clock.advance(&raw);
        assert!(!sub.due(&clock));
        assert!(Subscriber::new(9).due(&clock));
        let snapshot = clock.snapshot(&raw, 9, 123);
        assert_eq!(snapshot.clouds[0].age_ticks, 2);
        assert!((snapshot.clouds[0].event.duration_s - 10.).abs() < 1e-5);
        // Solid wall blocks smoke propagation into the behind-wall half, reducing optical depth there.
        clock.refresh(&raw, |p| p.x == 3, &[], false);
        let front_tau = clock.smoke_optical_depth(
            &raw,
            DVec3::new(1.5, 3., 0.),
            DVec3::new(1.5, 3., 8.),
            false,
        );
        let behind_wall_tau = clock.smoke_optical_depth(
            &raw,
            DVec3::new(3.6, 3., 0.),
            DVec3::new(3.6, 3., 8.),
            false,
        );
        assert!(
            front_tau >= 0.45 && behind_wall_tau < 0.05,
            "smoke LOS must respect wall-occluded 8x8x8 volume: front={front_tau} behind={behind_wall_tau}"
        );
        assert_eq!(snapshot.clouds[0].event.center, [2., 3., 4.]);
        assert_eq!(
            sector0_protocol::codec::environment::decode(&encode(&snapshot).unwrap()).unwrap(),
            snapshot
        );
        raw.0.clear();
        clock.advance(&raw);
        assert!(sub.due(&clock));
        assert!(clock.snapshot(&raw, 9, 123).clouds.is_empty());
        assert!(!sub.due(&clock));
    }

    #[test]
    fn published_grid_survives_late_join_and_disappears_with_its_source() {
        let mut clock = EnvironmentClock::default();
        let mut raw = SmokeClouds::default();
        let p = DVec3::splat(0.5);
        raw.0.push(SmokeCloudEntry {
            cloud_id: 17,
            vehicle_id: 0,
            center: p,
            velocity: Vec3::ZERO,
            radius_m: 4.,
            remaining_s: 12.,
            blocks_thermal: true,
        });
        clock.advance(&raw);
        clock.refresh(&raw, |_| false, &[Ripple::Burst(p)], false);
        let one = clock.snapshot(&raw, 3, 7);
        let late = clock.snapshot(&raw, 4, 7);
        assert!(one.clouds[0].density.is_some());
        assert_eq!(one.clouds, late.clouds);
        assert_eq!(
            sector0_protocol::codec::environment::decode(&encode(&late).unwrap()).unwrap(),
            late
        );
        let mut sub = Subscriber::new(1);
        assert!(sub.due(&clock));
        clock.advance(&raw);
        clock.refresh(
            &raw,
            |_| false,
            &[Ripple::Streak(p - 3. * DVec3::Z, p + 3. * DVec3::Z)],
            false,
        );
        assert!(sub.due(&clock));
        raw.0.clear();
        clock.advance(&raw);
        clock.refresh(&raw, |_| false, &[], false);
        assert!(clock.fields.is_empty());
        assert!(clock.snapshot(&raw, 4, 7).clouds.is_empty());
    }

    #[test]
    fn forest_uses_a_stable_derivative_of_both_seed_halves() {
        let value = decoration(123);
        assert_eq!(decoration(123), value);
        assert_ne!(value, 123);
        assert_ne!(value, decoration((1 << 48) + 123));
        assert_ne!(value, decoration(122));
    }

    #[test]
    fn young_blast_smoke_ignores_own_burst_while_older_and_grenade_smoke_are_cleared() {
        let mut clock = EnvironmentClock::default();
        let mut raw = SmokeClouds::default();
        let p = DVec3::new(10.0, 64.0, -5.0);
        let blast_id = BLAST_SMOKE_CLOUD_ID_BIT | 0x42;
        raw.0.push(SmokeCloudEntry {
            cloud_id: blast_id,
            vehicle_id: 0,
            center: p,
            velocity: Vec3::ZERO,
            radius_m: 8.5,
            remaining_s: 20.0,
            blocks_thermal: false,
        });
        raw.0.push(SmokeCloudEntry {
            cloud_id: 42,
            vehicle_id: 0,
            center: p,
            velocity: Vec3::ZERO,
            radius_m: 5.5,
            remaining_s: 15.0,
            blocks_thermal: true,
        });

        // Tick 1 (age == 1): same-tick explosion Ripple::Burst must NOT erase its own blast smoke,
        // while a tactical smoke grenade at the same spot IS blown apart immediately.
        clock.advance(&raw);
        clock.refresh(&raw, |_| false, &[Ripple::Burst(p)], false);
        let snap1 = clock.snapshot(&raw, 1, 0);
        assert_eq!(snap1.clouds[0].age_ticks, 1);
        assert!(
            snap1.clouds[0].density.is_none(),
            "fresh blast smoke (age=1) must not be erased by its own Ripple::Burst"
        );
        assert!(
            snap1.clouds[1].density.is_some(),
            "grenade smoke must still be cleared by a nearby Ripple::Burst"
        );

        // Tick 2 (age == 2): still protected from spawn-window burst ripple.
        clock.advance(&raw);
        clock.refresh(&raw, |_| false, &[Ripple::Burst(p)], false);
        let snap2 = clock.snapshot(&raw, 1, 0);
        assert_eq!(snap2.clouds[0].age_ticks, 2);
        assert!(
            snap2.clouds[0].density.is_none(),
            "young blast smoke (age=2) must not be erased by Ripple::Burst"
        );

        // Tick 3 (age == 3): older blast smoke IS rippled/cleared by subsequent nearby blasts.
        clock.advance(&raw);
        clock.refresh(&raw, |_| false, &[Ripple::Burst(p)], false);
        let snap3 = clock.snapshot(&raw, 1, 0);
        assert_eq!(snap3.clouds[0].age_ticks, 3);
        let cleared_grid = snap3.clouds[0]
            .density
            .as_deref()
            .expect("older blast smoke (age>2) must be cleared by subsequent Ripple::Burst");
        assert!(
            cleared_grid.iter().any(|&v| v < 64),
            "burst ripple should carve low-density cells in older blast smoke"
        );

        // Replenishing an aged/carved blast cloud clears old holes, refreshes age, and protects it
        // from the replenishing detonation's own Ripple::Burst for 2 ticks before normal carving resumes.
        for _ in 0..50 {
            clock.advance(&raw);
        }
        assert_eq!(clock.snapshot(&raw, 1, 0).clouds[0].age_ticks, 53);
        let rev_before = clock.revision;
        clock.replenish_blast_cloud(blast_id);
        assert_ne!(clock.revision, rev_before);

        clock.advance(&raw);
        clock.refresh(&raw, |_| false, &[Ripple::Burst(p)], false);
        let snap_rep = clock.snapshot(&raw, 1, 0);
        assert!(
            snap_rep.clouds[0].density.is_none(),
            "replenished blast cloud must restore density and ignore the replenishing Ripple::Burst"
        );
        assert_eq!(
            snap_rep.clouds[0].age_ticks,
            REPLENISHED_BLAST_SMOKE_MAX_AGE_TICKS + 1
        );
        assert_eq!(
            sector0_protocol::codec::environment::decode(&encode(&snap_rep).unwrap()).unwrap(),
            snap_rep
        );

        // Second immunity tick still protects; third tick resumes normal Ripple::Burst clearing.
        clock.advance(&raw);
        clock.refresh(&raw, |_| false, &[Ripple::Burst(p)], false);
        assert!(clock.snapshot(&raw, 1, 0).clouds[0].density.is_none());
        clock.advance(&raw);
        clock.refresh(&raw, |_| false, &[Ripple::Burst(p)], false);
        assert!(
            clock.snapshot(&raw, 1, 0).clouds[0].density.is_some(),
            "blast cloud must become clearable again after replenish immunity expires"
        );
    }
}
