use bevy::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Sector0ShaderPreset {
    Off,
    Low,
    Medium,
    #[default]
    High,
}

impl Sector0ShaderPreset {
    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::Off => Self::Low,
            Self::Low => Self::Medium,
            Self::Medium => Self::High,
            Self::High => Self::Off,
        }
    }

    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "off" => Some(Self::Off),
            "low" => Some(Self::Low),
            "medium" | "med" => Some(Self::Medium),
            "high" => Some(Self::High),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpticsMode {
    #[default]
    None,
    FlirWhiteHot,
    FlirBlackHot,
    Nvg,
}

impl OpticsMode {
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "none" | "off" => Some(Self::None),
            "flir" | "flir_whot" | "flir_white_hot" | "whot" => Some(Self::FlirWhiteHot),
            "flir_bhot" | "flir_black_hot" | "bhot" => Some(Self::FlirBlackHot),
            "nvg" => Some(Self::Nvg),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::FlirWhiteHot => "flir_white_hot",
            Self::FlirBlackHot => "flir_black_hot",
            Self::Nvg => "nvg",
        }
    }

    #[must_use]
    pub const fn is_active(self) -> bool {
        !matches!(self, Self::None)
    }

    #[must_use]
    pub const fn is_flir(self) -> bool {
        matches!(self, Self::FlirWhiteHot | Self::FlirBlackHot)
    }
}

#[derive(Resource, Clone, Copy, Debug)]
pub struct Sector0RenderConfig {
    pub preset: Sector0ShaderPreset,
    pub optics: OpticsMode,
    pub entity_shadows: bool,
    pub water_reflections: bool,
    pub sun_rays_and_weather: bool,
    pub dynamic_lights: bool,
    pub concussion_strength: f32,
    pub medical_desat: f32,
    pub uav_signal_noise: f32,
    pub scope_dof_strength: f32,
}

impl Default for Sector0RenderConfig {
    fn default() -> Self {
        Self {
            preset: Sector0ShaderPreset::High,
            optics: OpticsMode::None,
            entity_shadows: true,
            water_reflections: true,
            sun_rays_and_weather: true,
            dynamic_lights: true,
            concussion_strength: 0.0,
            medical_desat: 0.0,
            uav_signal_noise: 0.0,
            scope_dof_strength: 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResolvedRenderPlan {
    pub use_hdr_pipeline: bool,
    pub run_post_chain: bool,
    pub cascade_count: u32,
    pub sun_cascades: u8,
    pub max_spotlight_shadows: u32,
    pub max_dynamic_lights: u32,
    pub use_tiled_culling: bool,
    pub enable_godrays: bool,
    pub enable_water_pass: bool,
    pub enable_bloom: bool,
    pub enable_atmosphere: bool,
    pub enable_decals: bool,
    pub enable_vfx: bool,
    pub disable_mcrs_translucent: bool,
    pub enable_sscs: bool,
    pub sscs_high: bool,
    pub enable_gtao: bool,
    pub gtao_high: bool,
    pub enable_cloud_shadows: bool,
    pub enable_puddles: bool,
    pub enable_puddle_ripples: bool,
    pub enable_macro_var: bool,
    pub enable_sss: bool,
    pub enable_cas: bool,
    pub ambient_particle_budget: u32,
}

#[must_use]
pub fn clamp_unit_finite(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

impl Sector0RenderConfig {
    pub fn sanitize(&mut self) {
        self.concussion_strength = clamp_unit_finite(self.concussion_strength);
        self.medical_desat = clamp_unit_finite(self.medical_desat);
        self.uav_signal_noise = clamp_unit_finite(self.uav_signal_noise);
        self.scope_dof_strength = clamp_unit_finite(self.scope_dof_strength);
    }

    #[must_use]
    pub fn has_active_status_or_optics(&self) -> bool {
        self.optics.is_active()
            || clamp_unit_finite(self.concussion_strength) > 0.001
            || clamp_unit_finite(self.medical_desat) > 0.001
            || clamp_unit_finite(self.uav_signal_noise) > 0.001
            || clamp_unit_finite(self.scope_dof_strength) > 0.001
    }

    /// Resolves preset, feature toggles, and optics conflict rules into an exact per-frame GPU plan.
    #[must_use]
    pub fn resolve(&self) -> ResolvedRenderPlan {
        let optics_active = self.optics.is_active();
        let status_or_optics = self.has_active_status_or_optics();
        let sun_cascades: u8 = match self.preset {
            Sector0ShaderPreset::Off | Sector0ShaderPreset::Low => 0,
            Sector0ShaderPreset::Medium => {
                if self.entity_shadows {
                    2
                } else {
                    0
                }
            }
            Sector0ShaderPreset::High => {
                if self.entity_shadows {
                    3
                } else {
                    0
                }
            }
        };
        let cascade_count = u32::from(sun_cascades);

        match self.preset {
            Sector0ShaderPreset::Off => ResolvedRenderPlan {
                // FLIR needs EntityHeatTexture & G-buffer entity tags; other OFF status overlays
                // can still run post_chain without full HDR lighting/shadows.
                use_hdr_pipeline: self.optics.is_flir(),
                run_post_chain: status_or_optics,
                cascade_count,
                sun_cascades,
                max_spotlight_shadows: 0,
                max_dynamic_lights: 0,
                use_tiled_culling: false,
                enable_godrays: false,
                enable_water_pass: false,
                enable_bloom: false,
                enable_atmosphere: false,
                enable_decals: false,
                enable_vfx: true,
                disable_mcrs_translucent: false,
                enable_sscs: false,
                sscs_high: false,
                enable_gtao: false,
                gtao_high: false,
                enable_cloud_shadows: false,
                enable_puddles: false,
                enable_puddle_ripples: false,
                enable_macro_var: false,
                enable_sss: false,
                enable_cas: false,
                ambient_particle_budget: 0,
            },
            Sector0ShaderPreset::Low => ResolvedRenderPlan {
                use_hdr_pipeline: true,
                run_post_chain: true,
                cascade_count,
                sun_cascades,
                max_spotlight_shadows: 0,
                max_dynamic_lights: if self.dynamic_lights { 32 } else { 0 },
                use_tiled_culling: false,
                enable_godrays: false,
                enable_water_pass: false,
                enable_bloom: false,
                enable_atmosphere: self.sun_rays_and_weather && !optics_active,
                enable_decals: true,
                enable_vfx: true,
                disable_mcrs_translucent: false,
                enable_sscs: false,
                sscs_high: false,
                enable_gtao: false,
                gtao_high: false,
                enable_cloud_shadows: false,
                enable_puddles: false,
                enable_puddle_ripples: false,
                enable_macro_var: !optics_active,
                enable_sss: !optics_active,
                enable_cas: !optics_active,
                ambient_particle_budget: 0,
            },
            Sector0ShaderPreset::Medium => ResolvedRenderPlan {
                use_hdr_pipeline: true,
                run_post_chain: true,
                cascade_count,
                sun_cascades,
                max_spotlight_shadows: if self.entity_shadows && self.dynamic_lights {
                    2
                } else {
                    0
                },
                max_dynamic_lights: if self.dynamic_lights { 128 } else { 0 },
                use_tiled_culling: self.dynamic_lights,
                enable_godrays: self.sun_rays_and_weather && !optics_active,
                enable_water_pass: self.water_reflections && !optics_active,
                enable_bloom: !optics_active,
                enable_atmosphere: self.sun_rays_and_weather && !optics_active,
                enable_decals: true,
                enable_vfx: true,
                disable_mcrs_translucent: self.water_reflections && !optics_active,
                enable_sscs: self.entity_shadows && !optics_active,
                sscs_high: false,
                enable_gtao: !optics_active,
                gtao_high: false,
                enable_cloud_shadows: self.sun_rays_and_weather && !optics_active,
                enable_puddles: self.sun_rays_and_weather && !optics_active,
                enable_puddle_ripples: false,
                enable_macro_var: !optics_active,
                enable_sss: !optics_active,
                enable_cas: !optics_active,
                ambient_particle_budget: if self.sun_rays_and_weather && !optics_active {
                    384
                } else {
                    0
                },
            },
            Sector0ShaderPreset::High => ResolvedRenderPlan {
                use_hdr_pipeline: true,
                run_post_chain: true,
                cascade_count,
                sun_cascades,
                max_spotlight_shadows: if self.entity_shadows && self.dynamic_lights {
                    4
                } else {
                    0
                },
                max_dynamic_lights: if self.dynamic_lights { 256 } else { 0 },
                use_tiled_culling: self.dynamic_lights,
                enable_godrays: self.sun_rays_and_weather && !optics_active,
                enable_water_pass: self.water_reflections && !optics_active,
                enable_bloom: !optics_active,
                enable_atmosphere: self.sun_rays_and_weather && !optics_active,
                enable_decals: true,
                enable_vfx: true,
                disable_mcrs_translucent: self.water_reflections && !optics_active,
                enable_sscs: self.entity_shadows && !optics_active,
                sscs_high: self.entity_shadows && !optics_active,
                enable_gtao: !optics_active,
                gtao_high: !optics_active,
                enable_cloud_shadows: self.sun_rays_and_weather && !optics_active,
                enable_puddles: self.sun_rays_and_weather && !optics_active,
                enable_puddle_ripples: self.sun_rays_and_weather && !optics_active,
                enable_macro_var: !optics_active,
                enable_sss: !optics_active,
                enable_cas: !optics_active,
                ambient_particle_budget: if self.sun_rays_and_weather && !optics_active {
                    1024
                } else {
                    0
                },
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_preset_cycle_and_parse() {
        assert_eq!(Sector0ShaderPreset::Off.next(), Sector0ShaderPreset::Low);
        assert_eq!(Sector0ShaderPreset::Low.next(), Sector0ShaderPreset::Medium);
        assert_eq!(
            Sector0ShaderPreset::Medium.next(),
            Sector0ShaderPreset::High
        );
        assert_eq!(Sector0ShaderPreset::High.next(), Sector0ShaderPreset::Off);

        assert_eq!(
            Sector0ShaderPreset::parse("HIGH"),
            Some(Sector0ShaderPreset::High)
        );
        assert_eq!(
            Sector0ShaderPreset::parse("med"),
            Some(Sector0ShaderPreset::Medium)
        );
        assert_eq!(Sector0ShaderPreset::parse("invalid"), None);
    }

    #[test]
    fn test_off_preset_bypasses_hdr_and_restores_mcrs_translucent() {
        let cfg = Sector0RenderConfig {
            preset: Sector0ShaderPreset::Off,
            ..Default::default()
        };
        let plan = cfg.resolve();
        assert!(!plan.use_hdr_pipeline);
        assert!(!plan.run_post_chain);
        assert!(!plan.disable_mcrs_translucent);
        assert_eq!(plan.cascade_count, 0);
        assert_eq!(plan.sun_cascades, 0);
        assert!(!plan.enable_water_pass);
        assert!(!plan.enable_bloom);
    }

    #[test]
    fn test_optics_matrix_suppresses_water_and_forces_pipeline_on_flir_nvg() {
        let flir_off = Sector0RenderConfig {
            preset: Sector0ShaderPreset::Off,
            optics: OpticsMode::FlirWhiteHot,
            ..Default::default()
        };
        let plan_flir_off = flir_off.resolve();
        assert!(plan_flir_off.use_hdr_pipeline);
        assert!(plan_flir_off.run_post_chain);
        assert!(!plan_flir_off.enable_water_pass);
        assert!(!plan_flir_off.enable_godrays);

        let nvg_high = Sector0RenderConfig {
            preset: Sector0ShaderPreset::High,
            optics: OpticsMode::Nvg,
            ..Default::default()
        };
        let plan_nvg = nvg_high.resolve();
        assert!(plan_nvg.use_hdr_pipeline);
        assert!(!plan_nvg.enable_water_pass);
        assert!(!plan_nvg.enable_godrays);
        assert!(!plan_nvg.enable_bloom);
        assert!(!plan_nvg.disable_mcrs_translucent);
    }

    #[test]
    fn test_tier_budgets_match_spec() {
        let low = Sector0RenderConfig {
            preset: Sector0ShaderPreset::Low,
            ..Default::default()
        }
        .resolve();
        assert_eq!(low.max_dynamic_lights, 32);
        assert_eq!(low.cascade_count, 0);
        assert_eq!(low.sun_cascades, 0);
        assert!(!low.use_tiled_culling);

        let med = Sector0RenderConfig {
            preset: Sector0ShaderPreset::Medium,
            ..Default::default()
        }
        .resolve();
        assert_eq!(med.max_dynamic_lights, 128);
        assert_eq!(med.cascade_count, 2);
        assert_eq!(med.sun_cascades, 2);
        assert_eq!(med.max_spotlight_shadows, 2);
        assert!(med.enable_godrays);
        assert!(med.enable_water_pass);

        let high = Sector0RenderConfig {
            preset: Sector0ShaderPreset::High,
            ..Default::default()
        }
        .resolve();
        assert_eq!(high.max_dynamic_lights, 256);
        assert_eq!(high.cascade_count, 3);
        assert_eq!(high.sun_cascades, 3);
        assert_eq!(high.max_spotlight_shadows, 4);
        assert!(high.use_tiled_culling);
        assert!(high.enable_godrays);
        assert!(high.enable_water_pass);
        assert!(high.disable_mcrs_translucent);
    }

    #[test]
    fn test_non_finite_status_strengths_clamp_cleanly() {
        let mut cfg = Sector0RenderConfig {
            preset: Sector0ShaderPreset::Off,
            concussion_strength: f32::NAN,
            medical_desat: f32::INFINITY,
            uav_signal_noise: -5.0,
            scope_dof_strength: 2.5,
            ..Default::default()
        };
        cfg.sanitize();
        assert_eq!(cfg.concussion_strength, 0.0);
        assert_eq!(cfg.medical_desat, 0.0);
        assert_eq!(cfg.uav_signal_noise, 0.0);
        assert_eq!(cfg.scope_dof_strength, 1.0);
        assert!(cfg.has_active_status_or_optics());
    }
}
