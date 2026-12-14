//! Run actual mixer and DSP without sharing a physical device or recording other apps.
use super::*;
use kira::{AudioManagerSettings, backend::Renderer};

pub(in crate::audio) struct Capture(pub(in crate::audio) Option<Renderer>);
impl Backend for Capture {
    type Settings = ();
    type Error = ();
    fn setup(_: (), _: usize) -> Result<(Self, u32), ()> {
        Ok((Self(None), 48000))
    }
    fn start(&mut self, renderer: Renderer) -> Result<(), ()> {
        self.0 = Some(renderer);
        Ok(())
    }
}

pub(in crate::audio) fn passage(
    spec: &str,
    rpm: f32,
    flyby: bool,
    configure: impl FnOnce(&mut super::super::environment::Bus),
) -> Vec<f32> {
    let mut m = AudioManager::<Capture>::new(AudioManagerSettings::default()).unwrap();
    let mut room = super::super::environment::Bus::install(&mut m).unwrap();
    configure(&mut room);
    let mut field = Field::default();
    let mut channel = None;
    let clip = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../client/src/main/resources/assets/sector0/sounds")
        .join(super::super::rotor_clip(spec));
    let data = StaticSoundData::from_file(clip).unwrap();
    let mut samples = Vec::new();
    for frame in 0..400 {
        let t = f64::from(frame) / 50.;
        let (origin, vel) = if flyby {
            (DVec3::new(108., 8., 8.), DVec3::new(-27., 0., 0.))
        } else {
            (DVec3::new(0., 2., 11.), DVec3::ZERO)
        };
        if t < 7.6 {
            field.emit(t, 4, spec, origin + vel * t, vel, rpm);
        }
        let voices = field.listen(t, DVec3::ZERO, 0., false, |a, b| {
            if !flyby && (2.5..5.25).contains(&t) {
                trace(a, b, |c| if c.z == 5 { 1. } else { 0. })
            } else {
                0.
            }
        });
        if let Some(&v) = voices.first() {
            if channel.is_none() {
                channel = Some(Channel::start(&mut m, &data, v, Some(&room)).unwrap());
            }
            channel.as_mut().unwrap().apply(v);
        } else {
            channel = None;
        }
        let renderer = m.backend_mut().0.as_mut().unwrap();
        renderer.on_start_processing();
        let mut output = [0.; 1920];
        renderer.process(&mut output, 2);
        samples.extend(output);
    }
    assert!(samples.iter().all(|v| v.is_finite() && v.abs() <= 1.));
    samples
}
fn power(samples: &[f32], start: usize, ear: usize) -> f32 {
    samples[start * 96000..(start + 1) * 96000]
        .iter()
        .skip(ear)
        .step_by(2)
        .map(|v| v * v)
        .sum::<f32>()
        / 48000.
}
#[test]
fn recorded_loop_reaches_both_ears_with_delay_and_occlusion() {
    let flight = passage("fpv_quad_10", 9000., true, |_| {});
    let wall = passage("mavic_3t", 6600., false, |_| {});
    assert!(flight[..24000].iter().all(|v| v.abs() < 1e-6));
    assert!(power(&flight, 1, 0) > power(&flight, 1, 1) * 3.);
    assert!(power(&flight, 6, 1) > power(&flight, 6, 0) * 3.);
    assert!(power(&flight, 4, 0) > power(&flight, 6, 0));
    assert!(power(&wall, 1, 0) > power(&wall, 3, 0) * 2.);
    assert!(power(&wall, 6, 0) > power(&wall, 4, 0) * 2.);
    if let Some(dir) = std::env::var_os("SECTOR0_QA_AUDIO_DIR") {
        for (name, pcm) in [
            ("flight", flight),
            ("wall", wall),
            ("glider", passage("rq20_puma", 7500., true, |_| {})),
        ] {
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
