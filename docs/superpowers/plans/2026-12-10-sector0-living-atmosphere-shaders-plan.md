# Sector-0 Living Atmosphere Shaders & Vanilla+ Resource Pack — Implementation Plan

> **For agentic workers:** Implementing inline task-by-task with strict TDD (failing test first -> minimal code -> verify green -> next task) and live GPU verification via `sector0-qa` `qa_filmstrip`.

**Goal:** Transform Sector-0's client visuals into a living, weather- and combat-reactive Vanilla+ atmosphere (directional sun/sky shading, godrays, specular/wetness glints, layered fog, living color grading, fluid reflective water + built-in Vanilla+ water pack, lingering dust/embers/sand/splashes, air shockwaves, and live server weather) with zero conflicts across all Sector-0 optics, OIT, and Iris.

**Architecture:** Extend the zero-conflict `sector0:` post-processing pipeline with a dedicated sibling `Sector0AtmosphereData` UBO (`16 * vec4 = 256` bytes) while keeping `Sector0ShaderData` (`57 * vec4 = 912` bytes) binary-identical. Add a lightweight Bevy `Sector0WeatherPlugin` in `crates/sector0_server` emitting standard vanilla `ClientboundGameEvent` rain/thunder and lightning packets, a chunk-cached world-space `Sector0WaterRenderer` (`sector0:core/water_surface`) paired with a `DEFAULT_ENABLED` Fabric built-in Vanilla+ water resource pack, and a budgeted `Sector0AmbientVfxController` feeding `MuzzleBlastPool`.

**Tech Stack:** Rust (`nightly-2026-09-02`, Bevy ECS, `mcrs`), Java 25 (Fabric Loader `0.20.1`, Fabric API `0.166.0+26.4`, MC `26.4-snapshot-7` RenderPearl / Reverse-Z / OIT), GLSL 330, JUnit 5, `sector0-qa` MCP (`qa_filmstrip`).

**Spec:** [2026-12-10-sector0-living-atmosphere-shaders-design.md](../specs/2026-12-10-sector0-living-atmosphere-shaders-design.md)

## Global Constraints
- Never modify `Sector0ShaderBridge.UBO_VEC4_COUNT` (`57`) or `UBO_SIZE_BYTES` (`912`).
- Never override `assets/minecraft/shaders/core/*` or `assets/minecraft/post_effect/*`.
- Preserve `sector0:v1` wire protocol unchanged; server weather uses standard vanilla `ClientboundGameEvent` / `ClientboundAddEntity` packets only.
- Strict pixel-art / voxel Minecraft visual aesthetic; no photorealistic meshes or textures.
- No panics (`unwrap`/`expect`/`panic`) outside `#[cfg(test)]` in Rust; guard all `NaN`/non-finite floats in Java and Rust.
- Preserve existing `GameRendererMixin` post-effect ordering (`flir`/`nvg` → `cinema_*` → `concussion` → `weapon_fx` → `medical_fx` → `uav_signal` strictly last) and `Sector0ShaderBridge` Iris/`OFF` yield contracts.
- Use `qa_filmstrip` for all live animated/weather/water/combat/optics GPU verification.

## Review Focus
1. **Superflat world ground-mist anchor (`y = -60`):** Ensure `groundMistBaseY` anchors to `min(seaLevel, smoothedLocalGroundY)` so `MCRS_WORLD_PRESET=flat` isn't drowned in valley mist. (Pinned in Task 2 tests.)
2. **Non-finite / degenerate camera or sun angles:** NaN sun/sky/weather inputs must clamp cleanly to finite defaults without poisoning UBO floats or shaders. (Pinned in Task 2 tests.)
3. **Optics & camera conflict suppression:** Magnified 3D scopes, Tank DAY optics, FLIR, Tank NVG, Infantry P43 NVG, UAV EO/FLIR, Strategic Camera, Iris, and `OFF` must obey exact attenuation/yield rules without breaking `s0_weapon_fx` or `uav_signal` ordering. (Pinned in Task 2 tests.)
4. **Reverse-Z foreground weapon/depth guard & OIT safety:** 1P held weapons/scopes (`viewZ <= 1.25 m`) must never receive fog, godrays, SSAO, or shockwave refraction bleed; ultra-low-alpha ambient dust motes must not corrupt `MainDepth`; water overlay must use `depthWrite = false` and Reverse-Z depth test (`>=`). (Pinned in Tasks 3, 4, 5 & GPU Strips 3–5.)
5. **Server weather join-sync & lightning:** Joining players during active rain/thunder must immediately receive `BeginRaining` + `RainLevelChange` + `ThunderLevelChange`, and `/s0 weather clear|rain|thunder|lightning` must broadcast idempotently with valid packet encodings. (Pinned in Task 1 tests.)

---

### Task 1: Rust Server Weather Plugin & `/s0 weather` Command
**Files:**
- Create: `crates/sector0_server/src/weather_plugin.rs`
- Modify: `crates/sector0_server/src/lib.rs`, `crates/sector0_server/src/commands.rs`

**Interfaces:**
- Produces: `Sector0WeatherPlugin`, `ServerWeatherState` (`WeatherMode::{Clear, Rain, Thunder}`, `rain_level()`, `thunder_level()`, `build_sync_packets()`), `WeatherChangeRequest` message (`SetMode(WeatherMode)` / `StrikeLightning { x, y, z }`), `/s0 weather clear|rain|thunder|lightning`.

- [ ] Write failing Rust unit tests in `weather_plugin.rs` verifying mode transitions, sync packet sequence (`Clear` -> `EndRaining` + `RainLevelChange(0.0)` + `ThunderLevelChange(0.0)`; `Rain` -> `BeginRaining` + `RainLevelChange(1.0)` + `ThunderLevelChange(0.0)`; `Thunder` -> `BeginRaining` + `RainLevelChange(1.0)` + `ThunderLevelChange(1.0)`), lightning strike packet encoding, and join-sync emission.
- [ ] Run `cargo test -p sector0_server weather_plugin` to confirm RED.
- [ ] Implement `weather_plugin.rs`, register `Sector0WeatherPlugin` in `lib.rs`, and wire `/s0 weather clear|rain|thunder|lightning` in `commands.rs`.
- [ ] Run `cargo test -p sector0_server weather_plugin` to confirm GREEN.

---

### Task 2: `Sector0AtmosphereState`, `Sector0AtmosphereBridge`, Config/UI & Optics Conflict Contract
**Files:**
- Create: `client/src/main/java/com/sector0/client/render/Sector0AtmosphereState.java`
- Create: `client/src/main/java/com/sector0/client/render/Sector0AtmosphereBridge.java`
- Modify: `client/src/main/java/com/sector0/client/render/Sector0ShaderConfig.java`, `client/src/main/java/com/sector0/client/hud/Sector0ShadersScreen.java`, `client/src/main/java/com/sector0/client/render/Sector0ShaderBridge.java`, `client/src/main/java/com/sector0/client/uav/UavSignalShaderBridge.java`, `client/src/main/java/com/sector0/client/mixin/PostPassMixin.java`
- Test: `client/src/test/java/com/sector0/client/render/Sector0AtmosphereTest.java`

**Interfaces:**
- Produces:
  - `Sector0AtmosphereState` (solar/moon vectors, sky/horizon colors, weather/wetness/snow/arid/lightning/skyExposure/wind smoothing, `groundMistBaseY`, `combatHaze01`, `blastDustVeil01`, `MAX_SHOCK_RINGS = 4`, `MAX_WATER_RIPPLES = 8`, `OpticsProfile` resolver).
  - `Sector0AtmosphereBridge` (`UNIFORM_BLOCK_NAME = "Sector0AtmosphereData"`, `UBO_VEC4_COUNT = 16`, `UBO_SIZE_BYTES = 256`, `beginFrame(...)`, `bindPerFrameUniforms(...)`, `detachBeforePassClose(...)`, `close()`).
  - `Sector0ShaderConfig.waterReflectionsEnabled()` & `sunRaysAndWeatherEnabled()`.

- [ ] Write failing JUnit tests in `Sector0AtmosphereTest.java` covering UBO size (`16 * vec4 = 256`), `Sector0ShaderBridge` invariant (`57 * vec4 = 912`), NaN/Infinity clamping, superflat `groundMistBaseY` anchoring, wetness build/dry + snow separation + indoor attenuation, combat haze & rain washout, shockwave ring cap (`4`) & expiry, water ripple cap (`8`), full Section 5.6 Optics & Conflict Matrix, and independent `sunRaysAndWeatherEnabled` activation.
- [ ] Run `cd client; .\gradlew.bat test --tests com.sector0.client.render.Sector0AtmosphereTest --no-daemon` to confirm RED.
- [ ] Implement `Sector0AtmosphereState`, `Sector0AtmosphereBridge`, config/screen toggles, `PostPassMixin` binding, and `Sector0ShaderBridge`/`UavSignalShaderBridge` independent toggle support.
- [ ] Run `Sector0AtmosphereTest` + existing shader/HUD tests to confirm GREEN.

---

### Task 3: Upgraded Post-Processing Shaders (`s0_dynamic_light`, `s0_godrays`, `s0_atmosphere`, `s0_concussion`, `cinema_{low,medium,high}`)
**Files:**
- Create: `client/src/main/resources/assets/sector0/shaders/post/s0_godrays.fsh`
- Modify: `client/src/main/resources/assets/sector0/shaders/post/s0_dynamic_light.fsh`, `s0_atmosphere.fsh`, `s0_concussion.fsh`, `client/src/main/resources/assets/sector0/post_effect/cinema_low.json`, `cinema_medium.json`, `cinema_high.json`, `concussion.json`
- Modify: `client/src/main/java/com/sector0/client/render/Sector0WorldRenderer.java` (feed live `SkyRenderState`, weather, biome, combat haze, shockwaves, and optics profile into `Sector0AtmosphereState` & `Sector0AtmosphereBridge` + replace hardcoded sky RGB in `Sector0ShaderBridge.beginFrame`).

- [ ] Add failing resource-contract tests in `Sector0AtmosphereTest` verifying `cinema_{low,medium,high}.json` and `concussion.json` declare valid `Sector0AtmosphereData` (`16` vec4 uniforms) alongside untouched `Sector0ShaderData` (`57` vec4), and `cinema_medium`/`cinema_high` wire `s0_godrays` with `MainDepth`.
- [ ] Run test to confirm RED.
- [ ] Author `s0_godrays.fsh`, upgrade `s0_dynamic_light.fsh` (point-light volumetric blast fog glow + wetness specular response), upgrade `s0_atmosphere.fsh` (warm/cool directional sun/sky lighting, specular glints & rain wetness sheen, layered height+Mie+weather+combat fog, godrays composite, 1.25m 1P depth guard, depth-guarded shockwave air refraction, dynamic Living Vanilla+ color grading + combat shift, optic-attenuated vignette/rain beads), upgrade `s0_concussion.fsh` (blast dust veil coupling), update post-effect JSONs, and wire `Sector0WorldRenderer`.
- [ ] Run client unit tests to confirm GREEN.

---

### Task 4: Built-In Vanilla+ Water Resource Pack & World-Space `Sector0WaterRenderer`
**Files:**
- Create: `client/src/main/resources/resourcepacks/vanilla_plus_atmosphere/pack.mcmeta`
- Create: `client/src/main/resources/resourcepacks/vanilla_plus_atmosphere/assets/minecraft/textures/block/water_still.png` (+ `.mcmeta`) and `water_flow.png` (+ `.mcmeta`) (16×16 pixel-art multi-frame interpolated fluid textures generated via deterministic script/testable generator)
- Create: `client/src/main/resources/assets/sector0/shaders/core/water_surface.vsh` and `water_surface.fsh`
- Create: `client/src/main/java/com/sector0/client/render/Sector0WaterRenderer.java`
- Modify: `client/src/main/java/com/sector0/client/Sector0ClientMod.java` (register `DEFAULT_ENABLED` built-in pack + close resources on shutdown), `client/src/main/java/com/sector0/client/render/Sector0WorldRenderer.java` (invoke `Sector0WaterRenderer.render(...)` respecting tier/optics/Iris/water toggle).
- Test: `client/src/test/java/com/sector0/client/render/Sector0WaterRendererTest.java`

- [ ] Write failing tests in `Sector0WaterRendererTest` verifying greedy exposed water-top quad extraction (submerged water skipped, adjacent same-height source blocks merged, flowing block height handled), chunk-section invalidation, tier radius culling, bypass when `OFF`/FLIR/NVG/UAV/Strategic/Iris, and built-in pack metadata/textures presence.
- [ ] Run test to confirm RED.
- [ ] Generate crisp 16×16 pixel-art interpolated `water_still.png` & `water_flow.png` + `.mcmeta` + `pack.mcmeta` (`102`), implement `Sector0WaterRenderer` + `water_surface.{vsh,fsh}` (using `MATRICES_FOG_SNIPPET` + OIT snippets + compact per-frame `DynamicTexture` state row for sun/sky/weather/top-4 dynamic lights/ripples, Reverse-Z depth test `>=`, `depthWrite = false`), register built-in pack in `Sector0ClientMod`, and call from `Sector0WorldRenderer`.
- [ ] Run `Sector0WaterRendererTest` to confirm GREEN.

---

### Task 5: Ambient, Weather & Combat Micro-Details (`Sector0AmbientVfxController` + Particle Emitter Coupling)
**Files:**
- Create: `client/src/main/java/com/sector0/client/vfx/Sector0AmbientVfxController.java`
- Modify: `client/src/main/java/com/sector0/client/vfx/Sector0ParticleEmitter.java` (lingering post-explosion dust veils, gunfire ground dust kickup, water impact plumes & vehicle water splashes registering ripples, rain-damped dust, shockwave & combat haze impulses into `Sector0AtmosphereState`), `client/src/main/java/com/sector0/client/vfx/Sector0VfxRenderer.java` (ensure ultra-low-alpha ambient motes use depth-safe additive/no-depth-bounds rendering so `MainDepth` is never corrupted).
- Test: `client/src/test/java/com/sector0/client/vfx/Sector0AmbientVfxTest.java`

- [ ] Write failing tests in `Sector0AmbientVfxTest` covering tier particle budget caps (`OFF: 0`, `LOW: 40`, `MEDIUM: 96`, `HIGH: 140`), indoor/rain/FLIR/NVG suppression of sunlit dust motes, arid sand wisp emission over sand, fire/wreck ember spawning, rain dust damping, and water splash/ripple registration on water impacts.
- [ ] Run test to confirm RED.
- [ ] Implement `Sector0AmbientVfxController` and wire hooks into `Sector0ParticleEmitter` and `Sector0VfxRenderer`.
- [ ] Run `Sector0AmbientVfxTest` + full client test suite to confirm GREEN.

---

### Task 6: Full Automated Verification & Live GPU `qa_filmstrip` QA
- [ ] Run Rust checks: `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo build --bin sector0_server`.
- [ ] Run Java checks: `cd client; .\gradlew.bat test jar --rerun-tasks --no-daemon`.
- [ ] Run live GPU QA via `sector0-qa` MCP + `qa_filmstrip` for all 5 verification strips (Time-of-Day & Godrays, Weather & Wetness & Indoor Shelter, Water Fluidity/Reflections/Reverse-Z Occlusion, Combat/Explosions/Shockwaves/Concussion, Full Optics & Conflict Matrix + `F8` tiers).
- [ ] Visually inspect every stitched filmstrip PNG with `read_file`, check client logs for 0 GLSL/ShaderManager errors, fix any visual defect or alert, and re-verify before stopping!
