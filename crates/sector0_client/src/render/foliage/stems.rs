//! Animate the actual cutout faces produced by the terrain mesher. Keep their
//! resource-pack UVs and lighting. Switch a face only on a residency change,
//! never rebuild or rewrite terrain for individual animation frames.
use std::collections::{BTreeMap, HashMap};

mod draw;
pub(super) use draw::Native;

use super::{Cache, Extracted, FoliageGpu, HEADER, IVec3, Plant};
use bevy::prelude::{Res, ResMut, Resource};
use bevy::render::MainWorld;
use bytemuck::{Pod, Zeroable};
use mcrs_minecraft_client_world::column_store::ColumnStore;
use mcrs_minecraft_render::Terrain;
use mcrs_minecraft_render::{Placement, Upload, Uploads};
use mcrs_minecraft_volume::BlockVolume;
use mcrs_voxel::BlockPos;

const WORDS: usize = 12;
const QUAD_BYTES: u64 = (WORDS * size_of::<u32>()) as u64;
const MARK: u32 = 0x3fff_ffff;
const MAX_TRACKED: usize = 524_288;
const MAX_ACTIVE: usize = 65_536;
const NEAR: i32 = 3;

#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct Stem {
    block: [i32; 3],
    address: u32,
    positions: [u32; 4],
    style: u32,
}

struct Face {
    block: IVec3,
    kind: Plant,
    address: u32,
    raw: [u32; WORDS],
}

struct Batch {
    start: u64,
    end: u64,
    shown: bool,
    faces: Vec<Face>,
}

#[derive(Resource, Default)]
pub(super) struct Stream {
    sections: HashMap<IVec3, Batch>,
    owners: BTreeMap<u64, IVec3>,
    tracked: usize,
    near: Option<IVec3>,
    seed: u32,
    dirty: bool,
    active: Vec<Stem>,
    revision: u64,
}

// Packed xyz: 10 bits each, two blocks of overhang and 32 steps per block.
// Use the centre of all four corners, not the first vertex. Grass quads
// have a random translation and may extend over an adjacent section.
fn cell(section: IVec3, quad: &[u32; WORDS]) -> Option<IVec3> {
    let mut total = IVec3::ZERO;
    for &[xyz, ..] in quad.as_chunks::<3>().0 {
        total += IVec3::new(
            (xyz & 1023) as i32,
            ((xyz >> 10) & 1023) as i32,
            ((xyz >> 20) & 1023) as i32,
        );
    }
    let local = total / 128 - IVec3::splat(2);
    (local.min_element() >= 0 && local.max_element() < 16).then(|| section * 16 + local)
}

impl Batch {
    // Replace only contiguous runs of plant faces. All other geometry in
    // this allocation, including unrelated model quads, stays untouched.
    fn show(&mut self, shown: bool, queue: &Uploads) {
        if self.shown == shown {
            return;
        }
        self.shown = shown;
        let mut rest = self.faces.as_slice();
        while let Some(first) = rest.first() {
            let at = first.address;
            let mut words = Vec::new();
            while let Some((f, next)) = rest.split_first() {
                if f.address != at + words.len() as u32 {
                    break;
                }
                for &[xyz, uv, light] in f.raw.as_chunks::<3>().0 {
                    words.extend([if shown { MARK } else { xyz }, uv, light]);
                }
                rest = next;
            }
            queue.push(Upload::Geometry(Placement {
                vertices: (u64::from(at) * 4, words),
                ..Default::default()
            }));
        }
    }
}

impl Stream {
    fn forget(&mut self, at: IVec3) {
        if let Some(old) = self.sections.remove(&at) {
            self.owners.remove(&old.start);
            self.tracked -= old.faces.len();
            self.dirty |= old.shown;
        }
    }

    fn observe(&mut self, p: &Placement, classify: impl Fn(IVec3) -> Plant) {
        // Our sparse updates and the renderer's draw-table refreshes don't
        // carry a section record. They must never be treated as a new mesh.
        let [desc] = p.sections.1.as_slice() else {
            return;
        };
        let at = IVec3::from_array(desc.section);
        let (start, vertices) = &p.vertices;
        let start = *start;
        let Some(end) = start.checked_add(size_of_val(vertices.as_slice()) as u64) else {
            return;
        };
        if start == end {
            self.forget(at);
            return;
        }
        // While a large upload is draining the exact same entry may be
        // observed again. A genuine remesh is invalidated by SectionDrawn.
        if self
            .sections
            .get(&at)
            .is_some_and(|b| b.start == start && b.end == end)
        {
            return;
        }
        self.forget(at);
        // Vertex arenas recycle byte ranges even across unrelated sections.
        // Never restore into a range already reassigned to somebody else.
        while let Some((_, &owner)) = self.owners.range(..end).next_back() {
            if self.sections.get(&owner).is_none_or(|b| b.end <= start) {
                break;
            }
            self.forget(owner);
        }
        let (quads, tail) = vertices.as_chunks::<WORDS>();
        if desc.scale != 1
            || !tail.is_empty()
            || !start.is_multiple_of(QUAD_BYTES)
            || end / 4 > u64::from(u32::MAX)
        {
            return;
        }
        let mut faces = Vec::new();
        for (i, raw) in quads.iter().enumerate() {
            let Some(block) = cell(at, raw) else { continue };
            let kind = classify(block);
            if matches!(
                kind,
                Plant::Grass | Plant::Lower | Plant::Tall | Plant::Wheat | Plant::Young
            ) {
                if faces.len() + self.tracked >= MAX_TRACKED {
                    return;
                }
                let address = (start / 4) as u32 + (i * WORDS) as u32;
                faces.push(Face {
                    block,
                    kind,
                    address,
                    raw: *raw,
                });
            }
        }
        if !faces.is_empty() {
            self.tracked += faces.len();
            self.dirty |= self
                .near
                .is_some_and(|eye| (at - eye).abs().max_element() <= NEAR);
            self.owners.insert(start, at);
            self.sections.insert(
                at,
                Batch {
                    start,
                    end,
                    shown: false,
                    faces,
                },
            );
        }
    }

    fn select(&mut self, near: Option<IVec3>, queue: &Uploads) {
        if self.near == near && !self.dirty {
            return;
        }
        self.near = near;
        self.dirty = false;
        self.active.clear();
        let mut close = Vec::new();
        for (&at, b) in &mut self.sections {
            if let Some(eye) = near
                && (at - eye).abs().max_element() <= NEAR
            {
                close.push(((at - eye).length_squared(), at.to_array(), b));
            } else {
                b.show(false, queue);
            }
        }
        close.sort_unstable_by_key(|(d, at, _)| (*d, *at));
        for (_, _, b) in close {
            let fits = b.faces.len() + self.active.len() <= MAX_ACTIVE;
            b.show(fits, queue);
            if !fits {
                continue;
            }
            for f in &b.faces {
                let [a, _, _, b, _, _, c, _, _, d, _, _] = f.raw;
                let block = f.block.to_array();
                let tone = super::growth::tone(block, self.seed);
                self.active.push(Stem {
                    block,
                    address: f.address,
                    positions: [a, b, c, d],
                    style: f.kind as u32 | (u32::from(tone) << 3),
                });
            }
        }
        self.revision = self.revision.wrapping_add(1);
    }
}

/// During ExtractSchedule the main loader and the render upload pass are
/// both idle. Rotate exactly the existing queue without changing its order,
/// ownership, byte count or the loader's backpressure. Our sparse changes go
/// at the tail, after all section uploads that supply their UVs and lighting.
pub(super) fn extract(
    main: Res<MainWorld>,
    data: Res<Extracted>,
    queue: Res<Uploads>,
    terrain: Option<Res<Terrain>>,
    gpu: Option<Res<FoliageGpu>>,
    mut stream: ResMut<Stream>,
) {
    let (Some(cache), Some(columns)) = (
        main.get_resource::<Cache>(),
        main.get_resource::<ColumnStore>(),
    ) else {
        if stream.tracked != 0 {
            stream.select(None, &queue);
            let revision = stream.revision;
            *stream = Stream {
                revision,
                ..Default::default()
            };
        }
        return;
    };
    if stream.seed != cache.seed {
        stream.seed = cache.seed;
        stream.dirty = true;
    }
    // Only drop sections on true SectionDrawn::Forgotten; Upload::Geometry overwrites laid sections
    // atomically without racing and freezing native stem sway.
    for &at in &cache.forgotten {
        stream.forget(at);
    }
    for _ in 0..queue.waiting() {
        let Some(upload) = queue.pop() else { break };
        if let Upload::Geometry(p) = &upload {
            stream.observe(p, |pos| {
                columns
                    .block(BlockPos::new(pos.x, pos.y, pos.z))
                    .ok()
                    .and_then(|b| cache.kinds.get(b.index()).copied())
                    .unwrap_or(Plant::Other)
            });
        }
        queue.push(upload);
    }
    let moving = data.wind > 0.
        && data.range > 0.
        && data.mask.len() > HEADER
        && gpu.is_some_and(|g| g.can_animate())
        && terrain.is_some_and(|t| t.path().is_full());
    stream.select(moving.then_some(cache.center), &queue);
}

fn source() -> String {
    [
        mcrs_minecraft_render::GBUFFER_ENCODE_WGSL,
        "\n",
        include_str!("../../shaders/foliage_wind.wgsl"),
        include_str!("../../shaders/foliage_native.wgsl"),
    ]
    .concat()
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcrs_minecraft_render::SectionDesc;

    #[test]
    fn native_stems_sample_the_same_atlas_and_bend_for_colour_and_depth() {
        use wgpu::naga::{
            ShaderStage,
            front::wgsl,
            valid::{Capabilities, ValidationFlags, Validator},
        };
        let src = source();
        let m = wgsl::parse_str(&src).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&src)));
        Validator::new(ValidationFlags::all(), Capabilities::all())
            .validate(&m)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&src)));
        for name in ["vs_stem", "fs_stem", "fs_depth"] {
            assert!(m.entry_points.iter().any(|e| e.name == name));
        }
        assert_eq!(
            m.entry_points
                .iter()
                .filter(|e| e.stage == ShaderStage::Vertex)
                .count(),
            1
        );
        assert!(src.contains("textureSampleGrad") && src.contains("wind_at("));
        assert!(src.contains("arrayLength(&vertices)") && src.contains("textureDimensions(tints)"));
    }

    #[test]
    fn native_stalk_and_embellishments_share_a_bend_at_their_joint() {
        let detail = include_str!("../../shaders/foliage.wgsl");
        let stem = include_str!("../../shaders/foliage_native.wgsl");
        assert!(detail.contains("stem_offset(") && stem.contains("stem_offset("));
    }

    #[test]
    fn young_crops_retain_their_own_cutout() {
        let mut stream = Stream::default();
        let q = Uploads::default();
        let at = IVec3::new(-1, -3, 0);
        let mesh = placement(at, 0, quad(15, 0, 1).to_vec());
        stream.observe(&mesh, |_| {
            super::super::growth::plant("minecraft:wheat", false, false)
        });
        stream.select(Some(at), &q);
        assert_eq!(stream.active.len(), 1);
        let _ = update(&q);
        stream.select(None, &q);
        assert_eq!(update(&q).1, mesh.vertices.1);
    }

    // Crossed planes in the 1/32-block format returned by the pinned mesher.
    fn quad(x: u32, y: u32, z: u32) -> [u32; WORDS] {
        let mut words = [0; WORDS];
        for (i, (dx, dy)) in [(0, 0), (0, 32), (32, 32), (32, 0)].into_iter().enumerate() {
            words[i * 3] = 0x4000_0000
                | (64 + x * 32 + dx)
                | ((64 + y * 32 + dy) << 10)
                | ((64 + z * 32 + dx) << 20);
            words[i * 3 + 1] = 0x1080_0000 | dx | (dy << 10);
            words[i * 3 + 2] = 0xf0ff_0123;
        }
        words
    }

    fn placement(at: IVec3, offset: u64, words: Vec<u32>) -> Placement {
        Placement {
            vertices: (offset, words),
            sections: (
                0,
                vec![SectionDesc {
                    section: at.to_array(),
                    scale: 1,
                    face_base: 0,
                }],
            ),
            ..Default::default()
        }
    }

    fn update(q: &Uploads) -> (u64, Vec<u32>) {
        let Some(Upload::Geometry(p)) = q.pop() else {
            panic!("no model update")
        };
        assert!(p.sections.1.is_empty() && p.quads.1.is_empty() && p.draws.is_none());
        p.vertices
    }

    #[test]
    fn plant_centres_survive_negative_sections_tint_bits_and_packed_edge_offsets() {
        let at = IVec3::new(-8, -4, 9);
        let mut crossed = quad(0, 4, 15);
        for words in crossed.as_chunks_mut::<3>().0 {
            words[0] -= 7;
            words[0] += 6 << 20;
        }
        assert_eq!(cell(at, &crossed), Some(at * 16 + IVec3::new(0, 4, 15)));
        assert!(cell(at, &[MARK; WORDS]).is_none());
        assert!(cell(at, &quad(18, 3, 7)).is_none());
    }

    #[test]
    fn only_plant_ranges_change_and_return_bit_exactly_on_disable_or_travel() {
        let mut stream = Stream::default();
        let q = Uploads::default();
        let at = IVec3::new(-1, -4, 7);
        let words = [quad(1, 1, 1), quad(2, 2, 2), quad(3, 3, 3), quad(4, 4, 4)].concat();
        let p = placement(at, 192, words.clone());
        stream.observe(&p, |c| match c.x.rem_euclid(16) {
            2 => Plant::Grass,
            3 => Plant::Wheat,
            _ => Plant::Other,
        });
        stream.select(Some(at), &q);
        assert_eq!(stream.active.len(), 2);
        let (offset, collapsed) = update(&q);
        assert_eq!(offset, 240);
        assert_eq!(collapsed.len(), 24);
        for (j, &word) in collapsed.iter().enumerate() {
            if j % 3 == 0 {
                assert_eq!(word, MARK)
            } else {
                assert_eq!(word, words[12 + j]);
            }
        }
        stream.select(Some(at), &q);
        assert_eq!(
            q.waiting(),
            0,
            "wind should not upload any geometry per frame"
        );
        stream.select(None, &q);
        assert!(stream.active.is_empty());
        assert_eq!(update(&q), (240, words[12..36].to_vec()));
        stream.select(Some(at), &q);
        let _ = update(&q);
        stream.select(Some(at + IVec3::X * 16), &q);
        assert_eq!(update(&q), (240, words[12..36].to_vec()));
        assert!(stream.active.is_empty());
    }

    #[test]
    fn forgotten_and_recycled_sections_never_restore_into_someone_elses_vertices() {
        let mut stream = Stream::default();
        let q = Uploads::default();
        let at = IVec3::new(0, -4, 0);
        let p = placement(at, 0, quad(4, 0, 15).to_vec());
        stream.observe(&p, |_| Plant::Lower);
        stream.select(Some(at), &q);
        assert_eq!(q.waiting(), 1);
        let _ = update(&q);
        stream.observe(&placement(at + IVec3::X, 0, quad(1, 2, 3).to_vec()), |_| {
            Plant::Leaf
        });
        stream.select(None, &q);
        assert_eq!(q.waiting(), 0, "a different section already owns this span");
        assert!(stream.active.is_empty());
        stream.observe(&p, |_| Plant::Tall);
        stream.select(Some(at), &q);
        let _ = update(&q);
        stream.forget(at);
        stream.select(None, &q);
        assert!(stream.active.is_empty() && q.waiting() == 0);
    }

    #[test]
    fn malformed_or_scaled_sections_are_never_converted() {
        let mut s = Stream::default();
        let q = Uploads::default();
        let mut p = placement(IVec3::ZERO, 0, quad(1, 2, 3).to_vec());
        p.sections.1[0].scale = 2;
        s.observe(&p, |_| Plant::Grass);
        p.sections.1[0].scale = 1;
        p.vertices.1.push(8);
        s.observe(&p, |_| Plant::Wheat);
        s.select(Some(IVec3::ZERO), &q);
        assert!(s.active.is_empty() && q.waiting() == 0);
    }
}
