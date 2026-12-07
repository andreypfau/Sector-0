# Radio Comms, Interception, Cab Radios & Dual-Mode EW Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build Sector-0's unified RF radio system: server-streamed `88.0 MHz` station, handheld 3D interactive `tactical_radio` with `Left Alt` UDP VoIP, `bm21_grad`/`m142_himars` cab interception radios with smooth expanding pseudo-3D UI, and dual-mode (`UAV`/`RF`) vehicle-mountable destructible `ew_jammer_dome` with realistic OpenAL radio DSP.

**Architecture:** Pure simulation (`propagation`, `jamming`, `adpcm`, `udp_wire`, `station`) lives in a new zero-Bevy Rust crate `crates/sector0_radio`. `crates/sector0_server` wires `mcrs_minecraft_vanilla_inventory` hotbar items, `ew_jammer_plugin.rs`, `radio_plugin.rs`, and a Tokio UDP audio relay (`25565/udp`, `symphonia` decoder for `radio_stations/88.0/`). The thin Fabric Java 25 client renders 3D equipment, cab radio panels, LWJGL OpenAL live DSP + mic capture, pseudo-3D backlit hardware screens, and a dedicated RenderPearl `PictureInPictureRenderer` for the interactive 3D walkie-talkie.

**Tech Stack:** Rust (`nightly-2026-09-02`, Bevy ECS 0.20.1, Tokio 1.48, `symphonia`, `mcrs` rev `0a84dab7ddbb3b2763d9673f8f84b671002da808`), Java 25 / Fabric (`MC 26.4-snapshot-7`, RenderPearl `GuiGraphicsExtractor` + `PictureInPictureRenderer`, LWJGL OpenAL, `javax.sound.sampled`), Blockbench MCP (`geckolib_model` Bedrock `1.12.0`).

**Spec:** [2026-12-07-radio-comms-interception-ew-spec.md](../specs/2026-12-07-radio-comms-interception-ew-spec.md)

## Global Constraints

- **Pure crate isolation:** `crates/sector0_radio`, `crates/sector0_data`, and `crates/sector0_protocol` MUST NOT depend on `bevy`, `tokio`, or `mcrs_*`.
- **No panics in library/server crates:** `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic))]`; finite-float guards and explicit length caps everywhere.
- **No `mcrs` fork:** Use pinned `PfauLabs/mcrs` crates only (`mcrs_minecraft_engine_item`, `mcrs_minecraft_item_stack`, `mcrs_minecraft_item_component`, `mcrs_minecraft_vanilla_inventory`).
- **Coordinates & pixel-art style:** `16 u = 1 m`, forward `-Z`, right `+X`, up `+Y`, `1 px/u`, `FilterMode.NEAREST`, `alpha = 255`, zero Z-fighting, minimal UI text.
- **Lockstep protocol parity:** `crates/sector0_protocol` ↔ `client/.../protocol/{Sector0Messages,Sector0Codec}.java` (C→S `0x15..0x19`, S→C `0x21..0x25`) and `crates/sector0_radio/{adpcm,udp_wire}.rs` ↔ `client/.../radio/{ImaAdpcmCodec,RadioUdpClient}.java`.
- **Anti-cheat anonymity:** Never transmit speaker entity IDs, nicks, or world coordinates over `0x23` or UDP (`stream_id` is an opaque per-session random token; `peaks` is always empty for `device_kind = 0`).
- **Parallel-agent workspace safety:** Create Task 1 (`assets/equipment/tactical_radio/`) as brand-new files only; execute Tasks 2–10 in a dedicated `git worktree` (`feat/radio-comms-ew-interception`, via `superpowers:using-git-worktrees`) branched after the parallel agent's `ew_jammer_dome` commit lands, never modifying dirty files in `F:\mine_wars\Sector-0`.

## Review Focus

1. **Missing/unavailable client microphone or headless QA audio backend:** `MicrophoneCapture` fails to open `TargetDataLine` → must degrade silently without crashing; station `88.0`, voice RX, `/s0 radio test_tx`, and all 3 UIs continue normally (pinned in Task 7).
2. **Empty, single-track, or corrupt audio files in `radio_stations/88.0/`:** 0-byte or malformed `.mp3`/`.ogg` must be skipped with warning and zero panic; `N == 1` loops cleanly; `N >= 2` never repeats back-to-back; `N == 0` falls back to the neutral `BeaconGenerator` (pinned in Tasks 3 & 6).
3. **Hostile/lossy UDP traffic (`step_index > 88`, bad `session_token`, truncated frames, `> 35 pkt/s`, sequence gaps):** Server and client drop invalid frames without panic; client jitter buffer fills dropped frames with short static PLC rather than stalling OpenAL (pinned in Tasks 3, 6 & 7).
4. **Mid-interaction state teardown (vehicle KO/despawn, seat exit, player death/disconnect):** Open `VehicleRadioScreen` auto-closes on seat exit/KO; mounted `ew_jammer_dome` switches to `240 s` backup battery on engine disabled and despawns cleanly on vehicle despawn; dead/disconnected players stop PTT and release UDP sessions immediately (pinned in Tasks 5, 6 & 8).
5. **Non-finite / out-of-range inputs (`NaN` volume, `freq_khz` outside `30_000..=108_000`, invalid `cab_radio` JSON):** Rejected with typed `ProtocolError` / `DataError` before touching simulation or OpenAL (pinned in Tasks 2 & 4).

---

### Task 1: 3D Asset `tactical_radio` & Station Playlist Scaffold

**Files:**
- Create: `assets/equipment/tactical_radio/tactical_radio.bbmodel`
- Create: `assets/equipment/tactical_radio/tactical_radio.geo.json`
- Create: `assets/equipment/tactical_radio/tactical_radio.png`
- Create: `assets/equipment/tactical_radio/tactical_radio.animation.json`
- Create: `radio_stations/88.0/README.txt`
- Modify: `.gitignore` (ignore `radio_stations/**/*.mp3`, `*.ogg`, `*.wav`, `*.flac`)
- Test: `client/src/test/java/com/sector0/client/model/GeoAndTrackSolverTest.java`

**Interfaces:**
- Consumes: `GeoModelLoader.parse(...)` (existing)
- Produces: `geometry.tactical_radio` with exact bones `root`, `body`, `antenna`, `screen_glass`, `led_status`, `knob_freq`, `knob_vol`, `btn_power_side`, `btn_ptt_side`, `btn_step_minus`, `btn_step_plus`, `btn_scan`, `btn_squelch` (`105–130` cubes, `256×256` RGBA, `1 px/u`, Bedrock `1.12.0`).

- [ ] **Step 1: Write failing asset validation test**
  Add `tacticalRadioModelHasAllInteractiveBones()` to `client/src/test/java/com/sector0/client/model/GeoAndTrackSolverTest.java` asserting `../assets/equipment/tactical_radio/tactical_radio.geo.json` parses via `GeoModelLoader`, contains all 13 required bone names (`root` + 12 interactive/structural bones), and has `>= 90` cubes with finite bounds.
- [ ] **Step 2: Run test to verify failure**
  Run: `cd client; .\gradlew.bat test --tests "com.sector0.client.model.GeoAndTrackSolverTest.tacticalRadioModelHasAllInteractiveBones" --no-daemon`
  Expected: FAIL (file missing).
- [ ] **Step 3: Model, texture, and export `tactical_radio` via Blockbench MCP**
  Follow `blockbench-mcp-modeling` skill: build rugged military handheld transceiver (`body` `2.4×5.2×1.5 u` + spring `antenna` `+6.2 u`, recessed `screen_glass`, emissive top `led_status`, 24-knurl top `knob_freq` & `knob_vol`, right-side `btn_power_side`, left-side `btn_ptt_side`, front `btn_step_minus/plus`, `btn_scan`, `btn_squelch`), paint `256×256` pixel-art per-face UV texture, author `idle_sway`/`ptt_press`/`power_toggle` animations, validate `inspect_model(problems_only) == 0`, `boxUv == 0`, `alphaHoles == 0`, and inspect 4-angle screenshots via `read_file`. Create `radio_stations/88.0/README.txt` and add audio extensions under `radio_stations/` to `.gitignore`.
- [ ] **Step 4: Run test to verify pass**
  Run: `cd client; .\gradlew.bat test --tests "com.sector0.client.model.GeoAndTrackSolverTest.tacticalRadioModelHasAllInteractiveBones" --no-daemon`
  Expected: PASS.
- [ ] **Step 5: Commit (in isolated branch when ready)**
  Stage `assets/equipment/tactical_radio/*`, `radio_stations/88.0/README.txt`, `.gitignore`, and test; commit `feat(assets): add interactive 3D tactical_radio model and station_88 directory`.

---

### Task 2: Cab Radio Panels (`bm21_grad` & `m142_himars`) + Data-Driven `CabRadioSpec`

**Files:**
- Modify: `crates/sector0_data/src/vehicle.rs` (add `CabRadioStyle`, `CabRadioDef`, optional `cab_radio: Option<CabRadioDef>` on `VehicleSpec`)
- Modify: `crates/sector0_data/src/validate.rs` (validate `cab_radio`: finite vectors, positive `half_extents_u`, existing `parent_bone` and `panel_bone`)
- Modify: `client/src/main/java/com/sector0/client/model/VehicleSpec.java` & `VehicleSpecLoader.java` (mirror `CabRadioStyle` & `CabRadioDef`)
- Modify: `client/build.gradle:33-42` (copy `../assets/equipment` into `assets/sector0/equipment`, excluding `**/*.bbmodel`)
- Modify: `assets/vehicles/bm21_grad/{bm21_grad.bbmodel,bm21_grad.geo.json,bm21_grad.png,bm21_grad.sector0.json}`
- Modify: `assets/vehicles/m142_himars/{m142_himars.bbmodel,m142_himars.geo.json,m142_himars.png,m142_himars.sector0.json}`
- Test: `crates/sector0_data/tests/vehicle_roster.rs` & `client/src/test/java/com/sector0/client/model/GeoAndTrackSolverTest.java`

**Interfaces:**
- Consumes: `VehicleSpec`, `GeoModel` (existing)
- Produces:
  - Rust `sector0_data::vehicle::{CabRadioStyle, CabRadioDef}` (`CabRadioStyle::{RuAnalogAmber, UsaTacticalGreen}`) and `VehicleSpec::cab_radio: Option<CabRadioDef>`
  - Java `VehicleSpec.CabRadioStyle`, `VehicleSpec.CabRadioDef`, `VehicleSpec.cabRadio()`
  - Bones `radio_panel`, `radio_knob_vol`, `radio_knob_tune`, `radio_led` parented under `cab` in `bm21_grad` (`center_u: [0.0, 30.5, -25.0]`) and `m142_himars` (`center_u: [-7.2, 30.8, -47.1]`).

- [ ] **Step 1: Write failing Rust & Java tests (including Review Focus #5 invalid JSON)**
  In `crates/sector0_data/tests/vehicle_roster.rs`: add `mlrs_vehicles_define_valid_cab_radio_panels()` asserting `bm21_grad` (`RuAnalogAmber`) and `m142_himars` (`UsaTacticalGreen`) load `cab_radio` and match bones in `.geo.json`, plus `rejects_invalid_cab_radio_spec()` asserting `NaN` `center_u`, zero `half_extents_u`, or nonexistent `panel_bone` returns `Err(DataError)`. Mirror parse test in Java `GeoAndTrackSolverTest`.
- [ ] **Step 2: Run tests to verify failure**
  Run: `cargo test -p sector0_data --test vehicle_roster`
  Expected: FAIL (`cab_radio` field missing).
- [ ] **Step 3: Implement `CabRadioDef` in Rust & Java, add cab radio bones via Blockbench MCP, and wire `assets/equipment` in `build.gradle`**
  Add `CabRadioDef`/`CabRadioStyle` with `#[serde(default)]` so tanks without radios remain valid; add `radio_panel`, `radio_knob_vol`, `radio_knob_tune`, `radio_led` inside `bm21_grad` and `m142_himars` cabs at exact spec coordinates without clipping `steering_wheel` or center FBCB2 block; inspect cab screenshots via Blockbench MCP.
- [ ] **Step 4: Run tests to verify pass**
  Run: `cargo test -p sector0_data` and `cd client; .\gradlew.bat test --tests "com.sector0.client.model.GeoAndTrackSolverTest" --no-daemon`
  Expected: PASS.
- [ ] **Step 5: Commit**
  Commit `feat(data,vehicles): add cab_radio spec and 3D dashboard radio panels to BM-21 Grad and HIMARS`.

---

### Task 3: Pure Rust Crate `crates/sector0_radio` (RF Propagation, Jamming, ADPCM, UDP Wire & Station Shuffler)

**Files:**
- Modify: `Cargo.toml` (add `"crates/sector0_radio"` to workspace members & `[workspace.dependencies]`)
- Create: `crates/sector0_radio/Cargo.toml` (deps: `glam`, `thiserror` only — NO `bevy`/`tokio`/`mcrs`)
- Create: `crates/sector0_radio/src/lib.rs`
- Create: `crates/sector0_radio/src/propagation.rs`
- Create: `crates/sector0_radio/src/jamming.rs`
- Create: `crates/sector0_radio/src/adpcm.rs`
- Create: `crates/sector0_radio/src/udp_wire.rs`
- Create: `crates/sector0_radio/src/station.rs`
- Test: `crates/sector0_radio/tests/radio_simulation.rs`

**Interfaces:**
- Consumes: `glam::DVec3`
- Produces:
  - Constants: `FREQ_MIN_KHZ = 30_000`, `FREQ_MAX_KHZ = 108_000`, `FREQ_STEP_KHZ = 100`, `FREQ_FINE_STEP_KHZ = 50`, `STATION_88_KHZ = 88_000`, `AUDIO_SAMPLE_RATE_HZ = 16_000`, `AUDIO_FRAME_SAMPLES = 640`, `ADPCM_FRAME_BYTES = 320`, `UDP_AUDIO_HEADER_BYTES = 36`, `MAX_UDP_AUDIO_PACKET = 384`.
  - `ReceiverKind { OwnHandheld = 0, VehicleCab = 1, PeerHandheld = 2 }`, `EwJamMode { UavOnly = 0, RadioNarrow = 1, RadioWide = 2 }`, `PlacementMode { Carried = 0, GroundDeployed = 1, VehicleMounted = 2 }`.
  - `propagation::detune_response(rx_khz: u32, tx_khz: u32) -> (f32, f32)` returning `(detune_01, tune_gain)`.
  - `propagation::compute_voice_signal(tx_pos: DVec3, rx_pos: DVec3, rx_kind: ReceiverKind, enclosure_mult: f32, solid_voxels: u32) -> f32`.
  - `propagation::compute_station_signal(overhead_voxels: u32) -> f32`.
  - `jamming::JammerEmitter`, `jamming::compute_radio_jamming(rx_pos: DVec3, rx_freq_khz: u32, jammers: &[JammerEmitter], occ_fn: impl Fn(DVec3, DVec3) -> u32) -> f32` (honest friendly fire, `P_j = 12.0`, exponent `2.4`, zero taper at `2.2 * R_jam`).
  - `jamming::compute_link_quality(signal_s: f32, tune_gain: f32, j_total: f32) -> (f32, f32)` returning `(signal_q, jammer_01)`.
  - `jamming::compute_uav_jamming(uav_pos: DVec3, uav_team: u8, jammers: &[JammerEmitter], occ_fn: impl Fn(DVec3, DVec3) -> u32) -> f32` (uses `UavOnly` emitters with `0.35` friendly mult).
  - `adpcm::ImaAdpcmState`, `encode_frame_640(samples: &[i16; 640], state: &mut ImaAdpcmState) -> ([u8; 320], i16, u8)`, `decode_frame_640(payload: &[u8; 320], predictor: i16, step_index: u8) -> Result<[i16; 640], RadioError>`.
  - `udp_wire::UdpAudioPacket`, `encode_udp(pkt: &UdpAudioPacket) -> Result<Vec<u8>, RadioError>`, `decode_udp(bytes: &[u8]) -> Result<UdpAudioPacket, RadioError>` (exact 36-byte header + optional 320-byte ADPCM payload from Spec §5.2).
  - `station::NonRepeatingShuffler::new(track_count: usize, seed: u64)` with `next_index(&mut self) -> Option<usize>` and `station::BeaconGenerator::next_frame(&mut self) -> [i16; 640]`.

- [ ] **Step 1: Write failing simulation, ADPCM, UDP wire, and shuffler tests (pins Review Focus #2 & #3)**
  In `crates/sector0_radio/tests/radio_simulation.rs`:
  - `narrow_vehicle_jammer_drowns_station_88_at_280m_and_clears_at_620m`: asserts `d = 280.0` gives `jammer_01 >= 0.80` and `signal_q <= 0.12`; `d = 450.0` gives `0.15 <= signal_q <= 0.40`; `d = 620.0` gives `jammer_01 == 0.0`.
  - `radio_jamming_applies_equally_to_friendly_receivers`: verifies same `J_total` regardless of `team_id`, while `compute_uav_jamming` scales friendly UAV by `0.35`.
  - `terrain_occlusion_and_faraday_enclosure_attenuate_voice_link`: asserts `n_occ = 0` > `n_occ = 6` > `n_occ = 16`, `VehicleCab` `rx_gain = 1.55` beats `OwnHandheld` `1.0`, and enclosed `0.55` reduces signal.
  - `detune_curve_locks_within_40khz_and_drops_past_240khz`.
  - `adpcm_roundtrip_and_rejects_step_index_above_88`: verifies sine-wave SNR `> 20 dB`, golden test vector bytes (reused in Java Task 7!), and `step_index = 89` returns `Err`.
  - `udp_wire_roundtrip_and_rejects_bad_magic_truncated_and_oversized`.
  - `non_repeating_shuffler_never_repeats_over_10000_draws_and_handles_0_and_1_tracks`.
- [ ] **Step 2: Run tests to verify failure**
  Run: `cargo test -p sector0_radio`
  Expected: FAIL (crate/functions missing).
- [ ] **Step 3: Implement `crates/sector0_radio` modules**
  Implement exact spec formulas, IMA-ADPCM standard index/step tables, 36-byte big-endian UDP codec, Fisher–Yates shuffler with boundary guard, and 16 kHz neutral sine-pulse beacon generator. Zero `unwrap`/`expect`/`panic`.
- [ ] **Step 4: Run tests & clippy**
  Run: `cargo test -p sector0_radio; cargo clippy -p sector0_radio --all-targets -- -D warnings`
  Expected: PASS, zero warnings.
- [ ] **Step 5: Commit**
  Commit `feat(radio): add pure Rust sector0_radio crate (RF physics, EW jamming, ADPCM, UDP wire, shuffler)`.

---

### Task 4: Lockstep `sector0:v1` Protocol Extension (Rust ↔ Java)

**Files:**
- Modify: `crates/sector0_protocol/src/limits.rs` & `client/src/main/java/com/sector0/client/protocol/Sector0Limits.java`
- Modify: `crates/sector0_protocol/src/messages.rs` & `client/src/main/java/com/sector0/client/protocol/Sector0Messages.java`
- Modify: `crates/sector0_protocol/src/codec.rs` & `client/src/main/java/com/sector0/client/protocol/Sector0Codec.java`
- Modify: `client/src/main/java/com/sector0/client/protocol/Sector0Flags.java` (`EXT_FLAG_EW_JAMMER_MOUNTED = 1 << 10`)
- Test: `crates/sector0_protocol/tests/wire_roundtrip.rs` & `client/src/test/java/com/sector0/client/protocol/Sector0CodecTest.java`

**Interfaces:**
- Consumes: `sector0_protocol` codec primitives (existing)
- Produces:
  - Limits: `MAX_SPECTRUM_PEAKS = 16`, `MAX_JAMMED_BANDS = 8`, `MAX_NEARBY_VEHICLE_RADIOS = 16`, `MAX_PEER_RADIO_VISUALS = 32`, `MAX_RADIO_JAMMERS = 32`.
  - C→S: `0x15 RadioDeviceControl`, `0x16 RadioPttState`, `0x17 EwJammerConfig`, `0x18 EwJammerMountAction`, `0x19 RadioUdpAuthRequest`.
  - S→C: `0x21 RadioUdpSession`, `0x22 RadioStateSync` (with `nearby_vehicle_radios` & `PeerRadioVisual`), `0x23 RadioSpectrumSnapshot`, `0x24 RadioScanResult`, `0x25 EwJammerRadioSync` (with `team_id`).
  - Flag: `EXT_FLAG_EW_JAMMER_MOUNTED = 1 << 10` on `VehicleStateMsg::ext_flags`.

- [ ] **Step 1: Write failing round-trip, cross-language byte parity, and validation tests (pins Review Focus #5)**
  In Rust `wire_roundtrip.rs` and Java `Sector0CodecTest.java`: test round-trip for all 10 new messages (`0x15..0x19`, `0x21..0x25`), verify exact byte-for-byte hex fixtures match between Rust and Java, and assert rejection of `NaN` volume, `volume > 1.0`, `freq_khz = 29_999` / `108_001`, invalid enum tags, and oversized vectors (`peaks.len() == 17`).
- [ ] **Step 2: Run tests to verify failure**
  Run: `cargo test -p sector0_protocol --test wire_roundtrip`
  Expected: FAIL (message variants missing).
- [ ] **Step 3: Implement Rust & Java message structs, encoders, decoders, and strict validators**
  Follow big-endian `Writer`/`Reader` conventions and `PROTOCOL_VERSION` header in `codec.rs` and `Sector0Codec.java`.
- [ ] **Step 4: Run Rust & Java protocol tests**
  Run: `cargo test -p sector0_protocol; cd client; .\gradlew.bat test --tests "com.sector0.client.protocol.*" --no-daemon`
  Expected: PASS.
- [ ] **Step 5: Commit**
  Commit `feat(protocol): add lockstep Rust/Java radio & EW messages (0x15..0x19, 0x21..0x25)`.

---

### Task 5: Server Hotbar Equipment (`mcrs` Inventory) & Unified `ew_jammer_plugin.rs`

**Files:**
- Modify: `Cargo.toml` & `crates/sector0_server/Cargo.toml` (add `sector0_radio`, `mcrs_minecraft_engine_item`, `mcrs_minecraft_item_stack`, `mcrs_minecraft_item_component`, `mcrs_minecraft_nbt`, `mcrs_minecraft_vanilla_inventory`)
- Create: `crates/sector0_server/src/equipment_items.rs`
- Create: `crates/sector0_server/src/ew_jammer_plugin.rs`
- Modify: `crates/sector0_server/src/vehicle_plugin.rs` (block boarding while active slot holds `ew_jammer_dome`; set `EXT_FLAG_EW_JAMMER_MOUNTED`)
- Modify: `crates/sector0_server/src/ballistics_plugin.rs` (check active `ew_jammer_dome` OBB `0.62×0.46×0.62 m` in `step_projectiles` & `ExplosionRequest` radius for `60 HP` damage)
- Modify: `crates/sector0_server/src/lib.rs` (register `Sector0EwJammerPlugin`)
- Test: `crates/sector0_server/tests/ew_jammer_e2e.rs`

**Interfaces:**
- Consumes: `sector0_radio::jamming`, `sector0_protocol` (`0x17`, `0x18`, `0x25`), `mcrs_minecraft_vanilla_inventory::{PlayerInventories, PlayerInventoryCommandsExt}`, `Vehicle` & `VehicleCatalog`
- Produces:
  - `equipment_items::{ITEM_ID_TACTICAL_RADIO, ITEM_ID_EW_JAMMER_DOME, build_equipment_stack, give_equipment_item, player_held_equipment, player_has_equipment}`
  - `ew_jammer_plugin::{Sector0EwJammerPlugin, EwJammerRegistry, EwJammerDamageEvent}` with `EwJammerRegistry::active_emitters(&self) -> Vec<JammerEmitter>` and `query_uav_jamming(&self, pos: DVec3, uav_team: u8, occ: impl Fn(DVec3, DVec3) -> u32) -> f32`.

- [ ] **Step 1: Write failing server integration tests (pins Review Focus #4)**
  In `crates/sector0_server/tests/ew_jammer_e2e.rs`:
  - `spawned_player_receives_tactical_radio_in_slot_0_and_can_receive_jammer`
  - `holding_ew_jammer_blocks_vehicle_boarding_until_mounted_or_stowed`
  - `mount_ew_jammer_on_any_vehicle_grants_generator_power_and_tracks_bone` (tests both Abrams `turret` and Grad `cab`, enforces max `2` per vehicle, switches to `240 s` backup battery when `FLAG_ENGINE_DISABLED` is set, despawns cleanly on vehicle despawn)
  - `enemy_gunfire_destroys_mounted_jammer_at_60_hp_and_clears_jamming` (three `20 HP` `7.62 mm` hits or two `45 HP` `12.7 mm` hits destroy jammer, emit `just_destroyed = true`, clear `EXT_FLAG_EW_JAMMER_MOUNTED`).
- [ ] **Step 2: Run test to verify failure**
  Run: `cargo test -p sector0_server --test ew_jammer_e2e`
  Expected: FAIL (modules missing).
- [ ] **Step 3: Implement `equipment_items.rs`, `ew_jammer_plugin.rs`, and hooks in `vehicle_plugin.rs` / `ballistics_plugin.rs`**
  Use `CustomData(NbtCompound)` with key `"sector0_item_id"` on proxy vanilla stacks (e.g. `minecraft:iron_ingot` / `minecraft:heavy_weighted_pressure_plate` with `CustomName` & `MaxStackSize(1)`); validate mount distance `<= 4.2 m` (vehicle) / `<= 3.2 m` (ground, slope `<= 35°`), pickup `<= 3.2 m`, `60 HP` OBB damage (`7.62: 20`, `12.7: 45`, frag `12..25`, blast `< 4 m: instant`), and disable carried jammer on player `Downed`/`Dead`.
- [ ] **Step 4: Run tests & clippy**
  Run: `cargo test -p sector0_server --test ew_jammer_e2e; cargo clippy -p sector0_server --all-targets -- -D warnings`
  Expected: PASS.
- [ ] **Step 5: Commit**
  Commit `feat(server): add mcrs hotbar equipment items and unified mountable destructible ew_jammer_plugin`.

---

### Task 6: Server `radio_udp.rs` (`symphonia` Station `88.0` + UDP Relay), `radio_plugin.rs` & `/s0 radio` Commands

**Files:**
- Modify: `crates/sector0_server/Cargo.toml` (add `symphonia = { version = "0.5", features = ["mp3", "ogg", "vorbis", "wav", "flac"] }`, `rand = "0.9"`)
- Create: `crates/sector0_server/src/radio_udp.rs`
- Create: `crates/sector0_server/src/radio_plugin.rs`
- Modify: `crates/sector0_server/src/commands.rs` (add `/s0 radio reload`, `/s0 radio give <radio|jammer>`, `/s0 radio test_tx <freq_mhz> [stop]`, `/s0 radio status`)
- Modify: `crates/sector0_server/src/lib.rs` (register `Sector0RadioPlugin`)
- Test: `crates/sector0_server/tests/radio_comms_e2e.rs`

**Interfaces:**
- Consumes: `sector0_radio::*`, `ew_jammer_plugin::EwJammerRegistry`, `equipment_items::*`, `net_bridge::{Sector0ClientPacket, send_sector0_to_player, broadcast_sector0}`, `McrsWorldVoxelQuery`
- Produces:
  - `radio_udp::{RadioUdpHandle, RadioRoutingSnapshot, start_radio_udp_runtime(bind_port: u16, stations_dir: PathBuf) -> Result<RadioUdpHandle, std::io::Error>}`
  - `radio_plugin::{Sector0RadioPlugin, RadioServerState}` (owns handheld/vehicle radio states, `4.0 МГц/с` `SCAN` timers, `test_tx` beacons, `10 Hz` `RadioSpectrumSnapshot (0x23)` with `peaks = []` for `device_kind = 0`, `RadioStateSync (0x22)`, session tokens & opaque random `stream_id`s).

- [ ] **Step 1: Write failing server radio, station, UDP & anti-cheat tests (pins Review Focus #2, #3 & #4)**
  In `crates/sector0_server/tests/radio_comms_e2e.rs`:
  - `station_loader_skips_corrupt_and_zero_byte_files_and_falls_back_to_beacon`
  - `udp_relay_rejects_bad_token_and_rate_limits_above_35_pps_and_routes_with_opaque_stream_id` (asserts `stream_id != player_entity_id`, `receiver_kind`/`receiver_id` set per receiver)
  - `handheld_spectrum_snapshot_always_has_empty_peaks_while_cab_and_ew_see_test_tx_peak`
  - `scan_steps_at_4_mhz_per_sec_and_locks_on_active_carrier`
  - `disconnect_or_death_immediately_halts_ptt_and_revokes_udp_session`.
- [ ] **Step 2: Run tests to verify failure**
  Run: `cargo test -p sector0_server --test radio_comms_e2e`
  Expected: FAIL (modules missing).
- [ ] **Step 3: Implement `radio_udp.rs`, `radio_plugin.rs`, and `/s0 radio` command tree**
  Bind UDP on `MCRS_RADIO_UDP_PORT` (default `25565`; `0` in unit tests for ephemeral port); decode `SECTOR0_RADIO_DIR` (default `./radio_stations`) on a dedicated blocking task with `symphonia` → linear/polyphase resample to `16 kHz` mono `i16` normalized to `-3 dBFS`, `0.8 s` carrier-noise gap between tracks; route up to `3` strongest transmitters per receiver (`OwnHandheld`, `VehicleCab` `<= 16 m`, `PeerHandheld` `<= 7 m` with `vol > 0.35`); push `10 Hz` `0x23` snapshots and `0x22`/`0x24` state updates.
- [ ] **Step 4: Run tests & clippy**
  Run: `cargo test -p sector0_server --test radio_comms_e2e; cargo clippy --workspace --all-targets -- -D warnings`
  Expected: PASS.
- [ ] **Step 5: Commit**
  Commit `feat(server): add UDP radio relay, symphonia station_88 broadcaster, radio_plugin and /s0 radio commands`.

---

### Task 7: Client Audio Engine (IMA-ADPCM, UDP Client, Mic Capture, Live Radio DSP, OpenAL Mixer & SFX)

**Files:**
- Create: `client/src/main/java/com/sector0/client/radio/ImaAdpcmCodec.java`
- Create: `client/src/main/java/com/sector0/client/radio/RadioClientState.java`
- Create: `client/src/main/java/com/sector0/client/radio/RadioUdpClient.java`
- Create: `client/src/main/java/com/sector0/client/radio/MicrophoneCapture.java`
- Create: `client/src/main/java/com/sector0/client/radio/RadioDspChain.java`
- Create: `client/src/main/java/com/sector0/client/radio/RadioOpenAlMixer.java`
- Modify: `client/src/main/java/com/sector0/client/Sector0ClientMod.java` (wire `RadioClientState`, `RadioUdpClient`, `RadioOpenAlMixer` on join/tick/disconnect)
- Modify: `client/src/main/java/com/sector0/client/audio/Sector0AudioEngine.java` & `client/src/main/resources/assets/sector0/sounds.json` (register 10 new SFX events + generate/add `.ogg` assets under `sounds/radio/` and `sounds/ew/`)
- Test: `client/src/test/java/com/sector0/client/radio/RadioAudioAndDspTest.java`

**Interfaces:**
- Consumes: `Sector0Messages.{RadioUdpSession, RadioStateSync, RadioSpectrumSnapshot, RadioScanResult, EwJammerRadioSync}`, `ConcussionAudioMixer.worldDuckGain()`, `VehicleClientEntity.isCabDoorOpen()`
- Produces:
  - `RadioClientState`: thread-safe snapshots of own handheld, nearby cab radios, peers, EW jammers, `10 Hz` spectrum/peaks/jammed bands, and `copyRecentOscilloscopeSamples(float[] dst)` (`128` samples).
  - `RadioDspChain.processFrame(float[] pcm640, SpeakerProfile profile, float signalQ, float detune01, float jammer01, boolean squelchOn, double timeSec)` (mutates in place, finite-clamped `[-1, 1]`).
  - `RadioOpenAlMixer`: manages pooled LWJGL OpenAL `alSourceQueueBuffers` streams (`6 × 40 ms` buffers, `80 ms` jitter target) for `OwnHandheld`, `VehicleCab` (`AL_POSITION` at `radio_panel`, local door occlusion `1.0 / 0.42 / 0.14`), and `PeerHandheld` (`<= 7 m`).
  - `MicrophoneCapture`: `setTransmitting(boolean)` + `pollEncodedFrame()` (graceful no-op if no mic!).

- [ ] **Step 1: Write failing Java tests (pins Review Focus #1 & #3)**
  In `RadioAudioAndDspTest.java`:
  - `imaAdpcmMatchesRustGoldenVectorsAndRejectsBadStepIndex`
  - `udpJitterBufferFillsSequenceGapWithShortStaticPlcWithoutStall`
  - `microphoneCaptureDegradesGracefullyWhenNoAudioLineAvailable`
  - `dspChainAppliesSpeakerBandpassSquelchNaturalCrackleAndJammerRoarWithFiniteOutput` (verifies `SQL` silences dead channel, `detune01 = 0.5` injects hiss/heterodyne, `jammer01 = 0.85` dominates output, all samples finite in `[-1, 1]`).
- [ ] **Step 2: Run tests to verify failure**
  Run: `cd client; .\gradlew.bat test --tests "com.sector0.client.radio.RadioAudioAndDspTest" --no-daemon`
  Expected: FAIL (classes missing).
- [ ] **Step 3: Implement Java radio audio pipeline & register 10 SFX `.ogg` files**
  Implement bit-exact `ImaAdpcmCodec`, UDP daemon thread with `2.0 s` `KeepAlive`, `TargetDataLine` capture (`220 Hz` HPF + `-42 dBFS` noise gate + AGC + `radio.ptt_click_in/out`), 2-stage biquad `RadioDspChain` (`HANDHELD_SPEAKER 340–3200 Hz +4.5 dB @ 1450 Hz`, `CAB_SPEAKER 130–6200 Hz`, `tanh`, detune whistle, `8–22 s` natural crackle, 3-tier EW sweep/roar), and LWJGL OpenAL streaming mixer. Add the 10 `.ogg` SFX clips (`radio.*`, `ew.*`) and `sounds.json` entries.
- [ ] **Step 4: Run tests**
  Run: `cd client; .\gradlew.bat test --tests "com.sector0.client.radio.*" --no-daemon`
  Expected: PASS.
- [ ] **Step 5: Commit**
  Commit `feat(client-audio): add UDP radio client, IMA-ADPCM, mic capture, live radio DSP and OpenAL 3D mixer`.

---

### Task 8: Client 1P/3P Equipment Rendering, Cab Panel Highlight & Keybind Priority Dispatch

**Files:**
- Create: `client/src/main/java/com/sector0/client/radio/EquipmentAssetRegistry.java`
- Create: `client/src/main/java/com/sector0/client/radio/EquipmentWorldRenderer.java`
- Create: `client/src/main/java/com/sector0/client/radio/RadioInteractionResolver.java`
- Modify: `client/src/main/java/com/sector0/client/mixin/GameRendererMixin.java` (render 1P `tactical_radio` / two-handed `ew_jammer_dome`; hide hand while `TacticalRadioScreen` is open)
- Modify: `client/src/main/java/com/sector0/client/mixin/AvatarRendererMixin.java` (render 3P held radio/two-handed jammer & glowing `led_status`)
- Modify: `client/src/main/java/com/sector0/client/render/Sector0WorldRenderer.java` (render deployed/vehicle-mounted `ew_jammer_dome` on target bone, destruction sparks VFX, green magnetic placement silhouette, and cab `radio_panel`/`radio_knob_*`/`radio_led` pose + highlight outline)
- Modify: `client/src/main/java/com/sector0/client/input/Sector0Keybinds.java` (`Left Alt` → `radio_ptt`, `Right Alt` → `free_look`, `;` → `ew_toggle`, 5-level `ПКМ`/`F` dispatch via `RadioInteractionResolver`)
- Modify: `client/src/main/java/com/sector0/client/hud/Sector0HudRenderer.java` (minimal corner radio indicator when powered on + cab `[ПКМ]` wave icon when aiming at `radio_panel`)
- Test: `client/src/test/java/com/sector0/client/radio/RadioInteractionResolverTest.java`

**Interfaces:**
- Consumes: `RadioClientState`, `VehicleAssetRegistry`, `InterpolatedVehiclePose`, `OpticsState`
- Produces:
  - `EquipmentAssetRegistry`: loads & caches `tactical_radio` and `ew_jammer_dome` `GeoModel` + texture `Identifier`.
  - `RadioInteractionResolver.resolveRightClick(...)` & `resolveInteractF(...)` implementing the exact 5-tier priority table from Spec §9.2, plus `projectCabRadioAnchor(...) -> ScreenAnchor(x, y, scale)` and `shouldAutoCloseCabRadio(...)`.

- [ ] **Step 1: Write failing interaction priority & teardown tests (pins Review Focus #4)**
  In `RadioInteractionResolverTest.java`: verify all 5 priority rules around Grad/HIMARS cab doors (held jammer beats cab door `F` & open-door `ПКМ`; held radio beats open-door `ПКМ` while `E` boards and `F` opens doors; looking at mounted jammer beats cab door; cab `radio_panel` hit beats `opticsToggle`), verify `projectCabRadioAnchor` clamps inside viewport, and verify `shouldAutoCloseCabRadio` returns `true` on seat exit or vehicle KO.
- [ ] **Step 2: Run tests to verify failure**
  Run: `cd client; .\gradlew.bat test --tests "com.sector0.client.radio.RadioInteractionResolverTest" --no-daemon`
  Expected: FAIL.
- [ ] **Step 3: Implement equipment rendering, cab panel animation/highlight, keybinds, and minimal HUD badge**
  Detect held equipment via `DataComponents.CUSTOM_DATA` tag `sector0_item_id`; animate cab `radio_knob_vol`/`radio_knob_tune`/`radio_led` from `RadioClientState`; attach mounted `ew_jammer_dome` via `InterpolatedVehiclePose.toWorldMatrix(attachBone)`; emit blue-white pixel sparks on `justDestroyed`.
- [ ] **Step 4: Run tests**
  Run: `cd client; .\gradlew.bat test --tests "com.sector0.client.radio.*" --tests "com.sector0.client.input.*" --no-daemon`
  Expected: PASS.
- [ ] **Step 5: Commit**
  Commit `feat(client): add 1P/3P radio & two-handed EW rendering, vehicle mounting preview and keybind priority`.

---

### Task 9: Pseudo-3D UI Toolkit, Live 3-Layer Wave Visualizer, `VehicleRadioScreen` & `EwJammerConfigScreen`

**Files:**
- Create: `client/src/main/java/com/sector0/client/radio/ui/Pseudo3DUiToolkit.java`
- Create: `client/src/main/java/com/sector0/client/radio/ui/RadioWaveVisualizer.java`
- Create: `client/src/main/java/com/sector0/client/radio/ui/VehicleRadioScreen.java`
- Create: `client/src/main/java/com/sector0/client/radio/ui/EwJammerConfigScreen.java`
- Test: `client/src/test/java/com/sector0/client/radio/ui/RadioUiMathTest.java`

**Interfaces:**
- Consumes: `RadioClientState`, `RadioInteractionResolver.ScreenAnchor`, `Sector0Network::send`, `Sector0AudioEngine` (`radio.knob_tick`, `radio.button_press`, `radio.toggle_clunk`), `GuiGraphicsExtractor`
- Produces:
  - `Pseudo3DUiToolkit`: `Pseudo3DKnob` (fixed top-left light over 24 rotating knurl teeth, cylindrical skirt, drop shadow, drag/wheel/`Shift` fine step), `Pseudo3DButton` (`pressDepth 0..1` `65/95 ms` travel + shadow collapse + 2-layer backlit LED color/glow transitions), `Pseudo3DGuardedToggle` (`0.22 s` flip-cap + metal lever).
  - `RadioWaveVisualizer.render(...)`: panoramic frequency ticks + `peaks` + red EW jam curtain, live 128-sample PCM phosphor oscilloscope with detune beats & red jammer spikes, damped needle + lock LED.
  - `VehicleRadioScreen`: `0.36 s` `easeOutCubic` expansion from cab `ScreenAnchor` to `~84% × 72%` viewport (`0.26 s` reverse close back into dash), `ru_analog_amber` / `usa_tactical_green` themes, minimal text.
  - `EwJammerConfigScreen`: `0.30 s` rise, backlit `UAV` (blue) ↔ `RF` (red/amber) buttons, `NARROW`/`WIDE` bandwidth LEDs, frequency knob shifting red jam curtain over live peaks, guarded red-cap `TX` toggle, LED battery/`EXT`.

- [ ] **Step 1: Write failing UI math, animation & interaction tests**
  In `RadioUiMathTest.java`: verify `easeOutCubic` / `easeInQuad` anchor-to-center interpolation bounds, knob drag/scroll quantization (`100 kHz` normal, `50 kHz` with `Shift`, clamped `[30_000, 108_000]`), button `pressDepth` & `ledGlow` convergence, guarded toggle state transitions, and theme mapping (`RU_ANALOG_AMBER` vs `USA_TACTICAL_GREEN`).
- [ ] **Step 2: Run tests to verify failure**
  Run: `cd client; .\gradlew.bat test --tests "com.sector0.client.radio.ui.RadioUiMathTest" --no-daemon`
  Expected: FAIL.
- [ ] **Step 3: Implement `Pseudo3DUiToolkit`, `RadioWaveVisualizer`, `VehicleRadioScreen`, and `EwJammerConfigScreen`**
  Cache crisp `FilterMode.NEAREST` procedural `NativeImage` assets (metallic housing bevels, screws, recessed glass bezel, 7-segment pixel digits); trigger mechanical SFX on every detent/press/toggle; auto-close smoothly on seat exit/KO (`VehicleRadioScreen`) or target jammer out-of-range/destroyed (`EwJammerConfigScreen`).
- [ ] **Step 4: Run tests**
  Run: `cd client; .\gradlew.bat test --tests "com.sector0.client.radio.*" --no-daemon`
  Expected: PASS.
- [ ] **Step 5: Commit**
  Commit `feat(client-ui): add pseudo-3D hardware toolkit, live wave visualizer, VehicleRadioScreen and EwJammerConfigScreen`.

---

### Task 10: Interactive 3D `TacticalRadioPipRenderer` + `TacticalRadioScreen` & Full Verification / Live GPU QA

**Files:**
- Create: `client/src/main/java/com/sector0/client/radio/ui/TacticalRadioPipRenderer.java`
- Create: `client/src/main/java/com/sector0/client/radio/ui/TacticalRadioScreen.java`
- Modify: `client/src/main/java/com/sector0/client/Sector0ClientMod.java` (register `TacticalRadioPipRenderer` via Fabric `PictureInPictureRendererRegistry`)
- Test: `client/src/test/java/com/sector0/client/radio/ui/TacticalRadioScreenTest.java`

**Interfaces:**
- Consumes: `EquipmentAssetRegistry` (`tactical_radio`), `RadioClientState`, `RadioWaveVisualizer` (mini LCD oscilloscope), `PictureInPictureRenderer`
- Produces:
  - `TacticalRadioPipRenderer`: hardware-accelerated 3D PiP renderer driving procedural bone rotations (`knob_freq`, `knob_vol`, spring `antenna`), bone press translations (`btn_power_side -0.35 u X`, `btn_ptt_side +0.30 u X`, front buttons `-0.25 u Z`), and emissive `led_status`.
  - `TacticalRadioScreen`: `0.34 s` lift/rotate/scale from bottom-right hand pose to `~68%` viewport height, background dim (`0 → 0.56`), `±5°/±3°` mouse parallax, live 2D LCD projected onto `screen_glass` quad (7-segment freq, 5-bar S-meter, live mini-wave, zero enemy peaks), exact MVP OBB hit-testing with Z-depth priority & hover rim highlight.

- [ ] **Step 1: Write failing 3D hit-testing & lift-animation tests**
  In `TacticalRadioScreenTest.java`: verify hand-to-center pose interpolation at `t = 0.0, 0.5, 1.0`, verify MVP screen-projection hit-testing selects front bone over occluded rear bone (depth Z ordering) for all 8 interactive bones, verify clicking `btn_power_side` toggles power and enables `Left Alt` PTT, and verify dragging `knob_freq` updates frequency + rotates bone angle.
- [ ] **Step 2: Run tests to verify failure**
  Run: `cd client; .\gradlew.bat test --tests "com.sector0.client.radio.ui.TacticalRadioScreenTest" --no-daemon`
  Expected: FAIL.
- [ ] **Step 3: Implement `TacticalRadioPipRenderer` and `TacticalRadioScreen` and register PiP renderer**
  Reuse the exact `PictureInPictureRenderer` / `SubmitNodeCollector` pipeline pattern from `VehicleXRayPipRenderer`; wire `TacticalRadioScreen` into `Sector0Keybinds` RMB handler.
- [ ] **Step 4: Run full Rust & Java verification suites**
  Run:
  - `cargo fmt --check`
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - `cargo test --workspace`
  - `cargo build --bin sector0_server`
  - `cd client; .\gradlew.bat test jar --rerun-tasks --no-daemon`
  Expected: ALL PASS with zero warnings.
- [ ] **Step 5: Live GPU QA via `sector0-qa` MCP**
  Start server + `Player375` client via `sector0-qa`, capture and inspect screenshots via `read_file` verifying:
  1. 1P/3P `tactical_radio`, smooth lift into `TacticalRadioScreen`, side `btn_power_side` depressed + backlit LCD + `led_status` glowing.
  2. Inside `bm21_grad` and `m142_himars` `FIRST_PERSON_CAB`: `radio_panel` highlight → smooth expanding `VehicleRadioScreen` with pseudo-3D knobs, glowing pressed buttons, live `88.0` wave + `/s0 radio test_tx 47.3` interception peak.
  3. Two-handed `ew_jammer_dome`, `EwJammerConfigScreen` (`UAV` blue LED ↔ `RF` red/amber LED + red jam curtain over `88.0` + guarded red-cap `TX` toggle), magnetic mount onto tank/MLRS armor, and destruction with sparks at `60 HP`.
  Always call `qa_stop_client` + `qa_stop_server` when done.
- [ ] **Step 6: Commit**
  Commit `feat(client-ui): add interactive 3D TacticalRadioPipRenderer, TacticalRadioScreen and complete radio/EW verification`.
