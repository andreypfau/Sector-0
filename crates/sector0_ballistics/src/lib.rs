#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod armor_trace;
pub mod damage;
pub mod indirect_solver;
pub mod projectile;
pub mod xray;

pub use armor_trace::{
    BoneWorldTransforms, DecoCubeHit, PlateHit, collect_blast_deco_bits, trace_armor_layers,
    trace_deco_cubes,
};
pub use damage::{
    BLOWOUT_VENT_DURATION_S, BallisticHitOutcome, CREW_SWAP_DURATION_S, DamageTickEvents,
    FragmentVehicleHit, ModuleRuntimeState, VehicleDamageState, VehicleFirepowerFactors,
    VehicleMobilityFactors, first_vehicle_surface_hit, resolve_fragment_vehicle_hit,
    resolve_vehicle_hit, step_damage_timers, trigger_fpe,
};
pub use indirect_solver::{
    Ballistic2DSample, IndirectArc, IndirectRejectReason, IndirectSolveInput, IndirectSolveResult,
    MrsiShotPlan, aim_dir_from_yaw_pitch, compute_dispersion_ellipse, plan_mrsi_sequence,
    simulate_ballistic_2d, solve_indirect_ballistics,
};
pub use projectile::{
    ActiveGuidance, CANONICAL_DT_S, GRAVITY_MPS2, GuidanceFlightPhase, ProjectileState,
    step_guided_projectile, step_projectile,
};
pub use xray::build_xray_hit;
