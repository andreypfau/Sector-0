//! One workbench slot per profile and dimension. Never reconstruct player inventory
//! here: those stacks belong to the server's inventory system.
use super::{PreppedDroneConfig, UavCatalog, validate_workbench_loadout};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

type Slot = (PreppedDroneConfig, u8);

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

#[derive(Default)]
pub(super) struct Store {
    dir: Option<(PathBuf, String)>,
    cache: HashMap<u128, Slot>,
    dirty: HashSet<u128>,
    retry: Option<Instant>,
}

impl Store {
    pub(super) fn configure(&mut self, root: &Path, dimension: &str) {
        self.dir
            .get_or_insert_with(|| (root.to_owned(), dimension.to_owned()));
    }

    pub(super) fn join(&mut self, id: u128, catalog: &UavCatalog) -> Option<Slot> {
        // During a write failure the in-memory value (including an empty slot)
        // takes precedence over any older file.
        if self.dirty.contains(&id) {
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
        self.dirty.insert(id);
    }

    pub(super) fn leave(&mut self, id: u128) {
        if !self.dirty.contains(&id) {
            self.cache.remove(&id);
        }
    }

    pub(super) fn flush(&mut self, online: &HashMap<bevy_ecs::entity::Entity, u128>) {
        if self.dirty.is_empty() || self.retry.is_some_and(|t| Instant::now() < t) {
            return;
        }
        let Some((root, dim)) = &self.dir else {
            return;
        };
        self.dirty.retain(|id| {
            let file = slot_path(root, dim, *id);
            if let Err(e) = write_slot(&file, self.cache.get(id).map(|(cfg, n)| (cfg, *n))) {
                bevy_log::warn!("Failed to save {}: {e}. Retrying.", file.display());
                return true;
            }
            if !online.values().any(|v| v == id) {
                self.cache.remove(id);
            }
            false
        });
        self.retry = (!self.dirty.is_empty()).then(|| Instant::now() + Duration::from_secs(2));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
            store.flush(&HashMap::new());
            assert_eq!(store.join(9, &catalog), Some((cfg, 0)));
            store.update(9, None);
            store.leave(9);
            assert!(file.is_file());
            assert!(store.join(9, &catalog).is_none());
            store.flush(&HashMap::new());
            assert!(!file.exists());
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}
