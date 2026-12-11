use bevy::prelude::*;
use mcrs_minecraft_dimension_environment::environment::WeatherLevel;
use mcrs_minecraft_render::CameraOrigin;
use sector0_protocol::ServerMessage;

use crate::protocol_bridge::Sector0ServerEvent;

pub const MAX_SHOCK_RINGS: usize = 4;

#[derive(Clone, Copy, Debug)]
pub struct ShockRing {
    pub origin_world: [f64; 3],
    pub age_sec: f32,
    pub max_age_sec: f32,
    pub max_radius_m: f32,
}

#[derive(Resource, Clone, Debug)]
pub struct Sector0AtmosphereState {
    pub rain_level: f32,
    pub thunder_level: f32,
    pub wetness: f32,
    pub ground_mist_base_y: f32,
    pub combat_haze: f32,
    pub blast_dust_veil: f32,
    pub shock_rings: Vec<ShockRing>,
}

impl Default for Sector0AtmosphereState {
    fn default() -> Self {
        Self {
            rain_level: 0.0,
            thunder_level: 0.0,
            wetness: 0.0,
            ground_mist_base_y: 62.0,
            combat_haze: 0.0,
            blast_dust_veil: 0.0,
            shock_rings: Vec::new(),
        }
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
        self.shock_rings.push(ShockRing {
            origin_world,
            age_sec: 0.0,
            max_age_sec: 0.65,
            max_radius_m: max_radius_m.clamp(2.0, 45.0),
        });
        self.combat_haze = (self.combat_haze + 0.18).min(0.85);
        self.blast_dust_veil = (self.blast_dust_veil + 0.25).min(0.75);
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

        self.rain_level += (target_rain - self.rain_level) * (dt * 3.0).min(1.0);
        self.thunder_level += (target_thunder - self.thunder_level) * (dt * 3.0).min(1.0);
        let wet_rate = if target_rain > self.wetness {
            0.18
        } else {
            0.05
        };
        self.wetness = (self.wetness + (target_rain - self.wetness) * (dt * wet_rate).min(1.0))
            .clamp(0.0, 1.0);

        self.ground_mist_base_y = compute_ground_mist_base_y(62.0, local_ground_y);
        self.combat_haze = (self.combat_haze - dt * 0.04).max(0.0);
        self.blast_dust_veil = (self.blast_dust_veil - dt * 0.22).max(0.0);

        self.shock_rings.retain_mut(|r| {
            r.age_sec += dt;
            r.age_sec < r.max_age_sec
        });
    }
}

pub struct Sector0AtmospherePlugin;

impl Plugin for Sector0AtmospherePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Sector0AtmosphereState>()
            .add_systems(Update, (consume_atmosphere_events, tick_atmosphere).chain());
    }
}

fn consume_atmosphere_events(
    mut events: MessageReader<Sector0ServerEvent>,
    mut atm: ResMut<Sector0AtmosphereState>,
) {
    for ev in events.read() {
        match &ev.message {
            ServerMessage::BlastWaveEvent(b) => {
                atm.push_shock_ring(b.origin, b.max_radius_m);
            }
            ServerMessage::ProjectileImpact(imp) => {
                atm.push_shock_ring(imp.pos, 8.0);
            }
            _ => {}
        }
    }
}

fn tick_atmosphere(
    time: Res<Time>,
    weather: Option<Res<WeatherLevel>>,
    origin: Option<Res<CameraOrigin>>,
    mut atm: ResMut<Sector0AtmosphereState>,
) {
    let (rain, thunder) = weather
        .as_deref()
        .map_or((0.0, 0.0), |w| (w.rain, w.thunder));
    let local_ground = origin.map(|o| (o.section.y * 16) as f32 + o.offset.y - 1.6);
    atm.step(time.delta_secs(), rain, thunder, local_ground);
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
