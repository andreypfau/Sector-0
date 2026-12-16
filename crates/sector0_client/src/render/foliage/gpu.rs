use super::{Card, Extracted, HEADER, MAX_CARDS, RADIUS_XZ, RADIUS_Y, SECTION_WORDS};
use bevy::core_pipeline::core_3d::CORE_3D_DEPTH_FORMAT;
use bevy::prelude::*;
use bevy::render::render_resource::PipelineCache as BevyPipelines;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::view::ViewDepthStencilTexture;
use bytemuck::{Pod, Zeroable};
use mcrs_minecraft_render::{
    DEPTH_COMPARE, DeferredFrame, FrameView, GBUFFER_ENCODE_WGSL, GBUFFER_FORMATS,
};
use wgpu::*;

use super::super::shadow_pass::MAX_SHADOW_TILES;
use super::stems::{Native, Stream, active_range};
use mcrs_minecraft_render::Terrain;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Scene {
    clip: [[f32; 4]; 4],
    inverse: [[f32; 4]; 4],
    eye_time: [f32; 4],
    origin: [i32; 4],
    grid: [i32; 4],
    wind: [f32; 4],
}

const STRIDE: u32 = size_of::<Scene>().div_ceil(256) as u32 * 256;

#[derive(Resource)]
pub(in crate::render) struct FoliageGpu {
    global: BindGroupLayout,
    native: Option<Native>,
    detail: RenderPipeline,
    shadow: RenderPipeline,
    tint: RenderPipeline,
    tint_layout: BindGroupLayout,
    uniforms: Buffer,
    shared: BindGroup,
    cards: Buffer,
    mask: Buffer,
    scene: Scene,
    revision: u64,
    count: u32,
    active: bool,
    tint_active: bool,
    static_preview: bool,
}

pub(super) fn shader_source() -> String {
    [
        GBUFFER_ENCODE_WGSL,
        "\n",
        include_str!("../../shaders/foliage_wind.wgsl"),
        include_str!("../../shaders/foliage.wgsl"),
    ]
    .concat()
}

impl FoliageGpu {
    fn new(device: &Device) -> Self {
        let shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("foliage"),
            source: ShaderSource::Wgsl(shader_source().into()),
        });
        let buffer = |label, size, usage| {
            device.create_buffer(&BufferDescriptor {
                label: Some(label),
                size,
                usage: usage | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let cards = buffer(
            "foliage cards",
            (MAX_CARDS * size_of::<Card>()) as u64,
            BufferUsages::VERTEX,
        );
        let mask = buffer(
            "foliage mask",
            (HEADER * (1 + SECTION_WORDS) * 4) as u64,
            BufferUsages::STORAGE,
        );
        let uniforms = buffer(
            "foliage uniforms",
            u64::from(STRIDE) * (1 + MAX_SHADOW_TILES as u64),
            BufferUsages::UNIFORM,
        );
        let layout = |label, entries: &[BindGroupLayoutEntry]| {
            device.create_bind_group_layout(&BindGroupLayoutDescriptor {
                label: Some(label),
                entries,
            })
        };
        let size = BufferSize::new(size_of::<Scene>() as u64);
        let global = layout(
            "foliage scene",
            &[BindGroupLayoutEntry {
                binding: 0,
                visibility: ShaderStages::VERTEX_FRAGMENT,
                ty: BindingType::Buffer {
                    ty: BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: size,
                },
                count: None,
            }],
        );
        let shared = device.create_bind_group(&BindGroupDescriptor {
            label: Some("foliage scene"),
            layout: &global,
            entries: &[BindGroupEntry {
                binding: 0,
                resource: BindingResource::Buffer(BufferBinding {
                    buffer: &uniforms,
                    offset: 0,
                    size,
                }),
            }],
        });
        let tint_layout = layout(
            "foliage tint",
            &[
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Depth,
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 1,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Buffer {
                        ty: BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        );
        let attrs = vertex_attr_array![0=>Sint32x3,1=>Uint8x4,2=>Sint8x4,3=>Uint32];
        let card = [Some(VertexBufferLayout {
            array_stride: size_of::<Card>() as u64,
            step_mode: VertexStepMode::Instance,
            attributes: &attrs,
        })];
        let pipeline = |entry,
                        targets: &[Option<ColorTargetState>],
                        compare: Option<CompareFunction>,
                        shadow: bool| {
            let screen = compare.is_none();
            let only_global = [Some(&global)];
            let groups = [Some(&global), Some(&tint_layout)];
            let pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
                label: Some(entry),
                bind_group_layouts: if screen { &groups } else { &only_global },
                immediate_size: 0,
            });
            device.create_render_pipeline(&RenderPipelineDescriptor {
                label: Some(entry),
                layout: Some(&pipeline_layout),
                vertex: VertexState {
                    module: &shader,
                    entry_point: Some(if screen { "vs_screen" } else { "vs_detail" }),
                    compilation_options: default(),
                    buffers: if screen { &[] } else { &card },
                },
                primitive: PrimitiveState {
                    cull_mode: None,
                    ..default()
                },
                depth_stencil: compare.map(|cmp| DepthStencilState {
                    format: CORE_3D_DEPTH_FORMAT,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(cmp),
                    stencil: default(),
                    bias: if shadow {
                        DepthBiasState {
                            constant: 1,
                            slope_scale: 1.,
                            clamp: 0.,
                        }
                    } else {
                        default()
                    },
                }),
                multisample: default(),
                fragment: Some(FragmentState {
                    module: &shader,
                    entry_point: Some(entry),
                    compilation_options: default(),
                    targets,
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let detail = pipeline(
            "fs_detail",
            &GBUFFER_FORMATS.map(|format| Some(format.into())),
            Some(DEPTH_COMPARE),
            false,
        );
        let shadow = pipeline("fs_shadow", &[], Some(CompareFunction::LessEqual), true);
        let [albedo, normal_fmt, light_fmt] = GBUFFER_FORMATS;
        // Multiply existing albedo by (src.rgb + 1 - src.a). AO stays untouched.
        // Second target binary-replaces octahedral normal.rg (alpha 0 keeps dst, 1 writes +Y;
        // never partially blend octahedral coords or grass blades tilt sideways).
        // Third target writes foliage SSS into light.r while preserving light.gba.
        let tint = pipeline(
            "fs_tint",
            &[
                Some(ColorTargetState {
                    format: albedo,
                    blend: Some(BlendState {
                        color: BlendComponent {
                            src_factor: BlendFactor::Dst,
                            dst_factor: BlendFactor::OneMinusSrcAlpha,
                            operation: BlendOperation::Add,
                        },
                        alpha: BlendComponent::REPLACE,
                    }),
                    write_mask: ColorWrites::COLOR,
                }),
                Some(ColorTargetState {
                    format: normal_fmt,
                    blend: Some(BlendState {
                        color: BlendComponent {
                            src_factor: BlendFactor::SrcAlpha,
                            dst_factor: BlendFactor::OneMinusSrcAlpha,
                            operation: BlendOperation::Add,
                        },
                        alpha: BlendComponent::REPLACE,
                    }),
                    write_mask: ColorWrites::RED | ColorWrites::GREEN,
                }),
                Some(ColorTargetState {
                    format: light_fmt,
                    blend: None,
                    write_mask: ColorWrites::RED,
                }),
            ],
            None,
            false,
        );
        Self {
            global,
            native: None,
            detail,
            shadow,
            tint,
            tint_layout,
            uniforms,
            shared,
            cards,
            mask,
            scene: Scene::zeroed(),
            revision: 0,
            count: 0,
            active: false,
            tint_active: false,
            static_preview: false,
        }
    }

    pub(super) fn can_animate(&self) -> bool {
        self.native.is_some()
    }

    fn has_faces(&self) -> bool {
        self.count != 0 || self.native.as_ref().is_some_and(Native::visible)
    }

    fn draw_cards(&self, pass: &mut RenderPass<'_>, offset: u32) {
        if let Some(native) = &self.native {
            native.draw(pass, &self.shared, offset);
        }
        if self.count == 0 {
            return;
        }
        pass.set_pipeline(if offset == 0 {
            &self.detail
        } else {
            &self.shadow
        });
        pass.set_bind_group(0, &self.shared, &[offset]);
        pass.set_vertex_buffer(0, self.cards.slice(..));
        pass.draw(0..12, 0..self.count);
    }

    pub(in crate::render) fn cast(
        &self,
        pass: &mut RenderPass<'_>,
        queue: &RenderQueue,
        tile: usize,
        vp: [[f32; 4]; 4],
    ) {
        if !self.active || self.static_preview || !self.has_faces() || tile >= MAX_SHADOW_TILES {
            return;
        }
        let offset = STRIDE * (1 + tile as u32);
        queue.write_buffer(
            &self.uniforms,
            u64::from(offset),
            bytemuck::bytes_of(&Scene {
                clip: vp,
                ..self.scene
            }),
        );
        self.draw_cards(pass, offset);
    }
}

pub(super) fn prepare(
    mut commands: Commands,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    data: Res<Extracted>,
    view: Option<Res<FrameView>>,
    gpu: Option<ResMut<FoliageGpu>>,
    (terrain, pipelines, stream): (Option<Res<Terrain>>, Res<BevyPipelines>, Res<Stream>),
) {
    let range = active_range(data.range);
    let detail_active = range > 0. && data.mask.len() > HEADER;
    let tint_active = data.tint_active && data.mask.len() > HEADER;
    let Some(mut gpu) = gpu else {
        if tint_active || detail_active {
            commands.insert_resource(FoliageGpu::new(device.wgpu_device()));
        }
        return;
    };
    gpu.active = false;
    gpu.tint_active = false;
    if let Some(terrain) = terrain.filter(|terrain| terrain.path().is_full()) {
        if gpu.native.is_none() && detail_active {
            gpu.native = Some(Native::new(
                device.wgpu_device(),
                &pipelines,
                &gpu.global,
                &terrain,
            ));
        }
        if let Some(stems) = &mut gpu.native {
            stems.prepare(&queue, &stream, &terrain);
        }
    } else {
        gpu.native = None;
    }
    gpu.static_preview = data.static_preview;
    let Some(view) = view.filter(|_| tint_active || detail_active) else {
        return;
    };
    let inverse = view.clip_from_relative.inverse();
    if !inverse.is_finite() || !view.camera_offset.is_finite() {
        return;
    }
    if gpu.revision != data.revision {
        queue.write_buffer(&gpu.mask, 0, bytemuck::cast_slice(&data.mask));
        if !data.cards.is_empty() {
            queue.write_buffer(&gpu.cards, 0, bytemuck::cast_slice(&data.cards));
        }
        gpu.count = data.cards.len() as u32;
        gpu.revision = data.revision;
        tracing::info!(
            cards = gpu.count,
            mask_words = data.mask.len(),
            range,
            "foliage_gpu_upload"
        );
    }
    let base = view.camera_section * 16;
    gpu.scene = Scene {
        clip: view.clip_from_relative.to_cols_array_2d(),
        inverse: inverse.to_cols_array_2d(),
        eye_time: view.camera_offset.extend(data.time).to_array(),
        origin: base.extend(RADIUS_XZ).to_array(),
        grid: (view.camera_section - data.center).extend(RADIUS_Y).to_array(),
        wind: [0.8, 0.6, data.wind, range],
    };
    queue.write_buffer(&gpu.uniforms, 0, bytemuck::bytes_of(&gpu.scene));
    gpu.active = detail_active;
    gpu.tint_active = tint_active;
}

fn load_attachment(view: &TextureView) -> Option<RenderPassColorAttachment<'_>> {
    Some(RenderPassColorAttachment {
        view,
        depth_slice: None,
        resolve_target: None,
        ops: Operations {
            load: LoadOp::Load,
            store: StoreOp::Store,
        },
    })
}

pub(super) fn draw_tint(
    view: ViewQuery<&ViewDepthStencilTexture>,
    frame: Option<Res<DeferredFrame>>,
    gpu: Option<Res<FoliageGpu>>,
    (device, queue): (Res<RenderDevice>, Res<RenderQueue>),
    timings: Option<Res<crate::render::gpu_timers::GpuSamples>>,
    mut clock: Local<crate::render::gpu_timers::PassClock>,
    mut ctx: RenderContext,
) {
    let (Some(frame), Some(gpu)) = (frame, gpu.filter(|g| g.tint_active)) else {
        return;
    };
    let depth = view.into_inner();
    let [albedo, normal, light] = &frame.targets;
    let src = depth.texture().create_view(&TextureViewDescriptor {
        aspect: TextureAspect::DepthOnly,
        ..default()
    });
    let tint = device
        .wgpu_device()
        .create_bind_group(&BindGroupDescriptor {
            label: Some("foliage tint"),
            layout: &gpu.tint_layout,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: BindingResource::TextureView(&src),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: gpu.mask.as_entire_binding(),
                },
            ],
        });
    let colour = clock.start(timings.as_deref(), device.wgpu_device(), "foliage_colour");
    {
        let mut pass = ctx
            .command_encoder()
            .begin_render_pass(&RenderPassDescriptor {
                label: Some("foliage colour"),
                timestamp_writes: colour.as_ref().map(|s| s.writes()),
                color_attachments: &[
                    load_attachment(albedo),
                    load_attachment(normal),
                    load_attachment(light),
                ],
                ..default()
            });
        pass.set_pipeline(&gpu.tint);
        pass.set_bind_group(0, &gpu.shared, &[0]);
        pass.set_bind_group(1, &tint, &[]);
        pass.draw(0..3, 0..1);
    }
    if let Some(sample) = colour {
        sample.finish(ctx.command_encoder(), queue.get_timestamp_period());
    }
}

pub(super) fn draw(
    view: ViewQuery<&ViewDepthStencilTexture>,
    frame: Option<Res<DeferredFrame>>,
    gpu: Option<Res<FoliageGpu>>,
    (device, queue): (Res<RenderDevice>, Res<RenderQueue>),
    timings: Option<Res<crate::render::gpu_timers::GpuSamples>>,
    mut clock: Local<crate::render::gpu_timers::PassClock>,
    mut ctx: RenderContext,
) {
    let (Some(frame), Some(gpu)) = (frame, gpu.filter(|g| g.active && g.has_faces())) else {
        return;
    };
    let depth = view.into_inner();
    let [albedo, normal, light] = &frame.targets;
    let detail = clock.start(timings.as_deref(), device.wgpu_device(), "foliage_detail");
    {
        let mut pass = ctx
            .command_encoder()
            .begin_render_pass(&RenderPassDescriptor {
                label: Some("foliage detail"),
                timestamp_writes: detail.as_ref().map(|s| s.writes()),
                color_attachments: &[
                    load_attachment(albedo),
                    load_attachment(normal),
                    load_attachment(light),
                ],
                depth_stencil_attachment: Some(depth.get_attachment(StoreOp::Store)),
                ..default()
            });
        gpu.draw_cards(&mut pass, 0);
    }
    if let Some(sample) = detail {
        sample.finish(ctx.command_encoder(), queue.get_timestamp_period());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::stems::{
        HIGH_GRASS_RANGE_M, MAX_ACTIVE, STEM_BUFFER_BYTES, source as native_shader_source,
    };

    #[test]
    fn foliage_and_native_shaders_validate_with_naga() {
        use wgpu::naga::{
            front::wgsl,
            valid::{Capabilities, ValidationFlags, Validator},
        };
        for (label, src, entries) in [
            (
                "foliage.wgsl",
                shader_source(),
                &["vs_screen", "fs_tint", "vs_detail", "fs_detail", "fs_shadow"][..],
            ),
            (
                "foliage_native.wgsl",
                native_shader_source(),
                &["vs_stem", "fs_stem", "fs_depth"][..],
            ),
        ] {
            let module = wgsl::parse_str(&src)
                .unwrap_or_else(|e| panic!("{label}:\n{}", e.emit_to_string(&src)));
            Validator::new(ValidationFlags::all(), Capabilities::all())
                .validate(&module)
                .unwrap_or_else(|e| panic!("{label}:\n{}", e.emit_to_string(&src)));
            for &name in entries {
                assert!(
                    module.entry_points.iter().any(|e| e.name == name),
                    "{label} missing entry point {name}"
                );
            }
        }
    }

    #[test]
    fn foliage_tint_replaces_crop_normal_cleanly_without_octahedral_blending() {
        let src = shader_source();
        assert!(
            src.contains("select(0.0, 1.0, crop_up)"),
            "fs_tint must binary-replace crop/grass normals to +Y instead of blending octahedral coords"
        );
        assert!(
            !src.contains("octahedral_encode(vec3<f32>(0.0, 1.0, 0.0)), 0.0, select(0.0, fade, crop_up)"),
            "fs_tint must not partially blend octahedral normals by fade"
        );
    }

    #[test]
    fn high_grass_range_and_stem_buffer_capacity_stay_synced() {
        assert_eq!(MAX_ACTIVE, 262_144);
        assert_eq!(STEM_BUFFER_BYTES, 262_144 * 36);
        assert!((64.0..=72.0).contains(&HIGH_GRASS_RANGE_M));
        assert_eq!(active_range(56.0), HIGH_GRASS_RANGE_M);
        assert_eq!(active_range(44.0), 44.0);
        assert_eq!(active_range(0.0), 0.0);
    }
}
