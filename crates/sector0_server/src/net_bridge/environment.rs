//! Per-dimension visual state. No client can create or relocate a cloud here.
use super::wrap_payload;
use crate::vehicle_plugin::SmokeClouds;
use bevy_ecs::prelude::{Component, MessageWriter, Query, Res, ResMut, Resource};
use mcrs_minecraft_engine_shared::{OutboundPlayerPacket, PacketPayload, to};
use mcrs_minecraft_engine_world::{session::Owner, world_seed::WorldSeed};
use mcrs_minecraft_resource::{ResourceLocation, rl};
use sector0_protocol::codec::environment::encode;
use sector0_protocol::{
    EnvironmentCloud, EnvironmentSnapshot, SmokeCloudMsg, limits::MAX_ENVIRONMENT_CLOUDS,
};
use std::collections::HashMap;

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

#[derive(Resource, Default)]
pub(crate) struct EnvironmentClock {
    tick: u32,
    revision: u32,
    ages: HashMap<u32, u16>,
}

impl EnvironmentClock {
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
                    density: None,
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

pub(crate) fn publish(
    seed: Option<Res<WorldSeed>>,
    raw: Res<SmokeClouds>,
    mut clock: ResMut<EnvironmentClock>,
    mut subs: Query<(&Owner, &mut Subscriber)>,
    mut writer: MessageWriter<OutboundPlayerPacket>,
) {
    clock.advance(&raw);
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
    fn forest_uses_a_stable_derivative_of_both_seed_halves() {
        let value = decoration(123);
        assert_eq!(decoration(123), value);
        assert_ne!(value, 123);
        assert_ne!(value, decoration((1 << 48) + 123));
        assert_ne!(value, decoration(122));
    }
}
