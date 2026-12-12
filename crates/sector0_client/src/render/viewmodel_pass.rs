use std::collections::HashMap;
use std::path::{Path, PathBuf};

use bevy::core_pipeline::core_3d::CORE_3D_DEPTH_FORMAT;
use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::prelude::*;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::view::ViewTarget;
use bevy::render::{ExtractSchedule, MainWorld, RenderApp};
use bytemuck::{Pod, Zeroable};
use glam::{EulerRot, Mat4, Quat, Vec3};
use mcrs_minecraft_entity_visual::CameraMode;
use mcrs_minecraft_render::{DEPTH_COMPARE, WorldPass};
use sector0_data::geo::parse_geo_json;

use crate::geo_mesh::{GeoVertex, bake_geo_model};
use crate::infantry::catalog::{ClientWeaponCatalog, WeaponRenderSpec};
use crate::infantry::control::active_weapon_state;
use crate::infantry::state::{InfantryControlState, ViewmodelPose, weapon_1p_scale};
use crate::protocol_bridge::Sector0ClientWorldState;
use crate::render::config::Sector0RenderConfig;
use crate::render::geo_gbuffer::{Sector0AssetsRoot, draw_geo_forward_off, geo_vertex_layout};
use crate::render::hdr_lighting::Sector0HdrTarget;
use crate::render::post_chain::run_post_chain;
use crate::render::vfx_pass::run_vfx_pass;
use crate::tactical::artillery::ArtilleryMapState;
use crate::tactical::uav::UavControlState;
use crate::vehicle::control::VehicleControlState;

const MAX_VIEWMODEL_DRAWS: usize = 16;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ViewmodelUniforms {
    clip_from_model: [[f32; 4]; 4],
    normal_from_model: [[f32; 4]; 4],
    sun_dir_light: [f32; 4],
    tint_emissive: [f32; 4],
    bolt_anim: [f32; 4],
}

#[derive(Clone, Debug)]
struct ExtractedViewmodel {
    active: bool,
    weapon_id: String,
    attachments: [String; 5],
    render_spec: Option<WeaponRenderSpec>,
    pose: ViewmodelPose,
    scale_1p: f32,
    assets_root: PathBuf,
    config: Sector0RenderConfig,
}

impl Default for ExtractedViewmodel {
    fn default() -> Self {
        Self {
            active: false,
            weapon_id: String::new(),
            attachments: Default::default(),
            render_spec: None,
            pose: ViewmodelPose::default(),
            scale_1p: 1.28,
            assets_root: PathBuf::from("assets"),
            config: Sector0RenderConfig::default(),
        }
    }
}

#[derive(Resource, Default)]
struct ExtractedViewmodelRes(ExtractedViewmodel);

struct BakedGpuMesh {
    vb: wgpu::Buffer,
    ib: wgpu::Buffer,
    index_count: u32,
    tex_bg: wgpu::BindGroup,
    bolt_bone_idx: i32,
}

#[derive(Resource)]
struct ViewmodelGpuState {
    hdr_pipe: wgpu::RenderPipeline,
    off_pipe: Option<(wgpu::TextureFormat, wgpu::RenderPipeline)>,
    shader: wgpu::ShaderModule,
    u_bgl: wgpu::BindGroupLayout,
    tex_bgl: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    u_buf: wgpu::Buffer,
    depth_tex: wgpu::Texture,
    depth_view: wgpu::TextureView,
    depth_size: UVec2,
    meshes: HashMap<String, Option<BakedGpuMesh>>,
    unit_arm_mesh: BakedGpuMesh,
    flash_mesh: BakedGpuMesh,
}

pub struct Sector0ViewmodelPlugin;

impl Plugin for Sector0ViewmodelPlugin {
    fn build(&self, app: &mut App) {
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_resource::<ExtractedViewmodelRes>()
            .add_systems(ExtractSchedule, extract_viewmodel_state)
            .add_systems(
                Core3d,
                draw_viewmodel_1p
                    .in_set(Core3dSystems::MainPass)
                    .after(WorldPass::Forward)
                    .after(draw_geo_forward_off)
                    .after(run_vfx_pass)
                    .before(run_post_chain)
                    .before(mcrs_minecraft_gui_render::draw_gui),
            );
    }
}

fn extract_viewmodel_state(main: Res<MainWorld>, mut out: ResMut<ExtractedViewmodelRes>) {
    let mut ex = ExtractedViewmodel::default();
    if let Some(root) = main.get_resource::<Sector0AssetsRoot>() {
        ex.assets_root = root.0.clone();
    }
    if let Some(cfg) = main.get_resource::<Sector0RenderConfig>() {
        ex.config = *cfg;
    }
    let seated = main
        .get_resource::<VehicleControlState>()
        .is_some_and(VehicleControlState::is_seated);
    let tactical_cam_active = main
        .get_resource::<UavControlState>()
        .is_some_and(UavControlState::is_live_feed)
        || main
            .get_resource::<ArtilleryMapState>()
            .is_some_and(|a| a.open);
    let first_person = main
        .get_resource::<CameraMode>()
        .is_none_or(|m| *m == CameraMode::FirstPerson);
    if seated || tactical_cam_active || !first_person {
        out.0 = ex;
        return;
    }
    let (Some(world), Some(inf), Some(cat)) = (
        main.get_resource::<Sector0ClientWorldState>(),
        main.get_resource::<InfantryControlState>(),
        main.get_resource::<ClientWeaponCatalog>(),
    ) else {
        out.0 = ex;
        return;
    };
    if let Some(ws) = active_weapon_state(world, inf)
        && !ws.weapon_id.is_empty()
    {
        ex.active = true;
        ex.weapon_id = ws.weapon_id.clone();
        ex.attachments = ws.equipped_attachments.clone();
        ex.render_spec = cat.render_spec(&ws.weapon_id).cloned();
        ex.pose = inf.viewmodel_pose;
        ex.scale_1p = weapon_1p_scale(&ws.weapon_id, cat);
    }
    out.0 = ex;
}

/// Analytic law-of-cosines 2-bone IK solver for 1P tactical arms (`shoulder -> elbow -> hand`).
#[must_use]
pub fn solve_two_bone_ik(
    shoulder: Vec3,
    hand: Vec3,
    pole_hint: Vec3,
    upper_len: f32,
    forearm_len: f32,
) -> Vec3 {
    let to_hand = hand - shoulder;
    let max_reach = (upper_len + forearm_len - 0.005).max(0.05);
    let min_reach = (upper_len - forearm_len).abs().max(0.05);
    let d = to_hand.length().clamp(min_reach, max_reach);
    let dir = to_hand.normalize_or_zero();
    if dir.length_squared() < 1e-6 {
        return shoulder + Vec3::new(0.0, -upper_len, 0.0);
    }
    let cos_a = ((upper_len * upper_len + d * d - forearm_len * forearm_len)
        / (2.0 * upper_len * d))
        .clamp(-1.0, 1.0);
    let sin_a = (1.0 - cos_a * cos_a).max(0.0).sqrt();

    let pole_vec = pole_hint - shoulder;
    let bend_dir = (pole_vec - dir * pole_vec.dot(dir)).normalize_or_zero();
    let bend_dir = if bend_dir.length_squared() > 1e-4 {
        bend_dir
    } else {
        Vec3::NEG_Y
    };
    shoulder + dir * (upper_len * cos_a) + bend_dir * (upper_len * sin_a)
}

/// Builds a box transform aligning local `+Z` (`[-0.5..+0.5]`) along segment `a -> b` with cross-section `(w, h)`.
#[must_use]
fn segment_box_matrix(a: Vec3, b: Vec3, width: f32, height: f32) -> Mat4 {
    let delta = b - a;
    let len = delta.length().max(0.02);
    let fwd = delta / len;
    let up_hint = if fwd.y.abs() > 0.92 { Vec3::X } else { Vec3::Y };
    let right = up_hint.cross(fwd).normalize_or_zero();
    let up = fwd.cross(right).normalize_or_zero();
    Mat4::from_cols(
        (right * width).extend(0.0),
        (up * height).extend(0.0),
        (fwd * len).extend(0.0),
        ((a + b) * 0.5).extend(1.0),
    )
}

/// Builds a reverse-Z infinite-far RH perspective matrix matching `mcrs` `DEPTH_COMPARE` (`GreaterEqual`).
#[must_use]
pub fn reverse_z_perspective_rh(fov_y_rad: f32, aspect: f32, near: f32) -> Mat4 {
    let f = 1.0 / (fov_y_rad.clamp(0.2, 2.2) * 0.5).tan();
    let asp = aspect.max(0.1);
    Mat4::from_cols(
        glam::Vec4::new(f / asp, 0.0, 0.0, 0.0),
        glam::Vec4::new(0.0, f, 0.0, 0.0),
        glam::Vec4::new(0.0, 0.0, 0.0, -1.0),
        glam::Vec4::new(0.0, 0.0, near, 0.0),
    )
}

fn create_depth_target(device: &wgpu::Device, size: UVec2) -> (wgpu::Texture, wgpu::TextureView) {
    let s = size.max(UVec2::ONE);
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("sector0_viewmodel_depth"),
        size: wgpu::Extent3d {
            width: s.x,
            height: s.y,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: CORE_3D_DEPTH_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    (tex, view)
}

fn build_unit_box_mesh(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    tex_bgl: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    rgba_4x4: &[u8],
) -> BakedGpuMesh {
    let faces: [([f32; 3], [[f32; 3]; 4]); 6] = [
        (
            [0.0, 0.0, 1.0],
            [
                [-0.5, -0.5, 0.5],
                [0.5, -0.5, 0.5],
                [0.5, 0.5, 0.5],
                [-0.5, 0.5, 0.5],
            ],
        ),
        (
            [0.0, 0.0, -1.0],
            [
                [0.5, -0.5, -0.5],
                [-0.5, -0.5, -0.5],
                [-0.5, 0.5, -0.5],
                [0.5, 0.5, -0.5],
            ],
        ),
        (
            [1.0, 0.0, 0.0],
            [
                [0.5, -0.5, 0.5],
                [0.5, -0.5, -0.5],
                [0.5, 0.5, -0.5],
                [0.5, 0.5, 0.5],
            ],
        ),
        (
            [-1.0, 0.0, 0.0],
            [
                [-0.5, -0.5, -0.5],
                [-0.5, -0.5, 0.5],
                [-0.5, 0.5, 0.5],
                [-0.5, 0.5, -0.5],
            ],
        ),
        (
            [0.0, 1.0, 0.0],
            [
                [-0.5, 0.5, 0.5],
                [0.5, 0.5, 0.5],
                [0.5, 0.5, -0.5],
                [-0.5, 0.5, -0.5],
            ],
        ),
        (
            [0.0, -1.0, 0.0],
            [
                [-0.5, -0.5, -0.5],
                [0.5, -0.5, -0.5],
                [0.5, -0.5, 0.5],
                [-0.5, -0.5, 0.5],
            ],
        ),
    ];
    let mut verts = Vec::with_capacity(24);
    let mut idxs = Vec::with_capacity(36);
    let uvs = [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]];
    for (n, corners) in faces {
        let base = verts.len() as u32;
        for (c, uv) in corners.into_iter().zip(uvs) {
            verts.push(GeoVertex {
                pos: c,
                normal: n,
                uv,
                bone_idx: 0,
                deco_bit: -1,
                heat: 0.7,
                _pad: 0.0,
            });
        }
        idxs.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    upload_geo_mesh_gpu(
        device, queue, tex_bgl, sampler, &verts, &idxs, rgba_4x4, 4, 4,
    )
}

#[allow(clippy::too_many_arguments)]
fn upload_geo_mesh_gpu(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    tex_bgl: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    verts: &[GeoVertex],
    idxs: &[u32],
    rgba: &[u8],
    tw: u32,
    th: u32,
) -> BakedGpuMesh {
    let vb_bytes = bytemuck::cast_slice(verts);
    let vb = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_viewmodel_vb"),
        size: vb_bytes.len().max(4) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    if !vb_bytes.is_empty() {
        queue.write_buffer(&vb, 0, vb_bytes);
    }
    let ib_bytes = bytemuck::cast_slice(idxs);
    let ib = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_viewmodel_ib"),
        size: ib_bytes.len().max(4) as u64,
        usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    if !ib_bytes.is_empty() {
        queue.write_buffer(&ib, 0, ib_bytes);
    }
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("sector0_viewmodel_tex"),
        size: wgpu::Extent3d {
            width: tw.max(1),
            height: th.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(tw.max(1) * 4),
            rows_per_image: Some(th.max(1)),
        },
        wgpu::Extent3d {
            width: tw.max(1),
            height: th.max(1),
            depth_or_array_layers: 1,
        },
    );
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    let tex_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("sector0_viewmodel_tex_bg"),
        layout: tex_bgl,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    });
    BakedGpuMesh {
        vb,
        ib,
        index_count: idxs.len() as u32,
        tex_bg,
        bolt_bone_idx: -1,
    }
}

fn load_weapon_or_attach_mesh(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    tex_bgl: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    assets_root: &Path,
    rel_dir: &str,
    id: &str,
) -> Option<BakedGpuMesh> {
    let dir = assets_root.join(rel_dir).join(id);
    let geo_raw = std::fs::read_to_string(dir.join(format!("{id}.geo.json"))).ok()?;
    let model = parse_geo_json(&geo_raw).ok()?;
    let baked = bake_geo_model(&model, 32.0);
    if baked.indices.is_empty() {
        return None;
    }
    let img = image::open(dir.join(format!("{id}.png")))
        .ok()
        .map(|i| i.to_rgba8());
    let (rgba, tw, th) = match img {
        Some(buf) => {
            let (w, h) = buf.dimensions();
            (buf.into_raw(), w, h)
        }
        None => (vec![110, 114, 108, 255], 1, 1),
    };
    let bolt_bone_idx = baked
        .bones
        .iter()
        .position(|b| {
            let n = b.name.to_ascii_lowercase();
            n.contains("bolt") || n.contains("slide") || n.contains("carrier")
        })
        .map(|i| i as i32)
        .unwrap_or(-1);
    let mut gpu_mesh = upload_geo_mesh_gpu(
        device,
        queue,
        tex_bgl,
        sampler,
        &baked.vertices,
        &baked.indices,
        &rgba,
        tw,
        th,
    );
    gpu_mesh.bolt_bone_idx = bolt_bone_idx;
    Some(gpu_mesh)
}

fn create_viewmodel_pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    u_bgl: &wgpu::BindGroupLayout,
    tex_bgl: &wgpu::BindGroupLayout,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("sector0_viewmodel_layout"),
        bind_group_layouts: &[Some(u_bgl), Some(tex_bgl)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("sector0_viewmodel_pipeline"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(geo_vertex_layout())],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            front_face: wgpu::FrontFace::Ccw,
            cull_mode: None,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: CORE_3D_DEPTH_FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(DEPTH_COMPARE),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn create_viewmodel_gpu(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    size: UVec2,
) -> ViewmodelGpuState {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("sector0_viewmodel_wgsl"),
        source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/viewmodel.wgsl").into()),
    });
    let u_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("sector0_viewmodel_u_bgl"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: true,
                min_binding_size: None,
            },
            count: None,
        }],
    });
    let tex_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("sector0_viewmodel_tex_bgl"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ],
    });
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("sector0_viewmodel_sampler"),
        mag_filter: wgpu::FilterMode::Nearest,
        min_filter: wgpu::FilterMode::Nearest,
        ..Default::default()
    });
    let hdr_pipe = create_viewmodel_pipeline(
        device,
        &shader,
        &u_bgl,
        &tex_bgl,
        wgpu::TextureFormat::Rgba16Float,
    );
    let u_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_viewmodel_ubuf"),
        size: (MAX_VIEWMODEL_DRAWS * 256) as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let (depth_tex, depth_view) = create_depth_target(device, size);

    // Tactical olive camo pixel sleeve texture (4x4 RGBA).
    let mut sleeve_rgba = Vec::with_capacity(64);
    for i in 0..16 {
        let c = match i % 4 {
            0 => [74, 86, 62, 255],
            1 => [64, 74, 54, 255],
            2 => [82, 92, 68, 255],
            _ => [58, 66, 48, 255],
        };
        sleeve_rgba.extend_from_slice(&c);
    }
    let unit_arm_mesh = build_unit_box_mesh(device, queue, &tex_bgl, &sampler, &sleeve_rgba);

    // Bright muzzle-flash core pixel texture (4x4 RGBA).
    let flash_rgba = [255u8, 232, 160, 220].repeat(16);
    let flash_mesh = build_unit_box_mesh(device, queue, &tex_bgl, &sampler, &flash_rgba);

    ViewmodelGpuState {
        hdr_pipe,
        off_pipe: None,
        shader,
        u_bgl,
        tex_bgl,
        sampler,
        u_buf,
        depth_tex,
        depth_view,
        depth_size: size.max(UVec2::ONE),
        meshes: HashMap::new(),
        unit_arm_mesh,
        flash_mesh,
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_viewmodel_1p(
    mut commands: Commands,
    view: ViewQuery<&ViewTarget>,
    extracted: Res<ExtractedViewmodelRes>,
    hdr_target: Option<Res<Sector0HdrTarget>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    gpu_opt: Option<ResMut<ViewmodelGpuState>>,
    mut ctx: RenderContext,
) {
    if !extracted.0.active {
        return;
    }
    let target = view.into_inner();
    let tex_size = target.main_texture().size();
    let target_size = UVec2::new(tex_size.width.max(1), tex_size.height.max(1));
    let use_hdr = extracted.0.config.resolve().use_hdr_pipeline && hdr_target.is_some();
    let size = if let (true, Some(hdr)) = (use_hdr, hdr_target.as_deref()) {
        hdr.size.max(UVec2::ONE)
    } else {
        target_size
    };
    let wgpu_dev = device.wgpu_device();
    let wgpu_queue: &wgpu::Queue = &queue;

    if gpu_opt.is_none() {
        commands.insert_resource(create_viewmodel_gpu(wgpu_dev, wgpu_queue, size));
        return;
    }
    let Some(mut gpu) = gpu_opt else {
        return;
    };
    if gpu.depth_size != size {
        let (dt, dv) = create_depth_target(wgpu_dev, size);
        gpu.depth_tex = dt;
        gpu.depth_view = dv;
        gpu.depth_size = size;
    }

    if !use_hdr {
        let fmt = target.main_texture_format();
        if gpu.off_pipe.as_ref().is_none_or(|(f, _)| *f != fmt) {
            let p = create_viewmodel_pipeline(wgpu_dev, &gpu.shader, &gpu.u_bgl, &gpu.tex_bgl, fmt);
            gpu.off_pipe = Some((fmt, p));
        }
    }

    // Ensure main weapon & equipped attachments are baked and cached on GPU.
    let wkey = format!("weapon:{}", extracted.0.weapon_id);
    if !gpu.meshes.contains_key(&wkey) {
        let loaded = load_weapon_or_attach_mesh(
            wgpu_dev,
            wgpu_queue,
            &gpu.tex_bgl,
            &gpu.sampler,
            &extracted.0.assets_root,
            "weapons",
            &extracted.0.weapon_id,
        );
        gpu.meshes.insert(wkey.clone(), loaded);
    }
    for att in &extracted.0.attachments {
        if att.is_empty() {
            continue;
        }
        let akey = format!("attach:{att}");
        if !gpu.meshes.contains_key(&akey) {
            let loaded = load_weapon_or_attach_mesh(
                wgpu_dev,
                wgpu_queue,
                &gpu.tex_bgl,
                &gpu.sampler,
                &extracted.0.assets_root,
                "weapons/attachments",
                att,
            );
            gpu.meshes.insert(akey, loaded);
        }
    }

    let aspect = size.x as f32 / size.y as f32;
    let proj = reverse_z_perspective_rh(62.0_f32.to_radians(), aspect, 0.03);
    let pose = extracted.0.pose;
    let weapon_rot = Quat::from_euler(
        EulerRot::YXZ,
        pose.rot_deg.y.to_radians(),
        pose.rot_deg.x.to_radians(),
        pose.rot_deg.z.to_radians(),
    );
    let weapon_model = Mat4::from_scale_rotation_translation(
        Vec3::splat(extracted.0.scale_1p),
        weapon_rot,
        pose.pos_m,
    );

    let mut draw_list: Vec<(String, Mat4, [f32; 4])> = Vec::with_capacity(MAX_VIEWMODEL_DRAWS);
    draw_list.push((wkey, weapon_model, [1.0, 1.0, 1.0, 0.0]));

    // Mount equipped attachments at exact `.sector0.json` anchor pivots.
    if let Some(ref rs) = extracted.0.render_spec {
        let upm = rs.units_per_meter.max(1.0);
        let slot_anchors = [
            rs.anchors.slot_optic,
            rs.anchors.slot_muzzle,
            rs.anchors.slot_underbarrel,
            rs.anchors.slot_tactical_side,
            rs.anchors.slot_mag,
        ];
        for (att_id, anchor_u) in extracted.0.attachments.iter().zip(slot_anchors) {
            if att_id.is_empty() {
                continue;
            }
            let local_m = Vec3::new(-anchor_u[0] / upm, anchor_u[1] / upm, anchor_u[2] / upm);
            let m = weapon_model * Mat4::from_translation(local_m);
            draw_list.push((format!("attach:{att_id}"), m, [1.0, 1.0, 1.0, 0.0]));
        }

        // 2-bone IK tactical forearms & hands anchored to weapon grip/handguard.
        let r_hand_local = Vec3::new(
            -rs.anchors.hand_right_ik[0] / upm,
            rs.anchors.hand_right_ik[1] / upm,
            rs.anchors.hand_right_ik[2] / upm,
        );
        let l_hand_local = Vec3::new(
            -rs.anchors.hand_left_ik[0] / upm,
            rs.anchors.hand_left_ik[1] / upm,
            rs.anchors.hand_left_ik[2] / upm,
        );
        let r_hand = weapon_model.transform_point3(r_hand_local);
        let l_hand = weapon_model.transform_point3(l_hand_local);
        let ads = pose.ads_t;
        let r_shoulder = Vec3::new(0.28, -0.34, -0.04).lerp(Vec3::new(0.21, -0.31, -0.10), ads);
        let l_shoulder = Vec3::new(-0.26, -0.35, -0.12).lerp(Vec3::new(-0.18, -0.32, -0.28), ads);
        let r_elbow = solve_two_bone_ik(
            r_shoulder,
            r_hand,
            r_shoulder + Vec3::new(0.18, -0.35, -0.05),
            0.30,
            0.29,
        );
        let l_elbow = solve_two_bone_ik(
            l_shoulder,
            l_hand,
            l_shoulder + Vec3::new(-0.18, -0.38, -0.05),
            0.30,
            0.29,
        );
        // Tactical olive sleeves (upper arms) + dark tactical gloves (forearms).
        draw_list.push((
            "__arm".to_owned(),
            segment_box_matrix(r_shoulder, r_elbow, 0.088, 0.088),
            [0.95, 1.0, 0.90, 0.0],
        ));
        draw_list.push((
            "__arm".to_owned(),
            segment_box_matrix(r_elbow, r_hand, 0.074, 0.074),
            [0.36, 0.35, 0.32, 0.0],
        ));
        draw_list.push((
            "__arm".to_owned(),
            segment_box_matrix(l_shoulder, l_elbow, 0.088, 0.088),
            [0.95, 1.0, 0.90, 0.0],
        ));
        draw_list.push((
            "__arm".to_owned(),
            segment_box_matrix(l_elbow, l_hand, 0.074, 0.074),
            [0.36, 0.35, 0.32, 0.0],
        ));

        // HDR muzzle flash star when firing!
        if pose.muzzle_flash_01 > 0.05 {
            let muzzle_local = Vec3::new(
                -rs.anchors.muzzle_point[0] / upm,
                rs.anchors.muzzle_point[1] / upm,
                rs.anchors.muzzle_point[2] / upm - 0.06,
            );
            let muzzle_view = weapon_model.transform_point3(muzzle_local);
            let s = 0.08 + 0.09 * pose.muzzle_flash_01;
            let fm = Mat4::from_scale_rotation_translation(
                Vec3::new(s, s, s * 2.2),
                weapon_rot,
                muzzle_view,
            );
            draw_list.push((
                "__flash".to_owned(),
                fm,
                [1.0, 0.72, 0.28, 9.0 * pose.muzzle_flash_01],
            ));
        }
    }

    draw_list.truncate(MAX_VIEWMODEL_DRAWS);
    for (slot, (key, model_mat, tint)) in draw_list.iter().enumerate() {
        let clip_from_model = proj * *model_mat;
        let normal_mat = Mat4::from_mat3(glam::Mat3::from_mat4(*model_mat).inverse().transpose());
        let bolt_idx = if key.starts_with("weapon:") {
            gpu.meshes
                .get(key)
                .and_then(|o| o.as_ref())
                .map(|m| m.bolt_bone_idx)
                .unwrap_or(-1)
        } else {
            -1
        };
        let u = ViewmodelUniforms {
            clip_from_model: clip_from_model.to_cols_array_2d(),
            normal_from_model: normal_mat.to_cols_array_2d(),
            sun_dir_light: [0.35, 0.85, 0.40, 0.92],
            tint_emissive: *tint,
            bolt_anim: [bolt_idx as f32, pose.bolt_kick_m, 0.0, 0.0],
        };
        wgpu_queue.write_buffer(&gpu.u_buf, (slot * 256) as u64, bytemuck::bytes_of(&u));
    }

    let u_bg = wgpu_dev.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("sector0_viewmodel_u_bg"),
        layout: &gpu.u_bgl,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                buffer: &gpu.u_buf,
                offset: 0,
                size: std::num::NonZeroU64::new(std::mem::size_of::<ViewmodelUniforms>() as u64),
            }),
        }],
    });

    let color_att = if let (true, Some(hdr)) = (use_hdr, hdr_target.as_deref()) {
        wgpu::RenderPassColorAttachment {
            view: &hdr.view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Load,
                store: wgpu::StoreOp::Store,
            },
        }
    } else {
        target.get_color_attachment()
    };

    let pipe = if use_hdr {
        &gpu.hdr_pipe
    } else if let Some((_, ref p)) = gpu.off_pipe {
        p
    } else {
        return;
    };

    let mut pass = ctx
        .command_encoder()
        .begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("sector0_viewmodel_1p_pass"),
            color_attachments: &[Some(color_att)],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &gpu.depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0), // reverse-Z far = 0.0
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
    pass.set_pipeline(pipe);

    for (slot, (key, _, _)) in draw_list.iter().enumerate() {
        let mesh = match key.as_str() {
            "__arm" => Some(&gpu.unit_arm_mesh),
            "__flash" => Some(&gpu.flash_mesh),
            other => gpu.meshes.get(other).and_then(|o| o.as_ref()),
        };
        let Some(mesh) = mesh else {
            continue;
        };
        pass.set_bind_group(0, &u_bg, &[(slot * 256) as u32]);
        pass.set_bind_group(1, &mesh.tex_bg, &[]);
        pass.set_vertex_buffer(0, mesh.vb.slice(..));
        pass.set_index_buffer(mesh.ib.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..mesh.index_count, 0, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_bone_ik_preserves_segment_lengths() {
        let shoulder = Vec3::new(0.28, -0.34, -0.04);
        let hand = Vec3::new(0.18, -0.22, -0.36);
        let elbow = solve_two_bone_ik(
            shoulder,
            hand,
            shoulder + Vec3::new(0.2, -0.4, 0.0),
            0.30,
            0.29,
        );
        assert!((elbow.distance(shoulder) - 0.30).abs() < 0.01);
        assert!((elbow.distance(hand) - 0.29).abs() < 0.01);
    }

    #[test]
    fn reverse_z_perspective_maps_near_to_one_and_far_toward_zero() {
        let proj = reverse_z_perspective_rh(62.0_f32.to_radians(), 16.0 / 9.0, 0.03);
        let near_p = proj * glam::Vec4::new(0.0, 0.0, -0.03, 1.0);
        let far_p = proj * glam::Vec4::new(0.0, 0.0, -10.0, 1.0);
        assert!((near_p.z / near_p.w - 1.0).abs() < 1e-4);
        assert!(far_p.z / far_p.w > 0.0 && far_p.z / far_p.w < 0.01);
    }
}
