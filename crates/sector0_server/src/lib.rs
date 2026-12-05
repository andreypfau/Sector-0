#![recursion_limit = "256"]
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod ballistics_plugin;
pub mod commands;
pub mod destruct_plugin;
pub mod medical_plugin;
pub mod net_bridge;
pub mod proving_ground;
pub mod vehicle_plugin;

use bevy_app::{App, Plugin};
use bevy_ecs::entity::Entity;
use mcrs_minecraft_engine_world::world::sub_app::{AddDimensionPlugins, DimensionLabel};

use ballistics_plugin::Sector0BallisticsPlugin;
use commands::Sector0CommandsPlugin;
use destruct_plugin::Sector0DestructPlugin;
use medical_plugin::Sector0MedicalPlugin;
use net_bridge::Sector0NetBridgePlugin;
use proving_ground::Sector0ProvingGroundPlugin;
use vehicle_plugin::Sector0VehiclePlugin;

pub(crate) fn broadcast_dim(dimension: Entity, label: Option<&DimensionLabel>) -> Entity {
    label.map_or(dimension, |l| l.0)
}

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
            Sector0VehiclePlugin,
            Sector0BallisticsPlugin,
            Sector0DestructPlugin,
            Sector0MedicalPlugin,
            Sector0ProvingGroundPlugin,
            Sector0CommandsPlugin,
        ));
    }
}
