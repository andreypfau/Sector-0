# Sector-0 Realistic Light-Reactive Entity Shadows & Scope DoF Implementation Plan

> **For agentic workers:** Execute inline task-by-task using TDD (`test -> fail -> implement -> pass`) and verify live on GPU via `sector0-qa` + `qa_filmstrip`. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Implement a 3-tile offscreen Entity Shadow Atlas (`Sun/Moon` + `Dyn0` + `Dyn1` dynamic lights) casting realistic silhouette shadows for 1P/3P players (with weapons, attachments, Sector-0 equipment, and vanilla held items), tanks/vehicles, and drones/UAVs across terrain, walls, stairs, and neighboring vehicles — including full volumetric & surface headlight beam occlusion — plus stronger 3D scope peripheral DoF blur.

**Architecture:** Pre-register a fixed `1536×1024` `R32_FLOAT` color texture (`sector0:textures/effect/vfx/shadow_atlas.png`) before `PostChain.load()` with a companion `D32_FLOAT` depth texture. Collect camera-relative shadow triangles tagged with `casterId` for all in-range players, vehicles, drones, ragdolls, and local spotlight wall occluders during `COLLECT_SUBMITS`, rasterize 3 viewports (`1024²` Sun/Moon ortho, `512²` Dyn0, `512²` Dyn1) once per frame before `s0_dynamic_light`, and sample via `MainDepth` in `s0_dynamic_light.fsh` and `s0_atmosphere.fsh` using a sibling `Sector0ShadowData` (`16 * vec4`) UBO.

**Tech Stack:** Java 25, Minecraft `26.4-snapshot-7` (RenderPearl), Fabric Loader + Mixin, GLSL 330, JOML, JUnit 5, `sector0-qa` + `qa_filmstrip`.

**Spec:** [2026-12-10-sector0-dynamic-entity-shadows-design.md](file:///f:/mine_wars/Sector-0/docs/superpowers/specs/2026-12-10-sector0-dynamic-entity-shadows-design.md)

## Global Constraints
- Never resize `Sector0ShaderBridge.UBO_VEC4_COUNT` (`57` vec4 = `912` bytes) or `Sector0AtmosphereBridge.UBO_VEC4_COUNT` (`16` vec4 = `256` bytes).
- Never override `assets/minecraft/shaders/core/*` or `assets/minecraft/post_effect/*`.
- Strict pixel-art / voxel Minecraft aesthetic; zero conflicts with `FLIR`, `NVG`, `UAV`, `Strategic`, `Iris`, or `OFF`.
- Verify every live GPU result with `sector0-qa` + `qa_filmstrip` and stop all QA processes afterward.

## Review Focus
1. **PostChain missing/closed texture crash:** Atlas MUST be registered under `sector0:textures/effect/vfx/shadow_atlas.png` before `GameRenderer.preparePostEffects()` and re-verified after `F3+T` reloads.
2. **Vehicle/1P self-occlusion on headlights & flashlights:** `ownerEntityId` exclusion MUST clip owner vertices during `Dyn0`/`Dyn1` while keeping `excludeCasterId = 0` for `Sun`.
3. **1P own shadow missing head/weapon or shifted backward:** 1P local player shadow MUST anchor at real feet `(px - camX, py - camY, pz - camZ)` with full 11 bones including head, arms, helmet, and held rifle/item even when `showFirstPersonBody` is false.
4. **OpenGL vs Vulkan depth convention:** Offscreen pass MUST use standard-Z `LESS_THAN_OR_EQUAL` (`clear = 1.0`) with `isZZeroToOne()` passed to JOML and linear `[0..1]` depth (`lc.w / farM` for perspective) written to `R32_FLOAT`.
5. **Cross-tile PCF bleed:** Shader UV clamps MUST stay `1 px` inside each atlas tile (`[0..2/3]`, `[2/3..1, 0..0.5]`, `[2/3..1, 0.5..1]`).

---

### Task 1: Boost 3D Scope Peripheral DoF Blur
**Files:**
- Modify: `client/src/main/resources/assets/sector0/shaders/post/s0_weapon_fx.fsh`
- Test: `client/src/test/java/com/sector0/client/render/Sector0ShadowTest.java` (verified alongside shaders)

- [ ] Upgrade peripheral DoF outside 3D scope ocular (`rScope > lensR * 1.04`, depth-guarded `centerZ > 1.25` & `tapZ > 1.25`) to a 12-tap dual-ring optical bokeh (`4` inner at `0.52 * bokehR` + `8` outer at `1.0 * bokehR`), raising `blurMix` cap from `0.45` to `0.78` (`clamp(scopeDof * 1.35, 0.0, 0.78) * outerMask`) and widening `bokehR` so out-of-scope periphery looks noticeably smoother and more cinematic while keeping the scope body & reticle razor-sharp.

### Task 2: Shadow Config Toggle, `Sector0ShadowBridge` (UBO + Light Selection), `Sector0ShadowCollector` (Geometry + Vanilla Items) & Unit Tests
**Files:**
- Create: `client/src/main/java/com/sector0/client/render/Sector0ShadowCollector.java`
- Create: `client/src/main/java/com/sector0/client/render/Sector0ShadowBridge.java`
- Modify: `client/src/main/java/com/sector0/client/render/Sector0ShaderConfig.java`
- Modify: `client/src/main/java/com/sector0/client/ui/Sector0ShadersScreen.java`
- Modify: `client/src/main/java/com/sector0/client/render/Sector0ShaderBridge.java` (add `ownerEntityId` on `PackedLight`, getters `packedLightCount()`/`packedLight(i)`, include `entityShadowsEnabled` in `resolveActivePostEffect`)
- Modify: `client/src/main/java/com/sector0/client/render/HeadlightProjector.java` (pass `ownerEntityId` for vehicle headlights & flashlights)
- Modify: `client/src/test/java/com/sector0/client/render/Sector0AtmosphereTest.java` (update independent toggle test for 5th toggle)
- Create: `client/src/test/java/com/sector0/client/render/Sector0ShadowTest.java`

- [ ] Write `Sector0ShadowTest` first (RED) covering UBO sizes (`57 / 16 / 16`), texel-snapped ortho stability, horizon clamp `L.y >= 0.16`, dynamic light prioritization + `ownerEntityId` preservation, `OpticsProfile` suppression, `Sector0ShadowCollector` box / GeoModel / vanilla held items (`BlockItem`, sword/tool, shield, bow, torch/generic), and `cinema_*.json` shadow wiring.
- [ ] Implement `Sector0ShadowCollector`, `Sector0ShadowBridge`, config/UI toggle, and `Sector0ShaderBridge` `ownerEntityId` + light accessors until `Sector0ShadowTest` & `Sector0AtmosphereTest` compile and pass (GREEN).

### Task 3: Offscreen 3-Tile Shadow Atlas Renderer (`Sector0ShadowRenderer`), GLSL Shadow Raster Shaders & Lifecycle Mixins
**Files:**
- Create: `client/src/main/resources/assets/sector0/shaders/core/shadow_depth.vsh`
- Create: `client/src/main/resources/assets/sector0/shaders/core/shadow_depth.fsh`
- Create: `client/src/main/java/com/sector0/client/render/Sector0ShadowRenderer.java`
- Create: `client/src/main/java/com/sector0/client/mixin/EntityRendererMixin.java` (suppress vanilla circular player blob shadow within shadow range)
- Modify: `client/src/main/java/com/sector0/client/mixin/GameRendererMixin.java` (pre-register shadow atlas at `preparePostEffects` HEAD)
- Modify: `client/src/main/java/com/sector0/client/mixin/PostPassMixin.java` (render atlas once per frame & bind/detach `Sector0ShadowData` UBO)
- Modify: `client/src/main/resources/sector0.mixins.json` (register `EntityRendererMixin`)
- Modify: `client/src/main/java/com/sector0/client/Sector0ClientMod.java` (close shadow resources on client stop)

- [ ] Implement `shadow_depth.vsh` / `shadow_depth.fsh` (`in vec3 Position; in float CasterId;` + `layout(std140) uniform ShadowPassData { mat4 LightVp; vec4 DepthParams; vec4 LightDir; };`).
- [ ] Implement `Sector0ShadowRenderer`: pre-register `1536×1024` `R32_FLOAT` texture under `sector0:textures/effect/vfx/shadow_atlas.png` + companion `D32_FLOAT` depth texture, single-pass 3-viewport rasterization (`1024²` Sun/Moon + `512²` Dyn0 + `512²` Dyn1), local spotlight solid-block occluder scan (`<= 22 m`, capped `1,200` faces), and `shouldSuppressVanillaPlayerBlobShadow(distSq)`.

### Task 4: Wire All Entity Shadow Casters (1P/3P Players + Weapons + Gear + Items, Vehicles/Tanks, Drones/UAVs, Ragdolls)
**Files:**
- Modify: `client/src/main/java/com/sector0/client/render/ArticulatedPlayerRenderer.java` (expose `emitPlayerShadows(...)` iterating nearby `level.players()`, emitting full 11-bone local 1P & remote 3P skeletons + vanilla armor + GearWorldRenderer + WeaponWorldRenderer + EquipmentWorldRenderer + vanilla held items)
- Modify: `client/src/main/java/com/sector0/client/weapon/WeaponWorldRenderer.java` (add `emitPreparedWeaponToShadow(...)` emitting rifle + all docked attachments)
- Modify: `client/src/main/java/com/sector0/client/gear/GearWorldRenderer.java` (add `emitPlayerGearToShadow(...)`)
- Modify: `client/src/main/java/com/sector0/client/radio/EquipmentWorldRenderer.java` (add `emitHeldEquipmentToShadow(...)`)
- Modify: `client/src/main/java/com/sector0/client/render/Sector0WorldRenderer.java` (call `beginFrame`, emit vehicles pre-frustum-cull & detached turrets with `casterId = vehicleId`, pass `vehicleId` / `-playerId` into `HeadlightProjector`, invoke `ArticulatedPlayerRenderer.emitPlayerShadows`)
- Modify: `client/src/main/java/com/sector0/client/uav/UavWorldRenderer.java` (emit flying UAVs + payloads + launchers into shadow collector)
- Modify: `client/src/main/java/com/sector0/client/vfx/Sector0VfxRenderer.java` (emit nearby ragdoll boxes into shadow collector)

### Task 5: Integrate Shadow Map Sampling into `s0_dynamic_light.fsh`, `s0_atmosphere.fsh`, and `cinema_low/medium/high.json`
**Files:**
- Modify: `client/src/main/resources/assets/sector0/shaders/post/s0_dynamic_light.fsh`
- Modify: `client/src/main/resources/assets/sector0/shaders/post/s0_atmosphere.fsh`
- Modify: `client/src/main/resources/assets/sector0/post_effect/cinema_low.json`
- Modify: `client/src/main/resources/assets/sector0/post_effect/cinema_medium.json`
- Modify: `client/src/main/resources/assets/sector0/post_effect/cinema_high.json`

- [ ] Wire `ShadowAtlas` `TextureInput` (`"location": "sector0:vfx/shadow_atlas"`, `1536×1024`, `bilinear: false`) and `Sector0ShadowData` (`16 * vec4`) into `s0_dynamic_light` and `s0_atmosphere` passes in all 3 `cinema_*.json` chains.
- [ ] Implement rotated Poisson PCF sampling in `s0_dynamic_light.fsh` (occluding both direct/specular lighting AND volumetric beam raymarch steps for `Dyn0`/`Dyn1`) and in `s0_atmosphere.fsh` (sun/moon directional shadows with normal/slope bias, outer-edge fade, cool sky bounce in shadow, independent of `sunRaysAndWeather`).

### Task 6: Unit Tests, Build & Comprehensive Live GPU `qa_filmstrip` Verification + Polish
- [ ] Run Gradle unit tests + `.\gradlew.bat jar --no-daemon`.
- [ ] Run live `sector0-qa` + `qa_filmstrip` covering:
  1. 1P own shadow & 3P player shadows (rifle with optic, vanilla block, radio; standing / crouch / prone; noon & sunset climbing brick wall; zero vanilla circular blob shadow).
  2. Tank/Abrams rotating turret & barrel shadow + flying UAV/drone shadow across ground and tank armor.
  3. Nighttime Abrams twin headlights ON: player standing directly in front of headlights blocking both volumetric beam & casting twin intersecting shadows onto ground/wall behind them; 2nd tank blocking headlights.
  4. 3D magnified scope ADS peripheral DoF blur (verifying stronger smooth blur outside scope lens, razor-sharp scope & target inside lens).
  5. Rain softening, indoor bunker suppression, Tank FLIR/NVG/OFF clean yield, 0 GLSL/OpenGL errors in `client.log`.
- [ ] Stop all QA clients & servers (`qa_list_instances` empty).
