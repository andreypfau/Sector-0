//! Paired renders through the same propagation and room paths used in play.
use super::{Bus, Cache, propagation};
use crate::audio::{propagation::capture::Capture, rotor_clip};
use glam::{DVec3, IVec3};
use kira::{AudioManager, AudioManagerSettings, sound::static_sound::StaticSoundData};

fn scene(cell: IVec3, closed: bool) -> Option<(&'static str, f32)> {
    let IVec3 { x, y, z } = cell;
    if x == 3 && z == 0 && (0..2).contains(&y) {
        return closed.then_some(("oak_door", 0.65));
    }
    (x.abs() <= 3
        && z.abs() <= 3
        && (0..=4).contains(&y)
        && (x.abs() == 3 || z.abs() == 3 || y == 4))
        .then_some(("stone", 1.))
}

fn render(wet: bool) -> Vec<f32> {
    let mut mixer = AudioManager::<Capture>::new(AudioManagerSettings::default()).unwrap();
    let mut room = Bus::install(&mut mixer).unwrap();
    let spec = "mavic_3t";
    let clip = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../client/src/main/resources/assets/sector0/sounds")
        .join(rotor_clip(spec));
    let data = StaticSoundData::from_file(clip).unwrap();
    let mut field = propagation::Field::default();
    let mut cache = Cache::default();
    let mut channel = None;
    let mut samples = Vec::with_capacity(700 * 960);
    let mut starts = 0;
    for frame in 0..700 {
        let t = f64::from(frame) * 0.01;
        let ear = DVec3::new(7.5 - 3.5 * (t - 1.).clamp(0., 2.), 1.62, 0.5);
        let source = DVec3::new(18.5 - 1.6 * t, 1.62, 0.5);
        let closed = (400..500).contains(&frame);
        if frame == 400 || frame == 500 {
            cache.dirty = true;
        }
        let yaw = 180. * ((t - 5.3) / 0.4).clamp(0., 1.) as f32;
        let profile = cache.sample(t, ear, yaw, |cell| scene(cell, closed).map(|s| s.0));
        room.profile(profile);
        if frame < 600 {
            field.emit(t, 4, spec, source, DVec3::X * -1.6, 6600.);
        }
        let voices = field.listen(t, ear, yaw, false, |a, b| {
            let mut covered = 0.;
            propagation::walk(a, b, |cell, _, length| {
                covered += length * scene(cell, closed).map_or(0., |s| s.1);
                false
            });
            covered
        });
        if let Some(&v) = voices.first() {
            if channel.is_none() {
                channel = Some(
                    propagation::Channel::start(&mut mixer, &data, v, wet.then_some(&room))
                        .unwrap(),
                );
                starts += 1;
            }
            // Source approaches while the listener walks away. A moving
            // emission point requires one retarded time and one pitch shift.
            let travel = (source.x - ear.x) / (343. - 1.6);
            // After emission stops, History holds only the final sample (5.99 s)
            // for up to 12 ms after arrival. Never extrapolate a later sample.
            let expected = travel.max(t - 5.99);
            assert!(expected - travel < 0.012);
            assert!(
                (f64::from(v.delay) - expected).abs() < 1e-5,
                "frame {frame}: got {}, expected {expected}",
                v.delay
            );
            if matches!(frame, 190 | 450 | 550) {
                let speed = if frame == 190 { -3.5 } else { 0. };
                assert!((v.pitch - (343. + speed) / (343. - 1.6)).abs() < 0.0001);
                assert!((v.cover - if closed { 0.65 } else { 0. }).abs() < 1e-4);
            }
            channel.as_mut().unwrap().apply(v);
        } else {
            channel = None;
        }
        let renderer = mixer.backend_mut().0.as_mut().unwrap();
        renderer.on_start_processing();
        let mut out = [0.; 960];
        renderer.process(&mut out, 2);
        samples.extend(out);
    }
    assert_eq!(starts, 1, "door transitions must not restart the loop");
    assert!(samples.iter().all(|v| v.is_finite() && v.abs() < 1.));
    samples
}

#[test]
fn moving_source_keeps_one_direct_path_across_the_threshold() {
    let dry = render(false);
    let mix = render(true);
    let onset = |pcm: &[f32]| pcm.iter().position(|v| v.abs() > 0.000001).unwrap();
    assert_eq!(onset(&dry), onset(&mix));
    let energy = |from: usize, to: usize, residual: bool| {
        let span = from * 96..to * 96;
        mix[span.clone()]
            .iter()
            .zip(&dry[span])
            .map(|(a, b)| if residual { (a - b).powi(2) } else { a * a })
            .sum::<f32>()
    };
    assert!(energy(4200, 4950, false) < 0.5 * energy(3200, 3950, false));
    assert!(energy(5200, 5950, false) > 2. * energy(4200, 4950, false));
    let room = energy(3200, 3950, true);
    assert!(room > 0. && room < 0.05 * energy(3200, 3950, false));
    assert!(energy(6200, 6400, true) > energy(6800, 7000, true));
    if let Some(dir) = std::env::var_os("SECTOR0_QA_AUDIO_DIR") {
        for (name, pcm) in [("threshold_dry", dry), ("threshold_room", mix)] {
            std::fs::write(
                std::path::Path::new(&dir).join(format!("{name}.f32le")),
                pcm.into_iter()
                    .flat_map(f32::to_le_bytes)
                    .collect::<Vec<_>>(),
            )
            .unwrap();
        }
    }
}
