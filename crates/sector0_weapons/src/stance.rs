use sector0_medical::damage::{AnatomicalHit, resolve_anatomical_hit};
use sector0_medical::zones::BodyZone;
use serde::{Deserialize, Serialize};

/// Transition duration (`s`) when dropping into `Prone`.
pub const PRONE_DROP_DURATION_S: f32 = 0.42;

/// Transition duration (`s`) when rising out of `Prone`.
pub const PRONE_RISE_DURATION_S: f32 = 0.48;

/// Fire lockout (`s`) after diving to `Prone` from a sprint (anti-dropshot).
pub const SPRINT_DIVE_FIRE_LOCKOUT_S: f32 = 0.55;

/// Forward momentum impulse (`m/s`) applied during a sprint-dive to `Prone`.
pub const SPRINT_DIVE_FORWARD_IMPULSE_MPS: f32 = 1.6;

/// Rear body extension behind the prone torso center used to prevent legs clipping through walls.
pub const PRONE_REAR_BODY_LEN_M: f32 = 0.95;

/// Front head/arms clearance ahead of the prone torso center to prevent head clipping into front walls.
pub const PRONE_FRONT_BODY_LEN_M: f32 = 0.65;

/// Base crawling speed (`m/s`) in `Prone`.
pub const PRONE_BASE_CRAWL_SPEED_MPS: f32 = 1.15;

/// Minimum crawling speed (`m/s`) even with both legs broken (pulling forward with arms).
pub const PRONE_MIN_CRAWL_SPEED_MPS: f32 = 0.65;

/// Time (`s`) to settle elbows and re-enable firing after stopping a crawl.
pub const PRONE_CRAWL_STOP_READY_S: f32 = 0.22;

const CROUCH_STAND_DURATION_S: f32 = 0.22;

/// Explicit infantry posture synchronized over `PlayerStanceRequest`/`PlayerStanceSync`.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum PlayerStance {
    #[default]
    Standing = 0,
    Crouching = 1,
    Prone = 2,
}

impl PlayerStance {
    pub const fn wire_tag(self) -> u8 {
        self as u8
    }

    pub const fn from_wire_tag(tag: u8) -> Option<Self> {
        match tag {
            0 => Some(Self::Standing),
            1 => Some(Self::Crouching),
            2 => Some(Self::Prone),
            _ => None,
        }
    }

    pub const fn hitbox_height_m(self) -> f32 {
        match self {
            Self::Standing => 1.80,
            Self::Crouching => 1.50,
            Self::Prone => 0.60,
        }
    }

    pub const fn eye_height_m(self) -> f32 {
        match self {
            Self::Standing => 1.62,
            Self::Crouching => 1.27,
            Self::Prone => 0.42,
        }
    }

    pub const fn base_speed_mult(self) -> f32 {
        match self {
            Self::Standing => 1.0,
            Self::Crouching => 0.55,
            Self::Prone => 0.26,
        }
    }

    pub const fn recoil_mult(self) -> f32 {
        match self {
            Self::Standing => 1.0,
            Self::Crouching => 0.74,
            Self::Prone => 0.46,
        }
    }

    pub const fn sway_mult(self) -> f32 {
        match self {
            Self::Standing => 1.0,
            Self::Crouching => 0.72,
            Self::Prone => 0.42,
        }
    }

    pub const fn hipfire_spread_mult(self) -> f32 {
        match self {
            Self::Standing => 1.0,
            Self::Crouching => 0.80,
            Self::Prone => 0.60,
        }
    }

    /// Allowed camera pitch range `(min_deg, max_deg)` for this posture.
    pub const fn pitch_limits_deg(self) -> (f32, f32) {
        match self {
            Self::Prone => (-30.0, 55.0),
            Self::Standing | Self::Crouching => (-89.0, 89.0),
        }
    }
}

/// Result of requesting a tactical posture transition.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum StanceTransitionOutcome {
    Unchanged,
    Started {
        from: PlayerStance,
        to: PlayerStance,
        duration_s: f32,
        fire_lockout_s: f32,
        dive_forward_impulse_mps: f32,
    },
    BlockedLowCeiling {
        required_clearance_m: f32,
        actual_clearance_m: f32,
    },
}

/// Stateful tactical posture controller tracking transition timers, dive lockout, and crawling.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StanceControllerState {
    pub current: PlayerStance,
    pub previous: PlayerStance,
    pub transition_elapsed_s: f32,
    pub transition_duration_s: f32,
    pub fire_lockout_s: f32,
    pub crawl_ready_delay_s: f32,
    pub crawling: bool,
    pub mounted: bool,
}

impl Default for StanceControllerState {
    fn default() -> Self {
        Self::new()
    }
}

impl StanceControllerState {
    pub const fn new() -> Self {
        Self {
            current: PlayerStance::Standing,
            previous: PlayerStance::Standing,
            transition_elapsed_s: 0.0,
            transition_duration_s: 0.0,
            fire_lockout_s: 0.0,
            crawl_ready_delay_s: 0.0,
            crawling: false,
            mounted: false,
        }
    }

    /// Requests a transition to `target`, validating ceiling clearance on rise and applying
    /// sprint-dive fire lockout and forward impulse when diving into `Prone`.
    pub fn request_transition(
        &mut self,
        target: PlayerStance,
        from_sprint: bool,
        ceiling_clearance_m: f32,
        med_speed_mult: f32,
    ) -> StanceTransitionOutcome {
        if target == self.current {
            return StanceTransitionOutcome::Unchanged;
        }

        let clearance = if ceiling_clearance_m.is_finite() {
            ceiling_clearance_m.max(0.0)
        } else {
            0.0
        };
        if target.hitbox_height_m() > self.current.hitbox_height_m()
            && clearance < target.hitbox_height_m()
        {
            return StanceTransitionOutcome::BlockedLowCeiling {
                required_clearance_m: target.hitbox_height_m(),
                actual_clearance_m: clearance,
            };
        }

        let med_scale = if med_speed_mult.is_finite() {
            med_speed_mult.clamp(0.35, 1.35)
        } else {
            1.0
        };
        let base_duration = if target == PlayerStance::Prone {
            PRONE_DROP_DURATION_S
        } else if self.current == PlayerStance::Prone {
            PRONE_RISE_DURATION_S
        } else {
            CROUCH_STAND_DURATION_S
        };
        let duration_s = base_duration / med_scale;

        let is_sprint_dive = from_sprint && target == PlayerStance::Prone;
        let fire_lockout_s = if is_sprint_dive {
            SPRINT_DIVE_FIRE_LOCKOUT_S
        } else {
            0.0
        };
        let dive_forward_impulse_mps = if is_sprint_dive {
            SPRINT_DIVE_FORWARD_IMPULSE_MPS
        } else {
            0.0
        };

        let from = self.current;
        self.previous = from;
        self.current = target;
        self.transition_elapsed_s = 0.0;
        self.transition_duration_s = duration_s;
        self.fire_lockout_s = self.fire_lockout_s.max(fire_lockout_s);
        if target != PlayerStance::Prone {
            self.crawling = false;
            self.crawl_ready_delay_s = 0.0;
        }
        self.mounted = false;

        StanceTransitionOutcome::Started {
            from,
            to: target,
            duration_s,
            fire_lockout_s,
            dive_forward_impulse_mps,
        }
    }

    /// Advances posture transition timers, dive lockout, and prone crawling settle timer.
    pub fn step(&mut self, dt: f32, horiz_speed_mps: f32) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        if self.transition_duration_s > 0.0 {
            self.transition_elapsed_s =
                (self.transition_elapsed_s + dt).min(self.transition_duration_s);
        }
        self.fire_lockout_s = (self.fire_lockout_s - dt).max(0.0);

        if self.current == PlayerStance::Prone {
            let speed = if horiz_speed_mps.is_finite() {
                horiz_speed_mps.max(0.0)
            } else {
                0.0
            };
            if speed > 0.25 {
                self.crawling = true;
                self.crawl_ready_delay_s = PRONE_CRAWL_STOP_READY_S;
            } else {
                self.crawling = false;
                self.crawl_ready_delay_s = (self.crawl_ready_delay_s - dt).max(0.0);
            }
        } else {
            self.crawling = false;
            self.crawl_ready_delay_s = 0.0;
        }
    }

    pub fn transition_progress_01(&self) -> f32 {
        if !self.transition_duration_s.is_finite() || self.transition_duration_s <= 0.0 {
            return 1.0;
        }
        (self.transition_elapsed_s / self.transition_duration_s).clamp(0.0, 1.0)
    }

    pub fn current_eye_height_m(&self) -> f32 {
        let t = self.transition_progress_01();
        let a = self.previous.eye_height_m();
        let b = self.current.eye_height_m();
        a + (b - a) * t
    }

    pub fn can_fire(&self) -> bool {
        self.fire_lockout_s <= 0.0 && !self.crawling && self.crawl_ready_delay_s <= 0.0
    }

    /// Effective prone crawling speed, keeping at least `0.65 m/s` even with fractured legs.
    pub fn effective_crawl_speed_mps(&self, med_speed_mult: f32) -> f32 {
        if !med_speed_mult.is_finite() || med_speed_mult <= 0.0 {
            return 0.0;
        }
        (PRONE_BASE_CRAWL_SPEED_MPS * med_speed_mult.clamp(0.0, 1.5)).max(PRONE_MIN_CRAWL_SPEED_MPS)
    }

    /// Forward pushback distance (`m`) needed so `0.95 m` rear prone legs never clip into a rear wall.
    pub fn compute_rear_wall_pushback_m(rear_clearance_m: f32) -> f32 {
        compute_rear_wall_pushback_m(rear_clearance_m)
    }
}

/// Result of evaluating both rear (`0.95 m`) and front (`0.65 m`) wall clearances while prone.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProneWallAdjustment {
    /// Signed displacement along player facing (`+` = push forward, `-` = nudge back).
    pub push_forward_m: f32,
    /// `0..=1` ratio for folding 3P prone knees when pinched inside a narrow wall niche.
    pub knee_tuck_01: f32,
}

/// Computes wall-safe horizontal prone adjustment and knee-tuck compression for front & rear walls.
pub fn compute_prone_wall_adjustment(rear_clear_m: f32, front_clear_m: f32) -> ProneWallAdjustment {
    let rear = if rear_clear_m.is_finite() {
        rear_clear_m.max(0.0)
    } else {
        PRONE_REAR_BODY_LEN_M
    };
    let front = if front_clear_m.is_finite() {
        front_clear_m.max(0.0)
    } else {
        PRONE_FRONT_BODY_LEN_M
    };

    let raw_rear_push = (PRONE_REAR_BODY_LEN_M - rear).max(0.0);
    let raw_front_push = (PRONE_FRONT_BODY_LEN_M - front).max(0.0);
    let front_slack = (front - PRONE_FRONT_BODY_LEN_M).max(0.0);
    let rear_slack = (rear - PRONE_REAR_BODY_LEN_M).max(0.0);

    let (push_forward_m, residual_rear_deficit) = if raw_rear_push > 0.0 && raw_front_push <= 0.0 {
        let clamped_push = raw_rear_push.min(front_slack);
        (clamped_push, (raw_rear_push - clamped_push).max(0.0))
    } else if raw_front_push > 0.0 && raw_rear_push <= 0.0 {
        let clamped_back = raw_front_push.min(rear_slack);
        let residual_squeeze = (raw_front_push - clamped_back).max(0.0);
        (-clamped_back, residual_squeeze)
    } else if raw_rear_push > 0.0 && raw_front_push > 0.0 {
        // Pinched between walls on both ends: stay centered and tuck knees cleanly.
        (0.0, raw_rear_push)
    } else {
        (0.0, 0.0)
    };

    let knee_tuck_01 = (residual_rear_deficit / 0.45).clamp(0.0, 1.0);
    ProneWallAdjustment {
        push_forward_m,
        knee_tuck_01,
    }
}

/// Signed horizontal `[dx, dz]` prone wall-adjustment vector along player facing (`yaw_rad = 0` faces `-Z`).
pub fn compute_prone_wall_push_xz(yaw_rad: f32, push_forward_m: f32) -> [f64; 2] {
    if !yaw_rad.is_finite() || !push_forward_m.is_finite() || push_forward_m.abs() <= 1e-6 {
        return [0.0, 0.0];
    }
    let push = f64::from(push_forward_m);
    let (sin_y, cos_y) = f64::from(yaw_rad).sin_cos();
    [-sin_y * push, -cos_y * push]
}

/// Forward pushback distance (`m`) required to keep `PRONE_REAR_BODY_LEN_M` (`0.95 m`) clear of a rear wall.
pub fn compute_rear_wall_pushback_m(rear_clearance_m: f32) -> f32 {
    if !rear_clearance_m.is_finite() {
        return 0.0;
    }
    (PRONE_REAR_BODY_LEN_M - rear_clearance_m.max(0.0)).max(0.0)
}

/// Horizontal `[dx, dz]` forward pushback vector along player facing (`yaw_rad = 0` faces `-Z`).
pub fn compute_rear_wall_pushback_xz(yaw_rad: f32, rear_clearance_m: f32) -> [f64; 2] {
    if !yaw_rad.is_finite() {
        return [0.0, 0.0];
    }
    let push = f64::from(compute_rear_wall_pushback_m(rear_clearance_m));
    if push <= 0.0 {
        return [0.0, 0.0];
    }
    let (sin_y, cos_y) = f64::from(yaw_rad).sin_cos();
    [-sin_y * push, -cos_y * push]
}

/// Resolves world hit coordinates into an anatomical body zone and surface coordinates for any stance.
///
/// Coordinate convention (`AGENTS.md`): `yaw_rad = 0` faces `-Z`, right is `+X`, up is `+Y`.
pub fn resolve_anatomical_hit_for_stance(
    foot_pos: [f64; 3],
    yaw_rad: f32,
    stance: PlayerStance,
    hit_pos: [f64; 3],
    incoming_dir: [f32; 3],
) -> AnatomicalHit {
    if !foot_pos.iter().all(|v| v.is_finite())
        || !hit_pos.iter().all(|v| v.is_finite())
        || !yaw_rad.is_finite()
    {
        return AnatomicalHit::default_for(BodyZone::Thorax);
    }

    match stance {
        PlayerStance::Standing => resolve_anatomical_hit(foot_pos, yaw_rad, hit_pos, incoming_dir),
        PlayerStance::Crouching => resolve_crouching_hit(foot_pos, yaw_rad, hit_pos, incoming_dir),
        PlayerStance::Prone => resolve_prone_hit(foot_pos, yaw_rad, hit_pos, incoming_dir),
    }
}

fn resolve_crouching_hit(
    foot_pos: [f64; 3],
    yaw_rad: f32,
    hit_pos: [f64; 3],
    incoming_dir: [f32; 3],
) -> AnatomicalHit {
    let dx = (hit_pos[0] - foot_pos[0]) as f32;
    let local_y = (hit_pos[1] - foot_pos[1]) as f32;
    let dz = (hit_pos[2] - foot_pos[2]) as f32;

    let (sin_y, cos_y) = yaw_rad.sin_cos();
    let local_x = dx * cos_y - dz * sin_y;
    let local_fwd = -dx * sin_y - dz * cos_y;

    let (zone, seg_min_y, seg_max_y, seg_center_x, seg_half_w): (BodyZone, f32, f32, f32, f32) =
        if local_y >= 1.12 {
            (BodyZone::Head, 1.12, 1.52, 0.0, 0.24)
        } else if local_y >= 0.74 {
            if local_x <= -0.21 {
                (BodyZone::LeftArm, 0.50, 1.12, -0.34, 0.14)
            } else if local_x >= 0.21 {
                (BodyZone::RightArm, 0.50, 1.12, 0.34, 0.14)
            } else {
                (BodyZone::Thorax, 0.74, 1.12, 0.0, 0.22)
            }
        } else if local_y >= 0.50 {
            if local_x <= -0.22 {
                (BodyZone::LeftArm, 0.50, 1.12, -0.34, 0.14)
            } else if local_x >= 0.22 {
                (BodyZone::RightArm, 0.50, 1.12, 0.34, 0.14)
            } else {
                (BodyZone::Stomach, 0.50, 0.74, 0.0, 0.22)
            }
        } else if local_x < 0.0 {
            (BodyZone::LeftLeg, 0.0, 0.50, -0.13, 0.14)
        } else {
            (BodyZone::RightLeg, 0.0, 0.50, 0.13, 0.14)
        };

    let (dir_x, dir_fwd) = local_dir_xz(incoming_dir, sin_y, cos_y);
    let surface_side = resolve_upright_surface_side(zone, dir_x, dir_fwd);

    let span_y = (seg_max_y - seg_min_y).max(0.1);
    let surface_v = ((local_y - seg_min_y) / span_y).clamp(0.15, 0.85);
    let u_raw = if surface_side <= 1 {
        0.5 + ((local_x - seg_center_x) / (seg_half_w * 2.0))
    } else {
        0.5 + (local_fwd / 0.30)
    };

    AnatomicalHit {
        zone,
        surface_side,
        surface_u: u_raw.clamp(0.15, 0.85),
        surface_v,
    }
}

fn resolve_prone_hit(
    foot_pos: [f64; 3],
    yaw_rad: f32,
    hit_pos: [f64; 3],
    incoming_dir: [f32; 3],
) -> AnatomicalHit {
    let dx = (hit_pos[0] - foot_pos[0]) as f32;
    let dz = (hit_pos[2] - foot_pos[2]) as f32;

    let (sin_y, cos_y) = yaw_rad.sin_cos();
    let local_x = dx * cos_y - dz * sin_y;
    // Positive local_fwd lies in front of the player along facing (-sin_y, 0, -cos_y).
    let local_fwd = -dx * sin_y - dz * cos_y;

    let (zone, seg_min_z, seg_max_z, seg_center_x, seg_half_w): (BodyZone, f32, f32, f32, f32) =
        if local_fwd >= 0.38 {
            if local_x < -0.19 {
                (BodyZone::LeftArm, 0.38, 0.75, -0.30, 0.14)
            } else if local_x > 0.19 {
                (BodyZone::RightArm, 0.38, 0.75, 0.30, 0.14)
            } else {
                (BodyZone::Head, 0.38, 0.75, 0.0, 0.19)
            }
        } else if local_fwd >= -0.05 {
            if local_x < -0.21 {
                (BodyZone::LeftArm, -0.05, 0.38, -0.32, 0.14)
            } else if local_x > 0.21 {
                (BodyZone::RightArm, -0.05, 0.38, 0.32, 0.14)
            } else {
                (BodyZone::Thorax, -0.05, 0.38, 0.0, 0.21)
            }
        } else if local_fwd >= -0.42 {
            (BodyZone::Stomach, -0.42, -0.05, 0.0, 0.21)
        } else if local_x < 0.0 {
            (BodyZone::LeftLeg, -0.95, -0.42, -0.13, 0.14)
        } else {
            (BodyZone::RightLeg, -0.95, -0.42, 0.13, 0.14)
        };

    let (dir_x, dir_y, dir_fwd) = if incoming_dir.iter().all(|v| v.is_finite()) {
        (
            incoming_dir[0] * cos_y - incoming_dir[2] * sin_y,
            incoming_dir[1],
            -incoming_dir[0] * sin_y - incoming_dir[2] * cos_y,
        )
    } else {
        (0.0, 0.0, -1.0)
    };

    let surface_side = if dir_y.abs() > dir_fwd.abs() && dir_y.abs() > dir_x.abs() {
        // Lying face-down: shots descending onto the player strike the back (1).
        if dir_y <= 0.0 { 1 } else { 0 }
    } else {
        resolve_upright_surface_side(zone, dir_x, dir_fwd)
    };

    let span_z = (seg_max_z - seg_min_z).max(0.1);
    let surface_v = ((local_fwd - seg_min_z) / span_z).clamp(0.15, 0.85);
    let surface_u = (0.5 + ((local_x - seg_center_x) / (seg_half_w * 2.0))).clamp(0.15, 0.85);

    AnatomicalHit {
        zone,
        surface_side,
        surface_u,
        surface_v,
    }
}

fn local_dir_xz(incoming_dir: [f32; 3], sin_y: f32, cos_y: f32) -> (f32, f32) {
    if incoming_dir.iter().all(|v| v.is_finite()) {
        (
            incoming_dir[0] * cos_y - incoming_dir[2] * sin_y,
            -incoming_dir[0] * sin_y - incoming_dir[2] * cos_y,
        )
    } else {
        (0.0, -1.0)
    }
}

fn resolve_upright_surface_side(zone: BodyZone, dir_x: f32, dir_fwd: f32) -> u8 {
    if dir_fwd.abs() >= dir_x.abs() {
        if dir_fwd <= 0.0 { 0 } else { 1 }
    } else {
        let is_left_limb = matches!(zone, BodyZone::LeftArm | BodyZone::LeftLeg);
        let hit_from_right = dir_x < 0.0;
        if (is_left_limb && !hit_from_right) || (!is_left_limb && hit_from_right) {
            2
        } else {
            3
        }
    }
}
