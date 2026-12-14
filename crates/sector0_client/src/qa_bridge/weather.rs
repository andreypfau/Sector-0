use crate::render::decal_pass::Sector0DecalStore;
use crate::render::vfx_pass::{MAX_PARTICLES, Particle, ParticleKind};

use crate::render::decal_pass::DecalKind;
use bevy::prelude::Resource;
use std::sync::Mutex;

#[derive(Default, Copy, Clone, serde::Serialize)]
pub(super) struct WeatherFrame {
    frame: u64,
    total: usize,
    omitted: usize,
    min_snow_y: Option<f64>,
    flakes: usize,
    blowing: usize,
    rain: usize,
    capacity: usize,
}

/// The world pool does not include weather. Observe the last extraction for
/// local QA sessions only, after the precipitation pass appended its instances.
#[derive(Resource, Default)]
pub(crate) struct WeatherProbe(Mutex<WeatherFrame>);

impl WeatherProbe {
    pub(crate) fn publish(&self, particles: &[Particle], capacity: usize) {
        let mut frame = WeatherFrame {
            total: particles.len().min(MAX_PARTICLES),
            omitted: particles.len().saturating_sub(MAX_PARTICLES),
            capacity,
            ..WeatherFrame::default()
        };
        for p in particles.iter().take(MAX_PARTICLES) {
            if matches!(p.kind, ParticleKind::Snow) {
                let [_, y, _] = p.pos_world;
                frame.min_snow_y = Some(frame.min_snow_y.map_or(y, |lo| lo.min(y)));
            }
            match p.kind {
                ParticleKind::Snow if p.soft_fade > 0.05 => frame.blowing += 1,
                ParticleKind::Snow => frame.flakes += 1,
                ParticleKind::Rain => frame.rain += 1,
                _ => {}
            }
        }
        if let Ok(mut last) = self.0.lock() {
            frame.frame = last.frame.wrapping_add(1);
            *last = frame;
        }
    }

    pub(super) fn snapshot(&self) -> WeatherFrame {
        self.0.lock().map(|f| *f).unwrap_or_default()
    }
}

pub(super) fn footprints(store: &Sector0DecalStore) -> [usize; 2] {
    let (mut left, mut right) = (0, 0);
    for d in &store.decals {
        if d.kind == DecalKind::SnowFootprint {
            if d.is_right_foot() {
                right += 1;
            } else {
                left += 1;
            }
        }
    }
    [left, right]
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::prelude::IVec3;

    fn particle(kind: ParticleKind, soft_fade: f32) -> Particle {
        Particle {
            kind,
            soft_fade,
            pos_world: [0.; 3],
            vel: [0.; 3],
            size: 0.1,
            color_hdr: [1.; 3],
            alpha: 1.,
            rot_rad: 0.,
            gravity: 0.,
            drag: 0.,
            age: 0.,
            lifetime: 1.,
            grow_rate: 0.,
        }
    }

    #[test]
    fn only_count_submitted_weather_and_report_a_clean_frame_after_clearing() {
        let probe = WeatherProbe::default();
        let mut particles = vec![particle(ParticleKind::Smoke, 0.3); MAX_PARTICLES - 3];
        particles.extend([
            particle(ParticleKind::Snow, 0.),
            particle(ParticleKind::Snow, 0.18),
            particle(ParticleKind::Rain, 0.),
            particle(ParticleKind::Snow, 0.),
        ]);
        probe.publish(&particles, particles.capacity());
        let frame = probe.snapshot();
        assert_eq!((frame.flakes, frame.blowing, frame.rain), (1, 1, 1));
        assert_eq!(frame.total, MAX_PARTICLES);
        assert_eq!(frame.omitted, 1);
        probe.publish(&[], particles.capacity());
        let next = probe.snapshot();
        assert!(next.frame > frame.frame);
        assert_eq!(
            (next.total, next.flakes, next.blowing, next.rain),
            (0, 0, 0, 0)
        );
    }

    #[test]
    fn footprint_totals_ignore_other_decals_and_separate_boot_sides() {
        let mut store = Sector0DecalStore::default();
        for right in [true, true, false, true] {
            store.push_snow_footprint([0.; 3], 0., right, IVec3::ZERO, false);
        }
        store.decals[0].kind = DecalKind::TrackMark;
        assert_eq!(footprints(&store), [1, 2]);
        store.tick_footprints(50., 0.);
        assert_eq!(footprints(&store), [0, 0]);
    }
}
