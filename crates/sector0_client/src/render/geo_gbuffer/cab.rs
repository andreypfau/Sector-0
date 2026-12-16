//! Cab occupants share the vehicle's sampled hull and steering-wheel transforms.
use super::{
    BakedGeoMesh, EntityMotion, ExtractedGeoFrame, GeoDrawBatch, GeoInstanceGpu, GpuGeoRegistry,
    JoinedGame, NetworkEntities, Sector0ClientWorldState, UavControlState, VehicleBoneRoles,
    VehicleControlState, avatar, fall, local, peer, peer_draw::PeerDraw,
};
use crate::geo_mesh::steering_wheel_deg;
use crate::render::viewmodel_pass::solve_two_bone_ik;
use crate::vehicle::{
    camera::{dir_to_mc_yaw_pitch, wrap_deg_180},
    catalog::VehicleSpecCatalog,
    control::VehicleCameraMode,
};
use bevy::prelude::*;
use glam::{Mat4, Quat, Vec3};
use mcrs_minecraft_client::local_player_body::LocalPlayerBody;
use mcrs_minecraft_client_world::player::Player;
use mcrs_minecraft_entity_render::{
    EntityAssets, EntityClock, EntitySlot, EntityViews, PlayerModel, PlayerSkin, SlotArena,
};
use mcrs_minecraft_entity_visual::SyncedData;
use mcrs_minecraft_game_mode::{GameMode, PlayerGameMode};
use sector0_data::vehicle::{SeatDef, SeatRole};
use std::collections::HashMap;

const CHEST_X: f32 = 6.2 / 8.;
const CHEST_Z: f32 = 3. / 4.;

#[derive(Resource, Default)]
pub(super) struct Cabins {
    riders: HashMap<u32, Occupant>,
    wheels: HashMap<u32, f32>,
    masked: Vec<Entity>,
}

struct Occupant {
    skin: peer::Skin,
    rider: Rider,
    pos: [f64; 3],
    host: Option<Entity>,
    generation: u32,
}

// Local seat input is optimistic. Ignore stale occupancy packets for our own
// id on the old seat, including just after an exit.
fn occupant(
    world: &Sector0ClientWorldState,
    ctrl: Option<&VehicleControlState>,
    local_id: Option<u32>,
    vehicle_id: u32,
    seat: &str,
) -> Option<u32> {
    if ctrl.is_some_and(|c| {
        c.seated_vehicle_id == Some(vehicle_id)
            && c.seated_seat_id.as_deref().unwrap_or("driver_main") == seat
    }) {
        return local_id;
    }
    world
        .seat_occupant(vehicle_id, seat)
        .filter(|id| Some(*id) != local_id)
}

// Release only world bits we actually masked, before the on-foot systems make
// this frame's visibility decisions. Inventory figures and labels stay native.
pub(super) fn restore(
    mut cabins: ResMut<Cabins>,
    mut arena: ResMut<SlotArena>,
    slots: Query<(&EntitySlot, Option<&EntityViews>)>,
) {
    for host in cabins.masked.drain(..) {
        if let Ok((slot, views)) = slots.get(host)
            && let Some(mut cull) = arena.cull(slot.slot).copied()
        {
            cull.flags |= views.copied().unwrap_or(EntityViews::WORLD).cull_flags()
                & EntityViews::WORLD.cull_flags();
            arena.write_cull(slot.slot, cull);
        }
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(super) fn animate(
    mut cabins: ResMut<Cabins>,
    mut arena: ResMut<SlotArena>,
    world: Res<Sector0ClientWorldState>,
    catalog: Res<VehicleSpecCatalog>,
    ctrl: Option<Res<VehicleControlState>>,
    assets: Option<Res<EntityAssets>>,
    network: Option<Res<NetworkEntities>>,
    time: Res<Time>,
    clock: Option<Res<EntityClock>>,
    joined: Query<&JoinedGame>,
    player: Query<(&SyncedData, Option<&PlayerGameMode>), With<Player>>,
    body: Query<Entity, With<LocalPlayerBody>>,
    hosts: Query<(
        Option<Ref<PlayerSkin>>,
        Option<&PlayerModel>,
        Option<&EntitySlot>,
        Option<&EntityMotion>,
        Option<&SyncedData>,
        Option<&peer::Rig>,
    )>,
) {
    let prev = std::mem::take(&mut cabins.riders);
    cabins
        .wheels
        .retain(|id, _| world.vehicles.contains_key(id));
    let local_id = joined
        .iter()
        .next()
        .and_then(|j| u32::try_from(j.player_id).ok());
    let ctrl = ctrl.as_deref();
    let t = clock.as_deref().map_or(1., |c| c.partial_tick);
    for (&vid, rec) in &world.vehicles {
        let Some(spec) = catalog.get(&rec.spec_id) else {
            continue;
        };
        let Some(wheels) = &spec.wheeled else {
            continue;
        };
        let target = steering_wheel_deg(
            rec.smooth_steer_angle_rad(),
            wheels.max_steer_deg.to_radians(),
        );
        let spin = *cabins
            .wheels
            .entry(vid)
            .and_modify(|v| *v = step_wheel(*v, target, time.delta_secs().min(0.1)))
            .or_insert(target);
        let Some(assets) = assets.as_deref() else {
            continue;
        };
        if rec.is_knocked_out() {
            continue;
        }
        let (hull_yaw, _) = dir_to_mc_yaw_pitch(rec.smooth_hull_quat() * Vec3::NEG_Z);
        for seat in spec.seats.iter().filter(|s| s.parent_bone == "cab") {
            let Some(id) = occupant(&world, ctrl, local_id, vid, &seat.id) else {
                continue;
            };
            let own = Some(id) == local_id;
            if fall::dead(&world, id) || cabins.riders.contains_key(&id) {
                continue;
            }
            let host = if own {
                if player.single().is_ok_and(|(data, mode)| {
                    data.is_dying()
                        || data.is_invisible()
                        || mode.is_some_and(|m| m.0 == GameMode::Spectator)
                }) {
                    continue;
                }
                body.single().ok()
            } else {
                network.as_deref().and_then(|n| n.get(id as i32))
            };
            let (skin, model, slot, motion, data, rig) =
                host.and_then(|e| hosts.get(e).ok()).unwrap_or_default();
            if data.is_some_and(|d| d.is_dying() || d.is_invisible()) {
                continue;
            }
            let slim = matches!(model, Some(PlayerModel::Slim));
            let skin = if let Some(rig) = rig {
                rig.skin.clone()
            } else if let Some(old) = prev.get(&id)
                && old.host == host
                && old.generation == assets.generation
                && old.skin.slim == slim
                && !skin.as_ref().is_some_and(|s| s.is_changed())
            {
                old.skin.clone()
            } else if let Some(skin) = peer::Skin::resolve(assets, skin.as_deref(), slim) {
                skin
            } else {
                continue;
            };
            let (yaw, pitch) = if let Some(c) = ctrl.filter(|_| own) {
                (c.view_yaw_deg, c.view_pitch_deg)
            } else if let Some(m) = motion {
                (
                    m.previous.yaw + t * wrap_deg_180(m.current.yaw - m.previous.yaw),
                    m.previous.pitch + t * (m.current.pitch - m.previous.pitch),
                )
            } else {
                (hull_yaw, 0.)
            };
            let head = if yaw.is_finite() && pitch.is_finite() {
                Quat::from_rotation_y(wrap_deg_180(hull_yaw - yaw).clamp(-70., 70.).to_radians())
                    * Quat::from_rotation_x((-pitch).clamp(-35., 30.).to_radians())
            } else {
                Quat::IDENTITY
            };
            if let (Some(e), Some(slot)) = (host, slot)
                && let Some(mut cull) = arena.cull(slot.slot).copied()
                && cull.flags & EntityViews::WORLD.cull_flags() != 0
            {
                cull.flags &= !EntityViews::WORLD.cull_flags();
                arena.write_cull(slot.slot, cull);
                cabins.masked.push(e);
            }
            cabins.riders.insert(
                id,
                Occupant {
                    skin,
                    host,
                    generation: assets.generation,
                    rider: Rider::new(vid, seat, spin, head),
                    pos: rec.smooth_pos(),
                },
            );
        }
    }
}

impl Occupant {
    fn draw(&self, id: u32, first: bool, light: [f32; 2], out: &mut Vec<PeerDraw>) {
        let mut draw = PeerDraw {
            local: Some(Box::new(local::Appearance {
                view: if first {
                    local::View::Shadow
                } else {
                    local::View::World
                },
                gear: Default::default(),
            })),
            flinch: None,
            fallen: None,
            skin: self.skin.clone(),
            pose: peer::Pose {
                cab: Some(self.rider),
                ..Default::default()
            },
            entity: id,
            pos: self.pos,
            yaw: 0.,
            weapon: String::new(),
            attachments: Default::default(),
            light,
            length: 0.,
            destroyed_mask: 0,
            mutilation_mask: 0,
            crushed: false,
        };
        draw.skin.key.push_str(":cab");
        if first {
            out.push(draw.clone());
            if let Some(local) = &mut draw.local {
                local.view = local::View::First { arms: true };
            }
            if self.rider.driver {
                draw.pose.cab = Some(Rider {
                    driver_view: true,
                    ..self.rider
                });
                draw.skin.key.push_str(":driver");
            } else {
                draw.skin.key.push_str(":first");
            }
        }
        out.push(draw);
    }
}

impl Cabins {
    pub(super) fn contains(&self, id: u32) -> bool {
        self.riders.contains_key(&id)
    }

    pub(super) fn extract(
        &self,
        main: &World,
        local_id: Option<u32>,
        frame: &mut ExtractedGeoFrame,
    ) {
        frame.wheels.clone_from(&self.wheels);
        let first = main
            .get_resource::<VehicleControlState>()
            .is_some_and(|c| c.camera_mode == VehicleCameraMode::FirstPersonCab)
            && !main
                .get_resource::<UavControlState>()
                .is_some_and(UavControlState::is_live_feed)
            && !main
                .get_resource::<crate::tactical::artillery::ArtilleryMapState>()
                .is_some_and(|s| s.open);
        for (&id, row) in &self.riders {
            if frame.hidden_1p_vehicle_id == Some(row.rider.vehicle_id) {
                continue;
            }
            let seat_pos = [
                row.pos[0],
                row.pos[1] + f64::from(row.rider.eye_y.max(1.2)),
                row.pos[2],
            ];
            let (block, sky) = super::sample_voxel_light(main.get_resource(), seat_pos);
            row.draw(
                id,
                first && local_id == Some(id),
                [block, sky],
                &mut frame.peers,
            );
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Rider {
    vehicle_id: u32,
    seat: Vec3,
    eye_y: f32,
    eye_z: f32,
    driver: bool,
    pub driver_view: bool,
    spin: f32,
    head: Quat,
}

impl Rider {
    pub(super) fn packed_pose(
        &self,
        reg: &GpuGeoRegistry,
        instances: &[GeoInstanceGpu],
        matrices: &[[[f32; 4]; 4]],
        batches: &[GeoDrawBatch],
        slim: bool,
    ) -> Option<(Mat4, avatar::Palette)> {
        let batch = batches
            .iter()
            .find(|b| b.caster_id == self.vehicle_id && !b.is_track_links)?;
        let asset = reg.assets.get(&batch.spec_id)?.as_ref()?;
        let packed = instances.get(batch.instance_index as usize)?;
        let [offset, ..] = packed.meta;
        let bone = |i| {
            matrices
                .get(offset as usize + i)
                .map(Mat4::from_cols_array_2d)
        };
        let pose = self.pose(&asset.baked, &asset.roles, bone, slim)?;
        Some((Mat4::from_cols_array_2d(&packed.hull_from_model), pose))
    }

    fn new(vehicle_id: u32, seat: &SeatDef, spin: f32, head: Quat) -> Self {
        let [x, y, z] = seat.seat_pos;
        let [_, eye_y, eye_z] = seat.eye_pos;
        Self {
            vehicle_id,
            seat: Vec3::new(-x, y, z),
            eye_y,
            eye_z,
            driver: seat.role == SeatRole::DriverMain,
            driver_view: false,
            spin,
            head,
        }
    }

    fn pose(
        &self,
        mesh: &BakedGeoMesh,
        roles: &VehicleBoneRoles,
        bone: impl Fn(usize) -> Option<Mat4>,
        slim: bool,
    ) -> Option<avatar::Palette> {
        let cab = bone(*mesh.bone_by_name.get("cab")?)?;
        let u = mesh.units_per_meter.max(1.);
        let wheel_idx = roles.steering_wheel_bone?;
        let pivot = mesh.bones.get(wheel_idx)?.pivot_m;
        let wheel = cab.inverse() * bone(wheel_idx)?;
        let seat = self.seat;
        let eye = self.eye_y;
        let shoulder_z = if self.driver {
            (seat.z - 1.).min(pivot.z * u + 5.6)
        } else {
            seat.z + 0.9
        };
        let back = if self.driver {
            shoulder_z + 1.1
        } else {
            seat.z + 1.6
        };
        let point = |dx, y, z| Vec3::new(seat.x + dx, y, z) / u;
        let scale = |x, z| Mat4::from_scale(Vec3::new(x, 1., z) * (16. / u));
        let chest = scale(CHEST_X, CHEST_Z);
        let torso = |dy: f32| {
            // The authored eye sits behind the leaning driver's collar. In
            // the eye pass alone, taper the chest from the unchanged pelvis
            // to just under the eye, clear of the wheel and dashboard.
            let t = if self.driver_view { (dy + 4.) / 8. } else { 0. };
            let y = eye - 8.2 + dy - 1.1 * t;
            let z = back + (self.eye_z - 0.1 - back) * t;
            cab * Mat4::from_translation(Vec3::new(seat.x, y, z) / u) * chest
        };
        // Pivot on the top ring of the shirt. A small tuck on nods keeps
        // the lower face in contact without adding a separate neck block.
        let nod = (self.head * Vec3::Z).y.abs();
        let mut head_base = Vec3::new(seat.x, eye - 4.32 - 0.6 * nod, back - 0.15) / u;
        if let Some([lo, hi]) = roles.cab_walls_x {
            // A turned, nodding head projects further toward the door. Lean
            // inward by just the excess of its padded skin box, leaving the
            // camera and the player's full range of free look untouched.
            let lateral = self.head.inverse() * Vec3::X;
            let half = lateral.abs().dot(Vec3::new(3.06, 3.22, 3.06)) / u;
            let center = head_base.x + lateral.y * 2.72 / u;
            head_base.x += center.max(lo + half + 0.001).min(hi - half - 0.001) - center;
        }
        let head = cab * avatar::frame(head_base, self.head);
        let size = scale(5.44 / 8., 5.44 / 8.);
        let head_top = head * Mat4::from_translation(Vec3::Y * (5.44 / u)) * size;
        let head_bottom = head * size;
        let arms = |side: f32| {
            let shoulder = point(side * 2.55, eye - 5.2, shoulder_z);
            let grip = if self.driver {
                let target = hand_target(self.spin, side < 0.);
                // Undo the spin in the contact's clock angle before applying
                // the actual wheel bone. A gripping hand has a fixed local
                // offset, including on the tilted column and on slopes.
                let (s, c) = (target.clock - self.spin).to_radians().sin_cos();
                wheel
                    .transform_point3(pivot + Vec3::new(3.45 * s, 3.45 * c, 1.05 + target.lift) / u)
            } else if side > 0. && seat.x > 1. {
                point(2., seat.y + 1.2, seat.z - 5.5)
            } else {
                point(side * 2., seat.y - 0.8, seat.z - 4.6)
            };
            let pole = shoulder + Vec3::new(0.08 * side, -0.94, 0.33);
            let mut elbow = solve_two_bone_ik(shoulder, grip, pole, 0.255, 0.255);
            if let Some([lo, hi]) = roles.cab_walls_x {
                // Leave a margin for the rotated sleeve near the door.
                let clearance = 2.65 * std::f32::consts::FRAC_1_SQRT_2 / u + 0.04;
                let wall_x = elbow.x.max(lo + clearance).min(hi - clearance);
                if (wall_x - elbow.x).abs() > 1e-6 {
                    elbow = tuck_elbow(shoulder, grip, elbow, wall_x);
                }
            }
            let sleeve = scale(if slim { 2.15 / 3. } else { 2.65 / 4. }, 2.65 / 4.);
            let mut arm = avatar::limb(shoulder, elbow, grip);
            if self.driver_view
                && let Some(root) = arm.first_mut()
            {
                // In the eye pass the collar recedes to clear the dashboard.
                // Sew the sleeve's existing top ring into that same surface.
                // Keep the elbow, forearm and contact exactly as in the world.
                *root = Mat4::from_translation(point(side * 2.9, eye - 5.75, self.eye_z - 0.6));
            }
            arm.map(|m| cab * m * sleeve)
        };
        let legs = |side: f32| {
            let hip = point(1.55 * side, eye - 11.8, back + 0.35);
            let foot = point(1.85 * side, seat.y - 5., seat.z - 6.);
            let knee = point(1.85 * side, eye - 11.8, seat.z - 4.8);
            avatar::limb(hip, knee, foot).map(|m| cab * m * scale(2.9 / 4., 2.9 / 4.))
        };
        let [rs, re, rh] = arms(1.);
        let [ls, le, lh] = arms(-1.);
        let [rp, rk, rf] = legs(1.);
        let [lp, lk, lf] = legs(-1.);
        let palette = [
            head_top,
            head_bottom,
            torso(4.),
            torso(0.),
            torso(-4.),
            rs,
            re,
            rh,
            ls,
            le,
            lh,
            rp,
            rk,
            rf,
            lp,
            lk,
            lf,
        ];
        palette.iter().all(|m| m.is_finite()).then_some(palette)
    }
}

// With equal upper and lower arm lengths the elbow lies on a circle around
// the shoulder-to-hand axis. Slide along it to protect the door clearance
// without shortening either segment or shifting the grip.
fn tuck_elbow(shoulder: Vec3, grip: Vec3, elbow: Vec3, wall_x: f32) -> Vec3 {
    let axis = (grip - shoulder).normalize_or_zero();
    let Some(x) = (Vec3::X - axis * axis.x).try_normalize() else {
        return elbow;
    };
    let tangent = axis.cross(x);
    let center = (shoulder + grip) * 0.5;
    let radial = elbow - center;
    let radius = radial.length();
    let along = ((wall_x - center.x) / x.x.max(1e-6)).clamp(-radius, radius);
    let across = (radius * radius - along * along).max(0.).sqrt();
    center + x * along + tangent * across.copysign(radial.dot(tangent))
}

#[derive(Clone, Copy)]
struct Hand {
    clock: f32,
    lift: f32,
}

// Keep the full ±185° angle. Inferring it from a matrix would swap the hands
// at ±180°. Reversing the turn retraces the same arc, even during a release.
fn hand_target(spin: f32, left: bool) -> Hand {
    let spin = if spin.is_finite() { spin } else { 0. };
    if spin < 0. {
        let mirrored = hand_target(-spin, !left);
        return Hand {
            clock: -mirrored.clock,
            ..mirrored
        };
    }
    // The last transfer ends at 183.96°. Both hands are planted before
    // the wheel stops at 185°, including when the driver holds full lock.
    const PERIOD: f32 = 78.;
    const LOCKED: f32 = 0.68;
    let base = if left { -88. } else { 88. };
    let start = 42. + if left { PERIOD * 0.5 } else { 0. };
    if spin <= start {
        return Hand {
            clock: base + spin,
            lift: 0.,
        };
    }
    let phase = ((spin - start) / PERIOD).fract();
    let release = base + start;
    if phase < 1. - LOCKED {
        let t = phase / (1. - LOCKED);
        Hand {
            clock: release - PERIOD * LOCKED * t * t * (3. - 2. * t),
            lift: 1.15 * (std::f32::consts::PI * t).sin(),
        }
    } else {
        Hand {
            clock: release - PERIOD * (1. - phase),
            lift: 0.,
        }
    }
}

fn step_wheel(current: f32, target: f32, dt: f32) -> f32 {
    let current = if current.is_finite() { current } else { 0. };
    let target = if target.is_finite() { target } else { 0. };
    if !dt.is_finite() || dt <= 0. {
        return current;
    }
    let delta = target - current;
    if delta.abs() <= 0.05 {
        return target;
    }
    let limit = 165. * dt;
    current + (delta * (1. - (-8.5 * dt).exp())).clamp(-limit, limit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geo_mesh::{
        bake_geo_model, evaluate_steered_bone_matrices, resolve_vehicle_bone_roles,
    };
    use sector0_data::{
        geo::parse_geo_json,
        vehicle::{VehicleSpec, parse_vehicle_spec},
    };
    use std::{fs, path::Path};

    fn fixture(id: &str) -> (VehicleSpec, BakedGeoMesh, VehicleBoneRoles) {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets/vehicles")
            .join(id);
        let read = |ext: &str| fs::read_to_string(dir.join(format!("{id}.{ext}.json"))).unwrap();
        let spec = parse_vehicle_spec(&read("sector0")).unwrap();
        let mesh = bake_geo_model(&parse_geo_json(&read("geo")).unwrap(), spec.units_per_meter);
        let roles = resolve_vehicle_bone_roles(&mesh, Some(&spec));
        (spec, mesh, roles)
    }

    #[test]
    fn camera_and_occupant_share_the_hull_sample_and_release_native_visibility_on_exit() {
        use crate::protocol_bridge::ClientVehicleRecord;
        use crate::vehicle::camera::override_vehicle_camera;
        use mcrs_minecraft_client::camera::PlayerCamera;
        use mcrs_minecraft_entity_render::{CULL_VALID, CullRecord, SkinImage};
        let (spec, _, _) = fixture("m142_himars");
        let mut world = Sector0ClientWorldState::default();
        let mut rec = ClientVehicleRecord {
            vehicle_id: 7,
            spec_id: spec.id.clone(),
            ..Default::default()
        };
        rec.sampled.valid = true;
        rec.sampled.pos = [201.25, 82.4, -4.55];
        rec.sampled.hull_rot = Quat::from_euler(glam::EulerRot::YXZ, 0.53, 0.15, -0.07);
        let (yaw, _) = dir_to_mc_yaw_pitch(rec.sampled.hull_rot * Vec3::NEG_Z);
        let [x, y, z] = spec.seats[0].eye_pos;
        let eye = glam::DVec3::from_array(rec.sampled.pos)
            + (rec.sampled.hull_rot * (Vec3::new(-x, y, z) / spec.units_per_meter)).as_dvec3();
        world.vehicles.insert(7, rec);
        let ctrl = VehicleControlState {
            seated_vehicle_id: Some(7),
            seated_seat_id: Some(spec.seats[0].id.clone()),
            camera_mode: VehicleCameraMode::FirstPersonCab,
            view_yaw_deg: yaw + 22.,
            view_pitch_deg: 43.,
            ..Default::default()
        };
        let mut arena = SlotArena::default();
        let slot = arena.allocate();
        let flags = CULL_VALID | EntityViews::WORLD.cull_flags() | EntityViews::FIGURE.cull_flags();
        arena.write_cull(
            slot,
            CullRecord {
                flags,
                ..Default::default()
            },
        );
        let mut app = App::new();
        app.insert_resource(ctrl)
            .insert_resource(world)
            .insert_resource(arena)
            .insert_resource(VehicleSpecCatalog {
                specs: [(spec.id.clone(), spec)].into(),
                ..Default::default()
            })
            .init_resource::<Time>()
            .init_resource::<EntityAssets>()
            .init_resource::<Cabins>()
            .add_systems(
                PostUpdate,
                (restore, override_vehicle_camera, animate).chain(),
            );
        app.world_mut().spawn((
            PlayerCamera,
            Transform::default(),
            GlobalTransform::default(),
            Projection::Perspective(Default::default()),
        ));
        app.world_mut().spawn(JoinedGame {
            player_id: 42,
            dimensions: vec![],
        });
        app.world_mut().spawn((Player, SyncedData::default()));
        let skin = SkinImage::from_rgba(64, 64, vec![255; 64 * 64 * 4]).unwrap();
        app.world_mut().spawn((
            LocalPlayerBody,
            PlayerSkin(skin),
            PlayerModel::Slim,
            EntityViews::WORLD,
            EntitySlot {
                slot,
                definition: 0,
            },
        ));
        let visibility = |app: &App| {
            app.world()
                .resource::<SlotArena>()
                .cull(slot)
                .unwrap()
                .flags
        };
        app.update();
        let ctrl = app.world().resource::<VehicleControlState>();
        assert!(ctrl.last_camera_world_pos.abs_diff_eq(eye, 1e-6));
        let draw = &app.world().resource::<Cabins>().riders[&42];
        assert!(draw.rider.driver && draw.skin.slim);
        assert_eq!(visibility(&app), flags & !EntityViews::WORLD.cull_flags());
        let mut ctrl = app.world_mut().resource_mut::<VehicleControlState>();
        ctrl.seated_seat_id = Some("commander_sight".to_owned());
        ctrl.camera_mode = VehicleCameraMode::ThirdPersonFront;
        app.update();
        let row = &app.world().resource::<Cabins>().riders[&42];
        assert!(!row.rider.driver);
        assert_eq!(visibility(&app), flags & !EntityViews::WORLD.cull_flags());
        app.world_mut()
            .resource_mut::<VehicleControlState>()
            .unseat_and_reset();
        app.update();
        assert!(!app.world().resource::<Cabins>().contains(42));
        assert_eq!(visibility(&app), flags);
    }

    #[test]
    fn optimistic_local_switch_and_exit_never_leave_the_old_seat_occupied() {
        let mut world = Sector0ClientWorldState::default();
        world.seat_occupancy.insert(
            7,
            [
                ("driver_main".to_owned(), 42),
                ("commander_sight".to_owned(), 5),
            ]
            .into(),
        );
        let mut ctrl = VehicleControlState {
            seated_vehicle_id: Some(7),
            seated_seat_id: Some("driver_main".to_owned()),
            ..Default::default()
        };
        let seats = |ctrl: &VehicleControlState| {
            ["driver_main", "gunner_override", "commander_sight"]
                .map(|s| occupant(&world, Some(ctrl), Some(42), 7, s))
        };
        assert_eq!(seats(&ctrl), [Some(42), None, Some(5)]);
        ctrl.seated_seat_id = Some("gunner_override".to_owned());
        assert_eq!(seats(&ctrl), [None, Some(42), Some(5)]);
        ctrl.unseat_and_reset();
        assert_eq!(seats(&ctrl), [None, None, Some(5)]);
    }

    #[test]
    fn cab_view_hides_only_own_head_and_keeps_full_shadow() {
        let mut out = vec![];
        let (spec, _, _) = fixture("bm21_grad");
        let row = Occupant {
            skin: peer::Skin {
                key: "skin:seat".to_owned(),
                slim: false,
                pixels: vec![0; 64 * 64 * 4].into(),
            },
            rider: Rider::new(1, &spec.seats[0], 95., Quat::IDENTITY),
            pos: [1., 2., 3.],
            host: None,
            generation: 0,
        };
        for first in [true, false, true] {
            out.clear();
            row.draw(42, first, [0., 240.], &mut out);
            assert_eq!(out.len(), if first { 2 } else { 1 });
            let views: Vec<_> = out.iter().map(|p| p.local.as_ref().unwrap().view).collect();
            if first {
                assert_eq!(
                    views,
                    [local::View::Shadow, local::View::First { arms: true }]
                );
                assert_ne!(out[0].skin.key, out[1].skin.key);
            } else {
                assert_eq!(views, [local::View::World]);
            }
            assert!(
                out.iter()
                    .all(|draw| draw.pose.cab.is_some() && draw.weapon.is_empty())
            );
        }
    }

    fn seated_mesh(slim: bool, first: bool) -> BakedGeoMesh {
        avatar::seated_skin(slim, first, &mut image::RgbaImage::new(64, 64))
    }

    #[test]
    fn driver_sleeves_meet_the_recessed_shirt_without_moving_the_elbows_hands_or_world_skin() {
        let visible = seated_mesh(false, true);
        for id in ["bm21_grad", "m142_himars"] {
            let (spec, mesh, roles) = fixture(id);
            let bones = evaluate_steered_bone_matrices(&mesh, &roles, &Default::default(), 118.);
            for seat in spec.seats.iter().filter(|s| s.parent_bone == "cab") {
                let [x, y, z] = seat.eye_pos;
                let eye = Vec3::new(-x, y, z) / spec.units_per_meter;
                let occupant = Occupant {
                    skin: peer::Skin {
                        key: "skin:seat".to_owned(),
                        slim: false,
                        pixels: vec![0; 64 * 64 * 4].into(),
                    },
                    rider: Rider::new(1, seat, 118., Quat::IDENTITY),
                    host: None,
                    generation: 0,
                    pos: [0.; 3],
                };
                let mut draws = vec![];
                occupant.draw(42, true, [0., 240.], &mut draws);
                occupant.draw(42, false, [0., 240.], &mut draws);
                let poses: Vec<_> = draws
                    .iter()
                    .map(|d| {
                        d.pose
                            .cab
                            .unwrap()
                            .pose(&mesh, &roles, |i| bones.get(i).copied(), false)
                            .unwrap()
                    })
                    .collect();
                let [shadow, first, world] = poses.as_slice() else {
                    panic!("missing cab pass")
                };
                assert_eq!(shadow, world);
                assert_eq!(&first[6..8], &world[6..8]);
                assert_eq!(&first[9..], &world[9..]);
                if seat.role != SeatRole::DriverMain {
                    assert_eq!(first, world);
                    continue;
                }
                for shoulder in [5, 8] {
                    let top = first[2]
                        .inverse()
                        .transform_point3(first[shoulder].w_axis.truncate());
                    assert!(
                        top.x.abs() < 0.25 && top.z.abs() < 0.125 && (-0.08..0.).contains(&top.y),
                        "{id} seam must sit inside the shirt {top:?}"
                    );
                }
                // Elevation of the nearest projected shirt edge in the cab.
                let edge = |body: &avatar::Palette| {
                    visible
                        .vertices
                        .iter()
                        .filter(|v| (2..=4).contains(&v.bone_idx))
                        .map(|v| {
                            let r = body[v.bone_idx as usize].transform_point3(v.pos.into()) - eye;
                            (-r.y).atan2(-r.z).to_degrees()
                        })
                        .fold(90., f32::min)
                };
                assert!(edge(world) < 63.);
                assert!(
                    edge(first) >= 69.,
                    "{id} collar enters at {} degrees",
                    edge(first)
                );
                assert!(
                    edge(first) < 85.,
                    "torso should still be visible looking down"
                );
                // The actual shoulder joints must also clear the central 240
                // pixels of the driver's 1280×720 view at 28° down.
                for v in visible
                    .vertices
                    .iter()
                    .filter(|v| matches!(v.bone_idx, 5 | 8))
                {
                    let r = first[v.bone_idx as usize].transform_point3(v.pos.into()) - eye;
                    let view = Quat::from_rotation_x(28_f32.to_radians()) * r;
                    let half = -view.z * 35_f32.to_radians().tan();
                    if view.y.abs() >= half {
                        continue;
                    }
                    let offset = 360. * view.x.abs() / half;
                    assert!(offset > 120., "{id} shoulder at {offset} px from center");
                }
            }
        }
    }

    #[test]
    fn packed_override_turns_only_the_rim_and_keeps_a_locked_hand_on_one_spoke() {
        use crate::protocol_bridge::ClientVehicleRecord;
        let (spec, mesh, roles) = fixture("bm21_grad");
        let seat = spec
            .seats
            .iter()
            .find(|s| s.role == SeatRole::DriverMain)
            .unwrap();
        let wheel = roles.steering_wheel_bone.unwrap();
        let pivot = mesh.bones[wheel].pivot_m;
        let mut rec = ClientVehicleRecord {
            vehicle_id: 7,
            spec_id: spec.id.clone(),
            ..Default::default()
        };
        rec.sampled.valid = true;
        rec.sampled.steer_angle_rad = roles.max_steer_rad;
        rec.sampled.hull_rot = Quat::from_rotation_y(0.35);
        rec.sampled.pos = [800_003.25, 82.4, -4.55];
        let meshes = [(spec.id.clone(), (&mesh, &roles))].into();
        let raw = crate::geo_mesh::evaluate_bone_matrices(&mesh, &roles, &rec);
        let vehicles = [(rec, 0., 240.)];
        let mut initial = None;
        for deg in [-42., 0., 15., 42.] {
            let (rows, packed, _) = super::super::pack_animated(
                &vehicles,
                &meshes,
                &HashMap::new(),
                [50_000, 5, 0],
                &HashMap::new(),
                &[(7, deg)].into(),
            );
            assert!((rows[0].hull_from_model[3][0] - 3.25).abs() < 1e-5);
            let bone = |i: usize| packed.get(i).map(Mat4::from_cols_array_2d);
            for road in &roles.wheeled {
                assert_eq!(bone(road.bone_idx).unwrap(), raw[road.bone_idx]);
            }
            let rim = bone(wheel).unwrap();
            let up = rim.transform_vector3(Vec3::Y);
            assert!((up.x - deg.to_radians().sin()).abs() < 1e-4);
            let body = Rider::new(7, seat, deg, Quat::IDENTITY)
                .pose(&mesh, &roles, bone, false)
                .unwrap();
            let locked =
                [7, 10].map(|i| rim.inverse().transform_point3(body[i].w_axis.truncate()) - pivot);
            for (p, rest) in locked.into_iter().zip(*initial.get_or_insert(locked)) {
                assert!(p.abs_diff_eq(rest, 1e-5));
            }
        }
    }

    #[test]
    fn seated_skin_has_no_neck_block_or_extra_shoulder_caps() {
        for slim in [false, true] {
            for skin in [seated_mesh(slim, false), seated_mesh(slim, true)] {
                let count = |start, stop| {
                    skin.vertices
                        .iter()
                        .filter(|v| (start..stop).contains(&v.bone_idx))
                        .count()
                };
                assert_eq!(count(2, 5), 40, "only the shirt, no neck or shoulder boxes");
                assert_eq!(count(5, 8), 40, "right sleeve has one continuous surface");
                assert_eq!(count(8, 11), 40, "left sleeve has one continuous surface");
            }
        }
    }

    #[test]
    fn head_meets_the_shirt_in_both_cabs_without_a_spacer() {
        for id in ["bm21_grad", "m142_himars"] {
            let (spec, mesh, roles) = fixture(id);
            let bones = evaluate_steered_bone_matrices(&mesh, &roles, &Default::default(), 0.);
            let cab = bones[mesh.bone_by_name["cab"]].inverse();
            for seat in spec.seats.iter().filter(|s| s.parent_bone == "cab") {
                for yaw in [-70_f32, 0., 70.] {
                    for pitch in [-35_f32, 0., 30.] {
                        let head = Quat::from_rotation_y(yaw.to_radians())
                            * Quat::from_rotation_x(pitch.to_radians());
                        let pose = Rider::new(1, seat, 0., head)
                            .pose(&mesh, &roles, |i| bones.get(i).copied(), false)
                            .unwrap();
                        let offset = cab.transform_vector3(
                            pose[1].w_axis.truncate() - pose[2].w_axis.truncate(),
                        ) * mesh.units_per_meter;
                        assert!(
                            (-0.65..=0.).contains(&offset.y),
                            "{id} {yaw} {pitch} {offset:?}"
                        );
                        assert!(offset.x.abs() < 3. && offset.z.abs() < 1.);
                    }
                }
            }
        }
    }

    #[test]
    fn head_turns_stay_in_the_cab_even_with_the_outer_skin_layer() {
        let skin = seated_mesh(false, false);
        for id in ["bm21_grad", "m142_himars"] {
            let (spec, mesh, roles) = fixture(id);
            let [lo, hi] = roles.cab_walls_x.unwrap();
            let bones = evaluate_steered_bone_matrices(&mesh, &roles, &Default::default(), 0.);
            for seat in spec.seats.iter().filter(|s| s.parent_bone == "cab") {
                for yaw in [-70_f32, -63., 0., 63., 70.] {
                    for pitch in [-35_f32, 0., 30.] {
                        let head = Quat::from_rotation_y(yaw.to_radians())
                            * Quat::from_rotation_x(pitch.to_radians());
                        let body = Rider::new(1, seat, 0., head)
                            .pose(&mesh, &roles, |i| bones.get(i).copied(), false)
                            .unwrap();
                        for v in skin.vertices.iter().filter(|v| v.bone_idx <= 1) {
                            let p = body[v.bone_idx as usize].transform_point3(v.pos.into());
                            assert!(
                                (lo..=hi).contains(&p.x),
                                "{id} {:?} {yaw} {pitch} {p:?}",
                                seat.role
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn every_cab_skin_stays_inside_doors_and_driver_follows_the_real_tilted_rim() {
        for id in ["bm21_grad", "m142_himars"] {
            let (spec, mesh, roles) = fixture(id);
            let u = spec.units_per_meter;
            let wheel = roles.steering_wheel_bone.unwrap();
            let pivot = mesh.bones[wheel].pivot_m;
            let cab = mesh.bone_by_name["cab"];
            let wall = mesh
                .vertices
                .iter()
                .filter(|v| v.bone_idx as usize == cab)
                .map(|v| v.pos[0].abs())
                .fold(0., f32::max);
            let skins = [seated_mesh(false, false), seated_mesh(true, false)];
            for seat in spec.seats.iter().filter(|s| s.parent_bone == "cab") {
                let driver = seat.role == SeatRole::DriverMain;
                let mut rest = None;
                for deg in std::iter::once(0).chain(-185..=185) {
                    let spin = deg as f32;
                    let bones =
                        evaluate_steered_bone_matrices(&mesh, &roles, &Default::default(), spin);
                    let rider = Rider::new(1, seat, spin, Quat::IDENTITY);
                    let pose = |slim| {
                        rider
                            .pose(&mesh, &roles, |i| bones.get(i).copied(), slim)
                            .unwrap()
                    };
                    let body = pose(false);
                    let center = |i: usize| body[i].w_axis.truncate();
                    assert!(body.iter().all(|m| m.is_finite()));
                    let at_rest = rest.get_or_insert(body);
                    assert!(seat.eye_pos[1] / u - center(2).y > 0.20);
                    assert!((-0.65..=0.).contains(&((center(1).y - center(2).y) * u)));
                    assert!(center(13).z < center(11).z - 0.25);
                    assert!(center(16).z < center(14).z - 0.25);
                    for (shoulder, elbow, hand) in [(5, 6, 7), (8, 9, 10)] {
                        assert!((center(shoulder).distance(center(elbow)) - 0.255).abs() < 1e-4);
                        assert!((center(hand).distance(center(elbow)) - 0.255).abs() < 1e-4);
                        if driver {
                            let local =
                                bones[wheel].inverse().transform_point3(center(hand)) - pivot;
                            assert!((local.truncate().length() * u - 3.45).abs() < 1e-4);
                            assert!(
                                (local.z * u - 1.05 - hand_target(spin, hand == 10).lift).abs()
                                    < 1e-4
                            );
                        }
                    }
                    if !driver {
                        assert_eq!(&body, at_rest);
                    } else if deg == 0 {
                        assert!((center(7).y - center(10).y).abs() < 1e-5);
                        assert!(center(10).x < center(7).x);
                    } else if deg == 15 {
                        assert!(center(10).y > at_rest[10].w_axis.y + 0.025);
                        assert!(center(7).y < at_rest[7].w_axis.y - 0.025);
                    }
                    for (slim, skin) in [false, true].into_iter().zip(&skins) {
                        let posed = pose(slim);
                        for v in &skin.vertices {
                            let p = posed[v.bone_idx as usize].transform_point3(v.pos.into());
                            assert!(p.x.abs() < wall, "{id} {:?} {deg}° {p:?}", seat.role);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn regrips_clear_the_centreline_and_finish_before_the_wheel_stops() {
        for step in -1850..=1850 {
            let degrees = step as f32 * 0.1;
            let right = hand_target(degrees, false);
            let left = hand_target(degrees, true);
            assert!(
                left.clock <= -4. && right.clock >= 4.,
                "wrists at {degrees}"
            );
            assert!(left.lift.max(right.lift) <= 1.2, "reach at {degrees}");
            if degrees.abs() >= 184. {
                assert_eq!((right.lift, left.lift), (0., 0.), "at full lock {degrees}");
            }
        }
    }

    #[test]
    fn alternating_hands_are_continuous_and_retrace_on_reversal() {
        let mut last = [hand_target(-185., false), hand_target(-185., true)];
        for step in (-1850..=1850).chain((-1850..=1850).rev()) {
            let deg = step as f32 * 0.1;
            let hands = [hand_target(deg, false), hand_target(deg, true)];
            let [right, left] = hands;
            assert!(left.lift == 0. || right.lift == 0.);
            if left.lift == 0. && right.lift == 0. {
                assert!((right.clock - left.clock).abs() >= 97.9);
            }
            if deg.abs() <= 42. {
                assert_eq!((right.clock, left.clock), (88. + deg, -88. + deg));
                assert_eq!((right.lift, left.lift), (0., 0.));
            }
            let mirror = hand_target(-deg, true);
            assert_eq!(mirror.lift, right.lift);
            assert_eq!(mirror.clock, -right.clock);
            for (prev, curr) in last.into_iter().zip(hands) {
                assert!((prev.clock - curr.clock).abs() < 0.33);
                assert!((prev.lift - curr.lift).abs() < 0.02);
            }
            last = hands;
        }
        for (start, left) in [(42., false), (81., true), (120., false), (159., true)] {
            assert_eq!(hand_target(start, left).lift, 0.);
            assert!((hand_target(start + 12.48, left).lift - 1.15).abs() < 0.001);
        }
    }

    #[test]
    fn wheel_slew_is_time_based_and_returns_to_center() {
        assert_eq!(step_wheel(0., 185., 0.1), 16.5);
        assert_eq!(step_wheel(20., -185., f32::NAN), 20.);
        for fps in [30, 60, 144] {
            let dt = 1. / fps as f32;
            let mut spin = 0.;
            for _ in 0..fps / 2 {
                spin = step_wheel(spin, 185., dt);
            }
            assert!((spin - 82.5).abs() < 0.001);
            for _ in 0..fps {
                let prev = spin;
                spin = step_wheel(spin, -185., dt);
                assert!(prev > spin && prev - spin <= 165. * dt + 1e-4);
            }
            assert!((spin + 82.5).abs() < 0.001);
            for _ in 0..2 * fps {
                spin = step_wheel(spin, 0., dt);
            }
            assert_eq!(spin, 0.);
        }
    }
}
