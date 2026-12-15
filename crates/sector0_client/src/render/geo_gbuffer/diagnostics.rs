//! Offline QA only. Read the actual world skin instance after pose blending,
//! flinch and the GPU bone offset have all been applied. Never use a shadow
//! duplicate or the cropped first-person arms as the world pose.
use super::{GeoInstanceGpu, peer_draw::PeerDraw};
use crate::render::hud_2d::HudBatch;
use crate::vehicle::reticle::project_relative_to_screen as project;
use bevy::prelude::Resource;
use glam::{Mat4, Vec3};
use sector0_medical::body_pose::{Frames, RINGS};
use sector0_weapons::PlayerStance;
use std::sync::{Arc, Mutex};

#[derive(Resource, Default, Clone)]
pub struct PoseProbe(Arc<Mutex<Vec<Sample>>>);

#[derive(Clone, Copy, Default)]
pub(super) struct ProbeInfo {
    pub stance: u8,
    pub session: u32,
    pub elapsed: u16,
    pub duration: u16,
}

struct Sample {
    info: ProbeInfo,
    stamp: Option<super::movement::Stamp>,
    id: u32,
    phase: f32,
    weight: f32,
    section: [i32; 3],
    matrix: Mat4,
    capture: Capture,
}

struct Capture {
    joints: [Vec3; RINGS],
    frames: Frames,
    slim: bool,
    root: Mat4,
    stance: PlayerStance,
}

impl PoseProbe {
    pub(super) fn record(
        &self,
        peers: &[PeerDraw],
        instances: &[GeoInstanceGpu],
        bones: &[[[f32; 4]; 4]],
        clip: Mat4,
        section: [i32; 3],
        metadata: &std::collections::HashMap<u32, ProbeInfo>,
    ) {
        let Ok(mut samples) = self.0.lock() else {
            return;
        };
        samples.clear();
        for peer in peers {
            let action = peer.pose.treatment;
            let stamp = peer.pose.stamp;
            if (action.is_none() && stamp.is_none()) || peer.fallen.is_some() {
                continue;
            }
            if peer
                .local
                .as_ref()
                .is_some_and(|l| !matches!(l.view, super::local::View::World))
            {
                continue;
            }
            let key = 0x8100_0000 | (peer.entity & 0x00ff_ffff);
            let Some(instance) = instances.iter().find(|i| i.meta[3] == key) else {
                continue;
            };
            let root = Mat4::from_cols_array_2d(&instance.hull_from_model);
            let Some(mut capture) =
                Capture::read(root, instance.meta[0] as usize, bones, clip, peer.skin.slim)
            else {
                continue;
            };
            let info = metadata.get(&peer.entity).copied().unwrap_or_default();
            capture.stance =
                PlayerStance::from_wire_tag(info.stance).unwrap_or(PlayerStance::Standing);
            samples.push(Sample {
                info,
                id: peer.entity,
                stamp,
                phase: action.map_or(peer.pose.phase, |a| a.motion.progress),
                weight: action.map_or(peer.pose.progress, |a| a.motion.weight),
                section,
                matrix: clip,
                capture,
            });
            if samples.len() >= 4 {
                break;
            }
        }
    }

    pub(crate) fn snapshot(&self) -> serde_json::Value {
        let Ok(samples) = self.0.lock() else {
            return serde_json::Value::Null;
        };
        serde_json::Value::Array(samples.iter().filter(|s|s.stamp.is_none()).map(|s| {
            let origin=glam::DVec3::from_array(s.section.map(f64::from))*16.;
            serde_json::json!({
                "clip":s.matrix.to_cols_array(), "section":s.section, "slim":s.capture.slim,
                "session":s.info.session, "snapshot_tick":s.info.elapsed, "duration":s.info.duration,
                "actor":s.id,"phase":s.phase,"weight":s.weight,"stance":s.capture.stance.wire_tag(),
                "world":s.capture.joints.map(|p|(origin+p.as_dvec3()).to_array()),
                "core_axes":s.capture.frames.iter().take(5).map(|m|
                    [m.x_axis.truncate().to_array(),m.z_axis.truncate().to_array()]
                ).collect::<Vec<_>>(),
                "screen_uv":s.capture.joints.map(|p|project(p,s.matrix,1.,1.)),
                "feet":(origin+s.capture.root.w_axis.truncate().as_dvec3()).to_array()
            })
        }).collect())
    }

    pub(crate) fn movement(&self) -> serde_json::Value {
        let Ok(samples) = self.0.lock() else {
            return serde_json::Value::Null;
        };
        serde_json::Value::Array(samples.iter().filter_map(|s| {
            let time=s.stamp?;
            let origin=s.capture.root.w_axis.truncate();
            let world=glam::DVec3::from_array(s.section.map(f64::from))*16.;
            // The planted edge, not the centre of the ankle, must
            // remain stationary during heel strike and toe-off.
            let soles = [13,16].map(|i| {
                let foot = s.capture.frames[i];
                [-0.125,0.125].map(|z| (foot.transform_point3(Vec3::Z*z)-origin).to_array())
            });
            Some(serde_json::json!({
                "actor":s.id,"from":time.from,"tick":time.tick,"alpha":time.blend,
                "action":time.action,"phase":s.phase,"progress":s.weight,"slim":s.capture.slim,
                "feet":(world+origin.as_dvec3()).to_array(),
                "points":s.capture.joints.map(|p|(p-origin).to_array()),
                "soles":soles
            }))
        }).collect())
    }

    pub(crate) fn draw(&self, batch: &mut HudBatch, w: f32, h: f32) {
        let Ok(samples) = self.0.lock() else { return };
        for s in samples.iter().filter(|s| s.stamp.is_none()) {
            s.capture.draw(batch, s.matrix, w, h);
        }
    }
}

impl Capture {
    fn read(
        root: Mat4,
        offset: usize,
        bones: &[[[f32; 4]; 4]],
        clip: Mat4,
        slim: bool,
    ) -> Option<Self> {
        let slice = bones.get(offset..offset.checked_add(RINGS)?)?;
        let mut frames = [Mat4::IDENTITY; RINGS];
        for (frame, matrix) in frames.iter_mut().zip(slice) {
            *frame = root * Mat4::from_cols_array_2d(matrix);
            if !frame.is_finite() {
                return None;
            }
        }
        let joints = frames.map(|m| m.w_axis.truncate());
        let (x, y) = project(joints[3], clip, 1., 1.)?;
        if !(0. ..=1.).contains(&x) || !(0. ..=1.).contains(&y) {
            return None;
        }
        Some(Self {
            joints,
            frames,
            slim,
            root,
            stance: PlayerStance::Standing,
        })
    }

    fn draw(&self, b: &mut HudBatch, clip: Mat4, w: f32, h: f32) {
        let px = |p| project(p, clip, w, h);
        let mut edge = |a: Vec3, z: Vec3, t: f32, color: [f32; 4]| {
            if let (Some((ax, ay)), Some((zx, zy))) = (px(a), px(z)) {
                b.line(ax, ay, zx, zy, t, color);
            }
        };
        let mut wire = |a: Mat4, z: Mat4, x: f32, d: f32, c: [f32; 4]| {
            let corners = [
                Vec3::new(x, 0., d),
                Vec3::new(-x, 0., d),
                Vec3::new(-x, 0., -d),
                Vec3::new(x, 0., -d),
            ];
            for (p, q) in corners.into_iter().zip(corners.into_iter().cycle().skip(1)) {
                edge(a.transform_point3(p), a.transform_point3(q), 1.0, c);
                edge(z.transform_point3(p), z.transform_point3(q), 1.0, c);
                edge(a.transform_point3(p), z.transform_point3(p), 1.0, c);
            }
        };
        // Current stance envelope used for an upright player. It stays
        // axis-aligned even when the head or torso turns. The prone box
        // instead follows the avatar, with forward along model -Z.
        let (base, height, depth) = if self.stance == PlayerStance::Prone {
            (
                self.root * Mat4::from_translation(Vec3::Z * 0.10),
                0.56,
                0.85,
            )
        } else {
            (
                Mat4::from_translation(self.root.w_axis.truncate()),
                self.stance.hitbox_height_m(),
                0.36,
            )
        };
        wire(
            base,
            base * Mat4::from_translation(Vec3::Y * height),
            0.36,
            depth,
            [1., 0.58, 0.14, 0.83],
        );
        for (start, end, half_width, depth) in [
            (0, 1, 0.25, 0.25),
            (2, 4, 0.25, 0.125),
            (5, 7, if self.slim { 0.09375 } else { 0.125 }, 0.125),
            (8, 10, if self.slim { 0.09375 } else { 0.125 }, 0.125),
            (11, 13, 0.125, 0.125),
            (14, 16, 0.125, 0.125),
        ] {
            if let Some(frames) = self.frames.get(start..=end) {
                for pair in frames.windows(2) {
                    if let [a, z] = pair {
                        wire(*a, *z, half_width, depth, [0.14, 0.94, 1., 0.68]);
                    }
                }
            }
        }
        for (a, z) in [
            (0, 1),
            (2, 3),
            (3, 4),
            (2, 5),
            (5, 6),
            (6, 7),
            (2, 8),
            (8, 9),
            (9, 10),
            (4, 11),
            (11, 12),
            (12, 13),
            (4, 14),
            (14, 15),
            (15, 16),
        ] {
            if let (Some(a), Some(z)) = (self.joints.get(a), self.joints.get(z)) {
                edge(*a, *z, 2., [0.95, 1., 0.9, 0.9]);
            }
        }
        for (i, p) in self.joints.iter().enumerate() {
            if let Some((x, y)) = px(*p) {
                let key = matches!(i, 7 | 10 | 12 | 15);
                let r = if key { 4. } else { 2. };
                b.rect(
                    x - r - 1.,
                    y - r - 1.,
                    r * 2. + 2.,
                    r * 2. + 2.,
                    [0.03, 0.06, 0.08, 0.92],
                );
                b.rect(
                    x - r,
                    y - r,
                    r * 2.,
                    r * 2.,
                    if key { [1., 0.33, 0.52, 1.] } else { [1.; 4] },
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sector0_medical::body_pose::BaseMotion;
    #[test]
    fn pose_capture_reads_actual_bone_offset_and_clips_invalid_data() {
        let root = Mat4::from_translation(Vec3::new(0.3, -0.5, -2.));
        let body = BaseMotion::default().solve(None);
        let mut packed = vec![Mat4::ZERO.to_cols_array_2d(); 5];
        packed.extend(body.iter().map(Mat4::to_cols_array_2d));
        let m = Mat4::perspective_rh(1.2, 1.77, 0.1, 100.);
        let sample = Capture::read(root, 5, &packed, m, false).expect("visible");
        assert!(sample.joints[7].distance(root.transform_point3(body[7].w_axis.truncate())) < 1e-5);
        assert!(Capture::read(root, 6, &packed, m, false).is_none());
        assert!(Capture::read(root, 5, &packed, Mat4::ZERO, false).is_none());
        let mut batch = HudBatch::new();
        sample.draw(&mut batch, m, 1280., 720.);
        assert!(batch.verts.len() > 700);
        packed[8] = Mat4::NAN.to_cols_array_2d();
        assert!(Capture::read(root, 5, &packed, m, false).is_none());
    }
}
