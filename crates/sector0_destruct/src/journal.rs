use std::collections::{BTreeMap, HashMap};

/// Upper bound on tracked blocks to prevent unbounded memory growth on long-running servers.
pub const MAX_JOURNAL_BLOCKS: usize = 250_000;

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
        if let Some(&existing) = self.original_surface_y.get(&(x, z)) {
            return existing;
        }
        if self.original_surface_y.len() < MAX_JOURNAL_BLOCKS {
            self.original_surface_y.insert((x, z), surface_y);
        }
        surface_y
    }

    /// Records the pre-destruction surface Y for `(x, z)` only on first touch.
    pub fn record_surface_y(&mut self, x: i32, z: i32, surface_y: i32) -> i32 {
        self.seed_surface_y(x, z, surface_y)
    }

    /// Records a block's original raw state ID only on its first break, up to [`MAX_JOURNAL_BLOCKS`].
    pub fn record_block(&mut self, pos: [i32; 3], raw_state_id: u32) {
        // First-touch never overwrites existing entries, so short-circuiting at cap is O(1).
        if self.original_blocks.len() >= MAX_JOURNAL_BLOCKS {
            return;
        }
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

    /// Drains up to `max_blocks` original block states in deterministic order for incremental restore.
    ///
    /// Clears `original_surface_y` once all recorded blocks have been drained.
    pub fn drain_batch(&mut self, max_blocks: usize) -> Vec<([i32; 3], u32)> {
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

    /// Drains up to `max_blocks` original block states for incremental world restore.
    ///
    /// Clears `original_surface_y` once all recorded blocks have been drained.
    pub fn drain_restore_batch(&mut self, max_blocks: usize) -> Vec<([i32; 3], u32)> {
        self.drain_batch(max_blocks)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_block_enforces_max_journal_blocks_cap() {
        let mut journal = SectorRestoreJournal::new();
        for i in 0..(MAX_JOURNAL_BLOCKS + 16) {
            journal.record_block([i as i32, 64, 0], (i as u32) + 1);
        }
        assert_eq!(journal.pending_restore_count(), MAX_JOURNAL_BLOCKS);
        assert_eq!(journal.original_block_state([0, 64, 0]), Some(1));
        assert_eq!(
            journal.original_block_state([(MAX_JOURNAL_BLOCKS - 1) as i32, 64, 0]),
            Some(MAX_JOURNAL_BLOCKS as u32)
        );
        assert_eq!(
            journal.original_block_state([MAX_JOURNAL_BLOCKS as i32, 64, 0]),
            None
        );

        // Existing first-touch entry remains intact after cap is hit.
        journal.record_block([0, 64, 0], 999);
        assert_eq!(journal.original_block_state([0, 64, 0]), Some(1));
    }

    #[test]
    fn drain_batch_drains_incrementally_until_empty() {
        let mut journal = SectorRestoreJournal::new();
        journal.seed_surface_y(0, 0, 64);
        for i in 0..10_i32 {
            journal.record_block([i, 64, 0], 100 + i as u32);
        }

        assert!(journal.drain_batch(0).is_empty());
        assert_eq!(journal.pending_restore_count(), 10);
        assert!(!journal.original_surface_y.is_empty());

        let mut drained = Vec::new();
        let b1 = journal.drain_batch(4);
        assert_eq!(b1.len(), 4);
        assert_eq!(journal.pending_restore_count(), 6);
        assert!(!journal.original_surface_y.is_empty());
        drained.extend(b1);

        let b2 = journal.drain_batch(4);
        assert_eq!(b2.len(), 4);
        assert_eq!(journal.pending_restore_count(), 2);
        assert!(!journal.original_surface_y.is_empty());
        drained.extend(b2);

        let b3 = journal.drain_batch(4);
        assert_eq!(b3.len(), 2);
        assert!(journal.is_empty());
        assert!(journal.original_surface_y.is_empty());
        drained.extend(b3);

        assert!(journal.drain_batch(4).is_empty());
        assert_eq!(drained.len(), 10);
        for (idx, (pos, state_id)) in drained.into_iter().enumerate() {
            assert_eq!(pos, [idx as i32, 64, 0]);
            assert_eq!(state_id, 100 + idx as u32);
        }
    }
}
