#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod chassis;
pub mod deploy;
pub mod detached_turret;
pub mod heat;
pub mod suspension;
pub mod tracks;
pub mod turret;
pub mod wheeled;

pub use chassis::{
    DriveInput, MobilityModifiers, VehicleChassisState, apply_recoil_impulse, step_chassis,
    step_chassis_with_modifiers,
};
pub use deploy::{
    DeployPhase, DeployRuntimeState, DeployStepOutcome, DeployTransition, smoothstep_phase,
    step_deploy,
};
pub use detached_turret::{
    DetachedTurretState, TURRET_MASS_TONS, TURRET_OBB_CENTER, TURRET_OBB_HALF, TurretObstacleObb,
    resolve_vehicle_vs_detached_turret, spawn_detached_turret, step_detached_turret,
    step_detached_turret_with_obstacles,
};
pub use heat::{BarrelHeatState, add_shot_heat, step_heat};
pub use suspension::{SurfaceGripClass, VoxelSolidQuery};
pub use tracks::{
    TrackLinkPose, compute_rest_track_len, solve_broken_track_links,
    solve_broken_track_links_into, solve_track_links, solve_track_links_into, track_link_count,
};
pub use turret::{
    TurretState, apply_deploy_pitch_floor, compute_ballistic_elevation_rad, step_rcws, step_turret,
    step_turret_to_angles,
};
pub use wheeled::{WheeledRuntimeModifiers, compute_blown_tire_steer_pull_rad};
