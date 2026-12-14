//! Send the current world clocks when a connection enters play.
use bevy_app::{App, FixedUpdate};
use bevy_ecs::prelude::*;
use mcrs_minecraft_engine_edge::HostAnchorRef;
use mcrs_minecraft_engine_shared::{GameTime, OutboundPlayerPacket, PacketPayload, PacketTarget};
use mcrs_minecraft_engine_world::session::{PlayerSession, Session, SessionPlacement};
use mcrs_minecraft_engine_world::tick::GameTickSystems;
use mcrs_minecraft_environment::{AdvanceTime, WorldClocks};
use mcrs_minecraft_network::ConnectionState;
use mcrs_minecraft_protocol::{VarInt, VarLong};
use mcrs_minecraft_protocol_game::clientbound::{ClientboundSetTime, ClockUpdate};
use std::collections::HashMap;

pub(super) fn install(app: &mut App) {
    // Headless protocol and medical worlds run the bridge without the
    // environment plugin. Wait for the real clock resources on a host.
    app.add_systems(
        FixedUpdate,
        send_join_clocks
            .after(GameTickSystems)
            .run_if(resource_exists::<WorldClocks>)
            .run_if(resource_exists::<AdvanceTime>)
            .run_if(resource_exists::<GameTime>),
    );
}

// The host broadcasts edits and pause changes, but a new play connection
// may never have seen one. Wait for dimension admission as the login packet
// can reset client time even after the connection has switched to Game.
fn send_join_clocks(
    connections: Query<(Entity, &ConnectionState, &HostAnchorRef)>,
    sessions: Query<(&Session, &SessionPlacement)>,
    clocks: Res<WorldClocks>,
    advance: Res<AdvanceTime>,
    game_time: Res<GameTime>,
    mut sent: Local<HashMap<Entity, PlayerSession>>,
    mut packets: MessageWriter<OutboundPlayerPacket>,
) {
    sent.retain(|entity, _| connections.contains(*entity));
    for (entity, state, anchor) in &connections {
        let session = sessions.get(anchor.0).ok().filter(|(_, location)| {
            *state == ConnectionState::Game && location.place().attached().is_some()
        });
        let Some((&Session(id), location)) = session else {
            sent.remove(&entity);
            continue;
        };
        if clocks.is_empty() || sent.get(&entity) == Some(&id) {
            continue;
        }
        let updates = clocks
            .iter()
            .map(|(key, c)| ClockUpdate {
                clock: VarInt(i32::from(key.number())),
                total_ticks: VarLong(c.total_ticks),
                partial_tick: c.partial_tick,
                rate: if advance.0 && !c.paused { c.rate } else { 0. },
            })
            .collect();
        // A host packet bypasses the dimension delivery queue, so stamp
        // both fields here. The outbound bridge rejects stale sessions.
        packets.write(OutboundPlayerPacket {
            target: PacketTarget::SinglePlayer(id),
            session: id,
            epoch: location.epoch(),
            data: PacketPayload::SetTime(ClientboundSetTime {
                game_time: game_time.0,
                clocks: updates,
            }),
        });
        sent.insert(entity, id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcrs_minecraft_engine_edge::SessionBundle;
    use mcrs_minecraft_engine_world::session::Place;
    use mcrs_minecraft_environment::ClockTime;
    use mcrs_minecraft_resource::Id;

    fn tick(app: &mut App) -> Vec<(PlayerSession, ClientboundSetTime)> {
        app.world_mut().run_schedule(FixedUpdate);
        app.world_mut()
            .resource_mut::<Messages<OutboundPlayerPacket>>()
            .drain()
            .map(|message| {
                let PacketTarget::SinglePlayer(s) = message.target else {
                    panic!("unexpected broadcast")
                };
                let PacketPayload::SetTime(packet) = message.data else {
                    panic!("expected clock update")
                };
                assert_eq!(message.session, s);
                assert_eq!(message.epoch, if s == PlayerSession(9) { 17 } else { 0 });
                (s, packet)
            })
            .collect()
    }

    #[test]
    fn bridge_can_tick_before_environment_initialization() {
        let mut app = App::new();
        app.add_message::<OutboundPlayerPacket>();
        install(&mut app);
        app.world_mut().run_schedule(FixedUpdate);
        app.insert_resource(WorldClocks::default());
        app.world_mut().run_schedule(FixedUpdate);
        assert!(
            app.world()
                .resource::<Messages<OutboundPlayerPacket>>()
                .is_empty()
        );
    }

    #[test]
    fn newly_playing_session_gets_current_clocks_without_retiming_peers() {
        let mut app = App::new();
        app.add_message::<OutboundPlayerPacket>()
            .insert_resource(AdvanceTime(false))
            .insert_resource(GameTime(123));
        let mut clocks = WorldClocks::default();
        for n in 0..2 {
            clocks.insert(
                Id::checked(n, 2).unwrap(),
                ClockTime {
                    total_ticks: 5000 + i64::from(n),
                    partial_tick: 0.25,
                    rate: 1.75,
                    paused: n == 1,
                },
            );
        }
        app.insert_resource(clocks);
        install(&mut app);
        let world = app.world_mut();
        let a = world.spawn(SessionBundle::new(PlayerSession(3))).id();
        let b = world.spawn(SessionBundle::new(PlayerSession(9))).id();
        let dim = world.spawn_empty().id();
        world
            .entity_mut(a)
            .insert(SessionPlacement::new(Place::InDim(dim), 0));
        world
            .entity_mut(b)
            .insert(SessionPlacement::new(Place::Joining(dim), 0));
        world.spawn((ConnectionState::Game, HostAnchorRef(a)));
        let guest = world
            .spawn((ConnectionState::Configuration, HostAnchorRef(b)))
            .id();
        let first = tick(&mut app);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].0, PlayerSession(3));
        assert_eq!(first[0].1.game_time, 123);
        assert_eq!(first[0].1.clocks.len(), 2);
        assert!(first[0].1.clocks.iter().all(|c| c.rate == 0.));
        assert!(tick(&mut app).is_empty());
        app.world_mut()
            .entity_mut(guest)
            .insert(ConnectionState::Game);
        assert!(tick(&mut app).is_empty());
        app.world_mut()
            .entity_mut(b)
            .insert(SessionPlacement::new(Place::InDim(dim), 17));
        let second = tick(&mut app);
        assert_eq!(second, vec![(PlayerSession(9), first[0].1.clone())]);
        assert!(tick(&mut app).is_empty());
        app.world_mut()
            .entity_mut(guest)
            .insert(ConnectionState::Configuration);
        assert!(tick(&mut app).is_empty());
        app.insert_resource(AdvanceTime(true))
            .insert_resource(GameTime(200));
        app.world_mut()
            .entity_mut(guest)
            .insert(ConnectionState::Game);
        let again = tick(&mut app);
        assert_eq!(again.len(), 1);
        assert_eq!(again[0].0, PlayerSession(9));
        let clocks = &again[0].1.clocks;
        assert_eq!(again[0].1.game_time, 200);
        assert_eq!(clocks[0].total_ticks.0, 5000);
        assert_eq!(clocks[0].partial_tick, 0.25);
        assert_eq!(clocks[0].rate, 1.75);
        assert_eq!(clocks[1].clock.0, 1);
        assert_eq!(clocks[1].rate, 0.);
    }
}
