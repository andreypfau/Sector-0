//! Motion of the shared gameplay root. Limbs and their contacts are client-side.
use super::{
    GRAVITY_MPS2, MAX_NPC_SPEED_MPS, McrsWorldVoxelQuery, NPC_DOWNED_HEIGHT_M,
    NPC_WALL_CLEARANCE_M, NpcPosture, RagdollNpc, angle_of_xz, clamp_vec3_len, finite_f32,
};
use glam::{DVec3, Vec3};
use mcrs_minecraft_volume::{BlockVolume, Unavailable};
use mcrs_voxel::{BlockPos, BlockStateId};

const FALL_DURATION_S: f32 = 0.70;
const HEART_RUN_FALL_DURATION_S: f32 = 1.72;
const MAX_GLIDE_MPS: f32 = 6.0;

impl RagdollNpc {
    pub(super) fn set_fallen_posture(&mut self, posture: NpcPosture) {
        if matches!(
            self.posture,
            NpcPosture::Standing | NpcPosture::Leaning | NpcPosture::GettingUp
        ) {
            self.anim_progress = 0.0;
            if self.vel.x.hypot(self.vel.z) > 0.2 && self.impulse.x.hypot(self.impulse.z) < 0.05 {
                self.lean_dir_rad = angle_of_xz(self.vel);
            }
        }
        self.posture = posture;
    }

    pub(super) fn step_fallen_root(
        &mut self,
        query: Option<&McrsWorldVoxelQuery<'_>>,
        probe_support: bool,
        dt: f32,
    ) -> Option<f64> {
        let duration = if self.fall.is_some_and(|f| f.stagger == Some(4)) {
            HEART_RUN_FALL_DURATION_S
        } else {
            FALL_DURATION_S
        };
        step_root_with_duration(
            &mut self.pos,
            &mut self.vel,
            &mut self.anim_progress,
            query,
            probe_support,
            dt,
            duration,
        )
    }
}

/// Both player and NPC roots use the same sweep. Never move into an unloaded
/// column or through a thin collision shape, even between two network ticks.
pub(crate) fn step_root(
    pos: &mut DVec3,
    vel: &mut Vec3,
    phase: &mut f32,
    query: Option<&McrsWorldVoxelQuery<'_>>,
    probe_support: bool,
    dt: f32,
) -> Option<f64> {
    step_root_with_duration(pos, vel, phase, query, probe_support, dt, FALL_DURATION_S)
}

fn step_root_with_duration(
    pos: &mut DVec3,
    vel: &mut Vec3,
    phase: &mut f32,
    query: Option<&McrsWorldVoxelQuery<'_>>,
    probe_support: bool,
    dt: f32,
    duration_s: f32,
) -> Option<f64> {
    let q = query?;
    if !pos.is_finite() {
        return None;
    }
    let progress = finite_f32(*phase).clamp(0.0, 1.0);
    if progress == 1.0 && *vel == Vec3::ZERO && !probe_support {
        return Some(pos.y);
    }

    *phase = (progress + dt / duration_s.max(0.1)).min(1.0);
    // A quadratic speed curve stops at the end of the fall, even over an edge.
    // Later impulses get a short, damped slide without rewinding the original event.
    let damp = if progress < 1.0 {
        ((1.0 - *phase) / (1.0 - progress)).powi(2)
    } else {
        (1.0 - 10.0 * dt).max(0.0)
    };
    let start = clamp_vec3_len(vel.with_y(0.0), MAX_GLIDE_MPS);
    let mut end = start * damp;
    if end.length_squared() < 0.05 * 0.05 {
        end = Vec3::ZERO;
    }
    let step = (start + end) * (0.5 * dt);
    *vel = end.with_y(
        (finite_f32(vel.y) - GRAVITY_MPS2 * dt).clamp(-MAX_NPC_SPEED_MPS, MAX_NPC_SPEED_MPS),
    );

    // Clip each axis independently, preserving the component along a wall.
    if sweep(q, pos, DVec3::X, f64::from(step.x)) {
        vel.x = 0.0;
    }
    if sweep(q, pos, DVec3::Z, f64::from(step.z)) {
        vel.z = 0.0;
    }
    if sweep(q, pos, DVec3::Y, f64::from(vel.y * dt)) {
        let grounded = vel.y < 0.0;
        vel.y = 0.0;
        return grounded.then_some(pos.y);
    }
    None
}

/// Sweep the low root box, without walking step-up or standing headroom probes.
/// A fast fall must still hit a slab crossed between successive tick positions.
fn sweep(q: &McrsWorldVoxelQuery<'_>, pos: &mut DVec3, axis: DVec3, distance: f64) -> bool {
    if distance == 0.0 {
        return false;
    }
    let horizontal = DVec3::new(NPC_WALL_CLEARANCE_M, 0.0, NPC_WALL_CLEARANCE_M);
    let min = *pos - horizontal;
    let max = *pos + horizontal + DVec3::Y * NPC_DOWNED_HEIGHT_M;
    let lo = min + axis * distance.min(0.0);
    let hi = max + axis * distance.max(0.0);
    let mut allowed = distance;
    let mut clip = |a: DVec3, b: DVec3| {
        const EPS: f64 = 1e-8;
        if !a.cmplt(hi - DVec3::splat(EPS)).all() || !b.cmpgt(lo + DVec3::splat(EPS)).all() {
            return;
        }
        if distance > 0.0 {
            let gap = (a - max).dot(axis);
            if gap >= -EPS {
                allowed = allowed.min(gap.max(0.0));
            }
        } else {
            let gap = (b - min).dot(axis);
            if gap <= EPS {
                allowed = allowed.max(gap.min(0.0));
            }
        }
    };
    // Include fences and other shapes extending above the block that owns them.
    for y in (lo.y.floor() as i32).saturating_sub(1)..=hi.y.floor() as i32 {
        for x in lo.x.floor() as i32..=hi.x.floor() as i32 {
            for z in lo.z.floor() as i32..=hi.z.floor() as i32 {
                if q.tick_broken.is_some_and(|set| set.contains(&[x, y, z])) {
                    continue;
                }
                let origin = DVec3::new(f64::from(x), f64::from(y), f64::from(z));
                let state_id = match q.view.block(BlockPos::new(x, y, z)) {
                    Ok(BlockStateId::AIR) | Err(Unavailable::Outside) => continue,
                    Err(Unavailable::Unloaded | Unavailable::Foreign) => {
                        clip(origin, origin + DVec3::ONE);
                        continue;
                    }
                    Ok(state) => state,
                };
                let state = q.blocks.0.state(state_id);
                for b in q.blocks.0.shape(state.collision_shape) {
                    let a = DVec3::from_array(b.min.to_array().map(f64::from));
                    let b = DVec3::from_array(b.max.to_array().map(f64::from));
                    clip(origin + a, origin + b);
                }
            }
        }
    }
    *pos += axis * allowed;
    allowed != distance
}
