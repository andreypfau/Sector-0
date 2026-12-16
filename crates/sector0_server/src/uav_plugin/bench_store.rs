//! One workbench slot per profile and dimension. Never reconstruct player inventory
//! here: those stacks belong to the server's inventory system.
use super::{PreppedDroneConfig, UavCatalog, validate_workbench_loadout};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

type Slot = (PreppedDroneConfig, u8);

const DEBOUNCE_WINDOW: Duration = Duration::from_secs(2);
const RETRY_DELAY: Duration = Duration::from_secs(2);

fn slot_path(root: &Path, dimension: &str, profile: u128) -> PathBuf {
    // Resource keys may contain ':' or '/', neither belongs in a path component.
    let key = dimension
        .as_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    root.join("sector0")
        .join("workbench")
        .join(key)
        .join(format!("{profile:032x}.json"))
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid workbench record")
}

fn read_slot(file: &Path, catalog: &UavCatalog) -> io::Result<Option<Slot>> {
    let source = match fs::File::open(file) {
        Ok(source) => source,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let mut bytes = Vec::new();
    source.take(4097).read_to_end(&mut bytes)?;
    if bytes.len() > 4096 {
        return Err(invalid());
    }
    let v: serde_json::Value = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
    if v["version"].as_u64() != Some(1) {
        return Err(invalid());
    }
    let (id, item, fiber, limit) = validate_workbench_loadout(
        v["id"].as_str().ok_or_else(invalid)?,
        v["item"].as_str().ok_or_else(invalid)?,
        v["fiber"].as_bool().ok_or_else(invalid)?,
        catalog,
    )
    .ok_or_else(invalid)?;
    let count = u8::try_from(v["count"].as_u64().ok_or_else(invalid)?).map_err(|_| invalid())?;
    if count > limit || (count == 0) != item.is_empty() {
        return Err(invalid());
    }
    Ok(Some((
        PreppedDroneConfig {
            drone_id: id.to_owned(),
            battery_installed: v["battery"].as_bool().ok_or_else(invalid)?,
            payload_id: item.to_owned(),
            fiber_spool: fiber,
        },
        count,
    )))
}

fn write_slot(file: &Path, slot: Option<(&PreppedDroneConfig, u8)>) -> io::Result<()> {
    let Some((cfg, count)) = slot else {
        return match fs::remove_file(file) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        };
    };
    let bytes = serde_json::to_vec(&serde_json::json!({
        "version":1,"id":cfg.drone_id,"battery":cfg.battery_installed,
        "item":cfg.payload_id,"fiber":cfg.fiber_spool,"count":count
    }))
    .map_err(|_| invalid())?;
    fs::create_dir_all(file.parent().ok_or_else(invalid)?)?;
    let tmp = file.with_extension("tmp");
    {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(&bytes)?;
        f.sync_all()?;
    }
    fs::rename(tmp, file)
}

struct PendingWrite {
    file: PathBuf,
    slot: Option<Slot>,
    generation: u64,
}

#[derive(Default)]
struct SharedWriter {
    pending: HashMap<u128, PendingWrite>,
    completed: Vec<(u128, u64, bool)>,
    flush_at: Option<Instant>,
    force_flush: bool,
    busy: bool,
    shutdown: bool,
}

fn lock_unpoison<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

fn wait_unpoison<'a, T>(cv: &Condvar, guard: MutexGuard<'a, T>) -> MutexGuard<'a, T> {
    match cv.wait(guard) {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

fn wait_timeout_unpoison<'a, T>(
    cv: &Condvar,
    guard: MutexGuard<'a, T>,
    dur: Duration,
) -> MutexGuard<'a, T> {
    match cv.wait_timeout(guard, dur) {
        Ok((guard, _)) => guard,
        Err(poisoned) => poisoned.into_inner().0,
    }
}

struct BgWriter {
    shared: Arc<(Mutex<SharedWriter>, Condvar)>,
    handle: Option<JoinHandle<()>>,
}

impl BgWriter {
    fn spawn() -> io::Result<Self> {
        let shared = Arc::new((Mutex::new(SharedWriter::default()), Condvar::new()));
        let thread_shared = Arc::clone(&shared);
        let handle = thread::Builder::new()
            .name("sector0-bench-store".to_owned())
            .spawn(move || writer_loop(thread_shared))?;
        Ok(Self {
            shared,
            handle: Some(handle),
        })
    }
}

impl Drop for BgWriter {
    fn drop(&mut self) {
        {
            let mut guard = lock_unpoison(&self.shared.0);
            guard.shutdown = true;
            guard.force_flush = true;
            self.shared.1.notify_all();
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn writer_loop(shared: Arc<(Mutex<SharedWriter>, Condvar)>) {
    loop {
        let batch: Vec<(u128, PendingWrite)> = {
            let mut guard = lock_unpoison(&shared.0);
            loop {
                if guard.pending.is_empty() {
                    if guard.shutdown {
                        return;
                    }
                    guard = wait_unpoison(&shared.1, guard);
                    continue;
                }
                let now = Instant::now();
                let due = guard.shutdown
                    || guard.force_flush
                    || guard.flush_at.is_none_or(|t| now >= t);
                if due {
                    guard.flush_at = None;
                    guard.force_flush = false;
                    guard.busy = true;
                    break guard.pending.drain().collect();
                }
                if let Some(deadline) = guard.flush_at {
                    let wait = deadline.saturating_duration_since(now);
                    guard = wait_timeout_unpoison(&shared.1, guard, wait);
                }
            }
        };

        let mut done = Vec::with_capacity(batch.len());
        let mut failed = Vec::new();
        for (id, item) in batch {
            let slot_ref = item.slot.as_ref().map(|(cfg, n)| (cfg, *n));
            match write_slot(&item.file, slot_ref) {
                Ok(()) => done.push((id, item.generation, true)),
                Err(e) => {
                    bevy_log::warn!("Failed to save {}: {e}. Retrying.", item.file.display());
                    failed.push((id, item));
                }
            }
        }

        let mut guard = lock_unpoison(&shared.0);
        guard.completed.extend(done);
        let retrying = !failed.is_empty() && !guard.shutdown;
        for (id, item) in failed {
            if !guard.shutdown {
                // Keep any newer snapshot that arrived while this write was in flight.
                guard.pending.entry(id).or_insert(item);
            } else {
                guard.completed.push((id, item.generation, false));
            }
        }
        if retrying {
            let retry_at = Instant::now() + RETRY_DELAY;
            guard.flush_at = Some(match guard.flush_at {
                Some(existing) => existing.min(retry_at),
                None => retry_at,
            });
        }
        guard.busy = false;
        shared.1.notify_all();
    }
}

pub(super) struct Store {
    dir: Option<(PathBuf, String)>,
    cache: HashMap<u128, Slot>,
    dirty: HashSet<u128>,
    in_flight: HashMap<u128, u64>,
    gens: HashMap<u128, u64>,
    next_gen: u64,
    debounce: Duration,
    worker: Option<BgWriter>,
}

impl Default for Store {
    fn default() -> Self {
        Self {
            dir: None,
            cache: HashMap::new(),
            dirty: HashSet::new(),
            in_flight: HashMap::new(),
            gens: HashMap::new(),
            next_gen: 1,
            debounce: DEBOUNCE_WINDOW,
            worker: None,
        }
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        self.enqueue_dirty(true);
        // Dropping `self.worker` signals shutdown and joins until all queued writes finish.
    }
}

impl Store {
    pub(super) fn configure(&mut self, root: &Path, dimension: &str) {
        self.dir
            .get_or_insert_with(|| (root.to_owned(), dimension.to_owned()));
    }

    pub(super) fn join(&mut self, id: u128, catalog: &UavCatalog) -> Option<Slot> {
        // While a write is pending, debouncing, or retrying, the in-memory value
        // (including an empty slot) takes precedence over any older file on disk.
        if self.dirty.contains(&id) || self.in_flight.contains_key(&id) {
            return self.cache.get(&id).cloned();
        }
        let (root, dim) = self.dir.as_ref()?;
        let file = slot_path(root, dim, id);
        match read_slot(&file, catalog) {
            Ok(Some(value)) => {
                self.cache.insert(id, value.clone());
                Some(value)
            }
            Ok(None) => None,
            Err(e) => {
                bevy_log::warn!("Failed to read {}: {e}", file.display());
                None
            }
        }
    }

    pub(super) fn update(&mut self, id: u128, slot: Option<(&PreppedDroneConfig, u8)>) {
        if self.cache.get(&id).map(|(cfg, n)| (cfg, *n)) == slot {
            return;
        }
        if let Some((cfg, n)) = slot {
            self.cache.insert(id, (cfg.clone(), n));
        } else {
            self.cache.remove(&id);
        }
        let generation = self.next_gen;
        self.next_gen = self.next_gen.wrapping_add(1).max(1);
        self.gens.insert(id, generation);
        self.dirty.insert(id);
    }

    pub(super) fn leave(&mut self, id: u128) {
        if !self.dirty.contains(&id) && !self.in_flight.contains_key(&id) {
            self.cache.remove(&id);
            self.gens.remove(&id);
        }
    }

    fn enqueue_dirty(&mut self, force_flush: bool) {
        let Some((root, dim)) = self.dir.clone() else {
            return;
        };
        if self.dirty.is_empty() {
            if force_flush && let Some(worker) = self.worker.as_ref() {
                let mut guard = lock_unpoison(&worker.shared.0);
                if !guard.pending.is_empty() {
                    guard.force_flush = true;
                    worker.shared.1.notify_all();
                }
            }
            return;
        }
        if self.worker.is_none() {
            match BgWriter::spawn() {
                Ok(worker) => self.worker = Some(worker),
                Err(e) => {
                    bevy_log::warn!("Failed to start workbench writer thread: {e}");
                    return;
                }
            }
        }
        let Some(worker) = self.worker.as_ref() else {
            return;
        };
        let mut guard = lock_unpoison(&worker.shared.0);
        for id in self.dirty.drain() {
            let generation = self.gens.get(&id).copied().unwrap_or(0);
            let file = slot_path(&root, &dim, id);
            let slot = self.cache.get(&id).cloned();
            guard.pending.insert(
                id,
                PendingWrite {
                    file,
                    slot,
                    generation,
                },
            );
            self.in_flight.insert(id, generation);
        }
        if force_flush {
            guard.force_flush = true;
        } else {
            let deadline = Instant::now() + self.debounce;
            guard.flush_at.get_or_insert(deadline);
        }
        worker.shared.1.notify_all();
    }

    fn reap_completed(&mut self, online: &HashMap<bevy_ecs::entity::Entity, u128>) {
        let Some(worker) = self.worker.as_ref() else {
            return;
        };
        let done: Vec<(u128, u64, bool)> = {
            let mut guard = lock_unpoison(&worker.shared.0);
            if guard.completed.is_empty() {
                return;
            }
            std::mem::take(&mut guard.completed)
        };
        for (id, done_gen, ok) in done {
            if ok && self.in_flight.get(&id) == Some(&done_gen) {
                self.in_flight.remove(&id);
                if !self.dirty.contains(&id) && !online.values().any(|v| *v == id) {
                    self.cache.remove(&id);
                    self.gens.remove(&id);
                }
            }
        }
    }

    /// Non-blocking tick flush: enqueues dirty slots to the debounced background writer
    /// (`>= 2.0 s` coalescing window) and reaps completed write acknowledgments.
    pub(super) fn flush(&mut self, online: &HashMap<bevy_ecs::entity::Entity, u128>) {
        self.enqueue_dirty(false);
        self.reap_completed(online);
    }

    #[cfg(test)]
    pub(super) fn flush_blocking(&mut self, online: &HashMap<bevy_ecs::entity::Entity, u128>) {
        self.enqueue_dirty(true);
        if let Some(worker) = self.worker.as_ref() {
            let mut guard = lock_unpoison(&worker.shared.0);
            while guard.busy
                || guard.force_flush
                || (!guard.pending.is_empty() && guard.flush_at.is_none())
            {
                guard = wait_unpoison(&worker.shared.1, guard);
            }
        }
        self.reap_completed(online);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const _: fn() = || {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<Store>();
    };

    #[test]
    fn bench_restart_is_scoped_and_removal_survives_another_restart() {
        let root = std::env::temp_dir().join(format!(
            "sector0-bench-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let catalog = super::super::UavCatalog::load_default();
        let file = slot_path(&root, "minecraft:overworld", 42);
        let cfg = super::super::PreppedDroneConfig {
            drone_id: "rq20_puma".to_owned(),
            battery_installed: true,
            ..Default::default()
        };
        assert!(read_slot(&file, &catalog).unwrap().is_none());
        write_slot(&file, Some((&cfg, 0))).unwrap();
        let (stored, count) = read_slot(&file, &catalog).unwrap().unwrap();
        assert_eq!(stored.drone_id, "rq20_puma");
        assert!(stored.battery_installed);
        assert_eq!(count, 0);
        for other in [
            slot_path(&root, "minecraft:overworld", 43),
            slot_path(&root, "minecraft:the_end", 42),
        ] {
            assert!(read_slot(&other, &catalog).unwrap().is_none());
        }
        write_slot(&file, None).unwrap();
        assert!(read_slot(&file, &catalog).unwrap().is_none());
        write_slot(&file, Some((&cfg, 0))).unwrap();
        std::fs::write(
            &file,
            br#"{"version":1,"id":"rq20_puma","battery":true,"item":"","fiber":false,"count":66}"#,
        )
        .unwrap();
        assert!(read_slot(&file, &catalog).is_err());
        std::fs::write(&file, [0; 4097]).unwrap();
        assert!(read_slot(&file, &catalog).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn reconnect_during_pending_removal_cannot_reclaim_a_battery() {
        let root = std::env::temp_dir().join(format!(
            "sector0-bench-pending-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut store = Store::default();
        let catalog = UavCatalog::load_default();
        store.configure(&root, "minecraft:overworld");
        let file = slot_path(&root, "minecraft:overworld", 9);
        for id in ["mavic_3t", "fpv_quad_10", "rq20_puma"] {
            let cfg = PreppedDroneConfig {
                drone_id: id.to_owned(),
                battery_installed: true,
                ..Default::default()
            };
            store.update(9, Some((&cfg, 0)));
            store.flush_blocking(&HashMap::new());
            assert_eq!(store.join(9, &catalog), Some((cfg, 0)));
            store.update(9, None);
            store.leave(9);
            assert!(file.is_file());
            assert!(store.join(9, &catalog).is_none());
            store.flush_blocking(&HashMap::new());
            assert!(!file.exists());
        }
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rapid_updates_debounce_without_blocking_and_coalesce_on_flush() {
        let root = std::env::temp_dir().join(format!(
            "sector0-bench-debounce-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let catalog = UavCatalog::load_default();
        let file = slot_path(&root, "minecraft:overworld", 77);
        assert!(
            DEBOUNCE_WINDOW >= Duration::from_secs(2),
            "workbench debounce window must be >= 2.0 s"
        );

        let final_cfg = PreppedDroneConfig {
            drone_id: "mavic_3t".to_owned(),
            battery_installed: true,
            payload_id: "vog_17_drop".to_owned(),
            fiber_spool: false,
        };
        {
            let mut store = Store::default();
            store.configure(&root, "minecraft:overworld");
            let start = Instant::now();
            for i in 0..50_u32 {
                let cfg = if i % 2 == 0 {
                    PreppedDroneConfig {
                        drone_id: "fpv_quad_10".to_owned(),
                        battery_installed: true,
                        payload_id: "pg7vl_warhead".to_owned(),
                        fiber_spool: false,
                    }
                } else {
                    final_cfg.clone()
                };
                let cnt = if i % 2 == 0 { 1 } else { 2 };
                store.update(77, Some((&cfg, cnt)));
                store.flush(&HashMap::new());
            }
            let elapsed = start.elapsed();
            assert!(
                elapsed < Duration::from_millis(500),
                "50 rapid workbench updates + tick flushes must not block caller (took {elapsed:?})"
            );
            assert!(
                !file.exists(),
                "debounced (>= 2.0 s) writer must not synchronously fsync on tick 0"
            );
            assert_eq!(
                store.join(77, &catalog),
                Some((final_cfg.clone(), 2)),
                "in-memory slot must reflect latest rapid update before debounce flush"
            );
            // Dropping `store` gracefully flushes the latest coalesced state to disk.
        }
        let persisted = read_slot(&file, &catalog)
            .unwrap()
            .expect("Drop must flush latest coalesced workbench slot to disk");
        assert_eq!(persisted, (final_cfg, 2));

        // Also verify background debounce timer fires automatically without Drop or flush_blocking.
        let timer_file = slot_path(&root, "minecraft:overworld", 88);
        let timer_cfg = PreppedDroneConfig {
            drone_id: "rq20_puma".to_owned(),
            battery_installed: true,
            ..Default::default()
        };
        let mut short_store = Store::default();
        short_store.debounce = Duration::from_millis(60);
        short_store.configure(&root, "minecraft:overworld");
        short_store.update(88, Some((&timer_cfg, 0)));
        short_store.flush(&HashMap::new());
        let deadline = Instant::now() + Duration::from_secs(2);
        while (!timer_file.is_file() || short_store.in_flight.contains_key(&88))
            && Instant::now() < deadline
        {
            short_store.flush(&HashMap::new());
            thread::sleep(Duration::from_millis(15));
        }
        assert!(
            timer_file.is_file(),
            "background debounced writer must persist after debounce timer elapses"
        );
        assert_eq!(read_slot(&timer_file, &catalog).unwrap(), Some((timer_cfg, 0)));
        assert!(
            !short_store.in_flight.contains_key(&88),
            "tick flush must reap completed background write acknowledgment"
        );
        drop(short_store);
        std::fs::remove_dir_all(root).unwrap();
    }
}
