//! Times are fractions of the animated phase. Keep the original speed of each
//! recording and avoid scheduling future markers past cancellation.

use super::{InterfaceCue, PlaySoundRequest};
use bevy::prelude::MessageWriter;
use sector0_protocol::messages::{
    BODY_ACTION_BIPOD_DEPLOY, BODY_ACTION_BIPOD_FOLD, RELOAD_PHASE_CYCLIC_CANCEL,
    RELOAD_PHASE_CYCLIC_EMPTY_START, RELOAD_PHASE_CYCLIC_END, RELOAD_PHASE_CYCLIC_LOOP,
    RELOAD_PHASE_CYCLIC_START, RELOAD_PHASE_DRY, RELOAD_PHASE_TACTICAL, reload_state_cycle,
    reload_state_phase,
};

const RELEASE: &str = "weapon/tarkov_art09/gen_mag_release.ogg";
const OUT: &str = "weapon/tarkov_art09/gen_mag_out.ogg";
const SEAT: &str = "weapon/tarkov_art09/gen_mag_in.ogg";
const LOCK: &str = "weapon/tarkov_art09/gen_mag_shaftlock.ogg";
const BACK: &str = "weapon/tarkov_art09/aiax_bolt_out.ogg";
const CLOSE: &str = "weapon/tarkov_art09/aiax_bolt_in.ogg";
const PUMP_OUT: &str = "weapon/tarkov_art09/moss500_pump_out.ogg";
const PUMP_IN: &str = "weapon/tarkov_art09/moss500_pump_in.ogg";
const CLACK: &str = "weapon/bolt_clack_1.ogg";
const SLIDE: &str = "weapon/tarkov_art09/ak74_slider_up.ogg";
const IN1: &str = "weapon/tarkov_art09/mr133_shell_in1.ogg";
const IN2: &str = "weapon/tarkov_art09/mr133_shell_in2.ogg";
const LINKS: &str = "weapon/tarkov_art09/aiax_mag_in_rattle.ogg";
const PLACE: &str = "weapon/tarkov_art09/ak74_mag_hit.ogg";
pub(super) const FIELD: &str = "weapon/handling24/field_shot_return.ogg";
pub(super) const ROOM: &str = "weapon/handling24/room_shot_return.ogg";

type Marks = &'static [(f32, &'static str, f32)];
const ROCK: Marks = &[
    (0.138, RELEASE, 0.81),
    (0.212, OUT, 0.81),
    (0.686, SEAT, 0.81),
    (0.854, LOCK, 0.81),
];
const STRAIGHT: Marks = &[
    (0.138, RELEASE, 0.81),
    (0.184, OUT, 0.81),
    (0.686, SEAT, 0.81),
    (0.802, LOCK, 0.81),
];
const BELT: Marks = &[
    (0.077, RELEASE, 0.81),
    (0.28152, RELEASE, 0.81),
    (0.30636, OUT, 0.81),
    (0.57744, SEAT, 0.81),
    (0.64008, LOCK, 0.81),
    (0.676, LINKS, 0.52),
    (0.773, PLACE, 0.49),
    (0.897, CLACK, 0.81),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Feed {
    Rock,
    Straight,
    Pistol,
    Belt,
    Manual,
    Internal,
    Pump,
    Tube,
}
use Feed::*;

pub(crate) struct Bank {
    id: &'static str,
    takes: [&'static str; 2],
    pub gain: f32,
    feed: Feed,
}

const fn model(id: &'static str, shot: &'static str, gain: f32, feed: Feed) -> Bank {
    Bank {
        id,
        takes: [shot; 2],
        gain,
        feed,
    }
}

const fn pair(
    id: &'static str,
    shot_a: &'static str,
    shot_b: &'static str,
    gain: f32,
    feed: Feed,
) -> Bank {
    Bank {
        id,
        takes: [shot_a, shot_b],
        gain,
        feed,
    }
}

const BANKS: &[Bank] = &[
    model("s0_pkm", "weapon/svds_shot_1p.ogg", 1.04, Belt),
    pair(
        "s0_m249",
        "weapon/tarkov_m4_shot_1p_1.ogg",
        "weapon/tarkov_m4_shot_1p_2.ogg",
        1.02,
        Belt,
    ),
    model("s0_m240b", "weapon/svds_shot_1p.ogg", 1.04, Belt),
    pair(
        "s0_rpk74",
        "weapon/tarkov_ak_shot_1p_1.ogg",
        "weapon/tarkov_ak_shot_1p_2.ogg",
        1.02,
        Rock,
    ),
    model("s0_sv98", "weapon/awm_shot_1p.ogg", 1.00, Manual),
    model("s0_m24", "weapon/svds_shot_1p.ogg", 1.00, Internal),
    model("awm_338", "weapon/awm_shot_1p.ogg", 1.02, Manual),
    model("s0_m82", "weapon/awm_shot_1p.ogg", 1.08, Straight),
    model("svds", "weapon/svds_shot_1p.ogg", 1.00, Rock),
    pair(
        "ak12_2023",
        "weapon/tarkov_ak_shot_1p_1.ogg",
        "weapon/tarkov_ak_shot_1p_2.ogg",
        1.00,
        Rock,
    ),
    pair(
        "s0_ember",
        "weapon/tarkov_ak_shot_1p_1.ogg",
        "weapon/tarkov_ak_shot_1p_2.ogg",
        1.00,
        Rock,
    ),
    pair(
        "s0_cinder",
        "weapon/tarkov_m4_shot_1p_2.ogg",
        "weapon/tarkov_m4_shot_1p_1.ogg",
        1.00,
        Straight,
    ),
    pair(
        "m4a1_block2",
        "weapon/tarkov_m4_shot_1p_1.ogg",
        "weapon/tarkov_m4_shot_1p_2.ogg",
        1.00,
        Straight,
    ),
    model("s0_ochre", "weapon/svds_shot_1p.ogg", 1.00, Straight),
    pair(
        "s0_dune",
        "weapon/tarkov_m4_shot_1p_1.ogg",
        "weapon/tarkov_m4_shot_1p_2.ogg",
        1.00,
        Straight,
    ),
    pair(
        "s0_slate",
        "weapon/tarkov_ak_shot_1p_1.ogg",
        "weapon/tarkov_ak_shot_1p_2.ogg",
        1.00,
        Rock,
    ),
    pair(
        "s0_rift",
        "weapon/tarkov_art09/shotgun_shot_1p_1.ogg",
        "weapon/tarkov_art09/shotgun_shot_1p_2.ogg",
        1.00,
        Pump,
    ),
    pair(
        "s0_taiga",
        "weapon/tarkov_art09/shotgun_shot_1p_2.ogg",
        "weapon/tarkov_art09/shotgun_shot_1p_1.ogg",
        1.00,
        Tube,
    ),
    pair(
        "s0_nocturne",
        "weapon/tarkov_art09/shotgun_shot_1p_1.ogg",
        "weapon/tarkov_art09/shotgun_shot_1p_2.ogg",
        1.00,
        Tube,
    ),
    pair(
        "s0_storm",
        "weapon/tarkov_art09/shotgun_shot_1p_2.ogg",
        "weapon/tarkov_art09/shotgun_shot_1p_1.ogg",
        1.00,
        Rock,
    ),
    model("glock17", "weapon/glock17_shot_1p.ogg", 1.00, Pistol),
    model("deagle_50", "weapon/deagle_shot_1p.ogg", 1.00, Pistol),
];

pub(crate) fn bank(id: &str) -> Option<&'static Bank> {
    BANKS.iter().find(|b| b.id == id)
}

pub(super) fn prewarm() -> impl Iterator<Item = &'static str> {
    let mut paths: Vec<_> = BANKS.iter().flat_map(|b| b.takes).collect();
    paths.extend([
        RELEASE,
        OUT,
        SEAT,
        LOCK,
        BACK,
        CLOSE,
        PUMP_OUT,
        PUMP_IN,
        CLACK,
        SLIDE,
        IN1,
        IN2,
        LINKS,
        PLACE,
        FIELD,
        ROOM,
        "weapon/ak12_2023/shot.ogg",
        "weapon/s0_ember/shot.ogg",
    ]);
    paths.sort_unstable();
    paths.dedup();
    paths.into_iter()
}

impl Bank {
    pub(super) fn shot(&self, variant: usize) -> &'static str {
        let [a, b] = self.takes;
        if variant & 1 == 0 { a } else { b }
    }

    pub fn check(&self) -> Marks {
        match self.feed {
            Rock => ROCK,
            Straight | Manual | Pistol => STRAIGHT,
            Belt => &[(0.162, RELEASE, 0.81), (0.791, CLACK, 0.81)],
            Internal => &[(0.119, BACK, 0.81), (0.817, CLOSE, 0.81)],
            Tube | Pump => &[(0.36, CLACK, 0.81)],
        }
    }

    pub fn reload(&self, raw: u8, empty: bool) -> Marks {
        // The server already repeats the insertion phase once per round.
        // Normalize the fixed intro and outro independently of capacity.
        match (reload_state_phase(raw), self.feed) {
            (RELOAD_PHASE_CYCLIC_START, Internal) => {
                &[(0.119 / (0.205 + 0.134 * (0.797 - 0.205)), BACK, 0.81)]
            }
            // EmptyStart includes the first complete insertion. These are the
            // exported landmarks divided by (feed.begin + feed.period).
            (RELOAD_PHASE_CYCLIC_EMPTY_START, Internal) => {
                &[(0.26141283, BACK, 0.81), (0.8276898, CLACK, 0.81)]
            }
            (RELOAD_PHASE_CYCLIC_EMPTY_START, Tube | Pump) => &[(0.75434124, IN1, 0.81)],
            (RELOAD_PHASE_CYCLIC_LOOP, Internal) => &[(0.541, CLACK, 0.81)],
            (RELOAD_PHASE_CYCLIC_LOOP, Tube | Pump)
                if reload_state_cycle(raw).is_multiple_of(2) != empty =>
            {
                &[(0.541, IN1, 0.81)]
            }
            (RELOAD_PHASE_CYCLIC_LOOP, Tube | Pump) => &[(0.541, IN2, 0.81)],
            (RELOAD_PHASE_CYCLIC_END | RELOAD_PHASE_CYCLIC_CANCEL, Internal) => {
                &[((0.817 - 0.797) / (1.0 - 0.797), CLOSE, 0.81)]
            }
            (RELOAD_PHASE_CYCLIC_END, Pump) if empty => {
                &[(0.191, PUMP_OUT, 0.81), (0.589, PUMP_IN, 0.81)]
            }
            (RELOAD_PHASE_CYCLIC_END, Tube) if empty => {
                &[(0.214, BACK, 0.81), (0.622, CLOSE, 0.81)]
            }
            (RELOAD_PHASE_TACTICAL, Belt) => BELT,
            (RELOAD_PHASE_TACTICAL, Rock) => ROCK,
            (RELOAD_PHASE_TACTICAL, Straight | Manual | Pistol) => STRAIGHT,
            (RELOAD_PHASE_DRY, Belt) => &[
                (0.063987, RELEASE, 0.81),
                (0.233943, RELEASE, 0.81),
                (0.254585, OUT, 0.81),
                (0.479853, SEAT, 0.81),
                (0.531906, LOCK, 0.81),
                (0.676 * 0.831, LINKS, 0.52),
                (0.773 * 0.831, PLACE, 0.49),
                (0.745407, CLACK, 0.81),
                (0.867166, BACK, 0.81),
                (0.936118, CLOSE, 0.81),
            ],
            (RELOAD_PHASE_DRY, Rock) => &[
                (0.104466, RELEASE, 0.81),
                (0.160484, OUT, 0.81),
                (0.519302, SEAT, 0.81),
                (0.646478, LOCK, 0.81),
                (0.809002, BACK, 0.81),
                (0.908146, CLOSE, 0.81),
            ],
            (RELOAD_PHASE_DRY, Straight) => &[
                (0.104466, RELEASE, 0.81),
                (0.139288, OUT, 0.81),
                (0.519302, SEAT, 0.81),
                (0.607114, LOCK, 0.81),
                (0.809002, BACK, 0.81),
                (0.908146, CLOSE, 0.81),
            ],
            (RELOAD_PHASE_DRY, Pistol) => &[
                (0.104466, RELEASE, 0.81),
                (0.139288, OUT, 0.81),
                (0.519302, SEAT, 0.81),
                (0.607114, LOCK, 0.81),
                (0.810703, SLIDE, 0.81),
                (0.894295, CLACK, 0.81),
            ],
            (RELOAD_PHASE_DRY, Manual) => &[
                (0.095496, RELEASE, 0.81),
                (0.127328, OUT, 0.81),
                (0.474712, SEAT, 0.81),
                (0.554984, LOCK, 0.81),
                (0.757912, BACK, 0.81),
                (0.883576, CLOSE, 0.81),
            ],
            _ => &[],
        }
    }

    pub fn cycle(&self) -> Marks {
        match self.feed {
            Manual | Internal => &[(0.24, BACK, 0.65), (0.61, CLOSE, 0.66)],
            Pump => &[(0.19, PUMP_OUT, 0.65), (0.61, PUMP_IN, 0.66)],
            _ => &[],
        }
    }
}

pub(crate) fn bipod(action: u8) -> Marks {
    match action {
        BODY_ACTION_BIPOD_DEPLOY => &[
            (0.28, RELEASE, 0.48),
            (0.66, LOCK, 0.67),
            (0.924, CLACK, 0.43),
        ],
        BODY_ACTION_BIPOD_FOLD => &[(0.37, RELEASE, 0.55), (0.74, LOCK, 0.66)],
        _ => &[],
    }
}

fn crossed(marks: Marks, from: f32, to: f32) -> impl Iterator<Item = InterfaceCue> {
    marks
        .iter()
        .filter(move |&&(t, _, _)| from < t && t <= to)
        .map(|&(_, clip, gain)| InterfaceCue {
            clip,
            gain,
            rate: 1.0,
        })
}

pub(crate) fn emit(
    marks: Marks,
    from: f32,
    to: f32,
    cues: &mut Option<MessageWriter<InterfaceCue>>,
    requests: &mut MessageWriter<PlaySoundRequest>,
) {
    for cue in crossed(marks, from, to) {
        if let Some(writer) = cues.as_mut() {
            writer.write(cue);
        } else {
            requests.write(PlaySoundRequest {
                relative_path: cue.clip.to_owned(),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handling_shots_use_tarkov_1p_masters_with_audible_decay() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../client/src/main/resources/assets/sector0/sounds");
        let warm: Vec<_> = prewarm().collect();
        for id in [
            "s0_pkm",
            "s0_m249",
            "s0_m240b",
            "s0_rpk74",
            "ak12_2023",
            "s0_ember",
            "s0_dune",
            "s0_slate",
        ] {
            for index in 0..2 {
                let path =
                    super::super::infantry_shot_clip_for_weapon(Some(id), 0, false, true, index);
                assert!(
                    super::super::is_1p_gunshot_clip(path),
                    "{id} must route to Tarkov _shot_1p master (got {path})"
                );
                assert!(
                    !super::super::is_premixed_pd3_shot(path),
                    "{id} must not use truncated PD3 shot ({path})"
                );
                assert!(warm.contains(&path));
                assert!(!super::super::environment::is_weapon_handling_foley(path));
                let data = kira::sound::static_sound::StaticSoundData::from_file(root.join(path))
                    .unwrap_or_else(|e| panic!("decode {path}: {e}"));
                let sr = data.sample_rate as usize;
                let peak = data
                    .frames
                    .iter()
                    .map(|s| s.left.abs().max(s.right.abs()))
                    .fold(0.0_f32, f32::max);
                assert!((0.40..=3.0).contains(&peak), "{path} peak {peak}");
                assert!(data.frames.len() > sr, "{path} truncated");
            }
        }
    }

    #[test]
    fn markers_use_half_open_intervals_and_skip_backward_seeks() {
        for b in BANKS {
            for marks in [
                b.check(),
                b.reload(RELOAD_PHASE_DRY, true),
                b.cycle(),
                b.reload(RELOAD_PHASE_TACTICAL, false),
                bipod(BODY_ACTION_BIPOD_DEPLOY),
                bipod(BODY_ACTION_BIPOD_FOLD),
            ] {
                let emitted = (1..=25)
                    .flat_map(|i| crossed(marks, (i - 1) as f32 / 25., i as f32 / 25.))
                    .map(|c| c.clip)
                    .collect::<Vec<_>>();
                assert_eq!(
                    emitted,
                    marks.iter().map(|m| m.1).collect::<Vec<_>>(),
                    "{}",
                    b.id
                );
                assert_eq!(crossed(marks, 0.9, 0.1).count(), 0);
            }
        }
        assert_eq!(BANKS.len(), 22);
        assert_eq!(BANKS.iter().filter(|b| !b.cycle().is_empty()).count(), 4);
    }

    #[test]
    fn loose_rounds_are_counted_per_loop_and_empty_pump_only_on_completion() {
        let b = bank("s0_rift").unwrap();
        assert_eq!(
            b.reload(RELOAD_PHASE_CYCLIC_EMPTY_START, true),
            &[(0.75434124, IN1, 0.81)]
        );
        assert_eq!(
            b.reload(RELOAD_PHASE_CYCLIC_LOOP, true),
            &[(0.541, IN2, 0.81)]
        );
        assert_eq!(
            b.reload(RELOAD_PHASE_CYCLIC_LOOP, false),
            &[(0.541, IN1, 0.81)]
        );
        assert_eq!(
            bank("s0_m24")
                .unwrap()
                .reload(RELOAD_PHASE_CYCLIC_EMPTY_START, true)
                .len(),
            2
        );
        assert!(b.reload(RELOAD_PHASE_CYCLIC_CANCEL, true).is_empty());
        assert!(b.reload(RELOAD_PHASE_CYCLIC_END, false).is_empty());
        assert_eq!(b.reload(RELOAD_PHASE_CYCLIC_END, true).len(), 2);
    }
}
