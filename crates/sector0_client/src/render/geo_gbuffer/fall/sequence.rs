//! New frames identify the body at birth. Legacy 0x0B frames wait for
//! an owner/impulse match from 0x2C before entering the draw list.
use super::{
    Bodies, BodyZone, CorpseRagdollMsg, Fallen, LIMIT, NpcPosture, Pending, Vec3, VecDeque,
};
use sector0_protocol::messages::CorpsePostMortemUpdateMsg as Update;

const PAIR_TIMEOUT: f32 = 5.;
const LIFETIME: f32 = 600.;
const REMOVED: u8 = 0x80;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Key {
    owner: u32,
    id: u32,
}

#[derive(Clone, Copy)]
enum Effect {
    Cue(BodyZone, u8),
    Kick(Vec3, Option<BodyZone>),
}

#[derive(Clone, Copy)]
struct Impulse {
    key: Key,
    seq: u16,
    effect: Effect,
}

#[derive(Default)]
pub(super) struct Sequence {
    confirmations: VecDeque<(Update, f32)>,
    impulses: VecDeque<(Impulse, f32)>,
    // alloc_corpse_id is a global wrapping counter. Keep individual keys
    // for reordering, then reject anything older than the evicted window.
    seen: VecDeque<(Key, Option<[f64; 3]>)>,
    through: Option<u32>,
}

fn push<T>(queue: &mut VecDeque<T>, item: T) {
    if queue.len() >= LIMIT {
        queue.pop_front();
    }
    queue.push_back(item);
}

fn matches(rag: &CorpseRagdollMsg, u: &Update) -> bool {
    rag.entity_id == u.owner_entity_id && rag.impulse == u.impulse
}

impl Fallen {
    fn key(&self) -> Key {
        Key {
            owner: self.owner,
            id: self.id,
        }
    }

    fn newer(&self, seq: u16) -> bool {
        (seq.wrapping_sub(self.seq as u16) as i16) > 0
    }

    fn apply(&mut self, hit: Impulse) {
        if self.newer(hit.seq) {
            // Count through 65535 -> 0 -> 1. Consume the matching global
            // impulse even when a protected zone suppressed the local cue.
            self.seq = self
                .seq
                .wrapping_add(u32::from(hit.seq.wrapping_sub(self.seq as u16)));
        } else if let Effect::Cue(zone, side) = hit.effect
            && hit.seq == 0
            && self.seq < 32768
        {
            // Direct medical cues are unnumbered. Coalesce immediate retries
            // without treating the real sequence rollover as an extra cue.
            if self
                .last_direct
                .is_some_and(|(z, s, t)| z == zone && s == side && self.elapsed - t < 0.12)
            {
                return;
            }
            self.last_direct = Some((zone, side, self.elapsed));
        } else {
            return;
        }
        match hit.effect {
            Effect::Cue(zone, side) if !self.cover.protects(zone) => {
                let local_hit = super::joint_pos_for_zone(&self.body, zone);
                let dir = (local_hit - self.body.contact(super::solver::zone(zone), side))
                    .normalize_or(Vec3::Z);
                self.body.hit_joint_impulse(local_hit, dir * 1.1, true);
                let seed = hit.key.id.wrapping_mul(73) ^ (u32::from(side) * 41) ^ self.id;
                let u = 48u8.saturating_add((seed % 160) as u8);
                let v = 40u8.saturating_add(((seed >> 3) % 168) as u8);
                super::paint_wound_mark(&mut self.skin, zone, side, u, v);
            }
            Effect::Kick(v, zone) => {
                if v.length() >= 4.5 {
                    self.body.kick_blast(v);
                } else {
                    let local_hit = zone.map_or_else(
                        || self.body.chest(),
                        |z| super::joint_pos_for_zone(&self.body, z),
                    );
                    self.body.hit_joint_impulse(local_hit, v, true);
                }
            }
            _ => {}
        }
    }
}

impl Sequence {
    fn seen(&self, key: Key) -> bool {
        self.through
            .is_some_and(|id| key.id.wrapping_sub(id) as i32 <= 0)
            || self.seen.iter().any(|(k, _)| *k == key)
    }

    fn remember(&mut self, key: Key, origin: Option<[f64; 3]>) {
        if self.seen(key) {
            return;
        }
        if self.seen.len() >= LIMIT
            && let Some((old, _)) = self.seen.pop_front()
            && self
                .through
                .is_none_or(|id| old.id.wrapping_sub(id) as i32 > 0)
        {
            self.through = Some(old.id);
        }
        self.seen.push_back((key, origin));
    }

    pub(super) fn replay(&mut self, fallen: &mut Fallen) {
        self.impulses.retain(|(hit, _)| {
            if hit.key != fallen.key() {
                return true;
            }
            fallen.apply(*hit);
            false
        });
    }
}

impl Bodies {
    pub(super) fn age(&mut self, dt: f32) {
        self.list.retain_mut(|f| {
            f.elapsed += dt;
            if f.blend_left > 0. {
                let t = (dt / f.blend_left).clamp(0., 1.);
                let next = f.origin.lerp(f.root_target, f64::from(t));
                let delta = (next - f.origin).as_vec3();
                if f.body.variant().is_some() {
                    f.body.carry_root(delta);
                    if delta.y.abs() > 1e-4 {
                        f.body.shift_origin(Vec3::new(0.0, delta.y, 0.0));
                    }
                } else if delta.length_squared() > 1e-8 {
                    f.body.shift_origin(delta);
                }
                f.origin = next;
                f.blend_left = (f.blend_left - dt).max(0.);
            }
            f.elapsed < LIFETIME
        });
        self.pending.retain_mut(|p| {
            p.wait += dt;
            p.rag.binding.map_or(p.wait < PAIR_TIMEOUT, |b| {
                p.wait + f32::from(b.age_ms) / 1000. < LIFETIME
            })
        });
        self.sequence.confirmations.retain_mut(|(_, age)| {
            *age += dt;
            *age < PAIR_TIMEOUT
        });
        self.sequence.impulses.retain_mut(|(_, age)| {
            *age += dt;
            *age < PAIR_TIMEOUT
        });
    }

    pub(super) fn ragdoll(&mut self, rag: &CorpseRagdollMsg) {
        if !rag
            .pos
            .iter()
            .all(|v| v.is_finite() && v.abs() < 32_000_000.)
            || !rag.impulse.iter().all(|v| v.is_finite())
        {
            return;
        }
        if let Some(b) = rag.binding {
            let key = Key {
                owner: rag.entity_id,
                id: b.corpse_id,
            };
            if key.id == 0 || !b.yaw_rad.is_finite() {
                return;
            }
            if b.age_ms >= 60_000 || b.destroyed_mask & REMOVED != 0 {
                self.update(Update {
                    corpse_id: key.id,
                    owner_entity_id: key.owner,
                    posture: sector0_protocol::messages::NpcPosture::DeadIntact,
                    destroyed_zones_mask: REMOVED,
                    impulse: [0.; 3],
                    event_seq: b.event_seq,
                    mutilation_mask: 0,
                    hit_zone: sector0_protocol::messages::CORPSE_HIT_ZONE_UNKNOWN,
                });
                return;
            }
            // The same birth frame carries root motion at 20 Hz. Age orders
            // positions independently of impacts and never extends the lifetime.
            if let Some(f) = self.list.iter_mut().find(|f| f.id == key.id) {
                if f.owner == key.owner && b.age_ms > f.root_ms {
                    f.root_target = super::DVec3::from_array(rag.pos);
                    f.root_ms = b.age_ms;
                    let old_y = f.origin.y;
                    f.origin.y = super::follow_height(f.origin.y, f.root_target.y);
                    let dy = (f.origin.y - old_y) as f32;
                    if dy.abs() > 1e-4 {
                        f.body.shift_origin(Vec3::new(0.0, dy, 0.0));
                    }
                    f.blend_left = 0.05;
                }
                return;
            }
            if let Some(p) = self.pending.iter_mut().find(|p| p.id == Some(key.id)) {
                if p.rag.entity_id == key.owner
                    && let Some(old) = &mut p.rag.binding
                    && b.age_ms > old.age_ms
                {
                    p.wait = (p.wait - f32::from(b.age_ms - old.age_ms) / 1000.).max(0.);
                    old.age_ms = b.age_ms;
                    p.rag.pos = rag.pos;
                }
                return;
            }
            if self.sequence.seen(key) {
                return;
            }
            let cue = if b.age_ms == 0 {
                self.flinches.remove(&key.owner);
                self.cues.remove(&key.owner).map(|p| p.0)
            } else {
                None
            };
            self.sequence.remember(key, Some(rag.pos));
            self.sequence
                .confirmations
                .retain(|(m, _)| m.corpse_id != key.id);
            push(
                &mut self.pending,
                Pending {
                    rag: rag.clone(),
                    cue,
                    id: Some(key.id),
                    wait: 0.,
                    snapshot: None,
                },
            );
            return;
        }
        self.flinches.remove(&rag.entity_id);
        let cue = self.cues.remove(&rag.entity_id).map(|p| p.0);
        if self.pending.iter().any(|p| p.id.is_none() && p.rag == *rag) {
            return;
        }
        push(
            &mut self.pending,
            Pending {
                rag: rag.clone(),
                cue,
                id: None,
                wait: 0.,
                snapshot: None,
            },
        );
        let ids = &mut self.sequence.confirmations;
        if let Some(i) = ids.iter().position(|(u, _)| matches(rag, u))
            && let Some((u, age)) = ids.remove(i)
        {
            self.confirm(u, age);
        }
    }

    fn confirm(&mut self, u: Update, age: f32) {
        let key = Key {
            owner: u.owner_entity_id,
            id: u.corpse_id,
        };
        // A replay of an old confirmation must not eat the next death of
        // the same player at a different position (often both impulses are zero).
        if self.sequence.seen(key) {
            if let Some((_, origin)) = self.sequence.seen.iter().find(|(k, _)| *k == key)
                && let Some(i) = self.pending.iter().position(|p| {
                    p.id.is_none()
                        && matches(&p.rag, &u)
                        && origin.is_none_or(|pos| pos == p.rag.pos)
                })
            {
                self.pending.remove(i);
            }
            return;
        }
        if self.list.iter().any(|f| f.id == key.id)
            || self.pending.iter().any(|p| p.id == Some(key.id))
        {
            return;
        }
        if let Some(p) = self
            .pending
            .iter_mut()
            .find(|p| p.id.is_none() && matches(&p.rag, &u))
        {
            p.id = Some(key.id);
            p.wait = p.wait.max(age);
            self.sequence.remember(key, Some(p.rag.pos));
        } else if !self
            .sequence
            .confirmations
            .iter()
            .any(|(c, _)| c.corpse_id == key.id)
        {
            push(&mut self.sequence.confirmations, (u, 0.));
        }
    }

    pub(super) fn update(&mut self, u: Update) {
        let key = Key {
            owner: u.owner_entity_id,
            id: u.corpse_id,
        };
        if key.id == 0 {
            return;
        }
        if u.destroyed_zones_mask & REMOVED != 0 {
            if let Some(f) = self.list.iter().find(|f| f.key() == key) {
                self.gore_bursts.push((
                    f.origin + f.body.chest().as_dvec3(),
                    Vec3::from_array(u.impulse),
                    REMOVED,
                    u.posture == NpcPosture::DeadCrushed,
                    f.id ^ u32::from(u.event_seq),
                ));
            }
            self.list.retain(|f| f.key() != key);
            self.pending
                .retain(|p| p.id != Some(key.id) || p.rag.entity_id != key.owner);
            self.sequence
                .confirmations
                .retain(|(c, _)| c.corpse_id != key.id || c.owner_entity_id != key.owner);
            self.sequence.impulses.retain(|(hit, _)| hit.key != key);
            self.sequence.remember(key, None);
            if u.event_seq == 1 {
                self.confirm(u, 0.);
            }
            return;
        }
        if !u.impulse.iter().all(|v| v.is_finite()) {
            return;
        }
        let is_crushed = u.posture == NpcPosture::DeadCrushed;
        let mask_bits = (u.destroyed_zones_mask & 0x7F)
            | (sector0_protocol::messages::sync_destroyed_mask_from_mutilation(
                0,
                u.mutilation_mask,
            ) & 0x7F);
        let hit_zone = BodyZone::try_from(u.hit_zone).ok();
        if let Some(f) = self.list.iter_mut().find(|f| f.key() == key) {
            let new_bits = mask_bits & !f.destroyed_mask;
            let (escalated_bits, newly_crushed_zone) =
                super::merge_mutilation_mask(&mut f.mutilation_mask, u.mutilation_mask);
            let newly_crushed = is_crushed && !f.crushed;
            f.destroyed_mask |= mask_bits;
            f.crushed |= is_crushed;
            let effective_bits = new_bits | escalated_bits;
            if effective_bits != 0 || newly_crushed {
                let crush_burst = f.crushed
                    && (newly_crushed
                        || newly_crushed_zone
                        || (is_crushed && u.mutilation_mask == 0));
                let pal = f.body.palette();
                let gore_pos =
                    super::gore_origin_for_mask(f.origin, Some(&pal), effective_bits, crush_burst);
                self.gore_bursts.push((
                    gore_pos,
                    Vec3::from_array(u.impulse),
                    effective_bits,
                    crush_burst,
                    f.id ^ u32::from(u.event_seq),
                ));
            }
        }
        if u.event_seq == 1 && !self.list.iter().any(|f| f.key() == key && f.newer(1)) {
            self.confirm(u, 0.);
        } else if !is_crushed {
            self.impulse(Impulse {
                key,
                seq: u.event_seq,
                effect: Effect::Kick(Vec3::from_array(u.impulse), hit_zone),
            });
        }
    }

    pub(super) fn impact(&mut self, owner: u32, id: u32, seq: u16, zone: BodyZone, side: u8) {
        self.impulse(Impulse {
            key: Key { owner, id },
            seq,
            effect: Effect::Cue(zone, side),
        });
    }

    fn impulse(&mut self, hit: Impulse) {
        if let Some(f) = self.list.iter_mut().find(|f| f.key() == hit.key) {
            f.apply(hit);
        } else if !self.sequence.seen(hit.key)
            || self
                .pending
                .iter()
                .any(|p| p.id == Some(hit.key.id) && p.rag.entity_id == hit.key.owner)
        {
            push(&mut self.sequence.impulses, (hit, 0.));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use sector0_protocol::messages::{CorpsePostMortemUpdateMsg, DismembermentKind, NpcPosture};

    fn rag(x: f64) -> ServerMessage {
        ServerMessage::CorpseRagdoll(CorpseRagdollMsg {
            binding: None,
            entity_id: 7,
            pos: [x, 0., 0.],
            impulse: [x as f32, 0., 0.],
            dismemberment: DismembermentKind::IntactRagdoll,
            destroyed_zone: None,
            spawn_blood_pool: false,
        })
    }

    fn update(id: u32, seq: u16, x: f32, removed: bool) -> ServerMessage {
        ServerMessage::CorpsePostMortemUpdate(CorpsePostMortemUpdateMsg {
            owner_entity_id: 7,
            corpse_id: id,
            posture: NpcPosture::DeadIntact,
            destroyed_zones_mask: if removed { 128 } else { 0 },
            impulse: [x, 0., 0.],
            event_seq: seq,
            mutilation_mask: 0,
            hit_zone: sector0_protocol::messages::CORPSE_HIT_ZONE_UNKNOWN,
        })
    }

    fn receive(events: &[ServerMessage]) -> Bodies {
        let world = Sector0ClientWorldState::default();
        let mut bodies = Bodies::default();
        for event in events {
            bodies.receive(event, &world);
        }
        bodies
    }

    fn draw(bodies: &mut Bodies, skin: &str) -> Vec<PeerDraw> {
        for p in &mut bodies.pending {
            p.snapshot.get_or_insert_with(|| Snapshot {
                pose: Pose::default(),
                skin: Skin {
                    key: skin.into(),
                    pixels: vec![255; 64 * 64 * 4].into(),
                    slim: false,
                },
                yaw: 0.,
                cover: Cover::default(),
                weapon_id: String::new(),
                vel: Vec3::ZERO,
            });
        }
        bodies.spawn_ready(&mut Sector0VfxPool::default());
        let mut draws = Vec::new();
        bodies.extract(None, &mut draws);
        draws
    }

    #[test]
    fn observer_can_reconstruct_the_bound_stagger_without_a_live_cue() {
        let ServerMessage::CorpseRagdoll(mut c) = rag(0.) else {
            unreachable!()
        };
        c.binding = Some(sector0_protocol::messages::CorpseBinding {
            corpse_id: 17,
            age_ms: 7300,
            event_seq: 1,
            yaw_rad: 1.,
            prone: false,
            stagger: Some(2),
            destroyed_mask: 0,
            mutilation_mask: 0,
        });
        let mut b = receive(&[ServerMessage::CorpseRagdoll(c)]);
        assert_eq!(draw(&mut b, "late").len(), 1);
        let f = b.list.front_mut().unwrap();
        f.body.advance_on(0.25, &[]);
        f.body.advance_on(0.25, &[]);
        assert!(
            f.body.chest().y > 0.72,
            "late reconstruction skipped the upright stagger"
        );
        assert!(f.splatter.is_none());
    }

    #[test]
    fn root_tracks_removed_support_without_replaying_or_rewinding() {
        let frame = |owner, age_ms, y| {
            let ServerMessage::CorpseRagdoll(mut c) = rag(0.) else {
                unreachable!()
            };
            c.entity_id = owner;
            c.pos[1] = y;
            c.binding = Some(sector0_protocol::messages::CorpseBinding {
                corpse_id: 42,
                age_ms,
                event_seq: 1,
                yaw_rad: 1.,
                prone: true,
                stagger: None,
                destroyed_mask: 0,
                mutilation_mask: 0,
            });
            ServerMessage::CorpseRagdoll(c)
        };
        let mut b = receive(&[frame(7, 0, 3.), frame(7, 50, 2.9)]);
        assert_eq!(draw(&mut b, "original")[0].pos[1], 2.9);
        let world = Sector0ClientWorldState::default();
        for msg in [frame(7, 100, 2.8), frame(7, 50, 2.9), frame(8, 200, 8.)] {
            b.receive(&msg, &world);
        }
        b.age(0.025);
        assert!((b.list[0].origin.y - 2.85).abs() < 0.001);
        b.age(0.025);
        assert!((b.list[0].origin.y - 2.8).abs() < 0.001);
        assert_eq!(b.list.len(), 1);
        assert_eq!(b.list[0].seq, 1);
        assert!((b.list[0].elapsed - 0.1).abs() < 0.001);
        b.receive(&frame(7, 200, 2.06), &world);
        assert!((2.06..=2.38).contains(&b.list[0].origin.y));
        let before = b.list[0].origin.y;
        b.age(0.025);
        assert!(b.list[0].origin.y < before && b.list[0].origin.y > 2.06);
        b.age(0.025);
        assert!((b.list[0].origin.y - 2.06).abs() < 0.001);
    }

    #[test]
    fn keyed_birth_distinguishes_identical_falls_and_does_not_refresh_on_replay() {
        let keyed = |id, age_ms| {
            let ServerMessage::CorpseRagdoll(mut c) = rag(0.) else {
                unreachable!()
            };
            c.binding = Some(sector0_protocol::messages::CorpseBinding {
                corpse_id: id,
                age_ms,
                event_seq: 3,
                yaw_rad: 1.,
                prone: true,
                stagger: None,
                destroyed_mask: 0,
                mutilation_mask: 0,
            });
            ServerMessage::CorpseRagdoll(c)
        };
        let mut b = receive(&[keyed(42, 12000), keyed(41, 0), keyed(42, 0)]);
        assert_eq!(draw(&mut b, "original").len(), 2);
        b.age(1.);
        b.receive(&keyed(42, 0), &Default::default());
        assert_eq!(draw(&mut b, "respawn").len(), 2);
        let f = b.list.iter().find(|f| f.id == 42).unwrap();
        assert_eq!((f.elapsed, f.seq), (13., 3));
        b.receive(&keyed(42, 60000), &Default::default());
        b.receive(&keyed(42, 13000), &Default::default());
        assert_eq!(draw(&mut b, "late").len(), 1);
        assert_eq!(b.list[0].id, 41);
    }

    #[test]
    fn late_id_uses_the_captured_skin_and_respawn_leaves_the_first_body_alone() {
        let world = Sector0ClientWorldState::default();
        let mut bodies = receive(&[rag(1.)]);
        assert!(draw(&mut bodies, "before").is_empty());
        bodies.age(0.35);
        assert!(draw(&mut bodies, "after").is_empty());
        bodies.receive(&update(41, 1, 1., false), &world);
        let draws = draw(&mut bodies, "after");
        assert_eq!(draws.len(), 1);
        assert_eq!(draws[0].entity, 41);
        assert_eq!(draws[0].skin.key, "before");
        // A second death may have exactly the same owner, position and impulse.
        bodies.receive(&rag(1.), &world);
        bodies.receive(&update(42, 1, 1., false), &world);
        let draws = draw(&mut bodies, "after");
        assert_eq!(draws.len(), 2);
        assert_eq!(draws[1].entity, 42);
        assert_eq!(draws[1].skin.key, "after");
        let mut foreign = update(42, 2, 0., true);
        if let ServerMessage::CorpsePostMortemUpdate(u) = &mut foreign {
            u.owner_entity_id = 8;
        }
        bodies.receive(&foreign, &world);
        bodies.receive(&update(41, 2, 0., true), &world);
        bodies.receive(&rag(1.), &world);
        bodies.receive(&update(41, 1, 1., false), &world);
        let draws = draw(&mut bodies, "replay");
        assert_eq!(draws.len(), 1);
        assert_eq!(draws[0].entity, 42);
    }

    #[test]
    fn early_and_wrapping_impulses_replay_once_without_restarting_the_fall() {
        let world = Sector0ClientWorldState::default();
        let mut once = receive(&[rag(1.), update(41, 1, 1., false)]);
        let mut replayed = receive(&[
            update(41, 2, 2., false),
            rag(1.),
            update(41, 1, 1., false),
            update(41, 2, 2., false),
        ]);
        draw(&mut once, "first");
        draw(&mut replayed, "first");
        once.receive(&update(41, 2, 2., false), &world);
        for bodies in [&mut once, &mut replayed] {
            bodies.list[0].body.advance(0.1, |_| None);
            bodies.list[0].seq = u32::from(u16::MAX);
            bodies.impact(7, 41, 0, BodyZone::RightArm, 1);
        }
        replayed.receive(&update(41, 0, 3., false), &world);
        replayed.impact(7, 41, 0, BodyZone::RightArm, 1);
        for bodies in [&mut once, &mut replayed] {
            bodies.receive(&update(41, 1, 1., false), &world);
        }
        replayed.receive(&update(41, 1, 1., false), &world);
        replayed.receive(&update(41, u16::MAX, 4., false), &world);
        for bodies in [&mut once, &mut replayed] {
            assert_eq!(bodies.list[0].seq, 65537);
            assert!(bodies.list[0].body.age > 0.);
            bodies.list[0].body.advance(0.1, |_| None);
        }
        assert_eq!(once.list[0].body.chest(), replayed.list[0].body.chest());
    }

    #[test]
    fn expiry_and_capacity_eviction_reject_replays_until_connection_reset() {
        let world = Sector0ClientWorldState::default();
        let mut bodies = Bodies::default();
        for id in 1..=3 * LIMIT as u32 {
            bodies.receive(&rag(1.), &world);
            bodies.receive(&update(id, 1, 1., false), &world);
            bodies.spawn_ready(&mut Sector0VfxPool::default());
        }
        assert_eq!(draw(&mut bodies, "first").len(), LIMIT);
        bodies.age(600.);
        for id in [1, 3 * LIMIT as u32] {
            bodies.receive(&rag(1.), &world);
            bodies.receive(&update(id, 1, 1., false), &world);
        }
        assert!(draw(&mut bodies, "replay").is_empty());
        bodies = Bodies::default();
        bodies.receive(&rag(1.), &world);
        bodies.receive(&update(1, 1, 1., false), &world);
        assert_eq!(draw(&mut bodies, "reset").len(), 1);
    }

    #[test]
    fn stale_confirmation_cannot_swallow_a_new_position_with_the_same_impulse() {
        let world = Sector0ClientWorldState::default();
        let mut bodies = receive(&[rag(1.), update(41, 1, 1., false)]);
        draw(&mut bodies, "first");
        let mut next = rag(1.);
        if let ServerMessage::CorpseRagdoll(c) = &mut next {
            c.pos = [3., 0., 0.];
        }
        bodies.receive(&next, &world);
        bodies.receive(&update(41, 1, 1., false), &world);
        bodies.receive(&update(42, 1, 1., false), &world);
        let draws = draw(&mut bodies, "second");
        assert_eq!(draws.len(), 2);
        assert_eq!(draws[1].pos, [3., 0., 0.]);
    }

    #[test]
    fn global_ids_wrap_past_zero_without_reviving_old_ids() {
        let world = Sector0ClientWorldState::default();
        let mut bodies = Bodies::default();
        for id in (u32::MAX - LIMIT as u32..=u32::MAX).chain([1, 2]) {
            bodies.receive(&rag(1.), &world);
            bodies.receive(&update(id, 1, 1., false), &world);
        }
        let draws = draw(&mut bodies, "wrapped");
        assert_eq!(draws.last().unwrap().entity, 2);
        bodies.age(600.);
        bodies.receive(&rag(1.), &world);
        bodies.receive(&update(u32::MAX - LIMIT as u32, 1, 1., false), &world);
        assert!(draw(&mut bodies, "old").is_empty());
    }

    #[test]
    fn unmatched_packets_are_bounded_and_expire_even_without_assets() {
        let world = Sector0ClientWorldState::default();
        let mut bodies = Bodies::default();
        for id in 1..=2 * LIMIT as u32 {
            bodies.receive(&rag(id as f64), &world);
            bodies.receive(&update(id, 1, -1., false), &world);
            bodies.receive(&update(id, 2, 1., false), &world);
        }
        assert_eq!(bodies.pending.len(), LIMIT);
        assert_eq!(bodies.sequence.confirmations.len(), LIMIT);
        assert_eq!(bodies.sequence.impulses.len(), LIMIT);
        bodies.age(6.);
        assert!(bodies.pending.is_empty());
        assert!(bodies.sequence.confirmations.is_empty());
        assert!(bodies.sequence.impulses.is_empty());
    }

    #[test]
    fn repeating_the_creation_pair_does_not_duplicate_a_body() {
        let bodies = receive(&[
            rag(1.),
            update(41, 1, 1., false),
            rag(1.),
            update(41, 1, 1., false),
        ]);
        assert_eq!(bodies.pending.len(), 1);
        assert_eq!(bodies.pending[0].id, Some(41));
    }

    #[test]
    fn reversed_creation_and_a_second_death_keep_both_authoritative_ids() {
        let bodies = receive(&[
            update(41, 1, 1., false),
            rag(2.),
            update(42, 1, 2., false),
            rag(1.),
        ]);
        assert_eq!(bodies.pending.len(), 2);
        assert_eq!(bodies.pending[0].id, Some(42));
        assert_eq!(bodies.pending[1].id, Some(41));
    }

    #[test]
    fn removal_can_be_the_very_first_update_or_arrive_before_creation() {
        for events in [
            [rag(1.), update(41, 1, 1., true), update(41, 1, 1., false)],
            [update(41, 2, 2., true), rag(1.), update(41, 1, 1., false)],
        ] {
            assert!(receive(&events).pending.is_empty());
        }
    }

    #[test]
    fn repeated_tank_crush_escalates_mutilation_and_triggers_crushed_gore_on_second_pass() {
        use sector0_protocol::messages::{
            CORPSE_HIT_ZONE_UNKNOWN, MUTILATION_STAGE_CRUSHED, set_mutilation_stage,
        };
        let world = Sector0ClientWorldState::default();
        let mut bodies = receive(&[rag(1.), update(41, 1, 1., false)]);
        let _ = draw(&mut bodies, "skin:crush_test");

        // Pass 1: track rolls over legs only.
        let mut legs_mut = set_mutilation_stage(0, BodyZone::LeftLeg, MUTILATION_STAGE_CRUSHED);
        legs_mut = set_mutilation_stage(legs_mut, BodyZone::RightLeg, MUTILATION_STAGE_CRUSHED);
        bodies.receive(
            &ServerMessage::CorpsePostMortemUpdate(CorpsePostMortemUpdateMsg {
                corpse_id: 41,
                owner_entity_id: 7,
                posture: NpcPosture::DeadCrushed,
                destroyed_zones_mask: 0x60,
                impulse: [3.2, 0.0, 0.0],
                event_seq: 2,
                mutilation_mask: legs_mut,
                hit_zone: CORPSE_HIT_ZONE_UNKNOWN,
            }),
            &world,
        );
        assert_eq!(bodies.gore_bursts.len(), 1);
        assert!(bodies.gore_bursts[0].3, "pass 1 must emit crushed gore");
        assert_eq!(bodies.gore_bursts[0].2, 0x60);

        // Pass 2: track advances over thorax on an already-crushed player corpse.
        let torso_mut = set_mutilation_stage(legs_mut, BodyZone::Thorax, MUTILATION_STAGE_CRUSHED);
        bodies.receive(
            &ServerMessage::CorpsePostMortemUpdate(CorpsePostMortemUpdateMsg {
                corpse_id: 41,
                owner_entity_id: 7,
                posture: NpcPosture::DeadCrushed,
                destroyed_zones_mask: 0x62,
                impulse: [3.4, 0.0, 0.0],
                event_seq: 3,
                mutilation_mask: torso_mut,
                hit_zone: BodyZone::Thorax as u8,
            }),
            &world,
        );
        assert_eq!(bodies.gore_bursts.len(), 2);
        assert!(
            bodies.gore_bursts[1].3,
            "second tank crush pass on already-crushed corpse must keep crushed=true"
        );
        assert_eq!(bodies.gore_bursts[1].2, 0x02);

        let mut draws = Vec::new();
        bodies.extract(None, &mut draws);
        assert_eq!(draws.len(), 1);
        assert_eq!(draws[0].mutilation_mask, torso_mut);
        assert!(draws[0].skin.key.ends_with(&format!(":d62:m{torso_mut:04x}:c")));
    }

    #[test]
    fn post_mortem_update_0x48_propagates_mutilation_mask_and_drives_localized_hit_zone_jolt() {
        use sector0_protocol::messages::{MUTILATION_STAGE_PARTIAL, set_mutilation_stage};
        let world = Sector0ClientWorldState::default();
        let mut bodies = receive(&[rag(0.), update(55, 1, 0., false)]);
        let _ = draw(&mut bodies, "skin:hit_zone");
        for _ in 0..400 {
            bodies.list[0].body.advance(0.01, |_| Some(0.));
        }
        let head_before = bodies.list[0].body.joints()[2];
        let foot_before = bodies.list[0].body.joints()[11];

        let partial_head = set_mutilation_stage(0, BodyZone::Head, MUTILATION_STAGE_PARTIAL);
        bodies.receive(
            &ServerMessage::CorpsePostMortemUpdate(CorpsePostMortemUpdateMsg {
                corpse_id: 55,
                owner_entity_id: 7,
                posture: NpcPosture::DeadTornOpen,
                destroyed_zones_mask: 0,
                impulse: [2.8, 0.0, 0.0],
                event_seq: 2,
                mutilation_mask: partial_head,
                hit_zone: BodyZone::Head as u8,
            }),
            &world,
        );
        assert_eq!(bodies.list[0].mutilation_mask, partial_head);
        assert_eq!(bodies.gore_bursts.len(), 1);
        assert!(!bodies.gore_bursts[0].3);

        for _ in 0..6 {
            bodies.list[0].body.advance(0.01, |_| Some(0.));
        }
        let head_disp = (bodies.list[0].body.joints()[2] - head_before).length();
        let foot_disp = (bodies.list[0].body.joints()[11] - foot_before).length();
        assert!(
            head_disp > foot_disp * 1.5 && head_disp > 0.01,
            "localized head hit_zone must displace head ({head_disp}) much more than foot ({foot_disp})"
        );

        let mut draws = Vec::new();
        bodies.extract(None, &mut draws);
        assert_eq!(draws[0].mutilation_mask, partial_head);
        assert!(draws[0].skin.key.ends_with(&format!(":d00:m{partial_head:04x}")));
    }

    #[test]
    fn grounded_corpse_impact_cue_and_unknown_zone_kick_stay_bounded_without_upward_launch() {
        let floor = [terrain::Solid::new(
            Vec3::new(-6., -1., -6.),
            Vec3::new(6., 0., 6.),
        )];
        let world = Sector0ClientWorldState::default();
        let mut bodies = receive(&[rag(0.), update(61, 1, 0., false)]);
        let _ = draw(&mut bodies, "skin:grounded_cue");
        for _ in 0..600 {
            bodies.list[0].body.advance_on(0.01, &floor);
        }
        assert!(bodies.list[0].body.settled());
        let before = bodies.list[0].body.joints();

        // Identical reference corpse driven by ONE hit_joint_impulse (without upward twitch()).
        let mut ref_bodies = receive(&[rag(0.), update(61, 1, 0., false)]);
        let _ = draw(&mut ref_bodies, "skin:grounded_cue");
        for _ in 0..600 {
            ref_bodies.list[0].body.advance_on(0.01, &floor);
        }
        assert_eq!(ref_bodies.list[0].body.joints(), before);
        let ref_hit = joint_pos_for_zone(&ref_bodies.list[0].body, BodyZone::Head);
        let side = [0u8, 1, 2, 3]
            .into_iter()
            .max_by(|&a, &b| {
                let horiz = |s| {
                    (ref_hit - ref_bodies.list[0].body.contact(solver::zone(BodyZone::Head), s))
                        .normalize_or(Vec3::Z)
                        .with_y(0.)
                        .length_squared()
                };
                horiz(a).total_cmp(&horiz(b))
            })
            .unwrap();
        let ref_dir = (ref_hit - ref_bodies.list[0].body.contact(solver::zone(BodyZone::Head), side))
            .normalize_or(Vec3::Z);
        ref_bodies.list[0]
            .body
            .hit_joint_impulse(ref_hit, ref_dir * 1.1, true);

        // PlayerImpactCue + matching CorpsePostMortemUpdate (same seq=2) must apply ONLY
        // the single localized hit_joint_impulse — no upward-popping twitch() and no double kick.
        bodies.receive(
            &ServerMessage::PlayerImpactCue {
                entity_id: 7,
                corpse_id: 61,
                event_seq: 2,
                zone: BodyZone::Head,
                side,
            },
            &world,
        );
        bodies.receive(
            &ServerMessage::CorpsePostMortemUpdate(CorpsePostMortemUpdateMsg {
                owner_entity_id: 7,
                corpse_id: 61,
                posture: NpcPosture::DeadIntact,
                destroyed_zones_mask: 0,
                impulse: [2.4, 3.0, 0.0],
                event_seq: 2,
                mutilation_mask: 0,
                hit_zone: BodyZone::Head as u8,
            }),
            &world,
        );
        assert!(!bodies.list[0].body.settled());

        let mut max_head_dy = 0.0_f32;
        let mut max_pelvis_dy = 0.0_f32;
        let mut max_head_move = 0.0_f32;
        let mut max_foot_move = 0.0_f32;
        for _ in 0..20 {
            bodies.list[0].body.advance_on(0.01, &floor);
            ref_bodies.list[0].body.advance_on(0.01, &floor);
            let j = bodies.list[0].body.joints();
            let rj = ref_bodies.list[0].body.joints();
            for (i, (actual, expected)) in j.iter().zip(rj.iter()).enumerate() {
                assert!(
                    actual.distance(*expected) < 1e-5,
                    "cue joint {i} diverged from single hit_joint_impulse (no twitch): actual={actual:?}, ref={expected:?}",
                );
            }
            max_head_dy = max_head_dy.max(j[2].y - before[2].y);
            max_pelvis_dy = max_pelvis_dy.max(j[0].y - before[0].y);
            max_head_move = max_head_move.max(j[2].distance(before[2]));
            max_foot_move = max_foot_move.max(j[11].distance(before[11]));
        }
        assert!(
            max_pelvis_dy < 0.05 && max_head_dy < 0.08,
            "grounded corpse cue must not launch upward: pelvis_dy={max_pelvis_dy}, head_dy={max_head_dy}"
        );
        assert!(
            max_head_move > 0.005 && max_head_move > max_foot_move * 1.5,
            "localized head cue must jolt head ({max_head_move}) more than foot ({max_foot_move})"
        );

        // Non-localized Effect::Kick(v, None) with upward Y must also stay grounded and bounded.
        for _ in 0..400 {
            bodies.list[0].body.advance_on(0.01, &floor);
        }
        assert!(bodies.list[0].body.settled());
        let before_kick = bodies.list[0].body.joints();
        bodies.receive(
            &ServerMessage::CorpsePostMortemUpdate(CorpsePostMortemUpdateMsg {
                owner_entity_id: 7,
                corpse_id: 61,
                posture: NpcPosture::DeadIntact,
                destroyed_zones_mask: 0,
                impulse: [2.0, 3.0, 0.0],
                event_seq: 3,
                mutilation_mask: 0,
                hit_zone: sector0_protocol::messages::CORPSE_HIT_ZONE_UNKNOWN,
            }),
            &world,
        );
        let mut kick_pelvis_dy = 0.0_f32;
        let mut kick_head_dy = 0.0_f32;
        for _ in 0..20 {
            bodies.list[0].body.advance_on(0.01, &floor);
            let j = bodies.list[0].body.joints();
            kick_pelvis_dy = kick_pelvis_dy.max(j[0].y - before_kick[0].y);
            kick_head_dy = kick_head_dy.max(j[2].y - before_kick[2].y);
        }
        assert!(
            kick_pelvis_dy < 0.05 && kick_head_dy < 0.12,
            "non-localized grounded corpse kick must stay bounded: pelvis_dy={kick_pelvis_dy}, head_dy={kick_head_dy}"
        );
    }
}
