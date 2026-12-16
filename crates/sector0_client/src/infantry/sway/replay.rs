//! Replay identical camera trajectories at fixed frame intervals. Keep the
//! animation clock still to isolate the pixel motion due to visual lag.
use super::LookLag;
use crate::geo_mesh::bake_geo_model;
use crate::infantry::{
    anim::{evaluate_weapon_bones, load_weapon_animation_set},
    catalog::ClientWeaponCatalog,
    state::{InfantryControlState, compute_viewmodel_pose, weapon_1p_scale},
};
use crate::render::viewmodel_pass::reverse_z_perspective_rh;
use crate::vehicle::catalog::default_assets_root;
use glam::{EulerRot, Mat4, Quat, Vec2, Vec3};
use sector0_data::geo::parse_geo_json;
use std::fmt::Write;

fn speed(frame: usize, hz: usize) -> f32 {
    // All transitions land on whole frames at all three sample rates.
    match frame * 6 / hz {
        0..=2 => 16.,
        6 => 96.,
        9..=11 => 720.,
        12..=14 => -720.,
        _ => 0.,
    }
}

#[test]
fn projected_lag_matches_across_render_rates() {
    let root = default_assets_root();
    let catalog = ClientWeaponCatalog::load_from_assets(&root);
    let id = "ak12_2023";
    let mesh = bake_geo_model(
        &parse_geo_json(
            &std::fs::read_to_string(root.join(format!("weapons/{id}/{id}.geo.json"))).unwrap(),
        )
        .unwrap(),
        32.,
    );
    let anims = load_weapon_animation_set(&root, id);
    let mut ctrl = InfantryControlState {
        fire_anim_s: 2.,
        draw_elapsed_s: 2.,
        ..Default::default()
    };
    let idle = compute_viewmodel_pose(id, "", 0, &ctrl, &catalog);
    let frames = evaluate_weapon_bones(&mesh, &anims, idle.anim);
    let bone = mesh.bone_by_name["handguard"];
    let mut lo = Vec3::splat(f32::INFINITY);
    let mut hi = Vec3::splat(f32::NEG_INFINITY);
    for v in mesh.vertices.iter().filter(|v| v.bone_idx as usize == bone) {
        let p = frames[bone].transform_point3(v.pos.into());
        lo = lo.min(p);
        hi = hi.max(p);
    }
    let marker = (lo + hi) * 0.5;
    let projection = reverse_z_perspective_rh(70_f32.to_radians(), 16. / 9., 0.03);
    let project = |ctrl: &InfantryControlState| {
        let p = compute_viewmodel_pose(id, "", 0, ctrl, &catalog);
        let r = p.rot_deg;
        let model = Mat4::from_scale_rotation_translation(
            Vec3::splat(weapon_1p_scale(id, &catalog)),
            Quat::from_euler(
                EulerRot::YXZ,
                r.y.to_radians(),
                r.x.to_radians(),
                r.z.to_radians(),
            ),
            p.pos_m,
        );
        let ndc = (projection * model).project_point3(marker);
        assert!(ndc.is_finite() && ndc.x.abs() < 1. && ndc.y.abs() < 1. && ndc.z > 0.);
        ndc.truncate() * Vec2::new(640., -360.)
    };
    let origin = project(&ctrl);
    // Positive game yaw/pitch turn the view right/down. The projected model
    // must initially trail it to the left/up, not lead the camera.
    ctrl.sway_lag_yaw_deg = -1.;
    assert!(project(&ctrl).x < origin.x, "lateral lag reversed");
    ctrl.sway_lag_yaw_deg = 0.;
    ctrl.sway_lag_pitch_deg = -1.;
    assert!(project(&ctrl).y < origin.y, "vertical lag reversed");
    ctrl.sway_lag_pitch_deg = 0.;
    let mut csv = String::from("version,hz,t,speed,x_px,y_px,yaw_deg,bank_deg\n");
    for version in ["original", "prior", "A", "B"] {
        let mut reference = None;
        for hz in [30_usize, 60, 144] {
            let dt = 1. / hz as f32;
            let mut lag = LookLag::default();
            let mut angle = 179.;
            lag.update(Some([angle, 0.]), dt);
            let mut peak = [0.0_f32; 4];
            let mut old = 0.0_f32;
            let mut bank = 0.0_f32;
            let mut last = f32::INFINITY;
            for frame in 0..hz * 4 {
                let v = speed(frame, hz);
                angle = (angle + v * dt + 180.).rem_euclid(360.) - 180.;
                let sample = Some([angle, 0.]);
                let (yaw, roll) = match version {
                    "original" => {
                        // Before f4e08c0 at the default 0.15 degrees per mouse unit.
                        old = (old - v * dt / 0.15 * 0.045).clamp(-4.5, 4.5) * (-10. * dt).exp();
                        (old, -0.31 * old)
                    }
                    "prior" => {
                        super::damp(&mut old, &mut bank, -5.85 * (v / 395.).tanh(), 28., dt);
                        (old, -0.31 * old)
                    }
                    "A" => (lag.follow(sample, dt, [4.5, 3.5])[0], lag.bank()),
                    _ => (lag.update(sample, dt)[0], lag.bank()),
                };
                // Historical renderers used the opposite camera-space sign.
                ctrl.sway_lag_yaw_deg = if matches!(version, "original" | "prior") {
                    -yaw
                } else {
                    yaw
                };
                ctrl.sway_lag_roll_deg = roll;
                let shift = project(&ctrl) - origin;
                let x = shift.x.abs();
                let slot = if frame < hz {
                    0
                } else if frame < hz * 3 / 2 {
                    1
                } else if frame < 2 * hz {
                    2
                } else {
                    3
                };
                peak[slot] = peak[slot].max(x);
                if frame >= hz * 5 / 2 && version == "B" {
                    // Underdamped settle (zeta ~ 0.80) allows a small elastic return overshoot
                    // (~1.4% of peak) before settling cleanly to zero.
                    assert!(
                        x <= last + peak[2] * 0.04,
                        "post-stop bounce {hz} {frame} {x} {last} (peak={})",
                        peak[2]
                    );
                    last = x;
                }
                writeln!(
                    csv,
                    "{version},{hz},{:.7},{v},{:.5},{:.5},{yaw:.6},{roll:.6}",
                    (frame + 1) as f32 * dt,
                    shift.x,
                    shift.y
                )
                .unwrap();
            }
            if version == "B" {
                assert!(last < 0.01 && peak[0] < peak[2] * 0.1 && peak[2] > 1.);
                let first = reference.get_or_insert(peak);
                for (value, base) in peak.into_iter().zip(*first) {
                    assert!((value / base - 1.).abs() < 0.05, "{hz}: {peak:?} {first:?}");
                }
            }
            eprintln!("{version} {hz} {peak:?}");
        }
    }
    if let Some(path) = std::env::var_os("SECTOR0_QA_SWAY_CSV") {
        std::fs::write(path, csv).unwrap();
    }
}
