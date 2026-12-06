#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod armor_trace;
pub mod damage;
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
pub use projectile::{ProjectileState, step_projectile};
pub use xray::build_xray_hit;
