//! Pure server-authoritative voxel geometry validator for Sector-0 3-move parkour:
//! 1. **1-block close mantle (`Mantle1B`)**: solid 1-block ledge within `<= 0.65 m` of AABB front,
//!    2 blocks of air above ledge, solid/blocked behind (otherwise vaults).
//! 2. **1-block vault (`Vault1B`)**: standalone 1-block obstacle within `<= 0.72 m`, 2 blocks of air
//!    above AND 3 blocks of air directly behind on far side.
//! 3. **2-block wall climb (`Climb2B`)**: solid 2-block wall within `<= 0.78 m` facing within `<= 42 deg`,
//!    ledge top `0.25..1.65 m` above feet (rejects 3-block walls strictly!), 2 blocks of air above ledge.

use sector0_protocol::{
    BODY_ACTION_CLIMB_2B, BODY_ACTION_MANTLE_1B, BODY_ACTION_VAULT_1B, MOVEMENT_EVENT_CLIMB_2B,
    MOVEMENT_EVENT_MANTLE_1B, MOVEMENT_EVENT_VAULT_1B,
};

use crate::weapon_plugin::SmallArmsVoxelQuery;

pub const PLAYER_HALF_WIDTH_M: f64 = 0.30;
pub const MANTLE_MAX_DIST_M: f64 = 0.65;
pub const VAULT_MAX_DIST_M: f64 = 0.72;
pub const CLIMB_2B_MAX_DIST_M: f64 = 0.78;
pub const CLIMB_2B_MIN_LEDGE_ABOVE_FEET_M: f64 = 0.25;
pub const CLIMB_2B_MAX_LEDGE_ABOVE_FEET_M: f64 = 1.65;
pub const CLIMB_2B_MAX_YAW_DOT: f64 = 0.743_144_8; // cos(42 deg)

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParkourMoveKind {
    Mantle1B,
    Vault1B,
    Climb2B,
}

impl ParkourMoveKind {
    pub fn from_movement_event(event_kind: u8) -> Option<Self> {
        match event_kind {
            MOVEMENT_EVENT_MANTLE_1B => Some(Self::Mantle1B),
            MOVEMENT_EVENT_VAULT_1B => Some(Self::Vault1B),
            MOVEMENT_EVENT_CLIMB_2B => Some(Self::Climb2B),
            _ => None,
        }
    }

    pub fn body_action_kind(self) -> u8 {
        match self {
            Self::Mantle1B => BODY_ACTION_MANTLE_1B,
            Self::Vault1B => BODY_ACTION_VAULT_1B,
            Self::Climb2B => BODY_ACTION_CLIMB_2B,
        }
    }

    fn animation(self) -> sector0_protocol::parkour::Move {
        use sector0_protocol::parkour::Move;
        match self {
            Self::Mantle1B => Move::Mantle1B,
            Self::Vault1B => Move::Vault1B,
            Self::Climb2B => Move::Climb2B,
        }
    }

    pub fn duration_s(self) -> f32 {
        self.animation().duration_s()
    }

    pub fn duration_with_gear_kg(self, total_gear_kg: f32) -> f32 {
        self.animation().duration_with_gear_kg(total_gear_kg)
    }

    pub fn stamina_costs(self) -> (f32, f32) {
        match self {
            Self::Mantle1B => (8.0, 6.0),
            Self::Vault1B => (11.0, 9.0),
            Self::Climb2B => (16.0, 18.0),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ValidatedParkour {
    pub kind: ParkourMoveKind,
    pub block: [i32; 3],
    pub ledge_top_y: i32,
}

fn horizontal_dist_to_block_front(px: f64, pz: f64, bx: i32, bz: i32, dir_x: f64, dir_z: f64) -> f64 {
    let min_x = f64::from(bx);
    let max_x = min_x + 1.0;
    let min_z = f64::from(bz);
    let max_z = min_z + 1.0;
    let clamped_x = px.clamp(min_x, max_x);
    let clamped_z = pz.clamp(min_z, max_z);
    let dx = clamped_x - px;
    let dz = clamped_z - pz;
    let raw = dx.hypot(dz);
    // Ensure block is genuinely ahead along look vector
    if dx * dir_x + dz * dir_z < -0.05 && raw > 0.05 {
        return f64::INFINITY;
    }
    (raw - PLAYER_HALF_WIDTH_M).max(0.0)
}

fn dominant_cardinal(dir_x: f64, dir_z: f64) -> (i32, i32) {
    if dir_x.abs() >= dir_z.abs() {
        (if dir_x >= 0.0 { 1 } else { -1 }, 0)
    } else {
        (0, if dir_z >= 0.0 { 1 } else { -1 })
    }
}

/// Server-side anti-exploit geometry validator for a requested parkour move.
/// Rejects blocked ceilings, 3-block walls, distant ledges (`> max_dist`), and off-angle 2B wall grabs.
pub fn validate_parkour_request(
    kind: ParkourMoveKind,
    px: f64,
    py: f64,
    pz: f64,
    dir_x: f64,
    dir_z: f64,
    voxel: &dyn SmallArmsVoxelQuery,
) -> Option<ValidatedParkour> {
    if !px.is_finite() || !py.is_finite() || !pz.is_finite() || !dir_x.is_finite() || !dir_z.is_finite() {
        return None;
    }
    let len = dir_x.hypot(dir_z);
    if len < 0.05 {
        return None;
    }
    let fx = dir_x / len;
    let fz = dir_z / len;
    let (step_x, step_z) = dominant_cardinal(fx, fz);
    let self_bx = px.floor() as i32;
    let self_bz = pz.floor() as i32;

    match kind {
        ParkourMoveKind::Mantle1B | ParkourMoveKind::Vault1B => {
            let max_dist = if kind == ParkourMoveKind::Vault1B {
                VAULT_MAX_DIST_M
            } else {
                MANTLE_MAX_DIST_M
            };
            let base_y = (py + 0.05).floor() as i32;
            // Ceiling check above player's own column before rising
            if voxel.is_solid_collider([self_bx, base_y + 2, self_bz]) {
                return None;
            }
            for step in 0..8 {
                let d = 0.34 + f64::from(step) * 0.11;
                let bx = (px + fx * d).floor() as i32;
                let bz = (pz + fz * d).floor() as i32;
                if bx == self_bx && bz == self_bz {
                    continue;
                }
                if !voxel.is_solid_collider([bx, base_y, bz]) {
                    continue;
                }
                // Server tolerance +0.18 m for network latency while blocking distant exploits
                let front_dist = horizontal_dist_to_block_front(px, pz, bx, bz, fx, fz);
                if front_dist > max_dist + 0.18 {
                    return None;
                }
                if voxel.is_solid_collider([bx, base_y + 1, bz])
                    || voxel.is_solid_collider([bx, base_y + 2, bz])
                {
                    return None;
                }
                if kind == ParkourMoveKind::Vault1B {
                    let far_x = bx + step_x;
                    let far_z = bz + step_z;
                    if voxel.is_solid_collider([far_x, base_y, far_z])
                        || voxel.is_solid_collider([far_x, base_y + 1, far_z])
                        || voxel.is_solid_collider([far_x, base_y + 2, far_z])
                    {
                        return None;
                    }
                }
                return Some(ValidatedParkour {
                    kind,
                    block: [bx, base_y, bz],
                    ledge_top_y: base_y + 1,
                });
            }
            None
        }
        ParkourMoveKind::Climb2B => {
            for step in 0..9 {
                let d = 0.34 + f64::from(step) * 0.11;
                let bx = (px + fx * d).floor() as i32;
                let bz = (pz + fz * d).floor() as i32;
                if bx == self_bx && bz == self_bz {
                    continue;
                }
                let mut wdx = (bx - self_bx).signum();
                let mut wdz = (bz - self_bz).signum();
                if wdx != 0 && wdz != 0 {
                    if fx.abs() >= fz.abs() {
                        wdz = 0;
                    } else {
                        wdx = 0;
                    }
                }
                // Player must look toward this wall face normal within <= 42 deg
                let face_dot = fx * f64::from(wdx) + fz * f64::from(wdz);
                if face_dot < CLIMB_2B_MAX_YAW_DOT {
                    continue;
                }
                let front_dist = horizontal_dist_to_block_front(px, pz, bx, bz, fx, fz);
                if front_dist > CLIMB_2B_MAX_DIST_M + 0.20 {
                    continue;
                }
                // Candidate ledge tops within legal 2-block airborne reach [0.25, 1.65] m above feet
                // (strictly rejects 3-block walls where ledgeTop - apexY >= 1.748 m!)
                let min_top = (py + CLIMB_2B_MIN_LEDGE_ABOVE_FEET_M).ceil() as i32;
                let max_top = (py + CLIMB_2B_MAX_LEDGE_ABOVE_FEET_M + 0.10).floor() as i32;
                for ledge_top_y in min_top..=max_top {
                    let rel = f64::from(ledge_top_y) - py;
                    if !(CLIMB_2B_MIN_LEDGE_ABOVE_FEET_M - 0.10..=CLIMB_2B_MAX_LEDGE_ABOVE_FEET_M + 0.08)
                        .contains(&rel)
                    {
                        continue;
                    }
                    let top_block_y = ledge_top_y - 1;
                    let lower_block_y = ledge_top_y - 2;
                    if !voxel.is_solid_collider([bx, top_block_y, bz])
                        || !voxel.is_solid_collider([bx, lower_block_y, bz])
                    {
                        continue;
                    }
                    if voxel.is_solid_collider([bx, ledge_top_y, bz])
                        || voxel.is_solid_collider([bx, ledge_top_y + 1, bz])
                        || voxel.is_solid_collider([self_bx, ledge_top_y, self_bz])
                    {
                        continue;
                    }
                    return Some(ValidatedParkour {
                        kind: ParkourMoveKind::Climb2B,
                        block: [bx, top_block_y, bz],
                        ledge_top_y,
                    });
                }
            }
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    struct TestVoxels(HashSet<[i32; 3]>);

    impl SmallArmsVoxelQuery for TestVoxels {
        fn sample_ballistic(
            &self,
            _pos: [i32; 3],
        ) -> Option<(sector0_weapons::ballistics::VoxelMaterialClass, f32)> {
            None
        }

        fn is_solid_collider(&self, pos: [i32; 3]) -> bool {
            self.0.contains(&pos)
        }
    }

    #[test]
    fn validates_close_1b_mantle_and_rejects_distant_block_or_ceiling() {
        let mut set = HashSet::new();
        // 1-block terrace at z = -1, y = 0 with solid continuation at z = -2, y = 0
        set.insert([0, 0, -1]);
        set.insert([0, 0, -2]);
        let world = TestVoxels(set);

        // Flush at z = 0.45 (front face at z = 0.15, block face at z = 0.0 -> dist = 0.15 <= 0.65)
        let ok = validate_parkour_request(ParkourMoveKind::Mantle1B, 0.5, 0.0, 0.45, 0.0, -1.0, &world);
        assert!(ok.is_some());
        assert_eq!(ok.map(|v| v.ledge_top_y), Some(1));

        // Too far (z = 1.40 -> front dist = 1.10 > 0.65 + 0.18) -> rejected!
        assert!(
            validate_parkour_request(ParkourMoveKind::Mantle1B, 0.5, 0.0, 1.40, 0.0, -1.0, &world)
                .is_none()
        );

        // Solid ceiling above ledge blocks mantle
        let mut blocked = world.0.clone();
        blocked.insert([0, 2, -1]);
        let blocked_world = TestVoxels(blocked);
        assert!(
            validate_parkour_request(
                ParkourMoveKind::Mantle1B,
                0.5,
                0.0,
                0.45,
                0.0,
                -1.0,
                &blocked_world
            )
            .is_none()
        );
    }

    #[test]
    fn validates_standalone_1b_vault_and_rejects_backed_block() {
        let mut standalone = HashSet::new();
        standalone.insert([0, 0, -1]);
        let world_open = TestVoxels(standalone);
        let ok = validate_parkour_request(ParkourMoveKind::Vault1B, 0.5, 0.0, 0.48, 0.0, -1.0, &world_open);
        assert!(ok.is_some());

        // Solid block behind z = -2 turns standalone barrier into a terrace -> vault rejected!
        let mut backed = world_open.0.clone();
        backed.insert([0, 0, -2]);
        let world_backed = TestVoxels(backed);
        assert!(
            validate_parkour_request(ParkourMoveKind::Vault1B, 0.5, 0.0, 0.48, 0.0, -1.0, &world_backed)
                .is_none()
        );
    }

    #[test]
    fn validates_2b_wall_climb_and_rejects_3b_wall_or_off_angle() {
        let mut wall2 = HashSet::new();
        wall2.insert([0, 0, -1]);
        wall2.insert([0, 1, -1]);
        let world2 = TestVoxels(wall2);

        // Airborne mid-jump at y = 0.85 facing -Z -> ledgeTop = 2 (rel = 1.15 m in [0.25, 1.65])
        let ok = validate_parkour_request(ParkourMoveKind::Climb2B, 0.5, 0.85, 0.50, 0.0, -1.0, &world2);
        assert_eq!(ok.map(|v| v.ledge_top_y), Some(2));

        // 3-block tall wall (y = 0, 1, 2 solid -> ledgeTop = 3): even at max jump apex y = 1.25 -> rel = 1.75 > 1.65 -> rejected!
        let mut wall3 = world2.0.clone();
        wall3.insert([0, 2, -1]);
        let world3 = TestVoxels(wall3);
        assert!(
            validate_parkour_request(ParkourMoveKind::Climb2B, 0.5, 1.25, 0.50, 0.0, -1.0, &world3)
                .is_none()
        );

        // Looking 45 deg diagonal (dot = 0.707 < cos(42)=0.743) -> rejected!
        assert!(
            validate_parkour_request(ParkourMoveKind::Climb2B, 0.5, 0.85, 0.50, 0.707, -0.707, &world2)
                .is_none()
        );
    }

    #[test]
    fn parkour_durations_match_client_and_animations_exact() {
        use sector0_protocol::parkour::Move;
        for local in [Move::Mantle1B, Move::Vault1B, Move::Climb2B] {
            let server = ParkourMoveKind::from_movement_event(local.protocol_event_kind()).unwrap();
            let peer = Move::from_body_action(server.body_action_kind()).unwrap();
            assert_eq!(local, peer);
            assert_eq!(local.duration_s(), server.duration_s());
            for kg in [0., 4., 25., f32::NAN] {
                assert_eq!(
                    local.duration_with_gear_kg(kg),
                    server.duration_with_gear_kg(kg)
                );
            }
        }
    }
}
