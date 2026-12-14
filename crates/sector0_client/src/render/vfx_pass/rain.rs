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
    pub(in crate::render) snowy: bool,
}

type Tile = [Option<Surface>; 256];

#[derive(Default, Resource)]
pub(super) struct Roofs(HashMap<ColumnPos, Tile>);

impl Roofs {
    fn surface_at(&self, x: i32, z: i32) -> Option<Surface> {
        let pos = ColumnPos::new(x.div_euclid(16), z.div_euclid(16));
        let idx = (z.rem_euclid(16) * 16 + x.rem_euclid(16)) as usize;
        *self.0.get(&pos)?.get(idx)?
    }

    fn is_column_snowy(&self, x: i32, z: i32, surface: Surface) -> bool {
        if surface.snowy {
            return true;
        }
        // Let roofs, trees, or stairs sitting inside a snow patch receive snow instead of rain.
        const OFFSETS: [(i32, i32); 8] = [
            (-2, 0),
            (2, 0),
            (0, -2),
            (0, 2),
            (-4, 0),
            (4, 0),
            (0, -4),
            (0, 4),
        ];
        OFFSETS
            .iter()
            .any(|&(dx, dz)| self.surface_at(x + dx, z + dz).is_some_and(|s| s.snowy))
    }
}

/// Identifies snowy/icy blocks and returns `(is_snowy, optional_snow_layer_height)`.
pub(in crate::render) fn is_snowy_block(
    blocks: &Blocks,
    id: mcrs_voxel::BlockStateId,
) -> (bool, f32) {
    let Some(entry) = blocks.owner(id) else {
        return (false, 0.0);
    };
    let name = entry.identifier.as_str();
    let short = name.rsplit(':').next().unwrap_or(name);
    if short == "snow" {
        let layers = entry
            .value_of(id, "layers")
            .and_then(|v| {
                (1u8..=8).find(|&n| {
                    let s = [b'0' + n];
                    std::str::from_utf8(&s).is_ok_and(|txt| v.renders_to(txt))
                })
            })
            .unwrap_or(1);
        return (true, f32::from(layers) / 8.0);
    }
    if matches!(
        short,
        "snow_block" | "powder_snow" | "ice" | "packed_ice" | "blue_ice" | "frosted_ice"
    ) {
        return (true, 0.0);
    }
    let snowy_prop = entry
        .value_of(id, "snowy")
        .is_some_and(|v| v.renders_to("true"));
    (snowy_prop, 0.0)
}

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
                let (snowy, snow_layer_h) = is_snowy_block(blocks, id);
                // Use the collision shape for transparent roofs and partial
                // blocks. Top and bottom slabs must end rain at different Y.
                let solid_height = blocks
                    .shape(state.collision_shape)
                    .iter()
                    .map(|b| b.max.y)
                    .fold(0.0_f32, f32::max)
                    .max(snow_layer_h);
                let water = solid_height < 0.88
                    && state.fluid.is_some_and(|f| f.fluid == Fluid::Water.id());
                if !water && solid_height <= 0. {
                    continue;
                }
                let depth = if water { 0.88 } else { solid_height };
                *dst = Some(Surface {
                    top: (sy * 16 + i32::from(y)) as f32 + depth,
                    water,
                    snowy,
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
    mut atmosphere: ResMut<super::Sector0AtmosphereState>,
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
        atmosphere.set_snow_cover_target(0.0);
        return;
    };
    if blocks.is_changed() {
        roofs.0.clear();
    }
    let center = origin.section;
    roofs
        .0
        .retain(|p, _| p.x.abs_diff(center.x) <= 1 && p.z.abs_diff(center.z) <= 1);
    let range = if atmosphere.rain_level > 0.02 { 1 } else { 0 };
    for z in center.z - range..=center.z + range {
        for x in center.x - range..=center.x + range {
            let pos = ColumnPos::new(x, z);
            if let Some(col) = columns.get(pos) {
                roofs.0.entry(pos).or_insert_with(|| scan(col, &blocks));
            }
        }
    }
    let cam = origin.section.as_dvec3() * 16.0 + origin.offset.as_dvec3();
    if cam.is_finite() {
        let cx = cam.x.floor() as i32;
        let cz = cam.z.floor() as i32;
        let mut total = 0u32;
        let mut snowy = 0u32;
        for dz in (-10..=10).step_by(2) {
            for dx in (-10..=10).step_by(2) {
                if let Some(s) = roofs.surface_at(cx + dx, cz + dz) {
                    total += 1;
                    if s.snowy {
                        snowy += 1;
                    }
                }
            }
        }
        let frac = if total > 0 {
            snowy as f32 / total as f32
        } else {
            0.0
        };
        atmosphere.set_snow_cover_target((frac * 2.2).clamp(0.0, 1.0));
    }
}

pub(super) fn precipitation_radius(preset: Sector0ShaderPreset) -> i32 {
    match preset {
        Sector0ShaderPreset::High => 15,
        Sector0ShaderPreset::Medium => 12,
        _ => 9,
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
    let radius = precipitation_radius(out.config.preset);
    let low = out.config.preset == Sector0ShaderPreset::Low;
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
            if let Some(surface) = roofs.surface_at(x, z) {
                if roofs.is_column_snowy(x, z, surface) {
                    emit_snow_column_with_lookup(
                        out,
                        center,
                        x,
                        z,
                        radius as f32,
                        low,
                        |qx, qz| roofs.surface_at(qx, qz),
                    );
                } else {
                    streaks(out, center, x, z, surface, radius as f32);
                }
            }
        }
    }
}

#[cfg(test)]
pub(super) fn emit_snow_column(
    out: &mut ExtractedVfx,
    eye: bevy::math::DVec3,
    x: i32,
    z: i32,
    surface: Surface,
    radius: f32,
    low: bool,
) {
    emit_snow_column_with_lookup(out, eye, x, z, radius, low, |_, _| Some(surface));
}

fn emit_snow_column_with_lookup(
    out: &mut ExtractedVfx,
    eye: bevy::math::DVec3,
    x: i32,
    z: i32,
    radius: f32,
    low: bool,
    lookup: impl Fn(i32, i32) -> Option<Surface>,
) {
    // Low preset halves snow particle density while atmosphere preserves overall blizzard visibility.
    if low && ((x + z) & 1) != 0 {
        return;
    }
    let h = hash(x, z);
    let sample = |bits: u32| ((h >> bits) & 255) as f32 / 255.0;
    let dx = 0.12 + sample(0) * 0.76;
    let dz = 0.12 + sample(8) * 0.76;

    // Shared +X/+Z wind direction and gust phase with foliage.wgsl and rain streaks.
    let phase_xz = (((x * 4 + z * 3) & 127) as f32) * (std::f32::consts::TAU / 128.0);
    let gust = 0.48 + 0.40 * (phase_xz - 1.65 * out.time_sec).sin();
    let blizzard = out.thunder_level.clamp(0.0, 1.0);
    let lateral = (0.35 + 0.50 * gust) * (1.0 + 3.2 * blizzard);
    let fall_speed = 1.45 + sample(16) * 0.85 + 1.25 * blizzard;
    let period = 5.4_f32;
    let phase = (sample(24) * period - out.time_sec * fall_speed).rem_euclid(period);
    let y0 = eye.y as f32;
    let first = phase + ((y0 - radius - phase) / period).ceil() * period;

    let span = f64::from((radius * 2.0).max(4.0));
    let drift_travel = f64::from(out.time_sec * lateral * (0.45 + 0.55 * blizzard));
    let wrap_around = |raw: f64, center: f64| -> f64 {
        let lo = center - span * 0.5;
        lo + (raw - lo).rem_euclid(span)
    };

    for i in 0..6 {
        let y = first + i as f32 * period;
        if y >= y0 + radius {
            continue;
        }
        let sway_amp = 0.24 * (1.0 - 0.55 * blizzard);
        let sway_x = (y * 0.85 + sample(0) * std::f32::consts::TAU).sin() * sway_amp;
        let sway_z = (y * 0.72 + sample(8) * std::f32::consts::TAU).cos() * sway_amp;
        let wx = wrap_around(
            f64::from(x) + f64::from(dx) + 0.8 * drift_travel + f64::from(sway_x),
            eye.x,
        );
        let wz = wrap_around(
            f64::from(z) + f64::from(dz) + 0.6 * drift_travel + f64::from(sway_z),
            eye.z,
        );
        let Some(live_surf) = lookup(wx.floor() as i32, wz.floor() as i32) else {
            continue;
        };
        let horiz_sq = ((wx - eye.x).powi(2) + (wz - eye.z).powi(2)) as f32;
        let near = horiz_sq < 30.25; // < 5.5m: sparse large flakes; >= 5.5m: fine mid layer
        if near && sample((i as u32 * 5) % 24) < if low { 0.74 } else { 0.44 } {
            continue;
        }
        let size = if near {
            0.052 + 0.026 * sample(8)
        } else {
            0.022 + 0.015 * sample(16)
        };
        // Strict roof/slab clipping against the live column beneath the drifting flake.
        if y - size < live_surf.top {
            continue;
        }
        let dist = (horiz_sq + (y - y0).powi(2)).sqrt();
        let fade = ((radius - dist) * 0.28).clamp(0.0, 1.0) * ((dist - 0.75) * 1.35).clamp(0.0, 1.0);
        let opacity = if near { 0.86 } else { 0.62 + 0.22 * blizzard };
        let alpha = fade * opacity * out.rain_level;
        if alpha < 0.015 || out.particles.len() >= MAX_PARTICLES {
            continue;
        }
        out.particles.push(Particle {
            pos_world: [wx, f64::from(y), wz],
            vel: [0.8 * lateral, -fall_speed, 0.6 * lateral],
            size,
            color_hdr: [0.95, 0.98, 1.04],
            alpha,
            kind: ParticleKind::Snow,
            rot_rad: sample(24) * std::f32::consts::TAU,
            gravity: 0.0,
            drag: 0.0,
            age: 0.0,
            lifetime: 1.0,
            grow_rate: 0.0,
            soft_fade: 0.0,
        });
    }

    // Blizzard ground blowing snow (позёмка) skimming exposed snowy surfaces along [0.8, 0.6].
    if blizzard > 0.15 && sample(16) > if low { 0.80 } else { 0.56 } {
        let blow_travel = f64::from(out.time_sec * lateral * 1.45);
        let bwx = wrap_around(f64::from(x) + f64::from(dx) + 0.8 * blow_travel, eye.x);
        let bwz = wrap_around(f64::from(z) + f64::from(dz) + 0.6 * blow_travel, eye.z);
        if let Some(live_surf) = lookup(bwx.floor() as i32, bwz.floor() as i32)
            && live_surf.snowy
        {
            let by = live_surf.top + 0.18 + sample(8) * 0.82;
            let horiz_sq = ((bwx - eye.x).powi(2) + (bwz - eye.z).powi(2)) as f32;
            let dist = (horiz_sq + (by - y0).powi(2)).sqrt();
            let fade =
                ((radius - dist) * 0.28).clamp(0.0, 1.0) * ((dist - 0.85) * 1.2).clamp(0.0, 1.0);
            let alpha = fade * (0.28 + 0.34 * blizzard) * out.rain_level;
            if alpha >= 0.015 && out.particles.len() < MAX_PARTICLES {
                out.particles.push(Particle {
                    pos_world: [bwx, f64::from(by), bwz],
                    vel: [0.8 * lateral, -0.05, 0.6 * lateral],
                    size: 0.052 + 0.036 * sample(0),
                    color_hdr: [0.82, 0.88, 0.96],
                    alpha,
                    kind: ParticleKind::Snow,
                    rot_rad: 0.0,
                    gravity: 0.0,
                    drag: 0.0,
                    age: 0.0,
                    lifetime: 1.0,
                    grow_rate: 0.36 + 0.26 * sample(8),
                    soft_fade: 0.18,
                });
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
                    Surface {
                        top: 4.,
                        water,
                        snowy: false,
                    },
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
                    snowy: false,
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
                    snowy: false,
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

    #[test]
    fn snow_layers_clip_under_roofs_blizzard_adds_drift_and_low_reduces_particles() {
        let emit_field = |preset: Sector0ShaderPreset, thunder: f32, roof_top: f32| {
            let mut out = ExtractedVfx {
                rain_level: 1.0,
                thunder_level: thunder,
                time_sec: 1.5,
                ..default()
            };
            out.config.preset = preset;
            let eye = DVec3::new(0.5, 2.0, 0.5);
            let radius = precipitation_radius(preset);
            for dz in -radius..=radius {
                for dx in -radius..=radius {
                    if dx * dx + dz * dz > radius * radius {
                        continue;
                    }
                    emit_snow_column(
                        &mut out,
                        eye,
                        dx,
                        dz,
                        Surface {
                            top: roof_top,
                            water: false,
                            snowy: true,
                        },
                        radius as f32,
                        preset == Sector0ShaderPreset::Low,
                    );
                }
            }
            out.particles
        };

        // Roof at y=6.0 completely prevents precipitation below y=6.0.
        let sheltered = emit_field(Sector0ShaderPreset::High, 1.0, 6.0);
        assert!(sheltered.iter().all(|p| p.kind == ParticleKind::Snow));
        assert!(
            sheltered
                .iter()
                .all(|p| p.pos_world[1] - f64::from(p.size) >= 5.95)
        );

        // Open ground at y=0.0: snowfall has larger near flakes than fine mid-layer flakes.
        let gentle = emit_field(Sector0ShaderPreset::High, 0.0, 0.0);
        assert!(gentle.iter().all(|p| p.kind == ParticleKind::Snow));
        let near_max = gentle
            .iter()
            .filter(|p| {
                let dx = p.pos_world[0] - 0.5;
                let dz = p.pos_world[2] - 0.5;
                dx * dx + dz * dz < 25.0
            })
            .map(|p| p.size)
            .fold(0.0_f32, f32::max);
        let mid_avg: Vec<f32> = gentle
            .iter()
            .filter(|p| {
                let dx = p.pos_world[0] - 0.5;
                let dz = p.pos_world[2] - 0.5;
                dx * dx + dz * dz > 64.0
            })
            .map(|p| p.size)
            .collect();
        assert!(!mid_avg.is_empty());
        let mid_mean = mid_avg.iter().sum::<f32>() / mid_avg.len() as f32;
        assert!(near_max > mid_mean * 1.4, "near_max={near_max} mid_mean={mid_mean}");

        // Blizzard adds stronger lateral drift AND ground blowing snow (soft_fade > 0.05).
        let blizzard = emit_field(Sector0ShaderPreset::High, 1.0, 0.0);
        let blowing_count = blizzard.iter().filter(|p| p.soft_fade > 0.05).count();
        assert!(blowing_count > 10, "expected ground blowing snow in blizzard");
        assert!(
            blizzard
                .iter()
                .filter(|p| p.soft_fade > 0.05)
                .all(|p| p.pos_world[1] >= 0.05 && p.pos_world[1] <= 1.35)
        );
        let max_drift_gentle = gentle.iter().map(|p| p.vel[0].abs()).fold(0.0_f32, f32::max);
        let max_drift_blizz = blizzard.iter().map(|p| p.vel[0].abs()).fold(0.0_f32, f32::max);
        assert!(max_drift_blizz > max_drift_gentle * 1.5);

        // Low preset uses significantly fewer particles than High while keeping visibility via atmosphere.
        let low = emit_field(Sector0ShaderPreset::Low, 1.0, 0.0);
        assert!(!low.is_empty() && low.len() * 2 < blizzard.len());
    }
}
