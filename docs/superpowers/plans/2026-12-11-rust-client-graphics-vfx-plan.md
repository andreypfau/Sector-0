# Sector-0 Native Rust Client — Slice 1 (Graphics, Shaders, Shadows & VFX) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build Sector-0's native Rust `wgpu 30` HDR Deferred graphics, hardware shadow, tiled dynamic lighting, reflective pixel-art water, deferred decal, GPU soft particle, and living atmosphere/optics pipeline inside `crates/sector0_client` on top of `PfauLabs/mcrs` (`rev = 0a84dab`, zero fork), visibly surpassing the Java client while preserving Sector-0's pixel-art / voxel aesthetic.

**Architecture:** Hook into `mcrs_minecraft_render`'s public `Core3d` schedule without forking `mcrs`: rasterize GPU shadows before `WorldPass::Entities`, render GPU-skinned `.geo.json` models directly into `DeferredFrame.targets[0..3]` + `EntityHeatTexture` in `WorldPass::Entities`, snapshot `ViewDepthStencilTexture` into `Sector0DepthCopy` during `WorldPass::Overlay` (before `WorldPass::Forward` discards depth), run our `Rgba16Float` HDR compositor (`hdr_lighting` → `decal_pass` → `water_pass` → `vfx_pass`) and HDR post chain (`godrays` → `atmosphere` → Dual-Kawase `bloom` → `FLIR`/`NVG` → `concussion` → `weapon_fx` → `medical_fx` → `uav_signal` → ACES tonemap) strictly `.after(WorldPass::Forward).before(mcrs_minecraft_gui_render::draw_gui)` so crosshair and chat remain razor-sharp on top.

**Tech Stack:** Rust (`nightly-2026-09-02`, edition 2024), Bevy `0.20.1`, `wgpu 30`, WGSL, `PfauLabs/mcrs` (`rev = 0a84dab7ddbb3b2763d9673f8f84b671002da808`), `glam`, `bytemuck`, `image`, `kira 0.12`, `sector0_data`, `sector0_protocol`.

**Spec:** [2026-12-11-rust-client-graphics-vfx-design.md](../specs/2026-12-11-rust-client-graphics-vfx-design.md)

## Global Constraints
- **Zero fork of `mcrs`:** Pinned `rev = "0a84dab7ddbb3b2763d9673f8f84b671002da808"` only; never patch `mcrs` internals.
- **Keep `sector0_server` builds fast:** `crates/sector0_client` MUST stay excluded from `default-members` in root `Cargo.toml`.
- **No panics in library code:** `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic))]` in `crates/sector0_client/src/lib.rs`; guard all `NaN`/non-finite floats before GPU upload.
- **Pixel-art / voxel aesthetic:** Nearest-neighbor texture sampling (`FilterMode::Nearest`) for all models, decals, and sprites; no photorealistic meshes or smooth plastic shading.
- **Exact `Core3d` depth & GUI invariants:** Snapshot depth in `WorldPass::Overlay` before `WorldPass::Forward` discards it; write final tonemapped output to `ViewTarget` strictly `.before(mcrs_minecraft_gui_render::draw_gui)`.
- **No floating decals:** Ground/crater decals re-check live voxel support on chunk updates and prune immediately when support blocks vanish.
- **Verification before completion:** `cargo fmt --package sector0_client -- --check`, `cargo clippy -p sector0_client --all-targets -- -D warnings`, `cargo test -p sector0_client`, and live offscreen GPU screenshot/filmstrip inspection against `sector0_server`.

## Review Focus
1. **Reverse-Z depth destruction (`StoreOp::Discard` + `draw_gui` clear):** Every pass reading depth after `WorldPass::Forward` MUST bind `Sector0DepthCopy` (snapshotted in `WorldPass::Overlay`), never `ViewDepthStencilTexture`. (Pinned in Tasks 2, 4, 5, 6, 7.)
2. **Odd / resized viewports & zero-size minimization:** Window resize or non-multiple-of-16 dimensions (`1280×720`, `854×480`, `1×1`) must reallocate `Sector0DepthCopy`, `Sector0HdrTarget`, `EntityHeatTexture`, tile light grids, and Dual-Kawase bloom mip chains safely without division-by-zero or texture size mismatches. (Pinned in Tasks 2, 4, 7.)
3. **Superflat world ground-mist anchor (`y = -60`):** `groundMistBaseY` MUST anchor to `min(sea_level, smoothed_local_ground_y)` so `MCRS_WORLD_PRESET=flat` is never drowned in fog. (Pinned in Task 7.)
4. **Optics & `OFF` preset conflict matrix:** `OFF` bypasses HDR/shadows/atmosphere/bloom (restoring `DrawMask::ALL`), while `FLIR`/`NVG` suppress water reflections/atmosphere washout, tag vehicles + vanilla players (`targets[2].a < 0.5`), and preserve `concussion`/`uav_signal` ordering underneath crisp GUI. (Pinned in Tasks 1, 7.)
5. **Non-finite / degenerate network, sun, or light inputs:** `NaN`/infinite positions, sun vectors near horizon (`L.y < 0.16`), or `>256` lights must clamp deterministically without poisoning shadow matrices or GPU buffers. (Pinned in Tasks 3, 4, 7.)

---

### Task 1: Render Config, Presets (`OFF`/`LOW`/`MEDIUM`/`HIGH`), Optics Matrix, `F8`/`QuadCull` Guard & `DrawMask` Sync

**Files:**
- Create: `crates/sector0_client/src/render/mod.rs`
- Create: `crates/sector0_client/src/render/config.rs`
- Modify: `crates/sector0_client/src/lib.rs`
- Modify: `crates/sector0_client/src/main.rs`

**Interfaces:**
- Produces:
  - `Sector0ShaderPreset::{Off, Low, Medium, High}` with `next(self) -> Self`, `parse(&str) -> Option<Self>`, `as_str(self) -> &'static str`
  - `OpticsMode::{None, FlirWhiteHot, FlirBlackHot, Nvg}` with `parse(&str) -> Option<Self>`
  - `Sector0RenderConfig` Bevy `Resource` (`preset`, `optics`, `entity_shadows`, `water_reflections`, `sun_rays_and_weather`, `dynamic_lights`, `concussion_strength`, `medical_desat`, `uav_signal_noise`, `scope_dof_strength`)
  - `ResolvedRenderPlan` pure struct (`use_hdr_pipeline: bool`, `cascade_count: u32`, `max_spotlight_shadows: u32`, `max_dynamic_lights: u32`, `use_tiled_culling: bool`, `enable_godrays: bool`, `enable_water_pass: bool`, `enable_bloom: bool`, `enable_atmosphere: bool`, `disable_mcrs_translucent: bool`) via `Sector0RenderConfig::resolve(&self) -> ResolvedRenderPlan`
  - `Sector0RenderConfigPlugin` (`F8` cycle + `PostUpdate` `QuadCull(true)` guard + `DrawMask` translucent bit sync)

- [ ] **Step 1: Write failing unit tests in `crates/sector0_client/src/render/config.rs`**
  - `test_preset_cycle_and_parse`: cycles `Off -> Low -> Medium -> High -> Off` and parses case-insensitively.
  - `test_off_preset_bypasses_hdr_and_restores_mcrs_translucent`: `Off` + `OpticsMode::None` produces `use_hdr_pipeline == false`, `disable_mcrs_translucent == false`, `cascade_count == 0`, `enable_water_pass == false`.
  - `test_optics_matrix_suppresses_water_and_forces_pipeline_on_flir_nvg`: `FlirWhiteHot`/`Nvg` sets `enable_water_pass == false`, `enable_godrays == false`, while still allowing `Flir`/`Nvg` even when preset is `Off`.
  - `test_tier_budgets_match_spec`: `Low` (`32` lights, `0` cascades, no tiled culling), `Medium` (`128` lights, `1` cascade, `2` spot shadows, godrays+water), `High` (`256` lights, `2` cascades, `4` spot shadows, full features).
  - `test_non_finite_status_strengths_clamp_cleanly`: `NaN`/`Infinity`/`-5.0` clamp to `0.0..=1.0`.
- [ ] **Step 2: Run `cargo test -p sector0_client render::config` to verify FAIL.**
- [ ] **Step 3: Implement `crates/sector0_client/src/render/config.rs` and `crates/sector0_client/src/render/mod.rs`**, wire `F8` key handler, `QuadCull(true)` lock in `PostUpdate`, and `DrawMask` sync (clearing `DrawKind::Translucent` bit when `plan.disable_mcrs_translucent` is true, restoring `DrawMask::ALL` otherwise). Register in `lib.rs` and `main.rs`.
- [ ] **Step 4: Run `cargo test -p sector0_client render::config` and `cargo clippy -p sector0_client --all-targets -- -D warnings` to verify PASS.**
- [ ] **Step 5: Commit** (`feat(client): add shader presets, optics conflict matrix, F8 QuadCull guard, and DrawMask sync`).

---

### Task 2: Depth Snapshot (`WorldPass::Overlay`) + Unified GPU-Skinned `.geo.json` G-Buffer Writer (`WorldPass::Entities`) & `EntityHeatTexture`

**Files:**
- Create: `crates/sector0_client/src/render/depth_copy.rs`
- Create: `crates/sector0_client/src/render/geo_gbuffer.rs`
- Create: `crates/sector0_client/src/shaders/depth_copy.wgsl`
- Create: `crates/sector0_client/src/shaders/geo_gbuffer.wgsl`
- Modify: `crates/sector0_client/src/geo_mesh.rs` (export bone palette packing + `thermal_heat` bone classifier)
- Modify: `crates/sector0_client/src/render/mod.rs`, `crates/sector0_client/src/main.rs`

**Interfaces:**
- Consumes: `Sector0RenderConfig` (Task 1), `BakedGeoMesh` / `evaluate_bone_matrices` (`geo_mesh.rs`), `Sector0ClientWorldState` (`protocol_bridge.rs`), `mcrs_minecraft_render::{DeferredFrame, FrameView, GBUFFER_FORMATS, DEPTH_COMPARE, WorldPass}`
- Produces:
  - `Sector0DepthCopy` render-world `Resource` (`texture: wgpu::Texture`, `view: wgpu::TextureView`, `size: UVec2`, `ensure_size(&mut self, device: &wgpu::Device, size: UVec2)`)
  - `EntityHeatTarget` render-world `Resource` (`texture: wgpu::Texture`, `view: wgpu::TextureView`, `size: UVec2`, `R8Unorm`, cleared to `0.0` before `WorldPass::Entities`, written by `geo_gbuffer`)
  - `GpuGeoRegistry` render-world `Resource` (shared GPU vertex/index buffers + `StorageBuffer` of bone palettes + per-instance `GeoInstanceGpu` structs, reusable by `shadow_pass` in Task 3!)
  - `octahedral_encode_cpu(n: Vec3) -> [f32; 2]` and `octahedral_decode_cpu(e: [f32; 2]) -> Vec3` (matching `mcrs` `gbuffer_encode.wesl` for unit verification)

- [ ] **Step 1: Write failing unit tests in `crates/sector0_client/src/render/geo_gbuffer.rs` and `depth_copy.rs`**
  - `test_octahedral_roundtrip_matches_mcrs_precision`: cardinal + diagonal normals round-trip within `1e-3`.
  - `test_bone_palette_packing_handles_multiple_vehicles_and_caps_safely`: packs 3 vehicles with distinct `bone_offset`s, verifies non-overlapping offsets and finite matrices.
  - `test_classify_bone_thermal_heat_marks_engine_and_barrel_hot`: engine deck / barrel / exhaust bones score `>= 0.85`, hull armor scores `0.45..=0.75`.
  - `test_resize_dimensions_clamp_zero_to_one`: `UVec2::ZERO` clamps to `UVec2::ONE` without panic.
- [ ] **Step 2: Run `cargo test -p sector0_client geo_gbuffer` to verify FAIL.**
- [ ] **Step 3: Implement `depth_copy.wgsl` + `depth_copy.rs`** (runs in `WorldPass::Overlay`, copies `ViewDepthStencilTexture` via `@builtin(frag_depth)` into `Sector0DepthCopy` `Depth32Float`).
- [ ] **Step 4: Implement `geo_gbuffer.wgsl` + `geo_gbuffer.rs`**:
  - Extracts active `.geo.json` instances (vehicles, tracking previous frame's hull matrix per `vehicle_id` for screen-space motion vectors) into `GpuGeoRegistry` (`StorageBuffer` for bone matrices + `GeoInstanceGpu` storage buffer — eliminating the 64-vehicle uniform cap).
  - When `plan.use_hdr_pipeline`: renders during `WorldPass::Entities` into `DeferredFrame.targets[0..3]` (`albedo_ao`, `octahedral_encode(normal) + motion`, `sky/block light + entity flag`) AND renders `thermal_heat` into `EntityHeatTarget` (`R8Unorm`), using `ViewDepthStencilTexture` (`GreaterEqual`, `depth_write_enabled: true`).
  - When `!plan.use_hdr_pipeline` (`OFF` preset): falls back cleanly to forward draw onto `ViewTarget` `.after(WorldPass::Forward).before(mcrs_minecraft_gui_render::draw_gui)` using `Sector0DepthCopy`.
- [ ] **Step 5: Run `cargo test -p sector0_client` and `cargo clippy -p sector0_client --all-targets -- -D warnings` to verify PASS.**
- [ ] **Step 6: Commit** (`feat(client): add WorldPass::Overlay depth snapshot and unified .geo.json G-buffer + heat writer`).

---

### Task 3: Hardware Shadow Atlas — 2-Cascade Sun/Moon CSM + 4-Slot Dynamic Spotlight Shadows

**Files:**
- Create: `crates/sector0_client/src/render/shadow_pass.rs`
- Create: `crates/sector0_client/src/shaders/shadow_depth.wgsl`
- Modify: `crates/sector0_client/src/render/mod.rs`

**Interfaces:**
- Consumes: `Sector0RenderConfig` (Task 1), `GpuGeoRegistry` (Task 2), `FrameView`, active spotlight list (Task 4 interface `ShadowSpotlightInput { pos_rel: Vec3, dir: Vec3, cos_outer: f32, range: f32, exclude_caster_id: u32 }`), `mcrs_minecraft_client_world::ColumnStore` (for local solid-block occluders around active spotlights & Cascade 0).
- Produces:
  - `ShadowAtlasGpu` render-world `Resource` (`texture: wgpu::Texture`, `view: wgpu::TextureView`, `cmp_sampler: wgpu::Sampler`, `uniform_buffer: wgpu::Buffer`, `uniforms: ShadowAtlasUniforms`)
  - `ShadowAtlasUniforms` (`#[repr(C)]`, `sun_vp: [[[f32; 4]; 4]; 2]`, `sun_splits: [f32; 4]`, `spot_vp: [[[f32; 4]; 4]; 4]`, `spot_params: [[f32; 4]; 4]`, `atlas_flags: [u32; 4]`)
  - `build_texel_snapped_cascade_vp(cam_offset: Vec3, sun_dir: Vec3, radius_m: f32, tile_res: u32) -> Mat4`
  - `build_spotlight_vp(pos_rel: Vec3, dir: Vec3, outer_angle_rad: f32, range_m: f32) -> Mat4`
  - `select_shadow_spotlights(lights: &[ShadowSpotlightInput], max_slots: usize) -> Vec<ShadowSpotlightInput>`

- [ ] **Step 1: Write failing unit tests in `crates/sector0_client/src/render/shadow_pass.rs`**
  - `test_sun_direction_clamps_horizon_and_rejects_nan`: `Vec3::NAN` or `y = -0.5` clamps to finite vector with `y >= 0.16`.
  - `test_texel_snapped_cascade_matrix_eliminates_subtexel_jitter`: shifting `cam_offset` by `0.001 m` snaps translation to integer texel increments and keeps all matrix entries finite.
  - `test_spotlight_selection_prioritizes_closest_brightest_and_preserves_exclude_caster_id`: caps at `4` (HIGH) / `2` (MEDIUM), preserves `exclude_caster_id`.
  - `test_atlas_uv_bounds_maintain_one_texel_guard_margin`: cascade & spotlight UV rects stay strictly `>= 1 px` inside their tiles in `2048×1536`.
- [ ] **Step 2: Run `cargo test -p sector0_client shadow_pass` to verify FAIL.**
- [ ] **Step 3: Implement `shadow_depth.wgsl` + `shadow_pass.rs`**:
  - Single `D32Float` `2048×1536` depth atlas with 6 viewports (`[0..1024, 0..1024]` Cascade 0 `32 m`, `[1024..2048, 0..1024]` Cascade 1 `128 m`, `[i*512..(i+1)*512, 1024..1536]` Spotlight `i` for `0..4`).
  - Rasterizes `GpuGeoRegistry` meshes directly from GPU vertex/bone storage buffers (zero CPU triangle rebuilding!) + chunk-cached local solid-block occluder mesh (`<= 32 m` around camera / `<= 22 m` around active spotlights, rebuilt only on dirty columns) in `Core3dSystems::MainPass` `.before(WorldPass::Entities)`.
  - Clips vertices with `instance.caster_id == pass.exclude_caster_id` (`exclude_caster_id != 0`) so vehicle headlights / player flashlights never self-occlude.
- [ ] **Step 4: Run `cargo test -p sector0_client shadow_pass` and `cargo clippy -p sector0_client --all-targets -- -D warnings` to verify PASS.**
- [ ] **Step 5: Commit** (`feat(client): add GPU 2-cascade Sun CSM and 4-slot dynamic spotlight shadow atlas`).

---

### Task 4: Tiled Dynamic Lighting (256-Light Storage Buffer + Compute Cull) & `Rgba16Float` HDR Deferred Lighting Compositor

**Files:**
- Create: `crates/sector0_client/src/render/light_cluster.rs`
- Create: `crates/sector0_client/src/render/hdr_lighting.rs`
- Create: `crates/sector0_client/src/shaders/light_cull.wgsl`
- Create: `crates/sector0_client/src/shaders/hdr_lighting.wgsl`
- Modify: `crates/sector0_client/src/render/mod.rs`

**Interfaces:**
- Consumes: `Sector0RenderConfig` (Task 1), `Sector0DepthCopy` + `EntityHeatTarget` (Task 2), `ShadowAtlasGpu` (Task 3), `DeferredFrame`, `FrameView`, `Sector0ClientWorldState` (`protocol_bridge.rs`)
- Produces:
  - `MAX_DYNAMIC_LIGHTS: usize = 256`, `TILE_SIZE: u32 = 16`, `MAX_LIGHTS_PER_TILE: u32 = 32`
  - `DynamicLightGpu` (`#[repr(C)]`, `pos_radius: [f32; 4]`, `dir_cos_outer: [f32; 4]`, `color_intensity: [f32; 4]`, `cos_inner_shadow_flags: [f32; 4]`)
  - `Sector0DynamicLights` main-world `Resource` (accepts server-derived vehicle headlights, muzzle flashes, explosions, tracers, and QA test lights; produces `ShadowSpotlightInput` for Task 3!)
  - `Sector0HdrTarget` render-world `Resource` (`texture: wgpu::Texture`, `view: wgpu::TextureView`, `format: wgpu::TextureFormat::Rgba16Float`, `size: UVec2`)
  - `tile_grid_dims(viewport: UVec2) -> UVec2`

- [ ] **Step 1: Write failing unit tests in `crates/sector0_client/src/render/light_cluster.rs`**
  - `test_light_collector_caps_at_256_and_drops_non_finite`: injecting `300` lights + `NaN` radius light retains `<= 256` finite lights sorted by distance/intensity.
  - `test_tile_grid_dims_handles_odd_and_tiny_viewports`: `1280×720 -> (80, 45)`, `854×480 -> (54, 30)`, `1×1 -> (1, 1)`, `0×0 -> (1, 1)`.
  - `test_vehicle_headlights_generate_twin_spotlights_with_caster_id`: active vehicle emits twin front spotlights with `exclude_caster_id == vehicle_id`.
- [ ] **Step 2: Run `cargo test -p sector0_client light_cluster` to verify FAIL.**
- [ ] **Step 3: Implement `light_cull.wgsl` + `light_cluster.rs`**:
  - Extracts up to `256` lights into a `StorageBuffer`; runs a 16×16 compute shader (`light_cull.wgsl`) computing per-tile min/max depth from `Sector0DepthCopy` and binning intersecting point/spot lights into a `tile_light_indices` storage buffer (bypassed to direct 32-light loop on `LOW`).
- [ ] **Step 4: Implement `hdr_lighting.wgsl` + `hdr_lighting.rs`**:
  - Runs `.after(WorldPass::Forward).before(mcrs_minecraft_gui_render::draw_gui)` writing linear HDR into `Sector0HdrTarget` (`Rgba16Float`).
  - Sky pixels (`rev_depth == 0.0`): sample `ViewTarget`, linearize sRGB, boost sun disc luminance for HDR godrays/bloom.
  - Opaque world + `.geo.json` pixels: unpack `DeferredFrame.targets[0..3]` (`albedo_ao`, `octahedral_decode(normal)`, `sky/block light`), apply Sun/Moon directional lighting with hardware `sampler_comparison` 9-tap rotated Poisson PCF from `ShadowAtlasGpu` (2 cascades + smooth blend + cool sky bounce in shadow), add tiled dynamic lights (with spotlight shadow occlusion + volumetric beam raymarch for shadow-casting headlights/flashlights), and subtle wetness-gated specular glints.
- [ ] **Step 5: Run `cargo test -p sector0_client` and `cargo clippy -p sector0_client --all-targets -- -D warnings` to verify PASS.**
- [ ] **Step 6: Commit** (`feat(client): add 256-light tiled compute culling and Rgba16Float HDR deferred lighting pass`).

---

### Task 5: World-Space Reflective Pixel-Art Water Pass

**Files:**
- Create: `crates/sector0_client/src/render/water_pass.rs`
- Create: `crates/sector0_client/src/shaders/water_surface.wgsl`
- Modify: `crates/sector0_client/src/render/mod.rs`

**Interfaces:**
- Consumes: `Sector0RenderConfig` (Task 1), `Sector0DepthCopy` (Task 2), `Sector0HdrTarget` + `Sector0DynamicLights` (Task 4), `FrameView`, `mcrs_minecraft_client_world::ColumnStore`
- Produces:
  - `WaterQuad` & `extract_exposed_water_quads(section_is_water: &dyn Fn(i32, i32, i32) -> bool, section_is_air_above: &dyn Fn(i32, i32, i32) -> bool) -> Vec<WaterQuad>` (pure greedy mesher, testable without GPU!)
  - `Sector0WaterRenderPlugin` rendering cached water meshes into `Sector0HdrTarget` `.after(hdr_lighting).before(vfx_pass)` with `depth_write_enabled: false`, reverse-Z `GreaterEqual` against `Sector0DepthCopy`.

- [ ] **Step 1: Write failing unit tests in `crates/sector0_client/src/render/water_pass.rs`**
  - `test_greedy_water_merges_adjacent_exposed_surface_and_skips_submerged`: `4×4` water pool merges into `1` quad; water block with water directly above emits `0` quads; isolated blocks stay separate.
  - `test_water_pass_skipped_when_off_or_flir_nvg`: verifies `ResolvedRenderPlan::enable_water_pass == false` skips draw.
- [ ] **Step 2: Run `cargo test -p sector0_client water_pass` to verify FAIL.**
- [ ] **Step 3: Implement `water_surface.wgsl` + `water_pass.rs`**:
  - Chunk-section cached greedy exposed water-top meshes within tier radius (`LOW`: disabled, `MEDIUM`: `96 m`, `HIGH`: `160 m`), invalidated when columns change.
  - Pixel-art quantized animated wave ripples (`16 px/block` normal perturbation so water stays faithful to Minecraft's voxel style!), Fresnel sky/horizon reflection, sun specular glint, top dynamic light specular highlights, and depth-based shallow-water absorption reading `Sector0DepthCopy`.
- [ ] **Step 4: Run `cargo test -p sector0_client water_pass` and `cargo clippy -p sector0_client --all-targets -- -D warnings` to verify PASS.**
- [ ] **Step 5: Commit** (`feat(client): add chunk-cached reflective pixel-art water pass over Sector0HdrTarget`).

---

### Task 6: Deferred Screen-Space Decals & GPU-Instanced Soft Particles / Combat VFX

**Files:**
- Modify: `crates/sector0_client/src/protocol_bridge.rs` (track `ProjectileSpawn`, `ProjectileImpact`, `SmokeCloud`, `BlockDecalBatch`, `VehicleHitDecal`, `BlastWaveEvent`)
- Create: `crates/sector0_client/src/render/decal_pass.rs`
- Create: `crates/sector0_client/src/render/vfx_pass.rs`
- Create: `crates/sector0_client/src/shaders/decal.wgsl`
- Create: `crates/sector0_client/src/shaders/vfx_particle.wgsl`
- Modify: `crates/sector0_client/src/render/mod.rs`

**Interfaces:**
- Consumes: `Sector0DepthCopy` (Task 2), `DeferredFrame.targets[1]` (world normals for decal rejection), `Sector0HdrTarget` + `Sector0DynamicLights` (Task 4), `Sector0ServerEvent` (`protocol_bridge.rs`), `mcrs_minecraft_client_world::ColumnStore` (live voxel support checks!)
- Produces:
  - `DecalKind::{TrackMark, ScorchCrater, BulletHole, BloodDecal, ArmorHitDecal}`
  - `Sector0DecalStore` (`MAX_DECALS = 2048`, `push(...)`, `prune_unsupported(&mut self, is_solid: impl Fn(IVec3) -> bool)`)
  - `Sector0VfxPool` (`MAX_PARTICLES = 16_384`, `spawn_muzzle_blast`, `spawn_explosion`, `spawn_smoke_cloud`, `spawn_tracer`, `step(dt, is_solid)`)
  - `Sector0DecalPassPlugin` (`.after(hdr_lighting).before(water_pass)`) & `Sector0VfxPassPlugin` (`.after(water_pass).before(post_chain)`)

- [ ] **Step 1: Write failing unit tests in `decal_pass.rs`, `vfx_pass.rs`, and `protocol_bridge.rs`**
  - `test_decal_pruning_removes_floating_decals_over_craters`: places ground decals on solid blocks, flips block to air (simulating explosion crater), calls `prune_unsupported`, asserts floating decals are removed while supported decals survive.
  - `test_vfx_pool_enforces_16384_cap_and_finite_physics`: spawns `20_000` particles, steps with `dt = 0.016` and `dt = f32::NAN`, asserts active count `<= 16_384`, all positions/velocities finite, and dirt clods settle on solid floor.
  - `test_protocol_bridge_tracks_smoke_blast_and_projectile_events`: verifies `SmokeCloud`, `BlastWaveEvent`, and `ProjectileImpact` trigger client VFX/light/decal queues cleanly.
- [ ] **Step 2: Run `cargo test -p sector0_client decal_pass vfx_pass` to verify FAIL.**
- [ ] **Step 3: Implement `decal.wgsl` + `decal_pass.rs`**:
  - Draws instanced OBB unit cubes projecting procedural pixel-art decal atlas tiles onto `Sector0DepthCopy` reconstructed world position; rejects pixels with `dot(gbuffer_normal, decal_up) < 0.45` (no stretching on vertical cliffs); writes directly into `Sector0HdrTarget` (zero Z-fighting).
- [ ] **Step 4: Implement `vfx_particle.wgsl` + `vfx_pass.rs`**:
  - Single GPU-instanced billboard + voxel-clod draw call (`StorageBuffer` of `ParticleInstanceGpu`, procedural 16×16 pixelated smoke/fire/spark/ring sprite atlas generated at startup with `FilterMode::Nearest`).
  - Soft-particle depth fade against `Sector0DepthCopy`; HDR emissive output (`> 1.5–4.0`) for fireballs, muzzle flashes, sparks, and tracers so bloom picks them up naturally; feeds transient flash/explosion lights into `Sector0DynamicLights`.
- [ ] **Step 5: Run `cargo test -p sector0_client` and `cargo clippy -p sector0_client --all-targets -- -D warnings` to verify PASS.**
- [ ] **Step 6: Commit** (`feat(client): add deferred depth-projected decals and GPU-instanced soft combat VFX`).

---

### Task 7: Living Atmosphere, Godrays, HDR Dual-Kawase Bloom, Optics (`FLIR`/`NVG`/Status) & ACES Tonemap

**Files:**
- Create: `crates/sector0_client/src/render/atmosphere.rs`
- Create: `crates/sector0_client/src/render/post_chain.rs`
- Create: `crates/sector0_client/src/shaders/godrays.wgsl`
- Create: `crates/sector0_client/src/shaders/atmosphere.wgsl`
- Create: `crates/sector0_client/src/shaders/bloom.wgsl`
- Create: `crates/sector0_client/src/shaders/post_final.wgsl`
- Modify: `crates/sector0_client/src/render/mod.rs`, `crates/sector0_client/src/main.rs` (retire spike `post_process.rs` once replaced by `post_chain.rs`)

**Interfaces:**
- Consumes: `Sector0RenderConfig` (Task 1), `Sector0DepthCopy` + `EntityHeatTarget` (Task 2), `Sector0HdrTarget` (Task 4), `DeferredFrame.targets[1..2]` (`targets[2].a < 0.5` tags vanilla `mcrs` player entities as warm in FLIR!), `mcrs_minecraft_dimension_environment::environment::WeatherLevel`
- Produces:
  - `Sector0AtmosphereState` (`sun_dir`, `sun_color`, `sky_horizon`, `rain_level`, `thunder_level`, `wetness`, `ground_mist_base_y`, `combat_haze`, `blast_dust_veil`, `shock_rings: Vec<ShockRing>` capped at `4`)
  - `compute_ground_mist_base_y(sea_level: f32, local_ground_y: Option<f32>) -> f32`
  - `bloom_mip_sizes(base: UVec2, levels: usize) -> Vec<UVec2>`
  - `Sector0PostChainPlugin` running `.after(vfx_pass).before(mcrs_minecraft_gui_render::draw_gui)`

- [ ] **Step 1: Write failing unit tests in `crates/sector0_client/src/render/atmosphere.rs` and `post_chain.rs`**
  - `test_superflat_ground_mist_anchors_to_minus_60`: `sea_level = 63.0`, `local_ground_y = Some(-60.0)` → returns `-60.0` (never drowns superflat world in valley mist).
  - `test_shock_ring_cap_and_expiry`: pushing `6` rings keeps `<= 4` newest; stepping past lifetime removes expired rings.
  - `test_nan_weather_and_sun_inputs_clamp_to_safe_defaults`: `NaN` rain/thunder/sun produces finite `AtmosphereUniforms`.
  - `test_bloom_mip_sizes_handle_odd_and_tiny_viewports`: `1280×720` → `[(640,360), (320,180), (160,90), (80,45)]`; `3×2` → all dimensions `>= 1`.
- [ ] **Step 2: Run `cargo test -p sector0_client atmosphere post_chain` to verify FAIL.**
- [ ] **Step 3: Implement `atmosphere.rs`, `godrays.wgsl`, `atmosphere.wgsl`, `bloom.wgsl`, `post_final.wgsl`, and `post_chain.rs`**:
  - Half-res `godrays.wgsl` (with `viewZ > 1.25 m` foreground weapon guard, enabled on `MEDIUM`/`HIGH`).
  - `atmosphere.wgsl` (height fog using `ground_mist_base_y`, Mie scattering, rain/lightning response, combat haze, 4 depth-guarded shockwave refraction rings).
  - True HDR Dual-Kawase bloom (`bloom.wgsl`: `extract` luma `> 1.0` → 4× `down` → 4× `up` in `Rgba16Float`).
  - `post_final.wgsl`: deterministic order — composite HDR + bloom → `FLIR` (`EntityHeatTarget` + `targets[2].a < 0.5` warm vanilla entities, white-hot / black-hot) or `NVG` (P43 green + grain) → `concussion` → `weapon_fx` (scope DoF hook) → `medical_fx` → `uav_signal` → ACES Filmic Tonemap → write to `ViewTarget` **before `mcrs_minecraft_gui_render::draw_gui`**!
  - Remove superseded spike `crates/sector0_client/src/post_process.rs` and `crates/sector0_client/src/vehicle_render.rs` cleanly.
- [ ] **Step 4: Run `cargo test -p sector0_client` and `cargo clippy -p sector0_client --all-targets -- -D warnings` to verify PASS.**
- [ ] **Step 5: Commit** (`feat(client): add living atmosphere, godrays, HDR Dual-Kawase bloom, FLIR/NVG/status chain, and ACES tonemap`).

---

### Task 8: QA Filmstrip, GPU Pass Timestamps (`wgpu::QuerySet`), Live GPU Verification & Independent Review

**Files:**
- Modify: `crates/sector0_client/src/qa_bridge.rs` (add `set_preset`, `set_optics`, `spawn_test_lights`, `trigger_blast`, `filmstrip`, GPU pass timing report)
- Create: `crates/sector0_client/src/render/gpu_timers.rs` (`wgpu::QuerySet` timestamp queries for Shadow, G-Buffer, DepthCopy, LightCull, HdrLighting, Water, Decals, VFX, Post)
- Modify: `crates/sector0_client/src/render/mod.rs`

**Interfaces:**
- Consumes: `Sector0RenderConfig` (Task 1), `Sector0DynamicLights` (Task 4), `Sector0DecalStore` + `Sector0VfxPool` (Task 6), `Sector0AtmosphereState` (Task 7)
- Produces:
  - `GpuPassTimings` main-world `Resource` (rolling EMA milliseconds per pass + total GPU frame ms)
  - QA bridge JSON commands: `set_preset`, `set_optics`, `spawn_test_lights`, `trigger_blast`, `filmstrip { path, frames, interval_ms }`, plus extended `state` metrics

- [ ] **Step 1: Write unit tests in `gpu_timers.rs` & `qa_bridge.rs`** verifying timestamp-to-ms conversion (zero/wraparound safe, NaN-free) and QA JSON command deserialization for all new ops.
- [ ] **Step 2: Implement `gpu_timers.rs` and extend `qa_bridge.rs`.**
- [ ] **Step 3: Run full code verification:**
  - `cargo fmt --package sector0_client -- --check`
  - `cargo clippy -p sector0_client --all-targets -- -D warnings`
  - `cargo test -p sector0_client`
  - `cargo build -p sector0_client --bin sector0_client --release` (measure release build + real FPS!)
- [ ] **Step 4: Run live offscreen GPU verification against `sector0_server` (`MCRS_WORLD=flat`, `1280×720`) and inspect EVERY rendered PNG via `read_file`:**
  1. **Preset comparison (`OFF` vs `LOW` vs `MEDIUM` vs `HIGH`)**: Abrams + T-90M + brick wall + grass + sky + crisp crosshair/chat on top.
  2. **Shadows & Dynamic Lighting**: Sun CSM shadow from Abrams hull/turret/barrel onto grass + brick wall; nighttime test with twin headlights + test lights casting shadows without self-occlusion.
  3. **Explosion + HDR Bloom + Soft Particles + Decals (`filmstrip`)**: `trigger_blast` near Abrams producing fiery HDR bloom, expanding shockwave ring, smoke plume, ground scorch decal, and zero `abrupt_jump` / artifacts.
  4. **Optics (`FLIR_WHOT` & `NVG`)**: hot Abrams engine deck/barrel glowing white-hot against cool terrain, crisp crosshair/chat above optics.
  5. **Performance Benchmark (`--release`):** record per-pass GPU milliseconds, FPS, and RAM.
- [ ] **Step 5: Dispatch an independent code-review subagent** over the entire `spike/rust-client` diff (checking zero-fork compliance, no panics, reverse-Z depth safety, shader UB, and test coverage), fix any valid findings, re-verify, and commit.
