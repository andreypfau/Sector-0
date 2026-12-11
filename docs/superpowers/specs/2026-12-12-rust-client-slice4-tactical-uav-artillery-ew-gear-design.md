# Sector-0 Native Rust Client — Slice 4 Design Spec
**Scope:** UAVs & tactical screens, artillery tactical map & fire control, radio/EW, Sector-0 tactical gear/inventory/mag-packing UI, Slice 4 audio & secondary physics — layered cleanly on `PfauLabs/mcrs` (`rev = 0a84dab`, **zero fork**).

## Technical Decisions
1. **Unified Native `wgpu` 2D Renderer (`HudBatch`):** All Slice 4 HUDs and tactical overlays (UAV FPV/Mavic/Puma/Lancet HUD, UAV Mission Tablet, Artillery Tactical Map with decoded satellite terrain tiles, Radio & EW RF Spectrum Analyzer, Plate Carrier, Backpack, Mag Packing, Diegetic Weapon Customize) render via our existing single-pass `wgpu` 2D batcher (`tactical/hud_draw.rs` -> `render/hud_2d.rs`). Keeps frame cost negligible and guarantees zero Bevy UI layout churn.
2. **3D World UAV / Launcher / EW Rendering via `geo_gbuffer.rs`:** Live drones (`assets/uav/*`), launchers, and EW jammers (`assets/equipment/ew_jammer_dome`) reuse `Sector0GeoGBufferPlugin`'s GPU mesh cache, G-buffer, shadow cascade, and `OFF` forward paths — giving real shadows, PBR lighting, and FLIR thermal signatures with ~50 lines of code.
3. **Satellite Tile Decoding with `flate2`:** `MapTileChunkMsg` (`64×64×9 B` zlib-compressed surface elevation/RGB/flags) is decoded natively with `flate2::read::ZlibDecoder` and rendered as a crisp pixelated satellite grid inside the Artillery Tactical Map (strict anti-radar: only `TacticalMapSnapshot` blips and `LaserSpotBlip` markers are overlaid).
4. **Radio Transport & Voice:** Full C2S/S2C protocol control (`RadioDeviceControl`, `RadioPttState`, `EwJammerConfig`, `EwJammerMountAction`, `RadioUdpAuthRequest`), live spectrum/jamming curtain UI, and `sector0_radio::udp_wire` UDP keepalive/RX framing. Real hardware microphone capture (`cpal`) is deferred out of Slice 4 to avoid OS audio-capture dependencies in the spike; PTT state, radio clicks, and static loops play via `kira`.
5. **Secondary Physics & Speed-of-Sound Acoustics:** Client-side `ShellCasingPool` (256 cap, voxel floor bounce + clang/bounce SFX), `DelayedAcousticQueue` (`c = 343 m/s`, `>= 8 m` delayed up to `3.0 s`), `BlastWaveEvent` Hopkinson-Cranz concussion (`Sector0RenderConfig.concussion_strength` + tinnitus + UAV auto-detach `>= 0.45`), incoming shell whistle / supersonic crack detection, and fuel-fire / corpse-blood VFX hooks.
6. **Camera & Input Priority Order:** `UavLiveFeed` / `ArtilleryStrategicCamera` > `SeatedVehicle` > `OnFootInfantry`. Opening any tactical modal (`P`, `M`, `F6`, `F7`, `G`, `B`) cleanly unlocks/isolates weapon firing and movement without leaking into `mcrs` `CameraMode` or `Selected`.

## Module Layout (`crates/sector0_client/src/`)
- `protocol_bridge.rs`: Store & dispatch all Slice 4 S2C messages (`Uav*`, `FpvLinkTelemetry`, `FuelFirePatchSync`, `FiberFilamentSync`, `IndirectSolution`, `TacticalMapSnapshot`, `MapTileChunk`, `ProjectileUpdateBatch`, `BackblastEvent`, `SpotFeedback`, `Radio*`, `EwJammerRadioSync`, `PlayerGearSync`, `BackpackContentsSync`, `MagPackSessionSync`, `BlastWaveEvent`, `CorpseRagdoll`, `ArmorImpactEvent`).
- `tactical/mod.rs`: `Sector0TacticalPlugin` registering all Slice 4 resources & ordered systems.
- `tactical/uav.rs`: UAV live camera feed (FPV/Mavic/Puma/Lancet/Shahed), 20 Hz flight/gimbal input, UAV signal noise & FLIR bridge, UAV mission tablet controls.
- `tactical/artillery.rs`: Artillery tactical map (`M`), zlib `64×64` satellite tile cache, strategic camera override, `IndirectAimRequest` / `IndirectFireOrder` / `DeployToggle` / `SpotTargetRequest`.
- `tactical/radio_ew.rs`: Handheld/vehicle radio & EW jammer controls, frequency tuning (`30–108 MHz`), PTT (`LAlt`), EW toggle (`;`), `sector0_radio` UDP keepalive helper.
- `tactical/gear_ui.rs`: Plate Carrier (`G`), Backpack (`B`), Diegetic Weapon Customize (`C`), and Mag Packing UI state & C2S actions.
- `tactical/physics.rs`: `ShellCasingPool`, `DelayedAcousticQueue` (`343 m/s`), `BlastWaveScheduler` concussion, supersonic crack / shell whistle detector, fuel-fire VFX.
- `tactical/hud_draw.rs`: Native `wgpu` 2D rendering builders for all Slice 4 HUDs and tactical screens.
- `render/geo_gbuffer.rs`: Draw live UAVs, launchers, and EW jammers alongside vehicles.
- `render/hud_2d.rs`: Expose `HudBatch` to `tactical/hud_draw.rs` and render active Slice 4 overlays.
- `audio.rs`: Full Slice 4 `.ogg` routing (`uav/`, `artillery/`, `mlrs/`, `ew/`, `radio/`, `gear/`, `ballistics/`, `ui/`, `audio/tinnitus_mild.ogg`) + continuous UAV propulsion loop + delayed queue draining.
- `qa_bridge.rs`: Slice 4 state telemetry & QA preview commands for automated Vulkan GPU verification.
