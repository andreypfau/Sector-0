use bevy::core_pipeline::core_3d::CORE_3D_DEPTH_FORMAT;
use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::prelude::*;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue};
use bevy::render::{ExtractSchedule, MainWorld, RenderApp};
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};
use mcrs_minecraft_block::definition::{BlockStateFlags, Blocks};
use mcrs_minecraft_client_world::column_store::ColumnStore;
use mcrs_minecraft_render::{DEPTH_COMPARE, FrameView, WorldPass};
use mcrs_minecraft_volume::BlockVolume;
use mcrs_voxel::BlockPos;
use sector0_protocol::ServerMessage;
use sector0_protocol::messages::{FLAG_BLOWOUT_VENTING, FLAG_FIRE_ACTIVE, ImpactKind};

use crate::protocol_bridge::{Sector0ClientWorldState, Sector0ServerEvent};
use crate::render::config::{OpticsMode, Sector0RenderConfig};
use crate::render::decal_pass::Sector0DecalStore;
use crate::render::depth_copy::Sector0DepthCopy;
use crate::render::hdr_lighting::{Sector0HdrTarget, run_hdr_lighting};
use crate::render::light_cluster::{DynamicLightInput, Sector0DynamicLights};
use crate::render::water_pass::run_water_pass;
use crate::tactical::physics::SecondaryPhysicsState;

pub const MAX_PARTICLES: usize = 16_384;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParticleKind {
    Smoke = 0,
    Fireball = 1,
    ShockRing = 2,
    Spark = 3,
    VoxelClod = 4,
}

#[derive(Clone, Debug)]
pub struct Particle {
    pub pos_world: [f64; 3],
    pub vel: [f32; 3],
    pub size: f32,
    pub grow_rate: f32,
    pub color_hdr: [f32; 3],
    pub alpha: f32,
    pub kind: ParticleKind,
    pub rot_rad: f32,
    pub gravity: f32,
    pub drag: f32,
    pub age: f32,
    pub lifetime: f32,
    pub soft_fade: f32,
}

#[derive(Clone, Debug)]
pub struct ActiveSmokeCloud {
    pub center: [f64; 3],
    pub velocity: [f32; 3],
    pub radius_m: f32,
    pub remaining_s: f32,
    pub blocks_thermal: bool,
    pub emit_accum_s: f32,
}

#[derive(Resource, Default, Debug)]
pub struct Sector0VfxPool {
    pub particles: Vec<Particle>,
    pub smoke_clouds: Vec<ActiveSmokeCloud>,
    pub vehicle_fire_accum_s: f32,
    rng_state: u64,
}

impl Sector0VfxPool {
    fn next_rand(&mut self) -> f32 {
        self.rng_state = self
            .rng_state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.rng_state >> 40) as f32) / ((1u32 << 24) as f32)
    }

    fn rand_signed(&mut self) -> f32 {
        self.next_rand() * 2.0 - 1.0
    }

    pub fn push(&mut self, p: Particle) {
        if !p.pos_world.iter().all(|v| v.is_finite())
            || !p.vel.iter().all(|v| v.is_finite())
            || !p.size.is_finite()
            || !p.lifetime.is_finite()
            || p.lifetime <= 0.0
        {
            return;
        }
        if self.particles.len() >= MAX_PARTICLES {
            self.particles.swap_remove(0);
        }
        self.particles.push(p);
    }

    pub fn spawn_explosion(
        &mut self,
        pos: [f64; 3],
        radius: f32,
        lights: Option<&mut Sector0DynamicLights>,
        decals: Option<&mut Sector0DecalStore>,
    ) {
        let r = radius.clamp(0.8, 14.0);
        // Bright HDR fireball core (values > 2.5 drive strong Kawase bloom!).
        for _ in 0..14 {
            let spread = r * 0.35;
            let part = Particle {
                pos_world: [
                    pos[0] + f64::from(self.rand_signed() * spread),
                    pos[1] + 0.6 + f64::from(self.next_rand() * spread),
                    pos[2] + f64::from(self.rand_signed() * spread),
                ],
                vel: [
                    self.rand_signed() * 2.4,
                    1.5 + self.next_rand() * 3.5,
                    self.rand_signed() * 2.4,
                ],
                size: 0.7 + self.next_rand() * (r * 0.45),
                grow_rate: 1.8,
                color_hdr: [4.2, 1.9, 0.45],
                alpha: 0.95,
                kind: ParticleKind::Fireball,
                rot_rad: self.next_rand() * std::f32::consts::TAU,
                gravity: -0.6,
                drag: 2.0,
                age: 0.0,
                lifetime: 0.45 + self.next_rand() * 0.45,
                soft_fade: 1.0,
            };
            self.push(part);
        }
        // Expanding shockwave ring
        self.push(Particle {
            pos_world: [pos[0], pos[1] + 0.5, pos[2]],
            vel: [0.0, 0.2, 0.0],
            size: r * 0.5,
            grow_rate: r * 6.0,
            color_hdr: [1.4, 1.25, 1.05],
            alpha: 0.72,
            kind: ParticleKind::ShockRing,
            rot_rad: 0.0,
            gravity: 0.0,
            drag: 0.0,
            age: 0.0,
            lifetime: 0.40,
            soft_fade: 1.0,
        });
        // Billowing smoke plume
        for _ in 0..24 {
            let part = Particle {
                pos_world: [
                    pos[0] + f64::from(self.rand_signed() * r * 0.5),
                    pos[1] + 0.8 + f64::from(self.next_rand() * r * 0.4),
                    pos[2] + f64::from(self.rand_signed() * r * 0.5),
                ],
                vel: [
                    self.rand_signed() * 1.8,
                    1.2 + self.next_rand() * 2.6,
                    self.rand_signed() * 1.8,
                ],
                size: 0.9 + self.next_rand() * 1.1,
                grow_rate: 1.4,
                color_hdr: [0.14, 0.13, 0.12],
                alpha: 0.82,
                kind: ParticleKind::Smoke,
                rot_rad: self.next_rand() * std::f32::consts::TAU,
                gravity: -0.35,
                drag: 1.1,
                age: 0.0,
                lifetime: 2.2 + self.next_rand() * 2.0,
                soft_fade: 1.0,
            };
            self.push(part);
        }
        // Sparks + voxel dirt clods
        for _ in 0..18 {
            let part = Particle {
                pos_world: [pos[0], pos[1] + 0.4, pos[2]],
                vel: [
                    self.rand_signed() * 8.5,
                    4.0 + self.next_rand() * 8.0,
                    self.rand_signed() * 8.5,
                ],
                size: 0.22 + self.next_rand() * 0.18,
                grow_rate: 0.0,
                color_hdr: [5.5, 2.8, 0.8],
                alpha: 1.0,
                kind: ParticleKind::Spark,
                rot_rad: self.next_rand() * std::f32::consts::TAU,
                gravity: 14.0,
                drag: 0.5,
                age: 0.0,
                lifetime: 0.6 + self.next_rand() * 0.7,
                soft_fade: 0.0,
            };
            self.push(part);
        }
        for _ in 0..14 {
            let part = Particle {
                pos_world: [pos[0], pos[1] + 0.3, pos[2]],
                vel: [
                    self.rand_signed() * 5.5,
                    3.5 + self.next_rand() * 6.5,
                    self.rand_signed() * 5.5,
                ],
                size: 0.14 + self.next_rand() * 0.12,
                grow_rate: 0.0,
                color_hdr: [0.16, 0.12, 0.08],
                alpha: 1.0,
                kind: ParticleKind::VoxelClod,
                rot_rad: self.next_rand() * std::f32::consts::TAU,
                gravity: 18.0,
                drag: 0.2,
                age: 0.0,
                lifetime: 1.8 + self.next_rand() * 1.2,
                soft_fade: 0.0,
            };
            self.push(part);
        }

        if let Some(lights) = lights {
            lights.push_transient(
                DynamicLightInput::point(
                    [pos[0], pos[1] + 1.4, pos[2]],
                    r * 6.5,
                    [1.0, 0.58, 0.20],
                    14.0,
                ),
                0.75,
            );
        }
        if let Some(decals) = decals {
            decals.push_scorch(pos, r * 0.85);
        }
    }

    pub fn spawn_smoke_cloud(&mut self, pos: [f64; 3], radius: f32) {
        let r = radius.clamp(1.0, 10.0);
        for _ in 0..12 {
            let part = Particle {
                pos_world: [
                    pos[0] + f64::from(self.rand_signed() * r * 0.5),
                    pos[1] + f64::from(self.next_rand() * r * 0.4),
                    pos[2] + f64::from(self.rand_signed() * r * 0.5),
                ],
                vel: [
                    self.rand_signed() * 0.5,
                    0.4 + self.next_rand() * 0.6,
                    self.rand_signed() * 0.5,
                ],
                size: 1.1 + self.next_rand() * 0.9,
                grow_rate: 0.6,
                color_hdr: [0.42, 0.44, 0.45],
                alpha: 0.72,
                kind: ParticleKind::Smoke,
                rot_rad: self.next_rand() * std::f32::consts::TAU,
                gravity: -0.1,
                drag: 0.8,
                age: 0.0,
                lifetime: 4.5 + self.next_rand() * 2.5,
                soft_fade: 1.0,
            };
            self.push(part);
        }
    }

    pub fn spawn_muzzle_blast(&mut self, pos: [f64; 3], lights: Option<&mut Sector0DynamicLights>) {
        let rot = self.next_rand() * std::f32::consts::TAU;
        self.push(Particle {
            pos_world: pos,
            vel: [0.0, 0.3, 0.0],
            size: 1.1,
            grow_rate: 2.2,
            color_hdr: [5.0, 2.4, 0.6],
            alpha: 0.95,
            kind: ParticleKind::Fireball,
            rot_rad: rot,
            gravity: 0.0,
            drag: 3.0,
            age: 0.0,
            lifetime: 0.14,
            soft_fade: 1.0,
        });
        if let Some(lights) = lights {
            lights.push_transient(
                DynamicLightInput::point(pos, 22.0, [1.0, 0.70, 0.30], 10.0),
                0.15,
            );
        }
    }

    pub fn step(&mut self, dt: f32, is_solid: impl Fn(IVec3) -> bool) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        let dt = dt.min(0.1);
        self.particles.retain_mut(|p| {
            p.age += dt;
            if p.age >= p.lifetime {
                return false;
            }
            let damp = (1.0 - p.drag * dt).clamp(0.1, 1.0);
            p.vel[0] *= damp;
            p.vel[1] = (p.vel[1] - p.gravity * dt) * damp;
            p.vel[2] *= damp;

            let nx = p.pos_world[0] + f64::from(p.vel[0] * dt);
            let ny = p.pos_world[1] + f64::from(p.vel[1] * dt);
            let nz = p.pos_world[2] + f64::from(p.vel[2] * dt);
            let cell = IVec3::new(nx.floor() as i32, ny.floor() as i32, nz.floor() as i32);
            if p.kind == ParticleKind::VoxelClod && p.vel[1] < 0.0 && is_solid(cell) {
                p.vel[0] *= 0.35;
                p.vel[1] = 0.0;
                p.vel[2] *= 0.35;
                p.pos_world[1] = f64::from(cell.y + 1) + 0.06;
            } else {
                p.pos_world = [nx, ny, nz];
            }
            p.size = (p.size + p.grow_rate * dt).max(0.04);
            true
        });
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct VfxUniforms {
    clip_from_relative: [[f32; 4]; 4],
    relative_from_clip: [[f32; 4]; 4],
    cam_right: [f32; 4],
    cam_up: [f32; 4],
    viewport: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ParticleInstanceGpu {
    pos_size: [f32; 4],
    color_alpha: [f32; 4],
    meta: [f32; 4],
}

#[derive(Resource, Default)]
pub(crate) struct ExtractedVfx {
    config: Sector0RenderConfig,
    particles: Vec<Particle>,
}

#[derive(Resource)]
pub(crate) struct VfxGpuPipeline {
    pipeline: wgpu::RenderPipeline,
    bgl: wgpu::BindGroupLayout,
    uniform_buf: wgpu::Buffer,
    instances_buf: wgpu::Buffer,
}

pub struct Sector0VfxPassPlugin;

impl Plugin for Sector0VfxPassPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Sector0VfxPool>()
            .add_systems(Update, (consume_server_vfx_events, step_vfx_pool).chain());

        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_resource::<ExtractedVfx>()
            .add_systems(ExtractSchedule, extract_vfx)
            .add_systems(
                Core3d,
                run_vfx_pass
                    .in_set(Core3dSystems::MainPass)
                    .after(WorldPass::Forward)
                    .after(run_hdr_lighting)
                    .after(run_water_pass)
                    .before(mcrs_minecraft_gui_render::draw_gui),
            );
    }
}

fn consume_server_vfx_events(
    mut events: MessageReader<Sector0ServerEvent>,
    mut pool: ResMut<Sector0VfxPool>,
    mut lights: ResMut<Sector0DynamicLights>,
    mut decals: ResMut<Sector0DecalStore>,
) {
    for ev in events.read() {
        match &ev.message {
            ServerMessage::ProjectileSpawn(p) => {
                if p.caliber_mm >= 35.0 {
                    pool.spawn_muzzle_blast(p.origin, Some(&mut lights));
                } else if p.caliber_mm >= 12.0 {
                    lights.push_transient(
                        DynamicLightInput::point(p.origin, 8.0, [1.0, 0.72, 0.35], 3.0),
                        0.06,
                    );
                }
            }
            ServerMessage::ProjectileImpact(imp) => {
                if matches!(imp.kind, ImpactKind::Ricochet | ImpactKind::NonPenetration) {
                    // Ricochet / non-penetration: bright sparks only, no scorch crater!
                    for _ in 0..10 {
                        let part = Particle {
                            pos_world: imp.pos,
                            vel: [
                                imp.normal[0] * 4.0 + pool.rand_signed() * 3.5,
                                imp.normal[1] * 4.0 + 1.5 + pool.next_rand() * 3.5,
                                imp.normal[2] * 4.0 + pool.rand_signed() * 3.5,
                            ],
                            size: 0.08,
                            grow_rate: 0.0,
                            color_hdr: [4.5, 2.6, 0.8],
                            alpha: 0.95,
                            kind: ParticleKind::Spark,
                            rot_rad: 0.0,
                            gravity: 9.8,
                            drag: 0.6,
                            age: 0.0,
                            lifetime: 0.45,
                            soft_fade: 0.4,
                        };
                        pool.push(part);
                    }
                } else {
                    let r = (imp.caliber_mm / 45.0).clamp(1.2, 5.5);
                    pool.spawn_explosion(imp.pos, r, Some(&mut lights), Some(&mut decals));
                }
            }
            ServerMessage::BlastWaveEvent(blast) => {
                pool.spawn_explosion(
                    blast.origin,
                    blast.max_radius_m.clamp(1.5, 12.0),
                    Some(&mut lights),
                    Some(&mut decals),
                );
            }
            ServerMessage::SmokeCloud(smoke) => {
                pool.spawn_smoke_cloud(smoke.center, smoke.radius_m);
                if pool.smoke_clouds.len() < 24 && smoke.center.iter().all(|v| v.is_finite()) {
                    pool.smoke_clouds.push(ActiveSmokeCloud {
                        center: smoke.center,
                        velocity: smoke.velocity,
                        radius_m: smoke.radius_m.clamp(2.0, 22.0),
                        remaining_s: smoke.duration_s.clamp(2.0, 35.0),
                        blocks_thermal: smoke.blocks_thermal,
                        emit_accum_s: 0.0,
                    });
                }
            }
            ServerMessage::BlockDecalBatch(batch) => {
                for d in &batch.decals {
                    let (off, normal) = match d.face {
                        0 => ([0.5, 0.0, 0.5], [0.0, -1.0, 0.0]),
                        2 => ([0.5, 0.5, 0.0], [0.0, 0.0, -1.0]),
                        3 => ([0.5, 0.5, 1.0], [0.0, 0.0, 1.0]),
                        4 => ([0.0, 0.5, 0.5], [-1.0, 0.0, 0.0]),
                        5 => ([1.0, 0.5, 0.5], [1.0, 0.0, 0.0]),
                        _ => ([0.5, 1.0, 0.5], [0.0, 1.0, 0.0]),
                    };
                    let pos = [
                        f64::from(d.pos[0]) + off[0],
                        f64::from(d.pos[1]) + off[1],
                        f64::from(d.pos[2]) + off[2],
                    ];
                    let support = Some(IVec3::new(d.pos[0], d.pos[1], d.pos[2]));
                    let (kind, color, half, alpha) = match d.kind {
                        sector0_protocol::DecalKind::BlastScorch => (
                            crate::render::decal_pass::DecalKind::ScorchCrater,
                            [0.025, 0.022, 0.020],
                            [0.85, 0.45, 0.85],
                            0.85,
                        ),
                        sector0_protocol::DecalKind::ShrapnelChips => (
                            crate::render::decal_pass::DecalKind::BulletHole,
                            [0.06, 0.06, 0.06],
                            [0.40, 0.40, 0.40],
                            0.80,
                        ),
                        sector0_protocol::DecalKind::TrackRut => (
                            crate::render::decal_pass::DecalKind::TrackMark,
                            [0.04, 0.035, 0.028],
                            [0.65, 0.35, 0.65],
                            0.72,
                        ),
                        sector0_protocol::DecalKind::BloodPool => (
                            crate::render::decal_pass::DecalKind::BloodDecal,
                            [0.24, 0.012, 0.012],
                            [0.55, 0.35, 0.55],
                            0.88,
                        ),
                    };
                    decals.push(crate::render::decal_pass::DecalEntry {
                        pos_world: pos,
                        yaw_rad: 0.0,
                        normal,
                        half_extents: half,
                        kind,
                        color,
                        alpha,
                        seed: (d.pos[0].wrapping_mul(31) ^ d.pos[2]) as f32 * 0.13,
                        support_block: support,
                    });
                }
            }
            _ => {}
        }
    }
}

fn step_vfx_pool(
    time: Res<Time>,
    columns: Option<Res<ColumnStore>>,
    blocks: Option<Res<Blocks>>,
    world_state: Option<Res<Sector0ClientWorldState>>,
    render_cfg: Option<Res<Sector0RenderConfig>>,
    mut lights: Option<ResMut<Sector0DynamicLights>>,
    mut pool: ResMut<Sector0VfxPool>,
) {
    let dt = time.delta_secs().clamp(0.0, 0.15);
    let flir_active = render_cfg.as_deref().is_some_and(|c| {
        matches!(
            c.optics,
            OpticsMode::FlirWhiteHot | OpticsMode::FlirBlackHot
        )
    });

    // Step sustained smoke clouds (`duration_s`, `velocity`, thermal-blocking opacity).
    let mut new_smoke = Vec::new();
    pool.smoke_clouds.retain_mut(|sc| {
        sc.remaining_s -= dt;
        if sc.remaining_s <= 0.0 {
            return false;
        }
        sc.center[0] += f64::from(sc.velocity[0] * dt);
        sc.center[1] += f64::from(sc.velocity[1] * dt);
        sc.center[2] += f64::from(sc.velocity[2] * dt);
        sc.emit_accum_s += dt;
        if sc.emit_accum_s >= 0.45 {
            sc.emit_accum_s = 0.0;
            new_smoke.push((sc.center, sc.radius_m, sc.blocks_thermal));
        }
        true
    });
    for (c, r, blocks_th) in new_smoke {
        let alpha = if flir_active && !blocks_th {
            0.12
        } else {
            0.72
        };
        let col = if flir_active && blocks_th {
            [1.6, 1.6, 1.6]
        } else {
            [0.36, 0.35, 0.33]
        };
        let p = Particle {
            pos_world: [
                c[0] + f64::from(pool.rand_signed() * r * 0.45),
                c[1] + f64::from(pool.next_rand() * r * 0.35),
                c[2] + f64::from(pool.rand_signed() * r * 0.45),
            ],
            vel: [pool.rand_signed() * 0.4, 0.35, pool.rand_signed() * 0.4],
            size: r * 0.65,
            grow_rate: 0.45,
            color_hdr: col,
            alpha,
            kind: ParticleKind::Smoke,
            rot_rad: pool.next_rand() * std::f32::consts::TAU,
            gravity: -0.06,
            drag: 1.0,
            age: 0.0,
            lifetime: 2.2,
            soft_fade: 1.0,
        };
        pool.push(p);
    }

    // Periodic burning-wreck flames, vertical ammo-blowout jets, and detached turret smoke trails.
    pool.vehicle_fire_accum_s += dt;
    if pool.vehicle_fire_accum_s >= 0.14
        && let Some(ws) = world_state.as_deref()
    {
        pool.vehicle_fire_accum_s = 0.0;
        for v in ws.vehicles.values() {
            if (v.flags & FLAG_FIRE_ACTIVE) != 0 {
                let p = Particle {
                    pos_world: [v.pos[0], v.pos[1] + 1.85, v.pos[2]],
                    vel: [pool.rand_signed() * 0.4, 2.2, pool.rand_signed() * 0.4],
                    size: 0.95,
                    grow_rate: 0.9,
                    color_hdr: [3.8, 1.5, 0.25],
                    alpha: 0.90,
                    kind: ParticleKind::Fireball,
                    rot_rad: pool.next_rand() * std::f32::consts::TAU,
                    gravity: -0.8,
                    drag: 1.2,
                    age: 0.0,
                    lifetime: 0.75,
                    soft_fade: 0.8,
                };
                pool.push(p);
                let s = Particle {
                    pos_world: [v.pos[0], v.pos[1] + 2.4, v.pos[2]],
                    vel: [pool.rand_signed() * 0.6, 2.8, pool.rand_signed() * 0.6],
                    size: 1.35,
                    grow_rate: 1.4,
                    color_hdr: [0.09, 0.085, 0.08],
                    alpha: 0.78,
                    kind: ParticleKind::Smoke,
                    rot_rad: pool.next_rand() * std::f32::consts::TAU,
                    gravity: -0.35,
                    drag: 0.8,
                    age: 0.0,
                    lifetime: 2.4,
                    soft_fade: 1.0,
                };
                pool.push(s);
                if let Some(ref mut l) = lights {
                    l.push_transient(
                        DynamicLightInput::point(
                            [v.pos[0], v.pos[1] + 2.2, v.pos[2]],
                            16.0,
                            [1.0, 0.45, 0.12],
                            3.2,
                        ),
                        0.18,
                    );
                }
            }
            if (v.flags & FLAG_BLOWOUT_VENTING) != 0 {
                // High-velocity vertical blowout flame plume above turret bustle.
                let jet = Particle {
                    pos_world: [v.pos[0], v.pos[1] + 2.6, v.pos[2]],
                    vel: [pool.rand_signed() * 0.35, 9.5, pool.rand_signed() * 0.35],
                    size: 1.25,
                    grow_rate: 1.8,
                    color_hdr: [5.5, 2.4, 0.45],
                    alpha: 0.95,
                    kind: ParticleKind::Fireball,
                    rot_rad: pool.next_rand() * std::f32::consts::TAU,
                    gravity: -1.5,
                    drag: 0.6,
                    age: 0.0,
                    lifetime: 0.55,
                    soft_fade: 0.6,
                };
                pool.push(jet);
            }
        }
        for td in ws.detached_turrets.values() {
            if !td.state.resting {
                let puff = Particle {
                    pos_world: [td.state.pos.x, td.state.pos.y + 0.5, td.state.pos.z],
                    vel: [0.0, 1.2, 0.0],
                    size: 1.1,
                    grow_rate: 1.2,
                    color_hdr: [0.14, 0.13, 0.12],
                    alpha: 0.72,
                    kind: ParticleKind::Smoke,
                    rot_rad: 0.0,
                    gravity: -0.2,
                    drag: 1.0,
                    age: 0.0,
                    lifetime: 1.6,
                    soft_fade: 0.9,
                };
                pool.push(puff);
            }
        }
    }

    pool.step(dt, |b| {
        if let (Some(columns), Some(blocks)) = (columns.as_deref(), blocks.as_deref()) {
            columns.block(BlockPos::new(b.x, b.y, b.z)).is_ok_and(|id| {
                let flags = blocks.state(id).flags;
                !flags.contains(BlockStateFlags::IS_AIR)
                    && flags.contains(BlockStateFlags::IS_SOLID_RENDER)
            })
        } else {
            false
        }
    });
}

fn extract_vfx(main: Res<MainWorld>, mut extracted: ResMut<ExtractedVfx>) {
    extracted.particles.clear();
    if let Some(cfg) = main.get_resource::<Sector0RenderConfig>() {
        extracted.config = *cfg;
    }
    if let Some(pool) = main.get_resource::<Sector0VfxPool>() {
        extracted.particles.extend(pool.particles.iter().cloned());
    }
    // Live 3D projectile HDR tracers + rocket plumes.
    if let Some(ws) = main.get_resource::<Sector0ClientWorldState>() {
        for p in ws.projectiles.values() {
            extracted.particles.push(Particle {
                pos_world: p.pos,
                vel: [0.0; 3],
                size: if p.caliber_mm >= 100.0 { 0.45 } else { 0.18 },
                grow_rate: 0.0,
                color_hdr: [6.0, 2.8, 0.75],
                alpha: 0.98,
                kind: ParticleKind::Fireball,
                rot_rad: 0.0,
                gravity: 0.0,
                drag: 0.0,
                age: 0.0,
                lifetime: 1.0,
                soft_fade: 0.2,
            });
        }
        // Visual corpse markers for downed/ragdolled bodies.
        for c in ws.corpses.values() {
            extracted.particles.push(Particle {
                pos_world: [c.pos[0], c.pos[1] + 0.25, c.pos[2]],
                vel: [0.0; 3],
                size: 0.52,
                grow_rate: 0.0,
                color_hdr: [0.30, 0.34, 0.26],
                alpha: 0.92,
                kind: ParticleKind::VoxelClod,
                rot_rad: 0.0,
                gravity: 0.0,
                drag: 0.0,
                age: 0.0,
                lifetime: 1.0,
                soft_fade: 0.1,
            });
        }
    }
    // Visual tumbled brass shell casings.
    if let Some(phys) = main.get_resource::<SecondaryPhysicsState>() {
        for c in phys.casings.iter().take(128) {
            extracted.particles.push(Particle {
                pos_world: [c.pos.x, c.pos.y, c.pos.z],
                vel: [0.0; 3],
                size: 0.065,
                grow_rate: 0.0,
                color_hdr: [1.4, 1.05, 0.28],
                alpha: 0.95,
                kind: ParticleKind::Spark,
                rot_rad: c.age_s * 12.0,
                gravity: 0.0,
                drag: 0.0,
                age: 0.0,
                lifetime: 1.0,
                soft_fade: 0.1,
            });
        }
    }
}

fn create_vfx_pipeline(device: &wgpu::Device) -> VfxGpuPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("sector0_vfx_particle_wgsl"),
        source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/vfx_particle.wgsl").into()),
    });
    let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("sector0_vfx_bgl"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
        ],
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("sector0_vfx_layout"),
        bind_group_layouts: &[Some(&bgl)],
        immediate_size: 0,
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("sector0_vfx_pipeline"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            cull_mode: None,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: CORE_3D_DEPTH_FORMAT,
            depth_write_enabled: Some(false),
            depth_compare: Some(DEPTH_COMPARE),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: Sector0HdrTarget::FORMAT,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    });
    let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_vfx_uniforms"),
        size: std::mem::size_of::<VfxUniforms>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let instances_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_vfx_instances"),
        size: (MAX_PARTICLES * std::mem::size_of::<ParticleInstanceGpu>()) as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    VfxGpuPipeline {
        pipeline,
        bgl,
        uniform_buf,
        instances_buf,
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn run_vfx_pass(
    mut commands: Commands,
    extracted: Res<ExtractedVfx>,
    frame_view: Option<Res<FrameView>>,
    depth_copy: Option<Res<Sector0DepthCopy>>,
    hdr_target: Option<Res<Sector0HdrTarget>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    pipe_opt: Option<Res<VfxGpuPipeline>>,
    mut ctx: RenderContext,
) {
    let wgpu_dev = device.wgpu_device();
    if pipe_opt.is_none() {
        commands.insert_resource(create_vfx_pipeline(wgpu_dev));
        return;
    }
    let plan = extracted.config.resolve();
    if !plan.use_hdr_pipeline || !plan.enable_vfx || extracted.particles.is_empty() {
        return;
    }
    let (Some(frame_view), Some(depth_copy), Some(hdr_target), Some(pipe)) =
        (frame_view, depth_copy, hdr_target, pipe_opt)
    else {
        return;
    };

    let cam_sec = frame_view.camera_section;
    let cam_off = Vec3::new(
        frame_view.camera_offset.x,
        frame_view.camera_offset.y,
        frame_view.camera_offset.z,
    );
    let mut gpu_parts: Vec<(f32, ParticleInstanceGpu)> =
        Vec::with_capacity(extracted.particles.len().min(MAX_PARTICLES));
    for p in extracted.particles.iter().take(MAX_PARTICLES) {
        let rel = Vec3::new(
            (p.pos_world[0] - f64::from(cam_sec.x) * 16.0) as f32,
            (p.pos_world[1] - f64::from(cam_sec.y) * 16.0) as f32,
            (p.pos_world[2] - f64::from(cam_sec.z) * 16.0) as f32,
        );
        let age_01 = (p.age / p.lifetime).clamp(0.0, 1.0);
        let fade = (1.0 - age_01 * age_01).clamp(0.0, 1.0);
        gpu_parts.push((
            rel.distance_squared(cam_off),
            ParticleInstanceGpu {
                pos_size: [rel.x, rel.y, rel.z, p.size],
                color_alpha: [
                    p.color_hdr[0],
                    p.color_hdr[1],
                    p.color_hdr[2],
                    (p.alpha * fade).clamp(0.0, 1.0),
                ],
                meta: [p.kind as u32 as f32, p.rot_rad, age_01, p.soft_fade],
            },
        ));
    }
    // Sort back-to-front so smoke & fireballs alpha-blend cleanly.
    gpu_parts.sort_by(|a, b| b.0.total_cmp(&a.0));
    let flat: Vec<ParticleInstanceGpu> = gpu_parts.into_iter().map(|(_, g)| g).collect();
    if flat.is_empty() {
        return;
    }
    queue.write_buffer(&pipe.instances_buf, 0, bytemuck::cast_slice(&flat));

    let clip_from_rel = Mat4::from_cols_array(&frame_view.clip_from_relative.to_cols_array());
    let rel_from_clip = clip_from_rel.inverse();
    // Extract camera right/up vectors from inverse view-projection at screen center.
    let c0 = rel_from_clip.project_point3(Vec3::new(0.0, 0.0, 0.5));
    let cr = rel_from_clip.project_point3(Vec3::new(0.1, 0.0, 0.5));
    let cu = rel_from_clip.project_point3(Vec3::new(0.0, 0.1, 0.5));
    let cam_right = (cr - c0).normalize_or_zero();
    let cam_up = (cu - c0).normalize_or_zero();

    let u = VfxUniforms {
        clip_from_relative: clip_from_rel.to_cols_array_2d(),
        relative_from_clip: rel_from_clip.to_cols_array_2d(),
        cam_right: [cam_right.x, cam_right.y, cam_right.z, 0.0],
        cam_up: [cam_up.x, cam_up.y, cam_up.z, 0.0],
        viewport: [hdr_target.size.x as f32, hdr_target.size.y as f32, 0.0, 0.0],
    };
    queue.write_buffer(&pipe.uniform_buf, 0, bytemuck::bytes_of(&u));

    let bg = wgpu_dev.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("sector0_vfx_bg"),
        layout: &pipe.bgl,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: pipe.uniform_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: pipe.instances_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(&depth_copy.view),
            },
        ],
    });

    let mut pass = ctx
        .command_encoder()
        .begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("sector0_vfx_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &hdr_target.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &depth_copy.view,
                // depth_ops: None marks attachment DEPTH_STENCIL_READ so depth_copy can also be sampled.
                depth_ops: None,
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
    pass.set_pipeline(&pipe.pipeline);
    pass.set_bind_group(0, &bg, &[]);
    pass.draw(0..6, 0..flat.len() as u32);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_vfx_pool_enforces_16384_cap_and_finite_physics() {
        let mut pool = Sector0VfxPool::default();
        for _ in 0..400 {
            pool.spawn_explosion([0.0, -59.0, 0.0], 3.0, None, None);
        }
        assert!(pool.particles.len() <= MAX_PARTICLES);
        pool.step(f32::NAN, |_| false);
        pool.step(0.016, |b| b.y < -60);
        for p in &pool.particles {
            assert!(p.pos_world.iter().all(|v| v.is_finite()));
            assert!(p.vel.iter().all(|v| v.is_finite()));
            assert!(p.size.is_finite());
        }
    }
}
