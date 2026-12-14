//! The normal smoke event remains the fallback until a complete snapshot arrives.
use super::*;
use sector0_protocol::EnvironmentSnapshot;
use sector0_protocol::codec::environment::subscribe as encode_subscription;

pub(super) const CHANNEL: ResourceLocation<'static> = rl!("sector0:environment_v1");

#[derive(Component)]
pub(super) struct Subscribe(pub(super) u32);

#[derive(Default, Debug)]
pub(crate) struct EnvironmentState {
    generation: u32,
    connected: bool,
    pub(crate) latest: Option<EnvironmentSnapshot>,
}

impl EnvironmentState {
    pub(super) fn begin(&mut self) -> u32 {
        self.generation = self.generation.wrapping_add(1).max(1);
        self.connected = true;
        self.latest = None;
        self.generation
    }

    pub(super) fn end(&mut self) {
        self.connected = false;
        self.latest = None;
    }

    pub(super) fn accept(&mut self, m: EnvironmentSnapshot) -> bool {
        if !self.connected || m.generation != self.generation {
            return false;
        }
        if let Some(old) = self.latest.as_ref() {
            let dt = m.sequence.wrapping_sub(old.sequence);
            if dt == 0 || dt >= 1 << 31 {
                return false;
            }
        }
        self.latest = Some(m);
        true
    }

    pub(crate) fn decor(&self) -> Option<u32> {
        self.latest.as_ref().map(|s| s.decor)
    }
    pub(crate) fn stamp(&self) -> (u32, Option<u32>) {
        (
            if self.connected { self.generation } else { 0 },
            self.latest.as_ref().map(|s| s.sequence),
        )
    }
}

pub(super) fn subscribe(
    mut clients: Query<(Entity, &mut ClientConnection, &ConnectionState, &Subscribe)>,
    mut commands: Commands,
) {
    for (entity, mut conn, state, sub) in &mut clients {
        if *state != ConnectionState::Game {
            continue;
        }
        let Ok(bytes) = encode_subscription(sub.0) else {
            continue;
        };
        if [CHANNEL, super::trails::CHANNEL]
            .into_iter()
            .all(|channel| {
                let payload =
                    common::serverbound::Payload::Raw(common::serverbound::CustomPayload {
                        channel,
                        data: Bounded(RawBytes(&bytes)),
                    });
                conn.write_packet_fallible(&ServerboundCustomPayload(payload))
                    .is_ok()
            })
        {
            commands.entity(entity).remove::<Subscribe>();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sector0_protocol::EnvironmentSnapshot;

    fn frame(generation: u32, sequence: u32, decor: u32) -> EnvironmentSnapshot {
        EnvironmentSnapshot {
            generation,
            sequence,
            decor,
            clouds: vec![],
        }
    }

    #[test]
    fn rejects_old_generations_duplicates_and_reordering_across_wrap() {
        let mut s = EnvironmentState::default();
        assert!(!s.accept(frame(1, 1, 1)));
        let gen_a = s.begin();
        assert_ne!(gen_a, 0);
        assert!(s.accept(frame(gen_a, u32::MAX - 1, 12)));
        assert!(s.accept(frame(gen_a, 0, 13)));
        assert!(!s.accept(frame(gen_a, u32::MAX, 25)));
        assert!(!s.accept(frame(gen_a, 0, 26)));
        assert!(!s.accept(frame(gen_a, 1 << 31, 27)));
        assert_eq!(s.decor(), Some(13));
        let gen_b = s.begin();
        assert_ne!(gen_b, gen_a);
        assert_eq!(s.decor(), None);
        assert!(!s.accept(frame(gen_a, 1, 14)));
        assert!(s.accept(frame(gen_b, 0, 15)));
        s.end();
        assert_eq!(s.decor(), None);
        assert!(!s.accept(frame(gen_b, 1, 16)));
        assert_ne!(s.begin(), gen_b);
    }
}
