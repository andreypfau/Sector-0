use crate::codec::ProtocolError;

/// Vehicle state bitflags carried in `VehicleStateMsg::flags`.
pub const FLAG_HEADLIGHTS: u16 = 1 << 0;
pub const FLAG_STABILIZER: u16 = 1 << 1;
pub const FLAG_FIRE_ACTIVE: u16 = 1 << 2;
pub const FLAG_BLOWOUT_VENTING: u16 = 1 << 3;
pub const FLAG_KNOCKED_OUT: u16 = 1 << 4;
pub const FLAG_TURRET_DETACHED: u16 = 1 << 5;
pub const FLAG_ENGINE_DISABLED: u16 = 1 << 6;
pub const FLAG_TRANSMISSION_DISABLED: u16 = 1 << 7;
pub const FLAG_BREECH_DISABLED: u16 = 1 << 8;
pub const FLAG_TURRET_RING_DISABLED: u16 = 1 << 9;
pub const FLAG_ESS_ACTIVE: u16 = 1 << 10;
pub const FLAG_REPAIRING: u16 = 1 << 11;
pub const FLAG_BARREL_RUPTURED: u16 = 1 << 12;
pub const FLAG_OPTICS_DAMAGED: u16 = 1 << 13;
pub const FLAG_IR_SPOTLIGHT: u16 = 1 << 14;
pub const FLAG_HUNTER_KILLER: u16 = 1 << 15;

/// Extended vehicle state bitflags carried in `VehicleStateMsg::ext_flags`.
pub const EXT_FLAG_DEPLOYING: u16 = 1 << 0;
pub const EXT_FLAG_DEPLOYED: u16 = 1 << 1;
pub const EXT_FLAG_UNDEPLOYING: u16 = 1 << 2;
pub const EXT_FLAG_CAB_HAZARD: u16 = 1 << 3;
pub const EXT_FLAG_MRSI_ACTIVE: u16 = 1 << 4;
pub const EXT_FLAG_SALVO_ACTIVE: u16 = 1 << 5;
pub const EXT_FLAG_POD_RELOADING: u16 = 1 << 6;
pub const EXT_FLAG_FCC_DISABLED: u16 = 1 << 7;
pub const EXT_FLAG_JACK_DISABLED: u16 = 1 << 8;
pub const EXT_FLAG_POD_DISABLED: u16 = 1 << 9;
pub const EXT_FLAG_EW_JAMMER_MOUNTED: u16 = 1 << 10;

/// Blast wave source kinds carried in `BlastWaveEventMsg::source_kind`.
pub const BLAST_SOURCE_EXPLOSION: u8 = 0;
pub const BLAST_SOURCE_CANNON_MUZZLE: u8 = 1;
pub const BLAST_SOURCE_BACKBLAST: u8 = 2;
pub const BLAST_SOURCE_RATO_LAUNCH: u8 = 3;
pub const BLAST_SOURCE_SHAHED_DETONATION: u8 = 4;
pub const BLAST_SOURCE_GRENADE_BLAST: u8 = 5;

/// UAV state bitflags carried in `UavSpawnMsg::flags` and `UavStateEntry::flags`.
pub const UAV_FLAG_RATO_ATTACHED: u16 = 1 << 0;
pub const UAV_FLAG_ENGINE_DAMAGED: u16 = 1 << 1;
pub const UAV_FLAG_WING_LEFT_DESTROYED: u16 = 1 << 2;
pub const UAV_FLAG_WING_RIGHT_DESTROYED: u16 = 1 << 3;
pub const UAV_FLAG_ON_FIRE: u16 = 1 << 4;
pub const UAV_FLAG_FUEL_LEAK: u16 = 1 << 5;
pub const UAV_FLAG_WARHEAD_ARMED: u16 = 1 << 6;
pub const UAV_FLAG_FIBER_OPTIC: u16 = 1 << 7;
pub const UAV_FLAG_OPTICAL_LOCK: u16 = 1 << 8;
pub const UAV_FLAG_PAYLOAD_ATTACHED: u16 = 1 << 9;
pub const UAV_FLAG_FLIR_FEED: u16 = 1 << 10;
pub const UAV_FLAG_EW_DEGRADED: u16 = 1 << 11;
pub const UAV_FLAG_EW_LOST_LINK: u16 = 1 << 12;
pub const UAV_FLAG_OPERATOR_LIVE: u16 = 1 << 13;
pub const UAV_FLAG_ACRO_MODE: u16 = 1 << 14;
pub const UAV_FLAG_GIMBAL_DESTROYED: u16 = 1 << 15;

/// Pilot input flags carried in `FpvControlInputMsg::flags`.
pub const FPV_INPUT_FLAG_DETONATE_MANUAL: u8 = 1 << 0;
pub const FPV_INPUT_FLAG_RTH_REQUEST: u8 = 1 << 1;
pub const FPV_INPUT_FLAG_MOTORS_ARMED: u8 = 1 << 2;

/// Armor decal shell style tags carried in `VehicleHitDecalMsg::shell_style`.
pub const SHELL_STYLE_KINETIC_AP: u8 = 0;
pub const SHELL_STYLE_HEAT: u8 = 1;
pub const SHELL_STYLE_HE_BLAST: u8 = 2;
pub const SHELL_STYLE_AUTOCANNON_BULLET: u8 = 3;

/// Client-to-server wire discriminant for `StrategicViewCenterMsg` (`0x20`).
pub const CLIENT_MSG_STRATEGIC_VIEW_CENTER: u8 = 0x20;

/// Optic sensor mode requested by the client.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OpticMode {
    Normal = 0,
    Nvg = 1,
    Flir = 2,
}

impl TryFrom<u8> for OpticMode {
    type Error = ProtocolError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::Normal),
            1 => Ok(Self::Nvg),
            2 => Ok(Self::Flir),
            _ => Err(ProtocolError::InvalidTag {
                field: "optic_mode",
                value,
            }),
        }
    }
}

/// Seat occupancy action requested by the client.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SeatActionKind {
    Enter = 0,
    Exit = 1,
    SwitchSeat = 2,
}

impl TryFrom<u8> for SeatActionKind {
    type Error = ProtocolError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::Enter),
            1 => Ok(Self::Exit),
            2 => Ok(Self::SwitchSeat),
            _ => Err(ProtocolError::InvalidTag {
                field: "seat_action_kind",
                value,
            }),
        }
    }
}

/// Terminal ballistic outcome classification.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ImpactKind {
    Penetration = 0,
    Ricochet = 1,
    NonPenetration = 2,
    Blowout = 3,
    TurretToss = 4,
    TerrainBlast = 5,
}

impl TryFrom<u8> for ImpactKind {
    type Error = ProtocolError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::Penetration),
            1 => Ok(Self::Ricochet),
            2 => Ok(Self::NonPenetration),
            3 => Ok(Self::Blowout),
            4 => Ok(Self::TurretToss),
            5 => Ok(Self::TerrainBlast),
            _ => Err(ProtocolError::InvalidTag {
                field: "impact_kind",
                value,
            }),
        }
    }
}

/// Voxel surface decal type.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DecalKind {
    BlastScorch = 0,
    ShrapnelChips = 1,
    TrackRut = 2,
    BloodPool = 3,
}

impl TryFrom<u8> for DecalKind {
    type Error = ProtocolError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::BlastScorch),
            1 => Ok(Self::ShrapnelChips),
            2 => Ok(Self::TrackRut),
            3 => Ok(Self::BloodPool),
            _ => Err(ProtocolError::InvalidTag {
                field: "decal_kind",
                value,
            }),
        }
    }
}

/// Tarkov-style localized body zone.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BodyZone {
    Head = 0,
    Thorax = 1,
    Stomach = 2,
    LeftArm = 3,
    RightArm = 4,
    LeftLeg = 5,
    RightLeg = 6,
}

impl TryFrom<u8> for BodyZone {
    type Error = ProtocolError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::Head),
            1 => Ok(Self::Thorax),
            2 => Ok(Self::Stomach),
            3 => Ok(Self::LeftArm),
            4 => Ok(Self::RightArm),
            5 => Ok(Self::LeftLeg),
            6 => Ok(Self::RightLeg),
            _ => Err(ProtocolError::InvalidTag {
                field: "body_zone",
                value,
            }),
        }
    }
}

/// Player life state over the wire.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LifeStateKind {
    Alive = 0,
    Downed = 1,
    Dead = 2,
}

impl TryFrom<u8> for LifeStateKind {
    type Error = ProtocolError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::Alive),
            1 => Ok(Self::Downed),
            2 => Ok(Self::Dead),
            _ => Err(ProtocolError::InvalidTag {
                field: "life_state",
                value,
            }),
        }
    }
}

/// Ragdoll dismemberment severity on instant death or post-mortem trauma.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DismembermentKind {
    IntactRagdoll = 0,
    ZoneDestroyed = 1,
    FullBlastScatter = 2,
    Crushed = 3,
}

impl TryFrom<u8> for DismembermentKind {
    type Error = ProtocolError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::IntactRagdoll),
            1 => Ok(Self::ZoneDestroyed),
            2 => Ok(Self::FullBlastScatter),
            3 => Ok(Self::Crushed),
            _ => Err(ProtocolError::InvalidTag {
                field: "dismemberment_kind",
                value,
            }),
        }
    }
}

/// Authoritative posture / ragdoll animation state for a humanoid test NPC.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NpcPosture {
    Standing = 0,
    Leaning = 1,
    KnockedDown = 2,
    GettingUp = 3,
    DeadIntact = 4,
    DeadCrushed = 5,
    DeadTornOpen = 6,
}

impl TryFrom<u8> for NpcPosture {
    type Error = ProtocolError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::Standing),
            1 => Ok(Self::Leaning),
            2 => Ok(Self::KnockedDown),
            3 => Ok(Self::GettingUp),
            4 => Ok(Self::DeadIntact),
            5 => Ok(Self::DeadCrushed),
            6 => Ok(Self::DeadTornOpen),
            _ => Err(ProtocolError::InvalidTag {
                field: "npc_posture",
                value,
            }),
        }
    }
}

/// Tactical crew voiceover event kind.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CrewVoiceKind {
    Penetration = 0,
    Ricochet = 1,
    NonPen = 2,
    TargetDestroyed = 3,
    Loaded = 4,
    TrackBroken = 5,
    FireAlert = 6,
    BarrelDamaged = 7,
    RangeMeasured = 8,
    RepairStarted = 9,
    RepairDone = 10,
    Deploying = 11,
    Deployed = 12,
    SalvoAway = 13,
    TargetBlocked = 14,
    CabHazard = 15,
    PodReloading = 16,
    TireBlown = 17,
}

impl TryFrom<u8> for CrewVoiceKind {
    type Error = ProtocolError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::Penetration),
            1 => Ok(Self::Ricochet),
            2 => Ok(Self::NonPen),
            3 => Ok(Self::TargetDestroyed),
            4 => Ok(Self::Loaded),
            5 => Ok(Self::TrackBroken),
            6 => Ok(Self::FireAlert),
            7 => Ok(Self::BarrelDamaged),
            8 => Ok(Self::RangeMeasured),
            9 => Ok(Self::RepairStarted),
            10 => Ok(Self::RepairDone),
            11 => Ok(Self::Deploying),
            12 => Ok(Self::Deployed),
            13 => Ok(Self::SalvoAway),
            14 => Ok(Self::TargetBlocked),
            15 => Ok(Self::CabHazard),
            16 => Ok(Self::PodReloading),
            17 => Ok(Self::TireBlown),
            _ => Err(ProtocolError::InvalidTag {
                field: "crew_voice_kind",
                value,
            }),
        }
    }
}

/// Spatial or cabin audio/VFX cue emitted by the authoritative server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VehicleCueKind {
    BarrelBlockThud,
    EraDetonate,
    TrackSnap,
    ConcussionNonPen,
    CookoffPop,
    CrewVoice(CrewVoiceKind),
}

/// Authoritative UAV flight phase over the wire (`0..=11`).
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UavFlightPhase {
    RatoBoost = 0,
    Climb = 1,
    Cruise = 2,
    LoiterOrbit = 3,
    TerminalDive = 4,
    BurningSpiral = 5,
    ManualFpvFlight = 6,
    ManualHoverRecon = 7,
    OpticalTerminalLock = 8,
    FailsafeRthOrHover = 9,
    HandLaunchClimb = 10,
    GroundedIdle = 11,
}

impl UavFlightPhase {
    /// Returns the wire discriminant byte (`0..=11`).
    pub const fn as_u8(self) -> u8 {
        self as u8
    }
}

impl TryFrom<u8> for UavFlightPhase {
    type Error = ProtocolError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::RatoBoost),
            1 => Ok(Self::Climb),
            2 => Ok(Self::Cruise),
            3 => Ok(Self::LoiterOrbit),
            4 => Ok(Self::TerminalDive),
            5 => Ok(Self::BurningSpiral),
            6 => Ok(Self::ManualFpvFlight),
            7 => Ok(Self::ManualHoverRecon),
            8 => Ok(Self::OpticalTerminalLock),
            9 => Ok(Self::FailsafeRthOrHover),
            10 => Ok(Self::HandLaunchClimb),
            11 => Ok(Self::GroundedIdle),
            _ => Err(ProtocolError::InvalidTag {
                field: "flight_phase",
                value,
            }),
        }
    }
}

/// Client-to-server messages on `sector0:v1`.
#[derive(Debug, Clone, PartialEq)]
pub enum ClientMessage {
    VehicleInput(VehicleInputMsg),
    SeatAction(SeatActionMsg),
    LrfPing(LrfPingMsg),
    SmokeDeploy,
    FireExtinguisher,
    DeployToggle(DeployToggleMsg),
    IndirectAimRequest(IndirectAimRequestMsg),
    IndirectFireOrder(IndirectFireOrderMsg),
    ManualQuadrantInput(ManualQuadrantInputMsg),
    SpotTargetRequest(SpotTargetRequestMsg),
    MapTilesRequest(MapTilesRequestMsg),
    UavLauncherInteract(UavLauncherInteractMsg),
    UavLaunchOrder(UavLaunchOrderMsg),
    UavCommand(UavCommandMsg),
    ThrowGrenade(ThrowGrenadeMsg),
    UavEquipmentAction(UavEquipmentActionMsg),
    FpvControlInput(FpvControlInputMsg),
    UavGimbalControl(UavGimbalControlMsg),
    UavPayloadDrop(UavPayloadDropMsg),
    UavCameraSwitch(UavCameraSwitchMsg),
    RadioDeviceControl(RadioDeviceControlMsg),
    RadioPttState(RadioPttStateMsg),
    EwJammerConfig(EwJammerConfigMsg),
    EwJammerMountAction(EwJammerMountActionMsg),
    RadioUdpAuthRequest(RadioUdpAuthRequestMsg),
    StrategicViewCenter(StrategicViewCenterMsg),
    MedicalSessionRequest(MedicalSessionRequestMsg),
    MedicalHold(MedicalHoldMsg),
    MedicalActionCommit(MedicalActionCommitMsg),
    ProvisionConsumeAction(ProvisionConsumeActionMsg),
    MedicalInspectQuery(MedicalInspectQueryMsg),
    MedicalRespawnRequest,
    WeaponFireRequest(WeaponFireRequestMsg),
    WeaponActionRequest(WeaponActionRequestMsg),
    WeaponAttachSwapRequest(WeaponAttachSwapRequestMsg),
    MagPackAction(MagPackActionMsg),
    PlayerStanceRequest(PlayerStanceRequestMsg),
    WeaponObstructionSync(WeaponObstructionSyncMsg),
    PlayerMovementEvent(PlayerMovementEventMsg),
    GearActionRequest(GearActionRequestMsg),
}

/// Server-to-client messages on `sector0:v1`.
#[derive(Debug, Clone, PartialEq)]
pub enum ServerMessage {
    VehicleSpawn(VehicleSpawnMsg),
    VehicleDespawn(u32),
    VehicleState(VehicleStateMsg),
    ProjectileSpawn(ProjectileSpawnMsg),
    ProjectileImpact(ProjectileImpactMsg),
    XRayHit(XRayHitMsg),
    TurretDetach(TurretDetachMsg),
    SmokeCloud(SmokeCloudMsg),
    BlockDecalBatch(BlockDecalBatchMsg),
    MedicalState(MedicalStateMsg),
    PlayerFallCue(PlayerFallCueMsg),
    /// Cosmetic reaction. Zero corpse_id denotes a living peer.
    PlayerImpactCue {
        entity_id: u32,
        corpse_id: u32,
        event_seq: u16,
        zone: BodyZone,
        side: u8,
    },
    CorpseRagdoll(CorpseRagdollMsg),
    SeatOccupancy(SeatOccupancyMsg),
    RagdollNpcBatch(RagdollNpcBatchMsg),
    RagdollNpcDespawn(u32),
    VehicleHitDecal(VehicleHitDecalMsg),
    VehicleCue(VehicleCueMsg),
    IndirectSolution(IndirectSolutionMsg),
    TacticalMapSnapshot(TacticalMapSnapshotMsg),
    ProjectileUpdateBatch(ProjectileUpdateBatchMsg),
    BackblastEvent(BackblastEventMsg),
    SpotFeedback(SpotFeedbackMsg),
    MapTileChunk(MapTileChunkMsg),
    UavLauncherState(UavLauncherStateMsg),
    UavSpawn(UavSpawnMsg),
    UavStateBatch(UavStateBatchMsg),
    UavDespawn(UavDespawnMsg),
    BlastWaveEvent(BlastWaveEventMsg),
    GrenadeEvent(GrenadeEventMsg),
    UavDropProjectile(UavDropProjectileMsg),
    FpvLinkTelemetry(FpvLinkTelemetryMsg),
    FuelFirePatchSync(FuelFirePatchSyncMsg),
    FiberFilamentSync(FiberFilamentSyncMsg),
    RadioUdpSession(RadioUdpSessionMsg),
    RadioStateSync(RadioStateSyncMsg),
    RadioSpectrumSnapshot(RadioSpectrumSnapshotMsg),
    RadioScanResult(RadioScanResultMsg),
    EwJammerRadioSync(EwJammerRadioSyncMsg),
    PeerUavVisualSync(PeerUavVisualSyncMsg),
    BenchSnapshot(BenchSnapshotMsg),
    MedicalDetailedState(MedicalDetailedStateMsg),
    MedicalInspectSnapshot(MedicalInspectSnapshotMsg),
    MedicalSessionAck(MedicalSessionAckMsg),
    MedicalHoldSync(MedicalHoldSyncMsg),
    PeerMedicalVisualSync(PeerMedicalVisualSyncMsg),
    CorpsePostMortemUpdate(CorpsePostMortemUpdateMsg),
    WeaponStateSync(WeaponStateSyncMsg),
    WeaponShotBroadcast(WeaponShotBroadcastMsg),
    WeaponBulletImpact(WeaponBulletImpactMsg),
    WeaponBulletBounce(WeaponBulletBounceMsg),
    MagPackSessionSync(MagPackSessionSyncMsg),
    PlayerStanceSync(PlayerStanceSyncMsg),
    PlayerWeaponVisualSync(PlayerWeaponVisualSyncMsg),
    WeaponHitFeedback(WeaponHitFeedbackMsg),
    PlayerStaminaSync(PlayerStaminaSyncMsg),
    PlayerBodyAnimSync(PlayerBodyAnimSyncMsg),
    PlayerVocalEvent(PlayerVocalEventMsg),
    PlayerCombatFlinch(PlayerCombatFlinchMsg),
    PlayerGearSync(PlayerGearSyncMsg),
    BackpackContentsSync(BackpackContentsSyncMsg),
    ArmorImpactEvent(ArmorImpactEventMsg),
}

#[derive(Debug, Clone, PartialEq)]
pub struct VehicleInputMsg {
    pub vehicle_id: u32,
    pub seq: u32,
    pub throttle: f32,
    pub steer: f32,
    pub brake: bool,
    pub aim_world: [f32; 3],
    pub fire_primary: bool,
    pub fire_secondary: bool,
    pub selected_ammo_slot: u8,
    pub headlights_on: bool,
    pub stabilizer_on: bool,
    pub optic_mode: OpticMode,
    pub optic_zoom_index: u8,
    pub repair_requested: bool,
    pub ess_on: bool,
    pub ir_spotlight_on: bool,
    pub hunter_killer_active: bool,
    pub commander_slew_requested: bool,
    pub commander_aim_world: [f32; 3],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeatActionMsg {
    pub kind: SeatActionKind,
    pub vehicle_id: u32,
    pub seat_id: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LrfPingMsg {
    pub vehicle_id: u32,
    pub aim_world: [f32; 3],
}

#[derive(Debug, Clone, PartialEq)]
pub struct VehicleSpawnMsg {
    pub vehicle_id: u32,
    pub spec_id: String,
    pub pos: [f64; 3],
    pub yaw_rad: f32,
    pub pitch_rad: f32,
    pub roll_rad: f32,
    pub turret_yaw_rad: f32,
    pub turret_pitch_rad: f32,
    pub rcws_yaw_rad: f32,
    pub rcws_pitch_rad: f32,
    pub team_id: u8,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModuleStatusEntry {
    pub id: String,
    pub hp_ratio: f32,
    pub destroyed: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct VehicleStateMsg {
    pub vehicle_id: u32,
    pub tick: u32,
    pub pos: [f64; 3],
    pub vel: [f32; 3],
    pub yaw_rad: f32,
    pub pitch_rad: f32,
    pub roll_rad: f32,
    pub turret_yaw_rad: f32,
    pub turret_pitch_rad: f32,
    pub rcws_yaw_rad: f32,
    pub rcws_pitch_rad: f32,
    pub gear: i8,
    pub engine_rpm: f32,
    pub left_wheel_offsets: Vec<f32>,
    pub right_wheel_offsets: Vec<f32>,
    pub left_track_distance: f32,
    pub right_track_distance: f32,
    pub left_slip: f32,
    pub right_slip: f32,
    pub barrel_heat: Vec<f32>,
    pub lrf_distance_m: Option<f32>,
    pub reload_progress: f32,
    pub crew_swap_timer_s: Option<f32>,
    pub flags: u16,
    pub selected_ammo_slot: u8,
    pub bustle_ammo_count: u16,
    pub hull_ammo_count: u16,
    pub smoke_charges: u8,
    pub fpe_charges: u8,
    pub crew_alive_mask: u8,
    pub module_health: Vec<ModuleStatusEntry>,
    pub loaded_ammo_slot: u8,
    pub per_slot_ammo: Vec<u16>,
    pub mg_mag_ammo: Vec<u16>,
    pub mg_reserve_ammo: Vec<u16>,
    pub mg_reload_progress: Vec<f32>,
    pub era_depleted_mask: u32,
    pub repair_progress: f32,
    pub lrf_zero_m: Option<f32>,
    pub destroyed_deco_mask: u64,
    pub ext_flags: u16,
    pub deploy_progress: f32,
    pub steer_angle_rad: f32,
    pub pod_reload_progress: f32,
    pub active_charge_index: u8,
    pub remaining_salvo_rounds: u8,
    pub rocket_tube_mask: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProjectileSpawnMsg {
    pub projectile_id: u32,
    pub owner_vehicle_id: u32,
    pub shell_id: String,
    pub origin: [f64; 3],
    pub velocity: [f32; 3],
    pub caliber_mm: f32,
    pub drag_coeff: f32,
    pub motor_burn_s: f32,
    pub motor_accel_mps2: f32,
    /// `0 = None`, `1 = GpsTerminalPn`, `2 = LaserDesignatorPn`.
    pub guidance_mode: u8,
    pub projectile_model_id: String,
    pub render_scale: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProjectileImpactMsg {
    pub projectile_id: u32,
    pub pos: [f64; 3],
    pub normal: [f32; 3],
    pub kind: ImpactKind,
    pub hit_vehicle_id: Option<u32>,
    pub in_dir: [f32; 3],
    pub caliber_mm: f32,
    pub tnt_eq_kg: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpallRay {
    pub origin: [f32; 3],
    pub end: [f32; 3],
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModuleDamageDelta {
    pub id: String,
    pub new_hp: f32,
    pub max_hp: f32,
    pub destroyed: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct XRayHitMsg {
    pub target_vehicle_id: u32,
    pub target_spec_id: String,
    pub shell_id: String,
    pub impact_kind: ImpactKind,
    pub target_turret_yaw_rad: f32,
    pub target_turret_pitch_rad: f32,
    pub entry_point: [f32; 3],
    pub path_points: Vec<[f32; 3]>,
    pub spall_rays: Vec<SpallRay>,
    pub module_deltas: Vec<ModuleDamageDelta>,
    pub effective_armor_mm: f32,
    pub penetration_mm: f32,
    pub target_knocked_out: bool,
    pub aphe_burst_point: Option<[f32; 3]>,
    pub overpressure_kill: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TurretDetachMsg {
    pub vehicle_id: u32,
    pub pos: [f64; 3],
    pub linear_vel: [f32; 3],
    pub angular_vel: [f32; 3],
    pub yaw_rad: f32,
    pub pitch_rad: f32,
    pub roll_rad: f32,
}

/// Visible snow contacts without any player identity. Time is a wrapping
/// server clock in fade units. A new subscription always starts with reset.
#[derive(Debug, Clone, PartialEq)]
pub struct TrailDelta {
    pub generation: u32,
    pub sequence: u32,
    pub clock: u32,
    pub reset: bool,
    pub add: Vec<Footprint>,
    pub remove: Vec<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Footprint {
    pub id: u32,
    pub pos: [f64; 3],
    pub yaw: f32,
    pub ground_y: i32,
    pub right: bool,
    pub partial: bool,
    pub born: u32,
}

/// Optional sector0:environment_v1 snapshot, not a sector0:v1 discriminant.
#[derive(Debug, Clone, PartialEq)]
pub struct EnvironmentSnapshot {
    pub generation: u32,
    pub sequence: u32,
    pub decor: u32,
    pub clouds: Vec<EnvironmentCloud>,
}

/// The event carries the current centre/velocity and the original duration.
/// A missing density multiplier is uniform 255. X is the fastest axis.
#[derive(Debug, Clone, PartialEq)]
pub struct EnvironmentCloud {
    pub event: SmokeCloudMsg,
    pub age_ticks: u16,
    pub density: Option<Box<[u8; crate::limits::DENSITY_CELLS]>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SmokeCloudMsg {
    pub cloud_id: u32,
    pub vehicle_id: u32,
    pub center: [f64; 3],
    pub velocity: [f32; 3],
    pub radius_m: f32,
    pub duration_s: f32,
    pub blocks_thermal: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockDecalEntry {
    pub pos: [i32; 3],
    pub face: u8,
    pub kind: DecalKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockDecalBatchMsg {
    pub decals: Vec<BlockDecalEntry>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ZoneHealthEntry {
    pub zone: BodyZone,
    pub hp: f32,
    pub max_hp: f32,
    pub fractured: bool,
    pub bleeding: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MedicalStateMsg {
    pub entity_id: u32,
    pub life_state: LifeStateKind,
    pub bleedout_s: f32,
    pub movement_speed_mult: f32,
    pub aim_sway_mult: f32,
    pub zones: [ZoneHealthEntry; 7],
}

/// Presentation only. Immediately precedes a player's fatal ballistic ragdoll.
/// Surface coordinates are normalized bytes (0..=255).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlayerFallCueMsg {
    pub entity_id: u32,
    pub zone: BodyZone,
    pub side: u8,
    pub u: u8,
    pub v: u8,
    pub upright: bool,
}

/// 2-bit per-zone mutilation stage for `mutilation_mask: u16`.
/// Shifts: `Head=0, Thorax=2, Stomach=4, LeftArm=6, RightArm=8, LeftLeg=10, RightLeg=12`;
/// bits `14..=15` encode skull-break quadrant or torso entry side (`0..=3`).
pub const MUTILATION_STAGE_INTACT: u8 = 0;
pub const MUTILATION_STAGE_PARTIAL: u8 = 1;
pub const MUTILATION_STAGE_DESTROYED: u8 = 2;
pub const MUTILATION_STAGE_CRUSHED: u8 = 3;
pub const CORPSE_HIT_ZONE_UNKNOWN: u8 = 0xFF;
pub const MAX_STAGGER_VARIANT: u8 = 17;
pub const STAGGER_COUNT: usize = 18;

pub const fn mutilation_stage(mask: u16, zone: BodyZone) -> u8 {
    let shift = (zone as u8) * 2;
    ((mask >> shift) & 0b11) as u8
}

pub const fn set_mutilation_stage(mask: u16, zone: BodyZone, stage: u8) -> u16 {
    let shift = (zone as u8) * 2;
    let clamped = if stage > MUTILATION_STAGE_CRUSHED {
        MUTILATION_STAGE_CRUSHED
    } else {
        stage
    } as u16;
    (mask & !(0b11_u16 << shift)) | (clamped << shift)
}

pub const fn raise_mutilation_stage(mask: u16, zone: BodyZone, stage: u8) -> u16 {
    let cur = mutilation_stage(mask, zone);
    if stage > cur {
        set_mutilation_stage(mask, zone, stage)
    } else {
        mask
    }
}

pub const fn mutilation_quadrant(mask: u16) -> u8 {
    ((mask >> 14) & 0b11) as u8
}

pub const fn set_mutilation_quadrant(mask: u16, quadrant: u8) -> u16 {
    (mask & 0x3FFF) | (((quadrant & 0b11) as u16) << 14)
}

/// Synchronizes legacy `destroyed_zones_mask` (`u8`, bit `0x80` = obliterated)
/// from `mutilation_mask` (`u16`), setting bit `1 << zone` whenever `stage >= 2`.
pub const fn sync_destroyed_mask_from_mutilation(destroyed_mask: u8, mutilation_mask: u16) -> u8 {
    let mut out = destroyed_mask;
    let mut i = 0u8;
    while i < 7 {
        let stage = ((mutilation_mask >> (i * 2)) & 0b11) as u8;
        if stage >= MUTILATION_STAGE_DESTROYED {
            out |= 1u8 << i;
        }
        i += 1;
    }
    out
}

/// Atomic player body identity on wire tags `0x42`/`0x43`/`0x47`. Age 0 is a fresh event,
/// 1..59999 a late snapshot and 60000 a terminal removal.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CorpseBinding {
    pub corpse_id: u32,
    pub age_ms: u16,
    pub event_seq: u16,
    pub yaw_rad: f32,
    pub prone: bool,
    /// Upright stagger clip (`0..=17`), retained for observers who join after the live cue.
    pub stagger: Option<u8>,
    pub destroyed_mask: u8,
    pub mutilation_mask: u16,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CorpseRagdollMsg {
    pub binding: Option<CorpseBinding>,
    pub entity_id: u32,
    pub pos: [f64; 3],
    pub impulse: [f32; 3],
    pub dismemberment: DismembermentKind,
    pub destroyed_zone: Option<BodyZone>,
    pub spawn_blood_pool: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeatOccupantEntry {
    pub seat_id: String,
    pub player_entity_id: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeatOccupancyMsg {
    pub vehicle_id: u32,
    pub occupants: Vec<SeatOccupantEntry>,
}

pub const NPC_HELMET_VISUAL_NONE: u8 = 0;
pub const NPC_HELMET_VISUAL_6B47: u8 = 1;
pub const NPC_HELMET_VISUAL_FAST: u8 = 2;
pub const MAX_NPC_HELMET_VISUAL: u8 = NPC_HELMET_VISUAL_FAST;

pub const NPC_VEST_VISUAL_NONE: u8 = 0;
pub const NPC_VEST_VISUAL_6B45: u8 = 1;
pub const NPC_VEST_VISUAL_JPC: u8 = 2;
pub const MAX_NPC_VEST_VISUAL: u8 = NPC_VEST_VISUAL_JPC;

pub const NPC_WEAPON_VISUAL_NONE: u8 = 0;
pub const NPC_WEAPON_VISUAL_AK12: u8 = 1;
pub const NPC_WEAPON_VISUAL_M4A1: u8 = 2;
pub const NPC_WEAPON_VISUAL_AWM: u8 = 3;
pub const NPC_WEAPON_VISUAL_SVDS: u8 = 4;
pub const NPC_WEAPON_VISUAL_GLOCK17: u8 = 5;
pub const NPC_WEAPON_VISUAL_DEAGLE: u8 = 6;
pub const MAX_NPC_WEAPON_VISUAL: u8 = NPC_WEAPON_VISUAL_DEAGLE;

pub const NPC_AI_FLAG_CROUCHING: u8 = 1 << 0;
pub const NPC_AI_FLAG_AIMING: u8 = 1 << 1;
pub const NPC_AI_FLAG_FIRING: u8 = 1 << 2;
pub const NPC_AI_FLAG_SPRINTING: u8 = 1 << 3;
pub const NPC_AI_FLAG_RELOADING: u8 = 1 << 4;
pub const NPC_AI_FLAG_LIMPING: u8 = 1 << 5;
/// Distinguishes a medical downed state from an ordinary recoverable fall.
pub const NPC_AI_FLAG_DOWNED: u8 = 1 << 6;
/// Tactical weapon flashlight active on this NPC (drives 3P spotlight & Tarkov glare).
pub const NPC_AI_FLAG_FLASHLIGHT: u8 = 1 << 7;

/// Extended AI action/peek bits serialized in `0x45` (`RagdollNpcBatch`).
pub const NPC_AI_EXT_HEALING: u8 = 1 << 0;
pub const NPC_AI_EXT_THROWING_GRENADE: u8 = 1 << 1;
pub const NPC_AI_EXT_PEEK_LEFT: u8 = 1 << 2;
pub const NPC_AI_EXT_PEEK_RIGHT: u8 = 1 << 3;
pub const NPC_AI_EXT_MED_SHIFT: u8 = 4;
pub const NPC_AI_EXT_MED_MASK: u8 = 0b11 << 4;
pub const NPC_AI_EXT_MED_BANDAGE: u8 = 0;
pub const NPC_AI_EXT_MED_TOURNIQUET: u8 = 1;
pub const NPC_AI_EXT_MED_PAINKILLER: u8 = 2;
pub const NPC_AI_EXT_THROW_SMOKE: u8 = 1 << 4;
/// 2-bit parkour animation code packed into free bits `6..=7` of `ai_ext_flags`:
/// `0 = none`, `1 = Mantle1B`, `2 = Vault1B`, `3 = Climb2B`.
pub const NPC_AI_EXT_PARKOUR_SHIFT: u8 = 6;
pub const NPC_AI_EXT_PARKOUR_MASK: u8 = 0b11 << 6;
pub const NPC_AI_EXT_PARKOUR_MANTLE_1B: u8 = 1;
pub const NPC_AI_EXT_PARKOUR_VAULT_1B: u8 = 2;
pub const NPC_AI_EXT_PARKOUR_CLIMB_2B: u8 = 3;

pub const NPC_SKIN_VISUAL_DEFAULT: u8 = 0;
pub const NPC_SKIN_VISUAL_RU_RATNIK: u8 = 1;
pub const NPC_SKIN_VISUAL_NATO_PMC: u8 = 2;
pub const NPC_SKIN_VISUAL_BANDIT: u8 = 3;
pub const MAX_NPC_SKIN_VISUAL: u8 = NPC_SKIN_VISUAL_BANDIT;

/// Stable across follow-up impulses and Downed -> Dead. Age saturates at u16::MAX.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NpcFall {
    pub generation: u16,
    pub age_ms: u16,
    pub stagger: Option<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RagdollNpcEntry {
    pub fall: Option<NpcFall>,
    pub npc_id: u32,
    pub pos: [f64; 3],
    pub vel: [f32; 3],
    pub yaw_rad: f32,
    pub posture: NpcPosture,
    pub lean_dir_rad: f32,
    pub anim_progress: f32,
    pub destroyed_zones_mask: u8,
    pub impulse: [f32; 3],
    pub event_seq: u16,
    pub helmet_visual_id: u8,
    pub vest_visual_id: u8,
    pub weapon_visual_id: u8,
    pub ai_flags: u8,
    pub ai_ext_flags: u8,
    pub skin_visual_id: u8,
    pub mutilation_mask: u16,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RagdollNpcBatchMsg {
    pub npcs: Vec<RagdollNpcEntry>,
}

/// Persistent bone-attached armor hit hole or ricochet gouge decal on a vehicle.
#[derive(Debug, Clone, PartialEq)]
pub struct VehicleHitDecalMsg {
    pub vehicle_id: u32,
    pub parent_bone: String,
    pub local_pos: [f32; 3],
    pub local_normal: [f32; 3],
    pub caliber_mm: f32,
    pub kind: ImpactKind,
    pub local_dir: [f32; 3],
    pub shell_style: u8,
}

/// Spatial mechanical/combat cue or crew voice callout on a vehicle.
#[derive(Debug, Clone, PartialEq)]
pub struct VehicleCueMsg {
    pub vehicle_id: u32,
    pub kind: VehicleCueKind,
    pub pos: [f64; 3],
    pub intensity: f32,
}

/// Request to deploy or undeploy a vehicle's stabilizer spades/outriggers (`0x06`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeployToggleMsg {
    pub vehicle_id: u32,
    pub deploy: bool,
}

/// Indirect fire aim calculation request from the tactical satellite map (`0x07`).
#[derive(Debug, Clone, PartialEq)]
pub struct IndirectAimRequestMsg {
    pub vehicle_id: u32,
    /// `0 = SpgPoint`, `1 = SpgMrsi`, `2 = MlrsArea`, `3 = MlrsCreepingLine`, `4 = MlrsMultiTarget`.
    pub mode: u8,
    /// `0 = Low`, `1 = High`.
    pub arc: u8,
    /// `0..=7` explicit propellant charge index, or `0xFF` for Auto.
    pub charge_index: u8,
    pub mrsi_rounds: u8,
    pub salvo_count: u8,
    pub zone_radius_m: f32,
    pub target_a: [f64; 3],
    pub target_b: Option<[f64; 3]>,
    pub extra_targets: Vec<[f64; 3]>,
}

/// Indirect fire execution, cancellation, or pod reload order (`0x08`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IndirectFireOrderMsg {
    pub vehicle_id: u32,
    /// `0 = Execute`, `1 = Cancel`, `2 = ReloadPod`.
    pub action: u8,
}

/// Manual quadrant elevation/azimuth and charge/arc/salvo input in direct/non-map mode (`0x09`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ManualQuadrantInputMsg {
    pub vehicle_id: u32,
    /// `0..=7` explicit propellant charge index, or `0xFF` for Auto.
    pub charge_index: u8,
    /// `0 = Low`, `1 = High`.
    pub arc: u8,
    pub salvo_count: u8,
    pub azimuth_delta_rad: f32,
    pub elevation_delta_rad: f32,
}

/// Active manual target spotting raycast request (`0x0A`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpotTargetRequestMsg {
    pub eye_pos: [f64; 3],
    pub look_dir: [f32; 3],
    pub flags: u8,
}

/// Single satellite surface tile request entry in `MapTilesRequestMsg`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MapTileRequestEntry {
    pub tile_x: i32,
    pub tile_z: i32,
    pub known_revision: u32,
}

/// Request missing or outdated satellite terrain tiles (`0x0B`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapTilesRequestMsg {
    pub tiles: Vec<MapTileRequestEntry>,
}

/// Strategic satellite map chunk-streaming center override (`0x20`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StrategicViewCenterMsg {
    pub active: bool,
    pub chunk_x: i32,
    pub chunk_z: i32,
    pub radius: u8,
}

/// Scheduled shot entry within an MRSI sequence.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MrsiRoundPlan {
    pub charge_idx: u8,
    pub pitch_rad: f32,
    pub fire_delay_s: f32,
    pub flight_time_s: f32,
}

/// Ballistic indirect-fire solver result sent to vehicle crew (`0x11`).
#[derive(Debug, Clone, PartialEq)]
pub struct IndirectSolutionMsg {
    pub vehicle_id: u32,
    pub feasible: bool,
    /// `0..=7` (`0=None, 1=OutOfRange, 2=TooClose, 3=ObstacleBlocked, 4=YawLimit, 5=CabHazard, 6=FccDisabled, 7=NotDeployed`).
    pub reject_reason: u8,
    pub resolved_charge: u8,
    pub target_yaw_rad: f32,
    pub target_pitch_rad: f32,
    pub flight_time_s: f32,
    pub apex_y: f32,
    pub disp_long_m: f32,
    pub disp_lat_m: f32,
    pub aim_bloom: f32,
    pub obstacle_hit: Option<[f64; 3]>,
    pub mrsi_schedule: Vec<MrsiRoundPlan>,
    pub salvo_first_impact_s: f32,
    pub salvo_last_impact_s: f32,
}

/// Unit position and heading blip on the tactical artillery map.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapBlip {
    pub id: u32,
    pub team: u8,
    pub unit_kind: u8,
    pub pos: [f64; 3],
    pub yaw_rad: f32,
    pub remaining_s: f32,
}

/// Active friendly laser designator spot on the tactical artillery map.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LaserSpotBlip {
    pub spotter_id: u32,
    pub pos: [f64; 3],
    pub remaining_s: f32,
}

/// Periodic snapshot of allied units, spotted enemies, and laser spots (`0x12`).
#[derive(Debug, Clone, PartialEq)]
pub struct TacticalMapSnapshotMsg {
    pub server_tick: u32,
    pub blips: Vec<MapBlip>,
    pub laser_spots: Vec<LaserSpotBlip>,
}

/// Authoritative position/velocity update for a guided projectile in flight.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProjectileUpdateEntry {
    pub projectile_id: u32,
    pub pos: [f64; 3],
    pub vel: [f32; 3],
    /// `0 = Boost`, `1 = Midcourse`, `2 = TerminalDive`.
    pub flight_phase: u8,
}

/// Batched trajectory updates for active guided rockets and shells (`0x13`).
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectileUpdateBatchMsg {
    pub updates: Vec<ProjectileUpdateEntry>,
}

/// Rocket launcher backblast cone VFX/audio trigger (`0x14`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BackblastEventMsg {
    pub vehicle_id: u32,
    pub origin: [f64; 3],
    pub dir: [f32; 3],
    pub length_m: f32,
    pub half_angle_deg: f32,
    pub intensity: f32,
}

/// Immediate response to a client `SpotTargetRequestMsg` (`0x15`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpotFeedbackMsg {
    pub hit: bool,
    pub cooldown_s: f32,
    pub target_id: Option<u32>,
    pub target_pos: Option<[f64; 3]>,
}

/// Compressed satellite terrain surface tile chunk (`0x16`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapTileChunkMsg {
    pub tile_x: i32,
    pub tile_z: i32,
    pub revision: u32,
    pub step_blocks: u8,
    pub side_cells: u8,
    pub zlib_payload: Vec<u8>,
}

/// Overpressure blast wave event broadcast for delayed camera shake and concussion (`0x1B`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlastWaveEventMsg {
    pub origin: [f64; 3],
    pub tnt_eq_kg: f32,
    pub dir: [f32; 3],
    /// `0.0` = omnidirectional, `> 0.0` = directional muzzle/backblast factor.
    pub directivity: f32,
    /// `0 = Explosion`, `1 = CannonMuzzle`, `2 = Backblast`, `3 = RatoLaunch`, `4 = ShahedDetonation`, `5 = GrenadeBlast`.
    pub source_kind: u8,
    pub max_radius_m: f32,
    pub emitted_tick: u32,
}

/// Handheld or seated vehicle radio device control request (`0x15`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RadioDeviceControlMsg {
    /// `0 = Handheld`, `1 = SeatedVehicle`.
    pub target: u8,
    pub vehicle_id: u32,
    pub power_on: bool,
    pub freq_khz: u32,
    pub volume_01: f32,
    pub squelch_on: bool,
    pub scan_request: bool,
}

/// Handheld radio push-to-talk key state (`0x16`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RadioPttStateMsg {
    pub transmitting: bool,
}

/// Dual-mode EW jammer configuration update (`0x17`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EwJammerConfigMsg {
    /// `0` = carried in hands, `> 0` = deployed/mounted jammer ID.
    pub jammer_id: u32,
    pub active: bool,
    /// `0 = UavOnly`, `1 = RadioNarrow`, `2 = RadioWide`.
    pub jam_mode: u8,
    pub center_freq_khz: u32,
    pub bandwidth_khz: u16,
}

/// EW jammer placement, mounting, pickup, or carried toggle (`0x18`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EwJammerMountActionMsg {
    /// `0 = AttachVehicle`, `1 = PlaceGround`, `2 = PickUp`, `3 = ToggleCarried`.
    pub action: u8,
    pub target_jammer_id: u32,
    pub vehicle_id: u32,
    pub eye_pos: [f64; 3],
    pub look_dir: [f32; 3],
}

/// Request/refresh UDP radio audio session credentials (`0x19`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RadioUdpAuthRequestMsg {
    pub client_nonce: u32,
}

/// UDP audio session parameters sent to client (`0x21`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RadioUdpSessionMsg {
    pub udp_port: u16,
    pub session_token: u64,
    pub sample_rate_hz: u16,
    pub frame_ms: u8,
}

/// Visual/audio state for a nearby vehicle cab radio.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VehicleRadioVisual {
    pub vehicle_id: u32,
    pub power_on: bool,
    pub freq_khz: u32,
    pub vol_01: f32,
    pub scanning: bool,
}

/// Visual equipment/TX indicator state for a nearby peer player.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeerRadioVisual {
    pub entity_id: u32,
    pub radio_held: bool,
    pub radio_power: bool,
    pub handheld_vol_u8: u8,
    pub tx_active: bool,
    pub jammer_held: bool,
}

/// Authoritative radio state sync for own handheld, nearby cabs, and peers (`0x22`).
#[derive(Debug, Clone, PartialEq)]
pub struct RadioStateSyncMsg {
    pub handheld_present: bool,
    pub handheld_power: bool,
    pub handheld_freq_khz: u32,
    pub handheld_vol: f32,
    pub handheld_squelch: bool,
    pub handheld_tx: bool,
    pub handheld_scanning: bool,
    pub nearby_vehicle_radios: Vec<VehicleRadioVisual>,
    pub active_peers_tx: Vec<PeerRadioVisual>,
}

/// Detected RF spectrum activity peak (never populated for `device_kind = 0`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpectrumPeak {
    pub freq_khz: u32,
    pub strength_u8: u8,
    /// `0 = None`, `1 = Station`, `2 = Voice`.
    pub kind: u8,
}

/// Jammed RF frequency band curtain entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JammedBand {
    pub center_khz: u32,
    pub half_bw_khz: u16,
    pub intensity_u8: u8,
}

/// Periodic RF spectrum and link-quality telemetry snapshot (`0x23`).
#[derive(Debug, Clone, PartialEq)]
pub struct RadioSpectrumSnapshotMsg {
    /// `0 = Handheld`, `1 = Vehicle`, `2 = Jammer`.
    pub device_kind: u8,
    pub signal_q: f32,
    pub detune_01: f32,
    pub jammer_01: f32,
    /// `0 = None`, `1 = Station`, `2 = Voice`.
    pub rx_kind: u8,
    pub peaks: Vec<SpectrumPeak>,
    pub jammed_bands: Vec<JammedBand>,
}

/// Automatic frequency scan progress/lock notification (`0x24`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RadioScanResultMsg {
    /// `0 = Handheld`, `1 = SeatedVehicle`.
    pub target: u8,
    /// `0 = Stepping`, `1 = Locked`, `2 = CancelledOrNotFound`.
    pub state: u8,
    pub current_freq_khz: u32,
}

/// Authoritative state of a single carried, ground-deployed, or vehicle-mounted EW jammer.
#[derive(Debug, Clone, PartialEq)]
pub struct EwJammerEntry {
    pub jammer_id: u32,
    pub owner_entity_id: u32,
    pub team_id: u8,
    /// `0 = Carried`, `1 = GroundDeployed`, `2 = VehicleMounted`.
    pub placement_mode: u8,
    pub active: bool,
    /// `0 = UavOnly`, `1 = RadioNarrow`, `2 = RadioWide`.
    pub jam_mode: u8,
    pub center_freq_khz: u32,
    pub half_bw_khz: u16,
    pub pos: [f64; 3],
    pub yaw_rad: f32,
    pub attach_vehicle_id: u32,
    pub attach_bone: String,
    pub attach_local_pos: [f32; 3],
    pub attach_local_normal: [f32; 3],
    pub radius_m: f32,
    /// `< 0.0` = vehicle generator power, else `0.0..=1.0` remaining battery ratio.
    pub battery_ratio: f32,
    pub hp_ratio: f32,
    pub just_destroyed: bool,
}

/// Unified EW jammer sync frame (`0x25`).
#[derive(Debug, Clone, PartialEq)]
pub struct EwJammerRadioSyncMsg {
    pub jammers: Vec<EwJammerEntry>,
}

/// Route waypoint entry in `UavLaunchOrderMsg` and `UavSpawnMsg`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UavWaypointEntry {
    pub x: f64,
    pub z: f64,
    pub cruise_alt_m: f32,
}

/// Infantry interaction with a deployed UAV launcher (`0x0C`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UavLauncherInteractMsg {
    pub launcher_id: u32,
    /// `0 = OpenTablet`, `1 = RotateYaw`, `2 = ReloadDrone`, `3 = PackUp`.
    pub action: u8,
    pub target_yaw_rad: f32,
}

/// Flight mission and launch order for a fixed-wing UAV (`0x0D`).
#[derive(Debug, Clone, PartialEq)]
pub struct UavLaunchOrderMsg {
    pub launcher_id: u32,
    pub uav_spec_id: String,
    /// `0 = DirectDive`, `1 = LoiterOrbit`.
    pub terminal_mode: u8,
    pub default_cruise_alt_m: f32,
    pub dive_angle_deg: f32,
    pub orbit_radius_m: f32,
    pub waypoints: Vec<UavWaypointEntry>,
    pub target_pos: [f64; 3],
}

/// In-flight command for an active loitering/recon UAV (`0x0E`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UavCommandMsg {
    pub uav_id: u32,
    /// `0 = DiveNow`, `1 = Retarget`, `2 = AbortSelfDestruct`, `3 = ReturnToHome`.
    pub action: u8,
    pub new_target_pos: Option<[f64; 3]>,
}

/// Infantry hand-thrown frag grenade lifecycle action (`0x0F`).
#[derive(Debug, Clone, PartialEq)]
pub struct ThrowGrenadeMsg {
    pub grenade_id: String,
    /// `0 = StartPinPull`, `1 = StartCook`, `2 = ThrowHigh`, `3 = ThrowUnderhand`, `4 = CancelPin`.
    pub action: u8,
    pub eye_pos: [f64; 3],
    pub throw_dir: [f32; 3],
}

/// Private, server-authoritative workbench state. Empty ID means the slot is clear.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BenchSnapshotMsg {
    pub drone_id: String,
    pub battery_installed: bool,
    pub item_id: String,
}

pub const BENCH_SUBSCRIBE: u8 = 7;
pub const PLACE_CAMERA_ONLY: u8 = 8;

/// On-foot UAV, launcher, thrown EW jammer, recovery, and 3D workbench loadout action (`0x10`).
#[derive(Debug, Clone, PartialEq)]
pub struct UavEquipmentActionMsg {
    /// `0 = ThrowEwJammer`, `1 = PlaceLauncher`, `2 = HandLaunchPuma`, `3 = LaunchQuad`, `4 = RecoverUav`, `5 = ConfigureDroneLoadout`, `6 = PlaceQuadGround`,
    /// `7 = BenchSubscribe`, `8 = PlaceCameraOnly`.
    pub action: u8,
    pub target_uav_id: u32,
    pub eye_pos: [f64; 3],
    pub look_dir: [f32; 3],
    pub drone_id: String,
    pub battery_installed: bool,
    pub payload_id: String,
    pub fiber_spool: bool,
}

/// High-frequency pilot control input for FPV, Mavic 3T, and manual Lancet-3 dive (`0x11`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FpvControlInputMsg {
    pub uav_id: u32,
    pub seq: u32,
    /// `0 = Stabilized`, `1 = Acro`, `2 = HoverRecon`.
    pub flight_mode: u8,
    pub throttle: f32,
    pub pitch: f32,
    pub roll: f32,
    pub yaw: f32,
    pub cam_tilt_deg: f32,
    /// `bit 0 = detonate_manual`, `bit 1 = rth_request`, `bit 2 (0x04) = motors_armed`.
    pub flags: u8,
}

/// Gimbal, zoom, FLIR, ground lock, nadir, optical lock, and LRF laser control (`0x12`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UavGimbalControlMsg {
    pub uav_id: u32,
    pub gimbal_yaw_rad: f32,
    pub gimbal_pitch_rad: f32,
    /// `0..=3`.
    pub zoom_index: u8,
    /// `0 = Normal`, `1 = Nvg`, `2 = Flir`.
    pub sensor_mode: u8,
    /// `0 = Update`, `1 = ToggleGroundLock`, `2 = ToggleNadir`, `3 = RequestOpticalLock`, `4 = ClearOpticalLock`, `5 = LrfLaserPing`.
    pub action: u8,
}

/// Mavic 3T ordnance drop release command (`0x13`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UavPayloadDropMsg {
    pub uav_id: u32,
    /// `0..=1`.
    pub slot_index: u8,
}

/// Live UAV camera feed enter, exit, and cycle command (`0x14`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UavCameraSwitchMsg {
    /// `0 = EnterFeed`, `1 = ExitFeed`, `2 = CycleNext`, `3 = CyclePrev`.
    pub action: u8,
    pub uav_id: u32,
}

/// Authoritative field UAV launcher state sync (`0x17`).
#[derive(Debug, Clone, PartialEq)]
pub struct UavLauncherStateMsg {
    pub launcher_id: u32,
    pub team_id: u8,
    pub spec_id: String,
    pub pos: [f64; 3],
    pub yaw_rad: f32,
    /// `0 = Armed`, `1 = Firing`, `2 = Reloading`, `3 = Empty`, `4 = Despawned`.
    pub state: u8,
    pub reload_progress: f32,
    pub reserve_drones: u8,
}

/// Authoritative UAV spawn broadcast (`0x18`).
#[derive(Debug, Clone, PartialEq)]
pub struct UavSpawnMsg {
    pub uav_id: u32,
    pub owner_launcher_id: u32,
    pub owner_entity_id: u32,
    pub team_id: u8,
    pub spec_id: String,
    pub payload_id: String,
    pub flags: u16,
    pub pos: [f64; 3],
    pub vel: [f32; 3],
    pub yaw_rad: f32,
    pub pitch_rad: f32,
    pub roll_rad: f32,
    /// `0 = DirectDive`, `1 = LoiterOrbit`.
    pub terminal_mode: u8,
    pub orbit_radius_m: f32,
    pub waypoints: Vec<UavWaypointEntry>,
    pub target_pos: [f64; 3],
}

/// Single UAV kinematic snapshot entry inside `UavStateBatchMsg`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UavStateEntry {
    pub uav_id: u32,
    pub pos: [f64; 3],
    pub vel: [f32; 3],
    pub yaw_rad: f32,
    pub pitch_rad: f32,
    pub roll_rad: f32,
    pub elevon_left_rad: f32,
    pub elevon_right_rad: f32,
    pub gimbal_yaw_rad: f32,
    pub gimbal_pitch_rad: f32,
    pub prop_rpm: f32,
    pub flight_phase: UavFlightPhase,
    pub flags: u16,
    pub remaining_fuel_s: f32,
    pub active_waypoint_idx: u8,
}

/// Batched UAV state telemetry snapshot (`0x19`).
#[derive(Debug, Clone, PartialEq)]
pub struct UavStateBatchMsg {
    pub server_tick: u32,
    pub entries: Vec<UavStateEntry>,
}

/// Authoritative UAV despawn / detonation / recovery notification (`0x1A`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UavDespawnMsg {
    pub uav_id: u32,
    /// `0 = ImpactDetonation`, `1 = AirburstWarheadHit`, `2 = CrashDetonation`, `3 = FuelExhausted`, `4 = Despawned`, `5 = Recovered`.
    pub reason: u8,
    pub pos: [f64; 3],
    pub normal: [f32; 3],
    pub hit_vehicle_id: Option<u32>,
    pub warhead_detonated: bool,
}

/// Authoritative infantry grenade lifecycle and bounce event (`0x1C`).
#[derive(Debug, Clone, PartialEq)]
pub struct GrenadeEventMsg {
    pub grenade_entity_id: u32,
    pub thrower_entity_id: u32,
    pub grenade_id: String,
    /// `0 = PinPulled`, `1 = SpoonPopped`, `2 = SpawnThrown`, `3 = Bounce`, `4 = Detonate`, `5 = Despawn`, `6 = PinCancelled`.
    pub event_kind: u8,
    pub pos: [f64; 3],
    pub vel: [f32; 3],
    pub normal: [f32; 3],
    pub remaining_fuze_s: f32,
}

/// Drone-dropped munition release / detonation event (`0x1D`).
#[derive(Debug, Clone, PartialEq)]
pub struct UavDropProjectileMsg {
    pub drop_id: u32,
    pub source_uav_id: u32,
    pub ordnance_id: String,
    /// `0 = Released`, `1 = ImpactDetonate`, `2 = AirburstDetonate`.
    pub event_kind: u8,
    pub pos: [f64; 3],
    pub vel: [f32; 3],
    pub remaining_fuze_s: f32,
}

/// Personal operator UAV RF/fiber/HUD telemetry (`0x1E`). `uav_id = 0` forces camera detach.
#[derive(Debug, Clone, PartialEq)]
pub struct FpvLinkTelemetryMsg {
    pub uav_id: u32,
    /// `0 = None`, `1 = AnalogFpv`, `2 = DigitalHd`, `3 = LancetCam`.
    pub signal_mode: u8,
    pub link_q: f32,
    pub jammer_intensity: f32,
    pub fiber_optic: bool,
    pub fiber_used_m: f32,
    pub fiber_max_m: f32,
    pub fiber_tension_01: f32,
    pub battery_ratio: f32,
    pub agl_altitude_m: f32,
    pub drop_fall_time_s: f32,
    pub optical_lock_vehicle_id: u32,
    pub optical_lock_world_pos: [f64; 3],
    pub remaining_drops: u8,
    pub loaded_payload_id: String,
}

/// Active residual fuel fire patch entry inside `FuelFirePatchSyncMsg`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FuelFirePatchEntry {
    pub patch_id: u32,
    pub pos: [f64; 3],
    pub radius_m: f32,
    pub remaining_s: f32,
}

/// Snapshot of active residual burning fuel patches (`0x1F`).
#[derive(Debug, Clone, PartialEq)]
pub struct FuelFirePatchSyncMsg {
    pub patches: Vec<FuelFirePatchEntry>,
}

/// Fiber-optic spool filament polyline sync (`0x20`).
#[derive(Debug, Clone, PartialEq)]
pub struct FiberFilamentSyncMsg {
    pub uav_id: u32,
    pub snapped: bool,
    pub total_length_m: f32,
    pub nodes: Vec<[f32; 3]>,
}

/// Third-person equipment and grenade visual state entry for a nearby peer player.
#[derive(Debug, Clone, PartialEq)]
pub struct PeerUavVisualEntry {
    pub entity_id: u32,
    pub held_item_id: String,
    pub goggles_worn: bool,
    pub goggles_down: bool,
    pub operator_live: bool,
    pub stick_left_x: f32,
    pub stick_left_y: f32,
    pub stick_right_x: f32,
    pub stick_right_y: f32,
    pub grenade_pin_pulled: bool,
    pub grenade_spoon_popped: bool,
}

/// Batch of third-person UAV operator and grenade visual states (`0x26`).
#[derive(Debug, Clone, PartialEq)]
pub struct PeerUavVisualSyncMsg {
    pub peers: Vec<PeerUavVisualEntry>,
}

/// Wire DTO for a single localized wound on a 3D body zone.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WoundWireEntry {
    pub wound_id: u8,
    /// `0=LightBleed, 1=HeavyBleed, 2=Fracture, 3=LodgedShrapnel, 4=Burn`.
    pub kind: u8,
    pub severity_01: f32,
    /// `0=Front, 1=Back, 2=Outer, 3=Inner`.
    pub surface_side: u8,
    pub surface_u: f32,
    pub surface_v: f32,
}

/// Wire DTO for one body zone's detailed health, surgical cap, dressings, and wounds.
#[derive(Debug, Clone, PartialEq)]
pub struct DetailedZoneEntry {
    pub zone: BodyZone,
    pub hp: f32,
    pub max_hp_cap: f32,
    pub base_max_hp: f32,
    pub dressings_mask: u8,
    pub wounds: Vec<WoundWireEntry>,
}

/// Wire DTO for weapon & procedure handling modifiers derived from arm injuries.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WeaponModsWire {
    pub aim_sway_mult: f32,
    pub recoil_mult: f32,
    pub ads_speed_mult: f32,
    pub reload_speed_mult: f32,
    pub med_procedure_speed_mult: f32,
    /// Bit 0 = left_arm_impaired, bit 1 = right_arm_impaired.
    pub impaired_arm_flags: u8,
}

/// Client request to open/close inspection or start/cancel a treatment session (`0x28`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MedicalSessionRequestMsg {
    /// `0=OpenInspect, 1=Close, 2=StartProcedure, 3=CancelProcedure`.
    pub action: u8,
    /// `0=Self, 1=PlayerEntity, 2=RagdollNpc`.
    pub target_kind: u8,
    pub target_id: u32,
    pub zone: BodyZone,
    pub wound_id: u8,
    pub item_slot: u8,
    pub item_id: String,
}

/// One physical press (0x2D). Starts, numbered samples and releases share the
/// same request id so release can arrive even before the client sees the ack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MedicalHoldMsg {
    pub request_id: u32,
    /// 0=start, 1=held, 2=release.
    pub action: u8,
    pub pulse: u16,
    pub target_kind: u8,
    pub target_id: u32,
    /// 255 on the wire delegates the choice to the server.
    pub zone: Option<BodyZone>,
    pub item_slot: u8,
    pub item_id: String,
}

/// Current 20 Hz treatment timeline for the actor and nearby observers (0x2D).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MedicalHoldSyncMsg {
    pub entity_id: u32,
    pub session_id: u32,
    pub request_id: u32,
    /// 0=running, 1=completed, 2=cancelled.
    pub status: u8,
    pub target_kind: u8,
    pub target_id: u32,
    pub zone: BodyZone,
    pub elapsed_ticks: u16,
    pub duration_ticks: u16,
    pub steps: u8,
    pub item_id: String,
}

/// Client incremental step commit inside an active medical treatment session (`0x29`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MedicalActionCommitMsg {
    pub session_id: u32,
    /// `0..=11` matching `sector0_medical::StepCommitKind`.
    pub step_kind: u8,
    pub step_index: u8,
    /// Pill count `1..=6` or quantized syringe dose (`25/50/75/100`).
    pub param_u8: u8,
    pub zone: BodyZone,
    pub wound_id: u8,
}

/// Client food/water consumption action (`0x2A`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProvisionConsumeActionMsg {
    /// `0=Start, 1=CommitPortion, 2=Cancel`.
    pub action: u8,
    pub item_slot: u8,
    pub item_id: String,
}

/// Client on-demand request for a detailed injury snapshot of an ally or `RagdollNpc` (`0x2B`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MedicalInspectQueryMsg {
    /// `1=PlayerEntity, 2=RagdollNpc`.
    pub target_kind: u8,
    pub target_id: u32,
}

/// Owner-only detailed medical, metabolism, pharmacology, and limp snapshot (`0x28`).
#[derive(Debug, Clone, PartialEq)]
pub struct MedicalDetailedStateMsg {
    pub entity_id: u32,
    pub life_state: LifeStateKind,
    pub bleedout_s: f32,
    pub death_elapsed_s: f32,
    /// `0=Normal, 1=KnockedDown, 2=GettingUp`.
    pub posture: u8,
    pub knockdown_impulse: [f32; 3],
    pub energy: f32,
    pub hydration: f32,
    pub pain_01: f32,
    pub effective_pain_01: f32,
    pub painkiller_s: f32,
    pub painkiller_strength: f32,
    pub toxicity_01: f32,
    pub nausea_01: f32,
    pub adrenaline_s: f32,
    pub vomit_event_seq: u16,
    pub cough_event_seq: u16,
    /// `0=None, 1=SingleLeft, 2=SingleRight, 3=BothLegs`.
    pub limp_mode: u8,
    pub movement_speed_mult: f32,
    pub weapon_mods: WeaponModsWire,
    pub zones: [DetailedZoneEntry; 7],
}

/// On-demand detailed injury snapshot of an inspected ally or `RagdollNpc` (`0x29`).
#[derive(Debug, Clone, PartialEq)]
pub struct MedicalInspectSnapshotMsg {
    /// `1=PlayerEntity, 2=RagdollNpc`.
    pub target_kind: u8,
    pub target_id: u32,
    pub life_state: LifeStateKind,
    pub bleedout_s: f32,
    pub pain_01: f32,
    pub toxicity_01: f32,
    pub zones: [DetailedZoneEntry; 7],
}

/// Server acknowledgement / rejection for medical sessions and step commits (`0x2A`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MedicalSessionAckMsg {
    pub session_id: u32,
    /// `0=Accepted, 1=StepOk, 2=Completed, 3=Cancelled, 4=RejectedCabCramped, 5=RejectedBusy, 6=RejectedOutOfRange, 7=RejectedInvalidItem`.
    pub status: u8,
    pub required_steps: u8,
    pub completed_steps: u8,
}

/// Nearby-peer third-person medical/provision animation, dressings, and knockdown sync (`0x2B`).
#[derive(Debug, Clone, PartialEq)]
pub struct PeerMedicalVisualSyncMsg {
    pub entity_id: u32,
    /// `0=None, 1=SelfBandage, 2=SelfInject, 3=SelfPills, 4=SelfSurgery, 5=SelfEatDrink, 6=TreatAllyKneel, 7=VomitBend`.
    pub anim_kind: u8,
    pub held_item_id: String,
    pub target_kind: u8,
    pub target_id: u32,
    pub zone_dressings: [u8; 7],
    /// `0=Normal, 1=KnockedDown, 2=GettingUp`.
    pub posture: u8,
    pub knockdown_impulse: [f32; 3],
    pub event_seq: u16,
}

/// Post-mortem corpse crush / dismemberment update for a resting player corpse (`0x2C`/`0x48`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CorpsePostMortemUpdateMsg {
    pub corpse_id: u32,
    pub owner_entity_id: u32,
    pub posture: NpcPosture,
    pub destroyed_zones_mask: u8,
    pub impulse: [f32; 3],
    pub event_seq: u16,
    pub mutilation_mask: u16,
    /// `0..=6` (`BodyZone`) or `CORPSE_HIT_ZONE_UNKNOWN` (`0xFF`).
    pub hit_zone: u8,
}

/// Client request to fire the equipped firearm (`0x30`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WeaponFireRequestMsg {
    pub shot_seq: u32,
    pub muzzle_world: [f64; 3],
    pub aim_dir: [f32; 3],
    pub ads_active: bool,
    pub mounted: bool,
    pub obstruction_q: u8,
}

/// Client discrete firearm action request (`0x31`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WeaponActionRequestMsg {
    /// `0=ReloadStart, 1=ReloadCancel, 2=CycleFireMode, 3=ToggleTactical, 4=CycleTacticalMode, 5=MagCheck, 6=ToggleCustomizeMode`.
    pub action: u8,
    /// `-1` = auto-select fullest compatible magazine in inventory.
    pub preferred_mag_slot: i8,
}

/// Client diegetic weapon attachment attach/detach/swap request (`0x32`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WeaponAttachSwapRequestMsg {
    pub weapon_slot: u8,
    /// `0..=4` (`0=Optic, 1=Muzzle, 2=Underbarrel, 3=Tactical, 4=Mag`).
    pub slot_kind: u8,
    /// `-1` = detach to inventory, `>= 0` = equip/swap with inventory slot.
    pub target_inv_slot: i8,
}

/// Client 3D magazine-packing session action (`0x33`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MagPackActionMsg {
    /// `0=OpenSession, 1=CloseSession, 2=SwitchBoxSlot, 3=LoadOne, 4=UnloadOne`.
    pub op: u8,
    pub mag_slot: u8,
    pub box_slot: u8,
}

/// Client tactical stance transition request (`0x34`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlayerStanceRequestMsg {
    /// `0=Stand, 1=Crouch, 2=Prone`.
    pub target_stance: u8,
    pub from_sprint: bool,
}

/// Client weapon wall-obstruction, ADS progress, and tactical/NVG/lean flag sync (`0x35`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WeaponObstructionSyncMsg {
    pub obstruction_q: u8,
    pub ads_01_q: u8,
    /// Bits `0..=2` = tactical mode, bit `3` = `infantry_nvg_active`, bits `4..=7` = signed 4-bit Q/E lean nibble.
    pub tactical_flags: u8,
}

/// High nibble (`bits 4..=7`) of `tactical_flags` carrying a signed 4-bit Q/E lean value (`-7..=+7`).
pub const TACTICAL_FLAG_LEAN_MASK: u8 = 0xF0;

/// Packs a normalized Q/E lean value (`-1.0..=+1.0`) into bits `4..=7` of `tactical_flags`
/// as a 4-bit signed nibble (`-7..=+7`), mapping `0.0 -> 0x00` for 100% wire compatibility.
pub fn pack_tactical_lean(lean_01: f32) -> u8 {
    let clamped = if lean_01.is_finite() {
        lean_01.clamp(-1.0, 1.0)
    } else {
        0.0
    };
    let n = (clamped * 7.0).round() as i8;
    (n as u8) << 4
}

/// Unpacks the 4-bit signed Q/E lean nibble from bits `4..=7` of `tactical_flags` into `[-1.0, 1.0]`.
pub fn unpack_tactical_lean(flags: u8) -> f32 {
    (((flags as i8) >> 4) as f32 / 7.0).clamp(-1.0, 1.0)
}

/// Packed wire reload state constants for `WeaponStateSyncMsg.reload_state` (`0x30`).
/// Low 3 bits store phase (`0..=7`), high 5 bits store cyclic repeat index (`0..=31`).
pub const RELOAD_PHASE_IDLE: u8 = 0;
pub const RELOAD_PHASE_TACTICAL: u8 = 1;
pub const RELOAD_PHASE_DRY: u8 = 2;
pub const RELOAD_PHASE_CYCLIC_START: u8 = 3;
pub const RELOAD_PHASE_CYCLIC_EMPTY_START: u8 = 4;
pub const RELOAD_PHASE_CYCLIC_LOOP: u8 = 5;
pub const RELOAD_PHASE_CYCLIC_END: u8 = 6;
pub const RELOAD_PHASE_CYCLIC_CANCEL: u8 = 7;
pub const RELOAD_PHASE_MASK: u8 = 0x07;
pub const RELOAD_CYCLE_SHIFT: u8 = 3;
pub const MAX_RELOAD_CYCLE_INDEX: u8 = 31;

/// Packs reload phase (`0..=7`) and cyclic repeat index (`0..=31`) into `WeaponStateSyncMsg.reload_state`.
/// Preserves bit-for-bit parity with legacy `0=Idle`, `1=Tactical`, `2=Dry` when `cycle_index == 0`.
pub const fn pack_reload_state(phase: u8, cycle_index: u8) -> u8 {
    let p = phase & RELOAD_PHASE_MASK;
    let c = if cycle_index > MAX_RELOAD_CYCLE_INDEX {
        MAX_RELOAD_CYCLE_INDEX
    } else {
        cycle_index
    };
    p | (c << RELOAD_CYCLE_SHIFT)
}

/// Extracts the reload phase (`0..=7`) from a packed `WeaponStateSyncMsg.reload_state` byte.
pub const fn reload_state_phase(raw: u8) -> u8 {
    raw & RELOAD_PHASE_MASK
}

/// Extracts the cyclic reload repeat index (`0..=31`) from a packed `WeaponStateSyncMsg.reload_state` byte.
pub const fn reload_state_cycle(raw: u8) -> u8 {
    raw >> RELOAD_CYCLE_SHIFT
}

/// Owner-only authoritative firearm state synchronization (`0x30`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WeaponStateSyncMsg {
    pub weapon_id: String,
    pub chamber_ammo_id: u8,
    pub mag_id: String,
    pub mag_count: u8,
    pub mag_cap: u8,
    pub fire_mode: u8,
    pub tactical_mode: u8,
    pub bolt_locked_open: bool,
    pub heat_q: u8,
    pub reload_state: u8,
    pub reload_remaining_ms: u16,
    pub equipped_attachments: [String; 5],
    pub reject_reason: u8,
}

/// Authoritative gunshot broadcast for VFX, tracer, and delayed acoustics (`0x31`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WeaponShotBroadcastMsg {
    pub shooter_entity_id: u32,
    pub weapon_kind: u8,
    pub muzzle_kind: u8,
    pub ammo_id: u8,
    pub suppressed: bool,
    pub muzzle_world: [f64; 3],
    pub velocity: [f32; 3],
    pub enclosure_q: u8,
}

/// Small-arms bullet impact and optional wall-penetration exit broadcast (`0x32`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WeaponBulletImpactMsg {
    pub pos: [f64; 3],
    pub normal: [f32; 3],
    pub material_class: u8,
    pub ammo_id: u8,
    pub penetrated: bool,
    pub exit_pos: Option<[f64; 3]>,
    pub break_block: bool,
}

/// Small-arms bullet ricochet broadcast (`0x33`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WeaponBulletBounceMsg {
    pub pos: [f64; 3],
    pub normal: [f32; 3],
    pub new_vel: [f32; 3],
    pub material_class: u8,
    pub ammo_id: u8,
    pub bounce_index: u8,
}

/// Owner-only authoritative magazine-packing session snapshot (`0x34`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MagPackSessionSyncMsg {
    pub active: bool,
    pub mag_slot: u8,
    pub box_slot: u8,
    pub mag_id: String,
    pub mag_cap: u8,
    pub mag_rounds: Vec<u8>,
    pub box_ammo_id: u8,
    pub box_count: u8,
    pub box_cap: u8,
    pub reject_reason: u8,
}

/// Authoritative tactical stance broadcast for a player entity (`0x35`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlayerStanceSyncMsg {
    pub entity_id: u32,
    /// `0=Stand, 1=Crouch, 2=Prone`.
    pub stance: u8,
    pub transition_ms: u16,
    pub crawling: bool,
}

/// Third-person firearm visual, attachments, obstruction, ADS, heat, and tactical sync (`0x36`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerWeaponVisualSyncMsg {
    pub entity_id: u32,
    pub weapon_id: String,
    pub equipped_attachments: [String; 5],
    pub tactical_flags: u8,
    pub obstruction_q: u8,
    pub ads_01_q: u8,
    pub heat_q: u8,
    pub bolt_locked_open: bool,
}

/// Optional shooter-only hit telemetry packet for range targets and QA (`0x37`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WeaponHitFeedbackMsg {
    pub target_entity_id: u32,
    pub body_zone: u8,
    pub penetrated_armor: bool,
    pub target_downed: bool,
}

pub const MOVEMENT_FLAG_SPRINTING: u8 = 1 << 0;
pub const MOVEMENT_FLAG_TAC_SPRINTING: u8 = 1 << 1;
pub const MOVEMENT_FLAG_HOLD_BREATH: u8 = 1 << 2;
pub const MOVEMENT_FLAG_ADS_HELD: u8 = 1 << 3;
pub const MOVEMENT_FLAG_MOUNTED: u8 = 1 << 4;

pub const MOVEMENT_EVENT_STATE_UPDATE: u8 = 0;
pub const MOVEMENT_EVENT_JUMP: u8 = 1;
pub const MOVEMENT_EVENT_ROLL: u8 = 2;
pub const MOVEMENT_EVENT_INSPECT: u8 = 3;
pub const MOVEMENT_EVENT_MELEE_BASH: u8 = 4;
pub const MOVEMENT_EVENT_HOLSTER_START: u8 = 5;
pub const MOVEMENT_EVENT_DRAW_START: u8 = 6;
pub const MOVEMENT_EVENT_MANTLE_1B: u8 = 7;
pub const MOVEMENT_EVENT_VAULT_1B: u8 = 8;
pub const MOVEMENT_EVENT_CLIMB_2B: u8 = 9;
pub const MOVEMENT_EVENT_PUNCH_AIR: u8 = 10;
pub const MOVEMENT_EVENT_PUNCH_HIT: u8 = 11;
pub const MOVEMENT_EVENT_MINE_BLOCK: u8 = 12;
pub const MOVEMENT_EVENT_GRENADE_PIN: u8 = 13;
pub const MOVEMENT_EVENT_GRENADE_COOK: u8 = 14;
pub const MOVEMENT_EVENT_GRENADE_CANCEL: u8 = 15;
pub const MOVEMENT_EVENT_BIPOD_DEPLOY: u8 = 16;
pub const MOVEMENT_EVENT_BIPOD_FOLD: u8 = 17;
pub const MAX_MOVEMENT_EVENT_KIND: u8 = MOVEMENT_EVENT_BIPOD_FOLD;

/// Client movement flags & discrete body-action event (`0x36`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlayerMovementEventMsg {
    pub movement_flags: u8,
    pub event_kind: u8,
    pub roll_dir_x_q: i8,
    pub roll_dir_z_q: i8,
}

pub const BODY_FLAG_SPRINTING: u16 = 1 << 0;
pub const BODY_FLAG_TAC_SPRINTING: u16 = 1 << 1;
pub const BODY_FLAG_CROUCHING: u16 = 1 << 2;
pub const BODY_FLAG_PRONE: u16 = 1 << 3;
pub const BODY_FLAG_CRAWLING: u16 = 1 << 4;
pub const BODY_FLAG_ADS: u16 = 1 << 5;
pub const BODY_FLAG_ROLLING: u16 = 1 << 6;
pub const BODY_FLAG_ROLL_PRONE: u16 = 1 << 7;
pub const BODY_FLAG_LIMP_SHIFT: u16 = 8;
pub const BODY_FLAG_LIMP_MASK: u16 = 0b11 << BODY_FLAG_LIMP_SHIFT;
pub const BODY_FLAG_MOVING: u16 = 1 << 10;
pub const BODY_FLAG_AIRBORNE: u16 = 1 << 11;
/// High 4 bits of `PlayerBodyAnimSyncMsg.locomotion_flags` carry cyclic reload repeat index (`0..=15`).
pub const BODY_FLAG_CYCLE_SHIFT: u16 = 12;
pub const BODY_FLAG_CYCLE_MASK: u16 = 0x0F << BODY_FLAG_CYCLE_SHIFT;

pub const fn pack_body_action_cycle(flags: u16, cycle_index: u8) -> u16 {
    (flags & !BODY_FLAG_CYCLE_MASK) | (((cycle_index as u16) & 0x0F) << BODY_FLAG_CYCLE_SHIFT)
}

pub const fn unpack_body_action_cycle(flags: u16) -> u8 {
    ((flags & BODY_FLAG_CYCLE_MASK) >> BODY_FLAG_CYCLE_SHIFT) as u8
}

pub const BODY_ACTION_NONE: u8 = 0;
pub const BODY_ACTION_HOLSTER: u8 = 1;
pub const BODY_ACTION_DRAW: u8 = 2;
pub const BODY_ACTION_DRAW_FIRST: u8 = 3;
pub const BODY_ACTION_RELOAD_TAC: u8 = 4;
pub const BODY_ACTION_RELOAD_DRY: u8 = 5;
pub const BODY_ACTION_MAG_CHECK: u8 = 6;
pub const BODY_ACTION_INSPECT: u8 = 7;
pub const BODY_ACTION_MELEE_BASH: u8 = 8;
pub const BODY_ACTION_FIRE_MODE: u8 = 9;
pub const BODY_ACTION_TAC_TOGGLE: u8 = 10;
pub const BODY_ACTION_CUSTOMIZE: u8 = 11;
pub const BODY_ACTION_MAG_PACK: u8 = 12;
pub const BODY_ACTION_ITEM_THROW: u8 = 13;
pub const BODY_ACTION_ITEM_PLACE: u8 = 14;
pub const BODY_ACTION_ITEM_RECOVER: u8 = 15;
pub const BODY_ACTION_GOGGLES_TOGGLE: u8 = 16;
pub const BODY_ACTION_MANTLE_1B: u8 = 17;
pub const BODY_ACTION_VAULT_1B: u8 = 18;
pub const BODY_ACTION_CLIMB_2B: u8 = 19;
pub const BODY_ACTION_PUNCH_AIR_R: u8 = 20;
pub const BODY_ACTION_PUNCH_AIR_L: u8 = 21;
pub const BODY_ACTION_PUNCH_HIT: u8 = 22;
pub const BODY_ACTION_MINE_BLOCK: u8 = 23;
pub const BODY_ACTION_GRENADE_PIN: u8 = 24;
pub const BODY_ACTION_GRENADE_COOK: u8 = 25;
pub const BODY_ACTION_GRENADE_WINDUP_UNDERHAND: u8 = 26;
pub const BODY_ACTION_RELOAD_START: u8 = 27;
pub const BODY_ACTION_RELOAD_EMPTY_START: u8 = 28;
pub const BODY_ACTION_RELOAD_LOOP: u8 = 29;
pub const BODY_ACTION_RELOAD_END: u8 = 30;
pub const BODY_ACTION_RELOAD_CANCEL: u8 = 31;
pub const BODY_ACTION_BIPOD_DEPLOY: u8 = 32;
pub const BODY_ACTION_BIPOD_REST: u8 = 33;
pub const BODY_ACTION_BIPOD_FOLD: u8 = 34;
pub const MAX_BODY_ACTION_KIND: u8 = BODY_ACTION_BIPOD_FOLD;

pub const STAMINA_FLAG_LEG_EXHAUSTED: u8 = 1 << 0;
pub const STAMINA_FLAG_ARM_EXHAUSTED: u8 = 1 << 1;
pub const STAMINA_FLAG_CREATIVE_EXEMPT: u8 = 1 << 2;
pub const STAMINA_FLAG_EXERTION_HEAVY: u8 = 1 << 3;

/// Owner-only server-authoritative diegetic dual-stamina & jump-fatigue sync (`0x38`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlayerStaminaSyncMsg {
    pub leg_stamina_q: u8,
    pub arm_stamina_q: u8,
    pub jump_fatigue_q: u8,
    pub flags: u8,
    pub jump_cooldown_ms: u16,
    pub roll_cooldown_ms: u16,
    pub landing_slow_ms: u16,
    pub landing_slow_mult_q: u8,
    /// Total carried equipment weight in centi-kilograms (`0.01 kg`, e.g. `1850 = 18.50 kg`).
    pub total_weight_kg_q: u16,
}

/// Server-authoritative 3P articulated body & action sync broadcast (`0x39`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlayerBodyAnimSyncMsg {
    pub entity_id: u32,
    pub locomotion_flags: u16,
    pub action_kind: u8,
    pub action_progress_q: u8,
    pub roll_dir_x_q: i8,
    pub roll_dir_z_q: i8,
    pub roll_progress_q: u8,
    pub fire_seq: u16,
}

pub const VOCAL_PAIN_SHARP_HIT: u8 = 0;
pub const VOCAL_PAIN_FRACTURE: u8 = 1;
pub const VOCAL_PAIN_BLEED_WEAK: u8 = 2;
pub const VOCAL_PAIN_BURN: u8 = 3;
pub const VOCAL_PAIN_STOMACH_NAUSEA: u8 = 4;
pub const VOCAL_EXERTION_BREATH: u8 = 5;
pub const VOCAL_JUMP_EFFORT: u8 = 6;
pub const VOCAL_COMBAT_CONTACT: u8 = 7;
pub const VOCAL_COMBAT_RELOADING: u8 = 8;
pub const VOCAL_COMBAT_GRENADE_OUT: u8 = 9;
pub const VOCAL_COMBAT_SMOKE_OUT: u8 = 10;
pub const VOCAL_COMBAT_FLANKING: u8 = 11;
pub const VOCAL_COMBAT_SUPPRESSING: u8 = 12;
pub const VOCAL_COMBAT_MAN_DOWN: u8 = 13;
pub const VOCAL_COMBAT_HEALING: u8 = 14;
pub const VOCAL_COMBAT_HEARD_SQUAD: u8 = 15;
pub const VOCAL_COMBAT_HEARD_SOLO: u8 = 16;
pub const VOCAL_COMBAT_GRENADE_INCOMING: u8 = 17;
pub const VOCAL_COMBAT_SEARCHING: u8 = 18;
pub const VOCAL_COMBAT_HURT: u8 = 19;
pub const VOCAL_COMBAT_DEATH: u8 = 20;
pub const MAX_VOCAL_KIND: u8 = VOCAL_COMBAT_DEATH;

/// 3D spatialized Russian pain/exertion vocal event broadcast within 18 m (`0x3A`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayerVocalEventMsg {
    pub entity_id: u32,
    pub vocal_kind: u8,
    pub intensity_q: u8,
    pub pos: [f64; 3],
}

/// Victim-only combat flinch impulse from melee bash or heavy shock (`0x3B`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayerCombatFlinchMsg {
    pub attacker_id: u32,
    pub dir: [f32; 3],
    pub strength_01: f32,
    pub cancel_ads: bool,
}

pub const GEAR_ACTION_EQUIP_HELMET: u8 = 0;
pub const GEAR_ACTION_UNEQUIP_HELMET: u8 = 1;
pub const GEAR_ACTION_EQUIP_VEST: u8 = 2;
pub const GEAR_ACTION_UNEQUIP_VEST: u8 = 3;
pub const GEAR_ACTION_SWAP_FRONT_PLATE: u8 = 4;
pub const GEAR_ACTION_SWAP_BACK_PLATE: u8 = 5;
pub const GEAR_ACTION_REMOVE_FRONT_PLATE: u8 = 6;
pub const GEAR_ACTION_REMOVE_BACK_PLATE: u8 = 7;
pub const GEAR_ACTION_OPEN_BACKPACK: u8 = 8;
pub const GEAR_ACTION_CLOSE_BACKPACK: u8 = 9;
pub const GEAR_ACTION_EQUIP_BACKPACK: u8 = 10;
pub const GEAR_ACTION_UNEQUIP_BACKPACK: u8 = 11;
pub const GEAR_ACTION_BACKPACK_MOVE: u8 = 12;
pub const GEAR_ACTION_TOGGLE_NVG: u8 = 13;
pub const GEAR_ACTION_CANCEL: u8 = 14;
pub const MAX_GEAR_ACTION_KIND: u8 = GEAR_ACTION_CANCEL;
pub const GEAR_ACTION_NONE: u8 = 255;

pub const GEAR_FLAG_NVG_ACTIVE: u8 = 1 << 0;
pub const GEAR_FLAG_BACKPACK_OPEN: u8 = 1 << 1;
pub const GEAR_FLAG_FRONT_FLAP_OPEN: u8 = 1 << 2;
pub const GEAR_FLAG_BACK_FLAP_OPEN: u8 = 1 << 3;

/// Sentinel `GearActionRequestMsg::param_a` referencing the inventory cursor slot.
pub const GEAR_PARAM_CURSOR_SLOT: u8 = 255;
/// `GearActionRequestMsg::flags` value indicating `param_b` carries a creative-cursor gear index.
pub const GEAR_FLAG_CREATIVE_CURSOR_ITEM: u8 = 1;

pub const ARMOR_IMPACT_STOPPED: u8 = 0;
pub const ARMOR_IMPACT_PENETRATED: u8 = 1;
pub const ARMOR_IMPACT_RICOCHETED: u8 = 2;
pub const MAX_ARMOR_IMPACT_OUTCOME: u8 = ARMOR_IMPACT_RICOCHETED;
pub const MAX_ARMOR_MATERIAL_TAG: u8 = 3;
pub const MAX_BACKPACK_SLOTS: usize = 30;

/// Client-to-server timed gear equip/unequip, 5A plate swap, backpack open/close/move & NVG toggle (`0x37`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GearActionRequestMsg {
    pub action_kind: u8,
    pub param_a: u8,
    pub param_b: u8,
    pub flags: u8,
}

/// Server-authoritative 1P/3P wearable armor, plate, backpack & NVG visual/action sync (`0x3C`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerGearSyncMsg {
    pub entity_id: u32,
    pub helmet_id: String,
    pub helmet_dur_q: u8,
    pub vest_id: String,
    pub vest_dur_q: u8,
    pub front_plate_id: String,
    pub front_plate_dur_q: u8,
    pub back_plate_id: String,
    pub back_plate_dur_q: u8,
    pub backpack_id: String,
    pub gear_flags: u8,
    pub active_action_kind: u8,
    pub active_action_progress_q: u8,
    /// Total carried gear mass in centi-kilograms (`0.01 kg`).
    pub total_gear_kg_q: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackpackSlotEntry {
    pub slot_index: u8,
    pub item_id: String,
    pub display_name: String,
    pub count: u16,
    pub durability_q: u8,
}

/// Owner-only server-authoritative backpack cold-storage inventory sync (`0x3D`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackpackContentsSyncMsg {
    pub backpack_id: String,
    pub capacity: u8,
    pub open: bool,
    pub total_weight_kg_q: u16,
    pub slots: Vec<BackpackSlotEntry>,
}

/// Broadcast armor impact telemetry for material-specific sparks/ceramic dust & helmet ricochet clang (`0x3E`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ArmorImpactEventMsg {
    pub target_entity_id: u32,
    pub body_zone: u8,
    pub outcome: u8,
    pub material: u8,
    pub pos: [f64; 3],
    pub normal: [f32; 3],
}

#[cfg(test)]
mod tests {
    use super::{TACTICAL_FLAG_LEAN_MASK, pack_tactical_lean, unpack_tactical_lean};

    #[test]
    fn tactical_lean_pack_unpack_roundtrip_and_bit_isolation() {
        assert_eq!(pack_tactical_lean(0.0), 0x00);
        assert_eq!(unpack_tactical_lean(0x00), 0.0);
        assert_eq!(pack_tactical_lean(f32::NAN), 0x00);
        assert_eq!(pack_tactical_lean(f32::INFINITY), 0x00);
        assert_eq!(pack_tactical_lean(-2.5), pack_tactical_lean(-1.0));
        assert_eq!(pack_tactical_lean(2.5), pack_tactical_lean(1.0));

        for (input, tol) in [
            (-1.0_f32, 1e-6_f32),
            (-0.5, 0.08),
            (0.0, 1e-6),
            (0.5, 0.08),
            (1.0, 1e-6),
        ] {
            let packed = pack_tactical_lean(input);
            assert_eq!(
                packed & !TACTICAL_FLAG_LEAN_MASK,
                0,
                "packed lean must not touch lower bits 0..=3 for input {input}"
            );
            let unpacked = unpack_tactical_lean(packed);
            assert!(
                (unpacked - input).abs() <= tol,
                "lean roundtrip mismatch for {input}: packed={packed:#04x}, unpacked={unpacked}"
            );

            for low in 0u8..=0x0F {
                let combined = low | packed;
                assert_eq!(
                    combined & 0x0F,
                    low,
                    "lean must not corrupt lower bits {low:#04x}"
                );
                assert_eq!(
                    unpack_tactical_lean(combined),
                    unpacked,
                    "lower bits {low:#04x} must not corrupt lean for input {input}"
                );
            }
        }

        // Raw -8 nibble (0x80..=0x8F) clamps cleanly to -1.0.
        for low in 0u8..=0x0F {
            assert_eq!(unpack_tactical_lean(0x80 | low), -1.0);
        }
    }
}
