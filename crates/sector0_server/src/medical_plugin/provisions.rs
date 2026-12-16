//! A portion is bound to the selected inventory entry. Its visual outlives
//! contact with the mouth, but a second confirmation must have no effect.
use super::{ANIM_NONE, ANIM_SELF_EAT_DRINK, MedicalRuntimeState};
use sector0_medical::body_pose::prop::Provision;

#[derive(Clone, Copy, Debug)]
pub(super) struct Portion {
    slot: u8,
    stack: Option<u64>,
}

impl MedicalRuntimeState {
    pub(super) fn begin_portion(&mut self, id: u32, name: &str, slot: u8, stack: u64) -> bool {
        if self.holds.contains_key(&id)
            || self
                .peer_visuals
                .get(&id)
                .is_some_and(|p| p.anim_kind != ANIM_NONE)
        {
            return false;
        }
        // Preserve the single three-second confirmation window below. The
        // second spoonful is presentation only, after consumption is committed.
        let visual = Provision::from_id(name).map_or(3., |p| (p.duration() + 0.20).max(3.));
        self.set_peer_visual(id, ANIM_SELF_EAT_DRINK, name, 0, id, Some(visual));
        if let Some(view) = self.peer_visuals.get_mut(&id) {
            view.portion = Some(Portion {
                slot,
                stack: Some(stack),
            });
            return true;
        }
        false
    }

    pub(super) fn portion_ready(&self, id: u32, name: &str, slot: u8, stack: u64) -> bool {
        let Some(view) = self.peer_visuals.get(&id) else {
            return false;
        };
        let age = self.sync_tick.wrapping_sub(view.started_tick);
        let contact = Provision::from_id(name).map_or(0., |p| p.contact());
        // Allow one sample of tick quantisation. An expired action cannot
        // be redeemed even if the simulator hasn't pruned its visual yet.
        view.anim_kind == ANIM_SELF_EAT_DRINK
            && view.held_item_id == name
            && age < 60
            && (age + 1) as f32 * 0.05 >= contact
            && view
                .portion
                .is_some_and(|p| p.slot == slot && p.stack == Some(stack))
    }

    pub(super) fn finish_portion(&mut self, id: u32) {
        if let Some(portion) = self
            .peer_visuals
            .get_mut(&id)
            .and_then(|v| v.portion.as_mut())
        {
            portion.stack = None;
        }
    }

    pub(super) fn cancel_portion(&mut self, id: u32, name: &str, slot: u8) -> bool {
        self.peer_visuals.get(&id).is_some_and(|v| {
            v.anim_kind == ANIM_SELF_EAT_DRINK
                && v.held_item_id == name
                && v.portion.is_some_and(|p| p.slot == slot)
        }) && self.clear_peer_visual(id)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{ANIM_SELF_EAT_DRINK, ANIM_VOMIT_BEND, MedicalRuntimeState};

    #[test]
    fn provision_requires_the_original_slot_stack_and_a_single_contact() {
        let mut r = MedicalRuntimeState::default();
        assert!(!r.portion_ready(2, "canteen_water", 3, 10));
        assert!(r.begin_portion(2, "canteen_water", 3, 10));
        assert!(!r.begin_portion(2, "canteen_water", 3, 10));
        assert!(!r.portion_ready(2, "canteen_water", 3, 10));
        r.sync_tick = 22;
        assert!(!r.portion_ready(2, "canteen_water", 4, 10));
        assert!(!r.portion_ready(2, "canteen_water", 3, 11));
        assert!(!r.portion_ready(2, "mre_ration", 3, 10));
        assert!(r.portion_ready(2, "canteen_water", 3, 10));
        r.finish_portion(2);
        assert!(!r.portion_ready(2, "canteen_water", 3, 10));
        assert_eq!(r.peer_visuals[&2].anim_kind, ANIM_SELF_EAT_DRINK);
        assert_eq!(r.peer_visuals[&2].started_tick, 0);
        assert!(r.cancel_portion(2, "canteen_water", 3));
        assert!(!r.cancel_portion(2, "canteen_water", 3));
    }

    #[test]
    fn late_provision_cancel_never_clears_a_forced_pose_or_a_different_item() {
        let mut r = MedicalRuntimeState::default();
        assert!(r.begin_portion(2, "canteen_water", 3, 10));
        assert!(!r.cancel_portion(2, "mre_ration", 3));
        assert!(!r.cancel_portion(2, "canteen_water", 6));
        r.set_peer_visual(2, ANIM_VOMIT_BEND, "", 0, 2, Some(1.));
        assert!(!r.begin_portion(2, "mre_ration", 4, 11));
        assert!(!r.cancel_portion(2, "canteen_water", 3));
        assert_eq!(r.peer_visuals[&2].anim_kind, ANIM_VOMIT_BEND);
        r.sync_tick = 30;
        assert!(!r.portion_ready(2, "canteen_water", 3, 10));
    }
}
