//! Stagger in model space, then transfer positions AND velocities to a
//! fixed-step position-based solver. Coordinates are relative to the spawn
//! point to keep centimeter movements stable at large world coordinates.
use super::{Frames as Palette, RINGS, frame, limb, solve_two_bone_ik};
use glam::{Mat3, Mat4, Quat, Vec3};

#[derive(Clone, Copy)]
pub struct Solid {
    pub min: Vec3,
    pub max: Vec3,
}
impl Solid {
    pub fn new(min: Vec3, max: Vec3) -> Self {
        Self { min, max }
    }

    pub fn below(&self, p: Vec3) -> bool {
        self.max.y <= p.y + 0.1
            && p.x >= self.min.x
            && p.x <= self.max.x
            && p.z >= self.min.z
            && p.z <= self.max.z
    }

    // Separating-axis test between a rotating cuboid and a voxel shape.
    // A sphere misses the corners of a square head when the face turns.
    pub fn resolve_box(&self, center: &mut Vec3, orientation: glam::Quat, half: Vec3) {
        let closest = center.clamp(self.min, self.max);
        if center.distance_squared(closest) >= half.length_squared() {
            return;
        }
        let delta = *center - (self.min + self.max) * 0.5;
        let extent = (self.max - self.min) * 0.5;
        let axes = [Vec3::X, Vec3::Y, Vec3::Z];
        let local = axes.map(|axis| orientation * axis);
        let mut depth = f32::INFINITY;
        let mut push = Vec3::ZERO;
        for axis in axes
            .into_iter()
            .chain(local)
            .chain(axes.into_iter().flat_map(|a| local.map(|b| a.cross(b))))
        {
            let len = axis.length_squared();
            if len < 1e-7 {
                continue;
            }
            let n = axis / len.sqrt();
            let r = half.dot(Vec3::from_array(local.map(|b| b.dot(n).abs()))) + extent.dot(n.abs());
            let distance = delta.dot(n);
            let d = r - distance.abs();
            if d <= 0. {
                return;
            }
            if d < depth {
                push = n * d.copysign(distance);
                depth = d;
            }
        }
        *center += push;
    }

    pub fn resolve(&self, p: &mut Vec3, radius: f32, previous: Vec3) {
        let d = *p - p.clamp(self.min, self.max);
        let d2 = d.length_squared();
        if d2 >= radius * radius {
            return;
        }
        if d2 > 1e-10 {
            *p += d * (radius / d2.sqrt() - 1.);
        } else {
            // Once inside, the nearest face can be a seam between two
            // neighbours. Prefer a face exposed to the last valid pose.
            let outside = previous - previous.clamp(self.min, self.max);
            if outside.length_squared() > 1e-10 {
                let axis = outside.abs().max_position();
                p[axis] = if outside[axis] > 0. {
                    self.max[axis] + radius
                } else {
                    self.min[axis] - radius
                };
                return;
            }
            // A joint can already be inside a thin shape when a chunk loads.
            let mut depth = f32::INFINITY;
            let mut normal = Vec3::Y;
            for axis in [Vec3::Y, Vec3::X, Vec3::Z] {
                for (gap, n) in [
                    ((self.max - *p).dot(axis), axis),
                    ((*p - self.min).dot(axis), -axis),
                ] {
                    if gap < depth {
                        depth = gap;
                        normal = n;
                    }
                }
            }
            *p += normal * (radius + depth);
        }
    }
}

const DT: f32 = 0.01;
pub const STAGGER_COUNT: usize = 18;
const RELEASE: [f32; STAGGER_COUNT] = [
    1.04, // 0: chest-clutch right step
    1.29, // 1: chest-clutch left sway
    0.93, // 2: chest-clutch knee drop
    0.48, // 3: sprint face-plant
    1.78, // 4: heart-clutch stagger-run
    0.96, // 5: back-shot spine arch
    1.12, // 6: front knockback heel-stagger
    0.88, // 7: left flank twist
    0.88, // 8: right flank twist
    1.48, // 9: gut-shot kneel & fetal roll
    0.82, // 10: leg-sweep buckle & spin
    1.36, // 11: throat/collar arterial clutch
    0.94, // 12: shoulder-spin pivot drop
    1.52, // 13: delayed shock pause & crumple
    0.74, // 14: crouched / cover collapse
    0.78, // 15: back-shot sprint trip & skid
    1.06, // 16: supine stagger-reach
    0.62, // 17: spine-shock rigid drop
];

/// Approximate milliseconds an NPC remains upright/stooped during stagger variant `k`
/// before collapsing onto the ground hitbox.
#[must_use]
pub fn stagger_upright_ms(k: u8) -> u16 {
    let rel = RELEASE.get(usize::from(k)).copied().unwrap_or(1.0);
    ((rel - 0.10).clamp(0.25, 2.5) * 1000.0) as u16
}
// Pelvis, neck, head center, right and left arms, right and left legs.
type Points = [Vec3; 15];
const CHAIN: [usize; 4] = [3, 6, 9, 12];
const LEG_SUPPORT_MASK: u16 =
    (1 << 9) | (1 << 10) | (1 << 11) | (1 << 12) | (1 << 13) | (1 << 14);
const UPPER_SUPPORT_MASK: u16 = (1 << 1) | (1 << 2);
const JOINT_NEIGHBORS: [&[usize]; 15] = [
    &[1, 9, 12],   // 0: pelvis
    &[0, 2, 3, 6], // 1: neck
    &[1],          // 2: head
    &[1, 4],       // 3: right shoulder
    &[3, 5],       // 4: right elbow
    &[4],          // 5: right wrist
    &[1, 7],       // 6: left shoulder
    &[6, 8],       // 7: left elbow
    &[7],          // 8: left wrist
    &[0, 10],      // 9: right hip
    &[9, 11],      // 10: right knee
    &[10],         // 11: right ankle
    &[0, 13],      // 12: left hip
    &[12, 14],     // 13: left knee
    &[13],         // 14: left ankle
];

struct Brace {
    arm: usize,
    since: f32,
    strength: f32,
    shoulder: Vec3,
    elbow: Vec3,
    glove: Vec3,
}

#[derive(Clone, Copy)]
struct AgonalEvent {
    delay: f32,
    duration: f32,
    kind: u8,
    right: bool,
    amp: f32,
    anchor: Option<[Vec3; 3]>,
}

struct AgonalState {
    landed_at: Option<f32>,
    count: usize,
    events: [AgonalEvent; 2],
}

pub struct Body {
    brace: Option<Brace>,
    solved_head: Option<Quat>,
    p: Points,
    last: Points,
    start: Points,
    pub age: f32,
    remainder: f32,
    yaw: Quat,
    width: f32,
    pattern: Option<usize>,
    impulse: Vec3,
    resting: u16,
    supports: u16,
    follow_root: bool,
    travel: Vec3,
    support: usize,
    stagger_jolt: Vec3,
    stagger_release_trim: f32,
    jolt_grace: f32,
    sleep_terrain_hash: u64,
    wall_slump_normal: Vec3,
    agonal: Option<AgonalState>,
    pub impact: Option<(Vec3, f32)>,
}

fn mix_u32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^ (x >> 16)
}

fn hash_unit(seed: u32, salt: u32) -> f32 {
    (mix_u32(seed ^ salt) & 0xFFFF) as f32 / 65536.0
}

fn solids_hash(solids: &[Solid]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mix = |h: &mut u64, bytes: &[u8]| {
        for &b in bytes {
            *h ^= u64::from(b);
            *h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    mix(&mut h, &(solids.len() as u64).to_le_bytes());
    for s in solids {
        for v in [s.min.x, s.min.y, s.min.z, s.max.x, s.max.y, s.max.z] {
            let q = if v.is_finite() {
                (v * 1000.0).round() as i64
            } else {
                i64::MIN
            };
            mix(&mut h, &q.to_le_bytes());
        }
    }
    h
}

fn ease(t: f32, a: f32, b: f32) -> f32 {
    let f = ((t - a) / (b - a)).clamp(0., 1.);
    f * f * (3. - 2. * f)
}

fn basis(p: &Points) -> Quat {
    let up = (p[1] - p[0]).normalize_or(Vec3::Y);
    let z = (p[3] - p[6]).cross(up).normalize_or(Vec3::Z);
    let right = up.cross(z).normalize_or(Vec3::X);
    Quat::from_mat3(&Mat3::from_cols(right, up, right.cross(up))).normalize()
}

impl Body {
    pub fn from_pose(
        mesh: &Palette,
        slim: bool,
        yaw: f32,
        prone: f32,
        phase: f32,
        pattern: Option<u32>,
        impulse: Vec3,
    ) -> Self {
        let impulse = if impulse.is_finite() {
            impulse
        } else {
            Vec3::ZERO
        };
        let yaw = Quat::from_rotation_y(if yaw.is_finite() { yaw } else { 0. });
        let at = |i: usize| yaw * mesh[i].w_axis.truncate();
        let mut p = [Vec3::ZERO; 15];
        p[0] = at(4);
        p[1] = at(2);
        p[2] = (at(0) + at(1)) * 0.5;
        for (i, point) in p.iter_mut().enumerate().skip(3) {
            *point = at(i + 2);
        }
        let mut b = Self {
            p,
            last: p,
            start: p,
            age: 0.,
            remainder: 0.,
            yaw,
            width: if slim { 0.344 } else { 0.375 },
            pattern: pattern.filter(|_| prone < 0.25).map(|k| (k as usize) % STAGGER_COUNT),
            impulse,
            brace: None,
            solved_head: None,
            resting: 0,
            supports: 0,
            follow_root: false,
            travel: Vec3::ZERO,
            support: if (p[11].y - p[14].y).abs() > 0.02 {
                usize::from(p[14].y < p[11].y)
            } else {
                usize::from(phase.cos() < 0.)
            },
            stagger_jolt: Vec3::ZERO,
            stagger_release_trim: 0.,
            jolt_grace: 0.,
            sleep_terrain_hash: 0,
            wall_slump_normal: Vec3::ZERO,
            agonal: None,
            impact: None,
        };
        if b.pattern.is_none() {
            if impulse.length() >= 4.5 {
                b.kick_blast(impulse);
            } else if prone >= 0.25 {
                b.kick_prone_spasm(impulse);
            } else if impulse.length_squared() > 0.01 {
                b.kick_cns_fold(impulse);
            } else {
                b.kick(impulse + yaw * Vec3::new(0.13, 0., -0.44));
            }
        }
        b
    }

    pub fn wake(&mut self) {
        self.resting = 0;
    }

    pub fn shift_origin(&mut self, delta: Vec3) {
        if delta.is_finite() && delta.length_squared() > 1e-8 {
            for (p, last) in self.p.iter_mut().zip(self.last.iter_mut()) {
                *p -= delta;
                *last -= delta;
            }
            if let Some(b) = &mut self.brace {
                b.shoulder -= delta;
                b.elbow -= delta;
                b.glove -= delta;
            }
            if let Some(ag) = &mut self.agonal {
                for ev in ag.events.iter_mut().take(ag.count) {
                    if let Some(anchor) = &mut ev.anchor {
                        for a in anchor.iter_mut() {
                            *a -= delta;
                        }
                    }
                }
            }
            self.wake();
        }
    }

    /// Enables 1-2 deterministic post-landing agonal twitches (0.5..2.6 s after
    /// landing) before final sleep (`resting == 32`).
    pub fn enable_agonal_twitches(&mut self, seed: u32) {
        let h0 = mix_u32(seed ^ 0x9e37_79b9);
        let h1 = mix_u32(seed ^ 0x85eb_ca6b);
        let count = 1 + usize::from((h0 & 1) != 0);
        let kind0 = ((h0 >> 1) % 3) as u8;
        let right0 = ((h0 >> 3) & 1) != 0;
        let delay0 = 0.55 + hash_unit(seed, 0x1111) * 0.70;
        let dur0 = 0.34 + hash_unit(seed, 0x2222) * 0.14;
        let amp0 = 0.055 + hash_unit(seed, 0x3333) * 0.035;

        let kind1 = (kind0 + 1 + ((h1 & 1) as u8)) % 3;
        let right1 = !right0;
        let gap = 0.30 + hash_unit(seed, 0x4444) * 0.38;
        let dur1 = 0.28 + hash_unit(seed, 0x5555) * 0.12;
        let delay1 = (delay0 + dur0 + gap).min(2.35 - dur1);
        let amp1 = (0.042 + hash_unit(seed, 0x6666) * 0.025).min(amp0 * 0.8);

        self.agonal = Some(AgonalState {
            landed_at: None,
            count,
            events: [
                AgonalEvent {
                    delay: delay0,
                    duration: dur0,
                    kind: kind0,
                    right: right0,
                    amp: amp0,
                    anchor: None,
                },
                AgonalEvent {
                    delay: delay1,
                    duration: dur1,
                    kind: kind1,
                    right: right1,
                    amp: amp1,
                    anchor: None,
                },
            ],
        });
        self.resting = self.resting.min(31);
    }

    pub fn feet(&self) -> [Vec3; 2] {
        [self.p[11], self.p[14]]
    }

    pub fn carry_root(&mut self, delta: Vec3) {
        if let Some(k) = self.pattern
            && self.age < (RELEASE[k] - 0.14).max(0.7)
            && delta.is_finite()
        {
            self.travel += self.yaw.inverse() * delta.with_y(0.);
        }
    }

    pub fn follow_server_root(&mut self, late: bool) {
        self.follow_root = true;
        if late {
            self.last = self.p;
            self.impulse = Vec3::ZERO;
        }
    }

    pub fn resume_at(&mut self, palette: &Palette) {
        let at = |i: usize| palette[i].w_axis.truncate();
        self.solved_head = None;
        self.p[0] = at(4);
        self.p[1] = at(2);
        self.p[2] = (at(0) + at(1)) * 0.5;
        for (i, point) in self.p.iter_mut().enumerate().skip(3) {
            *point = at(i + 2);
        }
        self.last = self.p;
        self.resting = 0;
        self.pattern = None;
        self.wall_slump_normal = Vec3::ZERO;
        self.agonal = None;
        self.jolt_grace = 0.;
    }

    pub fn release(&mut self) {
        self.brace = None;
        self.pattern = None;
    }

    // A brief attempt to lift a shoulder and draw the glove inward.
    // The usual joint and terrain constraints still run after this drive.
    pub fn brace(&mut self, right: bool, strength: f32) {
        if self.pattern.is_some() || !self.settled() || !strength.is_finite() {
            return;
        }
        let arm = if right { 3 } else { 6 };
        self.brace = Some(Brace {
            arm,
            since: self.age,
            strength: strength.clamp(0., 1.),
            shoulder: self.p[arm],
            elbow: self.p[arm + 1],
            glove: self.p[arm + 2],
        });
        self.resting = 0;
    }

    pub fn kick(&mut self, impulse: Vec3) {
        if !impulse.is_finite() {
            return;
        }
        self.pattern = None;
        self.brace = None;
        self.agonal = None;
        self.resting = 0;
        let speed = impulse.length();
        let clamped = impulse.clamp_length_max(5.4) * DT;
        // High-energy ballistic head/body shots break the straight-leg stilt singularity
        // immediately: head/neck snap along trajectory while pelvis drops & knees buckle.
        let hard_drop = speed >= 2.25;
        let horiz = impulse.with_y(0.).normalize_or_zero();
        for (i, point) in self.last.iter_mut().enumerate() {
            let weight = match i {
                1 | 2 if hard_drop => 1.42,
                0 | 9 | 12 => if hard_drop { 0.85 } else { 0.62 },
                10 | 11 | 13 | 14 => 0.18,
                _ => 1.,
            };
            *point -= clamped * weight;
            if hard_drop {
                match i {
                    0 | 9 | 12 => *point += Vec3::Y * (2.35 * DT),
                    10 | 13 => {
                        *point += Vec3::Y * (1.55 * DT) - horiz * (0.95 * DT);
                    }
                    _ => {}
                }
            }
        }
    }

    // Instant CNS "sack-of-potatoes" fold: head/neck whip along bullet trajectory
    // while torso knockback is damped, knees buckle forward/out, and pelvis drops
    // straight down onto the victim's own boots.
    fn kick_cns_fold(&mut self, impulse: Vec3) {
        if !impulse.is_finite() {
            return;
        }
        self.pattern = None;
        self.brace = None;
        self.agonal = None;
        self.resting = 0;
        let imp = impulse.clamp_length_max(4.4);
        let fwd = (self.yaw * Vec3::NEG_Z).with_y(0.).normalize_or(Vec3::NEG_Z);
        let right = (self.yaw * Vec3::X).with_y(0.).normalize_or(Vec3::X);
        for (i, last) in self.last.iter_mut().enumerate() {
            let v = match i {
                2 => imp * 1.5 - Vec3::Y * 0.65,
                1 => imp * 1.5 - Vec3::Y * 0.95,
                0 | 9 | 12 => -Vec3::Y * 2.65,
                3 => right * 0.25 - Vec3::Y * 1.35,
                6 => -right * 0.25 - Vec3::Y * 1.35,
                4 | 5 => right * 0.38 - Vec3::Y * 0.85,
                7 | 8 => -right * 0.38 - Vec3::Y * 0.85,
                10 => fwd * 1.30 + right * 0.45 - Vec3::Y * 1.85,
                13 => fwd * 1.30 - right * 0.45 - Vec3::Y * 1.85,
                _ => Vec3::ZERO,
            };
            *last -= v * DT;
        }
    }

    // Prone death spasm: brief localized jolt along bullet impulse, head drops
    // cleanly to ground, limbs relax outward.
    fn kick_prone_spasm(&mut self, impulse: Vec3) {
        if !impulse.is_finite() {
            return;
        }
        self.pattern = None;
        self.brace = None;
        self.agonal = None;
        self.resting = 0;
        let imp = impulse.clamp_length_max(2.4);
        let has_imp = imp.length_squared() > 0.01;
        let right = (self.yaw * Vec3::X).with_y(0.).normalize_or(Vec3::X);
        let jitter = if has_imp { 0.22 } else { 0.0 };
        for (i, last) in self.last.iter_mut().enumerate() {
            let v = match i {
                2 => imp * 0.45 - Vec3::Y * 1.65,
                0 | 1 => imp * 0.55 + Vec3::Y * jitter,
                3 => imp * 0.40 + right * 0.28 + Vec3::Y * (jitter * 0.6),
                6 => imp * 0.40 - right * 0.28 + Vec3::Y * (jitter * 0.6),
                4 | 5 => imp * 0.25 + right * 0.48 - Vec3::Y * 0.55,
                7 | 8 => imp * 0.25 - right * 0.48 - Vec3::Y * 0.55,
                10 | 11 => imp * 0.22 + right * 0.30 - Vec3::Y * 0.40,
                13 | 14 => imp * 0.22 - right * 0.30 - Vec3::Y * 0.40,
                _ => imp * 0.30 - Vec3::Y * 0.35,
            };
            *last -= v * DT;
        }
    }

    /// High-energy explosive / grenade launch: throws the torso and spreads limbs into an
    /// airborne tumble clearly distinct from bullet drops.
    pub fn kick_blast(&mut self, impulse: Vec3) {
        if !impulse.is_finite() {
            return;
        }
        self.pattern = None;
        self.brace = None;
        self.agonal = None;
        self.wall_slump_normal = Vec3::ZERO;
        self.resting = 0;
        let base = impulse.clamp_length_max(8.5);
        let dir = base.with_y(0.).normalize_or(Vec3::Z);
        let side = Vec3::Y.cross(dir).normalize_or(Vec3::X);
        let lift = Vec3::Y * (1.2 + base.y.max(0.) * 0.35);
        for (i, point) in self.last.iter_mut().enumerate() {
            let extra = match i {
                1 | 2 => dir * 1.45 + lift * 0.95,
                3..=5 => side * 1.85 + lift * 1.15 + dir * 0.6,
                6..=8 => -side * 1.85 + lift * 1.15 + dir * 0.6,
                10 | 11 => side * 0.85 - dir * 0.55 + lift * 0.45,
                13 | 14 => -side * 0.85 - dir * 0.55 + lift * 0.45,
                _ => lift * 0.65,
            };
            let weight = match i {
                0 => 0.85,
                1 | 2 => 1.12,
                _ => 0.96,
            };
            *point -= (base * weight + extra) * DT;
        }
    }

    /// Projects a local hit point onto the nearest of the 15 Verlet joints and
    /// applies a localized finishing-shot jolt (1.15x hit joint, 0.45x immediate
    /// skeleton neighbors, 0.04x distant joints, bounded to 2.6 m/s with grounded
    /// micro-kick +0.18/+0.06 Y and a 110 ms `jolt_grace` velocity-clamp window).
    pub fn hit_joint_impulse(&mut self, local_hit: Vec3, impulse: Vec3, interrupt_stagger: bool) {
        if !local_hit.is_finite() || !impulse.is_finite() {
            return;
        }
        let was_stagger = self.pattern.is_some();
        if was_stagger {
            if interrupt_stagger {
                self.pattern = None;
                self.brace = None;
            } else {
                let local = self.yaw.inverse() * impulse.with_y(0.);
                self.stagger_jolt = (self.stagger_jolt + local * 0.12).clamp_length_max(0.26);
                self.stagger_release_trim = (self.stagger_release_trim + 0.24).min(0.65);
                return;
            }
        }
        let mut hit_idx = 0usize;
        let mut best_d2 = f32::INFINITY;
        for (i, &pt) in self.p.iter().enumerate() {
            let d2 = pt.distance_squared(local_hit);
            if d2 < best_d2 {
                best_d2 = d2;
                hit_idx = i;
            }
        }
        let grounded = self.supports != 0;
        let mut imp = impulse.clamp_length_max(2.6);
        if grounded {
            imp.y = 0.;
        }
        let neighbors = JOINT_NEIGHBORS[hit_idx];
        for (i, last) in self.last.iter_mut().enumerate() {
            let dv = if i == hit_idx {
                imp * 1.15 + Vec3::Y * 0.18
            } else if neighbors.contains(&i) {
                imp * 0.45 + Vec3::Y * 0.06
            } else {
                imp * 0.04
            };
            *last -= dv * DT;
        }
        if was_stagger {
            self.last[10] += Vec3::Y * (0.85 * DT);
            self.last[13] += Vec3::Y * (0.85 * DT);
        }
        self.jolt_grace = 0.11;
        self.agonal = None;
        self.wake();
    }

    /// Applies a visible ballistic jolt from a follow-up shot (`добивание`) while staggering
    /// or after collapsing. Repeated shots on corpses wake and rock the struck region every time.
    pub fn hit_jolt(
        &mut self,
        impulse: Vec3,
        zone: crate::BodyZone,
        side: u8,
        interrupt_stagger: bool,
    ) {
        if !impulse.is_finite() {
            return;
        }
        if self.pattern.is_some() {
            if interrupt_stagger {
                self.kick(impulse.clamp_length_max(3.6) + Vec3::Y * 0.35);
                self.twitch(zone, side);
            } else {
                let local = self.yaw.inverse() * impulse.with_y(0.);
                self.stagger_jolt = (self.stagger_jolt + local * 0.11).clamp_length_max(0.24);
                self.stagger_release_trim = (self.stagger_release_trim + 0.24).min(0.65);
            }
            return;
        }
        self.agonal = None;
        self.resting = 0;
        self.twitch(zone, side);
        let kick_v = impulse.clamp_length_max(2.6) * DT;
        for (i, point) in self.last.iter_mut().enumerate() {
            let weight = match (zone, i) {
                (crate::BodyZone::Head, 1 | 2)
                | (crate::BodyZone::Thorax, 0 | 1 | 3 | 6)
                | (crate::BodyZone::Stomach, 0 | 1 | 9 | 12)
                | (crate::BodyZone::RightArm, 3..=5)
                | (crate::BodyZone::LeftArm, 6..=8)
                | (crate::BodyZone::RightLeg, 9..=11)
                | (crate::BodyZone::LeftLeg, 12..=14) => 1.15,
                _ => 0.42,
            };
            *point -= kick_v * weight;
        }
    }

    // Bodycam death & stagger choreography across 18 distinct patterns (0..=17).
    fn stagger(&self, k: usize) -> Points {
        if k >= 3 {
            return self.stagger_extended(k);
        }
        let t = self.age;
        let s = [1., -1., 1.][k];
        let reach = ease(t, 0., 0.28);
        let step = ease(t, 0.18, 0.53);
        let recover = ease(t, 0.44, 0.79);
        let buckle = ease(t, RELEASE[k] - 0.38, RELEASE[k] + 0.12);
        let sway = s * ([0.13, 0.19, 0.04][k] * step - 0.09 * recover + 0.20 * buckle)
            + self.stagger_jolt.x * 0.65;
        let drop = [0.12, 0.16, 0.24][k] * reach - 0.065 * recover + [0.24, 0.21, 0.10][k] * buckle;
        let pitch = -0.26 * reach + 0.13 * recover + [-0.50, 0.47, -0.65][k] * buckle
            + self.stagger_jolt.z * 1.1;
        let twist = Quat::from_rotation_z(-0.74 * sway)
            * Quat::from_rotation_y(s * (0.14 * step - 0.28 * buckle));
        let spine = twist * Quat::from_rotation_x(pitch);
        let mut p = [Vec3::ZERO; 15];
        let hip = Vec3::new(
            sway,
            0.745 - drop,
            // Shift weight past planted feet as both knees buckle. Otherwise
            // the knees rise into the folded arms just before release.
            [0.09, 0.15, 0.02][k] * step
                - 0.07 * buckle
                - if k == 2 {
                    0.365 * ease(t, 0.52, 0.91)
                } else {
                    0.0
                },
        );
        let neck = hip + spine * Vec3::Y * 0.75;
        p[0] = hip;
        p[1] = neck;
        p[2] = neck + spine * Quat::from_rotation_x(-0.36 * reach) * Vec3::Y * 0.235;
        for (i, side) in [1., -1.].into_iter().enumerate() {
            let l = 9 + i * 3;
            let root = hip + twist * Vec3::X * side * 0.125;
            let mut foot = Vec3::new(0.145 * side, 0.013, 0.);
            if side == s {
                foot += Vec3::new(
                    side * 0.19 * step,
                    0.095 * (std::f32::consts::PI * step).sin(),
                    [0.21, 0.32, -0.18][k] * step,
                );
            } else {
                foot.z = -0.11 * recover;
            }
            if k == 2 {
                foot.y += 0.095 * ease(t, 0.59, 0.93);
            }
            let knee = solve_two_bone_ik(
                root,
                foot,
                root + Vec3::new(side * 0.26, 0., -1.),
                0.375,
                0.375,
            );
            p[l..l + 3].copy_from_slice(&[root, knee, foot]);

            let a = 3 + i * 3;
            let shoulder = neck + spine * Vec3::X * side * self.width;
            let delay = [[0.13, 0.01], [0., 0.15], [0.04, 0.07]][k][i];
            let f = ease(t, delay, delay + 0.34);
            let high = if k == 1 { i == 0 } else { i == 1 };
            let contact = if high {
                Vec3::new(-0.078, -0.185, -0.258)
            } else {
                Vec3::new(0.062, -0.406, -0.292)
            };
            let hang = Vec3::new(side * (self.width + 0.04), -0.708, -0.115);
            let mut target = hang.lerp(contact, f);
            target.z -= 0.192 * (std::f32::consts::PI * f).sin();
            let hand = neck + spine * target;
            let pole = shoulder + spine * Vec3::new(side * 0.64, -0.82, -0.12);
            let elbow = solve_two_bone_ik(shoulder, hand, pole, 0.375, 0.375);
            p[a..a + 3].copy_from_slice(&[shoulder, elbow, hand]);
        }
        let blend = ease(t, 0., 0.19);
        for (i, v) in p.iter_mut().enumerate() {
            *v = self.start[i].lerp(self.yaw * *v, blend);
        }
        // Keep the loaded sole fixed in world space. Land the opposite boot
        // half a step ahead, then alternate by distance, not by render frames.
        let distance = self.travel.length();
        if distance > 0.0001 && t < 0.70 {
            let dir = self.travel / distance;
            let stride = 0.46 - 0.19 * dir.x.abs();
            let phase = distance / stride;
            let weight = 1. - ease(t, 0.36, 0.70);
            for (i, side) in [1., -1.].into_iter().enumerate() {
                let l = 9 + i * 3;
                let start = self.yaw.inverse() * self.start[l + 2];
                let lead = i != self.support;
                let offset = if lead { 0.5 } else { -0.5 };
                let cycle = ((phase - offset) / 2.).floor().max(0.);
                let landed = offset + cycle * 2.;
                let swing = (phase - landed - 1.).clamp(0., 1.);
                let at = |s: f32| Vec3::new(0.13 * side, 0.016, 0.) + dir * (s * stride);
                let mut foot = if lead && phase < 0.5 {
                    let u = phase * 2.;
                    let mut q = start.lerp(at(1.), ease(u, 0., 1.));
                    q.y += 0.075 * (std::f32::consts::PI * u).sin();
                    q
                } else {
                    let anchor = if landed < 0. { start } else { at(landed + 0.5) };
                    let mut q = anchor.lerp(at(landed + 2.5), ease(swing, 0., 1.));
                    q.y += 0.125 * (std::f32::consts::PI * swing).sin();
                    q
                };
                foot -= self.travel;
                foot.x = side * (side * foot.x).clamp(0.046, 0.32);
                let hip = p[l];
                let target = p[l + 2].lerp(self.yaw * foot, weight);
                let target = hip + (target - hip).clamp_length_max(0.75);
                p[l + 1] = solve_two_bone_ik(
                    hip,
                    target,
                    hip + self.yaw * Vec3::new(side * 0.26, 0., -1.),
                    0.375,
                    0.375,
                );
                p[l + 2] = target;
            }
        }
        p
    }

    // Patterns 3..=17: face-plant, heart-clutch stagger-run, back-shot arch,
    // front heel-stagger, flank twists, gut-shot kneel, leg-sweep, throat clutch,
    // shoulder-spin pivot, delayed shock, crouched collapse, back-shot sprint trip,
    // supine stagger-reach, and spine-shock rigid drop.
    fn stagger_extended(&self, k: usize) -> Points {
        let t = self.age;
        let rel = RELEASE[k];
        let shock = ease(t, 0.0, 0.22);
        let mid = ease(t, 0.20, (rel * 0.68).max(0.28));
        let end = ease(t, (rel - 0.34).max(0.08), rel + 0.08);
        let jx = self.stagger_jolt.x;
        let jz = self.stagger_jolt.z;

        let (sway, drop, hip_z, pitch, yaw_twist, head_pitch, foot_l, foot_r, hand_r, hand_l) =
            match k {
                // 3: Sprint face-plant (legs cut out, pitches straight onto face)
                3 => (
                    0.04 * mid + jx * 0.6,
                    0.11 * shock + 0.16 * end,
                    -0.10 * shock - 0.16 * end,
                    -0.30 * shock - 0.42 * end + jz,
                    0.08 * end,
                    -0.24 * shock,
                    Vec3::new(-0.18, 0.016, 0.16 * shock + 0.16 * end),
                    Vec3::new(0.18, 0.016, 0.08 * shock + 0.20 * end),
                    Vec3::new(self.width + 0.26 * shock, -0.32 + 0.18 * end, -0.32 - 0.14 * end),
                    Vec3::new(-self.width - 0.26 * shock, -0.34 + 0.16 * end, -0.30 - 0.14 * end),
                ),
                // 4: Heart-clutch stagger-run (stride/knee driven purely by self.travel,
                // getting lower with each decaying step, hands clutching heart, knee buckle at end)
                4 => {
                    let travel_dist = self.travel.length();
                    let stumble_prog = ease(t, 0.12, rel - 0.28);
                    let step_decay = (1.0 - ease(t, 0.50, rel - 0.16)).clamp(0.18, 1.0);
                    let step_phase = travel_dist / 0.50;
                    let gait_sway = if travel_dist > 0.001 {
                        (step_phase * std::f32::consts::PI).sin() * 0.085 * step_decay
                    } else {
                        0.0
                    };
                    let gait_bob = if travel_dist > 0.001 {
                        (step_phase * std::f32::consts::PI).cos().abs() * 0.028 * step_decay
                    } else {
                        0.0
                    };
                    (
                        gait_sway + 0.12 * end + jx,
                        0.09 * shock + 0.06 * stumble_prog + gait_bob + 0.18 * end,
                        -0.08 * shock - 0.06 * stumble_prog - 0.12 * end,
                        -0.25 * shock - 0.10 * stumble_prog - 0.36 * end + jz * 1.2,
                        -0.14 * shock + 0.14 * gait_sway + 0.22 * end,
                        -0.35 * shock - 0.16 * end,
                        Vec3::new(-0.19, 0.016 + 0.03 * end, -0.06 * stumble_prog),
                        Vec3::new(0.19, 0.016 + 0.03 * end, 0.06 * stumble_prog),
                        // Both hands snap immediately over left chest / heart
                        Vec3::new(-0.075, -0.195, -0.275),
                        Vec3::new(-0.025, -0.325, -0.285),
                    )
                }
                // 5: Back-shot spine arch & forward pitch
                5 => {
                    let arch = shock * (1.0 - ease(t, 0.24, 0.58));
                    let flail = ease(t, 0.0, 0.28) * (1.0 - 0.35 * end);
                    (
                        -0.08 * mid + 0.12 * end + jx,
                        0.06 * shock + 0.26 * end,
                        -0.10 * mid - 0.20 * end,
                        0.38 * arch - 0.72 * end + jz,
                        0.18 * arch - 0.14 * end,
                        0.42 * arch - 0.35 * end,
                        Vec3::new(
                            -0.18,
                            0.02 + 0.07 * (std::f32::consts::PI * mid).sin(),
                            -0.12 * mid + 0.18 * end,
                        ),
                        Vec3::new(0.18 + 0.08 * end, 0.02, 0.14 * mid + 0.18 * end),
                        Vec3::new(self.width + 0.34 * flail, -0.32 + 0.26 * flail, -0.05 - 0.22 * end),
                        Vec3::new(-self.width - 0.32 * flail, -0.36 + 0.24 * flail, -0.05 - 0.22 * end),
                    )
                }
                // 6: Front knockback & heel-stagger (reels 2 steps backward onto heels)
                6 => {
                    let s1 = ease(t, 0.08, 0.48);
                    let s2 = ease(t, 0.46, 0.88);
                    (
                        0.11 * s1 - 0.14 * s2 + jx,
                        0.09 * shock + 0.22 * end,
                        0.14 * s1 + 0.16 * s2 + 0.12 * end,
                        0.42 * shock + 0.34 * end + jz,
                        -0.18 * s1 + 0.22 * s2,
                        0.46 * shock + 0.18 * end,
                        Vec3::new(
                            -0.18 - 0.08 * s2,
                            0.02 + 0.08 * (std::f32::consts::PI * s2).sin(),
                            0.26 * s2,
                        ),
                        Vec3::new(
                            0.18 + 0.08 * s1,
                            0.02 + 0.08 * (std::f32::consts::PI * s1).sin(),
                            0.24 * s1,
                        ),
                        Vec3::new(self.width + 0.28 * shock, -0.34 + 0.18 * shock, -0.22 * shock),
                        Vec3::new(-self.width - 0.24 * shock, -0.40 + 0.14 * shock, -0.18 * shock),
                    )
                }
                // 7 / 8: Left / Right flank twist away from shot & collapse onto opposite side
                7 | 8 => {
                    let dir = if k == 7 { 1.0 } else { -1.0 };
                    let sway_f = dir * (0.12 * shock + 0.16 * end) + jx;
                    let yaw_f = dir * (0.36 * shock + 0.42 * end);
                    let foot_rot = Quat::from_rotation_y(yaw_f * 0.75);
                    let base = Vec3::new(sway_f * 0.6, 0., 0.);
                    let clutch_side = Vec3::new(-dir * 0.14, -0.34, -0.265);
                    let reach_out = Vec3::new(dir * (self.width + 0.28 * mid), -0.38, -0.14);
                    let (hr, hl) = if k == 7 {
                        (reach_out, clutch_side)
                    } else {
                        (clutch_side, reach_out)
                    };
                    (
                        sway_f,
                        0.14 * shock + 0.24 * end,
                        -0.06 * mid,
                        -0.22 * shock - 0.28 * end + jz,
                        yaw_f,
                        -0.20 * shock,
                        base + foot_rot
                            * Vec3::new(-0.18, 0.02 + 0.06 * (std::f32::consts::PI * mid).sin(), 0.08 * dir),
                        base + foot_rot * Vec3::new(0.18, 0.02, -0.08 * dir),
                        hr,
                        hl,
                    )
                }
                // 9: Gut-shot double-over, kneel & fetal roll
                9 => {
                    let kneel = ease(t, 0.28, 0.80);
                    (
                        0.06 * kneel + 0.14 * end + jx,
                        0.12 * shock + 0.16 * kneel + 0.06 * end,
                        -0.10 * shock - 0.10 * kneel,
                        -0.38 * shock - 0.20 * kneel - 0.10 * end + jz,
                        0.10 * kneel + 0.28 * end,
                        -0.44 * shock - 0.16 * kneel,
                        Vec3::new(-0.19 + 0.04 * end, 0.02 + 0.04 * kneel, 0.26 * kneel),
                        Vec3::new(0.19 + 0.16 * end, 0.02 + 0.04 * kneel, 0.24 * kneel),
                        Vec3::new(0.05, -0.40, -0.285),
                        Vec3::new(-0.05, -0.42, -0.285),
                    )
                }
                // 10: Leg-sweep buckle & spin
                10 => {
                    let sweep = ease(t, 0.0, 0.42);
                    let sway_f = -0.14 * sweep - 0.12 * end + jx;
                    let hip_zf = 0.12 * sweep + 0.14 * end;
                    let yaw_f = -0.52 * sweep - 0.42 * end;
                    let foot_rot = Quat::from_rotation_y(yaw_f * 0.80);
                    let base = Vec3::new(sway_f * 0.65, 0., hip_zf * 0.4);
                    (
                        sway_f,
                        0.18 * sweep + 0.22 * end,
                        hip_zf,
                        0.20 * sweep + 0.30 * end + jz,
                        yaw_f,
                        -0.25 * sweep,
                        base + foot_rot * Vec3::new(-0.18, 0.02, 0.06 * sweep),
                        base + foot_rot
                            * Vec3::new(
                                0.24 + 0.12 * sweep,
                                0.08 * (std::f32::consts::PI * sweep).sin() + 0.03,
                                -0.24 * sweep,
                            ),
                        Vec3::new(0.24, -0.42, -0.24),
                        Vec3::new(-self.width - 0.24 * sweep, -0.34, -0.10),
                    )
                }
                // 11: Throat / collar arterial clutch (hands snap to throat, head back,
                // 1-2 blind steps, knees buckle backward)
                11 => {
                    let s1 = ease(t, 0.18, 0.62);
                    let s2 = ease(t, 0.58, 1.02);
                    (
                        0.10 * s1 - 0.12 * s2 - 0.14 * end + jx,
                        0.05 * shock + 0.09 * s2 + 0.24 * end,
                        0.08 * s1 + 0.10 * s2 + 0.14 * end,
                        0.22 * shock + 0.14 * s2 + 0.36 * end + jz,
                        -0.16 * s1 + 0.20 * s2 - 0.18 * end,
                        0.44 * shock + 0.18 * mid,
                        Vec3::new(
                            -0.18 - 0.08 * end,
                            0.018 + 0.075 * (std::f32::consts::PI * s2).sin(),
                            0.20 * s2,
                        ),
                        Vec3::new(
                            0.18,
                            0.018 + 0.075 * (std::f32::consts::PI * s1).sin(),
                            -0.16 * s1 + 0.14 * s2,
                        ),
                        Vec3::new(0.055, -0.055, -0.268),
                        Vec3::new(-0.065, -0.085, -0.272),
                    )
                }
                // 12: Shoulder-spin pivot drop (hit shoulder yanks back, ~110 deg spiral pivot)
                12 => {
                    let spin = ease(t, 0.02, rel - 0.06);
                    let sway_f = -0.10 * shock - 0.14 * end + jx;
                    let hip_zf = 0.08 * shock + 0.14 * end;
                    let yaw_f = -1.90 * spin;
                    let foot_rot = Quat::from_rotation_y(yaw_f * 0.92);
                    let base = Vec3::new(sway_f * 0.85, 0., hip_zf * 0.6);
                    (
                        sway_f,
                        0.10 * shock + 0.14 * mid + 0.20 * end,
                        hip_zf,
                        0.18 * shock + 0.34 * end + jz,
                        yaw_f,
                        0.22 * shock - 0.14 * end,
                        base + foot_rot * Vec3::new(-0.18, 0.016, 0.02),
                        base + foot_rot
                            * Vec3::new(
                                0.20,
                                0.016 + 0.08 * (std::f32::consts::PI * spin).sin(),
                                0.22 * spin,
                            ),
                        Vec3::new(
                            self.width + 0.28 * shock,
                            -0.30 + 0.16 * shock,
                            0.14 * shock + 0.10 * end,
                        ),
                        Vec3::new(0.08, -0.18, -0.285),
                    )
                }
                // 13: Delayed shock "Pause & Crumple" (0.25 s stunned freeze/flinch,
                // heavy glance down at chest, slow single step, quiet crumple downward)
                13 => {
                    let flinch = ease(t, 0.0, 0.10) * (1.0 - 0.5 * ease(t, 0.10, 0.25));
                    let glance = ease(t, 0.25, 0.72);
                    let step = ease(t, 0.58, 1.08);
                    let crumple = ease(t, 0.98, rel + 0.06);
                    let wrap = -0.192 * (std::f32::consts::PI * glance).sin();
                    let hr = Vec3::new(self.width + 0.02, -0.66, -0.14)
                        .lerp(Vec3::new(-0.04, -0.26, -0.28), glance)
                        + Vec3::new(0., 0., wrap);
                    let hl = Vec3::new(-self.width - 0.04, -0.66, -0.14)
                        .lerp(Vec3::new(-self.width + 0.06, -0.44, -0.26), glance)
                        + Vec3::new(0., 0., wrap * 0.5);
                    (
                        -0.05 * step + 0.09 * crumple + jx,
                        0.02 * flinch + 0.06 * glance + 0.09 * step + 0.20 * crumple,
                        0.03 * flinch - 0.08 * step - 0.10 * crumple,
                        0.08 * flinch - 0.18 * glance - 0.34 * crumple + jz,
                        -0.06 * flinch + 0.12 * step - 0.10 * crumple,
                        0.06 * flinch - 0.48 * glance - 0.16 * crumple,
                        Vec3::new(-0.18, 0.016, 0.12 * crumple),
                        Vec3::new(
                            0.19,
                            0.016 + 0.06 * (std::f32::consts::PI * step).sin(),
                            -0.16 * step + 0.16 * crumple,
                        ),
                        hr,
                        hl,
                    )
                }
                // 14: Crouched / cover collapse (stays low <= 0.62 m, low recoil, elbow brace, roll)
                14 => {
                    let recoil = ease(t, 0.0, 0.24);
                    let roll = ease(t, 0.24, rel + 0.06);
                    let sway_f = 0.12 * recoil + 0.14 * roll + jx;
                    let hip_zf = 0.12 + 0.14 * recoil + 0.14 * roll;
                    let yaw_f = -0.24 * recoil - 0.28 * roll;
                    let foot_rot = Quat::from_rotation_y(yaw_f * 0.75);
                    let base = Vec3::new(sway_f * 0.75, 0., hip_zf * 0.35);
                    (
                        sway_f,
                        0.205 + 0.09 * recoil + 0.14 * roll,
                        hip_zf,
                        0.14 * recoil + 0.30 * roll + jz,
                        yaw_f,
                        0.16 * recoil - 0.12 * roll,
                        base + foot_rot * Vec3::new(-0.19, 0.016, -0.10),
                        base + foot_rot * Vec3::new(0.20, 0.016, 0.10),
                        Vec3::new(self.width + 0.26, -0.40, 0.12 + 0.12 * roll),
                        Vec3::new(-0.08, -0.20, -0.28),
                    )
                }
                // 15: Back-shot sprint trip & skid (sharp spine arch + toe trip into forward skid)
                15 => {
                    let arch = shock * (1.0 - ease(t, 0.16, 0.42));
                    let trip = ease(t, 0.14, 0.48);
                    let skid = ease(t, 0.38, rel + 0.06);
                    (
                        -0.06 * arch + 0.10 * skid + jx,
                        0.04 * arch + 0.12 * trip + 0.17 * skid,
                        -0.12 * trip - 0.16 * skid,
                        0.32 * arch - 0.34 * trip - 0.38 * skid + jz,
                        0.14 * arch - 0.16 * skid,
                        0.34 * arch - 0.38 * skid,
                        Vec3::new(
                            -0.18,
                            0.016 + 0.09 * (std::f32::consts::PI * trip).sin(),
                            0.24 * trip + 0.14 * skid,
                        ),
                        Vec3::new(0.19, 0.016, -0.14 * trip + 0.20 * skid),
                        Vec3::new(
                            self.width + 0.28 * arch + 0.18 * skid,
                            -0.28 + 0.14 * arch - 0.08 * skid,
                            -0.10 - 0.34 * skid,
                        ),
                        Vec3::new(
                            -self.width - 0.26 * arch - 0.16 * skid,
                            -0.32 + 0.14 * arch - 0.08 * skid,
                            -0.08 - 0.32 * skid,
                        ),
                    )
                }
                // 16: Supine stagger-reach ("Last Step Back" — step back, arm reaches behind,
                // sits back onto pelvis then head/shoulders drop back)
                16 => {
                    let step_back = ease(t, 0.08, 0.56);
                    let sit = ease(t, 0.48, rel + 0.06);
                    (
                        -0.10 * step_back + 0.08 * sit + jx,
                        0.08 * shock + 0.14 * step_back + 0.20 * sit,
                        0.14 * step_back + 0.20 * sit,
                        0.26 * shock + 0.22 * step_back + 0.28 * sit + jz,
                        -0.24 * step_back - 0.18 * sit,
                        0.32 * shock + 0.22 * sit,
                        Vec3::new(-0.19, 0.016, -0.14 * sit),
                        Vec3::new(
                            0.19,
                            0.016 + 0.08 * (std::f32::consts::PI * step_back).sin(),
                            0.28 * step_back,
                        ),
                        Vec3::new(self.width + 0.18, -0.42 - 0.08 * sit, 0.20 + 0.14 * sit),
                        Vec3::new(-self.width - 0.14, -0.22, -0.32),
                    )
                }
                // 17: Spine-shock rigid drop (0.18 s tonic stiffening with clenched arms,
                // then sudden limp timber drop)
                _ => {
                    let tonic = ease(t, 0.0, 0.10) * (1.0 - ease(t, 0.18, 0.34));
                    let timber = ease(t, 0.20, rel + 0.04);
                    (
                        0.04 * tonic + 0.16 * timber + jx,
                        -0.01 * tonic + 0.26 * timber,
                        -0.02 * tonic - 0.14 * timber,
                        0.16 * tonic - 0.56 * timber + jz,
                        0.04 * tonic + 0.14 * timber,
                        0.22 * tonic - 0.18 * timber,
                        Vec3::new(-0.18, 0.016, 0.08 * timber),
                        Vec3::new(0.18 + 0.10 * timber, 0.016, 0.08 * timber),
                        Vec3::new(self.width - 0.06, -0.32, -0.28)
                            .lerp(Vec3::new(self.width + 0.16, -0.52, -0.22), timber),
                        Vec3::new(-self.width + 0.06, -0.32, -0.28)
                            .lerp(Vec3::new(-self.width - 0.16, -0.52, -0.22), timber),
                    )
                }
            };

        let twist = Quat::from_rotation_z(-0.78 * sway) * Quat::from_rotation_y(yaw_twist);
        let spine = twist * Quat::from_rotation_x(pitch);
        let mut p = [Vec3::ZERO; 15];
        let hip = Vec3::new(sway, (0.745 - drop).max(0.28), hip_z);
        let neck = hip + spine * Vec3::Y * 0.75;
        p[0] = hip;
        p[1] = neck;
        p[2] = neck + spine * Quat::from_rotation_x(head_pitch) * Vec3::Y * 0.235;

        let feet = [foot_r, foot_l];
        let hands = [hand_r, hand_l];
        let knee_rot = Quat::from_rotation_y(yaw_twist * 0.85);
        for (i, side) in [1., -1.].into_iter().enumerate() {
            let l = 9 + i * 3;
            let root = hip + twist * Vec3::X * side * 0.125;
            let foot = feet[i];
            let mut knee = solve_two_bone_ik(
                root,
                foot,
                root + knee_rot * Vec3::new(side * 0.24, 0., -1.),
                0.375,
                0.375,
            );
            knee.y = knee.y.max(0.14);
            p[l..l + 3].copy_from_slice(&[root, knee, foot]);

            let a = 3 + i * 3;
            let shoulder = neck + spine * Vec3::X * side * self.width;
            let f = ease(t, 0.02 * i as f32, 0.26 + 0.04 * i as f32);
            let hang = Vec3::new(side * (self.width + 0.04), -0.708, -0.115);
            let mut target = hang.lerp(hands[i], f);
            let arc = (std::f32::consts::PI * f).sin();
            if hands[i].z <= 0.02 {
                // Arc forearm cleanly around front of torso so arms never clip through chest.
                target.z -= 0.192 * arc;
            } else {
                // Reaching behind torso (e.g. supine brace): swing outward around ribs.
                target.x += side * 0.14 * arc;
            }
            if target.y > -0.78 && target.y < 0.08 {
                let horiz = Vec3::new(target.x, 0., target.z);
                let r = horiz.length();
                if r < 0.265 {
                    let dir = if r > 1e-4 {
                        horiz / r
                    } else if hands[i].z <= 0.02 {
                        Vec3::NEG_Z
                    } else {
                        Vec3::X * side
                    };
                    target.x = dir.x * 0.265;
                    target.z = dir.z * 0.265;
                }
            }
            let hand = neck + spine * target;
            let pole_local = if hands[i].z > 0.08 {
                Vec3::new(side * 0.68, -0.62, 0.32)
            } else {
                Vec3::new(side * 0.64, -0.82, -0.12)
            };
            let pole = shoulder + spine * pole_local;
            let elbow = solve_two_bone_ik(shoulder, hand, pole, 0.375, 0.375);
            p[a..a + 3].copy_from_slice(&[shoulder, elbow, hand]);
        }
        let blend = ease(t, 0., if k == 14 { 0.10 } else { 0.16 });
        for (i, v) in p.iter_mut().enumerate() {
            *v = self.start[i].lerp(self.yaw * *v, blend);
        }
        // Keep planted foot world-anchored during early travel on walking/running falls.
        let distance = self.travel.length();
        let carry_end = match k {
            4 => rel - 0.16,
            9 => 0.45,
            11 | 13 => 0.65,
            15 => 0.38,
            10 | 14 | 17 => 0.0,
            _ => 0.55,
        };
        if distance > 0.0001 && t < carry_end {
            let dir = self.travel / distance;
            let stride = 0.50 - 0.16 * dir.x.abs();
            let phase = distance / stride;
            let weight = 1. - ease(t, (carry_end - 0.32).max(0.15), carry_end);
            let lift_scale = if k == 4 {
                (1.0 - 0.55 * ease(t, 0.35, carry_end)).max(0.35)
            } else {
                1.0
            };
            for (i, side) in [1., -1.].into_iter().enumerate() {
                let l = 9 + i * 3;
                let start = self.yaw.inverse() * self.start[l + 2];
                let lead = i != self.support;
                let offset = if lead { 0.5 } else { -0.5 };
                let cycle = ((phase - offset) / 2.).floor().max(0.);
                let landed = offset + cycle * 2.;
                let swing = (phase - landed - 1.).clamp(0., 1.);
                let at = |s: f32| Vec3::new(0.16 * side, 0.025, 0.) + dir * (s * stride);
                let mut foot = if lead && phase < 0.5 {
                    let u = phase * 2.;
                    let mut q = start.lerp(at(1.), ease(u, 0., 1.));
                    q.y += 0.08 * lift_scale * (std::f32::consts::PI * u).sin();
                    q
                } else {
                    let anchor = if landed < 0. { start } else { at(landed + 0.5) };
                    let mut q = anchor.lerp(at(landed + 2.5), ease(swing, 0., 1.));
                    q.y += 0.13 * lift_scale * (std::f32::consts::PI * swing).sin();
                    q
                };
                foot -= self.travel;
                foot.x = side * (side * foot.x).clamp(0.135, 0.34);
                let hip_j = p[l];
                let target = p[l + 2].lerp(self.yaw * foot, weight);
                let target = hip_j + (target - hip_j).clamp_length_max(0.75);
                let mut knee = solve_two_bone_ik(
                    hip_j,
                    target,
                    hip_j + self.yaw * Vec3::new(side * 0.26, 0., -1.),
                    0.375,
                    0.375,
                );
                knee.y = knee.y.max(0.14);
                p[l + 1] = knee;
                p[l + 2] = target;
            }
        }
        constrain_legs(&mut p, self.width);
        p
    }

    pub fn bounds(&self, dt: f32) -> (Vec3, Vec3) {
        let margin = Vec3::splat(0.39 + 6. * dt.clamp(0., 0.25));
        let lo = self.p.into_iter().fold(self.p[0], Vec3::min);
        let hi = self.p.into_iter().fold(self.p[0], Vec3::max);
        (lo - margin, hi + margin)
    }

    pub fn twitch(&mut self, zone: crate::BodyZone, side: u8) {
        use crate::BodyZone::*;
        let (a, b) = match zone {
            Head => (2, 1),
            Thorax => (1, 0),
            Stomach => (0, 1),
            RightArm => (4, 5),
            LeftArm => (7, 8),
            RightLeg => (10, 11),
            LeftLeg => (13, 14),
        };
        let axis = basis(&self.p)
            * match side {
                0 => Vec3::Z,
                1 => Vec3::NEG_Z,
                2 => Vec3::NEG_X,
                _ => Vec3::X,
            };
        self.resting = 0;
        // Bound repeated pulses independently of the input rate.
        let dv = Vec3::Y * 1.28 + axis.with_y(0.) * 0.62;
        for (i, w) in [(a, 1.), (b, 0.92)] {
            let v = self.p[i] - self.last[i];
            let amount = (w * DT - v.dot(dv) / dv.length_squared()).clamp(0., DT);
            self.last[i] -= dv * amount;
        }
    }

    /// Use a height field when no collision boxes are available.
    pub fn advance(&mut self, dt: f32, ground: impl FnMut(Vec3) -> Option<f32>) {
        self.advance_inner(dt, ground, &[]);
    }
    pub fn advance_on(&mut self, dt: f32, solids: &[Solid]) {
        self.advance_inner(
            dt,
            |p| {
                solids
                    .iter()
                    .filter(|s| s.below(p))
                    .map(|s| s.max.y)
                    .reduce(f32::max)
            },
            solids,
        );
    }
    fn advance_inner(
        &mut self,
        dt: f32,
        mut ground: impl FnMut(Vec3) -> Option<f32>,
        solids: &[Solid],
    ) {
        self.remainder += dt.clamp(0., 0.25);
        let raised = solids.iter().any(|s| s.max.y > 0.002);
        if raised && self.age == 0. && self.remainder + 1e-6 < DT && self.pattern.is_some() {
            // At high refresh rates the first draw may precede the first
            // physics tick. Resolve overlap without advancing the clock.
            self.simulate(&mut ground, solids, Some((self.p, 1.)));
            self.last = self.p;
        }
        while self.remainder + 1e-6 >= DT {
            self.remainder -= DT;
            self.age += DT;
            if let Some(k) = self.pattern {
                self.stagger_jolt *= 0.86;
                let has_slump = self.wall_slump_normal.length_squared() > 0.5;
                let min_rel = if has_slump { 0.18 } else { 0.32 };
                let release_at = (RELEASE[k] - self.stagger_release_trim).max(min_rel);
                // A boot reaching a wall cannot decide the release time of
                // the whole rig. Solve contacts against the authored pose until
                // the shared release window, independent of the incoming stride.
                let mut target = self.stagger(k);
                // Keep extended patterns (kneel/face-plant/leg-sweep) strictly above ground.
                if k >= 3 {
                    for (i, pt) in target.iter_mut().enumerate() {
                        if let Some(gy) = ground(*pt) {
                            let min_r = match i {
                                2 => 0.278,
                                0 | 1 => 0.16,
                                11 | 14 => 0.014,
                                _ => 0.125,
                            };
                            if pt.y < gy + min_r {
                                pt.y = gy + min_r;
                            }
                        }
                    }
                }
                if self.age >= release_at - 0.18 || raised {
                    self.simulate(&mut ground, solids, Some((target, release_at)));
                } else {
                    self.last = self.p;
                    self.p = target;
                    self.solved_head = None;
                }
                let has_slump = self.wall_slump_normal.length_squared() > 0.5;
                let min_rel = if has_slump { 0.18 } else { 0.32 };
                let release_at = (RELEASE[k] - self.stagger_release_trim).max(min_rel);
                if self.age + 1e-5 >= release_at {
                    self.pattern = None;
                    self.brace = None;
                    self.resting = 0;
                    if has_slump {
                        // Back-to-wall release: strip outward bounce on upper body, keep back
                        // hugging the wall, drop pelvis slightly forward, and fold knees out.
                        let wn = self.wall_slump_normal;
                        for (i, last) in self.last.iter_mut().enumerate() {
                            let mut d = self.p[i] - *last;
                            let vn = d.dot(wn);
                            if i <= 8 && vn > 0.0 {
                                d -= wn * vn;
                            }
                            let bias = match i {
                                1 | 3 | 6 => -wn * 0.45 - Vec3::Y * 0.45,
                                2 => -wn * 0.25 - Vec3::Y * 0.40,
                                0 | 9 | 12 => wn * 0.35 - Vec3::Y * 1.15,
                                10 | 13 => wn * 0.85 - Vec3::Y * 0.65,
                                _ => Vec3::ZERO,
                            };
                            *last = self.p[i] - (d + bias * DT);
                        }
                    } else {
                        let tip = match k {
                            0 => Vec3::new(0.24, -0.12, -0.74),
                            1 => Vec3::new(-0.54, 0., 0.74),
                            2 => Vec3::new(-0.16, -0.38, -0.56),
                            3 => Vec3::new(0.06, -0.32, -1.25),
                            4 => Vec3::new(0.28, -0.28, -1.35),
                            5 => Vec3::new(0.12, -0.22, -1.25),
                            6 => Vec3::new(-0.20, -0.14, 1.22),
                            7 => Vec3::new(1.18, -0.20, -0.28),
                            8 => Vec3::new(-1.18, -0.20, -0.28),
                            9 => Vec3::new(0.56, -0.24, -0.68),
                            10 => Vec3::new(-0.78, -0.32, 0.88),
                            11 => Vec3::new(-0.34, -0.24, 1.15),
                            12 => Quat::from_rotation_y(-1.85) * Vec3::new(0.45, -0.25, 0.95),
                            13 => Vec3::new(0.24, -0.38, -0.78),
                            14 => Vec3::new(0.68, -0.26, 0.68),
                            15 => Vec3::new(0.10, -0.34, -1.45),
                            16 => Vec3::new(0.12, -0.22, 1.28),
                            _ => Vec3::new(0.32, -0.34, -1.08),
                        };
                        // Seamless Kinematic -> Verlet release: preserve actual finite-difference
                        // velocities (p - last) and add only a gentle 0.35x residual tilt bias.
                        let imp_scale = if k < 3 { 0.22 } else { 0.28 };
                        let bias = (self.yaw * tip + self.impulse * imp_scale)
                            .clamp_length_max(3.6)
                            * (0.35 * DT);
                        for (i, last) in self.last.iter_mut().enumerate() {
                            let w = match i {
                                1 | 2 => 1.0,
                                0 | 3..=8 => 0.72,
                                9 | 12 => 0.45,
                                _ => 0.18,
                            };
                            *last -= bias * w;
                        }
                    }
                }
                continue;
            }
            let mut woke_from_terrain = false;
            if self.resting >= 32 {
                // A body can bridge two treads with no support below the pelvis.
                // Recheck terrain hash and load-bearing contacts so crater/wall blasts wake immediately.
                let hash_changed = solids_hash(solids) != self.sleep_terrain_hash;
                if !hash_changed
                    && self.supports != 0
                    && self.p.iter().enumerate().all(|(i, &point)| {
                        self.supports & (1 << i) == 0
                            || ground(point).is_some_and(|y| {
                                let r = match i {
                                    2 => 0.434,
                                    3 | 6 => 0.22,
                                    0 | 1 => 0.26,
                                    11 | 14 => 0.14,
                                    _ => 0.137,
                                };
                                point.y >= y && point.y - y <= r + 0.026
                            })
                    })
                {
                    continue;
                }
                self.resting = 0;
                woke_from_terrain = hash_changed;
            }
            self.simulate(&mut ground, solids, None);
            if woke_from_terrain {
                self.resting = 0;
            }
        }
    }

    pub fn contact(&self, zone: crate::BodyZone, side: u8) -> Vec3 {
        use crate::BodyZone::*;
        let p = &self.p;
        let (center, depth) = match zone {
            Head => (p[2], 0.28),
            Thorax => (p[1].lerp(p[0], 0.26), 0.15),
            Stomach => (p[1].lerp(p[0], 0.75), 0.15),
            RightArm => (p[4], 0.13),
            LeftArm => (p[7], 0.13),
            RightLeg => (p[10], 0.13),
            LeftLeg => (p[13], 0.13),
        };
        let normal = match side {
            0 => Vec3::NEG_Z,
            1 => Vec3::Z,
            2 => Vec3::X,
            _ => Vec3::NEG_X,
        };
        center + basis(p) * normal * depth
    }
    pub fn joints(&self) -> Points {
        self.p
    }

    pub fn variant(&self) -> Option<usize> {
        self.pattern
    }

    pub fn chest(&self) -> Vec3 {
        self.p[1].lerp(self.p[0], 0.39)
    }
    pub fn landing_points(&self) -> [Vec3; 5] {
        [self.p[0], self.p[1], self.p[3], self.p[6], self.p[2]]
    }
    pub fn settled(&self) -> bool {
        self.pattern.is_none() && self.resting > 8
    }

    fn simulate(
        &mut self,
        ground: &mut impl FnMut(Vec3) -> Option<f32>,
        solids: &[Solid],
        drive: Option<(Points, f32)>,
    ) {
        let up = (self.p[1] - self.p[0]).normalize_or(Vec3::Y);
        let previous = self.p;
        if self
            .brace
            .as_ref()
            .is_some_and(|b| self.age - b.since >= 0.15 + 0.29 * b.strength)
        {
            self.brace = None;
        }
        // Subtle post-landing agonal twitches (opt-in via enable_agonal_twitches).
        let mut agonal_targets: [(usize, Vec3, f32); 3] = [(usize::MAX, Vec3::ZERO, 0.); 3];
        let mut agonal_count = 0usize;
        let mut agonal_active = false;
        if drive.is_none()
            && self.pattern.is_none()
            && let Some(ag) = &mut self.agonal
            && let Some(landed_at) = ag.landed_at
        {
            let dt_land = self.age - landed_at;
            let last_ev = ag.events[ag.count - 1];
            if dt_land > last_ev.delay + last_ev.duration + 0.05 {
                self.agonal = None;
            } else {
                let rot = basis(&previous);
                for ev in ag.events.iter_mut().take(ag.count) {
                    if dt_land >= ev.delay && dt_land <= ev.delay + ev.duration {
                        agonal_active = true;
                        let u = ((dt_land - ev.delay) / ev.duration).clamp(0., 1.);
                        let sign = if ev.right { 1. } else { -1. };
                        let outward =
                            (rot * Vec3::X * sign).with_y(0.).normalize_or(Vec3::X * sign);
                        match ev.kind {
                            0 => {
                                let joints = if ev.right { [10, 11, 9] } else { [13, 14, 12] };
                                let anchor = *ev.anchor.get_or_insert([
                                    previous[joints[0]],
                                    previous[joints[1]],
                                    previous[joints[2]],
                                ]);
                                let env =
                                    ease(u, 0., 0.45) * (1. - 0.35 * ease(u, 0.55, 1.));
                                let w = 0.36 * (1. - ease(u, 0.75, 1.));
                                let dir_k = (up * 0.50 + Vec3::Y * 0.72 + outward * 0.30)
                                    .normalize_or(Vec3::Y);
                                let dir_a = (up * 0.85 + outward * 0.25).normalize_or(up);
                                agonal_targets[0] =
                                    (joints[0], anchor[0] + dir_k * (ev.amp * env), w);
                                agonal_targets[1] =
                                    (joints[1], anchor[1] + dir_a * (ev.amp * 0.90 * env), w);
                                agonal_count = 2;
                            }
                            1 => {
                                let joints = if ev.right { [5, 4, 3] } else { [8, 7, 6] };
                                let anchor = *ev.anchor.get_or_insert([
                                    previous[joints[0]],
                                    previous[joints[1]],
                                    previous[joints[2]],
                                ]);
                                let env = ease(u, 0., 0.85);
                                let w = 0.36 * (1. - ease(u, 0.80, 1.));
                                let arm_dir = (anchor[0] - anchor[2]).normalize_or(outward);
                                let dir_g = if arm_dir.dot(outward) > 0.75 {
                                    let fwd_local = (rot * Vec3::NEG_Z).with_y(0.).normalize_or(Vec3::NEG_Z);
                                    (fwd_local * 0.72 + Vec3::Y * 0.35 - outward * 0.25)
                                        .normalize_or(fwd_local)
                                } else {
                                    (outward * 0.82 - Vec3::Y * 0.55).normalize_or(outward)
                                };
                                let dir_e = (outward * 0.90 - Vec3::Y * 0.30)
                                    .normalize_or(outward);
                                agonal_targets[0] =
                                    (joints[0], anchor[0] + dir_g * (ev.amp * env), w);
                                agonal_targets[1] = (
                                    joints[1],
                                    anchor[1] + dir_e * (ev.amp * 0.60 * env),
                                    w * 0.9,
                                );
                                agonal_count = 2;
                            }
                            _ => {
                                let joints = if ev.right { [3, 4, 2] } else { [6, 7, 2] };
                                let anchor = *ev.anchor.get_or_insert([
                                    previous[joints[0]],
                                    previous[joints[1]],
                                    previous[joints[2]],
                                ]);
                                let env =
                                    ease(u, 0., 0.45) * (1. - 0.45 * ease(u, 0.55, 1.));
                                let w = 0.34 * (1. - ease(u, 0.75, 1.));
                                let dir_s = (Vec3::Y * 0.60 + outward * 0.55)
                                    .normalize_or(Vec3::Y);
                                let dir_e = (outward * 0.85 + Vec3::Y * 0.35)
                                    .normalize_or(outward);
                                agonal_targets[0] =
                                    (joints[0], anchor[0] + dir_s * (ev.amp * 0.70 * env), w);
                                agonal_targets[1] =
                                    (joints[1], anchor[1] + dir_e * (ev.amp * env), w);
                                agonal_targets[2] = (
                                    joints[2],
                                    anchor[2] + outward * (ev.amp * 0.45 * env),
                                    w * 0.75,
                                );
                                agonal_count = 3;
                            }
                        }
                        break;
                    }
                }
            }
        }
        // During stagger, check authored pelvis/neck directly against tall vertical walls
        // behind the victim so back-to-wall seated slump releases early and deterministically.
        if let Some((target, _)) = &drive
            && self.age > 0.
            && self.age < 2.2
            && !solids.is_empty()
            && let Some(k) = self.pattern
        {
            let mut hit_n = Vec3::ZERO;
            for idx in [0usize, 1usize] {
                let mut probe = target[idx];
                for s in solids {
                    if s.max.y < target[0].y + 0.65 {
                        continue;
                    }
                    let before = probe;
                    s.resolve(&mut probe, 0.16, target[idx]);
                    let push = probe - before;
                    if push.length_squared() > 1e-6 && push.normalize().y.abs() < 0.3 {
                        hit_n += push;
                    }
                }
            }
            if hit_n.length_squared() > 1e-6 {
                let wn = hit_n.with_y(0.).normalize_or_zero();
                let target_facing = (basis(target) * Vec3::NEG_Z).with_y(0.).normalize_or(wn);
                if wn.length_squared() > 0.5 && target_facing.dot(wn) >= 0.35 {
                    self.wall_slump_normal = wn;
                    let trim = (RELEASE[k] - (self.age + 0.06)).max(0.);
                    self.stagger_release_trim = self.stagger_release_trim.max(trim);
                }
            }
        }
        let mut radii = [0.; 15];
        let mut floors = [f32::NEG_INFINITY; 15];
        for (i, p) in self.p.iter_mut().enumerate() {
            let velocity = (*p - self.last[i]) * 0.988;
            self.last[i] = *p;
            *p += velocity - Vec3::Y * (9.81 * DT * DT);
            if let Some(b) = &self.brace
                && (b.arm..=b.arm + 2).contains(&i)
            {
                let t = (self.age - b.since) / (0.15 + 0.29 * b.strength);
                let lift = ease(t, 0., 0.4) * (1. - ease(t, 0.42, 1.)) * b.strength;
                let curl = (b.shoulder - b.glove).normalize_or_zero();
                let (base, delta) = match i - b.arm {
                    0 => (b.shoulder, Vec3::Y * 0.058),
                    1 => (b.elbow, Vec3::Y * 0.145),
                    _ => (b.glove, Vec3::Y * 0.074 + curl * 0.09),
                };
                *p = p.lerp(base + delta * lift, 0.44 * (1. - ease(t, 0.68, 1.)));
            }
            for &(idx, goal, weight) in &agonal_targets[..agonal_count] {
                if idx == i {
                    *p = p.lerp(goal, weight);
                }
            }
            if let Some((target, end)) = &drive {
                // Knees and boots lose support first. The arms keep trying to
                // brace while the pelvis and upper body transfer to gravity.
                let lead = match i {
                    9..=14 => 0.18,
                    0 => 0.14,
                    1 | 2 => 0.10,
                    _ => 0.075,
                };
                *p = target[i].lerp(*p, ease(self.age, *end - lead, *end));
            }
            let radius = match i {
                2 => 0.278,
                0 | 1 => 0.16,
                11 | 14 => 0.02 + 0.12 * (1. - up.y.abs()),
                _ => 0.137,
            };
            radii[i] = radius;
            if let Some(y) = ground(*p) {
                floors[i] = y + radius;
            }
        }
        let w = self.width;
        self.solved_head = None;
        let mut wall_n_acc = Vec3::ZERO;
        let mut wall_hit_mask: u16 = 0;
        for _ in 0..7 {
            let p = &mut self.p;
            link(p, 0, 1, 0.75);
            link(p, 3, 6, 2. * w);
            link(p, 9, 12, 0.25);
            for (shoulder, hip, other) in [(3, 9, 12), (6, 12, 9)] {
                link(p, 1, shoulder, w);
                link(p, 0, hip, 0.125);
                link(p, 0, shoulder, 0.75_f32.hypot(w));
                link(p, shoulder, hip, 0.75_f32.hypot(w - 0.125));
                link(p, shoulder, other, 0.75_f32.hypot(w + 0.125));
            }
            link(p, 1, 2, 0.235);
            if p[0].distance_squared(p[2]) < 0.92 * 0.92 {
                link(p, 0, 2, 0.92);
            }
            for a in CHAIN {
                link(p, a, a + 1, 0.375);
                link(p, a + 1, a + 2, 0.375);
                if p[a].distance_squared(p[a + 2]) < 0.29 * 0.29 {
                    link(p, a, a + 2, 0.29);
                }
            }
            // Keep the glove and elbow outside the chest volume.
            for i in [4, 5, 7, 8] {
                let axis = p[1] - p[0];
                let closest = p[0] + axis * ((p[i] - p[0]).dot(axis) / 0.5625).clamp(0., 1.);
                let d = p[i] - closest;
                if d.length_squared() < 0.255 * 0.255 {
                    let mut normal = d.normalize_or(Vec3::Z);
                    if closest.y + normal.y * 0.255 < floors[i] {
                        let side = if i < 6 { 1. } else { -1. };
                        normal = (normal + (p[3] - p[6]) * side)
                            .with_y(0.0)
                            .normalize_or(Vec3::X * side);
                    }
                    // Solve progressively when a palm is trapped against the
                    // floor. A full push to the other side injects momentum.
                    p[i] += (closest + normal * 0.255 - p[i]).clamp_length_max(0.012);
                    let root = if i < 6 { 3 } else { 6 };
                    link(p, root, root + 1, 0.375);
                    link(p, root + 1, root + 2, 0.375);
                }
            }
            constrain_legs(p, w);
            // A trapped knee can compress the two hip attachments while
            // the weight shifts. Restore their width before world contacts.
            if p[9].distance_squared(p[12]) < 0.245 * 0.245 {
                link(p, 9, 12, 0.245);
            }
            if self.follow_root {
                // World translation (including drops over a ledge) already
                // belongs to the server. Keep local rotation and articulation.
                // Apply the same offset to the history to avoid adding velocity.
                let pelvis = p[0];
                // The torso is the interaction point. Keeping only the hip
                // centred lets the chest leave the 0.52-block radius.
                let centre = pelvis.lerp(p[1], 0.61).with_y(0.);
                // Do not pin pelvis at y >= 0.115 above empty craters/pits: clamp relative
                // to the actual floor under the pelvis (or void clamp -6.0 when no floor exists).
                let y_min = if floors[0].is_finite() {
                    (floors[0] - 0.045).max(-6.0)
                } else {
                    -6.0
                };
                let correction =
                    (centre.clamp_length_max(0.435) - centre).with_y((y_min - pelvis.y).max(0.));
                if correction != Vec3::ZERO {
                    for (v, last) in p.iter_mut().zip(self.last.iter_mut()) {
                        *v += correction;
                        *last += correction;
                    }
                }
            }
            // The long torso also needs a contact between pelvis and neck.
            let center = p[0].lerp(p[1], 0.5);
            let mut projected = center;
            let prev_center = previous[0].lerp(previous[1], 0.5);
            let wall_min_top = p[0].y + 0.65;
            for s in solids {
                let before = projected;
                s.resolve(&mut projected, 0.15, prev_center);
                if s.max.y >= wall_min_top {
                    let push = projected - before;
                    if push.length_squared() > 1e-8 && push.normalize().y.abs() < 0.3 {
                        wall_n_acc += push;
                        wall_hit_mask |= 0b11;
                    }
                }
            }
            p[0] += projected - center;
            p[1] += projected - center;
            for (idx, (((point, y), r), old)) in
                p.iter_mut().zip(floors).zip(radii).zip(previous).enumerate()
            {
                point.y = point.y.max(y);
                for s in solids {
                    let before = *point;
                    s.resolve(point, r, old);
                    if matches!(idx, 0 | 1 | 2 | 3 | 6) && s.max.y >= wall_min_top {
                        let push = *point - before;
                        if push.length_squared() > 1e-8 && push.normalize().y.abs() < 0.3 {
                            if idx <= 1 {
                                wall_n_acc += push;
                            }
                            wall_hit_mask |= 1 << idx;
                        }
                    }
                }
            }
            if !solids.is_empty() {
                let rot = basis(p);
                let head = head_rotation(p, rot);
                // Translating the box changes the neck vector. Rendering with
                // a recomputed rotation would push a corner back into the wall.
                self.solved_head = Some(head);
                for s in solids {
                    for j in [2, 3, 6] {
                        let before = p[j];
                        let (q, half) = if j == 2 {
                            (head, Vec3::splat(0.25))
                        } else {
                            (rot, Vec3::new(w - 0.25, 0.12, 0.125))
                        };
                        s.resolve_box(&mut p[j], q, half);
                        if p[j].y > before.y + 0.00001 && s.below(p[j]) {
                            // A rotated corner bears weight above the old sphere floor.
                            floors[j] = floors[j].max(p[j].y);
                            radii[j] = p[j].y - s.max.y;
                        } else if s.max.y >= wall_min_top {
                            let push = p[j] - before;
                            if push.length_squared() > 1e-8 && push.normalize().y.abs() < 0.3 {
                                let facing_rot = (rot * Vec3::NEG_Z).with_y(0.);
                                if self.wall_slump_normal.length_squared() > 0.5
                                    || facing_rot.dot(push.with_y(0.)) > 0.
                                {
                                    wall_n_acc += push;
                                    wall_hit_mask |= 1 << j;
                                }
                            }
                        }
                    }
                }
            }
        }
        // Constraint projection is not an impulse. In particular a wrist
        // sliding from under the chest must not propel the whole torso up.
        self.supports = 0;
        for (i, point) in self.p.iter().enumerate() {
            if (point.y - floors[i]).abs() < 0.018 {
                self.supports |= 1 << i;
                let speed = (self.last[i].y - floors[i]) / DT;
                if matches!(i, 0..=3 | 6 | 9 | 12)
                    && speed > 0.86
                    && self.impact.is_none_or(|(_, best)| speed > best)
                {
                    self.impact = Some((point.with_y(floors[i] - radii[i]), speed));
                }
            }
        }
        let wall_n_now = if wall_n_acc.length_squared() > 1e-8 {
            wall_n_acc.with_y(0.).normalize_or_zero()
        } else {
            Vec3::ZERO
        };
        let has_wall_now = wall_n_now.length_squared() > 0.5;
        let facing = (basis(&self.p) * Vec3::NEG_Z).with_y(0.).normalize_or(Vec3::NEG_Z);
        let back_to_wall_now = has_wall_now && facing.dot(wall_n_now) >= 0.35;
        let pelvis_seated = self.p[0].y <= floors[0] + 0.04;
        if back_to_wall_now
            && self.age > 0.
            && self.age < 2.2
            && (self.p[0].y > floors[0] + 0.06 || self.p[1].y > floors[1] + 0.12)
        {
            self.wall_slump_normal = wall_n_now;
        } else if solids.is_empty()
            || (!has_wall_now && !pelvis_seated && drive.is_none() && self.age >= 2.2)
        {
            self.wall_slump_normal = Vec3::ZERO;
        }
        let wall_n = if has_wall_now {
            wall_n_now
        } else {
            self.wall_slump_normal
        };
        let has_slump = wall_n.length_squared() > 0.5;
        let back_to_wall = has_slump && facing.dot(wall_n) >= 0.35;
        const ARM_SUPPORT_MASK: u16 =
            (1 << 3) | (1 << 4) | (1 << 5) | (1 << 6) | (1 << 7) | (1 << 8);
        let pelvis_contact = (self.supports & 1) != 0;
        let has_leg_contact = (self.supports & LEG_SUPPORT_MASK) != 0;
        let upper_and_leg = (self.supports & UPPER_SUPPORT_MASK) != 0 && has_leg_contact;
        let seated_wall_or_hands =
            has_leg_contact && (has_slump || (self.supports & ARM_SUPPORT_MASK) != 0);
        let contact = self.supports & 7 != 0;
        let supported = ((pelvis_contact || upper_and_leg || seated_wall_or_hands)
            && self.supports.count_ones() >= 3)
            || (pelvis_contact && has_slump && self.supports.count_ones() >= 2);
        let max_contact_step = if self.jolt_grace > 0. {
            2.6 * DT
        } else {
            2. * DT
        };
        let max_contact_up = if self.jolt_grace > 0. {
            0.85 * DT
        } else {
            0.5 * DT
        };
        let mut speed = 0_f32;
        let mut core_speed = 0_f32;
        for (i, p) in self.p.iter().enumerate() {
            let mut d = *p - self.last[i];
            if p.y <= floors[i] + 0.001 {
                d = Vec3::new(d.x, 0., d.z) * if supported { 0.33 } else { 0.61 };
                if supported && d.length_squared() < 0.0012 * 0.0012 {
                    d = Vec3::ZERO;
                }
            } else if contact {
                d.y = d.y.min(max_contact_up);
                d *= if supported { 0.86 } else { 0.93 };
            }
            // Wall-slide seated slump: cancel outward bounce, apply vertical sliding
            // friction against wall, and nudge knees forward into seated fold while descending.
            if drive.is_none() && has_slump {
                if back_to_wall && (has_wall_now || pelvis_seated || self.age < 2.0) {
                    let vn = d.dot(wall_n);
                    if vn > 0.0 && (has_wall_now || i <= 8) {
                        let strip = if i <= 8 { 1.0 } else { 0.7 };
                        d -= wall_n * (vn * strip);
                    }
                    if pelvis_seated && supported {
                        // Coulomb static friction holds the seated back against the wall
                        // and damps hanging arms/head so the slump settles cleanly.
                        if matches!(i, 0 | 1 | 2 | 3 | 6) {
                            if d.y.abs() < 0.004 {
                                d.y = 0.0;
                            } else if d.y < 0.0 {
                                d.y *= 0.30;
                            }
                            let tang = (d - wall_n * d.dot(wall_n)).with_y(0.);
                            d -= tang * 0.78;
                            if d.length_squared() < 0.003 * 0.003 {
                                d = Vec3::ZERO;
                            }
                        } else if matches!(i, 4 | 5 | 7 | 8) {
                            d *= 0.55;
                            if d.length_squared() < 0.003 * 0.003 {
                                d = Vec3::ZERO;
                            }
                        }
                    } else if !pelvis_seated && self.age < 2.0 {
                        if matches!(i, 0 | 1 | 2 | 3 | 6) && (wall_hit_mask & (1 << i)) != 0 && d.y < 0.0 {
                            d.y *= 0.84;
                        }
                        match i {
                            1 | 3 | 6 => d -= wall_n * (0.28 * DT),
                            10 | 13 => d += wall_n * (0.65 * DT),
                            2 if self.p[0].y < 0.68 => {
                                d += (wall_n * 0.14 - Vec3::Y * 0.16) * DT;
                            }
                            _ => {}
                        }
                    }
                } else if !back_to_wall && has_wall_now && !pelvis_seated && self.age < 1.8 {
                    let vn = d.dot(wall_n);
                    if vn > 0.0 && matches!(i, 0 | 1) {
                        d -= wall_n * vn;
                    }
                }
            }
            self.last[i] = *p - d.clamp_length_max(if contact { max_contact_step } else { 6. * DT });
            speed = speed.max(d.length_squared());
            if i < 3 {
                core_speed = core_speed.max(d.length_squared());
            }
        }
        self.jolt_grace = (self.jolt_grace - DT).max(0.);
        // A trapped sleeve can flutter slightly after the load has settled.
        // Keep fast moving extremities awake, even with a stationary torso.
        let quiet =
            speed < 0.0038 * 0.0038 || (core_speed < 0.0015 * 0.0015 && speed < 0.008 * 0.008);
        if drive.is_none()
            && supported
            && quiet
            && let Some(ag) = &mut self.agonal
            && ag.landed_at.is_none()
        {
            ag.landed_at = Some(self.age);
        }
        if self
            .agonal
            .as_ref()
            .is_some_and(|ag| ag.landed_at.is_none() && self.age > 5.0)
        {
            self.agonal = None;
        }
        let agonal_pending = self.agonal.is_some();
        self.resting =
            if self.brace.is_none() && drive.is_none() && !agonal_active && supported && quiet {
                let next = self.resting + 1;
                if agonal_pending { next.min(31) } else { next }
            } else {
                0
            };
        if self.resting == 32 {
            self.last = self.p;
            self.sleep_terrain_hash = solids_hash(solids);
        }
    }

    pub fn palette(&self) -> Palette {
        let p = &self.p;
        let mut out = [Mat4::IDENTITY; RINGS];
        let rot = basis(p);
        let head = self.solved_head.unwrap_or_else(|| head_rotation(p, rot));
        out[0] = frame(p[2] + head * Vec3::Y * 0.25, head);
        out[1] = frame(p[2] - head * Vec3::Y * 0.25, head);
        out[2] = frame(p[1], rot);
        out[3] = frame(p[0].lerp(p[1], 0.5), rot);
        out[4] = frame(p[0], rot);
        let inv = rot.inverse();
        for a in CHAIN {
            let rings = limb(inv * p[a], inv * p[a + 1], inv * p[a + 2]);
            out[a + 2..a + 5].copy_from_slice(&rings.map(|r| Mat4::from_quat(rot) * r));
        }
        out
    }
}

fn head_rotation(p: &Points, rot: Quat) -> Quat {
    Quat::from_rotation_arc(rot * Vec3::Y, (p[2] - p[1]).normalize_or(Vec3::Y)) * rot
}

// The hip and shoulder pairs define the same local axes even when the
// pelvis rolls onto one side. Each whole leg stays on its side of that
// plane. A lower bound along the spine keeps both ends of a shin out of
// the trunk without repelling the thigh at its shared hip joint.
fn constrain_legs(p: &mut Points, width: f32) {
    let up = (p[1] - p[0]).normalize_or(Vec3::Y);
    let shoulders = p[3] - p[6];
    let right = (shoulders - up * up.dot(shoulders)).normalize_or(Vec3::X);
    for (hip, side) in [(9, 1.), (12, -1.)] {
        let outward = right * side;
        let knee = hip + 1;
        let ankle = hip + 2;
        for (i, depth, spread, limit) in [(knee, 0.19, 0.15, 0.315), (ankle, 0.30, 0.16, 0.41)] {
            let from_waist = p[i] - p[0];
            let lateral = from_waist.dot(outward);
            let push = outward * (lateral.clamp(spread, limit) - lateral)
                - up * (from_waist.dot(up) + depth).max(0.);
            // Balance the correction across the leg and trunk. Applying it
            // to a planted foot alone makes the whole body slide or spin.
            let correction = push.clamp_length_max(0.014);
            p[i] += correction;
            p[0] -= correction * 0.5;
            p[hip] -= correction * 0.3;
            p[1] -= correction * 0.2;
        }
        // The shin can fold back at the knee, but not forward through it.
        let back = (p[knee] - p[hip]).cross(right).normalize_or_zero();
        let overbend = (p[ankle] - p[knee]).dot(back);
        if overbend < -0.035 {
            let d = back * (-0.035 - overbend).min(0.014);
            p[ankle] += d * 0.5;
            p[knee] -= d * 0.5;
        }
        for elbow in [4, 7] {
            if p[elbow + 1].distance_squared(p[knee]) < 1.1 * 1.1 {
                for leg in [hip, knee] {
                    separate_sleeve(p, elbow, leg, width - 0.070, outward);
                }
            }
        }
    }
}

// Closest points on the forearm and one leg segment. Endpoints alone
// cannot detect the middle of a sleeve swinging through a bent knee.
fn separate_sleeve(p: &mut Points, elbow: usize, leg: usize, clearance: f32, outward: Vec3) {
    let arm = p[elbow + 1] - p[elbow];
    let bone = p[leg + 1] - p[leg];
    let origin = p[elbow] - p[leg];
    let aa = arm.length_squared().max(1e-8);
    let bb = bone.length_squared().max(1e-8);
    let ab = arm.dot(bone);
    let da = origin.dot(arm);
    let db = origin.dot(bone);
    let a = ((ab * db - bb * da) / (aa * bb - ab * ab).max(1e-8)).clamp(0., 1.);
    let b = ((ab * a + db) / bb).clamp(0., 1.);
    let a = ((ab * b - da) / aa).clamp(0., 1.);
    let delta = origin + arm * a - bone * b;
    if delta.length_squared() >= clearance * clearance {
        return;
    }
    let push = delta.normalize_or(outward) * (clearance - delta.length()).min(0.015);
    // Let the lighter forearm slide past a planted leg. Keep the pelvis
    // fixed so a wrist contact cannot lift the trunk.
    p[elbow] += push * (1. - a);
    p[elbow + 1] += push * a;
    if leg == 10 || leg == 13 {
        p[leg] -= push * (1. - b) * 0.25;
    }
    p[leg + 1] -= push * b * 0.25;
}

fn link(p: &mut Points, a: usize, b: usize, rest: f32) {
    let delta = p[b] - p[a];
    let len = delta.length();
    if len > 1e-6 {
        let correction = delta * (0.5 * (len - rest) / len);
        p[a] += correction;
        p[b] -= correction;
    }
}

#[cfg(test)]
mod tests {
    use super::super::BaseMotion as Pose;
    use super::*;

    impl Body {
        fn new(pose: Pose, slim: bool, yaw: f32, pattern: Option<u32>, impulse: Vec3) -> Self {
            let mesh = Pose { slim, ..pose }.solve(None);
            Self::from_pose(&mesh, slim, yaw, pose.prone, pose.phase, pattern, impulse)
        }
    }
    fn simulated(pattern: u32, hz: u32, seconds: f32) -> Body {
        let mut b = Body::new(Default::default(), false, 0., Some(pattern), Vec3::ZERO);
        for _ in 0..(seconds * hz as f32).round() as u32 {
            b.advance(1. / hz as f32, |_| Some(0.));
        }
        b
    }

    // Sample the rendered leg shafts, including between the joints. Checking
    // endpoints alone misses the shin crossing a sleeve or the other shin.
    fn leg_clearances(p: &Points) -> [f32; 3] {
        let inv = basis(p).inverse();
        let center = p[0].lerp(p[1], 0.5);
        let mut min = [f32::INFINITY; 3];
        let sample = |root: usize, step: usize| {
            let i = root + (step / 6).min(1);
            p[i].lerp(p[i + 1], step as f32 / 6. - (i - root) as f32)
        };
        for l in [9, 12] {
            for j in 0..=12 {
                let v = sample(l, j);
                // The upper thigh shares its attachment with the pelvis.
                if j >= 6 {
                    let d = (inv * (v - center)).abs() - Vec3::new(0.25, 0.375, 0.125);
                    min[0] = min[0].min(d.max(Vec3::ZERO).length());
                }
                for k in 0..=12 {
                    for a in [3, 6] {
                        min[1] = min[1].min(v.distance(sample(a, k)));
                    }
                    if l == 9 {
                        min[2] = min[2].min(v.distance(sample(12, k)));
                    }
                }
            }
        }
        min
    }

    #[test]
    fn falling_legs_clear_the_torso_sleeves_and_each_other() {
        for slim in [false, true] {
            for pattern in 0..3 {
                let mut b = Body::new(
                    Default::default(),
                    slim,
                    std::f32::consts::PI,
                    Some(pattern),
                    Vec3::Y * 2.,
                );
                let mut gap = [f32::INFINITY; 3];
                for _ in 0..400 {
                    b.advance(DT, |_| Some(0.));
                    if b.age < 0.19 {
                        continue;
                    }
                    for (g, x) in gap.iter_mut().zip(leg_clearances(&b.p)) {
                        *g = g.min(x);
                    }
                }
                // One voxel is 1/16 m. A leg is four voxels wide. Allow
                // the shared hip seam to compress by at most one cm.
                assert!(
                    gap[0] > 0.14 && gap[1] > 0.25 && gap[2] > 0.24,
                    "variant {pattern}, slim={slim}: {gap:?}"
                );
                let at_rest = b.p[0];
                for _ in 0..100 {
                    b.advance(DT, |_| Some(0.));
                }
                assert!(
                    b.p[0].distance(at_rest) < 0.04,
                    "drift after settling, variant {pattern}, slim={slim}"
                );
            }
        }
    }

    #[test]
    fn early_fall_plants_the_loaded_boot_while_the_other_takes_a_step() {
        for (loaded, phase) in [(0, 0.), (1, std::f32::consts::PI)] {
            for yaw in [0., 1.7] {
                let mut pose = Pose {
                    moving: 1.,
                    sprint: 1.,
                    phase,
                    ..Default::default()
                };
                pose.steps[1 - loaded] = Vec3::new(0., 0.13, 0.09);
                let mut b = Body::new(pose, false, yaw, Some(1), Vec3::ZERO);
                let boot = 11 + loaded * 3;
                let other = 25 - boot;
                let anchor = b.p[boot];
                let delta = Quat::from_rotation_y(yaw) * Vec3::NEG_Z * 0.035;
                for i in 1..=5 {
                    b.carry_root(delta);
                    b.advance(0.01, |_| Some(0.));
                    let at = b.p[boot] + delta * i as f32;
                    assert!(anchor.distance(at) < 0.015, "sliding foot {loaded}: {at:?}");
                }
                assert!(b.p[other].y > b.p[boot].y + 0.04);
                for _ in 0..28 {
                    b.carry_root(delta);
                    b.advance(0.01, |_| Some(0.));
                    for i in [9, 12] {
                        assert!(b.p[i].distance(b.p[i + 2]) < 0.79);
                    }
                }
                for _ in 0..40 {
                    b.advance(0.1, |_| Some(0.));
                }
                assert!(b.settled());
            }
        }
    }

    #[test]
    fn hands_reach_chest_before_three_distinct_losses_of_balance() {
        let poses = [0, 1, 2].map(|i| simulated(i, 100, 0.56));
        for b in &poses {
            for w in [5, 8] {
                assert!(b.p[w].distance(b.p[1]) < 0.63);
                assert!(b.p[w].z < b.p[1].z - 0.12);
            }
            assert!(b.p[1].y > 1.0);
        }
        for i in 0..3 {
            assert!(poses[i].p[0].distance(poses[(i + 1) % 3].p[0]) > 0.04);
        }
    }

    #[test]
    fn ragdoll_settles_without_frame_rate_dependence_or_stretched_limbs() {
        for i in 0..3 {
            let b = simulated(i, 30, 4.);
            let fast = simulated(i, 120, 4.);
            assert!(b.p[0].y < 0.36 && b.p[1].y < 0.36, "{:?}", b.p);
            assert!(b.p.iter().all(|p| p.is_finite() && p.y >= 0.));
            assert!(b.palette().iter().all(|m| m.is_finite()));
            assert!(b.p[0].distance(fast.p[0]) < 0.025);
            for j in [3, 6, 9, 12] {
                for k in j..j + 2 {
                    assert!(
                        (b.p[k].distance(b.p[k + 1]) - 0.375).abs() < 0.045,
                        "pattern {i}, joint {k}: {:?}",
                        b.p
                    );
                }
            }
        }
    }

    #[test]
    fn contact_corrections_do_not_launch_the_body_back_up() {
        for i in 0..3 {
            let mut b = Body::new(
                Default::default(),
                false,
                std::f32::consts::PI,
                Some(i),
                Vec3::Y * 2.,
            );
            let mut landed = false;
            let mut rebound = 0_f32;
            for _ in 0..360 {
                b.advance(DT, |_| Some(0.));
                if b.p[2].y < 0.30 {
                    landed = true;
                }
                if landed {
                    rebound = rebound.max(b.p[2].y);
                }
            }
            assert!(
                landed && rebound < 0.43,
                "variant {i}: peak after contact {rebound}"
            );
        }
    }

    #[test]
    fn supported_brace_flexes_the_arm_then_releases_without_moving_the_root() {
        for k in 0..3 {
            for right in [true, false] {
                for (strength, min_lift) in [(0.70, 0.038), (0.38, 0.012)] {
                    let mut b = simulated(k, 100, 6.);
                    assert!(b.settled());
                    let start = b.joints();
                    let elbow = if right { 4 } else { 7 };
                    let mut motion = 0_f32;
                    b.brace(right, strength);
                    for _ in 0..150 {
                        b.advance(0.01, |_| Some(0.));
                        motion = motion
                            .max(b.p[elbow].distance(start[elbow]))
                            .max(b.p[elbow + 1].distance(start[elbow + 1]));
                        assert!(b.p[0].distance(start[0]) < 0.13);
                    }
                    assert!(
                        (min_lift..0.24).contains(&motion),
                        "variant {k}, right={right}, strength={strength}, reach={motion}"
                    );
                    assert!(b.settled());
                }
            }
        }
    }

    #[test]
    fn hand_cannot_enter_the_internal_seam_of_stacked_blocks() {
        for x in [0.0, 0.18, 0.5] {
            for hz in [30., 100., 144.] {
                let mut b = Body::new(
                    Pose::default(),
                    false,
                    std::f32::consts::PI,
                    Some(2),
                    Vec3::ZERO,
                );
                b.follow_server_root(false);
                let mut blocks = vec![Solid::new(Vec3::splat(-5.), Vec3::new(5., 0., 5.))];
                for dx in [-2., -1., 0., 1.] {
                    for dy in [0., 1., 2.] {
                        let corner = Vec3::new(dx - x, dy, 0.44);
                        blocks.push(Solid::new(corner, corner + Vec3::ONE));
                    }
                }
                for _ in 0..(hz * 5.) as usize {
                    b.advance_on(1. / hz, &blocks);
                    for (joint, p) in b.p.iter().enumerate() {
                        assert!(
                            p.z < 0.44,
                            "joint {joint} crossed seam at {:?}, t={}, x={x}, hz={hz}",
                            p,
                            b.age
                        );
                    }
                }
                assert!(b.settled());
            }
        }
    }

    #[test]
    fn wall_contact_converges_despite_different_first_steps_and_frame_rates() {
        let run = |hz: f32, late: f32, k: u32, side: f32| {
            let mut pose = Pose {
                moving: 1.,
                sprint: 1.,
                phase: if side > 0. { 0. } else { std::f32::consts::PI },
                ..Default::default()
            };
            pose.steps = [
                Vec3::new(0., 0.02, -0.31 * side),
                Vec3::new(0., 0.08, 0.23 * side),
            ];
            let mut b = Body::new(pose, false, 0., Some(k), Vec3::ZERO);
            b.follow_server_root(false);
            let mut z = 0.;
            for step in 1..=(hz * 7.) as i32 {
                let t = step as f32 / hz;
                let travel = 0.185 * ((t - late) / 0.05).clamp(0., 1.);
                b.carry_root(Vec3::NEG_Z * (travel - z));
                z = travel;
                let wall = Solid::new(Vec3::new(-4., -1., -2.), Vec3::new(4., 3., -0.625 + travel));
                let floor = Solid::new(Vec3::splat(-5.), Vec3::new(5., 0., 5.));
                b.advance_on(1. / hz, &[floor, wall]);
                assert!(
                    b.p.iter()
                        .all(|p| p.z >= wall.max.z - 0.001 && p.is_finite()),
                    "penetration: t={t}, k={k}, hz={hz}, nearest={}",
                    b.p.iter().map(|p| p.z - wall.max.z).fold(1., f32::min)
                );
            }
            assert!(b.settled());
            b
        };
        for k in 0..3 {
            let a = run(30., 0.04, k, 1.);
            let b = run(144., 0.11, k, -1.);
            let drift =
                a.p.iter()
                    .zip(b.p)
                    .map(|(x, y)| x.distance(y))
                    .fold(0., f32::max);
            assert!(
                drift < 0.015,
                "variant {k}: joints diverged by {drift}, chest {}",
                a.chest().distance(b.chest())
            );
        }
    }

    #[test]
    fn wall_and_half_steps_stop_falls_without_lifting_bodies_to_the_wall_top() {
        let wall = Solid::new(Vec3::new(-4., -2., -2.), Vec3::new(4., 4., -0.64));
        let ground = Solid::new(Vec3::splat(-5.), Vec3::new(5., 0., 5.));
        let step = Solid::new(Vec3::new(-4., 0., -2.), Vec3::new(4., 0.5, -0.65));
        for obstacle in [wall, step] {
            let mut b = Body::new(Default::default(), false, 0., Some(0), Vec3::ZERO);
            for _ in 0..400 {
                b.advance_on(DT, &[ground, obstacle]);
                for v in b.p {
                    assert!(v.is_finite() && v.y >= -0.02 && v.y < 2.1);
                    assert!(
                        v.z >= obstacle.max.z - 0.01 || v.y >= obstacle.max.y - 0.01,
                        "point {v:?}"
                    );
                }
            }
            assert!(b.p[0].y < 0.7);
        }
    }

    #[test]
    fn body_reports_hard_landing_and_quiet_rest() {
        let mut b = Body::new(Default::default(), false, 0., Some(0), Vec3::ZERO);
        for _ in 0..400 {
            b.advance(DT, |_| Some(0.));
        }
        let (p, v) = b
            .impact
            .take()
            .expect("body should report one strongest contact");
        assert!(p.y.abs() < 0.001 && v > 0.86);
        for _ in 0..160 {
            b.advance(DT, |_| Some(0.));
        }
        assert!(b.impact.is_none());
    }

    #[test]
    fn rotated_box_at_wall_needs_room_for_the_head_corner() {
        let wall = Solid::new(Vec3::new(0., -1., -2.), Vec3::new(1., 3., 2.));
        let mut p = Vec3::new(-0.285, 1., 0.);
        wall.resolve_box(
            &mut p,
            Quat::from_rotation_y(std::f32::consts::FRAC_PI_4),
            Vec3::splat(0.25),
        );
        assert!(p.x <= -0.3534 && p.x >= -0.355);
        assert_eq!(p.y, 1.);
    }

    #[test]
    fn terrain_matrix_sleeps_and_releases_without_crossing_limbs() {
        let slab = |z, end, y| Solid::new(Vec3::new(-8., -3., z), Vec3::new(8., y, end));
        let flat = slab(-8., 8., 0.);
        let bottom = slab(-8., 8., -2.);
        let ledge = slab(-8., 0.21, 0.);
        let wall = Solid::new(Vec3::new(-8., 0., 0.49), Vec3::new(8., 4., 1.49));
        let side = Solid::new(Vec3::new(0.54, 0., -8.), Vec3::new(1.54, 4., 0.49));
        let mut slope = vec![bottom, ledge];
        for i in 0..15 {
            let at = 0.21 + i as f32 * 0.25;
            slope.push(slab(at, at + 0.25, -(i as f32 + 1.) * 0.125));
        }
        let mut failures = Vec::new();
        for (name, solids) in [
            ("flat", vec![flat]),
            ("wall", vec![flat, wall]),
            ("corner", vec![flat, wall, side]),
            ("edge", vec![bottom, ledge]),
            (
                "stairs",
                vec![
                    bottom,
                    ledge,
                    slab(0.21, 0.71, -0.5),
                    slab(0.71, 1.21, -1.),
                    slab(1.21, 1.71, -1.5),
                ],
            ),
            ("slope", slope),
        ] {
            for (variant, angle) in [0., -0.18, 0.34, 0.58, -0.63].into_iter().enumerate() {
                let pose = Pose {
                    crouch: f32::from(variant == 3),
                    sprint: f32::from(variant == 4),
                    moving: f32::from(variant == 4),
                    phase: angle,
                    ..Default::default()
                };
                let mut b = Body::new(
                    pose,
                    variant % 2 == 1,
                    std::f32::consts::PI + angle,
                    Some(variant as u32),
                    Vec3::Y * 2.,
                );
                let mut gap = [f32::INFINITY; 3];
                let mut head = 0_f32;
                for i in 0..650 {
                    b.advance_on(DT, &solids);
                    if i < 19 {
                        continue;
                    }
                    if b.resting == 32 {
                        break;
                    }
                    for (g, x) in gap.iter_mut().zip(leg_clearances(&b.p)) {
                        *g = g.min(x);
                    }
                    let rendered = Quat::from_mat4(&b.palette()[0]);
                    for s in &solids {
                        let mut p = b.p[2];
                        s.resolve_box(&mut p, rendered, Vec3::splat(0.25));
                        head = head.max(p.distance(b.p[2]));
                    }
                }
                let old = b.p;
                for _ in 0..200 {
                    b.advance_on(DT, &solids);
                }
                let drift = old
                    .iter()
                    .zip(b.p)
                    .map(|(x, y)| x.distance(y))
                    .fold(0., f32::max);
                let rest = b.resting == 32;
                let y = b.chest().y;
                for _ in 0..60 {
                    b.advance_on(DT, &[]);
                }
                let drop = y - b.chest().y;
                let stats = format!(
                    "{name} {variant}: {gap:.3?} head {head:.4} rest {rest} drift {drift:.4} drop {drop:.3}"
                );
                assert!(b.p.iter().all(|p| p.is_finite()), "{stats}");
                if !rest
                    || drift > 0.001
                    || drop < 0.6
                    || head > 0.005
                    || gap[0] < 0.14
                    || gap[1] < 0.24
                    || gap[2] < 0.24
                {
                    failures.push(stats);
                }
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    #[test]
    fn downhill_stairs_stop_creeping_and_wake_when_support_disappears() {
        let stair = |z, y| Solid::new(Vec3::new(-4., -3., z), Vec3::new(4., y, z + 0.5));
        let floor = Solid::new(Vec3::new(-5., -4., -5.), Vec3::new(5., -2., 5.));
        let solids = [
            floor,
            Solid::new(Vec3::new(-4., -3., -4.), Vec3::new(4., 0., -0.3)),
            stair(-0.3, 0.),
            stair(0.2, -0.5),
            stair(0.7, -1.),
            stair(1.2, -1.5),
        ];
        // Also test a free-standing staircase, with a two-block drop behind.
        let free = [floor, solids[2], solids[3], solids[4], solids[5]];
        for solids in [&solids[..], &free[..]] {
            for variant in 0..3 {
                let mut b = Body::new(
                    Default::default(),
                    false,
                    std::f32::consts::PI,
                    Some(variant),
                    Vec3::Y * 2.,
                );
                for _ in 0..550 {
                    b.advance_on(DT, solids);
                }
                let old = b.p;
                for _ in 0..300 {
                    b.advance_on(DT, solids);
                }
                let drift = old
                    .iter()
                    .zip(b.p)
                    .map(|(a, b)| a.distance(b))
                    .fold(0., f32::max);
                assert!(
                    drift < 0.035,
                    "pattern {variant} drift={drift}, from {:?} to {:?}",
                    old[0],
                    b.p[0]
                );
                assert!(b.p[2].y < 0.9 && b.p.iter().all(|p| p.y >= -2.01));
                let y = b.p[0].y;
                for _ in 0..60 {
                    b.advance_on(DT, &[]);
                }
                assert!(b.p[0].y < y - 0.6);
            }
        }
    }

    #[test]
    fn repeat_twitch_is_visible_and_bounded() {
        let mut b = simulated(1, 100, 5.);
        let old = b.p;
        let mut peak = 0.0_f32;
        for _ in 0..3 {
            b.twitch(crate::BodyZone::LeftArm, 0);
            for _ in 0..50 {
                b.advance(DT, |_| Some(0.));
                peak = peak.max(b.p[8].distance(old[8]));
            }
        }
        assert!(peak > 0.012 && peak < 0.23, "wrist motion {peak}");
        assert!(b.p[0].distance(old[0]) < 0.12);
    }

    #[test]
    fn extended_bodycam_patterns_settle_above_ground_and_react_to_followup_hits() {
        let floor = [Solid::new(Vec3::new(-5., -1., -5.), Vec3::new(5., 0., 5.))];
        let mut final_poses = Vec::new();
        for variant in 3..STAGGER_COUNT {
            let mut b = Body::new(Default::default(), false, 0., Some(variant as u32), Vec3::Z * 1.6);
            for _ in 0..450 {
                b.advance_on(DT, &floor);
                for (i, pt) in b.joints().into_iter().enumerate() {
                    assert!(pt.is_finite(), "variant {variant} non-finite joint {i}");
                    assert!(
                        pt.y >= -0.005,
                        "variant {variant} joint {i} sank below ground: {}",
                        pt.y
                    );
                }
            }
            assert!(b.settled(), "variant {variant} failed to settle");
            final_poses.push(b.chest());
        }
        // Finishing shot interrupts heart-clutch stagger-run and knocks victim out early.
        let mut runner = Body::new(Default::default(), false, 0., Some(4), Vec3::NEG_Z * 1.4);
        for _ in 0..35 {
            runner.advance_on(DT, &floor);
        }
        assert_eq!(runner.variant(), Some(4));
        runner.hit_jolt(Vec3::X * 2.5, crate::BodyZone::Thorax, 2, true);
        assert_eq!(runner.variant(), None);
        for _ in 0..320 {
            runner.advance_on(DT, &floor);
        }
        assert!(runner.settled());
        let before_corpse = runner.chest();
        runner.hit_jolt(Vec3::Z * 2.2, crate::BodyZone::Thorax, 0, true);
        assert!(!runner.settled(), "follow-up corpse hit must wake settled body");
        for _ in 0..12 {
            runner.advance_on(DT, &floor);
        }
        assert!(runner.chest().distance(before_corpse) > 0.015, "corpse hit must visibly move body");

        // Blast launch produces dramatically stronger initial velocity than rifle drop.
        let mut blast = Body::new(Default::default(), false, 0., None, Vec3::new(6.5, 3.2, 0.0));
        blast.advance_on(0.15, &floor);
        assert!(blast.chest().x > 0.45, "blast launch should propel body horizontally");
    }

    #[test]
    fn prone_never_stands_and_missing_support_permits_fall() {
        let mut b = Body::new(
            Pose {
                prone: 1.,
                ..Default::default()
            },
            false,
            1.,
            None,
            Vec3::ZERO,
        );
        assert!(b.p[1].y < 0.7);
        for _ in 0..150 {
            b.advance(0.01, |_| Some(-2.));
        }
        assert!(b.p[1].y < -1.4);
    }

    #[test]
    fn headshot_drops_rapidly_along_shot_trajectory() {
        let floor = Solid::new(Vec3::new(-8., -1., -8.), Vec3::new(8., 0., 8.));
        let mut b = Body::new(
            Pose::default(),
            false,
            0.,
            None,
            Vec3::new(0., -0.35, -3.5),
        );
        for _ in 0..55 {
            b.advance_on(DT, std::slice::from_ref(&floor));
        }
        assert!(
            b.chest().y < 0.55,
            "headshot should drop fast within 0.55s, chest.y={}",
            b.chest().y
        );
        assert!(
            b.p[2].z < -0.25,
            "head should snap along shot trajectory (-Z), head.z={}",
            b.p[2].z
        );
    }

    #[test]
    fn all_18_stagger_patterns_settle_cleanly_without_crossing_limbs_and_crouch_stays_low() {
        assert_eq!(STAGGER_COUNT, 18);
        let floor = [Solid::new(Vec3::new(-8., -1., -8.), Vec3::new(8., 0., 8.))];
        for variant in 0..STAGGER_COUNT {
            let expected_ms = ((RELEASE[variant] - 0.10).clamp(0.25, 2.5) * 1000.0) as u16;
            assert_eq!(stagger_upright_ms(variant as u8), expected_ms);
            let pose = Pose {
                crouch: if variant == 14 { 1.0 } else { 0.0 },
                sprint: if matches!(variant, 3 | 4 | 15) { 1.0 } else { 0.0 },
                moving: if matches!(variant, 3 | 4 | 15) { 1.0 } else { 0.0 },
                ..Default::default()
            };
            let mut b = Body::new(pose, false, 0., Some(variant as u32), Vec3::Z * 1.2);
            let mut gap = [f32::INFINITY; 3];
            let mut max_pelvis_y = 0.0_f32;
            for tick in 0..550 {
                if variant == 4 && tick < 120 {
                    b.carry_root(Vec3::NEG_Z * 0.024);
                }
                b.advance_on(DT, &floor);
                max_pelvis_y = max_pelvis_y.max(b.joints()[0].y);
                for (i, pt) in b.joints().into_iter().enumerate() {
                    assert!(pt.is_finite(), "variant {variant} non-finite joint {i}");
                    assert!(
                        pt.y >= -0.005,
                        "variant {variant} joint {i} sank below ground: {}",
                        pt.y
                    );
                }
                if b.age >= 0.19 {
                    for (g, x) in gap.iter_mut().zip(leg_clearances(&b.p)) {
                        *g = g.min(x);
                    }
                }
            }
            assert!(
                b.palette().iter().all(|m| m.is_finite()),
                "variant {variant} non-finite palette"
            );
            assert!(b.settled(), "variant {variant} failed to settle");
            assert!(
                gap[0] >= 0.14 && gap[1] >= 0.24 && gap[2] >= 0.24,
                "variant {variant} crossed limbs: {gap:?}"
            );
            if variant == 14 {
                assert!(
                    max_pelvis_y < 0.68,
                    "crouched collapse k=14 stood up: max pelvis y={max_pelvis_y}"
                );
            }
        }
    }

    #[test]
    fn crater_drop_falls_past_zero_and_wakes_on_terrain_change_or_origin_shift() {
        let floor = [Solid::new(Vec3::new(-8., -1., -8.), Vec3::new(8., 0., 8.))];
        let pit = [Solid::new(Vec3::new(-8., -3., -8.), Vec3::new(8., -2., 8.))];
        let wall = Solid::new(Vec3::new(-8., 0., 0.55), Vec3::new(8., 3., 1.55));

        // 1. Removing floor under follow_root corpse lets it drop into a deep pit (not float at 0.115).
        let mut b = Body::new(Pose::default(), false, 0., Some(0), Vec3::ZERO);
        b.follow_server_root(false);
        for _ in 0..450 {
            b.advance_on(DT, &floor);
        }
        assert_eq!(b.resting, 32, "body should enter sleep on flat floor");
        b.advance_on(DT, &pit);
        assert_eq!(b.resting, 0, "terrain hash change must wake sleeping corpse");
        for _ in 0..160 {
            b.advance_on(DT, &pit);
        }
        assert!(
            b.joints()[0].y < -0.5,
            "body must drop into crater pit instead of floating, pelvis.y={}",
            b.joints()[0].y
        );

        // 2. Completely empty solids drops below -0.5 but stays above void safety clamp -6.0.
        let mut void_body = Body::new(Pose::default(), false, 0., Some(1), Vec3::ZERO);
        void_body.follow_server_root(false);
        for _ in 0..450 {
            void_body.advance_on(DT, &floor);
        }
        assert_eq!(void_body.resting, 32);
        for _ in 0..140 {
            void_body.advance_on(DT, &[]);
        }
        assert!(
            void_body.joints()[0].y < -0.5 && void_body.joints()[0].y >= -6.1,
            "void drop out of expected range: {}",
            void_body.joints()[0].y
        );

        // 3. Destroying an adjacent wall wakes a sleeping corpse via sleep_terrain_hash.
        let with_wall = [floor[0], wall];
        let mut by_wall = Body::new(Pose::default(), false, 0., Some(0), Vec3::ZERO);
        for _ in 0..450 {
            by_wall.advance_on(DT, &with_wall);
        }
        assert_eq!(by_wall.resting, 32);
        by_wall.advance_on(DT, &floor);
        assert_eq!(
            by_wall.resting, 0,
            "removing adjacent wall must wake sleeping corpse"
        );

        // 4. shift_origin translates all joints by -delta and wakes the corpse; wake() clears resting.
        for _ in 0..100 {
            by_wall.advance_on(DT, &floor);
        }
        assert_eq!(by_wall.resting, 32);
        let before = by_wall.joints();
        let delta = Vec3::new(0.25, -0.5, 0.15);
        by_wall.shift_origin(delta);
        assert_eq!(by_wall.resting, 0, "shift_origin must wake body");
        for (a, c) in before.iter().zip(by_wall.joints().iter()) {
            assert!(
                (*a - delta).distance(*c) < 1e-5,
                "joint did not shift by -delta"
            );
        }
        for _ in 0..200 {
            by_wall.advance_on(DT, &floor);
        }
        assert_eq!(by_wall.resting, 32);
        by_wall.wake();
        assert_eq!(by_wall.resting, 0, "wake() must clear resting");

        // 5. Body overhanging a crater rim with only head/neck on rim must NOT sleep in mid-air.
        let rim = Solid::new(Vec3::new(-8., -3., -8.), Vec3::new(8., 0., -0.25));
        let crater = [pit[0], rim];
        let mut rim_body = Body::new(
            Pose {
                prone: 1.,
                ..Default::default()
            },
            false,
            0.,
            None,
            Vec3::ZERO,
        );
        for _ in 0..260 {
            rim_body.advance_on(DT, &crater);
        }
        assert!(
            rim_body.joints()[0].y < -0.5,
            "body hanging over crater rim must drop into pit instead of sleeping, pelvis.y={}",
            rim_body.joints()[0].y
        );
    }

    #[test]
    fn cns_headshot_fold_collapses_near_boots_without_flying_backward() {
        let floor = [Solid::new(Vec3::new(-8., -1., -8.), Vec3::new(8., 0., 8.))];
        let mut b = Body::new(Pose::default(), false, 0., None, Vec3::new(0., 0., 3.2));
        for _ in 0..260 {
            b.advance_on(DT, &floor);
        }
        assert!(b.settled(), "CNS headshot fold must settle cleanly");
        let pelvis_horiz = b.joints()[0].with_y(0.).length();
        let chest_horiz = b.chest().with_y(0.).length();
        assert!(
            pelvis_horiz < 0.8 && chest_horiz < 0.8,
            "CNS headshot fold flew too far backward: pelvis={pelvis_horiz}, chest={chest_horiz}"
        );
        assert!(
            b.joints()[2].z > 0.15,
            "head should whip along +Z shot vector, head.z={}",
            b.joints()[2].z
        );

        // Prone death spasm stays low and settles cleanly.
        let mut prone = Body::new(
            Pose {
                prone: 1.,
                ..Default::default()
            },
            false,
            0.,
            None,
            Vec3::new(1.8, 0., 0.),
        );
        for _ in 0..220 {
            prone.advance_on(DT, &floor);
            assert!(
                prone.joints()[1].y < 0.65,
                "prone death spasm lifted torso: y={}",
                prone.joints()[1].y
            );
        }
        assert!(prone.settled(), "prone death spasm must settle");
    }

    #[test]
    fn wall_slide_seated_slump_slides_smoothly_without_bouncing_away() {
        let floor = Solid::new(Vec3::new(-4., -1., -4.), Vec3::new(4., 0., 4.));
        let wall = Solid::new(Vec3::new(-4., -1., 0.34), Vec3::new(4., 3., 1.34));
        let solids = [floor, wall];
        // Facing -Z with back close to wall (+Z), hit from front into wall.
        let mut b = Body::new(
            Pose::default(),
            false,
            0.,
            Some(6),
            Vec3::new(0., 0., 2.2),
        );
        let mut release_age = None;
        for _ in 0..500 {
            b.advance_on(DT, &solids);
            if release_age.is_none() && b.variant().is_none() {
                release_age = Some(b.age);
            }
            for pt in b.joints() {
                assert!(pt.is_finite());
                assert!(
                    pt.z <= wall.min.z + 0.005,
                    "joint penetrated wall: z={}",
                    pt.z
                );
            }
        }
        let rel = release_age.expect("stagger must release on wall contact");
        assert!(
            rel < RELEASE[6] - 0.15,
            "wall contact should trim release early: rel={rel}, full={}",
            RELEASE[6]
        );
        assert!(
            b.joints()[1].z > -0.45,
            "back bounced too far away from wall: neck.z={}",
            b.joints()[1].z
        );
        assert!(
            b.joints()[10].z < b.joints()[0].z && b.joints()[13].z < b.joints()[0].z,
            "knees should fold forward along wall normal (-Z): pelvis.z={}, knees=({}, {})",
            b.joints()[0].z,
            b.joints()[10].z,
            b.joints()[13].z
        );
        assert!(
            b.settled(),
            "wall-slide seated slump must settle cleanly: resting={} supports={:#x} p0={:?} p1={:?} wn={:?} dmax={:.5}",
            b.resting,
            b.supports,
            b.p[0],
            b.p[1],
            b.wall_slump_normal,
            b.p.iter().zip(b.last.iter()).map(|(a, c)| a.distance(*c)).fold(0.0_f32, f32::max),
        );
    }

    #[test]
    fn agonal_twitches_produce_subtle_post_landing_motion_then_sleep() {
        let floor = [Solid::new(Vec3::new(-6., -1., -6.), Vec3::new(6., 0., 6.))];
        let run = |seed: u32| {
            let mut b = Body::new(Pose::default(), false, 0., Some(0), Vec3::ZERO);
            b.enable_agonal_twitches(seed);
            let mut baseline: Option<Points> = None;
            let mut peak = 0.0_f32;
            for _ in 0..650 {
                b.advance_on(DT, &floor);
                if baseline.is_none() && b.pattern.is_none() && b.resting >= 10 {
                    baseline = Some(b.joints());
                } else if let Some(base) = baseline {
                    for (a, c) in base.iter().zip(b.joints().iter()) {
                        peak = peak.max(a.distance(*c));
                    }
                }
            }
            (b, peak)
        };
        for seed in [1u32, 7, 42, 99] {
            let (a, peak) = run(seed);
            let (b, _) = run(seed);
            assert!(
                peak > 0.012 && peak < 0.24,
                "seed {seed}: agonal twitch should produce subtle post-landing motion, peak={peak}"
            );
            assert_eq!(
                a.resting, 32,
                "seed {seed}: agonal twitches must finish and allow clean sleep"
            );
            assert!(a.settled());
            let diff = a
                .joints()
                .iter()
                .zip(b.joints().iter())
                .map(|(x, y)| x.distance(*y))
                .fold(0.0_f32, f32::max);
            assert!(diff < 1e-6, "seed {seed}: agonal twitches must be deterministic");
        }
    }

    #[test]
    fn hit_joint_impulse_moves_target_joint_more_than_distant_joints_and_lifts() {
        let floor = [Solid::new(Vec3::new(-6., -1., -6.), Vec3::new(6., 0., 6.))];
        let mut b = simulated(1, 100, 4.5);
        assert!(b.settled());
        let before = b.joints();
        b.hit_joint_impulse(before[2], Vec3::new(2.8, 0.0, 0.0), true);
        assert!(!b.settled(), "hit_joint_impulse must wake settled corpse");
        assert!(b.jolt_grace > 0.1, "hit_joint_impulse must set jolt_grace");
        let mut peak_head_y = before[2].y;
        let mut max_head_move = 0.0_f32;
        let mut max_ankle_move = 0.0_f32;
        for _ in 0..12 {
            b.advance_on(DT, &floor);
            peak_head_y = peak_head_y.max(b.joints()[2].y);
            max_head_move = max_head_move.max(b.joints()[2].distance(before[2]));
            max_ankle_move = max_ankle_move.max(b.joints()[14].distance(before[14]));
        }
        assert!(
            peak_head_y <= before[2].y + 0.16,
            "grounded hit joint must stay bounded without launching: before={}, peak={peak_head_y}",
            before[2].y
        );
        assert!(
            max_head_move > 0.015 && max_head_move < 0.18 && max_head_move > max_ankle_move * 1.8,
            "target joint must move significantly more than distant joint: head={max_head_move}, ankle={max_ankle_move}"
        );

        // Interrupt stagger vs non-interrupt stagger trim.
        let mut runner = Body::new(Pose::default(), false, 0., Some(4), Vec3::NEG_Z * 1.2);
        for _ in 0..35 {
            runner.advance_on(DT, &floor);
        }
        assert_eq!(runner.variant(), Some(4));
        runner.hit_joint_impulse(runner.joints()[1], Vec3::X * 2.0, false);
        assert_eq!(runner.variant(), Some(4));
        assert!(runner.stagger_release_trim > 0.0);
        runner.hit_joint_impulse(runner.joints()[1], Vec3::X * 2.4, true);
        assert_eq!(
            runner.variant(),
            None,
            "interrupt_stagger=true must immediately transition into Verlet"
        );
    }

    #[test]
    fn hit_joint_impulse_grounded_corpse_stays_bounded_without_bounce() {
        let floor = [Solid::new(Vec3::new(-6., -1., -6.), Vec3::new(6., 0., 6.))];
        let mut b = Body::new(Pose::default(), false, 0., Some(1), Vec3::ZERO);
        for _ in 0..450 {
            b.advance_on(DT, &floor);
        }
        assert!(b.settled());
        assert_ne!(b.supports, 0);
        let before = b.joints();

        // Oversized impulse with strong upward Y must clamp to 2.6 and zero vertical input when grounded.
        b.hit_joint_impulse(before[2], Vec3::new(9.0, 6.0, 0.0), true);
        assert!(!b.settled());
        assert!((b.jolt_grace - 0.11).abs() < 1e-6);
        let mut max_head_dy = 0.0_f32;
        let mut max_pelvis_dy = 0.0_f32;
        let mut max_head_move = 0.0_f32;
        let mut max_ankle_move = 0.0_f32;
        for _ in 0..20 {
            b.advance_on(DT, &floor);
            let j = b.joints();
            max_head_dy = max_head_dy.max(j[2].y - before[2].y);
            max_pelvis_dy = max_pelvis_dy.max(j[0].y - before[0].y);
            max_head_move = max_head_move.max(j[2].distance(before[2]));
            max_ankle_move = max_ankle_move.max(j[14].distance(before[14]));
        }
        assert!(
            max_pelvis_dy < 0.05 && max_head_dy < 0.12,
            "grounded corpse must not bounce/launch on hit: pelvis_dy={max_pelvis_dy}, head_dy={max_head_dy}"
        );
        assert!(
            max_head_move > 0.015 && max_head_move < 0.16 && max_head_move > max_ankle_move * 1.8,
            "localized hit joint jolt must stay bounded and dominate distant joints: head={max_head_move}, ankle={max_ankle_move}"
        );
    }
}
