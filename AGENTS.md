# Sector-0 Engineering Rules

## Architecture & Layer Isolation
- **Pure simulation crates** (`sector0_data`, `sector0_protocol`, `sector0_vehicle_physics`, `sector0_ballistics`, `sector0_medical`, `sector0_destruct`) MUST NOT depend on `bevy`, `tokio`, or `mcrs_minecraft_server` so they compile cleanly for both the server and future native Rust client.
- **No `mcrs` fork:** Use `PfauLabs/mcrs` as a pinned git dependency (`rev = "0a84dab7ddbb3b2763d9673f8f84b671002da808"`). Never fork or patch `mcrs` internals unless explicitly approved via RFD; use Bevy ECS plugins and `InboundPlayerPacket` / `OutboundPlayerPacket` hooks.

## Safety & Code Discipline
- **No panics in library crates:** `unwrap()`, `expect()`, `panic!()`, and unchecked indexing are forbidden outside `#[cfg(test)]`. Return typed errors and guard against `NaN` / non-finite floats.
- **Protocol contract (`sector0:v1`):** All custom-payload messages on channel `sector0:v1` use versioned big-endian binary encoding with explicit length caps and finite-float validation.

## Domain Conventions
- **Coordinates:** `16 u = 1 m` (1 block), forward `-Z`, right `+X`, up `+Y`, model bottom at `y = 0`.
- **Visual aesthetic:** Strict pixel-art / voxel Minecraft aesthetic only (including semi-pixelated smoke/fire/shockwave/impact sprites). No photorealistic meshes, textures, or decals.
- **Data-driven multi-tank design:** Extend `VehicleSpec` (`.sector0.json` + `.geo.json`) for new vehicles (T-90M, Leopard 2A7V, T-72B3, T-55AM, SPGs, MLRS) instead of hardcoding Abrams-specific IDs in simulation or client rendering.
- **Realistic ballistics:** Never artificially inflate penetration or explosive mass values (`M829A4`, `M830A1`, `M908 HE`, etc.). Fix armor/fuze/overpressure physics rather than tweaking stats away from real-world values.
- **Crew voice language (ALL nations):** Crew voice lines for every nation MUST be spoken in **Russian with that nation's accent** (e.g., USA = Russian with American accent, DE = Russian with German accent, RU = native Russian). Never mix raw English or German lines into `crew.*` sound events.
- **Creative Inventory Contract (ALL non-vehicle items):** Every player-holdable or consumable Sector-0 item (weapons, magazines, ammo packs, attachments, medical gear, provisions, UAVs, controllers, launchers, warheads, grenades, radios, EW jammers — everything except command-spawned armored/wheeled vehicles) MUST be added to its matching Sector-0 `CreativeModeTab` in `Sector0ClientMod.registerCreativeTabs()` (`sector0:equipment`, `sector0:weapons`, or `sector0:medical`), with:
  1. Server-compatible NBT (`sector0_item_id` plus any required charges/blister mask/ammo/magazine/non-zero `sector0_nonce`/head `Equippable`) matching `crates/sector0_server/src/{equipment_items,medical_items,weapon_items}.rs` 1:1;
  2. Client item definition (`assets/sector0/items/<id>.json`), model (`assets/sector0/models/item/<id>.json`), pixel-art icon texture (`assets/sector0/textures/item/<id>.png`, or 3D item model), and `item.sector0.<id>` translations in both `en_us.json` and `ru_ru.json`;
  3. Coverage verified by `CreativeInventoryParityTest.java` and `VehicleHologramAndHudTest.java`.

## Rust ↔ Java Lockstep Parity
Keep these pairs strictly synchronized whenever changed:
- **Wire codec (`sector0:v1`):** `crates/sector0_protocol/src/{messages,codec}.rs` ↔ `client/.../protocol/{Sector0Messages,Sector0Codec}.java` (big-endian, finite-float guards, explicit length caps).
- **Destructible deco bitmask (`u64`, max 64 bits):** `crates/sector0_data/src/geo.rs` (`collect_destructible_deco_cubes`) ↔ `client/.../model/GeoModelLoader.java`.
- **Detached turret physics:** `crates/sector0_vehicle_physics/src/detached_turret.rs` ↔ `client/.../state/DetachedTurretSim.java` (including obstacle OBB support & wake checks).
- **War Thunder penetration preview:** `crates/sector0_ballistics/src/damage.rs` ↔ `client/.../hud/ArmorPenetrationPreview.java`.

## Client Rendering, Shaders & VFX Invariants
- **Sector-0 Shaders (`MC 26.4-snapshot-7`):** Presets `OFF / LOW / MEDIUM / HIGH` via `F8` or `Video Settings -> Sector-0 Shaders...` (`Sector0ShaderConfig`, `Sector0ShaderBridge`, `PostPassMixin`, `cinema_{low,medium,high}.json`, `concussion.json`). Custom `Sector0ShaderData` UBO is `57 * vec4` (`912` bytes `std140`). Always yield cleanly to FLIR/NVG and external Iris/Oculus shaderpacks.
- **No floating decals or debris:** Armor hit decals must project onto real non-deco `.geo.json` faces (`projectDecalOntoVisualFace`, skipping `decoBit >= 0`). Ground decals (`BloodDecal`, `TrackMark`) and resting 3D `DirtClod`/gib cubes must re-check live voxel support so nothing floats over craters.

## Testing, QA & Git Workflow
- Follow TDD: write failing tests first, implement minimally, verify before claiming completion.
- Before every push run:
  - Rust (`nightly-2026-09-02`): `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo build --bin sector0_server`.
  - Java client: `cd client; .\gradlew.bat test jar --rerun-tasks --no-daemon`.
- **Live GPU QA:** Use `sector0-qa` MCP (`Player375` has OP level 4; retry `qa_connect` once on transient first-join packet-125; always inspect screenshots via `read_file` and call `qa_stop_client` + `qa_stop_server` when done). Never launch the user's playable desktop client via shell — run `target\debug\sector0_server.exe` (`MCRS_WORLD_PRESET=flat`, `MCRS_LAN_ANNOUNCE=false`) and let the user launch `.\gradlew.bat runClient`.
- **Git & parallel sessions:** Work on feature branches and integrate to `HRM6996/Sector-0` `main` via PR after review and passing checks. Always check `git status --short` and stage only your task's files (never blind `git add -A`) when parallel sessions have uncommitted WIP assets/docs.
