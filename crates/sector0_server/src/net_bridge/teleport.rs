//! Relative teleports retain the client's current view. mcrs validates the
//! position but does not apply the look carried by the acknowledgement.
//! Without it a stationary player can stay misaligned until their next turn.
use bevy_app::{App, FixedPreUpdate, FixedUpdate};
use bevy_ecs::prelude::*;
use mcrs_minecraft_engine_player::{InboundDispatch, TeleportState, process_movement};
use mcrs_minecraft_engine_world::entity::physics::{Rotation, Transform};
use mcrs_minecraft_engine_world::tick::TickSet;
use mcrs_minecraft_network::event::Received;
use mcrs_minecraft_protocol_game::serverbound::{
    ServerboundAcceptTeleportation, ServerboundMovePlayerPosRot, ServerboundMovePlayerRot,
};
use std::collections::HashMap;

#[derive(Resource, Default)]
struct TeleportLooks(HashMap<Entity, (i32, Option<Rotation>)>);

pub(super) fn install(app: &mut App) {
    app.init_resource::<TeleportLooks>()
        .add_systems(FixedPreUpdate, snapshot.before(InboundDispatch))
        .add_observer(remember)
        .add_observer(newer_look::<ServerboundMovePlayerRot>)
        .add_observer(newer_look::<ServerboundMovePlayerPosRot>)
        .add_systems(
            FixedUpdate,
            apply_confirmed
                .in_set(TickSet::ClientInput)
                .after(process_movement),
        );
}

// The mcrs acknowledgement observer may run before or after ours. Capture the
// expected sequence number before dispatch, then defer to its validation.
fn snapshot(mut looks: ResMut<TeleportLooks>, players: Query<(Entity, &TeleportState)>) {
    looks.0.clear();
    looks.0.extend(
        players
            .iter()
            .filter_map(|(actor, state)| Some((actor, (state.pending()?.id, None)))),
    );
}

fn remember(event: On<Received<ServerboundAcceptTeleportation>>, mut looks: ResMut<TeleportLooks>) {
    let Some((id, turn)) = looks.0.get_mut(&event.entity) else {
        return;
    };
    let Some(ack) = event.packet() else { return };
    if ack.teleport_id.0 == *id
        && turn.is_none()
        && ack.look.yaw.is_finite()
        && ack.look.pitch.is_finite()
    {
        *turn = Some(Rotation::new(ack.look.yaw, ack.look.pitch));
    }
}

// Only a valid rotation received *after* the ack supersedes it.
fn newer_look<R: mcrs_minecraft_protocol::packets::table::Row>(
    event: On<Received<R>>,
    mut looks: ResMut<TeleportLooks>,
) {
    if matches!(looks.0.get(&event.entity), Some((_, Some(_)))) && event.packet().is_some() {
        looks.0.remove(&event.entity);
    }
}

fn apply_confirmed(
    mut looks: ResMut<TeleportLooks>,
    mut players: Query<(&mut Transform, &mut TeleportState)>,
) {
    for (actor, (_, turn)) in looks.0.drain() {
        let Some(turn) = turn else { continue };
        let Ok((mut tf, mut state)) = players.get_mut(actor) else {
            continue;
        };
        if state.pending().is_some() {
            continue;
        }
        // Preserve the server's position and any outstanding position correction.
        if tf.rotation != turn {
            tf.rotation = turn;
        }
        let synced = state.synced_transform();
        if synced.rotation != turn {
            state.sync(synced.with_rotation(turn));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcrs_minecraft_core::Look;
    use mcrs_minecraft_engine_shared::GameTime;
    use mcrs_minecraft_protocol::Encode;
    use mcrs_minecraft_protocol_game::MoveFlags;

    fn start() -> (App, Entity, i32) {
        let mut app = App::new();
        install(&mut app);
        let mut state = TeleportState::default();
        let dest = Transform::default().with_rotation(Rotation::new(-12., 18.));
        let id = state.sent(dest, GameTime(2));
        let actor = app.world_mut().spawn((dest, state)).id();
        app.world_mut().run_schedule(FixedPreUpdate);
        (app, actor, id)
    }
    fn ack(app: &mut App, actor: Entity, id: i32, yaw: f32, pitch: f32, confirm: bool) {
        let at = Transform::default().translation;
        let mut bytes = vec![];
        ServerboundAcceptTeleportation {
            teleport_id: id.into(),
            position: at.into(),
            look: Look { yaw, pitch },
        }
        .encode(&mut bytes)
        .unwrap();
        app.world_mut()
            .trigger(Received::<ServerboundAcceptTeleportation>::new(
                actor,
                bytes.into(),
            ));
        if confirm {
            app.world_mut()
                .get_mut::<TeleportState>(actor)
                .unwrap()
                .accept(id, at);
        }
    }
    fn finish(app: &mut App, actor: Entity) -> Rotation {
        app.world_mut().run_schedule(FixedUpdate);
        let tf = app.world().get::<Transform>(actor).unwrap();
        let synced = app
            .world()
            .get::<TeleportState>(actor)
            .unwrap()
            .synced_transform();
        assert_eq!(tf.rotation, synced.rotation);
        tf.rotation
    }
    #[test]
    fn a_replacement_teleport_cancels_the_old_turn() {
        let (mut app, actor, id) = start();
        ack(&mut app, actor, id, 22., 32., true);
        let destination = *app.world().get::<Transform>(actor).unwrap();
        app.world_mut()
            .get_mut::<TeleportState>(actor)
            .unwrap()
            .sent(destination, GameTime(3));
        assert_eq!(finish(&mut app, actor), destination.rotation);
    }

    #[test]
    fn combined_motion_after_confirmation_keeps_the_new_view_and_position() {
        let (mut app, actor, id) = start();
        ack(&mut app, actor, id, 22., 32., true);
        let mut moved = Transform::default().with_rotation(Rotation::new(-172., -18.));
        moved.translation.x = 2.;
        let mut bytes = vec![];
        ServerboundMovePlayerPosRot {
            position: moved.translation.into(),
            look: moved.rotation.into(),
            flags: MoveFlags::new(),
        }
        .encode(&mut bytes)
        .unwrap();
        app.world_mut()
            .trigger(Received::<ServerboundMovePlayerPosRot>::new(
                actor,
                bytes.into(),
            ));
        *app.world_mut().get_mut::<Transform>(actor).unwrap() = moved;
        app.world_mut()
            .get_mut::<TeleportState>(actor)
            .unwrap()
            .sync(moved);
        assert_eq!(finish(&mut app, actor), moved.rotation);
        assert_eq!(app.world().get::<Transform>(actor), Some(&moved));
    }

    #[test]
    fn confirmed_turn_survives_without_another_mouse_event() {
        let (mut app, actor, id) = start();
        ack(&mut app, actor, id, 22., 32., true);
        assert_eq!(finish(&mut app, actor), Rotation::new(22., 32.));
    }
    #[test]
    fn unconfirmed_stale_and_non_finite_turns_are_ignored() {
        for (delta, yaw, pitch, confirmed) in [
            (0, 22., 32., false),
            (-1, 22., 32., true),
            (0, f32::NAN, 32., true),
            (0, 22., f32::INFINITY, true),
        ] {
            let (mut app, actor, id) = start();
            ack(&mut app, actor, id + delta, yaw, pitch, confirmed);
            assert_eq!(finish(&mut app, actor), Rotation::new(-12., 18.));
        }
    }
    #[test]
    fn a_newer_turn_wins_but_an_older_one_does_not() {
        for after in [true, false] {
            let (mut app, actor, id) = start();
            if after {
                ack(&mut app, actor, id, 22., 32., true);
            }
            let mut bytes = vec![];
            ServerboundMovePlayerRot {
                look: Look {
                    yaw: 4.,
                    pitch: 12.,
                },
                flags: MoveFlags::new(),
            }
            .encode(&mut bytes)
            .unwrap();
            app.world_mut()
                .trigger(Received::<ServerboundMovePlayerRot>::new(
                    actor,
                    bytes.into(),
                ));
            if !after {
                ack(&mut app, actor, id, 22., 32., true);
            }
            let moved = Transform::default().with_rotation(Rotation::new(4., 12.));
            *app.world_mut().get_mut::<Transform>(actor).unwrap() = moved;
            app.world_mut()
                .get_mut::<TeleportState>(actor)
                .unwrap()
                .sync(moved);
            assert_eq!(
                finish(&mut app, actor),
                if after {
                    moved.rotation
                } else {
                    Rotation::new(22., 32.)
                }
            );
        }
    }
}
