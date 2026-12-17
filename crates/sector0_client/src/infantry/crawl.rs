//! Apply stance, injury and weapon pace for the duration of a native walk tick.
//! The collision solver retains ownership of position, gravity and friction.
use super::{catalog::ClientWeaponCatalog, state::InfantryControlState, traversal::Carry};
use crate::{protocol_bridge::Sector0ClientWorldState, vehicle::control::VehicleControlState};
use bevy::prelude::*;
use mcrs_minecraft_client_world::{
    joined_game::JoinedGame, local_motion::LocalMotion, player::Player,
};
use mcrs_minecraft_pose::Pose;
use sector0_protocol::messages::{RELOAD_PHASE_IDLE, reload_state_phase};
use sector0_weapons::{PlayerStance, StanceControllerState};

#[cfg(test)]
mod weapon_pace_tests;

#[derive(Default, Resource)]
pub(super) struct Override {
    stance: Option<(Entity, Pace)>,
    weapon: Option<(Entity, WeaponStep)>,
    reduction: f32,
}

/// During FixedUpdate mcrs can recompute movement_speed and sprint_speed
/// from attributes immediately before walking. The native use multiplier
/// survives that refresh and applies to input, never to external velocity.
struct WeaponStep {
    old_multiplier: f32,
    old_permit: bool,
    applied: f32,
}

impl WeaponStep {
    fn apply(motion: &mut LocalMotion, reduction: f32, diagonal: bool, allow_sprint: bool) -> Self {
        let p = &mut motion.0;
        // The native square projection boosts a diagonal by sqrt(2).
        let applied = (1. - reduction)
            * if diagonal && !p.crouching && !p.shift0 {
                std::f32::consts::FRAC_1_SQRT_2
            } else {
                1.
            };
        let saved = Self {
            old_multiplier: p.item_use.speed_multiplier,
            old_permit: p.item_use.permits_sprint,
            applied,
        };
        if !allow_sprint {
            // Cancel an existing sprint as well as a fresh Ctrl/double-tap when firing.
            p.sprint0 = false;
            p.sprint_timer = 0;
        }
        p.item_use.using = true;
        p.item_use.permits_sprint = allow_sprint;
        p.item_use.speed_multiplier = applied;
        saved
    }

    fn restore(self, motion: &mut LocalMotion) {
        let item = &mut motion.0.item_use;
        if item.using && item.speed_multiplier == self.applied {
            item.using = false;
            item.permits_sprint = self.old_permit;
            item.speed_multiplier = self.old_multiplier;
        }
    }
}

fn weapon_reduction(state: &InfantryControlState, catalog: &ClientWeaponCatalog) -> (f32, bool) {
    // fire_anim_s is reset only by an accepted shot, never by a dry click.
    let id = state.last_weapon_id.as_str();
    let hip = state.ads_progress_01 < 0.45;
    let (fire_hip, fire_ads, reload, hold) = match Carry::from_item(catalog, id) {
        Carry::Sidearm => (0.86, 0.80, 0.92, 0.14),
        Carry::Compact => (0.78, 0.65, 0.88, 0.18),
        Carry::Standard if id == "s0_rpk74" => (0.56, 0.46, 0.76, 0.24),
        Carry::Standard => (0.72, 0.58, 0.85, 0.20),
        Carry::Wide => (0.60, 0.50, 0.82, 0.24),
        Carry::Long => (0.52, 0.44, 0.78, 0.26),
        Carry::Heavy => (0.34, 0.30, 0.70, 0.27),
    };
    if state.fire_anim_s < hold {
        let fire = if hip { fire_hip } else { fire_ads };
        (1. - fire, false)
    } else if reload_state_phase(state.last_reload_state) != RELOAD_PHASE_IDLE {
        // Keep reloading brisk and allow tactical jogging/sprinting at a moderate weight penalty.
        (1. - reload, true)
    } else {
        (0., true)
    }
}

struct Pace {
    previous_sneak: f64,
    limited_sneak: f64,
    previous_walk: f64,
    limited_walk: f64,
    previous_sprint: f64,
    limited_sprint: f64,
    blocked_sprint: bool,
    jump_delay: u8,
    blocked_jump: bool,
}

impl Pace {
    fn apply(motion: &mut LocalMotion, health: f32, diagonal: bool) -> Self {
        let p = &mut motion.0;
        // The server already uses the native 0.6-block prone shape. Start the
        // collision sweep with the same shape, even before entering a tunnel.
        // Leave the actual water state and final native pose selection intact.
        p.pose = Pose::Swimming;
        p.sprint0 = false;
        p.sprint_timer = 0;
        let crawl = StanceControllerState::default().effective_crawl_speed_mps(health);
        // Ground drag retains 0.6 * 0.91 per tick. The walk solver scales
        // analog input by 0.98, then projects the stick on a square for
        // diagonal input. Limit just the low-pose input, never body velocity.
        let axis_scale = if diagonal {
            std::f64::consts::SQRT_2
        } else {
            1.
        };
        let previous_walk = p.attributes.movement_speed;
        let previous_sprint = p.sprint_speed.0;
        let walk = previous_walk.max(f64::from(0.1_f32));
        let previous_sneak = p.attributes.sneaking_speed;
        let limited_sneak = previous_sneak
            .min(f64::from(crawl) * (1. - 0.6 * 0.91) / (20. * 0.98 * walk * axis_scale));
        p.attributes.sneaking_speed = limited_sneak;
        let jump_delay = p.jump_delay;
        // mcrs decrements the delay before evaluating the jump edge.
        p.jump_delay = jump_delay.max(2);
        Self {
            previous_sneak,
            limited_sneak,
            previous_walk,
            limited_walk: previous_walk,
            previous_sprint,
            limited_sprint: previous_sprint,
            blocked_sprint: true,
            jump_delay,
            blocked_jump: true,
        }
    }

    /// Applies broken/blacked-leg movement scaling, sprint block, and both-legs jump block
    /// matching server `clamp_impaired_player_movement` and Java `KeyboardInputMixin`.
    fn apply_limp(motion: &mut LocalMotion, speed_mult: f32, limp_mode: u8) -> Self {
        let p = &mut motion.0;
        let mult = f64::from(speed_mult.clamp(0.15, 1.0));
        let previous_walk = p.attributes.movement_speed;
        let limited_walk = (previous_walk * mult).max(0.015);
        p.attributes.movement_speed = limited_walk;
        let previous_sneak = p.attributes.sneaking_speed;
        let previous_sprint = p.sprint_speed.0;
        let blocked_sprint = limp_mode > 0 || speed_mult < 0.88;
        let limited_sprint = if blocked_sprint {
            // Clamp sprint speed to the impaired walk speed so holding Ctrl cannot bypass leg injury.
            limited_walk
        } else {
            (previous_sprint * mult).max(limited_walk)
        };
        p.sprint_speed.0 = limited_sprint;
        if blocked_sprint {
            p.sprint0 = false;
            p.sprint_timer = 0;
        }
        let jump_delay = p.jump_delay;
        let blocked_jump = limp_mode >= 3 || speed_mult <= 0.25;
        if blocked_jump {
            p.jump_delay = jump_delay.max(2);
        }
        Self {
            previous_sneak,
            limited_sneak: previous_sneak,
            previous_walk,
            limited_walk,
            previous_sprint,
            limited_sprint,
            blocked_sprint,
            jump_delay,
            blocked_jump,
        }
    }

    fn restore(self, motion: &mut LocalMotion) {
        let p = &mut motion.0;
        // Preserve attribute updates that arrived inside the movement tick.
        if p.attributes.sneaking_speed == self.limited_sneak {
            p.attributes.sneaking_speed = self.previous_sneak;
        }
        if p.attributes.movement_speed == self.limited_walk {
            p.attributes.movement_speed = self.previous_walk;
        }
        if p.sprint_speed.0 == self.limited_sprint {
            p.sprint_speed.0 = self.previous_sprint;
        }
        if self.blocked_sprint {
            p.sprint0 = false;
            p.sprint_timer = 0;
        }
        if self.blocked_jump && self.jump_delay < 2 {
            match p.jump_delay {
                1 => p.jump_delay = 0,
                2 => p.jump_delay = self.jump_delay, // player loading, walk skipped
                _ => {}
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn prepare(
    state: Res<InfantryControlState>,
    catalog: Res<ClientWeaponCatalog>,
    fixed: Res<Time<Fixed>>,
    vehicle: Res<VehicleControlState>,
    world: Res<Sector0ClientWorldState>,
    joined: Query<&JoinedGame>,
    keys: Res<ButtonInput<KeyCode>>,
    mut player: Query<(Entity, &mut LocalMotion), With<Player>>,
    mut backup: ResMut<Override>,
) {
    let previous = std::mem::take(&mut backup.reduction);
    if state.parkour.is_some() || vehicle.is_seated() {
        return;
    }
    let Ok((entity, mut motion)) = player.single_mut() else {
        return;
    };
    if motion.0.flight0
        || motion.0.swimming
        || !matches!(
            motion.0.pose,
            Pose::Standing | Pose::Crouching | Pose::Swimming
        )
    {
        return;
    }
    let local_id = joined
        .iter()
        .next()
        .and_then(|j| u32::try_from(j.player_id).ok());
    let det = local_id.and_then(|id| world.player_medical_detailed.get(&id));
    let pk_suppressed =
        det.is_some_and(|d| d.painkiller_strength >= 0.70 || d.adrenaline_s > 0.0);
    let health = det
        .map(|d| d.movement_speed_mult)
        .or_else(|| {
            local_id
                .and_then(|id| world.player_medical.get(&id))
                .map(|m| m.movement_speed_mult)
        })
        .unwrap_or(1.0);
    let diagonal = (keys.pressed(KeyCode::KeyW) != keys.pressed(KeyCode::KeyS))
        && (keys.pressed(KeyCode::KeyA) != keys.pressed(KeyCode::KeyD));
    if state.stance == PlayerStance::Prone {
        backup.stance = Some((entity, Pace::apply(&mut motion, health, diagonal)));
        return;
    }
    let limp_mode = if pk_suppressed {
        0
    } else {
        det.map_or(0, |d| d.limp_mode)
    };
    let effective_mult = if pk_suppressed {
        health.max(0.88)
    } else {
        health
    };
    if limp_mode > 0 || effective_mult < 0.98 {
        backup.stance = Some((entity, Pace::apply_limp(&mut motion, effective_mult, limp_mode)));
    }
    if state.last_weapon_id.is_empty() || state.stow_remaining_s > 0.
        || state.roll.is_some() || state.using.is_some() || motion.0.item_use.using
        || motion.0.pose == Pose::Swimming
    {
        return;
    }
    let (target, allow_sprint) = weapon_reduction(&state, &catalog);
    let rate = if target > previous { 23. } else { 10. };
    let next = target + (previous - target) * (-rate * fixed.timestep().as_secs_f32()).exp();
    if next > 0.012 {
        backup.reduction = next;
        if motion.0.body.flags.on_ground {
            backup.weapon = Some((
                entity,
                WeaponStep::apply(&mut motion, next, diagonal, allow_sprint),
            ));
        }
    }
}

pub(super) fn finish(
    mut player: Query<&mut LocalMotion, With<Player>>,
    mut backup: ResMut<Override>,
) {
    if let Some((id, edit)) = backup.weapon.take()
        && let Ok(mut motion) = player.get_mut(id)
    {
        edit.restore(&mut motion);
    }
    if let Some((id, edit)) = backup.stance.take()
        && let Ok(mut motion) = player.get_mut(id)
    {
        edit.restore(&mut motion);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn prone_input_uses_the_server_collider_without_starting_a_swim_or_sprint() {
        let mut motion = LocalMotion(Default::default());
        motion.0.pose = Pose::Standing;
        motion.0.attributes.movement_speed = 0.1;
        motion.0.sprint_speed.0 = 0.13;
        motion.0.sprint0 = true;
        motion.0.sprint_timer = 5;
        let base = motion.0.attributes.sneaking_speed;
        for _ in 0..100 {
            let edit = Pace::apply(&mut motion, 1., false);
            assert_eq!(motion.0.pose, Pose::Swimming);
            assert!(!motion.0.swimming && !motion.0.sprint0 && motion.0.sprint_timer == 0);
            assert!((motion.0.attributes.sneaking_speed - 0.26638).abs() < 0.00001);
            motion.0.jump_delay -= 1;
            assert!(motion.0.jump_delay > 0);
            edit.restore(&mut motion);
            assert_eq!(motion.0.jump_delay, 0);
            assert_eq!(motion.0.attributes.sneaking_speed, base);
            assert_eq!(motion.0.attributes.movement_speed, 0.1);
            assert_eq!(motion.0.sprint_speed.0, 0.13);
        }
    }
    #[test]
    fn diagonals_keep_the_same_travel_and_ongoing_modifiers_survive() {
        let mut motion = LocalMotion(Default::default());
        for health in [1., 0.75, 0.4] {
            let axis = Pace::apply(&mut motion, health, false);
            let limit = axis.limited_sneak;
            axis.restore(&mut motion);
            assert_eq!(motion.0.jump_delay, 0);
            let diag = Pace::apply(&mut motion, health, true);
            assert!((limit - diag.limited_sneak * std::f64::consts::SQRT_2).abs() < 1e-6);
            diag.restore(&mut motion);
        }
        let edit = Pace::apply(&mut motion, 0.4, false);
        assert!(motion.0.attributes.sneaking_speed < 0.16);
        motion.0.attributes.sneaking_speed = 0.25;
        edit.restore(&mut motion);
        assert_eq!(motion.0.attributes.sneaking_speed, 0.25);
        motion.0.jump_delay = 6;
        let edit = Pace::apply(&mut motion, 1., false);
        motion.0.jump_delay -= 1;
        edit.restore(&mut motion);
        assert_eq!(motion.0.jump_delay, 5);
    }

    #[test]
    fn broken_leg_blocks_and_clamps_sprint_speed_and_restores_cleanly() {
        let mut motion = LocalMotion(Default::default());
        motion.0.attributes.movement_speed = 0.1;
        motion.0.sprint_speed.0 = 0.13;
        motion.0.sprint0 = true;
        motion.0.sprint_timer = 7;

        let edit = Pace::apply_limp(&mut motion, 0.45, 1);
        assert!((motion.0.attributes.movement_speed - 0.045).abs() < 1e-6);
        assert!(
            (motion.0.sprint_speed.0 - 0.045).abs() < 1e-6,
            "broken leg must clamp sprint_speed too, got {}",
            motion.0.sprint_speed.0
        );
        assert!(!motion.0.sprint0 && motion.0.sprint_timer == 0);

        // Simulate mcrs trying to re-enable sprint mid-tick when Ctrl is held.
        motion.0.sprint0 = true;
        motion.0.sprint_timer = 3;
        edit.restore(&mut motion);
        assert!((motion.0.attributes.movement_speed - 0.1).abs() < 1e-6);
        assert!((motion.0.sprint_speed.0 - 0.13).abs() < 1e-6);
        assert!(!motion.0.sprint0 && motion.0.sprint_timer == 0);
    }
}
