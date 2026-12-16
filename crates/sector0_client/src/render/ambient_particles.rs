use std::collections::{HashMap, HashSet};

use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue};
use bevy::render::{ExtractSchedule, MainWorld, RenderApp};
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};
use mcrs_minecraft_client::camera::PlayerCamera;
use mcrs_minecraft_client_world::column_store::ColumnStore;
use mcrs_minecraft_client_world::joined_game::JoinedGame;
use mcrs_minecraft_client_world::player::Player;
use mcrs_minecraft_engine_world::entity::physics::Transform as PhysicsTransform;
use mcrs_minecraft_entity_render::PlayerModel;
use mcrs_minecraft_entity_visual::{CameraMode, ClientEntity, Motion as EntityMotion};
use mcrs_minecraft_network::client::ConnectionEnded;
use mcrs_minecraft_render::sky::ExtractedSky;
use mcrs_minecraft_render::{CameraOrigin, FrameView, WorldPass};
use mcrs_minecraft_volume::BiomeVolume;
use mcrs_voxel::BlockPos;
use sector0_protocol::messages::{NPC_AI_FLAG_CROUCHING, NPC_AI_FLAG_DOWNED, NpcPosture};

use crate::infantry::state::InfantryControlState;
use crate::protocol_bridge::Sector0ClientWorldState;
use crate::render::atmosphere::{BiomeClimate, BiomeClimateTable, Sector0AtmosphereState};
use crate::render::config::Sector0RenderConfig;
use crate::render::depth_copy::Sector0DepthCopy;
use crate::render::hdr_lighting::Sector0HdrTarget;
use crate::render::shadow_pass::ShadowAtlasGpu;
use crate::render::vfx_pass::rain::{Roofs, f32_to_f16_bits};
use crate::render::vfx_pass::{Particle, ParticleKind, Sector0VfxPool};
use crate::vehicle::control::{VehicleControlState, mc_look_dir};

/// Common multiple of 16 (section), 24 (motes), 28 (ash), 32 (leaves), 160 (birds),
/// and 12/14 (Y boxes), and 0.8/0.6 * 3360 = 2688/2016 are exact multiples of 24/28/32.
const WRAP_PERIOD_I64: i64 = 3360;
const WRAP_PERIOD_F64: f64 = 3360.0;
const WRAP_PERIOD_F32: f32 = 3360.0;
const ROOF_GRID_DIM: u32 = 32;
const ROOF_CELL_BLOCKS: i32 = 2;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct AmbientParticleUniforms {
    clip_from_relative: [[f32; 4]; 4],
    relative_from_clip: [[f32; 4]; 4],
    cam_right_mote: [f32; 4], // xyz = cam_right, w = mote_alpha_scale
    cam_up_sec_y: [f32; 4],   // xyz = cam_up, w = (camera_section.y * 16)
    cam_pos_time: [f32; 4],   // xyz = camera_offset, w = time_sec
    cam_mod_travel: [f32; 4], // xyz = cam_world mod 3360, w = wind_travel mod 3360
    wind_weather: [f32; 4],   // x = wind_x, y = wind_z, z = wind_sec, w = snow_cover
    env_params: [f32; 4],     // x = day_factor, y = rain, z = bird_base_y, w = combat_intensity
    roof_vp: [f32; 4],        // x = roof_rel_origin_x, y = roof_rel_origin_z, z = vp_w, w = vp_h
    fog_cell: [f32; 4],       // rgb = linear fog/horizon tint, w = roof_cell_blocks
    layer_ends: [u32; 4],     // [end0, end1, end2, end3]
}

/// Partitions `budget` into cumulative end indices `[end0, end1, end2, end3]` for
/// Layer 0 (45% motes), Layer 1 (25% leaves/dust), Layer 2 (15% ash/embers), Layer 3 (15% 5-bird flocks).
#[must_use]
pub(crate) fn partition_layer_budget(budget: u32) -> [u32; 4] {
    if budget == 0 {
        return [0; 4];
    }
    // Round bird layer down to a multiple of 5 so every flock has 5 complete birds.
    let l3 = ((budget * 15) / 100) / 5 * 5;
    let l2 = (budget * 15) / 100;
    let l1 = (budget * 25) / 100;
    let l0 = budget.saturating_sub(l1 + l2 + l3);
    [l0, l0 + l1, l0 + l1 + l2, budget]
}

fn sanitize_f32(v: f32, lo: f32, hi: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v.clamp(lo, hi)
    } else {
        fallback
    }
}

fn srgb_to_linear(c: f32) -> f32 {
    let x = c.clamp(0.0, 1.0);
    if x <= 0.04045 {
        x / 12.92
    } else {
        ((x + 0.055) / 1.055).powf(2.4)
    }
}

#[derive(Resource)]
pub(crate) struct ExtractedAmbientParticles {
    config: Sector0RenderConfig,
    world_shown: bool,
    tactical_overhead_active: bool,
    live_feed: bool,
    time_sec: f32,
    wind_sec: f32,
    wind_travel: f32,
    rain: f32,
    thunder: f32,
    combat_haze: f32,
    blast_dust_veil: f32,
    ground_mist_base_y: f32,
    snow_cover: f32,
    roof_origin_x: i32,
    roof_origin_z: i32,
    roof_grid: [u16; 1024],
}

impl Default for ExtractedAmbientParticles {
    fn default() -> Self {
        Self {
            config: Sector0RenderConfig::default(),
            world_shown: false,
            tactical_overhead_active: false,
            live_feed: false,
            time_sec: 0.0,
            wind_sec: 0.0,
            wind_travel: 0.0,
            rain: 0.0,
            thunder: 0.0,
            combat_haze: 0.0,
            blast_dust_veil: 0.0,
            ground_mist_base_y: 62.0,
            snow_cover: 0.0,
            roof_origin_x: -32,
            roof_origin_z: -32,
            roof_grid: [f32_to_f16_bits(-1000.0); 1024],
        }
    }
}

#[derive(Resource)]
pub(crate) struct AmbientParticlePipeline {
    pipeline: wgpu::RenderPipeline,
    bgl: wgpu::BindGroupLayout,
    uniform_buf: wgpu::Buffer,
    roof_tex: wgpu::Texture,
    roof_view: wgpu::TextureView,
    _fallback_occl_tex: wgpu::Texture,
    fallback_occl_view: wgpu::TextureView,
    fallback_occl_samp: wgpu::Sampler,
}

impl AmbientParticlePipeline {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("sector0_ambient_particles_wgsl"),
            source: wgpu::ShaderSource::Wgsl(
                include_str!("../shaders/ambient_particles.wgsl").into(),
            ),
        });

        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sector0_ambient_particles_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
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
                        ty: wgpu::BufferBindingType::Uniform,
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
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 6,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 7,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sector0_ambient_particles_layout"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("sector0_ambient_particles_pipeline"),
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
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: Sector0HdrTarget::FORMAT,
                    // Preserve Sector0HdrTarget.a (smoke transmittance) so ambient motes/birds never punch holes in smoke.
                    blend: Some(wgpu::BlendState {
                        color: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::SrcAlpha,
                            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                            operation: wgpu::BlendOperation::Add,
                        },
                        alpha: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::Zero,
                            dst_factor: wgpu::BlendFactor::One,
                            operation: wgpu::BlendOperation::Add,
                        },
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sector0_ambient_particles_uniforms"),
            size: std::mem::size_of::<AmbientParticleUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let roof_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("sector0_ambient_roof_grid_32x32"),
            size: wgpu::Extent3d {
                width: ROOF_GRID_DIM,
                height: ROOF_GRID_DIM,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let roof_view = roof_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let fallback_occl_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("sector0_ambient_fallback_smoke_occl"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let clear_occl: [u16; 4] = [
            f32_to_f16_bits(1.0e4),
            f32_to_f16_bits(1.0),
            f32_to_f16_bits(1.0e4),
            f32_to_f16_bits(1.0e4),
        ];
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &fallback_occl_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            bytemuck::cast_slice(&clear_occl),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(8),
                rows_per_image: Some(1),
            },
            wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
        let fallback_occl_view =
            fallback_occl_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let fallback_occl_samp = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("sector0_ambient_fallback_smoke_occl_samp"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });

        Self {
            pipeline,
            bgl,
            uniform_buf,
            roof_tex,
            roof_view,
            _fallback_occl_tex: fallback_occl_tex,
            fallback_occl_view,
            fallback_occl_samp,
        }
    }
}

pub struct Sector0AmbientParticlesPlugin;

impl Plugin for Sector0AmbientParticlesPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, emit_cold_breath_vapor);
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_resource::<ExtractedAmbientParticles>()
            .add_systems(ExtractSchedule, extract_ambient_particles)
            .add_systems(
                Core3d,
                run_ambient_particles
                    .in_set(Core3dSystems::MainPass)
                    .after(WorldPass::Forward)
                    .after(super::hdr_lighting::run_hdr_lighting)
                    // Ordered after `smoke::draw` via `smoke::SmokePlugin` (`.before(run_ambient_particles)`)
                    // and transitively via `run_vfx_pass`.
                    .after(super::vfx_pass::run_vfx_pass)
                    // Run strictly before `glazing::draw` (cab glass) and transitively before
                    // `viewmodel_pass::draw_viewmodel_1p` (which is `.after(glazing::draw)`),
                    // preventing floating motes/leaves/ash from drawing over held 1P weapons/hands.
                    .before(super::geo_gbuffer::glazing::draw)
                    .before(super::post_chain::run_post_chain)
                    .before(mcrs_minecraft_gui_render::draw_gui),
            );
    }
}

const COLD_BREATH_BASE_HZ: f32 = 0.28;
const COLD_BREATH_MAX_HZ: f32 = 0.85;
const COLD_BREATH_PEER_RANGE_M: f64 = 24.0;

/// Returns true when local weather/biome air is cold enough to condense exhaled breath vapor
/// (`snow_cover > 0.25`, blizzard haze, or freezing biome temperature `< 0.25`).
#[must_use]
pub(crate) fn is_cold_breath_environment(
    snow_cover: f32,
    blizzard_haze: f32,
    biome_temp: Option<f32>,
) -> bool {
    (snow_cover.is_finite() && snow_cover > 0.25)
        || (blizzard_haze.is_finite() && blizzard_haze > 0.10)
        || biome_temp.is_some_and(|t| t.is_finite() && t < 0.25)
}

/// Respiratory exhale cadence in `[0.28, 0.85] Hz` driven by exertion and pain
/// (matching Java `ColdBreathController.computeBreathRateHz`).
#[must_use]
pub(crate) fn compute_cold_breath_rate_hz(leg_stamina_01: f32, pain_01: f32) -> f32 {
    let stam = if leg_stamina_01.is_finite() {
        leg_stamina_01.clamp(0.0, 1.0)
    } else {
        1.0
    };
    let pain = if pain_01.is_finite() {
        pain_01.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let exert = ((0.40 - stam) / 0.40).clamp(0.0, 1.0);
    let drive = exert.max(pain * 0.72).clamp(0.0, 1.0);
    COLD_BREATH_BASE_HZ + (COLD_BREATH_MAX_HZ - COLD_BREATH_BASE_HZ) * drive
}

/// Mouth vapor offset `(forward_m, vertical_m)` relative to eye position.
/// Drops cleanly below the 1P sightline during ADS so optics/iron sights stay unobstructed.
#[must_use]
pub(crate) fn compute_cold_breath_mouth_offset(
    first_person: bool,
    ads_progress_01: f32,
) -> (f32, f32) {
    if !first_person {
        return (0.15, -0.10);
    }
    let ads = if ads_progress_01.is_finite() {
        ads_progress_01.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let drop_blend = if ads > 0.15 {
        ((ads - 0.15) / 0.45).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (0.44 + 0.08 * drop_blend, -0.16 - 0.22 * drop_blend)
}

/// Emits 2-3 soft translucent cold-breath vapor puffs into `Sector0VfxPool`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_cold_breath_puff(
    pool: &mut Sector0VfxPool,
    eye_world: [f64; 3],
    look_dir: Vec3,
    inherit_vel: [f32; 3],
    exertion_01: f32,
    first_person: bool,
    ads_progress_01: f32,
) {
    if !eye_world.iter().all(|v| v.is_finite()) || !look_dir.is_finite() {
        return;
    }
    let dir = look_dir.normalize_or(Vec3::NEG_Z);
    let exert = if exertion_01.is_finite() {
        exertion_01.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let ads = if first_person && ads_progress_01.is_finite() {
        ads_progress_01.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (fwd_m, vert_m) = compute_cold_breath_mouth_offset(first_person, ads);
    let mx = eye_world[0] + f64::from(dir.x * fwd_m);
    let my = eye_world[1] + f64::from(vert_m + dir.y * fwd_m * 0.35);
    let mz = eye_world[2] + f64::from(dir.z * fwd_m);

    let count = if exert > 0.55 { 3 } else { 2 };
    let ads_att = 1.0 - 0.45 * ads;
    let base_alpha = ((if first_person { 0.12 } else { 0.20 }) + 0.12 * exert) * ads_att;
    let iv = [
        if inherit_vel[0].is_finite() {
            inherit_vel[0].clamp(-12.0, 12.0)
        } else {
            0.0
        },
        if inherit_vel[1].is_finite() {
            inherit_vel[1].clamp(-12.0, 12.0)
        } else {
            0.0
        },
        if inherit_vel[2].is_finite() {
            inherit_vel[2].clamp(-12.0, 12.0)
        } else {
            0.0
        },
    ];
    let horiz_inherit = if first_person { 0.85 } else { 0.40 };

    for i in 0..count {
        let spread = 0.028 + 0.022 * (i as f32);
        let ox = pool.rand_signed() * spread;
        let oy = pool.rand_signed() * 0.02;
        let oz = pool.rand_signed() * spread;
        let push = (0.34 + 0.30 * exert) * (0.82 + 0.36 * pool.next_rand());
        let vel = [
            iv[0] * horiz_inherit + dir.x * push + pool.rand_signed() * 0.09,
            iv[1] * 0.25 + dir.y * push * 0.35 + 0.14 + 0.10 * pool.next_rand(),
            iv[2] * horiz_inherit + dir.z * push + pool.rand_signed() * 0.09,
        ];
        let size = (if first_person { 0.042 } else { 0.052 }) + 0.016 * exert;
        let alpha = (base_alpha * (0.86 + 0.28 * pool.next_rand())).clamp(0.06, 0.34);
        let part = Particle {
            pos_world: [mx + f64::from(ox), my + f64::from(oy), mz + f64::from(oz)],
            vel,
            size,
            grow_rate: 0.11 + 0.05 * exert,
            color_hdr: [0.84, 0.90, 0.95],
            alpha,
            kind: ParticleKind::Smoke,
            rot_rad: pool.next_rand() * std::f32::consts::TAU,
            gravity: -0.14,
            drag: 2.2,
            age: 0.0,
            lifetime: 1.05 + 0.55 * pool.next_rand(),
            soft_fade: 0.30,
        };
        pool.push(part);
    }
}

type BreathPeers<'w, 's> = Query<
    'w,
    's,
    (Entity, &'static EntityMotion, &'static ClientEntity),
    (With<PlayerModel>, Without<Player>),
>;

#[derive(SystemParam)]
struct ColdBreathContext<'w, 's> {
    columns: Option<Res<'w, ColumnStore>>,
    climates: Option<Res<'w, BiomeClimateTable>>,
    world_state: Option<Res<'w, Sector0ClientWorldState>>,
    inf: Option<Res<'w, InfantryControlState>>,
    vehicle_ctrl: Option<Res<'w, VehicleControlState>>,
    camera_mode: Option<Res<'w, CameraMode>>,
    cam_origin: Option<Res<'w, CameraOrigin>>,
    cam_tf: Query<'w, 's, &'static Transform, With<PlayerCamera>>,
    local_player: Query<'w, 's, &'static PhysicsTransform, With<Player>>,
    joined: Query<'w, 's, &'static JoinedGame>,
    peers: BreathPeers<'w, 's>,
}

fn emit_cold_breath_vapor(
    mut ended: MessageReader<ConnectionEnded>,
    time: Res<Time>,
    atm: Option<Res<Sector0AtmosphereState>>,
    ctx: ColdBreathContext,
    mut pool: Option<ResMut<Sector0VfxPool>>,
    mut phases: Local<HashMap<u64, f32>>,
) {
    if ended.read().next().is_some() {
        phases.clear();
    }
    let dt = time.delta_secs().clamp(0.0, 0.15);
    if dt <= 0.0 {
        return;
    }
    let (Some(atm), Some(pool)) = (atm.as_deref(), pool.as_deref_mut()) else {
        return;
    };

    let first_person = ctx
        .camera_mode
        .as_deref()
        .is_none_or(|m| *m == CameraMode::FirstPerson);
    let local_eye_and_look = if first_person
        && let Some(origin) = ctx.cam_origin.as_deref()
        && let Ok(tf) = ctx.cam_tf.single()
    {
        let eye = [
            f64::from(origin.section.x) * 16.0 + f64::from(origin.offset.x),
            f64::from(origin.section.y) * 16.0 + f64::from(origin.offset.y),
            f64::from(origin.section.z) * 16.0 + f64::from(origin.offset.z),
        ];
        let q = glam::Quat::from_xyzw(tf.rotation.x, tf.rotation.y, tf.rotation.z, tf.rotation.w);
        let look = (q * Vec3::NEG_Z).normalize_or(Vec3::NEG_Z);
        eye.iter().all(|v| v.is_finite()).then_some((eye, look))
    } else if let Some(ptf) = ctx.local_player.iter().next() {
        let eye_h = 1.62 + ctx.inf.as_deref().map_or(0.0, |i| i.smooth_eye_offset_m);
        let eye = [
            ptf.translation.x,
            ptf.translation.y + f64::from(eye_h),
            ptf.translation.z,
        ];
        let look = mc_look_dir(ptf.rotation.yaw(), ptf.rotation.pitch()).normalize_or(Vec3::NEG_Z);
        eye.iter().all(|v| v.is_finite()).then_some((eye, look))
    } else {
        None
    };

    let biome_temp = local_eye_and_look.and_then(|(eye, _)| {
        let (cols, table) = ctx.columns.as_deref().zip(ctx.climates.as_deref())?;
        let bp = BlockPos::new(
            eye[0].floor() as i32,
            eye[1].floor() as i32,
            eye[2].floor() as i32,
        );
        let biome_id = cols.biome_at(bp).ok()?;
        let climate = table.climate(biome_id)?;
        Some(climate.temperature_at(bp.y, BiomeClimate::OVERWORLD_SEA_LEVEL))
    });
    if !is_cold_breath_environment(atm.snow_cover, atm.blizzard_haze, biome_temp) {
        return;
    }

    let mut seen: HashSet<u64> = HashSet::new();
    let local_id = ctx.joined.iter().next().map(|j| j.player_id);

    // 1. Local player (suppressed while seated in vehicle or holding breath).
    let seated = ctx.vehicle_ctrl.as_deref().is_some_and(|v| v.is_seated());
    let holding_breath = ctx.inf.as_deref().is_some_and(|i| i.hold_breath_active);
    if !seated
        && !holding_breath
        && let Some((eye, look)) = local_eye_and_look
    {
        seen.insert(0);
        let stam = ctx
            .world_state
            .as_deref()
            .and_then(|ws| ws.local_stamina.as_ref())
            .map_or(1.0, |s| f32::from(s.leg_stamina_q) / 255.0);
        let pain = local_id
            .and_then(|id| u32::try_from(id).ok())
            .and_then(|uid| {
                ctx.world_state
                    .as_deref()?
                    .player_medical_detailed
                    .get(&uid)
            })
            .map_or(0.0, |m| m.effective_pain_01);
        let hz = compute_cold_breath_rate_hz(stam, pain);
        let phase = phases.entry(0).or_insert(0.35);
        *phase += hz * dt;
        if *phase >= 1.0 {
            *phase -= 1.0;
            let exert = ((hz - COLD_BREATH_BASE_HZ) / (COLD_BREATH_MAX_HZ - COLD_BREATH_BASE_HZ))
                .clamp(0.0, 1.0);
            let ads_01 = ctx.inf.as_deref().map_or(0.0, |i| i.ads_progress_01);
            spawn_cold_breath_puff(pool, eye, look, [0.0; 3], exert, first_person, ads_01);
        }
    }

    let Some((ref_eye, _)) = local_eye_and_look else {
        phases.retain(|k, _| seen.contains(k));
        return;
    };
    let max_d2 = COLD_BREATH_PEER_RANGE_M * COLD_BREATH_PEER_RANGE_M;

    // 2. Nearby remote players (<= 24 m).
    for (entity, motion, net) in &ctx.peers {
        if local_id == Some(net.network_id) {
            continue;
        }
        let p = motion.current.position;
        let eye = [p.x, p.y + 1.56, p.z];
        if !eye.iter().all(|v| v.is_finite()) {
            continue;
        }
        let dx = eye[0] - ref_eye[0];
        let dy = eye[1] - ref_eye[1];
        let dz = eye[2] - ref_eye[2];
        if dx * dx + dy * dy + dz * dz > max_d2 {
            continue;
        }
        let key = entity.to_bits() | (1u64 << 63);
        seen.insert(key);
        let seed_phase = ((entity.to_bits().wrapping_mul(37) & 0xFF) as f32) / 255.0;
        let phase = phases.entry(key).or_insert(seed_phase);
        *phase += COLD_BREATH_BASE_HZ * dt;
        if *phase >= 1.0 {
            *phase -= 1.0;
            let look = mc_look_dir(motion.current.yaw, motion.current.pitch)
                .normalize_or(Vec3::NEG_Z);
            spawn_cold_breath_puff(pool, eye, look, [0.0; 3], 0.15, false, 0.0);
        }
    }

    // 3. Nearby alive NPCs (<= 24 m).
    if let Some(ws) = ctx.world_state.as_deref() {
        for npc in ws.ragdoll_npcs.values() {
            if !matches!(npc.posture, NpcPosture::Standing | NpcPosture::Leaning)
                || (npc.ai_flags & NPC_AI_FLAG_DOWNED) != 0
                || (npc.destroyed_zones_mask & 128) != 0
                || !npc.pos.iter().all(|v| v.is_finite())
                || !npc.yaw_rad.is_finite()
            {
                continue;
            }
            let eye_y = if (npc.ai_flags & NPC_AI_FLAG_CROUCHING) != 0 {
                1.22
            } else {
                1.56
            };
            let eye = [npc.pos[0], npc.pos[1] + eye_y, npc.pos[2]];
            let dx = eye[0] - ref_eye[0];
            let dy = eye[1] - ref_eye[1];
            let dz = eye[2] - ref_eye[2];
            if dx * dx + dy * dy + dz * dz > max_d2 {
                continue;
            }
            let key = u64::from(npc.npc_id) | (1u64 << 62);
            seen.insert(key);
            let seed_phase = ((npc.npc_id.wrapping_mul(53) & 0xFF) as f32) / 255.0;
            let speed = npc.vel[0].hypot(npc.vel[2]);
            let hz = if speed > 4.2 { 0.56 } else { COLD_BREATH_BASE_HZ };
            let phase = phases.entry(key).or_insert(seed_phase);
            *phase += hz * dt;
            if *phase >= 1.0 {
                *phase -= 1.0;
                let look = Vec3::new(npc.yaw_rad.sin(), -0.04, npc.yaw_rad.cos())
                    .normalize_or(Vec3::NEG_Z);
                let exert = if speed > 4.2 { 0.45 } else { 0.12 };
                spawn_cold_breath_puff(pool, eye, look, npc.vel, exert, false, 0.0);
            }
        }
    }

    phases.retain(|k, _| seen.contains(k));
}

fn extract_ambient_particles(
    main: Res<MainWorld>,
    mut extracted: ResMut<ExtractedAmbientParticles>,
    mut wind_travel: Local<f64>,
) {
    extracted.world_shown = main
        .get_resource::<mcrs_minecraft_gui_screen::WorldShown>()
        .is_none_or(|w| *w == mcrs_minecraft_gui_screen::WorldShown::Shown);
    extracted.tactical_overhead_active = main
        .get_resource::<crate::tactical::artillery::ArtilleryMapState>()
        .is_some_and(|a| a.open)
        || main
            .get_resource::<crate::tactical::uav::UavControlState>()
            .is_some_and(|u| u.tablet_open);
    extracted.live_feed = main
        .get_resource::<crate::tactical::uav::UavControlState>()
        .is_some_and(|u| u.live_feed_uav_id.is_some() && !extracted.tactical_overhead_active);

    if let Some(cfg) = main.get_resource::<Sector0RenderConfig>() {
        extracted.config = *cfg;
    }
    if let Some(atm) = main.get_resource::<Sector0AtmosphereState>() {
        extracted.rain = sanitize_f32(atm.rain_level, 0.0, 1.0, 0.0);
        extracted.thunder = sanitize_f32(atm.thunder_level, 0.0, 1.0, 0.0);
        extracted.combat_haze = sanitize_f32(atm.combat_haze, 0.0, 1.0, 0.0);
        extracted.blast_dust_veil = sanitize_f32(atm.blast_dust_veil, 0.0, 1.0, 0.0);
        extracted.ground_mist_base_y = sanitize_f32(atm.ground_mist_base_y, -128.0, 512.0, 62.0);
        extracted.snow_cover = sanitize_f32(atm.snow_cover, 0.0, 1.0, 0.0);
    }

    let (dt, elapsed) = main
        .get_resource::<Time>()
        .map_or((0.0, 0.0), |t| (t.delta_secs_f64(), t.elapsed_secs()));
    extracted.time_sec = sanitize_f32(elapsed, 0.0, 1.0e7, 0.0);

    let wind_sec = super::wind::clock(&main);
    extracted.wind_sec = sanitize_f32(wind_sec as f32, 0.0, 1000.0, 0.0);

    // Integrate wind travel monotonically over frame intervals so gusts never jump particles back.
    if dt.is_finite() && dt > 0.0 {
        let clamped_dt = dt.min(0.25);
        let speed = 0.75 + 1.35 * f64::from(extracted.rain) + 1.85 * f64::from(extracted.thunder);
        *wind_travel = (*wind_travel + clamped_dt * speed).rem_euclid(WRAP_PERIOD_F64);
    }
    extracted.wind_travel = sanitize_f32(*wind_travel as f32, 0.0, WRAP_PERIOD_F32, 0.0);

    let plan = extracted.config.resolve();
    if plan.ambient_particle_budget == 0
        || !extracted.world_shown
        || !plan.use_hdr_pipeline
        || extracted.config.optics.is_active()
        || extracted.tactical_overhead_active
    {
        return;
    }

    if let Some(origin) = main.get_resource::<CameraOrigin>() {
        let cam_x = f64::from(origin.section.x) * 16.0 + f64::from(origin.offset.x);
        let cam_z = f64::from(origin.section.z) * 16.0 + f64::from(origin.offset.z);
        if cam_x.is_finite() && cam_z.is_finite() {
            // Snap 64x64-block roof grid origin to 2-block steps so roof lookups never jitter.
            let snapped_cx =
                (cam_x.floor() as i32).div_euclid(ROOF_CELL_BLOCKS) * ROOF_CELL_BLOCKS;
            let snapped_cz =
                (cam_z.floor() as i32).div_euclid(ROOF_CELL_BLOCKS) * ROOF_CELL_BLOCKS;
            let half_span = (ROOF_GRID_DIM as i32 / 2) * ROOF_CELL_BLOCKS;
            extracted.roof_origin_x = snapped_cx.saturating_sub(half_span);
            extracted.roof_origin_z = snapped_cz.saturating_sub(half_span);
        }
    }

    if let Some(roofs) = main.get_resource::<Roofs>() {
        roofs.export_roof_height_grid_32x32(
            extracted.roof_origin_x,
            extracted.roof_origin_z,
            ROOF_CELL_BLOCKS,
            &mut extracted.roof_grid,
        );
        if let Some(surface_ground) = estimate_terrain_ground_y(&extracted.roof_grid) {
            extracted.ground_mist_base_y = sanitize_f32(surface_ground, -128.0, 512.0, 62.0);
        }
    } else {
        extracted.roof_grid.fill(f32_to_f16_bits(-1000.0));
    }
}

fn f16_bits_to_f32(bits: u16) -> f32 {
    let sign = u32::from(bits & 0x8000) << 16;
    let exp = (bits >> 10) & 0x1F;
    let mant = u32::from(bits & 0x03FF);
    if exp == 0 {
        if mant == 0 {
            return f32::from_bits(sign);
        }
        let val = (mant as f32) * 2.0_f32.powi(-24);
        return if sign != 0 { -val } else { val };
    }
    if exp == 31 {
        return if mant == 0 {
            if sign != 0 {
                f32::NEG_INFINITY
            } else {
                f32::INFINITY
            }
        } else {
            f32::NAN
        };
    }
    let f_exp = (u32::from(exp) + 112) << 23;
    let f_mant = mant << 13;
    f32::from_bits(sign | f_exp | f_mant)
}

/// Estimates true local terrain ground elevation (25th percentile of valid cached surface cells)
/// so elevated perches or rooftops never lift the ground dust/leaf altitude cap into midair.
fn estimate_terrain_ground_y(roof_grid: &[u16; 1024]) -> Option<f32> {
    let mut valid = Vec::with_capacity(64);
    for &bits in roof_grid {
        let y = f16_bits_to_f32(bits);
        if y.is_finite() && y > -500.0 {
            valid.push(y);
        }
    }
    if valid.is_empty() {
        return None;
    }
    valid.sort_by(f32::total_cmp);
    valid.get(valid.len() / 4).copied()
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn run_ambient_particles(
    mut commands: Commands,
    extracted: Res<ExtractedAmbientParticles>,
    frame_view: Option<Res<FrameView>>,
    sky: Option<Res<ExtractedSky>>,
    depth_copy: Option<Res<Sector0DepthCopy>>,
    hdr_target: Option<Res<Sector0HdrTarget>>,
    smoke_occl: Option<Res<crate::render::smoke::SmokeOcclusionTarget>>,
    shadow_atlas: Option<Res<ShadowAtlasGpu>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    pipe_opt: Option<Res<AmbientParticlePipeline>>,
    mut details: super::gpu_timers::Details,
    mut ctx: RenderContext,
) {
    let plan = extracted.config.resolve();
    let budget = plan.ambient_particle_budget;
    if budget == 0
        || !extracted.world_shown
        || !plan.use_hdr_pipeline
        || extracted.config.optics.is_active()
        || extracted.tactical_overhead_active
    {
        return;
    }

    let wgpu_dev = device.wgpu_device();
    let wgpu_queue: &wgpu::Queue = &queue;
    let Some(pipe) = pipe_opt else {
        commands.insert_resource(AmbientParticlePipeline::new(wgpu_dev, wgpu_queue));
        return;
    };

    let (Some(frame_view), Some(depth_copy), Some(hdr_target), Some(shadow_atlas)) =
        (frame_view, depth_copy, hdr_target, shadow_atlas)
    else {
        return;
    };

    let clip_from_rel = Mat4::from_cols_array(&frame_view.clip_from_relative.to_cols_array());
    let rel_from_clip = clip_from_rel.inverse();
    if !clip_from_rel.is_finite() || !rel_from_clip.is_finite() {
        return;
    }

    let c0 = rel_from_clip.project_point3(Vec3::new(0.0, 0.0, 0.5));
    let cr = rel_from_clip.project_point3(Vec3::new(0.1, 0.0, 0.5));
    let cu = rel_from_clip.project_point3(Vec3::new(0.0, 0.1, 0.5));
    let cam_right = (cr - c0).normalize_or(Vec3::X);
    let cam_up = (cu - c0).normalize_or(Vec3::Y);
    if !cam_right.is_finite() || !cam_up.is_finite() {
        return;
    }

    let sec = frame_view.camera_section;
    let cam_off = Vec3::new(
        sanitize_f32(frame_view.camera_offset.x, -64.0, 64.0, 0.0),
        sanitize_f32(frame_view.camera_offset.y, -64.0, 64.0, 0.0),
        sanitize_f32(frame_view.camera_offset.z, -64.0, 64.0, 0.0),
    );
    let wrap_axis = |sec_coord: i32, offset: f32| -> f32 {
        let base = (i64::from(sec_coord) * 16).rem_euclid(WRAP_PERIOD_I64) as f32;
        (base + offset).rem_euclid(WRAP_PERIOD_F32)
    };
    let [mx, my, mz] = [
        wrap_axis(sec.x, cam_off.x),
        wrap_axis(sec.y, cam_off.y),
        wrap_axis(sec.z, cam_off.z),
    ];

    let day_factor = sky.as_deref().map_or(1.0, |s| {
        let [sun_a, ..] = s.uniform.angles;
        let [_, _, _, sky_l] = s.uniform.sky_light;
        sanitize_f32(
            super::atmosphere::field_daylight(sun_a, sky_l),
            0.0,
            1.0,
            1.0,
        )
    });
    let [fog_r, fog_g, fog_b] = if let Some(sky) = sky.as_deref() {
        let [fr, fg, fb, _] = sky.uniform.fog;
        [
            srgb_to_linear(sanitize_f32(fr, 0.02, 1.0, 0.72)),
            srgb_to_linear(sanitize_f32(fg, 0.02, 1.0, 0.83)),
            srgb_to_linear(sanitize_f32(fb, 0.02, 1.0, 0.96)),
        ]
    } else {
        [0.48, 0.62, 0.82]
    };

    let gust = 1.0 + 0.35 * (extracted.wind_sec * 1.65).sin();
    let wind_speed = (0.75 + 1.35 * extracted.rain + 1.85 * extracted.thunder) * gust;
    let wind_x = sanitize_f32(0.8 * wind_speed, -20.0, 20.0, 0.6);
    let wind_z = sanitize_f32(0.6 * wind_speed, -20.0, 20.0, 0.45);

    let roof_rel_origin_x = sanitize_f32(
        (i64::from(extracted.roof_origin_x) - i64::from(sec.x) * 16) as f32,
        -4096.0,
        4096.0,
        -32.0,
    );
    let roof_rel_origin_z = sanitize_f32(
        (i64::from(extracted.roof_origin_z) - i64::from(sec.z) * 16) as f32,
        -4096.0,
        4096.0,
        -32.0,
    );
    let terrain_ground_y = sanitize_f32(extracted.ground_mist_base_y, -128.0, 512.0, 62.0);
    let combat_intensity = sanitize_f32(
        extracted.combat_haze.max(extracted.blast_dust_veil),
        0.0,
        1.0,
        0.0,
    );
    let section_world_y = sanitize_f32((i64::from(sec.y) * 16) as f32, -2048.0, 2048.0, 0.0);

    let uniforms = AmbientParticleUniforms {
        clip_from_relative: clip_from_rel.to_cols_array_2d(),
        relative_from_clip: rel_from_clip.to_cols_array_2d(),
        cam_right_mote: [
            cam_right.x,
            cam_right.y,
            cam_right.z,
            if extracted.live_feed { 0.45 } else { 1.0 },
        ],
        cam_up_sec_y: [cam_up.x, cam_up.y, cam_up.z, section_world_y],
        cam_pos_time: [cam_off.x, cam_off.y, cam_off.z, extracted.time_sec],
        cam_mod_travel: [mx, my, mz, extracted.wind_travel],
        wind_weather: [wind_x, wind_z, extracted.wind_sec, extracted.snow_cover],
        env_params: [day_factor, extracted.rain, terrain_ground_y, combat_intensity],
        roof_vp: [
            roof_rel_origin_x,
            roof_rel_origin_z,
            hdr_target.size.x.max(1) as f32,
            hdr_target.size.y.max(1) as f32,
        ],
        fog_cell: [fog_r, fog_g, fog_b, ROOF_CELL_BLOCKS as f32],
        layer_ends: partition_layer_budget(budget),
    };
    queue.write_buffer(&pipe.uniform_buf, 0, bytemuck::bytes_of(&uniforms));

    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &pipe.roof_tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        bytemuck::cast_slice(&extracted.roof_grid),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(ROOF_GRID_DIM * 2),
            rows_per_image: Some(ROOF_GRID_DIM),
        },
        wgpu::Extent3d {
            width: ROOF_GRID_DIM,
            height: ROOF_GRID_DIM,
            depth_or_array_layers: 1,
        },
    );

    let (smoke_occl_view, smoke_occl_samp) = smoke_occl
        .as_deref()
        .filter(|s| s.has_active_smoke)
        .map_or(
            (&pipe.fallback_occl_view, &pipe.fallback_occl_samp),
            |s| (&s.view, &s.sampler),
        );

    let bg = wgpu_dev.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("sector0_ambient_particles_bg"),
        layout: &pipe.bgl,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: pipe.uniform_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: shadow_atlas.uniform_buffer.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(&depth_copy.view),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::TextureView(&pipe.roof_view),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::TextureView(&shadow_atlas.view),
            },
            wgpu::BindGroupEntry {
                binding: 5,
                resource: wgpu::BindingResource::Sampler(&shadow_atlas.cmp_sampler),
            },
            wgpu::BindGroupEntry {
                binding: 6,
                resource: wgpu::BindingResource::TextureView(smoke_occl_view),
            },
            wgpu::BindGroupEntry {
                binding: 7,
                resource: wgpu::BindingResource::Sampler(smoke_occl_samp),
            },
        ],
    });

    let sample = details.begin(wgpu_dev, "ambient_particles");
    let mut pass = ctx
        .command_encoder()
        .begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("sector0_ambient_particles_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &hdr_target.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: sample.as_ref().map(|s| s.writes()),
            occlusion_query_set: None,
            multiview_mask: None,
        });
    pass.set_pipeline(&pipe.pipeline);
    pass.set_bind_group(0, &bg, &[]);
    pass.draw(0..6, 0..budget);
    drop(pass);
    if let Some(s) = sample {
        s.finish(ctx.command_encoder());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ambient_particle_uniforms_are_16_byte_aligned() {
        assert_eq!(std::mem::size_of::<AmbientParticleUniforms>() % 16, 0);
        assert_eq!(std::mem::size_of::<AmbientParticleUniforms>(), 272);
    }

    #[test]
    fn f32_to_f16_bits_accuracy_and_nan_safety() {
        for expected in [-1000.0_f32, -60.0, 0.0, 64.5, 320.0] {
            let encoded = f32_to_f16_bits(expected);
            let decoded = f16_bits_to_f32(encoded);
            assert!(decoded.is_finite(), "expected finite decode for {expected}");
            assert!(
                (decoded - expected).abs() <= 0.5,
                "f16 round-trip error for {expected}: decoded={decoded} (bits={encoded:#06x})"
            );
        }
        // Exact checks for values representable without rounding in binary16.
        assert_eq!(f16_bits_to_f32(f32_to_f16_bits(-1000.0)), -1000.0);
        assert_eq!(f16_bits_to_f32(f32_to_f16_bits(-60.0)), -60.0);
        assert_eq!(f16_bits_to_f32(f32_to_f16_bits(0.0)), 0.0);
        assert_eq!(f16_bits_to_f32(f32_to_f16_bits(64.5)), 64.5);
        assert_eq!(f16_bits_to_f32(f32_to_f16_bits(320.0)), 320.0);

        // NaN maps to finite +0.0 (never leaks NaN into R16Float texture).
        let nan_bits = f32_to_f16_bits(f32::NAN);
        assert_eq!(nan_bits, 0);
        assert!(f16_bits_to_f32(nan_bits).is_finite());

        // Subnormal & overflow clamp stay finite and accurate.
        let sub = 2.0_f32.powi(-20);
        assert!((f16_bits_to_f32(f32_to_f16_bits(sub)) - sub).abs() < 1e-7);
        assert_eq!(f16_bits_to_f32(f32_to_f16_bits(100_000.0)), 65_504.0);
        assert_eq!(f16_bits_to_f32(f32_to_f16_bits(-100_000.0)), -65_504.0);

        // Roof grid export clamps cell_blocks <= 0 and fills missing columns with -1000.0.
        let roofs = Roofs::default();
        let mut grid = [0u16; 1024];
        roofs.export_roof_height_grid_32x32(-32, -32, 0, &mut grid);
        let sentinel = f32_to_f16_bits(-1000.0);
        assert!(grid.iter().all(|&bits| bits == sentinel));
    }

    #[test]
    fn layer_partitioning_sums_to_budget_and_aligns_bird_flocks() {
        for budget in [0u32, 1, 17, 100, 384, 500, 1024] {
            let [e0, e1, e2, e3] = partition_layer_budget(budget);
            assert!(e0 <= e1 && e1 <= e2 && e2 <= e3);
            assert_eq!(e3, budget);
            let counts = [e0, e1 - e0, e2 - e1, e3 - e2];
            assert_eq!(counts.iter().sum::<u32>(), budget);
            assert_eq!(counts[3] % 5, 0, "bird layer must contain complete 5-bird flocks");
        }
        assert_eq!(partition_layer_budget(384), [176, 272, 329, 384]);
        assert_eq!(partition_layer_budget(1024), [465, 721, 874, 1024]);
    }

    #[test]
    fn ambient_particles_wgsl_validates_with_naga() {
        use wgpu::naga::valid::{Capabilities, ValidationFlags, Validator};

        let src = include_str!("../shaders/ambient_particles.wgsl");
        let module = wgpu::naga::front::wgsl::parse_str(src).unwrap_or_else(|e| {
            panic!(
                "ambient_particles.wgsl parse error:\n{}",
                e.emit_to_string(src)
            )
        });
        Validator::new(ValidationFlags::all(), Capabilities::all())
            .validate(&module)
            .unwrap_or_else(|e| {
                panic!(
                    "ambient_particles.wgsl validation error:\n{}",
                    e.emit_to_string(src)
                )
            });
        for ep in ["vs_main", "fs_main"] {
            assert!(
                module.entry_points.iter().any(|e| e.name == ep),
                "ambient_particles.wgsl missing entry point {ep}"
            );
        }
    }

    #[test]
    fn estimate_terrain_ground_y_ignores_isolated_perches_and_unloaded_cells() {
        let mut grid = [f32_to_f16_bits(-1000.0); 1024];
        assert_eq!(estimate_terrain_ground_y(&grid), None);
        for cell in grid.iter_mut().take(63) {
            *cell = f32_to_f16_bits(-60.0);
        }
        grid[63] = f32_to_f16_bits(-33.0);
        let est = estimate_terrain_ground_y(&grid).expect("valid surface cells present");
        assert!((est - (-60.0)).abs() < 0.25, "expected -60.0, got {est}");
    }

    #[test]
    fn cold_breath_vapor_triggers_in_snowy_weather_and_drops_below_1p_ads_sightline() {
        assert!(!is_cold_breath_environment(0.0, 0.0, Some(0.8)));
        assert!(!is_cold_breath_environment(0.20, 0.0, None));
        assert!(is_cold_breath_environment(0.30, 0.0, Some(0.8)));
        assert!(is_cold_breath_environment(0.0, 0.25, None));
        assert!(is_cold_breath_environment(0.0, 0.0, Some(0.05)));
        assert!(!is_cold_breath_environment(f32::NAN, f32::NAN, Some(f32::NAN)));

        let rest_hz = compute_cold_breath_rate_hz(1.0, 0.0);
        let tired_hz = compute_cold_breath_rate_hz(0.0, 0.5);
        assert!((rest_hz - COLD_BREATH_BASE_HZ).abs() < 1e-4);
        assert!((tired_hz - COLD_BREATH_MAX_HZ).abs() < 1e-4);

        let (hip_fwd, hip_dy) = compute_cold_breath_mouth_offset(true, 0.0);
        let (ads_fwd, ads_dy) = compute_cold_breath_mouth_offset(true, 1.0);
        assert!(hip_fwd >= 0.42 && ads_fwd >= hip_fwd);
        assert!(
            ads_dy < hip_dy - 0.18,
            "1P ADS mouth offset must drop cleanly below sightline: hip={hip_dy}, ads={ads_dy}"
        );

        let mut pool = Sector0VfxPool::default();
        spawn_cold_breath_puff(
            &mut pool,
            [0.0, 65.6, 0.0],
            Vec3::NEG_Z,
            [0.0; 3],
            0.25,
            true,
            1.0,
        );
        assert!(!pool.particles.is_empty());
        for p in &pool.particles {
            assert_eq!(p.kind, ParticleKind::Smoke);
            assert!(p.alpha > 0.04 && p.alpha <= 0.22, "1P ADS breath must stay subtle: {}", p.alpha);
            assert!(p.pos_world[1] < 65.35, "1P ADS breath must emit below eye sightline");
        }
    }
}
