//! Debug-only fixtures. Use a separate, unadvertised world. Clouds require a flat world.
//! No commands or client packets can enable these. Never used by release builds.
use crate::net_bridge::environment::Subscriber;
use crate::vehicle_plugin::{NextIds, SmokeCloudEntry, SmokeClouds};
use bevy_ecs::prelude::{Local, Query, ResMut, With};
use glam::{DVec3, Vec3};
use std::net::{IpAddr, Ipv4Addr};

pub mod telemetry;

#[derive(Default)]
pub struct Config {
    local: bool,
    pub(crate) clouds: usize,
}

impl Config {
    fn new(
        enabled: Option<&str>,
        preset: Option<&str>,
        announce: Option<&str>,
        clouds: Option<&str>,
    ) -> Self {
        // An ordinary biome and terrain generator, but the same loopback-only sockets.
        if enabled == Some("climate") && announce == Some("false") {
            return Self {
                local: true,
                clouds: 0,
            };
        }
        if enabled != Some("1") || preset != Some("flat") || announce != Some("false") {
            return Self::default();
        }
        let clouds = match clouds {
            Some("1") => 1,
            Some("4") => 4,
            Some("12") => 12,
            _ => 0,
        };
        Self {
            local: true,
            clouds,
        }
    }

    pub fn from_env() -> Self {
        let value = |k| std::env::var(k).ok();
        Self::new(
            value("SECTOR0_QA_LOCAL").as_deref(),
            value("MCRS_WORLD_PRESET").as_deref(),
            value("MCRS_LAN_ANNOUNCE").as_deref(),
            value("SECTOR0_QA_CLOUDS").as_deref(),
        )
    }

    pub fn bind_ip(&self, normal: IpAddr) -> IpAddr {
        if self.local {
            Ipv4Addr::LOCALHOST.into()
        } else {
            normal
        }
    }
}

/// A row of grey volumes across a flat QA grove. Wait for a subscriber
/// before starting the timer so that shader compilation cannot skip the test.
pub(crate) fn preview(
    clients: Query<(), With<Subscriber>>,
    mut timer: Local<u32>,
    mut ids: ResMut<NextIds>,
    mut raw: ResMut<SmokeClouds>,
) {
    if clients.is_empty() {
        return;
    }
    *timer = timer.wrapping_add(1);
    if *timer % 640 != 60 {
        return;
    }
    let count = Config::from_env().clouds;
    if !raw.0.is_empty() {
        return;
    }
    for slot in 0..count {
        let column = match slot % 4 {
            0 => 0.,
            1 => -1.,
            2 => 1.,
            _ => 2.,
        };
        raw.0.push(SmokeCloudEntry {
            cloud_id: ids.alloc_smoke(),
            vehicle_id: 0,
            center: DVec3::new(128.5 + column * 5.5, -58.7, 9.5 + 6. * (slot / 4) as f64),
            velocity: Vec3::new(0.65, 0.12, 0.),
            radius_m: 3.75,
            remaining_s: 24.,
            blocks_thermal: true,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{IpAddr, Ipv4Addr};

    #[test]
    fn climate_audits_use_loopback_and_never_receive_flat_world_fixtures() {
        for preset in [Some("normal"), Some("flat"), None] {
            let qa = Config::new(Some("climate"), preset, Some("false"), Some("12"));
            assert!(qa.bind_ip(Ipv4Addr::UNSPECIFIED.into()).is_loopback());
            assert_eq!(qa.clouds, 0);
        }
    }

    #[test]
    fn qa_world_is_explicit_flat_local_only_and_cannot_reconfigure_normal_play() {
        let config = Config::new(Some("1"), Some("flat"), Some("false"), Some("12"));
        assert_eq!(config.clouds, 12);
        assert!(config.bind_ip(Ipv4Addr::UNSPECIFIED.into()).is_loopback());
        assert_eq!(
            config.bind_ip(Ipv4Addr::UNSPECIFIED.into()),
            IpAddr::V4(Ipv4Addr::LOCALHOST)
        );
        for other in [
            Config::new(None, Some("flat"), Some("false"), Some("1")),
            Config::new(Some("1"), Some("normal"), Some("false"), Some("1")),
            Config::new(Some("1"), Some("flat"), Some("true"), Some("4")),
        ] {
            assert_eq!(other.clouds, 0);
            assert!(other.bind_ip(Ipv4Addr::UNSPECIFIED.into()).is_unspecified());
        }
        let invalid = Config::new(Some("1"), Some("flat"), Some("false"), Some("65536"));
        assert_eq!(invalid.clouds, 0);
    }
}
