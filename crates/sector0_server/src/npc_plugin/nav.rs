//! Budgeted thread-safe 3D voxel A* pathfinding with Xeon parallel budgets,
//! RAM path caching, parkour edges (`Vault1B`/`Climb2B`), hazard penalties, and door edges.

use std::cmp::Ordering as CmpOrdering;
use std::collections::{BinaryHeap, HashMap};
use std::sync::atomic::{AtomicU32, Ordering};

use bevy_ecs::prelude::Resource;
use mcrs_minecraft_volume::BlockVolume;
use mcrs_voxel::{BlockPos, BlockStateId};

use crate::destruct_plugin::{is_block_chunk_loaded, is_pos_chunk_loaded};
use crate::interact_plugin::is_openable_door_block;
use crate::parkour::ParkourMoveKind;
use crate::vehicle_plugin::McrsWorldVoxelQuery;

pub const MAX_ASTAR_EXPANSIONS_PER_TICK: u32 = 3_200;
pub const MAX_SOLVES_PER_TICK: u32 = 12;
pub const MAX_EXPANSIONS_PER_SOLVE: u32 = 384;

pub const NAV_WAYPOINT_REACH_XZ_M: f64 = 0.85;
pub const NAV_WAYPOINT_REACH_Y_M: f64 = 0.85;
pub const NAV_CACHE_GOAL_TOLERANCE_M: f64 = 2.5;
pub const NAV_PATH_TTL_MIN_S: f32 = 2.5;
pub const NAV_PATH_TTL_MAX_S: f32 = 4.0;

const MAX_NAV_COORD_M: f64 = 30_000_000.0;
const WALK_MAX_STEP_M: f64 = 0.60;
const STEP_UP_MAX_M: f64 = 1.10;
const SAFE_DROP_MAX_M: f64 = 3.0;
const VAULT_MIN_HEIGHT_M: f64 = 0.75;
const VAULT_MAX_HEIGHT_M: f64 = 1.25;
const VAULT_FENCE_MAX_HEIGHT_M: f64 = 1.55;
const CLIMB_2B_MIN_HEIGHT_M: f64 = 1.75;
const CLIMB_2B_MAX_HEIGHT_M: f64 = 2.25;
const HEIGHT_EPS_M: f64 = 1e-3;

const COST_EXTRA_OPEN_DOOR: f32 = 1.4;
const COST_EXTRA_STEP_UP_1B: f32 = 1.6;
const COST_EXTRA_DROP_PER_M: f32 = 0.8;
const COST_EXTRA_VAULT_1B: f32 = 2.2;
const COST_EXTRA_CLIMB_2B: f32 = 4.5;
const COST_EXTRA_SHALLOW_WATER: f32 = 2.5;

const PENALTY_FIRE_PATCH: f32 = 40.0;
const FIRE_MARGIN_M: f64 = 1.2;
const FIRE_MAX_VERTICAL_M: f64 = 2.5;
const PENALTY_GRENADE: f32 = 60.0;
const GRENADE_MIN_RADIUS_M: f64 = 6.5;
const PENALTY_MOVING_VEHICLE: f32 = 35.0;
const VEHICLE_SWEEP_TIME_S: f64 = 1.5;
const VEHICLE_SWEEP_HALF_WIDTH_M: f64 = 1.6;
const VEHICLE_MIN_SPEED_MPS: f64 = 0.25;
const VEHICLE_MAX_VERTICAL_M: f64 = 3.5;

const CARDINAL_DIRS: [(i32, i32); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];
const HORIZ_DIRS: [(i32, i32, f32, bool); 8] = [
    (1, 0, 1.0, false),
    (-1, 0, 1.0, false),
    (0, 1, 1.0, false),
    (0, -1, 1.0, false),
    (1, 1, std::f32::consts::SQRT_2, true),
    (1, -1, std::f32::consts::SQRT_2, true),
    (-1, 1, std::f32::consts::SQRT_2, true),
    (-1, -1, std::f32::consts::SQRT_2, true),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavEdgeKind {
    Walk,
    StepUp1B,
    Drop,
    Vault1B,
    Climb2B,
    OpenDoor,
}

#[derive(Debug, Clone, Copy)]
pub struct NavWaypoint {
    pub pos: glam::DVec3,
    pub edge: NavEdgeKind,
    pub door_voxel: Option<[i32; 3]>,
}

#[derive(Debug, Clone, Default)]
pub struct NavPath {
    pub waypoints: Vec<NavWaypoint>,
    pub cursor: usize,
    pub goal: glam::DVec3,
    pub age_s: f32,
    pub ttl_s: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct NpcActiveParkour {
    /// `NPC_AI_EXT_PARKOUR_MANTLE_1B` (1), `VAULT_1B` (2), or `CLIMB_2B` (3).
    pub kind: u8,
    pub start_pos: glam::DVec3,
    pub end_pos: glam::DVec3,
    pub elapsed_s: f32,
    pub duration_s: f32,
    pub facing_yaw_rad: f32,
    pub advance_waypoint: bool,
}

#[derive(Debug, Clone, Default)]
pub struct NpcNavState {
    pub path: Option<NavPath>,
    pub door_cooldown_s: f32,
    pub parkour_cooldown_s: f32,
    pub active_parkour: Option<NpcActiveParkour>,
}

#[derive(Debug, Clone, Default)]
pub struct NavHazardField {
    pub fire_centers: Vec<(glam::DVec3, f32)>,
    pub grenade_centers: Vec<(glam::DVec3, f32)>,
    pub moving_vehicles: Vec<(glam::DVec3, glam::Vec3)>,
}

/// Lock-free atomic budget shared by Phase 1 parallel AI workers on Xeon cores.
#[derive(Resource, Debug, Default)]
pub struct NpcNavBudget {
    pub solves_this_tick: AtomicU32,
    pub expansions_this_tick: AtomicU32,
}

impl NpcNavBudget {
    pub fn reset_tick(&self) {
        self.solves_this_tick.store(0, Ordering::Relaxed);
        self.expansions_this_tick.store(0, Ordering::Relaxed);
    }

    pub fn try_claim_solve(&self) -> bool {
        if self.expansions_this_tick.load(Ordering::Relaxed) >= MAX_ASTAR_EXPANSIONS_PER_TICK {
            return false;
        }
        let prev = self.solves_this_tick.fetch_add(1, Ordering::Relaxed);
        if prev >= MAX_SOLVES_PER_TICK {
            self.solves_this_tick.fetch_sub(1, Ordering::Relaxed);
            return false;
        }
        if self.expansions_this_tick.load(Ordering::Relaxed) >= MAX_ASTAR_EXPANSIONS_PER_TICK {
            self.solves_this_tick.fetch_sub(1, Ordering::Relaxed);
            return false;
        }
        true
    }

    pub fn record_expansions(&self, count: u32) {
        self.expansions_this_tick.fetch_add(count, Ordering::Relaxed);
    }

    #[must_use]
    pub fn remaining_expansions(&self) -> u32 {
        MAX_ASTAR_EXPANSIONS_PER_TICK
            .saturating_sub(self.expansions_this_tick.load(Ordering::Relaxed))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NavDoorState {
    None,
    /// Hand-openable wooden/copper door or fence gate; `bool` = currently open.
    Openable(bool),
    /// Redstone-only door (e.g. `iron_door`); passable only when already open (`true`).
    NonOpenableDoor(bool),
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct NavVoxelSample {
    /// Collision top offset relative to voxel floor (`> 0.0` solid, `-2.0` water, `-1.0` air/passable).
    pub top_off: f32,
    pub door: NavDoorState,
    /// True for fences / cobblestone walls whose collision box rises above `1.0 m` (`~1.5 m`).
    pub is_fence_like: bool,
    /// True for stepped blocks (stairs) whose lower tread (`<= 0.55 m`) lets bots ascend 3-block stairwells.
    pub is_stair_like: bool,
}

impl NavVoxelSample {
    const AIR: Self = Self {
        top_off: -1.0,
        door: NavDoorState::None,
        is_fence_like: false,
        is_stair_like: false,
    };

    #[inline]
    fn is_water(self) -> bool {
        self.top_off <= -1.5
    }

    #[inline]
    fn is_passable_clear(self) -> bool {
        match self.door {
            NavDoorState::Openable(true) | NavDoorState::NonOpenableDoor(true) => true,
            NavDoorState::Openable(false) | NavDoorState::NonOpenableDoor(false) => false,
            NavDoorState::None => self.top_off <= 0.0,
        }
    }

    #[inline]
    fn is_closed_openable_door(self) -> bool {
        self.door == NavDoorState::Openable(false)
    }

    #[inline]
    fn is_standable_floor(self) -> bool {
        self.door == NavDoorState::None && self.top_off > 0.0 && !self.is_fence_like
    }

    #[inline]
    fn is_solid_obstacle(self) -> bool {
        self.door == NavDoorState::None && self.top_off > 0.0
    }
}

/// Read-only voxel grid interface for pure/thread-safe 3D A* and unit-test mocks.
pub(crate) trait NavVoxelGrid {
    fn is_pos_loaded(&self, pos: glam::DVec3) -> bool;
    fn is_voxel_loaded(&self, x: i32, y: i32, z: i32) -> bool;
    fn sample_voxel(&self, x: i32, y: i32, z: i32) -> NavVoxelSample;
}

impl NavVoxelGrid for McrsWorldVoxelQuery<'_> {
    #[inline]
    fn is_pos_loaded(&self, pos: glam::DVec3) -> bool {
        is_pos_chunk_loaded(self.view, pos)
    }

    #[inline]
    fn is_voxel_loaded(&self, x: i32, y: i32, z: i32) -> bool {
        is_block_chunk_loaded(self.view, x, y, z)
    }

    fn sample_voxel(&self, x: i32, y: i32, z: i32) -> NavVoxelSample {
        if self
            .tick_broken
            .is_some_and(|set| !set.is_empty() && set.contains(&[x, y, z]))
        {
            return NavVoxelSample::AIR;
        }
        let Ok(state_id) = self.view.block(BlockPos::new(x, y, z)) else {
            return NavVoxelSample::AIR;
        };
        if state_id == BlockStateId::AIR {
            return NavVoxelSample::AIR;
        }
        if let Some(is_open) = is_openable_door_block(self.blocks, state_id) {
            return NavVoxelSample {
                top_off: if is_open { -1.0 } else { 1.0 },
                door: NavDoorState::Openable(is_open),
                is_fence_like: false,
                is_stair_like: false,
            };
        }
        let mut is_stair_name = false;
        if let Some(owner) = self.blocks.0.owner(state_id) {
            let path = owner.identifier.path();
            if path == "iron_door" {
                let is_open = owner
                    .value_of(state_id, "open")
                    .is_some_and(|v| v.renders_to("true"));
                return NavVoxelSample {
                    top_off: if is_open { -1.0 } else { 1.0 },
                    door: NavDoorState::NonOpenableDoor(is_open),
                    is_fence_like: false,
                    is_stair_like: false,
                };
            }
            if path == "water" {
                return NavVoxelSample {
                    top_off: -2.0,
                    door: NavDoorState::None,
                    is_fence_like: false,
                    is_stair_like: false,
                };
            }
            is_stair_name = path.ends_with("_stairs");
        }
        let state = self.blocks.0.state(state_id);
        let boxes = self.blocks.0.shape(state.collision_shape);
        if !boxes.is_empty() {
            let mut max_y = 0.0_f32;
            let mut has_half_step = false;
            for b in boxes {
                let by = b.max.y as f32;
                max_y = max_y.max(by);
                if by > 0.25 && by <= 0.56 {
                    has_half_step = true;
                }
            }
            if max_y > 1e-3 {
                return NavVoxelSample {
                    top_off: max_y.min(VAULT_FENCE_MAX_HEIGHT_M as f32),
                    door: NavDoorState::None,
                    is_fence_like: max_y > 1.05,
                    is_stair_like: is_stair_name || (boxes.len() >= 2 && has_half_step && max_y > 0.8),
                };
            }
        }
        NavVoxelSample::AIR
    }
}

#[derive(Clone, Copy)]
struct OpenEntry {
    f_cost: f32,
    h_cost: f32,
    node: [i32; 3],
}

impl PartialEq for OpenEntry {
    fn eq(&self, other: &Self) -> bool {
        self.f_cost.to_bits() == other.f_cost.to_bits()
            && self.h_cost.to_bits() == other.h_cost.to_bits()
            && self.node == other.node
    }
}

impl Eq for OpenEntry {}

impl Ord for OpenEntry {
    fn cmp(&self, other: &Self) -> CmpOrdering {
        other
            .f_cost
            .total_cmp(&self.f_cost)
            .then_with(|| other.h_cost.total_cmp(&self.h_cost))
            .then_with(|| other.node.cmp(&self.node))
    }
}

impl PartialOrd for OpenEntry {
    fn partial_cmp(&self, other: &Self) -> Option<CmpOrdering> {
        Some(self.cmp(other))
    }
}

#[derive(Clone, Copy)]
struct NodeRecord {
    g_cost: f32,
    parent: Option<[i32; 3]>,
    edge: NavEdgeKind,
    door_voxel: Option<[i32; 3]>,
    surface_y: f64,
    closed: bool,
}

#[inline]
fn is_valid_nav_coord(pos: glam::DVec3) -> bool {
    pos.is_finite()
        && pos.x.abs() <= MAX_NAV_COORD_M
        && pos.y.abs() <= MAX_NAV_COORD_M
        && pos.z.abs() <= MAX_NAV_COORD_M
}

#[inline]
fn heuristic(a: [i32; 3], b: [i32; 3]) -> f32 {
    let dx = (a[0] - b[0]).abs() as f32;
    let dz = (a[2] - b[2]).abs() as f32;
    let dy = (a[1] - b[1]).abs() as f32;
    let diag = dx.min(dz);
    let straight = dx.max(dz) - diag;
    straight + diag * std::f32::consts::SQRT_2 + dy * 0.5
}

#[inline]
fn voxel_center_pos(node: [i32; 3], surface_y: f64) -> glam::DVec3 {
    glam::DVec3::new(f64::from(node[0]) + 0.5, surface_y, f64::from(node[2]) + 0.5)
}

fn hazard_penalty_at(hazards: &NavHazardField, pos: glam::DVec3) -> f32 {
    let mut penalty = 0.0_f32;

    for &(center, radius_m) in &hazards.fire_centers {
        if !center.is_finite() || !radius_m.is_finite() {
            continue;
        }
        if (pos.y - center.y).abs() > FIRE_MAX_VERTICAL_M {
            continue;
        }
        let r = f64::from(radius_m.max(0.0)) + FIRE_MARGIN_M;
        let dx = pos.x - center.x;
        let dz = pos.z - center.z;
        if dx * dx + dz * dz <= r * r {
            penalty += PENALTY_FIRE_PATCH;
        }
    }

    for &(center, radius_m) in &hazards.grenade_centers {
        if !center.is_finite() {
            continue;
        }
        let r = if radius_m.is_finite() && f64::from(radius_m) > GRENADE_MIN_RADIUS_M {
            f64::from(radius_m)
        } else {
            GRENADE_MIN_RADIUS_M
        };
        if pos.distance_squared(center) <= r * r {
            penalty += PENALTY_GRENADE;
        }
    }

    for &(vpos, vvel) in &hazards.moving_vehicles {
        if !vpos.is_finite() || !vvel.is_finite() {
            continue;
        }
        if (pos.y - vpos.y).abs() > VEHICLE_MAX_VERTICAL_M {
            continue;
        }
        let vx = f64::from(vvel.x);
        let vz = f64::from(vvel.z);
        if vx * vx + vz * vz < VEHICLE_MIN_SPEED_MPS * VEHICLE_MIN_SPEED_MPS {
            continue;
        }
        let abx = vx * VEHICLE_SWEEP_TIME_S;
        let abz = vz * VEHICLE_SWEEP_TIME_S;
        let len2 = abx * abx + abz * abz;
        let t = if len2 > 1e-8 {
            (((pos.x - vpos.x) * abx + (pos.z - vpos.z) * abz) / len2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let cx = vpos.x + abx * t;
        let cz = vpos.z + abz * t;
        let dx = pos.x - cx;
        let dz = pos.z - cz;
        if dx * dx + dz * dz <= VEHICLE_SWEEP_HALF_WIDTH_M * VEHICLE_SWEEP_HALF_WIDTH_M {
            penalty += PENALTY_MOVING_VEHICLE;
        }
    }

    penalty
}

/// Validates 2-block standing headroom at `(x, stand_y..=stand_y+1, z)`.
/// Returns `Some(None)` if clear, `Some(Some(door_voxel))` if passable via `OpenDoor`, or `None` if blocked.
fn check_standing_body(
    grid: &impl NavVoxelGrid,
    x: i32,
    stand_y: i32,
    z: i32,
    allow_open_door: bool,
) -> Option<Option<[i32; 3]>> {
    if !grid.is_voxel_loaded(x, stand_y, z) || !grid.is_voxel_loaded(x, stand_y + 1, z) {
        return None;
    }
    let lo = grid.sample_voxel(x, stand_y, z);
    let hi = grid.sample_voxel(x, stand_y + 1, z);
    if lo.is_water() && hi.is_water() {
        return None;
    }
    if lo.is_passable_clear() && hi.is_passable_clear() {
        return Some(None);
    }
    if allow_open_door {
        let lo_ok = lo.is_passable_clear() || lo.is_closed_openable_door();
        let hi_ok = hi.is_passable_clear() || hi.is_closed_openable_door();
        if lo_ok && hi_ok {
            let door_voxel = if lo.is_closed_openable_door() {
                [x, stand_y, z]
            } else {
                [x, stand_y + 1, z]
            };
            return Some(Some(door_voxel));
        }
    }
    None
}

fn is_voxel_clear(grid: &impl NavVoxelGrid, x: i32, y: i32, z: i32) -> bool {
    grid.is_voxel_loaded(x, y, z) && grid.sample_voxel(x, y, z).is_passable_clear()
}

fn snap_to_standable(grid: &impl NavVoxelGrid, pos: glam::DVec3) -> Option<([i32; 3], f64)> {
    let bx = pos.x.floor() as i32;
    let base_by = pos.y.floor() as i32;
    let bz = pos.z.floor() as i32;
    let mut best: Option<([i32; 3], f64, f64)> = None;
    for offset in [0, 1, -1, -2, -3] {
        let stand_y = base_by + offset;
        let floor_y = stand_y - 1;
        if !grid.is_voxel_loaded(bx, floor_y, bz) {
            continue;
        }
        let floor = grid.sample_voxel(bx, floor_y, bz);
        if !floor.is_standable_floor() {
            continue;
        }
        if check_standing_body(grid, bx, stand_y, bz, true).is_none() {
            continue;
        }
        let surface_y = f64::from(floor_y) + f64::from(floor.top_off);
        let diff = (surface_y - pos.y).abs();
        if best.is_none_or(|(_, _, prev_diff)| diff < prev_diff) {
            best = Some(([bx, stand_y, bz], surface_y, diff));
        }
    }
    best.map(|(node, sy, _)| (node, sy))
}

struct AStarWorkspace {
    open: BinaryHeap<OpenEntry>,
    records: HashMap<[i32; 3], NodeRecord>,
    goal_node: [i32; 3],
}

impl AStarWorkspace {
    fn relax(
        &mut self,
        parent: [i32; 3],
        next_node: [i32; 3],
        next_g: f32,
        next_surface_y: f64,
        edge: NavEdgeKind,
        door_voxel: Option<[i32; 3]>,
    ) {
        if !next_g.is_finite() {
            return;
        }
        let better = match self.records.get(&next_node) {
            Some(existing) if existing.closed => false,
            Some(existing) => next_g + 1e-5 < existing.g_cost,
            None => true,
        };
        if better {
            let h_cost = heuristic(next_node, self.goal_node);
            self.records.insert(
                next_node,
                NodeRecord {
                    g_cost: next_g,
                    parent: Some(parent),
                    edge,
                    door_voxel,
                    surface_y: next_surface_y,
                    closed: false,
                },
            );
            self.open.push(OpenEntry {
                f_cost: next_g + h_cost,
                h_cost,
                node: next_node,
            });
        }
    }
}

fn expand_horizontal_neighbors(
    grid: &impl NavVoxelGrid,
    hazards: &NavHazardField,
    ws: &mut AStarWorkspace,
    cur: [i32; 3],
    cur_g: f32,
    cur_surface_y: f64,
) {
    let [cx, c_stand_y, cz] = cur;
    for &(dx, dz, base_dist, is_diag) in &HORIZ_DIRS {
        let nx = cx + dx;
        let nz = cz + dz;

        for cand_stand_y in ((c_stand_y - 3)..=(c_stand_y + 1)).rev() {
            let floor_y = cand_stand_y - 1;
            if !grid.is_voxel_loaded(nx, floor_y, nz) {
                continue;
            }
            let floor = grid.sample_voxel(nx, floor_y, nz);
            if !floor.is_standable_floor() {
                continue;
            }
            let n_surface_y = f64::from(floor_y) + f64::from(floor.top_off);
            let dy = n_surface_y - cur_surface_y;
            if dy > STEP_UP_MAX_M + HEIGHT_EPS_M || dy < -(SAFE_DROP_MAX_M + HEIGHT_EPS_M) {
                continue;
            }

            let allow_door = !is_diag && dy >= -(WALK_MAX_STEP_M + HEIGHT_EPS_M);
            let Some(door_voxel) = check_standing_body(grid, nx, cand_stand_y, nz, allow_door)
            else {
                continue;
            };

            // Headroom above current column when stepping up > 0.60 m.
            // Relaxed on stairs because the lower half-tread sits 0.5 m below the top of the voxel,
            // allowing bots to walk smoothly up standard 3-block-high indoor stairwells.
            let cur_floor_stair = grid.sample_voxel(cx, c_stand_y - 1, cz).is_stair_like;
            let is_stair_step = cur_floor_stair || floor.is_stair_like;
            if dy > WALK_MAX_STEP_M + HEIGHT_EPS_M
                && !is_stair_step
                && !is_voxel_clear(grid, cx, c_stand_y + 2, cz)
            {
                continue;
            }

            // Full drop-shaft clearance when descending so bots never tunnel through ceilings/walls.
            if cand_stand_y < c_stand_y {
                let mut shaft_clear = true;
                for y in (cand_stand_y + 2)..=(c_stand_y + 1) {
                    if !is_voxel_clear(grid, nx, y, nz) {
                        shaft_clear = false;
                        break;
                    }
                }
                if !shaft_clear {
                    continue;
                }
            }

            // Diagonal anti-corner-clipping: both orthogonal sides must be completely clear.
            if is_diag {
                let min_y = c_stand_y.min(cand_stand_y);
                let max_y = c_stand_y.max(cand_stand_y) + 1;
                let mut corner_clear = true;
                'corner: for &(sx, sz) in &[(cx + dx, cz), (cx, cz + dz)] {
                    for sy in min_y..=max_y {
                        if !is_voxel_clear(grid, sx, sy, sz) {
                            corner_clear = false;
                            break 'corner;
                        }
                    }
                }
                if !corner_clear {
                    continue;
                }
            }

            let (edge, extra_cost) = if door_voxel.is_some() {
                (NavEdgeKind::OpenDoor, COST_EXTRA_OPEN_DOOR)
            } else if dy > WALK_MAX_STEP_M + HEIGHT_EPS_M {
                (NavEdgeKind::StepUp1B, COST_EXTRA_STEP_UP_1B)
            } else if dy < -(WALK_MAX_STEP_M + HEIGHT_EPS_M) {
                (NavEdgeKind::Drop, COST_EXTRA_DROP_PER_M * (-dy as f32))
            } else {
                (NavEdgeKind::Walk, 0.0)
            };

            let water_cost = if grid.sample_voxel(nx, cand_stand_y, nz).is_water() {
                COST_EXTRA_SHALLOW_WATER
            } else {
                0.0
            };
            let next_node = [nx, cand_stand_y, nz];
            let next_pos = voxel_center_pos(next_node, n_surface_y);
            let next_g = cur_g + base_dist + extra_cost + water_cost + hazard_penalty_at(hazards, next_pos);
            ws.relax(cur, next_node, next_g, n_surface_y, edge, door_voxel);
            break;
        }
    }
}

fn expand_parkour_neighbors(
    grid: &impl NavVoxelGrid,
    hazards: &NavHazardField,
    ws: &mut AStarWorkspace,
    cur: [i32; 3],
    cur_g: f32,
    cur_surface_y: f64,
) {
    let [cx, c_stand_y, cz] = cur;
    // Both Vault1B and Climb2B require clear ceiling directly above bot's starting column (parkour.rs:140,227).
    if !is_voxel_clear(grid, cx, c_stand_y + 2, cz) {
        return;
    }

    for &(dx, dz) in &CARDINAL_DIRS {
        let ox = cx + dx;
        let oz = cz + dz;

        // 1) Vault1B: standalone 1-block solid obstacle (0.75..=1.25 m, or 1.5 m MC fence)
        // with 2 air blocks above obstacle and 3 air blocks behind (parkour.rs:150-172) + safe landing floor.
        if grid.is_voxel_loaded(ox, c_stand_y, oz) {
            let obs = grid.sample_voxel(ox, c_stand_y, oz);
            if obs.is_solid_obstacle() {
                let obs_h = (f64::from(c_stand_y) + f64::from(obs.top_off)) - cur_surface_y;
                let vault_height_ok = ((VAULT_MIN_HEIGHT_M - HEIGHT_EPS_M)
                    ..=(VAULT_MAX_HEIGHT_M + HEIGHT_EPS_M))
                    .contains(&obs_h)
                    || (obs.is_fence_like
                        && ((VAULT_MIN_HEIGHT_M - HEIGHT_EPS_M)
                            ..=(VAULT_FENCE_MAX_HEIGHT_M + HEIGHT_EPS_M))
                            .contains(&obs_h));
                let fx = cx + 2 * dx;
                let fz = cz + 2 * dz;
                if vault_height_ok
                    && is_voxel_clear(grid, ox, c_stand_y + 1, oz)
                    && is_voxel_clear(grid, ox, c_stand_y + 2, oz)
                    && is_voxel_clear(grid, fx, c_stand_y, fz)
                    && is_voxel_clear(grid, fx, c_stand_y + 1, fz)
                    && is_voxel_clear(grid, fx, c_stand_y + 2, fz)
                {
                    for land_stand_y in ((c_stand_y - 3)..=c_stand_y).rev() {
                        let floor_y = land_stand_y - 1;
                        if !grid.is_voxel_loaded(fx, floor_y, fz) {
                            continue;
                        }
                        let floor = grid.sample_voxel(fx, floor_y, fz);
                        if !floor.is_standable_floor() {
                            continue;
                        }
                        let land_surface_y = f64::from(floor_y) + f64::from(floor.top_off);
                        let drop = cur_surface_y - land_surface_y;
                        if drop < -0.25 || drop > SAFE_DROP_MAX_M + HEIGHT_EPS_M {
                            continue;
                        }
                        let mut shaft_clear = true;
                        for y in land_stand_y..c_stand_y {
                            if !is_voxel_clear(grid, fx, y, fz) {
                                shaft_clear = false;
                                break;
                            }
                        }
                        if !shaft_clear {
                            continue;
                        }
                        if grid.sample_voxel(fx, land_stand_y, fz).is_water()
                            && grid.sample_voxel(fx, land_stand_y + 1, fz).is_water()
                        {
                            continue;
                        }
                        let next_node = [fx, land_stand_y, fz];
                        let next_pos = voxel_center_pos(next_node, land_surface_y);
                        let drop_extra = (drop.max(0.0) as f32) * 0.35;
                        let next_g = cur_g
                            + 2.0
                            + COST_EXTRA_VAULT_1B
                            + drop_extra
                            + hazard_penalty_at(hazards, next_pos);
                        ws.relax(cur, next_node, next_g, land_surface_y, NavEdgeKind::Vault1B, None);
                        break;
                    }
                }
            }
        }

        // 2) Climb2B: solid 2-block wall (1.75..=2.25 m) with 2 blocks air above ledge (parkour.rs:218-230).
        // Strictly rejects >= 3-block walls because `[ox, ledge_stand_y, oz]` is solid.
        let lower_y = c_stand_y;
        let upper_y = c_stand_y + 1;
        let ledge_stand_y = c_stand_y + 2;
        if grid.is_voxel_loaded(ox, lower_y, oz)
            && grid.is_voxel_loaded(ox, upper_y, oz)
            && is_voxel_clear(grid, ox, ledge_stand_y, oz)
            && is_voxel_clear(grid, ox, ledge_stand_y + 1, oz)
        {
            let lower = grid.sample_voxel(ox, lower_y, oz);
            let upper = grid.sample_voxel(ox, upper_y, oz);
            if lower.is_solid_obstacle() && upper.is_standable_floor() {
                let ledge_surface_y = f64::from(upper_y) + f64::from(upper.top_off);
                let wall_h = ledge_surface_y - cur_surface_y;
                let deep_water = grid.sample_voxel(ox, ledge_stand_y, oz).is_water()
                    && grid.sample_voxel(ox, ledge_stand_y + 1, oz).is_water();
                if !deep_water
                    && ((CLIMB_2B_MIN_HEIGHT_M - HEIGHT_EPS_M)
                        ..=(CLIMB_2B_MAX_HEIGHT_M + HEIGHT_EPS_M))
                        .contains(&wall_h)
                {
                    let next_node = [ox, ledge_stand_y, oz];
                    let next_pos = voxel_center_pos(next_node, ledge_surface_y);
                    let next_g =
                        cur_g + 1.0 + COST_EXTRA_CLIMB_2B + hazard_penalty_at(hazards, next_pos);
                    ws.relax(cur, next_node, next_g, ledge_surface_y, NavEdgeKind::Climb2B, None);
                }
            }
        }
    }
}

pub(crate) fn solve_voxel_astar_grid(
    grid: &impl NavVoxelGrid,
    start: glam::DVec3,
    goal: glam::DVec3,
    hazards: &NavHazardField,
    max_expansions: u32,
) -> Option<(NavPath, u32)> {
    if max_expansions == 0 || !is_valid_nav_coord(start) || !is_valid_nav_coord(goal) {
        return None;
    }
    if !grid.is_pos_loaded(start) || !grid.is_pos_loaded(goal) {
        return None;
    }
    let (start_node, start_surface_y) = snap_to_standable(grid, start)?;
    let (goal_node, goal_surface_y) = snap_to_standable(grid, goal)?;

    if start_node == goal_node || start.distance_squared(goal) <= 1e-6 {
        return Some((
            NavPath {
                waypoints: vec![NavWaypoint {
                    pos: voxel_center_pos(goal_node, goal_surface_y),
                    edge: NavEdgeKind::Walk,
                    door_voxel: None,
                }],
                cursor: 0,
                goal,
                age_s: 0.0,
                ttl_s: 3.0,
            },
            0,
        ));
    }

    let init_cap = (max_expansions as usize).min(512);
    let start_h = heuristic(start_node, goal_node);
    let mut ws = AStarWorkspace {
        open: BinaryHeap::with_capacity(init_cap),
        records: HashMap::with_capacity(init_cap * 2),
        goal_node,
    };
    ws.records.insert(
        start_node,
        NodeRecord {
            g_cost: 0.0,
            parent: None,
            edge: NavEdgeKind::Walk,
            door_voxel: None,
            surface_y: start_surface_y,
            closed: false,
        },
    );
    ws.open.push(OpenEntry {
        f_cost: start_h,
        h_cost: start_h,
        node: start_node,
    });

    let mut expansions: u32 = 0;
    let mut reached_goal = false;
    let mut hit_budget_limit = false;
    let mut best_node = start_node;
    let mut best_h = start_h;
    let mut best_g = 0.0_f32;

    while let Some(entry) = ws.open.pop() {
        let (cur_g, cur_surface_y) = match ws.records.get_mut(&entry.node) {
            Some(rec) if !rec.closed => {
                rec.closed = true;
                (rec.g_cost, rec.surface_y)
            }
            _ => continue,
        };

        if entry.node == goal_node {
            reached_goal = true;
            break;
        }

        if entry.node != start_node
            && (entry.h_cost + 1e-4 < best_h
                || ((entry.h_cost - best_h).abs() <= 1e-4 && cur_g < best_g))
        {
            best_node = entry.node;
            best_h = entry.h_cost;
            best_g = cur_g;
        }

        if expansions >= max_expansions {
            hit_budget_limit = true;
            break;
        }
        expansions += 1;

        expand_horizontal_neighbors(grid, hazards, &mut ws, entry.node, cur_g, cur_surface_y);
        expand_parkour_neighbors(grid, hazards, &mut ws, entry.node, cur_g, cur_surface_y);
    }

    let target_node = if reached_goal {
        goal_node
    } else if hit_budget_limit && best_node != start_node && best_h + 1e-3 < start_h {
        best_node
    } else {
        return None;
    };

    let mut waypoints = Vec::new();
    let mut walk = target_node;
    let max_steps = ws.records.len().saturating_add(1);
    for _ in 0..max_steps {
        if walk == start_node {
            break;
        }
        let Some(rec) = ws.records.get(&walk).copied() else {
            return None;
        };
        waypoints.push(NavWaypoint {
            pos: voxel_center_pos(walk, rec.surface_y),
            edge: rec.edge,
            door_voxel: rec.door_voxel,
        });
        let Some(parent) = rec.parent else {
            break;
        };
        walk = parent;
    }
    if waypoints.is_empty() {
        return None;
    }
    waypoints.reverse();

    let ttl_s = if reached_goal {
        (NAV_PATH_TTL_MIN_S + (waypoints.len().min(15) as f32) * 0.1)
            .clamp(NAV_PATH_TTL_MIN_S, NAV_PATH_TTL_MAX_S)
    } else {
        NAV_PATH_TTL_MIN_S
    };

    Some((
        NavPath {
            waypoints,
            cursor: 0,
            goal,
            age_s: 0.0,
            ttl_s,
        },
        expansions,
    ))
}

/// Pure read-only thread-safe 3D voxel A* entry point for parallel Phase 1 AI workers.
#[must_use]
pub fn solve_voxel_astar(
    q: &McrsWorldVoxelQuery<'_>,
    start: glam::DVec3,
    goal: glam::DVec3,
    hazards: &NavHazardField,
    max_expansions: u32,
) -> Option<(NavPath, u32)> {
    solve_voxel_astar_grid(q, start, goal, hazards, max_expansions)
}

/// Advances the cached waypoint cursor when within `0.85 m` XZ (and `0.85 m` Y so vertical
/// parkour ledges are not skipped early), ages the path by `dt`, and expires it after `ttl_s`
/// (`2.5..4.0 s`).
#[must_use]
pub fn advance_nav_path(nav: &mut NpcNavState, pos: glam::DVec3, dt: f32) -> Option<NavWaypoint> {
    if !pos.is_finite() {
        return None;
    }
    let safe_dt = if dt.is_finite() && dt > 0.0 { dt } else { 0.0 };
    let path = nav.path.as_mut()?;
    let ttl = if path.ttl_s.is_finite() && path.ttl_s > 0.0 {
        path.ttl_s.clamp(NAV_PATH_TTL_MIN_S, NAV_PATH_TTL_MAX_S)
    } else {
        NAV_PATH_TTL_MIN_S
    };
    path.age_s += safe_dt;
    if !path.age_s.is_finite() || path.age_s >= ttl || path.waypoints.is_empty() {
        nav.path = None;
        return None;
    }
    while path.cursor < path.waypoints.len() {
        let wp = path.waypoints[path.cursor];
        let dx = wp.pos.x - pos.x;
        let dz = wp.pos.z - pos.z;
        let dy = (wp.pos.y - pos.y).abs();
        // Hold `OpenDoor` waypoints tightly until actually crossing the threshold so Phase 2 never skips opening.
        let reach_xz = if wp.edge == NavEdgeKind::OpenDoor {
            0.38
        } else {
            NAV_WAYPOINT_REACH_XZ_M
        };
        if dx * dx + dz * dz <= reach_xz * reach_xz && dy <= NAV_WAYPOINT_REACH_Y_M {
            path.cursor += 1;
        } else {
            break;
        }
    }
    if path.cursor >= path.waypoints.len() {
        nav.path = None;
        return None;
    }
    Some(path.waypoints[path.cursor])
}

/// Returns `true` when the RAM-cached path can be reused (goal moved `< 2.5 m` and not expired).
#[must_use]
pub fn is_path_cache_valid(nav: &NpcNavState, desired_goal: glam::DVec3) -> bool {
    if !desired_goal.is_finite() {
        return false;
    }
    let Some(path) = nav.path.as_ref() else {
        return false;
    };
    if path.waypoints.is_empty() || path.cursor >= path.waypoints.len() {
        return false;
    }
    if !path.goal.is_finite() || !path.age_s.is_finite() || !path.ttl_s.is_finite() {
        return false;
    }
    let ttl = path.ttl_s.clamp(NAV_PATH_TTL_MIN_S, NAV_PATH_TTL_MAX_S);
    if path.age_s >= ttl {
        return false;
    }
    path.goal.distance_squared(desired_goal)
        < NAV_CACHE_GOAL_TOLERANCE_M * NAV_CACHE_GOAL_TOLERANCE_M
}

/// Exact `(leg_cost, arm_cost)` stamina pair from `parkour.rs:66` for `try_consume_parkour`.
#[must_use]
pub fn parkour_stamina_costs(edge: NavEdgeKind) -> (f32, f32) {
    match edge {
        NavEdgeKind::Vault1B => ParkourMoveKind::Vault1B.stamina_costs(),
        NavEdgeKind::Climb2B => ParkourMoveKind::Climb2B.stamina_costs(),
        NavEdgeKind::Walk
        | NavEdgeKind::StepUp1B
        | NavEdgeKind::Drop
        | NavEdgeKind::OpenDoor => (0.0, 0.0),
    }
}

/// Combined parkour stamina cost (`leg + arm`) matching `parkour.rs:66`.
#[must_use]
pub fn parkour_stamina_cost(edge: NavEdgeKind) -> f32 {
    let (leg, arm) = parkour_stamina_costs(edge);
    leg + arm
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MockVoxelGrid {
        voxels: HashMap<[i32; 3], NavVoxelSample>,
        unloaded_chunks: std::collections::HashSet<(i32, i32)>,
    }

    impl MockVoxelGrid {
        fn new() -> Self {
            Self {
                voxels: HashMap::new(),
                unloaded_chunks: std::collections::HashSet::new(),
            }
        }

        fn fill_floor(&mut self, x0: i32, x1: i32, z0: i32, z1: i32, y: i32) {
            for x in x0..=x1 {
                for z in z0..=z1 {
                    self.set_solid(x, y, z);
                }
            }
        }

        fn set_solid(&mut self, x: i32, y: i32, z: i32) {
            self.voxels.insert(
                [x, y, z],
                NavVoxelSample {
                    top_off: 1.0,
                    door: NavDoorState::None,
                    is_fence_like: false,
                    is_stair_like: false,
                },
            );
        }

        fn set_stair(&mut self, x: i32, y: i32, z: i32) {
            self.voxels.insert(
                [x, y, z],
                NavVoxelSample {
                    top_off: 1.0,
                    door: NavDoorState::None,
                    is_fence_like: false,
                    is_stair_like: true,
                },
            );
        }

        fn set_fence(&mut self, x: i32, y: i32, z: i32) {
            self.voxels.insert(
                [x, y, z],
                NavVoxelSample {
                    top_off: 1.5,
                    door: NavDoorState::None,
                    is_fence_like: true,
                    is_stair_like: false,
                },
            );
        }

        fn set_wood_door(&mut self, x: i32, y: i32, z: i32, open: bool) {
            self.voxels.insert(
                [x, y, z],
                NavVoxelSample {
                    top_off: if open { -1.0 } else { 1.0 },
                    door: NavDoorState::Openable(open),
                    is_fence_like: false,
                    is_stair_like: false,
                },
            );
        }

        fn set_iron_door(&mut self, x: i32, y: i32, z: i32, open: bool) {
            self.voxels.insert(
                [x, y, z],
                NavVoxelSample {
                    top_off: if open { -1.0 } else { 1.0 },
                    door: NavDoorState::NonOpenableDoor(open),
                    is_fence_like: false,
                    is_stair_like: false,
                },
            );
        }

        fn clear(&mut self, x: i32, y: i32, z: i32) {
            self.voxels.remove(&[x, y, z]);
        }

        fn unload_chunk(&mut self, cx: i32, cz: i32) {
            self.unloaded_chunks.insert((cx, cz));
        }
    }

    impl NavVoxelGrid for MockVoxelGrid {
        fn is_pos_loaded(&self, pos: glam::DVec3) -> bool {
            if !pos.is_finite() {
                return false;
            }
            let bx = pos.x.floor() as i32;
            let by = pos.y.floor() as i32;
            let bz = pos.z.floor() as i32;
            self.is_voxel_loaded(bx, by, bz) && self.is_voxel_loaded(bx, by - 1, bz)
        }

        fn is_voxel_loaded(&self, x: i32, _y: i32, z: i32) -> bool {
            !self
                .unloaded_chunks
                .contains(&(x.div_euclid(16), z.div_euclid(16)))
        }

        fn sample_voxel(&self, x: i32, y: i32, z: i32) -> NavVoxelSample {
            self.voxels
                .get(&[x, y, z])
                .copied()
                .unwrap_or(NavVoxelSample::AIR)
        }
    }

    #[test]
    fn navigates_around_solid_l_shaped_wall_without_corner_clipping() {
        let mut grid = MockVoxelGrid::new();
        grid.fill_floor(0, 10, 0, 10, 0);
        // 3-block-tall L-shaped wall blocking direct route from (2,1,5) to (6,1,5).
        for y in 1..=3 {
            for z in 2..=7 {
                grid.set_solid(4, y, z);
            }
            for x in 4..=8 {
                grid.set_solid(x, y, 7);
            }
        }

        let start = glam::DVec3::new(2.5, 1.0, 5.5);
        let goal = glam::DVec3::new(6.5, 1.0, 5.5);
        let hazards = NavHazardField::default();

        let (path, expansions) =
            solve_voxel_astar_grid(&grid, start, goal, &hazards, MAX_EXPANSIONS_PER_SOLVE)
                .expect("path should route around L-wall");
        assert!(expansions > 0 && expansions <= MAX_EXPANSIONS_PER_SOLVE);
        let last = path.waypoints.last().expect("non-empty path");
        assert!((last.pos.x - goal.x).abs() < 0.01 && (last.pos.z - goal.z).abs() < 0.01);

        // Verify no waypoint enters any wall voxel and no diagonal step clips a wall corner.
        let mut prev = [2, 1, 5];
        for wp in &path.waypoints {
            let cur = [
                wp.pos.x.floor() as i32,
                wp.pos.y.floor() as i32,
                wp.pos.z.floor() as i32,
            ];
            assert!(
                grid.sample_voxel(cur[0], cur[1], cur[2]).is_passable_clear(),
                "waypoint entered solid wall at {cur:?}"
            );
            let dx = cur[0] - prev[0];
            let dz = cur[2] - prev[2];
            if dx != 0 && dz != 0 {
                assert!(
                    grid.sample_voxel(prev[0] + dx, cur[1], prev[2]).is_passable_clear()
                        && grid.sample_voxel(prev[0], cur[1], prev[2] + dz).is_passable_clear(),
                    "diagonal clipped corner from {prev:?} to {cur:?}"
                );
            }
            prev = cur;
        }
    }

    #[test]
    fn routes_through_closed_wooden_door_and_refuses_closed_iron_door() {
        let mut grid = MockVoxelGrid::new();
        grid.fill_floor(0, 6, -2, 2, 0);
        // 3-block-tall dividing wall across the entire room with a single doorway at (3, 1..=2, 0).
        for y in 1..=3 {
            for z in -2..=2 {
                grid.set_solid(3, y, z);
            }
        }
        grid.clear(3, 1, 0);
        grid.clear(3, 2, 0);

        let start = glam::DVec3::new(1.5, 1.0, 0.5);
        let goal = glam::DVec3::new(5.5, 1.0, 0.5);
        let hazards = NavHazardField::default();

        // 1) Closed wooden door -> routed with NavEdgeKind::OpenDoor and door_voxel set.
        grid.set_wood_door(3, 1, 0, false);
        grid.set_wood_door(3, 2, 0, false);
        let (wood_path, _) =
            solve_voxel_astar_grid(&grid, start, goal, &hazards, MAX_EXPANSIONS_PER_SOLVE)
                .expect("should route through closed wooden door");
        let door_wp = wood_path
            .waypoints
            .iter()
            .find(|wp| wp.edge == NavEdgeKind::OpenDoor)
            .expect("path must include OpenDoor edge");
        assert_eq!(door_wp.door_voxel, Some([3, 1, 0]));

        // 2) Already-open wooden door -> Walk without OpenDoor edge.
        grid.set_wood_door(3, 1, 0, true);
        grid.set_wood_door(3, 2, 0, true);
        let (open_path, _) =
            solve_voxel_astar_grid(&grid, start, goal, &hazards, MAX_EXPANSIONS_PER_SOLVE)
                .expect("should walk through already-open wooden door");
        assert!(
            open_path
                .waypoints
                .iter()
                .all(|wp| wp.edge == NavEdgeKind::Walk && wp.door_voxel.is_none())
        );

        // 3) Closed iron door -> strictly refused!
        grid.set_iron_door(3, 1, 0, false);
        grid.set_iron_door(3, 2, 0, false);
        assert!(
            solve_voxel_astar_grid(&grid, start, goal, &hazards, MAX_EXPANSIONS_PER_SOLVE)
                .is_none(),
            "closed iron door must be impassable"
        );
    }

    #[test]
    fn traverses_1b_fence_vault_and_2b_wall_climb_and_refuses_3b_wall() {
        let hazards = NavHazardField::default();
        let start = glam::DVec3::new(1.5, 1.0, 0.5);
        let goal = glam::DVec3::new(5.5, 1.0, 0.5);

        // 1) 1-block fence (both 1.5 m MC fence and 1.0 m standalone barrier) -> Vault1B.
        for use_mc_fence in [true, false] {
            let mut grid = MockVoxelGrid::new();
            grid.fill_floor(0, 6, -1, 1, 0);
            for z in -1..=1 {
                if use_mc_fence {
                    grid.set_fence(3, 1, z);
                } else {
                    grid.set_solid(3, 1, z);
                }
            }
            let (path, _) =
                solve_voxel_astar_grid(&grid, start, goal, &hazards, MAX_EXPANSIONS_PER_SOLVE)
                    .expect("should vault 1-block fence/barrier");
            assert!(
                path.waypoints
                    .iter()
                    .any(|wp| wp.edge == NavEdgeKind::Vault1B),
                "expected Vault1B edge (use_mc_fence={use_mc_fence})"
            );
        }

        // 2) 2-block solid wall -> Climb2B.
        let mut wall2 = MockVoxelGrid::new();
        wall2.fill_floor(0, 6, -1, 1, 0);
        for z in -1..=1 {
            wall2.set_solid(3, 1, z);
            wall2.set_solid(3, 2, z);
        }
        let (climb_path, _) =
            solve_voxel_astar_grid(&wall2, start, goal, &hazards, MAX_EXPANSIONS_PER_SOLVE)
                .expect("should climb 2-block wall");
        assert!(
            climb_path
                .waypoints
                .iter()
                .any(|wp| wp.edge == NavEdgeKind::Climb2B),
            "expected Climb2B edge over 2-block wall"
        );

        // 3) 3-block solid wall -> strictly refused!
        let mut wall3 = wall2;
        for z in -1..=1 {
            wall3.set_solid(3, 3, z);
        }
        assert!(
            solve_voxel_astar_grid(&wall3, start, goal, &hazards, MAX_EXPANSIONS_PER_SOLVE)
                .is_none(),
            "3-block solid wall must be strictly impassable"
        );
    }

    #[test]
    fn refuses_six_block_sheer_cliff_and_routes_around_fire_and_grenade_hazards() {
        // 1) 6-block sheer cliff drop refused.
        let mut cliff = MockVoxelGrid::new();
        cliff.fill_floor(0, 3, -2, 2, 6);
        cliff.fill_floor(4, 8, -2, 2, 0);
        let hazards = NavHazardField::default();
        assert!(
            solve_voxel_astar_grid(
                &cliff,
                glam::DVec3::new(1.5, 7.0, 0.5),
                glam::DVec3::new(6.5, 1.0, 0.5),
                &hazards,
                MAX_EXPANSIONS_PER_SOLVE,
            )
            .is_none(),
            "6-block sheer cliff drop must be rejected"
        );

        // Safe 3-block drop succeeds with NavEdgeKind::Drop.
        let mut drop3 = MockVoxelGrid::new();
        drop3.fill_floor(0, 3, -1, 1, 3);
        drop3.fill_floor(4, 7, -1, 1, 0);
        let (drop_path, _) = solve_voxel_astar_grid(
            &drop3,
            glam::DVec3::new(1.5, 4.0, 0.5),
            glam::DVec3::new(6.5, 1.0, 0.5),
            &hazards,
            MAX_EXPANSIONS_PER_SOLVE,
        )
        .expect("3-block drop should be allowed");
        assert!(
            drop_path
                .waypoints
                .iter()
                .any(|wp| wp.edge == NavEdgeKind::Drop)
        );

        // 2) Fire patch (+40 within radius + 1.2 m) avoided.
        let mut arena = MockVoxelGrid::new();
        arena.fill_floor(0, 14, -10, 10, 0);
        let fire_center = glam::DVec3::new(7.5, 1.0, 0.5);
        let fire_radius = 1.65_f32;
        let fire_hazards = NavHazardField {
            fire_centers: vec![(fire_center, fire_radius)],
            ..NavHazardField::default()
        };
        let (fire_path, _) = solve_voxel_astar_grid(
            &arena,
            glam::DVec3::new(1.5, 1.0, 0.5),
            glam::DVec3::new(13.5, 1.0, 0.5),
            &fire_hazards,
            MAX_EXPANSIONS_PER_SOLVE,
        )
        .expect("should route around fire patch");
        let fire_r = f64::from(fire_radius) + FIRE_MARGIN_M;
        for wp in &fire_path.waypoints {
            let d = (wp.pos.x - fire_center.x).hypot(wp.pos.z - fire_center.z);
            assert!(
                d > fire_r,
                "path stepped into fire patch at {:?} (d={d:.2} <= {fire_r:.2})",
                wp.pos
            );
        }

        // 3) Active grenade (+60 within 6.5 m) avoided.
        let gren_center = glam::DVec3::new(7.5, 1.0, 0.5);
        let gren_hazards = NavHazardField {
            grenade_centers: vec![(gren_center, 6.5)],
            ..NavHazardField::default()
        };
        let (gren_path, _) = solve_voxel_astar_grid(
            &arena,
            glam::DVec3::new(0.5, 1.0, 0.5),
            glam::DVec3::new(14.5, 1.0, 0.5),
            &gren_hazards,
            MAX_EXPANSIONS_PER_SOLVE,
        )
        .expect("should route around grenade");
        for wp in &gren_path.waypoints {
            let d = wp.pos.distance(gren_center);
            assert!(
                d > GRENADE_MIN_RADIUS_M,
                "path stepped inside grenade hazard at {:?} (d={d:.2})",
                wp.pos
            );
        }

        // 4) Moving vehicle forward sweep corridor (+35 within vel * 1.5 s, width 3.2 m) avoided.
        let veh_pos = glam::DVec3::new(7.5, 1.0, -2.0);
        let veh_vel = glam::Vec3::new(0.0, 0.0, 4.0);
        let veh_hazards = NavHazardField {
            moving_vehicles: vec![(veh_pos, veh_vel)],
            ..NavHazardField::default()
        };
        let (veh_path, _) = solve_voxel_astar_grid(
            &arena,
            glam::DVec3::new(2.5, 1.0, 0.5),
            glam::DVec3::new(12.5, 1.0, 0.5),
            &veh_hazards,
            MAX_EXPANSIONS_PER_SOLVE,
        )
        .expect("should route around moving vehicle corridor");
        for wp in &veh_path.waypoints {
            assert!(
                hazard_penalty_at(&veh_hazards, wp.pos) == 0.0,
                "path entered moving vehicle sweep corridor at {:?}",
                wp.pos
            );
        }
    }

    #[test]
    fn nav_budget_enforces_solve_and_expansion_caps() {
        let budget = NpcNavBudget::default();
        budget.reset_tick();
        for _ in 0..MAX_SOLVES_PER_TICK {
            assert!(budget.try_claim_solve());
        }
        assert!(!budget.try_claim_solve());
        assert_eq!(
            budget.solves_this_tick.load(Ordering::Relaxed),
            MAX_SOLVES_PER_TICK
        );

        budget.reset_tick();
        assert!(budget.try_claim_solve());
        budget.record_expansions(MAX_ASTAR_EXPANSIONS_PER_TICK);
        assert_eq!(budget.remaining_expansions(), 0);
        assert!(!budget.try_claim_solve());
        assert_eq!(budget.solves_this_tick.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn guards_invalid_inputs_partial_fallback_cache_and_parkour_stamina() {
        let mut grid = MockVoxelGrid::new();
        grid.fill_floor(0, 24, -1, 1, 0);
        let hazards = NavHazardField::default();
        let start = glam::DVec3::new(1.5, 1.0, 0.5);
        let goal = glam::DVec3::new(22.5, 1.0, 0.5);

        // NaN / Inf / zero budget / unloaded chunk guards.
        assert!(
            solve_voxel_astar_grid(&grid, glam::DVec3::NAN, goal, &hazards, 64).is_none()
        );
        assert!(
            solve_voxel_astar_grid(&grid, start, glam::DVec3::INFINITY, &hazards, 64).is_none()
        );
        assert!(solve_voxel_astar_grid(&grid, start, goal, &hazards, 0).is_none());

        let mut unloaded = MockVoxelGrid::new();
        unloaded.fill_floor(0, 6, 0, 6, 0);
        unloaded.unload_chunk(0, 0);
        assert!(solve_voxel_astar_grid(&unloaded, start, start, &hazards, 64).is_none());

        // start == goal returns trivial 0-expansion path.
        let (same_path, same_exp) =
            solve_voxel_astar_grid(&grid, start, start, &hazards, 64).expect("trivial path");
        assert_eq!(same_exp, 0);
        assert_eq!(same_path.waypoints.len(), 1);

        // Partial-path fallback when max_expansions is hit before goal.
        let (partial, used) =
            solve_voxel_astar_grid(&grid, start, goal, &hazards, 10).expect("partial path");
        assert_eq!(used, 10);
        let last = partial.waypoints.last().expect("partial waypoint");
        assert!(
            last.pos.distance(goal) < start.distance(goal),
            "partial path must advance closer to goal"
        );

        // Cache validity, waypoint progression, and TTL expiry.
        let mut nav_state = NpcNavState {
            path: Some(partial),
            ..NpcNavState::default()
        };
        assert!(is_path_cache_valid(
            &nav_state,
            goal + glam::DVec3::new(1.0, 0.0, 0.0)
        ));
        assert!(!is_path_cache_valid(
            &nav_state,
            goal + glam::DVec3::new(3.0, 0.0, 0.0)
        ));
        let first_wp = advance_nav_path(&mut nav_state, start, 0.05).expect("first wp");
        let after_reach = advance_nav_path(&mut nav_state, first_wp.pos, 0.05);
        assert!(after_reach.is_some());
        assert!(advance_nav_path(&mut nav_state, start, 4.5).is_none());
        assert!(nav_state.path.is_none());

        // Stamina costs match parkour.rs:66.
        assert_eq!(
            parkour_stamina_costs(NavEdgeKind::Vault1B),
            ParkourMoveKind::Vault1B.stamina_costs()
        );
        assert_eq!(
            parkour_stamina_costs(NavEdgeKind::Climb2B),
            ParkourMoveKind::Climb2B.stamina_costs()
        );
        assert!(parkour_stamina_cost(NavEdgeKind::Climb2B) > parkour_stamina_cost(NavEdgeKind::Vault1B));
        assert_eq!(parkour_stamina_cost(NavEdgeKind::Walk), 0.0);
    }

    #[test]
    fn ascends_three_block_indoor_stairwell_and_holds_open_door_waypoint_until_close() {
        let mut grid = MockVoxelGrid::new();
        grid.fill_floor(0, 6, 0, 2, 0);
        // 3-step indoor staircase ascending +X with a solid ceiling 3 blocks above each stair tread.
        for step in 0..3 {
            let x = 2 + step;
            let stair_y = 1 + step;
            grid.set_stair(x, stair_y, 1);
            grid.set_solid(x, stair_y + 3, 1);
        }
        grid.set_solid(5, 3, 1);
        grid.set_solid(5, 6, 1);

        let start = glam::DVec3::new(1.5, 1.0, 1.5);
        let goal = glam::DVec3::new(5.5, 4.0, 1.5);
        let (path, _) =
            solve_voxel_astar_grid(&grid, start, goal, &NavHazardField::default(), MAX_EXPANSIONS_PER_SOLVE)
                .expect("standard 3-block indoor stairwell must be pathable");
        assert!((path.waypoints.last().unwrap().pos.y - 4.0).abs() < 0.05);

        // OpenDoor waypoint must NOT be skipped at 0.70 m (before Phase 2 opens the door),
        // and advances cleanly once within 0.30 m of the doorway center.
        let mut door_nav = NpcNavState {
            path: Some(NavPath {
                waypoints: vec![
                    NavWaypoint {
                        pos: glam::DVec3::new(5.5, 1.0, 1.5),
                        edge: NavEdgeKind::OpenDoor,
                        door_voxel: Some([5, 1, 1]),
                    },
                    NavWaypoint {
                        pos: glam::DVec3::new(6.5, 1.0, 1.5),
                        edge: NavEdgeKind::Walk,
                        door_voxel: None,
                    },
                ],
                cursor: 0,
                goal: glam::DVec3::new(6.5, 1.0, 1.5),
                age_s: 0.0,
                ttl_s: 3.0,
            }),
            ..NpcNavState::default()
        };
        let approaching = advance_nav_path(&mut door_nav, glam::DVec3::new(4.80, 1.0, 1.5), 0.05)
            .expect("must retain OpenDoor waypoint at 0.70 m");
        assert_eq!(approaching.edge, NavEdgeKind::OpenDoor);
        let inside = advance_nav_path(&mut door_nav, glam::DVec3::new(5.30, 1.0, 1.5), 0.05)
            .expect("must advance past OpenDoor once inside threshold");
        assert_eq!(inside.edge, NavEdgeKind::Walk);
    }
}
