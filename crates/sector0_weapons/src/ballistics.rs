use glam::DVec3;
use sector0_ballistics::projectile::{ProjectileState, step_projectile};
use sector0_medical::armor_hook::BallisticHitInput;
use sector0_medical::damage::DamageCause;
use sector0_medical::zones::BodyZone;
use serde::{Deserialize, Serialize};

use crate::spec::{AmmoDef, MaterialBallisticsDef};

/// Hard bounce limit preventing infinite ricochet loops in narrow voxel corners.
pub const MAX_RICOCHET_BOUNCES: u8 = 2;

const MIN_EXIT_SPEED_MPS: f64 = 15.0;

/// Canonical 8-class voxel material ballistics classification (Spec §4.2).
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum VoxelMaterialClass {
    Glass = 0,
    Foliage = 1,
    Wood = 2,
    DirtSand = 3,
    BrickPlaster = 4,
    StoneConcrete = 5,
    MetalArmor = 6,
    Water = 7,
}

impl VoxelMaterialClass {
    pub const fn wire_tag(self) -> u8 {
        self as u8
    }

    pub const fn from_wire_tag(tag: u8) -> Option<Self> {
        match tag {
            0 => Some(Self::Glass),
            1 => Some(Self::Foliage),
            2 => Some(Self::Wood),
            3 => Some(Self::DirtSand),
            4 => Some(Self::BrickPlaster),
            5 => Some(Self::StoneConcrete),
            6 => Some(Self::MetalArmor),
            7 => Some(Self::Water),
            _ => None,
        }
    }

    /// Canonical Spec §4.2 material penetration and ricochet table.
    pub const fn ballistic_props(self) -> MaterialBallisticsDef {
        match self {
            Self::Glass => MaterialBallisticsDef {
                material: Self::Glass,
                max_ricochet_deg: 0.0,
                ricochet_base_chance: 0.0,
                pen_cost_per_m: 4.0,
                vel_loss_per_m: 0.08,
                breaks_on_hit: true,
            },
            Self::Foliage => MaterialBallisticsDef {
                material: Self::Foliage,
                max_ricochet_deg: 0.0,
                ricochet_base_chance: 0.0,
                pen_cost_per_m: 0.0,
                vel_loss_per_m: 0.015,
                breaks_on_hit: false,
            },
            Self::Wood => MaterialBallisticsDef {
                material: Self::Wood,
                max_ricochet_deg: 10.0,
                ricochet_base_chance: 0.25,
                pen_cost_per_m: 24.0,
                vel_loss_per_m: 0.38,
                breaks_on_hit: false,
            },
            Self::DirtSand => MaterialBallisticsDef {
                material: Self::DirtSand,
                max_ricochet_deg: 8.0,
                ricochet_base_chance: 0.15,
                pen_cost_per_m: 42.0,
                vel_loss_per_m: 0.65,
                breaks_on_hit: false,
            },
            Self::BrickPlaster => MaterialBallisticsDef {
                material: Self::BrickPlaster,
                max_ricochet_deg: 16.0,
                ricochet_base_chance: 0.55,
                pen_cost_per_m: 58.0,
                vel_loss_per_m: 0.78,
                breaks_on_hit: false,
            },
            Self::StoneConcrete => MaterialBallisticsDef {
                material: Self::StoneConcrete,
                max_ricochet_deg: 20.0,
                ricochet_base_chance: 0.75,
                pen_cost_per_m: 85.0,
                vel_loss_per_m: 0.95,
                breaks_on_hit: false,
            },
            Self::MetalArmor => MaterialBallisticsDef {
                material: Self::MetalArmor,
                max_ricochet_deg: 28.0,
                ricochet_base_chance: 0.88,
                pen_cost_per_m: 120.0,
                vel_loss_per_m: 1.0,
                breaks_on_hit: false,
            },
            Self::Water => MaterialBallisticsDef {
                material: Self::Water,
                max_ricochet_deg: 12.0,
                ricochet_base_chance: 0.60,
                pen_cost_per_m: 30.0,
                vel_loss_per_m: 0.85,
                breaks_on_hit: false,
            },
        }
    }
}

/// Active small-arms bullet state wrapping `sector0_ballistics::ProjectileState`.
#[derive(Debug, Clone, PartialEq)]
pub struct BulletFlightState {
    pub proj: ProjectileState,
    pub ammo_id: u8,
    pub initial_speed_mps: f32,
    pub bounces_used: u8,
    pub traveled_m: f32,
    pub damage_mult: f32,
    pub pen_mult: f32,
    pub bleed_mult: f32,
}

impl BulletFlightState {
    /// Spawns a live bullet from `origin` along `dir` with velocity scaled by `vel_mult`.
    pub fn spawn(origin: DVec3, dir: DVec3, ammo: &AmmoDef, vel_mult: f32) -> Self {
        let valid_inputs = origin.is_finite()
            && dir.is_finite()
            && dir.length_squared() > 1e-12
            && ammo.muzzle_velocity_mps.is_finite()
            && ammo.muzzle_velocity_mps > 0.0
            && vel_mult.is_finite()
            && vel_mult > 0.0;

        if !valid_inputs {
            let safe_origin = if origin.is_finite() {
                origin
            } else {
                DVec3::ZERO
            };
            let mut dead = ProjectileState::new(safe_origin, DVec3::ZERO, 0.0);
            dead.alive = false;
            return Self {
                proj: dead,
                ammo_id: ammo.ammo_id,
                initial_speed_mps: 0.0,
                bounces_used: 0,
                traveled_m: 0.0,
                damage_mult: 1.0,
                pen_mult: 1.0,
                bleed_mult: 1.0,
            };
        }

        let initial_speed = ammo.muzzle_velocity_mps * vel_mult;
        let vel = dir.normalize() * f64::from(initial_speed);
        Self {
            proj: ProjectileState::new(origin, vel, ammo.drag_coeff),
            ammo_id: ammo.ammo_id,
            initial_speed_mps: initial_speed,
            bounces_used: 0,
            traveled_m: 0.0,
            damage_mult: 1.0,
            pen_mult: 1.0,
            bleed_mult: 1.0,
        }
    }

    /// Advances external flight ballistics by `dt` seconds and returns `(prev_pos, new_pos)`.
    pub fn step(&mut self, dt: f32) -> (DVec3, DVec3) {
        if !self.proj.alive || !dt.is_finite() || dt <= 0.0 {
            return (self.proj.prev_pos, self.proj.pos);
        }
        step_projectile(&mut self.proj, dt);
        let seg_len = (self.proj.pos - self.proj.prev_pos).length();
        if seg_len.is_finite() {
            self.traveled_m += seg_len as f32;
        }
        (self.proj.prev_pos, self.proj.pos)
    }

    pub fn current_speed_mps(&self) -> f32 {
        if self.proj.vel.is_finite() {
            self.proj.vel.length() as f32
        } else {
            0.0
        }
    }
}

/// Velocity-scaled terminal flesh damage and armor penetration.
/// Multi-pellet spherical buckshot decays steeply with kinetic energy (`k_v^1.85` / `k_v^2.0`),
/// while single spitzer/slug rounds keep the standard ballistic curve (`k_v^1.15` / `k_v^1.35`).
pub fn effective_terminal_stats(ammo: &AmmoDef, current_speed_mps: f32) -> (f32, f32) {
    if !current_speed_mps.is_finite()
        || current_speed_mps <= 0.0
        || !ammo.muzzle_velocity_mps.is_finite()
        || ammo.muzzle_velocity_mps <= 0.0
        || !ammo.flesh_damage.is_finite()
        || !ammo.pen_power.is_finite()
    {
        return (0.0, 0.0);
    }
    let k_v = (current_speed_mps / ammo.muzzle_velocity_mps).clamp(0.0, 1.5);
    let (dmg_exp, pen_exp) = if ammo.pellet_count > 1 {
        (1.85, 2.00)
    } else {
        (1.15, 1.35)
    };
    let dmg = ammo.flesh_damage.max(0.0) * k_v.powf(dmg_exp);
    let pen = ammo.pen_power.max(0.0) * k_v.powf(pen_exp);
    (dmg, pen)
}

/// Scales shotgun pattern cone by barrel length (longer barrels tighten the shot column).
pub fn shotgun_barrel_spread_mult(base_barrel_len_m: f32) -> f32 {
    if !base_barrel_len_m.is_finite() || base_barrel_len_m <= 0.0 {
        return 1.0;
    }
    (0.82 / base_barrel_len_m.clamp(0.55, 1.15))
        .powf(0.95)
        .clamp(0.82, 1.25)
}

/// Samples a deterministic stratified buckshot pattern around `center_dir`.
/// Pellet 0 stays in the inner core while outer pellets fill golden-angle sectors with jitter so
/// every blast produces an authentic, even shotgun spread instead of clumping on one side.
pub fn sample_pellet_directions(
    center_dir: DVec3,
    pellet_count: u8,
    spread_half_deg: f32,
    seed: u64,
) -> Vec<DVec3> {
    let dir = if center_dir.is_finite() && center_dir.length_squared() > 1e-12 {
        center_dir.normalize()
    } else {
        DVec3::NEG_Z
    };
    let count = pellet_count.clamp(1, 32) as usize;
    if count == 1 || !spread_half_deg.is_finite() || spread_half_deg <= 0.0 {
        return vec![dir];
    }

    let ref_up = if dir.y.abs() < 0.9 {
        DVec3::Y
    } else {
        DVec3::X
    };
    let basis_u = dir.cross(ref_up).normalize_or_zero();
    let basis_v = basis_u.cross(dir).normalize_or_zero();
    let max_rad = f64::from(spread_half_deg.clamp(0.0, 25.0).to_radians());

    let mut state = seed ^ 0xA076_1D64_78BD_642F;
    let mut next_u01 = || -> f64 {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        ((z >> 11) as f64) * (1.0 / ((1u64 << 53) as f64))
    };

    let base_phi = next_u01() * std::f64::consts::TAU;
    let outer_n = (count - 1).max(1) as f64;
    let mut dirs = Vec::with_capacity(count);
    for i in 0..count {
        let u_r = next_u01();
        let u_a = next_u01();
        let (r_norm, phi) = if i == 0 {
            // Inner core pellet stays near center of aim.
            (0.36 * u_r.sqrt(), u_a * std::f64::consts::TAU)
        } else {
            let sector = (i - 1) as f64;
            let sector_step = std::f64::consts::TAU / outer_n;
            let phi = base_phi + (sector + 0.18 + 0.64 * u_a) * sector_step;
            let r_norm = (0.34 * 0.34 + (1.0 - 0.34 * 0.34) * u_r).sqrt();
            (r_norm, phi)
        };
        let theta = r_norm * max_rad;
        let offset = theta.tan();
        let out = (dir + (basis_u * phi.cos() + basis_v * phi.sin()) * offset).normalize_or_zero();
        dirs.push(if out.is_finite() && out.length_squared() > 1e-12 {
            out
        } else {
            dir
        });
    }
    dirs
}

/// Outcome of resolving a bullet hit against a voxel surface or solid chord.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MaterialImpactOutcome {
    Stopped,
    Ricochet {
        new_vel: DVec3,
        damage_mult: f32,
        pen_mult: f32,
        bleed_mult: f32,
    },
    Penetrated {
        exit_vel: DVec3,
        remaining_pen: f32,
        break_block: bool,
    },
}

/// Evaluates ricochet vs penetration vs stop for a bullet hitting a voxel material.
///
/// Enforces `MAX_RICOCHET_BOUNCES = 2`, exact Spec §4.2 material constants, and finite outputs.
pub fn resolve_voxel_impact(
    bullet: &mut BulletFlightState,
    ammo: &AmmoDef,
    material: VoxelMaterialClass,
    normal: DVec3,
    chord_m: f32,
    rng_u01: f32,
    rng_cone_xy: [f32; 2],
) -> MaterialImpactOutcome {
    let inputs_ok = bullet.proj.alive
        && bullet.proj.vel.is_finite()
        && normal.is_finite()
        && chord_m.is_finite()
        && chord_m >= 0.0
        && rng_u01.is_finite()
        && rng_cone_xy[0].is_finite()
        && rng_cone_xy[1].is_finite()
        && bullet.damage_mult.is_finite()
        && bullet.pen_mult.is_finite()
        && bullet.bleed_mult.is_finite()
        && ammo.muzzle_velocity_mps.is_finite()
        && ammo.muzzle_velocity_mps > 0.0
        && ammo.ricochet_mult.is_finite()
        && ammo.pen_power.is_finite();

    if !inputs_ok {
        return stop_bullet(bullet);
    }

    let speed = bullet.proj.vel.length();
    let n_len = normal.length();
    if !speed.is_finite() || speed <= 1e-3 || !n_len.is_finite() || n_len <= 1e-6 {
        return stop_bullet(bullet);
    }

    // Foliage is always freely shootable/penetrable, even after prior ricochets.
    if material == VoxelMaterialClass::Foliage {
        let d_hat = bullet.proj.vel / speed;
        let vel_loss = f64::from((0.015 * chord_m).clamp(0.0, 0.08));
        let exit_speed = (speed * (1.0 - vel_loss)).max(MIN_EXIT_SPEED_MPS);
        let exit_dir = deflect_in_cone(d_hat, 0.15, rng_cone_xy);
        let exit_vel = exit_dir * exit_speed;
        if !exit_vel.is_finite() {
            return stop_bullet(bullet);
        }
        bullet.proj.vel = exit_vel;
        let (_cur_dmg, base_pen) = effective_terminal_stats(ammo, exit_speed as f32);
        return MaterialImpactOutcome::Penetrated {
            exit_vel,
            remaining_pen: (base_pen * bullet.pen_mult.max(0.0)).max(0.1),
            break_block: false,
        };
    }

    // Hard cap: after 2 ricochets the deformed bullet always fragments on the next impact.
    if bullet.bounces_used >= MAX_RICOCHET_BOUNCES {
        return stop_bullet(bullet);
    }

    let d_hat = bullet.proj.vel / speed;
    let mut n_hat = normal / n_len;
    if d_hat.dot(n_hat) > 0.0 {
        n_hat = -n_hat;
    }

    let props = material.ballistic_props();
    let dot_dn = d_hat.dot(n_hat);
    let alpha_deg = dot_dn.abs().clamp(0.0, 1.0).asin().to_degrees() as f32;

    if props.max_ricochet_deg > 0.0 && alpha_deg <= props.max_ricochet_deg {
        let angle_ratio = (alpha_deg / props.max_ricochet_deg).clamp(0.0, 1.0);
        let p_ric = (props.ricochet_base_chance
            * (1.0 - angle_ratio).powf(0.75)
            * ammo.ricochet_mult.max(0.0))
        .clamp(0.0, 1.0);
        let u = rng_u01.clamp(0.0, 1.0);
        if u < p_ric {
            let r0 = d_hat - n_hat * (2.0 * dot_dn);
            let tangent_raw = r0 - n_hat * r0.dot(n_hat);
            let tangent = if tangent_raw.length_squared() > 1e-12 {
                tangent_raw.normalize()
            } else {
                r0.normalize()
            };
            let flattened = (r0 * 0.85 + tangent * 0.15).normalize_or_zero();
            let base_dir = if flattened.length_squared() > 1e-12 {
                flattened
            } else {
                n_hat
            };

            let cone_deg = 3.5 + 4.0 * angle_ratio;
            let mut bounced_dir = deflect_in_cone(base_dir, cone_deg, rng_cone_xy);
            let out_dot = bounced_dir.dot(n_hat);
            if out_dot < 0.02 {
                bounced_dir = (bounced_dir + n_hat * (0.02 - out_dot)).normalize_or_zero();
            }
            if !bounced_dir.is_finite() || bounced_dir.length_squared() <= 1e-12 {
                return stop_bullet(bullet);
            }

            let speed_retention = 0.72 - 0.14 * f64::from(angle_ratio);
            let new_vel = bounced_dir * (speed * speed_retention);
            if !new_vel.is_finite() {
                return stop_bullet(bullet);
            }

            bullet.proj.vel = new_vel;
            bullet.bounces_used = bullet.bounces_used.saturating_add(1);
            bullet.damage_mult *= 0.65;
            bullet.pen_mult *= 0.45;
            bullet.bleed_mult *= 1.25;

            return MaterialImpactOutcome::Ricochet {
                new_vel,
                damage_mult: bullet.damage_mult,
                pen_mult: bullet.pen_mult,
                bleed_mult: bullet.bleed_mult,
            };
        }
    }

    let (_cur_dmg, base_pen) = effective_terminal_stats(ammo, speed as f32);
    let cur_pen = base_pen * bullet.pen_mult.max(0.0);
    let pen_cost = props.pen_cost_per_m * chord_m;
    if cur_pen <= pen_cost {
        return stop_bullet(bullet);
    }

    // Breaking a brittle pane (Glass) pays at least 1 pane's shatter velocity loss (~8%).
    let loss_chord = if props.breaks_on_hit {
        chord_m.max(1.0)
    } else {
        chord_m
    };
    let vel_loss = f64::from((props.vel_loss_per_m * loss_chord).clamp(0.0, 1.0));
    let exit_speed = speed * (1.0 - vel_loss);
    let remaining_pen = (cur_pen - pen_cost).max(0.0);
    if !exit_speed.is_finite() || exit_speed < MIN_EXIT_SPEED_MPS || remaining_pen <= 0.0 {
        return stop_bullet(bullet);
    }

    let deflect_deg = match material {
        VoxelMaterialClass::Glass => 0.0,
        VoxelMaterialClass::Foliage => 0.4,
        _ => 1.5,
    };
    let exit_dir = if deflect_deg > 0.0 {
        deflect_in_cone(d_hat, deflect_deg, rng_cone_xy)
    } else {
        d_hat
    };
    let exit_vel = exit_dir * exit_speed;
    if !exit_vel.is_finite() {
        return stop_bullet(bullet);
    }

    bullet.proj.vel = exit_vel;
    let (_new_dmg, new_base_pen) = effective_terminal_stats(ammo, exit_speed as f32);
    if new_base_pen > 1e-4 {
        bullet.pen_mult = (remaining_pen / new_base_pen).clamp(0.0, bullet.pen_mult.max(0.0));
    } else {
        bullet.pen_mult = 0.0;
    }

    MaterialImpactOutcome::Penetrated {
        exit_vel,
        remaining_pen,
        break_block: props.breaks_on_hit,
    }
}

/// Converts a live bullet impact into a `sector0_medical::armor_hook::BallisticHitInput`.
pub fn to_medical_hit_input(
    bullet: &BulletFlightState,
    ammo: &AmmoDef,
    zone: BodyZone,
    surface_side: u8,
    u: f32,
    v: f32,
) -> BallisticHitInput {
    let speed = bullet.current_speed_mps();
    let (base_dmg, base_pen) = effective_terminal_stats(ammo, speed);
    let dmg_mult = if bullet.damage_mult.is_finite() {
        bullet.damage_mult.max(0.0)
    } else {
        0.0
    };
    let pen_mult = if bullet.pen_mult.is_finite() {
        bullet.pen_mult.max(0.0)
    } else {
        0.0
    };
    let bleed_mult = if bullet.bleed_mult.is_finite() {
        bullet.bleed_mult.max(0.0)
    } else {
        0.0
    };
    let k_v = if ammo.muzzle_velocity_mps.is_finite() && ammo.muzzle_velocity_mps > 0.0 {
        (speed / ammo.muzzle_velocity_mps).clamp(0.0, 1.5)
    } else {
        0.0
    };
    let armor_exp = if ammo.pellet_count > 1 { 1.85 } else { 1.25 };
    let armor_damage = (ammo.armor_damage.max(0.0) * k_v.powf(armor_exp) * pen_mult).max(0.0);

    BallisticHitInput {
        zone,
        surface_side: surface_side.min(3),
        surface_u: if u.is_finite() {
            u.clamp(0.15, 0.85)
        } else {
            0.5
        },
        surface_v: if v.is_finite() {
            v.clamp(0.15, 0.85)
        } else {
            0.5
        },
        caliber_mm: ammo.projectile_caliber_mm(),
        pen_power: (base_pen * pen_mult).max(0.0),
        flesh_damage: (base_dmg * dmg_mult).max(0.0),
        armor_damage,
        bleed_chance: (ammo.bleed_chance.max(0.0) * bleed_mult).clamp(0.0, 1.0),
        fracture_chance: (ammo.fracture_chance.max(0.0) * dmg_mult).clamp(0.0, 1.0),
        cause: DamageCause::Ballistic,
    }
}

fn stop_bullet(bullet: &mut BulletFlightState) -> MaterialImpactOutcome {
    bullet.proj.alive = false;
    bullet.proj.vel = DVec3::ZERO;
    MaterialImpactOutcome::Stopped
}

fn deflect_in_cone(dir: DVec3, max_deg: f32, rng_cone_xy: [f32; 2]) -> DVec3 {
    let ref_up = if dir.y.abs() < 0.9 {
        DVec3::Y
    } else {
        DVec3::X
    };
    let basis_u = dir.cross(ref_up).normalize_or_zero();
    let basis_v = basis_u.cross(dir).normalize_or_zero();
    let max_rad = f64::from(max_deg.to_radians());
    let cx = f64::from(rng_cone_xy[0].clamp(-1.0, 1.0));
    let cy = f64::from(rng_cone_xy[1].clamp(-1.0, 1.0));
    let tan_u = (cx * max_rad).tan();
    let tan_v = (cy * max_rad).tan();
    let out = (dir + basis_u * tan_u + basis_v * tan_v).normalize_or_zero();
    if out.length_squared() > 1e-12 && out.is_finite() {
        out
    } else {
        dir
    }
}
