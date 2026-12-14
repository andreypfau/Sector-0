//! Both passes consume the same native cutout faces and terrain atlas.
use bevy::core_pipeline::core_3d::CORE_3D_DEPTH_FORMAT;
use bevy::render::render_resource::PipelineCache;
use mcrs_minecraft_render::{DEPTH_COMPARE, GBUFFER_FORMATS, Terrain};
use wgpu::*;

use super::{MAX_ACTIVE, Stem, Stream};

pub(in crate::render::foliage) struct Native {
    colour: RenderPipeline,
    depth: RenderPipeline,
    terrain: BindGroup,
    instances: Buffer,
    revision: u64,
    count: u32,
}

impl Native {
    pub(in crate::render::foliage) fn new(
        device: &Device,
        cache: &PipelineCache,
        global: &BindGroupLayout,
        terrain: &Terrain,
    ) -> Self {
        let shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("foliage cutouts"),
            source: ShaderSource::Wgsl(super::source().into()),
        });
        let tiles = cache.get_bind_group_layout(terrain.draw_layout());
        let layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("foliage terrain"),
            bind_group_layouts: &[Some(global), Some(&tiles)],
            immediate_size: 0,
        });
        let attributes = vertex_attr_array![0 => Sint32x3, 1 => Uint32, 2 => Uint32x4, 3 => Uint32];
        let buffers = [Some(VertexBufferLayout {
            array_stride: size_of::<Stem>() as u64,
            step_mode: VertexStepMode::Instance,
            attributes: &attributes,
        })];
        let create = |entry, targets: &[Option<ColorTargetState>], shadow| {
            device.create_render_pipeline(&RenderPipelineDescriptor {
                label: Some(entry),
                layout: Some(&layout),
                vertex: VertexState {
                    module: &shader,
                    entry_point: Some("vs_stem"),
                    compilation_options: Default::default(),
                    buffers: &buffers,
                },
                primitive: PrimitiveState {
                    cull_mode: Some(wgpu::Face::Back),
                    ..Default::default()
                },
                depth_stencil: Some(DepthStencilState {
                    format: CORE_3D_DEPTH_FORMAT,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(if shadow {
                        CompareFunction::LessEqual
                    } else {
                        DEPTH_COMPARE
                    }),
                    stencil: Default::default(),
                    bias: if shadow {
                        DepthBiasState {
                            constant: 1,
                            slope_scale: 1.,
                            clamp: 0.,
                        }
                    } else {
                        Default::default()
                    },
                }),
                multisample: Default::default(),
                fragment: Some(FragmentState {
                    module: &shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets,
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        Self {
            colour: create("fs_stem", &GBUFFER_FORMATS.map(|f| Some(f.into())), false),
            depth: create("fs_depth", &[], true),
            terrain: BindGroup::clone(terrain.draw_bind_group()),
            instances: device.create_buffer(&BufferDescriptor {
                label: Some("stems"),
                size: (MAX_ACTIVE * size_of::<Stem>()) as u64,
                usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            revision: 0,
            count: 0,
        }
    }

    pub(in crate::render::foliage) fn prepare(
        &mut self,
        queue: &Queue,
        stream: &Stream,
        terrain: &Terrain,
    ) {
        // Atlas or arena growth may replace the terrain bind group independently
        // from our set of visible plants. Always bind the post-upload version.
        self.terrain = BindGroup::clone(terrain.draw_bind_group());
        if self.revision != stream.revision {
            self.revision = stream.revision;
            self.count = stream.active.len() as u32;
            if self.count != 0 {
                queue.write_buffer(&self.instances, 0, bytemuck::cast_slice(&stream.active));
            }
            tracing::debug!(
                faces = self.count,
                tracked = stream.tracked,
                "foliage cutouts changed"
            );
        }
    }

    pub(in crate::render::foliage) fn visible(&self) -> bool {
        self.count != 0
    }

    pub(in crate::render::foliage) fn draw(
        &self,
        pass: &mut RenderPass<'_>,
        shared: &BindGroup,
        offset: u32,
    ) {
        if self.visible() {
            pass.set_pipeline(if offset == 0 {
                &self.colour
            } else {
                &self.depth
            });
            pass.set_bind_group(0, shared, &[offset]);
            pass.set_bind_group(1, &self.terrain, &[]);
            pass.set_vertex_buffer(0, self.instances.slice(..));
            pass.draw(0..6, 0..self.count);
        }
    }
}
