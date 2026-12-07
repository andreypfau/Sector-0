#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod explosion;
pub mod journal;
pub mod ramming;

pub use explosion::{resolve_he_explosion, resolve_he_explosion_with_options};
pub use journal::SectorRestoreJournal;
pub use ramming::resolve_ramming;

/// Optional kinematic and stochastic inputs shaping HE crater excavation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExplosionOptions {
    pub in_dir: [f32; 3],
    pub seed: u64,
}

impl Default for ExplosionOptions {
    fn default() -> Self {
        Self {
            in_dir: [0.0, -1.0, 0.0],
            seed: 0,
        }
    }
}

/// Logical crater surface zone emitted for voxel terrain/masonry conversion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CraterSurfaceMaterial {
    ScorchedCore,
    ChurnedSoil,
    ScorchedRim,
    CrackedMasonry,
}

/// Surviving exposed block scheduled for natural crater soil/masonry conversion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BlockReplacement {
    pub pos: [i32; 3],
    pub material: CraterSurfaceMaterial,
}

/// Coarse voxel destructibility tier queried by ramming and HE solvers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BlockStrengthClass {
    Air,
    Fragile,
    WoodFence,
    BrickWall,
    ReinforcedConcrete,
    Indestructible,
}

/// Voxel surface decal kind matching `sector0_protocol::DecalKind` wire tags.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DecalKind {
    BlastScorch = 0,
    ShrapnelChips = 1,
    TrackRut = 2,
    BloodPool = 3,
}

/// Exposed-face voxel decal emitted around blast craters.
///
/// `face` uses Minecraft / `sector0_protocol` face indices:
/// `0 = Down (-Y)`, `1 = Up (+Y)`, `2 = North (-Z)`, `3 = South (+Z)`, `4 = West (-X)`, `5 = East (+X)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BlockDecal {
    pub pos: [i32; 3],
    pub face: u8,
    pub kind: DecalKind,
}

/// Read-only world adapter implemented by tests and the server voxel bridge.
pub trait DestructWorldQuery {
    fn strength(&self, pos: [i32; 3]) -> BlockStrengthClass;
    fn raw_state_id(&self, pos: [i32; 3]) -> u32;
}

/// Deterministic outcome of a single ramming or HE crater step.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DestructionResult {
    pub broken_blocks: Vec<[i32; 3]>,
    pub replaced_blocks: Vec<BlockReplacement>,
    pub decals: Vec<BlockDecal>,
    pub speed_loss_mps: f32,
}
