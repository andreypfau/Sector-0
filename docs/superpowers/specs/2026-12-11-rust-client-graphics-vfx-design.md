# Sector-0 Native Rust Client Architecture & Graphics / Shaders / VFX Design

**Date:** 2026-12-11
**Branch:** `spike/rust-client` (worktree `.worktrees/spike-rust-client`)
**Status:** Finalized (incorporating independent builder review; builder calls marked explicitly for user confirmation)
**Spike Baseline:** Commit `b5be721` (`crates/sector0_client` verified live on RTX 5060 Ti Vulkan against `sector0_server` with zero `mcrs` fork)

---

## 1. Intent & Why

Sector-0's server (`crates/sector0_server`) and all pure simulation crates (`sector0_data`, `sector0_protocol`, `sector0_vehicle_physics`, `sector0_ballistics`, `sector0_medical`, `sector0_destruct`, `sector0_weapons`, `sector0_radio`) are already written in Rust on top of `PfauLabs/mcrs`. Meanwhile, the current Java/Fabric client (`client/`, ~148k LOC, 24 mixins, 14 GLSL 330 shaders) suffers from:

- **Rust ↔ Java lockstep duplication** (~15–20k LOC of duplicated wire codecs, `.geo.json` parsing, `decoBit` logic, turret physics, and armor penetration preview).
- **OpenGL 3.3 / Mojang rendering bottlenecks:** CPU-rebuilt `VertexConsumer` geometry per frame, 8-bit `Rgba8` post-processing target (pseudo-HDR bloom), screen-space depth-derivative normal reconstruction (`dFdx`/`dFdy` artifacts), 16-light `std140` UBO ceiling, and mixin fragility across Minecraft snapshots.
- **Audio & secondary physics limits:** OpenAL mixin workarounds (`SoundEngineMixin`, `ChannelMixin`) and JVM GC pauses under heavy combat VFX/ragdolls.

**Goal of the migration:** Build a native Rust client (`crates/sector0_client`) on `PfauLabs/mcrs` (`rev = 0a84dab`, **zero fork**) that shares Sector-0's Rust simulation crates directly, strips unneeded vanilla Minecraft subsystems (food, mob spawning/AI, vanilla regen/combat), and **visibly surpasses** the Java client in visual fidelity, lighting, shadows, VFX density, and frame pacing while strictly preserving Sector-0's pixel-art / voxel aesthetic.

**Execution order:** Establish the whole-client crate/module architecture up front, then build **Slice 1 (Graphics, Shaders, Shadows & VFX)** first so the GPU foundation and visual ceiling are proven before porting gameplay slices (Vehicles → Infantry/Weapons → Tactical/UI). The Java client remains fully operational against `sector0_server` throughout the migration.

---

## 2. Goals, Non-Goals & Anti-Goals

### Goals
1. **Zero-fork `mcrs` integration:** Consume `PfauLabs/mcrs` (`rev = 0a84dab7ddbb3b2763d9673f8f84b671002da808`) strictly via public Bevy ECS plugins, `PlayTable`, `WorldPass`, `DeferredFrame.targets`, `FrameView`, `ViewDepthStencilTexture`, and `ViewTarget`.
2. **True HDR (`Rgba16Float`) Deferred Lighting & Post-Processing:** Upgrade all 14 existing Java shaders (`s0_dynamic_light`, `s0_atmosphere`, `s0_godrays`, `s0_bloom_extract`, `s0_kawase_{down,up}`, `s0_concussion`, `s0_medical_fx`, `s0_weapon_fx`, `s0_uav_signal`, `shadow_depth`, `water_surface`, plus `FLIR`/`NVG`) into a unified WGSL pipeline over `mcrs`'s G-buffer.
3. **Unified GPU `.geo.json` Renderer:** Bake Bedrock `.geo.json` models once into GPU vertex/index buffers (`bone_id`, `deco_bit`, `heat_tag`) and animate via GPU skinning + storage/dynamic buffers; write directly into `DeferredFrame.targets` during `WorldPass::Entities` so terrain and Sector-0 entities share shadows, normals, AO, and lighting.
4. **Modern Lighting & Shadows:** Break the 16-light UBO limit via a storage-buffer tiled/clustered light list (up to 256 dynamic lights) and replace the CPU triangle collector with hardware GPU Cascaded Shadow Maps (Sun/Moon CSM) + Dynamic Spotlight Shadow Atlas (up to 4 headlights/flashlights with `caster_id` self-occlusion exclusion and hardware `sampler_comparison` PCF).
5. **GPU-Instanced VFX & Deferred Decals:** Soft particles (smoke, muzzle blast, explosions, embers, rain/dust motes, shockwaves, tracers) and depth-projected deferred decals (track marks, craters/scorch, blood, bullet holes) with zero Z-fighting and zero floating decals over craters.
6. **Live Server-Driven Verification:** All Slice 1 visuals respond to real `sector0_server` packets (`VehicleSpawn`/`VehicleState`/`VehicleDespawn`, `ProjectileSpawn`/`ProjectileImpact`, `SmokeCloud`, `BlockDecalBatch`, `VehicleHitDecal`, `BlastWaveEvent`, vanilla weather/time packets) plus QA test triggers, and are verified visually via the Windows TCP QA bridge (`qa_bridge.rs`) with before/after, preset, and filmstrip screenshots.
   - *(Builder call — Scope 2A):* Slice 1 wires live protocol/rendering for **vehicles, projectiles/tracers, smoke/blasts, and decals** (plus tagging vanilla `mcrs` player entities as warm in FLIR via `DeferredFrame.targets[2].a < 0.5`). `TurretDetach` kinematics stay in Slice 2, 1P/3P articulated infantry in Slice 3, and `UavSpawn`/`UavStateBatch` in Slice 4, while `geo_mesh`/`geo_gbuffer` remain fully generic for all `.geo.json` models.

### Non-Goals (Deferred to Slices 2–4)
- Interactive tank driving/turret mouse control, seat entry/exit, and vehicle HUD (Slice 2 — Vehicles).
- 1P/3P articulated infantry hands/body, firearm ADS/recoil, and PiP optical scope secondary camera (Slice 3 — Infantry & Weapons).
- Full 664-clip spatial `kira` audio mixer, `rapier3d` ragdolls, UAV mission screen, artillery map (`egui`), radio/EW UI, and creative inventory (Slice 4 — Audio/Physics/Tactical UI).
- Replacing Mojang's base terrain textures from `minecraft.jar` (remains standard `mcrs` asset loader during migration).
- Mojang online-mode authentication / encryption.

### Anti-Goals (Failure even if technically working)
- **Forking `mcrs` internals** without an explicit RFD.
- **Photorealistic / smooth-shaded look** that violates Sector-0's pixel-art / voxel identity (all textures MUST use `FilterMode::Nearest`; no high-poly smooth meshes or glossy plastic PBR).
- **Floating decals or broken reverse-Z depth** (models clipping through walls, decals floating over craters, or 1P depth guard missing).
- **Slowing down `sector0_server` builds:** `sector0_client` MUST stay excluded from `default-members` in root `Cargo.toml`.
- **Panics in library code:** `sector0_client` MUST enforce `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic))]` and finite-float validation on all network/uniform inputs.

---

## 3. Whole-Client Architecture (Slices 1–4 Blueprint)

```
crates/
  sector0_data/             # Shared: .geo.json, VehicleSpec, WeaponSpec, UavSpec, deco bits
  sector0_protocol/         # Shared: sector0:v1 wire codec (zero Java duplication)
  sector0_vehicle_physics/  # Shared: vehicle & detached turret physics
  sector0_ballistics/       # Shared: ballistics & armor penetration preview
  sector0_medical/          # Shared: medical state rules
  sector0_destruct/         # Shared: crater/destruction rules
  sector0_weapons/          # Shared: firearm state & recoil rules
  sector0_radio/            # Shared: radio/EW rules
  sector0_server/           # Server binary on PfauLabs/mcrs
  sector0_client/           # Native Rust client binary on PfauLabs/mcrs + wgpu 30
    src/
      main.rs               # CLI, Bevy App assembly (no vanilla food/mob/health/death plugins)
      protocol_bridge.rs    # PlayTable custom_payload hook + Sector0ClientWorldState
      audio.rs              # kira 0.12 audio backend (expanded in Slice 4)
      qa_bridge.rs          # Windows localhost TCP JSON QA bridge + screenshot/metrics/filmstrip
      render/
        mod.rs              # Sector0RenderPlugin, presets (OFF/LOW/MEDIUM/HIGH), toggles, F8
        geo_mesh.rs         # Unified .geo.json GPU baker (vehicles, weapons, ordnance, UAVs, armor)
        geo_gbuffer.rs      # WorldPass::Entities G-buffer writer (GPU skinning + dynamic/storage mats)
        shadow_pass.rs      # Sun/Moon 2-cascade CSM + 4-slot Dynamic Spotlight Shadow Atlas (wgpu depth)
        light_cluster.rs    # Dynamic light collector (up to 256 lights) + compute/tiled culling buffer
        hdr_lighting.rs     # Rgba16Float HDR deferred lighting over DeferredFrame.targets + shadows
        water_pass.rs       # World-space reflective/ripple pixel-art water (reverse-Z, depthWrite=false)
        decal_pass.rs       # Deferred screen-space decals (tracks, scorch, holes, blood) over Depth32Float
        vfx_pass.rs         # GPU-instanced soft particles (smoke, blasts, tracers, sparks, embers, rain)
        post_chain.rs       # HDR post chain: godrays -> atmosphere -> Dual-Kawase bloom -> FLIR/NVG ->
                            #   concussion -> weapon_fx -> medical_fx -> uav_signal -> ACES tonemap
      shaders/              # Pure WGSL modules (embedded via include_str!)
```

### Subsystem Technology Choices (Builder Calls — Confirmed for Slices 1–4)
- **3D Rendering & Post-Processing:** Direct `wgpu 30` pipelines inside Bevy 0.20 `Core3d` (not `bevy_pbr`, because `mcrs_minecraft_render` owns the voxel deferred pipeline).
- **Audio (Slice 4, baseline already wired in spike):** `kira 0.12` (mixer buses + LowPass/Reverb filters for concussion/cabin/radio + 3D spatial tracks + `.ogg`).
- **Client Secondary Physics (Slice 4):** `rapier3d` for ragdolls, casings, and debris (deterministic vehicle/turret/ballistics stay in shared `sector0_*` crates).
- **UI (Slices 2–4):** `bevy_egui` (or lightweight `egui-wgpu` pass if `bevy_egui` lags Bevy 0.20) for complex screens (artillery map, UAV planner, medical screen, shader settings), plus direct `wgpu` 2D quads / `mcrs_minecraft_gui_render` for combat HUD & reticles.

### Migration Milestones
- **Slice 1 (This Design):** Full GPU/HDR/Shadow/Atmosphere/Water/VFX/Decal graphics foundation + unified `.geo.json` G-buffer renderer + shader presets/QA benchmark.
- **Slice 2:** Playable vehicles (Abrams/T-90M/wheeled) — controls, cameras, tracks/wheels, combat HUD, vehicle audio.
- **Slice 3:** Infantry & weapons — 1P/3P articulated body, firearms, ADS + PiP scope camera, parkour/posture, medical HUD.
- **Slice 4:** Tactical systems & cutover — UAVs, artillery map, radio/EW, full `kira` + `rapier3d`, creative inventory, deprecate Java client.

---

## 4. Approaches Considered for Slice 1 (Graphics & VFX)

### Approach A — Custom HDR Deferred Compositor over `mcrs` Public G-Buffer *(Selected)*
- `.geo.json` models write into `mcrs`'s existing `DeferredFrame.targets[0..3]` (`albedo_ao`, `normal_motion`, `light`) during `WorldPass::Entities`.
- A dedicated `Rgba16Float` HDR render target runs after `WorldPass::Forward`: it reconstructs opaque world + entity pixels from `DeferredFrame.targets` + `Depth32Float` with unified CSM shadows, 256-light dynamic lighting, deferred decals, water reflections, and GPU soft particles, while cleanly compositing `mcrs`'s sky/clouds and translucent glass/water from `ViewTarget`.
- A true HDR WGSL post-processing chain (`godrays` → `atmosphere` → `Dual-Kawase bloom` → `FLIR/NVG` → `concussion` → `weapon_fx` → `medical_fx` → `uav_signal` → `ACES tonemap`) writes the final frame into `ViewTarget`.
- **Trade-offs:** Slightly higher initial complexity (~400 lines for the HDR compositor + transparency boundary), requires updating one WGSL header (`gbuffer_read.wgsl`) if upstream `mcrs` ever changes its 3-target G-buffer packing. In return: true HDR bloom, exact world normals (zero depth-derivative stair-stepping), unified terrain+entity shadows and lighting, ready motion vectors, clean FLIR/NVG, and **zero fork of `mcrs`**.

### Approach B — Forward `.geo.json` + 8-Bit Screen-Space Post-Processing over `ViewTarget` *(Rejected)*
- Leave `mcrs` lighting terrain into 8-bit `ViewTarget`, draw `.geo.json` forward after `WorldPass::Forward`, and apply all lights/shadows/bloom in 8-bit screen space (mirroring the Java client).
- **Why rejected:** Keeps the exact Java limitations the user wants to transcend (pseudo-HDR 8-bit bloom, separate terrain vs entity lighting, no unified G-buffer normals/heat tags for FLIR and shadows).

---

## 5. Detailed Design — Slice 1 (Graphics, Shaders, Shadows & VFX)

### 5.1 Render Schedule Integration (`Core3d`, Zero `mcrs` Fork)

`mcrs_minecraft_render` executes `WorldPass` in strict chain order inside `Core3dSystems::MainPass`:
`Upload → Cull → Opaque → Occlusion → OpaqueSecond → Entities → Lighting → Overlay → Forward (ends with present -> ViewTarget)`.
Immediately after `WorldPass::Forward`, `mcrs_minecraft_gui_render::draw_gui` runs inside `Core3dSystems::MainPass`, draws crosshair/chat/screens onto `ViewTarget`, and clears `ViewDepthStencilTexture` to `0.0`. In addition, `WorldPass::Forward` binds `ViewDepthStencilTexture` with `StoreOp::Discard`, invalidating depth after `Forward`.

To keep **zero fork of `mcrs`** while preserving exact reverse-Z depth and crisp GUI above post-processing, Sector-0 hooks into `Core3d` at five clean points:

| Pass | Schedule Position | Inputs | Outputs |
|---|---|---|---|
| **1. Shadow Raster** (`shadow_pass`) | `Core3dSystems::MainPass`, `.before(WorldPass::Entities)` | GPU-baked `.geo.json` meshes (vehicles in Slice 1; generic for later slices) + local solid-block occluders around active spotlights | `ShadowAtlas` (`D32Float`: 2-cascade Sun/Moon CSM `2048×1024` + 4-slot Dynamic Spotlight tiles `512×512` each, total `2048×1536`) |
| **2. Entity G-Buffer** (`geo_gbuffer`) | `WorldPass::Entities` (when preset != `OFF`; forward fallback after `WorldPass::Forward` when `OFF`) | Baked `.geo.json` meshes, bone matrix storage buffer, `deco_mask`, `thermal_heat` | Writes directly to `DeferredFrame.targets[0..3]` (`GBUFFER_FORMATS`) + `ViewDepthStencilTexture` (`GreaterEqual`, reverse-Z) + `EntityHeatTexture` (`R8Unorm`) |
| **3. Depth Snapshot** (`depth_copy`) | `WorldPass::Overlay` (strictly before `WorldPass::Forward` discards depth!) | `ViewDepthStencilTexture` (`DepthOnly`) | `Sector0DepthCopy` (`Depth32Float`, full-res copy written via fullscreen `@builtin(frag_depth)` shader so later passes get BOTH hardware depth testing AND valid `texture_depth_2d` sampling) |
| **4. HDR Scene Compositor** (`hdr_lighting` → `decal_pass` → `water_pass` → `vfx_pass`) | `Core3dSystems::MainPass`, `.after(WorldPass::Forward).before(mcrs_minecraft_gui_render::draw_gui)` | `DeferredFrame.targets[0..3]`, `Sector0DepthCopy`, `ViewTarget` (for `mcrs` sky/clouds), `ShadowAtlas`, `LightBuffer` (up to 256 lights), `AtmosphereUniforms` | `Sector0HdrTarget` (`Rgba16Float` full-res linear HDR color) |
| **5. HDR Post Chain** (`post_chain`) | `Core3dSystems::MainPass`, `.after(vfx_pass).before(mcrs_minecraft_gui_render::draw_gui)` | `Sector0HdrTarget`, `Sector0DepthCopy`, `DeferredFrame.targets[1..2]`, `EntityHeatTexture` | Writes final LDR tonemapped frame to `ViewTarget` strictly **before** `draw_gui` so crosshair, chat, and screens stay razor-sharp on top |

#### Handling Sky, Clouds & Translucent Terrain (`mcrs` Interop Contract)
- **Sky & Clouds (`rev_depth == 0.0`):** `mcrs`'s `WorldPass::Lighting` + `present` already rendered sky, sun disc, stars, and volumetric clouds into `ViewTarget`. Where `Sector0DepthCopy == 0.0`, `hdr_lighting` samples `ViewTarget`, converts sRGB → linear, boosts bright sun disc regions into HDR range for godrays/bloom, and outputs to `Sector0HdrTarget`.
- **Translucent Terrain (water, stained glass, ice) *(Builder call — Option 1A)*:** In `mcrs` `0a84dab`, `DeferredFrame.targets[2].a` is `TERRAIN_MARK = 1.0` for all opaque terrain and `0.0` for vanilla entities (never a translucent mask); translucent blocks are blended into private `frame.world` and presented to `ViewTarget` with `alpha = 1.0`. Under strict `no-fork`:
  - When HDR presets (`LOW`/`MEDIUM`/`HIGH`) are active, `sector0_client` disables `mcrs`'s vanilla translucent layer via `DrawMask` (keeping opaque + cutout terrain), renders exposed water via our dedicated pixel-art `water_pass` (Fresnel reflections, sky tint, specular glints, ripples, `depthWrite = false`, reverse-Z against `Sector0DepthCopy`), and restores full `DrawMask::ALL` when preset is `OFF`.
  - Non-water translucent blocks (stained glass / ice) are handled by a dedicated follow-up translucent pass (`translucent_pass`) using `mcrs_minecraft_render::draw_layer_group` (scheduled as the final polish task of Slice 1 / early Slice 2 so `worlds/novodonbass` windows remain visible in HDR).
- **Preset `OFF` Bypass:** When `Sector0ShaderPreset::Off`, `DrawMask` stays `DrawMask::ALL`, `geo_gbuffer` falls back to forward rendering onto `ViewTarget` before `draw_gui`, and `hdr_lighting`/`post_chain` skip completely except when a critical gameplay optics/status mode (`FLIR`/`NVG`/`concussion`/`uav_signal`) is explicitly active.
- **Hotkey `F8` vs `mcrs` `QuadCull`:** `mcrs_minecraft_client::ClientTerrainPlugin` binds `KeyCode::F8` to toggle `mcrs_minecraft_render::QuadCull`. To preserve Sector-0's `F8` shader-preset hotkey ([AGENTS.md](file:///f:/mine_wars/Sector-0/AGENTS.md#L30)) without forking `mcrs`, `sector0_client` forces `QuadCull(true)` in `PostUpdate` so `F8` cycles presets cleanly without toggling terrain culling or skewing benchmarks.

### 5.2 Unified `.geo.json` G-Buffer Renderer (`geo_mesh.rs`, `geo_gbuffer.rs`)

- **One pipeline for all Sector-0 3D models:** Vehicles (`assets/vehicles/*`), detached turrets, ordnance/projectiles, UAVs, and (in Slices 2–3) weapons/gear/3P soldiers all share `BakedGeoMesh` + `GeoVertex` (`pos`, `normal`, `uv`, `bone_idx`, `deco_bit`).
- **GPU Skinning via Storage Buffer:** Replace the spike's fixed 64-slot uniform buffer with a `StorageBuffer` of `mat4x4<f32>` bone palettes + a per-instance descriptor (`hull_from_model`, `prev_hull_from_model` for motion vectors, `bone_offset`, `deco_mask: [u32; 2]`, `thermal_heat: f32`, `caster_id: u32`). Supports hundreds of entities in a single instanced/multi-draw pass.
- **Exact `mcrs` G-Buffer Packing:** `geo_gbuffer.wgsl` encodes world-space normals using `mcrs_minecraft_render::GBUFFER_ENCODE_WGSL` (`octahedral_encode`), writes pixel-art albedo (`FilterMode::Nearest`) + AO (`1.0`) to `targets[0]`, encoded normal + motion vector to `targets[1]`, and local voxel sky/block light sampled at the entity's position (plus `thermal_heat` in an auxiliary tag / R8 entity-heat texture for FLIR!) to `targets[2]`.
- **Thermal / FLIR Metadata (`EntityHeatTexture`, `R8Unorm`):** Rendered simultaneously (or via a lightweight 4th/side pass when FLIR is active) storing heat signature `[0..1]` per pixel: hot tank engine decks/barrels/exhausts (`0.85–1.0`), active vehicles (`0.45–0.75`), soldiers/fires/explosions (`0.8–1.0`), cold terrain (`0.05–0.25`). Gives true military thermal imaging instead of brightness-inversion hacks.

### 5.3 Hardware Shadow Maps (`shadow_pass.rs`)

- **Sun/Moon 2-Cascade CSM (`2048×1024` region: two `1024×1024` cascades):**
  - Cascade 0: tight `0–32 m` around camera (razor-sharp tank, barrel, bustle-rack, and player shadows).
  - Cascade 1: `32–128 m` medium range (distant vehicles, buildings, UAVs).
  - Texel-snapped orthographic projection matrices (eliminates shadow swimming when moving) + horizon clamp `sun_dir.y >= 0.16`.
  - Casters: all GPU-baked `.geo.json` models (using the same vertex/index buffers + bone storage buffer — zero CPU triangle collection!) plus a chunk-cached local opaque terrain shadow mesh within Cascade 0/1 radius (`<= 64 m` around camera, rebuilt only when dirty chunks change).
- **Dynamic Spotlight Shadow Atlas (`4 × 512×512` tiles = `2048×512`):**
  - Supports up to **4 simultaneous shadow-casting dynamic spotlights** (e.g., two Abrams twin headlights + two tactical flashlights, prioritized by intensity & proximity to camera).
  - Each tile carries `exclude_caster_id: u32` so a vehicle's own headlights or a player's flashlight never self-occlude, while occluding against all other vehicles, players, and nearby solid blocks.
  - Sampled in `hdr_lighting.wgsl` with hardware `sampler_comparison` + 9-tap rotated Poisson PCF and strict 1-texel inner UV clamp to prevent cross-tile bleed.

### 5.4 Clustered / Tiled Dynamic Lighting (`light_cluster.rs`, `hdr_lighting.wgsl`)

- **Light Capacity:** `StorageBuffer` holding up to **256 active lights** per frame (`pos_rel`, `radius`, `dir`, `cos_inner`, `cos_outer`, `color_hdr`, `intensity`, `flags`, `shadow_tile_idx: i32`).
- **Light Sources (Server-Driven + Local):**
  - Vehicle headlights & interior/warning lights (from `VehicleState` / `VehicleSpec`).
  - Projectile muzzle flashes, tracer glows, explosion fireballs, burning smoke/fires (from `ProjectileSpawn`, `ProjectileImpact`, `BlastWaveEvent`, `SmokeCloud`).
  - Lightning flashes (from vanilla weather/lightning packets) and QA/debug lights (`qa_bridge` command for live testing).
- **Tiled Compute Culling (16×16 screen tiles):** A small WGSL compute pass bins the 256 lights against per-tile min/max depth from `Depth32Float` (built in the same compute dispatch!), outputting a compact per-tile light index list. On `LOW` preset or minimal GPU path, falls back cleanly to a capped direct loop (`32` nearest lights).
- **Shading Model (Pixel-Art / Voxel Faithful):**
  - Combines `mcrs` voxel block/sky light (`targets[2]`) with directional Sun/Moon + CSM shadow + cool sky bounce in shadow + tiled dynamic lights (diffuse + subtle wetness-gated specular glints) + volumetric spotlight cones (occluded by the Spotlight Shadow Atlas!).

### 5.5 Deferred Decals (`decal_pass.rs`) & GPU Soft Particles (`vfx_pass.rs`)

- **Deferred Screen-Space Decals:**
  - Types: `TrackMark`, `ScorchCrater`, `BulletHole`, `BloodDecal`, `ArmorHitDecal` (driven by server `BlockDecalBatch`, `VehicleHitDecal`, `ProjectileImpact`, and vehicle movement).
  - Rendered as oriented bounding boxes (OBBs) projecting pixel-art decal textures from an atlas onto `Depth32Float` + G-buffer normals (`targets[1]`), rejecting steep normal mismatch (`dot < 0.45`) and **re-checking live voxel support** on chunk updates so decals never float over freshly blasted craters (preserving [AGENTS.md](file:///f:/mine_wars/Sector-0/AGENTS.md#L31)).
- **GPU-Instanced Soft Particles & VFX:**
  - Single instanced `wgpu` billboard + voxel-cube particle pool (cap: `16,384` active instances, zero per-frame heap allocations) supporting:
    - Semi-pixelated smoke plumes (`SmokeCloud`), muzzle blasts (`ProjectileSpawn`), explosion fireballs & shockwave rings (`ProjectileImpact` / `BlastWaveEvent`), tracer streaks, sparks, voxel dirt clods (with gravity + voxel floor bounce), and weather/ambient dust motes & rain streaks.
  - **Soft depth fade** against `Depth32Float` so smoke/fire never hard-clips into terrain or tank hulls.
  - Emissive particles write values `> 1.0` into `Sector0HdrTarget` so explosions, muzzle flashes, and tracers naturally trigger true HDR bloom.

### 5.6 Living Atmosphere, Water & HDR Post-Processing Chain (`water_pass.rs`, `post_chain.rs`)

Strict deterministic execution order (matching Java's conflict-free optics contract):

1. **Water Surface (`water_pass.rs`):** Chunk-cached greedy exposed water-top mesh with animated pixel-art normal ripples, Fresnel sky/sun reflection, dynamic light specular glints, `depthWrite = false`, reverse-Z `GreaterEqual`. Disabled when `water_reflections == false` or `FLIR`/`NVG` active.
2. **Godrays (`s0_godrays.wgsl`, half-res, `MEDIUM`/`HIGH`):** Volumetric sun shafts with `viewZ > 1.25 m` foreground weapon guard.
3. **Living Atmosphere (`s0_atmosphere.wgsl`):** Height fog anchored to `groundMistBaseY = min(sea_level, smoothed_local_ground_y)` (superflat `-60` safe!), Mie sun scattering, weather rain/snow/wetness/thunder lightning response, combat haze + blast dust veil, and depth-guarded shockwave air refraction (up to 4 simultaneous rings).
4. **True HDR Dual-Kawase Bloom (`s0_bloom_extract` → 4× `kawase_down` → 4× `kawase_up`, `Rgba16Float`):** Thresholded on linear HDR luminance `> 1.0` — only real bright sources (sun, explosions, muzzle flashes, headlights, tracers) bloom cleanly without washing out daytime grass.
5. **Optics & Status Chain (strict order):**
   - `FLIR` (white-hot / black-hot thermal using `EntityHeatTexture` + subtle scanlines/noise) or `NVG` (P43 phosphor green amplification + grain), yielding/attenuating atmosphere & bloom cleanly;
   - `concussion` (chromatic aberration + radial blur + blast dust veil);
   - `weapon_fx` (scope peripheral bokeh DoF + suppression vignette, wired and ready for Slice 3);
   - `medical_fx` (blood loss desaturation / pain pulse);
   - `uav_signal` (analog/digital static, scanlines, EW jamming bars — strictly last before tonemap);
   - **ACES Filmic Tonemap + sRGB encode → `ViewTarget`**.

### 5.7 Presets, Toggles & QA Verification Hooks

- **Presets (`F8` cycle + QA bridge `set_preset`):**
  - `OFF`: Minimal forward render, no HDR/shadows/atmosphere/bloom (only critical status/optics).
  - `LOW`: HDR lighting + 32 dynamic lights + basic atmosphere + bloom (no CSM/godrays/water reflections).
  - `MEDIUM`: 1-cascade Sun shadow + 2 spotlight shadows + tiled 128 lights + atmosphere + godrays + bloom + water.
  - `HIGH`: 2-cascade CSM (`2048×1024`) + 4 spotlight shadows + tiled 256 lights + full atmosphere/godrays/water/soft particles/deferred decals/bloom.
- **Independent Toggles:** `entity_shadows`, `water_reflections`, `sun_rays_and_weather`, `dynamic_lights`, `optics_mode` (`NONE | FLIR_WHOT | FLIR_BHOT | NVG`), `concussion`, `medical_fx`, `uav_signal`.
- **QA Verification Upgrades (`qa_bridge.rs`):**
  - Add `set_preset`, `set_optics`, `spawn_test_lights`, `trigger_blast`, `filmstrip` (captures N sequential frames at fixed interval and stitches a PNG contact sheet — matching Sector-0's mandatory filmstrip verification discipline), and GPU pass timestamps from `wgpu::QuerySet` (`TIMESTAMP_QUERY` is already enabled!) so we get exact **per-pass GPU milliseconds** (Shadow, G-Buffer, HDR Lighting, Decals, VFX, Bloom, Post) on RTX 5060 Ti.

---

## 6. What's Left to the Builder

The builder has full discretion over:
- Exact internal WGSL helper layout, bind group caching strategy, and staging buffer sizing.
- Exact voxel chunk shadow mesh dirty-tracking cache size and LRU eviction policy.
- Exact particle sprite atlas packing and deterministic procedural pixel-art fallback textures when an asset is missing.
- Exact `egui` integration timing (Slice 1 needs only `F8` hotkey + QA JSON controls; full interactive settings UI arrives with `egui` in Slice 2/4).
- Exact unit test granularity beyond the mandatory invariant tests (finite-float guards, reverse-Z depth math, texel-snapped CSM matrices, superflat `groundMistBaseY`, tiled light culling math, decal voxel-support check, preset/optics conflict matrix, and zero-panic clippy lint).
