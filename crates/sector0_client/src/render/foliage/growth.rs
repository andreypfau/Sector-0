// Use the legacy dimension-only field until a server supplies its world decor.
pub(super) fn field_seed(key: &str, decor: Option<u32>) -> u32 {
    dimension_seed(key) ^ decor.unwrap_or_default().rotate_left(11)
}

pub(super) fn dimension_seed(key: &str) -> u32 {
    key.bytes().fold(0x811c_9dc5, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    })
}

fn hash([x, y, z]: [i32; 3], seed: u32) -> u32 {
    let mut h = seed
        ^ (x as u32).wrapping_mul(0x8da6_b343)
        ^ (y as u32).wrapping_mul(0xd816_3841)
        ^ (z as u32).wrapping_mul(0xcb1a_b31f);
    h = (h ^ (h >> 16)).wrapping_mul(0x7feb_352d);
    h = (h ^ (h >> 15)).wrapping_mul(0x846c_a68b);
    h ^ (h >> 16)
}

// Interpolate broad 12 m colour patches in world space, with one shade
// of local variation. Keep the lattice continuous through negative chunks.
pub(super) fn tone([x, y, z]: [i32; 3], seed: u32) -> u8 {
    let cell = |v: i32| v.div_euclid(12);
    let blend = |v: i32, a: f32, b: f32| {
        let t = v.rem_euclid(12) as f32 / 12.;
        a + (b - a) * t * t * (3. - 2. * t)
    };
    let sample = |i, j| (hash([cell(x) + i, 0, cell(z) + j], seed) >> 27) as f32;
    let row = |j| blend(x, sample(0, j), sample(1, j));
    let local = (hash([x, y, z], seed) % 3) as f32 - 1.;
    (blend(z, row(0), row(1)) + local).round().clamp(0., 31.) as u8
}

// Three material bits per cell; the remaining five encode colour.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub(super) enum Plant {
    Other,
    Leaf,
    Turf,
    Grass,
    Lower,
    Tall,
    Wheat,
    Young,
}

pub(super) fn plant(name: &str, ripe: bool, upper: bool) -> Plant {
    match name.strip_prefix("minecraft:").unwrap_or(name) {
        "short_grass" => Plant::Grass,
        "tall_grass" if upper => Plant::Tall,
        "tall_grass" => Plant::Lower,
        "wheat" if ripe => Plant::Wheat,
        "wheat" => Plant::Young,
        "grass_block" => Plant::Turf,
        id if id.ends_with("_leaves") => Plant::Leaf,
        _ => Plant::Other,
    }
}

pub(super) struct Sprout {
    pub air: [i32; 3],
    pub offset: [u8; 3],
    pub height: u8,
    pub dry: bool,
    pub random: u32,
}

const SIDES: [[i32; 3]; 6] = [
    [0, 1, 0],
    [1, 0, 0],
    [-1, 0, 0],
    [0, 0, 1],
    [0, 0, -1],
    [0, -1, 0],
];

/// Keep the native crop/grass planes. Only their top few pixels receive
/// moving awns and blade tips. Whole tufts require an empty cell over turf.
pub(super) fn grow(
    kind: Plant,
    pos: [i32; 3],
    seed: u32,
    air: impl Fn([i32; 3]) -> bool,
    mut emit: impl FnMut(Sprout),
) -> u8 {
    let [x, y, z] = pos;
    let mut shade = tone(pos, seed);
    let leaf = kind == Plant::Leaf;
    let mut exposed = 0;
    for (i, [dx, dy, dz]) in SIDES.into_iter().take(if leaf { 6 } else { 1 }).enumerate() {
        let next = [x + dx, y + dy, z + dz];
        if !air(next) {
            continue;
        }
        exposed += 1;
        let random = hash(pos, seed.wrapping_add(i as u32));
        let byte = |n: u32| (random >> n) as u8;
        let a = 4 + byte(8) % 9;
        let b = 4 + byte(16) % 9;
        let (offset, height) = match kind {
            Plant::Leaf if byte(0) < 70 => {
                let edge = |d: i32, v| {
                    if d == 0 {
                        v
                    } else if d > 0 {
                        16
                    } else {
                        0
                    }
                };
                (
                    [
                        edge(dx, a),
                        edge(dy, b),
                        edge(dz, if dx == 0 { b } else { a }),
                    ],
                    4 + byte(24) % 5,
                )
            }
            Plant::Turf if byte(0) < 78 => ([a, 16, b], 3 + byte(24) % 7),
            Plant::Grass if byte(0) < 112 => ([a, 6, a], 4 + byte(24) % 4),
            Plant::Tall if byte(0) < 166 => ([a, 8, 16 - a], 6 + byte(24) % 6),
            Plant::Wheat if byte(0) < 192 => (
                [4 + (byte(8) & 8), 10, 4 + (byte(16) & 8)],
                5 + byte(24) % 6,
            ),
            _ => continue,
        };
        emit(Sprout {
            air: next,
            offset,
            height,
            dry: !leaf && kind != Plant::Wheat && shade > 21,
            random,
        });
    }
    if leaf {
        shade = (shade / 2 + exposed * 3).min(31);
    }
    kind as u8 | (shade << 3)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_colour_is_repeatable_and_does_not_jump_on_chunk_boundaries() {
        let seed = dimension_seed("minecraft:overworld");
        let tones = |s| (-96..96).map(|x| tone([x, 71, 4], s)).collect::<Vec<_>>();
        let row = tones(seed);
        assert_eq!(seed, field_seed("minecraft:overworld", None));
        let world_a = field_seed("minecraft:overworld", Some(42));
        assert_ne!(world_a, field_seed("minecraft:overworld", Some(43)));
        assert_ne!(tones(world_a), row);
        assert_ne!(world_a, field_seed("sector0:plain", Some(42)));
        assert_eq!(row, tones(seed));
        assert_ne!(row, tones(dimension_seed("sector0:plain")));
        assert!(row.windows(2).all(|p| p[0].abs_diff(p[1]) <= 6));
        assert!(row.iter().max().unwrap() - row.iter().min().unwrap() >= 15);
        assert!(row.iter().all(|&x| x <= 31));
    }

    #[test]
    fn cover_and_unripe_crops_get_no_decorations() {
        let young = plant("minecraft:wheat", false, false);
        assert_ne!(young, Plant::Other, "young stems must follow the wind");
        assert_ne!(young, Plant::Wheat, "only mature wheat has ears");
        let mut tips = Vec::new();
        for x in -32..32 {
            grow(young, [x, 0, 0], 91, |_| true, |card| tips.push(card));
        }
        assert!(tips.is_empty());
        assert_eq!(plant("minecraft:wheat", true, false), Plant::Wheat);
        assert_eq!(plant("minecraft:tall_grass", false, false), Plant::Lower);
        assert_eq!(plant("minecraft:tall_grass", false, true), Plant::Tall);
        assert_eq!(plant("minecraft:oak_leaves", false, false), Plant::Leaf);
        for kind in [
            Plant::Leaf,
            Plant::Turf,
            Plant::Grass,
            Plant::Tall,
            Plant::Wheat,
        ] {
            let mut cards = Vec::new();
            grow(kind, [15, 0, -16], 3, |_| false, |c| cards.push(c));
            assert!(cards.is_empty());
        }
    }

    #[test]
    fn only_air_facing_edges_sprout_including_hanging_tufts_across_a_seam() {
        for face in [[16, 5, -16], [15, 4, -16]] {
            let mut cards = Vec::new();
            for seed in 0..96 {
                grow(
                    Plant::Leaf,
                    [15, 5, -16],
                    seed,
                    |p| p == face,
                    |c| cards.push(c),
                );
            }
            assert!((8..70).contains(&cards.len()));
            for card in cards {
                assert_eq!(card.air, face);
                assert!(card.height <= 8);
            }
        }
    }

    #[test]
    fn turf_is_sparse_and_varied_but_existing_crops_only_get_tips() {
        let mut grass = Vec::new();
        let mut grain = Vec::new();
        for x in 0..256 {
            grow(Plant::Turf, [x, 1, 0], 24, |_| true, |c| grass.push(c));
            grow(Plant::Wheat, [x, 1, 0], 24, |_| true, |c| grain.push(c));
        }
        assert!((25..140).contains(&grass.len()));
        assert!(grass.iter().any(|c| c.height <= 4));
        assert!(grass.iter().any(|c| c.height >= 8));
        assert!(grass.iter().any(|c| c.dry));
        assert!(grain.len() > 80);
        assert!(
            grain
                .iter()
                .all(|c| c.offset[1] >= 10 && c.offset[1] + c.height <= 20)
        );
        assert!(grain.iter().any(|c| c.offset[1] + c.height > 16));
    }
}
