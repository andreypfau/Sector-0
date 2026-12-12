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

use crate::geo_mesh::{BakedGeoMesh, GeoVertex, bake_geo_model};
use crate::infantry::anim::{
    MAX_WEAPON_BONES, WeaponAnimSet, evaluate_weapon_bones, load_weapon_animation_set,
};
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
const ARM_MAX_VERTS: usize = 256;
const ARM_MAX_INDICES: usize = 384;
const FLASH_MAX_VERTS: usize = 16;
const FLASH_MAX_INDICES: usize = 24;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ViewmodelUniforms {
    clip_from_model: [[f32; 4]; 4],
    normal_from_model: [[f32; 4]; 4],
    sun_dir_light: [f32; 4],
    tint_emissive: [f32; 4],
    flags: [f32; 4],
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
    baked: Option<BakedGeoMesh>,
    anims: WeaponAnimSet,
}

#[derive(Resource)]
struct ViewmodelGpuState {
    hdr_pipe: wgpu::RenderPipeline,
    flash_hdr_pipe: wgpu::RenderPipeline,
    off_pipe: Option<(
        wgpu::TextureFormat,
        wgpu::RenderPipeline,
        wgpu::RenderPipeline,
    )>,
    shader: wgpu::ShaderModule,
    u_bgl: wgpu::BindGroupLayout,
    tex_bgl: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    u_buf: wgpu::Buffer,
    bones_buf: wgpu::Buffer,
    depth_tex: wgpu::Texture,
    depth_view: wgpu::TextureView,
    depth_size: UVec2,
    meshes: HashMap<String, Option<BakedGpuMesh>>,
    arms_vb: wgpu::Buffer,
    arms_ib: wgpu::Buffer,
    arms_tex_bg: wgpu::BindGroup,
    flash_vb: wgpu::Buffer,
    flash_ib: wgpu::Buffer,
    flash_tex_bg: wgpu::BindGroup,
    flash_loaded_from_disk: bool,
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

/// Emits a continuous 3-ring lofted tactical arm (`shoulder -> elbow -> wrist`) matching Java
/// `FirstPersonArmRenderer.java`: Classic 4x4 px thickness (`0.155 m` hip / `0.130 m` ADS),
/// forearm wrist roll, seamless elbow bend, combat sleeve + cuff + dark tactical glove UVs.
#[allow(clippy::too_many_arguments)]
fn emit_connected_limb(
    verts: &mut Vec<GeoVertex>,
    idxs: &mut Vec<u32>,
    shoulder: Vec3,
    elbow: Vec3,
    wrist: Vec3,
    half_w: f32,
    wrist_roll_rad: f32,
) {
    let dir0 = (elbow - shoulder).normalize_or(Vec3::NEG_Z);
    let dir1 = (wrist - elbow).normalize_or(dir0);
    let elbow_dir = (dir0 + dir1).normalize_or(dir1);

    let frame = |fwd: Vec3, roll: f32| -> (Vec3, Vec3) {
        let up_ref = if fwd.y.abs() > 0.92 { Vec3::X } else { Vec3::Y };
        let r0 = fwd.cross(up_ref).normalize_or(Vec3::X);
        let u0 = r0.cross(fwd).normalize_or(Vec3::Y);
        let q = Quat::from_axis_angle(fwd, roll);
        (q * r0, q * u0)
    };

    let (r0, u0) = frame(dir0, wrist_roll_rad * 0.25);
    let (r1, u1) = frame(elbow_dir, wrist_roll_rad * 0.65);
    let (r2, u2) = frame(dir1, wrist_roll_rad);
    // Extend gloved fist slightly past wrist pivot so fingers wrap cleanly around grip/handguard.
    let fist_tip = wrist + dir1 * (half_w * 0.85);

    let ring_pts = |center: Vec3, r: Vec3, u: Vec3, hw: f32, hh: f32| -> [Vec3; 4] {
        [
            center - r * hw - u * hh, // bottom-left
            center + r * hw - u * hh, // bottom-right
            center + r * hw + u * hh, // top-right
            center - r * hw + u * hh, // top-left
        ]
    };

    let rings: [([Vec3; 4], f32); 4] = [
        (
            ring_pts(shoulder, r0, u0, half_w * 1.04, half_w * 1.04),
            0.0,
        ),
        (ring_pts(elbow, r1, u1, half_w * 0.96, half_w * 0.96), 0.48),
        (ring_pts(wrist, r2, u2, half_w * 0.86, half_w * 0.84), 0.82),
        (
            ring_pts(fist_tip, r2, u2, half_w * 0.78, half_w * 0.74),
            1.0,
        ),
    ];

    // Emit 4 crisp flat-shaded sides per segment (matching Minecraft Classic boxy arm aesthetic).
    for seg in 0..3 {
        let (p_a, va) = rings[seg];
        let (p_b, vb) = rings[seg + 1];
        for side in 0..4 {
            let next = (side + 1) % 4;
            let a0 = p_a[side];
            let a1 = p_a[next];
            let b1 = p_b[next];
            let b0 = p_b[side];
            // Outward normal for CCW winding [a0, b0, b1, a1]:
            let n = (b0 - a0).cross(b1 - a0).normalize_or(Vec3::Y);
            let u0_s = side as f32 * 0.25;
            let u1_s = (side + 1) as f32 * 0.25;
            let base = verts.len() as u32;
            let quad = [
                (a0, [u0_s, va]),
                (b0, [u0_s, vb]),
                (b1, [u1_s, vb]),
                (a1, [u1_s, va]),
            ];
            for (pt, uv) in quad {
                verts.push(GeoVertex {
                    pos: pt.to_array(),
                    normal: n.to_array(),
                    uv,
                    bone_idx: 0,
                    deco_bit: -1,
                    heat: 0.72,
                    _pad: 0.0,
                });
            }
            idxs.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        }
    }
    // Cap gloved fist end so front of hand never shows hollow inside.
    let (cap, vc) = rings[3];
    let cap_n = dir1;
    let base = verts.len() as u32;
    for (pt, uv) in [
        (cap[0], [0.2, vc]),
        (cap[1], [0.8, vc]),
        (cap[2], [0.8, 0.95]),
        (cap[3], [0.2, 0.95]),
    ] {
        verts.push(GeoVertex {
            pos: pt.to_array(),
            normal: cap_n.to_array(),
            uv,
            bone_idx: 0,
            deco_bit: -1,
            heat: 0.72,
            _pad: 0.0,
        });
    }
    idxs.extend_from_slice(&[base, base + 3, base + 2, base, base + 2, base + 1]);
}

/// Builds 2 expanding view-aligned pixel-art muzzle flash quads from a 2x2 sprite atlas.
fn emit_muzzle_flash_quads(
    verts: &mut Vec<GeoVertex>,
    idxs: &mut Vec<u32>,
    center: Vec3,
    size_outer: f32,
    variant: u32,
) {
    let to_cam = (-center).normalize_or(Vec3::Z);
    let up_ref = if to_cam.y.abs() > 0.92 {
        Vec3::X
    } else {
        Vec3::Y
    };
    let right = up_ref.cross(to_cam).normalize_or(Vec3::X);
    let up = to_cam.cross(right).normalize_or(Vec3::Y);

    let emit_quad = |verts: &mut Vec<GeoVertex>,
                     idxs: &mut Vec<u32>,
                     r_axis: Vec3,
                     u_axis: Vec3,
                     half: f32,
                     cell: u32| {
        let cx = (cell % 2) as f32 * 0.5;
        let cy = ((cell / 2) % 2) as f32 * 0.5;
        let pts = [
            (center - r_axis * half - u_axis * half, [cx, cy + 0.5]),
            (center + r_axis * half - u_axis * half, [cx + 0.5, cy + 0.5]),
            (center + r_axis * half + u_axis * half, [cx + 0.5, cy]),
            (center - r_axis * half + u_axis * half, [cx, cy]),
        ];
        let base = verts.len() as u32;
        for (p, uv) in pts {
            verts.push(GeoVertex {
                pos: p.to_array(),
                normal: to_cam.to_array(),
                uv,
                bone_idx: 0,
                deco_bit: -1,
                heat: 1.0,
                _pad: 0.0,
            });
        }
        idxs.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    };

    // Quad 1: outer amber muzzle star.
    emit_quad(verts, idxs, right, up, size_outer, variant % 4);
    // Quad 2: rotated +90 deg inner bright core.
    emit_quad(
        verts,
        idxs,
        up,
        -right,
        size_outer * 0.68,
        (variant + 1) % 4,
    );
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

#[allow(clippy::too_many_arguments)]
fn create_texture_bind_group(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    tex_bgl: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    rgba: &[u8],
    tw: u32,
    th: u32,
    label: &str,
) -> wgpu::BindGroup {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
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
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(label),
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
    })
}

/// Procedural 32x64 combat sleeve + Velcro wrist cuff + dark charcoal tactical glove texture.
fn build_tactical_arm_texture() -> (Vec<u8>, u32, u32) {
    let (w, h) = (32u32, 64u32);
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        let v = y as f32 / (h - 1) as f32;
        for x in 0..w {
            let hash = ((x.wrapping_mul(73) ^ y.wrapping_mul(151)) & 15) as i32;
            let px: [u8; 4] = if v < 0.70 {
                // EMR / ranger-olive military combat uniform camo sleeve.
                let base = match hash % 5 {
                    0 => [66, 76, 54],
                    1 => [54, 64, 46],
                    2 => [78, 86, 62],
                    3 => [48, 56, 40],
                    _ => [60, 70, 50],
                };
                let fold = if (y % 8) == 0 { -6 } else { 0 };
                [
                    (base[0] + fold).clamp(20, 220) as u8,
                    (base[1] + fold).clamp(20, 220) as u8,
                    (base[2] + fold).clamp(20, 220) as u8,
                    255,
                ]
            } else if v < 0.77 {
                // Dark reinforced wrist cuff / watch strap band.
                [34, 37, 33, 255]
            } else {
                // Dark charcoal/tan tactical Mechanix glove + knuckle armor strip.
                let knuckle = v > 0.87 && v < 0.93 && (x % 8) < 6;
                if knuckle {
                    [56, 54, 48, 255]
                } else {
                    let g = (40 + (hash % 3) * 4) as u8;
                    [g + 2, g + 1, g, 255]
                }
            };
            out.extend_from_slice(&px);
        }
    }
    (out, w, h)
}

/// Procedural fallback 64x64 2x2 pixel-art muzzle flash atlas if disk PNG is missing.
fn build_fallback_flash_atlas() -> (Vec<u8>, u32, u32) {
    let (w, h) = (64u32, 64u32);
    let mut out = vec![0u8; (w * h * 4) as usize];
    for cell in 0..4u32 {
        let ox = (cell % 2) * 32;
        let oy = (cell / 2) * 32;
        let rot = cell as f32 * 0.42;
        for ly in 0..32u32 {
            for lx in 0..32u32 {
                let px = (lx as f32 + 0.5) / 16.0 - 1.0;
                let py = (ly as f32 + 0.5) / 16.0 - 1.0;
                let d = px.hypot(py);
                let ang = py.atan2(px) + rot;
                let spikes = 0.55 + 0.45 * (ang * 4.0).cos().abs().powf(2.2);
                let val = ((1.0 - d / spikes).max(0.0)).powf(1.3);
                if val > 0.05 {
                    let idx = (((oy + ly) * w + (ox + lx)) * 4) as usize;
                    out[idx] = 255;
                    out[idx + 1] = (180.0 + 75.0 * val).min(255.0) as u8;
                    out[idx + 2] = (70.0 + 185.0 * val * val).min(255.0) as u8;
                    out[idx + 3] = (val * 255.0).min(255.0) as u8;
                }
            }
        }
    }
    (out, w, h)
}

fn load_muzzle_flash_atlas(assets_root: &Path) -> Option<(Vec<u8>, u32, u32)> {
    let candidates = [
        assets_root.join("vfx").join("muzzle_flash_pixel_atlas.png"),
        assets_root
            .join("..")
            .join("client")
            .join("src")
            .join("main")
            .join("resources")
            .join("assets")
            .join("sector0")
            .join("textures")
            .join("vfx")
            .join("muzzle_flash_pixel_atlas.png"),
    ];
    for path in candidates {
        if let Ok(img) = image::open(&path) {
            let rgba = img.to_rgba8();
            let (w, h) = rgba.dimensions();
            return Some((rgba.into_raw(), w, h));
        }
    }
    None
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
    baked: Option<BakedGeoMesh>,
    anims: WeaponAnimSet,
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
    let tex_bg = create_texture_bind_group(
        device,
        queue,
        tex_bgl,
        sampler,
        rgba,
        tw,
        th,
        "sector0_viewmodel_tex",
    );
    BakedGpuMesh {
        vb,
        ib,
        index_count: idxs.len() as u32,
        tex_bg,
        baked,
        anims,
    }
}

#[allow(clippy::too_many_arguments)]
fn load_weapon_or_attach_mesh(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    tex_bgl: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    assets_root: &Path,
    rel_dir: &str,
    id: &str,
    is_weapon: bool,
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
        None => (vec![74, 78, 76, 255], 1, 1),
    };
    let anims = if is_weapon {
        load_weapon_animation_set(assets_root, id)
    } else {
        WeaponAnimSet::default()
    };
    let verts = baked.vertices.clone();
    let idxs = baked.indices.clone();
    Some(upload_geo_mesh_gpu(
        device,
        queue,
        tex_bgl,
        sampler,
        &verts,
        &idxs,
        &rgba,
        tw,
        th,
        Some(baked),
        anims,
    ))
}

fn create_viewmodel_pipelines(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    u_bgl: &wgpu::BindGroupLayout,
    tex_bgl: &wgpu::BindGroupLayout,
    format: wgpu::TextureFormat,
) -> (wgpu::RenderPipeline, wgpu::RenderPipeline) {
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("sector0_viewmodel_layout"),
        bind_group_layouts: &[Some(u_bgl), Some(tex_bgl)],
        immediate_size: 0,
    });
    let opaque = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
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
            cull_mode: Some(wgpu::Face::Back),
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
    });
    let flash = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("sector0_viewmodel_flash_pipeline"),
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
            depth_write_enabled: Some(false),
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
                blend: Some(wgpu::BlendState {
                    color: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::SrcAlpha,
                        dst_factor: wgpu::BlendFactor::One,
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
    (opaque, flash)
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
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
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
    let (hdr_pipe, flash_hdr_pipe) = create_viewmodel_pipelines(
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
    let bones_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_viewmodel_bones"),
        size: (MAX_WEAPON_BONES * std::mem::size_of::<[[f32; 4]; 4]>()) as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let (depth_tex, depth_view) = create_depth_target(device, size);

    let (arm_rgba, aw, ah) = build_tactical_arm_texture();
    let arms_tex_bg = create_texture_bind_group(
        device,
        queue,
        &tex_bgl,
        &sampler,
        &arm_rgba,
        aw,
        ah,
        "sector0_viewmodel_arm_tex",
    );
    let arms_vb = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_viewmodel_arms_vb"),
        size: (ARM_MAX_VERTS * std::mem::size_of::<GeoVertex>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let arms_ib = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_viewmodel_arms_ib"),
        size: (ARM_MAX_INDICES * std::mem::size_of::<u32>()) as u64,
        usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    let (flash_rgba, fw, fh) = build_fallback_flash_atlas();
    let flash_tex_bg = create_texture_bind_group(
        device,
        queue,
        &tex_bgl,
        &sampler,
        &flash_rgba,
        fw,
        fh,
        "sector0_viewmodel_flash_tex",
    );
    let flash_vb = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_viewmodel_flash_vb"),
        size: (FLASH_MAX_VERTS * std::mem::size_of::<GeoVertex>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let flash_ib = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_viewmodel_flash_ib"),
        size: (FLASH_MAX_INDICES * std::mem::size_of::<u32>()) as u64,
        usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    ViewmodelGpuState {
        hdr_pipe,
        flash_hdr_pipe,
        off_pipe: None,
        shader,
        u_bgl,
        tex_bgl,
        sampler,
        u_buf,
        bones_buf,
        depth_tex,
        depth_view,
        depth_size: size.max(UVec2::ONE),
        meshes: HashMap::new(),
        arms_vb,
        arms_ib,
        arms_tex_bg,
        flash_vb,
        flash_ib,
        flash_tex_bg,
        flash_loaded_from_disk: false,
    }
}

fn bone_world_pos(
    baked: &BakedGeoMesh,
    bone_mats: &[Mat4; MAX_WEAPON_BONES],
    name: &str,
) -> Option<Vec3> {
    let idx = baked.bone_by_name.get(name).copied()?;
    let bone = baked.bones.get(idx)?;
    Some(bone_mats[idx.min(MAX_WEAPON_BONES - 1)].transform_point3(bone.pivot_m))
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
    if !gpu.flash_loaded_from_disk {
        gpu.flash_loaded_from_disk = true;
        if let Some((rgba, fw, fh)) = load_muzzle_flash_atlas(&extracted.0.assets_root) {
            gpu.flash_tex_bg = create_texture_bind_group(
                wgpu_dev,
                wgpu_queue,
                &gpu.tex_bgl,
                &gpu.sampler,
                &rgba,
                fw,
                fh,
                "sector0_viewmodel_flash_atlas_png",
            );
        }
    }

    if !use_hdr {
        let fmt = target.main_texture_format();
        if gpu.off_pipe.as_ref().is_none_or(|(f, _, _)| *f != fmt) {
            let (p, fp) =
                create_viewmodel_pipelines(wgpu_dev, &gpu.shader, &gpu.u_bgl, &gpu.tex_bgl, fmt);
            gpu.off_pipe = Some((fmt, p, fp));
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
            true,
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
                false,
            );
            gpu.meshes.insert(akey, loaded);
        }
    }

    // Evaluate 48-bone Bedrock animation palette for the active firearm.
    let bone_mats: [Mat4; MAX_WEAPON_BONES] = if let Some(Some(wmesh)) = gpu.meshes.get(&wkey)
        && let Some(ref baked) = wmesh.baked
    {
        evaluate_weapon_bones(baked, &wmesh.anims, extracted.0.pose.anim)
    } else {
        [Mat4::IDENTITY; MAX_WEAPON_BONES]
    };
    let flat_bones: [[[f32; 4]; 4]; MAX_WEAPON_BONES] = bone_mats.map(|m| m.to_cols_array_2d());
    wgpu_queue.write_buffer(&gpu.bones_buf, 0, bytemuck::cast_slice(&flat_bones));

    // Java FirstPersonArmRenderer uses 70.0 deg vertical hand FOV.
    let aspect = size.x as f32 / size.y as f32;
    let proj = reverse_z_perspective_rh(70.0_f32.to_radians(), aspect, 0.03);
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

    // Each draw entry: (key, model_mat, tint_emissive, flags)
    let mut draw_list: Vec<(String, Mat4, [f32; 4], [f32; 4])> =
        Vec::with_capacity(MAX_VIEWMODEL_DRAWS);
    draw_list.push((
        wkey.clone(),
        weapon_model,
        [1.0, 1.0, 1.0, 0.0],
        [1.0, 0.0, 0.0, 0.0],
    ));

    let weapon_baked = gpu
        .meshes
        .get(&wkey)
        .and_then(|o| o.as_ref())
        .and_then(|m| m.baked.as_ref());

    let mut arms_index_count = 0u32;
    let mut flash_index_count = 0u32;
    let mut flash_slot: Option<usize> = None;

    if let Some(ref rs) = extracted.0.render_spec {
        let upm = rs.units_per_meter.max(1.0);
        let slot_defs: [(&str, [f32; 3]); 5] = [
            ("slot_optic", rs.anchors.slot_optic),
            ("slot_muzzle", rs.anchors.slot_muzzle),
            ("slot_underbarrel", rs.anchors.slot_underbarrel),
            ("slot_tactical_side", rs.anchors.slot_tactical_side),
            ("slot_mag", rs.anchors.slot_mag),
        ];
        for (att_id, (bone_name, anchor_u)) in extracted.0.attachments.iter().zip(slot_defs) {
            if att_id.is_empty() {
                continue;
            }
            let local_m = Vec3::new(-anchor_u[0] / upm, anchor_u[1] / upm, anchor_u[2] / upm);
            let slot_mat = if let Some(baked) = weapon_baked
                && let Some(&bidx) = baked.bone_by_name.get(bone_name)
                && let Some(bone) = baked.bones.get(bidx)
            {
                bone_mats[bidx.min(MAX_WEAPON_BONES - 1)] * Mat4::from_translation(bone.pivot_m)
            } else {
                Mat4::from_translation(local_m)
            };
            let m = weapon_model * slot_mat;
            draw_list.push((
                format!("attach:{att_id}"),
                m,
                [1.0, 1.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 0.0],
            ));
        }

        // Continuous 3-ring skinned tactical arms matching Java FirstPersonArmRenderer proportions & grip.
        let r_base_local = weapon_baked
            .and_then(|b| bone_world_pos(b, &bone_mats, "hand_right_ik"))
            .unwrap_or(Vec3::new(
                -rs.anchors.hand_right_ik[0] / upm,
                rs.anchors.hand_right_ik[1] / upm,
                rs.anchors.hand_right_ik[2] / upm,
            ));
        let mut l_base_local = weapon_baked
            .and_then(|b| bone_world_pos(b, &bone_mats, "hand_left_ik"))
            .unwrap_or(Vec3::new(
                -rs.anchors.hand_left_ik[0] / upm,
                rs.anchors.hand_left_ik[1] / upm,
                rs.anchors.hand_left_ik[2] / upm,
            ));

        // During reload, drive left hand to follow animated magazine (and charging handle on dry reload!).
        if pose.reload_progress_01 > 0.02
            && let Some(baked) = weapon_baked
        {
            let rp = pose.reload_progress_01;
            if rp < 0.72
                && let Some(mag_p) = bone_world_pos(baked, &bone_mats, "slot_mag")
            {
                let w = ((rp / 0.12).min(1.0) * ((0.72 - rp) / 0.10).min(1.0)).clamp(0.0, 1.0);
                l_base_local = l_base_local.lerp(mag_p + Vec3::new(-0.02, -0.055, 0.015), w);
            } else if pose.reload_is_empty
                && (0.72..=0.96).contains(&rp)
                && let Some(ch_p) = bone_world_pos(baked, &bone_mats, "charging_handle")
            {
                let w =
                    (((rp - 0.72) / 0.08).min(1.0) * ((0.96 - rp) / 0.08).min(1.0)).clamp(0.0, 1.0);
                l_base_local = l_base_local.lerp(ch_p + Vec3::new(0.01, -0.015, 0.015), w);
            }
        }

        let ads = pose.ads_t;
        // Exact Java weapon-space grip offsets so left hand cradles under handguard (zero clipping!).
        let r_hand = weapon_model.transform_point3(r_base_local + Vec3::new(0.004, -0.012, 0.008));
        let l_hand = weapon_model
            .transform_point3(l_base_local + Vec3::new(-0.034, -0.044 - 0.003 * ads, 0.010));

        let recoil_push = Vec3::new(0.0, 0.0, pose.recoil_z_m * 0.55);
        let r_shoulder =
            Vec3::new(0.27, -0.35, 0.06).lerp(Vec3::new(0.20, -0.32, 0.02), ads) + recoil_push;
        let l_shoulder =
            Vec3::new(-0.27, -0.36, 0.02).lerp(Vec3::new(-0.19, -0.33, -0.04), ads) + recoil_push;

        let arm_scale = 0.62 * (1.0 - ads) + 0.52 * ads;
        let half_w = 0.125 * arm_scale; // 0.155 m hip / 0.130 m ADS full thickness!
        let r_seg = (0.375 * arm_scale).max(r_shoulder.distance(r_hand) * 0.54);
        let l_seg = (0.375 * arm_scale).max(l_shoulder.distance(l_hand) * 0.54);

        // Weapon-space +Z REARWARD elbow poles (fixing inverted forward poles).
        let r_pole = r_shoulder + weapon_rot * Vec3::new(0.24, -0.34, 0.38);
        let l_pole = l_shoulder + weapon_rot * Vec3::new(-0.24, -0.38, 0.36);
        let r_elbow = solve_two_bone_ik(r_shoulder, r_hand, r_pole, r_seg, r_seg);
        let l_elbow = solve_two_bone_ik(l_shoulder, l_hand, l_pole, l_seg, l_seg);

        let mut arm_verts = Vec::with_capacity(128);
        let mut arm_idxs = Vec::with_capacity(256);
        emit_connected_limb(
            &mut arm_verts,
            &mut arm_idxs,
            r_shoulder,
            r_elbow,
            r_hand,
            half_w,
            (-16.0_f32).to_radians(),
        );
        emit_connected_limb(
            &mut arm_verts,
            &mut arm_idxs,
            l_shoulder,
            l_elbow,
            l_hand,
            half_w,
            (38.0_f32).to_radians(),
        );
        if !arm_verts.is_empty()
            && arm_verts.len() <= ARM_MAX_VERTS
            && arm_idxs.len() <= ARM_MAX_INDICES
        {
            wgpu_queue.write_buffer(&gpu.arms_vb, 0, bytemuck::cast_slice(&arm_verts));
            wgpu_queue.write_buffer(&gpu.arms_ib, 0, bytemuck::cast_slice(&arm_idxs));
            arms_index_count = arm_idxs.len() as u32;
            draw_list.push((
                "__arms".to_owned(),
                Mat4::IDENTITY,
                [1.0, 1.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 0.0],
            ));
        }

        // Authentic 2-quad pixel-art muzzle flash at live muzzle tip!
        if pose.muzzle_flash_01 > 0.02 {
            let mut muzzle_local = weapon_baked
                .and_then(|b| bone_world_pos(b, &bone_mats, "muzzle_point"))
                .unwrap_or(Vec3::new(
                    -rs.anchors.muzzle_point[0] / upm,
                    rs.anchors.muzzle_point[1] / upm,
                    rs.anchors.muzzle_point[2] / upm,
                ));
            // Extend muzzle tip forward if a muzzle brake/suppressor attachment is mounted.
            if !extracted.0.attachments[1].is_empty() {
                let extra = if extracted.0.attachments[1].contains("supp") {
                    0.18
                } else {
                    0.09
                };
                muzzle_local.z -= extra;
            }
            let muzzle_view = weapon_model.transform_point3(muzzle_local);
            let expand = 1.0 - pose.muzzle_flash_01;
            let suppressed = extracted.0.attachments[1].contains("supp");
            let outer_half = if suppressed {
                0.055 + 0.04 * expand
            } else {
                0.115 + 0.095 * expand
            };
            let mut f_verts = Vec::with_capacity(8);
            let mut f_idxs = Vec::with_capacity(12);
            emit_muzzle_flash_quads(
                &mut f_verts,
                &mut f_idxs,
                muzzle_view,
                outer_half,
                pose.flash_variant,
            );
            if !f_verts.is_empty()
                && f_verts.len() <= FLASH_MAX_VERTS
                && f_idxs.len() <= FLASH_MAX_INDICES
            {
                wgpu_queue.write_buffer(&gpu.flash_vb, 0, bytemuck::cast_slice(&f_verts));
                wgpu_queue.write_buffer(&gpu.flash_ib, 0, bytemuck::cast_slice(&f_idxs));
                flash_index_count = f_idxs.len() as u32;
                flash_slot = Some(draw_list.len());
                let alpha = pose.muzzle_flash_01.powf(0.65);
                draw_list.push((
                    "__flash".to_owned(),
                    Mat4::IDENTITY,
                    [1.0, 0.84, 0.56, if suppressed { 2.8 } else { 5.4 }],
                    [0.0, 1.0, alpha, 0.0],
                ));
            }
        }
    }

    draw_list.truncate(MAX_VIEWMODEL_DRAWS);
    for (slot, (_, model_mat, tint, flags)) in draw_list.iter().enumerate() {
        let clip_from_model = proj * *model_mat;
        let normal_mat = Mat4::from_mat3(glam::Mat3::from_mat4(*model_mat).inverse().transpose());
        let u = ViewmodelUniforms {
            clip_from_model: clip_from_model.to_cols_array_2d(),
            normal_from_model: normal_mat.to_cols_array_2d(),
            sun_dir_light: [0.35, 0.85, 0.40, 0.92],
            tint_emissive: *tint,
            flags: *flags,
        };
        wgpu_queue.write_buffer(&gpu.u_buf, (slot * 256) as u64, bytemuck::bytes_of(&u));
    }

    let u_bg =
        wgpu_dev.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sector0_viewmodel_u_bg"),
            layout: &gpu.u_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &gpu.u_buf,
                        offset: 0,
                        size: std::num::NonZeroU64::new(
                            std::mem::size_of::<ViewmodelUniforms>() as u64
                        ),
                    }),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: gpu.bones_buf.as_entire_binding(),
                },
            ],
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

    let (opaque_pipe, flash_pipe) = if use_hdr {
        (&gpu.hdr_pipe, &gpu.flash_hdr_pipe)
    } else if let Some((_, ref p, ref fp)) = gpu.off_pipe {
        (p, fp)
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

    // 1. Opaque pass: skinned weapon, attachments, continuous 3-ring tactical arms.
    pass.set_pipeline(opaque_pipe);
    for (slot, (key, _, _, _)) in draw_list.iter().enumerate() {
        if key == "__flash" {
            continue;
        }
        if key == "__arms" {
            if arms_index_count > 0 {
                pass.set_bind_group(0, &u_bg, &[(slot * 256) as u32]);
                pass.set_bind_group(1, &gpu.arms_tex_bg, &[]);
                pass.set_vertex_buffer(0, gpu.arms_vb.slice(..));
                pass.set_index_buffer(gpu.arms_ib.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..arms_index_count, 0, 0..1);
            }
            continue;
        }
        let Some(mesh) = gpu.meshes.get(key).and_then(|o| o.as_ref()) else {
            continue;
        };
        pass.set_bind_group(0, &u_bg, &[(slot * 256) as u32]);
        pass.set_bind_group(1, &mesh.tex_bg, &[]);
        pass.set_vertex_buffer(0, mesh.vb.slice(..));
        pass.set_index_buffer(mesh.ib.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..mesh.index_count, 0, 0..1);
    }

    // 2. Additive translucent pass: 2-quad pixel-art muzzle flash at muzzle tip.
    if let Some(fslot) = flash_slot
        && flash_index_count > 0
    {
        pass.set_pipeline(flash_pipe);
        pass.set_bind_group(0, &u_bg, &[(fslot * 256) as u32]);
        pass.set_bind_group(1, &gpu.flash_tex_bg, &[]);
        pass.set_vertex_buffer(0, gpu.flash_vb.slice(..));
        pass.set_index_buffer(gpu.flash_ib.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..flash_index_count, 0, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_bone_ik_preserves_segment_lengths() {
        let shoulder = Vec3::new(0.28, -0.34, 0.04);
        let hand = Vec3::new(0.18, -0.22, -0.36);
        let elbow = solve_two_bone_ik(
            shoulder,
            hand,
            shoulder + Vec3::new(0.2, -0.4, 0.35),
            0.30,
            0.29,
        );
        assert!((elbow.distance(shoulder) - 0.30).abs() < 0.01);
        assert!((elbow.distance(hand) - 0.29).abs() < 0.01);
    }

    #[test]
    fn reverse_z_perspective_maps_near_to_one_and_far_toward_zero() {
        let proj = reverse_z_perspective_rh(70.0_f32.to_radians(), 16.0 / 9.0, 0.03);
        let near_p = proj * glam::Vec4::new(0.0, 0.0, -0.03, 1.0);
        let far_p = proj * glam::Vec4::new(0.0, 0.0, -10.0, 1.0);
        assert!((near_p.z / near_p.w - 1.0).abs() < 1e-4);
        assert!(far_p.z / far_p.w > 0.0 && far_p.z / far_p.w < 0.01);
    }

    #[test]
    fn skinned_limb_emits_finite_ccw_geometry_and_flash_emits_two_quads() {
        let mut verts = Vec::new();
        let mut idxs = Vec::new();
        emit_connected_limb(
            &mut verts,
            &mut idxs,
            Vec3::new(0.27, -0.35, 0.06),
            Vec3::new(0.29, -0.44, -0.14),
            Vec3::new(0.16, -0.22, -0.36),
            0.0775,
            -0.28,
        );
        assert!(!verts.is_empty());
        assert_eq!(idxs.len() % 3, 0);
        assert!(verts.iter().all(|v| v.pos.iter().all(|x| x.is_finite())));

        let mut fv = Vec::new();
        let mut fi = Vec::new();
        emit_muzzle_flash_quads(&mut fv, &mut fi, Vec3::new(0.1, -0.1, -0.8), 0.14, 2);
        assert_eq!(fv.len(), 8);
        assert_eq!(fi.len(), 12);
    }
}
