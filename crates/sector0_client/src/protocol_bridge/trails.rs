//! A complete snapshot on join, then ordered nearby additions and removals.
use mcrs_minecraft_resource::{ResourceLocation, rl};
use sector0_protocol::{Footprint, TrailDelta, codec::trails::LIFETIME, limits::MAX_FOOTPRINTS};

pub(super) const CHANNEL: ResourceLocation<'static> = rl!("sector0:footprints_v1");

#[derive(Default, Debug)]
pub(crate) struct TrailState {
    pub(crate) sequence: Option<u32>,
    pub(crate) clock: u32,
    pub(crate) entries: Vec<Footprint>,
}

impl TrailState {
    pub(super) fn apply(&mut self, generation: u32, frame: TrailDelta) -> bool {
        if generation != frame.generation || generation == 0 {
            return false;
        }
        if let Some(before) = self.sequence {
            let gap = frame.sequence.wrapping_sub(before);
            if gap == 0 || gap >= (1 << 31) || frame.clock.wrapping_sub(self.clock) >= (1 << 31) {
                return false;
            }
        } else if !frame.reset {
            return false;
        }
        let removed: std::collections::HashSet<_> = frame.remove.iter().copied().collect();
        let keep = |stamp: &Footprint| {
            !frame.reset
                && !removed.contains(&stamp.id)
                && frame.clock.wrapping_sub(stamp.born) < LIFETIME
        };
        if !frame.reset {
            let ids: std::collections::HashSet<_> = self
                .entries
                .iter()
                .filter(|s| keep(s))
                .map(|s| s.id)
                .collect();
            if ids.len() + frame.add.len() > MAX_FOOTPRINTS
                || frame.add.iter().any(|s| ids.contains(&s.id))
            {
                return false;
            }
        }
        self.entries.retain(keep);
        self.entries.extend(frame.add);
        self.clock = frame.clock;
        self.sequence = Some(frame.sequence);
        true
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn packet(seq: u32, reset: bool, id: u32) -> TrailDelta {
        TrailDelta {
            generation: 3,
            sequence: seq,
            clock: 22,
            reset,
            add: vec![Footprint {
                id,
                pos: [0.5, 0.5, 0.5],
                ground_y: 0,
                yaw: 0.,
                right: false,
                partial: true,
                born: 0,
            }],
            remove: vec![],
        }
    }

    #[test]
    fn reject_late_delta_duplicate_and_wrong_world_then_replace_atomically() {
        let mut state = TrailState::default();
        assert!(!state.apply(3, packet(0, false, 1)));
        assert!(state.apply(3, packet(1, true, 1)));
        assert!(!state.apply(3, packet(1, false, 2)));
        assert!(!state.apply(3, packet(0, true, 7)));
        assert!(!state.apply(4, packet(2, true, 8)));
        assert!(state.apply(3, packet(2, false, 2)));
        assert_eq!(state.entries.len(), 2);
        assert!(!state.apply(3, packet(3, false, 2)));
        assert_eq!(state.sequence, Some(2));
        let mut next = packet(3, false, 3);
        next.remove = vec![1, 2];
        assert!(state.apply(3, next));
        assert_eq!(state.entries.len(), 1);
        assert_eq!(state.entries[0].id, 3);
        assert!(state.apply(3, packet(4, true, 4)));
        assert_eq!(state.entries.len(), 1);
        assert_eq!(state.entries[0].id, 4);
    }
}
