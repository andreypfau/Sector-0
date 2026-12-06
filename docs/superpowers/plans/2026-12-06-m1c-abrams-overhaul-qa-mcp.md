# Milestone 1C: Abrams Physics/Collision Overhaul, War Thunder HUD/VFX/Audio & Local QA MCP Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or parallel domain subagents with strict file ownership. Every task ends with passing automated tests and clean commits on branch `feat/m1c-abrams-overhaul-qa`.

**Goal:** Eliminate every live-playtest defect on the M1A2 SEPv3 Abrams (weightless driving, stone-bump hopping/clipping, detached turret clipping, movement/turret stutter, visible seated player, camera clipping into turret, backward-piercing tracers, cube shell casings, vanilla block mining in tank, 12m non-LOS boarding, bulky SVG HUD) AND ship a local multi-client GPU-screenshot QA MCP server + ElevenLabs military tank audio engine, verified by parallel automated + adversarial "chaotic player" visual tests.

**Architecture:** Two-phase execution with strict non-overlapping file ownership across parallel subagents:
- **Wave 1 (Parallel):** (A) Local QA MCP server (`tools/qa-mcp/server.mjs`) + dev-gated Fabric loopback HTTP/GPU-screenshot bridge (`client/.../qa/*`), (B) Rust physics/collision/server sync/anti-mining/protocol extension (`crates/*`, `assets/vehicles/m1a2_sepv3_abrams/m1a2_sepv3_abrams.sector0.json`), and (E) ElevenLabs v3 military SFX generation + `ffmpeg` `.ogg` bundling (`client/src/main/resources/assets/sector0/sounds/*`).
- **Wave 2 (Parallel Java):** (C1) Smooth nanoTime jitter-buffer interpolation, player hiding, OBB-safe camera & boresight optics, solid walking-vs-tank collision, `F` LOS boarding, vanilla mine/use/F5/HUD suppression; (C2) Minimalist War Thunder HUD, live 3D-projected rotating tank hologram from `GeoModel`+modules, segmented War Thunder aiming ring + lagging barrel reticle with radial reload arc & muzzle occlusion clip, animated X-Ray hitcam, high-contrast FLIR; (C3) Forward-only dual-layer tracers, detailed octagonal 3D shell casings/120mm stubs (parented to `turret_shell`), barrel recoil animation, 3D additive muzzle blast + ground shockwave dust ring, gradient hot barrel, procedural smoke billboards, `TrackRut` emission, and `Sector0AudioEngine`.
- **Wave 3 (Parallel Live QA):** Launch 2–3 isolated GPU MC 26.4 clients against live `sector0_server.exe`: (QA-1) Standard physics/visual/HUD verification with screenshot inspection, (QA-2) Adversarial "chaotic player" edge-case breaker (point-blank turret/wall camera jamming, jumping on barrel/hull, mining/spamming `F`/seat-switching/GUI-opening, 2-client collisions & turret toss next to walls), then fix every discovered defect and re-verify.

**Tech Stack:** Rust nightly (`PfauLabs/mcrs` zero-fork), Java 25 / Fabric Loom 1.19.7 / Minecraft `26.4-snapshot-7`, Node.js 22 (zero-dep stdio MCP server), ElevenLabs SFX v3 + `ffmpeg` Vorbis `.ogg`.

## Global Constraints
- **Zero fork of `PfauLabs/mcrs`**: all server changes live in `crates/sector0_*` using public `mcrs` ECS hooks.
- **Zero new external Java or Node dependencies**: `QaBridgeServer` uses JDK 25 `com.sun.net.httpserver.HttpServer` + bundled `Gson`; `tools/qa-mcp/server.mjs` uses Node 22 built-ins only.
- **No `unwrap()`/`expect()`/`panic!()` in non-test Rust** (`#![cfg_attr(not(test), deny(...))]`).
- **MC `26.4-snapshot-7` reverse-Z rendering**: custom depth-tested pipelines must use `CompareOp.GREATER_THAN_OR_EQUAL` (`Sector0WorldRenderer.buildAdditiveNoDepthPipeline` convention).
- **Exact protocol parity (`sector0:v1`)**: new `ServerMessage::SeatOccupancy` uses wire discriminant `0x0C` on both Rust (`crates/sector0_protocol`) and Java (`Sector0Codec.java`).
- **Strict dev-gating for QA bridge**: `QaBridgeServer` binds strictly to `127.0.0.1` ONLY when `-Dsector0.qa.port=<port>` is set AND (`isDevelopmentEnvironment()` || `-Dsector0.qa.allowProd=true`).
- **Keybind convention**: `enterExit` = `KEY_F`, `fireExtinguisher` = `KEY_6`, `freeLook` = `KEY_LEFT_ALT`, `opticsToggle` = `KEY_LEFT_SHIFT`, `smokeDeploy` = `KEY_G`, `lrfPing` = `KEY_R`, `zoomCycle` = `KEY_Z`, `sensorToggle` = `KEY_T` (FLIR) / `KEY_N` (NVG) or existing toggle preserved cleanly.

## Shared Cross-Track Interfaces (Locked Contracts)

### Protocol Extension (`sector0:v1`, discriminant `0x0C`)
- Rust (`crates/sector0_protocol/src/messages.rs`):
  - `pub struct SeatOccupantEntry { pub seat_id: String, pub player_entity_id: u32 }`
  - `pub struct SeatOccupancyMsg { pub vehicle_id: u32, pub occupants: Vec<SeatOccupantEntry> }`
  - `ServerMessage::SeatOccupancy(SeatOccupancyMsg)` -> discriminant `0x0C`: `u32 vehicle_id`, `u16 count (<= 16)`, per entry: `str seat_id`, `u32 player_entity_id`.
- Java (`Sector0Messages.java`, `Sector0Codec.java`):
  - `public record SeatOccupantEntry(String seatId, int playerEntityId)`
  - `public record SeatOccupancy(int vehicleId, List<SeatOccupantEntry> occupants) implements ServerMessage`
  - Decodes `0x0C`, updates `ClientWorldState`: tracks `Map<Integer, Set<Integer>> seatedPlayerEntityIdsByVehicle` and reconciles `localSeat` authoritatively for `localPlayerEntityId`!

### Audio Resource Keys (`client/src/main/resources/assets/sector0/sounds.json`)
All 16 mono 44.1 kHz `.ogg` files under `assets/sector0/sounds/abrams/`:
`cannon_120mm_ext`, `cannon_120mm_int`, `turbine_idle`, `turbine_high`, `tracks_roll`, `turret_traverse`, `reload_lock`, `mg_coax`, `mg_crows`, `impact_pen`, `impact_ricochet`, `impact_nonpen`, `smoke_launch`, `blowout_fire`, `hatch_clank`, `lrf_ping`.

## Review Focus
1. **Multi-client broadcast safety (`mcrs` `OwnEntityState` constraint)**: `broadcast_sector0` MUST fan out `SinglePlayer` packets per spawned `Owner` (`With<Player>`) rather than passing `OwnEntityState` to `PlayerSet`/`AllInDim` (which bails on `>= 2` recipients in `mcrs`) and MUST never emit Play packets to `Place::Joining` sessions before `ClientboundLogin`.
2. **1-block stone step & pitched nose stability**: Driving onto staggered 1-block stone bumps at 5–50 km/h with pitched hull must climb smoothly with bounded wheel forces (`<= 2.2 * weight / N`), zero airborne hopping, zero track/hull burial, and zero false `apply_vehicle_ram` zero-velocity stops.
3. **1st-person & 3rd-person camera zero-clipping under adversarial rotation**: Sweeping camera 360° / ±89° pitch in 3rd-person (including beside walls/bumps/F5) and 1st-person gunner/CITV/RCWS optics must never intersect interior turret armor cubes or clip inside the hull.
4. **Forward-only tracers & 120mm casing ejection at all gun elevations**: At `pitch = -10°` and `+20°`, frame 0..N tracers must have zero vertices behind `origin`, short-range impacts (< 84m) still render a visible forward streak, and 120mm spent stubs must eject cleanly from `turret_shell` hatch (not `barrel`).
5. **Authoritative anti-mining, LOS boarding & multi-client cleanup**: Seated players cannot mine/place blocks on client or server (zero `mcrs` fork); boarding fails beyond `3.5m` OBB reach, facing away, or behind walls; QA MCP server reaps all child `java.exe`/`sector0_server.exe` processes on exit.

---

### Task 1 (Wave 1A): Local QA MCP Server & Dev-Gated Client GPU-Screenshot Harness
**Files:**
- Create: `tools/qa-mcp/server.mjs`, `tools/qa-mcp/test-protocol.mjs`
- Create: `client/src/main/java/com/sector0/client/qa/QaBridgeServer.java`, `QaControlState.java`, `QaTelemetryCollector.java`
- Modify: `client/src/main/java/com/sector0/client/Sector0ClientMod.java`, `mixin/GameRendererMixin.java`, `mixin/KeyboardInputMixin.java`, `input/Sector0Keybinds.java`, `hud/Sector0HudRenderer.java`
- Modify: `C:/Users/cosag/.gemini/config/mcp_config.json` (register `sector0-qa` stdio MCP server)
- Test: `client/src/test/java/com/sector0/client/qa/QaControlStateTest.java`, `node tools/qa-mcp/test-protocol.mjs`

### Task 2 (Wave 1B): Abrams Rust Physics, Full OBB Collisions, Server Sync, Anti-Mining & Spec Fixes
**Files:**
- Modify: `crates/sector0_protocol/src/messages.rs`, `codec.rs` (add `SeatOccupancy` `0x0C` + round-trip tests)
- Modify: `crates/sector0_vehicle_physics/src/chassis.rs`, `suspension.rs`, `turret.rs`, `detached_turret.rs`
- Modify: `crates/sector0_server/src/net_bridge.rs`, `vehicle_plugin.rs`, `ballistics_plugin.rs`, `proving_ground.rs`, `commands.rs`
- Modify: `assets/vehicles/m1a2_sepv3_abrams/m1a2_sepv3_abrams.sector0.json`
- Modify: `crates/sector0_data/tests/abrams_pack.rs` (update optic/heat/track assertions cleanly)
- Test: `cargo fmt --check`, `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`

### Task 3 (Wave 1E): ElevenLabs Tank SFX Pack Generation & Ogg Conversion
**Files:**
- Create: `client/src/main/resources/assets/sector0/sounds/abrams/*.ogg` (16 clips from ElevenLabs v3 via `ffmpeg`)
- Create: `client/src/main/resources/assets/sector0/sounds.json`

### Task 4 (Wave 2C1): Client Smooth Interpolation, Player Hiding, OBB-Safe Camera, Controls & Walking Collision
**Files:**
- Modify: `client/src/main/java/com/sector0/client/protocol/Sector0Messages.java`, `Sector0Codec.java` (`SeatOccupancy` `0x0C`)
- Modify: `client/src/main/java/com/sector0/client/state/ClientWorldState.java`, `VehicleClientEntity.java`, `DetachedTurretSim.java`
- Modify: `client/src/main/java/com/sector0/client/render/InterpolationMath.java`
- Create: `client/src/main/java/com/sector0/client/mixin/EntityRenderDispatcherMixin.java`, `MinecraftMixin.java`, `HudMixin.java`, `EntityCollisionMixin.java`
- Modify: `client/src/main/java/com/sector0/client/mixin/CameraMixin.java`, `MouseHandlerMixin.java`, `resources/sector0.mixins.json`
- Modify: `client/src/main/java/com/sector0/client/input/Sector0Keybinds.java`, `VehicleInputController.java`, `OpticsState.java`
- Test: update & add JUnit 5 tests in `client/src/test/java/com/sector0/client/`

### Task 5 (Wave 2C2): Minimalist War Thunder HUD, Live 3D Tank Hologram, Aiming Circles, Animated Hitcam & FLIR
**Files:**
- Create: `client/src/main/java/com/sector0/client/hud/VehicleHologramRenderer.java`
- Modify: `client/src/main/java/com/sector0/client/hud/Sector0HudRenderer.java`, `XRayProjection.java`
- Modify: `client/src/main/resources/assets/sector0/post_effect/flir.json`
- Test: JUnit 5 tests for hologram projection, segmented reticle math, compass/optics non-overlap, animated hitcam timeline

### Task 6 (Wave 2C3): Custom Vivid VFX, 3D Octagonal Shell Casings, Forward-Only Tracers, Recoil & ElevenLabs Audio Engine
**Files:**
- Create: `client/src/main/java/com/sector0/client/vfx/MuzzleBlastPool.java`
- Create: `client/src/main/java/com/sector0/client/audio/Sector0AudioEngine.java`, `VehicleLoopSound.java`
- Modify: `client/src/main/java/com/sector0/client/model/VehicleRigSolver.java` (barrel recoil translation + `commander_sight` yaw)
- Modify: `client/src/main/java/com/sector0/client/render/Sector0WorldRenderer.java`, `HeadlightProjector.java`, `ThermalGlowColor.java`
- Modify: `client/src/main/java/com/sector0/client/vfx/Sector0VfxRenderer.java`, `ShellCasingPool.java`, `Sector0ParticleEmitter.java`, `DecalTextureAtlas.java`
- Modify: `client/src/main/java/com/sector0/client/Sector0ClientMod.java` (wire `Sector0AudioEngine`)
- Test: JUnit 5 tests for forward-only tracer clamping, 3D casing geometry, muzzle blast lifecycle, recoil curve, audio state selection

### Task 7 (Wave 3): Parallel Live Multi-Client QA & Chaotic Immersion-Breaker Verification
- Rebuild `sector0_server.exe` and `client` classes/jar; verify all Rust + Java tests pass.
- Dispatch **2 parallel QA subagents** running isolated headless GPU Minecraft clients via `tools/qa-mcp` HTTP/CLI bridge + inspecting real PNG screenshots via `read_file`:
  - **QA-1 (Standard Tank & Visuals Suite)**: driving weight/nose-dive, stone bumps/ramps zero-clipping, 120mm recoil/tracer/casing/muzzle-blast, 1st-person optics/FLIR/smoke, HUD & 3D rotating hologram, X-Ray hitcam & 3D detached turret.
  - **QA-2 (Chaotic / Adversarial Player Suite)**: point-blank turret/mantlet/wall camera jamming, F5 spam, walking onto hull/barrel, mining/placing inside tank, `F` boarding from afar/behind walls/at 60 km/h, seat switching mid-reload, GUI open while holding W+LMB, 2-client avatar hiding & tank-vs-tank/player collision & wall-adjacent dismount & turret toss next to stone wall.
- Fix any defect discovered, re-capture proving screenshots, run full test/clippy/Gradle build verification, merge to `main`, push to GitHub, and restart live `sector0_server.exe`.
