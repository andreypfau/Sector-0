//! The listener follows the player, not the third-person camera or its shake.
use super::{InfantryControlState, VehicleControlState};
use bevy::{ecs::system::SystemParam, prelude::*};
use glam::DVec3;
use mcrs_minecraft_client_world::{player::Player, previous_position::PreviousPosition};
use mcrs_minecraft_engine_world::entity::physics::Transform as PhysicsTransform;

#[derive(SystemParam)]
pub(super) struct Listener<'w, 's> {
    players:
        Query<'w, 's, (&'static PhysicsTransform, Option<&'static PreviousPosition>), With<Player>>,
    fixed: Res<'w, Time<Fixed>>,
    pub(super) infantry: Option<Res<'w, InfantryControlState>>,
    vehicle: Option<Res<'w, VehicleControlState>>,
}

impl Listener<'_, '_> {
    pub fn seated(&self) -> bool {
        self.vehicle
            .as_deref()
            .is_some_and(VehicleControlState::is_seated)
    }

    pub fn pose(&self) -> Option<(DVec3, f32)> {
        let (tf, previous) = self.players.iter().next()?;
        let offset = self
            .infantry
            .as_deref()
            .filter(|_| !self.seated())
            .map_or(0., |state| state.smooth_eye_offset_m);
        let ear = ear_position(
            DVec3::from_array(tf.translation.to_array()),
            previous.map(|p| DVec3::from_array(p.to_array())),
            self.fixed.overstep_fraction_f64(),
            offset,
        );
        let yaw = self
            .vehicle
            .as_deref()
            .filter(|v| v.is_seated() && v.view_yaw_deg.is_finite())
            .map_or_else(|| tf.rotation.yaw(), |v| v.view_yaw_deg);
        (ear.is_finite() && yaw.is_finite()).then_some((ear, yaw))
    }
}

fn ear_position(feet: DVec3, previous: Option<DVec3>, fraction: f64, offset: f32) -> DVec3 {
    // Match the visual interpolation between physics ticks. Don't sweep through
    // intervening rooms after a correction or teleport.
    let feet = previous
        .filter(|p| p.distance_squared(feet) < 16.)
        .map_or(feet, |p| p.lerp(feet, fraction));
    feet + DVec3::Y * (1.62 + f64::from(offset))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stance_moves_the_ear_below_a_one_block_wall() {
        let feet = DVec3::new(0.5, 0., 0.5);
        let source = DVec3::new(7.5, 1.62, 0.5);
        let path = |offset| {
            let ear = ear_position(feet, None, 0., offset);
            let mut covered = 0.;
            super::super::propagation::walk(ear, source, |cell, _, length| {
                if cell.x == 2 && cell.y == 0 {
                    covered += length;
                }
                false
            });
            covered
        };
        assert_eq!(path(0.), 0.);
        assert_eq!(path(-0.35), 0.);
        assert!(path(-1.2) >= 1.);
    }

    #[test]
    fn movement_interpolates_but_discontinuities_snap_to_the_new_room() {
        let now = DVec3::new(1.0, 0., 0.);
        let last = DVec3::new(0.5, 0., 0.);
        let ear = ear_position(now, Some(last), 0.25, 0.);
        assert_eq!(ear, DVec3::new(0.625, 1.62, 0.));
        for old in [DVec3::NAN, DVec3::Z * 10.] {
            assert_eq!(
                ear_position(now, Some(old), 0.25, 0.),
                now + DVec3::Y * 1.62
            );
        }
    }
}
