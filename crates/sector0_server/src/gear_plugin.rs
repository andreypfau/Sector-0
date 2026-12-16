use std::collections::{HashMap, HashSet};

use bevy_app::{App, FixedUpdate, Plugin};
use bevy_ecs::component::Component;
use bevy_ecs::entity::Entity;
use bevy_ecs::message::{MessageReader, MessageWriter};
use bevy_ecs::prelude::{
    Commands, IntoScheduleConfigs, Local, Query, Res, ResMut, Resource, With, Without,
};
use bevy_ecs::system::SystemParam;
use bevy_math::DVec3;
use mcrs_minecraft_engine_item::{RequestSource, Slots};
use mcrs_minecraft_engine_player::player_network_id;
use mcrs_minecraft_engine_shared::GameProfile;
use mcrs_minecraft_engine_shared::OutboundPlayerPacket;
use mcrs_minecraft_engine_world::entity::physics::Transform;
use mcrs_minecraft_engine_world::entity::player::Player;
use mcrs_minecraft_engine_world::session::{Owner, PlayerSession};
use mcrs_minecraft_engine_world::tick::TickSet;
use mcrs_minecraft_game_mode::{GameMode, PlayerGameMode};
use mcrs_minecraft_item_component::{Count, CustomData, ItemTemplate, Kind};
use mcrs_minecraft_item_stack::ItemStack;
use mcrs_minecraft_item_table::ItemTable;
use mcrs_minecraft_nbt::compound::NbtCompound;
use mcrs_minecraft_nbt::tag::NbtTag;
use mcrs_minecraft_player_holders::PlayerHolders;
use mcrs_minecraft_vanilla_inventory::VanillaInventoryRequests;
use sector0_medical::{
    ArmorLoadout, ArmorZonePlate, GEAR_ID_BACKPACK_ASSAULT_SMALL, GEAR_ID_BACKPACK_RAID_LARGE,
    GEAR_ID_BACKPACK_TACTICAL_MED, GEAR_ID_HELMET_6B47, GEAR_ID_HELMET_OPSCORE_FAST,
    GEAR_ID_PLATE_CERAMIC_4, GEAR_ID_PLATE_STEEL_5, GEAR_ID_PLATE_UHMWPE_3, GEAR_ID_VEST_6B45,
    GEAR_ID_VEST_JPC_AVS, GearItemKind, LifeState, lookup_gear_spec,
};
use sector0_protocol::messages::{
    BackpackContentsSyncMsg, BackpackSlotEntry, ClientMessage, GEAR_ACTION_BACKPACK_MOVE,
    GEAR_ACTION_CANCEL, GEAR_ACTION_CLOSE_BACKPACK, GEAR_ACTION_EQUIP_BACKPACK,
    GEAR_ACTION_EQUIP_HELMET, GEAR_ACTION_EQUIP_VEST, GEAR_ACTION_NONE, GEAR_ACTION_OPEN_BACKPACK,
    GEAR_ACTION_REMOVE_BACK_PLATE, GEAR_ACTION_REMOVE_FRONT_PLATE, GEAR_ACTION_SWAP_BACK_PLATE,
    GEAR_ACTION_SWAP_FRONT_PLATE, GEAR_ACTION_TOGGLE_NVG, GEAR_ACTION_UNEQUIP_BACKPACK,
    GEAR_ACTION_UNEQUIP_HELMET, GEAR_ACTION_UNEQUIP_VEST, GEAR_FLAG_BACK_FLAP_OPEN,
    GEAR_FLAG_BACKPACK_OPEN, GEAR_FLAG_FRONT_FLAP_OPEN, GEAR_FLAG_NVG_ACTIVE, GearActionRequestMsg,
    MAX_BACKPACK_SLOTS, PlayerGearSyncMsg, ServerMessage,
};
pub use sector0_protocol::messages::{GEAR_FLAG_CREATIVE_CURSOR_ITEM, GEAR_PARAM_CURSOR_SLOT};

use crate::add_dimension_scoped_plugin;
use crate::equipment_items::{
    ARMOR_SLOTS, EquipmentRequestSource, HEAD_ARMOR_SLOT, ITEM_ID_FPV_GOGGLES,
    SECTOR0_ITEM_TAG_KEY, build_equipment_stack_for_table_with_count,
    build_equipment_stack_with_custom_nbt, canonical_equipment_id, equipment_display_name,
    find_available_equipment_slot, replace_any_slot_stack, replace_holder_slot_stack,
    replace_slot_stack, stack_equipment_id_from_custom_data,
};
use crate::medical_items::{
    build_medical_or_provision_stack_with_details, default_initial_charges, med_item_kind_from_id,
    provision_kind_from_id, read_blister_mask_from_custom_data,
    read_medical_charges_from_custom_data,
};
use crate::medical_plugin::{PlayerMedical, PlayerPostureState};
use crate::net_bridge::{Sector0ClientPacket, broadcast_sector0, send_sector0_to_player};
use crate::vehicle_plugin::VehicleOccupant;
use crate::weapon_items::{
    build_ammo_box_stack, build_attachment_stack, build_magazine_stack, build_weapon_stack,
    read_ammo_box_from_custom_data, read_attachment_from_custom_data,
    read_magazine_from_custom_data, read_weapon_from_custom_data,
};
use crate::weapon_plugin::{PlayerArmorLoadout, PlayerStanceServerState, WeaponServerRegistry};
use sector0_weapons::WeaponCatalog;

const FIXED_TICK_DT_S: f32 = 0.05;
const GEAR_BROADCAST_RANGE_M: f64 = 64.0;
const MAIN_INV_SLOTS: usize = 36;
const MAX_CACHED_PLAYER_GEAR_ENTRIES: usize = 2048;
const GEAR_REGISTRY_SWEEP_INTERVAL_TICKS: u32 = 600;

pub fn creative_gear_id_from_index(idx: u8) -> Option<&'static str> {
    match idx {
        0 => Some(GEAR_ID_HELMET_6B47),
        1 => Some(GEAR_ID_HELMET_OPSCORE_FAST),
        2 => Some(GEAR_ID_VEST_6B45),
        3 => Some(GEAR_ID_VEST_JPC_AVS),
        4 => Some(GEAR_ID_PLATE_UHMWPE_3),
        5 => Some(GEAR_ID_PLATE_CERAMIC_4),
        6 => Some(GEAR_ID_PLATE_STEEL_5),
        7 => Some(GEAR_ID_BACKPACK_ASSAULT_SMALL),
        8 => Some(GEAR_ID_BACKPACK_TACTICAL_MED),
        9 => Some(GEAR_ID_BACKPACK_RAID_LARGE),
        _ => None,
    }
}

pub const NBT_GEAR_DUR: &str = "s0_gear_dur";
pub const NBT_GEAR_MAX_DUR: &str = "s0_gear_max_dur";
pub const NBT_FRONT_PLATE_ID: &str = "s0_front_plate_id";
pub const NBT_FRONT_PLATE_DUR: &str = "s0_front_plate_dur";
pub const NBT_BACK_PLATE_ID: &str = "s0_back_plate_id";
pub const NBT_BACK_PLATE_DUR: &str = "s0_back_plate_dur";
pub const NBT_BACKPACK_UID: &str = "s0_backpack_uid";

/// Canonical Block 5 timed gear action durations (seconds).
pub fn gear_action_duration_s(action_kind: u8) -> f32 {
    match action_kind {
        GEAR_ACTION_EQUIP_HELMET => 0.65,
        GEAR_ACTION_UNEQUIP_HELMET => 0.55,
        GEAR_ACTION_EQUIP_VEST => 1.20,
        GEAR_ACTION_UNEQUIP_VEST => 1.00,
        GEAR_ACTION_SWAP_FRONT_PLATE | GEAR_ACTION_SWAP_BACK_PLATE => 2.20,
        GEAR_ACTION_REMOVE_FRONT_PLATE | GEAR_ACTION_REMOVE_BACK_PLATE => 1.35,
        GEAR_ACTION_OPEN_BACKPACK => 0.50,
        GEAR_ACTION_CLOSE_BACKPACK => 0.45,
        GEAR_ACTION_EQUIP_BACKPACK => 0.85,
        GEAR_ACTION_UNEQUIP_BACKPACK => 0.75,
        _ => 0.0,
    }
}

/// Anti-container recursion guard: backpacks can NEVER store other backpacks, shulker boxes, or bundles.
pub fn is_forbidden_nested_container(item_id: &str) -> bool {
    if let Some(spec) = lookup_gear_spec(item_id)
        && spec.kind == GearItemKind::Backpack
    {
        return true;
    }
    let lower = item_id.to_ascii_lowercase();
    lower.contains("backpack") || lower.contains("shulker") || lower.contains("bundle")
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct StoredBackpackItem {
    pub item_id: String,
    pub display_name: String,
    pub count: u16,
    pub durability: f32,
    pub max_durability: f32,
    pub mass_kg: f32,
    pub front_plate_id: String,
    pub front_plate_dur: f32,
    pub back_plate_id: String,
    pub back_plate_dur: f32,
    #[serde(skip)]
    pub saved_custom_data: Option<NbtCompound>,
}

#[derive(Debug, Clone, Default)]
pub struct BackpackStoredContents {
    pub backpack_id: String,
    pub capacity: u8,
    pub slots: Vec<Option<StoredBackpackItem>>,
}

impl BackpackStoredContents {
    pub fn new(backpack_id: &str, capacity: u8) -> Self {
        let cap = usize::from(capacity).min(MAX_BACKPACK_SLOTS);
        Self {
            backpack_id: backpack_id.to_owned(),
            capacity: cap as u8,
            slots: vec![None; cap],
        }
    }

    pub fn contents_mass_kg(&self) -> f32 {
        self.slots
            .iter()
            .flatten()
            .map(|s| s.mass_kg * f32::from(s.count.max(1)))
            .sum()
    }
}

/// Server-authoritative cold-storage backpack registry keyed by persistent `backpack_uid`
/// (preserved cleanly across `MedicalRespawnRequest`).
#[derive(Resource, Debug)]
pub struct BackpackStorageRegistry {
    next_uid: u64,
    pub packs: HashMap<u64, BackpackStoredContents>,
    /// Persisted worn gear per player UUID so armor/plates/backpack survive reconnects.
    pub player_gear_by_uuid: HashMap<u128, PlayerGearRuntime>,
    touch_seq: u64,
    player_gear_touch_seq: HashMap<u128, u64>,
}

impl Default for BackpackStorageRegistry {
    fn default() -> Self {
        // Offline players may still own IDs from an earlier process.
        Self {
            next_uid: rand::random::<u64>() & ((1_u64 << 60) - 1),
            packs: HashMap::new(),
            player_gear_by_uuid: HashMap::new(),
            touch_seq: 0,
            player_gear_touch_seq: HashMap::new(),
        }
    }
}

impl BackpackStorageRegistry {
    pub fn record_player_gear(&mut self, uuid: u128, gear: PlayerGearRuntime) {
        self.touch_seq = self.touch_seq.wrapping_add(1);
        self.player_gear_touch_seq.insert(uuid, self.touch_seq);
        self.player_gear_by_uuid.insert(uuid, gear);
    }

    /// Evicts oldest offline player gear cache entries past `MAX_CACHED_PLAYER_GEAR_ENTRIES`
    /// and sweeps orphaned empty backpacks without breaking reconnect persistence.
    pub fn prune_stale(
        &mut self,
        online_uuids: &HashSet<u128>,
        referenced_pack_uids: &HashSet<u64>,
    ) {
        let mut evicted_pack_uids: Vec<u64> = Vec::new();
        if self.player_gear_by_uuid.len() > MAX_CACHED_PLAYER_GEAR_ENTRIES {
            let excess = self.player_gear_by_uuid.len() - MAX_CACHED_PLAYER_GEAR_ENTRIES;
            let mut offline: Vec<(u64, u128)> = self
                .player_gear_by_uuid
                .keys()
                .copied()
                .filter(|uuid| !online_uuids.contains(uuid))
                .map(|uuid| {
                    (
                        self.player_gear_touch_seq.get(&uuid).copied().unwrap_or(0),
                        uuid,
                    )
                })
                .collect();
            offline.sort_unstable_by_key(|&(seq, _)| seq);
            for (_, uuid) in offline.into_iter().take(excess) {
                if let Some(removed) = self.player_gear_by_uuid.remove(&uuid)
                    && removed.backpack_uid != 0
                {
                    evicted_pack_uids.push(removed.backpack_uid);
                }
                self.player_gear_touch_seq.remove(&uuid);
            }
        }
        self.player_gear_touch_seq
            .retain(|uuid, _| self.player_gear_by_uuid.contains_key(uuid));

        let mut keep_uids: HashSet<u64> = referenced_pack_uids.clone();
        for gear in self.player_gear_by_uuid.values() {
            if gear.backpack_uid != 0 {
                keep_uids.insert(gear.backpack_uid);
            }
        }
        for uid in evicted_pack_uids {
            if !keep_uids.contains(&uid) {
                self.packs.remove(&uid);
            }
        }
        self.packs.retain(|uid, pack| {
            keep_uids.contains(uid) || pack.slots.iter().any(Option::is_some)
        });
    }

    pub fn alloc_or_get(&mut self, uid: u64, backpack_id: &str, capacity: u8) -> u64 {
        let id = if uid == 0 {
            self.next_uid = self.next_uid.wrapping_add(1).max(1);
            self.next_uid
        } else {
            self.next_uid = self.next_uid.max(uid);
            uid
        };
        self.packs
            .entry(id)
            .or_insert_with(|| BackpackStoredContents::new(backpack_id, capacity));
        id
    }

    pub fn try_store_item(
        &mut self,
        uid: u64,
        slot_index: usize,
        item: StoredBackpackItem,
    ) -> Result<(), &'static str> {
        if is_forbidden_nested_container(&item.item_id) {
            return Err("nested container forbidden");
        }
        let Some(pack) = self.packs.get_mut(&uid) else {
            return Err("unknown backpack");
        };
        if slot_index >= pack.slots.len() {
            return Err("slot out of bounds");
        }
        if pack.slots[slot_index].is_some() {
            return Err("slot occupied");
        }
        pack.slots[slot_index] = Some(item);
        Ok(())
    }

    pub fn take_item(&mut self, uid: u64, slot_index: usize) -> Option<StoredBackpackItem> {
        let pack = self.packs.get_mut(&uid)?;
        if slot_index >= pack.slots.len() {
            return None;
        }
        pack.slots[slot_index].take()
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimedGearAction {
    pub kind: u8,
    pub param_a: u8,
    pub param_b: u8,
    pub flags: u8,
    pub elapsed_s: f32,
    pub duration_s: f32,
}

/// Server-authoritative wearable armor, insertable front/back plates, backpack slot, NVG & timed gear action state.
#[derive(Component, Debug, Clone, Default)]
pub struct PlayerGearRuntime {
    pub helmet_id: String,
    pub helmet_dur: f32,
    pub helmet_max_dur: f32,
    pub vest_id: String,
    pub vest_dur: f32,
    pub vest_max_dur: f32,
    pub front_plate_id: String,
    pub front_plate_dur: f32,
    pub front_plate_max_dur: f32,
    pub back_plate_id: String,
    pub back_plate_dur: f32,
    pub back_plate_max_dur: f32,
    pub backpack_id: String,
    pub backpack_uid: u64,
    pub nvg_active: bool,
    pub backpack_open: bool,
    pub active_action: Option<TimedGearAction>,
    pub last_sync: Option<PlayerGearSyncMsg>,
    pub total_gear_kg: f32,
    pub cached_inv_mass_kg: f32,
    pub inv_mass_scanned: bool,
}

impl PlayerGearRuntime {
    pub fn has_nvg_capable_helmet(&self) -> bool {
        lookup_gear_spec(&self.helmet_id).is_some_and(|s| s.nvg_mount)
    }

    pub fn build_armor_loadout(&self) -> ArmorLoadout {
        ArmorLoadout {
            helmet: ArmorZonePlate::from_gear_id(&self.helmet_id, Some(self.helmet_dur)),
            soft_aramid: ArmorZonePlate::from_gear_id(&self.vest_id, Some(self.vest_dur)),
            front_plate: ArmorZonePlate::from_gear_id(
                &self.front_plate_id,
                Some(self.front_plate_dur),
            ),
            back_plate: ArmorZonePlate::from_gear_id(
                &self.back_plate_id,
                Some(self.back_plate_dur),
            ),
        }
    }

    /// Reconciles post-hit armor durability deltas from `PlayerArmorLoadout` back into `PlayerGearRuntime`.
    /// Returns `true` if any durability changed.
    pub fn sync_durability_from_armor(&mut self, armor: &ArmorLoadout) -> bool {
        let mut changed = false;
        if let Some(p) = armor.helmet
            && (p.durability - self.helmet_dur).abs() > 0.01
        {
            self.helmet_dur = p.durability.max(0.0);
            changed = true;
        }
        if let Some(p) = armor.soft_aramid
            && (p.durability - self.vest_dur).abs() > 0.01
        {
            self.vest_dur = p.durability.max(0.0);
            changed = true;
        }
        if let Some(p) = armor.front_plate
            && (p.durability - self.front_plate_dur).abs() > 0.01
        {
            self.front_plate_dur = p.durability.max(0.0);
            changed = true;
        }
        if let Some(p) = armor.back_plate
            && (p.durability - self.back_plate_dur).abs() > 0.01
        {
            self.back_plate_dur = p.durability.max(0.0);
            changed = true;
        }
        changed
    }

    pub fn compute_worn_mass_kg(&self, registry: &BackpackStorageRegistry) -> f32 {
        let mut kg = 0.0f32;
        if let Some(s) = lookup_gear_spec(&self.helmet_id) {
            kg += s.mass_kg;
        }
        if let Some(s) = lookup_gear_spec(&self.vest_id) {
            kg += s.mass_kg;
        }
        if let Some(s) = lookup_gear_spec(&self.front_plate_id) {
            kg += s.mass_kg;
        }
        if let Some(s) = lookup_gear_spec(&self.back_plate_id) {
            kg += s.mass_kg;
        }
        if let Some(s) = lookup_gear_spec(&self.backpack_id) {
            kg += s.mass_kg;
            if let Some(pack) = registry.packs.get(&self.backpack_uid) {
                kg += pack.contents_mass_kg();
            }
        }
        kg
    }

    pub fn build_sync_msg(&self, entity_id: u32) -> PlayerGearSyncMsg {
        let mut flags = 0u8;
        if self.nvg_active {
            flags |= GEAR_FLAG_NVG_ACTIVE;
        }
        if self.backpack_open {
            flags |= GEAR_FLAG_BACKPACK_OPEN;
        }
        if let Some(act) = self.active_action {
            if matches!(
                act.kind,
                GEAR_ACTION_SWAP_FRONT_PLATE | GEAR_ACTION_REMOVE_FRONT_PLATE
            ) {
                flags |= GEAR_FLAG_FRONT_FLAP_OPEN;
            }
            if matches!(
                act.kind,
                GEAR_ACTION_SWAP_BACK_PLATE | GEAR_ACTION_REMOVE_BACK_PLATE
            ) {
                flags |= GEAR_FLAG_BACK_FLAP_OPEN;
            }
        }
        let (act_kind, act_prog_q) = match self.active_action {
            Some(act) if act.duration_s > 0.0 => (
                act.kind,
                ((act.elapsed_s / act.duration_s).clamp(0.0, 1.0) * 255.0).round() as u8,
            ),
            _ => (GEAR_ACTION_NONE, 0),
        };
        PlayerGearSyncMsg {
            entity_id,
            helmet_id: self.helmet_id.clone(),
            helmet_dur_q: quantize_dur(self.helmet_dur, self.helmet_max_dur),
            vest_id: self.vest_id.clone(),
            vest_dur_q: quantize_dur(self.vest_dur, self.vest_max_dur),
            front_plate_id: self.front_plate_id.clone(),
            front_plate_dur_q: quantize_dur(self.front_plate_dur, self.front_plate_max_dur),
            back_plate_id: self.back_plate_id.clone(),
            back_plate_dur_q: quantize_dur(self.back_plate_dur, self.back_plate_max_dur),
            backpack_id: self.backpack_id.clone(),
            gear_flags: flags,
            active_action_kind: act_kind,
            active_action_progress_q: act_prog_q,
            total_gear_kg_q: (self.total_gear_kg.clamp(0.0, 650.0) * 100.0).round() as u16,
        }
    }
}

fn quantize_dur(cur: f32, max: f32) -> u8 {
    if max <= 0.0 || !cur.is_finite() {
        return 0;
    }
    ((cur / max).clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Builds a Block 5 gear item stack with full durability/plate/backpack metadata in `CustomData`.
pub fn build_gear_stack_for_table(
    item_id: &str,
    durability_override: Option<f32>,
    front_plate: Option<(&str, f32)>,
    back_plate: Option<(&str, f32)>,
    backpack_uid: u64,
    table: &ItemTable,
) -> Option<mcrs_minecraft_item_stack::ItemStack> {
    let spec = lookup_gear_spec(item_id)?;
    let dur = durability_override
        .unwrap_or(spec.max_durability)
        .clamp(0.0, spec.max_durability);
    let mut nbt = NbtCompound::new();
    nbt.put_float(NBT_GEAR_DUR, dur);
    nbt.put_float(NBT_GEAR_MAX_DUR, spec.max_durability);
    if spec.kind == GearItemKind::Vest {
        let (fp_id, fp_dur) = front_plate.unwrap_or_else(|| {
            if let Some(ps) = lookup_gear_spec(spec.default_plate_id) {
                (ps.id, ps.max_durability)
            } else {
                ("", 0.0)
            }
        });
        let (bp_id, bp_dur) = back_plate.unwrap_or_else(|| {
            if let Some(ps) = lookup_gear_spec(spec.default_plate_id) {
                (ps.id, ps.max_durability)
            } else {
                ("", 0.0)
            }
        });
        nbt.put_string(NBT_FRONT_PLATE_ID, fp_id.to_owned());
        nbt.put_float(NBT_FRONT_PLATE_DUR, fp_dur);
        nbt.put_string(NBT_BACK_PLATE_ID, bp_id.to_owned());
        nbt.put_float(NBT_BACK_PLATE_DUR, bp_dur);
    }
    if spec.kind == GearItemKind::Backpack && backpack_uid > 0 {
        nbt.put_long(NBT_BACKPACK_UID, backpack_uid as i64);
    }
    Some(build_equipment_stack_with_custom_nbt(
        item_id, 1, nbt, table,
    ))
}

fn read_nbt_f32(cd: &CustomData, key: &str, default_val: f32) -> f32 {
    let val = match cd.0.get(key) {
        Some(NbtTag::Float(v)) => Some(*v),
        Some(NbtTag::Double(v)) => Some(*v as f32),
        _ => None,
    };
    val.filter(|v| v.is_finite()).unwrap_or(default_val)
}

fn read_nbt_str(cd: &CustomData, key: &str) -> String {
    cd.0.get_string(key).unwrap_or("").to_owned()
}

fn read_nbt_u64(cd: &CustomData, key: &str) -> u64 {
    cd.0.get_long(key).map_or(0, |v| v.max(0) as u64)
}

fn estimate_item_mass_kg(item_id: &str) -> f32 {
    if let Some(spec) = lookup_gear_spec(item_id) {
        return spec.mass_kg;
    }
    if item_id.starts_with("mag_") {
        return 0.45;
    }
    if item_id.starts_with("ammo_box_") {
        return 0.85;
    }
    if item_id.contains("grenade") {
        return 0.42;
    }
    if item_id.starts_with("ak12") || item_id.starts_with("m4a1") {
        return 3.65;
    }
    0.35
}

fn estimate_inventory_gear_mass_kg(
    slots: &Slots,
    custom_data: &Query<&CustomData>,
    counts: &Query<&Count>,
) -> f32 {
    let mut kg = 0.0f32;
    for idx in 0..MAIN_INV_SLOTS.min(slots.len()) {
        let Some(ent) = slots.get(idx) else {
            continue;
        };
        let Ok(cd) = custom_data.get(ent) else {
            continue;
        };
        let Some(raw_id) = cd.0.get_string(SECTOR0_ITEM_TAG_KEY) else {
            continue;
        };
        let cnt = counts.get(ent).map_or(1, |c| c.get().max(1));
        if let Some(spec) = lookup_gear_spec(raw_id) {
            kg += spec.mass_kg * f32::from(cnt);
            if spec.kind == GearItemKind::Vest {
                let fp = read_nbt_str(cd, NBT_FRONT_PLATE_ID);
                let bp = read_nbt_str(cd, NBT_BACK_PLATE_ID);
                if let Some(s) = lookup_gear_spec(&fp) {
                    kg += s.mass_kg;
                }
                if let Some(s) = lookup_gear_spec(&bp) {
                    kg += s.mass_kg;
                }
            }
        } else if raw_id.starts_with("mag_")
            || raw_id.starts_with("ammo_box_")
            || raw_id.contains("grenade")
        {
            kg += estimate_item_mass_kg(raw_id) * f32::from(cnt);
        }
    }
    kg
}

/// Grants a full Block 5 tactical kit (2 helmets, 2 plate carriers, spare plates, 3 backpacks) via `/s0 give_gear`.
#[allow(clippy::too_many_arguments)]
pub fn give_tactical_gear_loadout(
    player: Entity,
    slots: &Slots,
    game_mode: Option<&PlayerGameMode>,
    table: Option<&ItemTable>,
    vanilla_requests_present: bool,
    fallback_source: Option<RequestSource>,
    commands: &mut Commands,
) -> usize {
    let Some(table) = table else {
        return 0;
    };
    let kit = [
        GEAR_ID_HELMET_6B47,
        GEAR_ID_VEST_6B45,
        GEAR_ID_PLATE_STEEL_5,
        GEAR_ID_BACKPACK_TACTICAL_MED,
        GEAR_ID_HELMET_OPSCORE_FAST,
        GEAR_ID_VEST_JPC_AVS,
        GEAR_ID_PLATE_CERAMIC_4,
        GEAR_ID_PLATE_UHMWPE_3,
        GEAR_ID_BACKPACK_ASSAULT_SMALL,
        GEAR_ID_BACKPACK_RAID_LARGE,
    ];
    let mut occupied: [bool; MAIN_INV_SLOTS] = [false; MAIN_INV_SLOTS];
    for (idx, occ) in occupied.iter_mut().enumerate() {
        *occ = slots.get(idx).is_some();
    }
    let mut granted = 0usize;
    for id in kit {
        let Some(slot_u16) = find_available_equipment_slot(None, |i| {
            occupied.get(usize::from(i)).copied().unwrap_or(true)
        }) else {
            break;
        };
        let Some(stack) = build_gear_stack_for_table(id, None, None, None, 0, table) else {
            continue;
        };
        if replace_slot_stack(
            player,
            slot_u16,
            Some((stack, 1)),
            game_mode,
            true,
            vanilla_requests_present,
            fallback_source,
            commands,
        ) {
            if let Some(occ) = occupied.get_mut(usize::from(slot_u16)) {
                *occ = true;
            }
            granted += 1;
        }
    }
    granted
}

#[derive(SystemParam)]
struct GearInventoryAccess<'w, 's> {
    custom_data: Query<'w, 's, &'static CustomData>,
    counts: Query<'w, 's, &'static Count>,
    kinds: Query<'w, 's, &'static Kind>,
    holder_slots: Query<'w, 's, &'static Slots, Without<Player>>,
    table: Option<Res<'w, ItemTable>>,
    vanilla_requests: Option<Res<'w, VanillaInventoryRequests>>,
    fallback_source: Option<Res<'w, EquipmentRequestSource>>,
    weapon_registry: Option<Res<'w, WeaponServerRegistry>>,
}

fn can_reconstruct_backpack_item(
    item_id: &str,
    cd: &CustomData,
    catalog: Option<&WeaponCatalog>,
) -> bool {
    if lookup_gear_spec(item_id).is_some()
        || canonical_equipment_id(item_id).is_some()
        || med_item_kind_from_id(item_id).is_some()
        || provision_kind_from_id(item_id).is_some()
    {
        return true;
    }
    if let Some(cat) = catalog {
        return read_weapon_from_custom_data(cd, cat).is_some()
            || read_magazine_from_custom_data(cd, cat).is_some()
            || read_ammo_box_from_custom_data(cd, cat).is_some()
            || read_attachment_from_custom_data(cd, cat).is_some();
    }
    false
}

fn reconstruct_stored_backpack_stack(
    taken: &StoredBackpackItem,
    catalog: Option<&WeaponCatalog>,
    table: &ItemTable,
) -> Option<ItemStack> {
    if lookup_gear_spec(&taken.item_id).is_some() {
        if let Some(nbt) = &taken.saved_custom_data {
            return Some(build_equipment_stack_with_custom_nbt(
                &taken.item_id,
                1,
                nbt.clone(),
                table,
            ));
        }
        return build_gear_stack_for_table(
            &taken.item_id,
            Some(taken.durability),
            Some((&taken.front_plate_id, taken.front_plate_dur)),
            Some((&taken.back_plate_id, taken.back_plate_dur)),
            0,
            table,
        );
    }
    if canonical_equipment_id(&taken.item_id).is_some() {
        let cnt = taken.count.clamp(1, 64) as u8;
        if let Some(nbt) = &taken.saved_custom_data {
            return Some(build_equipment_stack_with_custom_nbt(
                &taken.item_id,
                cnt,
                nbt.clone(),
                table,
            ));
        }
        return Some(build_equipment_stack_for_table_with_count(
            &taken.item_id,
            cnt,
            table,
        ));
    }
    if med_item_kind_from_id(&taken.item_id).is_some()
        || provision_kind_from_id(&taken.item_id).is_some()
    {
        let (charges, blister_mask) = if let Some(nbt) = &taken.saved_custom_data {
            let saved_cd = CustomData(nbt.clone());
            let ch = read_medical_charges_from_custom_data(&saved_cd).map_or_else(
                || default_initial_charges(&taken.item_id),
                |(_, cur, _)| cur,
            );
            let bm = read_blister_mask_from_custom_data(&saved_cd);
            (ch, bm)
        } else {
            (default_initial_charges(&taken.item_id), None)
        };
        return build_medical_or_provision_stack_with_details(
            &taken.item_id,
            charges,
            blister_mask,
            taken.count.clamp(1, 16) as u8,
            table,
        );
    }
    if let (Some(nbt), Some(cat)) = (&taken.saved_custom_data, catalog) {
        let saved_cd = CustomData(nbt.clone());
        if let Some((w_state, nonce)) = read_weapon_from_custom_data(&saved_cd, cat) {
            return build_weapon_stack(&w_state, nonce, table);
        }
        if let Some((mag, nonce)) = read_magazine_from_custom_data(&saved_cd, cat) {
            return build_magazine_stack(&mag, nonce, table);
        }
        if let Some((box_id, box_stack, nonce)) = read_ammo_box_from_custom_data(&saved_cd, cat) {
            return build_ammo_box_stack(box_id, box_stack, nonce, table);
        }
        if let Some((att_id, nonce)) = read_attachment_from_custom_data(&saved_cd, cat) {
            return build_attachment_stack(att_id, nonce, table);
        }
    }
    None
}

fn stored_item_total_mass_kg(item_id: &str, front_plate_id: &str, back_plate_id: &str) -> f32 {
    let mut mass = estimate_item_mass_kg(item_id);
    if lookup_gear_spec(item_id).is_some_and(|s| s.kind == GearItemKind::Vest) {
        if let Some(fp) = lookup_gear_spec(front_plate_id) {
            mass += fp.mass_kg;
        }
        if let Some(bp) = lookup_gear_spec(back_plate_id) {
            mass += bp.mass_kg;
        }
    }
    mass
}

type GearPlayerQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Owner,
        Option<&'static PlayerGameMode>,
        &'static Transform,
        &'static PlayerMedical,
        &'static PlayerPostureState,
        Option<&'static VehicleOccupant>,
        Option<&'static Slots>,
        Option<&'static PlayerHolders>,
        &'static mut PlayerArmorLoadout,
        &'static mut PlayerStanceServerState,
        &'static mut PlayerGearRuntime,
    ),
    With<Player>,
>;

#[allow(clippy::type_complexity)]
fn ensure_player_gear_components(
    mut commands: Commands,
    registry: Res<BackpackStorageRegistry>,
    players: Query<(Entity, Option<&GameProfile>), (With<Player>, Without<PlayerGearRuntime>)>,
) {
    for (entity, profile_opt) in &players {
        let mut restored = profile_opt
            .and_then(|p| registry.player_gear_by_uuid.get(&p.id.as_u128()).cloned())
            .unwrap_or_default();
        // Force fresh PlayerGearSync + BackpackContentsSync after reconnect.
        restored.last_sync = None;
        restored.active_action = None;
        restored.backpack_open = false;
        commands.entity(entity).insert(restored);
    }
}

fn build_backpack_contents_msg(
    gear: &PlayerGearRuntime,
    registry: &BackpackStorageRegistry,
) -> BackpackContentsSyncMsg {
    let cap = lookup_gear_spec(&gear.backpack_id).map_or(0, |s| s.backpack_slots);
    let Some(pack) = registry.packs.get(&gear.backpack_uid) else {
        return BackpackContentsSyncMsg {
            backpack_id: gear.backpack_id.clone(),
            capacity: cap,
            open: gear.backpack_open,
            total_weight_kg_q: 0,
            slots: Vec::new(),
        };
    };
    let mut entries = Vec::new();
    for (idx, item_opt) in pack.slots.iter().enumerate() {
        if let Some(item) = item_opt {
            entries.push(BackpackSlotEntry {
                slot_index: idx as u8,
                item_id: item.item_id.clone(),
                display_name: item.display_name.clone(),
                count: item.count,
                durability_q: quantize_dur(item.durability, item.max_durability),
            });
        }
    }
    BackpackContentsSyncMsg {
        backpack_id: gear.backpack_id.clone(),
        capacity: pack.capacity,
        open: gear.backpack_open,
        total_weight_kg_q: (pack.contents_mass_kg().clamp(0.0, 650.0) * 100.0).round() as u16,
        slots: entries,
    }
}

fn broadcast_gear_within_range(
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    origin: DVec3,
    peer_positions: &[(PlayerSession, DVec3)],
    msg: &ServerMessage,
) {
    let max_sq = GEAR_BROADCAST_RANGE_M * GEAR_BROADCAST_RANGE_M;
    let targets = peer_positions
        .iter()
        .filter(|(_, p)| (*p - origin).length_squared() <= max_sq)
        .map(|(s, _)| *s);
    broadcast_sector0(packets, targets, msg);
}

#[allow(clippy::too_many_arguments)]
fn handle_gear_action_packets(
    mut inbound: MessageReader<Sector0ClientPacket>,
    mut registry: ResMut<BackpackStorageRegistry>,
    inv: GearInventoryAccess<'_, '_>,
    mut players: GearPlayerQuery<'_, '_>,
    mut commands: Commands,
    mut packets: MessageWriter<OutboundPlayerPacket>,
) {
    let raw: Vec<(PlayerSession, GearActionRequestMsg)> = inbound
        .read()
        .filter_map(|pkt| match pkt.message {
            ClientMessage::GearActionRequest(req) => Some((pkt.session, req)),
            _ => None,
        })
        .collect();
    if raw.is_empty() {
        return;
    }

    let mut entity_by_session: HashMap<PlayerSession, Entity> = HashMap::new();
    let mut peer_positions: Vec<(PlayerSession, DVec3)> = Vec::new();
    for (ent, owner, _, tf, _, _, _, _, _, _, _, _) in &players {
        entity_by_session.insert(owner.0, ent);
        peer_positions.push((owner.0, tf.translation));
    }

    let table_opt = inv.table.as_deref();
    let vanilla_present = inv.vanilla_requests.is_some();
    let fallback_src = inv.fallback_source.as_deref().map(|r| r.0);
    // Guard against same-tick deferred Commands races (`replace_slot_stack` does not flush mid-tick).
    let mut touched_inv_slots: HashSet<(Entity, u16)> = HashSet::new();
    let mut touched_bp_slots: HashSet<(u64, u8)> = HashSet::new();

    for (session, req) in raw {
        let Some(&entity) = entity_by_session.get(&session) else {
            continue;
        };
        let Ok((
            _,
            owner,
            gm,
            tf,
            med,
            posture,
            occ,
            slots,
            holders,
            armor,
            mut stance,
            mut gear,
        )) = players.get_mut(entity)
        else {
            continue;
        };
        let able =
            med.0.life_state == LifeState::Alive && !posture.is_immobilized() && occ.is_none();
        if !able {
            continue;
        }
        let net_id = player_network_id(owner.0) as u32;
        let actor_pos = tf.translation;

        // Capture fresh combat wear from PlayerArmorLoadout before mutating or syncing gear.
        let _ = gear.sync_durability_from_armor(&armor.0);

        match req.action_kind {
            GEAR_ACTION_CANCEL => {
                gear.active_action = None;
            }
            GEAR_ACTION_TOGGLE_NVG => {
                let is_creative = matches!(gm, Some(PlayerGameMode(GameMode::Creative)));
                if gear.has_nvg_capable_helmet() || is_creative {
                    gear.nvg_active = match req.param_a {
                        1 => true,
                        2 => false,
                        _ => !gear.nvg_active,
                    };
                } else {
                    gear.nvg_active = false;
                }
            }
            GEAR_ACTION_BACKPACK_MOVE => {
                if gear.active_action.is_some()
                    || !gear.backpack_open
                    || gear.backpack_id.is_empty()
                    || gear.backpack_uid == 0
                {
                    continue;
                }
                let Some(slots_ref) = slots else {
                    continue;
                };
                let Some(table) = table_opt else {
                    continue;
                };
                let inv_slot = usize::from(req.param_a);
                let bp_slot = usize::from(req.param_b);
                if inv_slot >= MAIN_INV_SLOTS || bp_slot >= MAX_BACKPACK_SLOTS {
                    continue;
                }
                let inv_key = (entity, u16::from(req.param_a));
                let bp_key = (gear.backpack_uid, req.param_b);
                if touched_inv_slots.contains(&inv_key) || touched_bp_slots.contains(&bp_key) {
                    continue;
                }
                let catalog_opt = inv.weapon_registry.as_deref().map(|r| r.catalog());
                if req.flags == 0 {
                    // Inventory -> Backpack (lossless CustomData capture; reject non-reconstructable items!)
                    let Some(stack_ent) = slots_ref.get(inv_slot) else {
                        continue;
                    };
                    let Ok(cd) = inv.custom_data.get(stack_ent) else {
                        continue;
                    };
                    let Some(raw_id) = cd.0.get_string(SECTOR0_ITEM_TAG_KEY) else {
                        continue;
                    };
                    if is_forbidden_nested_container(raw_id)
                        || !can_reconstruct_backpack_item(raw_id, cd, catalog_opt)
                    {
                        continue;
                    }
                    let count = u16::from(inv.counts.get(stack_ent).map_or(1, |c| c.get().max(1)));
                    let spec_opt = lookup_gear_spec(raw_id);
                    let max_d = spec_opt.map_or(100.0, |s| s.max_durability);
                    let cur_d = read_nbt_f32(cd, NBT_GEAR_DUR, max_d);
                    let disp = spec_opt
                        .map(|s| s.display_name)
                        .unwrap_or_else(|| equipment_display_name(raw_id))
                        .to_owned();
                    let fp_id = read_nbt_str(cd, NBT_FRONT_PLATE_ID);
                    let bp_id = read_nbt_str(cd, NBT_BACK_PLATE_ID);
                    let stored = StoredBackpackItem {
                        item_id: raw_id.to_owned(),
                        display_name: disp,
                        count,
                        durability: cur_d,
                        max_durability: max_d,
                        mass_kg: stored_item_total_mass_kg(raw_id, &fp_id, &bp_id),
                        front_plate_id: fp_id,
                        front_plate_dur: read_nbt_f32(cd, NBT_FRONT_PLATE_DUR, 0.0),
                        back_plate_id: bp_id,
                        back_plate_dur: read_nbt_f32(cd, NBT_BACK_PLATE_DUR, 0.0),
                        saved_custom_data: Some(cd.0.clone()),
                    };
                    if registry
                        .try_store_item(gear.backpack_uid, bp_slot, stored)
                        .is_ok()
                    {
                        if replace_slot_stack(
                            entity,
                            inv_slot as u16,
                            None,
                            gm,
                            true,
                            vanilla_present,
                            fallback_src,
                            &mut commands,
                        ) {
                            touched_inv_slots.insert(inv_key);
                            touched_bp_slots.insert(bp_key);
                        } else {
                            let _ = registry.take_item(gear.backpack_uid, bp_slot);
                        }
                    }
                } else {
                    // Backpack -> Inventory (lossless NBT/charges/rounds reconstruction!)
                    if slots_ref.get(inv_slot).is_some() {
                        continue;
                    }
                    let Some(taken) = registry.take_item(gear.backpack_uid, bp_slot) else {
                        continue;
                    };
                    let stack_opt = reconstruct_stored_backpack_stack(&taken, catalog_opt, table);
                    let restored_ok = if let Some(stack) = stack_opt {
                        let cnt = stack.count().get();
                        replace_slot_stack(
                            entity,
                            inv_slot as u16,
                            Some((stack, cnt)),
                            gm,
                            true,
                            vanilla_present,
                            fallback_src,
                            &mut commands,
                        )
                    } else {
                        false
                    };
                    if restored_ok {
                        touched_inv_slots.insert(inv_key);
                        touched_bp_slots.insert(bp_key);
                    } else {
                        let _ = registry.try_store_item(gear.backpack_uid, bp_slot, taken);
                    }
                }
                send_sector0_to_player(
                    &mut packets,
                    owner.0,
                    &ServerMessage::BackpackContentsSync(build_backpack_contents_msg(
                        &gear, &registry,
                    )),
                );
            }
            kind => {
                if gear.active_action.is_some() {
                    continue;
                }
                let src_slot_key = match kind {
                    GEAR_ACTION_EQUIP_HELMET
                    | GEAR_ACTION_EQUIP_VEST
                    | GEAR_ACTION_SWAP_FRONT_PLATE
                    | GEAR_ACTION_SWAP_BACK_PLATE
                    | GEAR_ACTION_EQUIP_BACKPACK => Some(if req.param_a == GEAR_PARAM_CURSOR_SLOT {
                        (entity, u16::MAX)
                    } else {
                        (entity, u16::from(req.param_a))
                    }),
                    _ => None,
                };
                if let Some(key) = src_slot_key
                    && touched_inv_slots.contains(&key)
                {
                    continue;
                }
                let is_creative = matches!(gm, Some(PlayerGameMode(GameMode::Creative)));
                if !validate_gear_action_start(
                    &gear,
                    slots,
                    holders,
                    &inv.holder_slots,
                    &inv.custom_data,
                    is_creative,
                    kind,
                    req.param_a,
                    req.param_b,
                    req.flags,
                ) {
                    continue;
                }
                let dur_s = gear_action_duration_s(kind);
                if dur_s <= 0.0 {
                    continue;
                }
                gear.active_action = Some(TimedGearAction {
                    kind,
                    param_a: req.param_a,
                    param_b: req.param_b,
                    flags: req.flags,
                    elapsed_s: 0.0,
                    duration_s: dur_s,
                });
                if let Some(key) = src_slot_key {
                    touched_inv_slots.insert(key);
                }
            }
        }

        // Immediate sync on action start / NVG toggle / backpack move (do not clobber armor.0)
        let inv_mass = slots.map_or(0.0, |s| {
            estimate_inventory_gear_mass_kg(s, &inv.custom_data, &inv.counts)
        });
        gear.total_gear_kg = gear.compute_worn_mass_kg(&registry) + inv_mass;
        stance.external_gear_kg = gear.total_gear_kg;
        let sync = gear.build_sync_msg(net_id);
        gear.last_sync = Some(sync.clone());
        broadcast_gear_within_range(
            &mut packets,
            actor_pos,
            &peer_positions,
            &ServerMessage::PlayerGearSync(sync),
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn validate_gear_action_start(
    gear: &PlayerGearRuntime,
    slots: Option<&Slots>,
    holders: Option<&PlayerHolders>,
    holder_slots: &Query<&Slots, Without<Player>>,
    custom_data: &Query<&CustomData>,
    is_creative: bool,
    kind: u8,
    param_a: u8,
    param_b: u8,
    flags: u8,
) -> bool {
    let source_gear_kind = || -> Option<GearItemKind> {
        if param_a == GEAR_PARAM_CURSOR_SLOT {
            if let Some(h) = holders
                && let Ok(cs) = holder_slots.get(h.cursor)
                && let Some(ent) = cs.get(0)
                && let Ok(cd) = custom_data.get(ent)
                && let Some(id) = stack_equipment_id_from_custom_data(cd)
            {
                return lookup_gear_spec(id).map(|sp| sp.kind);
            }
            if flags == GEAR_FLAG_CREATIVE_CURSOR_ITEM {
                if !is_creative {
                    return None;
                }
                let id = creative_gear_id_from_index(param_b)?;
                return lookup_gear_spec(id).map(|sp| sp.kind);
            }
            return None;
        }
        if usize::from(param_a) >= MAIN_INV_SLOTS {
            return None;
        }
        let s = slots?;
        let ent = s.get(usize::from(param_a))?;
        let cd = custom_data.get(ent).ok()?;
        let id = stack_equipment_id_from_custom_data(cd)?;
        lookup_gear_spec(id).map(|sp| sp.kind)
    };
    match kind {
        GEAR_ACTION_EQUIP_HELMET => source_gear_kind() == Some(GearItemKind::Helmet),
        GEAR_ACTION_UNEQUIP_HELMET => !gear.helmet_id.is_empty(),
        GEAR_ACTION_EQUIP_VEST => source_gear_kind() == Some(GearItemKind::Vest),
        GEAR_ACTION_UNEQUIP_VEST => !gear.vest_id.is_empty(),
        GEAR_ACTION_SWAP_FRONT_PLATE | GEAR_ACTION_SWAP_BACK_PLATE => {
            !gear.vest_id.is_empty() && source_gear_kind() == Some(GearItemKind::Plate)
        }
        GEAR_ACTION_REMOVE_FRONT_PLATE => {
            !gear.vest_id.is_empty() && !gear.front_plate_id.is_empty()
        }
        GEAR_ACTION_REMOVE_BACK_PLATE => !gear.vest_id.is_empty() && !gear.back_plate_id.is_empty(),
        GEAR_ACTION_OPEN_BACKPACK => !gear.backpack_id.is_empty() && !gear.backpack_open,
        GEAR_ACTION_CLOSE_BACKPACK => !gear.backpack_id.is_empty() && gear.backpack_open,
        GEAR_ACTION_EQUIP_BACKPACK => source_gear_kind() == Some(GearItemKind::Backpack),
        GEAR_ACTION_UNEQUIP_BACKPACK => !gear.backpack_id.is_empty() && !gear.backpack_open,
        _ => false,
    }
}

enum ResolvedGearSource<'a> {
    SlotEntity {
        holder: Entity,
        slot_index: u16,
        item_id: &'a str,
        custom_data: &'a CustomData,
    },
    CreativeVirtual {
        item_id: &'static str,
    },
}

fn resolve_gear_source<'a>(
    entity: Entity,
    gm: Option<&PlayerGameMode>,
    slots: Option<&Slots>,
    holders: Option<&PlayerHolders>,
    holder_slots: &Query<&Slots, Without<Player>>,
    custom_data: &'a Query<&CustomData>,
    action: TimedGearAction,
) -> Option<ResolvedGearSource<'a>> {
    if action.param_a == GEAR_PARAM_CURSOR_SLOT {
        // Always inspect server PlayerHolders.cursor FIRST (even in Creative) so real backpack_uid,
        // custom durability, and pre-installed plates are preserved whenever cursor is synced!
        if let Some(h) = holders
            && let Ok(cs) = holder_slots.get(h.cursor)
            && let Some(ent) = cs.get(0)
            && let Ok(cd) = custom_data.get(ent)
            && let Some(id) = stack_equipment_id_from_custom_data(cd)
        {
            return Some(ResolvedGearSource::SlotEntity {
                holder: h.cursor,
                slot_index: 0,
                item_id: id,
                custom_data: cd,
            });
        }
        if action.flags == GEAR_FLAG_CREATIVE_CURSOR_ITEM {
            if !matches!(gm, Some(PlayerGameMode(GameMode::Creative))) {
                return None;
            }
            let id = creative_gear_id_from_index(action.param_b)?;
            return Some(ResolvedGearSource::CreativeVirtual { item_id: id });
        }
        return None;
    }
    let s = slots?;
    let slot_idx = usize::from(action.param_a);
    if slot_idx >= MAIN_INV_SLOTS {
        return None;
    }
    let ent = s.get(slot_idx)?;
    let cd = custom_data.get(ent).ok()?;
    let id = stack_equipment_id_from_custom_data(cd)?;
    Some(ResolvedGearSource::SlotEntity {
        holder: entity,
        slot_index: action.param_a.into(),
        item_id: id,
        custom_data: cd,
    })
}

#[allow(clippy::too_many_arguments)]
fn commit_gear_action(
    entity: Entity,
    gm: Option<&PlayerGameMode>,
    slots: Option<&Slots>,
    holders: Option<&PlayerHolders>,
    inv: &GearInventoryAccess<'_, '_>,
    registry: &mut BackpackStorageRegistry,
    gear: &mut PlayerGearRuntime,
    action: TimedGearAction,
    commands: &mut Commands,
) -> bool {
    let Some(table) = inv.table.as_deref() else {
        return false;
    };
    let vanilla_present = inv.vanilla_requests.is_some();
    let fallback_src = inv.fallback_source.as_deref().map(|r| r.0);
    let is_creative = matches!(gm, Some(PlayerGameMode(GameMode::Creative)));

    let find_free = |ignore_slot: Option<usize>| -> Option<u16> {
        let s = slots?;
        (0..MAIN_INV_SLOTS)
            .find(|&idx| ignore_slot == Some(idx) || s.get(idx).is_none())
            .map(|i| i as u16)
    };

    match action.kind {
        GEAR_ACTION_EQUIP_HELMET => {
            let Some(src) = resolve_gear_source(
                entity,
                gm,
                slots,
                holders,
                &inv.holder_slots,
                &inv.custom_data,
                action,
            ) else {
                return false;
            };
            let (new_id, new_dur, holder_swap) = match src {
                ResolvedGearSource::SlotEntity {
                    holder,
                    slot_index,
                    item_id,
                    custom_data,
                } => {
                    let Some(spec) =
                        lookup_gear_spec(item_id).filter(|sp| sp.kind == GearItemKind::Helmet)
                    else {
                        return false;
                    };
                    let dur = read_nbt_f32(custom_data, NBT_GEAR_DUR, spec.max_durability)
                        .clamp(0.0, spec.max_durability);
                    (item_id.to_owned(), dur, Some((holder, slot_index, spec)))
                }
                ResolvedGearSource::CreativeVirtual { item_id } => {
                    let Some(spec) =
                        lookup_gear_spec(item_id).filter(|sp| sp.kind == GearItemKind::Helmet)
                    else {
                        return false;
                    };
                    (item_id.to_owned(), spec.max_durability, None)
                }
            };
            let Some(spec) = lookup_gear_spec(&new_id) else {
                return false;
            };

            // Pre-check fpv_goggles mutual exclusion BEFORE mutating any slots (supports full-inv swap!).
            let worn_goggles_nbt = slots
                .and_then(|s| s.get(HEAD_ARMOR_SLOT))
                .and_then(|head_ent| inv.custom_data.get(head_ent).ok())
                .filter(|hcd| stack_equipment_id_from_custom_data(hcd) == Some(ITEM_ID_FPV_GOGGLES))
                .map(|hcd| hcd.0.clone());
            // Only treat vacated main-inv slot as free if no old worn helmet is swapping back into it.
            let vacated_main_slot = if gear.helmet_id.is_empty() {
                holder_swap.and_then(|(holder, idx, _)| {
                    (holder == entity && usize::from(idx) < MAIN_INV_SLOTS)
                        .then_some(usize::from(idx))
                })
            } else {
                None
            };
            let goggles_dst = if worn_goggles_nbt.is_some() {
                let dst = find_free(vacated_main_slot);
                if dst.is_none() && !is_creative {
                    return false;
                }
                dst
            } else {
                None
            };

            // Swap old worn helmet back into vacated source slot/cursor FIRST so failure leaves zero partial mutations.
            if let Some((holder, slot_index, _)) = holder_swap {
                let replacement = if !gear.helmet_id.is_empty() {
                    build_gear_stack_for_table(
                        &gear.helmet_id,
                        Some(gear.helmet_dur),
                        None,
                        None,
                        0,
                        table,
                    )
                    .map(|st| (st, 1))
                } else {
                    None
                };
                if !replace_holder_slot_stack(
                    entity,
                    holder,
                    slot_index,
                    replacement,
                    gm,
                    true,
                    vanilla_present,
                    fallback_src,
                    commands,
                ) {
                    return false;
                }
            }
            if let Some(goggles_nbt) = worn_goggles_nbt {
                if let Some(dst) = goggles_dst {
                    let gog = build_equipment_stack_with_custom_nbt(
                        ITEM_ID_FPV_GOGGLES,
                        1,
                        goggles_nbt,
                        table,
                    );
                    let _ = replace_slot_stack(
                        entity,
                        dst,
                        Some((gog, 1)),
                        gm,
                        true,
                        vanilla_present,
                        fallback_src,
                        commands,
                    );
                }
                let _ = replace_any_slot_stack(
                    entity,
                    HEAD_ARMOR_SLOT as u16,
                    None,
                    gm,
                    true,
                    vanilla_present,
                    fallback_src,
                    commands,
                );
            }
            gear.helmet_id = new_id;
            gear.helmet_dur = new_dur;
            gear.helmet_max_dur = spec.max_durability;
            if !spec.nvg_mount {
                gear.nvg_active = false;
            }
            true
        }
        GEAR_ACTION_UNEQUIP_HELMET => {
            if gear.helmet_id.is_empty() {
                return false;
            }
            let Some(dst) = find_free(None) else {
                return false;
            };
            let Some(stack) = build_gear_stack_for_table(
                &gear.helmet_id,
                Some(gear.helmet_dur),
                None,
                None,
                0,
                table,
            ) else {
                return false;
            };
            if replace_slot_stack(
                entity,
                dst,
                Some((stack, 1)),
                gm,
                true,
                vanilla_present,
                fallback_src,
                commands,
            ) {
                gear.helmet_id.clear();
                gear.helmet_dur = 0.0;
                gear.helmet_max_dur = 0.0;
                gear.nvg_active = false;
                true
            } else {
                false
            }
        }
        GEAR_ACTION_EQUIP_VEST => {
            let Some(src) = resolve_gear_source(
                entity,
                gm,
                slots,
                holders,
                &inv.holder_slots,
                &inv.custom_data,
                action,
            ) else {
                return false;
            };
            let (
                new_id,
                new_dur,
                fp_id,
                fp_dur,
                fp_max,
                bp_id,
                bp_dur,
                bp_max,
                spec_max,
                holder_swap,
            ) = match src {
                ResolvedGearSource::SlotEntity {
                    holder,
                    slot_index,
                    item_id,
                    custom_data: cd,
                } => {
                    let Some(spec) =
                        lookup_gear_spec(item_id).filter(|sp| sp.kind == GearItemKind::Vest)
                    else {
                        return false;
                    };
                    let new_dur = read_nbt_f32(cd, NBT_GEAR_DUR, spec.max_durability)
                        .clamp(0.0, spec.max_durability);
                    let fp_id = read_nbt_str(cd, NBT_FRONT_PLATE_ID);
                    let fp_id = if fp_id.is_empty() && cd.0.get(NBT_FRONT_PLATE_ID).is_none() {
                        spec.default_plate_id.to_owned()
                    } else {
                        fp_id
                    };
                    let fp_max = lookup_gear_spec(&fp_id).map_or(0.0, |p| p.max_durability);
                    let fp_dur = read_nbt_f32(cd, NBT_FRONT_PLATE_DUR, fp_max).clamp(0.0, fp_max);
                    let bp_id = read_nbt_str(cd, NBT_BACK_PLATE_ID);
                    let bp_id = if bp_id.is_empty() && cd.0.get(NBT_BACK_PLATE_ID).is_none() {
                        spec.default_plate_id.to_owned()
                    } else {
                        bp_id
                    };
                    let bp_max = lookup_gear_spec(&bp_id).map_or(0.0, |p| p.max_durability);
                    let bp_dur = read_nbt_f32(cd, NBT_BACK_PLATE_DUR, bp_max).clamp(0.0, bp_max);
                    (
                        item_id.to_owned(),
                        new_dur,
                        fp_id,
                        fp_dur,
                        fp_max,
                        bp_id,
                        bp_dur,
                        bp_max,
                        spec.max_durability,
                        Some((holder, slot_index)),
                    )
                }
                ResolvedGearSource::CreativeVirtual { item_id } => {
                    let Some(spec) =
                        lookup_gear_spec(item_id).filter(|sp| sp.kind == GearItemKind::Vest)
                    else {
                        return false;
                    };
                    let p_id = spec.default_plate_id.to_owned();
                    let p_max = lookup_gear_spec(&p_id).map_or(0.0, |p| p.max_durability);
                    (
                        item_id.to_owned(),
                        spec.max_durability,
                        p_id.clone(),
                        p_max,
                        p_max,
                        p_id,
                        p_max,
                        p_max,
                        spec.max_durability,
                        None,
                    )
                }
            };

            if let Some((holder, slot_index)) = holder_swap {
                let replacement = if !gear.vest_id.is_empty() {
                    build_gear_stack_for_table(
                        &gear.vest_id,
                        Some(gear.vest_dur),
                        Some((&gear.front_plate_id, gear.front_plate_dur)),
                        Some((&gear.back_plate_id, gear.back_plate_dur)),
                        0,
                        table,
                    )
                    .map(|st| (st, 1))
                } else {
                    None
                };
                if !replace_holder_slot_stack(
                    entity,
                    holder,
                    slot_index,
                    replacement,
                    gm,
                    true,
                    vanilla_present,
                    fallback_src,
                    commands,
                ) {
                    return false;
                }
            }
            gear.vest_id = new_id;
            gear.vest_dur = new_dur;
            gear.vest_max_dur = spec_max;
            gear.front_plate_id = fp_id;
            gear.front_plate_dur = fp_dur;
            gear.front_plate_max_dur = fp_max;
            gear.back_plate_id = bp_id;
            gear.back_plate_dur = bp_dur;
            gear.back_plate_max_dur = bp_max;
            true
        }
        GEAR_ACTION_UNEQUIP_VEST => {
            if gear.vest_id.is_empty() {
                return false;
            }
            let Some(dst) = find_free(None) else {
                return false;
            };
            let Some(stack) = build_gear_stack_for_table(
                &gear.vest_id,
                Some(gear.vest_dur),
                Some((&gear.front_plate_id, gear.front_plate_dur)),
                Some((&gear.back_plate_id, gear.back_plate_dur)),
                0,
                table,
            ) else {
                return false;
            };
            if replace_slot_stack(
                entity,
                dst,
                Some((stack, 1)),
                gm,
                true,
                vanilla_present,
                fallback_src,
                commands,
            ) {
                gear.vest_id.clear();
                gear.vest_dur = 0.0;
                gear.vest_max_dur = 0.0;
                gear.front_plate_id.clear();
                gear.front_plate_dur = 0.0;
                gear.front_plate_max_dur = 0.0;
                gear.back_plate_id.clear();
                gear.back_plate_dur = 0.0;
                gear.back_plate_max_dur = 0.0;
                true
            } else {
                false
            }
        }
        GEAR_ACTION_SWAP_FRONT_PLATE | GEAR_ACTION_SWAP_BACK_PLATE => {
            let is_front = action.kind == GEAR_ACTION_SWAP_FRONT_PLATE;
            let Some(src) = resolve_gear_source(
                entity,
                gm,
                slots,
                holders,
                &inv.holder_slots,
                &inv.custom_data,
                action,
            ) else {
                return false;
            };
            let (new_id, new_dur, max_dur, holder_swap) = match src {
                ResolvedGearSource::SlotEntity {
                    holder,
                    slot_index,
                    item_id,
                    custom_data: cd,
                } => {
                    let Some(spec) =
                        lookup_gear_spec(item_id).filter(|sp| sp.kind == GearItemKind::Plate)
                    else {
                        return false;
                    };
                    let dur = read_nbt_f32(cd, NBT_GEAR_DUR, spec.max_durability)
                        .clamp(0.0, spec.max_durability);
                    (
                        item_id.to_owned(),
                        dur,
                        spec.max_durability,
                        Some((holder, slot_index)),
                    )
                }
                ResolvedGearSource::CreativeVirtual { item_id } => {
                    let Some(spec) =
                        lookup_gear_spec(item_id).filter(|sp| sp.kind == GearItemKind::Plate)
                    else {
                        return false;
                    };
                    (
                        item_id.to_owned(),
                        spec.max_durability,
                        spec.max_durability,
                        None,
                    )
                }
            };

            let (old_id, old_dur) = if is_front {
                (gear.front_plate_id.clone(), gear.front_plate_dur)
            } else {
                (gear.back_plate_id.clone(), gear.back_plate_dur)
            };
            if let Some((holder, slot_index)) = holder_swap {
                let replacement = if !old_id.is_empty() {
                    build_gear_stack_for_table(&old_id, Some(old_dur), None, None, 0, table)
                        .map(|st| (st, 1))
                } else {
                    None
                };
                if !replace_holder_slot_stack(
                    entity,
                    holder,
                    slot_index,
                    replacement,
                    gm,
                    true,
                    vanilla_present,
                    fallback_src,
                    commands,
                ) {
                    return false;
                }
            }
            if is_front {
                gear.front_plate_id = new_id;
                gear.front_plate_dur = new_dur;
                gear.front_plate_max_dur = max_dur;
            } else {
                gear.back_plate_id = new_id;
                gear.back_plate_dur = new_dur;
                gear.back_plate_max_dur = max_dur;
            }
            true
        }
        GEAR_ACTION_REMOVE_FRONT_PLATE | GEAR_ACTION_REMOVE_BACK_PLATE => {
            let is_front = action.kind == GEAR_ACTION_REMOVE_FRONT_PLATE;
            let (old_id, old_dur) = if is_front {
                (gear.front_plate_id.clone(), gear.front_plate_dur)
            } else {
                (gear.back_plate_id.clone(), gear.back_plate_dur)
            };
            if old_id.is_empty() {
                return false;
            }
            let Some(dst) = find_free(None) else {
                return false;
            };
            let Some(stack) =
                build_gear_stack_for_table(&old_id, Some(old_dur), None, None, 0, table)
            else {
                return false;
            };
            if replace_slot_stack(
                entity,
                dst,
                Some((stack, 1)),
                gm,
                true,
                vanilla_present,
                fallback_src,
                commands,
            ) {
                if is_front {
                    gear.front_plate_id.clear();
                    gear.front_plate_dur = 0.0;
                    gear.front_plate_max_dur = 0.0;
                } else {
                    gear.back_plate_id.clear();
                    gear.back_plate_dur = 0.0;
                    gear.back_plate_max_dur = 0.0;
                }
                true
            } else {
                false
            }
        }
        GEAR_ACTION_EQUIP_BACKPACK => {
            let Some(src) = resolve_gear_source(
                entity,
                gm,
                slots,
                holders,
                &inv.holder_slots,
                &inv.custom_data,
                action,
            ) else {
                return false;
            };
            let (new_id, raw_uid, bp_slots, holder_swap) = match src {
                ResolvedGearSource::SlotEntity {
                    holder,
                    slot_index,
                    item_id,
                    custom_data: cd,
                } => {
                    let Some(spec) =
                        lookup_gear_spec(item_id).filter(|sp| sp.kind == GearItemKind::Backpack)
                    else {
                        return false;
                    };
                    (
                        item_id.to_owned(),
                        read_nbt_u64(cd, NBT_BACKPACK_UID),
                        spec.backpack_slots,
                        Some((holder, slot_index)),
                    )
                }
                ResolvedGearSource::CreativeVirtual { item_id } => {
                    let Some(spec) =
                        lookup_gear_spec(item_id).filter(|sp| sp.kind == GearItemKind::Backpack)
                    else {
                        return false;
                    };
                    (item_id.to_owned(), 0, spec.backpack_slots, None)
                }
            };
            let new_uid = registry.alloc_or_get(raw_uid, &new_id, bp_slots);
            if let Some((holder, slot_index)) = holder_swap {
                let replacement = if !gear.backpack_id.is_empty() {
                    build_gear_stack_for_table(
                        &gear.backpack_id,
                        None,
                        None,
                        None,
                        gear.backpack_uid,
                        table,
                    )
                    .map(|st| (st, 1))
                } else {
                    None
                };
                if !replace_holder_slot_stack(
                    entity,
                    holder,
                    slot_index,
                    replacement,
                    gm,
                    true,
                    vanilla_present,
                    fallback_src,
                    commands,
                ) {
                    return false;
                }
            }
            gear.backpack_id = new_id;
            gear.backpack_uid = new_uid;
            gear.backpack_open = false;
            true
        }
        GEAR_ACTION_UNEQUIP_BACKPACK => {
            if gear.backpack_id.is_empty() {
                return false;
            }
            let Some(dst) = find_free(None) else {
                return false;
            };
            let Some(stack) = build_gear_stack_for_table(
                &gear.backpack_id,
                None,
                None,
                None,
                gear.backpack_uid,
                table,
            ) else {
                return false;
            };
            if replace_slot_stack(
                entity,
                dst,
                Some((stack, 1)),
                gm,
                true,
                vanilla_present,
                fallback_src,
                commands,
            ) {
                gear.backpack_id.clear();
                gear.backpack_uid = 0;
                gear.backpack_open = false;
                true
            } else {
                false
            }
        }
        GEAR_ACTION_OPEN_BACKPACK => {
            if gear.backpack_id.is_empty() {
                return false;
            }
            gear.backpack_open = true;
            true
        }
        GEAR_ACTION_CLOSE_BACKPACK => {
            gear.backpack_open = false;
            true
        }
        _ => false,
    }
}

#[allow(clippy::too_many_arguments)]
fn tick_gear_runtime(
    mut registry: ResMut<BackpackStorageRegistry>,
    uuids: Query<&GameProfile>,
    inv: GearInventoryAccess<'_, '_>,
    mut players: GearPlayerQuery<'_, '_>,
    mut synced_pairs: Local<HashSet<(u32, u32)>>,
    mut tick_counter: Local<u32>,
    mut commands: Commands,
    mut packets: MessageWriter<OutboundPlayerPacket>,
) {
    *tick_counter = tick_counter.wrapping_add(1);
    let sweep_registry = tick_counter.is_multiple_of(GEAR_REGISTRY_SWEEP_INTERVAL_TICKS);
    if players.is_empty() {
        if !synced_pairs.is_empty() {
            synced_pairs.clear();
        }
        if sweep_registry {
            let empty_uuids = HashSet::new();
            let empty_packs = HashSet::new();
            registry.prune_stale(&empty_uuids, &empty_packs);
        }
        return;
    }
    let rescan_inv_mass = tick_counter.is_multiple_of(10);
    let mut peer_list: Vec<(u32, PlayerSession, DVec3)> = Vec::new();
    let mut peer_positions: Vec<(PlayerSession, DVec3)> = Vec::new();
    let mut online_ids: HashSet<u32> = HashSet::new();
    let mut pos_by_id: HashMap<u32, DVec3> = HashMap::new();
    let mut online_uuids: HashSet<u128> = HashSet::new();
    let mut referenced_pack_uids: HashSet<u64> = HashSet::new();
    for (ent, owner, _, tf, _, _, _, slots_opt, holders_opt, _, _, gear_ref) in &players {
        let pid = player_network_id(owner.0) as u32;
        online_ids.insert(pid);
        pos_by_id.insert(pid, tf.translation);
        peer_list.push((pid, owner.0, tf.translation));
        peer_positions.push((owner.0, tf.translation));
        if sweep_registry {
            if let Ok(profile) = uuids.get(ent) {
                online_uuids.insert(profile.id.as_u128());
            }
            if gear_ref.backpack_uid != 0 {
                referenced_pack_uids.insert(gear_ref.backpack_uid);
            }
            if let Some(s) = slots_opt {
                for i in 0..MAIN_INV_SLOTS.min(s.len()) {
                    if let Some(st) = s.get(i)
                        && let Ok(cd) = inv.custom_data.get(st)
                    {
                        let uid = read_nbt_u64(cd, NBT_BACKPACK_UID);
                        if uid != 0 {
                            referenced_pack_uids.insert(uid);
                        }
                    }
                }
            }
            if let Some(h) = holders_opt
                && let Ok(cs) = inv.holder_slots.get(h.cursor)
                && let Some(st) = cs.get(0)
                && let Ok(cd) = inv.custom_data.get(st)
            {
                let uid = read_nbt_u64(cd, NBT_BACKPACK_UID);
                if uid != 0 {
                    referenced_pack_uids.insert(uid);
                }
            }
        }
    }
    // Hysteresis eviction: drop pairs for disconnected players or peers that wandered beyond 72 m
    let evict_sq = (GEAR_BROADCAST_RANGE_M + 8.0) * (GEAR_BROADCAST_RANGE_M + 8.0);
    synced_pairs.retain(|&(viewer, subject)| {
        if !online_ids.contains(&viewer) || !online_ids.contains(&subject) {
            return false;
        }
        match (pos_by_id.get(&viewer), pos_by_id.get(&subject)) {
            (Some(&vp), Some(&sp)) => (vp - sp).length_squared() <= evict_sq,
            _ => false,
        }
    });
    let vanilla_present = inv.vanilla_requests.is_some();
    let fallback_src = inv.fallback_source.as_deref().map(|r| r.0);

    for (
        entity,
        owner,
        gm,
        tf,
        med,
        posture,
        occ,
        slots,
        holders,
        mut armor,
        mut stance,
        mut gear,
    ) in &mut players
    {
        let net_id = player_network_id(owner.0) as u32;
        let actor_pos = tf.translation;
        let able =
            med.0.life_state == LifeState::Alive && !posture.is_immobilized() && occ.is_none();

        // 1) Block unauthorized raw vanilla E-screen armor slot placement across all 4 slots (36..40).
        // Only fpv_goggles in HEAD_ARMOR_SLOT (39) when no ballistic helmet is worn is allowed.
        let mut evicted_any_armor = false;
        if let Some(s) = slots
            && let Some(table) = inv.table.as_deref()
        {
            let is_creative = matches!(gm, Some(PlayerGameMode(GameMode::Creative)));
            let mut claimed_free_slots: Vec<usize> = Vec::new();
            for armor_slot in ARMOR_SLOTS {
                let Some(st_ent) = s.get(armor_slot) else {
                    continue;
                };
                let s0_id = inv
                    .custom_data
                    .get(st_ent)
                    .ok()
                    .and_then(stack_equipment_id_from_custom_data);
                if armor_slot == HEAD_ARMOR_SLOT
                    && s0_id == Some(ITEM_ID_FPV_GOGGLES)
                    && gear.helmet_id.is_empty()
                {
                    continue;
                }
                let free_slot = (0..MAIN_INV_SLOTS)
                    .find(|&i| s.get(i).is_none() && !claimed_free_slots.contains(&i));
                if let Some(dst) = free_slot {
                    let restored = if let Some(id) = s0_id
                        && let Ok(cd) = inv.custom_data.get(st_ent)
                    {
                        Some((
                            build_equipment_stack_with_custom_nbt(id, 1, cd.0.clone(), table),
                            1u8,
                        ))
                    } else if let Ok(kind) = inv.kinds.get(st_ent)
                        && let Ok(count) = inv.counts.get(st_ent)
                    {
                        let cnt = count.get().clamp(1, 64);
                        Some((
                            ItemStack::normalize(ItemTemplate::new(*kind, *count), table),
                            cnt,
                        ))
                    } else {
                        None
                    };
                    if let Some(rep) = restored
                        && replace_slot_stack(
                            entity,
                            dst as u16,
                            Some(rep),
                            gm,
                            true,
                            vanilla_present,
                            fallback_src,
                            &mut commands,
                        )
                    {
                        claimed_free_slots.push(dst);
                        evicted_any_armor = true;
                        let _ = replace_any_slot_stack(
                            entity,
                            armor_slot as u16,
                            None,
                            gm,
                            true,
                            vanilla_present,
                            fallback_src,
                            &mut commands,
                        );
                    }
                } else if is_creative {
                    let _ = replace_any_slot_stack(
                        entity,
                        armor_slot as u16,
                        None,
                        gm,
                        true,
                        vanilla_present,
                        fallback_src,
                        &mut commands,
                    );
                }
            }
        }

        // 2) Cancel active timed gear action or close open backpack if player dies/downs/boards/rolls.
        if (!able || stance.is_rolling()) && (gear.active_action.is_some() || gear.backpack_open) {
            gear.active_action = None;
            if gear.backpack_open {
                gear.backpack_open = false;
                send_sector0_to_player(
                    &mut packets,
                    owner.0,
                    &ServerMessage::BackpackContentsSync(build_backpack_contents_msg(
                        &gear, &registry,
                    )),
                );
            }
        }

        // 3) Capture post-hit durability from PlayerArmorLoadout BEFORE committing any timed action
        // so outgoing armor returns to inventory with real wear and incoming pieces are never clobbered.
        let dur_changed = gear.sync_durability_from_armor(&armor.0);

        let mut send_bp_sync = false;
        if let Some(mut act) = gear.active_action {
            act.elapsed_s += FIXED_TICK_DT_S;
            if act.elapsed_s >= act.duration_s {
                gear.active_action = None;
                let committed = commit_gear_action(
                    entity,
                    gm,
                    slots,
                    holders,
                    &inv,
                    &mut registry,
                    &mut gear,
                    act,
                    &mut commands,
                );
                if committed
                    && matches!(
                        act.kind,
                        GEAR_ACTION_OPEN_BACKPACK
                            | GEAR_ACTION_CLOSE_BACKPACK
                            | GEAR_ACTION_EQUIP_BACKPACK
                            | GEAR_ACTION_UNEQUIP_BACKPACK
                    )
                {
                    send_bp_sync = true;
                }
            } else {
                gear.active_action = Some(act);
            }
        }

        // 4) Rebuild PlayerArmorLoadout from updated gear + encumbrance mass.
        let next_armor = gear.build_armor_loadout();
        if dur_changed || armor.0 != next_armor {
            armor.0 = next_armor;
        }
        if rescan_inv_mass
            || !gear.inv_mass_scanned
            || send_bp_sync
            || evicted_any_armor
            || gear.backpack_open
            || gear.active_action.is_some()
        {
            gear.cached_inv_mass_kg = slots.map_or(0.0, |s| {
                estimate_inventory_gear_mass_kg(s, &inv.custom_data, &inv.counts)
            });
            gear.inv_mass_scanned = true;
        }
        let next_total_kg = gear.compute_worn_mass_kg(&registry) + gear.cached_inv_mass_kg;
        gear.total_gear_kg = next_total_kg;
        if (stance.external_gear_kg - next_total_kg).abs() > 1e-3 {
            stance.external_gear_kg = next_total_kg;
        }

        // 5) Broadcast 0x3C PlayerGearSync on change, AND whenever any peer enters 64 m range (late-join or approach!).
        let sync = gear.build_sync_msg(net_id);
        let changed = gear.last_sync.as_ref() != Some(&sync);
        let max_sq = GEAR_BROADCAST_RANGE_M * GEAR_BROADCAST_RANGE_M;
        if changed {
            gear.last_sync = Some(sync.clone());
            if let Ok(profile) = uuids.get(entity) {
                registry.record_player_gear(profile.id.as_u128(), gear.clone());
            }
            broadcast_gear_within_range(
                &mut packets,
                actor_pos,
                &peer_positions,
                &ServerMessage::PlayerGearSync(sync),
            );
            for &(viewer_id, _, viewer_pos) in &peer_list {
                if (viewer_pos - actor_pos).length_squared() <= max_sq {
                    synced_pairs.insert((viewer_id, net_id));
                }
            }
        } else {
            let mut msg_opt: Option<ServerMessage> = None;
            for &(viewer_id, viewer_sess, viewer_pos) in &peer_list {
                if (viewer_pos - actor_pos).length_squared() <= max_sq
                    && synced_pairs.insert((viewer_id, net_id))
                {
                    let msg =
                        msg_opt.get_or_insert_with(|| ServerMessage::PlayerGearSync(sync.clone()));
                    send_sector0_to_player(&mut packets, viewer_sess, msg);
                }
            }
        }
        if send_bp_sync {
            send_sector0_to_player(
                &mut packets,
                owner.0,
                &ServerMessage::BackpackContentsSync(build_backpack_contents_msg(&gear, &registry)),
            );
        }
    }

    if sweep_registry {
        registry.prune_stale(&online_uuids, &referenced_pack_uids);
    }
}

/// Plugin registering server-authoritative Block 5 volumetric armor, plates, backpacks, encumbrance & NVG.
#[derive(Clone, Default)]
pub struct Sector0GearPlugin;

mod persistence;

impl Plugin for Sector0GearPlugin {
    fn build(&self, app: &mut App) {
        persistence::register(app);
        add_dimension_scoped_plugin(app, self.clone(), |dim_app| {
            dim_app.init_resource::<BackpackStorageRegistry>();
            dim_app.add_systems(
                FixedUpdate,
                (
                    ensure_player_gear_components,
                    handle_gear_action_packets,
                    tick_gear_runtime,
                )
                    .chain()
                    .in_set(TickSet::Simulate),
            );
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sector0_weapons::PlayerStaminaState;

    #[test]
    fn gear_action_durations_anti_nested_containers_and_encumbrance_wiring() {
        assert!((gear_action_duration_s(GEAR_ACTION_EQUIP_HELMET) - 0.65).abs() < 1e-4);
        assert!((gear_action_duration_s(GEAR_ACTION_UNEQUIP_HELMET) - 0.55).abs() < 1e-4);
        assert!((gear_action_duration_s(GEAR_ACTION_EQUIP_VEST) - 1.20).abs() < 1e-4);
        assert!((gear_action_duration_s(GEAR_ACTION_UNEQUIP_VEST) - 1.00).abs() < 1e-4);
        assert!((gear_action_duration_s(GEAR_ACTION_SWAP_FRONT_PLATE) - 2.20).abs() < 1e-4);
        assert!((gear_action_duration_s(GEAR_ACTION_OPEN_BACKPACK) - 0.50).abs() < 1e-4);
        assert!((gear_action_duration_s(GEAR_ACTION_CLOSE_BACKPACK) - 0.45).abs() < 1e-4);

        // Anti-container recursion guard
        assert!(is_forbidden_nested_container(
            GEAR_ID_BACKPACK_ASSAULT_SMALL
        ));
        assert!(is_forbidden_nested_container(GEAR_ID_BACKPACK_RAID_LARGE));
        assert!(is_forbidden_nested_container("minecraft:shulker_box"));
        assert!(is_forbidden_nested_container("minecraft:bundle"));
        assert!(!is_forbidden_nested_container(GEAR_ID_PLATE_STEEL_5));

        let mut reg = BackpackStorageRegistry::default();
        let uid = reg.alloc_or_get(0, GEAR_ID_BACKPACK_RAID_LARGE, 30);
        assert!(
            reg.try_store_item(
                uid,
                0,
                StoredBackpackItem {
                    item_id: GEAR_ID_BACKPACK_ASSAULT_SMALL.to_owned(),
                    display_name: "nested".to_owned(),
                    count: 1,
                    durability: 100.0,
                    max_durability: 100.0,
                    mass_kg: 1.0,
                    front_plate_id: String::new(),
                    front_plate_dur: 0.0,
                    back_plate_id: String::new(),
                    back_plate_dur: 0.0,
                    saved_custom_data: None,
                }
            )
            .is_err(),
            "nested backpacks must be hard-rejected"
        );
        assert!(
            reg.try_store_item(
                uid,
                0,
                StoredBackpackItem {
                    item_id: GEAR_ID_PLATE_STEEL_5.to_owned(),
                    display_name: "BR5".to_owned(),
                    count: 2,
                    durability: 80.0,
                    max_durability: 80.0,
                    mass_kg: 3.85,
                    front_plate_id: String::new(),
                    front_plate_dur: 0.0,
                    back_plate_id: String::new(),
                    back_plate_dur: 0.0,
                    saved_custom_data: None,
                }
            )
            .is_ok()
        );

        // alloc_or_get must advance next_uid when handed an explicit non-zero UID to prevent collisions
        let ext_uid = reg.alloc_or_get(42, GEAR_ID_BACKPACK_ASSAULT_SMALL, 12);
        assert_eq!(ext_uid, 42);
        let fresh_uid = reg.alloc_or_get(0, GEAR_ID_BACKPACK_ASSAULT_SMALL, 12);
        assert!(
            fresh_uid > 42,
            "fresh UID must never collide with existing explicit UID"
        );

        // Stored vest mass includes installed front/back plates
        let vest_with_plates_kg = stored_item_total_mass_kg(
            GEAR_ID_VEST_6B45,
            GEAR_ID_PLATE_STEEL_5,
            GEAR_ID_PLATE_CERAMIC_4,
        );
        assert!(
            (vest_with_plates_kg - (3.60 + 3.85 + 2.65)).abs() < 0.05,
            "stored vest mass must include plates, got {vest_with_plates_kg}"
        );

        // Lossless backpack store/withdraw eligibility: weapons/meds accepted, unknown items rejected,
        // and depleted medical charges (e.g. 1/3 IFAK) are preserved rather than refilled!
        let w_reg = WeaponServerRegistry::load_default();
        let catalog = w_reg.catalog();
        let mut ak_nbt = NbtCompound::new();
        ak_nbt.put_string(SECTOR0_ITEM_TAG_KEY, "ak12_2023".to_owned());
        assert!(can_reconstruct_backpack_item(
            "ak12_2023",
            &CustomData(ak_nbt),
            Some(catalog)
        ));
        let mut unk_nbt = NbtCompound::new();
        unk_nbt.put_string(SECTOR0_ITEM_TAG_KEY, "mystery_unreconstructable".to_owned());
        assert!(!can_reconstruct_backpack_item(
            "mystery_unreconstructable",
            &CustomData(unk_nbt),
            Some(catalog)
        ));
        let mut ifak_nbt = NbtCompound::new();
        ifak_nbt.put_string(SECTOR0_ITEM_TAG_KEY, "ifak_medkit".to_owned());
        ifak_nbt.put_int("sector0_med_charges", 1);
        ifak_nbt.put_int("sector0_med_max_charges", 3);
        let parsed_med = read_medical_charges_from_custom_data(&CustomData(ifak_nbt));
        assert_eq!(parsed_med, Some(("ifak_medkit", 1, 3)));

        // Heavy worn kit + stored plates pushes encumbrance into Band 2 (12..26 kg) and syncs cleanly
        let mut gear = PlayerGearRuntime {
            helmet_id: GEAR_ID_HELMET_6B47.to_owned(),
            helmet_dur: 45.0,
            helmet_max_dur: 45.0,
            vest_id: GEAR_ID_VEST_6B45.to_owned(),
            vest_dur: 55.0,
            vest_max_dur: 55.0,
            front_plate_id: GEAR_ID_PLATE_STEEL_5.to_owned(),
            front_plate_dur: 80.0,
            front_plate_max_dur: 80.0,
            back_plate_id: GEAR_ID_PLATE_STEEL_5.to_owned(),
            back_plate_dur: 80.0,
            back_plate_max_dur: 80.0,
            backpack_id: GEAR_ID_BACKPACK_RAID_LARGE.to_owned(),
            backpack_uid: uid,
            ..PlayerGearRuntime::default()
        };
        let worn_kg = gear.compute_worn_mass_kg(&reg);
        // 1.25 + 3.60 + 3.85 + 3.85 + 2.60 + 7.70 = 22.85 kg
        assert!(
            (worn_kg - 22.85).abs() < 0.05,
            "expected 22.85 kg, got {worn_kg}"
        );
        let mut stam = PlayerStaminaState::new();
        stam.total_gear_kg = worn_kg;
        assert!(stam.encumbrance().jump_height_mult < 0.96);
        assert!(stam.encumbrance().stamina_drain_mult > 1.15);

        // Durability loss in ArmorLoadout reconciles back into PlayerGearRuntime
        let mut loadout = gear.build_armor_loadout();
        loadout.front_plate.as_mut().unwrap().durability = 52.0;
        assert!(gear.sync_durability_from_armor(&loadout));
        assert!((gear.front_plate_dur - 52.0).abs() < 0.01);
        let msg = gear.build_sync_msg(7);
        assert_eq!(msg.entity_id, 7);
        assert_eq!(msg.helmet_id, GEAR_ID_HELMET_6B47);
        assert_eq!(msg.front_plate_id, GEAR_ID_PLATE_STEEL_5);
        assert!(msg.front_plate_dur_q < 170);
    }

    #[test]
    fn inventory_cursor_and_creative_gear_index_validation_is_sound() {
        use bevy_app::Update;
        use bevy_ecs::system::RunSystemOnce;
        use mcrs_minecraft_engine_item::{ItemAppExt, ItemPlugin};
        use mcrs_minecraft_engine_registries::test_item_table;

        // Canonical 0..9 creative gear index parity with Java InventoryTacticalGearOverlay
        assert_eq!(creative_gear_id_from_index(0), Some(GEAR_ID_HELMET_6B47));
        assert_eq!(creative_gear_id_from_index(2), Some(GEAR_ID_VEST_6B45));
        assert_eq!(creative_gear_id_from_index(6), Some(GEAR_ID_PLATE_STEEL_5));
        assert_eq!(
            creative_gear_id_from_index(9),
            Some(GEAR_ID_BACKPACK_RAID_LARGE)
        );
        assert_eq!(creative_gear_id_from_index(10), None);

        // Build minimal ItemPlugin App with PlayerHolders.cursor populated via replace_holder_slot_stack
        let mut app = App::new();
        app.add_plugins(ItemPlugin::default().in_schedule(Update));
        let source = app
            .allocate_request_source()
            .expect("allocate request source");
        app.insert_resource(EquipmentRequestSource(source));
        app.insert_resource(test_item_table());
        app.finish();
        app.cleanup();

        let cursor_ent = app.world_mut().spawn(Slots::new(1)).id();
        let craft_ent = app.world_mut().spawn(Slots::new(4)).id();
        let result_ent = app.world_mut().spawn(Slots::new(1)).id();
        let holders = PlayerHolders {
            cursor: cursor_ent,
            craft_grid: craft_ent,
            craft_result: result_ent,
        };
        let _ = app.world_mut().run_system_once(
            move |mut commands: Commands,
                  table: Res<ItemTable>,
                  eq_src: Res<EquipmentRequestSource>| {
                let stack =
                    build_equipment_stack_for_table_with_count(GEAR_ID_HELMET_6B47, 1, &table);
                replace_holder_slot_stack(
                    cursor_ent,
                    cursor_ent,
                    0,
                    Some((stack, 1)),
                    None,
                    true,
                    false,
                    Some(eq_src.0),
                    &mut commands,
                );
            },
        );
        app.update();

        let gear = PlayerGearRuntime::default();
        let _ = app.world_mut().run_system_once(
            move |holder_slots: Query<&Slots, Without<Player>>, custom_data: Query<&CustomData>| {
                // 1) Survival cursor equip (param_a = 255, flags = 0) validates helmet from PlayerHolders.cursor!
                assert!(validate_gear_action_start(
                    &gear,
                    None,
                    Some(&holders),
                    &holder_slots,
                    &custom_data,
                    false,
                    GEAR_ACTION_EQUIP_HELMET,
                    GEAR_PARAM_CURSOR_SLOT,
                    0,
                    0,
                ));
                // Wrong kind (trying to put helmet from cursor into vest slot) must reject!
                assert!(!validate_gear_action_start(
                    &gear,
                    None,
                    Some(&holders),
                    &holder_slots,
                    &custom_data,
                    false,
                    GEAR_ACTION_EQUIP_VEST,
                    GEAR_PARAM_CURSOR_SLOT,
                    0,
                    0,
                ));
                // 2) Creative virtual cursor (flags = 1) must reject in Survival, succeed in Creative!
                assert!(!validate_gear_action_start(
                    &gear,
                    None,
                    None,
                    &holder_slots,
                    &custom_data,
                    false,
                    GEAR_ACTION_EQUIP_VEST,
                    GEAR_PARAM_CURSOR_SLOT,
                    2,
                    GEAR_FLAG_CREATIVE_CURSOR_ITEM,
                ));
                assert!(validate_gear_action_start(
                    &gear,
                    None,
                    None,
                    &holder_slots,
                    &custom_data,
                    true,
                    GEAR_ACTION_EQUIP_VEST,
                    GEAR_PARAM_CURSOR_SLOT,
                    2,
                    GEAR_FLAG_CREATIVE_CURSOR_ITEM,
                ));
            },
        );
    }

    fn setup_gear_test_app(initial_gear: PlayerGearRuntime) -> (App, Entity, PlayerSession) {
        use bevy_app::Update;
        use mcrs_minecraft_engine_item::{ItemAppExt, ItemPlugin};
        use mcrs_minecraft_engine_registries::test_item_table;
        use mcrs_minecraft_engine_world::entity::physics::Rotation;

        let mut app = App::new();
        app.add_plugins(ItemPlugin::default().in_schedule(Update));
        let source = app
            .allocate_request_source()
            .expect("allocate request source");
        app.insert_resource(EquipmentRequestSource(source));
        app.insert_resource(test_item_table());
        app.init_resource::<BackpackStorageRegistry>();
        app.add_message::<Sector0ClientPacket>();
        app.add_message::<OutboundPlayerPacket>();
        app.finish();
        app.cleanup();

        let session = PlayerSession(42);
        let initial_armor = PlayerArmorLoadout(initial_gear.build_armor_loadout());
        let player = app
            .world_mut()
            .spawn((
                Player,
                Owner(session),
                PlayerGameMode(GameMode::Survival),
                Transform {
                    translation: DVec3::new(0.5, 0.0, 0.5),
                    rotation: Rotation::new(180.0, 0.0),
                },
                PlayerMedical::default(),
                PlayerPostureState::default(),
                Slots::new(MAIN_INV_SLOTS),
                initial_armor,
                PlayerStanceServerState::default(),
                initial_gear,
            ))
            .id();
        (app, player, session)
    }

    #[test]
    fn plate_swap_preserves_durability_in_both_directions_and_non_equip_keeps_combat_wear() {
        use bevy_ecs::message::Messages;
        use bevy_ecs::system::RunSystemOnce;

        // Start with 6B45 vest + OPS-CORE FAST helmet + broken 0/50 UHMWPE front plate.
        let initial_gear = PlayerGearRuntime {
            helmet_id: GEAR_ID_HELMET_OPSCORE_FAST.to_owned(),
            helmet_dur: 40.0,
            helmet_max_dur: 40.0,
            vest_id: GEAR_ID_VEST_6B45.to_owned(),
            vest_dur: 55.0,
            vest_max_dur: 55.0,
            front_plate_id: GEAR_ID_PLATE_UHMWPE_3.to_owned(),
            front_plate_dur: 0.0,
            front_plate_max_dur: 50.0,
            ..PlayerGearRuntime::default()
        };
        let (mut app, player, session) = setup_gear_test_app(initial_gear);

        // Place a fresh 80/80 BR5 steel plate in inventory slot 0.
        app.world_mut()
            .run_system_once(
                move |mut commands: Commands,
                      table: Res<ItemTable>,
                      eq_src: Res<EquipmentRequestSource>,
                      q: Query<&PlayerGameMode>| {
                    let gm = q.get(player).ok();
                    let stack = build_gear_stack_for_table(
                        GEAR_ID_PLATE_STEEL_5,
                        Some(80.0),
                        None,
                        None,
                        0,
                        &table,
                    )
                    .expect("steel plate stack");
                    assert!(replace_slot_stack(
                        player,
                        0,
                        Some((stack, 1)),
                        gm,
                        true,
                        false,
                        Some(eq_src.0),
                        &mut commands,
                    ));
                },
            )
            .unwrap();
        app.update();

        // 1) Swap broken 0/50 UHMWPE plate for fresh 80/80 Steel plate.
        app.world_mut()
            .resource_mut::<Messages<Sector0ClientPacket>>()
            .write(Sector0ClientPacket {
                entity: player,
                session,
                message: ClientMessage::GearActionRequest(GearActionRequestMsg {
                    action_kind: GEAR_ACTION_SWAP_FRONT_PLATE,
                    param_a: 0,
                    param_b: 0,
                    flags: 0,
                }),
            });
        app.world_mut()
            .run_system_cached(handle_gear_action_packets)
            .unwrap();
        for _ in 0..46 {
            app.world_mut()
                .run_system_cached(tick_gear_runtime)
                .unwrap();
        }
        app.update();

        let gear_after = app.world().get::<PlayerGearRuntime>(player).unwrap();
        let armor_after = app.world().get::<PlayerArmorLoadout>(player).unwrap();
        assert_eq!(gear_after.front_plate_id, GEAR_ID_PLATE_STEEL_5);
        assert!((gear_after.front_plate_dur - 80.0).abs() < 0.01);
        assert!(
            (armor_after.0.front_plate.expect("front plate").durability - 80.0).abs() < 0.01,
            "fresh 80/80 plate must not be zeroed by outgoing 0/50 plate"
        );
        let (ret_id, ret_dur) = app
            .world_mut()
            .run_system_once(move |slots_q: Query<&Slots>, cd_q: Query<&CustomData>| {
                let st = slots_q.get(player).unwrap().get(0).expect("returned plate");
                let cd = cd_q.get(st).unwrap();
                (
                    cd.0.get_string(SECTOR0_ITEM_TAG_KEY).unwrap().to_owned(),
                    read_nbt_f32(cd, NBT_GEAR_DUR, -1.0),
                )
            })
            .unwrap();
        assert_eq!(ret_id, GEAR_ID_PLATE_UHMWPE_3);
        assert!(
            ret_dur.abs() < 0.01,
            "outgoing broken plate must return to inventory at 0/50, got {ret_dur}"
        );

        // 2) Combat wear in armor.0 must survive TOGGLE_NVG and CANCEL without free repair.
        app.world_mut()
            .get_mut::<PlayerArmorLoadout>(player)
            .unwrap()
            .0
            .front_plate
            .as_mut()
            .unwrap()
            .durability = 37.5;
        app.world_mut()
            .resource_mut::<Messages<Sector0ClientPacket>>()
            .write(Sector0ClientPacket {
                entity: player,
                session,
                message: ClientMessage::GearActionRequest(GearActionRequestMsg {
                    action_kind: GEAR_ACTION_TOGGLE_NVG,
                    param_a: 1,
                    param_b: 0,
                    flags: 0,
                }),
            });
        app.world_mut()
            .run_system_cached(handle_gear_action_packets)
            .unwrap();
        assert!(app.world().get::<PlayerGearRuntime>(player).unwrap().nvg_active);
        assert!(
            (app.world()
                .get::<PlayerArmorLoadout>(player)
                .unwrap()
                .0
                .front_plate
                .unwrap()
                .durability
                - 37.5)
                .abs()
                < 0.01
        );
        assert!(
            (app.world()
                .get::<PlayerGearRuntime>(player)
                .unwrap()
                .front_plate_dur
                - 37.5)
                .abs()
                < 0.01
        );

        app.world_mut()
            .get_mut::<PlayerArmorLoadout>(player)
            .unwrap()
            .0
            .front_plate
            .as_mut()
            .unwrap()
            .durability = 24.0;
        app.world_mut()
            .resource_mut::<Messages<Sector0ClientPacket>>()
            .write(Sector0ClientPacket {
                entity: player,
                session,
                message: ClientMessage::GearActionRequest(GearActionRequestMsg {
                    action_kind: GEAR_ACTION_CANCEL,
                    param_a: 0,
                    param_b: 0,
                    flags: 0,
                }),
            });
        app.world_mut()
            .run_system_cached(handle_gear_action_packets)
            .unwrap();
        assert!(
            (app.world()
                .get::<PlayerArmorLoadout>(player)
                .unwrap()
                .0
                .front_plate
                .unwrap()
                .durability
                - 24.0)
                .abs()
                < 0.01
        );

        // 3) Reverse swap (24/80 worn steel -> broken 0/50 UHMWPE in slot 0) must NOT repair 0/50
        //    and must return the steel plate with its real 24/80 combat durability!
        app.world_mut()
            .resource_mut::<Messages<Sector0ClientPacket>>()
            .write(Sector0ClientPacket {
                entity: player,
                session,
                message: ClientMessage::GearActionRequest(GearActionRequestMsg {
                    action_kind: GEAR_ACTION_SWAP_FRONT_PLATE,
                    param_a: 0,
                    param_b: 0,
                    flags: 0,
                }),
            });
        app.world_mut()
            .run_system_cached(handle_gear_action_packets)
            .unwrap();
        for _ in 0..46 {
            app.world_mut()
                .run_system_cached(tick_gear_runtime)
                .unwrap();
        }
        app.update();

        let gear_rev = app.world().get::<PlayerGearRuntime>(player).unwrap();
        let armor_rev = app.world().get::<PlayerArmorLoadout>(player).unwrap();
        assert_eq!(gear_rev.front_plate_id, GEAR_ID_PLATE_UHMWPE_3);
        assert!(
            gear_rev.front_plate_dur.abs() < 0.01
                && armor_rev.0.front_plate.unwrap().durability.abs() < 0.01,
            "reverse swap must keep broken plate at 0/50 (no free repair)"
        );
        let (steel_id, steel_dur) = app
            .world_mut()
            .run_system_once(move |slots_q: Query<&Slots>, cd_q: Query<&CustomData>| {
                let st = slots_q.get(player).unwrap().get(0).expect("returned steel");
                let cd = cd_q.get(st).unwrap();
                (
                    cd.0.get_string(SECTOR0_ITEM_TAG_KEY).unwrap().to_owned(),
                    read_nbt_f32(cd, NBT_GEAR_DUR, -1.0),
                )
            })
            .unwrap();
        assert_eq!(steel_id, GEAR_ID_PLATE_STEEL_5);
        assert!(
            (steel_dur - 24.0).abs() < 0.01,
            "outgoing steel plate must preserve 24.0 combat wear, got {steel_dur}"
        );
    }

    #[test]
    fn same_tick_backpack_moves_block_inv_cloning_and_slot_collision() {
        use bevy_ecs::message::Messages;
        use bevy_ecs::system::RunSystemOnce;

        let initial_gear = PlayerGearRuntime {
            backpack_id: GEAR_ID_BACKPACK_RAID_LARGE.to_owned(),
            backpack_uid: 77,
            backpack_open: true,
            ..PlayerGearRuntime::default()
        };
        let (mut app, player, session) = setup_gear_test_app(initial_gear);
        let uid = app
            .world_mut()
            .resource_mut::<BackpackStorageRegistry>()
            .alloc_or_get(77, GEAR_ID_BACKPACK_RAID_LARGE, 30);

        // Place 1 steel plate in inv slot 0.
        app.world_mut()
            .run_system_once(
                move |mut commands: Commands,
                      table: Res<ItemTable>,
                      eq_src: Res<EquipmentRequestSource>,
                      q: Query<&PlayerGameMode>| {
                    let gm = q.get(player).ok();
                    let stack = build_gear_stack_for_table(
                        GEAR_ID_PLATE_STEEL_5,
                        Some(80.0),
                        None,
                        None,
                        0,
                        &table,
                    )
                    .expect("steel plate");
                    assert!(replace_slot_stack(
                        player,
                        0,
                        Some((stack, 1)),
                        gm,
                        true,
                        false,
                        Some(eq_src.0),
                        &mut commands,
                    ));
                },
            )
            .unwrap();
        app.update();

        // 1) Queue 3 same-tick Inv->BP moves from the same inv slot 0 into bp slots 0, 1, 2.
        {
            let mut msgs = app
                .world_mut()
                .resource_mut::<Messages<Sector0ClientPacket>>();
            for bp_slot in 0..3u8 {
                msgs.write(Sector0ClientPacket {
                    entity: player,
                    session,
                    message: ClientMessage::GearActionRequest(GearActionRequestMsg {
                        action_kind: GEAR_ACTION_BACKPACK_MOVE,
                        param_a: 0,
                        param_b: bp_slot,
                        flags: 0,
                    }),
                });
            }
        }
        app.world_mut()
            .run_system_cached(handle_gear_action_packets)
            .unwrap();
        app.update();

        {
            let reg = app.world().resource::<BackpackStorageRegistry>();
            let pack = &reg.packs[&uid];
            assert_eq!(
                pack.slots.iter().flatten().count(),
                1,
                "same-tick Inv->BP spam must move item once, never clone it"
            );
            assert!(pack.slots[0].is_some());
            assert!(pack.slots[1].is_none());
            assert!(pack.slots[2].is_none());
        }
        assert!(app.world().get::<Slots>(player).unwrap().get(0).is_none());

        // 2) Store a second plate in bp slot 1, then queue two same-tick BP->Inv moves into inv slot 0.
        app.world_mut()
            .resource_mut::<BackpackStorageRegistry>()
            .try_store_item(
                uid,
                1,
                StoredBackpackItem {
                    item_id: GEAR_ID_PLATE_CERAMIC_4.to_owned(),
                    display_name: "BR4".to_owned(),
                    count: 1,
                    durability: 60.0,
                    max_durability: 60.0,
                    mass_kg: 2.65,
                    front_plate_id: String::new(),
                    front_plate_dur: 0.0,
                    back_plate_id: String::new(),
                    back_plate_dur: 0.0,
                    saved_custom_data: None,
                },
            )
            .unwrap();
        {
            let mut msgs = app
                .world_mut()
                .resource_mut::<Messages<Sector0ClientPacket>>();
            for bp_slot in 0..2u8 {
                msgs.write(Sector0ClientPacket {
                    entity: player,
                    session,
                    message: ClientMessage::GearActionRequest(GearActionRequestMsg {
                        action_kind: GEAR_ACTION_BACKPACK_MOVE,
                        param_a: 0,
                        param_b: bp_slot,
                        flags: 1,
                    }),
                });
            }
        }
        app.world_mut()
            .run_system_cached(handle_gear_action_packets)
            .unwrap();
        app.update();

        let reg = app.world().resource::<BackpackStorageRegistry>();
        let pack = &reg.packs[&uid];
        assert!(pack.slots[0].is_none(), "first BP->Inv move should succeed");
        assert_eq!(
            pack.slots[1].as_ref().map(|i| i.item_id.as_str()),
            Some(GEAR_ID_PLATE_CERAMIC_4),
            "second colliding same-tick BP->Inv move must be rejected without destroying item"
        );
        assert!(app.world().get::<Slots>(player).unwrap().get(0).is_some());
    }

    #[test]
    fn registry_prune_stale_caps_offline_entries_and_sweeps_orphaned_empty_packs() {
        let mut reg = BackpackStorageRegistry::default();
        let online_uuid: u128 = 1;
        let online_uid = reg.alloc_or_get(0, GEAR_ID_BACKPACK_ASSAULT_SMALL, 12);
        reg.record_player_gear(
            online_uuid,
            PlayerGearRuntime {
                backpack_uid: online_uid,
                ..PlayerGearRuntime::default()
            },
        );
        for i in 2..=(MAX_CACHED_PLAYER_GEAR_ENTRIES as u128 + 10) {
            reg.record_player_gear(i, PlayerGearRuntime::default());
        }
        let empty_orphan = reg.alloc_or_get(0, GEAR_ID_BACKPACK_ASSAULT_SMALL, 12);
        let filled_orphan = reg.alloc_or_get(0, GEAR_ID_BACKPACK_ASSAULT_SMALL, 12);
        reg.try_store_item(
            filled_orphan,
            0,
            StoredBackpackItem {
                item_id: GEAR_ID_PLATE_STEEL_5.to_owned(),
                display_name: "BR5".to_owned(),
                count: 1,
                durability: 80.0,
                max_durability: 80.0,
                mass_kg: 3.85,
                front_plate_id: String::new(),
                front_plate_dur: 0.0,
                back_plate_id: String::new(),
                back_plate_dur: 0.0,
                saved_custom_data: None,
            },
        )
        .unwrap();

        let online_set: HashSet<u128> = [online_uuid].into_iter().collect();
        let ref_packs: HashSet<u64> = [online_uid].into_iter().collect();
        reg.prune_stale(&online_set, &ref_packs);

        assert_eq!(reg.player_gear_by_uuid.len(), MAX_CACHED_PLAYER_GEAR_ENTRIES);
        assert!(reg.player_gear_by_uuid.contains_key(&online_uuid));
        assert!(!reg.player_gear_by_uuid.contains_key(&2));
        assert!(reg.packs.contains_key(&online_uid));
        assert!(!reg.packs.contains_key(&empty_orphan));
        assert!(reg.packs.contains_key(&filled_orphan));
    }
}
