//! Body contacts only. A hand adjusting against the floor must stay quiet.
use super::{
    BlockPos, BlockVolume, Blocks, ColumnStore, DVec3, Particle, ParticleKind, Sector0VfxPool,
    Vec3, solver::Body,
};
use crate::audio::FallSound;
use mcrs_minecraft_block::fluid_keys::Fluid;

#[derive(Default)]
pub(super) struct Landing {
    previous_origin: Option<DVec3>,
    surface_y: Option<f64>,
    cooldown_until: f32,
    last_was_water: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Ground {
    Earth,
    Rock,
    Boards,
    Metal,
    Water,
}

impl Ground {
    fn from_name(name: &str) -> Self {
        if [
            "dirt",
            "grass_block",
            "sand",
            "gravel",
            "mud",
            "soil",
            "clay",
            "podzol",
            "path",
            "snow",
        ]
        .iter()
        .any(|s| name.contains(s))
            && !name.contains("sandstone")
        {
            Self::Earth
        } else if ["iron", "copper", "anvil", "metal", "steel", "gold_block"]
            .iter()
            .any(|s| name.contains(s))
        {
            Self::Metal
        } else if [
            "planks", "wood", "log", "oak", "spruce", "birch", "acacia", "cherry", "mangrove",
            "bamboo", "jungle", "warped", "crimson", "pale_oak",
        ]
        .iter()
        .any(|s| name.contains(s))
        {
            Self::Boards
        } else {
            Self::Rock
        }
    }
    fn clip(self) -> &'static str {
        match self {
            Self::Earth => "player/feedback/fall_earth.ogg",
            Self::Rock => "player/feedback/fall_stone.ogg",
            Self::Boards => "player/feedback/fall_wood.ogg",
            Self::Metal => "player/feedback/fall_metal.ogg",
            Self::Water => "player/feedback/fall_water.ogg",
        }
    }
}

pub(super) struct Hit {
    at: DVec3,
    ground: Ground,
    speed: f32,
}

pub(super) fn wet(cols: &ColumnStore, blocks: &Blocks, point: DVec3) -> bool {
    let v = point.floor().as_ivec3();
    cols.block(BlockPos::new(v.x, v.y, v.z)).is_ok_and(|id| {
        blocks
            .state(id)
            .fluid
            .is_some_and(|f| f.fluid == Fluid::Water.id())
    })
}

impl Landing {
    // A shoulder following the hip is part of the same fall. Crossing into
    // water after hitting a bank is a separate event, even a frame later.
    fn accept(&mut self, ground: Ground, age: f32, y: f64) -> bool {
        let water = ground == Ground::Water;
        // A brief brace or twitch can produce another impulse on the same
        // floor long after the cooldown. Only rearm after a change of level
        // or a transition between the bank and the water.
        if self.last_was_water == water
            && self.surface_y.is_some_and(|last| (last - y).abs() < 0.25)
        {
            return false;
        }
        if age < self.cooldown_until && (!water || self.last_was_water) {
            return false;
        }
        self.surface_y = Some(y);
        self.cooldown_until = age + 0.85;
        self.last_was_water = water;
        true
    }

    pub fn detect(
        &mut self,
        cols: &ColumnStore,
        blocks: &Blocks,
        origin: DVec3,
        body: &mut Body,
        before: [Vec3; 5],
        dt: f32,
    ) -> Option<Hit> {
        let contact = body.impact.take();
        // Server motion can carry the whole resting pose through a water
        // surface. Never sweep a teleport or a newly visible actor.
        let previous = self
            .previous_origin
            .replace(origin)
            .filter(|old| old.distance_squared(origin) <= 4.)
            .unwrap_or(origin);
        if dt <= 0.
            || (body.settled() && previous.y <= origin.y)
            || (body.age < self.cooldown_until && self.last_was_water)
        {
            return None;
        }
        // Sweep across the surface even if one rendered frame spans several physics steps.
        for (i, (a, b)) in before.into_iter().zip(body.landing_points()).enumerate() {
            let speed = ((previous.y - origin.y) as f32 + a.y - b.y) / dt;
            if speed < 0.62 {
                continue;
            }
            let radius = [0.16, 0.16, 0.137, 0.137, 0.25][i];
            let top = previous + a.as_dvec3() - DVec3::Y * radius;
            let bottom = origin + b.as_dvec3() - DVec3::Y * radius;
            let y = top.y.floor();
            if bottom.y <= y && top.y > bottom.y {
                let crossing = top.lerp(bottom, (top.y - y) / (top.y - bottom.y)).with_y(y);
                if wet(cols, blocks, crossing - DVec3::Y * 0.02)
                    && !wet(cols, blocks, crossing + DVec3::Y * 0.02)
                    && self.accept(Ground::Water, body.age, y)
                {
                    return Some(Hit {
                        at: crossing,
                        ground: Ground::Water,
                        speed,
                    });
                }
            }
        }
        let (point, speed) = contact?;
        let at = origin + point.as_dvec3();
        if wet(cols, blocks, at + DVec3::Y * 0.02) {
            return None;
        }
        let v = (at - DVec3::Y * 0.02).floor().as_ivec3();
        let id = cols.block(BlockPos::new(v.x, v.y, v.z)).ok()?;
        let state = blocks.owner(id)?;
        let ground = Ground::from_name(state.identifier.path());
        self.accept(ground, body.age, at.y)
            .then_some(Hit { at, ground, speed })
    }
}

impl Hit {
    pub fn emit(&self, seed: u32, vfx: &mut Sector0VfxPool) -> FallSound {
        let scale = (self.speed / 4.).clamp(0.28, 1.);
        let water = self.ground == Ground::Water;
        if water || self.ground == Ground::Earth {
            let count = if water { 21 } else { 18 };
            for i in 0..count {
                let phase = i as f32 * 2.4 + (seed % 103) as f32;
                let unit = (i as f32 + 0.5) / count as f32;
                let r = (if water { 0.45 } else { 0.85 } + 1.6 * unit) * scale.sqrt();
                let dx = phase.cos();
                let dz = phase.sin();
                let clod = water || i % 3 == 0;
                let radius = if water { 0.13 } else { 0.22 + 0.15 * unit };
                let height = if water { 0.045 } else { 0.085 };
                let y = if water {
                    1.45 + 2.25 * (1. - unit)
                } else if clod {
                    1.6
                } else {
                    0.69
                };
                vfx.push(Particle {
                    pos_world: (self.at + Vec3::new(dx * radius, height, dz * radius).as_dvec3())
                        .to_array(),
                    vel: [dx * r, y * (0.6 + 0.4 * scale), dz * r],
                    size: if clod { 0.035 + 0.041 * unit } else { 0.18 },
                    grow_rate: if clod { -0.025 } else { 0.63 },
                    color_hdr: if water {
                        if i % 3 == 0 {
                            [0.9, 0.97, 1.]
                        } else {
                            [0.39, 0.65, 0.86]
                        }
                    } else if clod {
                        [0.25, 0.16, 0.085]
                    } else {
                        [0.45, 0.34, 0.20]
                    },
                    alpha: if clod { 0.86 } else { 0.52 * scale.sqrt() },
                    kind: if clod {
                        ParticleKind::VoxelClod
                    } else {
                        ParticleKind::Smoke
                    },
                    rot_rad: phase,
                    gravity: if clod { 9.81 } else { 0.44 },
                    drag: if clod { 0.6 } else { 2.1 },
                    age: 0.,
                    lifetime: if water {
                        0.60
                    } else if clod {
                        0.27
                    } else {
                        0.65
                    },
                    soft_fade: 0.06,
                });
            }
        }
        FallSound {
            npc_fall: None,
            clip: (self.ground.clip()).into(),
            pos: self.at,
            gain: 0.42 + 0.50 * scale,
            rate: 0.95 + 0.018 * ((seed % 7) as f32),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sliding_over_the_edge_can_splash_during_ground_cooldown() {
        let mut landing = Landing::default();
        assert!(landing.accept(Ground::Earth, 1., 0.));
        assert!(!landing.accept(Ground::Earth, 1.54, 0.));
        assert!(landing.accept(Ground::Water, 1.55, 0.));
        assert!(!landing.accept(Ground::Water, 1.72, 0.));
        assert!(!landing.accept(Ground::Rock, 1.75, 0.));
        assert!(landing.accept(Ground::Rock, 2.67, 0.));
    }

    #[test]
    fn shoulder_reactions_do_not_replay_a_fall_but_a_lower_floor_does() {
        let mut landing = Landing::default();
        assert!(landing.accept(Ground::Boards, 1., 0.));
        assert!(!landing.accept(Ground::Boards, 2.8, 0.));
        assert!(!landing.accept(Ground::Boards, 4.7, 0.));
        assert!(!landing.accept(Ground::Boards, 7.1, 0.));
        assert!(landing.accept(Ground::Boards, 8.5, -0.5));
        assert!(landing.accept(Ground::Earth, 9.5, -4.));
    }

    #[test]
    fn surfaces_have_separate_cues_and_water_has_no_dust() {
        assert_eq!(Ground::from_name("stone_brick_stairs"), Ground::Rock);
        assert_eq!(Ground::from_name("sandstone"), Ground::Rock);
        assert_eq!(Ground::from_name("oak_planks"), Ground::Boards);
        assert_eq!(Ground::from_name("iron_block"), Ground::Metal);
        assert_eq!(Ground::from_name("grass_block"), Ground::Earth);
        let mut clips = std::collections::HashSet::new();
        for ground in [
            Ground::Earth,
            Ground::Rock,
            Ground::Boards,
            Ground::Metal,
            Ground::Water,
        ] {
            let mut pool = Sector0VfxPool::default();
            let cue = Hit {
                at: DVec3::ZERO,
                ground,
                speed: 3.,
            }
            .emit(3, &mut pool);
            assert!(clips.insert(cue.clip));
            if ground == Ground::Earth {
                // A dust puff born inside a prone torso will be fully occluded.
                let visible = pool
                    .particles
                    .iter()
                    .filter(|p| {
                        matches!(p.kind, ParticleKind::Smoke)
                            && p.pos_world[0].hypot(p.pos_world[2]) > 0.26
                    })
                    .count();
                assert!(visible >= 4, "dust needs to escape both sides of the body");
            }
            assert_eq!(
                pool.particles
                    .iter()
                    .any(|p| matches!(p.kind, ParticleKind::Smoke)),
                ground == Ground::Earth
            );
            assert_eq!(
                !pool.particles.is_empty(),
                matches!(ground, Ground::Water | Ground::Earth)
            );
        }
    }
}
