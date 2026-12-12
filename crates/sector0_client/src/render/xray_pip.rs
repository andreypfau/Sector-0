use std::collections::HashMap;

use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::prelude::*;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue};
use bevy::render::{ExtractSchedule, MainWorld, RenderApp};
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Quat, Vec3};
use sector0_data::armor::ModuleKind;
use sector0_data::vehicle::VehicleSpec;
use sector0_protocol::messages::{ModuleDamageDelta, ModuleStatusEntry, XRayHitMsg};

use crate::geo_mesh::{BakedGeoMesh, MAX_VEHICLE_BONES, evaluate_bone_matrices};
use crate::protocol_bridge::{ClientVehicleRecord, Sector0ClientWorldState};
use crate::render::geo_gbuffer::{GpuGeoRegistry, draw_geo_gbuffer, geo_vertex_layout};
use crate::render::hud_2d::draw_vehicle_hud_2d;
use crate::vehicle::camera::dir_to_mc_yaw_pitch;
use crate::vehicle::catalog::VehicleSpecCatalog;
use crate::vehicle::control::{VehicleControlState, vehicle_hull_quat};

pub const OWN_PIP_SIZE: u32 = 256;
pub const HIT_PIP_W: u32 = 368;
pub const HIT_PIP_H: u32 = 188;
pub const XRAY_REPLAY_DURATION_S: f32 = 4.0;

const MAX_SOLID_VERTS: usize = 24_576;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct XRayUniforms {
    view_proj: [[f32; 4]; 4],
    view: [[f32; 4]; 4],
    tint_hull: [f32; 4],
    tint_turret: [f32; 4],
    turret_bone_range: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct SolidVert {
    pub pos: [f32; 3],
    pub normal: [f32; 3],
    pub color: [f32; 4],
    pub unlit: f32,
}

#[derive(Clone, Debug, Default)]
struct ExtractedXRayPip {
    own_vehicle: Option<ClientVehicleRecord>,
    own_spec: Option<VehicleSpec>,
    cam_yaw_deg: f32,
    xray_hit: Option<(XRayHitMsg, f32)>,
    hit_spec: Option<VehicleSpec>,
}

#[derive(Resource, Default)]
pub(crate) struct ExtractedXRayPipRes(ExtractedXRayPip);

/// Persistent offscreen 3D PiP targets sampled by `hud_2d.wgsl` (`mode = 3.0 / 4.0`).
#[derive(Resource)]
pub struct XRayPipTargets {
    pub own_view: wgpu::TextureView,
    pub hit_view: wgpu::TextureView,
    pub own_active: bool,
    pub hit_active: bool,
    own_depth_view: wgpu::TextureView,
    hit_depth_view: wgpu::TextureView,
    shell_pipeline: wgpu::RenderPipeline,
    solid_opaque_pipeline: wgpu::RenderPipeline,
    solid_outline_pipeline: wgpu::RenderPipeline,
    solid_additive_pipeline: wgpu::RenderPipeline,
    bgl: wgpu::BindGroupLayout,
    own_u_buf: wgpu::Buffer,
    hit_u_buf: wgpu::Buffer,
    own_bones_buf: wgpu::Buffer,
    hit_bones_buf: wgpu::Buffer,
    own_solid_vb: wgpu::Buffer,
    hit_solid_vb: wgpu::Buffer,
    _own_tex: wgpu::Texture,
    _hit_tex: wgpu::Texture,
    _own_depth: wgpu::Texture,
    _hit_depth: wgpu::Texture,
}

pub struct Sector0XRayPipPlugin;

impl Plugin for Sector0XRayPipPlugin {
    fn build(&self, app: &mut App) {
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_resource::<ExtractedXRayPipRes>()
            .add_systems(ExtractSchedule, extract_xray_pip)
            .add_systems(
                Core3d,
                run_xray_pip_pass
                    .in_set(Core3dSystems::MainPass)
                    .after(draw_geo_gbuffer)
                    .before(draw_vehicle_hud_2d),
            );
    }
}

fn extract_xray_pip(main: Res<MainWorld>, mut out: ResMut<ExtractedXRayPipRes>) {
    let mut state = ExtractedXRayPip::default();
    let Some(world_state) = main.get_resource::<Sector0ClientWorldState>() else {
        out.0 = state;
        return;
    };
    let catalog = main.get_resource::<VehicleSpecCatalog>();

    if let Some(ctrl) = main.get_resource::<VehicleControlState>() {
        state.cam_yaw_deg = ctrl.view_yaw_deg;
        if let Some(vid) = ctrl.seated_vehicle_id
            && let Some(rec) = world_state.vehicles.get(&vid)
        {
            state.own_spec = catalog.and_then(|c| c.get(&rec.spec_id).cloned());
            state.own_vehicle = Some(rec.clone());
        }
    }
    if let Some((ref hit, ttl)) = world_state.latest_xray_hit {
        state.hit_spec = catalog.and_then(|c| c.get(&hit.target_spec_id).cloned());
        state.xray_hit = Some((hit.clone(), ttl));
    }
    out.0 = state;
}

fn solid_vertex_layout() -> wgpu::VertexBufferLayout<'static> {
    wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<SolidVert>() as wgpu::BufferAddress,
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
                format: wgpu::VertexFormat::Float32x4,
                offset: 24,
                shader_location: 2,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32,
                offset: 40,
                shader_location: 3,
            },
        ],
    }
}

fn create_pip_color_and_depth(
    device: &wgpu::Device,
    label: &str,
    width: u32,
    height: u32,
) -> (
    wgpu::Texture,
    wgpu::TextureView,
    wgpu::Texture,
    wgpu::TextureView,
) {
    let color = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let color_view = color.create_view(&wgpu::TextureViewDescriptor::default());
    let depth = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(&format!("{label}_depth")),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Depth32Float,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let depth_view = depth.create_view(&wgpu::TextureViewDescriptor::default());
    (color, color_view, depth, depth_view)
}

fn create_xray_pip_targets(device: &wgpu::Device) -> XRayPipTargets {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("sector0_xray_pip_wgsl"),
        source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/xray_pip.wgsl").into()),
    });
    let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("sector0_xray_pip_bgl"),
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
        ],
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("sector0_xray_pip_layout"),
        bind_group_layouts: &[Some(&bgl)],
        immediate_size: 0,
    });

    let color_fmt = wgpu::TextureFormat::Rgba8UnormSrgb;
    let depth_fmt = wgpu::TextureFormat::Depth32Float;

    let shell_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("sector0_xray_shell_pipeline"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_shell"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(geo_vertex_layout())],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            cull_mode: None,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: depth_fmt,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::LessEqual),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_shell"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: color_fmt,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    });

    let mk_solid = |label: &str,
                    cull: Option<wgpu::Face>,
                    depth_write: bool,
                    depth_cmp: wgpu::CompareFunction,
                    blend: Option<wgpu::BlendState>| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_solid"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[Some(solid_vertex_layout())],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: cull,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: depth_fmt,
                depth_write_enabled: Some(depth_write),
                depth_compare: Some(depth_cmp),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_solid"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: color_fmt,
                    blend,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        })
    };

    let solid_opaque_pipeline = mk_solid(
        "sector0_xray_solid_opaque",
        None,
        true,
        wgpu::CompareFunction::LessEqual,
        None,
    );
    let solid_outline_pipeline = mk_solid(
        "sector0_xray_solid_outline",
        Some(wgpu::Face::Front),
        false,
        wgpu::CompareFunction::LessEqual,
        Some(wgpu::BlendState::ALPHA_BLENDING),
    );
    let solid_additive_pipeline = mk_solid(
        "sector0_xray_solid_additive",
        None,
        false,
        wgpu::CompareFunction::Always,
        Some(wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::SrcAlpha,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
        }),
    );

    let (own_tex, own_view, own_depth, own_depth_view) =
        create_pip_color_and_depth(device, "sector0_own_tank_pip", OWN_PIP_SIZE, OWN_PIP_SIZE);
    let (hit_tex, hit_view, hit_depth, hit_depth_view) =
        create_pip_color_and_depth(device, "sector0_xray_hit_pip", HIT_PIP_W, HIT_PIP_H);

    let mk_u = |lbl| {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(lbl),
            size: std::mem::size_of::<XRayUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    };
    let mk_bones = |lbl| {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(lbl),
            size: (MAX_VEHICLE_BONES * std::mem::size_of::<[[f32; 4]; 4]>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    };
    let mk_vb = |lbl| {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(lbl),
            size: (MAX_SOLID_VERTS * std::mem::size_of::<SolidVert>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    };

    XRayPipTargets {
        own_view,
        hit_view,
        own_active: false,
        hit_active: false,
        own_depth_view,
        hit_depth_view,
        shell_pipeline,
        solid_opaque_pipeline,
        solid_outline_pipeline,
        solid_additive_pipeline,
        bgl,
        own_u_buf: mk_u("sector0_xray_own_u"),
        hit_u_buf: mk_u("sector0_xray_hit_u"),
        own_bones_buf: mk_bones("sector0_xray_own_bones"),
        hit_bones_buf: mk_bones("sector0_xray_hit_bones"),
        own_solid_vb: mk_vb("sector0_xray_own_vb"),
        hit_solid_vb: mk_vb("sector0_xray_hit_vb"),
        _own_tex: own_tex,
        _hit_tex: hit_tex,
        _own_depth: own_depth,
        _hit_depth: hit_depth,
    }
}

fn srgb_to_lin(c: [f32; 4]) -> [f32; 4] {
    [
        c[0].max(0.0).powf(2.2),
        c[1].max(0.0).powf(2.2),
        c[2].max(0.0).powf(2.2),
        c[3],
    ]
}

fn push_obb(verts: &mut Vec<SolidVert>, xform: Mat4, half: Vec3, color_lin: [f32; 4], unlit: f32) {
    if verts.len() + 36 > MAX_SOLID_VERTS {
        return;
    }
    let hx = half.x.max(0.03);
    let hy = half.y.max(0.03);
    let hz = half.z.max(0.03);
    let c = [
        Vec3::new(-hx, -hy, -hz),
        Vec3::new(hx, -hy, -hz),
        Vec3::new(hx, hy, -hz),
        Vec3::new(-hx, hy, -hz),
        Vec3::new(-hx, -hy, hz),
        Vec3::new(hx, -hy, hz),
        Vec3::new(hx, hy, hz),
        Vec3::new(-hx, hy, hz),
    ];
    let faces: [([usize; 4], Vec3); 6] = [
        ([0, 3, 2, 1], Vec3::NEG_Z),
        ([4, 5, 6, 7], Vec3::Z),
        ([0, 4, 7, 3], Vec3::NEG_X),
        ([1, 2, 6, 5], Vec3::X),
        ([3, 7, 6, 2], Vec3::Y),
        ([0, 1, 5, 4], Vec3::NEG_Y),
    ];
    let rot_mat = xform.to_scale_rotation_translation().1;
    for (idx, n_local) in faces {
        let wn = (rot_mat * n_local).normalize_or(n_local);
        let p = [
            xform.transform_point3(c[idx[0]]),
            xform.transform_point3(c[idx[1]]),
            xform.transform_point3(c[idx[2]]),
            xform.transform_point3(c[idx[3]]),
        ];
        let mk = |pt: Vec3| SolidVert {
            pos: pt.to_array(),
            normal: wn.to_array(),
            color: color_lin,
            unlit,
        };
        verts.extend_from_slice(&[mk(p[0]), mk(p[1]), mk(p[2]), mk(p[0]), mk(p[2]), mk(p[3])]);
    }
}

fn push_segment_beam(
    verts: &mut Vec<SolidVert>,
    a: Vec3,
    b: Vec3,
    radius: f32,
    color_lin: [f32; 4],
) {
    let dir = b - a;
    let len = dir.length();
    if len < 0.01 {
        return;
    }
    let axis = dir / len;
    let rot = Quat::from_rotation_arc(Vec3::Z, axis);
    let mid = (a + b) * 0.5;
    let xform = Mat4::from_rotation_translation(rot, mid);
    push_obb(
        verts,
        xform,
        Vec3::new(radius, radius, len * 0.5),
        color_lin,
        1.0,
    );
}

fn push_starburst(verts: &mut Vec<SolidVert>, center: Vec3, radius: f32, color_lin: [f32; 4]) {
    let dirs = [
        Vec3::X,
        Vec3::Y,
        Vec3::Z,
        Vec3::new(0.707, 0.707, 0.0),
        Vec3::new(-0.707, 0.707, 0.0),
        Vec3::new(0.0, 0.707, 0.707),
    ];
    for d in dirs {
        push_segment_beam(
            verts,
            center - d * radius,
            center + d * radius,
            radius * 0.16,
            color_lin,
        );
    }
}

fn module_status_colors(
    kind: ModuleKind,
    hp_ratio: f32,
    destroyed: bool,
) -> ([f32; 4], Option<[f32; 4]>) {
    if destroyed || hp_ratio <= 0.01 {
        return (
            srgb_to_lin([0.78, 0.12, 0.14, 1.0]),
            Some(srgb_to_lin([1.0, 0.20, 0.22, 0.92])),
        );
    }
    if hp_ratio < 0.50 {
        return (
            srgb_to_lin([0.98, 0.52, 0.12, 1.0]),
            Some(srgb_to_lin([1.0, 0.62, 0.18, 0.85])),
        );
    }
    if hp_ratio < 0.99 {
        return (
            srgb_to_lin([0.97, 0.85, 0.24, 1.0]),
            Some(srgb_to_lin([1.0, 0.92, 0.34, 0.78])),
        );
    }
    let intact = match kind {
        ModuleKind::AmmoRack => [0.64, 0.58, 0.38, 1.0],
        ModuleKind::FuelTank => [0.46, 0.58, 0.44, 1.0],
        ModuleKind::Engine | ModuleKind::Transmission => [0.52, 0.57, 0.62, 1.0],
        ModuleKind::Breech | ModuleKind::CannonBarrel => [0.58, 0.63, 0.68, 1.0],
        k if k.is_crew() => [0.56, 0.64, 0.72, 1.0],
        _ => [0.48, 0.54, 0.60, 1.0],
    };
    (srgb_to_lin(intact), None)
}

fn bone_matrix_for_name(
    baked: Option<&BakedGeoMesh>,
    bone_mats: &[Mat4],
    parent_bone: &str,
) -> Mat4 {
    let Some(baked) = baked else {
        return Mat4::IDENTITY;
    };
    baked
        .bones
        .iter()
        .position(|b| b.name == parent_bone)
        .and_then(|i| bone_mats.get(i).copied())
        .unwrap_or(Mat4::IDENTITY)
}

fn emit_module_boxes(
    spec: &VehicleSpec,
    baked: Option<&BakedGeoMesh>,
    bone_mats: &[Mat4],
    health_map: &HashMap<&str, (f32, bool)>,
    crew_alive_mask: Option<u8>,
    opaque_verts: &mut Vec<SolidVert>,
    outline_verts: &mut Vec<SolidVert>,
) {
    let u = if spec.units_per_meter.is_finite() && spec.units_per_meter > 0.0 {
        spec.units_per_meter
    } else {
        16.0
    };
    for m in &spec.modules {
        let (hp_ratio, destroyed) = if let Some(&(r, d)) = health_map.get(m.id.as_str()) {
            (r, d)
        } else if let Some(mask) = crew_alive_mask {
            let bit = match m.kind {
                ModuleKind::Driver => Some(0u8),
                ModuleKind::Gunner => Some(1u8),
                ModuleKind::Loader => Some(2u8),
                ModuleKind::Commander => Some(3u8),
                _ => None,
            };
            if let Some(b) = bit
                && (mask & (1 << b)) == 0
            {
                (0.0, true)
            } else {
                (1.0, false)
            }
        } else {
            (1.0, false)
        };

        let (fill_col, outline_col) = module_status_colors(m.kind, hp_ratio, destroyed);
        let bone_mat = bone_matrix_for_name(baked, bone_mats, &m.parent_bone);
        if bone_mat.determinant().abs() < 1e-6 {
            continue;
        }
        let center_m = Vec3::new(-m.center[0] / u, m.center[1] / u, m.center[2] / u);
        let half_m = Vec3::new(
            (m.half_extents[0] / u).abs(),
            (m.half_extents[1] / u).abs(),
            (m.half_extents[2] / u).abs(),
        );
        let q = m.local_rotation_quat();
        let rot = Quat::from_xyzw(q.x, -q.y, -q.z, q.w).normalize();
        let xform = bone_mat * Mat4::from_rotation_translation(rot, center_m);

        if m.kind.is_crew() {
            // Stylized seated crewman (torso + helmeted head) for instant silhouette clarity.
            let torso_half = Vec3::new(half_m.x * 0.78, half_m.y * 0.58, half_m.z * 0.72);
            let head_r = (half_m.x.min(half_m.z) * 0.56).clamp(0.11, 0.18);
            let torso_xf = xform * Mat4::from_translation(Vec3::new(0.0, -half_m.y * 0.22, 0.0));
            let head_xf = xform * Mat4::from_translation(Vec3::new(0.0, half_m.y * 0.56, 0.0));
            push_obb(opaque_verts, torso_xf, torso_half, fill_col, 0.0);
            push_obb(opaque_verts, head_xf, Vec3::splat(head_r), fill_col, 0.0);
            if let Some(oc) = outline_col {
                let pad = Vec3::splat(0.04);
                push_obb(outline_verts, torso_xf, torso_half + pad, oc, 1.0);
                push_obb(outline_verts, head_xf, Vec3::splat(head_r) + pad, oc, 1.0);
            }
        } else {
            push_obb(opaque_verts, xform, half_m, fill_col, 0.0);
            if let Some(oc) = outline_col {
                push_obb(outline_verts, xform, half_m + Vec3::splat(0.042), oc, 1.0);
            }
        }
    }
}

/// Builds animated 3D ballistics geometry (incoming shell, entry starburst, penetration lance,
/// spall cone rays, APHE burst) for the 4.0-second X-Ray hitcam replay.
pub fn emit_hitcam_ballistics(hit: &XRayHitMsg, elapsed_s: f32, verts: &mut Vec<SolidVert>) {
    let entry = Vec3::from_array(hit.entry_point);
    if !entry.is_finite() {
        return;
    }
    let second = hit
        .path_points
        .get(1)
        .copied()
        .map(Vec3::from_array)
        .filter(|v| v.is_finite() && v.distance_squared(entry) > 1e-4)
        .unwrap_or_else(|| entry * 0.5);
    let in_dir = (second - entry).normalize_or(Vec3::NEG_Z);

    // 1. Incoming shell streak (0.00..0.38s) flying in from 2.4 m outside armor to entry_point.
    let approach_t = (elapsed_s / 0.24).clamp(0.0, 1.0);
    let tail = entry - in_dir * (2.6 * (1.0 - approach_t * 0.65));
    let head = entry - in_dir * (2.6 * (1.0 - approach_t));
    let in_alpha = (1.0 - ((elapsed_s - 0.35) / 0.65).clamp(0.0, 1.0)) * 0.95;
    if in_alpha > 0.04 {
        push_segment_beam(verts, tail, head, 0.048, [0.45, 0.95, 1.0, in_alpha]);
        push_segment_beam(verts, tail, head, 0.022, [1.0, 1.0, 0.92, in_alpha]);
    }

    // 2. Entry starburst flash (0.14..1.4s).
    if elapsed_s >= 0.14 {
        let flash_t = ((elapsed_s - 0.14) / 0.85).clamp(0.0, 1.0);
        let f_alpha = (1.0 - flash_t * flash_t) * 0.95;
        if f_alpha > 0.04 {
            let r = 0.22 + flash_t * 0.36;
            push_starburst(verts, entry, r, [1.0, 0.72, 0.18, f_alpha]);
            push_starburst(verts, entry, r * 0.55, [1.0, 0.98, 0.82, f_alpha]);
        }
    }

    // 3. Penetration path lance (0.20..4.0s).
    if elapsed_s >= 0.20 && hit.path_points.len() >= 2 {
        let path_prog = ((elapsed_s - 0.20) / 0.38).clamp(0.0, 1.0);
        let segs = hit.path_points.len() - 1;
        for i in 0..segs {
            let a = Vec3::from_array(hit.path_points[i]);
            let b = Vec3::from_array(hit.path_points[i + 1]);
            if !a.is_finite() || !b.is_finite() {
                continue;
            }
            let s0 = i as f32 / segs as f32;
            let s1 = (i + 1) as f32 / segs as f32;
            if path_prog <= s0 {
                break;
            }
            let frac = ((path_prog - s0) / (s1 - s0).max(1e-4)).clamp(0.0, 1.0);
            let cur_b = a.lerp(b, frac);
            push_segment_beam(verts, a, cur_b, 0.044, [1.0, 0.42, 0.08, 0.92]);
            push_segment_beam(verts, a, cur_b, 0.020, [1.0, 0.92, 0.65, 0.98]);
        }
    }

    // 4. Conical spall shrapnel rays (0.28..4.0s).
    if elapsed_s >= 0.28 {
        let spall_prog = ((elapsed_s - 0.28) / 0.42).clamp(0.0, 1.0);
        for ray in hit.spall_rays.iter().take(48) {
            let o = Vec3::from_array(ray.origin);
            let e = Vec3::from_array(ray.end);
            if !o.is_finite() || !e.is_finite() {
                continue;
            }
            let cur_e = o.lerp(e, spall_prog);
            push_segment_beam(verts, o, cur_e, 0.020, [1.0, 0.64, 0.14, 0.82]);
        }
    }

    // 5. Optional APHE internal detonation burst.
    if let Some(bp) = hit.aphe_burst_point
        && elapsed_s >= 0.36
    {
        let c = Vec3::from_array(bp);
        if c.is_finite() {
            let bt = ((elapsed_s - 0.36) / 0.75).clamp(0.0, 1.0);
            let ba = (1.0 - bt * 0.65).clamp(0.15, 1.0);
            push_starburst(verts, c, 0.35 + bt * 0.45, [1.0, 0.35, 0.08, ba]);
        }
    }
}

fn vehicle_bounds_radius(spec: &VehicleSpec) -> (Vec3, f32) {
    let u = if spec.units_per_meter.is_finite() && spec.units_per_meter > 0.0 {
        spec.units_per_meter
    } else {
        16.0
    };
    let hx = (spec.mobility.hull_half_extents_u[0] / u).clamp(1.2, 4.0);
    let hy = (spec.mobility.hull_half_extents_u[1] / u).clamp(0.8, 3.0);
    let hz = (spec.mobility.hull_half_extents_u[2] / u).clamp(2.2, 6.0);
    let center = Vec3::new(0.0, hy * 1.12, 0.0);
    let radius = (hx * hx + hy * hy + hz * hz).sqrt();
    (center, radius)
}

#[allow(clippy::too_many_arguments)]
fn render_single_pip(
    ctx: &mut RenderContext,
    wgpu_dev: &wgpu::Device,
    queue: &wgpu::Queue,
    pip: &XRayPipTargets,
    geo_reg: Option<&GpuGeoRegistry>,
    spec: &VehicleSpec,
    pose_record: &ClientVehicleRecord,
    color_view: &wgpu::TextureView,
    depth_view: &wgpu::TextureView,
    u_buf: &wgpu::Buffer,
    bones_buf: &wgpu::Buffer,
    solid_vb: &wgpu::Buffer,
    clear_color: wgpu::Color,
    view_proj: Mat4,
    view: Mat4,
    tint_hull: [f32; 4],
    tint_turret: [f32; 4],
    is_hitcam: bool,
    health_map: &HashMap<&str, (f32, bool)>,
    crew_alive_mask: Option<u8>,
    ballistic_hit: Option<(&XRayHitMsg, f32)>,
) {
    let gpu_asset = geo_reg.and_then(|r| r.assets.get(&spec.id).and_then(|o| o.as_ref()));
    let (bone_mats, turret_range) = if let Some(asset) = gpu_asset {
        let mats = evaluate_bone_matrices(&asset.baked, &asset.roles, pose_record);
        let range = [
            asset.roles.turret_yaw_bone.unwrap_or(u32::MAX as usize) as u32,
            asset.roles.turret_pitch_bone.unwrap_or(u32::MAX as usize) as u32,
            asset.roles.recoil_barrel_bone.unwrap_or(u32::MAX as usize) as u32,
            u32::from(is_hitcam),
        ];
        (mats, range)
    } else {
        (
            vec![Mat4::IDENTITY; MAX_VEHICLE_BONES],
            [u32::MAX, u32::MAX, u32::MAX, u32::from(is_hitcam)],
        )
    };

    let mut flat_bones = vec![Mat4::IDENTITY.to_cols_array_2d(); MAX_VEHICLE_BONES];
    for (i, m) in bone_mats.iter().take(MAX_VEHICLE_BONES).enumerate() {
        flat_bones[i] = m.to_cols_array_2d();
    }
    queue.write_buffer(bones_buf, 0, bytemuck::cast_slice(&flat_bones));

    let uniforms = XRayUniforms {
        view_proj: view_proj.to_cols_array_2d(),
        view: view.to_cols_array_2d(),
        tint_hull,
        tint_turret,
        turret_bone_range: turret_range,
    };
    queue.write_buffer(u_buf, 0, bytemuck::bytes_of(&uniforms));

    let mut opaque_verts: Vec<SolidVert> = Vec::with_capacity(2048);
    let mut outline_verts: Vec<SolidVert> = Vec::with_capacity(512);
    let mut additive_verts: Vec<SolidVert> = Vec::with_capacity(1024);

    emit_module_boxes(
        spec,
        gpu_asset.map(|a| &a.baked),
        &bone_mats,
        health_map,
        crew_alive_mask,
        &mut opaque_verts,
        &mut outline_verts,
    );
    if let Some((hit, elapsed_s)) = ballistic_hit {
        emit_hitcam_ballistics(hit, elapsed_s, &mut additive_verts);
    }

    let opaque_n = opaque_verts.len() as u32;
    let outline_n = outline_verts.len() as u32;
    let add_n = additive_verts.len() as u32;

    let mut all_solid = Vec::with_capacity((opaque_n + outline_n + add_n) as usize);
    all_solid.extend(opaque_verts);
    all_solid.extend(outline_verts);
    all_solid.extend(additive_verts);
    if !all_solid.is_empty() {
        let cap = all_solid.len().min(MAX_SOLID_VERTS);
        queue.write_buffer(solid_vb, 0, bytemuck::cast_slice(&all_solid[..cap]));
    }

    let bg = wgpu_dev.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("sector0_xray_pip_bg"),
        layout: &pip.bgl,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: u_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: bones_buf.as_entire_binding(),
            },
        ],
    });

    let mut pass = ctx
        .command_encoder()
        .begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(if is_hitcam {
                "sector0_xray_hitcam_pip"
            } else {
                "sector0_own_tank_pip"
            }),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: color_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(clear_color),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });

    pass.set_bind_group(0, &bg, &[]);

    // Order 0: Opaque 3-point studio-lit internal modules & crewmen.
    if opaque_n > 0 {
        pass.set_pipeline(&pip.solid_opaque_pipeline);
        pass.set_vertex_buffer(0, solid_vb.slice(..));
        pass.draw(0..opaque_n, 0..1);
    }

    // Order 1: Glowing inverted-hull outline on damaged/hit modules.
    let outline_start = opaque_n;
    let outline_end = (outline_start + outline_n).min(MAX_SOLID_VERTS as u32);
    if outline_end > outline_start {
        pass.set_pipeline(&pip.solid_outline_pipeline);
        pass.set_vertex_buffer(0, solid_vb.slice(..));
        pass.draw(outline_start..outline_end, 0..1);
    }

    // Order 2: Fresnel translucent .geo.json exterior vehicle shell.
    if let Some(asset) = gpu_asset
        && asset.index_count > 0
    {
        pass.set_pipeline(&pip.shell_pipeline);
        pass.set_vertex_buffer(0, asset.vertex_buffer.slice(..));
        pass.set_index_buffer(asset.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..asset.index_count, 0, 0..1);
    }

    // Order 3: Additive 3D ballistics (hitcam penetration lance, entry burst, spall cone).
    let add_start = outline_end;
    let add_end = (add_start + add_n).min(MAX_SOLID_VERTS as u32);
    if add_end > add_start {
        pass.set_pipeline(&pip.solid_additive_pipeline);
        pass.set_vertex_buffer(0, solid_vb.slice(..));
        pass.draw(add_start..add_end, 0..1);
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn run_xray_pip_pass(
    mut commands: Commands,
    extracted: Res<ExtractedXRayPipRes>,
    geo_reg: Option<Res<GpuGeoRegistry>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    pip_opt: Option<ResMut<XRayPipTargets>>,
    mut ctx: RenderContext,
) {
    let wgpu_dev = device.wgpu_device();
    let Some(mut pip) = pip_opt else {
        commands.insert_resource(create_xray_pip_targets(wgpu_dev));
        return;
    };
    let wgpu_queue: &wgpu::Queue = &queue;

    pip.own_active = false;
    pip.hit_active = false;

    // 1. Render Own-Tank 3D Module Status Hologram (`256x256`, transparent background).
    if let (Some(rec), Some(spec)) = (&extracted.0.own_vehicle, &extracted.0.own_spec) {
        let (center, radius) = vehicle_bounds_radius(spec);
        let (hull_mc_yaw, _) = dir_to_mc_yaw_pitch(vehicle_hull_quat(rec) * Vec3::NEG_Z);
        // Rotate camera around hull by -(cam_yaw - hull_yaw) so tank nose points UP when camera aligns
        // with hull and panning right orbits the hologram in the matching compass direction.
        let rel_yaw = -(extracted.0.cam_yaw_deg - hull_mc_yaw).to_radians();
        let pitch = 43.5_f32.to_radians();
        let dist = radius * 2.55;
        let eye = center
            + Vec3::new(
                rel_yaw.sin() * pitch.cos() * dist,
                pitch.sin() * dist,
                rel_yaw.cos() * pitch.cos() * dist,
            );
        let view = Mat4::look_at_rh(eye, center, Vec3::Y);
        let proj = Mat4::perspective_rh(34.0_f32.to_radians(), 1.0, 0.2, 60.0);
        let view_proj = proj * view;

        let health_map: HashMap<&str, (f32, bool)> = rec
            .module_health
            .iter()
            .map(|e: &ModuleStatusEntry| (e.id.as_str(), (e.hp_ratio.clamp(0.0, 1.0), e.destroyed)))
            .collect();

        render_single_pip(
            &mut ctx,
            wgpu_dev,
            wgpu_queue,
            &pip,
            geo_reg.as_deref(),
            spec,
            rec,
            &pip.own_view,
            &pip.own_depth_view,
            &pip.own_u_buf,
            &pip.own_bones_buf,
            &pip.own_solid_vb,
            wgpu::Color::TRANSPARENT,
            view_proj,
            view,
            [0.24, 0.44, 0.62, 0.08],
            [0.40, 0.72, 0.96, 1.15],
            false,
            &health_map,
            Some(rec.crew_alive_mask),
            None,
        );
        pip.own_active = true;
    }

    // 2. Render 3D X-Ray Hitcam (`368x188`, dark smoked glass, struck-side camera + animated ballistics).
    if let (Some((hit, ttl)), Some(spec)) = (&extracted.0.xray_hit, &extracted.0.hit_spec) {
        let elapsed_s = (XRAY_REPLAY_DURATION_S - *ttl).clamp(0.0, XRAY_REPLAY_DURATION_S);
        let (center, radius) = vehicle_bounds_radius(spec);
        let entry = Vec3::from_array(hit.entry_point);
        // Frame camera from the struck side with slight diagonal offset & gentle cinematic sweep.
        let side_az = if entry.x.abs() + entry.z.abs() > 0.15 {
            entry.x.atan2(entry.z) + 0.48
        } else {
            0.65
        } + (elapsed_s / XRAY_REPLAY_DURATION_S - 0.5) * 0.24;
        let pitch = 18.0_f32.to_radians();
        let dist = radius * 2.25;
        let eye = center
            + Vec3::new(
                side_az.sin() * pitch.cos() * dist,
                pitch.sin() * dist,
                side_az.cos() * pitch.cos() * dist,
            );
        let view = Mat4::look_at_rh(eye, center, Vec3::Y);
        let proj = Mat4::perspective_rh(
            35.0_f32.to_radians(),
            HIT_PIP_W as f32 / HIT_PIP_H as f32,
            0.2,
            60.0,
        );
        let view_proj = proj * view;

        let mut pose_rec = ClientVehicleRecord {
            spec_id: hit.target_spec_id.clone(),
            turret_yaw_rad: hit.target_turret_yaw_rad,
            prev_turret_yaw_rad: hit.target_turret_yaw_rad,
            turret_pitch_rad: hit.target_turret_pitch_rad,
            prev_turret_pitch_rad: hit.target_turret_pitch_rad,
            state_interp_t: 1.0,
            ..ClientVehicleRecord::default()
        };
        pose_rec.sampled.valid = false;

        let health_map: HashMap<&str, (f32, bool)> = hit
            .module_deltas
            .iter()
            .map(|d: &ModuleDamageDelta| {
                let ratio = if d.max_hp > 0.01 {
                    (d.new_hp / d.max_hp).clamp(0.0, 1.0)
                } else if d.destroyed {
                    0.0
                } else {
                    1.0
                };
                (d.id.as_str(), (ratio, d.destroyed))
            })
            .collect();

        render_single_pip(
            &mut ctx,
            wgpu_dev,
            wgpu_queue,
            &pip,
            geo_reg.as_deref(),
            spec,
            &pose_rec,
            &pip.hit_view,
            &pip.hit_depth_view,
            &pip.hit_u_buf,
            &pip.hit_bones_buf,
            &pip.hit_solid_vb,
            wgpu::Color {
                r: 0.012,
                g: 0.018,
                b: 0.026,
                a: 0.90,
            },
            view_proj,
            view,
            [0.26, 0.42, 0.56, 0.07],
            [0.34, 0.58, 0.78, 1.05],
            true,
            &health_map,
            None,
            Some((hit, elapsed_s)),
        );
        pip.hit_active = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sector0_protocol::messages::{ImpactKind, SpallRay};

    #[test]
    fn hitcam_ballistics_builds_finite_geometry_across_replay_timeline() {
        let hit = XRayHitMsg {
            target_vehicle_id: 2,
            target_spec_id: "m1a2_sepv3_abrams".to_owned(),
            shell_id: "m829a4".to_owned(),
            impact_kind: ImpactKind::Penetration,
            target_turret_yaw_rad: 0.3,
            target_turret_pitch_rad: 0.05,
            entry_point: [0.0, 1.4, -2.5],
            path_points: vec![[0.0, 1.4, -2.5], [0.0, 1.3, 0.4]],
            spall_rays: vec![
                SpallRay {
                    origin: [0.0, 1.4, -2.2],
                    end: [0.4, 1.2, -0.5],
                },
                SpallRay {
                    origin: [0.0, 1.4, -2.2],
                    end: [-0.35, 1.5, -0.4],
                },
            ],
            module_deltas: vec![ModuleDamageDelta {
                id: "breech".to_owned(),
                new_hp: 0.0,
                max_hp: 100.0,
                destroyed: true,
            }],
            effective_armor_mm: 480.0,
            penetration_mm: 720.0,
            target_knocked_out: false,
            aphe_burst_point: None,
            overpressure_kill: false,
        };
        for t in [0.05_f32, 0.25, 0.65, 2.0] {
            let mut verts = Vec::new();
            emit_hitcam_ballistics(&hit, t, &mut verts);
            assert!(!verts.is_empty());
            assert!(verts.iter().all(|v| v.pos.iter().all(|x| x.is_finite())));
        }
    }
}
