#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod chassis;
pub mod detached_turret;
pub mod heat;
pub mod suspension;
pub mod tracks;
pub mod turret;

pub use chassis::{
    DriveInput, MobilityModifiers, VehicleChassisState, apply_recoil_impulse, step_chassis,
};
pub use detached_turret::{
    DetachedTurretState, TURRET_MASS_TONS, TURRET_OBB_CENTER, TURRET_OBB_HALF, TurretObstacleObb,
    resolve_vehicle_vs_detached_turret, spawn_detached_turret, step_detached_turret,
    step_detached_turret_with_obstacles,
};
pub use heat::{BarrelHeatState, add_shot_heat, step_heat};
pub use suspension::VoxelSolidQuery;
pub use tracks::{TrackLinkPose, solve_track_links};
pub use turret::{TurretState, compute_ballistic_elevation_rad, step_rcws, step_turret};
