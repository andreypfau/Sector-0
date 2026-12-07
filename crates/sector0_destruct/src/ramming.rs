use std::collections::HashSet;

use crate::{BlockStrengthClass, DestructWorldQuery, DestructionResult, SectorRestoreJournal};

fn break_energy_kj(strength: BlockStrengthClass) -> Option<f32> {
    match strength {
        BlockStrengthClass::Air => Some(0.0),
        BlockStrengthClass::Fragile => Some(1.0),
        BlockStrengthClass::WoodFence => Some(15.0),
        BlockStrengthClass::BrickWall => Some(250.0),
        BlockStrengthClass::ReinforcedConcrete => Some(2500.0),
        BlockStrengthClass::Indestructible => None,
    }
}

/// Resolves vehicle ramming across `swept_blocks` using kinetic energy (`0.5 * mass_tons * v^2` kJ).
pub fn resolve_ramming(
    world: &impl DestructWorldQuery,
    journal: &mut SectorRestoreJournal,
    mass_tons: f32,
    speed_mps: f32,
    swept_blocks: &[[i32; 3]],
) -> DestructionResult {
    if !mass_tons.is_finite() || !speed_mps.is_finite() || mass_tons <= 0.0 || speed_mps <= 0.0 {
        return DestructionResult::default();
    }

    let mut energy_kj = 0.5 * mass_tons * speed_mps * speed_mps;
    let mut broken_blocks = Vec::new();
    let mut visited = HashSet::with_capacity(swept_blocks.len());

    for &pos in swept_blocks {
        if !visited.insert(pos) {
            continue;
        }
        let strength = world.strength(pos);
        if strength == BlockStrengthClass::Air {
            continue;
        }
        match break_energy_kj(strength) {
            Some(cost_kj) if energy_kj >= cost_kj => {
                energy_kj -= cost_kj;
                journal.record_block(pos, world.raw_state_id(pos));
                broken_blocks.push(pos);
            }
            _ => {
                // Insufficient kinetic energy or indestructible obstacle stops the vehicle.
                energy_kj = 0.0;
                break;
            }
        }
    }

    let final_speed = if energy_kj <= 0.0 {
        0.0
    } else {
        (2.0 * energy_kj / mass_tons).sqrt()
    };
    let speed_loss_mps = (speed_mps - final_speed).clamp(0.0, speed_mps);

    DestructionResult {
        broken_blocks,
        replaced_blocks: Vec::new(),
        decals: Vec::new(),
        speed_loss_mps,
    }
}
