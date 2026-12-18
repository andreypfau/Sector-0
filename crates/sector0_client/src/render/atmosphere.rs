use std::path::{Path, PathBuf};

use bevy::prelude::*;
use mcrs_minecraft_client_jar::{ClientJar, Progress, vanilla_data};
use mcrs_minecraft_client_world::joined_game::CurrentDimension;
use mcrs_minecraft_dimension_environment::environment::WeatherLevel;
use mcrs_minecraft_entity::entity_type_keys::EntityType;
use mcrs_minecraft_nbt::tag::NbtTag;
use mcrs_minecraft_network::client::{ConnectionEnded, RegistriesReceived};
use mcrs_minecraft_network::event::Received;
use mcrs_minecraft_network::join::Configuration;
use mcrs_minecraft_protocol::Decode;
use mcrs_minecraft_protocol::packets::configuration::clientbound::ClientboundRegistryData;
use mcrs_minecraft_protocol_game::clientbound::{ClientboundAddEntity, ClientboundGameEvent};
use mcrs_minecraft_protocol_game::game_event::GameEventKind;
use mcrs_minecraft_render::CameraOrigin;
use sector0_protocol::{ImpactKind, ProjectileImpactMsg, ServerMessage};
use serde::Deserialize;

use crate::protocol_bridge::Sector0ServerEvent;

pub const MAX_SHOCK_RINGS: usize = 4;
pub const MAX_WORLD_HEAT_PLUMES: usize = 8;
const MAX_ACTIVE_HEAT_PLUMES: usize = 16;
const HEAT_PLUME_MERGE_DIST_M: f64 = 0.85;

#[derive(Clone, Copy, Debug)]
pub struct WorldHeatPlume {
    pub pos_world: [f64; 3],
    pub radius_m: f32,
    pub height_m: f32,
    pub strength: f32,
    pub rise_speed: f32,
    pub age_s: f32,
    pub lifetime_s: f32,
}

/// Shared daylight weight for world, foreground and post. The shadow pass
/// switches to the moon at night, so use the solar angle, not its light vector.
pub(super) fn daylight(sun_angle: f32) -> f32 {
    if sun_angle.is_finite() {
        ((sun_angle.cos() + 0.20) / 1.20).clamp(0.0, 1.0)
    } else {
        1.0
    }
}

/// The overworld lightmap ranges from 0.24 at midnight to 1 at noon.
/// A wrapped sun angle alone can read as noon even under a starry sky.
pub(super) fn field_daylight(sun_angle: f32, sky_factor: f32) -> f32 {
    let sun = daylight(sun_angle);
    if sky_factor.is_finite() {
        sun.min(((sky_factor - 0.24) / 0.76).clamp(0., 1.))
    } else {
        sun
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ShockRing {
    pub origin_world: [f64; 3],
    pub age_sec: f32,
    pub max_age_sec: f32,
    pub max_radius_m: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrecipitationKind {
    None,
    Rain,
    Snow,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BiomeClimate {
    pub has_precipitation: bool,
    pub base_temperature: f32,
    pub frozen_ocean: bool,
}

impl BiomeClimate {
    pub const RAIN_TEMPERATURE: f32 = 0.15;
    pub const OVERWORLD_SEA_LEVEL: i32 = 63;

    /// Matches Java `net.minecraft.world.level.biome.Biome.getHeightAdjustedTemperature`
    /// (`sea_level + 17` cutoff, `0.05 / 40.0` lapse per block above cutoff).
    /// shortcut: omits PerlinSimplexNoise jitter (~±8 blocks at snowline and warm pockets in frozen_ocean), add if block-exact noise parity is needed.
    #[must_use]
    pub fn temperature_at(self, y: i32, sea_level: i32) -> f32 {
        if !self.base_temperature.is_finite() {
            return 0.8;
        }
        let cutoff = sea_level.saturating_add(17);
        if y > cutoff {
            self.base_temperature - (y - cutoff) as f32 * (0.05 / 40.0)
        } else {
            self.base_temperature
        }
    }

    #[must_use]
    pub fn precipitation_at(self, y: i32, sea_level: i32) -> PrecipitationKind {
        if !self.has_precipitation {
            return PrecipitationKind::None;
        }
        if self.temperature_at(y, sea_level) < Self::RAIN_TEMPERATURE {
            PrecipitationKind::Snow
        } else {
            PrecipitationKind::Rain
        }
    }
}

#[derive(Deserialize)]
struct BiomeClimateJson {
    has_precipitation: bool,
    temperature: f32,
    #[serde(default)]
    temperature_modifier: Option<String>,
}

#[derive(Deserialize)]
struct DimensionTypeSkylightJson {
    has_skylight: bool,
}

fn safe_vanilla_json_path(root: &Path, subdir: &str, resource_path: &str) -> Option<PathBuf> {
    if resource_path.is_empty()
        || resource_path.contains("..")
        || resource_path.starts_with('/')
        || resource_path.contains('\\')
    {
        return None;
    }
    Some(root.join(subdir).join(format!("{resource_path}.json")))
}

fn parse_biome_nbt(tag: &NbtTag) -> Option<BiomeClimate> {
    let NbtTag::Compound(compound) = tag else {
        return None;
    };
    let mut has_precipitation = None;
    let mut temperature = None;
    let mut frozen_ocean = false;
    for (k, v) in &compound.child_tags {
        match k.as_str() {
            "has_precipitation" => {
                if let NbtTag::Byte(b) = v {
                    has_precipitation = Some(*b != 0);
                }
            }
            "temperature" => match v {
                NbtTag::Float(f) if f.is_finite() => temperature = Some(*f),
                NbtTag::Double(d) if d.is_finite() => temperature = Some(*d as f32),
                _ => {}
            },
            "temperature_modifier" => {
                if let NbtTag::String(s) = v {
                    frozen_ocean = s == "frozen";
                }
            }
            _ => {}
        }
    }
    Some(BiomeClimate {
        has_precipitation: has_precipitation?,
        base_temperature: temperature?,
        frozen_ocean,
    })
}

fn parse_biome_json(path: &Path) -> Option<BiomeClimate> {
    let text = std::fs::read_to_string(path).ok()?;
    let parsed: BiomeClimateJson = serde_json::from_str(&text).ok()?;
    if !parsed.temperature.is_finite() {
        return None;
    }
    Some(BiomeClimate {
        has_precipitation: parsed.has_precipitation,
        base_temperature: parsed.temperature,
        frozen_ocean: parsed.temperature_modifier.as_deref() == Some("frozen"),
    })
}

fn parse_dimension_skylight_nbt(tag: &NbtTag) -> Option<bool> {
    let NbtTag::Compound(compound) = tag else {
        return None;
    };
    compound.child_tags.iter().find_map(|(k, v)| {
        if k == "has_skylight"
            && let NbtTag::Byte(b) = v
        {
            Some(*b != 0)
        } else {
            None
        }
    })
}

fn parse_dimension_skylight_json(path: &Path) -> Option<bool> {
    let text = std::fs::read_to_string(path).ok()?;
    let parsed: DimensionTypeSkylightJson = serde_json::from_str(&text).ok()?;
    Some(parsed.has_skylight)
}

/// Session biome and dimension skylight table decoded from `RegistriesReceived`
/// (inline server NBT first, cached vanilla datapack JSON when `vanilla_known`).
#[derive(Resource, Clone, Debug, Default)]
pub struct BiomeClimateTable {
    biomes: Vec<Option<BiomeClimate>>,
    dimension_skylights: Vec<Option<bool>>,
    generation: u64,
}

impl BiomeClimateTable {
    pub fn is_loaded(&self) -> bool {
        !self.biomes.is_empty()
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn climate(&self, biome_id: u16) -> Option<BiomeClimate> {
        self.biomes.get(usize::from(biome_id)).copied().flatten()
    }

    pub fn dimension_has_skylight(&self, dim: Option<&CurrentDimension>) -> bool {
        let Some(dim) = dim else {
            return true;
        };
        if let Some(Some(sky)) = self.dimension_skylights.get(dim.dimension_type.index()) {
            return *sky;
        }
        let key = dim.key.as_str();
        key != "minecraft:the_nether" && key != "minecraft:the_end"
    }

    pub fn load_from_configuration(&mut self, config: &Configuration, vanilla_dir: Option<&Path>) {
        self.biomes.clear();
        self.dimension_skylights.clear();
        for body in &config.registry_data {
            let Ok(data) = ClientboundRegistryData::decode(&mut &body[..]) else {
                continue;
            };
            if data.registry.namespace() != "minecraft" {
                continue;
            }
            match data.registry.path() {
                "worldgen/biome" => {
                    for entry in data.entries {
                        let climate = entry
                            .data
                            .as_deref()
                            .and_then(parse_biome_nbt)
                            .or_else(|| {
                                if !config.vanilla_known || entry.id.namespace() != "minecraft" {
                                    return None;
                                }
                                let path = safe_vanilla_json_path(
                                    vanilla_dir?,
                                    "worldgen/biome",
                                    entry.id.path(),
                                )?;
                                parse_biome_json(&path)
                            });
                        self.biomes.push(climate);
                    }
                }
                "dimension_type" => {
                    for entry in data.entries {
                        let sky = entry
                            .data
                            .as_deref()
                            .and_then(parse_dimension_skylight_nbt)
                            .or_else(|| {
                                if !config.vanilla_known || entry.id.namespace() != "minecraft" {
                                    return None;
                                }
                                let path = safe_vanilla_json_path(
                                    vanilla_dir?,
                                    "dimension_type",
                                    entry.id.path(),
                                )?;
                                parse_dimension_skylight_json(&path)
                            });
                        self.dimension_skylights.push(sky);
                    }
                }
                _ => {}
            }
        }
        self.generation = self.generation.wrapping_add(1);
    }

    pub fn clear(&mut self) {
        self.biomes.clear();
        self.dimension_skylights.clear();
        self.generation = self.generation.wrapping_add(1);
    }

    #[cfg(test)]
    pub(crate) fn from_test_entries(
        biomes: Vec<Option<BiomeClimate>>,
        dimension_skylights: Vec<Option<bool>>,
    ) -> Self {
        Self {
            biomes,
            dimension_skylights,
            generation: 1,
        }
    }
}

/// Emitted client-side whenever a server `EntityType::LightningBolt` strike arrives.
/// Consumed by `vfx_pass` (forked 3D bolt + sparks + point light) and `audio::weather` (long-range thunder).
#[derive(Message, Clone, Copy, Debug)]
pub struct LightningStrikeEvent {
    pub pos: glam::DVec3,
}

#[derive(Resource, Clone, Debug)]
pub struct Sector0AtmosphereState {
    pub rain_level: f32,
    pub thunder_level: f32,
    pub cloud_cover: f32,
    pub wetness: f32,
    pub ground_mist_base_y: f32,
    pub combat_haze: f32,
    pub blast_dust_veil: f32,
    pub snow_cover: f32,
    pub blizzard_haze: f32,
    pub lightning_flash: f32,
    pub lightning_close: f32,
    lightning_age_s: f32,
    lightning_prox: f32,
    snow_cover_target: f32,
    rain_cover_target: f32,
    pub shock_rings: Vec<ShockRing>,
    pub heat_plumes: Vec<WorldHeatPlume>,
    pub visor_dirt_01: f32,
    pub visor_dirt_surface_kind: f32,
    pub visor_dirt_seed: f32,
    pub heat_shimmer_01: f32,
}

impl Default for Sector0AtmosphereState {
    fn default() -> Self {
        Self {
            rain_level: 0.0,
            thunder_level: 0.0,
            cloud_cover: 0.0,
            wetness: 0.0,
            ground_mist_base_y: 62.0,
            combat_haze: 0.0,
            blast_dust_veil: 0.0,
            snow_cover: 0.0,
            blizzard_haze: 0.0,
            lightning_flash: 0.0,
            lightning_close: 0.0,
            lightning_age_s: 10.0,
            lightning_prox: 0.0,
            snow_cover_target: 0.0,
            rain_cover_target: 1.0,
            shock_rings: Vec::new(),
            heat_plumes: Vec::new(),
            visor_dirt_01: 0.0,
            visor_dirt_surface_kind: 0.0,
            visor_dirt_seed: 0.0,
            heat_shimmer_01: 0.0,
        }
    }
}

/// Realistic double-flicker lightning illumination curve over `0.48 s`:
/// instant primary peak, brief dark notch, secondary restrike pulse, smooth decay.
#[must_use]
pub fn lightning_envelope(age_s: f32) -> f32 {
    if !age_s.is_finite() || age_s < 0.0 || age_s >= 0.48 {
        return 0.0;
    }
    if age_s < 0.065 {
        1.0 - (age_s / 0.065) * 0.22
    } else if age_s < 0.105 {
        let t = (age_s - 0.065) / 0.04;
        0.78 - 0.56 * t
    } else if age_s < 0.175 {
        let t = (age_s - 0.105) / 0.07;
        0.22 + 0.72 * (t * std::f32::consts::PI).sin().max(0.0)
    } else {
        let t = (age_s - 0.175) / 0.305;
        0.58 * (1.0 - t).powi(2)
    }
}

/// Anchors valley/ground mist to `min(sea_level, local_ground_y)` so superflat worlds at `y = -60`
/// are never drowned in sea-level fog.
#[must_use]
pub fn compute_ground_mist_base_y(sea_level: f32, local_ground_y: Option<f32>) -> f32 {
    let sea = if sea_level.is_finite() {
        sea_level
    } else {
        62.0
    };
    match local_ground_y {
        Some(g) if g.is_finite() => sea.min(g),
        _ => sea,
    }
}

impl Sector0AtmosphereState {
    pub fn push_shock_ring(&mut self, origin_world: [f64; 3], max_radius_m: f32) {
        if !origin_world.iter().all(|v| v.is_finite()) || !max_radius_m.is_finite() {
            return;
        }
        if self.shock_rings.len() >= MAX_SHOCK_RINGS {
            self.shock_rings.remove(0);
        }
        let clamped_r = max_radius_m.clamp(3.0, 90.0);
        let max_age_sec = (0.55 + (clamped_r / 90.0) * 0.45).clamp(0.55, 1.0);
        self.shock_rings.push(ShockRing {
            origin_world,
            age_sec: 0.0,
            max_age_sec,
            max_radius_m: clamped_r,
        });
        self.combat_haze = (self.combat_haze + 0.10).min(0.65);
        // Keep distant explosions from globally darkening/muddying the screen.
        self.blast_dust_veil = (self.blast_dust_veil + 0.06).min(0.28);
    }

    fn heat_plume_effective_strength(p: &WorldHeatPlume) -> f32 {
        let rem = ((p.lifetime_s - p.age_s) / p.lifetime_s.max(1e-4)).clamp(0.0, 1.0);
        p.strength * rem
    }

    pub fn push_heat_plume(&mut self, mut plume: WorldHeatPlume) {
        if !plume.pos_world.iter().all(|v| v.is_finite())
            || !plume.radius_m.is_finite()
            || !plume.height_m.is_finite()
            || !plume.strength.is_finite()
            || !plume.rise_speed.is_finite()
            || !plume.age_s.is_finite()
            || !plume.lifetime_s.is_finite()
            || plume.radius_m <= 0.01
            || plume.height_m <= 0.01
            || plume.strength <= 0.0
            || plume.age_s < 0.0
            || plume.lifetime_s <= 0.0
            || plume.age_s >= plume.lifetime_s
        {
            return;
        }
        plume.radius_m = plume.radius_m.clamp(0.10, 20.0);
        plume.height_m = plume.height_m.clamp(0.20, 25.0);
        plume.strength = plume.strength.clamp(0.01, 2.5);
        plume.rise_speed = plume.rise_speed.clamp(0.0, 15.0);
        plume.lifetime_s = plume.lifetime_s.clamp(0.05, 30.0);
        plume.age_s = plume.age_s.clamp(0.0, plume.lifetime_s);
        if plume.age_s >= plume.lifetime_s {
            return;
        }

        let new_eff = Self::heat_plume_effective_strength(&plume);
        let merge_r2 = HEAT_PLUME_MERGE_DIST_M * HEAT_PLUME_MERGE_DIST_M;
        let nearest_merge = self
            .heat_plumes
            .iter()
            .enumerate()
            .filter_map(|(idx, existing)| {
                let dx = existing.pos_world[0] - plume.pos_world[0];
                let dy = existing.pos_world[1] - plume.pos_world[1];
                let dz = existing.pos_world[2] - plume.pos_world[2];
                let d2 = dx * dx + dy * dy + dz * dz;
                (d2.is_finite() && d2 <= merge_r2).then_some((d2, idx))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, idx)| idx);

        if let Some(idx) = nearest_merge {
            let existing_eff = Self::heat_plume_effective_strength(&self.heat_plumes[idx]);
            if new_eff >= existing_eff {
                self.heat_plumes[idx] = plume;
            }
            return;
        }

        if self.heat_plumes.len() < MAX_ACTIVE_HEAT_PLUMES {
            self.heat_plumes.push(plume);
            return;
        }

        let weakest = self
            .heat_plumes
            .iter()
            .enumerate()
            .min_by(|(ia, a), (ib, b)| {
                let ea = Self::heat_plume_effective_strength(a);
                let eb = Self::heat_plume_effective_strength(b);
                ea.total_cmp(&eb)
                    .then_with(|| b.age_s.total_cmp(&a.age_s))
                    .then_with(|| ia.cmp(ib))
            })
            .map(|(idx, p)| (idx, Self::heat_plume_effective_strength(p)));

        if let Some((idx, weakest_eff)) = weakest
            && new_eff >= weakest_eff
        {
            self.heat_plumes[idx] = plume;
        }
    }

    pub fn step_heat_plumes(&mut self, dt: f32) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        self.heat_plumes.retain_mut(|p| {
            p.age_s += dt;
            p.age_s.is_finite() && p.lifetime_s.is_finite() && p.age_s < p.lifetime_s
        });
    }

    pub fn push_visor_dirt(&mut self, strength: f32, surface_kind: f32, seed: f32) {
        if !strength.is_finite() || strength <= 0.0 {
            return;
        }
        let s = strength.clamp(0.0, 1.0);
        let cur = if self.visor_dirt_01.is_finite() {
            self.visor_dirt_01.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.visor_dirt_01 = (cur + s * (1.0 - cur * 0.55))
            .max(cur.max(s))
            .clamp(0.0, 1.0);
        if surface_kind.is_finite() {
            self.visor_dirt_surface_kind = surface_kind.clamp(0.0, 3.0);
        }
        if seed.is_finite() {
            self.visor_dirt_seed = seed.rem_euclid(1024.0);
        }
    }

    pub fn set_snow_cover_target(&mut self, target: f32) {
        self.snow_cover_target = if target.is_finite() {
            target.clamp(0.0, 1.0)
        } else {
            0.0
        };
    }

    pub(crate) fn liquid_precipitation(&self) -> f32 {
        // The coverage fractions already exclude snowy and dry columns.
        self.rain_level * self.rain_cover_target.min(1.0 - self.snow_cover)
    }

    pub fn set_rain_cover_target(&mut self, target: f32) {
        self.rain_cover_target = if target.is_finite() {
            target.clamp(0.0, 1.0)
        } else {
            1.0
        };
    }

    pub fn trigger_lightning(&mut self, strike_pos: glam::DVec3, listener_pos: Option<glam::DVec3>) {
        if !strike_pos.is_finite() {
            return;
        }
        let dist_m = listener_pos
            .filter(|p| p.is_finite())
            .map_or(80.0, |p| p.distance(strike_pos) as f32);
        let prox = (1.0 - dist_m / 180.0).clamp(0.0, 1.0).powi(2);
        self.lightning_age_s = 0.0;
        self.lightning_prox = self.lightning_prox.max(prox);
        self.lightning_flash = 1.0;
        self.lightning_close = self.lightning_prox;
    }

    pub fn step(&mut self, dt: f32, raw_rain: f32, raw_thunder: f32, local_ground_y: Option<f32>) {
        let dt = if dt.is_finite() && dt > 0.0 {
            dt.min(0.1)
        } else {
            0.0
        };
        let target_rain = if raw_rain.is_finite() {
            raw_rain.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let target_thunder = if raw_thunder.is_finite() {
            raw_thunder.clamp(0.0, 1.0)
        } else {
            0.0
        };

        // Storm clouds thicken ahead of full downpour and linger briefly as rain clears.
        let cloud_target = target_rain.max(target_thunder);
        let cloud_rate = if cloud_target > self.cloud_cover { 2.4 } else { 0.85 };
        self.cloud_cover = (self.cloud_cover
            + (cloud_target - self.cloud_cover) * (dt * cloud_rate).min(1.0))
        .clamp(0.0, 1.0);
        let rain_rate = if target_rain > self.rain_level { 1.45 } else { 3.0 };
        let thunder_rate = if target_thunder > self.thunder_level { 1.35 } else { 3.0 };
        self.rain_level += (target_rain - self.rain_level) * (dt * rain_rate).min(1.0);
        self.thunder_level += (target_thunder - self.thunder_level) * (dt * thunder_rate).min(1.0);
        self.snow_cover = (self.snow_cover
            + (self.snow_cover_target - self.snow_cover) * (dt * 1.8).min(1.0))
        .clamp(0.0, 1.0);
        let target_blizzard =
            self.rain_level * self.snow_cover * (0.42 + 0.58 * self.thunder_level);
        self.blizzard_haze = (self.blizzard_haze
            + (target_blizzard - self.blizzard_haze) * (dt * 1.2).min(1.0))
        .clamp(0.0, 1.0);

        let wet_target =
            target_rain * self.rain_cover_target * (1.0 - self.snow_cover * 0.75);
        let wet_rate = if wet_target > self.wetness {
            0.18
        } else {
            0.05
        };
        self.wetness = (self.wetness + (wet_target - self.wetness) * (dt * wet_rate).min(1.0))
            .clamp(0.0, 1.0);

        self.ground_mist_base_y = compute_ground_mist_base_y(62.0, local_ground_y);
        self.combat_haze = (self.combat_haze - dt * 0.04).max(0.0);
        self.blast_dust_veil = (self.blast_dust_veil - dt * 0.22).max(0.0);

        if !self.visor_dirt_01.is_finite() {
            self.visor_dirt_01 = 0.0;
        }
        let visor_wash = if self.rain_level.max(target_rain) > 0.1 {
            2.4
        } else {
            1.0
        };
        self.visor_dirt_01 =
            (self.visor_dirt_01 - dt * (1.0 / 7.0) * visor_wash).clamp(0.0, 1.0);
        self.visor_dirt_surface_kind = if self.visor_dirt_surface_kind.is_finite() {
            self.visor_dirt_surface_kind.clamp(0.0, 3.0)
        } else {
            0.0
        };
        if !self.visor_dirt_seed.is_finite() {
            self.visor_dirt_seed = 0.0;
        }
        self.heat_shimmer_01 = if self.heat_shimmer_01.is_finite() {
            self.heat_shimmer_01.clamp(0.0, 1.0)
        } else {
            0.0
        };

        if self.lightning_age_s < 0.50 {
            self.lightning_age_s += dt;
            let env = lightning_envelope(self.lightning_age_s);
            self.lightning_flash = env;
            self.lightning_close = env * self.lightning_prox;
            if env <= 0.0001 {
                self.lightning_prox = 0.0;
            }
        } else {
            self.lightning_flash = 0.0;
            self.lightning_close = 0.0;
            self.lightning_prox = 0.0;
        }

        self.shock_rings.retain_mut(|r| {
            r.age_sec += dt;
            r.age_sec < r.max_age_sec
        });
        self.step_heat_plumes(dt);
    }
}

pub struct Sector0AtmospherePlugin;

impl Plugin for Sector0AtmospherePlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<LightningStrikeEvent>()
            .init_resource::<Sector0AtmosphereState>()
            .init_resource::<BiomeClimateTable>()
            .add_observer(on_weather)
            .add_observer(on_lightning_bolt)
            .add_observer(on_registries_received)
            .add_systems(
                Update,
                (
                    clear_climate_on_disconnect,
                    consume_atmosphere_events,
                    tick_atmosphere,
                )
                    .chain(),
            );
    }
}

fn on_registries_received(
    event: On<RegistriesReceived>,
    mut table: ResMut<BiomeClimateTable>,
    mut vanilla_dir: Local<Option<PathBuf>>,
) {
    if event.configuration.vanilla_known && vanilla_dir.is_none() {
        *vanilla_dir = vanilla_data(
            &ClientJar::InstalledOrDownloaded,
            None,
            &Progress::default(),
        )
        .ok();
    }
    table.load_from_configuration(&event.configuration, vanilla_dir.as_deref());
    let resolved = table.biomes.iter().filter(|b| b.is_some()).count();
    tracing::info!(
        biomes_total = table.biomes.len(),
        biomes_resolved = resolved,
        dimension_types = table.dimension_skylights.len(),
        vanilla_known = event.configuration.vanilla_known,
        "loaded_biome_climate_table"
    );
}

fn clear_climate_on_disconnect(
    mut ended: MessageReader<ConnectionEnded>,
    mut table: ResMut<BiomeClimateTable>,
    mut weather: Option<ResMut<WeatherLevel>>,
    mut atm: ResMut<Sector0AtmosphereState>,
) {
    if ended.read().next().is_some() {
        table.clear();
        if let Some(w) = weather.as_deref_mut() {
            *w = WeatherLevel::default();
        }
        *atm = Sector0AtmosphereState::default();
    }
}

// The pinned network client receives vanilla game events but leaves the
// renderer's WeatherLevel at its initial value on remote worlds.
fn on_weather(event: On<Received<ClientboundGameEvent>>, weather: Option<ResMut<WeatherLevel>>) {
    if let (Some(packet), Some(mut weather)) = (event.packet(), weather) {
        apply_weather(&mut weather, packet.game_event);
    }
}

fn on_lightning_bolt(
    event: On<Received<ClientboundAddEntity>>,
    origin: Option<Res<CameraOrigin>>,
    mut atm: ResMut<Sector0AtmosphereState>,
    mut strikes: MessageWriter<LightningStrikeEvent>,
) {
    let Some(packet) = event.packet() else {
        return;
    };
    if packet.kind != EntityType::LightningBolt {
        return;
    }
    let pos = glam::DVec3::new(packet.pos.x, packet.pos.y, packet.pos.z);
    if !pos.is_finite() {
        return;
    }
    let listener = origin.map(|o| {
        glam::DVec3::new(
            f64::from(o.section.x) * 16.0 + f64::from(o.offset.x),
            f64::from(o.section.y) * 16.0 + f64::from(o.offset.y),
            f64::from(o.section.z) * 16.0 + f64::from(o.offset.z),
        )
    });
    atm.trigger_lightning(pos, listener);
    strikes.write(LightningStrikeEvent { pos });
    tracing::info!(x = pos.x, y = pos.y, z = pos.z, "received_lightning_bolt");
}

fn apply_weather(weather: &mut WeatherLevel, event: GameEventKind) {
    match event {
        GameEventKind::BeginRaining => weather.rain = 1.,
        GameEventKind::EndRaining => *weather = WeatherLevel::default(),
        GameEventKind::RainLevelChange(v) if v.is_finite() => weather.rain = v.clamp(0., 1.),
        GameEventKind::ThunderLevelChange(v) if v.is_finite() => weather.thunder = v.clamp(0., 1.),
        _ => {}
    }
}

#[must_use]
fn is_explosive_projectile_impact(imp: &ProjectileImpactMsg) -> bool {
    !matches!(imp.kind, ImpactKind::Ricochet | ImpactKind::NonPenetration)
        && imp.tnt_eq_kg.is_finite()
        && imp.tnt_eq_kg > 0.01
}

fn apply_atmosphere_server_message(atm: &mut Sector0AtmosphereState, msg: &ServerMessage) {
    match msg {
        ServerMessage::BlastWaveEvent(b) => {
            if matches!(b.source_kind, 0 | 4 | 5) && b.tnt_eq_kg.is_finite() && b.tnt_eq_kg > 0.01 {
                let radius = b
                    .max_radius_m
                    .max(b.tnt_eq_kg.cbrt() * 14.0)
                    .clamp(5.0, 90.0);
                atm.push_shock_ring(b.origin, radius);
            }
        }
        ServerMessage::ProjectileImpact(imp) if is_explosive_projectile_impact(imp) => {
            let radius = (imp.tnt_eq_kg.cbrt() * 6.5).clamp(4.0, 35.0);
            atm.push_shock_ring(imp.pos, radius);
        }
        _ => {}
    }
}

fn consume_atmosphere_events(
    mut events: MessageReader<Sector0ServerEvent>,
    mut atm: ResMut<Sector0AtmosphereState>,
) {
    for ev in events.read() {
        apply_atmosphere_server_message(&mut atm, &ev.message);
    }
}

fn tick_atmosphere(
    time: Res<Time>,
    uav: Option<Res<crate::tactical::uav::UavControlState>>,
    map: Option<Res<crate::tactical::artillery::ArtilleryMapState>>,
    world: Option<Res<crate::protocol_bridge::Sector0ClientWorldState>>,
    weather: Option<Res<WeatherLevel>>,
    origin: Option<Res<CameraOrigin>>,
    mut atm: ResMut<Sector0AtmosphereState>,
) {
    let (rain, thunder) = weather
        .as_deref()
        .map_or((0.0, 0.0), |w| (w.rain, w.thunder));
    // Keep mist in the valley when the view changes from the player to
    // an elevated camera, including the wait for its first height sample.
    let local_ground = if let Some(map) = map.as_deref().filter(|m| m.open) {
        Some(map.ground_y as f32)
    } else if let Some(u) = uav.as_deref().filter(|u| u.tablet_open) {
        Some(u.tablet_ground_y as f32)
    } else if let Some(u) = uav.as_deref().filter(|u| u.is_live_feed()) {
        let ground = world.as_deref().and_then(|w| {
            let camera = crate::tactical::uav::active_uav_record(w, u)?;
            let altitude = crate::tactical::uav::active_uav_telemetry(w, u)?.agl_altitude_m;
            let base = camera.render_pose().pos.y as f32 - altitude;
            (altitude >= 0. && base.is_finite()).then_some(base)
        });
        Some(ground.unwrap_or(atm.ground_mist_base_y))
    } else {
        origin.map(|o| (o.section.y * 16) as f32 + o.offset.y - 1.6)
    };
    atm.step(time.delta_secs(), rain, thunder, local_ground);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mist_stays_with_terrain_while_camera_ascends_or_loses_telemetry() {
        use crate::protocol_bridge::Sector0ClientWorldState;
        use crate::tactical::uav::{UavControlState, sample_qa_uav_preview};
        let mut app = App::new();
        app.insert_resource(Time::<()>::default())
            .init_resource::<Sector0AtmosphereState>()
            .init_resource::<Sector0ClientWorldState>()
            .add_systems(Update, tick_atmosphere);
        let mut u = UavControlState::default();
        let (rec, tel) = sample_qa_uav_preview("mavic_3t", false, 0.);
        u.live_feed_uav_id = Some(rec.uav_id);
        u.qa.active_uav = Some(rec);
        u.qa.telemetry = Some(tel);
        app.insert_resource(u);
        app.update();
        let base = |app: &App| {
            app.world()
                .resource::<Sector0AtmosphereState>()
                .ground_mist_base_y
        };
        assert_eq!(base(&app), -60.);
        app.world_mut()
            .resource_mut::<UavControlState>()
            .qa
            .telemetry = None;
        app.update();
        assert_eq!(base(&app), -60.);
    }

    #[test]
    fn sky_factor_catches_midnight_with_a_wrapped_sun_angle() {
        assert_eq!(field_daylight(0., 0.24), 0.);
        assert_eq!(field_daylight(std::f32::consts::TAU, 1.), 1.);
        assert!((field_daylight(0., 0.62) - 0.5).abs() < 0.001);
        assert_eq!(field_daylight(0., f32::NAN), 1.);
    }

    #[test]
    fn rain_and_thunder_reach_the_render_environment_and_clear() {
        use mcrs_minecraft_protocol_game::game_event::GameEventKind::*;
        let mut weather = WeatherLevel::default();
        apply_weather(&mut weather, BeginRaining);
        assert_eq!(weather.rain, 1.);
        apply_weather(&mut weather, RainLevelChange(0.65));
        apply_weather(&mut weather, ThunderLevelChange(1.25));
        apply_weather(&mut weather, RainLevelChange(f32::NAN));
        assert_eq!((weather.rain, weather.thunder), (0.65, 1.));
        apply_weather(&mut weather, EndRaining);
        assert_eq!((weather.rain, weather.thunder), (0., 0.));
    }

    #[test]
    fn daylight_tracks_the_sun_and_is_finite_at_startup() {
        use std::f32::consts::{FRAC_PI_2, PI};
        assert_eq!(daylight(0.), 1.);
        assert!((0.1..0.2).contains(&daylight(FRAC_PI_2)));
        assert_eq!(daylight(PI), 0.);
        assert_eq!(daylight(f32::NAN), 1.);
    }

    #[test]
    fn test_superflat_ground_mist_anchors_to_minus_60() {
        assert_eq!(compute_ground_mist_base_y(62.0, Some(-60.0)), -60.0);
        assert_eq!(compute_ground_mist_base_y(62.0, Some(120.0)), 62.0);
        assert_eq!(compute_ground_mist_base_y(62.0, Some(f32::NAN)), 62.0);
    }

    #[test]
    fn test_shock_ring_cap_and_expiry() {
        let mut atm = Sector0AtmosphereState::default();
        for i in 0..6 {
            atm.push_shock_ring([i as f64, -60.0, 0.0], 10.0);
        }
        assert_eq!(atm.shock_rings.len(), MAX_SHOCK_RINGS);
        // Step past max_age_sec (0.65s).
        for _ in 0..10 {
            atm.step(0.1, 0.0, 0.0, Some(-60.0));
        }
        assert!(atm.shock_rings.is_empty());
    }

    #[test]
    fn test_nan_weather_and_sun_inputs_clamp_to_safe_defaults() {
        let mut atm = Sector0AtmosphereState::default();
        atm.step(0.016, f32::NAN, f32::INFINITY, Some(f32::NEG_INFINITY));
        assert!(atm.rain_level.is_finite() && atm.rain_level >= 0.0);
        assert!(atm.thunder_level.is_finite() && atm.thunder_level >= 0.0);
        assert!(atm.wetness.is_finite() && atm.wetness >= 0.0);
        assert!(atm.ground_mist_base_y.is_finite());
    }

    #[test]
    fn snow_and_blizzard_haze_ramp_smoothly_and_leave_rain_unchanged() {
        let mut rain_only = Sector0AtmosphereState::default();
        for _ in 0..40 {
            rain_only.step(0.1, 1.0, 1.0, Some(-60.0));
        }
        assert_eq!(rain_only.snow_cover, 0.0);
        assert_eq!(rain_only.blizzard_haze, 0.0);

        let mut snow = Sector0AtmosphereState::default();
        snow.set_snow_cover_target(1.0);
        for _ in 0..30 {
            snow.step(0.1, 1.0, 0.0, Some(-60.0));
        }
        assert!(snow.snow_cover > 0.9);
        assert!(
            (0.30..0.55).contains(&snow.blizzard_haze),
            "steady snowfall haze={}",
            snow.blizzard_haze
        );
        let snowfall_haze = snow.blizzard_haze;

        // Escalate to blizzard: visibility haze rises smoothly and significantly.
        let mut prev = snowfall_haze;
        for _ in 0..40 {
            snow.step(0.1, 1.0, 1.0, Some(-60.0));
            assert!(snow.blizzard_haze >= prev - 1e-4);
            assert!(snow.blizzard_haze - prev < 0.25);
            prev = snow.blizzard_haze;
        }
        assert!(snow.blizzard_haze > 0.85, "blizzard haze={}", snow.blizzard_haze);

        // Sharp clear weather switch decays haze smoothly with no NaN.
        snow.step(0.1, 0.0, 0.0, Some(-60.0));
        assert!(snow.blizzard_haze < prev && snow.blizzard_haze > 0.4);
        for _ in 0..80 {
            snow.step(0.1, 0.0, 0.0, Some(-60.0));
        }
        assert!(snow.blizzard_haze < 0.05 && snow.blizzard_haze.is_finite());
    }

    #[test]
    fn biome_climate_matches_java_thresholds_altitude_and_dry_biomes() {
        let snowy_plains = BiomeClimate {
            has_precipitation: true,
            base_temperature: 0.0,
            frozen_ocean: false,
        };
        let plains = BiomeClimate {
            has_precipitation: true,
            base_temperature: 0.8,
            frozen_ocean: false,
        };
        let desert = BiomeClimate {
            has_precipitation: false,
            base_temperature: 2.0,
            frozen_ocean: false,
        };
        let windswept_hills = BiomeClimate {
            has_precipitation: true,
            base_temperature: 0.2,
            frozen_ocean: false,
        };
        let sea = BiomeClimate::OVERWORLD_SEA_LEVEL;
        assert_eq!(snowy_plains.precipitation_at(64, sea), PrecipitationKind::Snow);
        assert_eq!(plains.precipitation_at(64, sea), PrecipitationKind::Rain);
        assert_eq!(desert.precipitation_at(64, sea), PrecipitationKind::None);
        assert_eq!(desert.precipitation_at(200, sea), PrecipitationKind::None);
        // Windswept hills (base 0.2) crosses 0.15 at y = (63 + 17) + 40 = 120.
        assert_eq!(windswept_hills.precipitation_at(75, sea), PrecipitationKind::Rain);
        assert_eq!(windswept_hills.precipitation_at(119, sea), PrecipitationKind::Rain);
        assert_eq!(windswept_hills.precipitation_at(121, sea), PrecipitationKind::Snow);
        assert_eq!(windswept_hills.precipitation_at(150, sea), PrecipitationKind::Snow);
    }

    #[test]
    fn climate_table_decodes_nbt_and_handles_missing_unknown_entries_cleanly() {
        use mcrs_minecraft_nbt::compound::NbtCompound;
        use mcrs_minecraft_protocol::Encode;
        use mcrs_minecraft_protocol::registry::Entry;
        use mcrs_minecraft_resource::ResourceLocation;
        use std::borrow::Cow;

        let make_nbt = |precip: bool, temp: f32| {
            NbtTag::Compound(NbtCompound {
                child_tags: vec![
                    ("has_precipitation".to_owned(), NbtTag::Byte(i8::from(precip))),
                    ("temperature".to_owned(), NbtTag::Float(temp)),
                ],
            })
        };
        let packet = ClientboundRegistryData {
            registry: ResourceLocation::read("minecraft:worldgen/biome").unwrap(),
            entries: vec![
                Entry {
                    id: ResourceLocation::read("minecraft:snowy_plains").unwrap(),
                    data: Some(Cow::Owned(make_nbt(true, 0.0))),
                },
                Entry {
                    id: ResourceLocation::read("minecraft:desert").unwrap(),
                    data: Some(Cow::Owned(make_nbt(false, 2.0))),
                },
                Entry {
                    id: ResourceLocation::read("custom:unknown_biome").unwrap(),
                    data: None,
                },
            ],
        };
        let mut bytes = Vec::new();
        packet.encode(&mut bytes).unwrap();
        let config = Configuration {
            registry_data: vec![bytes.into()],
            tags: Vec::new(),
            vanilla_known: false,
        };
        let mut table = BiomeClimateTable::default();
        table.load_from_configuration(&config, None);
        assert!(table.is_loaded());
        assert_eq!(
            table.climate(0).map(|c| c.precipitation_at(64, 63)),
            Some(PrecipitationKind::Snow)
        );
        assert_eq!(
            table.climate(1).map(|c| c.precipitation_at(64, 63)),
            Some(PrecipitationKind::None)
        );
        assert_eq!(table.climate(2), None);
        assert_eq!(table.climate(999), None);
        table.clear();
        assert!(!table.is_loaded());
    }

    #[test]
    fn dry_biome_rain_cover_keeps_wetness_at_zero() {
        let mut dry = Sector0AtmosphereState::default();
        dry.set_rain_cover_target(0.0);
        dry.set_snow_cover_target(0.0);
        for _ in 0..40 {
            dry.step(0.1, 1.0, 0.0, Some(64.0));
        }
        assert_eq!(dry.wetness, 0.0);
        assert_eq!(dry.blizzard_haze, 0.0);
    }

    #[test]
    fn storm_clouds_lead_rain_and_lightning_double_flickers_with_proximity() {
        let mut atm = Sector0AtmosphereState::default();
        for _ in 0..5 {
            atm.step(0.1, 1.0, 1.0, Some(64.0));
        }
        assert!(
            atm.cloud_cover > atm.rain_level && atm.rain_level > atm.thunder_level,
            "clouds={} rain={} thunder={}",
            atm.cloud_cover,
            atm.rain_level,
            atm.thunder_level
        );

        // Close strike drives strong close-range flash; distant strike only drives sky flash.
        atm.trigger_lightning(glam::DVec3::new(20.0, 64.0, 0.0), Some(glam::DVec3::new(0.0, 64.0, 0.0)));
        assert!(atm.lightning_flash > 0.95);
        assert!(atm.lightning_close > 0.75);
        // Step into notch (0.095s) then restrike peak (0.14s) then fully clear (0.60s).
        atm.step(0.095, 1.0, 1.0, Some(64.0));
        let notch = atm.lightning_flash;
        atm.step(0.045, 1.0, 1.0, Some(64.0));
        let restrike = atm.lightning_flash;
        assert!(restrike > notch + 0.35, "notch={notch} restrike={restrike}");
        for _ in 0..6 {
            atm.step(0.1, 1.0, 1.0, Some(64.0));
        }
        assert_eq!(atm.lightning_flash, 0.0);
        assert_eq!(atm.lightning_close, 0.0);

        atm.trigger_lightning(glam::DVec3::new(500.0, 64.0, 0.0), Some(glam::DVec3::new(0.0, 64.0, 0.0)));
        assert!(atm.lightning_flash > 0.95);
        assert_eq!(atm.lightning_close, 0.0);
    }

    #[test]
    fn visor_dirt_clamps_sanitizes_and_washes_faster_in_rain() {
        let mut dry = Sector0AtmosphereState::default();
        dry.push_visor_dirt(f32::NAN, 1.0, 3.0);
        assert_eq!(dry.visor_dirt_01, 0.0);
        dry.push_visor_dirt(0.45, 2.0, 17.5);
        assert!((dry.visor_dirt_01 - 0.45).abs() < 1e-5);
        assert_eq!(dry.visor_dirt_surface_kind, 2.0);
        assert_eq!(dry.visor_dirt_seed, 17.5);

        dry.push_visor_dirt(2.5, 9.0, f32::NAN);
        assert_eq!(dry.visor_dirt_01, 1.0);
        assert_eq!(dry.visor_dirt_surface_kind, 3.0);
        assert!(dry.visor_dirt_seed.is_finite());

        let mut rain = dry.clone();
        for _ in 0..20 {
            dry.step(0.1, 0.0, 0.0, Some(64.0));
            rain.step(0.1, 0.85, 0.0, Some(64.0));
        }
        assert!(
            rain.visor_dirt_01 < dry.visor_dirt_01 - 0.30,
            "expected rain wash ({}) much faster than dry ({})",
            rain.visor_dirt_01,
            dry.visor_dirt_01
        );
        for _ in 0..60 {
            dry.step(0.1, 0.0, 0.0, Some(64.0));
            rain.step(0.1, 0.85, 0.0, Some(64.0));
        }
        assert_eq!(dry.visor_dirt_01, 0.0);
        assert_eq!(rain.visor_dirt_01, 0.0);

        dry.heat_shimmer_01 = f32::NAN;
        dry.step(0.05, 0.0, 0.0, Some(64.0));
        assert_eq!(dry.heat_shimmer_01, 0.0);
        dry.heat_shimmer_01 = 2.4;
        dry.step(0.05, 0.0, 0.0, Some(64.0));
        assert_eq!(dry.heat_shimmer_01, 1.0);
    }

    #[test]
    fn non_explosive_projectile_impact_never_pushes_shock_ring() {
        use sector0_protocol::{BlastWaveEventMsg, BLAST_SOURCE_EXPLOSION};

        let mut atm = Sector0AtmosphereState::default();
        let make_imp = |kind: ImpactKind, tnt_eq_kg: f32| {
            ServerMessage::ProjectileImpact(ProjectileImpactMsg {
                projectile_id: 1,
                pos: [10.0, 64.0, -8.0],
                normal: [0.0, 1.0, 0.0],
                kind,
                hit_vehicle_id: None,
                in_dir: [0.0, -1.0, 0.0],
                caliber_mm: 7.62,
                tnt_eq_kg,
            })
        };

        for msg in [
            make_imp(ImpactKind::Penetration, 0.0),
            make_imp(ImpactKind::Penetration, 0.005),
            make_imp(ImpactKind::Penetration, f32::NAN),
            make_imp(ImpactKind::Ricochet, 3.5),
            make_imp(ImpactKind::NonPenetration, 3.5),
            ServerMessage::BlastWaveEvent(BlastWaveEventMsg {
                origin: [10.0, 64.0, -8.0],
                tnt_eq_kg: 0.0,
                dir: [0.0, 1.0, 0.0],
                directivity: 0.0,
                source_kind: BLAST_SOURCE_EXPLOSION,
                max_radius_m: 12.0,
                emitted_tick: 1,
            }),
            ServerMessage::BlastWaveEvent(BlastWaveEventMsg {
                origin: [10.0, 64.0, -8.0],
                tnt_eq_kg: f32::NAN,
                dir: [0.0, 1.0, 0.0],
                directivity: 0.0,
                source_kind: BLAST_SOURCE_EXPLOSION,
                max_radius_m: 12.0,
                emitted_tick: 2,
            }),
        ] {
            apply_atmosphere_server_message(&mut atm, &msg);
        }
        assert!(atm.shock_rings.is_empty());

        apply_atmosphere_server_message(&mut atm, &make_imp(ImpactKind::TerrainBlast, 2.5));
        assert_eq!(atm.shock_rings.len(), 1);

        apply_atmosphere_server_message(
            &mut atm,
            &ServerMessage::BlastWaveEvent(BlastWaveEventMsg {
                origin: [14.0, 64.0, -8.0],
                tnt_eq_kg: 4.0,
                dir: [0.0, 1.0, 0.0],
                directivity: 0.0,
                source_kind: BLAST_SOURCE_EXPLOSION,
                max_radius_m: 18.0,
                emitted_tick: 3,
            }),
        );
        assert_eq!(atm.shock_rings.len(), 2);
    }

    #[test]
    fn world_heat_plumes_validate_merge_cap_and_expire_cleanly() {
        let mut atm = Sector0AtmosphereState::default();
        let mk = |pos: [f64; 3], strength: f32, lifetime_s: f32| WorldHeatPlume {
            pos_world: pos,
            radius_m: 1.25,
            height_m: 2.6,
            strength,
            rise_speed: 3.0,
            age_s: 0.0,
            lifetime_s,
        };

        // Invalid / non-finite plumes are rejected cleanly.
        atm.push_heat_plume(mk([f64::NAN, 64.0, 0.0], 1.0, 2.0));
        atm.push_heat_plume(mk([0.0, 64.0, 0.0], f32::INFINITY, 2.0));
        atm.push_heat_plume(mk([0.0, 64.0, 0.0], 0.0, 2.0));
        atm.push_heat_plume(mk([0.0, 64.0, 0.0], 1.0, 0.0));
        assert!(atm.heat_plumes.is_empty());

        // Proximity merge within 0.85 m keeps the stronger / fresher plume.
        atm.push_heat_plume(mk([10.0, 64.0, 10.0], 0.55, 3.0));
        assert_eq!(atm.heat_plumes.len(), 1);
        atm.push_heat_plume(mk([10.5, 64.0, 10.2], 1.0, 3.0));
        assert_eq!(atm.heat_plumes.len(), 1);
        assert!((atm.heat_plumes[0].strength - 1.0).abs() < 1e-4);
        // Weaker nearby plume does not overwrite stronger fresh plume.
        atm.push_heat_plume(mk([10.4, 64.0, 10.1], 0.40, 3.0));
        assert_eq!(atm.heat_plumes.len(), 1);
        assert!((atm.heat_plumes[0].strength - 1.0).abs() < 1e-4);
        // Distant plume (> 0.85 m) gets its own slot.
        atm.push_heat_plume(mk([12.0, 64.0, 10.0], 0.65, 2.0));
        assert_eq!(atm.heat_plumes.len(), 2);

        // Once the first plume decays heavily, a fresher nearby plume replaces it.
        atm.step_heat_plumes(2.4);
        assert_eq!(atm.heat_plumes.len(), 1); // 2.0s plume expired
        atm.push_heat_plume(mk([10.5, 64.0, 10.2], 0.60, 3.0));
        assert_eq!(atm.heat_plumes.len(), 1);
        assert_eq!(atm.heat_plumes[0].age_s, 0.0);
        assert!((atm.heat_plumes[0].strength - 0.60).abs() < 1e-4);

        // Cap at 16 active plumes, keeping stronger plumes over weaker ones.
        atm.heat_plumes.clear();
        for i in 0..24 {
            let s = if i < 4 { 0.25 } else { 0.90 };
            atm.push_heat_plume(mk([(i as f64) * 3.0, 64.0, 0.0], s, 4.0));
        }
        assert_eq!(atm.heat_plumes.len(), 16);
        assert!(atm.heat_plumes.iter().all(|p| p.strength >= 0.89));

        // Stepping via `atm.step` advances and expires all plumes cleanly.
        for _ in 0..45 {
            atm.step(0.1, 0.0, 0.0, Some(64.0));
        }
        assert!(atm.heat_plumes.is_empty());
    }
}
