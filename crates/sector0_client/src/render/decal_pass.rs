use std::collections::{HashMap, HashSet};

use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::prelude::*;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue};
use bevy::render::{ExtractSchedule, MainWorld, RenderApp};
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Quat, Vec3};
use mcrs_minecraft_block::definition::{BlockStateFlags, Blocks};
use mcrs_minecraft_client_world::client_terrain_set::ClientTerrainSet;
use mcrs_minecraft_client_world::column_change::ColumnChange;
use mcrs_minecraft_client_world::column_store::ColumnStore;
use mcrs_minecraft_client_world::player::Player;
use mcrs_minecraft_engine_world::entity::physics::Transform as PhysicsTransform;
use mcrs_minecraft_entity_render::PlayerModel;
use mcrs_minecraft_entity_visual::Motion as EntityMotion;
use mcrs_minecraft_render::{DeferredFrame, FrameView, WorldPass};
use mcrs_minecraft_volume::BlockVolume;
use mcrs_voxel::BlockPos;

use crate::render::atmosphere::Sector0AtmosphereState;
use crate::render::config::Sector0RenderConfig;
use crate::render::depth_copy::Sector0DepthCopy;
use crate::render::hdr_lighting::{Sector0HdrTarget, run_hdr_lighting};
use crate::render::vfx_pass::rain::is_snowy_block;
use crate::render::water_pass::run_water_pass;
use crate::vehicle::control::VehicleControlState;

pub const MAX_DECALS: usize = 2048;
pub const MAX_FOOTPRINTS: usize = 512;
pub const FOOTPRINT_LIFETIME_S: f32 = 45.0;
const FOOTPRINT_BASE_ALPHA: f32 = 0.78;
const FOOTPRINT_STRIDE_M: f32 = 0.72;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecalKind {
    TrackMark = 0,
    ScorchCrater = 1,
    BulletHole = 2,
    BloodDecal = 3,
    ArmorHitDecal = 4,
    SnowFootprint = 5,
}

#[derive(Clone, Debug)]
pub struct DecalEntry {
    pub pos_world: [f64; 3],
    pub yaw_rad: f32,
    /// Unit surface normal (`[0, 1, 0]` for ground, wall/armor normal for vertical surfaces).
    pub normal: [f32; 3],
    pub half_extents: [f32; 3],
    pub kind: DecalKind,
    pub color: [f32; 3],
    pub alpha: f32,
    pub seed: f32,
    /// Optional supporting voxel block below a ground decal; pruned automatically if blasted away.
    pub support_block: Option<IVec3>,
}

impl DecalEntry {
    /// For `DecalKind::SnowFootprint`, `seed >= 0.0` encodes the right boot and `seed < 0.0` the left boot.
    #[must_use]
    pub fn is_right_foot(&self) -> bool {
        self.seed >= 0.0
    }
}

#[derive(Resource, Default, Debug)]
pub struct Sector0DecalStore {
    pub decals: Vec<DecalEntry>,
    next_slot: usize,
    footprint_ages: HashMap<u32, f32>,
    next_footprint_id: u32,
}

impl Sector0DecalStore {
    fn footprint_key(entry: &DecalEntry) -> u32 {
        entry.seed.abs().round() as u32
    }

    pub fn push(&mut self, entry: DecalEntry) {
        if !entry.pos_world.iter().all(|v| v.is_finite())
            || !entry
                .half_extents
                .iter()
                .all(|v| v.is_finite() && *v > 0.01)
            || !entry.alpha.is_finite()
            || !entry.yaw_rad.is_finite()
            || !entry.seed.is_finite()
            || !entry.color.iter().all(|v| v.is_finite())
        {
            return;
        }
        if self.decals.len() < MAX_DECALS {
            self.decals.push(entry);
        } else {
            let idx = self.next_slot % MAX_DECALS;
            if self.decals[idx].kind == DecalKind::SnowFootprint {
                let key = Self::footprint_key(&self.decals[idx]);
                self.footprint_ages.remove(&key);
            }
            self.decals[idx] = entry;
            self.next_slot = self.next_slot.wrapping_add(1);
        }
    }

    pub fn push_snow_footprint(
        &mut self,
        pos_world: [f64; 3],
        yaw_rad: f32,
        right_foot: bool,
        support_block: IVec3,
        partial_step: bool,
    ) {
        if !pos_world.iter().all(|v| v.is_finite()) || !yaw_rad.is_finite() {
            return;
        }
        let fp_count = self
            .decals
            .iter()
            .filter(|d| d.kind == DecalKind::SnowFootprint)
            .count();
        if fp_count >= MAX_FOOTPRINTS
            && let Some(oldest_idx) = self
                .decals
                .iter()
                .position(|d| d.kind == DecalKind::SnowFootprint)
        {
            let removed = self.decals.remove(oldest_idx);
            self.footprint_ages.remove(&Self::footprint_key(&removed));
        }
        let id = self.next_footprint_id.max(1);
        self.next_footprint_id = if id >= 8_000_000 { 1 } else { id + 1 };
        let seed = if right_foot {
            id as f32
        } else {
            -(id as f32)
        };
        self.footprint_ages.insert(id, 0.0);
        let entry = DecalEntry {
            pos_world,
            yaw_rad,
            normal: [0.0, 1.0, 0.0],
            half_extents: [0.16, if partial_step { 0.11 } else { 0.18 }, 0.24],
            kind: DecalKind::SnowFootprint,
            color: [0.32, 0.40, 0.54],
            alpha: FOOTPRINT_BASE_ALPHA,
            seed,
            support_block: Some(support_block),
        };
        if self.decals.len() < MAX_DECALS {
            self.decals.push(entry);
        } else if let Some(oldest_fp) = self
            .decals
            .iter()
            .position(|d| d.kind == DecalKind::SnowFootprint)
        {
            let removed = self.decals.remove(oldest_fp);
            self.footprint_ages.remove(&Self::footprint_key(&removed));
            self.decals.push(entry);
        }
    }

    pub fn tick_footprints(&mut self, dt: f32, snowfall_intensity: f32) {
        if !dt.is_finite() || dt <= 0.0 || self.footprint_ages.is_empty() {
            return;
        }
        let snow = if snowfall_intensity.is_finite() {
            snowfall_intensity.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let age_step = dt * (1.0 + 3.5 * snow);
        let ages = &mut self.footprint_ages;
        self.decals.retain_mut(|d| {
            if d.kind != DecalKind::SnowFootprint {
                return true;
            }
            let key = Self::footprint_key(d);
            let age = ages.entry(key).or_insert(0.0);
            *age += age_step;
            if *age >= FOOTPRINT_LIFETIME_S {
                ages.remove(&key);
                return false;
            }
            let frac = (*age / FOOTPRINT_LIFETIME_S).clamp(0.0, 1.0);
            let fade = 1.0 - ((frac - 0.55) / 0.45).clamp(0.0, 1.0);
            d.alpha = FOOTPRINT_BASE_ALPHA * fade;
            true
        });
    }

    pub fn push_scorch(&mut self, pos_world: [f64; 3], radius: f32) {
        let r = radius.clamp(0.4, 8.0);
        let support = IVec3::new(
            pos_world[0].floor() as i32,
            (pos_world[1] - 0.5).floor() as i32,
            pos_world[2].floor() as i32,
        );
        self.push(DecalEntry {
            pos_world,
            yaw_rad: (pos_world[0] * 1.7 + pos_world[2] * 3.1) as f32,
            normal: [0.0, 1.0, 0.0],
            half_extents: [r, 0.65, r],
            kind: DecalKind::ScorchCrater,
            color: [0.025, 0.022, 0.020],
            alpha: 0.85,
            seed: (self.decals.len() as f32) * 0.37,
            support_block: Some(support),
        });
    }

    /// Re-checks live voxel support so ground decals never float over craters or broken snow.
    pub fn prune_unsupported(&mut self, is_solid: impl Fn(IVec3) -> bool) {
        let ages = &mut self.footprint_ages;
        self.decals.retain(|d| {
            let keep = d.support_block.is_none_or(&is_solid);
            if !keep && d.kind == DecalKind::SnowFootprint {
                ages.remove(&Self::footprint_key(d));
            }
            keep
        });
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct SnowFootSurface {
    pub surface_y: f64,
    pub support_block: IVec3,
    pub partial_step: bool,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct FootprintWalker {
    last_pos: Option<glam::DVec3>,
    step_anchor: Option<glam::DVec3>,
    next_right: bool,
}

impl FootprintWalker {
    pub(crate) fn advance(
        &mut self,
        pos: glam::DVec3,
        fallback_yaw_rad: f32,
        surface: Option<SnowFootSurface>,
        store: &mut Sector0DecalStore,
    ) {
        if !pos.is_finite() {
            return;
        }
        let Some(prev) = self.last_pos else {
            self.last_pos = Some(pos);
            self.step_anchor = Some(pos);
            return;
        };
        let delta = pos - prev;
        let step_jump = (delta.x * delta.x + delta.z * delta.z).sqrt();
        self.last_pos = Some(pos);
        // Ignore teleports and large server corrections so no phantom trail spans across jumps.
        if step_jump > 2.5 || delta.y.abs() > 2.5 {
            self.step_anchor = Some(pos);
            return;
        }
        let Some(surf) = surface else {
            self.step_anchor = Some(pos);
            return;
        };
        if (pos.y - surf.surface_y).abs() > 0.42 {
            self.step_anchor = Some(pos);
            return;
        }
        let anchor = self.step_anchor.unwrap_or(pos);
        let travel = pos - anchor;
        let horiz = (travel.x * travel.x + travel.z * travel.z).sqrt();
        if horiz >= f64::from(FOOTPRINT_STRIDE_M) {
            self.step_anchor = Some(pos);
            let yaw_rad = if horiz > 0.01 {
                (travel.x as f32).atan2(travel.z as f32)
            } else if fallback_yaw_rad.is_finite() {
                fallback_yaw_rad
            } else {
                0.0
            };
            let right_x = -yaw_rad.cos();
            let right_z = yaw_rad.sin();
            let lat = if self.next_right { 0.14_f64 } else { -0.14_f64 };
            let foot_pos = [
                pos.x + f64::from(right_x) * lat,
                surf.surface_y,
                pos.z + f64::from(right_z) * lat,
            ];
            store.push_snow_footprint(
                foot_pos,
                yaw_rad,
                self.next_right,
                surf.support_block,
                surf.partial_step,
            );
            self.next_right = !self.next_right;
        }
    }
}

fn block_foot_height(
    blocks: &Blocks,
    id: mcrs_voxel::BlockStateId,
    local_x: f32,
    local_z: f32,
) -> (f32, bool) {
    let (_, snow_layer_h) = is_snowy_block(blocks, id);
    let shape = blocks.shape(blocks.state(id).collision_shape);
    let mut local_h = 0.0_f32;
    let mut any_h = 0.0_f32;
    for b in shape {
        any_h = any_h.max(b.max.y);
        if local_x >= b.min.x - 0.12
            && local_x <= b.max.x + 0.12
            && local_z >= b.min.z - 0.12
            && local_z <= b.max.z + 0.12
        {
            local_h = local_h.max(b.max.y);
        }
    }
    let h = if local_h > 0.0 { local_h } else { any_h }.max(snow_layer_h);
    let is_partial = h > 0.0 && h < 0.995 || shape.len() > 1;
    (h, is_partial)
}

fn has_adjacent_snow(columns: &ColumnStore, blocks: &Blocks, bp: IVec3) -> bool {
    const NEIGHBORS: [(i32, i32, i32); 8] = [
        (1, 0, 0),
        (-1, 0, 0),
        (0, 0, 1),
        (0, 0, -1),
        (1, -1, 0),
        (-1, -1, 0),
        (0, -1, 1),
        (0, -1, -1),
    ];
    NEIGHBORS.iter().any(|&(dx, dy, dz)| {
        columns
            .block(BlockPos::new(bp.x + dx, bp.y + dy, bp.z + dz))
            .is_ok_and(|id| is_snowy_block(blocks, id).0)
    })
}

fn resolve_snow_foot_surface(
    columns: &ColumnStore,
    blocks: &Blocks,
    pos: glam::DVec3,
    snowfall_active: bool,
) -> Option<SnowFootSurface> {
    let bx = pos.x.floor() as i32;
    let bz = pos.z.floor() as i32;
    let base_y = pos.y.floor() as i32;
    let lx = (pos.x - f64::from(bx)) as f32;
    let lz = (pos.z - f64::from(bz)) as f32;
    let mut best: Option<(f64, SnowFootSurface)> = None;
    for by in [base_y, base_y - 1, base_y + 1] {
        let Ok(id) = columns.block(BlockPos::new(bx, by, bz)) else {
            continue;
        };
        if blocks.state(id).flags.contains(BlockStateFlags::IS_AIR) {
            continue;
        }
        let (snowy, _) = is_snowy_block(blocks, id);
        let (h, partial_step) = block_foot_height(blocks, id, lx, lz);
        if h <= 0.0 {
            continue;
        }
        let bp = IVec3::new(bx, by, bz);
        let qualifies = snowy
            || (partial_step && (snowfall_active || has_adjacent_snow(columns, blocks, bp)));
        if !qualifies {
            continue;
        }
        let surf_y = f64::from(by) + f64::from(h);
        let err = (pos.y - surf_y).abs();
        if err <= 0.45 && best.is_none_or(|(b_err, _)| err < b_err) {
            best = Some((
                err,
                SnowFootSurface {
                    surface_y: surf_y,
                    support_block: bp,
                    partial_step,
                },
            ));
        }
    }
    best.map(|(_, s)| s)
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct DecalFrameUniforms {
    clip_from_relative: [[f32; 4]; 4],
    relative_from_clip: [[f32; 4]; 4],
    viewport: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct DecalInstanceGpu {
    model_from_local: [[f32; 4]; 4],
    inv_model: [[f32; 4]; 4],
    color_alpha: [f32; 4],
    meta: [f32; 4],
}

#[derive(Resource, Default)]
struct ExtractedDecals {
    config: Sector0RenderConfig,
    decals: Vec<DecalEntry>,
}

#[derive(Resource)]
struct DecalGpuPipeline {
    pipeline: wgpu::RenderPipeline,
    bgl: wgpu::BindGroupLayout,
    uniform_buf: wgpu::Buffer,
    instances_buf: wgpu::Buffer,
    cube_vb: wgpu::Buffer,
    cube_ib: wgpu::Buffer,
    index_count: u32,
}

pub struct Sector0DecalPassPlugin;

impl Plugin for Sector0DecalPassPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Sector0DecalStore>().add_systems(
            Update,
            (
                prune_decals_on_chunk_change.after(ClientTerrainSet::Settle),
                emit_and_tick_snow_footprints.after(ClientTerrainSet::Settle),
            ),
        );

        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_resource::<ExtractedDecals>()
            .add_systems(ExtractSchedule, extract_decals)
            .add_systems(
                Core3d,
                run_decal_pass
                    .in_set(Core3dSystems::MainPass)
                    .after(WorldPass::Forward)
                    .after(run_hdr_lighting)
                    .before(run_water_pass)
                    .before(mcrs_minecraft_gui_render::draw_gui),
            );
    }
}

fn prune_decals_on_chunk_change(
    mut changes: MessageReader<ColumnChange>,
    columns: Option<Res<ColumnStore>>,
    blocks: Option<Res<Blocks>>,
    mut store: ResMut<Sector0DecalStore>,
) {
    if changes.read().next().is_none() || store.decals.is_empty() {
        return;
    }
    let (Some(columns), Some(blocks)) = (columns, blocks) else {
        return;
    };
    store.prune_unsupported(|b| {
        columns.block(BlockPos::new(b.x, b.y, b.z)).is_ok_and(|id| {
            let flags = blocks.state(id).flags;
            !flags.contains(BlockStateFlags::IS_AIR)
                && (flags.contains(BlockStateFlags::IS_SOLID_RENDER)
                    || !blocks.shape(blocks.state(id).collision_shape).is_empty()
                    || is_snowy_block(&blocks, id).0)
        })
    });
}

#[allow(clippy::too_many_arguments)]
fn emit_and_tick_snow_footprints(
    time: Res<Time>,
    columns: Option<Res<ColumnStore>>,
    blocks: Option<Res<Blocks>>,
    atmosphere: Option<Res<Sector0AtmosphereState>>,
    vehicle_ctrl: Option<Res<VehicleControlState>>,
    local_player: Query<&PhysicsTransform, With<Player>>,
    remote_players: Query<(Entity, &EntityMotion), (With<PlayerModel>, Without<Player>)>,
    mut walkers: Local<HashMap<u64, FootprintWalker>>,
    mut store: ResMut<Sector0DecalStore>,
) {
    let dt = time.delta_secs().min(0.1);
    let snowfall_intensity = atmosphere
        .as_deref()
        .map_or(0.0, |a| a.rain_level * a.snow_cover);
    store.tick_footprints(dt, snowfall_intensity);

    let (Some(columns), Some(blocks)) = (columns, blocks) else {
        return;
    };
    let snowfall_active = snowfall_intensity > 0.08;
    let mut seen = HashSet::new();

    if !vehicle_ctrl.as_deref().is_some_and(|v| v.is_seated())
        && let Some(tf) = local_player.iter().next()
    {
        seen.insert(0_u64);
        let pos = glam::DVec3::new(tf.translation.x, tf.translation.y, tf.translation.z);
        let yaw_rad = -tf.rotation.yaw().to_radians();
        let surf = resolve_snow_foot_surface(&columns, &blocks, pos, snowfall_active);
        walkers
            .entry(0_u64)
            .or_default()
            .advance(pos, yaw_rad, surf, &mut store);
    }

    for (entity, motion) in &remote_players {
        let key = entity.to_bits();
        seen.insert(key);
        let p = motion.current.position;
        let pos = glam::DVec3::new(p.x, p.y, p.z);
        let yaw_rad = -motion.current.yaw.to_radians();
        let surf = resolve_snow_foot_surface(&columns, &blocks, pos, snowfall_active);
        walkers
            .entry(key)
            .or_default()
            .advance(pos, yaw_rad, surf, &mut store);
    }

    walkers.retain(|k, _| seen.contains(k));
}

fn extract_decals(main: Res<MainWorld>, mut extracted: ResMut<ExtractedDecals>) {
    extracted.decals.clear();
    if let Some(cfg) = main.get_resource::<Sector0RenderConfig>() {
        extracted.config = *cfg;
    }
    if let Some(store) = main.get_resource::<Sector0DecalStore>() {
        extracted.decals.extend(store.decals.iter().cloned());
    }
}

fn create_decal_pipeline(device: &wgpu::Device, queue: &wgpu::Queue) -> DecalGpuPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("sector0_decal_wgsl"),
        source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/decal.wgsl").into()),
    });
    let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("sector0_decal_bgl"),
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
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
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
            wgpu::BindGroupLayoutEntry {
                binding: 3,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
        ],
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("sector0_decal_layout"),
        bind_group_layouts: &[Some(&bgl)],
        immediate_size: 0,
    });
    let vb_layout = wgpu::VertexBufferLayout {
        array_stride: 12,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &[wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x3,
            offset: 0,
            shader_location: 0,
        }],
    };
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("sector0_decal_pipeline"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(vb_layout)],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            cull_mode: Some(wgpu::Face::Front),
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
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    });

    let verts: [[f32; 3]; 8] = [
        [-0.5, -0.5, -0.5],
        [0.5, -0.5, -0.5],
        [0.5, 0.5, -0.5],
        [-0.5, 0.5, -0.5],
        [-0.5, -0.5, 0.5],
        [0.5, -0.5, 0.5],
        [0.5, 0.5, 0.5],
        [-0.5, 0.5, 0.5],
    ];
    let indices: [u16; 36] = [
        0, 2, 1, 0, 3, 2, 4, 5, 6, 4, 6, 7, 0, 1, 5, 0, 5, 4, 2, 3, 7, 2, 7, 6, 0, 4, 7, 0, 7, 3,
        1, 2, 6, 1, 6, 5,
    ];
    let cube_vb = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_decal_cube_vb"),
        size: std::mem::size_of_val(&verts) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    queue.write_buffer(&cube_vb, 0, bytemuck::cast_slice(&verts));
    let cube_ib = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_decal_cube_ib"),
        size: std::mem::size_of_val(&indices) as u64,
        usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    queue.write_buffer(&cube_ib, 0, bytemuck::cast_slice(&indices));

    let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_decal_uniforms"),
        size: std::mem::size_of::<DecalFrameUniforms>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let instances_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_decal_instances"),
        size: (MAX_DECALS * std::mem::size_of::<DecalInstanceGpu>()) as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    DecalGpuPipeline {
        pipeline,
        bgl,
        uniform_buf,
        instances_buf,
        cube_vb,
        cube_ib,
        index_count: indices.len() as u32,
    }
}

#[allow(clippy::too_many_arguments)]
fn run_decal_pass(
    mut commands: Commands,
    extracted: Res<ExtractedDecals>,
    frame: Option<Res<DeferredFrame>>,
    frame_view: Option<Res<FrameView>>,
    depth_copy: Option<Res<Sector0DepthCopy>>,
    hdr_target: Option<Res<Sector0HdrTarget>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    pipe_opt: Option<Res<DecalGpuPipeline>>,
    mut ctx: RenderContext,
) {
    let wgpu_dev = device.wgpu_device();
    if pipe_opt.is_none() {
        commands.insert_resource(create_decal_pipeline(wgpu_dev, &queue));
        return;
    }
    let plan = extracted.config.resolve();
    if !plan.use_hdr_pipeline || !plan.enable_decals || extracted.decals.is_empty() {
        return;
    }
    let (Some(frame), Some(frame_view), Some(depth_copy), Some(hdr_target), Some(pipe)) =
        (frame, frame_view, depth_copy, hdr_target, pipe_opt)
    else {
        return;
    };

    let cam_sec = frame_view.camera_section;
    let mut gpu_decals = Vec::with_capacity(extracted.decals.len().min(MAX_DECALS));
    for d in extracted.decals.iter().take(MAX_DECALS) {
        let rel = Vec3::new(
            (d.pos_world[0] - f64::from(cam_sec.x) * 16.0) as f32,
            (d.pos_world[1] - f64::from(cam_sec.y) * 16.0) as f32,
            (d.pos_world[2] - f64::from(cam_sec.z) * 16.0) as f32,
        );
        let scale = Vec3::new(
            d.half_extents[0] * 2.0,
            d.half_extents[1] * 2.0,
            d.half_extents[2] * 2.0,
        );
        let n = Vec3::from_array(d.normal).normalize_or_zero();
        let align = if n.length_squared() > 0.25 {
            Quat::from_rotation_arc(Vec3::Y, n)
        } else {
            Quat::IDENTITY
        };
        let model = Mat4::from_scale_rotation_translation(
            scale,
            align * Quat::from_rotation_y(d.yaw_rad),
            rel,
        );
        gpu_decals.push(DecalInstanceGpu {
            model_from_local: model.to_cols_array_2d(),
            inv_model: model.inverse().to_cols_array_2d(),
            color_alpha: [d.color[0], d.color[1], d.color[2], d.alpha.clamp(0.0, 1.0)],
            meta: [d.kind as u32 as f32, d.seed, 0.0, 0.0],
        });
    }
    if gpu_decals.is_empty() {
        return;
    }
    queue.write_buffer(&pipe.instances_buf, 0, bytemuck::cast_slice(&gpu_decals));

    let clip_from_rel = Mat4::from_cols_array(&frame_view.clip_from_relative.to_cols_array());
    let u = DecalFrameUniforms {
        clip_from_relative: clip_from_rel.to_cols_array_2d(),
        relative_from_clip: clip_from_rel.inverse().to_cols_array_2d(),
        viewport: [hdr_target.size.x as f32, hdr_target.size.y as f32, 0.0, 0.0],
    };
    queue.write_buffer(&pipe.uniform_buf, 0, bytemuck::bytes_of(&u));

    let bg = wgpu_dev.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("sector0_decal_bg"),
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
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::TextureView(&frame.targets[1]),
            },
        ],
    });

    let mut pass = ctx
        .command_encoder()
        .begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("sector0_decal_pass"),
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
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
    pass.set_pipeline(&pipe.pipeline);
    pass.set_bind_group(0, &bg, &[]);
    pass.set_vertex_buffer(0, pipe.cube_vb.slice(..));
    pass.set_index_buffer(pipe.cube_ib.slice(..), wgpu::IndexFormat::Uint16);
    pass.draw_indexed(0..pipe.index_count, 0, 0..gpu_decals.len() as u32);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_decal_pruning_removes_floating_decals_over_craters() {
        let mut store = Sector0DecalStore::default();
        store.push_scorch([2.5, -60.0, 4.5], 2.0);
        store.push_scorch([10.5, -60.0, 4.5], 2.0);
        assert_eq!(store.decals.len(), 2);

        // Simulate crater blasting away block (2, -61, 4) while (10, -61, 4) stays solid.
        store.prune_unsupported(|b| b.x != 2);
        assert_eq!(store.decals.len(), 1);
        assert_eq!(store.decals[0].pos_world[0], 10.5);
    }

    #[test]
    fn test_decal_push_rejects_non_finite_fields() {
        let mut store = Sector0DecalStore::default();
        store.push(DecalEntry {
            pos_world: [0.0, 0.0, 0.0],
            yaw_rad: f32::NAN,
            normal: [0.0, 1.0, 0.0],
            half_extents: [1.0, 0.5, 1.0],
            kind: DecalKind::ScorchCrater,
            color: [0.1, 0.1, 0.1],
            alpha: 0.8,
            seed: 0.5,
            support_block: None,
        });
        store.push(DecalEntry {
            pos_world: [0.0, 0.0, 0.0],
            yaw_rad: 0.0,
            normal: [0.0, 1.0, 0.0],
            half_extents: [1.0, 0.5, 1.0],
            kind: DecalKind::ScorchCrater,
            color: [f32::INFINITY, 0.1, 0.1],
            alpha: 0.8,
            seed: 0.5,
            support_block: None,
        });
        assert!(store.decals.is_empty());
    }

    #[test]
    fn snow_footprints_alternate_feet_fade_faster_in_snow_prune_and_cap_without_evicting_scorch() {
        let mut store = Sector0DecalStore::default();
        store.push_scorch([50.5, -60.0, 50.5], 2.0);
        let mut walker = FootprintWalker::default();

        // Walk 3.0m along +Z on snow at y=-60.0 -> alternating left/right prints aligned with +Z.
        for i in 0..=30 {
            let z = i as f64 * 0.1;
            walker.advance(
                glam::DVec3::new(10.5, -60.0, z),
                0.0,
                Some(SnowFootSurface {
                    surface_y: -60.0,
                    support_block: IVec3::new(10, -61, z.floor() as i32),
                    partial_step: false,
                }),
                &mut store,
            );
        }
        let prints: Vec<&DecalEntry> = store
            .decals
            .iter()
            .filter(|d| d.kind == DecalKind::SnowFootprint)
            .collect();
        assert!(prints.len() >= 3 && prints.len() <= 5, "prints={}", prints.len());
        // Alternating right_foot and opposite X offsets around x=10.5.
        assert_ne!(prints[0].is_right_foot(), prints[1].is_right_foot());
        assert!(
            (prints[0].pos_world[0] - 10.5) * (prints[1].pos_world[0] - 10.5) < 0.0,
            "left/right foot x offsets must sit on opposite sides of center"
        );

        // Micro-jitter in place must never emit overlapping tank-tread footprints.
        let before_jitter = store.decals.len();
        for i in 0..80 {
            let jz = 3.0 + if i % 2 == 0 { 0.04 } else { -0.04 };
            walker.advance(
                glam::DVec3::new(10.5, -60.0, jz),
                0.0,
                Some(SnowFootSurface {
                    surface_y: -60.0,
                    support_block: IVec3::new(10, -61, 3),
                    partial_step: false,
                }),
                &mut store,
            );
        }
        assert_eq!(store.decals.len(), before_jitter, "jitter must not spam footprints");

        // Teleport > 3m must not stamp phantom trail.
        let before_tp = store.decals.len();
        walker.advance(
            glam::DVec3::new(25.5, -60.0, 25.0),
            0.0,
            Some(SnowFootSurface {
                surface_y: -60.0,
                support_block: IVec3::new(25, -61, 25),
                partial_step: false,
            }),
            &mut store,
        );
        assert_eq!(store.decals.len(), before_tp);

        // Snowfall accelerates footprint aging > 3x compared to clear weather.
        let mut clear_store = Sector0DecalStore::default();
        let mut snow_store = Sector0DecalStore::default();
        clear_store.push_snow_footprint([0.5, -60.0, 0.5], 0.0, false, IVec3::new(0, -61, 0), false);
        snow_store.push_snow_footprint([0.5, -60.0, 0.5], 0.0, false, IVec3::new(0, -61, 0), false);
        clear_store.tick_footprints(12.0, 0.0);
        snow_store.tick_footprints(12.0, 1.0);
        assert_eq!(clear_store.decals.len(), 1);
        assert!(snow_store.decals.is_empty(), "footprint should expire faster under snowfall");

        // Breaking support block immediately removes the footprint.
        clear_store.prune_unsupported(|b| b != IVec3::new(0, -61, 0));
        assert!(clear_store.decals.is_empty());

        // Capping footprints at MAX_FOOTPRINTS never evicts combat scorch decals.
        for i in 0..(MAX_FOOTPRINTS + 80) {
            store.push_snow_footprint(
                [i as f64 * 0.5, -60.0, 0.5],
                0.0,
                i % 2 == 0,
                IVec3::new(i as i32, -61, 0),
                false,
            );
        }
        let fp_count = store
            .decals
            .iter()
            .filter(|d| d.kind == DecalKind::SnowFootprint)
            .count();
        assert_eq!(fp_count, MAX_FOOTPRINTS);
        assert!(
            store.decals.iter().any(|d| d.kind == DecalKind::ScorchCrater),
            "scorch crater must not be evicted by footprint cap"
        );
    }

    #[test]
    fn g4_weather_and_decal_shaders_validate_with_naga() {
        use wgpu::naga::{
            front::wgsl,
            valid::{Capabilities, ValidationFlags, Validator},
        };
        for (name, src) in [
            ("decal.wgsl", include_str!("../shaders/decal.wgsl")),
            (
                "vfx_particle.wgsl",
                include_str!("../shaders/vfx_particle.wgsl"),
            ),
            (
                "hdr_lighting.wgsl",
                include_str!("../shaders/hdr_lighting.wgsl"),
            ),
        ] {
            let module = wgsl::parse_str(src)
                .unwrap_or_else(|e| panic!("{name}:\n{}", e.emit_to_string(src)));
            Validator::new(ValidationFlags::all(), Capabilities::all())
                .validate(&module)
                .unwrap_or_else(|e| panic!("{name}:\n{}", e.emit_to_string(src)));
        }
    }
}
