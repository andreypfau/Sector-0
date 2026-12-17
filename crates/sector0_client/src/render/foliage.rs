//! Voxel tint, anchored foliage details and wind on resource-pack cutouts.
//! Leave untouched terrain drawable for presets without wind.
mod gpu;
mod growth;
mod stems;

use std::collections::{HashMap, HashSet};

use bevy::core_pipeline::schedule::Core3d;
use bevy::prelude::*;
use bevy::render::{ExtractSchedule, MainWorld, RenderApp};
use bytemuck::{Pod, Zeroable};
use growth::{Plant, field_seed, grow, plant};
use mcrs_minecraft_block::definition::{BlockStateFlags, Blocks};
use mcrs_minecraft_client::section_drawn::SectionDrawn;
use mcrs_minecraft_client_world::client_terrain_set::ClientTerrainSet;
use mcrs_minecraft_client_world::column_change::ColumnChange;
use mcrs_minecraft_client_world::column_store::ColumnStore;
use mcrs_minecraft_client_world::joined_game::CurrentDimension;
use mcrs_minecraft_render::{CameraOrigin, WorldPass};
use mcrs_minecraft_volume::{BlockVolume, LightVolume};
use mcrs_voxel::{BlockPos, ColumnPos, LocalPos};

use super::atmosphere::Sector0AtmosphereState;
use super::config::{Sector0RenderConfig, Sector0ShaderPreset};
use crate::qa_bridge::QaFoliage;

pub(super) use gpu::FoliageGpu;

const RADIUS_XZ: i32 = 7;
const RADIUS_Y: i32 = 3;
const SIDE_XZ: i32 = RADIUS_XZ * 2 + 1;
const SIDE_Y: i32 = RADIUS_Y * 2 + 1;
const HEADER: usize = (SIDE_XZ * SIDE_XZ * SIDE_Y) as usize;
const SECTION_WORDS: usize = 4096 / 4;
const MAX_CARDS: usize = 8192;

pub(super) struct FoliagePlugin;

impl Plugin for FoliagePlugin {
    fn build(&self, app: &mut App) {
        let Some(render) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render
            .init_resource::<Extracted>()
            .init_resource::<stems::Stream>()
            .add_systems(ExtractSchedule, (extract, stems::extract).chain())
            .add_systems(
                Core3d,
                (
                    gpu::prepare
                        .after(WorldPass::Upload)
                        .before(WorldPass::Cull),
                    gpu::draw_tint
                        .after(WorldPass::OpaqueSecond)
                        .before(WorldPass::Entities),
                    gpu::draw
                        .in_set(WorldPass::Entities)
                        .before(super::geo_gbuffer::draw_geo_gbuffer),
                ),
            );
        app.init_resource::<Cache>()
            .add_systems(Update, rebuild.after(ClientTerrainSet::Build));
    }
}

// Integer pixel positions keep the last sixteenth of a block at long distances.
#[derive(Clone, Copy, Pod, Zeroable, PartialEq, Eq)]
#[repr(C)]
struct Card {
    root: [i32; 3],
    style: [u8; 4],
    face: [i8; 4],
    random: u32,
}

#[derive(Default, PartialEq, Eq)]
struct Patch {
    mask: Vec<u32>,
    cards: Vec<Card>,
}

impl Patch {
    fn set(&mut self, i: usize, val: u8) {
        if self.mask.is_empty() {
            self.mask.resize(SECTION_WORDS, 0);
        }
        if let Some(word) = self.mask.get_mut(i / 4) {
            *word |= (val as u32) << (8 * (i % 4));
        }
    }
}

fn slot(rel: IVec3) -> Option<usize> {
    if rel.x.abs() > RADIUS_XZ || rel.z.abs() > RADIUS_XZ || rel.y.abs() > RADIUS_Y {
        return None;
    }
    let x = rel.x + RADIUS_XZ;
    let y = rel.y + RADIUS_Y;
    let z = rel.z + RADIUS_XZ;
    Some((x + SIDE_XZ * (z + SIDE_XZ * y)) as usize)
}

fn classify(blocks: &Blocks) -> Vec<Plant> {
    blocks
        .states()
        .map(|id| {
            let Some(entry) = blocks.owner(id) else {
                return Plant::Other;
            };
            let name = entry.identifier.as_str();
            let has = |prop, value| {
                entry
                    .value_of(id, prop)
                    .is_some_and(|v| v.renders_to(value))
            };
            if name.ends_with("grass_block") && has("snowy", "true") {
                return Plant::Other;
            }
            plant(
                name,
                name.ends_with("wheat") && has("age", "7"),
                name.ends_with("tall_grass") && has("half", "upper"),
            )
        })
        .collect()
}

fn section_patch(
    at: IVec3,
    columns: &ColumnStore,
    blocks: &Blocks,
    cache: &Cache,
) -> Option<Patch> {
    let sec = columns.get(ColumnPos::new(at.x, at.z))?.section(at.y)?;
    let kind =
        |id: mcrs_voxel::BlockStateId| cache.kinds.get(id.index()).copied().unwrap_or(Plant::Other);
    if !sec.states.iter().any(|id| kind(*id) != Plant::Other) {
        return None;
    }
    let mut patch = Patch::default();
    let block = |[x, y, z]: [i32; 3]| BlockPos::new(x, y, z);
    let air = |p| {
        columns
            .block(block(p))
            .is_ok_and(|id| blocks.state(id).flags.contains(BlockStateFlags::IS_AIR))
    };
    for (i, &id) in sec.blocks.iter().enumerate() {
        let kind = kind(id);
        if kind == Plant::Other {
            continue;
        }
        let local = LocalPos::from_index(i);
        let pos = at * 16 + IVec3::new(local.x().into(), local.y().into(), local.z().into());
        let mut cards = |card: growth::Sprout| {
            let face = IVec3::from_array(card.air) - pos;
            let root = pos * 16 + IVec3::from_array(card.offset.map(i32::from));
            let light = columns.light(block(card.air)).unwrap_or(15);
            patch.cards.push(Card {
                root: root.to_array(),
                style: [kind as u8, card.height, light, card.dry as u8],
                face: face.extend(0).to_array().map(|v| v as i8),
                random: card.random,
            });
        };
        let value = grow(kind, pos.to_array(), cache.seed, air, &mut cards);
        patch.set(i, value);
    }
    (!patch.mask.is_empty()).then_some(patch)
}

const NO_SLOT: u32 = u32::MAX;

#[derive(Resource, Default)]
struct Cache {
    kinds: Vec<Plant>,
    seed: u32,
    center: IVec3,
    revision: u64,
    live: HashSet<IVec3>,
    live_slots: HashMap<IVec3, u32>,
    forgotten: Vec<IVec3>,
    laid: Vec<IVec3>,
    pending: HashSet<IVec3>,
    patches: HashMap<IVec3, Patch>,
}

#[allow(clippy::too_many_arguments)]
fn rebuild(
    mut drawn: MessageReader<SectionDrawn>,
    mut changes: MessageReader<ColumnChange>,
    columns: Option<Res<ColumnStore>>,
    blocks: Option<Res<Blocks>>,
    camera: Option<Res<CameraOrigin>>,
    dimension: Query<&CurrentDimension>,
    state: Option<Res<crate::protocol_bridge::Sector0ClientWorldState>>,
    mut cache: ResMut<Cache>,
) {
    cache.forgotten.clear();
    cache.laid.clear();
    let (Some(columns), Some(blocks)) = (columns, blocks) else {
        if !cache.live.is_empty() || !cache.patches.is_empty() {
            let revision = cache.revision.wrapping_add(1);
            *cache = Cache {
                revision,
                ..Default::default()
            };
        }
        return;
    };
    let cache = &mut *cache;
    let center = camera.as_deref().map_or(IVec3::ZERO, |o| o.section);
    let seed = field_seed(
        dimension.single().map_or("", |d| d.key.as_str()),
        state.as_deref().and_then(|s| s.environment.decor()),
    );
    let reset = cache.seed != seed || blocks.is_changed() || cache.kinds.is_empty();
    if reset {
        cache.seed = seed;
        cache.kinds = classify(&blocks);
        cache.patches.clear();
    }
    let mut changed = reset || center != cache.center;
    if changed {
        let near = |p: IVec3| slot(p - center).is_some();
        cache.patches.retain(|p, _| near(*p));
        cache.pending.retain(|p| near(*p));
        cache.pending.extend(
            cache
                .live
                .iter()
                .copied()
                .filter(|p| near(*p) && (reset || slot(*p - cache.center).is_none())),
        );
        cache.center = center;
    }
    // The pinned loader re-meshes touched faces (also vertical seams and
    // light changes). Follow those completions, not the camera every frame.
    for msg in drawn.read() {
        match *msg {
            SectionDrawn::Laid { section, slot: s, .. } => {
                let at = IVec3::from_array(section);
                if s == NO_SLOT {
                    // Emptied section frees its vertex arena range without pushing a Placement.
                    cache.forgotten.push(at);
                    cache.live.remove(&at);
                    cache.live_slots.remove(&at);
                    cache.pending.remove(&at);
                    changed |= cache.patches.remove(&at).is_some();
                    let below = at - IVec3::Y;
                    if slot(below - center).is_some() && cache.live.contains(&below) {
                        cache.pending.insert(below);
                    }
                    continue;
                }
                cache.laid.push(at);
                cache.live.insert(at);
                cache.live_slots.insert(at, s);
                for target in [at, at - IVec3::Y] {
                    if slot(target - center).is_some()
                        && (target == at || cache.live.contains(&target))
                    {
                        cache.pending.insert(target);
                    }
                }
            }
            SectionDrawn::Forgotten { section } => {
                let at = IVec3::from_array(section);
                cache.forgotten.push(at);
                cache.live.remove(&at);
                cache.live_slots.remove(&at);
                cache.pending.remove(&at);
                changed |= cache.patches.remove(&at).is_some();
                let below = at - IVec3::Y;
                if slot(below - center).is_some() && cache.live.contains(&below) {
                    cache.pending.insert(below);
                }
            }
        }
    }
    // Replacing an entire column may leave its resident neighbours in place.
    for change in changes.read() {
        if let ColumnChange::Arrived(p, _) | ColumnChange::Departed(p, _) = change {
            for delta in [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z] {
                for y in center.y - RADIUS_Y..=center.y + RADIUS_Y {
                    let at = IVec3::new(p.x, y, p.z) + delta;
                    if slot(at - center).is_some() && cache.live.contains(&at) {
                        cache.pending.insert(at);
                    }
                }
            }
        }
    }
    // Bound the burst on join/teleport, prioritising the closest sections.
    for _ in 0..8 {
        let Some(at) = cache
            .pending
            .iter()
            .copied()
            .min_by_key(|p| (*p - center).length_squared())
        else {
            break;
        };
        cache.pending.remove(&at);
        let patch = section_patch(at, &columns, &blocks, cache);
        if cache.patches.get(&at) != patch.as_ref() {
            changed = true;
            if let Some(patch) = patch {
                cache.patches.insert(at, patch);
            } else {
                cache.patches.remove(&at);
            }
        }
    }
    if changed {
        cache.revision = cache.revision.wrapping_add(1);
    }
}

#[derive(Resource, Default)]
struct Extracted {
    static_preview: bool,
    tint_active: bool,
    mask: Vec<u32>,
    cards: Vec<Card>,
    center: IVec3,
    revision: u64,
    time: f32,
    wind: f32,
    range: f32,
}

impl Extracted {
    fn preview(&mut self, mode: QaFoliage) {
        self.static_preview = mode == QaFoliage::Static;
        match mode {
            QaFoliage::Off => {
                self.range = 0.;
                self.tint_active = false;
            }
            QaFoliage::Static => self.wind = 0.,
            QaFoliage::Full => {}
        }
    }

    fn pack(&mut self, cache: &Cache) {
        self.cards.clear();
        self.mask.clear();
        self.mask.resize(HEADER, 0);
        self.center = cache.center;
        self.revision = cache.revision;
        let mut sections: Vec<_> = cache.patches.iter().collect();
        sections.sort_unstable_by_key(|(at, _)| {
            ((**at - cache.center).length_squared(), at.to_array())
        });
        for (&at, patch) in sections {
            let rel = at - cache.center;
            let Some(i) = slot(rel) else { continue };
            let offset = self.mask.len() as u32;
            if let Some(entry) = self.mask.get_mut(i) {
                *entry = offset;
            }
            self.mask.extend_from_slice(&patch.mask);
            if rel.abs().max_element() <= 4 {
                let remaining = MAX_CARDS.saturating_sub(self.cards.len());
                self.cards.extend(patch.cards.iter().take(remaining));
            }
        }
    }
}

fn extract(main: Res<MainWorld>, mut out: ResMut<Extracted>) {
    out.range = 0.;
    out.wind = 0.;
    out.tint_active = false;
    let (Some(cfg), Some(cache)) = (
        main.get_resource::<Sector0RenderConfig>(),
        main.get_resource::<Cache>(),
    ) else {
        return;
    };
    if cfg.optics.is_active() {
        return;
    }
    out.range = match cfg.preset {
        Sector0ShaderPreset::Off => return,
        Sector0ShaderPreset::Low => 0.,
        Sector0ShaderPreset::Medium => 44.,
        Sector0ShaderPreset::High => 56.,
    };
    out.tint_active = true;
    if out.revision != cache.revision {
        out.pack(cache);
    }
    out.time = super::wind::clock(&main) as f32;
    out.wind = main
        .get_resource::<Sector0AtmosphereState>()
        .map_or(1., |a| 1. + 0.35 * a.rain_level + 0.3 * a.thunder_level);
    out.preview(
        main.get_resource::<QaFoliage>()
            .copied()
            .unwrap_or_default(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn previews_isolate_foliage_without_changing_the_preset_or_rebuilding_cards() {
        let mut out = Extracted {
            range: 46.,
            wind: 1.2,
            revision: 3,
            ..Default::default()
        };
        out.preview(QaFoliage::default());
        assert_eq!((out.range, out.wind, out.static_preview), (46., 1.2, false));
        out.preview(QaFoliage::Static);
        assert_eq!((out.range, out.wind, out.static_preview), (46., 0., true));
        out.preview(QaFoliage::Off);
        assert_eq!(out.range, 0.);
        assert_eq!(out.revision, 3);
        out.range = 34.;
        out.wind = 1.;
        out.preview(QaFoliage::Full);
        assert_eq!((out.range, out.wind, out.static_preview), (34., 1., false));
    }

    #[test]
    fn adjacent_negative_sections_pack_to_unique_cells_and_eviction_clears_the_mask() {
        let mut cache = Cache::default();
        let left = IVec3::new(-1, 0, 0);
        for (at, x, value) in [(left, 15, 23), (IVec3::ZERO, 0, 42)] {
            let mut patch = Patch::default();
            patch.set(LocalPos::new(x, 2, 3).index(), value);
            cache.patches.insert(at, patch);
        }
        let mut out = Extracted::default();
        out.pack(&cache);
        let sample = |out: &Extracted, at, x| {
            let start = out.mask[slot(at).unwrap()] as usize;
            let idx = LocalPos::new(x, 2, 3).index();
            ((out.mask[start + idx / 4] >> (8 * (idx % 4))) & 255) as u8
        };
        assert_eq!(sample(&out, left, 15), 23);
        assert_eq!(sample(&out, IVec3::ZERO, 0), 42);
        cache.patches.remove(&left);
        out.pack(&cache);
        assert_eq!(out.mask[slot(left).unwrap()], 0);
        assert_eq!(sample(&out, IVec3::ZERO, 0), 42);
        assert_eq!(slot(IVec3::X * (RADIUS_XZ + 1)), None);
        assert_eq!(slot(IVec3::Z * (RADIUS_XZ + 1)), None);
        assert_eq!(slot(IVec3::Y * (RADIUS_Y + 1)), None);
        assert_eq!(
            slot(IVec3::new(-RADIUS_XZ, -RADIUS_Y, -RADIUS_XZ)),
            Some(0)
        );
        assert_eq!(
            slot(IVec3::new(RADIUS_XZ, RADIUS_Y, RADIUS_XZ)),
            Some(HEADER - 1)
        );
    }

    #[test]
    fn foliage_shader_validates_colour_detail_and_shadow_entries() {
        use wgpu::naga::{
            front::wgsl,
            valid::{Capabilities, ValidationFlags, Validator},
        };
        let src = gpu::shader_source();
        let module = wgsl::parse_str(&src).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&src)));
        Validator::new(ValidationFlags::all(), Capabilities::all())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&src)));
        for name in [
            "vs_screen",
            "fs_tint",
            "vs_detail",
            "fs_detail",
            "fs_shadow",
        ] {
            assert!(module.entry_points.iter().any(|e| e.name == name));
        }
    }

    #[test]
    fn both_tint_and_crop_lighting_fade_before_the_cache_edge() {
        let src = gpu::shader_source();
        assert!(src.contains("fn foliage_fade("));
        assert!(src.contains("foliage_fade(ray)"));
        assert!(src.contains("length(ray.xz)"));
        assert!(
            !src.contains("let extent = max(max(abs(ray.x), abs(ray.y)), abs(ray.z))"),
            "foliage.wgsl must use circular foliage_fade instead of square Chebyshev extent"
        );
        assert!(src.contains("select(0.0, fade, crop_up)"));
    }

    #[test]
    fn foliage_tint_lifts_botanical_crop_normals_and_writes_sss_without_reading_light() {
        let src = gpu::shader_source();
        assert!(
            src.contains("struct TintOut")
                && src.contains("@location(1) normal: vec4<f32>")
                && src.contains("@location(2) sss: vec4<f32>"),
            "fs_tint must emit albedo, normal, and sss G-buffer targets"
        );
        assert!(
            !src.contains("var light: texture_2d<f32>"),
            "fs_tint must not read the light target while writing light.r SSS"
        );
        assert!(
            src.contains("r_xz * 0.96") && src.contains("r_y * 0.96"),
            "foliage_fade must attenuate smoothly within anisotropic XZ and Y cache radii"
        );
    }
}
