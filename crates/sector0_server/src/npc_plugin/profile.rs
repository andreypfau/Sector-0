//! Data-driven faction/archetype profiles (`assets/ai/profiles/*.json` + built-in defaults)
//! and multi-faction hostility rules for Sector-0 tactical NPCs.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use bevy_ecs::prelude::Resource;
use sector0_protocol::messages::{
    MAX_NPC_SKIN_VISUAL, NPC_SKIN_VISUAL_BANDIT, NPC_SKIN_VISUAL_DEFAULT,
    NPC_SKIN_VISUAL_NATO_PMC, NPC_SKIN_VISUAL_RU_RATNIK,
};
use serde::{Deserialize, Serialize};

use crate::intel_plugin::{TEAM_BANDIT, TEAM_ENEMY, TEAM_FRIENDLY, TEAM_NEUTRAL, TEAM_PMC};

use super::{NpcAiRole, NpcArmorPreset, NpcWeaponPreset, RagdollNpc};

/// Raised world cap for live tactical NPCs across 10 hotspots (network batches still chunk at 32).
pub const MAX_WORLD_NPCS: usize = 256;

const EMBEDDED_PROFILE_JSONS: &[(&str, &str)] = &[
    ("army", include_str!("../../../../assets/ai/profiles/army.json")),
    (
        "bandit",
        include_str!("../../../../assets/ai/profiles/bandit.json"),
    ),
    (
        "specops",
        include_str!("../../../../assets/ai/profiles/specops.json"),
    ),
    (
        "rusher",
        include_str!("../../../../assets/ai/profiles/rusher.json"),
    ),
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PerceptionProfile {
    pub vision_range_m: f64,
    pub fov_unalerted_cos: f32,
    pub fov_alerted_cos: f32,
    pub reaction_min_s: f32,
    pub reaction_max_s: f32,
    pub has_nvg: bool,
    pub hearing_mult: f32,
    pub memory_s: f32,
}

impl Default for PerceptionProfile {
    fn default() -> Self {
        Self {
            vision_range_m: 44.0,
            fov_unalerted_cos: 0.42,
            fov_alerted_cos: -0.25,
            reaction_min_s: 0.42,
            reaction_max_s: 0.62,
            has_nvg: false,
            hearing_mult: 1.0,
            memory_s: 16.0,
        }
    }
}

const DEFAULT_AIM_SETTLE_S: f32 = 0.28;

fn default_aim_settle_s() -> f32 {
    DEFAULT_AIM_SETTLE_S
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarksmanshipProfile {
    pub spread_mult: f32,
    pub burst_min: u8,
    pub burst_max: u8,
    pub burst_pause_min_s: f32,
    pub burst_pause_max_s: f32,
    pub suppressed_weapon: bool,
    pub target_lead_skill: f32,
    #[serde(default = "default_aim_settle_s")]
    pub aim_settle_s: f32,
}

impl Default for MarksmanshipProfile {
    fn default() -> Self {
        Self {
            spread_mult: 1.0,
            burst_min: 3,
            burst_max: 5,
            burst_pause_min_s: 0.55,
            burst_pause_max_s: 1.05,
            suppressed_weapon: false,
            target_lead_skill: 0.5,
            aim_settle_s: DEFAULT_AIM_SETTLE_S,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NpcMedKitSpec {
    pub bandages: u8,
    pub tourniquets: u8,
    pub painkillers: u8,
    pub ifaks: u8,
    pub splints: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NpcGrenadeKitSpec {
    pub frag_count: u8,
    pub frag_id: String,
    pub smoke_count: u8,
    pub smoke_id: String,
    pub throw_cooldown_s: f32,
}

const DEFAULT_FRAG_GRENADE_ID: &str = "f1_frag_grenade";
const DEFAULT_SMOKE_GRENADE_ID: &str = "rdg2_smoke_grenade";

impl Default for NpcGrenadeKitSpec {
    fn default() -> Self {
        Self {
            frag_count: 0,
            frag_id: DEFAULT_FRAG_GRENADE_ID.to_owned(),
            smoke_count: 0,
            smoke_id: DEFAULT_SMOKE_GRENADE_ID.to_owned(),
            throw_cooldown_s: 14.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NpcLoadoutEntry {
    pub armor: String,
    pub weapon: String,
    #[serde(default)]
    pub ammo: Option<String>,
    pub sidearm: Option<String>,
    pub role: Option<String>,
    pub weight: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NpcBrainProfile {
    pub id: String,
    pub display_ru: String,
    pub default_team_id: u8,
    pub hostile_team_mask: u32,
    pub skin_visual_id: u8,
    pub voice_bank: String,
    pub courage: f32,
    pub aggression: f32,
    pub cover_discipline: f32,
    pub flank_willingness: f32,
    pub max_repeat_peeks: u8,
    pub has_flashlight: bool,
    pub walk_speed_mps: f32,
    pub sprint_speed_mps: f32,
    pub perception: PerceptionProfile,
    pub marksmanship: MarksmanshipProfile,
    pub medkit: NpcMedKitSpec,
    pub grenades: NpcGrenadeKitSpec,
    pub loadouts: Vec<NpcLoadoutEntry>,
}

/// Default faction hostility bitmask `(1u32 << team_id)` for standard Sector-0 teams.
#[must_use]
pub fn team_hostile_mask_default(team_id: u8) -> u32 {
    let bit = |t: u8| 1_u32 << u32::from(t.min(31));
    match team_id {
        TEAM_FRIENDLY => bit(TEAM_ENEMY) | bit(TEAM_BANDIT) | bit(TEAM_PMC),
        TEAM_ENEMY => bit(TEAM_FRIENDLY) | bit(TEAM_BANDIT) | bit(TEAM_PMC),
        TEAM_BANDIT => bit(TEAM_FRIENDLY) | bit(TEAM_ENEMY) | bit(TEAM_PMC),
        TEAM_PMC => bit(TEAM_FRIENDLY) | bit(TEAM_ENEMY) | bit(TEAM_BANDIT),
        _ => 0,
    }
}

/// Parses a user-facing team/faction token into a Sector-0 `TEAM_*` constant.
#[must_use]
pub fn parse_team_name(raw: &str) -> Option<u8> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "friendly" | "ally" => Some(TEAM_FRIENDLY),
        "enemy" | "hostile" | "ru" => Some(TEAM_ENEMY),
        "bandit" | "scav" => Some(TEAM_BANDIT),
        "pmc" | "nato" | "specops" => Some(TEAM_PMC),
        "neutral" => Some(TEAM_NEUTRAL),
        _ => None,
    }
}

#[inline]
fn clamp_finite_f32(v: f32, lo: f32, hi: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v.clamp(lo, hi)
    } else {
        fallback.clamp(lo, hi)
    }
}

#[inline]
fn clamp_finite_f64(v: f64, lo: f64, hi: f64, fallback: f64) -> f64 {
    if v.is_finite() {
        v.clamp(lo, hi)
    } else {
        fallback.clamp(lo, hi)
    }
}

#[inline]
fn armor_gear_kg(preset: NpcArmorPreset) -> f32 {
    match preset {
        NpcArmorPreset::None => 0.0,
        NpcArmorPreset::Helmet => 1.5,
        NpcArmorPreset::Light => 6.8,
        NpcArmorPreset::Medium => 11.5,
        NpcArmorPreset::Heavy => 16.5,
    }
}

#[inline]
fn weapon_gear_kg(preset: NpcWeaponPreset) -> f32 {
    match preset {
        NpcWeaponPreset::None => 0.0,
        NpcWeaponPreset::Glock17 | NpcWeaponPreset::Deagle => 1.2,
        NpcWeaponPreset::Ak12 | NpcWeaponPreset::M4a1 => 4.2,
        NpcWeaponPreset::Svds | NpcWeaponPreset::Awm => 6.4,
    }
}

impl NpcBrainProfile {
    /// Clamps all profile scalars and ranges to finite, safe gameplay bounds.
    #[must_use]
    pub fn sanitized(mut self) -> Self {
        self.id = self.id.trim().to_ascii_lowercase();
        self.skin_visual_id = self.skin_visual_id.min(MAX_NPC_SKIN_VISUAL);
        self.courage = clamp_finite_f32(self.courage, 0.0, 1.0, 0.55);
        self.aggression = clamp_finite_f32(self.aggression, 0.0, 1.0, 0.55);
        self.cover_discipline = clamp_finite_f32(self.cover_discipline, 0.0, 1.0, 0.60);
        self.flank_willingness = clamp_finite_f32(self.flank_willingness, 0.0, 1.0, 0.50);
        self.max_repeat_peeks = self.max_repeat_peeks.clamp(1, 10);
        self.walk_speed_mps = clamp_finite_f32(self.walk_speed_mps, 1.0, 6.0, 2.85);
        self.sprint_speed_mps = clamp_finite_f32(
            self.sprint_speed_mps,
            self.walk_speed_mps,
            8.0,
            4.95_f32.max(self.walk_speed_mps),
        );

        self.perception.vision_range_m =
            clamp_finite_f64(self.perception.vision_range_m, 8.0, 160.0, 44.0);
        self.perception.fov_unalerted_cos =
            clamp_finite_f32(self.perception.fov_unalerted_cos, -1.0, 1.0, 0.42);
        self.perception.fov_alerted_cos =
            clamp_finite_f32(self.perception.fov_alerted_cos, -1.0, 1.0, -0.25);
        self.perception.reaction_min_s =
            clamp_finite_f32(self.perception.reaction_min_s, 0.05, 2.0, 0.42);
        self.perception.reaction_max_s = clamp_finite_f32(
            self.perception.reaction_max_s,
            self.perception.reaction_min_s,
            3.0,
            0.62_f32.max(self.perception.reaction_min_s),
        );
        self.perception.hearing_mult =
            clamp_finite_f32(self.perception.hearing_mult, 0.1, 3.0, 1.0);
        self.perception.memory_s = clamp_finite_f32(self.perception.memory_s, 2.0, 60.0, 16.0);

        self.marksmanship.spread_mult =
            clamp_finite_f32(self.marksmanship.spread_mult, 0.3, 3.5, 1.0);
        self.marksmanship.burst_min = self.marksmanship.burst_min.clamp(1, 20);
        self.marksmanship.burst_max = self
            .marksmanship
            .burst_max
            .clamp(self.marksmanship.burst_min, 30);
        self.marksmanship.burst_pause_min_s =
            clamp_finite_f32(self.marksmanship.burst_pause_min_s, 0.1, 4.0, 0.55);
        self.marksmanship.burst_pause_max_s = clamp_finite_f32(
            self.marksmanship.burst_pause_max_s,
            self.marksmanship.burst_pause_min_s,
            6.0,
            1.05_f32.max(self.marksmanship.burst_pause_min_s),
        );
        self.marksmanship.target_lead_skill =
            clamp_finite_f32(self.marksmanship.target_lead_skill, 0.0, 1.0, 0.5);
        self.marksmanship.aim_settle_s =
            clamp_finite_f32(self.marksmanship.aim_settle_s, 0.05, 1.5, DEFAULT_AIM_SETTLE_S);

        self.grenades.throw_cooldown_s =
            clamp_finite_f32(self.grenades.throw_cooldown_s, 2.0, 60.0, 14.0);
        if self.grenades.frag_id.trim().is_empty() {
            self.grenades.frag_id = DEFAULT_FRAG_GRENADE_ID.to_owned();
        }
        if self.grenades.smoke_id.trim().is_empty() {
            self.grenades.smoke_id = DEFAULT_SMOKE_GRENADE_ID.to_owned();
        }
        self
    }

    /// Checks whether a bot on `my_team` treats `other_team` as hostile (never self or neutral).
    #[must_use]
    pub fn is_hostile_to(&self, my_team: u8, other_team: u8) -> bool {
        if other_team == TEAM_NEUTRAL || other_team == my_team {
            return false;
        }
        let mask = if my_team == self.default_team_id && self.hostile_team_mask != 0 {
            self.hostile_team_mask
        } else {
            team_hostile_mask_default(my_team)
        };
        (mask & (1_u32 << u32::from(other_team.min(31)))) != 0
    }

    /// Applies profile loadout, skin, medkit, grenades, gear mass, and team onto a spawned `RagdollNpc`.
    pub fn apply_to_npc(&self, npc: &mut RagdollNpc, team_override: Option<u8>) {
        npc.profile_id.clone_from(&self.id);
        npc.team_id = team_override.unwrap_or(self.default_team_id);
        npc.skin_visual_id = self.skin_visual_id.min(MAX_NPC_SKIN_VISUAL);

        let mut chosen_armor: Option<NpcArmorPreset> = None;
        let mut chosen_role: Option<NpcAiRole> = None;
        if let Some(entry) = self.pick_loadout(npc.npc_id) {
            if let Some(armor) = NpcArmorPreset::parse(&entry.armor) {
                let (loadout, helmet_vis, vest_vis) = armor.build_loadout_and_visuals();
                npc.armor = loadout;
                npc.helmet_visual_id = helmet_vis;
                npc.vest_visual_id = vest_vis;
                chosen_armor = Some(armor);
            }
            if let Some(weapon) = NpcWeaponPreset::parse(&entry.weapon) {
                npc.weapon_preset = weapon;
                npc.weapon_visual_id = weapon.visual_id();
                npc.ai.mag_rounds = weapon.mag_capacity();
            }
            npc.brain.primary_ammo_id = entry.ammo.clone();
            npc.utility.sidearm_preset = entry
                .sidearm
                .as_deref()
                .and_then(NpcWeaponPreset::parse)
                .filter(|&w| w != NpcWeaponPreset::None);
            chosen_role = entry.role.as_deref().and_then(NpcAiRole::parse);
        } else {
            npc.brain.primary_ammo_id = None;
            npc.utility.sidearm_preset = None;
        }
        npc.ai.aim_settle_s =
            clamp_finite_f32(self.marksmanship.aim_settle_s, 0.05, 1.5, DEFAULT_AIM_SETTLE_S);

        npc.utility.primary_preset = npc.weapon_preset;
        npc.utility.using_sidearm = false;
        npc.ai.role =
            chosen_role.unwrap_or_else(|| NpcAiRole::auto_for(npc.npc_id, npc.weapon_preset));

        npc.utility.bandages = self.medkit.bandages;
        npc.utility.tourniquets = self.medkit.tourniquets;
        npc.utility.painkillers = self.medkit.painkillers;
        npc.utility.ifaks = self.medkit.ifaks;
        npc.utility.splints = self.medkit.splints;
        npc.utility.frag_count = self.grenades.frag_count;
        if self.grenades.frag_id.trim().is_empty() {
            npc.utility.frag_id = DEFAULT_FRAG_GRENADE_ID.to_owned();
        } else {
            npc.utility.frag_id.clone_from(&self.grenades.frag_id);
        }
        npc.utility.smoke_count = self.grenades.smoke_count;
        if self.grenades.smoke_id.trim().is_empty() {
            npc.utility.smoke_id = DEFAULT_SMOKE_GRENADE_ID.to_owned();
        } else {
            npc.utility.smoke_id.clone_from(&self.grenades.smoke_id);
        }

        let throw_cd = clamp_finite_f32(self.grenades.throw_cooldown_s, 2.0, 60.0, 14.0);
        // Short initial stagger prevents freshly spawned squads from throwing grenades on tick 0.
        npc.utility.grenade_cooldown_s =
            if self.grenades.frag_count == 0 && self.grenades.smoke_count == 0 {
                0.0
            } else {
                (throw_cd * 0.25).clamp(0.5, 6.0)
            };

        let armor_kg = chosen_armor.map_or_else(
            || {
                let mut kg = 0.0_f32;
                if npc.armor.helmet.is_some() {
                    kg += 1.5;
                }
                if npc.armor.soft_aramid.is_some() {
                    kg += 5.3;
                }
                if npc.armor.front_plate.is_some() {
                    kg += 2.4;
                }
                if npc.armor.back_plate.is_some() {
                    kg += 2.3;
                }
                kg
            },
            armor_gear_kg,
        );
        let primary_kg = weapon_gear_kg(npc.weapon_preset);
        let sidearm_kg = npc.utility.sidearm_preset.map_or(0.0, weapon_gear_kg);
        let grenade_count = self
            .grenades
            .frag_count
            .saturating_add(self.grenades.smoke_count);
        let med_count = self
            .medkit
            .bandages
            .saturating_add(self.medkit.tourniquets)
            .saturating_add(self.medkit.painkillers)
            .saturating_add(self.medkit.ifaks)
            .saturating_add(self.medkit.splints);
        let kit_kg = f32::from(grenade_count) * 0.45 + f32::from(med_count) * 0.15;
        npc.stamina.total_gear_kg =
            clamp_finite_f32(armor_kg + primary_kg + sidearm_kg + kit_kg, 0.0, 60.0, 12.0);
    }

    #[must_use]
    pub fn pick_loadout(&self, seed: u32) -> Option<&NpcLoadoutEntry> {
        let total: u32 = self.loadouts.iter().map(|l| l.weight.max(1)).sum();
        if total == 0 {
            return None;
        }
        let mut cursor = seed.wrapping_mul(0x9E37_79B9) % total;
        for entry in &self.loadouts {
            let w = entry.weight.max(1);
            if cursor < w {
                return Some(entry);
            }
            cursor -= w;
        }
        self.loadouts.first()
    }
}

#[derive(Resource, Debug, Clone)]
pub struct NpcProfileRegistry {
    profiles: HashMap<String, NpcBrainProfile>,
    fallback_id: String,
}

impl Default for NpcProfileRegistry {
    fn default() -> Self {
        let mut reg = Self {
            profiles: HashMap::new(),
            fallback_id: "army".to_owned(),
        };
        for p in builtin_profiles() {
            let clean = p.sanitized();
            reg.profiles.insert(clean.id.clone(), clean);
        }
        reg
    }
}

impl NpcProfileRegistry {
    fn from_embedded() -> Self {
        let mut reg = Self::default();
        for &(name, raw) in EMBEDDED_PROFILE_JSONS {
            match serde_json::from_str::<NpcBrainProfile>(raw) {
                Ok(profile) if !profile.id.trim().is_empty() => {
                    let clean = profile.sanitized();
                    reg.profiles.insert(clean.id.clone(), clean);
                }
                Ok(_) => {
                    bevy_log::warn!(
                        profile = name,
                        "ignoring embedded NPC AI profile JSON with empty id"
                    );
                }
                Err(err) => {
                    bevy_log::warn!(
                        profile = name,
                        %err,
                        "failed to parse embedded NPC AI profile JSON; keeping built-in fallback"
                    );
                }
            }
        }
        reg
    }

    fn overlay_dir(&mut self, dir: &Path) {
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) != Some("json") {
                    continue;
                }
                match std::fs::read_to_string(&path) {
                    Ok(raw) => match serde_json::from_str::<NpcBrainProfile>(&raw) {
                        Ok(profile) if !profile.id.trim().is_empty() => {
                            let clean = profile.sanitized();
                            self.profiles.insert(clean.id.clone(), clean);
                        }
                        Ok(_) => {
                            bevy_log::warn!(?path, "ignoring NPC AI profile JSON with empty id");
                        }
                        Err(err) => {
                            bevy_log::warn!(
                                ?path,
                                %err,
                                "failed to parse NPC AI profile JSON; keeping built-in fallback"
                            );
                        }
                    },
                    Err(err) => {
                        bevy_log::warn!(?path, %err, "failed to read NPC AI profile JSON");
                    }
                }
            }
        }
    }

    pub fn load_default() -> Self {
        let mut reg = Self::from_embedded();
        let mut candidates: Vec<PathBuf> = Vec::with_capacity(6);
        if let Some(env_dir) = std::env::var_os("SECTOR0_AI_PROFILES_DIR")
            && !env_dir.is_empty()
        {
            candidates.push(PathBuf::from(env_dir));
        }
        candidates.push(PathBuf::from("assets/ai/profiles"));
        candidates.push(PathBuf::from("../assets/ai/profiles"));
        candidates.push(PathBuf::from("../../assets/ai/profiles"));
        if let Some(exe_dir) = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf))
        {
            candidates.push(exe_dir.join("assets/ai/profiles"));
        }
        candidates.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/ai/profiles"));

        if let Some(dir) = candidates.into_iter().find(|p| p.is_dir()) {
            reg.overlay_dir(&dir);
        } else {
            bevy_log::warn!("no NPC AI profiles directory found on disk; using embedded defaults");
        }
        reg
    }

    pub fn load_from_dir(dir: &Path) -> Self {
        let mut reg = Self::from_embedded();
        reg.overlay_dir(dir);
        reg
    }

    #[must_use]
    pub fn get(&self, id: &str) -> Option<&NpcBrainProfile> {
        let key = id.trim().to_ascii_lowercase();
        self.profiles.get(&key)
    }

    #[must_use]
    pub fn get_or_default(&self, id: &str) -> &NpcBrainProfile {
        self.get(id)
            .or_else(|| self.profiles.get(&self.fallback_id))
            .unwrap_or_else(|| {
                static FALLBACK: std::sync::OnceLock<NpcBrainProfile> = std::sync::OnceLock::new();
                FALLBACK.get_or_init(default_army_profile)
            })
    }

    #[must_use]
    pub fn ids(&self) -> Vec<&str> {
        let mut out: Vec<&str> = self.profiles.keys().map(String::as_str).collect();
        out.sort_unstable();
        out
    }
}

fn default_army_profile() -> NpcBrainProfile {
    NpcBrainProfile {
        id: "army".to_owned(),
        display_ru: "Армия".to_owned(),
        default_team_id: TEAM_ENEMY,
        hostile_team_mask: team_hostile_mask_default(TEAM_ENEMY),
        skin_visual_id: NPC_SKIN_VISUAL_RU_RATNIK,
        voice_bank: "ru".to_owned(),
        courage: 0.65,
        aggression: 0.55,
        cover_discipline: 0.72,
        flank_willingness: 0.55,
        max_repeat_peeks: 2,
        has_flashlight: true,
        walk_speed_mps: 2.85,
        sprint_speed_mps: 4.95,
        perception: PerceptionProfile::default(),
        marksmanship: MarksmanshipProfile::default(),
        medkit: NpcMedKitSpec {
            bandages: 2,
            tourniquets: 1,
            painkillers: 1,
            ifaks: 1,
            splints: 0,
        },
        grenades: NpcGrenadeKitSpec {
            frag_count: 1,
            frag_id: DEFAULT_FRAG_GRENADE_ID.to_owned(),
            smoke_count: 0,
            smoke_id: DEFAULT_SMOKE_GRENADE_ID.to_owned(),
            throw_cooldown_s: 14.0,
        },
        loadouts: vec![
            NpcLoadoutEntry {
                armor: "medium".to_owned(),
                weapon: "ak12".to_owned(),
                ammo: Some("545_t".to_owned()),
                sidearm: Some("glock17".to_owned()),
                role: Some("assault".to_owned()),
                weight: 40,
            },
            NpcLoadoutEntry {
                armor: "medium".to_owned(),
                weapon: "ak12".to_owned(),
                ammo: Some("545_t".to_owned()),
                sidearm: Some("glock17".to_owned()),
                role: Some("suppressor".to_owned()),
                weight: 30,
            },
            NpcLoadoutEntry {
                armor: "light".to_owned(),
                weapon: "ak12".to_owned(),
                ammo: Some("545_t".to_owned()),
                sidearm: Some("glock17".to_owned()),
                role: Some("flanker".to_owned()),
                weight: 15,
            },
            NpcLoadoutEntry {
                armor: "medium".to_owned(),
                weapon: "svds".to_owned(),
                ammo: Some("762x54_lps".to_owned()),
                sidearm: Some("glock17".to_owned()),
                role: Some("marksman".to_owned()),
                weight: 15,
            },
        ],
    }
}

fn builtin_profiles() -> Vec<NpcBrainProfile> {
    let army = default_army_profile();
    let bandit = NpcBrainProfile {
        id: "bandit".to_owned(),
        display_ru: "Бандит".to_owned(),
        default_team_id: TEAM_BANDIT,
        hostile_team_mask: team_hostile_mask_default(TEAM_BANDIT),
        skin_visual_id: NPC_SKIN_VISUAL_BANDIT,
        voice_bank: "scav".to_owned(),
        courage: 0.35,
        aggression: 0.50,
        cover_discipline: 0.40,
        flank_willingness: 0.30,
        max_repeat_peeks: 3,
        has_flashlight: false,
        walk_speed_mps: 2.75,
        sprint_speed_mps: 4.80,
        perception: PerceptionProfile {
            vision_range_m: 38.0,
            reaction_min_s: 0.55,
            reaction_max_s: 0.82,
            ..PerceptionProfile::default()
        },
        marksmanship: MarksmanshipProfile {
            spread_mult: 1.28,
            aim_settle_s: 0.32,
            ..MarksmanshipProfile::default()
        },
        medkit: NpcMedKitSpec {
            bandages: 1,
            ..NpcMedKitSpec::default()
        },
        grenades: NpcGrenadeKitSpec::default(),
        loadouts: vec![
            NpcLoadoutEntry {
                armor: "none".to_owned(),
                weapon: "ak12".to_owned(),
                ammo: Some("545_t".to_owned()),
                sidearm: Some("glock17".to_owned()),
                role: Some("assault".to_owned()),
                weight: 45,
            },
            NpcLoadoutEntry {
                armor: "light".to_owned(),
                weapon: "ak12".to_owned(),
                ammo: Some("545_t".to_owned()),
                sidearm: Some("glock17".to_owned()),
                role: Some("flanker".to_owned()),
                weight: 30,
            },
            NpcLoadoutEntry {
                armor: "helmet".to_owned(),
                weapon: "glock17".to_owned(),
                ammo: Some("9x19_pst".to_owned()),
                sidearm: None,
                role: Some("assault".to_owned()),
                weight: 15,
            },
            NpcLoadoutEntry {
                armor: "none".to_owned(),
                weapon: "svds".to_owned(),
                ammo: Some("762x54_lps".to_owned()),
                sidearm: Some("glock17".to_owned()),
                role: Some("marksman".to_owned()),
                weight: 10,
            },
        ],
    };
    let specops = NpcBrainProfile {
        id: "specops".to_owned(),
        display_ru: "Спецназ".to_owned(),
        default_team_id: TEAM_PMC,
        hostile_team_mask: team_hostile_mask_default(TEAM_PMC),
        skin_visual_id: NPC_SKIN_VISUAL_NATO_PMC,
        voice_bank: "usa".to_owned(),
        courage: 0.85,
        aggression: 0.68,
        cover_discipline: 0.88,
        flank_willingness: 0.82,
        max_repeat_peeks: 2,
        has_flashlight: true,
        walk_speed_mps: 3.05,
        sprint_speed_mps: 5.25,
        perception: PerceptionProfile {
            vision_range_m: 54.0,
            reaction_min_s: 0.32,
            reaction_max_s: 0.48,
            has_nvg: true,
            hearing_mult: 1.15,
            memory_s: 22.0,
            ..PerceptionProfile::default()
        },
        marksmanship: MarksmanshipProfile {
            spread_mult: 0.82,
            suppressed_weapon: true,
            target_lead_skill: 0.85,
            aim_settle_s: 0.20,
            ..MarksmanshipProfile::default()
        },
        medkit: NpcMedKitSpec {
            bandages: 2,
            tourniquets: 2,
            painkillers: 2,
            ifaks: 2,
            splints: 1,
        },
        grenades: NpcGrenadeKitSpec {
            frag_count: 2,
            frag_id: "m67_frag_grenade".to_owned(),
            smoke_count: 1,
            smoke_id: DEFAULT_SMOKE_GRENADE_ID.to_owned(),
            throw_cooldown_s: 12.0,
        },
        loadouts: vec![
            NpcLoadoutEntry {
                armor: "heavy".to_owned(),
                weapon: "m4a1".to_owned(),
                ammo: Some("556_m995".to_owned()),
                sidearm: Some("glock17".to_owned()),
                role: Some("flanker".to_owned()),
                weight: 45,
            },
            NpcLoadoutEntry {
                armor: "heavy".to_owned(),
                weapon: "m4a1".to_owned(),
                ammo: Some("556_m995".to_owned()),
                sidearm: Some("glock17".to_owned()),
                role: Some("assault".to_owned()),
                weight: 25,
            },
            NpcLoadoutEntry {
                armor: "medium".to_owned(),
                weapon: "m4a1".to_owned(),
                ammo: Some("556_m995".to_owned()),
                sidearm: Some("glock17".to_owned()),
                role: Some("suppressor".to_owned()),
                weight: 15,
            },
            NpcLoadoutEntry {
                armor: "medium".to_owned(),
                weapon: "awm".to_owned(),
                ammo: Some("338_ap".to_owned()),
                sidearm: Some("glock17".to_owned()),
                role: Some("marksman".to_owned()),
                weight: 15,
            },
        ],
    };
    let rusher = NpcBrainProfile {
        id: "rusher".to_owned(),
        display_ru: "Штурмовик".to_owned(),
        default_team_id: TEAM_ENEMY,
        hostile_team_mask: team_hostile_mask_default(TEAM_ENEMY),
        skin_visual_id: NPC_SKIN_VISUAL_DEFAULT,
        voice_bank: "ru".to_owned(),
        courage: 0.90,
        aggression: 0.92,
        cover_discipline: 0.45,
        flank_willingness: 0.78,
        max_repeat_peeks: 3,
        has_flashlight: true,
        walk_speed_mps: 3.15,
        sprint_speed_mps: 5.45,
        perception: PerceptionProfile {
            vision_range_m: 42.0,
            reaction_min_s: 0.36,
            reaction_max_s: 0.52,
            ..PerceptionProfile::default()
        },
        marksmanship: MarksmanshipProfile {
            spread_mult: 1.08,
            burst_min: 4,
            burst_max: 7,
            aim_settle_s: 0.24,
            ..MarksmanshipProfile::default()
        },
        medkit: NpcMedKitSpec {
            bandages: 1,
            tourniquets: 1,
            painkillers: 1,
            ifaks: 0,
            splints: 0,
        },
        grenades: NpcGrenadeKitSpec {
            frag_count: 1,
            frag_id: "m67_frag_grenade".to_owned(),
            smoke_count: 0,
            smoke_id: DEFAULT_SMOKE_GRENADE_ID.to_owned(),
            throw_cooldown_s: 12.0,
        },
        loadouts: vec![
            NpcLoadoutEntry {
                armor: "medium".to_owned(),
                weapon: "ak12".to_owned(),
                ammo: Some("545_t".to_owned()),
                sidearm: Some("deagle".to_owned()),
                role: Some("assault".to_owned()),
                weight: 50,
            },
            NpcLoadoutEntry {
                armor: "light".to_owned(),
                weapon: "m4a1".to_owned(),
                ammo: Some("556_m856".to_owned()),
                sidearm: Some("glock17".to_owned()),
                role: Some("flanker".to_owned()),
                weight: 30,
            },
            NpcLoadoutEntry {
                armor: "heavy".to_owned(),
                weapon: "ak12".to_owned(),
                ammo: Some("545_t".to_owned()),
                sidearm: Some("deagle".to_owned()),
                role: Some("assault".to_owned()),
                weight: 20,
            },
        ],
    };
    vec![bandit, army, specops, rusher]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn assets_profiles_dir() -> PathBuf {
        [
            PathBuf::from("assets/ai/profiles"),
            PathBuf::from("../../assets/ai/profiles"),
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/ai/profiles"),
        ]
        .into_iter()
        .find(|p| p.is_dir())
        .expect("assets/ai/profiles directory must exist in workspace")
    }

    #[test]
    fn loads_all_four_profile_json_files_from_assets_dir() {
        let dir = assets_profiles_dir();
        for name in ["bandit", "army", "specops", "rusher"] {
            let file_path = dir.join(format!("{name}.json"));
            assert!(file_path.is_file(), "missing profile json {file_path:?}");
            let raw = std::fs::read_to_string(&file_path).expect("read profile json");
            let parsed: NpcBrainProfile =
                serde_json::from_str(&raw).expect("valid NpcBrainProfile json");
            assert_eq!(parsed.id, name);
            assert!(!parsed.loadouts.is_empty(), "{name} must have loadouts");
            for loadout in &parsed.loadouts {
                assert!(
                    NpcArmorPreset::parse(&loadout.armor).is_some(),
                    "invalid armor `{}` in {name}.json",
                    loadout.armor
                );
                assert!(
                    NpcWeaponPreset::parse(&loadout.weapon).is_some(),
                    "invalid weapon `{}` in {name}.json",
                    loadout.weapon
                );
                if let Some(sidearm) = loadout.sidearm.as_deref() {
                    assert!(
                        NpcWeaponPreset::parse(sidearm).is_some(),
                        "invalid sidearm `{sidearm}` in {name}.json"
                    );
                }
                if let Some(role) = loadout.role.as_deref() {
                    assert!(
                        NpcAiRole::parse(role).is_some(),
                        "invalid role `{role}` in {name}.json"
                    );
                }
                assert!(loadout.weight > 0);
            }
        }

        let reg = NpcProfileRegistry::load_from_dir(&dir);
        assert_eq!(reg.ids(), vec!["army", "bandit", "rusher", "specops"]);

        let bandit = reg.get("bandit").expect("bandit profile");
        assert_eq!(bandit.default_team_id, TEAM_BANDIT);
        assert_eq!(bandit.skin_visual_id, NPC_SKIN_VISUAL_BANDIT);
        assert_eq!(bandit.voice_bank, "scav");
        assert!(!bandit.has_flashlight);
        assert_eq!(bandit.medkit.bandages, 1);
        assert_eq!(bandit.grenades.frag_count, 0);

        let army = reg.get("army").expect("army profile");
        assert_eq!(army.default_team_id, TEAM_ENEMY);
        assert_eq!(army.skin_visual_id, NPC_SKIN_VISUAL_RU_RATNIK);
        assert_eq!(army.voice_bank, "ru");
        assert!(army.has_flashlight);
        assert_eq!(army.medkit.bandages, 2);
        assert_eq!(army.medkit.tourniquets, 1);
        assert_eq!(army.medkit.ifaks, 1);
        assert_eq!(army.grenades.frag_count, 1);
        assert_eq!(army.grenades.frag_id, "f1_frag_grenade");

        let specops = reg.get("specops").expect("specops profile");
        assert_eq!(specops.default_team_id, TEAM_PMC);
        assert_eq!(specops.skin_visual_id, NPC_SKIN_VISUAL_NATO_PMC);
        assert_eq!(specops.voice_bank, "usa");
        assert!(specops.has_flashlight);
        assert!(specops.perception.has_nvg);
        assert!(specops.marksmanship.suppressed_weapon);
        assert_eq!(specops.grenades.frag_count, 2);
        assert_eq!(specops.grenades.frag_id, "m67_frag_grenade");
        assert_eq!(specops.grenades.smoke_count, 1);
        assert_eq!(specops.grenades.smoke_id, "rdg2_smoke_grenade");
        assert_eq!(specops.medkit.tourniquets, 2);
        assert_eq!(specops.medkit.ifaks, 2);
        assert_eq!(specops.medkit.splints, 1);

        let rusher = reg.get("rusher").expect("rusher profile");
        assert_eq!(rusher.default_team_id, TEAM_ENEMY);
        assert_eq!(rusher.skin_visual_id, NPC_SKIN_VISUAL_DEFAULT);
        assert!(rusher.has_flashlight);
        assert!(rusher.aggression >= 0.85);
        assert_eq!(rusher.grenades.frag_count, 1);
        assert_eq!(rusher.grenades.frag_id, "m67_frag_grenade");
    }

    #[test]
    fn load_from_dir_falls_back_gracefully_on_missing_or_bad_json() {
        let missing = NpcProfileRegistry::load_from_dir(Path::new(
            "definitely_missing_sector0_profiles_dir",
        ));
        assert_eq!(missing.ids(), vec!["army", "bandit", "rusher", "specops"]);

        let tmp = std::env::temp_dir().join(format!(
            "sector0_profile_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).expect("create temp profile dir");
        std::fs::write(tmp.join("broken.json"), "{ not valid json").expect("write broken json");
        let reg = NpcProfileRegistry::load_from_dir(&tmp);
        let _ = std::fs::remove_dir_all(&tmp);
        assert_eq!(reg.ids(), vec!["army", "bandit", "rusher", "specops"]);
        assert_eq!(reg.get_or_default("unknown_xyz").id, "army");
    }

    #[test]
    fn hostility_matrix_covers_factions_friendly_neutral_and_self() {
        let reg = NpcProfileRegistry::load_from_dir(&assets_profiles_dir());
        let bandit = reg.get("bandit").expect("bandit");
        let army = reg.get("army").expect("army");
        let specops = reg.get("specops").expect("specops");

        let all_teams = [
            TEAM_NEUTRAL,
            TEAM_FRIENDLY,
            TEAM_ENEMY,
            TEAM_BANDIT,
            TEAM_PMC,
        ];
        for t in all_teams {
            assert!(!army.is_hostile_to(t, t), "team {t} must not be hostile to self");
            assert!(
                !army.is_hostile_to(t, TEAM_NEUTRAL),
                "team {t} must not be hostile to neutral"
            );
            assert!(
                !army.is_hostile_to(TEAM_NEUTRAL, t),
                "neutral must not be hostile to team {t}"
            );
        }

        // Bandit vs others
        assert!(bandit.is_hostile_to(TEAM_BANDIT, TEAM_ENEMY));
        assert!(bandit.is_hostile_to(TEAM_BANDIT, TEAM_PMC));
        assert!(bandit.is_hostile_to(TEAM_BANDIT, TEAM_FRIENDLY));
        assert!(!bandit.is_hostile_to(TEAM_BANDIT, TEAM_BANDIT));

        // Army vs others
        assert!(army.is_hostile_to(TEAM_ENEMY, TEAM_BANDIT));
        assert!(army.is_hostile_to(TEAM_ENEMY, TEAM_PMC));
        assert!(army.is_hostile_to(TEAM_ENEMY, TEAM_FRIENDLY));
        assert!(!army.is_hostile_to(TEAM_ENEMY, TEAM_ENEMY));

        // Specops vs others
        assert!(specops.is_hostile_to(TEAM_PMC, TEAM_BANDIT));
        assert!(specops.is_hostile_to(TEAM_PMC, TEAM_ENEMY));
        assert!(specops.is_hostile_to(TEAM_PMC, TEAM_FRIENDLY));
        assert!(!specops.is_hostile_to(TEAM_PMC, TEAM_PMC));

        // Friendly override on an enemy profile switches hostility to standard friendly rules
        assert!(army.is_hostile_to(TEAM_FRIENDLY, TEAM_ENEMY));
        assert!(army.is_hostile_to(TEAM_FRIENDLY, TEAM_BANDIT));
        assert!(army.is_hostile_to(TEAM_FRIENDLY, TEAM_PMC));
        assert!(!army.is_hostile_to(TEAM_FRIENDLY, TEAM_FRIENDLY));
    }

    #[test]
    fn parse_team_name_supports_all_documented_aliases() {
        assert_eq!(parse_team_name("friendly"), Some(TEAM_FRIENDLY));
        assert_eq!(parse_team_name("ALLY"), Some(TEAM_FRIENDLY));
        assert_eq!(parse_team_name(" enemy "), Some(TEAM_ENEMY));
        assert_eq!(parse_team_name("hostile"), Some(TEAM_ENEMY));
        assert_eq!(parse_team_name("HOSTILE"), Some(TEAM_ENEMY));
        assert_eq!(parse_team_name("ru"), Some(TEAM_ENEMY));
        assert_eq!(parse_team_name("bandit"), Some(TEAM_BANDIT));
        assert_eq!(parse_team_name("scav"), Some(TEAM_BANDIT));
        assert_eq!(parse_team_name("pmc"), Some(TEAM_PMC));
        assert_eq!(parse_team_name("NATO"), Some(TEAM_PMC));
        assert_eq!(parse_team_name("specops"), Some(TEAM_PMC));
        assert_eq!(parse_team_name("neutral"), Some(TEAM_NEUTRAL));
        assert_eq!(parse_team_name("unknown"), None);
    }

    #[test]
    fn apply_to_npc_sets_medkit_grenades_skin_weapon_team_and_clamps_floats() {
        let reg = NpcProfileRegistry::load_from_dir(&assets_profiles_dir());
        let specops = reg.get("specops").expect("specops");

        let mut npc = RagdollNpc::new(11, glam::DVec3::new(1.0, 0.0, 2.0), 0.0);
        specops.apply_to_npc(&mut npc, None);

        assert_eq!(npc.profile_id, "specops");
        assert_eq!(npc.team_id, TEAM_PMC);
        assert_eq!(npc.skin_visual_id, NPC_SKIN_VISUAL_NATO_PMC);
        assert_ne!(npc.weapon_preset, NpcWeaponPreset::None);
        assert_eq!(npc.utility.primary_preset, npc.weapon_preset);
        assert_eq!(npc.utility.sidearm_preset, Some(NpcWeaponPreset::Glock17));
        assert_eq!(npc.ai.mag_rounds, npc.weapon_preset.mag_capacity());
        assert_eq!(npc.utility.bandages, 2);
        assert_eq!(npc.utility.tourniquets, 2);
        assert_eq!(npc.utility.painkillers, 2);
        assert_eq!(npc.utility.ifaks, 2);
        assert_eq!(npc.utility.splints, 1);
        assert_eq!(npc.utility.frag_count, 2);
        assert_eq!(npc.utility.frag_id, "m67_frag_grenade");
        assert_eq!(npc.utility.smoke_count, 1);
        assert_eq!(npc.utility.smoke_id, "rdg2_smoke_grenade");
        assert!(npc.utility.grenade_cooldown_s.is_finite() && npc.utility.grenade_cooldown_s > 0.0);
        assert!(npc.stamina.total_gear_kg.is_finite() && npc.stamina.total_gear_kg > 15.0);

        // Team override works cleanly
        specops.apply_to_npc(&mut npc, Some(TEAM_FRIENDLY));
        assert_eq!(npc.team_id, TEAM_FRIENDLY);

        // Non-finite floats in profile are safely clamped on sanitize and apply
        let mut dirty = specops.clone();
        dirty.courage = f32::NAN;
        dirty.walk_speed_mps = -99.0;
        dirty.sprint_speed_mps = f32::INFINITY;
        dirty.perception.vision_range_m = f64::NAN;
        dirty.grenades.throw_cooldown_s = f32::NAN;
        dirty.skin_visual_id = 250;

        dirty.apply_to_npc(&mut npc, None);
        assert!(npc.utility.grenade_cooldown_s.is_finite());
        assert!(npc.stamina.total_gear_kg.is_finite());
        assert!(npc.skin_visual_id <= MAX_NPC_SKIN_VISUAL);

        let clean = dirty.sanitized();
        assert!(clean.courage.is_finite() && (0.0..=1.0).contains(&clean.courage));
        assert!(clean.walk_speed_mps >= 1.0);
        assert!(clean.sprint_speed_mps >= clean.walk_speed_mps && clean.sprint_speed_mps <= 8.0);
        assert!(clean.perception.vision_range_m.is_finite());
        assert!(clean.grenades.throw_cooldown_s.is_finite());
    }

    #[test]
    fn load_default_parses_all_embedded_profiles_and_supports_case_insensitive_lookup() {
        for &(expected_id, raw) in EMBEDDED_PROFILE_JSONS {
            let parsed: NpcBrainProfile =
                serde_json::from_str(raw).expect("embedded NPC profile JSON must parse cleanly");
            assert_eq!(parsed.sanitized().id, expected_id);
        }

        let reg = NpcProfileRegistry::load_default();
        for id in ["army", "bandit", "specops", "rusher"] {
            assert!(reg.get(id).is_some(), "load_default must provide `{id}`");
        }
        assert_eq!(reg.get("Bandit").expect("Bandit").id, "bandit");
        assert_eq!(reg.get("SPECOPS").expect("SPECOPS").id, "specops");
        assert_eq!(reg.get(" Army ").expect("Army").id, "army");
        assert_eq!(reg.get("RuShEr").expect("RuShEr").id, "rusher");
        assert_eq!(reg.get_or_default("SPECOPS").id, "specops");

        let mut mixed = reg.get("bandit").expect("bandit").clone();
        mixed.id = "  Custom_Boss  ".to_owned();
        assert_eq!(mixed.clone().sanitized().id, "custom_boss");

        let tmp = std::env::temp_dir().join(format!(
            "sector0_profile_case_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).expect("create temp dir");
        let raw = serde_json::to_string(&mixed).expect("serialize custom profile");
        std::fs::write(tmp.join("custom_boss.json"), raw).expect("write custom profile");
        let overlaid = NpcProfileRegistry::load_from_dir(&tmp);
        let _ = std::fs::remove_dir_all(&tmp);
        assert_eq!(
            overlaid.get("CUSTOM_BOSS").expect("case-insensitive custom").id,
            "custom_boss"
        );
    }

    #[test]
    fn combat_balance_profiles_define_tuned_reactions_aim_settle_and_ammo_tiers() {
        let reg = NpcProfileRegistry::load_from_dir(&assets_profiles_dir());
        let expected: &[(&str, f32, f32, f32)] = &[
            ("specops", 0.32, 0.48, 0.20),
            ("rusher", 0.36, 0.52, 0.24),
            ("army", 0.42, 0.62, 0.28),
            ("bandit", 0.55, 0.82, 0.32),
        ];
        for &(id, r_min, r_max, settle) in expected {
            let p = reg.get(id).expect("profile exists");
            assert!((p.perception.reaction_min_s - r_min).abs() < 1e-4, "{id} reaction_min_s");
            assert!((p.perception.reaction_max_s - r_max).abs() < 1e-4, "{id} reaction_max_s");
            assert!((p.marksmanship.aim_settle_s - settle).abs() < 1e-4, "{id} aim_settle_s");
            for l in &p.loadouts {
                let ammo = l.ammo.as_deref().expect("loadout ammo configured");
                if id == "specops" {
                    assert!(
                        matches!(ammo, "556_m995" | "338_ap" | "545_bs" | "762x54_snb"),
                        "specops must keep AP ammo, got {ammo}"
                    );
                } else {
                    assert!(
                        matches!(ammo, "545_t" | "556_m856" | "762x54_lps" | "9x19_pst"),
                        "{id} rank-and-file must use standard/tracer ammo, got {ammo}"
                    );
                }
            }
        }
    }
}
