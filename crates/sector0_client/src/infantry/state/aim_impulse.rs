//! Local aim displacement. Each shot starts from the actual previous view,
//! independently of weapon mesh kick, optic FOV and the player's mouse delta.
use super::{InfantryControlState, Vec2, WeaponClass};
use sector0_weapons::WeaponDef;

#[derive(Debug, Default)]
pub(crate) struct Rise {
    degrees: Vec2,
    elapsed: f32,
    duration: f32,
}

impl Rise {
    // Cubic with a fast onset and zero terminal velocity. The initial slope
    // exceeds the simultaneous camera recovery, including on high-refresh screens.
    fn weight(&self) -> f32 {
        if self.duration <= 0. {
            return 1.;
        }
        let u = (self.elapsed / self.duration).clamp(0., 1.);
        u + u * u * (1. - u)
    }

    pub(super) fn push(
        &mut self,
        def: &WeaponDef,
        count: u32,
        supported: bool,
        kick: Vec2,
        horizontal: f32,
    ) {
        // The catalogue already scales individual rounds for stance, mounts,
        // ammo and attachments, then recovers a fixed fraction. Sustained fire
        // adds an unrecovered component as the shoulder loses leverage.
        let n = count.saturating_sub(1) as f32;
        let sustained = (n / 5.).min(1.);
        let (gain, side, rise) = match def.id.as_str() {
            "s0_pkm" => (1.72 + 0.27 * sustained, 1.38, 0.054),
            "s0_m240b" => (1.66 + 0.28 * sustained, 1.28, 0.052),
            "s0_m249" => (1.72 + 0.34 * sustained, 1.25, 0.044),
            "s0_rpk74" => (1.47 + 0.32 * sustained, 1.18, 0.047),
            "ak12_2023" => (1.04 + 0.21 * sustained, 1.08, 0.052),
            "m4a1_block2" => (1.07 + 0.23 * sustained, 1.07, 0.044),
            _ => match def.weapon_class {
                WeaponClass::Rifle => (1.28 + 0.48 * sustained, 1.12, 0.043),
                WeaponClass::Pistol => (1.09 + 0.12 * sustained, 1., 0.041),
                WeaponClass::Sniper => (1.58, 1.18, 0.056),
                WeaponClass::Shotgun => (1.04, 1., 0.058),
            },
        };
        let (gain, side, drift) = if supported {
            // The common solver has already applied MOUNTED_RECOIL_MULT.
            // Keep heavy snipers feeling grounded yet punchy in the shoulder on bipods.
            let sup_gain = if def.weapon_class == WeaponClass::Sniper {
                1.24
            } else {
                1.0
            };
            (sup_gain, 0.65, 0.)
        } else {
            // Torque builds over several shots before changing direction.
            let drift = (0.53 * n).sin() + 0.35 * (0.91 * n).sin();
            (
                gain,
                side,
                drift * sustained * horizontal * def.base_recoil_h,
            )
        };
        let remaining = self.degrees * (1. - self.weight());
        self.degrees = remaining + Vec2::new(kick.x * gain, side * (kick.y + drift));
        self.duration = rise;
        self.elapsed = 0.;
    }

    fn advance(&mut self, dt: f32) -> Vec2 {
        if self.elapsed >= self.duration || !dt.is_finite() || dt <= 0. {
            return Vec2::ZERO;
        }
        let before = self.weight();
        self.elapsed = (self.elapsed + dt).min(self.duration);
        self.degrees * (self.weight() - before)
    }
}

impl InfantryControlState {
    pub(crate) fn step_weapon_recoil(
        &mut self,
        dt: f32,
        ads: bool,
        hold_breath: bool,
        in_rain: bool,
        in_water: bool,
    ) {
        self.recoil.step(dt, ads, hold_breath, in_rain, in_water);
        let applied = self.aim_impulse.advance(dt);
        self.recoil.camera_pitch_deg += applied.x;
        self.recoil.camera_yaw_deg += applied.y;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{infantry::catalog::ClientWeaponCatalog, vehicle::catalog::default_assets_root};

    #[derive(Debug, Default)]
    struct Burst {
        elevation: f32,
        peak: f32,
        yaw: f32,
        left: f32,
        right: f32,
        max_step: f32,
        last_round: f32,
    }

    // Measure the angles fed back to PhysicsTransform. Positive elevation
    // corresponds to negative Minecraft pitch; mouse input stays independent.
    fn burst(cat: &ClientWeaponCatalog, id: &str, mounted: bool, fps: f32, pull: f32) -> Burst {
        let mut ctrl = InfantryControlState {
            mounted,
            ads_progress_01: 1.,
            ..Default::default()
        };
        let mut view = Burst::default();
        let interval = 60. / cat.weapon_def(id).unwrap().rpm;
        for shot in 1..=31 {
            if shot <= 30 {
                if shot == 30 {
                    view.last_round = view.elevation;
                }
                ctrl.shot_seq = shot;
                ctrl.trigger_recoil_kick(id, cat, 1.);
                assert_eq!(ctrl.recoil.camera_pitch_deg, ctrl.applied_recoil_pitch_deg);
                assert_eq!(ctrl.recoil.camera_yaw_deg, ctrl.applied_recoil_yaw_deg);
            }
            // After release, give even the slowest recovery a full second.
            let mut left = if shot <= 30 { interval } else { 1. };
            while left > 1e-6 {
                let dt = left.min(1. / fps);
                ctrl.step_weapon_recoil(dt, true, false, false, false);
                let lift = ctrl.recoil.camera_pitch_deg - ctrl.applied_recoil_pitch_deg;
                view.max_step = view.max_step.max(lift.abs());
                view.elevation += lift;
                if shot <= 30 {
                    view.elevation -= pull * dt / interval;
                }
                view.peak = view.peak.max(view.elevation);
                view.yaw += ctrl.recoil.camera_yaw_deg - ctrl.applied_recoil_yaw_deg;
                view.left = view.left.min(view.yaw);
                view.right = view.right.max(view.yaw);
                ctrl.applied_recoil_pitch_deg = ctrl.recoil.camera_pitch_deg;
                ctrl.applied_recoil_yaw_deg = ctrl.recoil.camera_yaw_deg;
                left -= dt;
            }
        }
        view
    }

    #[test]
    fn thirty_rounds_move_the_next_shot_and_bipods_absorb_the_climb() {
        let cat = ClientWeaponCatalog::load_from_assets(&default_assets_root());
        for id in ["s0_pkm", "s0_m240b", "s0_m249", "s0_rpk74"] {
            let free = burst(&cat, id, false, 120., 0.);
            let rested = burst(&cat, id, true, 120., 0.);
            eprintln!("{id} from shoulder {free:?}, on bipod {rested:?}");
            assert!((23.0..55.).contains(&free.elevation), "{id}: {free:?}");
            assert!(
                free.last_round > 21. && free.peak > free.elevation,
                "{id}: {free:?}"
            );
            assert!(free.right - free.left > 1.5, "{id}: {free:?}");
            assert!(
                rested.elevation > 1. && rested.elevation < free.elevation * 0.22,
                "{id}: {rested:?}"
            );
            assert!(rested.right - rested.left < (free.right - free.left) * 0.5);
        }
    }

    #[test]
    fn thirty_rounds_keep_mouse_control_and_frame_rate_independence() {
        let cat = ClientWeaponCatalog::load_from_assets(&default_assets_root());
        for id in ["ak12_2023", "m4a1_block2", "s0_ember"] {
            let free = burst(&cat, id, false, 120., 0.);
            let low = burst(&cat, id, false, 30., 0.);
            let controlled = burst(&cat, id, false, 120., 0.55);
            eprintln!("{id} uncorrected {free:?}, controlled {controlled:?}");
            assert!(free.max_step < 0.55, "{id}: {free:?}");
            assert!(free.elevation > 15. && free.peak > free.elevation);
            assert!(free.right - free.left > 1.);
            assert!((free.elevation - low.elevation).abs() < 0.005);
            assert!((free.yaw - low.yaw).abs() < 0.005);
            assert!((free.elevation - controlled.elevation - 30. * 0.55).abs() < 0.005);
            assert!(controlled.elevation.abs() < free.elevation * 0.45);
        }
    }
}
