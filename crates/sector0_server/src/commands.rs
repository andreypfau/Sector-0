use std::f32::consts::FRAC_PI_2;
use std::sync::OnceLock;

use bevy_app::{App, Plugin};
use bevy_ecs::entity::Entity;
use bevy_ecs::message::MessageWriter;
use bevy_ecs::prelude::{Commands, In, Query, Res, ResMut, Single, With};
use bevy_ecs::system::SystemParam;
use mcrs_command::{
    ArgumentHandle, BuildError, FloatArgument, IntegerArgument, NodeId, StringArgument,
};
use mcrs_minecraft_block::definition::Blocks;
use mcrs_minecraft_command::{CommandLevel, PermissionCheck};
use mcrs_minecraft_command_engine::{
    AppCommandsExt, Call, CommandFailure, CommandOutput, CommandRegistrar, CommandResult, Feedback,
};
use mcrs_minecraft_command_vanilla::{VanillaCommands, VanillaContext};
use mcrs_minecraft_engine_item::Slots;
use mcrs_minecraft_engine_player::player_network_id;
use mcrs_minecraft_engine_shared::OutboundPlayerPacket;
use mcrs_minecraft_engine_world::block_update::BlockSetRequest;
use mcrs_minecraft_engine_world::entity::physics::Transform;
use mcrs_minecraft_engine_world::entity::player::Player;
use mcrs_minecraft_engine_world::session::{Owner, PlayerSession};
use mcrs_minecraft_engine_world::world::dimension::Dimension;
use mcrs_minecraft_engine_world::world::storage::view::WorldView;
use mcrs_minecraft_game_mode::PlayerGameMode;
use mcrs_minecraft_item_component::{Count, CustomData};
use mcrs_minecraft_item_table::ItemTable;
use mcrs_minecraft_text::{IntoText, Text};
use mcrs_minecraft_vanilla_inventory::VanillaInventoryRequests;
use sector0_data::ammo::ShellKind;
use sector0_data::armor::ModuleKind;
use sector0_data::vehicle::VehicleSpec;
use sector0_medical::{
    AnatomicalHit, BodyZone, DamageCause, PlayerMedicalState, WoundInstance, WoundKind,
    recompute_pain,
};
use sector0_protocol::limits::MAX_RAGDOLL_NPCS;
use sector0_protocol::messages::{
    ImpactKind, ModuleDamageDelta, RagdollNpcBatchMsg, RagdollNpcEntry, ServerMessage, XRayHitMsg,
};
use sector0_radio::{STATION_88_KHZ, is_valid_freq_khz};

use crate::ballistics_plugin::detach_vehicle_turret;

use crate::destruct_plugin::{SectorRestoreJournalRes, TickBrokenBlocks, restore_sector_blocks};
use crate::equipment_items::{
    ALL_EQUIPMENT_ITEM_IDS, EquipmentRequestSource, ITEM_ID_EW_JAMMER_DOME,
    ITEM_ID_LANCET_3_CATAPULT, ITEM_ID_SHAHED_LAUNCHER_RAIL, ITEM_ID_TACTICAL_RADIO,
    canonical_equipment_id, equipment_display_name, give_equipment_item,
    give_equipment_item_with_count,
};
use crate::ew_jammer_plugin::EwJammerRegistry;
use crate::gear_plugin::give_tactical_gear_loadout;
use crate::intel_plugin::{TEAM_BANDIT, TEAM_ENEMY, TEAM_FRIENDLY, TEAM_NEUTRAL, TEAM_PMC};
use crate::medical_items::give_full_medkit;
use crate::medical_plugin::{
    PlayerMedical, PlayerMedicalDamageEvent, PlayerPostureState, build_detailed_state_msg,
    build_medical_state_msg,
};
use crate::net_bridge::{broadcast_sector0, send_sector0_to_player};
use crate::npc_plugin::profile::parse_team_name;
use crate::npc_plugin::{
    MAX_WORLD_NPCS, NpcAiMetrics, NpcAiRole, NpcArmorPreset, NpcBrainProfile, NpcProfileRegistry,
    NpcWeaponPreset, PROVING_GROUND_NPC_SPAWNS, RagdollNpc, resolve_safe_npc_spawn_pos,
    spawn_profile_npc, spawn_proving_ground_npcs, spawn_tactical_npc,
};
use crate::proving_ground::{
    GROUND_SURFACE_Y, PLAYER_ABRAMS_SPAWN, ProvingGroundState, SUPPLY_PAD_POS, SupplyZones,
    TARGET_ABRAMS_SPAWN,
};
use crate::radio_plugin::RadioServerState;
use crate::uav_plugin::{
    UavCatalog, UavRegistry, spawn_launcher_for_command, spawn_strike_uav_for_command,
};
use crate::vehicle_plugin::{
    McrsWorldVoxelQuery, NextIds, Vehicle, VehicleCatalog, VehicleIndex, VehicleOccupant,
    spawn_vehicle_with_team,
};
use crate::weapon_items::{
    ITEM_ID_AK12_2023, ITEM_ID_AWM_338, ITEM_ID_DEAGLE_50, ITEM_ID_GLOCK17, ITEM_ID_M4A1_BLOCK2,
    ITEM_ID_S0_CINDER, ITEM_ID_S0_DUNE, ITEM_ID_S0_EMBER, ITEM_ID_S0_NOCTURNE, ITEM_ID_S0_OCHRE,
    ITEM_ID_S0_RIFT, ITEM_ID_S0_SLATE, ITEM_ID_S0_STORM, ITEM_ID_S0_TAIGA, ITEM_ID_SVDS,
    give_single_weapon_kit, give_weapons_loadout,
};
use crate::weapon_plugin::WeaponServerRegistry;
use crate::weather_plugin::{
    ServerWeatherState, WeatherMode, apply_weather_mode, broadcast_lightning_strike,
};

const HIT_DAMAGE_ARG: FloatArgument = FloatArgument {
    min: 0.0,
    max: 10_000.0,
};

const RADIO_FREQ_MHZ_ARG: FloatArgument = FloatArgument {
    min: 30.0,
    max: 108.0,
};

const UAV_GIVE_COUNT_ARG: IntegerArgument = IntegerArgument { min: 1, max: 64 };

const UAV_COORD_ARG: FloatArgument = FloatArgument {
    min: -30_000.0,
    max: 30_000.0,
};

const UAV_ALT_ARG: FloatArgument = FloatArgument {
    min: 20.0,
    max: 500.0,
};

const MED_SEVERITY_ARG: FloatArgument = FloatArgument { min: 0.0, max: 1.0 };

const NPC_PROFILE_PRESETS: &[&str] = &["bandit", "army", "specops", "rusher"];

const NPC_TEAM_PRESETS: &[(&str, u8)] = &[
    ("friendly", TEAM_FRIENDLY),
    ("enemy", TEAM_ENEMY),
    ("bandit", TEAM_BANDIT),
    ("pmc", TEAM_PMC),
];

const NPC_SKIRMISH_COUNT_ARG: IntegerArgument = IntegerArgument { min: 1, max: 32 };

const NPC_STRESS_COUNT_ARG: IntegerArgument = IntegerArgument {
    min: 1,
    max: MAX_WORLD_NPCS as i32,
};

const MED_EFFECT_PRESETS: &[&str] = &[
    "light_bleed",
    "heavy_bleed",
    "fracture",
    "shrapnel",
    "burn",
    "blackout",
    "knockdown",
    "tox",
    "dehydrate",
    "starve",
    "heal",
];

const MED_ZONE_PRESETS: &[&str] = &[
    "head",
    "thorax",
    "stomach",
    "left_arm",
    "right_arm",
    "left_leg",
    "right_leg",
];

const AMMO_PRESETS: &[&str] = &[
    "apfsds",
    "heat",
    "he",
    "aphe",
    "rocket",
    "guided_rocket",
    "guided_artillery",
    "smoke",
    "0",
    "1",
    "2",
    "3",
];

const HIT_PRESETS: &[&str] = &[
    "hull_ammo",
    "bustle_ammo",
    "hull_carousel_ammo",
    "engine",
    "transmission",
    "breech",
    "barrel_tube",
    "gunner_optics",
    "left_track",
    "right_track",
    "turret_ring",
    "rocket_pod_main",
    "fire_control_computer",
    "wheel_tire_fl",
    "head",
    "thorax",
    "stomach",
    "left_leg",
    "right_leg",
];

fn registered_vehicle_ids() -> &'static [String] {
    static IDS: OnceLock<Vec<String>> = OnceLock::new();
    IDS.get_or_init(|| {
        VehicleCatalog::load_default()
            .available_ids()
            .into_iter()
            .filter(|id| !id.is_empty() && *id != "vehicle_id" && !id.contains(char::is_whitespace))
            .map(str::to_owned)
            .collect()
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum S0Branch {
    Spawn(u8),
    SpawnPreset(&'static str, u8),
    Target,
    TargetPreset(&'static str),
    Npc {
        armor: NpcArmorPreset,
        weapon: NpcWeaponPreset,
        role: Option<NpcAiRole>,
    },
    NpcSquad,
    NpcClear,
    NpcProfile {
        team_override: Option<u8>,
    },
    NpcProfilePreset {
        profile_id: &'static str,
        team_override: Option<u8>,
        team_arg: Option<NodeId>,
    },
    NpcSkirmish,
    NpcSkirmishPresetA {
        profile_a: &'static str,
        profile_b_arg: NodeId,
        count_arg: NodeId,
    },
    NpcSkirmishPreset {
        profile_a: &'static str,
        profile_b: &'static str,
        count_arg: NodeId,
    },
    NpcStress {
        profile_preset: Option<&'static str>,
    },
    NpcDebug,
    Ammo,
    AmmoPreset(&'static str),
    Reset,
    Hit,
    HitPreset {
        target: &'static str,
        damage: NodeId,
    },
    Repair,
    Supply,
    RadioReload,
    RadioGive(&'static str),
    RadioTestTx,
    RadioTestTxStop,
    RadioTestTxStopAll,
    RadioStatus,
    UavGive,
    UavGivePreset {
        item_id: &'static str,
        count: NodeId,
    },
    UavSpawnLauncher(&'static str),
    UavStrike {
        has_alt: bool,
    },
    UavStatus,
    GiveMedkit,
    GiveWeapons,
    GiveWeapon(&'static str),
    GiveGear,
    WeatherSet(WeatherMode),
    WeatherLightning,
    MedPreset {
        target_npc: bool,
        effect: &'static str,
        zone: Option<&'static str>,
        severity: Option<NodeId>,
    },
}

#[derive(Clone, Copy)]
struct S0Command {
    spawn_id: ArgumentHandle<StringArgument>,
    target_id: ArgumentHandle<StringArgument>,
    ammo_slot: ArgumentHandle<StringArgument>,
    hit_target: ArgumentHandle<StringArgument>,
    hit_damage: ArgumentHandle<FloatArgument>,
    radio_freq_mhz: ArgumentHandle<FloatArgument>,
    uav_give_item: ArgumentHandle<StringArgument>,
    uav_give_count: ArgumentHandle<IntegerArgument>,
    uav_strike_x: ArgumentHandle<FloatArgument>,
    uav_strike_z: ArgumentHandle<FloatArgument>,
    uav_strike_alt: ArgumentHandle<FloatArgument>,
    npc_profile_id: ArgumentHandle<StringArgument>,
    npc_profile_team: ArgumentHandle<StringArgument>,
    npc_skirmish_a: ArgumentHandle<StringArgument>,
    npc_skirmish_b: ArgumentHandle<StringArgument>,
    npc_skirmish_count: ArgumentHandle<IntegerArgument>,
    npc_stress_count: ArgumentHandle<IntegerArgument>,
    npc_stress_profile: ArgumentHandle<StringArgument>,
}

pub struct Sector0CommandsPlugin;

impl Plugin for Sector0CommandsPlugin {
    fn build(&self, app: &mut App) {
        if let Err(err) = app.add_command(build_s0_command, run_s0_command) {
            bevy_log::error!(%err, "failed to register /s0 command");
        }
    }
}

fn build_s0_command(
    r: &mut CommandRegistrar<'_, VanillaCommands, S0Branch>,
) -> Result<S0Command, BuildError> {
    let root = r
        .literal(NodeId::ROOT, "s0")
        .requires(PermissionCheck::Require(CommandLevel::Gamemasters))
        .id()?;
    let spawn = r
        .literal(root, "spawn")
        .runs(S0Branch::Spawn(TEAM_FRIENDLY))
        .id()?;
    let spawn_id = r
        .arg(spawn, "vehicle_id", StringArgument::Word)
        .runs(S0Branch::Spawn(TEAM_FRIENDLY))
        .id()?;
    let _ = r
        .literal(spawn_id, "friendly")
        .runs(S0Branch::Spawn(TEAM_FRIENDLY))
        .id()?;
    let _ = r
        .literal(spawn_id, "enemy")
        .runs(S0Branch::Spawn(TEAM_ENEMY))
        .id()?;
    let target = r.literal(root, "target").runs(S0Branch::Target).id()?;
    let target_id = r
        .arg(target, "vehicle_id", StringArgument::Word)
        .runs(S0Branch::Target)
        .id()?;
    for id in registered_vehicle_ids() {
        let id = id.as_str();
        let spawn_preset = r
            .literal(spawn, id)
            .runs(S0Branch::SpawnPreset(id, TEAM_FRIENDLY))
            .id()?;
        let _ = r
            .literal(spawn_preset, "friendly")
            .runs(S0Branch::SpawnPreset(id, TEAM_FRIENDLY))
            .id()?;
        let _ = r
            .literal(spawn_preset, "enemy")
            .runs(S0Branch::SpawnPreset(id, TEAM_ENEMY))
            .id()?;
        let _ = r
            .literal(target, id)
            .runs(S0Branch::TargetPreset(id))
            .id()?;
    }
    let npc_root = r
        .literal(root, "npc")
        .runs(S0Branch::Npc {
            armor: NpcArmorPreset::Medium,
            weapon: NpcWeaponPreset::Ak12,
            role: None,
        })
        .id()?;
    let _ = r.literal(npc_root, "squad").runs(S0Branch::NpcSquad).id()?;
    let _ = r.literal(npc_root, "clear").runs(S0Branch::NpcClear).id()?;
    let _ = r.literal(npc_root, "debug").runs(S0Branch::NpcDebug).id()?;
    let npc_profile = r.literal(npc_root, "profile").id()?;
    let npc_profile_id = r
        .arg(npc_profile, "profile_id", StringArgument::Word)
        .runs(S0Branch::NpcProfile {
            team_override: None,
        })
        .id()?;
    let npc_profile_team = r
        .arg(npc_profile_id, "team", StringArgument::Word)
        .runs(S0Branch::NpcProfile {
            team_override: None,
        })
        .id()?;
    for &(team_lit, team_id) in NPC_TEAM_PRESETS {
        let _ = r
            .literal(npc_profile_id, team_lit)
            .runs(S0Branch::NpcProfile {
                team_override: Some(team_id),
            })
            .id()?;
    }
    for &prof in NPC_PROFILE_PRESETS {
        let prof_node = r
            .literal(npc_profile, prof)
            .runs(S0Branch::NpcProfilePreset {
                profile_id: prof,
                team_override: None,
                team_arg: None,
            })
            .id()?;
        for &(team_lit, team_id) in NPC_TEAM_PRESETS {
            let _ = r
                .literal(prof_node, team_lit)
                .runs(S0Branch::NpcProfilePreset {
                    profile_id: prof,
                    team_override: Some(team_id),
                    team_arg: None,
                })
                .id()?;
        }
        let team_arg = r.arg(prof_node, "team", StringArgument::Word).id()?;
        let _ = r
            .arg(prof_node, "team", StringArgument::Word)
            .runs(S0Branch::NpcProfilePreset {
                profile_id: prof,
                team_override: None,
                team_arg: Some(team_arg.node()),
            })
            .id()?;
    }
    let npc_skirmish = r.literal(npc_root, "skirmish").id()?;
    let npc_skirmish_a = r
        .arg(npc_skirmish, "profile_a", StringArgument::Word)
        .id()?;
    let npc_skirmish_b = r
        .arg(npc_skirmish_a, "profile_b", StringArgument::Word)
        .id()?;
    let npc_skirmish_count = r
        .arg(npc_skirmish_b, "count", NPC_SKIRMISH_COUNT_ARG)
        .runs(S0Branch::NpcSkirmish)
        .id()?;
    for &prof_a in NPC_PROFILE_PRESETS {
        let a_node = r.literal(npc_skirmish, prof_a).id()?;
        let b_arg = r.arg(a_node, "profile_b", StringArgument::Word).id()?;
        let cnt_arg = r.arg(b_arg, "count", NPC_SKIRMISH_COUNT_ARG).id()?;
        let _ = r
            .arg(b_arg, "count", NPC_SKIRMISH_COUNT_ARG)
            .runs(S0Branch::NpcSkirmishPresetA {
                profile_a: prof_a,
                profile_b_arg: b_arg.node(),
                count_arg: cnt_arg.node(),
            })
            .id()?;
        for &prof_b in NPC_PROFILE_PRESETS {
            let b_node = r.literal(a_node, prof_b).id()?;
            let count_handle = r.arg(b_node, "count", NPC_SKIRMISH_COUNT_ARG).id()?;
            let _ = r
                .arg(b_node, "count", NPC_SKIRMISH_COUNT_ARG)
                .runs(S0Branch::NpcSkirmishPreset {
                    profile_a: prof_a,
                    profile_b: prof_b,
                    count_arg: count_handle.node(),
                })
                .id()?;
        }
    }
    let npc_stress = r.literal(npc_root, "stress").id()?;
    let npc_stress_count = r
        .arg(npc_stress, "count", NPC_STRESS_COUNT_ARG)
        .runs(S0Branch::NpcStress {
            profile_preset: None,
        })
        .id()?;
    let npc_stress_profile = r
        .arg(npc_stress_count, "profile", StringArgument::Word)
        .runs(S0Branch::NpcStress {
            profile_preset: None,
        })
        .id()?;
    for &prof in NPC_PROFILE_PRESETS {
        let _ = r
            .literal(npc_stress_count, prof)
            .runs(S0Branch::NpcStress {
                profile_preset: Some(prof),
            })
            .id()?;
    }
    let npc_weapons = [
        ("none", NpcWeaponPreset::None),
        ("ak12", NpcWeaponPreset::Ak12),
        ("m4a1", NpcWeaponPreset::M4a1),
        ("awm", NpcWeaponPreset::Awm),
        ("svds", NpcWeaponPreset::Svds),
        ("glock17", NpcWeaponPreset::Glock17),
        ("deagle", NpcWeaponPreset::Deagle),
    ];
    let npc_roles = [
        ("assault", NpcAiRole::Assault),
        ("suppressor", NpcAiRole::Suppressor),
        ("flanker", NpcAiRole::Flanker),
        ("marksman", NpcAiRole::Marksman),
    ];
    for (lit, armor) in [
        ("none", NpcArmorPreset::None),
        ("helmet", NpcArmorPreset::Helmet),
        ("light", NpcArmorPreset::Light),
        ("jpc", NpcArmorPreset::Light),
        ("medium", NpcArmorPreset::Medium),
        ("6b45", NpcArmorPreset::Medium),
        ("heavy", NpcArmorPreset::Heavy),
        ("armored", NpcArmorPreset::Heavy),
    ] {
        let armor_node = r
            .literal(npc_root, lit)
            .runs(S0Branch::Npc {
                armor,
                weapon: NpcWeaponPreset::Ak12,
                role: None,
            })
            .id()?;
        for (w_lit, weapon) in npc_weapons {
            let weapon_node = r
                .literal(armor_node, w_lit)
                .runs(S0Branch::Npc {
                    armor,
                    weapon,
                    role: None,
                })
                .id()?;
            for (r_lit, role) in npc_roles {
                let _ = r
                    .literal(weapon_node, r_lit)
                    .runs(S0Branch::Npc {
                        armor,
                        weapon,
                        role: Some(role),
                    })
                    .id()?;
            }
        }
    }
    let ammo = r.literal(root, "ammo").id()?;
    let ammo_slot = r
        .arg(ammo, "slot_or_id", StringArgument::Word)
        .runs(S0Branch::Ammo)
        .id()?;
    for &preset in AMMO_PRESETS {
        let _ = r
            .literal(ammo, preset)
            .runs(S0Branch::AmmoPreset(preset))
            .id()?;
    }
    let _ = r.literal(root, "reset").runs(S0Branch::Reset).id()?;
    let hit = r.literal(root, "hit").id()?;
    let hit_target = r
        .arg(hit, "zone_or_part", StringArgument::Word)
        .runs(S0Branch::Hit)
        .id()?;
    let hit_damage = r
        .arg(hit_target, "damage", HIT_DAMAGE_ARG)
        .runs(S0Branch::Hit)
        .id()?;
    for &preset in HIT_PRESETS {
        let node = r.literal(hit, preset).id()?;
        let damage = r.arg(node, "damage", HIT_DAMAGE_ARG).id()?;
        let branch = S0Branch::HitPreset {
            target: preset,
            damage: damage.node(),
        };
        let _ = r.literal(hit, preset).runs(branch).id()?;
        let _ = r.arg(node, "damage", HIT_DAMAGE_ARG).runs(branch).id()?;
    }
    let _ = r.literal(root, "repair").runs(S0Branch::Repair).id()?;
    let _ = r.literal(root, "supply").runs(S0Branch::Supply).id()?;
    let radio = r.literal(root, "radio").id()?;
    let _ = r
        .literal(radio, "reload")
        .runs(S0Branch::RadioReload)
        .id()?;
    let radio_give = r.literal(radio, "give").id()?;
    let _ = r
        .literal(radio_give, "radio")
        .runs(S0Branch::RadioGive(ITEM_ID_TACTICAL_RADIO))
        .id()?;
    let _ = r
        .literal(radio_give, "jammer")
        .runs(S0Branch::RadioGive(ITEM_ID_EW_JAMMER_DOME))
        .id()?;
    let test_tx = r.literal(radio, "test_tx").id()?;
    let radio_freq_mhz = r
        .arg(test_tx, "freq_mhz", RADIO_FREQ_MHZ_ARG)
        .runs(S0Branch::RadioTestTx)
        .id()?;
    let _ = r
        .literal(radio_freq_mhz.node(), "stop")
        .runs(S0Branch::RadioTestTxStop)
        .id()?;
    let _ = r
        .literal(test_tx, "stop")
        .runs(S0Branch::RadioTestTxStopAll)
        .id()?;
    let _ = r
        .literal(radio, "status")
        .runs(S0Branch::RadioStatus)
        .id()?;
    let uav = r.literal(root, "uav").id()?;
    let uav_give = r.literal(uav, "give").id()?;
    let uav_give_item = r
        .arg(uav_give, "item_id", StringArgument::Word)
        .runs(S0Branch::UavGive)
        .id()?;
    let uav_give_count = r
        .arg(uav_give_item, "count", UAV_GIVE_COUNT_ARG)
        .runs(S0Branch::UavGive)
        .id()?;
    for &item_id in ALL_EQUIPMENT_ITEM_IDS {
        let node = r.literal(uav_give, item_id).id()?;
        let count_arg = r.arg(node, "count", UAV_GIVE_COUNT_ARG).id()?;
        let branch = S0Branch::UavGivePreset {
            item_id,
            count: count_arg.node(),
        };
        let _ = r.literal(uav_give, item_id).runs(branch).id()?;
        let _ = r.arg(node, "count", UAV_GIVE_COUNT_ARG).runs(branch).id()?;
    }
    let uav_spawn_l = r.literal(uav, "spawn_launcher").id()?;
    let _ = r
        .literal(uav_spawn_l, "shahed")
        .runs(S0Branch::UavSpawnLauncher(ITEM_ID_SHAHED_LAUNCHER_RAIL))
        .id()?;
    let _ = r
        .literal(uav_spawn_l, "lancet")
        .runs(S0Branch::UavSpawnLauncher(ITEM_ID_LANCET_3_CATAPULT))
        .id()?;
    let uav_strike = r.literal(uav, "strike").id()?;
    let uav_strike_x = r.arg(uav_strike, "x", UAV_COORD_ARG).id()?;
    let uav_strike_z = r
        .arg(uav_strike_x, "z", UAV_COORD_ARG)
        .runs(S0Branch::UavStrike { has_alt: false })
        .id()?;
    let uav_strike_alt = r
        .arg(uav_strike_z, "alt", UAV_ALT_ARG)
        .runs(S0Branch::UavStrike { has_alt: true })
        .id()?;
    let _ = r.literal(uav, "status").runs(S0Branch::UavStatus).id()?;
    let _ = r
        .literal(root, "give_medkit")
        .runs(S0Branch::GiveMedkit)
        .id()?;
    let _ = r
        .literal(root, "give_weapons")
        .runs(S0Branch::GiveWeapons)
        .id()?;
    let give_weapon = r.literal(root, "give_weapon").id()?;
    for &w_id in &[
        ITEM_ID_AK12_2023,
        ITEM_ID_M4A1_BLOCK2,
        ITEM_ID_AWM_338,
        ITEM_ID_SVDS,
        ITEM_ID_GLOCK17,
        ITEM_ID_DEAGLE_50,
        ITEM_ID_S0_NOCTURNE,
        ITEM_ID_S0_TAIGA,
        ITEM_ID_S0_RIFT,
        ITEM_ID_S0_STORM,
        ITEM_ID_S0_CINDER,
        ITEM_ID_S0_SLATE,
        ITEM_ID_S0_EMBER,
        ITEM_ID_S0_DUNE,
        ITEM_ID_S0_OCHRE,
    ] {
        let _ = r
            .literal(give_weapon, w_id)
            .runs(S0Branch::GiveWeapon(w_id))
            .id()?;
    }
    let _ = r
        .literal(root, "give_gear")
        .runs(S0Branch::GiveGear)
        .id()?;
    let weather = r.literal(root, "weather").id()?;
    let _ = r
        .literal(weather, "clear")
        .runs(S0Branch::WeatherSet(WeatherMode::Clear))
        .id()?;
    let _ = r
        .literal(weather, "rain")
        .runs(S0Branch::WeatherSet(WeatherMode::Rain))
        .id()?;
    let _ = r
        .literal(weather, "thunder")
        .runs(S0Branch::WeatherSet(WeatherMode::Thunder))
        .id()?;
    let _ = r
        .literal(weather, "lightning")
        .runs(S0Branch::WeatherLightning)
        .id()?;
    let med = r.literal(root, "med").id()?;
    for (target_lit, target_npc) in [("self", false), ("npc", true)] {
        let t_node = r.literal(med, target_lit).id()?;
        for &effect in MED_EFFECT_PRESETS {
            let e_node = r
                .literal(t_node, effect)
                .runs(S0Branch::MedPreset {
                    target_npc,
                    effect,
                    zone: None,
                    severity: None,
                })
                .id()?;
            let sev_direct = r.arg(e_node, "severity", MED_SEVERITY_ARG).id()?;
            let _ = r
                .arg(e_node, "severity", MED_SEVERITY_ARG)
                .runs(S0Branch::MedPreset {
                    target_npc,
                    effect,
                    zone: None,
                    severity: Some(sev_direct.node()),
                })
                .id()?;
            for &zone_lit in MED_ZONE_PRESETS {
                let z_node = r
                    .literal(e_node, zone_lit)
                    .runs(S0Branch::MedPreset {
                        target_npc,
                        effect,
                        zone: Some(zone_lit),
                        severity: None,
                    })
                    .id()?;
                let sev_handle = r.arg(z_node, "severity", MED_SEVERITY_ARG).id()?;
                let _ = r
                    .arg(z_node, "severity", MED_SEVERITY_ARG)
                    .runs(S0Branch::MedPreset {
                        target_npc,
                        effect,
                        zone: Some(zone_lit),
                        severity: Some(sev_handle.node()),
                    })
                    .id()?;
            }
        }
    }
    Ok(S0Command {
        spawn_id,
        target_id,
        ammo_slot,
        hit_target,
        hit_damage,
        radio_freq_mhz,
        uav_give_item,
        uav_give_count,
        uav_strike_x,
        uav_strike_z,
        uav_strike_alt,
        npc_profile_id,
        npc_profile_team,
        npc_skirmish_a,
        npc_skirmish_b,
        npc_skirmish_count,
        npc_stress_count,
        npc_stress_profile,
    })
}

type S0PlayerQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Owner,
        &'static Transform,
        Option<&'static VehicleOccupant>,
        &'static mut PlayerMedical,
        Option<&'static Slots>,
        Option<&'static PlayerGameMode>,
    ),
    With<Player>,
>;

#[derive(SystemParam)]
struct S0RadioWorld<'w, 's> {
    radio_state: Option<ResMut<'w, RadioServerState>>,
    jammer_registry: Option<Res<'w, EwJammerRegistry>>,
    weapon_registry: Option<Res<'w, WeaponServerRegistry>>,
    weather_state: Option<ResMut<'w, ServerWeatherState>>,
    uav_registry: Option<ResMut<'w, UavRegistry>>,
    uav_catalog: Option<Res<'w, UavCatalog>>,
    custom_data: Query<'w, 's, &'static CustomData>,
    counts: Query<'w, 's, &'static Count>,
    table: Option<Res<'w, ItemTable>>,
    vanilla_requests: Option<Res<'w, VanillaInventoryRequests>>,
    fallback_source: Option<Res<'w, EquipmentRequestSource>>,
    npc_profiles: Option<Res<'w, NpcProfileRegistry>>,
    npc_metrics: Option<Res<'w, NpcAiMetrics>>,
}

#[derive(SystemParam)]
struct S0World<'w, 's> {
    dimension: Single<'w, 's, Entity, With<Dimension>>,
    world_view: WorldView<'w, 's>,
    catalog: Res<'w, VehicleCatalog>,
    next_ids: ResMut<'w, NextIds>,
    index: ResMut<'w, VehicleIndex>,
    pg_state: ResMut<'w, ProvingGroundState>,
    supply_zones: ResMut<'w, SupplyZones>,
    journal: ResMut<'w, SectorRestoreJournalRes>,
    tick_broken: ResMut<'w, TickBrokenBlocks>,
    blocks: Option<Res<'w, Blocks>>,
    vehicles: Query<'w, 's, (Entity, &'static mut Vehicle)>,
    npcs: Query<'w, 's, (Entity, &'static mut RagdollNpc)>,
    players: S0PlayerQuery<'w, 's>,
    sets: MessageWriter<'w, BlockSetRequest>,
    med_damage: MessageWriter<'w, PlayerMedicalDamageEvent>,
    packets: MessageWriter<'w, OutboundPlayerPacket>,
}

fn team_display_name(team_id: u8) -> &'static str {
    match team_id {
        TEAM_FRIENDLY => "friendly",
        TEAM_ENEMY => "enemy",
        TEAM_BANDIT => "bandit",
        TEAM_PMC => "pmc",
        TEAM_NEUTRAL => "neutral",
        _ => "custom",
    }
}

fn resolve_skirmish_teams(prof_a: &NpcBrainProfile, prof_b: &NpcBrainProfile) -> (u8, u8) {
    let mut team_a = prof_a.default_team_id;
    let mut team_b = prof_b.default_team_id;
    if team_a == TEAM_NEUTRAL {
        team_a = TEAM_ENEMY;
    }
    if team_a == team_b
        || team_b == TEAM_NEUTRAL
        || !prof_a.is_hostile_to(team_a, team_b)
        || !prof_b.is_hostile_to(team_b, team_a)
    {
        team_b = if team_a == TEAM_ENEMY {
            TEAM_PMC
        } else {
            TEAM_ENEMY
        };
    }
    (team_a, team_b)
}

fn broadcast_npc_entries_chunked(
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    sessions: &[PlayerSession],
    entries: &[RagdollNpcEntry],
) {
    for chunk in entries.chunks(MAX_RAGDOLL_NPCS) {
        broadcast_sector0(
            packets,
            sessions.iter().copied(),
            &ServerMessage::RagdollNpcBatch(RagdollNpcBatchMsg {
                npcs: chunk.to_vec(),
            }),
        );
    }
}

fn resolve_ammo_slot_for_spec(spec: &VehicleSpec, arg: &str) -> Option<u8> {
    let main = spec.weapons.iter().find(|w| w.role.is_primary())?;
    let lower = arg.to_ascii_lowercase();
    if let Ok(idx) = lower.parse::<usize>()
        && idx < main.ammo_ids.len()
    {
        return u8::try_from(idx).ok();
    }
    if let Some(idx) = main
        .ammo_ids
        .iter()
        .position(|id| id.eq_ignore_ascii_case(&lower))
    {
        return u8::try_from(idx).ok();
    }
    let want_kind = match lower.as_str() {
        "apfsds" => Some(ShellKind::Apfsds),
        "heat" => Some(ShellKind::Heat),
        "he" => Some(ShellKind::He),
        "aphe" => Some(ShellKind::Aphe),
        "rocket" => Some(ShellKind::Rocket),
        "guided_rocket" => Some(ShellKind::GuidedRocket),
        "guided_artillery" => Some(ShellKind::GuidedArtillery),
        "smoke" | "smoke_shell" => Some(ShellKind::SmokeShell),
        _ => None,
    }?;
    main.ammo_ids
        .iter()
        .position(|id| spec.find_shell(id).is_some_and(|s| s.kind == want_kind))
        .and_then(|idx| u8::try_from(idx).ok())
}

fn parse_body_zone(arg: &str) -> Option<BodyZone> {
    match arg.to_ascii_lowercase().as_str() {
        "head" => Some(BodyZone::Head),
        "thorax" | "chest" => Some(BodyZone::Thorax),
        "stomach" => Some(BodyZone::Stomach),
        "left_arm" | "larm" => Some(BodyZone::LeftArm),
        "right_arm" | "rarm" => Some(BodyZone::RightArm),
        "left_leg" | "lleg" => Some(BodyZone::LeftLeg),
        "right_leg" | "rleg" => Some(BodyZone::RightLeg),
        _ => None,
    }
}

fn apply_debug_med_effect(
    state: &mut PlayerMedicalState,
    effect: &str,
    zone: BodyZone,
    severity: f32,
) -> Option<PlayerPostureState> {
    let sev = severity.clamp(0.1, 1.0);
    let mut posture_out = None;
    match effect {
        "light_bleed" => {
            let wid = state.alloc_wound_id();
            state.zone_mut(zone).add_wound(WoundInstance {
                wound_id: wid,
                kind: WoundKind::LightBleed,
                severity_01: sev.min(0.65),
                surface_side: 0,
                surface_u: 0.5,
                surface_v: 0.5,
            });
        }
        "heavy_bleed" => {
            let wid = state.alloc_wound_id();
            state.zone_mut(zone).add_wound(WoundInstance {
                wound_id: wid,
                kind: WoundKind::HeavyBleed,
                severity_01: sev.max(0.55),
                surface_side: 0,
                surface_u: 0.5,
                surface_v: 0.5,
            });
        }
        "fracture" => {
            let wid = state.alloc_wound_id();
            state.zone_mut(zone).add_wound(WoundInstance {
                wound_id: wid,
                kind: WoundKind::Fracture,
                severity_01: sev,
                surface_side: 0,
                surface_u: 0.5,
                surface_v: 0.5,
            });
        }
        "shrapnel" => {
            let wid1 = state.alloc_wound_id();
            state.zone_mut(zone).add_wound(WoundInstance {
                wound_id: wid1,
                kind: WoundKind::LodgedShrapnel,
                severity_01: sev,
                surface_side: 0,
                surface_u: 0.45,
                surface_v: 0.52,
            });
            let wid2 = state.alloc_wound_id();
            state.zone_mut(zone).add_wound(WoundInstance {
                wound_id: wid2,
                kind: WoundKind::LightBleed,
                severity_01: 0.35,
                surface_side: 0,
                surface_u: 0.52,
                surface_v: 0.46,
            });
        }
        "burn" => {
            let wid = state.alloc_wound_id();
            state.zone_mut(zone).add_wound(WoundInstance {
                wound_id: wid,
                kind: WoundKind::Burn,
                severity_01: sev,
                surface_side: 0,
                surface_u: 0.5,
                surface_v: 0.5,
            });
        }
        "blackout" => {
            state.zone_mut(zone).hp = 0.0;
            if zone.is_vital() {
                state.life_state = sector0_medical::LifeState::Downed {
                    bleedout_s: sector0_medical::DEFAULT_BLEEDOUT_S,
                };
            }
        }
        "knockdown" => {
            state.meta.pain_01 = (state.meta.pain_01 + 0.45).min(1.0);
            posture_out = Some(PlayerPostureState::KnockedDown {
                remaining_s: 3.0,
                impulse: [0.0, 2.2, -6.8],
            });
        }
        "tox" => {
            state.meta.toxicity_01 = sev.max(0.80);
            state.meta.nausea_01 = 0.85;
        }
        "dehydrate" => {
            state.meta.hydration = 0.0;
        }
        "starve" => {
            state.meta.energy = 0.0;
        }
        "heal" => {
            *state = PlayerMedicalState::new();
            posture_out = Some(PlayerPostureState::Normal);
        }
        _ => {}
    }
    recompute_pain(state);
    state.recompute_modifiers();
    posture_out
}

fn apply_debug_med_effect_to_npc(
    npc: &mut RagdollNpc,
    effect: &str,
    zone: BodyZone,
    severity: f32,
) {
    let posture_opt = apply_debug_med_effect(&mut npc.medical, effect, zone, severity);
    match effect {
        "heal" => {
            npc.posture = sector0_protocol::messages::NpcPosture::Standing;
            npc.destroyed_zones_mask = 0;
            npc.get_up_timer_s = 0.0;
            npc.bump_event();
        }
        "knockdown" => {
            npc.posture = sector0_protocol::messages::NpcPosture::KnockedDown;
            npc.impulse = glam::Vec3::new(0.0, 2.2, -6.5);
            npc.vel = npc.impulse;
            npc.get_up_timer_s = 3.0;
            npc.bump_event();
        }
        _ => {
            if posture_opt.is_some() {
                npc.posture = sector0_protocol::messages::NpcPosture::KnockedDown;
            }
            npc.sync_posture_from_medical();
            npc.bump_event();
        }
    }
}

fn run_s0_command(
    In(call): In<Call<S0Branch, S0Command>>,
    context: VanillaContext,
    mut world: S0World<'_, '_>,
    mut radio: S0RadioWorld<'_, '_>,
    mut commands: Commands,
    mut output: CommandOutput,
) -> CommandResult {
    let caller_session = call.invocation.source.player;
    let dimension = *world.dimension;
    let sessions: Vec<PlayerSession> = world
        .players
        .iter()
        .map(|(_, o, _, _, _, _, _)| o.0)
        .collect();

    match call.branch {
        S0Branch::Spawn(team_id) | S0Branch::SpawnPreset(_, team_id) => {
            let spec_id = match call.branch {
                S0Branch::SpawnPreset(id, _) => id.to_owned(),
                _ => context
                    .opt(&call.invocation, call.command.spawn_id)?
                    .map(|s| s.chars().collect::<String>())
                    .unwrap_or_else(|| "m1a2_sepv3_abrams".to_owned()),
            };
            if world.catalog.get(&spec_id).is_none() {
                let avail = world.catalog.available_ids().join(", ");
                return Err(CommandFailure(Text::text(format!(
                    "Неизвестная техника (Unknown vehicle `{spec_id}`), доступно: {avail}"
                ))));
            }
            let spawn_pos = caller_session
                .and_then(|s| world.players.iter().find(|(_, o, _, _, _, _, _)| o.0 == s))
                .map_or_else(
                    || glam::DVec3::from_array(PLAYER_ABRAMS_SPAWN),
                    |(_, _, tf, _, _, _, _)| {
                        let yaw = tf.rotation.yaw().to_radians();
                        glam::DVec3::new(
                            tf.translation.x - f64::from(yaw.sin()) * 6.0,
                            tf.translation.y,
                            tf.translation.z + f64::from(yaw.cos()) * 6.0,
                        )
                    },
                );
            let Some(vid) = spawn_vehicle_with_team(
                &mut commands,
                &world.catalog,
                &mut world.next_ids,
                &mut world.index,
                &mut world.packets,
                &sessions,
                &spec_id,
                spawn_pos,
                0.0,
                team_id,
            ) else {
                return Err(CommandFailure::failed());
            };
            let display = world
                .catalog
                .get(&spec_id)
                .map_or(spec_id.as_str(), |s| s.display_name.as_str());
            let team_label = if team_id == TEAM_ENEMY {
                " [enemy]"
            } else {
                ""
            };
            output.success(
                &call.invocation,
                format!("Создана техника: {display} #{vid}{team_label}").into_text(),
                Feedback::Source,
            );
            Ok(vid as i32)
        }
        S0Branch::Target | S0Branch::TargetPreset(_) => {
            let spec_id = match call.branch {
                S0Branch::TargetPreset(id) => id.to_owned(),
                _ => context
                    .opt(&call.invocation, call.command.target_id)?
                    .map(|s| s.chars().collect::<String>())
                    .unwrap_or_else(|| "m1a2_sepv3_abrams".to_owned()),
            };
            if world.catalog.get(&spec_id).is_none() {
                let avail = world.catalog.available_ids().join(", ");
                return Err(CommandFailure(Text::text(format!(
                    "Неизвестная цель `{spec_id}` (доступно: {avail})"
                ))));
            }
            if let Some(old_id) = world.pg_state.target_vehicle_id
                && let Some(&old_entity) = world.index.0.get(&old_id)
                && let Ok((_, mut old_v)) = world.vehicles.get_mut(old_entity)
            {
                let clear_seats: Vec<Entity> = old_v.seats.values().copied().collect();
                for pe in clear_seats {
                    commands.entity(pe).remove::<VehicleOccupant>();
                }
                old_v.seats.clear();
                commands.entity(old_entity).despawn();
                world.index.0.remove(&old_id);
                broadcast_sector0(
                    &mut world.packets,
                    sessions.iter().copied(),
                    &ServerMessage::VehicleDespawn(old_id),
                );
            }
            let Some(vid) = spawn_vehicle_with_team(
                &mut commands,
                &world.catalog,
                &mut world.next_ids,
                &mut world.index,
                &mut world.packets,
                &sessions,
                &spec_id,
                glam::DVec3::from_array(TARGET_ABRAMS_SPAWN),
                FRAC_PI_2,
                TEAM_ENEMY,
            ) else {
                return Err(CommandFailure::failed());
            };
            world.pg_state.target_vehicle_id = Some(vid);
            let display = world
                .catalog
                .get(&spec_id)
                .map_or(spec_id.as_str(), |s| s.display_name.as_str());
            output.success(
                &call.invocation,
                format!("Создана полигонная цель: {display} #{vid}").into_text(),
                Feedback::Source,
            );
            Ok(vid as i32)
        }
        S0Branch::Npc {
            armor: armor_preset,
            weapon: weapon_preset,
            role: role_override,
        } => {
            let mut existing: Vec<(Entity, u32, bool)> = world
                .npcs
                .iter()
                .map(|(e, n)| (e, n.npc_id, n.is_dead()))
                .collect();
            if existing.len() >= MAX_WORLD_NPCS {
                // Evict oldest corpse first (or oldest NPC) so active count stays within world cap.
                existing.sort_by_key(|&(_, id, is_dead)| (!is_dead, id));
                if let Some(&(evict_entity, evict_id, _)) = existing.first() {
                    commands.entity(evict_entity).despawn();
                    broadcast_sector0(
                        &mut world.packets,
                        sessions.iter().copied(),
                        &ServerMessage::RagdollNpcDespawn(evict_id),
                    );
                }
            }
            let (raw_pos, spawn_yaw) = caller_session
                .and_then(|s| world.players.iter().find(|(_, o, _, _, _, _, _)| o.0 == s))
                .map_or_else(
                    || (glam::DVec3::from_array(PROVING_GROUND_NPC_SPAWNS[0].0), 0.0_f32),
                    |(_, _, tf, _, _, _, _)| {
                        let yaw = tf.rotation.yaw().to_radians();
                        let pos = glam::DVec3::new(
                            tf.translation.x - f64::from(yaw.sin()) * 5.0,
                            tf.translation.y,
                            tf.translation.z + f64::from(yaw.cos()) * 5.0,
                        );
                        // Face back toward the spawning player (NPC forward is (+sin(yaw), +cos(yaw))).
                        let face_yaw = (tf.translation.x - pos.x).atan2(tf.translation.z - pos.z) as f32;
                        (pos, face_yaw)
                    },
                );
            let origin_pos = caller_session
                .and_then(|s| world.players.iter().find(|(_, o, _, _, _, _, _)| o.0 == s))
                .map_or(raw_pos, |(_, _, tf, _, _, _, _)| {
                    glam::DVec3::new(tf.translation.x, tf.translation.y, tf.translation.z)
                });
            let spawn_pos = world
                .world_view
                .get(dimension)
                .zip(world.blocks.as_deref())
                .map_or(raw_pos, |(dim_view, blocks_ref)| {
                    let query = McrsWorldVoxelQuery {
                        view: &dim_view,
                        blocks: blocks_ref,
                        tick_broken: Some(&world.tick_broken.0),
                    };
                    crate::npc_plugin::resolve_safe_npc_spawn_pos(
                        Some(&query),
                        origin_pos,
                        raw_pos.x,
                        raw_pos.z,
                    )
                });
            let npc_id = spawn_tactical_npc(
                &mut commands,
                &mut world.next_ids,
                &mut world.packets,
                &sessions,
                spawn_pos,
                spawn_yaw,
                armor_preset,
                weapon_preset,
                role_override,
                true,
            );
            let resolved_role =
                role_override.unwrap_or_else(|| NpcAiRole::auto_for(npc_id, weapon_preset));
            output.success(
                &call.invocation,
                format!(
                    "Создан боец #{npc_id} [{} | {} | {}]",
                    armor_preset.display_ru(),
                    weapon_preset.display_ru(),
                    resolved_role.display_ru()
                )
                .into_text(),
                Feedback::Source,
            );
            Ok(npc_id as i32)
        }
        S0Branch::NpcSquad => {
            let squad_spec = [
                (
                    NpcArmorPreset::Medium,
                    NpcWeaponPreset::Ak12,
                    NpcAiRole::Assault,
                    -3.5_f64,
                    8.0_f64,
                ),
                (
                    NpcArmorPreset::Heavy,
                    NpcWeaponPreset::M4a1,
                    NpcAiRole::Suppressor,
                    0.0_f64,
                    11.0_f64,
                ),
                (
                    NpcArmorPreset::Light,
                    NpcWeaponPreset::Ak12,
                    NpcAiRole::Flanker,
                    4.0_f64,
                    8.5_f64,
                ),
                (
                    NpcArmorPreset::Light,
                    NpcWeaponPreset::Svds,
                    NpcAiRole::Marksman,
                    1.5_f64,
                    14.5_f64,
                ),
            ];
            let (base_pos, fwd_x, fwd_z, right_x, right_z, spawn_yaw) = caller_session
                .and_then(|s| world.players.iter().find(|(_, o, _, _, _, _, _)| o.0 == s))
                .map_or_else(
                    || {
                        (
                            glam::DVec3::from_array(PROVING_GROUND_NPC_SPAWNS[0].0),
                            0.0_f64,
                            1.0_f64,
                            1.0_f64,
                            0.0_f64,
                            0.0_f32,
                        )
                    },
                    |(_, _, tf, _, _, _, _)| {
                        let yaw = tf.rotation.yaw().to_radians();
                        let fx = -f64::from(yaw.sin());
                        let fz = f64::from(yaw.cos());
                        let rx = fz;
                        let rz = -fx;
                        // Face back toward the spawning player rather than away.
                        let face_yaw = (-fx).atan2(-fz) as f32;
                        (
                            glam::DVec3::new(tf.translation.x, tf.translation.y, tf.translation.z),
                            fx,
                            fz,
                            rx,
                            rz,
                            face_yaw,
                        )
                    },
                );
            let mut existing: Vec<(Entity, u32, bool)> = world
                .npcs
                .iter()
                .map(|(e, n)| (e, n.npc_id, n.is_dead()))
                .collect();
            let needed = (existing.len() + squad_spec.len()).saturating_sub(MAX_WORLD_NPCS);
            if needed > 0 {
                existing.sort_by_key(|&(_, id, is_dead)| (!is_dead, id));
                for &(evict_entity, evict_id, _) in existing.iter().take(needed) {
                    commands.entity(evict_entity).despawn();
                    broadcast_sector0(
                        &mut world.packets,
                        sessions.iter().copied(),
                        &ServerMessage::RagdollNpcDespawn(evict_id),
                    );
                }
            }
            let mut spawned = 0_i32;
            for (armor, weapon, role, lat_off, fwd_off) in squad_spec {
                let raw_x = base_pos.x + fwd_x * fwd_off + right_x * lat_off;
                let raw_z = base_pos.z + fwd_z * fwd_off + right_z * lat_off;
                let spawn_pos = world
                    .world_view
                    .get(dimension)
                    .zip(world.blocks.as_deref())
                    .map_or(glam::DVec3::new(raw_x, base_pos.y, raw_z), |(dim_view, blocks_ref)| {
                        let query = McrsWorldVoxelQuery {
                            view: &dim_view,
                            blocks: blocks_ref,
                            tick_broken: Some(&world.tick_broken.0),
                        };
                        crate::npc_plugin::resolve_safe_npc_spawn_pos(
                            Some(&query),
                            base_pos,
                            raw_x,
                            raw_z,
                        )
                    });
                spawn_tactical_npc(
                    &mut commands,
                    &mut world.next_ids,
                    &mut world.packets,
                    &sessions,
                    spawn_pos,
                    spawn_yaw,
                    armor,
                    weapon,
                    Some(role),
                    true,
                );
                spawned += 1;
            }
            output.success(
                &call.invocation,
                format!(
                    "Создан тактический отряд ({spawned} бойца: штурмовик, подавление, флангер, снайпер)"
                )
                .into_text(),
                Feedback::Source,
            );
            Ok(spawned)
        }
        S0Branch::NpcClear => {
            let mut removed = 0_i32;
            for (entity, npc) in &world.npcs {
                commands.entity(entity).despawn();
                broadcast_sector0(
                    &mut world.packets,
                    sessions.iter().copied(),
                    &ServerMessage::RagdollNpcDespawn(npc.npc_id),
                );
                removed += 1;
            }
            output.success(
                &call.invocation,
                format!("Удалено бойцов: {removed}").into_text(),
                Feedback::Source,
            );
            Ok(removed)
        }
        S0Branch::NpcProfile { .. } | S0Branch::NpcProfilePreset { .. } => {
            let (profile_id, team_override) = match call.branch {
                S0Branch::NpcProfilePreset {
                    profile_id,
                    team_override,
                    team_arg,
                } => {
                    let resolved_team = if team_override.is_some() {
                        team_override
                    } else if let Some(node) = team_arg {
                        let raw_team: String = context
                            .arg(&call.invocation, ArgumentHandle::<StringArgument>::from(node))?
                            .chars()
                            .collect();
                        let Some(parsed) = parse_team_name(&raw_team) else {
                            return Err(CommandFailure(Text::text(format!(
                                "Неизвестная команда `{raw_team}` (доступно: friendly, enemy, bandit, pmc, neutral)"
                            ))));
                        };
                        Some(parsed)
                    } else {
                        None
                    };
                    (profile_id.to_owned(), resolved_team)
                }
                S0Branch::NpcProfile { team_override } => {
                    let prof: String = context
                        .arg(&call.invocation, call.command.npc_profile_id)?
                        .chars()
                        .collect();
                    let resolved_team = if team_override.is_some() {
                        team_override
                    } else if let Some(raw_team) = context
                        .opt(&call.invocation, call.command.npc_profile_team)?
                        .map(|s| s.chars().collect::<String>())
                    {
                        let Some(parsed) = parse_team_name(&raw_team) else {
                            return Err(CommandFailure(Text::text(format!(
                                "Неизвестная команда `{raw_team}` (доступно: friendly, enemy, bandit, pmc, neutral)"
                            ))));
                        };
                        Some(parsed)
                    } else {
                        None
                    };
                    (prof, resolved_team)
                }
                _ => return Err(CommandFailure::failed()),
            };
            let fallback_reg = NpcProfileRegistry::default();
            let reg = radio.npc_profiles.as_deref().unwrap_or(&fallback_reg);
            let Some(profile) = reg.get(&profile_id) else {
                let avail = reg.ids().join(", ");
                return Err(CommandFailure(Text::text(format!(
                    "Неизвестный профиль `{profile_id}` (доступно: {avail})"
                ))));
            };

            let mut existing: Vec<(Entity, u32, bool)> = world
                .npcs
                .iter()
                .map(|(e, n)| (e, n.npc_id, n.is_dead()))
                .collect();
            if existing.len() >= MAX_WORLD_NPCS {
                existing.sort_by_key(|&(_, id, is_dead)| (!is_dead, id));
                if let Some(&(evict_entity, evict_id, _)) = existing.first() {
                    commands.entity(evict_entity).despawn();
                    broadcast_sector0(
                        &mut world.packets,
                        sessions.iter().copied(),
                        &ServerMessage::RagdollNpcDespawn(evict_id),
                    );
                }
            }

            let (origin_pos, raw_pos, spawn_yaw) = caller_session
                .and_then(|s| world.players.iter().find(|(_, o, _, _, _, _, _)| o.0 == s))
                .map_or_else(
                    || {
                        let p = glam::DVec3::from_array(PROVING_GROUND_NPC_SPAWNS[0].0);
                        (p, p, 0.0_f32)
                    },
                    |(_, _, tf, _, _, _, _)| {
                        let origin =
                            glam::DVec3::new(tf.translation.x, tf.translation.y, tf.translation.z);
                        let yaw = tf.rotation.yaw().to_radians();
                        let pos = glam::DVec3::new(
                            origin.x - f64::from(yaw.sin()) * 5.0,
                            origin.y,
                            origin.z + f64::from(yaw.cos()) * 5.0,
                        );
                        let face_yaw = (origin.x - pos.x).atan2(origin.z - pos.z) as f32;
                        (origin, pos, face_yaw)
                    },
                );
            let spawn_pos = world
                .world_view
                .get(dimension)
                .zip(world.blocks.as_deref())
                .map_or(raw_pos, |(dim_view, blocks_ref)| {
                    let query = McrsWorldVoxelQuery {
                        view: &dim_view,
                        blocks: blocks_ref,
                        tick_broken: Some(&world.tick_broken.0),
                    };
                    resolve_safe_npc_spawn_pos(Some(&query), origin_pos, raw_pos.x, raw_pos.z)
                });
            let npc_id = spawn_profile_npc(
                &mut commands,
                &mut world.next_ids,
                &mut world.packets,
                &sessions,
                spawn_pos,
                spawn_yaw,
                profile,
                team_override,
            );
            let resolved_team = team_override.unwrap_or(profile.default_team_id);
            output.success(
                &call.invocation,
                format!(
                    "Создан боец #{npc_id} [профиль={} ({}) | команда={}]",
                    profile.id,
                    profile.display_ru,
                    team_display_name(resolved_team),
                )
                .into_text(),
                Feedback::Source,
            );
            Ok(npc_id as i32)
        }
        S0Branch::NpcSkirmish
        | S0Branch::NpcSkirmishPresetA { .. }
        | S0Branch::NpcSkirmishPreset { .. } => {
            let (prof_a_id, prof_b_id, count_i32) = match call.branch {
                S0Branch::NpcSkirmishPreset {
                    profile_a,
                    profile_b,
                    count_arg,
                } => (
                    profile_a.to_owned(),
                    profile_b.to_owned(),
                    context.arg(&call.invocation, ArgumentHandle::<IntegerArgument>::from(count_arg))?,
                ),
                S0Branch::NpcSkirmishPresetA {
                    profile_a,
                    profile_b_arg,
                    count_arg,
                } => (
                    profile_a.to_owned(),
                    context
                        .arg(
                            &call.invocation,
                            ArgumentHandle::<StringArgument>::from(profile_b_arg),
                        )?
                        .chars()
                        .collect(),
                    context.arg(&call.invocation, ArgumentHandle::<IntegerArgument>::from(count_arg))?,
                ),
                S0Branch::NpcSkirmish => (
                    context
                        .arg(&call.invocation, call.command.npc_skirmish_a)?
                        .chars()
                        .collect(),
                    context
                        .arg(&call.invocation, call.command.npc_skirmish_b)?
                        .chars()
                        .collect(),
                    context.arg(&call.invocation, call.command.npc_skirmish_count)?,
                ),
                _ => return Err(CommandFailure::failed()),
            };
            let fallback_reg = NpcProfileRegistry::default();
            let reg = radio.npc_profiles.as_deref().unwrap_or(&fallback_reg);
            let Some(prof_a) = reg.get(&prof_a_id) else {
                let avail = reg.ids().join(", ");
                return Err(CommandFailure(Text::text(format!(
                    "Неизвестный профиль `{prof_a_id}` (доступно: {avail})"
                ))));
            };
            let Some(prof_b) = reg.get(&prof_b_id) else {
                let avail = reg.ids().join(", ");
                return Err(CommandFailure(Text::text(format!(
                    "Неизвестный профиль `{prof_b_id}` (доступно: {avail})"
                ))));
            };

            let existing_count = world.npcs.iter().count();
            let remaining = MAX_WORLD_NPCS.saturating_sub(existing_count);
            let per_side = (count_i32.clamp(1, 32) as usize).min(remaining / 2);
            if per_side == 0 {
                return Err(CommandFailure(Text::text(format!(
                    "Достигнут лимит NPC мира ({existing_count}/{MAX_WORLD_NPCS}). Сначала выполните /s0 npc clear"
                ))));
            }

            let (team_a, team_b) = resolve_skirmish_teams(prof_a, prof_b);
            let (base_pos, fwd_x, fwd_z, right_x, right_z) = caller_session
                .and_then(|s| world.players.iter().find(|(_, o, _, _, _, _, _)| o.0 == s))
                .map_or_else(
                    || {
                        (
                            glam::DVec3::from_array(PROVING_GROUND_NPC_SPAWNS[0].0),
                            0.0_f64,
                            1.0_f64,
                            1.0_f64,
                            0.0_f64,
                        )
                    },
                    |(_, _, tf, _, _, _, _)| {
                        let yaw = tf.rotation.yaw().to_radians();
                        let fx = -f64::from(yaw.sin());
                        let fz = f64::from(yaw.cos());
                        let rx = fz;
                        let rz = -fx;
                        (
                            glam::DVec3::new(tf.translation.x, tf.translation.y, tf.translation.z),
                            fx,
                            fz,
                            rx,
                            rz,
                        )
                    },
                );
            let yaw_a = right_x.atan2(right_z) as f32;
            let yaw_b = (-right_x).atan2(-right_z) as f32;
            let cols = per_side.clamp(1, 8);
            let mut entries = Vec::with_capacity(per_side * 2);

            {
                let dim_view = world.world_view.get(dimension);
                let voxel_query = match (dim_view.as_ref(), world.blocks.as_deref()) {
                    (Some(view), Some(blocks_ref)) => Some(McrsWorldVoxelQuery {
                        view,
                        blocks: blocks_ref,
                        tick_broken: Some(&world.tick_broken.0),
                    }),
                    _ => None,
                };
                for (side, (profile, team_id, yaw)) in
                    [(prof_a, team_a, yaw_a), (prof_b, team_b, yaw_b)]
                        .into_iter()
                        .enumerate()
                {
                    for i in 0..per_side {
                        let row = i / cols;
                        let col = i % cols;
                        let row_len = (per_side - row * cols).min(cols);
                        let fwd_off =
                            20.0 + ((col as f64) - ((row_len.saturating_sub(1)) as f64) * 0.5) * 2.5;
                        // Opposing front lines sit 26 m apart; deeper ranks step outward up to ~34 m.
                        let lat_dist = 13.0 + (row as f64) * 2.2;
                        let lat_off = if side == 0 { -lat_dist } else { lat_dist };
                        let raw_x = base_pos.x + fwd_x * fwd_off + right_x * lat_off;
                        let raw_z = base_pos.z + fwd_z * fwd_off + right_z * lat_off;
                        let spawn_pos =
                            resolve_safe_npc_spawn_pos(voxel_query.as_ref(), base_pos, raw_x, raw_z);
                        let npc_id = world.next_ids.alloc_npc();
                        let mut npc = RagdollNpc::with_loadout(
                            npc_id,
                            spawn_pos,
                            yaw,
                            NpcArmorPreset::Medium,
                            NpcWeaponPreset::Ak12,
                            None,
                            true,
                        );
                        profile.apply_to_npc(&mut npc, Some(team_id));
                        entries.push(npc.to_entry());
                        commands.spawn(npc);
                    }
                }
            }
            broadcast_npc_entries_chunked(&mut world.packets, &sessions, &entries);
            let total_spawned = entries.len();
            output.success(
                &call.invocation,
                format!(
                    "Стычка: {} ({}, {}) vs {} ({}, {}) — по {per_side} бойцов (всего {total_spawned})",
                    prof_a.id,
                    prof_a.display_ru,
                    team_display_name(team_a),
                    prof_b.id,
                    prof_b.display_ru,
                    team_display_name(team_b),
                )
                .into_text(),
                Feedback::Source,
            );
            Ok(total_spawned as i32)
        }
        S0Branch::NpcStress { profile_preset } => {
            let count_i32 = context.arg(&call.invocation, call.command.npc_stress_count)?;
            let profile_id = match profile_preset {
                Some(p) => p.to_owned(),
                None => context
                    .opt(&call.invocation, call.command.npc_stress_profile)?
                    .map(|s| s.chars().collect::<String>())
                    .unwrap_or_else(|| "army".to_owned()),
            };
            let fallback_reg = NpcProfileRegistry::default();
            let reg = radio.npc_profiles.as_deref().unwrap_or(&fallback_reg);
            let Some(profile) = reg.get(&profile_id) else {
                let avail = reg.ids().join(", ");
                return Err(CommandFailure(Text::text(format!(
                    "Неизвестный профиль `{profile_id}` (доступно: {avail})"
                ))));
            };

            let existing_count = world.npcs.iter().count();
            let remaining = MAX_WORLD_NPCS.saturating_sub(existing_count);
            let target_count = (count_i32.clamp(1, MAX_WORLD_NPCS as i32) as usize).min(remaining);
            if target_count == 0 {
                return Err(CommandFailure(Text::text(format!(
                    "Достигнут лимит NPC мира ({existing_count}/{MAX_WORLD_NPCS}). Сначала выполните /s0 npc clear"
                ))));
            }

            let base_pos = caller_session
                .and_then(|s| world.players.iter().find(|(_, o, _, _, _, _, _)| o.0 == s))
                .map_or_else(
                    || glam::DVec3::from_array(PROVING_GROUND_NPC_SPAWNS[0].0),
                    |(_, _, tf, _, _, _, _)| {
                        glam::DVec3::new(tf.translation.x, tf.translation.y, tf.translation.z)
                    },
                );

            const GOLDEN_ANGLE_RAD: f64 = 2.399_963_229_728_653;
            let denom = target_count.saturating_sub(1).max(1) as f64;
            let mut entries = Vec::with_capacity(target_count);
            {
                let dim_view = world.world_view.get(dimension);
                let voxel_query = match (dim_view.as_ref(), world.blocks.as_deref()) {
                    (Some(view), Some(blocks_ref)) => Some(McrsWorldVoxelQuery {
                        view,
                        blocks: blocks_ref,
                        tick_broken: Some(&world.tick_broken.0),
                    }),
                    _ => None,
                };
                for i in 0..target_count {
                    let t = (i as f64) / denom;
                    let radius = (12.0_f64 * 12.0 + (48.0 * 48.0 - 12.0 * 12.0) * t).sqrt();
                    let angle = (i as f64) * GOLDEN_ANGLE_RAD;
                    let raw_x = base_pos.x + radius * angle.cos();
                    let raw_z = base_pos.z + radius * angle.sin();
                    let spawn_pos =
                        resolve_safe_npc_spawn_pos(voxel_query.as_ref(), base_pos, raw_x, raw_z);
                    let face_yaw =
                        (base_pos.x - spawn_pos.x).atan2(base_pos.z - spawn_pos.z) as f32;
                    let npc_id = world.next_ids.alloc_npc();
                    let mut npc = RagdollNpc::with_loadout(
                        npc_id,
                        spawn_pos,
                        face_yaw,
                        NpcArmorPreset::Medium,
                        NpcWeaponPreset::Ak12,
                        None,
                        true,
                    );
                    profile.apply_to_npc(&mut npc, None);
                    entries.push(npc.to_entry());
                    commands.spawn(npc);
                }
            }
            broadcast_npc_entries_chunked(&mut world.packets, &sessions, &entries);
            let spawned = entries.len();
            output.success(
                &call.invocation,
                format!(
                    "Стресс-тест: создано {spawned} бойцов профиля {} ({}) [в мире: {}/{MAX_WORLD_NPCS}]",
                    profile.id,
                    profile.display_ru,
                    existing_count + spawned,
                )
                .into_text(),
                Feedback::Source,
            );
            Ok(spawned as i32)
        }
        S0Branch::NpcDebug => {
            let total_live = world.npcs.iter().count();
            let summary = if let Some(metrics) = radio.npc_metrics.as_deref() {
                metrics.format_debug_summary()
            } else {
                let alive = world.npcs.iter().filter(|(_, n)| !n.is_dead()).count();
                let fallback = NpcAiMetrics {
                    total_npcs: total_live,
                    alive_npcs: alive,
                    ..NpcAiMetrics::default()
                };
                fallback.format_debug_summary()
            };
            bevy_log::info!("{summary}");
            output.success(&call.invocation, summary.into_text(), Feedback::Source);
            Ok(total_live as i32)
        }
        S0Branch::Ammo | S0Branch::AmmoPreset(_) => {
            let slot_text: String = match call.branch {
                S0Branch::AmmoPreset(preset) => preset.to_owned(),
                _ => context
                    .arg(&call.invocation, call.command.ammo_slot)?
                    .chars()
                    .collect(),
            };
            let Some(session) = caller_session else {
                return Err(CommandFailure::failed());
            };
            let Some(occ_entity) = world
                .players
                .iter()
                .find(|(_, o, _, _, _, _, _)| o.0 == session)
                .and_then(|(_, _, _, occ, _, _, _)| occ.map(|o| o.vehicle_entity))
            else {
                return Err(CommandFailure(Text::text(
                    "Сначала сядьте в технику для смены боеприпасов",
                )));
            };
            let Ok((_, mut v)) = world.vehicles.get_mut(occ_entity) else {
                return Err(CommandFailure::failed());
            };
            let Some(spec) = world.catalog.get(&v.spec_id) else {
                return Err(CommandFailure::failed());
            };
            let Some(slot) = resolve_ammo_slot_for_spec(spec, &slot_text) else {
                return Err(CommandFailure(Text::text(format!(
                    "Неизвестный слот или снаряд `{slot_text}` для {}",
                    spec.display_name
                ))));
            };
            v.selected_ammo_slot = slot;
            output.success(
                &call.invocation,
                format!("Выбран слот боеприпасов {slot}").into_text(),
                Feedback::Source,
            );
            Ok(i32::from(slot))
        }
        S0Branch::Reset => {
            let Some(blocks) = world.blocks.as_deref() else {
                return Err(CommandFailure::failed());
            };
            let pending = world.journal.0.pending_restore_count();
            let restored = restore_sector_blocks(
                dimension,
                blocks,
                &mut world.journal.0,
                &mut world.tick_broken,
                &mut world.sets,
                pending.max(1),
            );
            for (npc_entity, npc) in &world.npcs {
                commands.entity(npc_entity).despawn();
                broadcast_sector0(
                    &mut world.packets,
                    sessions.iter().copied(),
                    &ServerMessage::RagdollNpcDespawn(npc.npc_id),
                );
            }
            let spawned_npcs = spawn_proving_ground_npcs(
                &mut commands,
                &mut world.next_ids,
                &mut world.packets,
                &sessions,
            );
            output.success(
                &call.invocation,
                format!(
                    "Восстановлено блоков: {restored}, возрождено тестовых бойцов: {}",
                    spawned_npcs.len()
                )
                .into_text(),
                Feedback::SourceAndOperators,
            );
            Ok(restored as i32)
        }
        S0Branch::Hit | S0Branch::HitPreset { .. } => {
            let (target_name, damage_arg) = match call.branch {
                S0Branch::HitPreset { target, damage } => (
                    target.to_owned(),
                    ArgumentHandle::<FloatArgument>::from(damage),
                ),
                _ => (
                    context
                        .arg(&call.invocation, call.command.hit_target)?
                        .chars()
                        .collect(),
                    call.command.hit_damage,
                ),
            };
            let damage = context.opt(&call.invocation, damage_arg)?.unwrap_or(50.0);
            let Some(session) = caller_session else {
                return Err(CommandFailure::failed());
            };

            if let Some(zone) = parse_body_zone(&target_name) {
                let Some((p_entity, _, _, _, _, _, _)) = world
                    .players
                    .iter()
                    .find(|(_, o, _, _, _, _, _)| o.0 == session)
                else {
                    return Err(CommandFailure::failed());
                };
                world.med_damage.write(PlayerMedicalDamageEvent::simple(
                    p_entity,
                    zone,
                    damage,
                    DamageCause::Ballistic,
                    [0.0, 2.0, 0.0],
                ));
                output.success(
                    &call.invocation,
                    format!("Нанесено {damage:.1} ед. урона зоне {target_name}").into_text(),
                    Feedback::Source,
                );
                return Ok(1);
            }

            let target_veh_entity = world
                .players
                .iter()
                .find(|(_, o, _, _, _, _, _)| o.0 == session)
                .and_then(|(_, _, _, occ, _, _, _)| occ.map(|o| o.vehicle_entity))
                .or_else(|| {
                    world
                        .pg_state
                        .target_vehicle_id
                        .and_then(|id| world.index.0.get(&id).copied())
                });
            let Some(veh_entity) = target_veh_entity else {
                return Err(CommandFailure(Text::text(
                    "Не найдена зона игрока или модуль техники",
                )));
            };
            let Ok((_, mut v)) = world.vehicles.get_mut(veh_entity) else {
                return Err(CommandFailure::failed());
            };
            let Some(m) = v
                .damage
                .modules
                .iter_mut()
                .find(|m| m.id.eq_ignore_ascii_case(&target_name))
            else {
                return Err(CommandFailure(Text::text(format!(
                    "Неизвестная зона или модуль: {target_name}"
                ))));
            };
            m.hp = (m.hp - damage).max(0.0);
            if m.hp <= 0.0 {
                m.destroyed = true;
            }
            let mod_id = m.id.clone();
            let mod_kind = m.kind;
            let mod_blowout_panel = m.blowout_panel;
            let mod_hp = m.hp;
            let mod_max_hp = m.max_hp;
            let mod_destroyed = m.destroyed;
            if mod_kind == ModuleKind::AmmoRack && !mod_blowout_panel && mod_destroyed {
                let was_detached = v.damage.turret_detached;
                v.damage.apply_catastrophic_detonation();
                if !was_detached {
                    let vid = u64::from(v.id);
                    detach_vehicle_turret(
                        &mut v,
                        &world.catalog,
                        &mut world.packets,
                        &sessions,
                        vid,
                    );
                }
                let entry_local = world
                    .catalog
                    .get(&v.spec_id)
                    .and_then(|spec| {
                        spec.find_module(&mod_id).map(|def| {
                            let inv_u = 1.0 / spec.units_per_meter.max(1.0);
                            [
                                -def.center[0] * inv_u,
                                def.center[1] * inv_u,
                                def.center[2] * inv_u,
                            ]
                        })
                    })
                    .unwrap_or([0.0, 0.875, 0.75]);
                broadcast_sector0(
                    &mut world.packets,
                    sessions.iter().copied(),
                    &ServerMessage::XRayHit(XRayHitMsg {
                        target_vehicle_id: v.id,
                        target_spec_id: v.spec_id.clone(),
                        shell_id: "s0_hit".into(),
                        impact_kind: ImpactKind::TurretToss,
                        target_turret_yaw_rad: v.turret.yaw_rad,
                        target_turret_pitch_rad: v.turret.pitch_rad,
                        entry_point: entry_local,
                        path_points: vec![entry_local],
                        spall_rays: Vec::new(),
                        module_deltas: vec![ModuleDamageDelta {
                            id: mod_id,
                            new_hp: mod_hp,
                            max_hp: mod_max_hp,
                            destroyed: true,
                        }],
                        effective_armor_mm: 0.0,
                        penetration_mm: 0.0,
                        target_knocked_out: true,
                        aphe_burst_point: None,
                        overpressure_kill: false,
                    }),
                );
                for &p_entity in v.seats.values() {
                    world.med_damage.write(PlayerMedicalDamageEvent {
                        player: p_entity,
                        hit: AnatomicalHit::default_for(BodyZone::Thorax),
                        damage: 450.0,
                        cause: DamageCause::Blast,
                        caliber_mm: 125.0,
                        overpressure_kpa: 900.0,
                        blast_dist_m: 1.0,
                        impulse: [0.0, 5.0, 0.0],
                        ballistic_wound: None,
                    });
                }
            }
            output.success(
                &call.invocation,
                format!("Повреждён модуль {target_name} (-{damage:.1} HP)").into_text(),
                Feedback::Source,
            );
            Ok(1)
        }
        S0Branch::Repair => {
            let Some(session) = caller_session else {
                return Err(CommandFailure::failed());
            };
            let mut target_veh = None;
            for (_, owner, _, occ, mut med, _, _) in &mut world.players {
                if owner.0 == session {
                    med.0 = PlayerMedicalState::new();
                    let net_id = player_network_id(owner.0) as u32;
                    broadcast_sector0(
                        &mut world.packets,
                        sessions.iter().copied(),
                        &ServerMessage::MedicalState(build_medical_state_msg(net_id, &med.0)),
                    );
                    target_veh = occ.map(|o| o.vehicle_entity);
                    break;
                }
            }
            let veh_entity = target_veh.or_else(|| {
                world
                    .pg_state
                    .player_vehicle_id
                    .and_then(|id| world.index.0.get(&id).copied())
            });
            if let Some(veh_entity) = veh_entity
                && let Ok((_, mut v)) = world.vehicles.get_mut(veh_entity)
                && let Some(spec) = world.catalog.get(&v.spec_id)
            {
                v.reset_combat_state(spec);
            }
            output.success(
                &call.invocation,
                "Игрок и техника полностью отремонтированы".into_text(),
                Feedback::Source,
            );
            Ok(1)
        }
        S0Branch::Supply => {
            let pos = caller_session
                .and_then(|s| world.players.iter().find(|(_, o, _, _, _, _, _)| o.0 == s))
                .map_or_else(
                    || glam::DVec3::from_array(SUPPLY_PAD_POS),
                    |(_, _, tf, occ, _, _, _)| {
                        occ.and_then(|o| world.vehicles.get(o.vehicle_entity).ok())
                            .map_or_else(
                                || {
                                    glam::DVec3::new(
                                        tf.translation.x,
                                        tf.translation.y,
                                        tf.translation.z,
                                    )
                                },
                                |(_, v)| v.chassis.pos,
                            )
                    },
                );
            if let Some(existing) = world
                .supply_zones
                .0
                .iter_mut()
                .find(|z| z.distance_squared(pos) <= 4.0)
            {
                *existing = pos;
            } else {
                if world.supply_zones.0.len() >= 16 {
                    world.supply_zones.0.remove(0);
                }
                world.supply_zones.0.push(pos);
            }
            output.success(
                &call.invocation,
                format!(
                    "Зона снабжения установлена в ({:.1}, {:.1}, {:.1})",
                    pos.x, pos.y, pos.z
                )
                .into_text(),
                Feedback::Source,
            );
            Ok(world.supply_zones.0.len() as i32)
        }
        S0Branch::RadioReload => {
            let Some(radio_state) = radio.radio_state.as_deref() else {
                return Err(CommandFailure(Text::text(
                    "Радиосистема не инициализирована",
                )));
            };
            let Some(handle) = radio_state.udp_handle() else {
                return Err(CommandFailure(Text::text("UDP-радиосервер не запущен")));
            };
            let stations = handle
                .reload_blocking()
                .map_err(|err| CommandFailure(Text::text(format!("Ошибка перезагрузки: {err}"))))?;
            let tracks_88 = stations
                .iter()
                .find(|s| s.freq_khz == STATION_88_KHZ)
                .map_or(0, |s| s.track_count);
            output.success(
                &call.invocation,
                format!(
                    "Станции перезагружены: активных частот {}, треков на 88.0 МГц: {tracks_88}",
                    stations.len()
                )
                .into_text(),
                Feedback::SourceAndOperators,
            );
            Ok(tracks_88 as i32)
        }
        S0Branch::RadioGive(item_id) => {
            let Some(session) = caller_session else {
                return Err(CommandFailure::failed());
            };
            let Some((p_entity, _, _, _, _, slots, game_mode)) = world
                .players
                .iter()
                .find(|(_, o, _, _, _, _, _)| o.0 == session)
            else {
                return Err(CommandFailure::failed());
            };
            let Some(slots) = slots else {
                return Err(CommandFailure(Text::text("Инвентарь игрока недоступен")));
            };
            let granted = give_equipment_item(
                p_entity,
                item_id,
                None,
                true,
                slots,
                game_mode,
                &radio.custom_data,
                radio.table.as_deref(),
                radio.vanilla_requests.is_some(),
                radio.fallback_source.as_deref().map(|r| r.0),
                &mut commands,
            );
            if !granted {
                return Err(CommandFailure(Text::text(
                    "Нет свободного слота в инвентаре",
                )));
            }
            let label = match item_id {
                ITEM_ID_EW_JAMMER_DOME => "Купол РЭБ",
                _ => "Тактическая рация",
            };
            output.success(
                &call.invocation,
                format!("Выдано снаряжение: {label}").into_text(),
                Feedback::Source,
            );
            Ok(1)
        }
        S0Branch::GiveMedkit => {
            let Some(session) = caller_session else {
                return Err(CommandFailure::failed());
            };
            let Some((p_entity, _, _, _, _, slots, game_mode)) = world
                .players
                .iter()
                .find(|(_, o, _, _, _, _, _)| o.0 == session)
            else {
                return Err(CommandFailure::failed());
            };
            let Some(slots) = slots else {
                return Err(CommandFailure(Text::text("Инвентарь игрока недоступен")));
            };
            let granted = give_full_medkit(
                p_entity,
                slots,
                game_mode,
                radio.table.as_deref(),
                radio.vanilla_requests.is_some(),
                radio.fallback_source.as_deref().map(|r| r.0),
                &mut commands,
            );
            if granted == 0 {
                return Err(CommandFailure(Text::text(
                    "Нет свободных слотов в инвентаре для меднабора",
                )));
            }
            output.success(
                &call.invocation,
                format!("Выдан полевой меднабор и пайки ({granted}/16 предметов)").into_text(),
                Feedback::Source,
            );
            Ok(granted as i32)
        }
        S0Branch::GiveWeapons => {
            let Some(session) = caller_session else {
                return Err(CommandFailure::failed());
            };
            let Some((p_entity, _, _, _, _, slots, game_mode)) = world
                .players
                .iter()
                .find(|(_, o, _, _, _, _, _)| o.0 == session)
            else {
                return Err(CommandFailure::failed());
            };
            let Some(slots) = slots else {
                return Err(CommandFailure(Text::text("Инвентарь игрока недоступен")));
            };
            let fallback_registry;
            let catalog = match radio.weapon_registry.as_deref() {
                Some(reg) => reg.catalog(),
                None => {
                    fallback_registry = WeaponServerRegistry::load_default();
                    fallback_registry.catalog()
                }
            };
            let granted = give_weapons_loadout(
                p_entity,
                slots,
                game_mode,
                catalog,
                radio.table.as_deref(),
                radio.vanilla_requests.is_some(),
                radio.fallback_source.as_deref().map(|r| r.0),
                &mut commands,
            );
            if granted == 0 {
                return Err(CommandFailure(Text::text(
                    "Нет свободных слотов в инвентаре для комплекта вооружения",
                )));
            }
            output.success(
                &call.invocation,
                format!("Выдан комплект стрелкового оружия и обвесов ({granted} предметов)")
                    .into_text(),
                Feedback::Source,
            );
            Ok(granted as i32)
        }
        S0Branch::GiveWeapon(weapon_id) => {
            let Some(session) = caller_session else {
                return Err(CommandFailure::failed());
            };
            let Some((p_entity, _, _, _, _, slots, game_mode)) = world
                .players
                .iter()
                .find(|(_, o, _, _, _, _, _)| o.0 == session)
            else {
                return Err(CommandFailure::failed());
            };
            let Some(slots) = slots else {
                return Err(CommandFailure(Text::text("Инвентарь игрока недоступен")));
            };
            let fallback_registry;
            let catalog = match radio.weapon_registry.as_deref() {
                Some(reg) => reg.catalog(),
                None => {
                    fallback_registry = WeaponServerRegistry::load_default();
                    fallback_registry.catalog()
                }
            };
            let granted = give_single_weapon_kit(
                p_entity,
                weapon_id,
                slots,
                game_mode,
                catalog,
                radio.table.as_deref(),
                radio.vanilla_requests.is_some(),
                radio.fallback_source.as_deref().map(|r| r.0),
                &mut commands,
            );
            if granted == 0 {
                return Err(CommandFailure(Text::text(
                    "Нет свободных слотов в инвентаре для оружия",
                )));
            }
            output.success(
                &call.invocation,
                format!("Выдан комплект {weapon_id} ({granted} предметов)").into_text(),
                Feedback::Source,
            );
            Ok(granted as i32)
        }
        S0Branch::GiveGear => {
            let Some(session) = caller_session else {
                return Err(CommandFailure::failed());
            };
            let Some((p_entity, _, _, _, _, slots, game_mode)) = world
                .players
                .iter()
                .find(|(_, o, _, _, _, _, _)| o.0 == session)
            else {
                return Err(CommandFailure::failed());
            };
            let Some(slots) = slots else {
                return Err(CommandFailure(Text::text("Инвентарь игрока недоступен")));
            };
            let granted = give_tactical_gear_loadout(
                p_entity,
                slots,
                game_mode,
                radio.table.as_deref(),
                radio.vanilla_requests.is_some(),
                radio.fallback_source.as_deref().map(|r| r.0),
                &mut commands,
            );
            if granted == 0 {
                return Err(CommandFailure(Text::text(
                    "Нет свободных слотов в инвентаре для тактического снаряжения",
                )));
            }
            output.success(
                &call.invocation,
                format!("Выдан комплект бронезащиты, плит и рюкзаков ({granted}/10 предметов)")
                    .into_text(),
                Feedback::Source,
            );
            Ok(granted as i32)
        }
        S0Branch::MedPreset {
            target_npc,
            effect,
            zone,
            severity,
        } => {
            let Some(session) = caller_session else {
                return Err(CommandFailure::failed());
            };
            let target_zone = zone.and_then(parse_body_zone).unwrap_or(BodyZone::RightArm);
            let sev = match severity {
                Some(node) => context
                    .opt(
                        &call.invocation,
                        ArgumentHandle::<FloatArgument>::from(node),
                    )?
                    .unwrap_or(0.55)
                    .clamp(0.1, 1.0),
                None => 0.55,
            };

            if target_npc {
                let caller_pos = world
                    .players
                    .iter()
                    .find(|(_, o, _, _, _, _, _)| o.0 == session)
                    .map(|(_, _, tf, _, _, _, _)| {
                        glam::DVec3::new(tf.translation.x, tf.translation.y, tf.translation.z)
                    })
                    .ok_or_else(CommandFailure::failed)?;
                let mut best_ent = None;
                let mut best_d2 = 8.0_f64 * 8.0_f64;
                for (ent, npc) in &world.npcs {
                    let d2 = (npc.pos - caller_pos).length_squared();
                    if d2 <= best_d2 {
                        best_d2 = d2;
                        best_ent = Some(ent);
                    }
                }
                let Some(npc_ent) = best_ent else {
                    return Err(CommandFailure(Text::text(
                        "Рядом (<= 8 м) нет тестового НПС",
                    )));
                };
                if let Ok((_, mut npc)) = world.npcs.get_mut(npc_ent) {
                    apply_debug_med_effect_to_npc(&mut npc, effect, target_zone, sev);
                }
                output.success(
                    &call.invocation,
                    format!("Применено `{effect}` на ближайшего НПС ({target_zone:?})").into_text(),
                    Feedback::Source,
                );
                return Ok(1);
            }

            let mut applied = false;
            for (p_entity, owner, _, _, mut med, _, gm) in &mut world.players {
                if owner.0 != session {
                    continue;
                }
                if crate::medical_plugin::is_invulnerable_gamemode(gm) && effect != "heal" {
                    return Err(CommandFailure(Text::text(
                        "В режиме Creative/Spectator мед-состояние не применяется к себе — переключитесь на /gamemode survival или используйте /s0 med npc",
                    )));
                }
                let posture = apply_debug_med_effect(&mut med.0, effect, target_zone, sev);
                if let Some(p) = posture {
                    commands.entity(p_entity).insert(p);
                }
                let net_id = player_network_id(owner.0) as u32;
                broadcast_sector0(
                    &mut world.packets,
                    sessions.iter().copied(),
                    &ServerMessage::MedicalState(build_medical_state_msg(net_id, &med.0)),
                );
                send_sector0_to_player(
                    &mut world.packets,
                    owner.0,
                    &ServerMessage::MedicalDetailedState(build_detailed_state_msg(
                        net_id,
                        &med.0,
                        posture.unwrap_or(PlayerPostureState::Normal),
                        0.0,
                    )),
                );
                applied = true;
                break;
            }
            if !applied {
                return Err(CommandFailure::failed());
            }
            output.success(
                &call.invocation,
                format!("Применено мед-состояние `{effect}` ({target_zone:?}, {sev:.2})")
                    .into_text(),
                Feedback::Source,
            );
            Ok(1)
        }
        S0Branch::RadioTestTx => {
            let Some(radio_state) = radio.radio_state.as_deref_mut() else {
                return Err(CommandFailure(Text::text(
                    "Радиосистема не инициализирована",
                )));
            };
            let freq_mhz = context.arg(&call.invocation, call.command.radio_freq_mhz)?;
            if !freq_mhz.is_finite() {
                return Err(CommandFailure(Text::text("Некорректная частота")));
            }
            let freq_khz = (f64::from(freq_mhz) * 1000.0).round() as u32;
            if !is_valid_freq_khz(freq_khz) {
                return Err(CommandFailure(Text::text(
                    "Частота должна быть в диапазоне 30.0..108.0 МГц",
                )));
            }
            let pos = caller_session
                .and_then(|s| world.players.iter().find(|(_, o, _, _, _, _, _)| o.0 == s))
                .map_or_else(
                    || {
                        let base = glam::DVec3::from_array(PLAYER_ABRAMS_SPAWN);
                        glam::DVec3::new(base.x, base.y + 1.5, base.z)
                    },
                    |(_, _, tf, _, _, _, _)| {
                        glam::DVec3::new(tf.translation.x, tf.translation.y + 1.5, tf.translation.z)
                    },
                );
            let _ = radio_state.set_test_tx(freq_khz, pos);
            output.success(
                &call.invocation,
                format!(
                    "Тестовый радиомаяк запущен на {:.1} МГц ({:.1}, {:.1}, {:.1})",
                    f64::from(freq_khz) / 1000.0,
                    pos.x,
                    pos.y,
                    pos.z
                )
                .into_text(),
                Feedback::SourceAndOperators,
            );
            Ok(freq_khz as i32)
        }
        S0Branch::RadioTestTxStop => {
            let Some(radio_state) = radio.radio_state.as_deref_mut() else {
                return Err(CommandFailure(Text::text(
                    "Радиосистема не инициализирована",
                )));
            };
            let freq_mhz = context.arg(&call.invocation, call.command.radio_freq_mhz)?;
            let freq_khz = (f64::from(freq_mhz) * 1000.0).round() as u32;
            if !radio_state.stop_test_tx(freq_khz) {
                return Err(CommandFailure(Text::text(format!(
                    "Нет активного маяка на {:.1} МГц",
                    f64::from(freq_khz) / 1000.0
                ))));
            }
            output.success(
                &call.invocation,
                format!(
                    "Тестовый радиомаяк на {:.1} МГц остановлен",
                    f64::from(freq_khz) / 1000.0
                )
                .into_text(),
                Feedback::SourceAndOperators,
            );
            Ok(1)
        }
        S0Branch::RadioTestTxStopAll => {
            let Some(radio_state) = radio.radio_state.as_deref_mut() else {
                return Err(CommandFailure(Text::text(
                    "Радиосистема не инициализирована",
                )));
            };
            let removed = radio_state.clear_test_tx();
            output.success(
                &call.invocation,
                format!("Остановлено тестовых маяков: {removed}").into_text(),
                Feedback::SourceAndOperators,
            );
            Ok(removed as i32)
        }
        S0Branch::RadioStatus => {
            let Some(radio_state) = radio.radio_state.as_deref() else {
                return Err(CommandFailure(Text::text(
                    "Радиосистема не инициализирована",
                )));
            };
            let (jam_active, jam_total) = radio
                .jammer_registry
                .as_deref()
                .map_or((0, 0), EwJammerRegistry::status_summary);
            let test_tx_count = radio_state.active_test_tx().len();
            let status_text = if let Some(st) = radio_state.udp_status() {
                let tracks_88 = st
                    .stations
                    .iter()
                    .find(|s| s.freq_khz == STATION_88_KHZ)
                    .map_or(0, |s| s.track_count);
                let station_list = st
                    .stations
                    .iter()
                    .map(|s| {
                        let mode = if s.using_beacon {
                            "маяк"
                        } else {
                            "треки"
                        };
                        format!(
                            "{:.1} МГц({}:{})",
                            f64::from(s.freq_khz) / 1000.0,
                            mode,
                            s.track_count
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                format!(
                    "UDP:{}, сессий:{}(привязано:{}), 88.0 треков:{tracks_88}, станции:[{station_list}], test_tx:{test_tx_count}, РЭБ:{jam_active}/{jam_total}",
                    st.udp_port, st.active_sessions, st.bound_clients
                )
            } else {
                format!("UDP:отключён, test_tx:{test_tx_count}, РЭБ:{jam_active}/{jam_total}")
            };
            output.success(&call.invocation, status_text.into_text(), Feedback::Source);
            Ok(1)
        }
        S0Branch::UavGive | S0Branch::UavGivePreset { .. } => {
            let (raw_item, count_arg) = match call.branch {
                S0Branch::UavGivePreset { item_id, count } => (
                    item_id.to_owned(),
                    ArgumentHandle::<IntegerArgument>::from(count),
                ),
                _ => (
                    context
                        .arg(&call.invocation, call.command.uav_give_item)?
                        .chars()
                        .collect(),
                    call.command.uav_give_count,
                ),
            };
            let Some(canonical) = canonical_equipment_id(&raw_item) else {
                let avail = ALL_EQUIPMENT_ITEM_IDS.join(", ");
                return Err(CommandFailure(Text::text(format!(
                    "Неизвестный предмет экипировки `{raw_item}`, доступно: {avail}"
                ))));
            };
            let count_i32 = context.opt(&call.invocation, count_arg)?.unwrap_or(1);
            let count = u8::try_from(count_i32).unwrap_or(1).clamp(1, 64);
            let Some(session) = caller_session else {
                return Err(CommandFailure::failed());
            };
            let Some((p_entity, _, _, _, _, slots, game_mode)) = world
                .players
                .iter()
                .find(|(_, o, _, _, _, _, _)| o.0 == session)
            else {
                return Err(CommandFailure::failed());
            };
            let Some(slots) = slots else {
                return Err(CommandFailure(Text::text("Инвентарь игрока недоступен")));
            };
            let granted = give_equipment_item_with_count(
                p_entity,
                canonical,
                count,
                None,
                true,
                slots,
                game_mode,
                &radio.custom_data,
                Some(&radio.counts),
                radio.table.as_deref(),
                radio.vanilla_requests.is_some(),
                radio.fallback_source.as_deref().map(|r| r.0),
                &mut commands,
            );
            if !granted {
                return Err(CommandFailure(Text::text(
                    "Недостаточно свободных слотов в инвентаре",
                )));
            }
            let label = equipment_display_name(canonical);
            output.success(
                &call.invocation,
                format!("Выдано снаряжение: {label} x{count}").into_text(),
                Feedback::Source,
            );
            Ok(i32::from(count))
        }
        S0Branch::UavSpawnLauncher(spec_id) => {
            let (Some(uav_reg), Some(uav_cat)) = (
                radio.uav_registry.as_deref_mut(),
                radio.uav_catalog.as_deref(),
            ) else {
                return Err(CommandFailure(Text::text(
                    "Подсистема БПЛА не инициализирована",
                )));
            };
            let (owner_ent, owner_net, pos, yaw) = caller_session
                .and_then(|s| world.players.iter().find(|(_, o, _, _, _, _, _)| o.0 == s))
                .map_or_else(
                    || {
                        (
                            None,
                            0,
                            glam::DVec3::from_array(PLAYER_ABRAMS_SPAWN)
                                + glam::DVec3::new(0.0, 0.0, -6.0),
                            0.0_f32,
                        )
                    },
                    |(pe, o, tf, _, _, _, _)| {
                        let mc_yaw = tf.rotation.yaw().to_radians();
                        let pos = glam::DVec3::new(
                            tf.translation.x - f64::from(mc_yaw.sin()) * 5.0,
                            tf.translation.y,
                            tf.translation.z + f64::from(mc_yaw.cos()) * 5.0,
                        );
                        (
                            Some(pe),
                            player_network_id(o.0) as u32,
                            pos,
                            std::f32::consts::PI - mc_yaw,
                        )
                    },
                );
            let Some(lid) = spawn_launcher_for_command(
                uav_reg,
                uav_cat,
                owner_ent,
                owner_net,
                spec_id,
                pos,
                yaw,
                TEAM_FRIENDLY,
                true,
                &mut world.packets,
                &sessions,
            ) else {
                return Err(CommandFailure::failed());
            };
            let display = uav_cat
                .get_launcher(spec_id)
                .map_or(spec_id, |l| l.display_name.as_str());
            output.success(
                &call.invocation,
                format!("Развёрнута ПУ: {display} #{lid}").into_text(),
                Feedback::Source,
            );
            Ok(lid as i32)
        }
        S0Branch::UavStrike { has_alt } => {
            let (Some(uav_reg), Some(uav_cat)) = (
                radio.uav_registry.as_deref_mut(),
                radio.uav_catalog.as_deref(),
            ) else {
                return Err(CommandFailure(Text::text(
                    "Подсистема БПЛА не инициализирована",
                )));
            };
            let x = f64::from(context.arg(&call.invocation, call.command.uav_strike_x)?);
            let z = f64::from(context.arg(&call.invocation, call.command.uav_strike_z)?);
            let alt = if has_alt {
                context.arg(&call.invocation, call.command.uav_strike_alt)?
            } else {
                120.0
            };
            let (owner_ent, owner_net) = caller_session
                .and_then(|s| world.players.iter().find(|(_, o, _, _, _, _, _)| o.0 == s))
                .map_or((None, 0), |(pe, o, _, _, _, _, _)| {
                    (Some(pe), player_network_id(o.0) as u32)
                });
            let Some(uav_id) = spawn_strike_uav_for_command(
                uav_reg,
                uav_cat,
                owner_ent,
                owner_net,
                TEAM_FRIENDLY,
                [x, z],
                alt,
                f64::from(GROUND_SURFACE_Y),
                &mut world.packets,
                &sessions,
            ) else {
                return Err(CommandFailure(Text::text(
                    "Не удалось запустить ударный БПЛА (лимит активных БПЛА)",
                )));
            };
            output.success(
                &call.invocation,
                format!("Запущен ударный БПЛА #{uav_id} к ({x:.1}, {z:.1}) на высоте {alt:.0} м")
                    .into_text(),
                Feedback::SourceAndOperators,
            );
            Ok(uav_id as i32)
        }
        S0Branch::UavStatus => {
            let Some(uav_reg) = radio.uav_registry.as_deref() else {
                return Err(CommandFailure(Text::text(
                    "Подсистема БПЛА не инициализирована",
                )));
            };
            let active_launchers = uav_reg.launchers.iter().filter(|l| !l.despawned).count();
            let active_uavs = uav_reg.active_uavs.len();
            let live_cams = uav_reg.live_cameras.len();
            let fiber_count = uav_reg
                .active_uavs
                .iter()
                .filter(|u| u.fiber_track.as_ref().is_some_and(|f| !f.snapped))
                .count();
            output.success(
                &call.invocation,
                format!(
                    "БПЛА активных: {active_uavs}, ПУ: {active_launchers}, живых камер: {live_cams}, оптоволокно: {fiber_count}"
                )
                .into_text(),
                Feedback::Source,
            );
            Ok(active_uavs as i32)
        }
        S0Branch::WeatherSet(mode) => {
            let Some(weather_state) = radio.weather_state.as_deref_mut() else {
                return Err(CommandFailure(Text::text(
                    "Подсистема погоды не инициализирована",
                )));
            };
            let sessions: Vec<PlayerSession> = world
                .players
                .iter()
                .map(|(_, o, _, _, _, _, _)| o.0)
                .collect();
            apply_weather_mode(weather_state, mode, &sessions, &mut world.packets);
            output.success(
                &call.invocation,
                format!("Погода установлена: {}", mode.display_name()).into_text(),
                Feedback::SourceAndOperators,
            );
            Ok(1)
        }
        S0Branch::WeatherLightning => {
            let Some(weather_state) = radio.weather_state.as_deref_mut() else {
                return Err(CommandFailure(Text::text(
                    "Подсистема погоды не инициализирована",
                )));
            };
            let strike_pos = caller_session
                .and_then(|s| world.players.iter().find(|(_, o, _, _, _, _, _)| o.0 == s))
                .map(|(_, _, tf, _, _, _, _)| {
                    let yaw = f64::from(tf.rotation.yaw()).to_radians();
                    bevy_math::DVec3::new(
                        tf.translation.x - yaw.sin() * 28.0,
                        tf.translation.y,
                        tf.translation.z + yaw.cos() * 28.0,
                    )
                })
                .unwrap_or_else(|| bevy_math::DVec3::new(0.0, f64::from(GROUND_SURFACE_Y), -28.0));
            let sessions: Vec<PlayerSession> = world
                .players
                .iter()
                .map(|(_, o, _, _, _, _, _)| o.0)
                .collect();
            if !broadcast_lightning_strike(weather_state, strike_pos, &sessions, &mut world.packets)
            {
                return Err(CommandFailure(Text::text("Не удалось создать молнию")));
            }
            output.success(
                &call.invocation,
                format!(
                    "Молния в ({:.1}, {:.1}, {:.1})",
                    strike_pos.x, strike_pos.y, strike_pos.z
                )
                .into_text(),
                Feedback::SourceAndOperators,
            );
            Ok(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcrs_command::{NodeKind, ParseScratch, SuggestionList};
    use mcrs_minecraft_command::{NoLookup, Source, player_tree};
    use mcrs_minecraft_command_engine::{CommandPlugin, CommandTree, SetGraph};

    fn build_s0_graph() -> SetGraph<VanillaCommands> {
        let mut app = App::new();
        app.add_plugins(CommandPlugin::<VanillaCommands>::new());
        app.add_plugins(Sector0CommandsPlugin);
        app.finish();
        app.world()
            .resource::<CommandTree<VanillaCommands>>()
            .graph()
            .clone()
    }

    fn find_literal_child(
        graph: &SetGraph<VanillaCommands>,
        parent: NodeId,
        name: &str,
    ) -> Option<NodeId> {
        let parent_node = graph.node(parent)?;
        parent_node.children().iter().copied().find(|&child| {
            graph
                .node(child)
                .is_some_and(|n| matches!(n.kind(), NodeKind::Literal(lit) if &**lit == name))
        })
    }

    fn literal_children(graph: &SetGraph<VanillaCommands>, parent: NodeId) -> Vec<String> {
        let mut names: Vec<String> = graph
            .node(parent)
            .expect("parent node exists")
            .children()
            .iter()
            .filter_map(|&child| match graph.node(child)?.kind() {
                NodeKind::Literal(lit) => Some(lit.to_string()),
                _ => None,
            })
            .collect();
        names.sort_unstable();
        names
    }

    fn has_argument_child(graph: &SetGraph<VanillaCommands>, parent: NodeId, name: &str) -> bool {
        graph
            .node(parent)
            .expect("parent node exists")
            .children()
            .iter()
            .any(|&child| {
                graph.node(child).is_some_and(|n| {
                    matches!(n.kind(), NodeKind::Argument { name: arg_name, .. } if &**arg_name == name)
                })
            })
    }

    fn suggest(graph: &SetGraph<VanillaCommands>, input: &str) -> Vec<String> {
        let source = Source::new(CommandLevel::Gamemasters, &NoLookup);
        let mut scratch = ParseScratch::default();
        let parse = graph.parse(input, 0, &source, &mut scratch);
        let mut out = Vec::new();
        graph.suggest(&parse, &source, &mut out);
        let list = SuggestionList::build(input, &mut out);
        list.iter()
            .map(|(text, _)| text.chars().collect())
            .collect()
    }

    #[test]
    fn s0_command_tree_registers_vehicle_ammo_and_hit_literals_for_tab_completion() {
        let graph = build_s0_graph();
        let s0 = find_literal_child(&graph, NodeId::ROOT, "s0").expect("/s0 literal registered");
        let spawn = find_literal_child(&graph, s0, "spawn").expect("spawn literal");
        let target = find_literal_child(&graph, s0, "target").expect("target literal");
        let ammo = find_literal_child(&graph, s0, "ammo").expect("ammo literal");
        let hit = find_literal_child(&graph, s0, "hit").expect("hit literal");

        let expected_vehicles: Vec<String> = VehicleCatalog::load_default()
            .available_ids()
            .into_iter()
            .map(str::to_owned)
            .collect();
        assert_eq!(
            expected_vehicles.len(),
            9,
            "expected all 9 vehicles from assets/vehicles"
        );

        assert_eq!(literal_children(&graph, spawn), expected_vehicles);
        assert!(has_argument_child(&graph, spawn, "vehicle_id"));
        assert!(graph.node(spawn).unwrap().command().is_some());

        assert_eq!(literal_children(&graph, target), expected_vehicles);
        assert!(has_argument_child(&graph, target, "vehicle_id"));
        assert!(graph.node(target).unwrap().command().is_some());

        let mut expected_ammo: Vec<String> = [
            "apfsds",
            "heat",
            "he",
            "aphe",
            "rocket",
            "guided_rocket",
            "guided_artillery",
            "smoke",
            "0",
            "1",
            "2",
            "3",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        expected_ammo.sort_unstable();
        assert_eq!(literal_children(&graph, ammo), expected_ammo);
        assert!(has_argument_child(&graph, ammo, "slot_or_id"));

        let mut expected_hit: Vec<String> = [
            "hull_ammo",
            "bustle_ammo",
            "hull_carousel_ammo",
            "engine",
            "transmission",
            "breech",
            "barrel_tube",
            "gunner_optics",
            "left_track",
            "right_track",
            "turret_ring",
            "rocket_pod_main",
            "fire_control_computer",
            "wheel_tire_fl",
            "head",
            "thorax",
            "stomach",
            "left_leg",
            "right_leg",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        expected_hit.sort_unstable();
        assert_eq!(literal_children(&graph, hit), expected_hit);
        assert!(has_argument_child(&graph, hit, "zone_or_part"));
        for hit_target in &expected_hit {
            let lit_id =
                find_literal_child(&graph, hit, hit_target).expect("hit literal registered");
            assert!(
                graph.node(lit_id).unwrap().command().is_some(),
                "/s0 hit {hit_target} must be executable with default damage"
            );
            assert!(
                has_argument_child(&graph, lit_id, "damage"),
                "/s0 hit {hit_target} must accept optional damage float arg"
            );
        }

        // Verify Brigadier suggestions & prefix filtering.
        assert_eq!(suggest(&graph, "s0 spawn "), expected_vehicles);
        assert_eq!(suggest(&graph, "s0 spawn le"), vec!["leopard_2a7v"]);
        assert_eq!(
            suggest(&graph, "s0 spawn leopard_2a7v "),
            vec!["enemy", "friendly"]
        );
        assert_eq!(suggest(&graph, "s0 spawn leopard_2a7v en"), vec!["enemy"]);
        assert_eq!(
            suggest(&graph, "s0 spawn unknown_xyz "),
            vec!["enemy", "friendly"]
        );
        assert_eq!(suggest(&graph, "s0 target "), expected_vehicles);
        assert_eq!(
            suggest(&graph, "s0 target t"),
            vec!["t55am", "t72b3", "t90m_proryv"]
        );
        assert_eq!(suggest(&graph, "s0 ammo "), expected_ammo);
        assert_eq!(suggest(&graph, "s0 hit "), expected_hit);

        // Verify fallback Word args still parse unknown/custom tokens cleanly.
        let source = Source::new(CommandLevel::Gamemasters, &NoLookup);
        let mut scratch = ParseScratch::default();
        for cmd in [
            "s0 spawn",
            "s0 spawn leopard_2a7v",
            "s0 spawn leopard_2a7v enemy",
            "s0 spawn leopard_2a7v friendly",
            "s0 spawn unknown_xyz",
            "s0 spawn unknown_xyz enemy",
            "s0 target",
            "s0 target t90m_proryv",
            "s0 target unknown_xyz",
            "s0 ammo he",
            "s0 ammo 3bm60_apfsds",
            "s0 hit engine",
            "s0 hit engine 200",
            "s0 hit left_arm 30",
        ] {
            let parsed = graph.parse(cmd, 0, &source, &mut scratch);
            assert!(
                parsed.check(&graph).is_ok(),
                "expected `{cmd}` to parse cleanly"
            );
        }

        // Verify DeclareCommands wire tree builds cleanly for OP players.
        let wire_tree = player_tree(&graph, &source).expect("DeclareCommands tree encodes");
        assert!(wire_tree.nodes.len() > 50);
    }

    #[test]
    fn s0_radio_command_tree_registers_subcommands_and_tab_completion() {
        let graph = build_s0_graph();
        let s0 = find_literal_child(&graph, NodeId::ROOT, "s0").expect("/s0 registered");
        let radio = find_literal_child(&graph, s0, "radio").expect("radio literal registered");

        assert_eq!(
            literal_children(&graph, radio),
            vec!["give", "reload", "status", "test_tx"]
        );
        let give = find_literal_child(&graph, radio, "give").expect("give literal");
        assert_eq!(literal_children(&graph, give), vec!["jammer", "radio"]);

        let test_tx = find_literal_child(&graph, radio, "test_tx").expect("test_tx literal");
        assert!(has_argument_child(&graph, test_tx, "freq_mhz"));

        assert_eq!(
            suggest(&graph, "s0 radio "),
            vec!["give", "reload", "status", "test_tx"]
        );
        assert_eq!(suggest(&graph, "s0 radio give "), vec!["jammer", "radio"]);
        assert_eq!(suggest(&graph, "s0 radio test_tx 47.3 "), vec!["stop"]);

        let source = Source::new(CommandLevel::Gamemasters, &NoLookup);
        let mut scratch = ParseScratch::default();
        for cmd in [
            "s0 radio reload",
            "s0 radio give radio",
            "s0 radio give jammer",
            "s0 radio test_tx 47.3",
            "s0 radio test_tx 47.3 stop",
            "s0 radio test_tx stop",
            "s0 radio status",
        ] {
            let parsed = graph.parse(cmd, 0, &source, &mut scratch);
            assert!(
                parsed.check(&graph).is_ok(),
                "expected `{cmd}` to parse cleanly"
            );
        }
    }

    #[test]
    fn s0_uav_give_command_tree_registers_all_items_and_count() {
        let graph = build_s0_graph();
        let s0 = find_literal_child(&graph, NodeId::ROOT, "s0").expect("/s0 registered");
        let uav = find_literal_child(&graph, s0, "uav").expect("uav literal registered");
        let give = find_literal_child(&graph, uav, "give").expect("give literal registered");

        let mut expected: Vec<String> = ALL_EQUIPMENT_ITEM_IDS
            .iter()
            .map(|&s| s.to_owned())
            .collect();
        expected.sort_unstable();
        assert_eq!(literal_children(&graph, give), expected);
        assert!(has_argument_child(&graph, give, "item_id"));
        assert_eq!(suggest(&graph, "s0 uav give "), expected);

        let source = Source::new(CommandLevel::Gamemasters, &NoLookup);
        let mut scratch = ParseScratch::default();
        for cmd in [
            "s0 uav give m67_frag_grenade",
            "s0 uav give m67_frag_grenade 4",
            "s0 uav give f1_frag_grenade 2",
            "s0 uav give fpv_goggles",
            "s0 uav give uav_battery 3",
            "s0 uav give unknown_xyz",
            "s0 uav spawn_launcher shahed",
            "s0 uav spawn_launcher lancet",
            "s0 uav strike 0 -40",
            "s0 uav strike 0 -40 120",
            "s0 uav status",
        ] {
            let parsed = graph.parse(cmd, 0, &source, &mut scratch);
            assert!(
                parsed.check(&graph).is_ok(),
                "expected `{cmd}` to parse cleanly"
            );
        }
        assert_eq!(
            suggest(&graph, "s0 uav "),
            vec!["give", "spawn_launcher", "status", "strike"]
        );
        assert_eq!(
            suggest(&graph, "s0 uav spawn_launcher "),
            vec!["lancet", "shahed"]
        );
    }

    #[test]
    fn s0_med_command_tree_parses_direct_severity_and_zone_variants() {
        let graph = build_s0_graph();
        let source = Source::new(CommandLevel::Gamemasters, &NoLookup);
        let mut scratch = ParseScratch::default();
        for cmd in [
            "s0 give_medkit",
            "s0 give_weapons",
            "s0 give_gear",
            "s0 weather clear",
            "s0 weather rain",
            "s0 weather thunder",
            "s0 weather lightning",
            "s0 med self tox",
            "s0 med self tox 0.9",
            "s0 med self light_bleed right_arm 0.4",
            "s0 med npc heavy_bleed left_leg",
            "s0 med self knockdown",
            "s0 med self heal",
        ] {
            let parsed = graph.parse(cmd, 0, &source, &mut scratch);
            assert!(
                parsed.check(&graph).is_ok(),
                "expected `{cmd}` to parse cleanly"
            );
        }
    }

    #[test]
    fn s0_npc_ai_subcommands_register_tab_complete_and_parse() {
        let graph = build_s0_graph();
        let s0 = find_literal_child(&graph, NodeId::ROOT, "s0").expect("/s0 registered");
        let npc = find_literal_child(&graph, s0, "npc").expect("npc literal registered");

        for sub in ["profile", "skirmish", "stress", "debug"] {
            assert!(
                find_literal_child(&graph, npc, sub).is_some(),
                "/s0 npc {sub} must be registered"
            );
        }

        assert_eq!(
            suggest(&graph, "s0 npc profile "),
            vec!["army", "bandit", "rusher", "specops"]
        );
        assert_eq!(
            suggest(&graph, "s0 npc profile army "),
            vec!["bandit", "enemy", "friendly", "pmc"]
        );
        assert_eq!(
            suggest(&graph, "s0 npc skirmish "),
            vec!["army", "bandit", "rusher", "specops"]
        );
        assert_eq!(
            suggest(&graph, "s0 npc skirmish army "),
            vec!["army", "bandit", "rusher", "specops"]
        );
        assert_eq!(
            suggest(&graph, "s0 npc stress 100 "),
            vec!["army", "bandit", "rusher", "specops"]
        );

        let source = Source::new(CommandLevel::Gamemasters, &NoLookup);
        let mut scratch = ParseScratch::default();
        for cmd in [
            "s0 npc profile bandit",
            "s0 npc profile army friendly",
            "s0 npc profile specops pmc",
            "s0 npc profile rusher scav",
            "s0 npc profile custom_profile",
            "s0 npc profile custom_profile enemy",
            "s0 npc profile custom_profile ally",
            "s0 npc skirmish army specops 10",
            "s0 npc skirmish bandit rusher 4",
            "s0 npc skirmish army custom_b 6",
            "s0 npc skirmish custom_a custom_b 5",
            "s0 npc stress 100",
            "s0 npc stress 100 army",
            "s0 npc stress 150 specops",
            "s0 npc stress 50 custom_bot",
            "s0 npc debug",
        ] {
            let parsed = graph.parse(cmd, 0, &source, &mut scratch);
            assert!(
                parsed.check(&graph).is_ok(),
                "expected `{cmd}` to parse cleanly"
            );
        }

        for bad_cmd in [
            "s0 npc skirmish army specops 0",
            "s0 npc skirmish army specops 33",
            "s0 npc stress 0",
            "s0 npc stress 257",
        ] {
            let parsed = graph.parse(bad_cmd, 0, &source, &mut scratch);
            assert!(
                parsed.check(&graph).is_err(),
                "expected out-of-range `{bad_cmd}` to be rejected"
            );
        }
    }
}
