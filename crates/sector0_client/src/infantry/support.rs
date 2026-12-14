//! The ground may have risen into the player between two walk ticks.
//! Only correct a changed support under a previously grounded footprint.

use crate::vehicle::control::VehicleControlState;
use bevy::math::DVec3;
use bevy::prelude::*;
use mcrs_minecraft_block::definition::Blocks;
use mcrs_minecraft_client_world::{
    column_store::ColumnStore, local_motion::LocalMotion, player::Player,
};
use mcrs_minecraft_game_mode::{GameMode, PlayerGameMode};
use mcrs_minecraft_pose::Pose;
use mcrs_minecraft_volume::BlockVolume;
use mcrs_voxel::BlockPos;

#[derive(Default, Resource)]
pub(super) struct LastContact(Option<(Entity, DVec3)>);

pub(super) fn remember(
    player: Query<(Entity, &LocalMotion), With<Player>>,
    mut last: ResMut<LastContact>,
) {
    last.0 = player.single().ok().and_then(|(id, motion)| {
        let body = &motion.0.body;
        (body.flags.on_ground && !motion.0.flight0 && !motion.0.swimming)
            .then_some((id, body.position))
    });
}

/// Run before the native sweep. It owns velocity, translation, interpolation
/// and the movement packet. Never push a falling or teleported player up.
pub(super) fn settle(
    last: Res<LastContact>,
    vehicle: Res<VehicleControlState>,
    columns: Option<Res<ColumnStore>>,
    blocks: Option<Res<Blocks>>,
    mut player: Query<(&mut LocalMotion, Option<&PlayerGameMode>), With<Player>>,
) {
    let (Some((id, feet)), Some(columns), Some(blocks)) = (last.0, columns, blocks) else {
        return;
    };
    let Ok((mut motion, mode)) = player.get_mut(id) else {
        return;
    };
    let state = &motion.0;
    if vehicle.is_seated()
        || mode.is_some_and(|m| m.0 == GameMode::Spectator)
        || state.flight0
        || state.swimming
        || !state.body.flags.on_ground
        || state.body.position != feet
        || !feet.is_finite()
        || !matches!(
            state.pose,
            Pose::Standing | Pose::Crouching | Pose::Swimming
        )
    {
        return;
    }
    let size = state
        .pose
        .player_dimensions()
        .scaled(state.attributes.scale as f32);
    let half = f64::from(size.width) * 0.5;
    let height = f64::from(size.height);
    if !(0.0..=1.0).contains(&half) || !(0.0..=4.0).contains(&height) {
        return;
    }
    let step = state.attributes.step_height;
    if let Some(lift) =
        clearance(&columns, &blocks, feet, half, height).and_then(|space| space.rise(height, step))
    {
        motion.0.body.position.y += lift;
    }
}

fn clearance(
    columns: &ColumnStore,
    blocks: &Blocks,
    feet: DVec3,
    half: f64,
    height: f64,
) -> Option<Clearance> {
    let mut space = Clearance::default();
    let radius = half - 1e-6;
    let a = (feet - DVec3::new(radius, 1., radius)).floor().as_ivec3();
    let b = (feet + DVec3::new(radius, height + 0.6, radius))
        .floor()
        .as_ivec3();
    for x in a.x..=b.x {
        for z in a.z..=b.z {
            for y in a.y..=b.y {
                let id = columns.block(BlockPos::new(x, y, z)).ok()?;
                for shape in blocks.shape(blocks.state(id).collision_shape) {
                    let dx = f64::from(x) - feet.x;
                    let dz = f64::from(z) - feet.z;
                    if dx + f64::from(shape.min.x) < radius
                        && dx + f64::from(shape.max.x) > -radius
                        && dz + f64::from(shape.min.z) < radius
                        && dz + f64::from(shape.max.z) > -radius
                    {
                        let dy = f64::from(y) - feet.y;
                        space.include(dy + f64::from(shape.min.y), dy + f64::from(shape.max.y));
                    }
                }
            }
        }
    }
    Some(space)
}

#[derive(Default)]
struct Clearance {
    lift: f64,
    ceiling: Option<f64>,
}

impl Clearance {
    fn include(&mut self, bottom: f64, top: f64) {
        if bottom <= 1e-6 {
            self.lift = self.lift.max(top);
        } else {
            self.ceiling = Some(self.ceiling.map_or(bottom, |old| old.min(bottom)));
        }
    }

    fn rise(&self, height: f64, step: f64) -> Option<f64> {
        let fits = self
            .ceiling
            .is_none_or(|bottom| bottom + 1e-6 >= self.lift + height);
        (fits && self.lift > 1e-6 && self.lift <= step.min(0.6) + 1e-6).then_some(self.lift)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn correction(shapes: &[(f64, f64)], height: f64, max_step: f64) -> Option<f64> {
        let mut space = Clearance::default();
        for &(min, max) in shapes {
            space.include(min, max);
        }
        space.rise(height, max_step)
    }

    #[test]
    fn keeps_feet_on_a_path_or_slab_replaced_by_a_full_block() {
        for h in [0.0625, 0.125, 0.375, 0.50] {
            for height in [0.6, 1.5, 1.8] {
                assert_eq!(correction(&[(h - 1., h)], height, 0.6), Some(h));
                assert_eq!(correction(&[(-1., 0.), (0., h)], height, 0.6), Some(h));
            }
        }
        assert_eq!(correction(&[(-1., 0.)], 1.8, 0.6), None);
        assert_eq!(correction(&[(-1., -0.5)], 1.8, 0.6), None);
        assert_eq!(correction(&[], 1.8, 0.6), None);
    }

    #[test]
    fn respects_the_lowest_ceiling_and_the_current_body_height() {
        let shapes = [(-0.5, 0.5), (1.5, 2.), (2.5, 3.5), (-1., 0.)];
        assert_eq!(correction(&shapes, 1.8, 0.6), None);
        assert_eq!(correction(&shapes, 1.5, 0.6), None);
        assert_eq!(correction(&shapes, 0.6, 0.6), Some(0.5));
        assert_eq!(correction(&[(-0.5, 0.5), (2., 3.)], 1.5, 0.6), Some(0.5));
    }

    #[test]
    fn never_climbs_a_wall_or_uses_a_floating_box_as_support() {
        for shapes in [
            vec![(-0.5, 0.5), (0., 1.)],
            vec![(-1., 0.), (0.25, 0.5)],
            vec![(-0.5, 0.5), (0.5, 1.)],
            vec![(0., 1.)],
            vec![(-1., 1.5)],
        ] {
            assert_eq!(correction(&shapes, 1.8, 0.6), None);
        }
        assert_eq!(correction(&[(-0.5, 0.5)], 0.6, 0.4), None);
        assert_eq!(correction(&[(0., 1.)], 0.6, 2.), None);
    }
}
