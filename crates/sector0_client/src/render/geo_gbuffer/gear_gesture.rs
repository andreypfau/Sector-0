//! Local-only presentation. Observe transitions even while the arms are
//! occupied, so an interrupted animation cannot start on the next idle frame.
use glam::{Mat4, Vec3};
use sector0_medical::body_pose::{
    BaseMotion,
    gesture::{Display, Gesture},
};

#[derive(Clone, Copy, Debug)]
pub(crate) struct Playback {
    action: Gesture,
    progress: f32,
}

#[derive(Default)]
pub(crate) struct Clock {
    last: Option<[String; 3]>,
    panel: bool,
    current: Option<Playback>,
}

impl Playback {
    pub(crate) fn slot(self) -> usize {
        match self.action {
            Gesture::Helmet => 0,
            Gesture::Vest => 1,
            _ => 2,
        }
    }

    pub(crate) fn sample(
        self,
        keys: &[String; 3],
        base: BaseMotion,
        first: bool,
    ) -> Option<(usize, Display)> {
        let slot = self.slot();
        let id = keys.get(slot)?.strip_prefix("gear:")?;
        if id.is_empty() {
            return None;
        }
        let [_, vest, _] = keys;
        let mut display = self
            .action
            .sample(id, self.progress, base, first, !vest.is_empty());
        if first {
            // Tilt the complete eye pass, preserving the world camera, manual
            // look-down and the relationship between the hands and the prop.
            let eye = Vec3::Y * (1.62 - 0.35 * base.crouch);
            let tilt = (base.pitch.min(0.) - display.look_pitch).max(0.);
            let pivot = Mat4::from_translation(eye)
                * Mat4::from_rotation_x(tilt)
                * Mat4::from_translation(-eye);
            for m in &mut display.body {
                *m = pivot * *m;
            }
            display.root = pivot * display.root;
        }
        Some((slot, display))
    }
}

impl Clock {
    pub(crate) fn wants_body(&self, snapshot: Option<[&str; 3]>, panel: bool) -> bool {
        if self.current.is_some() {
            return true;
        }
        let Some(ids) = snapshot else {
            return false;
        };
        if self.panel != panel && !ids[2].is_empty() {
            return true;
        }
        self.last.as_ref().is_some_and(|prev| {
            prev.iter()
                .zip(ids)
                .any(|(old, id)| old.as_str() != id && !id.is_empty())
        })
    }

    pub(crate) fn tick(
        &mut self,
        snapshot: Option<[&str; 3]>,
        panel: bool,
        idle: bool,
        dt: f32,
    ) -> Option<Playback> {
        let open_changed = self.panel != panel;
        self.panel = panel;
        let Some(ids) = snapshot else {
            self.last = None;
            self.current = None;
            return None;
        };
        let Some(previous) = &mut self.last else {
            self.last = Some(ids.map(str::to_owned));
            self.current = None;
            return None;
        };
        let mut equip = None;
        let mut changed = false;
        for ((old, id), action) in
            previous
                .iter_mut()
                .zip(ids)
                .zip([Gesture::Helmet, Gesture::Vest, Gesture::PackWear])
        {
            if old.as_str() == id {
                continue;
            }
            changed = true;
            old.clear();
            old.push_str(id);
            if !id.is_empty() {
                equip = Some(action);
            }
        }
        if !idle {
            self.current = None;
        } else if changed {
            self.current = equip.map(|action| Playback {
                action,
                progress: 0.,
            });
        } else if open_changed && !ids[2].is_empty() {
            let last = self.current;
            self.current = match (panel, last) {
                (
                    true,
                    Some(Playback {
                        action: Gesture::PackClose,
                        progress,
                    }),
                ) => Some(Playback {
                    action: Gesture::PackOpen,
                    progress: 1. - progress,
                }),
                (
                    false,
                    Some(Playback {
                        action: Gesture::PackOpen,
                        progress,
                    }),
                ) => Some(Playback {
                    action: Gesture::PackClose,
                    progress: 1. - progress,
                }),
                (true, _) => Some(Playback {
                    action: Gesture::PackOpen,
                    progress: 0.,
                }),
                (false, _) => last,
            };
        } else if let Some(active) = &mut self.current {
            let elapsed = if dt.is_finite() {
                dt.clamp(0., 0.1)
            } else {
                0.
            };
            active.progress = (active.progress + elapsed / active.action.duration()).min(1.);
            if active.progress >= 1. && active.action != Gesture::PackOpen {
                self.current = None;
            }
        }
        self.current
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_snapshot_repeated_sync_and_slot_removal_do_not_play() {
        let mut clock = Clock::default();
        let old = ["helmet_6b47", "vest_6b45", "backpack_assault_small"];
        assert!(clock.tick(Some(old), false, true, 0.016).is_none());
        assert!(clock.tick(Some(old), false, true, 0.016).is_none());
        let new = ["helmet_opscore_fast", old[1], old[2]];
        let ac = clock.tick(Some(new), false, true, 0.016).unwrap();
        assert_eq!(ac.action, Gesture::Helmet);
        assert_eq!(ac.progress, 0.);
        assert!(clock.tick(Some(new), false, true, 0.05).unwrap().progress > 0.);
        assert!(
            clock
                .tick(Some(["", old[1], old[2]]), false, true, 0.05)
                .is_none()
        );
        assert!(clock.tick(None, false, true, 0.01).is_none());
        assert!(clock.tick(Some(old), false, true, 0.01).is_none());
    }

    #[test]
    fn pack_reverses_without_a_jump_and_holds_while_open() {
        let mut clock = Clock::default();
        let old = ["", "", "backpack_raid_large"];
        clock.tick(Some(old), false, true, 0.);
        clock.tick(Some(old), true, true, 0.);
        for _ in 0..8 {
            clock.tick(Some(old), true, true, 0.1);
        }
        let a = clock.current.unwrap();
        let b = clock.tick(Some(old), false, true, 0.01).unwrap();
        assert_eq!(b.action, Gesture::PackClose);
        assert!((a.progress + b.progress - 1.).abs() < 0.00001);
        let keys = old.map(|id| format!("gear:{id}"));
        let (_, f) = a.sample(&keys, BaseMotion::default(), true).unwrap();
        let (_, g) = b.sample(&keys, BaseMotion::default(), true).unwrap();
        assert!(f.root.abs_diff_eq(g.root, 0.0001));
        for _ in 0..45 {
            clock.tick(Some(old), true, true, 0.1);
        }
        assert_eq!(clock.current.unwrap().progress, 1.);
        assert_eq!(clock.current.unwrap().action, Gesture::PackOpen);
        for _ in 0..20 {
            clock.tick(Some(old), false, true, 0.1);
        }
        assert!(clock.current.is_none());
    }

    #[test]
    fn preview_tilt_preserves_contacts_and_never_appears_in_f5() {
        let keys = [
            "gear:helmet_6b47",
            "gear:vest_6b45",
            "gear:backpack_assault_small",
        ]
        .map(str::to_owned);
        for action in [
            Gesture::Helmet,
            Gesture::Vest,
            Gesture::PackOpen,
            Gesture::PackWear,
            Gesture::PackClose,
        ] {
            for step in 0..=48 {
                let clip = Playback {
                    action,
                    progress: step as f32 / 48.,
                };
                let id = keys[clip.slot()].strip_prefix("gear:").unwrap();
                let pose = BaseMotion::default();
                for first in [true, false] {
                    let (_, d) = clip.sample(&keys, pose, first).unwrap();
                    let raw = action.sample(id, clip.progress, pose, first, true);
                    assert_eq!(d.show, raw.show);
                    assert_eq!(d.flap, raw.flap);
                    if !first {
                        assert_eq!(d.root, raw.root);
                        assert_eq!(d.body, raw.body);
                    }
                    for i in [7, 10] {
                        let before = raw.root.inverse() * raw.body[i];
                        let after = d.root.inverse() * d.body[i];
                        assert!(before.abs_diff_eq(after, 0.00001));
                    }
                }
            }
        }
    }

    #[test]
    fn busy_edges_do_not_queue_and_interruption_does_not_restart() {
        let mut clock = Clock::default();
        let a = ["", "", ""];
        let b = ["", "vest_6b45", ""];
        let c = ["", "vest_6b45", "backpack_assault_small"];
        clock.tick(Some(a), false, true, 0.);
        assert_eq!(
            clock.tick(Some(b), false, true, 0.01).unwrap().action,
            Gesture::Vest
        );
        assert!(clock.tick(Some(c), false, false, 0.01).is_none());
        assert!(clock.tick(Some(c), false, true, 0.01).is_none());
        assert!(clock.tick(Some(c), true, false, 0.01).is_none());
        assert!(clock.tick(Some(c), false, true, 0.01).is_none());
        clock.tick(Some(b), false, true, 0.);
        assert_eq!(
            clock.tick(Some(c), false, true, 0.).unwrap().action,
            Gesture::PackWear
        );
    }

    #[test]
    fn wants_body_detects_active_panel_toggle_and_equip_edge() {
        let mut clock = Clock::default();
        let bare = ["", "", ""];
        let worn = ["", "", "backpack_assault_small"];
        assert!(!clock.wants_body(Some(bare), false));
        clock.tick(Some(bare), false, true, 0.);
        assert!(!clock.wants_body(Some(bare), false));
        assert!(clock.wants_body(Some(worn), false));
        assert!(clock.tick(Some(worn), false, true, 0.).is_some());
        assert!(clock.wants_body(Some(worn), false));
        for _ in 0..30 {
            clock.tick(Some(worn), false, true, 0.1);
        }
        assert!(!clock.wants_body(Some(worn), false));
        assert!(clock.wants_body(Some(worn), true));
    }
}
