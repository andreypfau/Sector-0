//! Player-owned equipment belongs to the player save. Keep backpack
//! contents alongside the UID in that same snapshot (including unequipped
//! bags in the main inventory), never in a network-supplied stack payload.
use super::{
    BackpackStorageRegistry, BackpackStoredContents, MAIN_INV_SLOTS, NBT_BACKPACK_UID,
    PlayerArmorLoadout, PlayerGearRuntime, StoredBackpackItem, is_forbidden_nested_container,
    read_nbt_u64,
};
use bevy_app::App;
use bevy_ecs::{entity::Entity, world::World};
use mcrs_minecraft_engine_item::Slots;
use mcrs_minecraft_engine_shared::{CaptureCause, PersistScope, PersistedAppExt, PersistedError};
use mcrs_minecraft_item_component::CustomData;
use mcrs_minecraft_nbt::{Error, compound::NbtCompound, tag::NbtTag};
use sector0_medical::{GearItemKind, lookup_gear_spec};
use std::collections::{BTreeMap, BTreeSet};

const KEY: &str = "sector0:gear";
pub(super) fn register(app: &mut App) {
    app.register_persisted_codec(&[KEY], PersistScope::Persisted, capture, apply);
}

fn encode_pack(uid: u64, pack: &BackpackStoredContents) -> Option<NbtTag> {
    let mut tag = NbtCompound::new();
    tag.put_long("uid", i64::try_from(uid).ok()?);
    tag.put_string("id", pack.backpack_id.clone());
    let mut entries = Vec::new();
    for (slot, item) in pack.slots.iter().enumerate() {
        let Some(item) = item else { continue };
        let mut entry = NbtCompound::new();
        entry.put_int("slot", i32::try_from(slot).ok()?);
        entry.put_string("item", serde_json::to_string(item).ok()?);
        // Keep the original NBT numeric widths and opaque component data.
        if let Some(data) = &item.saved_custom_data {
            entry.put("custom", NbtTag::Compound(data.clone()));
        }
        entries.push(NbtTag::Compound(entry));
    }
    tag.put_list("slots", entries);
    Some(NbtTag::Compound(tag))
}

fn decode_pack(tag: &NbtTag) -> Option<(u64, BackpackStoredContents)> {
    let NbtTag::Compound(data) = tag else {
        return None;
    };
    let uid = u64::try_from(data.get_long("uid")?)
        .ok()
        .filter(|v| *v != 0)?;
    let id = data.get_string("id")?;
    let spec = lookup_gear_spec(id).filter(|s| s.kind == GearItemKind::Backpack)?;
    let mut pack = BackpackStoredContents::new(id, spec.backpack_slots);
    let list = data.get_list("slots")?;
    if list.len() > pack.slots.len() {
        return None;
    }
    for entry in list {
        let NbtTag::Compound(slot) = entry else {
            return None;
        };
        let index = usize::try_from(slot.get_int("slot")?).ok()?;
        let dst = pack.slots.get_mut(index)?;
        let mut item: StoredBackpackItem = serde_json::from_str(slot.get_string("item")?).ok()?;
        if dst.is_some()
            || item.count == 0
            || item.count > 255
            || item.mass_kg < 0.
            || item.item_id.is_empty()
            || is_forbidden_nested_container(&item.item_id)
        {
            return None;
        }
        if slot.get("custom").is_some() {
            item.saved_custom_data = Some(slot.get_compound("custom")?.clone());
        }
        *dst = Some(item);
    }
    Some((uid, pack))
}

fn capture(
    world: &World,
    player: Entity,
    _: CaptureCause,
) -> Result<Option<NbtTag>, PersistedError> {
    let Some(gear) = world.get::<PlayerGearRuntime>(player) else {
        return Ok(None);
    };
    let invalid = || PersistedError::Encode {
        key: KEY,
        source: Error::SerdeError("invalid gear state".into()),
    };
    let mut data = NbtCompound::new();
    data.put_int("version", 1);
    for (key, id, dur) in [
        ("helmet", &gear.helmet_id, gear.helmet_dur),
        ("vest", &gear.vest_id, gear.vest_dur),
        ("front", &gear.front_plate_id, gear.front_plate_dur),
        ("back", &gear.back_plate_id, gear.back_plate_dur),
    ] {
        if id.is_empty() {
            continue;
        }
        let mut tag = NbtCompound::new();
        tag.put_string("id", id.clone());
        tag.put_float("dur", dur);
        data.put(key, NbtTag::Compound(tag));
    }
    let mut owned = BTreeSet::new();
    if gear.backpack_uid != 0 {
        owned.insert(gear.backpack_uid);
    }
    if let Some(slots) = world.get::<Slots>(player) {
        for i in 0..MAIN_INV_SLOTS {
            if let Some(cd) = slots.get(i).and_then(|e| world.get::<CustomData>(e)) {
                let id = read_nbt_u64(cd, NBT_BACKPACK_UID);
                if id != 0 {
                    owned.insert(id);
                }
            }
        }
    }
    let storage = world.get_resource::<BackpackStorageRegistry>();
    let mut packs = Vec::new();
    for uid in owned {
        let Some(pack) = storage.and_then(|s| s.packs.get(&uid)) else {
            if uid == gear.backpack_uid {
                return Err(invalid());
            }
            continue;
        };
        packs.push(encode_pack(uid, pack).ok_or_else(invalid)?);
    }
    data.put_long(
        "worn",
        i64::try_from(gear.backpack_uid).map_err(|_| invalid())?,
    );
    data.put_list("packs", packs);
    Ok(Some(NbtTag::Compound(data)))
}

fn read(data: &NbtCompound) -> Option<(PlayerGearRuntime, BTreeMap<u64, BackpackStoredContents>)> {
    if data.get_int("version")? != 1 {
        return None;
    }
    let piece = |key: &str, kind| {
        if data.get(key).is_none() {
            return Some((String::new(), 0., 0.));
        }
        let entry = data.get_compound(key)?;
        let spec = lookup_gear_spec(entry.get_string("id")?).filter(|s| s.kind == kind)?;
        let NbtTag::Float(dur) = entry.get("dur")? else {
            return None;
        };
        dur.is_finite().then(|| {
            (
                spec.id.to_owned(),
                dur.clamp(0., spec.max_durability),
                spec.max_durability,
            )
        })
    };
    let mut g = PlayerGearRuntime::default();
    (g.helmet_id, g.helmet_dur, g.helmet_max_dur) = piece("helmet", GearItemKind::Helmet)?;
    (g.vest_id, g.vest_dur, g.vest_max_dur) = piece("vest", GearItemKind::Vest)?;
    (g.front_plate_id, g.front_plate_dur, g.front_plate_max_dur) =
        piece("front", GearItemKind::Plate)?;
    (g.back_plate_id, g.back_plate_dur, g.back_plate_max_dur) = piece("back", GearItemKind::Plate)?;
    let list = data.get_list("packs")?;
    if list.len() > MAIN_INV_SLOTS + 1 {
        return None;
    }
    let mut packs = BTreeMap::new();
    for tag in list {
        let (uid, pack) = decode_pack(tag)?;
        if packs.insert(uid, pack).is_some() {
            return None;
        }
    }
    g.backpack_uid = u64::try_from(data.get_long("worn")?).ok()?;
    if g.backpack_uid != 0 {
        g.backpack_id = packs.get(&g.backpack_uid)?.backpack_id.clone();
    }
    Some((g, packs))
}

fn apply(world: &mut World, player: Entity, tag: &NbtTag) -> Result<(), PersistedError> {
    let invalid = || PersistedError::Decode {
        key: KEY,
        source: Error::SerdeError("invalid or unsupported gear save".into()),
    };
    let NbtTag::Compound(data) = tag else {
        return Err(invalid());
    };
    let (gear, packs) = read(data).ok_or_else(invalid)?;
    if world.get_entity(player).is_err() {
        return Err(PersistedError::NoEntity(player));
    }
    let mut registry = world.get_resource_or_init::<BackpackStorageRegistry>();
    for (uid, pack) in packs {
        registry.next_uid = registry.next_uid.max(uid);
        registry.packs.entry(uid).or_insert(pack);
    }
    let armor = PlayerArmorLoadout(gear.build_armor_loadout());
    world
        .get_entity_mut(player)
        .map_err(|_| PersistedError::NoEntity(player))?
        .insert((gear, armor));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use bevy_ecs::world::World;
    use mcrs_minecraft_engine_shared::{CaptureCause, PersistedRegistry};

    #[test]
    fn cold_start_loads_worn_gear_and_exact_pack_slots_without_transient_actions() {
        let mut app = App::new();
        app.add_plugins(Sector0GearPlugin);
        let registry = app
            .world_mut()
            .remove_resource::<PersistedRegistry>()
            .unwrap_or_default();
        let mut packs = BackpackStorageRegistry::default();
        let id = GEAR_ID_BACKPACK_TACTICAL_MED;
        let uid = packs.alloc_or_get(0, id, lookup_gear_spec(id).unwrap().backpack_slots);
        let mut data = NbtCompound::new();
        data.put_long("unique", 1_i64 << 57);
        data.put_byte("charges", 1);
        let item = StoredBackpackItem {
            item_id: "aseptic_bandage".into(),
            display_name: "Бинт".into(),
            count: 1,
            durability: 100.,
            max_durability: 100.,
            mass_kg: 0.1,
            front_plate_id: String::new(),
            front_plate_dur: 0.,
            back_plate_id: String::new(),
            back_plate_dur: 0.,
            saved_custom_data: Some(data),
        };
        packs.try_store_item(uid, 3, item.clone()).unwrap();
        let mut a = World::new();
        a.insert_resource(packs);
        let actor = a
            .spawn(PlayerGearRuntime {
                helmet_id: GEAR_ID_HELMET_6B47.into(),
                helmet_dur: 18.5,
                vest_id: GEAR_ID_VEST_6B45.into(),
                vest_dur: 27.,
                front_plate_id: GEAR_ID_PLATE_STEEL_5.into(),
                front_plate_dur: 12.,
                backpack_id: id.into(),
                backpack_uid: uid,
                backpack_open: true,
                cached_inv_mass_kg: 312.,
                inv_mass_scanned: true,
                ..Default::default()
            })
            .id();
        let file = registry
            .capture_file(&a, actor, CaptureCause::Leave)
            .unwrap();
        let mut b = World::new();
        b.init_resource::<BackpackStorageRegistry>();
        let restored = b.spawn_empty().id();
        registry.apply(&mut b, restored, &file).unwrap();
        let gear = b
            .get::<PlayerGearRuntime>(restored)
            .expect("worn equipment restored");
        assert_eq!(gear.helmet_id, GEAR_ID_HELMET_6B47);
        assert_eq!(gear.helmet_dur, 18.5);
        assert_eq!(gear.vest_id, GEAR_ID_VEST_6B45);
        assert_eq!(gear.front_plate_dur, 12.);
        assert!(!gear.backpack_open && !gear.inv_mass_scanned && gear.active_action.is_none());
        let pack = &b.resource::<BackpackStorageRegistry>().packs[&gear.backpack_uid];
        assert_eq!(pack.slots[3].as_ref(), Some(&item));
        assert_eq!(pack.slots.iter().flatten().count(), 1);
    }
}
