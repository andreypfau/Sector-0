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
use mcrs_minecraft_render::{CameraOrigin, Placement, SectionDesc, Terrain, Upload, Uploads};
use mcrs_minecraft_volume::BlockVolume;
use mcrs_voxel::BlockPos;

const WORDS: usize = 12;
const QUAD_BYTES: u64 = (WORDS * size_of::<u32>()) as u64;
const MARK: u32 = 0x3fff_ffff;
const MAX_TRACKED: usize = 524_288;
pub(super) const MAX_ACTIVE: usize = 262_144;
pub(super) const HIGH_GRASS_RANGE_M: f32 = 68.0;
#[cfg(test)]
pub(super) const STEM_BUFFER_BYTES: u64 = (MAX_ACTIVE * size_of::<Stem>()) as u64;

// High preset passes 56 m from foliage.rs; widen so 3D stems span the grass-to-turf blend band.
pub(super) fn active_range(range: f32) -> f32 {
    if !range.is_finite() || range <= 0.0 {
        0.0
    } else if range >= 56.0 {
        range.max(HIGH_GRASS_RANGE_M)
    } else {
        range
    }
}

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
    hash: u64,
    slot: u32,
    shown: bool,
    faces: Vec<Face>,
}

fn vertices_hash(vertices: &[u32]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for &w in vertices {
        h ^= u64::from(w);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

#[derive(Resource, Default)]
pub(super) struct Stream {
    sections: HashMap<IVec3, Batch>,
    owners: BTreeMap<u64, IVec3>,
    tracked: usize,
    near: Option<IVec3>,
    range: f32,
    seed: u32,
    dirty: bool,
    active: Vec<Stem>,
    revision: u64,
}

fn corners(quad: &[u32; WORDS]) -> [IVec3; 4] {
    let [w0, _, _, w1, _, _, w2, _, _, w3, _, _] = *quad;
    let unpack = |w: u32| {
        IVec3::new(
            (w & 1023) as i32,
            ((w >> 10) & 1023) as i32,
            ((w >> 20) & 1023) as i32,
        )
    };
    [unpack(w0), unpack(w1), unpack(w2), unpack(w3)]
}

// Reject horizontal quads and faces flush on integer voxel boundaries so
// partial/solid models (slabs, stairs, doors, fences) never hijack foliage wind.
fn is_plant_quad(quad: &[u32; WORDS]) -> bool {
    let [p0, p1, p2, p3] = corners(quad);
    let min = p0.min(p1).min(p2).min(p3);
    let max = p0.max(p1).max(p2).max(p3);
    if min.y == max.y {
        return false;
    }
    let flush = |lo: i32, hi: i32| lo == hi && lo.rem_euclid(32) == 0;
    !(flush(min.x, max.x) || flush(min.y, max.y) || flush(min.z, max.z))
}

// Packed xyz: 10 bits each, two blocks of overhang and 32 steps per block.
// Bias axis-aligned faces inward along their outward normal so positive block
// boundaries stay inside their own voxel instead of spilling into b + 1.
fn cell(section: IVec3, quad: &[u32; WORDS]) -> Option<IVec3> {
    let [p0, p1, p2, p3] = corners(quad);
    let mut total = p0 + p1 + p2 + p3;
    let min = p0.min(p1).min(p2).min(p3);
    let max = p0.max(p1).max(p2).max(p3);
    let mut n = (p1 - p0).cross(p2 - p0);
    if n == IVec3::ZERO {
        n = (p1 - p0).cross(p3 - p0);
    }
    if min.x == max.x {
        total.x -= n.x.signum();
    }
    if min.y == max.y {
        total.y -= n.y.signum();
    }
    if min.z == max.z {
        total.z -= n.z.signum();
    }
    let local = total.div_euclid(IVec3::splat(128)) - IVec3::splat(2);
    (local.min_element() >= 0 && local.max_element() < 16).then(|| section * 16 + local)
}

fn in_near(at: IVec3, eye_block: IVec3, range_m: f32) -> bool {
    if !range_m.is_finite() || range_m <= 0.0 {
        return false;
    }
    let min = at * 16;
    let max = min + IVec3::splat(16);
    let closest = eye_block.clamp(min, max);
    (closest - eye_block).as_vec3().length_squared() <= range_m * range_m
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

    #[cfg(test)]
    fn observe(&mut self, p: &Placement, relaid: bool, classify: impl Fn(IVec3) -> Plant) {
        self.observe_checked(p, relaid, None, classify);
    }

    fn observe_checked(
        &mut self,
        p: &Placement,
        relaid: bool,
        expected_slot: Option<u32>,
        classify: impl Fn(IVec3) -> Plant,
    ) {
        // Our sparse updates and the renderer's draw-table refreshes don't
        // carry a section record. They must never be treated as a new mesh.
        let [desc] = p.sections.1.as_slice() else {
            return;
        };
        let slot = (p.sections.0 / size_of::<SectionDesc>() as u64) as u32;
        if expected_slot.is_some_and(|live| live != slot) {
            return;
        }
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
        let hash = vertices_hash(vertices);
        // While a large upload is draining the exact same entry may be observed again.
        // A genuine remesh changes vertex content or arrives with SectionDrawn::Laid.
        if !relaid
            && self
                .sections
                .get(&at)
                .is_some_and(|b| b.start == start && b.end == end && b.hash == hash && b.slot == slot)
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
            if !is_plant_quad(raw) {
                continue;
            }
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
                .is_some_and(|eye| in_near(at, eye, self.range));
            self.owners.insert(start, at);
            self.sections.insert(
                at,
                Batch {
                    start,
                    end,
                    hash,
                    slot,
                    shown: false,
                    faces,
                },
            );
        }
    }

    fn select(&mut self, near: Option<IVec3>, range_m: f32, queue: &Uploads) {
        let range = if near.is_some() && range_m.is_finite() && range_m > 0.0 {
            range_m
        } else {
            0.0
        };
        let near = if range > 0.0 { near } else { None };
        if self.near == near && self.range.to_bits() == range.to_bits() && !self.dirty {
            return;
        }
        self.near = near;
        self.range = range;
        let mut changed = self.dirty;
        self.dirty = false;
        let mut close = Vec::new();
        for (&at, b) in &mut self.sections {
            if let Some(eye) = near
                && in_near(at, eye, range)
            {
                let dist_sq = (at * 16 + IVec3::splat(8) - eye).length_squared();
                close.push((dist_sq, at.to_array(), b));
            } else {
                changed |= b.shown;
                b.show(false, queue);
            }
        }
        close.sort_unstable_by_key(|(d, at, _)| (*d, *at));
        let mut used = 0usize;
        for (_, _, b) in &mut close {
            let fits = used.saturating_add(b.faces.len()) <= MAX_ACTIVE;
            if fits {
                used += b.faces.len();
            }
            changed |= b.shown != fits;
            b.show(fits, queue);
        }
        if !changed {
            return;
        }
        self.active.clear();
        for (_, _, b) in close {
            if !b.shown {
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
    queue: ResMut<Uploads>,
    terrain: Option<Res<Terrain>>,
    gpu: Option<Res<FoliageGpu>>,
    mut stream: ResMut<Stream>,
) {
    let (Some(cache), Some(columns)) = (
        main.get_resource::<Cache>(),
        main.get_resource::<ColumnStore>(),
    ) else {
        if stream.tracked != 0 {
            stream.select(None, 0.0, &queue);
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
    for &at in &cache.forgotten {
        stream.forget(at);
    }
    // Evict any tracked section whose live slot disappeared or changed (catches NO_SLOT and
    // pipelined apply_uploads consuming a relaid Placement before stems::extract ran, preventing
    // stale MARK writes from corrupting recycled brick-slab Model vertices).
    let stale: Vec<IVec3> = stream
        .sections
        .iter()
        .filter(|(at, batch)| cache.live_slots.get(*at).copied() != Some(batch.slot))
        .map(|(&at, _)| at)
        .collect();
    for at in stale {
        stream.forget(at);
    }
    for _ in 0..queue.waiting() {
        let Some(upload) = queue.pop() else { break };
        if let Upload::Geometry(p) = &upload {
            let at = p
                .sections
                .1
                .first()
                .map(|d| IVec3::from_array(d.section));
            let relaid = at.is_some_and(|a| cache.laid.contains(&a));
            let expected_slot = at.and_then(|a| cache.live_slots.get(&a).copied());
            // Never resurrect a batch for a section not currently resident with a matching slot.
            if at.is_none() || expected_slot.is_some() {
                stream.observe_checked(p, relaid, expected_slot, |pos| {
                    columns
                        .block(BlockPos::new(pos.x, pos.y, pos.z))
                        .ok()
                        .and_then(|b| cache.kinds.get(b.index()).copied())
                        .unwrap_or(Plant::Other)
                });
            }
        }
        queue.push(upload);
    }
    let eye_block = main
        .get_resource::<CameraOrigin>()
        .filter(|o| o.offset.is_finite())
        .map_or(cache.center * 16 + IVec3::splat(8), |o| {
            o.section * 16 + o.offset.floor().as_ivec3()
        });
    let range = active_range(data.range);
    let moving = data.wind > 0.
        && range > 0.
        && data.mask.len() > HEADER
        && gpu.is_some_and(|g| g.can_animate())
        && terrain.is_some_and(|t| t.path().is_full());
    stream.select(moving.then_some(eye_block), range, &queue);
}

pub(super) fn source() -> String {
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
        assert!(src.contains("smoothstep(22.0, 52.0") && src.contains("stem_alpha_cutoff("));
    }

    #[test]
    fn native_stalk_and_embellishments_share_a_bend_at_their_joint() {
        let detail = include_str!("../../shaders/foliage.wgsl");
        let stem = include_str!("../../shaders/foliage_native.wgsl");
        assert!(detail.contains("stem_offset(") && stem.contains("stem_offset("));
        assert!(detail.contains("foliage_fade(") && stem.contains("foliage_fade("));
    }

    #[test]
    fn young_crops_retain_their_own_cutout() {
        let mut stream = Stream::default();
        let q = Uploads::default();
        let at = IVec3::new(-1, -3, 0);
        let mesh = placement(at, 0, quad(15, 0, 1).to_vec());
        stream.observe(&mesh, false, |_| {
            super::super::growth::plant("minecraft:wheat", false, false)
        });
        stream.select(Some(at * 16 + IVec3::splat(8)), 44.0, &q);
        assert_eq!(stream.active.len(), 1);
        let _ = update(&q);
        stream.select(None, 0.0, &q);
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
        stream.observe(&p, false, |c| match c.x.rem_euclid(16) {
            2 => Plant::Grass,
            3 => Plant::Wheat,
            _ => Plant::Other,
        });
        let eye = at * 16 + IVec3::splat(8);
        stream.select(Some(eye), 56.0, &q);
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
        stream.select(Some(eye), 56.0, &q);
        assert_eq!(
            q.waiting(),
            0,
            "wind should not upload any geometry per frame"
        );
        stream.select(None, 0.0, &q);
        assert!(stream.active.is_empty());
        assert_eq!(update(&q), (240, words[12..36].to_vec()));
        stream.select(Some(eye), 56.0, &q);
        let _ = update(&q);
        stream.select(Some(eye + IVec3::X * 256), 56.0, &q);
        assert_eq!(update(&q), (240, words[12..36].to_vec()));
        assert!(stream.active.is_empty());
    }

    #[test]
    fn forgotten_and_recycled_sections_never_restore_into_someone_elses_vertices() {
        let mut stream = Stream::default();
        let q = Uploads::default();
        let at = IVec3::new(0, -4, 0);
        let eye = at * 16 + IVec3::splat(8);
        let p = placement(at, 0, quad(4, 0, 15).to_vec());
        stream.observe(&p, false, |_| Plant::Lower);
        stream.select(Some(eye), 56.0, &q);
        assert_eq!(q.waiting(), 1);
        let _ = update(&q);
        stream.observe(&placement(at + IVec3::X, 0, quad(1, 2, 3).to_vec()), false, |_| {
            Plant::Leaf
        });
        stream.select(None, 0.0, &q);
        assert_eq!(q.waiting(), 0, "a different section already owns this span");
        assert!(stream.active.is_empty());
        stream.observe(&p, false, |_| Plant::Tall);
        stream.select(Some(eye), 56.0, &q);
        let _ = update(&q);
        stream.forget(at);
        stream.select(None, 0.0, &q);
        assert!(stream.active.is_empty() && q.waiting() == 0);
    }

    #[test]
    fn malformed_or_scaled_sections_are_never_converted() {
        let mut s = Stream::default();
        let q = Uploads::default();
        let mut p = placement(IVec3::ZERO, 0, quad(1, 2, 3).to_vec());
        p.sections.1[0].scale = 2;
        s.observe(&p, false, |_| Plant::Grass);
        p.sections.1[0].scale = 1;
        p.vertices.1.push(8);
        s.observe(&p, false, |_| Plant::Wheat);
        s.select(Some(IVec3::splat(8)), 56.0, &q);
        assert!(s.active.is_empty() && q.waiting() == 0);
    }

    fn make_quad(block: IVec3, pts: [[i32; 3]; 4]) -> [u32; WORDS] {
        let mut words = [0; WORDS];
        for (i, [dx, dy, dz]) in pts.into_iter().enumerate() {
            let x = (64 + block.x * 32 + dx) as u32;
            let y = (64 + block.y * 32 + dy) as u32;
            let z = (64 + block.z * 32 + dz) as u32;
            words[i * 3] = 0x4000_0000 | (x & 1023) | ((y & 1023) << 10) | ((z & 1023) << 20);
            words[i * 3 + 1] = 0x1080_0000;
            words[i * 3 + 2] = 0xf0ff_0123;
        }
        words
    }

    #[test]
    fn solid_flush_slab_stair_and_fence_quads_never_peel_while_grass_and_wheat_match() {
        let at = IVec3::new(-3, -2, -5);
        let b = IVec3::new(4, 2, 5);
        let world_b = at * 16 + b;

        // Flush positive block faces (+X, +Y, +Z) at 32/32 with CCW outward normals.
        let pos_x = make_quad(b, [[32, 32, 32], [32, 0, 32], [32, 0, 0], [32, 32, 0]]);
        let pos_y = make_quad(b, [[0, 32, 0], [0, 32, 32], [32, 32, 32], [32, 32, 0]]);
        let pos_z = make_quad(b, [[0, 32, 32], [0, 0, 32], [32, 0, 32], [32, 32, 32]]);
        // Horizontal slab top (y = 16/32), stair outer +X & inner riser, fence flush end & post side.
        let slab_top = make_quad(b, [[0, 16, 0], [0, 16, 32], [32, 16, 32], [32, 16, 0]]);
        let stair_outer = make_quad(b, [[32, 16, 32], [32, 0, 32], [32, 0, 0], [32, 16, 0]]);
        let stair_riser = make_quad(b, [[16, 32, 32], [16, 16, 32], [16, 16, 0], [16, 32, 0]]);
        let fence_end = make_quad(b, [[32, 24, 18], [32, 12, 18], [32, 12, 14], [32, 24, 14]]);
        let fence_post = make_quad(b, [[20, 32, 20], [20, 0, 20], [20, 0, 12], [20, 32, 12]]);

        for q in [pos_x, pos_y, pos_z, slab_top, stair_outer, fence_end] {
            assert_eq!(cell(at, &q), Some(world_b));
            assert!(!is_plant_quad(&q));
        }
        for q in [stair_riser, fence_post] {
            assert_eq!(cell(at, &q), Some(world_b));
        }

        // Adjacent cells are grass, while block b itself is solid/partial (Plant::Other).
        let mut stream = Stream::default();
        let uploads = Uploads::default();
        let non_plants = [
            pos_x,
            pos_y,
            pos_z,
            slab_top,
            stair_outer,
            stair_riser,
            fence_end,
            fence_post,
        ]
        .concat();
        stream.observe(&placement(at, 0, non_plants), false, |p| {
            if p == world_b {
                Plant::Other
            } else {
                Plant::Grass
            }
        });
        stream.select(Some(world_b), 56.0, &uploads);
        assert!(stream.active.is_empty() && uploads.waiting() == 0);

        // Diagonal grass and recessed wheat planes (8/32 and 24/32 on X and Z) must match.
        let grass_pos = b + IVec3::X;
        let wheat_pos = b + IVec3::Z;
        let diag_grass = make_quad(
            grass_pos,
            [[4, 0, 4], [4, 32, 4], [28, 32, 28], [28, 0, 28]],
        );
        let wheat_x8 = make_quad(
            wheat_pos,
            [[8, -2, 0], [8, 30, 0], [8, 30, 32], [8, -2, 32]],
        );
        let wheat_x24 = make_quad(
            wheat_pos,
            [[24, -2, 32], [24, 30, 32], [24, 30, 0], [24, -2, 0]],
        );
        let wheat_z8 = make_quad(
            wheat_pos,
            [[0, -2, 8], [0, 30, 8], [32, 30, 8], [32, -2, 8]],
        );
        let wheat_z24 = make_quad(
            wheat_pos,
            [[32, -2, 24], [32, 30, 24], [0, 30, 24], [0, -2, 24]],
        );
        assert!(is_plant_quad(&diag_grass));
        assert_eq!(cell(at, &diag_grass), Some(at * 16 + grass_pos));
        for w in [wheat_x8, wheat_x24, wheat_z8, wheat_z24] {
            assert!(is_plant_quad(&w));
            assert_eq!(cell(at, &w), Some(at * 16 + wheat_pos));
        }

        let plants = [diag_grass, wheat_x8, wheat_x24, wheat_z8, wheat_z24].concat();
        stream.observe(&placement(at, 0, plants), false, |p| {
            if p == at * 16 + grass_pos {
                Plant::Grass
            } else if p == at * 16 + wheat_pos {
                Plant::Wheat
            } else {
                Plant::Other
            }
        });
        stream.select(Some(world_b), 56.0, &uploads);
        assert_eq!(stream.active.len(), 5);
    }

    #[test]
    fn same_range_remesh_replacing_grass_with_slab_never_marks_slab_vertices() {
        let mut stream = Stream::default();
        let uploads = Uploads::default();
        let at = IVec3::new(-2, 0, 2);
        let b = IVec3::new(6, 0, 7);
        let eye = at * 16 + b;

        let grass = [
            make_quad(b, [[4, 0, 4], [4, 32, 4], [28, 32, 28], [28, 0, 28]]),
            make_quad(b, [[28, 0, 4], [28, 32, 4], [4, 32, 28], [4, 0, 28]]),
        ]
        .concat();
        stream.observe(&placement(at, 0, grass), false, |_| Plant::Grass);
        stream.select(Some(eye), 56.0, &uploads);
        assert_eq!(stream.active.len(), 2);
        let _ = update(&uploads);

        // Remesh reuses the exact same [0..96) vertex slice, now containing oak_slab quads.
        let slab = [
            make_quad(b, [[0, 16, 0], [0, 16, 32], [32, 16, 32], [32, 16, 0]]),
            make_quad(b, [[32, 16, 32], [32, 0, 32], [32, 0, 0], [32, 16, 0]]),
        ]
        .concat();
        stream.observe(&placement(at, 0, slab), false, |_| Plant::Other);
        stream.select(Some(eye), 56.0, &uploads);
        assert!(stream.active.is_empty());
        assert_eq!(
            uploads.waiting(),
            0,
            "remeshed slab quads at a reused arena span must never receive stale grass MARK/restore"
        );
        // Moving out of range and back must also leave the slab untouched.
        stream.select(None, 0.0, &uploads);
        stream.select(Some(eye), 56.0, &uploads);
        assert_eq!(uploads.waiting(), 0);
    }

    #[test]
    fn in_near_is_circular_and_rejects_diagonal_corners_outside_range() {
        let eye = IVec3::new(8, 64, 8);
        assert!(!in_near(IVec3::new(0, 4, 0), eye, 0.0));
        // Medium (44 m): cardinal section at +3 (closest dist 40 m) passes, diagonal (3, 3) (~56.6 m) fails.
        assert!(in_near(IVec3::new(3, 4, 0), eye, 44.0));
        assert!(in_near(IVec3::new(-3, 4, 0), eye, 44.0));
        assert!(!in_near(IVec3::new(3, 4, 3), eye, 44.0));
        // High (56 m): cardinal section at +4 (closest dist 56 m) passes, diagonal (3, 3) (~56.6 m) fails.
        assert!(in_near(IVec3::new(4, 4, 0), eye, 56.0));
        assert!(in_near(IVec3::new(2, 4, 2), eye, 56.0));
        assert!(!in_near(IVec3::new(3, 4, 3), eye, 56.0));
        assert!(!in_near(IVec3::new(4, 4, 4), eye, 56.0));
        // Negative section coordinates behave symmetrically.
        let neg_eye = IVec3::new(-8, -8, -8);
        assert!(in_near(IVec3::new(-4, -1, -1), neg_eye, 44.0));
        assert!(!in_near(IVec3::new(-4, -1, -4), neg_eye, 44.0));
    }

    #[test]
    fn high_preset_range_and_active_capacity_cover_dense_grass_without_cutoff() {
        assert_eq!(MAX_ACTIVE, 262_144);
        assert!(MAX_TRACKED >= MAX_ACTIVE);
        assert_eq!(STEM_BUFFER_BYTES, (MAX_ACTIVE * size_of::<Stem>()) as u64);
        assert!((64.0..=72.0).contains(&HIGH_GRASS_RANGE_M));
        assert_eq!(active_range(0.0), 0.0);
        assert_eq!(active_range(-8.0), 0.0);
        assert_eq!(active_range(f32::NAN), 0.0);
        assert_eq!(active_range(44.0), 44.0);
        assert_eq!(active_range(56.0), HIGH_GRASS_RANGE_M);
        assert_eq!(active_range(72.0), 72.0);
        let eye = IVec3::new(8, 64, 8);
        assert!(in_near(IVec3::new(4, 4, 0), eye, HIGH_GRASS_RANGE_M));
        assert!(in_near(IVec3::new(3, 4, 3), eye, HIGH_GRASS_RANGE_M));
        assert!(in_near(IVec3::new(4, 4, 2), eye, HIGH_GRASS_RANGE_M));
        assert!(!in_near(IVec3::new(4, 4, 3), eye, HIGH_GRASS_RANGE_M));
        assert!(!in_near(IVec3::new(5, 4, 0), eye, HIGH_GRASS_RANGE_M));
    }

    #[test]
    fn stale_slot_placement_is_ignored_and_slot_mismatch_evicts_old_grass() {
        let mut stream = Stream::default();
        let uploads = Uploads::default();
        let at = IVec3::new(1, 0, 1);
        let b = IVec3::new(4, 0, 4);
        let eye = at * 16 + b;
        let grass = [
            make_quad(b, [[4, 0, 4], [4, 32, 4], [28, 32, 28], [28, 0, 28]]),
            make_quad(b, [[28, 0, 4], [28, 32, 4], [4, 32, 28], [4, 0, 28]]),
        ]
        .concat();
        // Placement carries slot 0 (`p.sections.0 == 0`), but live slot already moved to 7 -> ignore!
        stream.observe_checked(&placement(at, 0, grass.clone()), true, Some(7), |_| Plant::Grass);
        assert!(stream.sections.is_empty());

        // Matching slot 0 records grass and tracks its slot.
        stream.observe_checked(&placement(at, 0, grass), true, Some(0), |_| Plant::Grass);
        assert_eq!(stream.sections.get(&at).map(|s| s.slot), Some(0));
        stream.select(Some(eye), 56.0, &uploads);
        assert_eq!(stream.active.len(), 2);
        let _ = update(&uploads);

        // Once live slot for `at` changes or disappears (e.g., remeshed to slab in a new slot),
        // evicting mismatched batches prevents restore from overwriting the new slab vertices.
        let mut live = HashMap::new();
        live.insert(at, 3);
        let stale: Vec<IVec3> = stream
            .sections
            .iter()
            .filter(|(sec, batch)| live.get(sec).copied() != Some(batch.slot))
            .map(|(&sec, _)| sec)
            .collect();
        for sec in stale {
            stream.forget(sec);
        }
        assert!(stream.sections.is_empty());
        stream.select(Some(eye), 56.0, &uploads);
        assert!(stream.active.is_empty());
        assert_eq!(uploads.waiting(), 0);
    }
}
