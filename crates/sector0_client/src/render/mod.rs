pub mod config;
pub mod decal_pass;
pub mod depth_copy;
pub mod geo_gbuffer;
pub mod hdr_lighting;
pub mod light_cluster;
pub mod shadow_pass;
pub mod vfx_pass;
pub mod water_pass;

use bevy::prelude::*;
use mcrs_minecraft_render::{DrawMask, QuadCull};

use self::config::Sector0RenderConfig;

/// `DrawMask` bits 0..=3 keep opaque + cutout terrain while masking bits 4..=5 (`Pass::Translucent`).
pub const DRAW_MASK_OPAQUE_ONLY: u32 = 0x0F;
/// Full `mcrs` `DrawMask` (`(1 << DrawKind::COUNT) - 1`).
pub const DRAW_MASK_ALL: u32 = 0x3F;

pub struct Sector0RenderConfigPlugin;

impl Plugin for Sector0RenderConfigPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Sector0RenderConfig>()
            .add_systems(Update, cycle_preset_on_f8)
            .add_systems(PostUpdate, (lock_quad_cull, sync_mcrs_draw_mask));
    }
}

fn cycle_preset_on_f8(
    keys: Option<Res<ButtonInput<KeyCode>>>,
    mut cfg: ResMut<Sector0RenderConfig>,
) {
    let Some(keys) = keys else {
        return;
    };
    if keys.just_pressed(KeyCode::F8) {
        cfg.preset = cfg.preset.next();
        tracing::info!(
            preset = cfg.preset.as_str(),
            "cycled Sector-0 shader preset (F8)"
        );
    }
}

/// Keeps `mcrs` per-quad culling enabled even when `F8` is pressed (since `ClientTerrainPlugin`
/// also listens to `F8` for `QuadCull` toggling).
fn lock_quad_cull(quad_cull: Option<ResMut<QuadCull>>) {
    if let Some(mut qc) = quad_cull
        && !qc.0
    {
        qc.0 = true;
    }
}

fn sync_mcrs_draw_mask(mut cfg: ResMut<Sector0RenderConfig>, draw_mask: Option<ResMut<DrawMask>>) {
    cfg.sanitize();
    let Some(mut mask) = draw_mask else {
        return;
    };
    let desired = desired_draw_mask(&cfg);
    if mask.0 != desired {
        mask.0 = desired;
    }
}

#[must_use]
pub fn desired_draw_mask(cfg: &Sector0RenderConfig) -> u32 {
    if cfg.resolve().disable_mcrs_translucent {
        DRAW_MASK_OPAQUE_ONLY
    } else {
        DRAW_MASK_ALL
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::config::{OpticsMode, Sector0ShaderPreset};

    #[test]
    fn draw_mask_hides_mcrs_translucent_only_when_water_hdr_active() {
        let high = Sector0RenderConfig {
            preset: Sector0ShaderPreset::High,
            ..Default::default()
        };
        assert_eq!(desired_draw_mask(&high), DRAW_MASK_OPAQUE_ONLY);

        let off = Sector0RenderConfig {
            preset: Sector0ShaderPreset::Off,
            ..Default::default()
        };
        assert_eq!(desired_draw_mask(&off), DRAW_MASK_ALL);

        let flir = Sector0RenderConfig {
            preset: Sector0ShaderPreset::High,
            optics: OpticsMode::FlirWhiteHot,
            ..Default::default()
        };
        assert_eq!(desired_draw_mask(&flir), DRAW_MASK_ALL);
    }
}
