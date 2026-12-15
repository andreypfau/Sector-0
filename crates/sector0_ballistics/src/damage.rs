use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use glam::{DVec3, Vec3};
use sector0_data::ammo::{ShellDef, ShellKind};
use sector0_data::armor::{ArmorMaterial, ArmorPlateDef, ModuleKind};
use sector0_data::vehicle::{ChassisKind, SeatRole, VehicleClass, VehicleSpec, WheelSide};
use sector0_protocol::limits::{MAX_MODULE_STATES, MAX_SPALL_RAYS};
use sector0_protocol::messages::{
    FLAG_BARREL_RUPTURED, FLAG_BLOWOUT_VENTING, FLAG_BREECH_DISABLED, FLAG_ENGINE_DISABLED,
    FLAG_FIRE_ACTIVE, FLAG_KNOCKED_OUT, FLAG_OPTICS_DAMAGED, FLAG_TRANSMISSION_DISABLED,
    FLAG_TURRET_DETACHED, FLAG_TURRET_RING_DISABLED, ImpactKind, ModuleDamageDelta,
    ModuleStatusEntry, SpallRay, XRayHitMsg,
};

use crate::armor_trace::{BoneWorldTransforms, PlateHit, trace_armor_layers, trace_obb};
use crate::blast_physics::compute_overpressure_kpa;
use crate::xray::build_xray_hit;

/// Seconds required for an alive loader or commander to swap into a knocked-out essential seat.
pub const CREW_SWAP_DURATION_S: f32 = 8.0;

/// Seconds of active roof flame venting during an Abrams bustle blowout.
pub const BLOWOUT_VENT_DURATION_S: f32 = 6.0;

const FIRE_MODULE_DOT_PER_SEC: f32 = 8.0;
const FIRE_CREW_DOT_PER_SEC: f32 = 4.5;
const FIRE_AMMO_COOKOFF_PER_SEC: f32 = 18.0;
const SPALL_MAX_RANGE_M: f32 = 3.5;

/// Runtime damage state for a single internal module or crew hitbox.
#[derive(Debug, Clone, PartialEq)]
pub struct ModuleRuntimeState {
    pub id: String,
    pub kind: ModuleKind,
    pub hp: f32,
    pub max_hp: f32,
    pub destroyed: bool,
    pub blowout_panel: bool,
    pub is_ready_rack: bool,
    pub blast_door_id: Option<String>,
    pub ammo_capacity: u16,
    pub current_ammo: u16,
}

/// Mobility multipliers derived from [`VehicleDamageState`] for `sector0_vehicle_physics`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VehicleMobilityFactors {
    pub engine_power_mult: f32,
    pub max_speed_mult: f32,
    pub can_drive: bool,
}

/// Tire integrity, asymmetric steering pull, and driveability summary for wheeled vehicles.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WheeledDamageSummary {
    pub intact_wheel_mask: u8,
    pub intact_count: u8,
    pub total_count: u8,
    pub front_axle_disabled: bool,
    pub steer_pull_rad: f32,
    pub can_drive: bool,
    pub speed_mult: f32,
}

#[derive(Debug, Clone, PartialEq)]
struct WheelRuntimeLink {
    module_idx: Option<usize>,
    side: WheelSide,
    axle_index: u8,
    steerable: bool,
}

/// Firepower & turret multipliers derived from [`VehicleDamageState`] for `sector0_server`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VehicleFirepowerFactors {
    pub turret_traverse_mult: f32,
    pub reload_time_mult: f32,
    pub can_fire_main: bool,
    pub can_fire_secondary: bool,
    pub barrel_hp_ratio: f32,
    pub barrel_ruptured: bool,
    pub optics_damaged: bool,
}

/// Persistent armor/module/crew/fire/ammo damage state for one spawned vehicle.
#[derive(Debug, Clone, PartialEq)]
pub struct VehicleDamageState {
    pub plate_era_charges: BTreeMap<String, u8>,
    pub breached_blast_doors: BTreeSet<String>,
    pub modules: Vec<ModuleRuntimeState>,
    pub crew_swap_timer_s: Option<f32>,
    pub fuel_fire_active: bool,
    pub fpe_charges: u8,
    pub blowout_venting_s: f32,
    pub bustle_ammo_count: u16,
    pub hull_ammo_count: u16,
    pub knocked_out: bool,
    pub turret_detached: bool,
    vehicle_class: VehicleClass,
    chassis_kind: ChassisKind,
    detaches_on_cookoff: bool,
    supports_mrsi: bool,
    min_intact_wheels_to_drive: u8,
    wheel_links: Vec<WheelRuntimeLink>,
}

impl VehicleDamageState {
    /// Initializes undamaged module/crew HPs, ERA charges, FPE charges, and ammo rack counts from `spec`.
    pub fn new(spec: &VehicleSpec) -> Self {
        let mut plate_era_charges = BTreeMap::new();
        for plate in &spec.armor_plates {
            if plate.era_charges > 0 {
                plate_era_charges.insert(plate.id.clone(), plate.era_charges);
            }
        }

        let mut modules = Vec::with_capacity(spec.modules.len());
        let mut bustle_ammo_count = 0_u16;
        let mut hull_ammo_count = 0_u16;
        for m in &spec.modules {
            if is_ammo_holding(m.kind) {
                if m.blowout_panel {
                    bustle_ammo_count = bustle_ammo_count.saturating_add(m.ammo_capacity);
                } else {
                    hull_ammo_count = hull_ammo_count.saturating_add(m.ammo_capacity);
                }
            }
            modules.push(ModuleRuntimeState {
                id: m.id.clone(),
                kind: m.kind,
                hp: m.hp,
                max_hp: m.hp,
                destroyed: false,
                blowout_panel: m.blowout_panel,
                is_ready_rack: m.is_ready_rack,
                blast_door_id: m.blast_door_id.clone(),
                ammo_capacity: m.ammo_capacity,
                current_ammo: if is_ammo_holding(m.kind) {
                    m.ammo_capacity
                } else {
                    0
                },
            });
        }

        let (min_intact_wheels_to_drive, wheel_links) = match spec.wheeled.as_ref() {
            Some(wheeled) => (
                wheeled.min_intact_wheels_to_drive,
                wheeled
                    .wheels
                    .iter()
                    .map(|w| WheelRuntimeLink {
                        module_idx: modules.iter().position(|m| m.id == w.module_id),
                        side: w.side,
                        axle_index: w.axle_index,
                        steerable: w.steerable,
                    })
                    .collect(),
            ),
            None => (0, Vec::new()),
        };

        Self {
            plate_era_charges,
            breached_blast_doors: BTreeSet::new(),
            modules,
            crew_swap_timer_s: None,
            fuel_fire_active: false,
            fpe_charges: 2,
            blowout_venting_s: 0.0,
            bustle_ammo_count,
            hull_ammo_count,
            knocked_out: false,
            turret_detached: false,
            vehicle_class: spec.vehicle_class,
            chassis_kind: spec.chassis_kind,
            detaches_on_cookoff: spec.turret.detaches_on_cookoff,
            supports_mrsi: spec
                .indirect_fire
                .as_ref()
                .is_some_and(|i| i.mrsi_max_rounds > 0),
            min_intact_wheels_to_drive,
            wheel_links,
        }
    }

    /// Finds a module or crew runtime state by ID.
    pub fn find_module(&self, id: &str) -> Option<&ModuleRuntimeState> {
        self.modules.iter().find(|m| m.id == id)
    }

    /// Returns remaining reactive charges on an ERA armor plate (`0` if depleted or non-ERA).
    pub fn era_charges(&self, plate_id: &str) -> u8 {
        self.plate_era_charges.get(plate_id).copied().unwrap_or(0)
    }

    /// Returns a 32-bit mask where bit `i` is set when the `i`-th ERA plate in `spec.armor_plates`
    /// (`material == Era && era_charges > 0`) has been depleted (`era_charges == 0`).
    pub fn era_depleted_mask(&self, spec: &VehicleSpec) -> u32 {
        let mut mask = 0_u32;
        let mut era_bit = 0_u32;
        for plate in &spec.armor_plates {
            if plate.material == ArmorMaterial::Era && plate.era_charges > 0 {
                if era_bit < 32 && self.era_charges(&plate.id) == 0 {
                    mask |= 1_u32 << era_bit;
                }
                era_bit += 1;
            }
        }
        mask
    }

    /// Counts non-crew, non-ammo-rack modules below the 65% field-repair operational threshold.
    pub fn damaged_repairable_count(&self) -> usize {
        self.modules
            .iter()
            .filter(|m| {
                !m.kind.is_crew()
                    && m.kind != ModuleKind::AmmoRack
                    && (m.destroyed || (m.max_hp > 0.0 && m.hp < m.max_hp * 0.649))
            })
            .count()
    }

    /// Field-repairs all damaged/destroyed non-crew, non-ammo modules up to at least 65% HP,
    /// clearing `destroyed` (restoring broken tracks, ruptured barrel, breech, optics, engine).
    pub fn repair_damaged_modules(&mut self) -> usize {
        let mut repaired = 0_usize;
        for m in &mut self.modules {
            if m.kind.is_crew() || m.kind == ModuleKind::AmmoRack || m.max_hp <= 0.0 {
                continue;
            }
            let target_hp = m.max_hp * 0.65;
            if m.destroyed || m.hp < target_hp {
                m.hp = m.hp.max(target_hp).min(m.max_hp);
                m.destroyed = false;
                repaired += 1;
            }
        }
        repaired
    }

    /// Returns `true` if `door_id` has not yet been penetrated/breached.
    pub fn is_blast_door_intact(&self, door_id: &str) -> bool {
        !self.breached_blast_doors.contains(door_id)
    }

    /// Number of surviving crew members (`hp > 0 && !destroyed`).
    pub fn surviving_crew_count(&self) -> u8 {
        self.modules
            .iter()
            .filter(|m| m.kind.is_crew() && !m.destroyed && m.hp > 0.0)
            .count() as u8
    }

    /// Returns `true` if at least one crew member of `kind` is alive.
    pub fn is_crew_alive(&self, kind: ModuleKind) -> bool {
        self.modules
            .iter()
            .any(|m| m.kind == kind && !m.destroyed && m.hp > 0.0)
    }

    /// Bitmask of alive crew seats (`0`: Driver, `1`: Gunner, `2`: Loader, `3`: Commander).
    pub fn crew_alive_mask(&self) -> u8 {
        if self.turret_detached {
            return 0;
        }
        let mut mask = 0_u8;
        if self.is_crew_alive(ModuleKind::Driver) {
            mask |= 1 << 0;
        }
        if self.is_crew_alive(ModuleKind::Gunner) {
            mask |= 1 << 1;
        }
        if self.is_crew_alive(ModuleKind::Loader) {
            mask |= 1 << 2;
        }
        if self.is_crew_alive(ModuleKind::Commander) {
            mask |= 1 << 3;
        }
        mask
    }

    /// Applies catastrophic ammo/rocket-pod cook-off: knocks out vehicle, zeroes all ammo and crew,
    /// ignites burn-down fire, clears crew swap, and detaches turret only if `detaches_on_cookoff`.
    pub fn apply_catastrophic_detonation(&mut self) {
        self.bustle_ammo_count = 0;
        self.hull_ammo_count = 0;
        self.blowout_venting_s = 0.0;
        if self.detaches_on_cookoff {
            self.turret_detached = true;
        }
        self.knocked_out = true;
        self.fuel_fire_active = true;
        self.crew_swap_timer_s = None;
        for m in &mut self.modules {
            if m.kind.is_crew() {
                m.hp = 0.0;
                m.destroyed = true;
            } else if is_ammo_holding(m.kind) {
                m.current_ammo = 0;
            }
        }
    }

    /// Returns `true` if any `FireControlComputer` module on `spec` is destroyed (`hp <= 0`).
    pub fn is_fcc_disabled(&self, spec: &VehicleSpec) -> bool {
        self.is_spec_kind_disabled(spec, ModuleKind::FireControlComputer)
    }

    /// Returns `true` if any `StabilizerJack` module on `spec` is destroyed (`hp <= 0`).
    pub fn is_stabilizer_jack_disabled(&self, spec: &VehicleSpec) -> bool {
        self.is_spec_kind_disabled(spec, ModuleKind::StabilizerJack)
    }

    /// Returns `true` if any `RocketPod` module on `spec` is destroyed (`hp <= 0`).
    pub fn is_rocket_pod_disabled(&self, spec: &VehicleSpec) -> bool {
        self.is_spec_kind_disabled(spec, ModuleKind::RocketPod)
    }

    /// Returns `true` when MRSI fire-mission capability is disabled (FCC destroyed, or on an
    /// MRSI-capable SPG such as PzH 2000 when the `Loader` crewman is dead).
    pub fn is_mrsi_disabled(&self, spec: &VehicleSpec) -> bool {
        if self.is_fcc_disabled(spec) {
            return true;
        }
        let supports_mrsi = spec
            .indirect_fire
            .as_ref()
            .is_some_and(|i| i.mrsi_max_rounds > 0);
        supports_mrsi
            && self.modules.iter().any(|m| m.kind == ModuleKind::Loader)
            && !self.is_crew_alive(ModuleKind::Loader)
    }

    /// Computes intact tire bitmask, asymmetric blown-tire steering pull, and driveability
    /// for a wheeled vehicle (`spec.wheeled`).
    pub fn wheeled_damage_state(&self, spec: &VehicleSpec) -> WheeledDamageSummary {
        let Some(wheeled) = spec.wheeled.as_ref() else {
            return WheeledDamageSummary {
                intact_wheel_mask: 0,
                intact_count: 0,
                total_count: 0,
                front_axle_disabled: false,
                steer_pull_rad: 0.0,
                can_drive: true,
                speed_mult: 1.0,
            };
        };
        summarize_wheeled_damage(
            wheeled.min_intact_wheels_to_drive,
            wheeled.wheels.iter().map(|w| {
                let intact = self
                    .find_module(&w.module_id)
                    .is_some_and(|m| !m.destroyed && m.hp > 0.0);
                (intact, w.side, w.axle_index, w.steerable)
            }),
        )
    }

    fn cached_wheeled_damage_state(&self) -> WheeledDamageSummary {
        summarize_wheeled_damage(
            self.min_intact_wheels_to_drive,
            self.wheel_links.iter().map(|link| {
                let intact = link
                    .module_idx
                    .and_then(|idx| self.modules.get(idx))
                    .is_some_and(|m| !m.destroyed && m.hp > 0.0);
                (intact, link.side, link.axle_index, link.steerable)
            }),
        )
    }

    fn is_spec_kind_disabled(&self, spec: &VehicleSpec, kind: ModuleKind) -> bool {
        spec.modules.iter().any(|def| {
            def.kind == kind
                && self
                    .find_module(&def.id)
                    .is_some_and(|m| m.destroyed || m.hp <= 0.0)
        })
    }

    /// Encodes `VehicleStateMsg::flags` damage/system bits for `sector0_protocol`.
    pub fn state_flags(&self) -> u16 {
        let mut flags = 0_u16;
        if self.fuel_fire_active {
            flags |= FLAG_FIRE_ACTIVE;
        }
        if self.blowout_venting_s > 0.0 {
            flags |= FLAG_BLOWOUT_VENTING;
        }
        if self.knocked_out {
            flags |= FLAG_KNOCKED_OUT;
        }
        if self.turret_detached {
            flags |= FLAG_TURRET_DETACHED;
        }
        if self.is_kind_destroyed(ModuleKind::Engine) {
            flags |= FLAG_ENGINE_DISABLED;
        }
        if self.is_kind_destroyed(ModuleKind::Transmission) {
            flags |= FLAG_TRANSMISSION_DISABLED;
        }
        if self.is_kind_destroyed(ModuleKind::Breech) {
            flags |= FLAG_BREECH_DISABLED;
        }
        if self.is_kind_destroyed(ModuleKind::TurretRing)
            || self.is_kind_destroyed(ModuleKind::TurretDrive)
        {
            flags |= FLAG_TURRET_RING_DISABLED;
        }
        if self.is_kind_destroyed(ModuleKind::CannonBarrel) {
            flags |= FLAG_BARREL_RUPTURED;
        }
        if self.is_kind_destroyed(ModuleKind::Optics)
            || self.min_kind_hp_ratio(ModuleKind::Optics) < 0.5
        {
            flags |= FLAG_OPTICS_DAMAGED;
        }
        flags
    }

    /// Builds `ModuleStatusEntry` snapshots capped to `MAX_MODULE_STATES` for `VehicleStateMsg`.
    pub fn module_status_entries(&self) -> Vec<ModuleStatusEntry> {
        self.modules
            .iter()
            .take(MAX_MODULE_STATES)
            .map(|m| ModuleStatusEntry {
                id: m.id.clone(),
                hp_ratio: if m.max_hp > 0.0 {
                    (m.hp / m.max_hp).clamp(0.0, 1.0)
                } else {
                    0.0
                },
                destroyed: m.destroyed,
            })
            .collect()
    }

    /// Computes mobility multipliers from engine, transmission, driver, wheeled tires, and knockout state.
    pub fn mobility_factors(&self) -> VehicleMobilityFactors {
        if self.knocked_out
            || !self.is_crew_alive(ModuleKind::Driver)
            || self.is_kind_destroyed(ModuleKind::Engine)
            || self.is_kind_destroyed(ModuleKind::Transmission)
        {
            return VehicleMobilityFactors {
                engine_power_mult: 0.0,
                max_speed_mult: 0.0,
                can_drive: false,
            };
        }

        let wheeled =
            (self.chassis_kind == ChassisKind::Wheeled).then(|| self.cached_wheeled_damage_state());
        if let Some(ws) = wheeled
            && !ws.can_drive
        {
            return VehicleMobilityFactors {
                engine_power_mult: 0.0,
                max_speed_mult: 0.0,
                can_drive: false,
            };
        }

        let engine_ratio = self.min_kind_hp_ratio(ModuleKind::Engine);
        let trans_ratio = self.min_kind_hp_ratio(ModuleKind::Transmission);
        let power_mult = if engine_ratio < 0.5 { 0.55 } else { 1.0 };
        let mut speed_mult = if engine_ratio < 0.5 || trans_ratio < 0.5 {
            0.7
        } else {
            1.0
        };
        if let Some(ws) = wheeled {
            speed_mult *= ws.speed_mult;
        }
        VehicleMobilityFactors {
            engine_power_mult: power_mult,
            max_speed_mult: speed_mult,
            can_drive: true,
        }
    }

    /// Computes turret slew, reload multiplier, and firing availability from turret/crew state.
    pub fn firepower_factors(&self) -> VehicleFirepowerFactors {
        let barrel_hp_ratio = self.min_kind_hp_ratio(ModuleKind::CannonBarrel);
        let barrel_ruptured = self.is_kind_destroyed(ModuleKind::CannonBarrel);
        let optics_damaged = self.is_kind_destroyed(ModuleKind::Optics)
            || self.min_kind_hp_ratio(ModuleKind::Optics) < 0.5;
        if self.knocked_out || self.turret_detached {
            return VehicleFirepowerFactors {
                turret_traverse_mult: 0.0,
                reload_time_mult: 1.0,
                can_fire_main: false,
                can_fire_secondary: false,
                barrel_hp_ratio,
                barrel_ruptured,
                optics_damaged,
            };
        }

        let gunner_alive = self.is_crew_alive(ModuleKind::Gunner);
        let has_loader_seat = self.modules.iter().any(|m| m.kind == ModuleKind::Loader);
        let loader_alive = self.is_crew_alive(ModuleKind::Loader);
        let commander_alive = self.is_crew_alive(ModuleKind::Commander);
        let breech_ok = !self.is_kind_destroyed(ModuleKind::Breech);
        let pod_ok = !self.is_kind_destroyed(ModuleKind::RocketPod);
        let ring_ok = !self.is_kind_destroyed(ModuleKind::TurretRing);
        let drive_ok = !self.is_kind_destroyed(ModuleKind::TurretDrive);

        let turret_traverse_mult = if !gunner_alive || !ring_ok || !drive_ok {
            0.0
        } else if self.min_kind_hp_ratio(ModuleKind::TurretDrive) < 0.5 {
            0.5
        } else {
            1.0
        };

        // PzH 2000 autoloader keeps 1.0x reload (MRSI disabled via `is_mrsi_disabled`);
        // Msta-S semi-auto slows to 1.75x; 4-crew MBTs double to 2.0x; MLRS / 3-crew autoloaders stay 1.0x.
        let reload_time_mult = if !has_loader_seat || loader_alive {
            1.0
        } else {
            match self.vehicle_class {
                VehicleClass::Spg => {
                    if self.supports_mrsi {
                        1.0
                    } else {
                        1.75
                    }
                }
                VehicleClass::Mbt => 2.0,
                VehicleClass::Mlrs => 1.0,
            }
        };
        let can_fire_main = gunner_alive
            && breech_ok
            && pod_ok
            && (self.bustle_ammo_count > 0 || self.hull_ammo_count > 0);
        let can_fire_secondary = gunner_alive || commander_alive;

        VehicleFirepowerFactors {
            turret_traverse_mult,
            reload_time_mult,
            can_fire_main,
            can_fire_secondary,
            barrel_hp_ratio,
            barrel_ruptured,
            optics_damaged,
        }
    }

    /// Consumes one main-cannon round, draining `is_ready_rack` ammo boxes first,
    /// then blowout bustle racks, then hull reserve racks.
    pub fn consume_main_ammo(&mut self) -> bool {
        let rack_idx = self
            .modules
            .iter()
            .position(|m| is_ammo_holding(m.kind) && m.is_ready_rack && m.current_ammo > 0)
            .or_else(|| {
                self.modules
                    .iter()
                    .position(|m| is_ammo_holding(m.kind) && m.blowout_panel && m.current_ammo > 0)
            })
            .or_else(|| {
                self.modules
                    .iter()
                    .position(|m| is_ammo_holding(m.kind) && m.current_ammo > 0)
            });

        if let Some(idx) = rack_idx
            && let Some(m) = self.modules.get_mut(idx)
        {
            m.current_ammo -= 1;
            if m.blowout_panel {
                self.bustle_ammo_count = self.bustle_ammo_count.saturating_sub(1);
            } else {
                self.hull_ammo_count = self.hull_ammo_count.saturating_sub(1);
            }
            return true;
        }

        if self.bustle_ammo_count > 0 {
            self.bustle_ammo_count -= 1;
            true
        } else if self.hull_ammo_count > 0 {
            self.hull_ammo_count -= 1;
            true
        } else {
            false
        }
    }

    fn is_kind_destroyed(&self, kind: ModuleKind) -> bool {
        self.modules.iter().any(|m| {
            m.kind == kind
                && !(kind == ModuleKind::Transmission && is_track_module(&m.id))
                && !(kind == ModuleKind::Engine && is_radiator_module(&m.id))
                && (m.destroyed || m.hp <= 0.0)
        })
    }

    fn min_kind_hp_ratio(&self, kind: ModuleKind) -> f32 {
        let mut min_ratio = 1.0_f32;
        for m in &self.modules {
            if m.kind == kind
                && !(kind == ModuleKind::Transmission && is_track_module(&m.id))
                && m.max_hp > 0.0
            {
                min_ratio = min_ratio.min((m.hp / m.max_hp).clamp(0.0, 1.0));
            }
        }
        min_ratio
    }
}

/// Result returned by [`resolve_vehicle_hit`] when a projectile strikes a vehicle's armor.
#[derive(Debug, Clone, PartialEq)]
pub struct BallisticHitOutcome {
    pub kind: ImpactKind,
    pub ricochet_vel: Option<DVec3>,
    pub xray: XRayHitMsg,
    pub detach_turret: bool,
    pub blowout_triggered: bool,
    pub crew_blast_damage: f32,
    pub knocked_out_now: bool,
    pub era_detonated_pos: Option<DVec3>,
    pub overpressure_kill: bool,
    pub barrel_damaged_now: bool,
    pub track_broken_now: bool,
    pub hit_plate_bone: String,
    pub hit_local_pos: [f32; 3],
    pub hit_local_normal: [f32; 3],
    pub hit_local_dir: [f32; 3],
}

/// Timer/DoT transitions emitted by [`step_damage_timers`].
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DamageTickEvents {
    pub crew_swap_completed: bool,
    pub fire_dot_applied: f32,
    pub blowout_finished: bool,
    pub knocked_out_now: bool,
    pub detach_turret: bool,
}

#[derive(Debug, Clone, Copy)]
struct ModuleRayHit {
    module_index: usize,
    t_enter: f32,
    t_exit: f32,
}

/// Lightweight result returned by [`resolve_fragment_vehicle_hit`] for ballistic shrapnel fragments.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FragmentVehicleHit {
    pub t_enter: f32,
    pub entry_world: DVec3,
    pub normal_world: Vec3,
    pub kind: ImpactKind,
}

/// Physical parameters of a single shrapnel fragment used by [`resolve_fragment_vehicle_hit_with_params`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FragmentHitParams {
    pub mass_g: f32,
    pub speed_mps: f32,
    pub rha_pen_mm: f32,
}

impl Default for FragmentHitParams {
    fn default() -> Self {
        Self {
            mass_g: 8.0,
            speed_mps: 900.0,
            rha_pen_mm: 7.0,
        }
    }
}

/// Outcome returned by [`resolve_vehicle_blast_splash`] for external HE blasts near or on a vehicle.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BlastSplashOutcome {
    pub overpressure_kpa: f32,
    pub closest_dist_m: f32,
    pub track_broken_now: bool,
    pub barrel_damaged_now: bool,
    pub optics_damaged_now: bool,
    pub tire_blown_now: bool,
    pub overpressure_kill: bool,
    pub thin_armor_breached: bool,
    pub catastrophic_detonation: bool,
    pub knocked_out_now: bool,
    pub crew_blast_damage: f32,
    pub era_depleted_plates: Vec<String>,
    pub module_deltas: Vec<ModuleDamageDelta>,
    pub exposed_seat_damage: Vec<(String, f32)>,
}

/// Resolves a lightweight ballistic shrapnel fragment against a vehicle's exterior modules and
/// armor plates using default fragment parameters (`8 g`, `900 m/s`, `7 mm` RHA).
#[allow(clippy::too_many_arguments)]
pub fn resolve_fragment_vehicle_hit(
    spec: &VehicleSpec,
    damage: &mut VehicleDamageState,
    bones: &BoneWorldTransforms,
    ray_origin: DVec3,
    ray_dir: DVec3,
    max_dist: f32,
    rng_seed: u64,
) -> Option<FragmentVehicleHit> {
    resolve_fragment_vehicle_hit_with_params(
        spec,
        damage,
        bones,
        ray_origin,
        ray_dir,
        max_dist,
        FragmentHitParams::default(),
        rng_seed,
    )
}

/// Resolves a physical shrapnel fragment with explicit mass, speed, and RHA penetration against
/// exposed exterior modules and vehicle armor plates.
///
/// Steps through all intersected armor layers in ray order (`remaining_pen`), stopping at the
/// first plate whose effective armor exceeds `remaining_pen`. Grazing/defeating only outer
/// standoff skirts (`Era`/`Spaced`) before hitting an impenetrable main wall returns
/// [`ImpactKind::Ricochet`] with `0` interior damage; penetrating a non-standoff hull/cab plate
/// clips internal module traces strictly before any impenetrable inner plate.
#[allow(clippy::too_many_arguments)]
pub fn resolve_fragment_vehicle_hit_with_params(
    spec: &VehicleSpec,
    damage: &mut VehicleDamageState,
    bones: &BoneWorldTransforms,
    ray_origin: DVec3,
    ray_dir: DVec3,
    max_dist: f32,
    params: FragmentHitParams,
    rng_seed: u64,
) -> Option<FragmentVehicleHit> {
    if !ray_origin.is_finite()
        || !ray_dir.is_finite()
        || ray_dir.length_squared() <= 1e-12
        || !max_dist.is_finite()
        || max_dist <= 0.0
        || !params.speed_mps.is_finite()
        || params.speed_mps <= 0.0
    {
        return None;
    }

    let dir_d = ray_dir.normalize();
    let dir_f = dir_d.as_vec3();
    let origin_rel = (ray_origin - bones.chassis_pos()).as_vec3();

    let best_ext = find_exposed_fragment_module(spec, bones, origin_rel, dir_f, -0.02, max_dist);
    let plate_hits = trace_armor_layers(spec, bones, ray_origin, dir_d);
    let first_plate = plate_hits.first().filter(|h| h.t_enter <= max_dist);

    let mut rng = rng_seed ^ 0x517C_C1B7_2722_0A95;
    let mass_g = if params.mass_g.is_finite() {
        params.mass_g.max(0.0)
    } else {
        8.0
    };
    let speed_scale = (params.speed_mps / 1000.0).clamp(0.2, 1.6);
    let jitter = 0.85 + 0.30 * next_unit_f32(&mut rng);
    let frag_dmg = (5.0 + 0.55 * mass_g) * speed_scale * jitter;

    let t_ext = best_ext.map_or(f32::INFINITY, |(_, t, _)| t);
    let t_plate = first_plate.map_or(f32::INFINITY, |h| h.t_enter);
    if !t_ext.is_finite() && !t_plate.is_finite() {
        return None;
    }

    if t_ext <= t_plate
        && let Some((mod_idx, t_enter, normal_world)) = best_ext
    {
        let _ = apply_fragment_damage_to_module(damage, mod_idx, frag_dmg);
        return Some(FragmentVehicleHit {
            t_enter,
            entry_world: ray_origin + dir_d * f64::from(t_enter),
            normal_world,
            kind: ImpactKind::NonPenetration,
        });
    }

    let mut remaining_pen = if params.rha_pen_mm.is_finite() {
        params.rha_pen_mm.max(0.0)
    } else {
        0.0
    };
    let mut entered_interior = false;
    let mut primary_pen_hit: Option<&PlateHit> = None;
    let mut last_trace_t: Option<f32> = None;
    let mut last_entered_exit_t = 0.0_f32;
    let mut prev_exit_t = 0.0_f32;
    let mut stopped_on: Option<&PlateHit> = None;

    for (layer_idx, hit) in plate_hits.iter().enumerate() {
        if hit.t_enter > max_dist {
            break;
        }
        let Some(plate) = spec.armor_plates.get(hit.plate_index) else {
            continue;
        };

        if layer_idx > 0 {
            if entered_interior {
                let trace_start = last_trace_t.unwrap_or(prev_exit_t);
                let trace_end = hit.t_enter.min(max_dist);
                if trace_end > trace_start
                    && apply_interior_fragment_damage(
                        spec,
                        damage,
                        bones,
                        ray_origin,
                        dir_f,
                        dir_d,
                        trace_start,
                        trace_end,
                        frag_dmg,
                    )
                {
                    let report = primary_pen_hit.unwrap_or(hit);
                    return Some(FragmentVehicleHit {
                        t_enter: report.t_enter,
                        entry_world: report.entry_world,
                        normal_world: report.normal_world,
                        kind: ImpactKind::Penetration,
                    });
                }
                last_trace_t = Some(trace_start.max(hit.t_enter));
            } else if hit.t_enter > prev_exit_t
                && let Some((mod_idx, t_enter, normal_world)) = find_exposed_fragment_module(
                    spec,
                    bones,
                    origin_rel,
                    dir_f,
                    prev_exit_t - 0.02,
                    hit.t_enter.min(max_dist),
                )
            {
                let _ = apply_fragment_damage_to_module(damage, mod_idx, frag_dmg);
                return Some(FragmentVehicleHit {
                    t_enter,
                    entry_world: ray_origin + dir_d * f64::from(t_enter),
                    normal_world,
                    kind: ImpactKind::NonPenetration,
                });
            }
        }

        let cos_theta = hit.incidence_deg.to_radians().cos().max(0.05);
        let ke_mult = if plate.material == ArmorMaterial::Era && damage.era_charges(&plate.id) == 0
        {
            1.0
        } else {
            plate.ke_mult.max(0.1)
        };
        let eff_armor_mm = plate.thickness_mm.max(0.0) * ke_mult / cos_theta;

        if remaining_pen < eff_armor_mm {
            stopped_on = Some(hit);
            break;
        }

        remaining_pen = (remaining_pen - eff_armor_mm).max(0.0);
        let is_standoff = matches!(plate.material, ArmorMaterial::Era | ArmorMaterial::Spaced);
        let is_hollow_shell =
            !is_standoff && plate.thickness_mm <= 40.0 && (hit.t_exit - hit.t_enter) > 0.35;
        let after_plate_t = if is_hollow_shell {
            hit.t_enter + 0.02
        } else {
            hit.t_exit
        };
        if !is_standoff {
            if !entered_interior {
                primary_pen_hit = Some(hit);
            }
            entered_interior = true;
            last_entered_exit_t = last_entered_exit_t.max(hit.t_exit);
            last_trace_t = Some(last_trace_t.map_or(after_plate_t, |p| p.max(after_plate_t)));
        }
        prev_exit_t = hit.t_exit;
    }

    if !entered_interior {
        if let Some(stop) = stopped_on {
            return Some(FragmentVehicleHit {
                t_enter: stop.t_enter,
                entry_world: stop.entry_world,
                normal_world: stop.normal_world,
                kind: ImpactKind::Ricochet,
            });
        }
        let first = first_plate?;
        if let Some((mod_idx, t_enter, normal_world)) = find_exposed_fragment_module(
            spec,
            bones,
            origin_rel,
            dir_f,
            prev_exit_t - 0.02,
            max_dist,
        ) {
            let _ = apply_fragment_damage_to_module(damage, mod_idx, frag_dmg);
            return Some(FragmentVehicleHit {
                t_enter,
                entry_world: ray_origin + dir_d * f64::from(t_enter),
                normal_world,
                kind: ImpactKind::NonPenetration,
            });
        }
        return Some(FragmentVehicleHit {
            t_enter: first.t_enter,
            entry_world: first.entry_world,
            normal_world: first.normal_world,
            kind: ImpactKind::NonPenetration,
        });
    }

    if stopped_on.is_none() {
        let trace_start = last_trace_t.unwrap_or(prev_exit_t);
        let trace_end = (last_entered_exit_t.max(trace_start) + 0.8).min(max_dist);
        if trace_end > trace_start {
            let _ = apply_interior_fragment_damage(
                spec,
                damage,
                bones,
                ray_origin,
                dir_f,
                dir_d,
                trace_start,
                trace_end,
                frag_dmg,
            );
        }
    }

    let report = primary_pen_hit.or(first_plate)?;
    Some(FragmentVehicleHit {
        t_enter: report.t_enter,
        entry_world: report.entry_world,
        normal_world: report.normal_world,
        kind: ImpactKind::Penetration,
    })
}

fn find_exposed_fragment_module(
    spec: &VehicleSpec,
    bones: &BoneWorldTransforms,
    origin_rel: Vec3,
    dir_f: Vec3,
    t_min: f32,
    t_max: f32,
) -> Option<(usize, f32, Vec3)> {
    let mut best_ext: Option<(usize, f32, Vec3)> = None;
    for (idx, module) in spec.modules.iter().enumerate() {
        if !(is_track_module(&module.id)
            || matches!(
                module.kind,
                ModuleKind::WheelTire
                    | ModuleKind::StabilizerJack
                    | ModuleKind::RocketPod
                    | ModuleKind::Optics
            ))
        {
            continue;
        }
        let Some(bone_rel) = bones.relative_bone(&module.parent_bone) else {
            continue;
        };
        if let Some(obb) = trace_obb(
            bone_rel,
            module.center,
            module.half_extents,
            module.local_rotation_quat(),
            origin_rel,
            dir_f,
            t_min,
        ) && obb.t_enter <= t_max
            && best_ext.is_none_or(|(_, bt, _)| obb.t_enter < bt)
        {
            best_ext = Some((idx, obb.t_enter, obb.normal_world));
        }
    }
    best_ext
}

fn apply_fragment_damage_to_module(
    damage: &mut VehicleDamageState,
    mod_idx: usize,
    frag_dmg: f32,
) -> bool {
    let mut cookoff_pod = false;
    let mut hit_crew = false;
    if let Some(m) = damage.modules.get_mut(mod_idx)
        && !m.destroyed
        && m.hp > 0.0
    {
        if m.kind.is_crew() {
            hit_crew = true;
        }
        m.hp = (m.hp - frag_dmg).max(0.0);
        if m.hp <= 0.0 {
            m.destroyed = true;
            if m.kind == ModuleKind::RocketPod {
                cookoff_pod = true;
            }
        }
        if hit_crew {
            update_crew_status(damage);
        }
        if cookoff_pod
            && damage
                .hull_ammo_count
                .saturating_add(damage.bustle_ammo_count)
                > 0
        {
            damage.apply_catastrophic_detonation();
        }
        return true;
    }
    false
}

#[allow(clippy::too_many_arguments)]
fn apply_interior_fragment_damage(
    spec: &VehicleSpec,
    damage: &mut VehicleDamageState,
    bones: &BoneWorldTransforms,
    ray_origin: DVec3,
    dir_f: Vec3,
    dir_d: DVec3,
    trace_start: f32,
    trace_end: f32,
    frag_dmg: f32,
) -> bool {
    let span = (trace_end - trace_start).max(0.0);
    if span <= 1e-4 {
        return false;
    }
    let sub_origin = ray_origin + dir_d * f64::from(trace_start);
    let mods = trace_modules_along_ray(spec, bones, sub_origin, dir_f, span);
    for mh in mods {
        let eligible = damage.modules.get(mh.module_index).is_some_and(|m| {
            !m.destroyed
                && m.hp > 0.0
                && (is_track_module(&m.id)
                    || m.kind.is_crew()
                    || matches!(
                        m.kind,
                        ModuleKind::Engine
                            | ModuleKind::Transmission
                            | ModuleKind::TurretDrive
                            | ModuleKind::FuelTank
                            | ModuleKind::FireControlComputer
                            | ModuleKind::Optics
                            | ModuleKind::WheelTire
                            | ModuleKind::StabilizerJack
                            | ModuleKind::RocketPod
                    ))
        });
        if eligible && apply_fragment_damage_to_module(damage, mh.module_index, frag_dmg) {
            return true;
        }
    }
    false
}

/// Resolves an external HE blast wave (`3–12 m` splash and direct/roof-contact overpressure)
/// against a vehicle's exterior modules, ERA, thin hulls, thin roofs, and unenclosed seats.
#[allow(clippy::too_many_arguments)]
pub fn resolve_vehicle_blast_splash(
    spec: &VehicleSpec,
    bones: &BoneWorldTransforms,
    damage: &mut VehicleDamageState,
    blast_origin: DVec3,
    tnt_eq_kg: f32,
    blast_radius_m: f32,
    plate_max_mm: f32,
    reach_m: f32,
) -> BlastSplashOutcome {
    resolve_vehicle_blast_splash_with_los(
        spec,
        bones,
        damage,
        blast_origin,
        tnt_eq_kg,
        blast_radius_m,
        plate_max_mm,
        reach_m,
        1.0,
    )
}

/// Same as [`resolve_vehicle_blast_splash`], attenuated by voxel line-of-sight `los_mult`.
#[allow(clippy::too_many_arguments)]
pub fn resolve_vehicle_blast_splash_with_los(
    spec: &VehicleSpec,
    bones: &BoneWorldTransforms,
    damage: &mut VehicleDamageState,
    blast_origin: DVec3,
    tnt_eq_kg: f32,
    blast_radius_m: f32,
    plate_max_mm: f32,
    reach_m: f32,
    los_mult: f32,
) -> BlastSplashOutcome {
    let mut out = BlastSplashOutcome::default();
    if !blast_origin.is_finite()
        || !tnt_eq_kg.is_finite()
        || tnt_eq_kg <= 0.0
        || !blast_radius_m.is_finite()
        || blast_radius_m <= 0.0
        || !los_mult.is_finite()
        || los_mult <= 0.0
    {
        return out;
    }

    let blast_rel = (blast_origin - bones.chassis_pos()).as_vec3();
    let was_knocked_out = damage.knocked_out;
    let prev_broken_tracks = count_broken_tracks(damage);
    let prev_barrel_hp = sum_kind_hp(damage, ModuleKind::CannonBarrel);
    let prev_optics_damaged = is_optics_damaged(damage);
    let prev_blown_tires = count_destroyed_kind(damage, ModuleKind::WheelTire);

    let mut closest_vehicle_dist = f32::INFINITY;
    let mut closest_thin_plate: Option<(usize, f32)> = None;
    let mut closest_crew_plate_mm = f32::INFINITY;
    let mut touched_modules = BTreeSet::new();

    for (plate_idx, plate) in spec.armor_plates.iter().enumerate() {
        let Some(bone_rel) = bones.relative_bone(&plate.parent_bone) else {
            continue;
        };
        let Some(closest_rel) = closest_point_on_obb(
            bone_rel,
            plate.center,
            plate.half_extents,
            plate.local_rotation_quat(),
            blast_rel,
        ) else {
            continue;
        };
        let dist = (closest_rel - blast_rel).length();
        if !dist.is_finite() {
            continue;
        }
        closest_vehicle_dist = closest_vehicle_dist.min(dist);

        if plate.material == ArmorMaterial::Era
            && dist <= blast_radius_m.min(5.0)
            && damage.era_charges(&plate.id) > 0
        {
            let p_era = compute_overpressure_kpa(tnt_eq_kg, dist, los_mult);
            if p_era >= 250.0
                && let Some(charges) = damage.plate_era_charges.get_mut(&plate.id)
            {
                *charges = 0;
                out.era_depleted_plates.push(plate.id.clone());
            }
        }

        if plate.blast_door || matches!(plate.material, ArmorMaterial::Era | ArmorMaterial::Spaced)
        {
            continue;
        }
        if is_isolated_bustle_plate(spec, damage, plate) {
            continue;
        }
        let base_ce = plate.thickness_mm.max(0.0) * plate.ce_mult.max(0.1);
        if dist <= blast_radius_m {
            closest_crew_plate_mm = closest_crew_plate_mm.min(base_ce);
        }
        if los_mult >= 0.5
            && plate_max_mm.is_finite()
            && plate_max_mm > 0.0
            && reach_m.is_finite()
            && reach_m > 0.0
            && base_ce <= plate_max_mm
            && dist <= reach_m
            && closest_thin_plate.is_none_or(|(_, bd)| dist < bd)
        {
            let clear_armor_los = if dist > 0.06 {
                let dir = (closest_rel - blast_rel) / dist;
                let clear =
                    nearest_armor_hit_dist(spec, bones, blast_rel, dir, dist, Some(plate_idx));
                clear + 0.06 >= dist
            } else {
                true
            };
            if clear_armor_los && compute_overpressure_kpa(tnt_eq_kg, dist, los_mult) >= 250.0 {
                closest_thin_plate = Some((plate_idx, dist));
            }
        }
    }

    // Apply blast wave damage to exposed exterior modules (tracks, optics, tires, barrel, jacks, rocket pods).
    for (mod_idx, module_def) in spec.modules.iter().enumerate() {
        let is_track = is_track_module(&module_def.id);
        if !(is_track
            || matches!(
                module_def.kind,
                ModuleKind::Optics
                    | ModuleKind::WheelTire
                    | ModuleKind::CannonBarrel
                    | ModuleKind::StabilizerJack
                    | ModuleKind::RocketPod
            ))
        {
            continue;
        }
        let Some(bone_rel) = bones.relative_bone(&module_def.parent_bone) else {
            continue;
        };
        let Some(closest_rel) = closest_point_on_obb(
            bone_rel,
            module_def.center,
            module_def.half_extents,
            module_def.local_rotation_quat(),
            blast_rel,
        ) else {
            continue;
        };
        let dist = (closest_rel - blast_rel).length();
        if !dist.is_finite() {
            continue;
        }
        closest_vehicle_dist = closest_vehicle_dist.min(dist);
        if dist > blast_radius_m {
            continue;
        }
        let p_kpa = compute_overpressure_kpa(tnt_eq_kg, dist, los_mult);
        let max_hp = damage.modules.get(mod_idx).map_or(0.0, |m| m.max_hp);
        if max_hp <= 0.0 {
            continue;
        }
        let dmg = if is_track {
            if p_kpa >= 75.0 {
                max_hp * (p_kpa / 300.0).clamp(0.15, 1.5)
            } else {
                0.0
            }
        } else {
            match module_def.kind {
                ModuleKind::Optics if p_kpa >= 40.0 => max_hp * (p_kpa / 350.0).clamp(0.12, 1.2),
                ModuleKind::WheelTire if p_kpa >= 35.0 => max_hp * (p_kpa / 90.0).clamp(0.15, 1.5),
                ModuleKind::CannonBarrel if p_kpa >= 120.0 => {
                    max_hp * (p_kpa / 480.0).clamp(0.10, 0.85)
                }
                ModuleKind::StabilizerJack if p_kpa >= 90.0 => {
                    max_hp * (p_kpa / 320.0).clamp(0.15, 1.2)
                }
                ModuleKind::RocketPod if p_kpa >= 80.0 => max_hp * (p_kpa / 260.0).clamp(0.20, 1.4),
                _ => 0.0,
            }
        };
        if dmg <= 0.0 {
            continue;
        }
        if let Some(m) = damage.modules.get_mut(mod_idx)
            && !m.destroyed
            && m.hp > 0.0
        {
            m.hp = (m.hp - dmg).max(0.0);
            if m.hp <= 0.0 {
                m.destroyed = true;
            }
            touched_modules.insert(mod_idx);
            if m.kind == ModuleKind::RocketPod
                && m.destroyed
                && damage
                    .hull_ammo_count
                    .saturating_add(damage.bustle_ammo_count)
                    > 0
            {
                damage.apply_catastrophic_detonation();
                out.catastrophic_detonation = true;
                out.crew_blast_damage = out.crew_blast_damage.max(500.0);
            }
        }
    }

    if !closest_vehicle_dist.is_finite() || closest_vehicle_dist > blast_radius_m {
        return out;
    }

    out.closest_dist_m = closest_vehicle_dist;
    out.overpressure_kpa = compute_overpressure_kpa(tnt_eq_kg, closest_vehicle_dist, los_mult);

    // Damage crew seated in unenclosed positions (`seat.is_enclosed == false`).
    for seat in &spec.seats {
        if seat.is_enclosed {
            continue;
        }
        let Some(bone_rel) = bones.relative_bone(&seat.parent_bone) else {
            continue;
        };
        let seat_rel = bone_rel.transform_point3(Vec3::from_array(seat.eye_pos));
        let seat_dist = (seat_rel - blast_rel).length();
        if !seat_dist.is_finite() || seat_dist > blast_radius_m {
            continue;
        }
        let seat_p = compute_overpressure_kpa(tnt_eq_kg, seat_dist, los_mult);
        if seat_p < 25.0 {
            continue;
        }
        let open_dmg = ((seat_p - 20.0) * 0.85).clamp(5.0, 200.0);
        out.exposed_seat_damage.push((seat.id.clone(), open_dmg));
        out.crew_blast_damage += open_dmg;
        if let Some(crew_idx) = crew_module_index_for_seat(damage, seat.role)
            && let Some(crew) = damage.modules.get_mut(crew_idx)
            && !crew.destroyed
            && crew.hp > 0.0
        {
            crew.hp = (crew.hp - open_dmg).max(0.0);
            if crew.hp <= 0.0 {
                crew.destroyed = true;
            }
            touched_modules.insert(crew_idx);
        }
    }

    // Direct / roof-contact overpressure for heavy charges (>= 1.5 kg TNT) within reach_m.
    if tnt_eq_kg >= 1.5
        && let Some((plate_idx, _)) = closest_thin_plate
    {
        let synth_shell = synthetic_he_blast_shell(tnt_eq_kg, blast_radius_m);
        if apply_he_overpressure(
            spec,
            damage,
            bones,
            &synth_shell,
            plate_idx,
            blast_origin,
            &mut touched_modules,
        ) {
            out.overpressure_kill = true;
            out.crew_blast_damage = out.crew_blast_damage.max(250.0);
        }
    }

    // Thin-skinned SPGs / MLRS / unarmored trucks (<= 20 mm) fail under strong close blast (>= 110 kPa).
    if spec.vehicle_class != VehicleClass::Mbt
        && closest_crew_plate_mm <= 20.0
        && out.overpressure_kpa >= 110.0
    {
        out.thin_armor_breached = true;
        let breach_dmg = ((out.overpressure_kpa - 90.0) * 0.7).clamp(25.0, 200.0);
        for (idx, m) in damage.modules.iter_mut().enumerate() {
            if m.kind.is_crew() && !m.destroyed && m.hp > 0.0 {
                m.hp = (m.hp - breach_dmg).max(0.0);
                if m.hp <= 0.0 {
                    m.destroyed = true;
                }
                out.crew_blast_damage += breach_dmg;
                touched_modules.insert(idx);
            }
        }
    }

    if out.catastrophic_detonation {
        for (idx, m) in damage.modules.iter().enumerate() {
            if m.kind.is_crew() {
                touched_modules.insert(idx);
            }
        }
    }

    update_crew_status(damage);

    out.track_broken_now = count_broken_tracks(damage) > prev_broken_tracks;
    out.barrel_damaged_now = sum_kind_hp(damage, ModuleKind::CannonBarrel) + 1e-4 < prev_barrel_hp;
    out.optics_damaged_now = !prev_optics_damaged && is_optics_damaged(damage);
    out.tire_blown_now = count_destroyed_kind(damage, ModuleKind::WheelTire) > prev_blown_tires;
    out.knocked_out_now = !was_knocked_out && damage.knocked_out;
    out.module_deltas = touched_modules
        .into_iter()
        .filter_map(|idx| {
            damage.modules.get(idx).map(|m| ModuleDamageDelta {
                id: m.id.clone(),
                new_hp: m.hp,
                max_hp: m.max_hp,
                destroyed: m.destroyed,
            })
        })
        .collect();
    out
}

fn is_isolated_bustle_plate(
    spec: &VehicleSpec,
    damage: &VehicleDamageState,
    plate: &ArmorPlateDef,
) -> bool {
    spec.modules.iter().any(|m| {
        m.kind == ModuleKind::AmmoRack
            && m.blowout_panel
            && m.parent_bone == plate.parent_bone
            && m.blast_door_id
                .as_deref()
                .is_some_and(|door_id| damage.is_blast_door_intact(door_id))
    })
}

fn crew_module_index_for_seat(damage: &VehicleDamageState, role: SeatRole) -> Option<usize> {
    let target_kind = match role {
        SeatRole::DriverMain => ModuleKind::Driver,
        SeatRole::GunnerOverride => ModuleKind::Gunner,
        SeatRole::CommanderSight => ModuleKind::Commander,
        SeatRole::RcwsMg => {
            if damage
                .modules
                .iter()
                .any(|m| m.kind == ModuleKind::Commander)
            {
                ModuleKind::Commander
            } else {
                ModuleKind::Gunner
            }
        }
    };
    damage.modules.iter().position(|m| m.kind == target_kind)
}

fn sum_kind_hp(damage: &VehicleDamageState, kind: ModuleKind) -> f32 {
    damage
        .modules
        .iter()
        .filter(|m| m.kind == kind)
        .map(|m| m.hp)
        .sum()
}

fn is_optics_damaged(damage: &VehicleDamageState) -> bool {
    damage.modules.iter().any(|m| {
        m.kind == ModuleKind::Optics && (m.destroyed || (m.max_hp > 0.0 && m.hp < m.max_hp))
    })
}

fn count_destroyed_kind(damage: &VehicleDamageState, kind: ModuleKind) -> usize {
    damage
        .modules
        .iter()
        .filter(|m| m.kind == kind && (m.destroyed || m.hp <= 0.0))
        .count()
}

fn synthetic_he_blast_shell(tnt_eq_kg: f32, blast_radius_m: f32) -> ShellDef {
    ShellDef {
        id: "blast_splash".to_owned(),
        display_name: "HE Blast".to_owned(),
        kind: ShellKind::He,
        caliber_mm: 200.0,
        mass_kg: tnt_eq_kg,
        muzzle_velocity_mps: 100.0,
        pen_0deg_mm: 50.0,
        pen_60deg_mm: 25.0,
        normalization_deg: 0.0,
        ricochet_start_deg: 80.0,
        ricochet_guaranteed_deg: 86.0,
        explosive_mass_kg: tnt_eq_kg,
        blast_radius_m,
        spall_cone_deg: 45.0,
        spall_rays: 0,
        drag_coeff: 0.001,
        max_flight_time_s: 10.0,
        projectile_model_id: None,
        projectile_render_scale: 1.0,
        propellant_charges: Vec::new(),
        rocket_motor: None,
        guidance: None,
        smoke_cloud_radius_m: 0.0,
        smoke_cloud_duration_s: 0.0,
        smoke_blocks_thermal: false,
    }
}

/// Resolves a projectile impact against a vehicle's animated bone OBB armor, internal modules/crew,
/// ERA depletion, spalling cone, blowout panels vs. turret toss, and compact X-ray telemetry.
#[allow(clippy::too_many_arguments)]
pub fn resolve_vehicle_hit(
    spec: &VehicleSpec,
    damage: &mut VehicleDamageState,
    bones: &BoneWorldTransforms,
    shell: &ShellDef,
    ray_origin: DVec3,
    ray_dir: DVec3,
    impact_speed_mps: f32,
    rng_seed: u64,
) -> Option<BallisticHitOutcome> {
    if !ray_origin.is_finite()
        || !ray_dir.is_finite()
        || ray_dir.length_squared() <= 1e-12
        || !impact_speed_mps.is_finite()
        || impact_speed_mps <= 0.0
    {
        return None;
    }

    let plate_hits = trace_armor_layers(spec, bones, ray_origin, ray_dir);
    let dir_d = ray_dir.normalize();
    let dir_f = dir_d.as_vec3();
    let mut rng = rng_seed ^ 0x9E37_79B9_7F4A_7C15;

    let speed_scale = match shell.kind {
        ShellKind::Apfsds | ShellKind::Aphe | ShellKind::Bullet => {
            if shell.muzzle_velocity_mps.is_finite() && shell.muzzle_velocity_mps > 0.0 {
                (impact_speed_mps / shell.muzzle_velocity_mps)
                    .clamp(0.0, 1.5)
                    .powf(1.4)
            } else {
                0.0
            }
        }
        ShellKind::Heat
        | ShellKind::He
        | ShellKind::Rocket
        | ShellKind::GuidedRocket
        | ShellKind::GuidedArtillery
        | ShellKind::SmokeShell => 1.0,
    };

    let mut remaining_pen_0 = shell.pen_0deg_mm.max(0.0) * speed_scale;
    let first_plate_t = plate_hits.first().map_or(f32::INFINITY, |h| h.t_enter);

    // Check exposed exterior modules (barrel, optics, wheel tires, stabilizer jacks, rocket pods).
    let exposed_ext = trace_exposed_exterior_module(spec, bones, ray_origin, dir_f, first_plate_t);
    if plate_hits.is_empty() {
        let (mod_idx, ext_hit) = exposed_ext?;
        let module_def = spec.modules.get(mod_idx)?;
        let entry_world = ray_origin + dir_d * f64::from(ext_hit.t_enter);
        let entry_local = bones.world_to_hull_local(entry_world);
        let dmg_amount = core_damage_for_shell(shell, remaining_pen_0);
        let was_knocked_out = damage.knocked_out;
        let was_turret_detached = damage.turret_detached;
        let prev_broken_tracks = count_broken_tracks(damage);
        let before_hp = damage.modules.get(mod_idx).map_or(0.0, |m| m.hp);
        let mut touched_modules: BTreeSet<usize> = BTreeSet::new();
        touched_modules.insert(mod_idx);
        let ext_res = apply_module_damage(damage, mod_idx, dmg_amount, shell, true, &mut rng);
        let mut any_catastrophic = ext_res.catastrophic;
        let blowout_triggered = ext_res.blowout;
        let mut crew_blast_damage = ext_res.blast_damage;
        let after_hp = damage.modules.get(mod_idx).map_or(0.0, |m| m.hp);
        let after_destroyed = damage.modules.get(mod_idx).is_some_and(|m| m.destroyed);
        let barrel_damaged_now =
            module_def.kind == ModuleKind::CannonBarrel && after_hp < before_hp;

        // Heavy HE hitting exterior optics/cupola/tires can overpressure thin adjacent roofs
        // and splash nearby exterior modules (tracks, tires, jacks, rocket pods, barrel, optics).
        let splash = apply_he_exterior_module_splash(
            spec,
            damage,
            bones,
            shell,
            entry_world,
            &mut rng,
            &mut touched_modules,
        );
        if splash.catastrophic {
            any_catastrophic = true;
            crew_blast_damage += splash.blast_damage;
        }
        let mut overpressure_kill = false;
        if let Some(adj_plate) = find_adjacent_thin_overpressure_plate(
            spec,
            damage,
            bones,
            entry_world,
            ext_hit.normal_world,
            shell,
        ) && apply_he_overpressure(
            spec,
            damage,
            bones,
            shell,
            adj_plate,
            entry_world,
            &mut touched_modules,
        ) {
            overpressure_kill = true;
            crew_blast_damage = crew_blast_damage.max(250.0);
        }
        if any_catastrophic {
            for (idx, m) in damage.modules.iter().enumerate() {
                if m.kind.is_crew() {
                    touched_modules.insert(idx);
                }
            }
        }
        update_crew_status(damage);
        let detach_turret = !was_turret_detached && damage.turret_detached;
        let knocked_out_now = !was_knocked_out && damage.knocked_out;
        let track_broken_now = count_broken_tracks(damage) > prev_broken_tracks;

        let hit_local_pos = bones
            .world_to_bone_local(&module_def.parent_bone, entry_world)
            .unwrap_or([0.0; 3]);
        let hit_local_normal = bones
            .world_normal_to_bone_local(&module_def.parent_bone, ext_hit.normal_world)
            .unwrap_or([0.0, 1.0, 0.0]);
        let hit_local_dir = bones
            .world_normal_to_bone_local(&module_def.parent_bone, dir_d.as_vec3())
            .unwrap_or([0.0, 0.0, -1.0]);
        let kind = if detach_turret || any_catastrophic {
            ImpactKind::TurretToss
        } else if blowout_triggered {
            ImpactKind::Blowout
        } else if overpressure_kill || after_destroyed || shell.caliber_mm >= 20.0 {
            ImpactKind::Penetration
        } else {
            ImpactKind::NonPenetration
        };
        let mut module_deltas = Vec::with_capacity(touched_modules.len());
        for idx in touched_modules {
            if let Some(m) = damage.modules.get(idx) {
                module_deltas.push(ModuleDamageDelta {
                    id: m.id.clone(),
                    new_hp: m.hp,
                    max_hp: m.max_hp,
                    destroyed: m.destroyed,
                });
            }
        }
        let xray = build_xray_hit(
            spec,
            bones,
            shell,
            kind,
            entry_local,
            vec![
                entry_local,
                bones.world_to_hull_local(ray_origin + dir_d * f64::from(ext_hit.t_exit)),
            ],
            Vec::new(),
            module_deltas,
            25.0,
            remaining_pen_0,
            damage.knocked_out,
            None,
            overpressure_kill,
        );
        return Some(BallisticHitOutcome {
            kind,
            ricochet_vel: None,
            xray,
            detach_turret,
            blowout_triggered,
            crew_blast_damage,
            knocked_out_now,
            era_detonated_pos: None,
            overpressure_kill,
            barrel_damaged_now,
            track_broken_now,
            hit_plate_bone: module_def.parent_bone.clone(),
            hit_local_pos,
            hit_local_normal,
            hit_local_dir,
        });
    }

    let first_hit = plate_hits.first()?;
    let entry_eff_angle =
        (first_hit.incidence_deg - shell.normalization_deg.max(0.0)).clamp(0.0, 89.9);
    let initial_pen_mm = remaining_pen_0 * slope_efficiency(shell, entry_eff_angle);

    let entry_local = bones.world_to_hull_local(first_hit.entry_world);
    let mut path_points = vec![entry_local];
    let mut spall_rays: Vec<SpallRay> = Vec::new();
    let mut touched_modules: BTreeSet<usize> = BTreeSet::new();

    let was_knocked_out = damage.knocked_out;
    let was_turret_detached = damage.turret_detached;
    let prev_barrel_hp: f32 = damage
        .modules
        .iter()
        .filter(|m| m.kind == ModuleKind::CannonBarrel)
        .map(|m| m.hp)
        .sum();
    let prev_broken_tracks = count_broken_tracks(damage);

    let mut cumulative_eff_armor = 0.0_f32;
    let mut entered_interior = false;
    let mut traced_interior_span = false;
    let mut prev_exit_t: Option<f32> = None;
    let mut last_trace_t: Option<f32> = None;
    let mut prev_was_standoff = false;
    let mut blowout_triggered = false;
    let mut vented_blast_doors: BTreeSet<String> = BTreeSet::new();
    let mut any_catastrophic = false;
    let mut crew_blast_damage = 0.0_f32;
    let mut ricochet_vel: Option<DVec3> = None;
    let mut stopped_on_non_pen = false;
    let mut era_detonated_pos: Option<DVec3> = None;
    let mut aphe_burst_point: Option<[f32; 3]> = None;
    let mut overpressure_kill = false;
    let mut overpressure_detonation: Option<(usize, DVec3)> = None;
    let primary_plate_hit = (
        first_hit.plate_index,
        first_hit.entry_world,
        first_hit.normal_world,
    );

    // If the shell grazed an exposed exterior module right before hitting an armor plate, damage it too.
    if let Some((mod_idx, _)) = exposed_ext {
        touched_modules.insert(mod_idx);
        let dmg_amount = core_damage_for_shell(shell, remaining_pen_0);
        let res = apply_module_damage(damage, mod_idx, dmg_amount, shell, true, &mut rng);
        if res.blowout {
            blowout_triggered = true;
            if let Some(door_id) = res.vented_blast_door {
                vented_blast_doors.insert(door_id);
            }
        }
        if res.catastrophic {
            any_catastrophic = true;
            crew_blast_damage += res.blast_damage;
        }
    }

    for (layer_idx, hit) in plate_hits.iter().enumerate() {
        let Some(plate) = spec.armor_plates.get(hit.plate_index) else {
            continue;
        };

        // HEAT jet loses coherence traversing spaced air gaps behind outer standoff/ERA layers.
        if let Some(prev_hit) = layer_idx.checked_sub(1).and_then(|i| plate_hits.get(i))
            && prev_exit_t.is_some()
        {
            let prev_t = prev_hit.t_exit;
            let gap_m = (hit.t_enter - prev_t).max(0.0);
            if shell.kind == ShellKind::Heat && prev_was_standoff && gap_m > 0.15 {
                let atten = (1.0 - (gap_m * 0.12).min(0.45)).max(0.55);
                remaining_pen_0 *= atten;
            }
            let trace_start = last_trace_t.unwrap_or(prev_t);
            if hit.t_enter - trace_start > 0.02 {
                let interval = trace_interior_interval(
                    spec,
                    damage,
                    bones,
                    shell,
                    ray_origin,
                    dir_d,
                    dir_f,
                    trace_start,
                    hit.t_enter,
                    Some(prev_hit.plate_index),
                    remaining_pen_0,
                    entered_interior,
                    &mut rng,
                    &mut spall_rays,
                    &mut touched_modules,
                );
                remaining_pen_0 = interval.remaining_pen_0;
                if entered_interior {
                    traced_interior_span = true;
                }
                // Grazing an exterior track/tire between skirts and hull must NOT mark interior entry.
                if interval.hit_interior_module {
                    entered_interior = true;
                }
                if interval.blowout {
                    blowout_triggered = true;
                    vented_blast_doors.extend(interval.vented_blast_doors);
                }
                if interval.catastrophic {
                    any_catastrophic = true;
                    crew_blast_damage += interval.blast_damage;
                }
            }
        }

        // Ricochet check against plate incidence angle before penetration.
        let ricochet_p = ricochet_probability(shell, hit.incidence_deg);
        if !entered_interior
            && (ricochet_p >= 1.0 || (ricochet_p > 0.0 && next_unit_f32(&mut rng) < ricochet_p))
        {
            let refl_dir = (dir_d
                - 2.0 * dir_d.dot(hit.normal_world.as_dvec3()) * hit.normal_world.as_dvec3())
            .normalize_or_zero();
            let safe_refl = if refl_dir.length_squared() > 1e-8 {
                refl_dir
            } else {
                -dir_d
            };
            ricochet_vel = Some(safe_refl * f64::from(impact_speed_mps) * 0.72);
            let bounce_pt = bones.world_to_hull_local(hit.entry_world);
            if layer_idx > 0 {
                path_points.push(bounce_pt);
            }
            path_points.push(bones.world_to_hull_local(hit.entry_world + safe_refl * 1.5));
            cumulative_eff_armor =
                effective_plate_thickness(plate, shell, damage, hit.incidence_deg);
            break;
        }

        // ERA interaction (small arms bullets and smoke shells do not detonate tank ERA tiles).
        let era_active = plate.material == ArmorMaterial::Era
            && !matches!(shell.kind, ShellKind::Bullet | ShellKind::SmokeShell)
            && damage.era_charges(&plate.id) > 0;

        let eff_angle = (hit.incidence_deg - shell.normalization_deg.max(0.0)).clamp(0.0, 89.9);
        let eff_armor = effective_plate_thickness(plate, shell, damage, hit.incidence_deg);
        let layer_pen = remaining_pen_0 * slope_efficiency(shell, eff_angle);

        if era_active && let Some(charges) = damage.plate_era_charges.get_mut(&plate.id) {
            *charges = charges.saturating_sub(1);
            if era_detonated_pos.is_none() {
                era_detonated_pos = Some(hit.entry_world);
            }
        }

        if layer_pen < eff_armor {
            if !entered_interior || (!traced_interior_span && touched_modules.is_empty()) {
                cumulative_eff_armor = if entered_interior {
                    cumulative_eff_armor + eff_armor
                } else {
                    eff_armor
                };
                stopped_on_non_pen = true;
                // Heavy HE detonating on a thin non-standoff armor plate (<= 50 mm eff, or <= 65 mm for
                // >= 30 kg charges) or within direct unobstructed blast reach of an adjacent thin roof/deck
                // plate can overpressure interior crew without artificially inflating shell penetration.
                if is_he_warhead(shell.kind)
                    && shell.explosive_mass_kg >= 1.5
                    && overpressure_detonation.is_none()
                {
                    let thin_limit_mm = if shell.explosive_mass_kg >= 30.0 {
                        65.0
                    } else {
                        50.0
                    };
                    let base_ce = plate.thickness_mm.max(0.0) * plate.ce_mult.max(0.1);
                    if !matches!(plate.material, ArmorMaterial::Era | ArmorMaterial::Spaced)
                        && (eff_armor <= thin_limit_mm
                            || (shell.explosive_mass_kg >= 30.0 && base_ce <= thin_limit_mm))
                    {
                        overpressure_detonation = Some((hit.plate_index, hit.entry_world));
                    } else if let Some(adj_idx) = find_adjacent_thin_overpressure_plate(
                        spec,
                        damage,
                        bones,
                        hit.entry_world,
                        hit.normal_world,
                        shell,
                    ) {
                        overpressure_detonation = Some((adj_idx, hit.entry_world));
                    }
                }
            }
            path_points.push(bones.world_to_hull_local(hit.entry_world));
            break;
        }

        // Plate penetrated.
        cumulative_eff_armor += eff_armor;
        let sf = slope_efficiency(shell, eff_angle).max(0.1);
        remaining_pen_0 = (remaining_pen_0 - eff_armor / sf).max(0.0);

        if plate.blast_door {
            damage.breached_blast_doors.insert(plate.id.clone());
            if vented_blast_doors.contains(&plate.id) {
                let mut blast_out = ModuleApplyOutcome::default();
                trigger_catastrophic_detonation(damage, &mut blast_out);
                any_catastrophic = true;
                crew_blast_damage += blast_out.blast_damage;
                blowout_triggered = false;
            }
        }

        let is_standoff = matches!(plate.material, ArmorMaterial::Era | ArmorMaterial::Spaced);
        // Thin enclosing box plates (cabs, rocket pods, hollow bustles) wrap internal modules inside [t_enter, t_exit].
        let is_hollow_shell =
            !is_standoff && plate.thickness_mm <= 40.0 && (hit.t_exit - hit.t_enter) > 0.35;
        let after_plate_t = if is_hollow_shell {
            hit.t_enter + 0.02
        } else {
            hit.t_exit
        };
        let post_plate_world = if is_hollow_shell {
            hit.entry_world
        } else {
            hit.exit_world
        };

        if !is_standoff {
            entered_interior = true;
            if is_he_warhead(shell.kind)
                && shell.explosive_mass_kg >= 1.5
                && overpressure_detonation.is_none()
            {
                overpressure_detonation = Some((hit.plate_index, post_plate_world));
            }
            // APHE internal fuse delay: travel 0.75 m inside compartment, then 360-deg spherical burst.
            if shell.kind == ShellKind::Aphe
                && shell.explosive_mass_kg > 0.0
                && aphe_burst_point.is_none()
            {
                let exit_rel = (post_plate_world - bones.chassis_pos()).as_vec3();
                let clear_ahead = nearest_armor_hit_dist(
                    spec,
                    bones,
                    exit_rel,
                    dir_f,
                    0.75,
                    Some(hit.plate_index),
                );
                let fuse_dist = clear_ahead.clamp(0.10, 0.75);
                let burst_world = post_plate_world + dir_d * f64::from(fuse_dist);
                let burst_local = bones.world_to_hull_local(burst_world);
                aphe_burst_point = Some(burst_local);
                path_points.push(burst_local);
                let burst_out = detonate_aphe_sphere(
                    spec,
                    damage,
                    bones,
                    shell,
                    burst_world,
                    Some(hit.plate_index),
                    &mut rng,
                    &mut spall_rays,
                    &mut touched_modules,
                );
                if burst_out.blowout {
                    blowout_triggered = true;
                    vented_blast_doors.extend(burst_out.vented_blast_doors);
                }
                if burst_out.catastrophic {
                    any_catastrophic = true;
                    crew_blast_damage += burst_out.blast_damage;
                }
                break;
            }
        }

        if !is_hollow_shell {
            path_points.push(bones.world_to_hull_local(hit.exit_world));
        }
        prev_exit_t = Some(hit.t_exit);
        last_trace_t = Some(last_trace_t.map_or(after_plate_t, |prev| prev.max(after_plate_t)));
        prev_was_standoff = is_standoff;

        // If this is the final armor plate intersected, trace core & spall onward inside/through.
        if layer_idx + 1 == plate_hits.len() {
            let allow_spall = spall_rays.is_empty() && !is_standoff;
            if !is_standoff {
                entered_interior = true;
            }
            let trace_start = last_trace_t.unwrap_or(after_plate_t);
            let trace_end = hit.t_exit.max(trace_start) + 6.0;
            let interval = trace_interior_interval(
                spec,
                damage,
                bones,
                shell,
                ray_origin,
                dir_d,
                dir_f,
                trace_start,
                trace_end,
                Some(hit.plate_index),
                remaining_pen_0,
                allow_spall,
                &mut rng,
                &mut spall_rays,
                &mut touched_modules,
            );
            if interval.hit_any_module {
                entered_interior = true;
            }
            if interval.blowout {
                blowout_triggered = true;
                vented_blast_doors.extend(interval.vented_blast_doors);
            }
            if interval.catastrophic {
                any_catastrophic = true;
                crew_blast_damage += interval.blast_damage;
            }
            let trace_origin_world = ray_origin + dir_d * f64::from(trace_start);
            path_points.push(bones.world_to_hull_local(
                trace_origin_world + dir_d * f64::from(interval.core_travel_m.max(0.35)),
            ));
        }
    }

    // Non-ricochet chemical/HE detonation splashes nearby exposed modules (never for SmokeShell).
    if ricochet_vel.is_none() {
        let splash = apply_he_exterior_module_splash(
            spec,
            damage,
            bones,
            shell,
            first_hit.entry_world,
            &mut rng,
            &mut touched_modules,
        );
        if splash.catastrophic {
            any_catastrophic = true;
            crew_blast_damage += splash.blast_damage;
        }
    }

    // Heavy HE overpressure wave knocks out interior crew unobstructed by intact blast doors.
    if let Some((plate_idx, det_world)) = overpressure_detonation
        && ricochet_vel.is_none()
        && apply_he_overpressure(
            spec,
            damage,
            bones,
            shell,
            plate_idx,
            det_world,
            &mut touched_modules,
        )
    {
        overpressure_kill = true;
        entered_interior = true;
        stopped_on_non_pen = false;
        crew_blast_damage = crew_blast_damage.max(250.0);
    }

    if any_catastrophic {
        for (idx, m) in damage.modules.iter().enumerate() {
            if m.kind.is_crew() {
                touched_modules.insert(idx);
            }
        }
    }

    // Re-evaluate crew survival / swap timer / knockout after all damage is applied.
    update_crew_status(damage);

    let detach_turret = !was_turret_detached && damage.turret_detached;
    let knocked_out_now = !was_knocked_out && damage.knocked_out;
    let after_barrel_hp: f32 = damage
        .modules
        .iter()
        .filter(|m| m.kind == ModuleKind::CannonBarrel)
        .map(|m| m.hp)
        .sum();
    let barrel_damaged_now = after_barrel_hp + 1e-4 < prev_barrel_hp;
    let track_broken_now = count_broken_tracks(damage) > prev_broken_tracks;

    let kind = if ricochet_vel.is_some() {
        ImpactKind::Ricochet
    } else if detach_turret || any_catastrophic {
        ImpactKind::TurretToss
    } else if blowout_triggered {
        ImpactKind::Blowout
    } else if stopped_on_non_pen || !entered_interior {
        ImpactKind::NonPenetration
    } else {
        ImpactKind::Penetration
    };

    let (primary_idx, primary_world, primary_normal) = primary_plate_hit;
    let hit_plate_bone = spec
        .armor_plates
        .get(primary_idx)
        .map(|p| p.parent_bone.clone())
        .unwrap_or_else(|| "hull_body".to_owned());
    let hit_local_pos = bones
        .world_to_bone_local(&hit_plate_bone, primary_world)
        .unwrap_or([0.0; 3]);
    let hit_local_normal = bones
        .world_normal_to_bone_local(&hit_plate_bone, primary_normal)
        .unwrap_or([0.0, 1.0, 0.0]);
    let hit_local_dir = bones
        .world_normal_to_bone_local(&hit_plate_bone, dir_d.as_vec3())
        .unwrap_or([0.0, 0.0, -1.0]);

    let mut module_deltas = Vec::with_capacity(touched_modules.len());
    for idx in touched_modules {
        if let Some(m) = damage.modules.get(idx) {
            module_deltas.push(ModuleDamageDelta {
                id: m.id.clone(),
                new_hp: m.hp,
                max_hp: m.max_hp,
                destroyed: m.destroyed,
            });
        }
    }

    let xray = build_xray_hit(
        spec,
        bones,
        shell,
        kind,
        entry_local,
        path_points,
        spall_rays,
        module_deltas,
        cumulative_eff_armor,
        initial_pen_mm,
        damage.knocked_out,
        aphe_burst_point,
        overpressure_kill,
    );

    Some(BallisticHitOutcome {
        kind,
        ricochet_vel,
        xray,
        detach_turret,
        blowout_triggered,
        crew_blast_damage,
        knocked_out_now,
        era_detonated_pos,
        overpressure_kill,
        barrel_damaged_now,
        track_broken_now,
        hit_plate_bone,
        hit_local_pos,
        hit_local_normal,
        hit_local_dir,
    })
}

/// Advances crew-swap countdown, fire DoT, and blowout roof venting countdown by `dt` seconds.
pub fn step_damage_timers(damage: &mut VehicleDamageState, dt: f32) -> DamageTickEvents {
    if !dt.is_finite() || dt <= 0.0 {
        return DamageTickEvents::default();
    }

    let mut events = DamageTickEvents::default();
    let was_knocked_out = damage.knocked_out;

    if damage.blowout_venting_s > 0.0 {
        damage.blowout_venting_s = (damage.blowout_venting_s - dt).max(0.0);
        if damage.blowout_venting_s == 0.0 {
            events.blowout_finished = true;
        }
    }

    if damage.knocked_out {
        damage.crew_swap_timer_s = None;
        return events;
    }

    if damage.fuel_fire_active {
        let mut total_dot = 0.0_f32;
        let mut ammo_cooked_off = false;
        let has_hull_ammo = damage.hull_ammo_count > 0;
        for m in &mut damage.modules {
            if m.destroyed || m.hp <= 0.0 {
                continue;
            }
            let rate = if m.kind.is_crew() {
                FIRE_CREW_DOT_PER_SEC
            } else if is_ammo_holding(m.kind) && !m.blowout_panel && has_hull_ammo {
                FIRE_AMMO_COOKOFF_PER_SEC
            } else if !is_track_module(&m.id)
                && matches!(
                    m.kind,
                    ModuleKind::Engine
                        | ModuleKind::Transmission
                        | ModuleKind::FuelTank
                        | ModuleKind::Breech
                        | ModuleKind::TurretDrive
                )
            {
                FIRE_MODULE_DOT_PER_SEC
            } else {
                0.0
            };
            if rate > 0.0 {
                let dmg = (rate * dt).min(m.hp);
                m.hp = (m.hp - dmg).max(0.0);
                if m.hp <= 0.0 {
                    m.destroyed = true;
                    if is_ammo_holding(m.kind) && !m.blowout_panel && has_hull_ammo {
                        ammo_cooked_off = true;
                    }
                }
                total_dot += dmg;
            }
        }
        events.fire_dot_applied = total_dot;
        if ammo_cooked_off {
            let was_detached = damage.turret_detached;
            damage.hull_ammo_count = 0;
            damage.bustle_ammo_count = 0;
            damage.apply_catastrophic_detonation();
            events.detach_turret = !was_detached && damage.turret_detached;
            events.knocked_out_now = !was_knocked_out && damage.knocked_out;
            return events;
        }
        update_crew_status(damage);
        if !was_knocked_out && damage.knocked_out {
            events.knocked_out_now = true;
            return events;
        }
    }

    if let Some(timer) = damage.crew_swap_timer_s {
        let next = timer - dt;
        if next <= 0.0 {
            if execute_crew_swap(damage) {
                events.crew_swap_completed = true;
            }
            damage.crew_swap_timer_s = None;
            update_crew_status(damage);
        } else {
            damage.crew_swap_timer_s = Some(next);
        }
    }

    events
}

/// Triggers the vehicle's Fire Prevention Equipment (FPE), extinguishing an active fuel/engine fire.
pub fn trigger_fpe(damage: &mut VehicleDamageState) -> bool {
    if damage.knocked_out || !damage.fuel_fire_active || damage.fpe_charges == 0 {
        return false;
    }
    damage.fpe_charges -= 1;
    damage.fuel_fire_active = false;
    true
}

struct IntervalOutcome {
    remaining_pen_0: f32,
    core_travel_m: f32,
    hit_any_module: bool,
    hit_interior_module: bool,
    blowout: bool,
    vented_blast_doors: Vec<String>,
    catastrophic: bool,
    blast_damage: f32,
}

#[allow(clippy::too_many_arguments)]
fn trace_interior_interval(
    spec: &VehicleSpec,
    damage: &mut VehicleDamageState,
    bones: &BoneWorldTransforms,
    shell: &ShellDef,
    ray_origin: DVec3,
    dir_d: DVec3,
    dir_f: Vec3,
    t_start: f32,
    t_end: f32,
    exited_plate_index: Option<usize>,
    mut remaining_pen_0: f32,
    allow_spall_if_empty: bool,
    rng: &mut u64,
    spall_rays: &mut Vec<SpallRay>,
    touched_modules: &mut BTreeSet<usize>,
) -> IntervalOutcome {
    let span = (t_end - t_start).max(0.0);
    let mut out = IntervalOutcome {
        remaining_pen_0,
        core_travel_m: span.min(2.0),
        hit_any_module: false,
        hit_interior_module: false,
        blowout: false,
        vented_blast_doors: Vec::new(),
        catastrophic: false,
        blast_damage: 0.0,
    };
    if span <= 1e-4 {
        return out;
    }

    let sub_origin = ray_origin + dir_d * f64::from(t_start);
    let core_hits = trace_modules_along_ray(spec, bones, sub_origin, dir_f, span);
    out.hit_any_module = !core_hits.is_empty();
    out.hit_interior_module = core_hits.iter().any(|h| {
        spec.modules
            .get(h.module_index)
            .is_some_and(|m| !is_track_module(&m.id) && m.kind != ModuleKind::WheelTire)
    });

    let core_dmg = core_damage_for_shell(shell, remaining_pen_0);
    let mut max_travel = 0.35_f32;
    for hit in &core_hits {
        max_travel = max_travel.max(hit.t_exit);
        touched_modules.insert(hit.module_index);
        let res = apply_module_damage(damage, hit.module_index, core_dmg, shell, true, rng);
        if res.blowout {
            out.blowout = true;
            if let Some(door_id) = res.vented_blast_door {
                out.vented_blast_doors.push(door_id);
            }
        }
        if res.catastrophic {
            out.catastrophic = true;
            out.blast_damage += res.blast_damage;
        }
        let absorption = module_pen_absorption(damage.modules.get(hit.module_index));
        remaining_pen_0 = (remaining_pen_0 - absorption).max(0.0);
        if remaining_pen_0 <= 1.0 {
            break;
        }
    }
    out.remaining_pen_0 = remaining_pen_0;
    out.core_travel_m = max_travel.min(span);

    // Generate spalling cone inside compartments or when interior modules lie along the path.
    // Never spend the spall budget on exterior tracks/tires behind standoff skirts before entering the hull.
    let spall_limit = span.min(SPALL_MAX_RANGE_M);
    let spall_budget = (MAX_SPALL_RAYS).saturating_sub(spall_rays.len());
    let num_spall = usize::from(shell.spall_rays).min(spall_budget);
    if num_spall > 0 && spall_limit > 0.05 && (allow_spall_if_empty || out.hit_interior_module) {
        let half_angle_rad = (shell.spall_cone_deg * 0.65).to_radians().clamp(0.04, 1.2);
        let cos_min = half_angle_rad.cos();
        let up_ref = if dir_f.y.abs() < 0.9 {
            Vec3::Y
        } else {
            Vec3::X
        };
        let tangent = dir_f.cross(up_ref).normalize_or_zero();
        let bitangent = dir_f.cross(tangent).normalize_or_zero();
        let spall_dmg = spall_damage_for_shell(shell);
        let sub_origin_rel = (sub_origin - bones.chassis_pos()).as_vec3();
        let spall_origin_local = bones.world_to_hull_local(sub_origin);

        for _ in 0..num_spall {
            let phi = next_unit_f32(rng) * std::f32::consts::TAU;
            let cos_alpha = 1.0 - next_unit_f32(rng) * (1.0 - cos_min);
            let sin_alpha = (1.0 - cos_alpha * cos_alpha).max(0.0).sqrt();
            let spall_dir = (dir_f * cos_alpha
                + (tangent * phi.cos() + bitangent * phi.sin()) * sin_alpha)
                .normalize_or_zero();
            if spall_dir.length_squared() < 1e-6 {
                continue;
            }

            // Clip each spall ray against internal/adjacent armor plates (e.g. turret_blast_door).
            let clipped_limit = nearest_armor_hit_dist(
                spec,
                bones,
                sub_origin_rel,
                spall_dir,
                spall_limit,
                exited_plate_index,
            );
            let hits = if clipped_limit > 1e-4 {
                trace_modules_along_ray(spec, bones, sub_origin, spall_dir, clipped_limit)
            } else {
                Vec::new()
            };
            let end_dist = if let Some(first_mod) = hits.first() {
                touched_modules.insert(first_mod.module_index);
                let res = apply_module_damage(
                    damage,
                    first_mod.module_index,
                    spall_dmg,
                    shell,
                    false,
                    rng,
                );
                if res.blowout {
                    out.blowout = true;
                    if let Some(door_id) = res.vented_blast_door {
                        out.vented_blast_doors.push(door_id);
                    }
                }
                if res.catastrophic {
                    out.catastrophic = true;
                    out.blast_damage += res.blast_damage;
                }
                first_mod.t_enter.max(0.01).min(clipped_limit)
            } else {
                clipped_limit.min(2.2)
            };

            let end_world = sub_origin + spall_dir.as_dvec3() * f64::from(end_dist);
            spall_rays.push(SpallRay {
                origin: spall_origin_local,
                end: bones.world_to_hull_local(end_world),
            });
        }
    }

    out
}

fn nearest_armor_hit_dist(
    spec: &VehicleSpec,
    bones: &BoneWorldTransforms,
    origin_rel: Vec3,
    dir_f: Vec3,
    max_dist: f32,
    ignore_plate_index: Option<usize>,
) -> f32 {
    let mut nearest = max_dist;
    for (plate_index, plate) in spec.armor_plates.iter().enumerate() {
        if ignore_plate_index == Some(plate_index) {
            continue;
        }
        let Some(bone_rel) = bones.relative_bone(&plate.parent_bone) else {
            continue;
        };
        if let Some(obb) = trace_obb(
            bone_rel,
            plate.center,
            plate.half_extents,
            plate.local_rotation_quat(),
            origin_rel,
            dir_f,
            -1e-3,
        ) && obb.t_enter < nearest
        {
            nearest = obb.t_enter;
        }
    }
    nearest
}

fn trace_modules_along_ray(
    spec: &VehicleSpec,
    bones: &BoneWorldTransforms,
    ray_origin: DVec3,
    ray_dir_f32: Vec3,
    max_dist: f32,
) -> Vec<ModuleRayHit> {
    let origin_rel = (ray_origin - bones.chassis_pos()).as_vec3();
    let mut hits = Vec::new();
    for (module_index, module) in spec.modules.iter().enumerate() {
        let Some(bone_rel) = bones.relative_bone(&module.parent_bone) else {
            continue;
        };
        let Some(obb) = trace_obb(
            bone_rel,
            module.center,
            module.half_extents,
            module.local_rotation_quat(),
            origin_rel,
            ray_dir_f32,
            f32::NEG_INFINITY,
        ) else {
            continue;
        };
        if obb.t_enter <= max_dist && obb.t_exit >= 0.0 {
            hits.push(ModuleRayHit {
                module_index,
                t_enter: obb.t_enter,
                t_exit: obb.t_exit.min(max_dist),
            });
        }
    }
    hits.sort_by(|a, b| {
        a.t_enter
            .partial_cmp(&b.t_enter)
            .unwrap_or(Ordering::Equal)
            .then_with(|| a.module_index.cmp(&b.module_index))
    });
    hits
}

#[derive(Default)]
struct ModuleApplyOutcome {
    blowout: bool,
    vented_blast_door: Option<String>,
    catastrophic: bool,
    blast_damage: f32,
}

fn apply_module_damage(
    damage: &mut VehicleDamageState,
    module_idx: usize,
    dmg: f32,
    shell: &ShellDef,
    is_core: bool,
    rng: &mut u64,
) -> ModuleApplyOutcome {
    let mut out = ModuleApplyOutcome::default();
    let Some(m) = damage.modules.get_mut(module_idx) else {
        return out;
    };

    if dmg > 0.0 && m.hp > 0.0 {
        m.hp = (m.hp - dmg).max(0.0);
        if m.hp <= 0.0 {
            m.destroyed = true;
        }
    }

    let kind = m.kind;
    let is_radiator = is_radiator_module(&m.id);
    let destroyed_now = m.destroyed;
    let hp_ratio = if m.max_hp > 0.0 { m.hp / m.max_hp } else { 0.0 };
    let blowout_panel = m.blowout_panel;
    let blast_door_id = m.blast_door_id.clone();

    match kind {
        ModuleKind::AmmoRack | ModuleKind::RocketPod => {
            let critical_core = is_core && shell.caliber_mm >= 20.0 && hp_ratio <= 0.15;
            if destroyed_now || critical_core {
                if blowout_panel {
                    if damage.bustle_ammo_count > 0 {
                        damage.bustle_ammo_count = 0;
                        let door_intact = blast_door_id
                            .as_deref()
                            .is_none_or(|id| damage.is_blast_door_intact(id));
                        if door_intact {
                            damage.blowout_venting_s =
                                damage.blowout_venting_s.max(BLOWOUT_VENT_DURATION_S);
                            out.blowout = true;
                            out.vented_blast_door = blast_door_id;
                        } else {
                            trigger_catastrophic_detonation(damage, &mut out);
                        }
                    }
                } else if damage.hull_ammo_count > 0
                    || (kind == ModuleKind::RocketPod && damage.bustle_ammo_count > 0)
                {
                    damage.hull_ammo_count = 0;
                    damage.bustle_ammo_count = 0;
                    trigger_catastrophic_detonation(damage, &mut out);
                }
            }
        }
        ModuleKind::FuelTank => {
            if !damage.knocked_out && !damage.fuel_fire_active {
                let ignite = destroyed_now
                    || (is_core
                        && (hp_ratio <= 0.5
                            || shell.kind == ShellKind::Heat
                            || is_he_warhead(shell.kind)))
                    || next_unit_f32(rng) < 0.45;
                if ignite {
                    damage.fuel_fire_active = true;
                }
            }
        }
        ModuleKind::Engine
            if !is_radiator
                && !damage.knocked_out
                && !damage.fuel_fire_active
                && destroyed_now
                && (shell.kind == ShellKind::Heat
                    || is_he_warhead(shell.kind)
                    || next_unit_f32(rng) < 0.5) =>
        {
            damage.fuel_fire_active = true;
        }
        _ => {}
    }

    out
}

fn trigger_catastrophic_detonation(damage: &mut VehicleDamageState, out: &mut ModuleApplyOutcome) {
    out.catastrophic = true;
    out.blast_damage = 500.0;
    damage.apply_catastrophic_detonation();
}

fn update_crew_status(damage: &mut VehicleDamageState) {
    if damage.surviving_crew_count() < 2 {
        damage.knocked_out = true;
        damage.crew_swap_timer_s = None;
        return;
    }

    let need_gunner = !damage.is_crew_alive(ModuleKind::Gunner);
    let need_driver = !damage.is_crew_alive(ModuleKind::Driver);
    let has_donor =
        damage.is_crew_alive(ModuleKind::Loader) || damage.is_crew_alive(ModuleKind::Commander);

    if (need_gunner || need_driver) && has_donor {
        if damage.crew_swap_timer_s.is_none() {
            damage.crew_swap_timer_s = Some(CREW_SWAP_DURATION_S);
        }
    } else {
        damage.crew_swap_timer_s = None;
    }
}

fn execute_crew_swap(damage: &mut VehicleDamageState) -> bool {
    let target_kind = if !damage.is_crew_alive(ModuleKind::Gunner) {
        ModuleKind::Gunner
    } else if !damage.is_crew_alive(ModuleKind::Driver) {
        ModuleKind::Driver
    } else {
        return false;
    };

    let donor_idx = damage
        .modules
        .iter()
        .position(|m| m.kind == ModuleKind::Loader && !m.destroyed && m.hp > 0.0)
        .or_else(|| {
            damage
                .modules
                .iter()
                .position(|m| m.kind == ModuleKind::Commander && !m.destroyed && m.hp > 0.0)
        });
    let target_idx = damage.modules.iter().position(|m| m.kind == target_kind);

    let (Some(d_idx), Some(t_idx)) = (donor_idx, target_idx) else {
        return false;
    };
    let donor_hp = damage.modules.get(d_idx).map(|m| m.hp).unwrap_or(0.0);
    if donor_hp <= 0.0 {
        return false;
    }

    if let Some(donor) = damage.modules.get_mut(d_idx) {
        donor.hp = 0.0;
        donor.destroyed = true;
    }
    if let Some(target) = damage.modules.get_mut(t_idx) {
        target.hp = donor_hp.min(target.max_hp);
        target.destroyed = false;
    }
    true
}

fn effective_plate_thickness(
    plate: &ArmorPlateDef,
    shell: &ShellDef,
    damage: &VehicleDamageState,
    incidence_deg: f32,
) -> f32 {
    let eff_angle = (incidence_deg - shell.normalization_deg.max(0.0)).clamp(0.0, 89.9);
    let cos_theta = eff_angle.to_radians().cos().max(0.05);

    let mult = match shell.kind {
        ShellKind::Apfsds | ShellKind::Aphe | ShellKind::Bullet => {
            if plate.material == ArmorMaterial::Era && damage.era_charges(&plate.id) == 0 {
                1.0
            } else {
                plate.ke_mult.max(0.1)
            }
        }
        ShellKind::Heat
        | ShellKind::He
        | ShellKind::Rocket
        | ShellKind::GuidedRocket
        | ShellKind::GuidedArtillery
        | ShellKind::SmokeShell => {
            if plate.material == ArmorMaterial::Era && damage.era_charges(&plate.id) == 0 {
                1.0
            } else {
                plate.ce_mult.max(0.1)
            }
        }
    };

    plate.thickness_mm.max(0.0) * mult / cos_theta
}

fn slope_efficiency(shell: &ShellDef, eff_angle_deg: f32) -> f32 {
    let s60 = if shell.pen_0deg_mm > 0.0 {
        (2.0 * shell.pen_60deg_mm / shell.pen_0deg_mm).clamp(0.4, 1.6)
    } else {
        1.0
    };
    let t = (eff_angle_deg / 60.0).clamp(0.0, 1.25);
    (1.0 + (s60 - 1.0) * t).max(0.4)
}

fn ricochet_probability(shell: &ShellDef, incidence_deg: f32) -> f32 {
    // Modern piezo / point-detonating chemical fuzes detonate cleanly up to steeper obliquities
    // while still ricocheting on extreme grazing impacts (e.g. >= 85 deg).
    let (start_deg, guar_deg) = match shell.kind {
        ShellKind::Heat => (
            shell.ricochet_start_deg.max(76.0),
            shell.ricochet_guaranteed_deg.max(84.0),
        ),
        ShellKind::He
        | ShellKind::Rocket
        | ShellKind::GuidedRocket
        | ShellKind::GuidedArtillery => (
            shell.ricochet_start_deg.max(78.0),
            shell.ricochet_guaranteed_deg.max(85.0),
        ),
        _ => (shell.ricochet_start_deg, shell.ricochet_guaranteed_deg),
    };
    if !incidence_deg.is_finite() || incidence_deg < start_deg {
        return 0.0;
    }
    if incidence_deg >= guar_deg {
        return 1.0;
    }
    let span = (guar_deg - start_deg).max(1e-4);
    let u = ((incidence_deg - start_deg) / span).clamp(0.0, 1.0);
    match shell.kind {
        ShellKind::Apfsds => u * u,
        ShellKind::Heat
        | ShellKind::He
        | ShellKind::Rocket
        | ShellKind::GuidedRocket
        | ShellKind::GuidedArtillery
        | ShellKind::SmokeShell => u.powf(1.3),
        ShellKind::Aphe | ShellKind::Bullet => u.powf(0.85),
    }
}

fn core_damage_for_shell(shell: &ShellDef, remaining_pen_mm: f32) -> f32 {
    if shell.kind == ShellKind::SmokeShell {
        12.0
    } else if shell.caliber_mm < 20.0 {
        shell.caliber_mm * 1.8 + remaining_pen_mm.max(0.0) * 0.4
    } else {
        80.0 + shell.caliber_mm * 1.2
            + remaining_pen_mm.max(0.0) * 0.15
            + shell.explosive_mass_kg.max(0.0) * 80.0
    }
}

fn spall_damage_for_shell(shell: &ShellDef) -> f32 {
    if shell.kind == ShellKind::SmokeShell {
        4.0
    } else if shell.caliber_mm < 20.0 {
        4.0 + shell.caliber_mm * 0.3
    } else {
        (18.0 + shell.caliber_mm * 0.18 + shell.explosive_mass_kg.max(0.0) * 8.0) * 0.65
    }
}

fn summarize_wheeled_damage<I>(min_intact_to_drive: u8, wheels: I) -> WheeledDamageSummary
where
    I: IntoIterator<Item = (bool, WheelSide, u8, bool)>,
{
    let mut intact_wheel_mask = 0_u8;
    let mut intact_count = 0_u8;
    let mut total_count = 0_u8;
    let mut steerable_total = 0_u8;
    let mut steerable_intact = 0_u8;
    let mut steer_pull_deg = 0.0_f32;

    for (idx, (intact, side, axle_index, steerable)) in wheels.into_iter().enumerate() {
        total_count = total_count.saturating_add(1);
        if steerable {
            steerable_total = steerable_total.saturating_add(1);
        }
        if intact {
            if idx < 8 {
                intact_wheel_mask |= 1_u8 << idx;
            }
            intact_count = intact_count.saturating_add(1);
            if steerable {
                steerable_intact = steerable_intact.saturating_add(1);
            }
        } else {
            // Pulls toward the blown tire side (`-` left, `+` right, matching `DriveInput::steer`).
            let side_sign = match side {
                WheelSide::Left => -1.0_f32,
                WheelSide::Right => 1.0_f32,
            };
            let axle_pull_deg = if axle_index == 0 { 4.5 } else { 2.0 };
            steer_pull_deg += side_sign * axle_pull_deg;
        }
    }

    let front_axle_disabled = steerable_total > 0 && steerable_intact == 0;
    let can_drive = if total_count == 0 {
        true
    } else {
        intact_count >= min_intact_to_drive && !front_axle_disabled
    };
    let blown_count = total_count.saturating_sub(intact_count);
    let speed_mult = if !can_drive {
        0.0
    } else {
        match blown_count {
            0 => 1.0,
            1 => 0.85,
            2 => 0.65,
            _ => 0.5,
        }
    };

    WheeledDamageSummary {
        intact_wheel_mask,
        intact_count,
        total_count,
        front_axle_disabled,
        steer_pull_rad: steer_pull_deg.clamp(-10.0, 10.0).to_radians(),
        can_drive,
        speed_mult,
    }
}

fn is_ammo_holding(kind: ModuleKind) -> bool {
    matches!(kind, ModuleKind::AmmoRack | ModuleKind::RocketPod)
}

fn is_he_warhead(kind: ShellKind) -> bool {
    matches!(
        kind,
        ShellKind::He | ShellKind::Rocket | ShellKind::GuidedRocket | ShellKind::GuidedArtillery
    )
}

fn is_track_module(id: &str) -> bool {
    id == "left_track" || id == "right_track"
}

fn is_radiator_module(id: &str) -> bool {
    id.to_ascii_lowercase().contains("radiator")
}

fn count_broken_tracks(damage: &VehicleDamageState) -> usize {
    damage
        .modules
        .iter()
        .filter(|m| is_track_module(&m.id) && (m.destroyed || m.hp <= 0.0))
        .count()
}

/// Returns the earliest world distance `t_enter` and surface normal where a ray strikes either
/// an armor plate or an exposed exterior `CannonBarrel`/`Optics` module.
pub fn first_vehicle_surface_hit(
    spec: &VehicleSpec,
    bones: &BoneWorldTransforms,
    ray_origin: DVec3,
    ray_dir: DVec3,
) -> Option<(f32, Vec3)> {
    if !ray_origin.is_finite() || !ray_dir.is_finite() || ray_dir.length_squared() <= 1e-12 {
        return None;
    }
    let dir_f = ray_dir.normalize().as_vec3();
    let first_plate = trace_armor_layers(spec, bones, ray_origin, ray_dir)
        .first()
        .copied();
    let max_t = first_plate.map_or(f32::INFINITY, |h| h.t_enter);
    if let Some((_, ext)) = trace_exposed_exterior_module(spec, bones, ray_origin, dir_f, max_t) {
        return Some((ext.t_enter, ext.normal_world));
    }
    first_plate.map(|h| (h.t_enter, h.normal_world))
}

/// Client/server shared armor-penetration preview for War Thunder-style HUD reticle coloring.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ArmorPenPreview {
    pub distance_m: f32,
    pub effective_armor_mm: f32,
    pub shell_pen_mm: f32,
    pub will_ricochet: bool,
    /// `2 = Green (penetrate)`, `1 = Yellow (marginal)`, `0 = Red (non-pen / ricochet)`.
    pub tier: u8,
}

/// Evaluates whether `shell` aimed along `(ray_origin, ray_dir)` at `impact_speed_mps` would
/// penetrate `spec`'s posed armor stack without mutating damage state.
#[allow(clippy::too_many_arguments)]
pub fn preview_armor_penetration(
    spec: &VehicleSpec,
    bones: &BoneWorldTransforms,
    shell: &ShellDef,
    era_depleted_mask: u32,
    ray_origin: DVec3,
    ray_dir: DVec3,
    impact_speed_mps: f32,
) -> Option<ArmorPenPreview> {
    if !ray_origin.is_finite()
        || !ray_dir.is_finite()
        || ray_dir.length_squared() <= 1e-12
        || !impact_speed_mps.is_finite()
        || impact_speed_mps <= 0.0
    {
        return None;
    }
    let plate_hits = trace_armor_layers(spec, bones, ray_origin, ray_dir);
    let first = plate_hits.first()?;

    let speed_scale = match shell.kind {
        ShellKind::Apfsds | ShellKind::Aphe | ShellKind::Bullet => {
            if shell.muzzle_velocity_mps.is_finite() && shell.muzzle_velocity_mps > 0.0 {
                (impact_speed_mps / shell.muzzle_velocity_mps)
                    .clamp(0.0, 1.5)
                    .powf(1.4)
            } else {
                0.0
            }
        }
        _ => 1.0,
    };
    let mut rem_pen_0 = shell.pen_0deg_mm.max(0.0) * speed_scale;
    let first_eff_angle =
        (first.incidence_deg - shell.normalization_deg.max(0.0)).clamp(0.0, 89.9);
    let initial_pen_mm = rem_pen_0 * slope_efficiency(shell, first_eff_angle);

    let mut era_bit_idx = 0u32;
    let mut era_bit_by_plate: Vec<Option<u32>> = Vec::with_capacity(spec.armor_plates.len());
    for plate in &spec.armor_plates {
        if plate.material == ArmorMaterial::Era && plate.era_charges > 0 && era_bit_idx < 32 {
            era_bit_by_plate.push(Some(era_bit_idx));
            era_bit_idx += 1;
        } else {
            era_bit_by_plate.push(None);
        }
    }

    let mut total_eff = 0.0_f32;
    let mut prev_exit: Option<f32> = None;
    let mut prev_was_standoff = false;
    let mut entered_interior = false;
    let mut stopped = false;
    let mut will_ricochet = false;

    for hit in &plate_hits {
        let Some(plate) = spec.armor_plates.get(hit.plate_index) else {
            continue;
        };
        if let Some(prev_t) = prev_exit {
            let gap_m = (hit.t_enter - prev_t).max(0.0);
            if shell.kind == ShellKind::Heat && prev_was_standoff && gap_m > 0.15 {
                rem_pen_0 *= (1.0 - (gap_m * 0.12).min(0.45)).max(0.55);
            }
        }
        let rico = ricochet_probability(shell, hit.incidence_deg);
        if !entered_interior && rico >= 0.5 {
            will_ricochet = true;
            stopped = true;
            let eff_angle = (hit.incidence_deg - shell.normalization_deg.max(0.0)).clamp(0.0, 89.9);
            let cos_theta = eff_angle.to_radians().cos().max(0.05);
            total_eff = plate.thickness_mm.max(0.0) / cos_theta;
            break;
        }

        let era_depleted = era_bit_by_plate
            .get(hit.plate_index)
            .and_then(|b| *b)
            .is_some_and(|bit| (era_depleted_mask & (1u32 << bit)) != 0);
        let eff_angle = (hit.incidence_deg - shell.normalization_deg.max(0.0)).clamp(0.0, 89.9);
        let cos_theta = eff_angle.to_radians().cos().max(0.05);
        let mult = match shell.kind {
            ShellKind::Apfsds | ShellKind::Aphe | ShellKind::Bullet => {
                if plate.material == ArmorMaterial::Era && era_depleted {
                    1.0
                } else {
                    plate.ke_mult.max(0.1)
                }
            }
            _ => {
                if plate.material == ArmorMaterial::Era && era_depleted {
                    1.0
                } else {
                    plate.ce_mult.max(0.1)
                }
            }
        };
        let eff_armor = plate.thickness_mm.max(0.0) * mult / cos_theta;
        let sf = slope_efficiency(shell, eff_angle).max(0.1);
        let layer_pen = rem_pen_0 * sf;

        if layer_pen < eff_armor {
            total_eff += eff_armor;
            stopped = true;
            break;
        }
        total_eff += eff_armor;
        rem_pen_0 = (rem_pen_0 - eff_armor / sf).max(0.0);
        let is_standoff = matches!(plate.material, ArmorMaterial::Era | ArmorMaterial::Spaced);
        if !is_standoff {
            entered_interior = true;
            // Once the outer main hull/turret plate is defeated, report penetration margin against it.
            break;
        }
        prev_exit = Some(hit.t_exit);
        prev_was_standoff = true;
    }

    let tier = if will_ricochet || stopped || !entered_interior {
        // Marginal yellow if within 12% of penetrating (or grazing non-guaranteed ricochet).
        if !will_ricochet && total_eff > 1.0 && initial_pen_mm >= total_eff * 0.88 {
            1
        } else {
            0
        }
    } else if total_eff > 1.0 && initial_pen_mm < total_eff * 1.15 {
        1
    } else {
        2
    };

    Some(ArmorPenPreview {
        distance_m: first.t_enter.max(0.0),
        effective_armor_mm: total_eff,
        shell_pen_mm: initial_pen_mm,
        will_ricochet,
        tier,
    })
}

fn trace_exposed_exterior_module(
    spec: &VehicleSpec,
    bones: &BoneWorldTransforms,
    ray_origin: DVec3,
    dir_f: Vec3,
    max_t: f32,
) -> Option<(usize, crate::armor_trace::ObbHit)> {
    let origin_rel = (ray_origin - bones.chassis_pos()).as_vec3();
    let mut best: Option<(usize, crate::armor_trace::ObbHit)> = None;
    for (idx, module) in spec.modules.iter().enumerate() {
        if !matches!(
            module.kind,
            ModuleKind::CannonBarrel
                | ModuleKind::Optics
                | ModuleKind::WheelTire
                | ModuleKind::StabilizerJack
                | ModuleKind::RocketPod
        ) && !is_track_module(&module.id)
        {
            continue;
        }
        let Some(bone_rel) = bones.relative_bone(&module.parent_bone) else {
            continue;
        };
        if let Some(obb) = trace_obb(
            bone_rel,
            module.center,
            module.half_extents,
            module.local_rotation_quat(),
            origin_rel,
            dir_f,
            -0.02,
        ) && obb.t_enter < max_t
            && best.is_none_or(|(_, b)| obb.t_enter < b.t_enter)
        {
            best = Some((idx, obb));
        }
    }
    best
}

#[allow(clippy::too_many_arguments)]
fn detonate_aphe_sphere(
    spec: &VehicleSpec,
    damage: &mut VehicleDamageState,
    bones: &BoneWorldTransforms,
    shell: &ShellDef,
    burst_world: DVec3,
    ignore_plate_index: Option<usize>,
    rng: &mut u64,
    spall_rays: &mut Vec<SpallRay>,
    touched_modules: &mut BTreeSet<usize>,
) -> IntervalOutcome {
    let mut out = IntervalOutcome {
        remaining_pen_0: 0.0,
        core_travel_m: 0.75,
        hit_any_module: false,
        hit_interior_module: true,
        blowout: false,
        vented_blast_doors: Vec::new(),
        catastrophic: false,
        blast_damage: 0.0,
    };
    let budget = MAX_SPALL_RAYS.saturating_sub(spall_rays.len());
    let ray_count = 24_usize.min(budget);
    if ray_count == 0 {
        return out;
    }

    let burst_rel = (burst_world - bones.chassis_pos()).as_vec3();
    let burst_local = bones.world_to_hull_local(burst_world);
    let frag_dmg = 42.0 + shell.explosive_mass_kg.max(0.0) * 180.0;
    let golden_angle = std::f32::consts::PI * (3.0 - 5.0_f32.sqrt());

    for i in 0..ray_count {
        let y = 1.0 - (2.0 * (i as f32) + 1.0) / (ray_count as f32);
        let r = (1.0 - y * y).max(0.0).sqrt();
        let theta = golden_angle * (i as f32);
        let dir = Vec3::new(theta.cos() * r, y, theta.sin() * r).normalize_or_zero();
        if dir.length_squared() < 1e-6 {
            continue;
        }
        let clipped = nearest_armor_hit_dist(spec, bones, burst_rel, dir, 2.6, ignore_plate_index);
        let hits = if clipped > 0.02 {
            trace_modules_along_ray(spec, bones, burst_world, dir, clipped)
        } else {
            Vec::new()
        };
        let end_dist = if let Some(first_mod) = hits.first() {
            out.hit_any_module = true;
            touched_modules.insert(first_mod.module_index);
            let res =
                apply_module_damage(damage, first_mod.module_index, frag_dmg, shell, false, rng);
            if res.blowout {
                out.blowout = true;
                if let Some(door_id) = res.vented_blast_door {
                    out.vented_blast_doors.push(door_id);
                }
            }
            if res.catastrophic {
                out.catastrophic = true;
                out.blast_damage += res.blast_damage;
            }
            first_mod.t_enter.max(0.05).min(clipped)
        } else {
            clipped.min(1.6)
        };
        let end_world = burst_world + dir.as_dvec3() * f64::from(end_dist);
        spall_rays.push(SpallRay {
            origin: burst_local,
            end: bones.world_to_hull_local(end_world),
        });
    }
    out
}

/// Returns the nearest unobstructed non-standoff thin armor plate (`<= 48 mm` base RHA, not
/// behind an intact blowout blast door) within heavy HE blast reach of `det_world`.
fn find_adjacent_thin_overpressure_plate(
    spec: &VehicleSpec,
    damage: &VehicleDamageState,
    bones: &BoneWorldTransforms,
    det_world: DVec3,
    hit_normal: Vec3,
    shell: &ShellDef,
) -> Option<usize> {
    if !is_he_warhead(shell.kind) || shell.explosive_mass_kg < 2.0 {
        return None;
    }
    let (reach_m, base_ce_max) = if shell.explosive_mass_kg >= 30.0 {
        (2.4_f32, 65.0_f32)
    } else {
        (
            (0.45 + shell.explosive_mass_kg * 0.10).clamp(0.55, 0.85),
            48.0_f32,
        )
    };
    let det_rel = (det_world - bones.chassis_pos()).as_vec3();
    let probe_rel = det_rel + hit_normal.normalize_or_zero() * 0.08;

    let mut best: Option<(usize, f32)> = None;
    for (plate_idx, plate) in spec.armor_plates.iter().enumerate() {
        if plate.blast_door || matches!(plate.material, ArmorMaterial::Era | ArmorMaterial::Spaced)
        {
            continue;
        }
        let base_ce = plate.thickness_mm.max(0.0) * plate.ce_mult.max(0.1);
        if base_ce > base_ce_max {
            continue;
        }
        let isolated_bustle = spec.modules.iter().any(|m| {
            m.kind == ModuleKind::AmmoRack
                && m.blowout_panel
                && m.parent_bone == plate.parent_bone
                && m.blast_door_id
                    .as_deref()
                    .is_some_and(|door_id| damage.is_blast_door_intact(door_id))
        });
        if isolated_bustle {
            continue;
        }
        let Some(bone_rel) = bones.relative_bone(&plate.parent_bone) else {
            continue;
        };
        let Some(closest_rel) = closest_point_on_obb(
            bone_rel,
            plate.center,
            plate.half_extents,
            plate.local_rotation_quat(),
            probe_rel,
        ) else {
            continue;
        };
        let delta = closest_rel - probe_rel;
        let dist = delta.length();
        if !dist.is_finite() || dist > reach_m {
            continue;
        }
        // Thick composite armor (e.g. front turret cheeks) blocks blast LOS to the turret roof.
        if dist > 0.06 {
            let dir = delta / dist;
            let clear = nearest_armor_hit_dist(spec, bones, probe_rel, dir, dist, Some(plate_idx));
            if clear + 0.06 < dist {
                continue;
            }
        }
        if best.is_none_or(|(_, bd)| dist < bd) {
            best = Some((plate_idx, dist));
        }
    }
    best.map(|(idx, _)| idx)
}

/// Applies realistic blast splash to exposed exterior modules (`CannonBarrel`, `Optics`,
/// `WheelTire`, `StabilizerJack`, `RocketPod`, tracks) on non-ricochet HE/HEAT detonations.
fn apply_he_exterior_module_splash(
    spec: &VehicleSpec,
    damage: &mut VehicleDamageState,
    bones: &BoneWorldTransforms,
    shell: &ShellDef,
    det_world: DVec3,
    rng: &mut u64,
    touched_modules: &mut BTreeSet<usize>,
) -> ModuleApplyOutcome {
    let mut out = ModuleApplyOutcome::default();
    if !(shell.kind == ShellKind::Heat || is_he_warhead(shell.kind))
        || shell.explosive_mass_kg < 1.0
    {
        return out;
    }
    let blast_r = if shell.explosive_mass_kg >= 30.0 {
        4.5_f32
    } else {
        (0.75 + shell.explosive_mass_kg * 0.30).clamp(0.9, 1.85)
    };
    let det_rel = (det_world - bones.chassis_pos()).as_vec3();
    if shell.explosive_mass_kg >= 30.0 {
        for plate in &spec.armor_plates {
            if plate.material != ArmorMaterial::Era || damage.era_charges(&plate.id) == 0 {
                continue;
            }
            let Some(bone_rel) = bones.relative_bone(&plate.parent_bone) else {
                continue;
            };
            let Some(closest_rel) = closest_point_on_obb(
                bone_rel,
                plate.center,
                plate.half_extents,
                plate.local_rotation_quat(),
                det_rel,
            ) else {
                continue;
            };
            if (closest_rel - det_rel).length() <= blast_r
                && let Some(charges) = damage.plate_era_charges.get_mut(&plate.id)
            {
                *charges = 0;
            }
        }
    }
    for (idx, module_def) in spec.modules.iter().enumerate() {
        if !(matches!(
            module_def.kind,
            ModuleKind::CannonBarrel
                | ModuleKind::Optics
                | ModuleKind::WheelTire
                | ModuleKind::StabilizerJack
                | ModuleKind::RocketPod
        ) || is_track_module(&module_def.id))
        {
            continue;
        }
        let Some(bone_rel) = bones.relative_bone(&module_def.parent_bone) else {
            continue;
        };
        let Some(closest_rel) = closest_point_on_obb(
            bone_rel,
            module_def.center,
            module_def.half_extents,
            module_def.local_rotation_quat(),
            det_rel,
        ) else {
            continue;
        };
        let dist = (closest_rel - det_rel).length();
        if !dist.is_finite() || dist > blast_r {
            continue;
        }
        let falloff = (1.0 - dist / blast_r).clamp(0.12, 1.0);
        let dmg = falloff * (45.0 + shell.explosive_mass_kg * 42.0);
        touched_modules.insert(idx);
        let res = apply_module_damage(damage, idx, dmg, shell, false, rng);
        if res.catastrophic {
            out.catastrophic = true;
            out.blast_damage += res.blast_damage;
        }
    }
    out
}

fn closest_point_on_obb(
    bone_rel: glam::Mat4,
    center: [f32; 3],
    half_extents: [f32; 3],
    local_rot: glam::Quat,
    point_rel: Vec3,
) -> Option<Vec3> {
    let mat = bone_rel
        * glam::Mat4::from_translation(Vec3::from_array(center))
        * glam::Mat4::from_quat(local_rot);
    if !mat.is_finite() || mat.determinant().abs() < 1e-12 {
        return None;
    }
    let local = mat.inverse().transform_point3(point_rel);
    let clamped = Vec3::new(
        local.x.clamp(-half_extents[0], half_extents[0]),
        local.y.clamp(-half_extents[1], half_extents[1]),
        local.z.clamp(-half_extents[2], half_extents[2]),
    );
    let world_rel = mat.transform_point3(clamped);
    world_rel.is_finite().then_some(world_rel)
}

fn apply_he_overpressure(
    spec: &VehicleSpec,
    damage: &mut VehicleDamageState,
    bones: &BoneWorldTransforms,
    shell: &ShellDef,
    struck_plate_idx: usize,
    det_world: DVec3,
    touched_modules: &mut BTreeSet<usize>,
) -> bool {
    if !is_he_warhead(shell.kind) {
        return false;
    }
    // An HE detonation inside a blowout-isolated bustle compartment whose blast door is intact
    // vents outward rather than overpressuring the crew compartment.
    if let Some(plate) = spec.armor_plates.get(struck_plate_idx) {
        let isolated_blowout_compartment = spec.modules.iter().any(|m| {
            m.kind == ModuleKind::AmmoRack
                && m.blowout_panel
                && m.parent_bone == plate.parent_bone
                && m.blast_door_id
                    .as_deref()
                    .is_some_and(|door_id| damage.is_blast_door_intact(door_id))
        });
        if isolated_blowout_compartment {
            return false;
        }
    }

    let det_rel = (det_world - bones.chassis_pos()).as_vec3();
    let mut hit_any_crew = false;
    for (idx, module_def) in spec.modules.iter().enumerate() {
        if !module_def.kind.is_crew() {
            continue;
        }
        let Some(m) = damage.modules.get(idx) else {
            continue;
        };
        if m.destroyed || m.hp <= 0.0 {
            continue;
        }
        let Some(bone_rel) = bones.relative_bone(&module_def.parent_bone) else {
            continue;
        };
        let crew_rel = bone_rel.transform_point3(Vec3::from_array(module_def.center));
        let delta = crew_rel - det_rel;
        let dist = delta.length();
        if dist > 4.2 {
            continue;
        }
        let blocked_by_blast_door = if dist > 1e-3 {
            let dir = delta / dist;
            spec.armor_plates.iter().any(|plate| {
                plate.blast_door
                    && damage.is_blast_door_intact(&plate.id)
                    && bones
                        .relative_bone(&plate.parent_bone)
                        .and_then(|b| {
                            trace_obb(
                                b,
                                plate.center,
                                plate.half_extents,
                                plate.local_rotation_quat(),
                                det_rel,
                                dir,
                                0.0,
                            )
                        })
                        .is_some_and(|obb| obb.t_enter < dist)
            })
        } else {
            false
        };
        if !blocked_by_blast_door {
            if let Some(crew) = damage.modules.get_mut(idx) {
                crew.hp = 0.0;
                crew.destroyed = true;
            }
            touched_modules.insert(idx);
            hit_any_crew = true;
        }
    }
    hit_any_crew
}

fn module_pen_absorption(module: Option<&ModuleRuntimeState>) -> f32 {
    let Some(m) = module else {
        return 0.0;
    };
    if is_track_module(&m.id) {
        return 18.0;
    }
    match m.kind {
        ModuleKind::Engine | ModuleKind::Transmission | ModuleKind::Breech => 55.0,
        ModuleKind::TurretRing | ModuleKind::TurretDrive => 25.0,
        _ => 12.0,
    }
}

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn next_unit_f32(state: &mut u64) -> f32 {
    let bits = (splitmix64(state) >> 40) as u32;
    bits as f32 / ((1_u32 << 24) as f32)
}
