//! World-anchored precipitation. Cache only the first exposed surface in
//! each nearby column, including transparent roofs. No screen-space overlay.
use super::{ExtractedVfx, MAX_PARTICLES, Particle, ParticleKind};
use crate::render::config::Sector0ShaderPreset;
use bevy::prelude::*;
use mcrs_minecraft_block::definition::{BlockStateFlags, Blocks};
use mcrs_minecraft_block::fluid_keys::Fluid;
use mcrs_minecraft_client_world::column::Column;
use mcrs_minecraft_client_world::column_change::ColumnChange;
use mcrs_minecraft_client_world::column_store::ColumnStore;
use mcrs_minecraft_render::CameraOrigin;
use mcrs_voxel::{ColumnPos, LocalPos};
use std::collections::HashMap;

#[derive(Clone, Copy)]
pub(in crate::render) struct Surface {
    pub(in crate::render) top: f32,
    pub(in crate::render) water: bool,
}

type Tile = [Option<Surface>; 256];

#[derive(Default, Resource)]
pub(super) struct Roofs(HashMap<ColumnPos, Tile>);

pub(in crate::render) fn scan(column: &Column, blocks: &Blocks) -> Tile {
    let mut tile = [None; 256];
    // Scan occupied sections only. Flat worlds can have twenty empty ones.
    let layers: Vec<_> = column
        .sections()
        .filter_map(|(y, sec)| Some((y, sec?)))
        .collect();
    for (sy, sec) in layers.into_iter().rev() {
        for (i, dst) in tile.iter_mut().enumerate() {
            if dst.is_some() {
                continue;
            }
            for y in (0..16u8).rev() {
                let idx = LocalPos::new((i % 16) as u8, y, (i / 16) as u8).index();
                let Some(&id) = sec.blocks.get(idx) else {
                    continue;
                };
                let state = blocks.state(id);
                if state.flags.contains(BlockStateFlags::IS_AIR) {
                    continue;
                }
                // Use the collision shape for transparent roofs and partial
                // blocks. Top and bottom slabs must end rain at different Y.
                let solid_height = blocks
                    .shape(state.collision_shape)
                    .iter()
                    .map(|b| b.max.y)
                    .fold(0.0_f32, f32::max);
                let water = solid_height < 0.88
                    && state.fluid.is_some_and(|f| f.fluid == Fluid::Water.id());
                if !water && solid_height <= 0. {
                    continue;
                }
                let depth = if water { 0.88 } else { solid_height };
                *dst = Some(Surface {
                    top: (sy * 16 + i32::from(y)) as f32 + depth,
                    water,
                });
                break;
            }
        }
        if tile.iter().all(Option::is_some) {
            break;
        }
    }
    tile
}

pub(super) fn refresh(
    mut changes: MessageReader<ColumnChange>,
    columns: Option<Res<ColumnStore>>,
    blocks: Option<Res<Blocks>>,
    origin: Option<Res<CameraOrigin>>,
    atmosphere: Res<super::Sector0AtmosphereState>,
    mut roofs: ResMut<Roofs>,
) {
    for change in changes.read() {
        let pos = match *change {
            ColumnChange::Arrived(p, _) | ColumnChange::Departed(p, _) => p,
            ColumnChange::Reblocked(p, _) => ColumnPos::new(p.x.div_euclid(16), p.z.div_euclid(16)),
            ColumnChange::Filled(p) => ColumnPos::new(p.x, p.z),
            _ => continue,
        };
        roofs.0.remove(&pos);
    }
    let (Some(columns), Some(blocks), Some(origin)) = (columns, blocks, origin) else {
        roofs.0.clear();
        return;
    };
    if blocks.is_changed() {
        roofs.0.clear();
    }
    if atmosphere.rain_level <= 0.02 {
        return;
    }
    let center = origin.section;
    roofs
        .0
        .retain(|p, _| p.x.abs_diff(center.x) <= 1 && p.z.abs_diff(center.z) <= 1);
    for z in center.z - 1..=center.z + 1 {
        for x in center.x - 1..=center.x + 1 {
            let pos = ColumnPos::new(x, z);
            if let Some(col) = columns.get(pos) {
                roofs.0.entry(pos).or_insert_with(|| scan(col, &blocks));
            }
        }
    }
}

fn hash(x: i32, z: i32) -> u32 {
    let mut h = (x as u32).wrapping_mul(0x9e3779b9) ^ (z as u32).wrapping_mul(0x85ebca6b);
    h = (h ^ (h >> 16)).wrapping_mul(0x7feb352d);
    h = (h ^ (h >> 15)).wrapping_mul(0x846ca68b);
    h ^ (h >> 16)
}

pub(super) fn emit(world: &World, out: &mut ExtractedVfx) {
    if !out.config.sun_rays_and_weather
        || out.rain_level <= 0.02
        || !out.config.resolve().use_hdr_pipeline
    {
        return;
    }
    let (Some(roofs), Some(origin)) = (
        world.get_resource::<Roofs>(),
        world.get_resource::<CameraOrigin>(),
    ) else {
        return;
    };
    let radius = match out.config.preset {
        Sector0ShaderPreset::High => 15,
        Sector0ShaderPreset::Medium => 12,
        _ => 9,
    };
    let center = origin.section.as_dvec3() * 16. + origin.offset.as_dvec3();
    if !center.is_finite() {
        return;
    }
    let cell = center.floor().as_ivec3();
    for dz in -radius..=radius {
        for dx in -radius..=radius {
            if dx * dx + dz * dz > radius * radius {
                continue;
            }
            let x = cell.x + dx;
            let z = cell.z + dz;
            let pos = ColumnPos::new(x.div_euclid(16), z.div_euclid(16));
            let idx = (z.rem_euclid(16) * 16 + x.rem_euclid(16)) as usize;
            if let Some(&Some(surface)) = roofs.0.get(&pos).and_then(|tile| tile.get(idx)) {
                streaks(out, center, x, z, surface, radius as f32);
            }
        }
    }
}

// Use a fixed world phase for each stream. Moving the eye changes which
// drops are visible, never their height or their speed.
fn streaks(
    out: &mut ExtractedVfx,
    eye: bevy::math::DVec3,
    x: i32,
    z: i32,
    surface: Surface,
    radius: f32,
) {
    let h = hash(x, z);
    let sample = |bits: u32| ((h >> bits) & 255) as f32 / 255.;
    let dx = 0.15 + sample(0) * 0.7;
    let dz = 0.15 + sample(8) * 0.7;
    let wx = f64::from(x) + f64::from(dx);
    let wz = f64::from(z) + f64::from(dz);
    let horizontal = ((wx - eye.x).powi(2) + (wz - eye.z).powi(2)) as f32;
    let speed = 10. + sample(16) * 4.;
    let period = 6.5;
    let phase = (sample(24) * period - out.time_sec * speed).rem_euclid(period);
    let y0 = eye.y as f32;
    let first = phase + ((y0 - radius - phase) / period).ceil() * period;
    // Same +X/+Z direction, phase domain (16 texels/block) and gust
    // frequency as foliage.wgsl. Evaluating in world space avoids camera pops.
    let phase_xz = (((x * 4 + z * 3) & 127) as f32) * (std::f32::consts::TAU / 128.);
    let gust = 0.48 + 0.40 * (phase_xz - 1.65 * out.time_sec).sin();
    let wind = (0.045 + 0.10 * gust) * (1. + 0.35 * out.rain_level + 0.3 * out.thunder_level);
    let mut draw = |kind: ParticleKind, y: f32, size: f32, half: f32, opacity: f32| {
        let dist = (horizontal + (y - y0).powi(2)).sqrt();
        let fade = ((radius - dist) * 0.32).clamp(0., 1.) * ((dist - 0.65) * 1.5).clamp(0., 1.);
        let alpha = fade * opacity * out.rain_level;
        if alpha < 0.015 || out.particles.len() >= MAX_PARTICLES {
            return;
        }
        out.particles.push(Particle {
            pos_world: [wx, f64::from(y), wz],
            vel: [0.8 * wind, half, 0.6 * wind],
            size,
            color_hdr: [0.40, 0.56, 0.75],
            alpha,
            kind,
            rot_rad: 0.,
            gravity: 0.,
            drag: 0.,
            age: 0.,
            lifetime: 1.,
            grow_rate: 0.,
            soft_fade: 0.,
        });
    };
    let half = 0.12 + 0.07 * sample(16);
    for i in 0..6 {
        let y = first + i as f32 * period;
        if y - half >= surface.top && y < y0 + radius {
            let near = horizontal < 12. && (y - y0).abs() < 2.8;
            let width = if near && sample(0) > 0.88 {
                0.022
            } else {
                0.009 + 0.005 * sample(8)
            };
            draw(ParticleKind::Rain, y, width, half, 0.38);
        }
    }
    // A ring or a short pixel splash starts as the tip reaches the surface.
    let elapsed = (surface.top + half - phase).rem_euclid(period) / speed;
    if surface.water && elapsed < 0.32 {
        draw(
            ParticleKind::Ripple,
            surface.top + 0.014,
            0.05 + 0.61 * elapsed,
            0.,
            0.58 * (1. - elapsed / 0.32),
        );
    } else if !surface.water && elapsed < 0.105 {
        let t = elapsed / 0.105;
        draw(
            ParticleKind::Splash,
            surface.top + 0.05 + 0.22 * t * (1. - t),
            0.047 + t * 0.044,
            0.,
            0.48 * (1. - t),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::math::DVec3;

    #[test]
    fn roofs_clip_whole_streaks_and_only_the_exposed_surface_splashes() {
        for water in [true, false] {
            let mut out = ExtractedVfx {
                rain_level: 1.,
                ..default()
            };
            for i in 0..120 {
                out.time_sec = i as f32 / 60.;
                streaks(
                    &mut out,
                    DVec3::new(-16., 1., 0.),
                    -17,
                    -2,
                    Surface { top: 4., water },
                    15.,
                );
            }
            assert!(out.particles.iter().any(|p| p.kind == ParticleKind::Rain));
            assert!(
                out.particles
                    .iter()
                    .all(|p| p.pos_world[1] - f64::from(p.vel[1]) >= 4.)
            );
            assert!(out.particles.iter().any(|p| p.kind == ParticleKind::Ripple) == water);
            assert!(out.particles.iter().any(|p| p.kind == ParticleKind::Splash) != water);
        }
    }

    #[test]
    fn rain_tilts_with_the_foliage_gust_and_stays_inside_the_cell() {
        let sample = |time| {
            let mut out = ExtractedVfx {
                rain_level: 1.,
                time_sec: time,
                ..default()
            };
            streaks(
                &mut out,
                DVec3::new(0., 2., 4.),
                0,
                1,
                Surface {
                    top: 0.,
                    water: false,
                },
                15.,
            );
            out.particles
                .into_iter()
                .find(|p| p.kind == ParticleKind::Rain)
                .unwrap()
        };
        let a = sample(0.);
        let b = sample(1.);
        assert!((a.vel[0] - b.vel[0]).abs() > 0.01);
        for drop in [a, b] {
            assert!(drop.vel[0] > 0. && drop.vel[2] > 0.);
            assert!((0.6 * drop.vel[0] - 0.8 * drop.vel[2]).abs() < 0.00001);
            assert!((0.04..0.96).contains(&drop.pos_world[0]));
            assert!((1.04..1.96).contains(&drop.pos_world[2]));
        }
    }

    #[test]
    fn moving_through_a_section_boundary_preserves_world_phase() {
        let drops = |eye_y: f64, t: f32| {
            let mut out = ExtractedVfx {
                rain_level: 1.,
                time_sec: t,
                ..default()
            };
            streaks(
                &mut out,
                DVec3::new(0., eye_y, 4.),
                0,
                1,
                Surface {
                    top: 0.,
                    water: false,
                },
                15.,
            );
            out.particles
                .into_iter()
                .filter(|p| p.kind == ParticleKind::Rain)
                .map(|p| p.pos_world[1])
                .collect::<Vec<_>>()
        };
        let original = drops(15.95, 2.);
        let moved = drops(16.05, 2.);
        let later = drops(16.05, 2.01);
        assert!(original.len() >= 2);
        for y in original.into_iter().filter(|y| (6.0..26.).contains(y)) {
            assert!(moved.contains(&y));
            assert!(later.iter().any(|v| (0.099..0.141).contains(&(y - v))));
        }
    }
}
