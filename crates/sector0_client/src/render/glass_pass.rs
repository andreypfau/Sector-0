use std::collections::{HashMap, HashSet};

use bevy::core_pipeline::core_3d::CORE_3D_DEPTH_FORMAT;
use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::prelude::*;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue};
use bevy::render::{ExtractSchedule, MainWorld, RenderApp};
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};
use mcrs_minecraft_block::definition::{BlockStateFlags, Blocks};
use mcrs_minecraft_client_world::client_terrain_set::ClientTerrainSet;
use mcrs_minecraft_client_world::column_change::ColumnChange;
use mcrs_minecraft_client_world::column_store::ColumnStore;
use mcrs_minecraft_render::sky::ExtractedSky;
use mcrs_minecraft_render::{CameraOrigin, DEPTH_COMPARE, FrameView, WorldPass};
use mcrs_minecraft_volume::{BlockVolume, LightVolume};
use mcrs_voxel::{BlockPos, BlockStateId, ColumnPos};

use crate::audio::PlaySoundRequest;
use crate::render::atmosphere::Sector0AtmosphereState;
use crate::render::config::{OpticsMode, Sector0RenderConfig};
use crate::render::depth_copy::Sector0DepthCopy;
use crate::render::hdr_lighting::{Sector0HdrTarget, run_hdr_lighting};
use crate::render::shadow_pass::compute_sky_light_dir;
use crate::render::vfx_pass::{Particle, ParticleKind, Sector0VfxPool, run_vfx_pass};
use crate::render::water_pass::run_water_pass;

const MAX_GLASS_VERTS: usize = 131_072;

#[derive(Clone, Copy, Debug)]
pub(crate) struct GlassStyle {
    pub rgb: [f32; 3],
    pub alpha: f32,
    /// `0` = clear glass, `1` = stained glass, `2` = tinted glass, `3` = ice.
    pub kind: u8,
    pub is_pane: bool,
}

#[derive(Clone, Copy, Debug)]
struct CachedGlassQuad {
    corners: [[f32; 3]; 4],
    normal: [f32; 3],
    uvs: [[f32; 2]; 4],
    rgb: [f32; 3],
    alpha: f32,
    sky_01: f32,
    block_01: f32,
    kind: u8,
    is_pane: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GlassVertex {
    pos_rel: [f32; 3],
    normal: [f32; 3],
    uv: [f32; 2],
    color_alpha: [f32; 4],
    light_kind: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GlassUniforms {
    clip_from_relative: [[f32; 4]; 4],
    camera_offset_day: [f32; 4],
    sun_dir_rain: [f32; 4],
    sky_color: [f32; 4],
}

#[derive(Resource, Default)]
struct GlassColumnCache {
    by_column: HashMap<ColumnPos, Vec<CachedGlassQuad>>,
    /// Tracks live glass blocks per column so ANY block break (`Reblocked -> AIR`) spawns shatter shards.
    glass_blocks: HashMap<BlockPos, [f32; 3]>,
    by_col_positions: HashMap<ColumnPos, Vec<BlockPos>>,
    dirty_columns: HashSet<ColumnPos>,
    sound_cd_s: f32,
}

#[derive(Resource, Default)]
pub(crate) struct ExtractedGlass {
    config: Sector0RenderConfig,
    quads: Vec<CachedGlassQuad>,
    rain_level: f32,
}

#[derive(Resource)]
pub(crate) struct GlassGpuPipeline {
    pipeline: wgpu::RenderPipeline,
    bgl: wgpu::BindGroupLayout,
    uniform_buf: wgpu::Buffer,
    vb: wgpu::Buffer,
}

pub struct Sector0GlassRenderPlugin;

impl Plugin for Sector0GlassRenderPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<GlassColumnCache>().add_systems(
            Update,
            (
                track_dirty_glass_and_shatter.after(ClientTerrainSet::Settle),
                rebuild_dirty_glass_columns.after(track_dirty_glass_and_shatter),
            ),
        );

        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_resource::<ExtractedGlass>()
            .add_systems(ExtractSchedule, extract_glass)
            .add_systems(
                Core3d,
                run_glass_pass
                    .in_set(Core3dSystems::MainPass)
                    .after(WorldPass::Forward)
                    .after(run_hdr_lighting)
                    .after(run_water_pass)
                    .before(run_vfx_pass)
                    .before(mcrs_minecraft_gui_render::draw_gui),
            );
    }
}

#[must_use]
pub(crate) fn classify_glass_block_name(name: &str) -> Option<GlassStyle> {
    if name == "glass" {
        return Some(GlassStyle {
            rgb: [0.76, 0.87, 0.94],
            alpha: 0.20,
            kind: 0,
            is_pane: false,
        });
    }
    if name == "glass_pane" {
        return Some(GlassStyle {
            rgb: [0.76, 0.87, 0.94],
            alpha: 0.22,
            kind: 0,
            is_pane: true,
        });
    }
    if name == "tinted_glass" {
        return Some(GlassStyle {
            rgb: [0.09, 0.08, 0.11],
            alpha: 0.56,
            kind: 2,
            is_pane: false,
        });
    }
    if name == "ice" || name == "frosted_ice" {
        return Some(GlassStyle {
            rgb: [0.42, 0.66, 0.92],
            alpha: 0.56,
            kind: 3,
            is_pane: false,
        });
    }
    let (prefix, is_pane) = if let Some(p) = name.strip_suffix("_stained_glass_pane") {
        (p, true)
    } else if let Some(p) = name.strip_suffix("_stained_glass") {
        (p, false)
    } else {
        return None;
    };
    let rgb = match prefix {
        "white" => [0.92, 0.92, 0.92],
        "light_gray" => [0.50, 0.50, 0.48],
        "gray" => [0.20, 0.22, 0.24],
        "black" => [0.05, 0.05, 0.07],
        "brown" => [0.34, 0.20, 0.10],
        "red" => [0.68, 0.11, 0.10],
        "orange" => [0.85, 0.36, 0.06],
        "yellow" => [0.90, 0.76, 0.12],
        "lime" => [0.38, 0.72, 0.10],
        "green" => [0.18, 0.38, 0.10],
        "cyan" => [0.10, 0.48, 0.52],
        "light_blue" => [0.30, 0.62, 0.88],
        "blue" => [0.12, 0.20, 0.66],
        "purple" => [0.42, 0.14, 0.68],
        "magenta" => [0.72, 0.20, 0.64],
        "pink" => [0.88, 0.44, 0.58],
        _ => [0.72, 0.82, 0.88],
    };
    Some(GlassStyle {
        rgb,
        alpha: 0.28,
        kind: 1,
        is_pane,
    })
}

fn classify_glass_state(blocks: &Blocks, id: BlockStateId) -> Option<GlassStyle> {
    let owner = blocks.0.owner(id)?;
    classify_glass_block_name(owner.identifier.path())
}

/// Spawns a full-block glass shatter shard burst (tinted by the broken glass color) + fine glass dust.
pub(crate) fn spawn_glass_block_shatter(vfx: &mut Sector0VfxPool, pos: BlockPos, rgb: [f32; 3]) {
    let cx = f64::from(pos.x) + 0.5;
    let cy = f64::from(pos.y) + 0.5;
    let cz = f64::from(pos.z) + 0.5;
    for _ in 0..22 {
        let ox = f64::from(vfx.rand_signed() * 0.42);
        let oy = f64::from(vfx.rand_signed() * 0.42);
        let oz = f64::from(vfx.rand_signed() * 0.42);
        let shade = 0.82 + vfx.next_rand() * 0.36;
        let vel = [
            vfx.rand_signed() * 2.8,
            0.8 + vfx.next_rand() * 2.6,
            vfx.rand_signed() * 2.8,
        ];
        let size = 0.026 + vfx.next_rand() * 0.048;
        let rot_rad = vfx.next_rand() * std::f32::consts::TAU;
        let lifetime = 0.46 + vfx.next_rand() * 0.38;
        let part = Particle {
            pos_world: [cx + ox, cy + oy, cz + oz],
            vel,
            size,
            grow_rate: 0.0,
            color_hdr: [
                (rgb[0] * shade).min(1.0),
                (rgb[1] * shade).min(1.0),
                (rgb[2] * shade).min(1.0),
            ],
            alpha: 0.88,
            kind: ParticleKind::VoxelClod,
            rot_rad,
            gravity: 11.4,
            drag: 0.45,
            age: 0.0,
            lifetime,
            soft_fade: 0.08,
        };
        vfx.push(part);
    }
    for _ in 0..4 {
        let pos_world = [
            cx + f64::from(vfx.rand_signed() * 0.25),
            cy + f64::from(vfx.rand_signed() * 0.25),
            cz + f64::from(vfx.rand_signed() * 0.25),
        ];
        let vel = [
            vfx.rand_signed() * 0.9,
            0.3 + vfx.next_rand() * 0.8,
            vfx.rand_signed() * 0.9,
        ];
        let size = 0.12 + vfx.next_rand() * 0.06;
        let rot_rad = vfx.next_rand() * std::f32::consts::TAU;
        let lifetime = 0.44 + vfx.next_rand() * 0.20;
        let part = Particle {
            pos_world,
            vel,
            size,
            grow_rate: 0.40,
            color_hdr: [
                (rgb[0] * 0.95 + 0.05).min(1.0),
                (rgb[1] * 0.95 + 0.05).min(1.0),
                (rgb[2] * 0.95 + 0.05).min(1.0),
            ],
            alpha: 0.32,
            kind: ParticleKind::Smoke,
            rot_rad,
            gravity: 0.35,
            drag: 2.5,
            age: 0.0,
            lifetime,
            soft_fade: 0.55,
        };
        vfx.push(part);
    }
}

fn track_dirty_glass_and_shatter(
    time: Res<Time>,
    mut ended: MessageReader<mcrs_minecraft_network::client::ConnectionEnded>,
    mut changes: MessageReader<ColumnChange>,
    blocks: Option<Res<Blocks>>,
    mut cache: ResMut<GlassColumnCache>,
    mut vfx: ResMut<Sector0VfxPool>,
    mut sound_requests: MessageWriter<PlaySoundRequest>,
) {
    cache.sound_cd_s = (cache.sound_cd_s - time.delta_secs()).max(0.0);
    if ended.read().next().is_some() {
        cache.by_column.clear();
        cache.glass_blocks.clear();
        cache.by_col_positions.clear();
        cache.dirty_columns.clear();
    }
    let mark_col_and_neighbors = |dirty: &mut HashSet<ColumnPos>, pos: BlockPos| {
        let cx = pos.x.div_euclid(16);
        let cz = pos.z.div_euclid(16);
        dirty.insert(ColumnPos::new(cx, cz));
        let lx = pos.x.rem_euclid(16);
        let lz = pos.z.rem_euclid(16);
        if lx == 0 {
            dirty.insert(ColumnPos::new(cx - 1, cz));
        } else if lx == 15 {
            dirty.insert(ColumnPos::new(cx + 1, cz));
        }
        if lz == 0 {
            dirty.insert(ColumnPos::new(cx, cz - 1));
        } else if lz == 15 {
            dirty.insert(ColumnPos::new(cx, cz + 1));
        }
    };
    for ev in changes.read() {
        match ev {
            ColumnChange::Arrived(col, _) => {
                cache.dirty_columns.insert(*col);
                // Re-cull border glass faces in neighboring loaded columns too.
                for (dx, dz) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                    let nb = ColumnPos::new(col.x + dx, col.z + dz);
                    if cache.by_column.contains_key(&nb) {
                        cache.dirty_columns.insert(nb);
                    }
                }
            }
            ColumnChange::Departed(col, _) => {
                cache.by_column.remove(col);
                cache.dirty_columns.remove(col);
                if let Some(positions) = cache.by_col_positions.remove(col) {
                    for p in positions {
                        cache.glass_blocks.remove(&p);
                    }
                }
            }
            ColumnChange::Filled(sec) => {
                cache.dirty_columns.insert(ColumnPos::new(sec.x, sec.z));
            }
            ColumnChange::Reblocked(pos, new_state) => {
                mark_col_and_neighbors(&mut cache.dirty_columns, *pos);
                let is_now_air = blocks.as_deref().is_some_and(|b| {
                    b.0.state(*new_state).flags.contains(BlockStateFlags::IS_AIR)
                });
                if is_now_air
                    && let Some(rgb) = cache.glass_blocks.remove(pos)
                {
                    spawn_glass_block_shatter(&mut vfx, *pos, rgb);
                    if cache.sound_cd_s <= 0.0 {
                        cache.sound_cd_s = 0.07;
                        sound_requests.write(PlaySoundRequest {
                            relative_path: "weapon/impact_glass.ogg".to_owned(),
                        });
                    }
                }
            }
            _ => {}
        }
    }
}

fn emit_box_faces(
    out: &mut Vec<CachedGlassQuad>,
    wx: f32,
    wy: f32,
    wz: f32,
    min: Vec3,
    max: Vec3,
    style: GlassStyle,
    sky_01: f32,
    block_01: f32,
    cull_face: [bool; 6],
) {
    let x0 = wx + min.x;
    let y0 = wy + min.y;
    let z0 = wz + min.z;
    let x1 = wx + max.x;
    let y1 = wy + max.y;
    let z1 = wz + max.z;
    let faces: [([[f32; 3]; 4], [f32; 3], [[f32; 2]; 4]); 6] = [
        // 0: +Y (top)
        (
            [[x0, y1, z0], [x0, y1, z1], [x1, y1, z1], [x1, y1, z0]],
            [0.0, 1.0, 0.0],
            [[min.x, min.z], [min.x, max.z], [max.x, max.z], [max.x, min.z]],
        ),
        // 1: -Y (bottom)
        (
            [[x0, y0, z1], [x0, y0, z0], [x1, y0, z0], [x1, y0, z1]],
            [0.0, -1.0, 0.0],
            [[min.x, max.z], [min.x, min.z], [max.x, min.z], [max.x, max.z]],
        ),
        // 2: +X (east)
        (
            [[x1, y0, z1], [x1, y0, z0], [x1, y1, z0], [x1, y1, z1]],
            [1.0, 0.0, 0.0],
            [[max.z, min.y], [min.z, min.y], [min.z, max.y], [max.z, max.y]],
        ),
        // 3: -X (west)
        (
            [[x0, y0, z0], [x0, y0, z1], [x0, y1, z1], [x0, y1, z0]],
            [-1.0, 0.0, 0.0],
            [[min.z, min.y], [max.z, min.y], [max.z, max.y], [min.z, max.y]],
        ),
        // 4: +Z (south)
        (
            [[x0, y0, z1], [x1, y0, z1], [x1, y1, z1], [x0, y1, z1]],
            [0.0, 0.0, 1.0],
            [[min.x, min.y], [max.x, min.y], [max.x, max.y], [min.x, max.y]],
        ),
        // 5: -Z (north)
        (
            [[x1, y0, z0], [x0, y0, z0], [x0, y1, z0], [x1, y1, z0]],
            [0.0, 0.0, -1.0],
            [[max.x, min.y], [min.x, min.y], [min.x, max.y], [max.x, max.y]],
        ),
    ];
    for (idx, (corners, normal, uvs)) in faces.into_iter().enumerate() {
        if cull_face[idx] {
            continue;
        }
        out.push(CachedGlassQuad {
            corners,
            normal,
            uvs,
            rgb: style.rgb,
            alpha: style.alpha,
            sky_01,
            block_01,
            kind: style.kind,
            is_pane: style.is_pane,
        });
    }
}

fn rebuild_dirty_glass_columns(
    columns: Option<Res<ColumnStore>>,
    blocks: Option<Res<Blocks>>,
    mut cache: ResMut<GlassColumnCache>,
) {
    let (Some(columns), Some(blocks)) = (columns, blocks) else {
        return;
    };
    if cache.dirty_columns.is_empty() {
        return;
    }
    let dirty = std::mem::take(&mut cache.dirty_columns);
    const DIRS: [(i32, i32, i32); 6] = [
        (0, 1, 0),
        (0, -1, 0),
        (1, 0, 0),
        (-1, 0, 0),
        (0, 0, 1),
        (0, 0, -1),
    ];

    for col_pos in dirty {
        if let Some(old_positions) = cache.by_col_positions.remove(&col_pos) {
            for p in old_positions {
                cache.glass_blocks.remove(&p);
            }
        }
        let Some(col) = columns.get(col_pos) else {
            cache.by_column.remove(&col_pos);
            continue;
        };
        let mut col_quads = Vec::new();
        let mut col_glass_positions = Vec::new();
        let base_x = col_pos.x * 16;
        let base_z = col_pos.z * 16;

        for (sy, sec_opt) in col.sections() {
            let Some(sec) = sec_opt else {
                continue;
            };
            let has_glass = sec
                .states
                .iter()
                .any(|&id| classify_glass_state(&blocks, id).is_some());
            if !has_glass {
                continue;
            }
            for ly in 0..16i32 {
                let wy = sy * 16 + ly;
                for lz in 0..16i32 {
                    let wz = base_z + lz;
                    for lx in 0..16i32 {
                        let wx = base_x + lx;
                        let bp = BlockPos::new(wx, wy, wz);
                        let Ok(state_id) = columns.block(bp) else {
                            continue;
                        };
                        let Some(style) = classify_glass_state(&blocks, state_id) else {
                            continue;
                        };
                        if style.kind != 3 {
                            cache.glass_blocks.insert(bp, style.rgb);
                            col_glass_positions.push(bp);
                        }
                        let mut best_sky = 0u8;
                        let mut best_blk = 0u8;
                        if let Ok(v) = columns.light(bp) {
                            best_sky = best_sky.max(v & 0x0F);
                            best_blk = best_blk.max(v >> 4);
                        }
                        for (dx, dy, dz) in DIRS {
                            if let Ok(v) = columns.light(BlockPos::new(wx + dx, wy + dy, wz + dz)) {
                                best_sky = best_sky.max(v & 0x0F);
                                best_blk = best_blk.max(v >> 4);
                            }
                        }
                        let sky_01 = f32::from(best_sky) / 15.0;
                        let block_01 = f32::from(best_blk) / 15.0;

                        if style.is_pane {
                            let shapes = blocks.0.shape(blocks.0.state(state_id).selection_shape);
                            let mut cull = [false; 6];
                            for (fi, (dx, dy, dz)) in DIRS.into_iter().enumerate() {
                                if let Ok(nb) = columns.block(BlockPos::new(wx + dx, wy + dy, wz + dz))
                                {
                                    let nb_flags = blocks.0.state(nb).flags;
                                    if classify_glass_state(&blocks, nb).is_some_and(|s| s.is_pane)
                                        || nb_flags.contains(BlockStateFlags::IS_SOLID_RENDER)
                                    {
                                        cull[fi] = true;
                                    }
                                }
                            }
                            for aabb in shapes {
                                emit_box_faces(
                                    &mut col_quads,
                                    wx as f32,
                                    wy as f32,
                                    wz as f32,
                                    Vec3::new(aabb.min.x, aabb.min.y, aabb.min.z),
                                    Vec3::new(aabb.max.x, aabb.max.y, aabb.max.z),
                                    style,
                                    sky_01,
                                    block_01,
                                    cull,
                                );
                            }
                        } else {
                            let mut cull = [false; 6];
                            for (fi, (dx, dy, dz)) in DIRS.into_iter().enumerate() {
                                if let Ok(nb) = columns.block(BlockPos::new(wx + dx, wy + dy, wz + dz))
                                {
                                    let nb_flags = blocks.0.state(nb).flags;
                                    if nb == state_id
                                        || (nb_flags.contains(BlockStateFlags::IS_SOLID_RENDER)
                                            && classify_glass_state(&blocks, nb).is_none())
                                    {
                                        cull[fi] = true;
                                    }
                                }
                            }
                            emit_box_faces(
                                &mut col_quads,
                                wx as f32,
                                wy as f32,
                                wz as f32,
                                Vec3::ZERO,
                                Vec3::ONE,
                                style,
                                sky_01,
                                block_01,
                                cull,
                            );
                        }
                    }
                }
            }
        }

        if !col_glass_positions.is_empty() {
            cache.by_col_positions.insert(col_pos, col_glass_positions);
        }
        if col_quads.is_empty() {
            cache.by_column.remove(&col_pos);
        } else {
            cache.by_column.insert(col_pos, col_quads);
        }
    }
}

fn extract_glass(main: Res<MainWorld>, mut extracted: ResMut<ExtractedGlass>) {
    extracted.quads.clear();
    if let Some(cfg) = main.get_resource::<Sector0RenderConfig>() {
        extracted.config = *cfg;
    }
    extracted.rain_level = main
        .get_resource::<Sector0AtmosphereState>()
        .map_or(0.0, |a| a.rain_level);
    let plan = extracted.config.resolve();
    if !plan.use_hdr_pipeline
        || (!plan.disable_mcrs_translucent && !extracted.config.optics.is_active())
    {
        return;
    }
    let Some(cache) = main.get_resource::<GlassColumnCache>() else {
        return;
    };
    let cam_sec = main
        .get_resource::<CameraOrigin>()
        .map_or(IVec3::ZERO, |o| o.section);
    let max_chunk_dist = match extracted.config.preset {
        crate::render::config::Sector0ShaderPreset::High => 16,
        _ => 12,
    };
    for (col, quads) in &cache.by_column {
        if (col.x - cam_sec.x).abs() <= max_chunk_dist
            && (col.z - cam_sec.z).abs() <= max_chunk_dist
        {
            extracted.quads.extend_from_slice(quads);
        }
    }
}

fn create_glass_pipeline(device: &wgpu::Device) -> GlassGpuPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("sector0_glass_surface_wgsl"),
        source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/glass_surface.wgsl").into()),
    });
    let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("sector0_glass_bgl"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        }],
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("sector0_glass_layout"),
        bind_group_layouts: &[Some(&bgl)],
        immediate_size: 0,
    });
    let vb_layout = wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<GlassVertex>() as u64,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &[
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x3,
                offset: 0,
                shader_location: 0,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x3,
                offset: 12,
                shader_location: 1,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x2,
                offset: 24,
                shader_location: 2,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x4,
                offset: 32,
                shader_location: 3,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x4,
                offset: 48,
                shader_location: 4,
            },
        ],
    };
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("sector0_glass_pipeline"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(vb_layout)],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            cull_mode: Some(wgpu::Face::Back),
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
        label: Some("sector0_glass_uniforms"),
        size: std::mem::size_of::<GlassUniforms>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let vb = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_glass_vb"),
        size: (MAX_GLASS_VERTS * std::mem::size_of::<GlassVertex>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    GlassGpuPipeline {
        pipeline,
        bgl,
        uniform_buf,
        vb,
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn run_glass_pass(
    mut commands: Commands,
    extracted: Res<ExtractedGlass>,
    frame_view: Option<Res<FrameView>>,
    sky: Option<Res<ExtractedSky>>,
    depth_copy: Option<Res<Sector0DepthCopy>>,
    hdr_target: Option<Res<Sector0HdrTarget>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    pipe_opt: Option<Res<GlassGpuPipeline>>,
    mut last_upload: Local<Option<(IVec3, usize, u64, u32)>>,
    mut details: super::gpu_timers::Details,
    mut ctx: RenderContext,
) {
    let wgpu_dev = device.wgpu_device();
    if pipe_opt.is_none() {
        commands.insert_resource(create_glass_pipeline(wgpu_dev));
        return;
    }
    if !extracted.config.resolve().use_hdr_pipeline || extracted.quads.is_empty() {
        return;
    }
    let (Some(frame_view), Some(depth_copy), Some(hdr_target), Some(pipe)) =
        (frame_view, depth_copy, hdr_target, pipe_opt)
    else {
        return;
    };

    let sec_base = frame_view.camera_section * 16;
    let bx = sec_base.x as f32;
    let by = sec_base.y as f32;
    let bz = sec_base.z as f32;

    let mut h = 0xcbf2_9ce4_8422_2325_u64;
    for q in &extracted.quads {
        for v in [
            q.corners[0][0].to_bits(),
            q.corners[0][1].to_bits(),
            q.corners[0][2].to_bits(),
            u32::from(q.kind),
        ] {
            h ^= u64::from(v);
            h = h.wrapping_mul(0x1000_0000_01b3);
        }
    }

    let vert_count = if let Some((prev_sec, prev_len, prev_h, prev_verts)) = *last_upload
        && prev_sec == frame_view.camera_section
        && prev_len == extracted.quads.len()
        && prev_h == h
    {
        prev_verts
    } else {
        let mut verts = Vec::with_capacity((extracted.quads.len() * 6).min(MAX_GLASS_VERTS));
        for q in &extracted.quads {
            if verts.len() + 6 > MAX_GLASS_VERTS {
                break;
            }
            let color_alpha = [q.rgb[0], q.rgb[1], q.rgb[2], q.alpha];
            let light_kind = [
                q.sky_01,
                q.block_01,
                f32::from(q.kind),
                if q.is_pane { 1.0 } else { 0.0 },
            ];
            let mk = |i: usize| GlassVertex {
                pos_rel: [
                    q.corners[i][0] - bx,
                    q.corners[i][1] - by,
                    q.corners[i][2] - bz,
                ],
                normal: q.normal,
                uv: q.uvs[i],
                color_alpha,
                light_kind,
            };
            let (v0, v1, v2, v3) = (mk(0), mk(1), mk(2), mk(3));
            verts.extend_from_slice(&[v0, v1, v2, v0, v2, v3]);
        }
        if verts.is_empty() {
            return;
        }
        queue.write_buffer(&pipe.vb, 0, bytemuck::cast_slice(&verts));
        let count = verts.len() as u32;
        *last_upload = Some((frame_view.camera_section, extracted.quads.len(), h, count));
        count
    };
    if vert_count == 0 {
        return;
    }

    let clip_from_rel = Mat4::from_cols_array(&frame_view.clip_from_relative.to_cols_array());
    let (sun_dir, day, sky_rgb) = if let Some(sky) = sky.as_deref() {
        let day = super::atmosphere::field_daylight(sky.uniform.angles[0], sky.uniform.sky_light[3]);
        let clamp_f = |v: f32, lo: f32, hi: f32, fb: f32| {
            if v.is_finite() { v.clamp(lo, hi) } else { fb }
        };
        let sky_factor = clamp_f(sky.uniform.sky_light[3], 0.0, 1.0, day);
        let sky_tint_luma = (clamp_f(sky.uniform.sky_light[0], 0.0, 1.0, 0.85)
            + clamp_f(sky.uniform.sky_light[1], 0.0, 1.0, 0.85)
            + clamp_f(sky.uniform.sky_light[2], 0.0, 1.0, 0.85))
            / 3.0;
        let sky_scale = sky_tint_luma * sky_factor.powf(1.25) * (0.28 + 0.72 * day);
        (
            compute_sky_light_dir(Some(sky)),
            day,
            [
                0.42 * sky_scale + 0.022,
                0.54 * sky_scale + 0.030,
                0.76 * sky_scale + 0.048,
            ],
        )
    } else {
        (compute_sky_light_dir(None), 1.0, [0.44, 0.57, 0.81])
    };
    let optics_code = match extracted.config.optics {
        OpticsMode::None => 0.0,
        OpticsMode::FlirWhiteHot => 1.0,
        OpticsMode::FlirBlackHot => 2.0,
        OpticsMode::Nvg => 3.0,
    };
    let u = GlassUniforms {
        clip_from_relative: clip_from_rel.to_cols_array_2d(),
        camera_offset_day: [
            frame_view.camera_offset.x,
            frame_view.camera_offset.y,
            frame_view.camera_offset.z,
            day,
        ],
        sun_dir_rain: [sun_dir.x, sun_dir.y, sun_dir.z, extracted.rain_level],
        sky_color: [sky_rgb[0], sky_rgb[1], sky_rgb[2], optics_code],
    };
    queue.write_buffer(&pipe.uniform_buf, 0, bytemuck::bytes_of(&u));

    let bg = wgpu_dev.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("sector0_glass_bg"),
        layout: &pipe.bgl,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: pipe.uniform_buf.as_entire_binding(),
        }],
    });

    let gpu_time = details.begin(wgpu_dev, "glass");
    let mut pass = ctx
        .command_encoder()
        .begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("sector0_glass_pass"),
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
                depth_ops: None,
                stencil_ops: None,
            }),
            timestamp_writes: gpu_time.as_ref().map(|sample| sample.writes()),
            occlusion_query_set: None,
            multiview_mask: None,
        });
    pass.set_pipeline(&pipe.pipeline);
    pass.set_bind_group(0, &bg, &[]);
    pass.set_vertex_buffer(0, pipe.vb.slice(..));
    pass.draw(0..vert_count, 0..1);
    drop(pass);
    if let Some(sample) = gpu_time {
        sample.finish(ctx.command_encoder());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_clear_tinted_stained_glass_panes_and_ice() {
        assert!(classify_glass_block_name("glass").is_some_and(|s| s.kind == 0 && !s.is_pane));
        assert!(classify_glass_block_name("glass_pane").is_some_and(|s| s.kind == 0 && s.is_pane));
        assert!(classify_glass_block_name("tinted_glass").is_some_and(|s| s.kind == 2));
        assert!(
            classify_glass_block_name("light_blue_stained_glass_pane")
                .is_some_and(|s| s.kind == 1 && s.is_pane)
        );
        assert!(classify_glass_block_name("ice").is_some_and(|s| s.kind == 3));
        assert!(classify_glass_block_name("stone").is_none());
    }

    #[test]
    fn glass_block_shatter_spawns_tinted_shards_and_dust() {
        let mut pool = Sector0VfxPool::default();
        spawn_glass_block_shatter(&mut pool, BlockPos::new(1, 2, 3), [0.76, 0.87, 0.94]);
        assert_eq!(pool.particles.len(), 26);
        assert_eq!(
            pool.particles
                .iter()
                .filter(|p| p.kind == ParticleKind::VoxelClod)
                .count(),
            22
        );
    }
}
