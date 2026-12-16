//! Reuse the authored window panes and their transforms for the seated glass pass.
use super::super::hdr_lighting::{ExtractedHdrEnv, Sector0HdrTarget};
use super::*;
use sector0_data::geo::GeoModel;

/// The cab exporter keeps each cutout pane as a thin cube on the cab or
/// its doors. Use its position above the radio to exclude the front grille.
/// Split the indices once. Exterior views keep both sets in a single draw.
pub(super) fn partition(mesh: &mut BakedGeoMesh, geo: &GeoModel, def: &VehicleSpec) -> usize {
    let count = mesh.indices.len();
    let Some(panel) = &def.cab_radio else {
        return count;
    };
    let units = def.units_per_meter;
    if !units.is_finite() || units <= 0. || !count.is_multiple_of(3) {
        return count;
    }
    let mut panes = Vec::new();
    for bone in &geo.bones {
        if bone.name != panel.parent_bone && !bone.name.starts_with("door_") {
            continue;
        }
        let Some(&index) = mesh.bone_by_name.get(&bone.name) else {
            continue;
        };
        for cube in &bone.cubes {
            let [x, y, z] = cube.size.map(|v| v / units);
            if cube.rotation.is_some()
                || cube.origin[1] < panel.center_u[1]
                || x.min(z) > 0.065
                || x.max(z) < 0.43
                || y < 0.33
            {
                continue;
            }
            let start = Vec3::from_array(cube.origin);
            let end = start + Vec3::from_array(cube.size);
            let slack = Vec3::splat((cube.inflate.abs() + 0.001) / units);
            let sign = Vec3::new(-1., 1., 1.) / units;
            panes.push((
                index,
                (start * sign).min(end * sign) - slack,
                (start * sign).max(end * sign) + slack,
            ));
        }
    }
    if panes.is_empty() {
        return count;
    }
    let mut opaque = Vec::with_capacity(count);
    let mut glass = Vec::with_capacity(panes.len() * 36);
    for tri in mesh.indices.as_chunks::<3>().0 {
        let on_glass = panes.iter().any(|&(bone, lo, hi)| {
            tri.iter().all(|&i| {
                mesh.vertices.get(i as usize).is_some_and(|v| {
                    let p = Vec3::from_array(v.pos);
                    v.bone_idx as usize == bone && p.cmpge(lo).all() && p.cmple(hi).all()
                })
            })
        });
        if on_glass {
            glass.extend_from_slice(tri);
        } else {
            opaque.extend_from_slice(tri);
        }
    }
    let first = opaque.len();
    opaque.append(&mut glass);
    mesh.indices = opaque;
    first
}

pub(super) fn pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("sector0_cabin_glass"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_glass"),
            compilation_options: Default::default(),
            buffers: &[Some(geo_vertex_layout())],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: CORE_3D_DEPTH_FORMAT,
            depth_write_enabled: Some(false),
            depth_compare: Some(DEPTH_COMPARE),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_glass"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: Sector0HdrTarget::FORMAT,
                blend: Some(wgpu::BlendState {
                    color: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::SrcAlpha,
                        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                        operation: wgpu::BlendOperation::Add,
                    },
                    // Preserve Sector0HdrTarget.a (smoke transmittance).
                    alpha: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::Zero,
                        dst_factor: wgpu::BlendFactor::One,
                        operation: wgpu::BlendOperation::Add,
                    },
                }),
                write_mask: wgpu::ColorWrites::COLOR,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

#[allow(clippy::too_many_arguments)]
pub(in crate::render) fn draw(
    depth: Option<Res<super::super::depth_copy::Sector0DepthCopy>>,
    env: Option<Res<ExtractedHdrEnv>>,
    hdr: Option<Res<Sector0HdrTarget>>,
    registry: Option<Res<GpuGeoRegistry>>,
    pipes: Option<Res<GeoGBufferPipelines>>,
    device: Res<RenderDevice>,
    mut details: super::super::gpu_timers::Details,
    mut ctx: RenderContext,
) {
    let Some(id) = env.as_deref().and_then(ExtractedHdrEnv::cab_vehicle) else {
        return;
    };
    let (Some(reg), Some(pipes), Some(hdr)) = (registry, pipes, hdr) else {
        return;
    };
    let Some(batch) = reg
        .batches
        .iter()
        .find(|b| b.caster_id == id && !b.is_track_links)
    else {
        return;
    };
    let Some(Some(asset)) = reg.assets.get(&batch.spec_id) else {
        return;
    };
    // Forward can discard the view depth. The snapshot still contains the
    // wheel, dashboard and hands, all of which must occlude the windshield.
    let Some(depth) = depth else {
        return;
    };
    if asset.opaque_count >= asset.index_count || hdr.size != depth.size {
        return;
    }
    let dev = device.wgpu_device();
    let fallback_bg;
    let bg = match reg.frame_bg.as_ref() {
        Some((g, cached)) if *g == reg.buffer_generation => cached,
        _ => {
            fallback_bg = frame_binding(dev, &pipes, &reg);
            &fallback_bg
        }
    };
    let sample = details.begin(dev, "cab_glass");
    let mut pass = ctx
        .command_encoder()
        .begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("sector0_cabin_glass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &hdr.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &depth.view,
                depth_ops: None,
                stencil_ops: None,
            }),
            timestamp_writes: sample.as_ref().map(|s| s.writes()),
            occlusion_query_set: None,
            multiview_mask: None,
        });
    pass.set_pipeline(&pipes.glass_pipeline);
    pass.set_bind_group(0, bg, &[]);
    pass.set_bind_group(1, &asset.texture_bind_group, &[]);
    pass.set_vertex_buffer(0, asset.vertex_buffer.slice(..));
    pass.set_index_buffer(asset.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
    pass.draw_indexed(
        asset.opaque_count..asset.index_count,
        0,
        batch.instance_index..(batch.instance_index + 1),
    );
    drop(pass);
    if let Some(sample) = sample {
        sample.finish(ctx.command_encoder());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{geo_mesh::bake_geo_model, vehicle::catalog::default_assets_root};

    #[test]
    fn only_the_five_cabin_panes_move_to_the_transmission_pass() {
        for id in ["bm21_grad", "m142_himars"] {
            let folder = default_assets_root().join("vehicles").join(id);
            let def: VehicleSpec = serde_json::from_slice(
                &std::fs::read(folder.join(format!("{id}.sector0.json"))).unwrap(),
            )
            .unwrap();
            let geo = sector0_data::geo::parse_geo_json(
                &std::fs::read_to_string(folder.join(format!("{id}.geo.json"))).unwrap(),
            )
            .unwrap();
            let mut mesh = bake_geo_model(&geo, def.units_per_meter);
            let mut original: Vec<_> = mesh.indices.as_chunks::<3>().0.to_vec();
            let mut plain = def.clone();
            plain.cab_radio = None;
            let count = mesh.indices.len();
            assert_eq!(partition(&mut mesh, &geo, &plain), count);
            let opaque = partition(&mut mesh, &geo, &def);
            assert_eq!(count - opaque, 5 * 6 * 6, "{id}");
            let mut seen: Vec<_> = mesh.indices.as_chunks::<3>().0.to_vec();
            original.sort_unstable();
            seen.sort_unstable();
            assert_eq!(seen, original, "preserve all triangles and winding");
            for index in &mesh.indices[opaque..] {
                let v = mesh.vertices[*index as usize];
                assert!(matches!(
                    mesh.bones[v.bone_idx as usize].name.as_str(),
                    "cab" | "door_left" | "door_right"
                ));
                assert!(v.pos[1] > 1.99, "grille, instrument or trim");
            }
        }
    }
}
