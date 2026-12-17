pub mod anim;
pub(crate) mod camera;
pub mod catalog;
pub mod control;
mod crawl;
pub(crate) mod item_use;
pub(crate) mod mag_inspect;
pub mod range_asset;
pub(crate) mod roll;
pub mod state;
pub(crate) mod traversal;
mod support;
mod sway;
pub(crate) mod world_interact;

use bevy::prelude::*;

use crate::infantry::catalog::ClientWeaponCatalog;
use crate::infantry::control::{
    handle_infantry_server_events, poll_infantry_controls, register_infantry_camera,
    suppress_mcrs_attack_when_holding_firearm, sync_infantry_visuals_and_fx,
};
use crate::infantry::state::InfantryControlState;
use crate::vehicle::catalog::default_assets_root;
use crate::vehicle::control::sync_vehicle_optics_to_renderer;

#[derive(Default)]
pub struct Sector0InfantryPlugin {
    pub assets_root: Option<std::path::PathBuf>,
}

fn reset_sway_on_teleport(
    event: On<
        mcrs_minecraft_network::event::Received<
            mcrs_minecraft_protocol_game::clientbound::ClientboundPlayerPosition,
        >,
    >,
    mut state: ResMut<InfantryControlState>,
) {
    if event.packet().is_some() {
        state.reset_sway = true;
    }
}

impl Plugin for Sector0InfantryPlugin {
    fn build(&self, app: &mut App) {
        let root = self.assets_root.clone().unwrap_or_else(default_assets_root);
        let catalog = ClientWeaponCatalog::load_from_assets(&root);

        app.insert_resource(catalog)
            .init_resource::<InfantryControlState>()
            .init_resource::<world_interact::WorldInteractState>()
            .init_resource::<crawl::Override>()
            .add_systems(FixedPreUpdate, crawl::prepare.after(control::climb_step))
            .init_resource::<support::LastContact>()
            .add_systems(FixedPreUpdate, support::settle.after(crawl::prepare))
            .add_systems(
                FixedPostUpdate,
                (
                    crawl::finish,
                    support::remember,
                    control::enforce_customize_hotbar_lock,
                )
                    .chain(),
            )
            .add_observer(reset_sway_on_teleport)
            .add_observer(world_interact::observe_level_events)
            .add_systems(
                PreUpdate,
                (
                    camera::scale_zoom_input,
                    camera::limit_mounted_input,
                    control::reserve_inspection_digits,
                    control::lock_customize_hotbar,
                )
                    .chain()
                    .after(bevy::input::InputSystems),
            )
            .add_systems(
                RunFixedMainLoop,
                world_interact::read_sector0_hand_keys
                    .in_set(RunFixedMainLoopSystems::BeforeFixedMainLoop),
            )
            .add_systems(
                Update,
                (
                    handle_infantry_server_events,
                    poll_infantry_controls,
                    world_interact::poll_world_block_interact
                        .before(mcrs_minecraft_client_gui::click_state::InventoryClickSystems),
                    sync_infantry_visuals_and_fx,
                )
                    .chain()
                    .after(sync_vehicle_optics_to_renderer),
            )
            .add_systems(
                FixedUpdate,
                world_interact::tick_world_block_breaking
                    .before(mcrs_minecraft_client_world::local_player::LocalPlayerTick),
            )
            .add_systems(
                FixedPreUpdate,
                (
                    suppress_mcrs_attack_when_holding_firearm,
                    world_interact::latch_and_clear_mcrs_attack_input
                        .after(suppress_mcrs_attack_when_holding_firearm),
                    control::climb_step,
                    control::enforce_customize_hotbar_lock,
                ),
            )
            .add_systems(
                PostUpdate,
                world_interact::recompute_frame_target_without_hosts
                    .after(mcrs_minecraft_client_world::frame_target::FrameTargetSystems),
            );

        register_infantry_camera(app);
    }
}
