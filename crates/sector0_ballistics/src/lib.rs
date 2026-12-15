#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod armor_trace;
pub mod blast_physics;
pub mod damage;
pub mod ew_signal;
pub mod indirect_solver;
pub mod projectile;
pub mod quad_flight;
pub mod uav_flight;
pub mod xray;

pub use armor_trace::{
    BoneWorldTransforms, DecoCubeHit, PlateHit, collect_blast_deco_bits, trace_armor_layers,
    trace_deco_cubes,
};
pub use blast_physics::{
    CONCUSSION_MAX_OVERPRESSURE_KPA, CONCUSSION_MILD_ONSET_MIN_KPA,
    CONCUSSION_MIN_OVERPRESSURE_KPA, SPEED_OF_SOUND_MPS, compute_overpressure_kpa,
    concussion_intensity_01, concussion_mild_onset_01, directional_factor,
    explosion_blast_max_radius_m, muzzle_blast_tnt_eq_kg, shockwave_arrival_time_s,
};
pub use damage::{
    ArmorPenPreview, BLOWOUT_VENT_DURATION_S, BallisticHitOutcome, BlastSplashOutcome,
    CREW_SWAP_DURATION_S, DamageTickEvents, FragmentHitParams, FragmentVehicleHit,
    ModuleRuntimeState, VehicleDamageState, VehicleFirepowerFactors, VehicleMobilityFactors,
    first_vehicle_surface_hit, preview_armor_penetration, resolve_fragment_vehicle_hit,
    resolve_fragment_vehicle_hit_with_params, resolve_vehicle_blast_splash,
    resolve_vehicle_blast_splash_with_los, resolve_vehicle_hit, step_damage_timers, trigger_fpe,
};
pub use ew_signal::{
    UavLinkQuery, UavLinkResult, classify_signal_tier, compute_operator_signal_strength,
    compute_uav_link_quality, effective_ew_susceptibility, effective_radio_range_m,
    smooth_link_quality,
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
pub use quad_flight::{
    FiberSnapReason, QuadFlightMode, QuadFlightParams, QuadPilotInput, QuadStepEvents,
    QuadUavState, bf_rate, step_quad_uav,
};
pub use uav_flight::{
    FixedWingStepEvents, FixedWingTerminalMode, FixedWingUavState, compute_gps_cep_radius_m,
    step_fixed_wing_uav,
};
pub use xray::build_xray_hit;
