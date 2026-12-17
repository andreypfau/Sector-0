/// Maximum bytes allowed for a single serverbound `sector0:v1` payload.
pub const MAX_SERVERBOUND_FRAME: usize = 32_767;

/// Maximum bytes allowed for a single clientbound `sector0:v1` payload.
pub const MAX_CLIENTBOUND_FRAME: usize = 262_144;

/// Optional environment snapshots are bounded independently of sector0:v1.
pub const MAX_ENVIRONMENT_CLOUDS: usize = 48;
pub const MAX_FOOTPRINTS: usize = 512;
pub const MAX_TRAIL_BYTES: usize = 18 + (41 + 4) * MAX_FOOTPRINTS;
pub const DENSITY_SIDE: usize = 8;
pub const DENSITY_CELLS: usize = DENSITY_SIDE * DENSITY_SIDE * DENSITY_SIDE;
pub const MAX_ENVIRONMENT_BYTES: usize = 14 + (56 + DENSITY_CELLS) * MAX_ENVIRONMENT_CLOUDS;

/// Maximum UTF-8 byte length for any string identifier on the wire.
pub const MAX_STR_LEN: usize = 128;

/// Maximum roadwheel compression entries per vehicle side.
pub const MAX_WHEELS_PER_SIDE: usize = 16;

/// Maximum barrel heat entries per vehicle state message.
pub const MAX_BARREL_HEATS: usize = 8;

/// Maximum module status entries in a vehicle state snapshot.
pub const MAX_MODULE_STATES: usize = 64;

/// Maximum internal/exit trajectory vertices in an X-ray hit message.
pub const MAX_PATH_POINTS: usize = 32;

/// Maximum spall rays in an X-ray hit message.
pub const MAX_SPALL_RAYS: usize = 128;

/// Maximum module/crew damage deltas in an X-ray hit message.
pub const MAX_MODULE_DELTAS: usize = 64;

/// Maximum block decals per `BlockDecalBatchMsg`.
pub const MAX_DECAL_BATCH: usize = 2048;

/// Maximum seated occupant entries per `SeatOccupancyMsg`.
pub const MAX_SEAT_OCCUPANTS: usize = 16;

/// Maximum ragdoll NPC entries per `RagdollNpcBatchMsg`.
pub const MAX_RAGDOLL_NPCS: usize = 32;

/// Maximum per-slot main cannon ammo counts in `VehicleStateMsg`.
pub const MAX_AMMO_SLOTS: usize = 8;

/// Maximum weapon entries (MG belts/reloads) in `VehicleStateMsg`.
pub const MAX_WEAPONS: usize = 8;

/// Maximum additional target coordinates per `IndirectAimRequestMsg` (e.g., HIMARS multi-target).
pub const MAX_EXTRA_TARGETS: usize = 6;

/// Maximum MRSI rounds per schedule in `IndirectAimRequestMsg` / `IndirectSolutionMsg`.
pub const MAX_MRSI_ROUNDS: usize = 4;

/// Maximum tactical map unit blips per `TacticalMapSnapshotMsg`.
pub const MAX_MAP_BLIPS: usize = 64;

/// Maximum active laser designation spots per `TacticalMapSnapshotMsg`.
pub const MAX_LASER_SPOTS: usize = 16;

/// Maximum guided projectile updates per `ProjectileUpdateBatchMsg`.
pub const MAX_GUIDED_UPDATES: usize = 32;

/// Maximum satellite map tile requests per `MapTilesRequestMsg`.
pub const MAX_MAP_TILE_REQUESTS: usize = 16;

/// Maximum compressed zlib payload bytes per `MapTileChunkMsg`.
pub const MAX_MAP_TILE_BYTES: usize = 16_384;

/// Maximum UTF-8 byte length for a 3D ordnance model identifier on the wire.
pub const MAX_ORDNANCE_ID_LEN: usize = 64;

/// Maximum spectrum activity peaks in `RadioSpectrumSnapshotMsg`.
pub const MAX_SPECTRUM_PEAKS: usize = 16;

/// Maximum jammed frequency bands in `RadioSpectrumSnapshotMsg`.
pub const MAX_JAMMED_BANDS: usize = 8;

/// Maximum nearby vehicle radio visuals in `RadioStateSyncMsg`.
pub const MAX_NEARBY_VEHICLE_RADIOS: usize = 16;

/// Maximum nearby peer radio visuals in `RadioStateSyncMsg`.
pub const MAX_PEER_RADIO_VISUALS: usize = 32;

/// Maximum active/destroyed EW jammers in `EwJammerRadioSyncMsg`.
pub const MAX_RADIO_JAMMERS: usize = 32;

/// Minimum supported radio / EW carrier frequency in kHz (`30.000 MHz`).
pub const RADIO_FREQ_MIN_KHZ: u32 = 30_000;

/// Maximum supported radio / EW carrier frequency in kHz (`108.000 MHz`).
pub const RADIO_FREQ_MAX_KHZ: u32 = 108_000;

/// Maximum intermediate route waypoints per `UavLaunchOrderMsg` / `UavSpawnMsg`.
pub const MAX_UAV_WAYPOINTS: usize = 8;

/// Maximum active UAV kinematic entries per `UavStateBatchMsg`.
pub const MAX_UAV_STATES: usize = 16;

/// Maximum polyline nodes per `FiberFilamentSyncMsg`.
pub const MAX_FIBER_NODES: usize = 96;

/// Maximum residual burning fuel patches per `FuelFirePatchSyncMsg`.
pub const MAX_FUEL_FIRE_PATCHES: usize = 24;

/// Maximum nearby peer UAV/grenade visual entries per `PeerUavVisualSyncMsg`.
pub const MAX_PEER_UAV_VISUALS: usize = 32;

/// Maximum simultaneous localized wound instances per body zone on the wire.
pub const MAX_WOUNDS_PER_ZONE: usize = 4;

/// Maximum UTF-8 byte length for a medical/provision item identifier on the wire.
pub const MAX_MED_ITEM_ID_LEN: usize = 32;

/// Maximum cartridge rounds carried in a magazine on the wire.
pub const MAX_MAG_ROUNDS: usize = 100;

/// Maximum UTF-8 byte length for a weapon attachment or magazine identifier on the wire.
pub const MAX_ATTACH_ID_LEN: usize = 48;

/// Maximum UTF-8 byte length for a weapon identifier on the wire.
pub const MAX_WEAPON_ID_LEN: usize = 48;
