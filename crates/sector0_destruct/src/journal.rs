use std::collections::{BTreeMap, HashMap};

/// First-touch sector restore journal tracking original surface heights and block states.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SectorRestoreJournal {
    pub original_surface_y: HashMap<(i32, i32), i32>,
    original_blocks: BTreeMap<[i32; 3], u32>,
}

impl SectorRestoreJournal {
    pub fn new() -> Self {
        Self::default()
    }

    /// Seeds the pre-destruction surface Y for `(x, z)` only on first touch.
    pub fn seed_surface_y(&mut self, x: i32, z: i32, surface_y: i32) -> i32 {
        *self.original_surface_y.entry((x, z)).or_insert(surface_y)
    }

    /// Records the pre-destruction surface Y for `(x, z)` only on first touch.
    pub fn record_surface_y(&mut self, x: i32, z: i32, surface_y: i32) -> i32 {
        self.seed_surface_y(x, z, surface_y)
    }

    /// Records a block's original raw state ID only on its first break.
    pub fn record_block(&mut self, pos: [i32; 3], raw_state_id: u32) {
        self.original_blocks.entry(pos).or_insert(raw_state_id);
    }

    /// Returns the original raw state ID captured for `pos`, if any.
    pub fn original_block_state(&self, pos: [i32; 3]) -> Option<u32> {
        self.original_blocks.get(&pos).copied()
    }

    /// Number of broken blocks awaiting restoration.
    pub fn pending_restore_count(&self) -> usize {
        self.original_blocks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.original_blocks.is_empty()
    }

    /// Drains up to `max_blocks` original block states for incremental world restore.
    ///
    /// Clears `original_surface_y` once all recorded blocks have been drained.
    pub fn drain_restore_batch(&mut self, max_blocks: usize) -> Vec<([i32; 3], u32)> {
        if max_blocks == 0 || self.original_blocks.is_empty() {
            return Vec::new();
        }
        let take = max_blocks.min(self.original_blocks.len());
        let mut batch = Vec::with_capacity(take);
        for _ in 0..take {
            if let Some(entry) = self.original_blocks.pop_first() {
                batch.push(entry);
            }
        }
        if self.original_blocks.is_empty() {
            self.original_surface_y.clear();
        }
        batch
    }
}
