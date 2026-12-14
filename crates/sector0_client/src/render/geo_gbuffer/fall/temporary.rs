//! A temporary loss of balance belongs to the living avatar. The server
//! still owns position and recovery, so there is no second entity or corpse.
use super::super::avatar::Palette;
use super::{ColumnStore, Pose, Sector0ClientWorldState, solver, terrain};
use glam::{DVec3, Vec3};
use mcrs_minecraft_block::definition::Blocks;
use sector0_protocol::messages::LifeStateKind;

#[derive(Default)]
pub(in crate::render::geo_gbuffer) struct Stumble(sector0_medical::body_pose::balance::Balance);

impl Stumble {
    pub fn state(world: &Sector0ClientWorldState, id: u32) -> (u8, Vec3) {
        let detailed = world.player_medical_detailed.get(&id);
        let life = detailed
            .map(|s| s.life_state)
            .or_else(|| world.player_medical.get(&id).map(|s| s.life_state));
        let (posture, impulse) = detailed
            .map(|s| (s.posture, s.knockdown_impulse))
            .or_else(|| {
                world
                    .peer_medical_visuals
                    .get(&id)
                    .map(|s| (s.posture, s.knockdown_impulse))
            })
            .unwrap_or_default();
        let phase = match life {
            Some(LifeStateKind::Dead) => 0,
            Some(LifeStateKind::Downed) => 1,
            _ => posture,
        };
        (phase, Vec3::from_array(impulse))
    }

    pub fn active(&self) -> bool {
        self.0.active()
    }

    pub fn palette(&self, yaw: f32, slim: bool) -> Option<Box<Palette>> {
        self.0.palette(yaw, slim)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn advance(
        &mut self,
        state: (u8, Vec3),
        pose: Pose,
        slim: bool,
        pos: DVec3,
        yaw: f32,
        dt: f32,
        terrain: Option<(&ColumnStore, &Blocks)>,
    ) {
        self.0.advance(
            state,
            yaw,
            slim,
            dt,
            || solver::start(pose, slim, yaw, None, state.1),
            |body, dt| {
                let Some((cols, blocks)) = terrain else {
                    return;
                };
                let mut solids = Vec::new();
                terrain::collect(cols, blocks, pos, body.bounds(dt), &mut solids);
                if !solids.is_empty() {
                    body.advance_on(dt, &solids);
                }
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sector0_medical::{BodyZone, MedItemKind, body_pose::TreatmentMotion};
    #[test]
    fn temporary_fall_preserves_the_bandaging_frame_and_interrupts_recovery_once() {
        let mut s = Stumble::default();
        let action = super::super::super::medicine::Action {
            motion: TreatmentMotion {
                zone: BodyZone::RightLeg,
                item: MedItemKind::AsepticBandage,
                progress: 0.54,
                weight: 1.,
                other: false,
            },
            duration: 3.,
            steps: 3,
        };
        let pose = Pose {
            treatment: Some(action),
            ..Default::default()
        };
        let expected = action.solve(pose, false).0;
        let advance = |s: &mut Stumble, phase, dt| {
            s.advance((phase, Vec3::ZERO), pose, false, DVec3::ZERO, 0., dt, None)
        };
        advance(&mut s, 1, 0.);
        let first = s.palette(0., false).unwrap();
        for i in [2, 4, 7, 10, 13, 16] {
            assert!((first[i].w_axis - expected[i].w_axis).length() < 0.001);
        }
        for _ in 0..15 {
            s.0.advance(
                (1, Vec3::ZERO),
                0.,
                false,
                0.1,
                || unreachable!(),
                |body, dt| body.advance(dt, |_| Some(0.)),
            );
        }
        advance(&mut s, 1, 0.);
        assert!(s.palette(0., false).unwrap()[2].w_axis.y < 0.65);
        for _ in 0..5 {
            advance(&mut s, 2, 0.1);
        }
        let mid = s.palette(0., false).unwrap();
        advance(&mut s, 1, 0.);
        let resumed = s.palette(0., false).unwrap();
        for i in [2, 4, 7, 10, 13, 16] {
            assert!((mid[i].w_axis - resumed[i].w_axis).length() < 0.001);
        }
        for _ in 0..12 {
            advance(&mut s, 2, 0.1);
        }
        advance(&mut s, 0, 0.01);
        assert!(!s.active());
    }
}
