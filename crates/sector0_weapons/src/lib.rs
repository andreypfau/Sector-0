#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod ballistics;
pub mod magazine;
pub mod obstruction;
pub mod recoil;
pub mod spec;
pub mod stance;

pub use ballistics::{
    BulletFlightState, MAX_RICOCHET_BOUNCES, MaterialImpactOutcome, VoxelMaterialClass,
    effective_terminal_stats, resolve_voxel_impact, to_medical_hit_input,
};
pub use magazine::{
    ActiveMagPackSession, AmmoBoxStack, EffectiveWeaponStats, FireReject, FiredRound,
    MAX_MAG_CAPACITY, MIN_PACK_STEP_MS, MagazineStack, PackReject, SwapReject, WeaponInstanceState,
};
pub use obstruction::{
    OBSTRUCTION_FIRE_BLOCK_THRESHOLD, OBSTRUCTION_HIGH_READY_THRESHOLD,
    OBSTRUCTION_HIGH_READY_UP_CLEARANCE_M, OBSTRUCTION_SPAN_M, ObstructionPose,
    classify_obstruction, compute_obstruction_01, is_muzzle_shot_blocked,
    is_obstruction_fire_blocked,
};
pub use recoil::{
    CAMERA_RECOVERY_DURATION_S, CAMERA_RECOVERY_FRACTION, HEAT_COOL_RAIN_MULT,
    HEAT_COOL_RATE_PER_S, HEAT_COOL_WATER_MULT, HOLD_BREATH_DAMPING_MULT, HOLD_BREATH_EXHAUST_S,
    HOLD_BREATH_MAX_S, MOUNTED_RECOIL_MULT, MOUNTED_SWAY_MULT, RecoilImpulse, RecoilSolverState,
    SPRING_DAMPING_ZETA, SPRING_OMEGA_MAX, SPRING_OMEGA_MIN, cool_barrel_heat,
};
pub use spec::{
    AmmoBoxDef, AmmoDef, AttachSlotKind, AttachmentDef, DefaultAttachments, FireMode,
    MaterialBallisticsDef, SlotInterfaces, TacticalMode, WeaponCatalog, WeaponDef, WeaponError,
    WeaponWearState,
};
pub use stance::{
    PRONE_BASE_CRAWL_SPEED_MPS, PRONE_CRAWL_STOP_READY_S, PRONE_DROP_DURATION_S,
    PRONE_FRONT_BODY_LEN_M, PRONE_MIN_CRAWL_SPEED_MPS, PRONE_REAR_BODY_LEN_M,
    PRONE_RISE_DURATION_S, PlayerStance, ProneWallAdjustment, SPRINT_DIVE_FIRE_LOCKOUT_S,
    SPRINT_DIVE_FORWARD_IMPULSE_MPS, StanceControllerState, StanceTransitionOutcome,
    compute_prone_wall_adjustment, compute_prone_wall_push_xz, compute_rear_wall_pushback_m,
    compute_rear_wall_pushback_xz, resolve_anatomical_hit_for_stance,
};
