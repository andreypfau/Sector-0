//! Reduced-resolution solar scattering. A single filtered channel carries
//! radiance, composited before the display transform in post_final.
use crate::render::shadow_pass::ShadowAtlasGpu;
use bevy::prelude::UVec2;

pub(super) fn strength(
    uv: [f32; 2],
    forward_dot: f32,
    elevation: f32,
    rain: f32,
    wet: f32,
) -> f32 {
    if ![uv[0], uv[1], forward_dot, elevation, rain, wet]
        .iter()
        .all(|n| n.is_finite())
    {
        return 0.;
    }
    let smooth = |v: f32| {
        let a = v.clamp(0., 1.);
        a * a * (3. - 2. * a)
    };
    // Smooth angular + wide off-screen UV falloff matching Java Sector0AtmosphereBridge.
    // When zoomed through a magnified scope, forward_dot stays high (>0.92) even when UV clips past
    // the narrow viewport border — blend toward forward_dot so shafts stay active inside optics!
    let edge = uv.into_iter().map(|x| x.min(1. - x)).fold(1., f32::min);
    let angular = smooth((forward_dot - 0.08) / 0.54);
    let uv_falloff = smooth((edge + 0.78) / 0.90).max(smooth((forward_dot - 0.88) / 0.10));
    let view_falloff = angular * uv_falloff;
    view_falloff
        * smooth(elevation / 0.16)
        * (1. - 0.55 * smooth(elevation))
        * (1. + 0.34 * wet.clamp(0., 1.))
        * (1. - 0.94 * smooth(rain))
}

fn size(view: UVec2) -> UVec2 {
    // Half-resolution shafts eliminate 4x4 bilinear blob/circle speckles while staying cheap.
    UVec2::new(view.x.div_ceil(2), view.y.div_ceil(2)).max(UVec2::ONE)
}

pub(super) struct Shafts {
    disc: wgpu::TextureView,
    disc_pipe: wgpu::RenderPipeline,
    disc_layout: wgpu::BindGroupLayout,
    pipe: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    pub(super) view: wgpu::TextureView,
}

impl Shafts {
    pub(super) fn target(device: &wgpu::Device, viewport: UVec2) -> wgpu::TextureView {
        let r = size(viewport);
        device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("sector0_solar_scattering"),
                size: wgpu::Extent3d {
                    width: r.x,
                    height: r.y,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::R16Float,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&wgpu::TextureViewDescriptor::default())
    }

    pub(super) fn new(device: &wgpu::Device, viewport: UVec2) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("sector0_shafts_wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../../shaders/shafts.wgsl").into()),
        });
        let pipeline = |entry| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("sector0_shafts"),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::TextureFormat::R16Float.into())],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let disc_pipe = pipeline("fs_disc");
        let pipe = pipeline("fs_main");
        Self {
            disc: Self::target(device, UVec2::ONE),
            disc_layout: disc_pipe.get_bind_group_layout(0),
            disc_pipe,
            layout: pipe.get_bind_group_layout(0),
            pipe,
            view: Self::target(device, viewport),
        }
    }

    pub(super) fn draw(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        params: &wgpu::Buffer,
        [depth, scene]: [&wgpu::TextureView; 2],
        atlas: &ShadowAtlasGpu,
        details: &mut crate::render::gpu_timers::Details,
    ) {
        use wgpu::{BindGroupEntry as Entry, BindingResource as Resource};
        let source = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sector0_solar_disc"),
            layout: &self.disc_layout,
            entries: &[
                Entry {
                    binding: 0,
                    resource: params.as_entire_binding(),
                },
                Entry {
                    binding: 1,
                    resource: Resource::TextureView(depth),
                },
                Entry {
                    binding: 2,
                    resource: Resource::TextureView(scene),
                },
            ],
        });
        Self::render(
            encoder,
            &self.disc_pipe,
            &self.disc,
            &source,
            details.begin(device, "sun_disc"),
        );
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sector0_shafts_bg"),
            layout: &self.layout,
            entries: &[
                Entry {
                    binding: 0,
                    resource: params.as_entire_binding(),
                },
                Entry {
                    binding: 1,
                    resource: Resource::TextureView(depth),
                },
                Entry {
                    binding: 2,
                    resource: Resource::TextureView(&self.disc),
                },
                Entry {
                    binding: 3,
                    resource: atlas.uniform_buffer.as_entire_binding(),
                },
                Entry {
                    binding: 4,
                    resource: Resource::TextureView(&atlas.view),
                },
                Entry {
                    binding: 5,
                    resource: Resource::Sampler(&atlas.cmp_sampler),
                },
            ],
        });
        Self::render(
            encoder,
            &self.pipe,
            &self.view,
            &group,
            details.begin(device, "sun_rays"),
        );
    }

    fn render(
        encoder: &mut wgpu::CommandEncoder,
        pipe: &wgpu::RenderPipeline,
        view: &wgpu::TextureView,
        group: &wgpu::BindGroup,
        gpu_time: Option<crate::render::gpu_timers::Detail<'_>>,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("sector0_shafts"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: gpu_time.as_ref().map(|sample| sample.writes()),
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(pipe);
        pass.set_bind_group(0, group, &[]);
        pass.draw(0..3, 0..1);
        drop(pass);
        if let Some(sample) = gpu_time {
            sample.finish(encoder);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_visible_sun_can_supply_shafts() {
        let light = |u, fdot, h, r, w| strength([u, 0.5], fdot, h, r, w);
        assert!(light(0.5, 0.95, 0.4, 0., 0.) > 0.5);
        assert_eq!(light(0.5, 0.95, -0.1, 0., 0.), 0.);
        // Slightly off-screen sun must fade smoothly instead of snapping to zero at the border.
        assert!(light(-0.2, 0.65, 0.4, 0., 0.) > 0.1);
        assert!(light(-0.2, 0.65, 0.4, 0., 0.) < light(0.5, 0.95, 0.4, 0., 0.));
        assert_eq!(light(-0.2, 0.0, 0.6, 0., 0.), 0.);
        assert!(light(0.5, 0.95, 0.4, 0., 1.) > light(0.5, 0.95, 0.4, 0., 0.));
        assert!(light(0.5, 0.95, 0.4, 0.75, 1.) < light(0.5, 0.95, 0.4, 0., 0.));
        assert!(light(0.5, 0.95, 0.4, 0., 0.) > light(0.5, 0.95, 1., 0., 0.));
        assert!(light(0.01, 0.7, 0.4, 0., 0.) < light(0.5, 0.95, 0.4, 0., 0.));
        assert_eq!(light(f32::NAN, 0.95, 0.4, 0., 0.), 0.);
    }

    #[test]
    fn half_scale_handles_odd_sized_views() {
        assert_eq!(size(UVec2::new(1281, 719)), UVec2::new(641, 360));
        assert_eq!(size(UVec2::ZERO), UVec2::ONE);
    }
}
