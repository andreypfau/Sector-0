//! Sector-0 state inside the engine's atomic player snapshot. Session IDs,
//! unfinished actions, cooldown ledgers and derived modifiers are not saves.
use super::PlayerMedical;
use bevy_app::App;
use bevy_ecs::{entity::Entity, world::World};
use mcrs_minecraft_engine_shared::{CaptureCause, PersistScope, PersistedAppExt, PersistedError};
use mcrs_minecraft_nbt::{Error, tag::NbtTag};
use sector0_medical::{BodyZone, LifeState, MetabolismState, PlayerMedicalState, ZoneHealth};
use serde::{Deserialize, Serialize};

const KEY: &str = "sector0:medical";
const MAX_BYTES: usize = 16 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Save {
    revision: u8,
    zones: [ZoneHealth; 7],
    life: LifeState,
    next_wound_id: u8,
    pain_shock_01: f32,
    sprint_trauma_accum_s: f32,
    prior_knockout_zones_mask: u8,
    meta: MetabolismState,
}

impl From<&PlayerMedicalState> for Save {
    fn from(s: &PlayerMedicalState) -> Self {
        Self {
            revision: 1,
            zones: s.zones,
            life: s.life_state,
            next_wound_id: s.next_wound_id,
            pain_shock_01: s.pain_shock_01,
            sprint_trauma_accum_s: s.sprint_trauma_accum_s,
            prior_knockout_zones_mask: s.prior_knockout_zones_mask,
            meta: s.meta,
        }
    }
}

impl Save {
    fn valid(&self) -> bool {
        let unit = |v: f32| (0.0..=1.0).contains(&v);
        let timer = |v: f32| v.is_finite() && v >= 0.;
        let m = &self.meta;
        self.revision == 1
            && self.next_wound_id != 0
            && self.prior_knockout_zones_mask & 128 == 0
            && !matches!(self.life, LifeState::Downed {bleedout_s} if !timer(bleedout_s))
            && [m.energy, m.hydration]
                .into_iter()
                .all(|v| (0.0..=100.).contains(&v))
            && (0.0..=1.5).contains(&m.toxicity_01)
            && [
                self.pain_shock_01,
                m.pain_01,
                m.effective_pain_01,
                m.painkiller_strength,
                m.nausea_01,
            ]
            .into_iter()
            .all(unit)
            && [
                self.sprint_trauma_accum_s,
                m.painkiller_s,
                m.adrenaline_s,
                m.adrenaline_comedown_s,
                m.energy_drink_window_s,
                m.stamina_boost_s,
                m.vomit_cooldown_s,
                m.cough_cooldown_s,
            ]
            .into_iter()
            .all(timer)
            && self.zones.iter().zip(BodyZone::ALL).all(|(z, expected)| {
                z.zone == expected
                    && z.base_max_hp == expected.default_max_hp()
                    && z.max_hp > 0.
                    && z.max_hp <= z.base_max_hp
                    && (0.0..=z.max_hp).contains(&z.hp)
                    && z.dressings_mask & !0x3f == 0
                    && z.wounds.iter().flatten().all(|w| {
                        w.wound_id != 0
                            && unit(w.severity_01)
                            && w.surface_side <= 3
                            && unit(w.surface_u)
                            && unit(w.surface_v)
                    })
            })
    }

    fn restore(self) -> PlayerMedical {
        let mut state = PlayerMedicalState {
            zones: self.zones,
            life_state: self.life,
            next_wound_id: self.next_wound_id,
            pain_shock_01: self.pain_shock_01,
            sprint_trauma_accum_s: self.sprint_trauma_accum_s,
            prior_knockout_zones_mask: self.prior_knockout_zones_mask,
            meta: self.meta,
            ..PlayerMedicalState::new()
        };
        state.recompute_modifiers();
        PlayerMedical(state)
    }
}

pub(super) fn register(app: &mut App) {
    app.register_persisted_codec(&[KEY], PersistScope::Persisted, capture, apply);
}

fn capture(
    world: &World,
    player: Entity,
    _: CaptureCause,
) -> Result<Option<NbtTag>, PersistedError> {
    let Some(med) = world.get::<PlayerMedical>(player) else {
        return Ok(None);
    };
    let saved = Save::from(&med.0);
    let invalid = || PersistedError::Encode {
        key: KEY,
        source: Error::SerdeError("invalid medical state".into()),
    };
    if !saved.valid() {
        return Err(invalid());
    }
    // NBT lists cannot represent the nullable slots in a wound array.
    let text = serde_json::to_string(&saved).map_err(|_| invalid())?;
    if text.len() > MAX_BYTES {
        return Err(invalid());
    }
    Ok(Some(NbtTag::String(text)))
}

fn apply(world: &mut World, player: Entity, tag: &NbtTag) -> Result<(), PersistedError> {
    let invalid = || PersistedError::Decode {
        key: KEY,
        source: Error::SerdeError("invalid or unsupported medical save".into()),
    };
    let NbtTag::String(text) = tag else {
        return Err(invalid());
    };
    if text.len() > MAX_BYTES {
        return Err(invalid());
    }
    let saved: Save = serde_json::from_str(text).map_err(|_| invalid())?;
    if !saved.valid() {
        return Err(invalid());
    }
    world
        .get_entity_mut(player)
        .map_err(|_| PersistedError::NoEntity(player))?
        .insert(saved.restore());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::{PlayerMedical, Sector0MedicalPlugin};
    use bevy_app::App;
    use bevy_ecs::world::World;
    use mcrs_minecraft_engine_shared::{CaptureCause, PersistedRegistry, PersistedSnapshot};
    use sector0_medical::{BodyZone, DRESS_BANDAGE, LifeState, WoundInstance, WoundKind};

    fn registry() -> PersistedRegistry {
        let mut app = App::new();
        app.add_plugins(Sector0MedicalPlugin);
        app.world_mut()
            .remove_resource::<PersistedRegistry>()
            .unwrap_or_default()
    }

    #[test]
    fn player_save_restores_wounds_and_completed_treatment_without_resuming_a_hold() {
        let registry = registry();
        let mut world = World::new();
        let mut med = PlayerMedical::default();
        med.0.zone_mut(BodyZone::LeftArm).dressings_mask = DRESS_BANDAGE;
        med.0.zone_mut(BodyZone::RightLeg).hp = 42.;
        med.0.zone_mut(BodyZone::RightLeg).bleeding = true;
        med.0.zone_mut(BodyZone::RightLeg).wounds[2] = Some(WoundInstance {
            wound_id: 16,
            kind: WoundKind::LightBleed,
            severity_01: 0.31,
            surface_side: 1,
            surface_u: 0.4,
            surface_v: 0.8,
        });
        med.0.next_wound_id = 17;
        med.0.meta.energy = 63.;
        med.0.meta.hydration = 55.;
        med.0.meta.painkiller_s = 8.5;
        med.0.prior_knockout_zones_mask = BodyZone::Thorax.bit();
        for life in [
            LifeState::Alive,
            LifeState::Downed { bleedout_s: 9.75 },
            LifeState::Dead,
        ] {
            med.0.life_state = life;
            med.0.recompute_modifiers();
            let player = world.spawn(med.clone()).id();
            for cause in [
                CaptureCause::Leave,
                CaptureCause::Autosave,
                CaptureCause::DimensionChange,
            ] {
                let snapshot = registry.capture_file(&world, player, cause).unwrap();
                assert!(snapshot.get("sector0:medical").is_some());
                let restored = world.spawn(PlayerMedical::default()).id();
                registry.apply(&mut world, restored, &snapshot).unwrap();
                assert_eq!(world.get::<PlayerMedical>(restored).unwrap().0, med.0);
            }
        }
    }

    #[test]
    fn a_full_wound_array_fits_the_player_snapshot() {
        let registry = registry();
        let mut world = World::new();
        let mut med = PlayerMedical::default();
        for (n, slot) in med
            .0
            .zones
            .iter_mut()
            .flat_map(|z| &mut z.wounds)
            .enumerate()
        {
            *slot = Some(WoundInstance {
                wound_id: n as u8 + 1,
                kind: WoundKind::LightBleed,
                severity_01: 0.12345678,
                surface_side: 3,
                surface_u: 0.12345678,
                surface_v: 0.9876543,
            });
        }
        med.0.next_wound_id = 29;
        med.0.recompute_modifiers();
        let player = world.spawn(med.clone()).id();
        let snapshot = registry
            .capture_file(&world, player, CaptureCause::Leave)
            .unwrap();
        let next = world.spawn_empty().id();
        registry.apply(&mut world, next, &snapshot).unwrap();
        assert_eq!(world.get::<PlayerMedical>(next).unwrap().0, med.0);
    }

    #[test]
    fn old_player_file_keeps_defaults_and_unknown_version_never_overwrites_them() {
        let registry = registry();
        let mut world = World::new();
        let player = world.spawn(PlayerMedical::default()).id();
        let mut file = PersistedSnapshot::new();
        registry.apply(&mut world, player, &file).unwrap();
        let mut saved = super::Save::from(&PlayerMedical::default().0);
        for (revision, energy) in [(7, 62.), (1, -3.)] {
            saved.revision = revision;
            saved.meta.energy = energy;
            file.insert(
                "sector0:medical",
                mcrs_minecraft_nbt::tag::NbtTag::String(serde_json::to_string(&saved).unwrap()),
            );
            assert!(registry.apply(&mut world, player, &file).is_err());
        }
        assert_eq!(
            world.get::<PlayerMedical>(player).unwrap().0,
            PlayerMedical::default().0
        );
    }

    #[test]
    fn toxicity_range_accepts_overdose_cap_and_rejects_out_of_bounds_or_nan() {
        let mut saved = super::Save::from(&PlayerMedical::default().0);
        for ok in [0.0_f32, 1.0, 1.5] {
            saved.meta.toxicity_01 = ok;
            assert!(saved.valid(), "toxicity_01={ok} must pass Save::valid()");
        }
        for bad in [-0.01_f32, 1.51, 1.6, f32::NAN, f32::INFINITY] {
            saved.meta.toxicity_01 = bad;
            assert!(!saved.valid(), "toxicity_01={bad} must fail Save::valid()");
        }

        let registry = registry();
        let mut world = World::new();
        let mut med = PlayerMedical::default();
        med.0.meta.toxicity_01 = 1.5;
        med.0.recompute_modifiers();
        let player = world.spawn(med.clone()).id();
        let snapshot = registry
            .capture_file(&world, player, CaptureCause::Autosave)
            .unwrap();
        let restored = world.spawn_empty().id();
        registry.apply(&mut world, restored, &snapshot).unwrap();
        assert_eq!(world.get::<PlayerMedical>(restored).unwrap().0.meta.toxicity_01, 1.5);
    }
}
