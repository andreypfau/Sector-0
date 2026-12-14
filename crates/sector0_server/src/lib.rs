#![recursion_limit = "256"]
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod ballistics_plugin;
pub mod commands;
pub mod destruct_plugin;
pub mod equipment_items;
pub mod ew_jammer_plugin;
pub mod gear_plugin;
pub mod grenade_plugin;
pub mod indirect_fire;
pub mod intel_plugin;
pub mod interact_plugin;
pub mod map_atlas;
pub mod medical_items;
pub mod medical_plugin;
pub mod net_bridge;
pub mod npc_plugin;
pub mod parkour;
pub mod proving_ground;
#[cfg(debug_assertions)]
pub mod qa_local;
pub mod radio_plugin;
pub mod radio_udp;
pub mod uav_plugin;
pub mod vehicle_plugin;
pub mod weapon_items;
pub mod weapon_plugin;
pub mod weather_plugin;

use bevy_app::{App, Plugin};
use mcrs_minecraft_engine_world::world::sub_app::{AddDimensionPlugins, DimensionLabel};

use ballistics_plugin::Sector0BallisticsPlugin;
use commands::Sector0CommandsPlugin;
use destruct_plugin::Sector0DestructPlugin;
use ew_jammer_plugin::Sector0EwJammerPlugin;
use gear_plugin::Sector0GearPlugin;
use grenade_plugin::Sector0GrenadePlugin;
use intel_plugin::Sector0IntelPlugin;
use interact_plugin::Sector0BlockInteractPlugin;
use map_atlas::Sector0MapAtlasPlugin;
use medical_plugin::Sector0MedicalPlugin;
use net_bridge::Sector0NetBridgePlugin;
use npc_plugin::Sector0NpcPlugin;
use proving_ground::Sector0ProvingGroundPlugin;
use radio_plugin::Sector0RadioPlugin;
use uav_plugin::Sector0UavPlugin;
use vehicle_plugin::Sector0VehiclePlugin;
use weapon_plugin::Sector0WeaponPlugin;
use weather_plugin::Sector0WeatherPlugin;

pub(crate) fn add_dimension_scoped_plugin<P: Plugin + Clone>(
    app: &mut App,
    plugin: P,
    configure: impl FnOnce(&mut App),
) {
    if app.world().contains_resource::<DimensionLabel>() {
        configure(app);
    } else {
        app.add_dimension_plugin(plugin);
    }
}

pub struct Sector0ServerPlugin;

impl Plugin for Sector0ServerPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((
            Sector0NetBridgePlugin,
            Sector0IntelPlugin,
            Sector0MapAtlasPlugin,
            Sector0VehiclePlugin,
            Sector0BallisticsPlugin,
            Sector0DestructPlugin,
            Sector0MedicalPlugin,
            Sector0WeaponPlugin,
            Sector0EwJammerPlugin,
            Sector0GrenadePlugin,
            Sector0RadioPlugin,
            Sector0UavPlugin,
            Sector0NpcPlugin,
            Sector0ProvingGroundPlugin,
            Sector0CommandsPlugin,
        ));
        app.add_plugins((Sector0GearPlugin, Sector0WeatherPlugin, Sector0BlockInteractPlugin));
    }
}
