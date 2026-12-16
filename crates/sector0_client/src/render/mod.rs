pub mod ambient_particles;
pub mod atmosphere;
pub mod config;
pub mod decal_pass;
pub mod depth_copy;
pub mod flashlight_glare;
mod foliage;
pub mod geo_gbuffer;
pub mod glass_pass;
pub mod gpu_timers;
pub mod gtao_pass;
pub mod hdr_lighting;
pub mod hud_2d;
pub mod light_cluster;
pub mod post_chain;
pub mod shadow_pass;
mod smoke;
pub mod vfx_pass;
pub mod viewmodel_pass;
pub mod water_pass;
mod wind;
pub(crate) mod world_callout;
pub mod xray_pip;

use std::path::PathBuf;

use bevy::prelude::*;
use mcrs_minecraft_render::{DrawMask, QuadCull};

use self::ambient_particles::Sector0AmbientParticlesPlugin;
use self::atmosphere::Sector0AtmospherePlugin;
use self::config::Sector0RenderConfig;
use self::decal_pass::Sector0DecalPassPlugin;
use self::depth_copy::Sector0DepthCopyPlugin;
use self::flashlight_glare::Sector0FlashlightGlarePlugin;
use self::geo_gbuffer::Sector0GeoGBufferPlugin;
use self::glass_pass::Sector0GlassRenderPlugin;
use self::gtao_pass::Sector0GtaoPassPlugin;
use self::hdr_lighting::Sector0HdrLightingPlugin;
use self::hud_2d::Sector0Hud2dPlugin;
use self::light_cluster::Sector0LightClusterPlugin;
use self::post_chain::Sector0PostChainPlugin;
use self::shadow_pass::Sector0ShadowPassPlugin;
use self::vfx_pass::Sector0VfxPassPlugin;
use self::viewmodel_pass::Sector0ViewmodelPlugin;
use self::water_pass::Sector0WaterRenderPlugin;
use self::xray_pip::Sector0XRayPipPlugin;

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

/// Complete Slice 1 native Rust `wgpu 30` graphics, shadow, lighting, water, decal, VFX,
/// and HDR post-processing pipeline layered cleanly onto `PfauLabs/mcrs` with zero fork.
pub struct Sector0GraphicsPlugin {
    pub assets_root: PathBuf,
}

impl Plugin for Sector0GraphicsPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((
            Sector0RenderConfigPlugin,
            Sector0AtmospherePlugin,
            Sector0DepthCopyPlugin,
            foliage::FoliagePlugin,
            Sector0GeoGBufferPlugin {
                assets_root: self.assets_root.clone(),
            },
            (Sector0LightClusterPlugin, Sector0FlashlightGlarePlugin),
            (Sector0ShadowPassPlugin, Sector0GtaoPassPlugin),
            Sector0HdrLightingPlugin,
            Sector0DecalPassPlugin,
            (Sector0WaterRenderPlugin, Sector0GlassRenderPlugin),
            (
                Sector0VfxPassPlugin,
                smoke::SmokePlugin,
                Sector0AmbientParticlesPlugin,
            ),
            Sector0ViewmodelPlugin,
            Sector0PostChainPlugin,
            Sector0XRayPipPlugin,
            Sector0Hud2dPlugin,
        ));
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
    fn all_wgsl_shaders_validate_with_naga() {
        use wgpu::naga::valid::{Capabilities, ValidationFlags, Validator};

        assert_eq!(
            std::mem::size_of::<shadow_pass::ShadowAtlasUniforms>() % 16,
            0,
            "ShadowAtlasUniforms must be 16-byte aligned"
        );
        assert_eq!(
            hdr_lighting::HDR_LIGHTING_UNIFORMS_SIZE,
            464,
            "HdrLightingUniforms must match frozen 464-byte layout"
        );
        assert_eq!(hdr_lighting::HDR_LIGHTING_UNIFORMS_SIZE % 16, 0);
        assert_eq!(
            post_chain::POST_FINAL_UNIFORMS_SIZE,
            448,
            "PostFinalUniforms must match frozen 448-byte layout"
        );
        assert_eq!(post_chain::POST_FINAL_UNIFORMS_SIZE % 16, 0);

        let post = concat!(
            include_str!("../shaders/post_final.wgsl"),
            "\n",
            include_str!("../shaders/camera_feed.wgsl")
        );
        let hdr = hdr_lighting::shader_source();
        let foliage_cards = [
            mcrs_minecraft_render::GBUFFER_ENCODE_WGSL,
            "\n",
            include_str!("../shaders/foliage_wind.wgsl"),
            include_str!("../shaders/foliage.wgsl"),
        ]
        .concat();
        let foliage_native = [
            mcrs_minecraft_render::GBUFFER_ENCODE_WGSL,
            "\n",
            include_str!("../shaders/foliage_wind.wgsl"),
            include_str!("../shaders/foliage_native.wgsl"),
        ]
        .concat();
        for (name, source) in [
            ("bloom", include_str!("../shaders/bloom.wgsl")),
            ("decal", include_str!("../shaders/decal.wgsl")),
            ("depth_copy", include_str!("../shaders/depth_copy.wgsl")),
            ("foliage", foliage_cards.as_str()),
            ("foliage_native", foliage_native.as_str()),
            ("geo_gbuffer", include_str!("../shaders/geo_gbuffer.wgsl")),
            ("glass_surface", include_str!("../shaders/glass_surface.wgsl")),
            ("gtao", include_str!("../shaders/gtao.wgsl")),
            ("hdr_lighting", hdr.as_str()),
            ("hud_2d", include_str!("../shaders/hud_2d.wgsl")),
            ("light_cull", include_str!("../shaders/light_cull.wgsl")),
            ("post_final+camera_feed", post),
            ("shadow_depth", include_str!("../shaders/shadow_depth.wgsl")),
            ("shafts", include_str!("../shaders/shafts.wgsl")),
            ("smoke", include_str!("../shaders/smoke.wgsl")),
            ("vfx_block_chip", include_str!("../shaders/vfx_block_chip.wgsl")),
            ("vfx_particle", include_str!("../shaders/vfx_particle.wgsl")),
            ("viewmodel", include_str!("../shaders/viewmodel.wgsl")),
            ("water_surface", include_str!("../shaders/water_surface.wgsl")),
            ("xray_pip", include_str!("../shaders/xray_pip.wgsl")),
            ("ambient_particles", include_str!("../shaders/ambient_particles.wgsl")),
        ] {
            let module = wgpu::naga::front::wgsl::parse_str(source)
                .unwrap_or_else(|e| panic!("{name} shader\n{}", e.emit_to_string(source)));
            Validator::new(ValidationFlags::all(), Capabilities::all())
                .validate(&module)
                .unwrap_or_else(|e| panic!("{name} shader\n{}", e.emit_to_string(source)));
        }
    }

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
