//! Synchronise recorded contacts with the same stride that drives the visible boots.
use super::{
    InfantryControlState, InterfaceCue, LifeStateKind, Sector0ClientWorldState, SpatialSound,
    propagation::Terrain,
};
use crate::render::geo_gbuffer::PeerRig;
use bevy::prelude::*;
use glam::DVec3;
use mcrs_minecraft_block::definition::Blocks;
use mcrs_minecraft_client_world::{column_store::ColumnStore, joined_game::JoinedGame};
use mcrs_minecraft_entity_render::EntityClock;
use mcrs_minecraft_entity_visual::Motion;
use sector0_weapons::PlayerStance;
use std::{
    collections::HashMap,
    f32::consts::{PI, TAU},
};

#[derive(Clone, Copy, PartialEq, Debug)]
enum Surface {
    Stone,
    Wood,
    Grass,
    Dirt,
    Sand,
    Metal,
}

impl Surface {
    pub(crate) fn from_block(name: &str) -> Self {
        let any = |parts: &[&str]| parts.iter().any(|part| name.contains(part));
        if name.contains("sandstone") {
            Self::Stone
        } else if any(&["sand", "snow"]) {
            Self::Sand
        } else if any(&["grass", "moss", "leaves", "wool", "carpet", "hay_block"]) {
            Self::Grass
        } else if any(&[
            "dirt", "gravel", "mud", "clay", "farmland", "podzol", "path", "soil",
        ]) {
            Self::Dirt
        } else if any(&[
            "planks", "wood", "log", "oak", "spruce", "birch", "acacia", "mangrove", "cherry",
            "jungle", "bamboo", "warped", "crimson",
        ]) {
            Self::Wood
        } else if any(&["iron", "copper", "anvil", "steel", "metal", "gold_block"]) {
            Self::Metal
        } else {
            Self::Stone
        }
    }

    fn clips(self, prone: bool) -> &'static [&'static str] {
        macro_rules! walk {
            ($kind:literal) => {
                &[
                    concat!("player/steps/", $kind, "_1.ogg"),
                    concat!("player/steps/", $kind, "_2.ogg"),
                    concat!("player/steps/", $kind, "_3.ogg"),
                    concat!("player/steps/", $kind, "_4.ogg"),
                ]
            };
        }
        macro_rules! crawl {
            ($kind:literal) => {
                &[
                    concat!("player/crawl_", $kind, "_1.ogg"),
                    concat!("player/crawl_", $kind, "_2.ogg"),
                    concat!("player/crawl_", $kind, "_3.ogg"),
                ]
            };
        }
        match (self, prone) {
            (Self::Stone | Self::Metal, false) => walk!("stone"),
            (Self::Wood, false) => walk!("wood"),
            (Self::Dirt | Self::Sand, false) => walk!("dirt"),
            (Self::Grass, false) => walk!("grass"),
            (Self::Stone, true) => crawl!("stone"),
            (Self::Wood, true) => crawl!("wood"),
            (Self::Grass, true) => crawl!("grass"),
            (Self::Dirt, true) => crawl!("dirt"),
            (Self::Sand, true) => crawl!("sand"),
            (Self::Metal, true) => crawl!("metal"),
        }
    }
}

pub(crate) fn block_sound_clip(block_name: &str, seed: u32) -> &'static str {
    if block_name.contains("glass") || block_name.contains("ice") {
        return "weapon/impact_glass.ogg";
    }
    let clips = Surface::from_block(block_name).clips(false);
    clips[(seed as usize) % clips.len()]
}

#[derive(Default)]
pub(super) struct Pace {
    previous: Option<(DVec3, f32)>,
    variant: usize,
    seen: bool,
}

impl Pace {
    fn contact(&mut self, pos: DVec3, phase: f32, enabled: bool, sprint: f32) -> bool {
        let phase = phase + sector0_medical::body_pose::gait::touchdown(sprint);
        self.seen = true;
        if !enabled || !pos.is_finite() || !phase.is_finite() {
            self.previous = None;
            return false;
        }
        let Some((last, before)) = self.previous.replace((pos, phase)) else {
            return false;
        };
        // Touchdown precedes full weight transfer. A phase wrap is one
        // contact, never a burst of missed sounds after a long frame.
        let advance = (phase - before).rem_euclid(TAU);
        pos.distance_squared(last) < 1.44 && advance < PI && before.rem_euclid(PI) + advance >= PI
    }

    fn pick(&mut self, surface: Surface, prone: bool, seed: u32) -> Option<&'static str> {
        let clips = surface.clips(prone);
        let step = 1 + (seed ^ seed.rotate_right(11)) as usize % (clips.len() - 1);
        self.variant = (self.variant + step) % clips.len();
        clips.get(self.variant).copied()
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn emit(
    mut walkers: Local<HashMap<u32, Pace>>,
    mut limp_step_count: Local<u32>,
    time: Res<Time>,
    clock: Option<Res<EntityClock>>,
    world: Res<Sector0ClientWorldState>,
    columns: Option<Res<ColumnStore>>,
    blocks: Option<Res<Blocks>>,
    infantry: Option<Res<InfantryControlState>>,
    joined: Query<&JoinedGame>,
    peers: Query<(&PeerRig, &Motion)>,
    mut sounds: MessageWriter<SpatialSound>,
    mut cues: MessageWriter<InterfaceCue>,
) {
    let Some(me) = joined
        .iter()
        .next()
        .and_then(|j| u32::try_from(j.player_id).ok())
    else {
        walkers.clear();
        return;
    };
    let terrain = Terrain(columns.as_deref().zip(blocks.as_deref()));
    let seed = time.elapsed().subsec_nanos();
    let mut visit = |id, feet: DVec3, phase, enabled, sprint: f32, stance| {
        let walker = walkers.entry(id).or_default();
        if !walker.contact(feet, phase, enabled, sprint)
            || world
                .player_medical
                .get(&id)
                .is_some_and(|s| s.life_state == LifeStateKind::Dead)
            || world.find_player_seat(id).is_some()
        {
            return;
        }
        let cell = (feet - DVec3::Y * 0.08).floor().as_ivec3();
        let Some((name, _)) = terrain.surface(cell) else {
            return;
        };
        if name == "water" || name == "lava" {
            return;
        }
        let prone = stance == PlayerStance::Prone;
        let surface = Surface::from_block(name);
        let Some(clip) = walker.pick(surface, prone, seed ^ id.wrapping_mul(2654435761)) else {
            return;
        };
        let gain = match stance {
            PlayerStance::Standing => 0.49 + 0.16 * sprint,
            PlayerStance::Crouching => 0.2,
            PlayerStance::Prone => 0.62,
        };
        sounds.write(SpatialSound {
            npc_fall: None,
            clip: clip.into(),
            pos: feet + DVec3::Y * 0.1,
            gain,
            rate: 1.,
        });
        if id == me
            && stance != PlayerStance::Prone
            && let Some(det) = world.player_medical_detailed.get(&me)
            && det.limp_mode > 0
            && det.painkiller_strength < 0.70
            && det.adrenaline_s <= 0.0
        {
            *limp_step_count = limp_step_count.wrapping_add(1);
            let trigger = if det.limp_mode >= 3 {
                (*limp_step_count).is_multiple_of(2)
            } else {
                (*limp_step_count).is_multiple_of(3)
            };
            if trigger {
                let grunt = [
                    "med/voice/limp_step_grunt_1.ogg",
                    "med/voice/limp_step_grunt_2.ogg",
                    "med/voice/limp_step_grunt_3.ogg",
                ][(*limp_step_count as usize) % 3];
                cues.write(InterfaceCue {
                    clip: grunt,
                    gain: if det.limp_mode >= 3 { 0.62 } else { 0.46 },
                    rate: 0.94 + ((*limp_step_count % 4) as f32) * 0.03,
                });
            }
        }
    };
    if let Some(inf) = infantry.as_deref() {
        visit(
            me,
            inf.last_ground.unwrap_or_default(),
            inf.walk_bob_phase,
            inf.last_ground.is_some()
                && inf.preview_speed().is_none()
                && inf.roll.is_none()
                && inf.parkour.is_none(),
            inf.sprint_blend_01,
            inf.stance,
        );
    }
    let partial = clock.as_deref().map_or(1., |c| c.partial_tick);
    for (rig, motion) in &peers {
        if rig.eid == me {
            continue;
        }
        let pos = DVec3::from_array(motion.frame_position(partial).to_array());
        let (phase, sprint, walking) = rig.stride_audio();
        let stance = match world.player_stances.get(&rig.eid).map(|p| p.stance) {
            Some(1) => PlayerStance::Crouching,
            Some(2) => PlayerStance::Prone,
            _ => PlayerStance::Standing,
        };
        visit(
            rig.eid,
            pos,
            phase,
            walking && motion.on_ground && !motion.in_water,
            sprint,
            stance,
        );
    }
    walkers.retain(|_, pace| std::mem::take(&mut pace.seen));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contacts_follow_the_animation_at_all_render_rates() {
        for hz in [30, 60, 144] {
            let mut pace = Pace::default();
            let hits = (0..=hz * 4)
                .filter(|&frame| {
                    let t = frame as f32 / hz as f32;
                    pace.contact(
                        DVec3::X * f64::from(t * 4.3),
                        (t * crate::infantry::camera::stride_rate(4.3, 0.)).rem_euclid(TAU),
                        true,
                        0.,
                    )
                })
                .count();
            assert_eq!(hits, 16);
            assert!(!pace.contact(DVec3::ZERO, 0., true, 0.));
            assert!(!pace.contact(DVec3::ZERO, 1.56, true, 0.));
            assert!(!pace.contact(DVec3::ZERO, 1.57, false, 0.));
            assert!(!pace.contact(DVec3::ZERO, 1.58, true, 0.));
            for _ in 0..hz {
                assert!(!pace.contact(DVec3::ZERO, 1.58, true, 0.));
            }
        }
    }

    #[test]
    fn running_contact_precedes_the_support_midpoint_and_ignores_stops() {
        let mut pace = Pace::default();
        for hz in [30, 60, 144] {
            pace.previous = None;
            let mut steps = 0;
            for frame in 0..=hz * 4 {
                let t = frame as f32 / hz as f32;
                let travel = t * 5.61;
                let phase = (travel * std::f32::consts::PI / 1.32).rem_euclid(TAU);
                if pace.contact(DVec3::X * f64::from(travel), phase, true, 1.) {
                    steps += 1;
                    let since = travel - (steps as f32 - 0.33) * 1.32;
                    assert!(since >= -0.001 && since <= 5.61 / hz as f32 + 0.001);
                }
            }
            assert_eq!(steps, 17);
        }
    }

    #[test]
    fn each_surface_has_decodable_variations_and_no_immediate_repeat() {
        use kira::sound::static_sound::StaticSoundData;
        let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../client/src/main/resources/assets/sector0/sounds");
        for (name, expected) in [
            ("sandstone", Surface::Stone),
            ("grass_block", Surface::Grass),
            ("gravel", Surface::Dirt),
            ("oak_planks", Surface::Wood),
            ("iron_block", Surface::Metal),
            ("sand", Surface::Sand),
        ] {
            let surface = Surface::from_block(name);
            assert_eq!(surface, expected);
            for prone in [false, true] {
                for path in surface.clips(prone) {
                    let clip = StaticSoundData::from_file(base.join(path)).unwrap();
                    assert!(clip.duration().as_secs_f32() > 0.1);
                    if !prone {
                        assert!(clip.duration().as_secs_f32() < 0.3);
                    }
                }
                let mut pace = Pace::default();
                let mut previous = None;
                for seed in 0..36 {
                    let next = pace.pick(surface, prone, seed);
                    assert!(next.is_some() && next != previous);
                    previous = next;
                }
            }
        }
    }
}
