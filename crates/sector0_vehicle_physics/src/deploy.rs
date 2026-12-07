use sector0_data::vehicle::{DeployKind, VehicleSpec};

use crate::chassis::finite_or;

const DEPLOY_MAX_START_SPEED_MPS: f32 = 0.5;
const DEPLOYED_DAMPING_MULT: f32 = 2.5;
const JACK_DISABLED_RECOIL_REDUCTION: f32 = 0.15;
const JACK_DISABLED_DISPERSION_MULT: f32 = 1.8;
const PROGRESS_SNAP_EPS: f32 = 1e-5;

/// Stabilization-gear deployment phase for artillery and MLRS vehicles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DeployPhase {
    #[default]
    Mobile,
    Deploying,
    Deployed,
    Undeploying,
}

/// Persistent deployment FSM state stored per vehicle.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct DeployRuntimeState {
    pub phase: DeployPhase,
    /// Normalized animation progress in `[0.0, 1.0]` (`0.0` stowed/mobile, `1.0` deployed).
    pub progress: f32,
}

/// Edge transition emitted on the tick a deployment phase boundary is crossed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeployTransition {
    None,
    StartedDeploying,
    FinishedDeploying,
    StartedUndeploying,
    FinishedUndeploying,
}

/// Physics and weapon modifiers derived from the current deployment state.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DeployStepOutcome {
    pub transition: DeployTransition,
    pub movement_locked: bool,
    pub pitch_roll_damping_mult: f32,
    pub recoil_reduction: f32,
    pub dispersion_mult: f32,
    pub can_fire: bool,
    pub deploy_min_pitch_rad: Option<f32>,
}

/// Hermite smoothstep (`3t² - 2t³`) of `progress` remapped onto `[phase_start, phase_end]`.
pub fn smoothstep_phase(progress: f32, phase_start: f32, phase_end: f32) -> f32 {
    if !progress.is_finite() || !phase_start.is_finite() || !phase_end.is_finite() {
        return 0.0;
    }
    let span = phase_end - phase_start;
    if span <= 1e-6 {
        return if progress >= phase_end { 1.0 } else { 0.0 };
    }
    let t = ((progress - phase_start) / span).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Advances the stabilization deployment FSM (`Mobile ↔ Deploying ↔ Deployed ↔ Undeploying`)
/// and computes movement lock, hull damping, recoil/dispersion modifiers, and pitch-bone floor.
pub fn step_deploy(
    state: &mut DeployRuntimeState,
    spec: &VehicleSpec,
    want_deploy: bool,
    speed_mps: f32,
    jack_disabled: bool,
    dt: f32,
) -> DeployStepOutcome {
    let Some(deploy) = spec.deploy.as_ref().filter(|d| d.kind != DeployKind::None) else {
        state.phase = DeployPhase::Mobile;
        state.progress = 0.0;
        return DeployStepOutcome {
            transition: DeployTransition::None,
            movement_locked: false,
            pitch_roll_damping_mult: 1.0,
            recoil_reduction: 0.0,
            dispersion_mult: 1.0,
            can_fire: true,
            deploy_min_pitch_rad: None,
        };
    };

    if !state.progress.is_finite() {
        state.progress = match state.phase {
            DeployPhase::Deployed => 1.0,
            _ => 0.0,
        };
    }
    state.progress = state.progress.clamp(0.0, 1.0);

    let safe_dt = if dt.is_finite() && dt > 0.0 { dt } else { 0.0 };
    let safe_speed = if speed_mps.is_finite() {
        speed_mps.abs()
    } else {
        f32::INFINITY
    };
    let deploy_time_s = finite_or(deploy.deploy_time_s, 0.0).max(0.0);
    let undeploy_time_s = finite_or(deploy.undeploy_time_s, 0.0).max(0.0);

    let mut transition = DeployTransition::None;

    let advance_deploy = |st: &mut DeployRuntimeState, tr: &mut DeployTransition| {
        if deploy_time_s <= 1e-6 {
            st.progress = 1.0;
            st.phase = DeployPhase::Deployed;
            *tr = DeployTransition::FinishedDeploying;
        } else {
            st.progress = (st.progress + safe_dt / deploy_time_s).min(1.0);
            if st.progress >= 1.0 - PROGRESS_SNAP_EPS {
                st.progress = 1.0;
                st.phase = DeployPhase::Deployed;
                *tr = DeployTransition::FinishedDeploying;
            }
        }
    };
    let advance_undeploy = |st: &mut DeployRuntimeState, tr: &mut DeployTransition| {
        if undeploy_time_s <= 1e-6 {
            st.progress = 0.0;
            st.phase = DeployPhase::Mobile;
            *tr = DeployTransition::FinishedUndeploying;
        } else {
            st.progress = (st.progress - safe_dt / undeploy_time_s).max(0.0);
            if st.progress <= PROGRESS_SNAP_EPS {
                st.progress = 0.0;
                st.phase = DeployPhase::Mobile;
                *tr = DeployTransition::FinishedUndeploying;
            }
        }
    };

    match state.phase {
        DeployPhase::Mobile => {
            state.progress = 0.0;
            if want_deploy && safe_speed <= DEPLOY_MAX_START_SPEED_MPS {
                state.phase = DeployPhase::Deploying;
                transition = DeployTransition::StartedDeploying;
                advance_deploy(state, &mut transition);
            }
        }
        DeployPhase::Deploying => {
            if want_deploy {
                advance_deploy(state, &mut transition);
            } else {
                state.phase = DeployPhase::Undeploying;
                transition = DeployTransition::StartedUndeploying;
                advance_undeploy(state, &mut transition);
            }
        }
        DeployPhase::Deployed => {
            state.progress = 1.0;
            if !want_deploy {
                state.phase = DeployPhase::Undeploying;
                transition = DeployTransition::StartedUndeploying;
                advance_undeploy(state, &mut transition);
            }
        }
        DeployPhase::Undeploying => {
            if !want_deploy {
                advance_undeploy(state, &mut transition);
            } else {
                state.phase = DeployPhase::Deploying;
                transition = DeployTransition::StartedDeploying;
                advance_deploy(state, &mut transition);
            }
        }
    }

    let movement_locked = state.phase != DeployPhase::Mobile;
    let undeployed_disp = finite_or(deploy.undeployed_dispersion_mult, 1.0).max(1.0);
    let base_recoil_red = finite_or(deploy.recoil_reduction_deployed, 0.0).clamp(0.0, 1.0);

    let (pitch_roll_damping_mult, recoil_reduction, dispersion_mult, can_fire) = match state.phase {
        DeployPhase::Deployed => {
            if jack_disabled {
                (
                    DEPLOYED_DAMPING_MULT,
                    JACK_DISABLED_RECOIL_REDUCTION,
                    JACK_DISABLED_DISPERSION_MULT,
                    true,
                )
            } else {
                (DEPLOYED_DAMPING_MULT, base_recoil_red, 1.0, true)
            }
        }
        DeployPhase::Mobile => (1.0, 0.0, undeployed_disp, deploy.can_fire_undeployed),
        DeployPhase::Deploying | DeployPhase::Undeploying => (1.0, 0.0, undeployed_disp, false),
    };

    // HIMARS `launcher_boom` min-elevation floor ruling: if any deploy animation elevates the
    // turret's pitch bone around +X, report the smoothstepped floor so turret elevation respects it.
    let mut deploy_min_pitch_rad: Option<f32> = None;
    for anim in &deploy.animated_bones {
        if anim.bone == spec.turret.pitch_bone
            && anim.deployed_rotation_deg[0].is_finite()
            && anim.deployed_rotation_deg[0] > 0.0
        {
            let s = smoothstep_phase(state.progress, anim.phase_start, anim.phase_end);
            let floor = anim.deployed_rotation_deg[0].to_radians() * s;
            deploy_min_pitch_rad = Some(deploy_min_pitch_rad.map_or(floor, |prev| prev.max(floor)));
        }
    }

    DeployStepOutcome {
        transition,
        movement_locked,
        pitch_roll_damping_mult,
        recoil_reduction,
        dispersion_mult,
        can_fire,
        deploy_min_pitch_rad,
    }
}
