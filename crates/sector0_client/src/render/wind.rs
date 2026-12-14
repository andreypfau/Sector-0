//! One wave phase for the colour pass, directional shadows and airborne details.
use bevy::prelude::*;
use mcrs_minecraft_client_world::clock_sync::ClientGameTime;

pub(super) fn seconds(tick: Option<i64>, fraction: f32, elapsed: f64) -> f64 {
    // All three angular rates (1.65, 4.5, 2.3) are multiples of 1/20.
    let time = tick.map_or(elapsed, |t| (t as f64 + f64::from(fraction)) * 0.05);
    time.rem_euclid(40.0 * std::f64::consts::PI)
}

pub(super) fn clock(world: &World) -> f64 {
    seconds(
        world.get_resource::<ClientGameTime>().and_then(|v| v.0),
        world
            .get_resource::<Time<Fixed>>()
            .map_or(0., |t| t.overstep_fraction()),
        world
            .get_resource::<Time>()
            .map_or(0., Time::elapsed_secs_f64),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn both_clients_share_the_same_wind_even_after_a_late_login() {
        let tick = 4_800_000_000;
        let a = seconds(Some(tick), 0.75, 4_326.);
        let b = seconds(Some(tick), 0.75, 2.);
        assert_eq!(a, b);
        assert!(a < 126.);
        assert!((seconds(None, 0., 12.5) - 12.5).abs() < 1e-10);
        let c = seconds(Some(tick + 1), 0., 2.0125);
        for hz in [1.65_f64, 4.5, 2.3] {
            assert!(((a * hz + hz * 0.0125).sin() - (c * hz).sin()).abs() < 1e-5);
        }
    }

    #[test]
    fn wrapping_time_preserves_the_gust_and_both_flutter_frequencies() {
        for t in [125.66, 125.67, 25_911.625, 3600. * 24. * 90.] {
            let at = seconds(None, 0., t);
            assert!((0.0..126.).contains(&at));
            for hz in [1.65_f64, 4.5, 2.3] {
                assert!(((at * hz).sin() - (t * hz).sin()).abs() < 1e-6);
                assert!(((at * hz).cos() - (t * hz).cos()).abs() < 1e-6);
            }
        }
    }
}
