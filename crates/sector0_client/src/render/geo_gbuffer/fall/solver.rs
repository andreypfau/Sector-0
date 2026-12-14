//! Adapt a rendered pose to the shared fixed-step body solver.
use super::super::{peer::Pose, pose};
use glam::Vec3;
pub(super) use sector0_medical::body_pose::fall::Body;

pub(super) fn zone(z: sector0_protocol::messages::BodyZone) -> sector0_medical::BodyZone {
    use sector0_medical::BodyZone as M;
    use sector0_protocol::messages::BodyZone::*;
    match z {
        Head => M::Head,
        Thorax => M::Thorax,
        Stomach => M::Stomach,
        LeftArm => M::LeftArm,
        RightArm => M::RightArm,
        LeftLeg => M::LeftLeg,
        RightLeg => M::RightLeg,
    }
}

pub(super) fn start(pose: Pose, slim: bool, yaw: f32, pattern: Option<u32>, impulse: Vec3) -> Body {
    let mesh = if let Some(action) = pose.treatment {
        action.solve(pose, slim).0
    } else {
        pose::unarmed(pose, slim)
    };
    Body::from_pose(&mesh, slim, yaw, pose.prone, pose.phase, pattern, impulse)
}
