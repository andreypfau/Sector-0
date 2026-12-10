# Sector-0 Realistic Light-Reactive Entity Shadows — Design Spec

**Date:** 2026-12-10  
**Scope:** Client-side realistic silhouette shadow casting for characters (1P own body + 3P players + held weapons/attachments + Sector-0 equipment/gear + vanilla items), drones/UAVs, tanks, and vehicles in Minecraft `26.4-snapshot-7` (RenderPearl), reacting dynamically to celestial light (sun/moon), weather/sky exposure, AND dynamic combat lights (vehicle headlights, tactical flashlights, explosions, burning wrecks) — including full body/vehicle light occlusion when standing in front of headlights.

---

## 1. Intent & Goals

### Why
Our Living Vanilla+ shader pipeline added directional sunlight, godrays, reflections, weather, and dynamic headlights/explosions, but entities still lack grounded silhouette shadows: players still rely on Minecraft's flat circular blob shadow, vehicles/tanks/drones cast no directional shadow onto terrain/walls/other tanks, and standing in front of active tank headlights does not block the beam or project the character's silhouette behind them.

### Goals
1. **True 3D Silhouette Shadows** draped naturally over flat ground, slopes, stairs, slabs, craters, vertical walls, roofs, water, and neighboring vehicles/tanks.
2. **Full Caster Coverage:**
   - **Players (3P peers, F5, AND 1P local player own shadow):** Full 11-bone articulated skeleton (`ArticulatedSkeleton11`) including head, helmet/NVG, plate carrier/backpack, posture (standing, crouching, prone/crawling, rolling, parkour, downed), **held firearms + every mounted attachment** (optics, suppressors, magazines, lasers, grips), **Sector-0 equipment/medical/grenade/radio/UAV-controller items**, and **vanilla held items** (blocks, tools/swords/shields/bows/generic items).
   - **Vehicles & Tanks:** Articulated chassis, rotating turret, elevating/recoiling gun barrel, RCWS, roadwheels, open cab doors, rocket pods, and detached turrets.
   - **Drones / UAVs:** All 5 flying UAV models (FPV quad, Mavic, Lancet X-wing, Shahed delta wing, Puma fixed-wing), suspended ordnance payloads/drops, and ground launchers.
   - **Ragdolls & NPCs:** Articulated ragdoll cuboids (`RagdollNpcManager`) when nearby.
3. **Light-Reactive Behavior:**
   - **Sun & Moon:** Direction, length, and tint track live `Sector0AtmosphereState` (`SunDirElev`); long crisp shadows at dawn/sunset, tight overhead shadows at noon, cool subtle shadows under moonlight, softened/faded in rain/snow/overcast, and automatically suppressed indoors (`skyExposure01 -> 0`).
   - **Dynamic Light Occlusion (Headlights, Flashlights, Explosions, Fires):** Standing or parking in front of active headlights/flashlights/blasts **blocks both surface illumination AND the volumetric beam** (`s0_dynamic_light.fsh`) and projects the blocker's moving silhouette onto surfaces behind it. Twin tank headlights cast authentic intersecting twin shadows (umbra + penumbra).
4. **Zero-Conflict Compatibility:**
   - Zero overrides of vanilla `assets/minecraft/shaders/core/*` or `assets/minecraft/post_effect/*`.
   - Automatically suppressed in `OFF`, `Iris`, `FLIR`, `NVG`, `UAV` sensor feeds, and `Strategic` artillery camera (via existing `OpticsProfile`).
   - Replaces Minecraft's circular player blob shadow cleanly when Sector-0 shadows are active (and restores vanilla blob shadow when `OFF` / Iris / shadows disabled).
   - Dedicated user toggle **"Тени персонажей и техники"** in `Sector0ShaderConfig` / `Sector0ShadersScreen` (default `true`).

### Non-Goals & Anti-Goals
- **Non-Goal:** Full world-wide terrain chunk shadow mapping (re-rendering 20,000 chunk sections per frame would blow the frame budget and conflict with Iris/vanilla chunk lightmaps). Only **local solid-block occluders** inside the narrow dynamic spotlight frustums (`<= 28 m`) are included so walls also stop headlights cleanly alongside entities.
- **Anti-Goals:**
  - Never break `Sector0ShaderBridge.UBO_VEC4_COUNT` (`57` vec4 = `912` bytes) or `Sector0AtmosphereBridge.UBO_VEC4_COUNT` (`16` vec4 = `256` bytes).
  - Never show a headless 1P local player shadow (in 1st person, camera hides own head, but the shadow pass MUST emit the full 11-bone body + head + weapon/item!).
  - Never let a vehicle's own hull/bumpers self-shadow its own headlight lens or create shadow acne stripes across the ground/walls.
  - Never flicker/shimmer when the camera moves (texel-snapped orthographic sun projection + slope-scaled depth bias).

---

## 2. Approaches Considered

| Approach | Summary | Trade-offs | Decision |
|---|---|---|---|
| **1. Offscreen 3-Tile Entity Shadow Atlas + Deferred Receiver** | Render collected 3D entity silhouettes into one offscreen `TextureTarget` (`R32_FLOAT` color depth + `D32_FLOAT` hardware Z) split into 3 viewports (`Sun/Moon`, `Dyn0`, `Dyn1`), then sample via `MainDepth`-reconstructed `posRel` in `s0_dynamic_light.fsh` & `s0_atmosphere.fsh`. | Handles ground, walls, stairs, hills, craters, roofs, and vehicle-on-vehicle shadows; natively occludes headlight beams + volumetric shafts; ~0.3–0.6 ms GPU cost; requires texel snapping & normal/slope bias tuning. | **Selected (user approved)** |
| **2. Planar Ground-Projected Silhouettes** | Flatten entity geometry onto `y = groundY + ε` using a planar projection matrix. | Cheap (~0.1 ms), but clips/floats on walls, stairs, hills, craters, and cannot cast drone shadows across rooftops/tanks or block headlight beams cleanly. | Rejected |

---

## 3. Architecture & Technical Design

### 3.1 Single 3-Tile Shadow Atlas (Pre-Registered `GpuTexture` Pair + `TextureManager`)

Using MC `26.4-snapshot-7` RenderPearl APIs (`GpuDevice.createTexture`, `GpuFormat.R32_FLOAT`, `GpuFormat.D32_FLOAT`, `RenderPassLayout.simple(...)`, `RenderPass.setViewport`, `TextureResources`, `PostChainConfig.TextureInput`), `Sector0ShadowRenderer` owns **one** persistent offscreen `1536 × 1024` color/depth texture pair (NOT `TextureTarget`, avoiding double-close conflicts with `TextureManager`):

- **Exact Path & Lifecycle (MC 26.4 `PostChain` Contract):**
  - `PostChain.createPass()` rewrites `PostChainConfig.TextureInput.location()` via `location.withPath(p -> "textures/effect/" + p + ".png")`. Therefore `cinema_low/medium/high.json` declare `"location": "sector0:vfx/shadow_atlas"` and `Sector0ShadowRenderer.ensureRegistered(TextureManager)` registers the `R32_FLOAT` `TextureResources` (`FilterMode.NEAREST`, clamp-to-edge) under **`sector0:textures/effect/vfx/shadow_atlas.png`**.
  - `GameRendererMixin` invokes `Sector0ShadowRenderer.ensureRegistered(minecraft.getTextureManager())` at `@At("HEAD")` of `GameRenderer.preparePostEffects()` (BEFORE `ShaderManager.getPostChain()` / `PostChain.load()` caches `TextureHandle` references), and re-checks texture validity after `F3+T` resource reloads so `PostPass$TextureInput` never holds a closed or missing texture.
  - `TextureManager` owns closing the color `TextureResources`; `Sector0ShadowRenderer` separately owns and closes the companion `D32_FLOAT` depth texture/view.

- **Fixed `1536 × 1024` 3-Tile Square Layout (Zero PostChain Reload Across Tiers):**
  - **Sun/Moon Tile (square `1024 × 1024`):** viewport `x = 0, y = 0, w = 1024, h = 1024` -> UV rect `[0.0 .. 2/3, 0.0 .. 1.0]`.
  - **Dyn0 Tile (square `512 × 512`):** viewport `x = 1024, y = 0, w = 512, h = 512` -> UV rect `[2/3 .. 1.0, 0.0 .. 0.5]`.
  - **Dyn1 Tile (square `512 × 512`):** viewport `x = 1024, y = 512, w = 512, h = 512` -> UV rect `[2/3 .. 1.0, 0.5 .. 1.0]`.
- **Backend-Independent Depth Convention (OpenGL & Vulkan):**
  - The offscreen shadow pass uses **standard-Z** `D32_FLOAT` (`CompareOp.LESS_THAN_OR_EQUAL`, cleared to `1.0`) with `zZeroToOne = RenderSystem.getDevice().deviceInfo().isZZeroToOne()` passed to JOML `ortho`/`perspective` so hardware Z-sorting works identically on OpenGL (`[-1..1]`) and Vulkan (`[0..1]`).
  - Separately from `gl_Position`, `sector0:core/shadow_depth.vsh` passes **normalized linear depth `vLinearDepth` in `[0..1]`** (`0.0 = near`, `1.0 = far`):
    - Ortho Sun/Moon tile: `(dot(posRel - orthoCenterRel, -lightDir) + halfDepthSpan) / sunDepthSpanM`.
    - Perspective Dyn0/Dyn1 tiles: `clip.w / farM` (true linear view-space depth along the light axis, NOT post-projection `clip.z / farM`).
  - `sector0:core/shadow_depth.fsh` writes `fragColor = vec4(vLinearDepth, 0.0, 0.0, 1.0)` into `R32_FLOAT` (cleared to `1.0f`).
  - Sampling `ShadowAtlasSampler` (`R32_FLOAT`, `FilterMode.NEAREST` + manual rotated Poisson PCF) is 100% portable across OpenGL 3.3 / RenderPearl drivers.

| Tier | Sun Coverage (`sunHalfExtentM`) | Sun PCF Taps | Shadowed Dynamic Lights | Dyn PCF Taps |
|---|---|---|---|---|
| `OFF` | disabled | 0 | 0 | 0 |
| `LOW` | `±26 m` | 4-tap | 1 (`Dyn0`) | 1-tap |
| `MEDIUM` | `±36 m` | 5-tap Poisson | 2 (`Dyn0`, `Dyn1`) | 4-tap Poisson |
| `HIGH` | `±48 m` | 9-tap Poisson | 2 (`Dyn0`, `Dyn1`) | 9-tap Poisson |

### 3.2 Dedicated `Sector0ShadowData` Sibling UBO (Zero Regression to Existing UBOs)

`Sector0ShadowBridge` provides a new **`Sector0ShadowData` (`16 * vec4 = 256` bytes `std140`)** UBO bound in `PostPassMixin` alongside `Sector0ShaderData` (`57 vec4`) and `Sector0AtmosphereData` (`16 vec4`):

```glsl
layout(std140) uniform Sector0ShadowData {
    vec4 SunVp0;         // col 0 of Sun/Moon camera-relative LightVP (maps posRel -> NDC [-1..1] xy, [0..1] z)
    vec4 SunVp1;         // col 1
    vec4 SunVp2;         // col 2
    vec4 SunVp3;         // col 3
    vec4 Dyn0Vp0;        // col 0 of Dyn0 camera-relative LightVP
    vec4 Dyn0Vp1;
    vec4 Dyn0Vp2;
    vec4 Dyn0Vp3;
    vec4 Dyn1Vp0;        // col 0 of Dyn1 camera-relative LightVP
    vec4 Dyn1Vp1;
    vec4 Dyn1Vp2;
    vec4 Dyn1Vp3;
    vec4 ShadowMeta0;    // x=sunShadowStrength [0..1], y=sunSoftnessPx, z=sunCasterFadeDistM, w=pcfMode (0=off,1=low,2=med,3=high)
    vec4 ShadowMeta1;    // x=dyn0LightSlot (-1 if unused), y=dyn1LightSlot (-1 if unused), z=dyn0FarM, w=dyn1FarM
    vec4 ShadowMeta2;    // x=invAtlasW, y=invAtlasH, z=sunHalfExtentM, w=sunDepthSpanM
    vec4 ShadowMeta3;    // xyz=sunShadowLightDir (normalized toward light), w=moonWeight01
};
```

### 3.3 Shadow Light Selection & Matrices

1. **Sun / Moon Orthographic Tile (`SunVp`):**
   - Light direction `L` = dominant celestial vector from `Sector0AtmosphereState` (sun when `sunElevation >= -0.24`, moon otherwise).
   - **Elevation clamp for projection stability:** clamp `L.y >= 0.16f` (`~9°` minimum shadow projection angle) so ultra-grazing horizon shadows stay long and dramatic (`~6×` height!) without stretching to infinity or clipping out of the ortho box.
   - **Coverage (`sunHalfExtentM`):** `26 m` (`LOW`), `36 m` (`MEDIUM`), `48 m` (`HIGH`); depth span `[-64 m .. +96 m]` (`sunDepthSpanM = 160 m`) so high-flying drones up to `~90 m` overhead still cast shadows onto the ground!
   - **Texel Snapping (Anti-Shimmer):** Snap the orthographic center in world-space light coordinates `(wx, wy, wz)` to exact integer multiples of `(2 * sunHalfExtentM) / 1024.0`, then subtract `camPos` so `SunVp` operates directly on camera-relative `posRel` with **zero sub-texel crawl** when walking or turning!
   - **Strength & Softness:**
     - `sunShadowStrength`: modulated by `skyExposure01` (vanishes indoors!), weather overcast (`1.0 - liquidRain * 0.72 - thunder * 0.20 - snow * 0.50`), twilight fade near horizon crossing (`sunElev` crossing `-0.24`), and moonlight attenuation (`0.38` strength under full moon vs `0.62` daylight).
     - `sunSoftnessPx`: `1.2` px in clear direct sunlight -> widens up to `2.8` px in rain/overcast/moonlight for soft realistic penumbras.

2. **Dynamic Light Tiles (`Dyn0`, `Dyn1`):**
   - After `Sector0ShaderBridge` sorts the active frame lights into slots `0..15`, `Sector0ShadowRenderer` selects up to **2** shadow-casting slots (on `LOW`: 1 slot; on `MEDIUM`/`HIGH`: 2 slots) ranked by `intensity * proximityScore * spotBonus`:
     - **Spotlights (`cosOuter > -1.5` — Tank/Truck Headlights & Player Tactical Flashlights):**
       - Perspective matrix positioned at `lightPosRel`, looking along `lightDir`, vertical & horizontal FOV `= 2 * acos(cosOuter) + 12°` margin (clamped `[35°, 115°]`), `near = 0.25 m`, `far = rangeM`.
       - Because Abrams/vehicles submit separate left & right headlights, **both headlights naturally claim `Dyn0` and `Dyn1`**, producing authentic **twin intersecting shadows** when a player, drone, or another vehicle steps in front of the headlights!
     - **Point Lights (`cosOuter <= -1.5` — Close Explosions, Burning Wrecks, Blowout Jets, Fires within `30 m`):**
       - Aim a `110°` wide-angle perspective frustum from `lightPosRel` toward the camera focus point `(cam + forward * 4 m)` (clamped if camera is right on top of the light), `near = 0.25 m`, `far = rangeM`, so nearby blasts/fires cast real dramatic shadows of characters and vehicles in view!
   - **Per-Caster Owner Exclusion (`ownerEntityId`, Zero Vehicle/1P Self-Occlusion):**
     - `Sector0ShaderBridge.PackedLight` carries `int ownerEntityId` (`0` = none/world; positive `vehicleId` for vehicle headlights; negative `-playerEntityId` for tactical flashlights so vehicle IDs and player entity IDs never collide).
     - Every vertex in `Sector0ShadowCollector` stores `(posX, posY, posZ, casterIdFloat)`.
     - During the `Sun/Moon` tile draw, `excludeCasterId = 0` (every vehicle, barrel, player, and rifle casts full shadows).
     - During `Dyn0` / `Dyn1` draws, `excludeCasterId = light.ownerEntityId`: `shadow_depth.vsh` clips any vertex with `abs(aCasterId - uExcludeCasterId) < 0.5` outside the frustum (`gl_Position = vec4(2.0, 2.0, 2.0, 1.0)`). This guarantees a tank's own hull, brush guards, and 2.5 m gun barrel never occlude its own headlights, and a player's own 1P shadow rifle/hand never blocks their own tactical flashlight — while **any other** player, tank, drone, or solid block wall blocks the beam cleanly!

### 3.4 Shadow Geometry Collection (Zero Duplication, Zero GC Churn)

`Sector0ShadowCollector` holds one reusable camera-relative triangle vertex buffer (`float[]`, auto-growing, reset to `vertexCount = 0` each frame in `beginFrame()`, storing `posX, posY, posZ, casterFlags` = 4 floats per vertex -> `16` bytes/vertex, max cap `65,536` quads = `~262k` verts, well under typical `2k–15k` quads per frame).

**Shared Emission Helpers:**
1. `emitBox(Matrix4f mat, float minX, float minY, float minZ, float maxX, float maxY, float maxZ)` — emits 6 solid faces (12 triangles) for player body cuboids, armor boxes, ragdoll limbs, and vanilla held items.
2. `emitGeoModel(GeoModel model, Map<String, Matrix4f> boneMats, Matrix4f rootTransform, float unitScale, Predicate<String> skipBone)` — iterates already-baked `BakedQuad`s of any `GeoModel` (vehicles, turrets, drones, weapons, attachments, gear, equipment) and appends camera-relative triangles directly into the `float[]` buffer!

**Caster Hooks (All Collected Inside `COLLECT_SUBMITS` After `beginFrame()` — Zero Ordering Inversion, Full Off-Frustum Shadow Support):**
1. **All Players Within Shadow Range — Local 1P, F5, AND Remote Peers (`Sector0ShadowRenderer.collectPlayers` called from `Sector0WorldRenderer.renderWorld`):**
   - Instead of hooking `submitThirdPersonAvatar` (which runs *before* `COLLECT_SUBMITS` and is camera-frustum culled!), `Sector0ShadowRenderer.collectPlayers(...)` iterates `level.players()` directly during `COLLECT_SUBMITS` for every non-seated, non-dead, non-ragdoll player within `sunHalfExtentM + 8 m` (including off-frustum teammates behind/beside the camera whose long sunset or headlight shadows cross into view!).
   - Uses `ArticulatedPlayerRenderer`'s shared 11-bone pose/skeleton helper (`computeSkeletonMatrices` + `PoseInput` anchored at real player feet `(px - camX, py - camY, pz - camZ)` — **always with FULL 11 bones including head, helmet, arms, and held weapon/item**, even in 1st person and even if `showFirstPersonBody == false`!).
   - Emits Sector-0 gear (`GearWorldRenderer` helmet/NVG/vest/backpack), held firearm + all mounted attachments (`WeaponWorldRenderer.prepareThirdPersonWeaponArticulated` on `skel`), held Sector-0 equipment/medical/grenades/radio/UAV controller (`EquipmentWorldRenderer`), AND **vanilla held items** (§3.4 item shapes).
   - Tags vertices with `casterId = -player.getId()` so a player's own shadow never occludes their own 1P tactical flashlight while still casting onto the world under sun/moon and other lights.
2. **Vehicles, Tanks & Detached Turrets (`Sector0WorldRenderer`):**
   - Emit each vehicle's already-solved `GeoModel` (`hullBones` + turret/barrel/RCWS/wheels/doors, tagged with `casterId = vehicleId`) **BEFORE** the camera-frustum `continue` cull (`Sector0WorldRenderer.java:581`) whenever within `sunHalfExtentM + 12 m` or active `Dyn0`/`Dyn1` range, plus detached turrets!
3. **Drones / UAVs, Drops & Launchers (`UavWorldRenderer`):**
   - Emit every flying UAV (`GeoModel` + animated rotors/wings + attached warhead/drop) within `90 m` horizontally & `95 m` vertically (not frustum-culled!), plus ground launchers (`shahed_launcher_rail`, `lancet_3_catapult`).
4. **Ragdolls (`Sector0VfxRenderer`):**
   - Emit articulated ragdoll cuboids (`RagdollNpcManager`) within shadow range.
5. **Vanilla Held Item Silhouettes (`Sector0ShadowCollector.emitVanillaHeldItem`):**
   - Whenever a player's main hand or off hand holds a non-Sector-0 `ItemStack`:
     - **`BlockItem` (stone, bricks, planks, wool, etc.):** `0.36 × 0.36 × 0.36 m` cube anchored at the hand wrist (`rArmLM`/`lArmLM`).
     - **`ShieldItem`:** `0.55 × 0.95 × 0.08 m` vertical tactical shield slab on the forearm.
     - **`BowItem` / `CrossbowItem`:** curved bow or T-crossbow frame silhouette.
     - **Swords / Axes / Pickaxes / Shovels / Hoes / Tridents:** angled blade/tool head + hilt silhouette (`~0.68 m` for swords/tools, `~1.4 m` for tridents).
     - **Torches / Lanterns / Generic Items:** compact `0.18 × 0.24 × 0.14 m` (or `0.09 × 0.45 × 0.09 m` shaft for torches/rods).
6. **Local Solid-Block Occluders for Dynamic Spotlights Only (`Sector0ShadowRenderer.collectSpotBlockOccluders`):**
   - For active spotlight `Dyn0`/`Dyn1` (`cosOuter > -1.5`), scan solid opaque blocks inside a tight AABB along the spotlight frustum (clamped to `<= 22 m`, capped at `1,200` light-facing exposed faces) and emit them with `casterId = 0` **only into the `Dyn0`/`Dyn1` pass** (never into Sun pass). Headlights and flashlights stop cleanly at solid walls/pillars while players/tanks cast crisp shadows onto those walls!

### 3.5 Shadow Sampling & Shading in GLSL

1. **`s0_dynamic_light.fsh` (Dynamic Headlights, Flashlights, Explosions):**
   - Declares `uniform sampler2D ShadowAtlasSampler;` and `layout(std140) uniform Sector0ShadowData { ... };`.
   - Helper `float sampleDynShadow(vec3 posRel, int dynIdx, float ndotl)`:
     - Projects `vec4 lc = dynVp * vec4(posRel, 1.0);` -> checks `lc.w > 0.15` and `ndc.xy = lc.xy / lc.w` inside `[-1..1]`.
     - Maps `ndc.xy * 0.5 + 0.5` into Tile 1 (`[2/3 .. 1.0, 0.0 .. 0.5]`) or Tile 2 (`[2/3 .. 1.0, 0.5 .. 1.0]`), clamped by `1 px` inside the tile rect to prevent cross-tile bleed.
     - Computes linear depth `refDepth = lc.w / farM` and slope-scaled bias `bias = max(0.0025, 0.009 * (1.0 - ndotl))` against `ShadowAtlasSampler.r`!
     - Runs 4-tap rotated Poisson PCF (`MEDIUM`) / 9-tap PCF (`HIGH`) / 1-tap (`LOW`) -> returns visibility `vis in [0..1]`.
   - For light slot `i`:
     - If `i == dyn0Slot` or `i == dyn1Slot`:
       - Surface direct + wet-specular illumination multiplied by `vis`!
       - **Volumetric beam raymarch (`spotVol`):** at each raymarch step `samplePos`, sample single-tap `sampleDynShadowFast(samplePos, dynIdx)` -> multiply `cone * fall * stepLen` by `stepVis`!
       - **Result:** Walking into tank headlights carves a visible **dark volumetric shadow shaft** behind you in the air AND casts a crisp moving shadow across the ground/wall behind you!

2. **`s0_atmosphere.fsh` (Sun / Moon Directional Shadows):**
   - Declares `uniform sampler2D ShadowAtlasSampler;` and `layout(std140) uniform Sector0ShadowData { ... };`.
   - Helper `float sampleSunShadow(vec3 posRel, vec3 surfN)`:
     - Only evaluates if `ShadowMeta0.x > 0.01` and `dist < ShadowMeta2.z * 1.15`.
     - Offsets `posRel` along `surfN * normalBias` (`0.045 m`) + `ShadowMeta3.xyz * 0.03 m` to prevent self-shadow acne on smooth tank hulls and player limbs.
     - Projects into `SunVp`, maps to Tile 0 `[0 .. 2/3, 0 .. 1]`, runs 4-tap (`LOW`), 5-tap rotated Poisson (`MEDIUM`), or 9-tap (`HIGH`) soft PCF scaled by `sunSoftnessPx`.
     - Smoothly fades out over the outer `15%` edge of the ortho coverage box so there is never a hard square border on the ground!
   - **Physically Grounded Shadow Application (NEVER turns dark areas pitch-black, works independently of `sunRaysAndWeather`):**
     - Runs in `s0_atmosphere.fsh` whenever `!sky` and `ShadowMeta0.x > 0.01` (outside `if (sunWeatherOn)` so `entityShadowsEnabled` works independently even if the user disables `sunRaysAndWeather`!).
     - When `sunWeatherOn` is active, multiply `sunSide` warm lift and solar specular glint by `(1.0 - sunShadow)` so shadowed surfaces smoothly lose direct sun warmth and pick up cool sky bounce.
     - Apply gentle ambient-preserving shadow darkening `col *= mix(1.0, 1.0 - shadowDarken, sunShadow * facingSun)` where `shadowDarken = mix(0.38, 0.22, moonWeight) * ShadowMeta0.x` and `facingSun = smoothstep(-0.15, 0.25, ndotl)`.
     - **Indoor & Weather Safety:** Because `ShadowMeta0.x` scales by `skyExposure01 * (1.0 - overcast)`, shadows naturally soften in rain and vanish inside enclosed bunkers!

3. **Suppress Vanilla Circular Blob Shadow Under Players (`EntityRendererMixin`):**
   - Target `EntityRenderer.getShadowStrength(EntityRenderState)` (since `AvatarRenderer` inherits it without overriding), gated on `(Object) this instanceof AvatarRenderer<?>`, live `Sector0ShadowRenderer.shouldSuppressVanillaPlayerBlobShadow(state.distanceToCameraSq)` (reads live config/tier/optics/Iris state directly — safe during `extractVisibleEntities()` before `COLLECT_SUBMITS`!), and distance `<= sunHalfExtentM` so distant players beyond shadow range keep a normal vanilla shadow.

### 3.6 Rendering Timing & Lifecycle

- **Pre-PostChain Registration (`GameRendererMixin` at `preparePostEffects` HEAD):** `Sector0ShadowRenderer.ensureRegistered(mc.getTextureManager())` registers `sector0:textures/effect/vfx/shadow_atlas.png` before `PostChain.load()`.
- **Frame Start & Entity Collection (`Sector0WorldRenderer.renderWorld` during `COLLECT_SUBMITS`):**
  - `Sector0ShadowRenderer.beginFrame(camX, camY, camZ, atmosphereState, optics, tier)`.
  - Vehicles (pre-frustum-cull), detached turrets, drones/launchers, ragdolls, AND all players within shadow range (1P local full body + nearby peers via `collectPlayers`) append camera-relative triangles tagged with `casterId` into `Sector0ShadowCollector`.
- **Atlas Render (`PostPassMixin` at `HEAD`, strictly gated on `customUniforms.containsKey("Sector0ShadowData")`):**
  - Runs AFTER `Sector0ShaderBridge.bindPerFrameUniforms()` (so top 16 dynamic lights are sorted and locked!) and ONCE per frame before `s0_dynamic_light` executes.
  - Finalizes `SunVp` / `Dyn0Vp` / `Dyn1Vp`, collects local spotlight block occluders (`Dyn0`/`Dyn1`), uploads the transient vertex buffer, executes 1 GPU render pass (3 viewports with per-tile `RenderPass.pushConstants` for `LightVP` + `excludeCasterId` + linear depth params) into the `R32_FLOAT` + `D32_FLOAT` textures, and uploads `Sector0ShadowData` UBO!
  - `PostPassMixin` binds `Sector0ShadowBridge.bindPerFrameUniforms(this.customUniforms)` for passes declaring `Sector0ShadowData` (`s0_dynamic_light` and `s0_atmosphere`), and detaches on `close()`.
- **Settings UI & Toggle Independence:**
  - `Sector0ShaderConfig.entityShadowsEnabled()` (default `true`, persisted as `entityShadows=true` in `sector0-shaders.properties`).
  - Independent toggle in `Sector0ShaderBridge.resolveActivePostEffect()` (`dynamicLights || bloom || atmosphere || sunRaysAndWeather || entityShadows`; update `Sector0AtmosphereTest` accordingly).
  - Toggle button in `Sector0ShadersScreen` (**«Тени персонажей и техники»**).

---

## 4. Verification Plan

1. **Pure-Java Unit Tests (`Sector0ShadowTest.java`):**
   - UBO layout lock: `Sector0ShadowBridge.UBO_VEC4_COUNT == 16` (`256` bytes) while `Sector0ShaderBridge` remains `57` (`912` bytes) and `Sector0AtmosphereBridge` remains `16` (`256` bytes).
   - Texel-snapped `SunVp` stability (camera micro-shifts don't drift texel grid) and horizon elevation clamp (`L.y >= 0.16`).
   - Dynamic light prioritization (spotlights preferred over distant point lights, twin Abrams headlights map to `Dyn0` & `Dyn1`, `OFF/FLIR/NVG/Iris` return `0` shadow strength).
   - `Sector0ShadowCollector` vertex packing for 11-bone player box + GeoModel + all vanilla held item categories (`BlockItem`, tool/sword, shield, bow, generic).
   - Post-effect JSON validation (`cinema_low/medium/high.json` declare `Sector0ShadowData` [16 vec4] and `ShadowAtlas` texture input).
2. **Live GPU Verification (`sector0-qa` + `qa_filmstrip`):**
   - **Sheet 1 (Player 1P & 3P + Weapons & Items + Sun Movement):** Own 1P shadow and 3P shadow holding AK-12 with optic, vanilla iron block, and radio; standing / crouching / prone at noon (`6000`) vs golden sunset (`12000`) casting across ground AND climbing a brick wall! Confirm zero vanilla round blob shadow underneath.
   - **Sheet 2 (Tank, Vehicle & Drone Shadows):** M1A2 Abrams (rotating turret & barrel shadow across ground/wall) + flying FPV/Mavic drone casting moving silhouette across ground AND across the Abrams hull!
   - **Sheet 3 (Dynamic Headlight Occlusion at Night — User's Exact Scenario!):** Abrams headlights ON at night (`time=18000`) shining toward a brick wall; player walks directly in front of the headlights (holding rifle) -> verify player **blocks the volumetric headlight beam AND casts sharp twin intersecting shadows onto the ground & brick wall behind them**! Also test a second tank blocking headlights.
   - **Sheet 4 (Weather, Indoors & Optics Safety):** Rain softening, indoor bunker suppression, and `OFF` / Tank `FLIR` / Tank `NVG` clean yield with 0 GLSL/OpenGL errors in `client.log`.

---

## 5. Decisions Left to Implementation
- Exact shadow normal bias / slope bias constants tuned live via GPU `qa_filmstrip` to eliminate any acne or peter-panning.
- Exact `ShadowMeshBuffer` initial capacity & growth factor.
- Exact UV padding (`1 px` clamp inside each atlas tile) to prevent PCF taps bleeding across tile boundaries.
