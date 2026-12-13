use bevy::camera::CameraUpdateSystems;
use bevy::ecs::system::SystemParam;
use bevy::input::mouse::AccumulatedMouseMotion;
use bevy::prelude::*;
use bevy::window::{CursorGrabMode, CursorOptions, PrimaryWindow};
use glam::{DVec3, Vec3};
use mcrs_minecraft_block::definition::{BlockStateFlags, Blocks};
use mcrs_minecraft_client::camera::{FovOptions, PlayerCamera};
use mcrs_minecraft_client_gui::hud_visibility::HudVisibility;
use mcrs_minecraft_client_world::attack_input::AttackInput;
use mcrs_minecraft_client_world::column_store::ColumnStore;
use mcrs_minecraft_client_world::joined_game::JoinedGame;
use mcrs_minecraft_client_world::local_motion::{self, LocalMotion};
use mcrs_minecraft_client_world::player::Player;
use mcrs_minecraft_client_world::screen::Screen;
use mcrs_minecraft_engine_item::Selected;
use mcrs_minecraft_engine_world::entity::physics::{Rotation, Transform as PhysicsTransform};
use mcrs_minecraft_entity_visual::CameraMode;
use mcrs_minecraft_gui_screen::ScreenStack;
use mcrs_minecraft_network::client::ClientConnection;
use mcrs_minecraft_render::CameraOrigin;
use mcrs_minecraft_volume::BlockVolume;
use mcrs_voxel::BlockPos;
use sector0_protocol::messages::{
    BodyZone, GEAR_ACTION_TOGGLE_NVG, GearActionRequestMsg, LifeStateKind, MedicalActionCommitMsg,
    MedicalInspectQueryMsg, MedicalSessionRequestMsg, PlayerMovementEventMsg,
    PlayerStanceRequestMsg, ProvisionConsumeActionMsg, ThrowGrenadeMsg, WeaponActionRequestMsg,
    WeaponFireRequestMsg, WeaponObstructionSyncMsg, WeaponStateSyncMsg,
};
use sector0_protocol::{ClientMessage, ServerMessage};
use sector0_weapons::{
    HOLD_BREATH_EXHAUST_S, HOLD_BREATH_MAX_S, OBSTRUCTION_SPAN_M, PlayerStance, TacticalMode,
    compute_obstruction_01, is_obstruction_fire_blocked,
};

use crate::audio::PlaySoundRequest;
use crate::infantry::catalog::ClientWeaponCatalog;
use crate::infantry::state::{
    ActiveParkourAction, InfantryControlState, LOCAL_PLAYER_CASTER_ID, ParkourActionKind,
    compute_viewmodel_pose, tactical_has_flashlight, tactical_mode_from_u8, tactical_mode_label,
    tactical_mode_to_u8, verbal_mag_fullness,
};
use crate::protocol_bridge::{
    Sector0ClientWorldState, Sector0ServerEvent, send_sector0_client_message,
};
use crate::render::config::{OpticsMode, Sector0RenderConfig};
use crate::render::decal_pass::{DecalEntry, DecalKind, Sector0DecalStore};
use crate::render::light_cluster::{DynamicLightInput, Sector0DynamicLights};
use crate::render::vfx_pass::{Particle, ParticleKind, Sector0VfxPool};
use crate::tactical::TacticalInputGuard;
use crate::vehicle::camera::mc_orientation;
use crate::vehicle::control::{VehicleControlState, mc_look_dir, raycast_solid_voxels};

pub const MED_TREATMENT_ITEMS: [&str; 7] = [
    "aseptic_bandage",
    "tourniquet_cat",
    "ifak_medkit",
    "alu_splint",
    "cms_kit",
    "analgin_blister",
    "morphine_syringe",
];

#[derive(SystemParam)]
pub struct InfantryWorldParams<'w, 's> {
    columns: Option<Res<'w, ColumnStore>>,
    blocks: Option<Res<'w, Blocks>>,
    player_q:
        Query<'w, 's, (&'static PhysicsTransform, Option<&'static LocalMotion>), With<Player>>,
    selected_q: Query<'w, 's, &'static Selected, With<Player>>,
    connections: Query<'w, 's, &'static mut ClientConnection>,
    joined: Query<'w, 's, &'static JoinedGame>,
}

/// Returns the active local firearm state (live server `WeaponStateSync` or QA preview override).
#[must_use]
pub fn active_weapon_state<'a>(
    world_state: &'a Sector0ClientWorldState,
    inf: &'a InfantryControlState,
) -> Option<&'a WeaponStateSyncMsg> {
    inf.qa
        .weapon_override
        .as_ref()
        .or(world_state.local_weapon.as_ref())
}

fn body_zone_by_index(idx: usize) -> BodyZone {
    const ZONES: [BodyZone; 7] = [
        BodyZone::Head,
        BodyZone::Thorax,
        BodyZone::Stomach,
        BodyZone::LeftArm,
        BodyZone::RightArm,
        BodyZone::LeftLeg,
        BodyZone::RightLeg,
    ];
    ZONES[idx.min(6)]
}

fn is_solid_voxel(columns: &ColumnStore, blocks: &Blocks, x: i32, y: i32, z: i32) -> bool {
    columns.block(BlockPos::new(x, y, z)).is_ok_and(|id| {
        let flags = blocks.state(id).flags;
        !flags.contains(BlockStateFlags::IS_AIR) && flags.contains(BlockStateFlags::IS_SOLID_RENDER)
    })
}

/// Checks 1-block vault/mantle or 2-block climb feasibility directly against loaded `ColumnStore`.
#[must_use]
pub fn detect_parkour_action(
    feet: DVec3,
    horiz_fwd: Vec3,
    on_ground: bool,
    air_space_released: bool,
    columns: &ColumnStore,
    blocks: &Blocks,
) -> Option<ParkourActionKind> {
    let fwd = Vec3::new(horiz_fwd.x, 0.0, horiz_fwd.z).normalize_or_zero();
    if fwd.length_squared() < 1e-4 {
        return None;
    }
    let probe_front = feet + (fwd * 0.68).as_dvec3();
    let fx = probe_front.x.floor() as i32;
    let fy = feet.y.floor() as i32;
    let fz = probe_front.z.floor() as i32;

    if on_ground {
        let block_1 = is_solid_voxel(columns, blocks, fx, fy, fz);
        let clear_above_1 = !is_solid_voxel(columns, blocks, fx, fy + 1, fz)
            && !is_solid_voxel(columns, blocks, fx, fy + 2, fz);
        if block_1 && clear_above_1 {
            let far = feet + (fwd * 1.45).as_dvec3();
            let far_clear = !is_solid_voxel(
                columns,
                blocks,
                far.x.floor() as i32,
                fy,
                far.z.floor() as i32,
            ) && !is_solid_voxel(
                columns,
                blocks,
                far.x.floor() as i32,
                fy + 1,
                far.z.floor() as i32,
            );
            return Some(if far_clear {
                ParkourActionKind::Vault1B
            } else {
                ParkourActionKind::Mantle1B
            });
        }
    } else if air_space_released {
        let wall_1 = is_solid_voxel(columns, blocks, fx, fy, fz);
        let wall_2 = is_solid_voxel(columns, blocks, fx, fy + 1, fz);
        let clear_top = !is_solid_voxel(columns, blocks, fx, fy + 2, fz)
            && !is_solid_voxel(columns, blocks, fx, fy + 3, fz);
        if (wall_1 || wall_2) && wall_2 && clear_top {
            return Some(ParkourActionKind::Climb2B);
        }
    }
    None
}

/// Polls infantry weapon, stance, parkour, tactical, NVG, and medical inputs when on foot.
#[allow(clippy::too_many_arguments)]
pub fn poll_infantry_controls(
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
    buttons: Res<ButtonInput<MouseButton>>,
    mouse_motion: Res<AccumulatedMouseMotion>,
    screens: Option<Res<ScreenStack>>,
    screen_state: Option<Res<Screen>>,
    cursor: Query<&CursorOptions, With<PrimaryWindow>>,
    vehicle_ctrl: Res<VehicleControlState>,
    world_state: Res<Sector0ClientWorldState>,
    catalog: Res<ClientWeaponCatalog>,
    mut inf: ResMut<InfantryControlState>,
    mut world: InfantryWorldParams,
    tactical: TacticalInputGuard,
    mut sound_requests: MessageWriter<PlaySoundRequest>,
) {
    let dt = time.delta_secs().clamp(0.0, 0.1);
    inf.breath_phase_s += dt;
    inf.fire_cooldown_s = (inf.fire_cooldown_s - dt).max(0.0);
    inf.muzzle_flash_s = (inf.muzzle_flash_s - dt).max(0.0);
    inf.roll_cooldown_s = (inf.roll_cooldown_s - dt).max(0.0);
    inf.flinch_pitch_deg *= (-10.0 * dt).exp();
    inf.flinch_roll_deg *= (-10.0 * dt).exp();

    if let Some(toast) = inf.toast.as_mut() {
        toast.remaining_s -= dt;
        if toast.remaining_s <= 0.0 {
            inf.toast = None;
        }
    }
    if let Some(ref mut pk) = inf.parkour {
        pk.elapsed_s += dt;
        if pk.elapsed_s >= pk.kind.duration_s() {
            inf.parkour = None;
        }
    }
    if let Some(ref mut r) = inf.roll_elapsed_s {
        *r += dt;
        if *r >= 0.56 {
            inf.roll_elapsed_s = None;
        }
    }
    if let Some(ref mut ins) = inf.inspect_elapsed_s {
        *ins += dt;
        if *ins >= 1.8 {
            inf.inspect_elapsed_s = None;
        }
    }
    if let Some(ref mut mel) = inf.melee_elapsed_s {
        *mel += dt;
        if *mel >= 0.38 {
            inf.melee_elapsed_s = None;
        }
    }

    // Do nothing while seated inside a vehicle (Slice 2 owns all controls & optics).
    if vehicle_ctrl.is_seated() {
        inf.ads_held = false;
        inf.ads_progress_01 = 0.0;
        inf.hold_breath_active = false;
        inf.parkour = None;
        return;
    }

    let local_id = world
        .joined
        .iter()
        .next()
        .and_then(|j| u32::try_from(j.player_id).ok());

    // Sync authoritative stance & tactical mode from server if not overridden by QA.
    if let Some(q_stance) = inf.qa.force_stance {
        inf.stance = q_stance;
    } else if let Some(pid) = local_id
        && let Some(st) = world_state.player_stances.get(&pid)
    {
        inf.stance = match st.stance {
            1 => PlayerStance::Crouching,
            2 => PlayerStance::Prone,
            _ => PlayerStance::Standing,
        };
    }
    let eye_target = inf.stance_eye_offset_target_m();
    inf.smooth_eye_offset_m += (eye_target - inf.smooth_eye_offset_m) * (1.0 - (-12.0 * dt).exp());

    if inf.tactical_optimistic_s > 0.0 {
        inf.tactical_optimistic_s = (inf.tactical_optimistic_s - dt).max(0.0);
    }
    let active_ws = active_weapon_state(&world_state, &inf).cloned();
    // Weapon draw & reload foley audio + animation timelines on authoritative transitions.
    inf.draw_elapsed_s = (inf.draw_elapsed_s + dt).min(5.0);
    inf.fire_anim_s = (inf.fire_anim_s + dt).min(5.0);
    inf.fov_punch_deg *= (-16.0 * dt).exp();
    if let Some(ref ws) = active_ws {
        if ws.weapon_id != inf.last_weapon_id {
            inf.last_weapon_id = ws.weapon_id.clone();
            inf.draw_elapsed_s = 0.0;
            let draw_sfx = if ws.weapon_id.starts_with("ak") {
                "weapon/tarkov_ak_draw.ogg"
            } else if ws.weapon_id.starts_with("m4") || ws.weapon_id.starts_with("mk18") {
                "weapon/tarkov_m4_draw.ogg"
            } else if ws.weapon_id.contains("awm") {
                "weapon/awm_draw.ogg"
            } else if ws.weapon_id.contains("svd") {
                "weapon/svds_draw.ogg"
            } else if ws.weapon_id.contains("deagle") {
                "weapon/deagle_draw.ogg"
            } else if catalog.is_pistol(&ws.weapon_id) {
                "weapon/glock17_draw.ogg"
            } else {
                "weapon/tarkov_ak_draw.ogg"
            };
            sound_requests.write(PlaySoundRequest {
                relative_path: draw_sfx.to_owned(),
            });
        }
        if ws.reload_state != 0 {
            if inf.last_reload_state == 0 {
                inf.reload_elapsed_s = 0.0;
                inf.reload_is_empty = ws.reload_state == 2 || ws.chamber_ammo_id == 0;
            } else {
                inf.reload_elapsed_s = (inf.reload_elapsed_s + dt).min(4.0);
            }
        } else {
            inf.reload_elapsed_s = 0.0;
        }
        if ws.reload_state != inf.last_reload_state {
            let pistol = catalog.is_pistol(&ws.weapon_id);
            // Server `RELOAD_STATE`: 0=IDLE, 1=TACTICAL, 2=DRY.
            let sfx = match (inf.last_reload_state, ws.reload_state) {
                (0, 1 | 2) => Some(if pistol {
                    "weapon/pistol_mag_out.ogg"
                } else {
                    "weapon/mag_out.ogg"
                }),
                (1, 0) => Some(if pistol {
                    "weapon/pistol_mag_in.ogg"
                } else {
                    "weapon/mag_in.ogg"
                }),
                (2, 0) => Some(if pistol {
                    "weapon/pistol_slide_release.ogg"
                } else {
                    "weapon/ak_bolt_rack.ogg"
                }),
                _ => None,
            };
            if let Some(path) = sfx {
                sound_requests.write(PlaySoundRequest {
                    relative_path: path.to_owned(),
                });
            }
            inf.last_reload_state = ws.reload_state;
        }
    } else {
        inf.last_weapon_id.clear();
        inf.last_reload_state = 0;
        inf.reload_elapsed_s = 0.0;
    }

    if let Some(q_tac) = inf.qa.force_tactical_mode {
        inf.tactical_mode = tactical_mode_from_u8(q_tac);
    } else if inf.tactical_optimistic_s <= 0.0
        && let Some(ref ws) = active_ws
    {
        inf.tactical_mode = tactical_mode_from_u8(ws.tactical_mode);
    }

    // KIA respawn (`Enter` / `Space` when dead) — never soft-lock!
    let local_dead = local_id
        .and_then(|pid| world_state.player_medical.get(&pid))
        .is_some_and(|m| m.life_state == LifeStateKind::Dead);
    if local_dead
        && (keys.just_pressed(KeyCode::Enter) || keys.just_pressed(KeyCode::Space))
        && let Some(mut conn) = world.connections.iter_mut().next()
    {
        let _ = send_sector0_client_message(&mut conn, &ClientMessage::MedicalRespawnRequest);
        inf.med_inspect_open = false;
        inf.show_toast("RESPAWNING...", [0.45, 0.92, 1.0, 1.0]);
    }

    // Medical Inspection & Treatment overlay (`Backquote` / `` ` ``).
    let screen_open = screens.as_ref().is_some_and(|s| !s.is_empty())
        || screen_state.as_deref().is_some_and(|s| *s != Screen::None);
    if !screen_open
        && !tactical.captures_input()
        && keys.just_pressed(KeyCode::Backquote)
        && let Some(mut conn) = world.connections.iter_mut().next()
    {
        inf.med_inspect_open = !inf.med_inspect_open;
        let zone = body_zone_by_index(inf.med_selected_zone);
        if inf.med_inspect_open {
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::MedicalSessionRequest(MedicalSessionRequestMsg {
                    action: 0, // OpenInspect
                    target_kind: 0,
                    target_id: local_id.unwrap_or(0),
                    zone,
                    wound_id: 0,
                    item_slot: 0,
                    item_id: String::new(),
                }),
            );
            if let Some(pid) = local_id {
                let _ = send_sector0_client_message(
                    &mut conn,
                    &ClientMessage::MedicalInspectQuery(MedicalInspectQueryMsg {
                        target_kind: 1,
                        target_id: pid,
                    }),
                );
            }
        } else {
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::MedicalSessionRequest(MedicalSessionRequestMsg {
                    action: 1, // Close
                    target_kind: 0,
                    target_id: local_id.unwrap_or(0),
                    zone,
                    wound_id: 0,
                    item_slot: 0,
                    item_id: String::new(),
                }),
            );
        }
    }
    if inf.med_inspect_open && !screen_open {
        if keys.just_pressed(KeyCode::Escape) {
            inf.med_inspect_open = false;
            if let Some(mut conn) = world.connections.iter_mut().next() {
                let _ = send_sector0_client_message(
                    &mut conn,
                    &ClientMessage::MedicalSessionRequest(MedicalSessionRequestMsg {
                        action: 1,
                        target_kind: 0,
                        target_id: local_id.unwrap_or(0),
                        zone: body_zone_by_index(inf.med_selected_zone),
                        wound_id: 0,
                        item_slot: 0,
                        item_id: String::new(),
                    }),
                );
            }
        } else if let Some(mut conn) = world.connections.iter_mut().next() {
            for (idx, k) in [
                KeyCode::Digit1,
                KeyCode::Digit2,
                KeyCode::Digit3,
                KeyCode::Digit4,
                KeyCode::Digit5,
                KeyCode::Digit6,
                KeyCode::Digit7,
            ]
            .into_iter()
            .enumerate()
            {
                if keys.just_pressed(k) {
                    inf.med_selected_zone = idx;
                }
            }
            let zone = body_zone_by_index(inf.med_selected_zone);
            let held_slot = world
                .selected_q
                .iter()
                .next()
                .map(|s| s.0.min(8))
                .unwrap_or(0);
            if keys.just_pressed(KeyCode::ArrowRight) {
                inf.med_selected_item_idx =
                    (inf.med_selected_item_idx + 1) % MED_TREATMENT_ITEMS.len();
            } else if keys.just_pressed(KeyCode::ArrowLeft) {
                inf.med_selected_item_idx = (inf.med_selected_item_idx + MED_TREATMENT_ITEMS.len()
                    - 1)
                    % MED_TREATMENT_ITEMS.len();
            }
            let item_id =
                MED_TREATMENT_ITEMS[inf.med_selected_item_idx % MED_TREATMENT_ITEMS.len()];
            if keys.just_pressed(KeyCode::Enter) {
                if let Some(sess) = world_state.active_medical_session {
                    let _ = send_sector0_client_message(
                        &mut conn,
                        &ClientMessage::MedicalActionCommit(MedicalActionCommitMsg {
                            session_id: sess.session_id,
                            step_kind: 0,
                            step_index: sess.completed_steps,
                            param_u8: 50,
                            zone,
                            wound_id: 0,
                        }),
                    );
                    sound_requests.write(PlaySoundRequest {
                        relative_path: "med/fx/bandage_wrap_step.ogg".to_owned(),
                    });
                } else {
                    let _ = send_sector0_client_message(
                        &mut conn,
                        &ClientMessage::MedicalSessionRequest(MedicalSessionRequestMsg {
                            action: 2, // StartProcedure
                            target_kind: 0,
                            target_id: local_id.unwrap_or(0),
                            zone,
                            wound_id: 0,
                            item_slot: held_slot,
                            item_id: item_id.to_owned(),
                        }),
                    );
                    sound_requests.write(PlaySoundRequest {
                        relative_path: "med/fx/ifak_zip.ogg".to_owned(),
                    });
                }
            }
            if keys.just_pressed(KeyCode::KeyF) {
                let prov_id =
                    if keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight) {
                        "canteen_water"
                    } else {
                        "mre_ration"
                    };
                let _ = send_sector0_client_message(
                    &mut conn,
                    &ClientMessage::ProvisionConsumeAction(ProvisionConsumeActionMsg {
                        action: 0, // Start
                        item_slot: held_slot,
                        item_id: prov_id.to_owned(),
                    }),
                );
                let _ = send_sector0_client_message(
                    &mut conn,
                    &ClientMessage::ProvisionConsumeAction(ProvisionConsumeActionMsg {
                        action: 1, // CommitPortion
                        item_slot: held_slot,
                        item_id: prov_id.to_owned(),
                    }),
                );
                sound_requests.write(PlaySoundRequest {
                    relative_path: "med/fx/canteen_open.ogg".to_owned(),
                });
            }
        }
    }

    let cursor_grabbed = cursor
        .iter()
        .next()
        .is_some_and(|c| c.grab_mode != CursorGrabMode::None);
    let interactive =
        !screen_open && cursor_grabbed && !tactical.captures_input() && !inf.med_inspect_open;

    // Mouse look sway lag.
    if interactive && mouse_motion.delta.is_finite() {
        inf.sway_lag_yaw_deg =
            (inf.sway_lag_yaw_deg - mouse_motion.delta.x * 0.045).clamp(-4.5, 4.5);
        inf.sway_lag_pitch_deg =
            (inf.sway_lag_pitch_deg - mouse_motion.delta.y * 0.045).clamp(-3.5, 3.5);
    }
    let lag_decay = (-10.0 * dt).exp();
    inf.sway_lag_yaw_deg *= lag_decay;
    inf.sway_lag_pitch_deg *= lag_decay;

    let player_info = world.player_q.iter().next().map(|(ptf, lm)| {
        let on_ground = lm.is_none_or(|m| m.0.body.flags.on_ground);
        (*ptf, on_ground)
    });

    // Walk bob phase, smooth bob strength ramp, sprint cross-chest blend, strafe lean & vertical jump/land lag.
    let reloading_now = active_ws.as_ref().is_some_and(|w| w.reload_state != 0);
    let moving_wasd = inf.qa.force_walk
        || inf.qa.force_sprint
        || (interactive
            && (keys.pressed(KeyCode::KeyW)
                || keys.pressed(KeyCode::KeyS)
                || keys.pressed(KeyCode::KeyA)
                || keys.pressed(KeyCode::KeyD)));
    let want_sprint = inf.qa.force_sprint
        || (interactive
            && keys.pressed(KeyCode::KeyW)
            && keys.pressed(KeyCode::ControlLeft)
            && inf.stance == PlayerStance::Standing
            && !reloading_now
            && !buttons.pressed(MouseButton::Right));
    let target_bob = if moving_wasd { 1.0 } else { 0.0 };
    inf.walk_bob_strength += (target_bob - inf.walk_bob_strength) * (1.0 - (-8.5 * dt).exp());
    let target_sprint = if want_sprint { 1.0 } else { 0.0 };
    inf.sprint_blend_01 += (target_sprint - inf.sprint_blend_01) * (1.0 - (-9.5 * dt).exp());

    let strafe_input = if interactive {
        (if keys.pressed(KeyCode::KeyD) {
            1.0
        } else {
            0.0
        }) - (if keys.pressed(KeyCode::KeyA) {
            1.0
        } else {
            0.0
        })
    } else {
        0.0
    };
    let target_lean = -strafe_input * 2.8;
    inf.strafe_lean_deg += (target_lean - inf.strafe_lean_deg) * (1.0 - (-10.0 * dt).exp());

    if let Some((ptf, _)) = player_info {
        let vy = match inf.prev_player_y {
            Some(py) if dt > 1e-4 => ((ptf.translation.y - py) as f32 / dt).clamp(-10.0, 10.0),
            _ => 0.0,
        };
        inf.prev_player_y = Some(ptf.translation.y);
        let target_vlag = (-vy * 0.0055).clamp(-0.032, 0.032);
        inf.vertical_lag_m += (target_vlag - inf.vertical_lag_m) * (1.0 - (-12.0 * dt).exp());
    }

    if inf.walk_bob_strength > 0.02 {
        let speed_mul = 7.6 + inf.sprint_blend_01 * 4.2;
        inf.walk_bob_phase = (inf.walk_bob_phase + dt * speed_mul) % std::f32::consts::TAU;
        if moving_wasd && inf.stance == PlayerStance::Prone {
            inf.crawl_sfx_timer_s -= dt;
            if inf.crawl_sfx_timer_s <= 0.0 {
                inf.crawl_sfx_timer_s = 0.55;
                sound_requests.write(PlaySoundRequest {
                    relative_path: "player/crawl_dirt_1.ogg".to_owned(),
                });
            }
        }
    } else {
        inf.crawl_sfx_timer_s = inf.crawl_sfx_timer_s.min(0.15);
    }

    // Wall obstruction raycast from eye along look direction.
    if let (Some((ptf, _)), Some(ws), Some(cols), Some(blks)) = (
        player_info,
        &active_ws,
        world.columns.as_deref(),
        world.blocks.as_deref(),
    ) {
        let eye = DVec3::new(
            ptf.translation.x,
            ptf.translation.y + 1.62 + f64::from(inf.smooth_eye_offset_m),
            ptf.translation.z,
        );
        let dir = mc_look_dir(ptf.rotation.yaw(), ptf.rotation.pitch());
        let weapon_len = catalog
            .render_spec(&ws.weapon_id)
            .map(|r| r.length_m)
            .unwrap_or(0.85);
        let clear_dist =
            raycast_solid_voxels(eye, dir, weapon_len + OBSTRUCTION_SPAN_M, cols, blks)
                .map(|hit| hit.distance(eye) as f32)
                .unwrap_or(weapon_len + OBSTRUCTION_SPAN_M + 1.0);
        inf.obstruction_01 = compute_obstruction_01(weapon_len, clear_dist);
    } else {
        inf.obstruction_01 = 0.0;
    }

    // ADS interpolation (QA force_ads overrides RMB).
    let reloading = active_ws.as_ref().is_some_and(|w| w.reload_state != 0);
    let want_ads = if let Some(forced) = inf.qa.force_ads {
        forced && active_ws.is_some()
    } else {
        interactive
            && active_ws.is_some()
            && !reloading
            && !is_obstruction_fire_blocked(inf.obstruction_01)
            && inf.parkour.is_none()
            && buttons.pressed(MouseButton::Right)
    };
    inf.ads_held = want_ads;
    let ads_dur = active_ws
        .as_ref()
        .and_then(|ws| catalog.attachment_def(&ws.equipped_attachments[0]))
        .map(|a| (0.22 * a.ads_time_mult).max(0.10))
        .unwrap_or(0.22);
    if want_ads {
        inf.ads_progress_01 = (inf.ads_progress_01 + dt / ads_dur).min(1.0);
    } else {
        inf.ads_progress_01 = (inf.ads_progress_01 - dt * 1.3 / ads_dur).max(0.0);
    }

    // Hold breath (`LCtrl` while ADS).
    let want_breath =
        interactive && inf.ads_progress_01 > 0.7 && keys.pressed(KeyCode::ControlLeft);
    if inf.hold_breath_exhaust_s > 0.0 {
        inf.hold_breath_exhaust_s = (inf.hold_breath_exhaust_s - dt).max(0.0);
        inf.hold_breath_active = false;
    } else if want_breath {
        inf.hold_breath_s += dt;
        if inf.hold_breath_s >= HOLD_BREATH_MAX_S {
            inf.hold_breath_s = 0.0;
            inf.hold_breath_exhaust_s = HOLD_BREATH_EXHAUST_S;
            inf.hold_breath_active = false;
        } else {
            inf.hold_breath_active = true;
        }
    } else {
        inf.hold_breath_s = (inf.hold_breath_s - dt * 1.5).max(0.0);
        inf.hold_breath_active = false;
    }

    // Step 3-layer weapon recoil solver.
    let ads_aiming = inf.ads_progress_01 > 0.5;
    let breath_held = inf.hold_breath_active;
    inf.recoil.step(dt, ads_aiming, breath_held, false, false);

    // Interactive keyboard & mouse actions when cursor is locked on foot.
    if interactive && let Some(mut conn) = world.connections.iter_mut().next() {
        // Prone toggle (`Z`) & Crouch (`LShift`).
        if keys.just_pressed(KeyCode::KeyZ) {
            let next = if inf.stance == PlayerStance::Prone {
                PlayerStance::Standing
            } else {
                PlayerStance::Prone
            };
            inf.stance = next;
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::PlayerStanceRequest(PlayerStanceRequestMsg {
                    target_stance: next as u8,
                    from_sprint: keys.pressed(KeyCode::ControlLeft),
                }),
            );
            if next == PlayerStance::Prone {
                sound_requests.write(PlaySoundRequest {
                    relative_path: "player/prone_drop.ogg".to_owned(),
                });
            }
        } else if keys.just_pressed(KeyCode::ShiftLeft) && inf.stance != PlayerStance::Prone {
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::PlayerStanceRequest(PlayerStanceRequestMsg {
                    target_stance: PlayerStance::Crouching as u8,
                    from_sprint: false,
                }),
            );
        } else if keys.just_released(KeyCode::ShiftLeft) && inf.stance == PlayerStance::Crouching {
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::PlayerStanceRequest(PlayerStanceRequestMsg {
                    target_stance: PlayerStance::Standing as u8,
                    from_sprint: false,
                }),
            );
        }

        // Parkour (`Space` + `W`).
        let space_now = keys.pressed(KeyCode::Space);
        let space_just = keys.just_pressed(KeyCode::Space);
        if let Some((ptf, on_ground)) = player_info {
            if on_ground {
                inf.air_space_released = false;
            } else if !space_now && inf.was_space_pressed {
                inf.air_space_released = true;
            }
            if space_just
                && keys.pressed(KeyCode::KeyW)
                && inf.parkour.is_none()
                && inf.stance != PlayerStance::Prone
                && let (Some(cols), Some(blks)) =
                    (world.columns.as_deref(), world.blocks.as_deref())
            {
                let feet = DVec3::new(ptf.translation.x, ptf.translation.y, ptf.translation.z);
                let fwd = mc_look_dir(ptf.rotation.yaw(), 0.0);
                if let Some(pk_kind) =
                    detect_parkour_action(feet, fwd, on_ground, inf.air_space_released, cols, blks)
                {
                    inf.parkour = Some(ActiveParkourAction {
                        kind: pk_kind,
                        elapsed_s: 0.0,
                    });
                    let dir_len = fwd.x.hypot(fwd.z).max(1e-4);
                    let dx_q = ((fwd.x / dir_len) * 127.0).round().clamp(-127.0, 127.0) as i8;
                    let dz_q = ((fwd.z / dir_len) * 127.0).round().clamp(-127.0, 127.0) as i8;
                    let _ = send_sector0_client_message(
                        &mut conn,
                        &ClientMessage::PlayerMovementEvent(PlayerMovementEventMsg {
                            movement_flags: 0,
                            event_kind: pk_kind.protocol_event_kind(),
                            roll_dir_x_q: dx_q,
                            roll_dir_z_q: dz_q,
                        }),
                    );
                    let sfx = match pk_kind {
                        ParkourActionKind::Vault1B => "player/vault_whoosh_1.ogg",
                        ParkourActionKind::Mantle1B => "player/mantle_grab_1.ogg",
                        ParkourActionKind::Climb2B => "player/climb_heave_1.ogg",
                    };
                    sound_requests.write(PlaySoundRequest {
                        relative_path: sfx.to_owned(),
                    });
                }
            }
        }
        inf.was_space_pressed = space_now;

        // Combat roll (`CapsLock`).
        if keys.just_pressed(KeyCode::CapsLock)
            && inf.roll_elapsed_s.is_none()
            && inf.roll_cooldown_s <= 0.0
        {
            inf.roll_elapsed_s = Some(0.0);
            inf.roll_cooldown_s = 1.1;
            let dx: i8 = if keys.pressed(KeyCode::KeyD) {
                100
            } else if keys.pressed(KeyCode::KeyA) {
                -100
            } else {
                0
            };
            let dz: i8 = if keys.pressed(KeyCode::KeyS) {
                100
            } else {
                -100
            };
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::PlayerMovementEvent(PlayerMovementEventMsg {
                    movement_flags: 0,
                    event_kind: 2, // ROLL
                    roll_dir_x_q: dx,
                    roll_dir_z_q: dz,
                }),
            );
            sound_requests.write(PlaySoundRequest {
                relative_path: "player/roll_whoosh_1.ogg".to_owned(),
            });
        }

        // Infantry NVG (`K`) — syncs local optics + authoritative server helmet NVG flip state.
        if keys.just_pressed(KeyCode::KeyK) {
            inf.infantry_nvg_active = !inf.infantry_nvg_active;
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::GearActionRequest(GearActionRequestMsg {
                    action_kind: GEAR_ACTION_TOGGLE_NVG,
                    param_a: 0,
                    param_b: 0,
                    flags: 0,
                }),
            );
            let nvg_lbl = if inf.infantry_nvg_active {
                "NVG: ON"
            } else {
                "NVG: OFF"
            };
            inf.show_toast(nvg_lbl, [0.35, 1.0, 0.55, 1.0]);
            sound_requests.write(PlaySoundRequest {
                relative_path: if inf.infantry_nvg_active {
                    "weapon/nvg_toggle_on.ogg".to_owned()
                } else {
                    "weapon/nvg_toggle_off.ogg".to_owned()
                },
            });
        }

        // Frag grenade pin-pull (`N` press -> action 0) and high throw (`N` release -> action 2).
        // Avoids `KeyT` (mcrs Chat) and satisfies server `HandGrenadePhase::PinPulled` state machine.
        if keys.just_pressed(KeyCode::KeyN)
            && !inf.grenade_pin_pulled
            && let Some((ptf, _)) = player_info
        {
            let dir = mc_look_dir(ptf.rotation.yaw(), ptf.rotation.pitch()).normalize_or_zero();
            let eye = DVec3::new(
                ptf.translation.x,
                ptf.translation.y + 1.62 + f64::from(inf.smooth_eye_offset_m),
                ptf.translation.z,
            );
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::ThrowGrenade(ThrowGrenadeMsg {
                    grenade_id: "m67_frag_grenade".to_owned(),
                    action: 0, // StartPinPull
                    eye_pos: [eye.x, eye.y, eye.z],
                    throw_dir: [dir.x, dir.y, dir.z],
                }),
            );
            inf.grenade_pin_pulled = true;
            sound_requests.write(PlaySoundRequest {
                relative_path: "grenade/pin_pull.ogg".to_owned(),
            });
        } else if keys.just_released(KeyCode::KeyN)
            && inf.grenade_pin_pulled
            && let Some((ptf, _)) = player_info
        {
            let dir = mc_look_dir(ptf.rotation.yaw(), ptf.rotation.pitch()).normalize_or_zero();
            let eye = DVec3::new(
                ptf.translation.x,
                ptf.translation.y + 1.62 + f64::from(inf.smooth_eye_offset_m),
                ptf.translation.z,
            );
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::ThrowGrenade(ThrowGrenadeMsg {
                    grenade_id: "m67_frag_grenade".to_owned(),
                    action: 2, // ThrowHigh
                    eye_pos: [eye.x, eye.y, eye.z],
                    throw_dir: [dir.x, dir.y, dir.z],
                }),
            );
            inf.grenade_pin_pulled = false;
        }

        // Weapon actions when holding a firearm.
        let shift_held = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
        if let Some(ref ws) = active_ws {
            // Reload (`R` without Shift — `Shift+R` opens Magazine Packing).
            if keys.just_pressed(KeyCode::KeyR) && !shift_held {
                let _ = send_sector0_client_message(
                    &mut conn,
                    &ClientMessage::WeaponActionRequest(WeaponActionRequestMsg {
                        action: 0,
                        preferred_mag_slot: -1,
                    }),
                );
            }
            // Cycle fire mode (`H`).
            if keys.just_pressed(KeyCode::KeyH) {
                let _ = send_sector0_client_message(
                    &mut conn,
                    &ClientMessage::WeaponActionRequest(WeaponActionRequestMsg {
                        action: 2,
                        preferred_mag_slot: -1,
                    }),
                );
                let next_mode = if ws.fire_mode == 0 { "AUTO" } else { "SEMI" };
                inf.show_toast(format!("MODE: {next_mode}"), [0.95, 0.78, 0.30, 1.0]);
                sound_requests.write(PlaySoundRequest {
                    relative_path: "weapon/selector_click.ogg".to_owned(),
                });
            }
            // Tactical toggle / cycle (`U` / `Shift+U`).
            if keys.just_pressed(KeyCode::KeyU) {
                let cycle = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
                let _ = send_sector0_client_message(
                    &mut conn,
                    &ClientMessage::WeaponActionRequest(WeaponActionRequestMsg {
                        action: if cycle { 4 } else { 3 },
                        preferred_mag_slot: -1,
                    }),
                );
                inf.tactical_mode = if cycle {
                    tactical_mode_from_u8((tactical_mode_to_u8(inf.tactical_mode) + 1) % 6)
                } else if inf.tactical_mode == TacticalMode::Off {
                    TacticalMode::Flashlight
                } else {
                    TacticalMode::Off
                };
                inf.tactical_optimistic_s = 0.45;
                let tac_lbl = tactical_mode_label(inf.tactical_mode);
                inf.show_toast(tac_lbl, [0.45, 0.92, 1.0, 1.0]);
                sound_requests.write(PlaySoundRequest {
                    relative_path: "weapon/tactical_switch.ogg".to_owned(),
                });
            }
            // Mag check (`J`) — strictly diegetic verbal toast.
            if keys.just_pressed(KeyCode::KeyJ) {
                let _ = send_sector0_client_message(
                    &mut conn,
                    &ClientMessage::WeaponActionRequest(WeaponActionRequestMsg {
                        action: 5,
                        preferred_mag_slot: -1,
                    }),
                );
                let txt = verbal_mag_fullness(ws.mag_count, ws.mag_cap, ws.chamber_ammo_id != 0);
                inf.show_toast(txt, [0.92, 0.96, 0.90, 1.0]);
                sound_requests.write(PlaySoundRequest {
                    relative_path: "weapon/mag_check.ogg".to_owned(),
                });
            }
            // Inspect (`Y`).
            if keys.just_pressed(KeyCode::KeyY) {
                inf.inspect_elapsed_s = Some(0.0);
                let _ = send_sector0_client_message(
                    &mut conn,
                    &ClientMessage::PlayerMovementEvent(PlayerMovementEventMsg {
                        movement_flags: 0,
                        event_kind: 3,
                        roll_dir_x_q: 0,
                        roll_dir_z_q: 0,
                    }),
                );
            }
            // Melee bash (`V`).
            if keys.just_pressed(KeyCode::KeyV) && inf.melee_elapsed_s.is_none() {
                inf.melee_elapsed_s = Some(0.0);
                let _ = send_sector0_client_message(
                    &mut conn,
                    &ClientMessage::PlayerMovementEvent(PlayerMovementEventMsg {
                        movement_flags: 0,
                        event_kind: 4,
                        roll_dir_x_q: 0,
                        roll_dir_z_q: 0,
                    }),
                );
                sound_requests.write(PlaySoundRequest {
                    relative_path: "player/melee_punch_air_1.ogg".to_owned(),
                });
            }

            // Firing (`LMB`).
            let auto_fire = ws.fire_mode == 1;
            let trigger_fire = if auto_fire {
                buttons.pressed(MouseButton::Left)
            } else {
                buttons.just_pressed(MouseButton::Left)
            };
            if trigger_fire
                && inf.fire_cooldown_s <= 0.0
                && inf.draw_elapsed_s >= 0.70
                && !reloading
                && !is_obstruction_fire_blocked(inf.obstruction_01)
                && let Some((ptf, _)) = player_info
            {
                if ws.chamber_ammo_id == 0 {
                    inf.fire_cooldown_s = 0.25;
                    inf.show_toast("CLICK — EMPTY", [1.0, 0.35, 0.28, 1.0]);
                    sound_requests.write(PlaySoundRequest {
                        relative_path: "weapon/dry_fire.ogg".to_owned(),
                    });
                } else {
                    let rpm = catalog
                        .weapon_def(&ws.weapon_id)
                        .map(|d| d.rpm.max(30.0))
                        .unwrap_or(600.0);
                    inf.fire_cooldown_s = 60.0 / rpm;
                    inf.shot_seq = inf.shot_seq.wrapping_add(1);
                    let dir = mc_look_dir(ptf.rotation.yaw(), ptf.rotation.pitch());
                    let eye = DVec3::new(
                        ptf.translation.x,
                        ptf.translation.y + 1.62 + f64::from(inf.smooth_eye_offset_m),
                        ptf.translation.z,
                    );
                    let muzzle = eye + (dir * 0.65).as_dvec3();
                    let _ = send_sector0_client_message(
                        &mut conn,
                        &ClientMessage::WeaponFireRequest(WeaponFireRequestMsg {
                            shot_seq: inf.shot_seq,
                            muzzle_world: [muzzle.x, muzzle.y, muzzle.z],
                            aim_dir: [dir.x, dir.y, dir.z],
                            ads_active: inf.ads_progress_01 > 0.5,
                            mounted: inf.mounted,
                            obstruction_q: (inf.obstruction_01 * 255.0).round() as u8,
                        }),
                    );
                    let suppressed = !ws.equipped_attachments[1].is_empty()
                        && ws.equipped_attachments[1].contains("supp");
                    inf.trigger_recoil_kick_ex(&ws.weapon_id, &catalog, 1.0, suppressed);
                }
            }
        }

        // 10 Hz obstruction/ADS/tactical sync packet.
        inf.sync_accum_s += dt;
        if inf.sync_accum_s >= 0.10 {
            inf.sync_accum_s = 0.0;
            let tac_flags = (tactical_mode_to_u8(inf.tactical_mode) & 0x07)
                | if inf.infantry_nvg_active { 0x08 } else { 0 };
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::WeaponObstructionSync(WeaponObstructionSyncMsg {
                    obstruction_q: (inf.obstruction_01 * 255.0).round() as u8,
                    ads_01_q: (inf.ads_progress_01 * 255.0).round() as u8,
                    tactical_flags: tac_flags,
                }),
            );
        }
    }

    // Evaluate 1P viewmodel pose for rendering.
    if let Some(ref ws) = active_ws {
        let mut pose = compute_viewmodel_pose(
            &ws.weapon_id,
            &ws.equipped_attachments[0],
            ws.reload_state,
            &inf,
            &catalog,
        );
        pose.anim.fire_mode_auto = ws.fire_mode == 1;
        inf.viewmodel_pose = pose;
    }
}

/// Syncs infantry tactical flashlight/laser into `Sector0DynamicLights`/`Sector0VfxPool` and medical/optics/DoF into `Sector0RenderConfig`.
#[allow(clippy::too_many_arguments)]
pub fn sync_infantry_visuals_and_fx(
    vehicle_ctrl: Res<VehicleControlState>,
    world_state: Res<Sector0ClientWorldState>,
    catalog: Res<ClientWeaponCatalog>,
    inf: Res<InfantryControlState>,
    columns: Option<Res<ColumnStore>>,
    blocks: Option<Res<Blocks>>,
    joined: Query<&JoinedGame>,
    player_q: Query<&PhysicsTransform, With<Player>>,
    mut lights: ResMut<Sector0DynamicLights>,
    mut vfx: ResMut<Sector0VfxPool>,
    mut render_cfg: ResMut<Sector0RenderConfig>,
    mut hud_vis: Option<ResMut<HudVisibility>>,
    mut hid_crosshair: Local<bool>,
    mut owned_nvg: Local<bool>,
) {
    if vehicle_ctrl.is_seated() {
        lights.infantry_flashlight = None;
        render_cfg.scope_dof_strength = 0.0;
        *hid_crosshair = false;
        *owned_nvg = false;
        return;
    }

    // Hide vanilla `+` crosshair cleanly while aiming down sights on foot.
    let want_hide = inf.ads_progress_01 > 0.35;
    if want_hide {
        if let Some(vis) = hud_vis.as_mut() {
            vis.set_if_neq(HudVisibility::Hidden);
        }
        *hid_crosshair = true;
    } else if *hid_crosshair {
        if let Some(vis) = hud_vis.as_mut() {
            vis.set_if_neq(HudVisibility::Shown);
        }
        *hid_crosshair = false;
    }

    // 1. Tactical flashlight spotlight -> Slice 1 Shadow Atlas + volumetric beam!
    let active_ws = active_weapon_state(&world_state, &inf);
    if active_ws.is_some()
        && tactical_has_flashlight(inf.tactical_mode)
        && let Some(ptf) = player_q.iter().next()
    {
        let dir = mc_look_dir(ptf.rotation.yaw(), ptf.rotation.pitch()).normalize_or_zero();
        let eye = DVec3::new(
            ptf.translation.x,
            ptf.translation.y + 1.62 + f64::from(inf.smooth_eye_offset_m),
            ptf.translation.z,
        );
        let origin = eye + (dir * 0.45).as_dvec3();
        let is_ir = inf.tactical_mode == TacticalMode::IrFlood;
        let visible = !is_ir || inf.infantry_nvg_active;
        if visible {
            lights.infantry_flashlight = Some(DynamicLightInput {
                pos_world: [origin.x, origin.y, origin.z],
                radius: 28.0,
                dir: [dir.x, dir.y, dir.z],
                cos_outer: 24.0_f32.to_radians().cos(),
                cos_inner: 14.0_f32.to_radians().cos(),
                color_hdr: if is_ir {
                    [0.75, 1.0, 0.80]
                } else {
                    [0.933, 0.961, 1.0]
                },
                intensity: 2.6,
                volumetric_strength: 0.45,
                cast_shadow: true,
                exclude_caster_id: LOCAL_PLAYER_CASTER_ID,
                ttl_sec: None,
                initial_ttl: 0.0,
            });
        } else {
            lights.infantry_flashlight = None;
        }
    } else {
        lights.infantry_flashlight = None;
    }

    // 1b. Tactical Laser beam & impact dot (visible green/red or NVG-only IR laser).
    let has_vis_laser = matches!(
        inf.tactical_mode,
        TacticalMode::LaserVis | TacticalMode::FlashlightLaser
    );
    let has_ir_laser =
        matches!(inf.tactical_mode, TacticalMode::LaserIr) && inf.infantry_nvg_active;
    if active_ws.is_some()
        && (has_vis_laser || has_ir_laser)
        && let Some(ptf) = player_q.iter().next()
    {
        let dir = mc_look_dir(ptf.rotation.yaw(), ptf.rotation.pitch()).normalize_or_zero();
        let eye = DVec3::new(
            ptf.translation.x,
            ptf.translation.y + 1.62 + f64::from(inf.smooth_eye_offset_m),
            ptf.translation.z,
        );
        let max_len = 120.0_f32;
        let hit_pos = if let (Some(cols), Some(blks)) = (columns.as_deref(), blocks.as_deref()) {
            raycast_solid_voxels(eye + (dir * 0.4).as_dvec3(), dir, max_len, cols, blks)
        } else {
            None
        };
        let end = hit_pos.unwrap_or(eye + (dir * max_len).as_dvec3());
        let laser_col = if has_ir_laser {
            [1.6, 5.2, 2.0]
        } else {
            [0.6, 5.5, 0.9]
        };
        // Crisp emissive target dot + 3 near-muzzle beam glints (1-frame lifetime).
        let dot_pos = end - (dir * 0.06).as_dvec3();
        vfx.push(Particle {
            pos_world: [dot_pos.x, dot_pos.y, dot_pos.z],
            vel: [0.0; 3],
            size: 0.09,
            grow_rate: 0.0,
            color_hdr: laser_col,
            alpha: 0.95,
            kind: ParticleKind::Spark,
            rot_rad: 0.0,
            gravity: 0.0,
            drag: 0.0,
            age: 0.0,
            lifetime: 0.04,
            soft_fade: 0.1,
        });
        for step_m in [2.5_f32, 6.0, 12.0] {
            let p = eye + (dir * step_m).as_dvec3();
            if p.distance_squared(eye) < end.distance_squared(eye) {
                vfx.push(Particle {
                    pos_world: [p.x, p.y, p.z],
                    vel: [0.0; 3],
                    size: 0.03,
                    grow_rate: 0.0,
                    color_hdr: [
                        laser_col[0] * 0.45,
                        laser_col[1] * 0.45,
                        laser_col[2] * 0.45,
                    ],
                    alpha: 0.45,
                    kind: ParticleKind::Spark,
                    rot_rad: 0.0,
                    gravity: 0.0,
                    drag: 0.0,
                    age: 0.0,
                    lifetime: 0.035,
                    soft_fade: 0.2,
                });
            }
        }
    }

    // 2. Infantry NVG & magnified scope peripheral DoF into Slice 1 post_chain.
    if inf.infantry_nvg_active {
        render_cfg.optics = OpticsMode::Nvg;
        *owned_nvg = true;
    } else if *owned_nvg {
        render_cfg.optics = OpticsMode::None;
        *owned_nvg = false;
    }

    let optic_mag = active_ws
        .and_then(|ws| catalog.attachment_def(&ws.equipped_attachments[0]))
        .map(|a| a.magnification)
        .unwrap_or(1.0);
    render_cfg.scope_dof_strength = if optic_mag > 1.5 && inf.ads_progress_01 > 0.25 {
        ((inf.ads_progress_01 - 0.25) / 0.75).clamp(0.0, 1.0) * 0.85
    } else {
        0.0
    };

    // 3. Medical FX bridge (desaturation + pain concussion from live or QA preview medical state).
    let local_id = joined
        .iter()
        .next()
        .and_then(|j| u32::try_from(j.player_id).ok());
    let med = inf
        .qa
        .medical_override
        .as_ref()
        .or_else(|| local_id.and_then(|pid| world_state.player_medical.get(&pid)));
    if let Some(m) = med {
        let total_hp: f32 = m.zones.iter().map(|z| z.hp.max(0.0)).sum();
        let total_max: f32 = m.zones.iter().map(|z| z.max_hp.max(1.0)).sum();
        let hp_loss = (1.0 - total_hp / total_max).clamp(0.0, 1.0);
        let any_bleed = m.zones.iter().any(|z| z.bleeding);
        let downed_boost = if m.life_state != LifeStateKind::Alive {
            0.55
        } else {
            0.0
        };
        render_cfg.medical_desat =
            (hp_loss * 0.75 + if any_bleed { 0.15 } else { 0.0 } + downed_boost).clamp(0.0, 0.95);
    }
}

/// Spawns bullet impact sparks/dust/decals, muzzle flash transient lights, and combat flinch from server events.
pub fn handle_infantry_server_events(
    mut events: MessageReader<Sector0ServerEvent>,
    mut inf: ResMut<InfantryControlState>,
    mut vfx: ResMut<Sector0VfxPool>,
    mut decals: ResMut<Sector0DecalStore>,
    mut lights: ResMut<Sector0DynamicLights>,
) {
    for ev in events.read() {
        match &ev.message {
            ServerMessage::WeaponStateSync(ws) if ws.reject_reason != 0 => {
                // Exact server `weapon_plugin.rs` `REJECT_*` constants.
                let msg = match ws.reject_reason {
                    1 => "CANNOT FIRE",
                    2 => "CHAMBER EMPTY",
                    3 => "WALL OBSTRUCTED",
                    4 => "STANCE LOCKOUT",
                    5 => "RELOADING",
                    6 => "INVALID WEAPON",
                    7 => "INCOMPATIBLE ATTACH",
                    8 => "INVENTORY FULL",
                    9 => "INVALID SLOT",
                    10 => "NO SPARE MAG",
                    _ => "ACTION REJECTED",
                };
                inf.show_toast(msg, [1.0, 0.42, 0.26, 1.0]);
            }
            ServerMessage::MagPackSessionSync(mp) if mp.reject_reason != 0 => {
                // Exact server `weapon_plugin.rs` `PACK_REJECT_*` constants.
                let msg = match mp.reject_reason {
                    1 => "SESSION CLOSED",
                    2 => "TOO FAST",
                    3 => "SLOT CHANGED",
                    4 => "WRONG CALIBER",
                    5 => "MAG FULL",
                    6 => "AMMO BOX EMPTY",
                    7 => "MAG EMPTY",
                    8 => "AMMO BOX FULL",
                    9 => "AMMO MISMATCH",
                    10 => "INVALID SLOT",
                    _ => "PACK REJECTED",
                };
                inf.show_toast(msg, [1.0, 0.42, 0.26, 1.0]);
            }
            ServerMessage::WeaponShotBroadcast(shot) => {
                if !shot.suppressed && shot.muzzle_world.iter().all(|v| v.is_finite()) {
                    lights.push_transient(
                        DynamicLightInput::point(shot.muzzle_world, 7.5, [1.0, 0.76, 0.38], 3.2),
                        0.06,
                    );
                }
            }
            ServerMessage::WeaponBulletImpact(imp) => {
                if imp.pos.iter().all(|v| v.is_finite()) {
                    // Solid-surface decal guard: NO bullet-hole decals on glass(3), foliage(4), water(7), or flesh(8).
                    if !matches!(imp.material_class, 3 | 4 | 7 | 8) {
                        let hole_col = match imp.material_class {
                            1 => [0.09, 0.06, 0.03],  // wood
                            2 => [0.05, 0.04, 0.025], // dirt
                            6 => [0.16, 0.16, 0.18],  // metal dent
                            _ => [0.035, 0.035, 0.04],
                        };
                        decals.push(DecalEntry {
                            pos_world: imp.pos,
                            yaw_rad: (imp.pos[0] * 2.3 + imp.pos[2] * 3.7) as f32,
                            normal: imp.normal,
                            half_extents: [0.09, 0.09, 0.09],
                            kind: DecalKind::BulletHole,
                            color: hole_col,
                            alpha: 0.88,
                            seed: 0.5,
                            support_block: None,
                        });
                    }
                    let n = Vec3::from_array(imp.normal).normalize_or(Vec3::Y);
                    spawn_material_impact_vfx(&mut vfx, imp.pos, n, imp.material_class);
                    if imp.penetrated
                        && let Some(exit) = imp.exit_pos
                        && exit.iter().all(|v| v.is_finite())
                    {
                        spawn_material_impact_vfx(&mut vfx, exit, -n, imp.material_class);
                    }
                }
            }
            ServerMessage::WeaponBulletBounce(bounce) => {
                if bounce.pos.iter().all(|v| v.is_finite()) {
                    let n = Vec3::from_array(bounce.normal).normalize_or(Vec3::Y);
                    let out_dir = Vec3::from_array(bounce.new_vel).normalize_or(n);
                    for i in 0..8 {
                        let spread = Vec3::new(
                            ((i as f32 * 2.1).sin()) * 0.55,
                            0.25 + (i as f32 * 0.09),
                            ((i as f32 * 2.9).cos()) * 0.55,
                        );
                        let vel = (out_dir * 3.8 + n * 1.5 + spread) * 1.6;
                        vfx.push(Particle {
                            pos_world: bounce.pos,
                            vel: vel.to_array(),
                            size: 0.065,
                            grow_rate: 0.0,
                            color_hdr: [5.5, 3.0, 0.85],
                            alpha: 0.98,
                            kind: ParticleKind::Spark,
                            rot_rad: (i as f32) * 0.9,
                            gravity: 9.8,
                            drag: 0.7,
                            age: 0.0,
                            lifetime: 0.24 + (i as f32) * 0.02,
                            soft_fade: 0.2,
                        });
                    }
                }
            }
            ServerMessage::GrenadeEvent(g) if g.event_kind == 4 => {
                // Frag detonation!
                vfx.spawn_explosion(g.pos, 3.2, Some(&mut lights), Some(&mut decals));
            }
            ServerMessage::PlayerCombatFlinch(fl) if fl.strength_01.is_finite() => {
                let s = fl.strength_01.clamp(0.0, 1.0);
                inf.flinch_pitch_deg += 4.5 * s;
                inf.flinch_roll_deg += 6.0 * s * if fl.dir[0] >= 0.0 { 1.0 } else { -1.0 };
                if fl.cancel_ads {
                    inf.ads_progress_01 = 0.0;
                }
            }
            _ => {}
        }
    }
}

/// Spawns distinct per-material bullet impact particles across all 9 Sector-0 material classes:
/// `0=stone/concrete, 1=wood, 2=dirt/grass, 3=glass, 4=foliage, 5=brick, 6=metal, 7=water, 8=flesh`.
fn spawn_material_impact_vfx(vfx: &mut Sector0VfxPool, pos: [f64; 3], n: Vec3, material_class: u8) {
    let up_ref = if n.y.abs() > 0.92 { Vec3::X } else { Vec3::Y };
    let t1 = n.cross(up_ref).normalize_or(Vec3::X);
    let t2 = n.cross(t1).normalize_or(Vec3::Z);

    match material_class {
        // Metal: 12 bright incandescent sparks + light smoke wisp.
        6 => {
            for i in 0..12 {
                let a = (i as f32) * 1.9;
                let spread = (t1 * a.cos() + t2 * a.sin()) * (0.45 + (i % 3) as f32 * 0.25);
                let vel = (n * 3.2 + spread * 2.4 + Vec3::Y * 0.8) * 1.4;
                vfx.push(Particle {
                    pos_world: pos,
                    vel: vel.to_array(),
                    size: 0.055,
                    grow_rate: 0.0,
                    color_hdr: [5.2, 2.9, 0.85],
                    alpha: 0.96,
                    kind: ParticleKind::Spark,
                    rot_rad: a,
                    gravity: 9.8,
                    drag: 0.9,
                    age: 0.0,
                    lifetime: 0.22 + (i % 4) as f32 * 0.04,
                    soft_fade: 0.15,
                });
            }
            vfx.push(Particle {
                pos_world: pos,
                vel: (n * 0.8 + Vec3::Y * 0.3).to_array(),
                size: 0.14,
                grow_rate: 0.45,
                color_hdr: [0.55, 0.56, 0.58],
                alpha: 0.42,
                kind: ParticleKind::Smoke,
                rot_rad: 0.4,
                gravity: -0.2,
                drag: 2.2,
                age: 0.0,
                lifetime: 0.45,
                soft_fade: 0.5,
            });
        }
        // Glass: pale shimmering shards.
        3 => {
            for i in 0..8 {
                let a = (i as f32) * 2.1;
                let vel = n * 2.2 + (t1 * a.cos() + t2 * a.sin()) * 1.8 + Vec3::Y * 0.9;
                vfx.push(Particle {
                    pos_world: pos,
                    vel: vel.to_array(),
                    size: 0.045,
                    grow_rate: 0.0,
                    color_hdr: [0.85, 0.95, 1.0],
                    alpha: 0.88,
                    kind: ParticleKind::VoxelClod,
                    rot_rad: a,
                    gravity: 11.0,
                    drag: 0.5,
                    age: 0.0,
                    lifetime: 0.45,
                    soft_fade: 0.1,
                });
            }
        }
        // Foliage: green leaf chips.
        4 => {
            for i in 0..7 {
                let a = (i as f32) * 1.7;
                let vel = n * 1.4 + (t1 * a.cos() + t2 * a.sin()) * 1.6 + Vec3::Y * 0.8;
                vfx.push(Particle {
                    pos_world: pos,
                    vel: vel.to_array(),
                    size: 0.055,
                    grow_rate: 0.0,
                    color_hdr: [0.16, 0.34, 0.12],
                    alpha: 0.92,
                    kind: ParticleKind::VoxelClod,
                    rot_rad: a,
                    gravity: 4.5,
                    drag: 1.8,
                    age: 0.0,
                    lifetime: 0.65,
                    soft_fade: 0.1,
                });
            }
        }
        // Water: bright splash plume.
        7 => {
            for i in 0..8 {
                let a = (i as f32) * 1.8;
                let vel =
                    Vec3::Y * (2.6 + (i % 3) as f32 * 0.9) + (t1 * a.cos() + t2 * a.sin()) * 1.1;
                vfx.push(Particle {
                    pos_world: pos,
                    vel: vel.to_array(),
                    size: 0.16,
                    grow_rate: 0.45,
                    color_hdr: [0.76, 0.86, 0.94],
                    alpha: 0.65,
                    kind: ParticleKind::Smoke,
                    rot_rad: a,
                    gravity: 5.5,
                    drag: 1.4,
                    age: 0.0,
                    lifetime: 0.55,
                    soft_fade: 0.6,
                });
            }
        }
        // Flesh: crimson mist spray.
        8 => {
            for i in 0..6 {
                let a = (i as f32) * 1.6;
                let vel = n * 1.6 + (t1 * a.cos() + t2 * a.sin()) * 1.0 + Vec3::Y * 0.4;
                vfx.push(Particle {
                    pos_world: pos,
                    vel: vel.to_array(),
                    size: 0.15,
                    grow_rate: 0.35,
                    color_hdr: [0.38, 0.03, 0.03],
                    alpha: 0.78,
                    kind: ParticleKind::Smoke,
                    rot_rad: a,
                    gravity: 2.8,
                    drag: 2.2,
                    age: 0.0,
                    lifetime: 0.42,
                    soft_fade: 0.4,
                });
            }
        }
        // Wood (1), Dirt (2), Brick (5), Stone/Concrete (0): chips + dust puff.
        _ => {
            let (chip_col, dust_col) = match material_class {
                1 => ([0.34, 0.22, 0.11], [0.42, 0.34, 0.24]), // wood
                2 => ([0.22, 0.16, 0.10], [0.36, 0.29, 0.20]), // dirt
                5 => ([0.42, 0.19, 0.14], [0.46, 0.32, 0.26]), // brick
                _ => ([0.38, 0.38, 0.36], [0.50, 0.49, 0.46]), // stone/concrete
            };
            for i in 0..5 {
                let a = (i as f32) * 2.1;
                let vel = n * 2.4 + (t1 * a.cos() + t2 * a.sin()) * 1.6 + Vec3::Y * 1.0;
                vfx.push(Particle {
                    pos_world: pos,
                    vel: vel.to_array(),
                    size: 0.045,
                    grow_rate: 0.0,
                    color_hdr: chip_col,
                    alpha: 0.95,
                    kind: ParticleKind::VoxelClod,
                    rot_rad: a,
                    gravity: 11.5,
                    drag: 0.5,
                    age: 0.0,
                    lifetime: 0.48,
                    soft_fade: 0.1,
                });
            }
            for i in 0..4 {
                let a = (i as f32) * 1.7 + 0.4;
                let vel = n * 1.2 + (t1 * a.cos() + t2 * a.sin()) * 0.7 + Vec3::Y * 0.35;
                vfx.push(Particle {
                    pos_world: pos,
                    vel: vel.to_array(),
                    size: 0.16,
                    grow_rate: 0.55,
                    color_hdr: dust_col,
                    alpha: 0.56,
                    kind: ParticleKind::Smoke,
                    rot_rad: a,
                    gravity: 0.4,
                    drag: 2.2,
                    age: 0.0,
                    lifetime: 0.65,
                    soft_fade: 0.6,
                });
            }
        }
    }
}

/// Suppresses vanilla `mcrs` block-mining / punching (`AttackInput`) while holding a firearm on foot.
pub fn suppress_mcrs_attack_when_holding_firearm(
    vehicle_ctrl: Res<VehicleControlState>,
    world_state: Res<Sector0ClientWorldState>,
    inf: Res<InfantryControlState>,
    mut attack: Option<ResMut<AttackInput>>,
) {
    if !vehicle_ctrl.is_seated()
        && active_weapon_state(&world_state, &inf).is_some()
        && let Some(a) = attack.as_mut()
    {
        a.down = false;
        a.presses = 0;
    }
}

/// Applies on-foot ADS FOV zoom, prone/crouch eye height (residual over `mcrs`), delta recoil kick,
/// and parkour/flinch roll cleanly after `mcrs::camera::place_camera` (only when NOT seated in a vehicle!).
#[allow(clippy::too_many_arguments)]
pub fn apply_infantry_camera_effects(
    fov_options: Option<Res<FovOptions>>,
    cam_mode: Option<Res<CameraMode>>,
    vehicle_ctrl: Res<VehicleControlState>,
    world_state: Res<Sector0ClientWorldState>,
    catalog: Res<ClientWeaponCatalog>,
    mut inf: ResMut<InfantryControlState>,
    mut player_q: Query<(&mut PhysicsTransform, Option<&LocalMotion>), With<Player>>,
    mut origin_res: Option<ResMut<CameraOrigin>>,
    mut cam_q: Query<(&mut Transform, &mut GlobalTransform, &mut Projection), With<PlayerCamera>>,
) {
    if vehicle_ctrl.is_seated() {
        inf.applied_recoil_pitch_deg = inf.recoil.camera_pitch_deg;
        inf.applied_recoil_yaw_deg = inf.recoil.camera_yaw_deg;
        return;
    }
    let is_first_person = cam_mode
        .as_deref()
        .is_none_or(|m| *m == CameraMode::FirstPerson);
    let base_fov = fov_options.map(|o| f32::from(o.fov)).unwrap_or(70.0);
    let Some((mut tf, mut gtf, mut proj)) = cam_q.iter_mut().next() else {
        return;
    };

    // 1. Apply per-frame recoil delta directly to player rotation so mouse pull-down compensates
    // naturally and authoritative `WeaponFireRequest` aim_dir matches the visual camera.
    let d_pitch = inf.recoil.camera_pitch_deg - inf.applied_recoil_pitch_deg;
    let d_yaw = inf.recoil.camera_yaw_deg - inf.applied_recoil_yaw_deg;
    inf.applied_recoil_pitch_deg = inf.recoil.camera_pitch_deg;
    inf.applied_recoil_yaw_deg = inf.recoil.camera_yaw_deg;
    let mut player_rot_and_eye: Option<(f32, f32, f32)> = None;
    if let Some((mut ptf, lm)) = player_q.iter_mut().next() {
        if d_pitch.is_finite() && d_yaw.is_finite() && (d_pitch.abs() > 1e-4 || d_yaw.abs() > 1e-4)
        {
            let new_yaw = ptf.rotation.yaw() + d_yaw;
            let new_pitch = (ptf.rotation.pitch() - d_pitch).clamp(-89.0, 89.0);
            ptf.rotation = Rotation::new(new_yaw, new_pitch);
        }
        let mcrs_eye = local_motion::eye_height(lm);
        player_rot_and_eye = Some((ptf.rotation.yaw(), ptf.rotation.pitch(), mcrs_eye));
    }

    // 2. World FOV zoom during infantry ADS (3D ocular optics, never fullscreen black mask).
    let active_ws = active_weapon_state(&world_state, &inf);
    let target_mult = if is_first_person && let Some(ws) = active_ws {
        catalog
            .attachment_def(&ws.equipped_attachments[0])
            .map(|a| a.ads_fov_mult.clamp(0.12, 1.0))
            .unwrap_or(0.86)
    } else {
        1.0
    };
    let t = inf.ads_progress_01.clamp(0.0, 1.0);
    let ads_t = t * t * (3.0 - 2.0 * t);
    let fov_mult = 1.0 + (target_mult - 1.0) * ads_t;
    let out_fov_deg =
        (base_fov * fov_mult + inf.fov_punch_deg * (1.0 - ads_t * 0.65)).clamp(8.0, 120.0);
    if let Projection::Perspective(ref mut perspective) = *proj {
        perspective.fov = out_fov_deg.to_radians();
    }
    inf.active_fov_deg = out_fov_deg;

    // 3. Stance eye-height residual (avoid double-lowering on top of mcrs Pose::Crouching/Swimming)
    // and first-person parkour/flinch camera angles.
    if is_first_person && let Some((yaw, pitch, mcrs_eye)) = player_rot_and_eye {
        let target_eye = 1.62 + inf.smooth_eye_offset_m;
        let residual_y = target_eye - mcrs_eye;
        if residual_y.abs() > 1e-3 {
            tf.translation.y += residual_y;
            if let Some(ref mut origin) = origin_res {
                let world_y = f64::from(origin.section.y * 16)
                    + f64::from(origin.offset.y)
                    + f64::from(residual_y);
                let world_x = f64::from(origin.section.x * 16) + f64::from(origin.offset.x);
                let world_z = f64::from(origin.section.z * 16) + f64::from(origin.offset.z);
                origin.set_if_neq(CameraOrigin::of(bevy::math::DVec3::new(
                    world_x, world_y, world_z,
                )));
            }
        }

        let (pk_pitch, pk_roll) = inf
            .parkour
            .as_ref()
            .map(ActiveParkourAction::camera_angles_deg)
            .unwrap_or((0.0, 0.0));
        let extra_pitch = pk_pitch + inf.flinch_pitch_deg;
        let extra_roll_rad = (pk_roll + inf.flinch_roll_deg).to_radians();
        if extra_pitch.abs() > 1e-3
            || extra_roll_rad.abs() > 1e-4
            || d_pitch.abs() > 1e-4
            || d_yaw.abs() > 1e-4
        {
            let final_pitch = (pitch + extra_pitch).clamp(-89.0, 89.0);
            tf.rotation = mc_orientation(yaw, final_pitch, extra_roll_rad);
        }
    }

    *gtf = GlobalTransform::from(*tf);
}

pub fn register_infantry_camera(app: &mut App) {
    app.add_systems(
        PostUpdate,
        apply_infantry_camera_effects
            .after(TransformSystems::Propagate)
            .before(CameraUpdateSystems),
    );
}
