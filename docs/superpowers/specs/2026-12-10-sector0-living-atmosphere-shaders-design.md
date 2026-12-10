# Sector-0 Living Atmosphere Shaders & Vanilla+ Resource Pack — Design Document

**Date:** 2026-12-10  
**Target Platform:** Minecraft `26.4-snapshot-7` (Mojang RenderPearl / Reverse-Z depth / OIT translucent pipeline), Fabric Loader `0.20.1`, Sector-0 Client Mod (`com.sector0.client`)  
**Status:** Approved for autonomous execution (builder check complete; user authorized end-to-end build)

---

## 1. Intent & Why

Sector-0 already ships a functional zero-conflict post-processing shader pipeline (`F8`: `OFF/LOW/MEDIUM/HIGH`, `Sector0ShaderBridge`, `s0_dynamic_light.fsh`, `s0_bloom_extract.fsh`, `s0_atmosphere.fsh`, `s0_concussion.fsh`, `s0_weapon_fx.fsh`, `s0_medical_fx.fsh`) and a custom GPU particle/VFX system (`Sector0ParticleEmitter`, `MuzzleBlastPool`, `Sector0VfxRenderer`).

However, during real play the scene still feels **sterile and static**:
- **Flat, unchanging tones:** `Sector0WorldRenderer` feeds a hardcoded blue sky tint `(0.58, 0.72, 0.90)` regardless of time of day, weather, or biome; `s0_atmosphere.fsh` applies a uniform ACES curve with no warm-sun vs. cool-shadow tonal split and no sun/sky lighting response.
- **No atmospheric depth or solar light:** there are no sun rays (godrays), no specular glints on water/wet blocks/vehicle armor, and only a flat distance haze starting at `22 m` with no ground mist, sun scattering, or weather/battlefield reactivity.
- **100% vanilla static water:** water surfaces have no fluid wave motion, no Fresnel sky/sun/explosion reflections, and no rain or combat ripples.
- **Short-lived, disconnected micro-details:** explosions, gunfire, vehicle movement, and concussion lack lingering suspended dust/ash/sand, volumetric point-light scattering in fog/smoke, air shockwave refraction, and weather-aware environment coupling.

**Core vision (decided):** preserve recognizable vanilla pixel-art Minecraft graphics and clear PvP silhouette readability at peace, while making the world feel **alive** with rich natural color grading, weather reactivity, living water, sun rays, specular glints, atmospheric fog, and palpable micro-details that intensify sharply around explosions, gunfire, vehicles, and concussion.

---

## 2. Goals, Non-Goals, and Anti-Goals

### Goals
1. **Living Vanilla+ color grading & directional lighting:** real time-of-day (`sunAngle`, `moonAngle`, `skyColor`, `sunriseAndSunsetColor`), biome, and weather palettes with warm sunlit faces vs. cool sky-tinted shadows, plus a dynamic shift toward grittier contrast and dust haze during nearby combat.
2. **Sun rays (godrays) & specular glints:** screen-space crepuscular sunbeams piercing through trees, buildings, tanks, and smoke columns; subtle specular glints on water, rain-wet surfaces, and metallic/bright angles.
3. **Fluid water with gentle reflections:** a bundled Fabric Vanilla+ resource pack with smoothly interpolated pixel-art water flow textures paired with a world-space client water surface shader pass providing pixel-styled ripples, Fresnel sky/sun/cloud/explosion reflections, raindrop rings, and combat/vehicle ripples.
4. **Layered atmospheric & weather-reactive fog:** height-based ground/valley mist, Mie forward scattering toward the sun, weather transitions (clear, rain, thunderstorm lightning, snow, dry desert wind), indoor sky-light attenuation, and lingering local battlefield dust/smoke haze.
5. **Ambient & combat micro-details:** sunlit drifting dust motes, wind-blown desert sand wisps, fire embers/ash, long-settling post-explosion dust veils, volumetric point-light fog glow for explosions/muzzle blasts, depth-guarded air shockwave refraction rings, water splashes, and concussion dust-veil coupling.
6. **Zero conflicts across all Sector-0 optics, cameras, OIT, and Iris:** strict precedence and attenuation rules for FLIR, Tank NVG, Infantry P43 NVG, 3D weapon ocular scopes, Tank DAY optics, UAV feeds, Artillery Strategic Camera, Medical/Weapon/Concussion FX, and external Iris packs.
7. **Smooth multi-PC scalability:** preserves `OFF / LOW / MEDIUM / HIGH` live switching via `F8` and `Sector0ShadersScreen` with no resource reload.

### Non-Goals
- Full shadow-mapped sun shadows from arbitrary terrain/trees/vehicles (ruled out for FPS and RenderPearl snapshot complexity).
- Photorealistic/HD textures, PBR normal-mapped vanilla block packs, or photorealistic water meshes (violates Sector-0's strict pixel-art / voxel aesthetic).
- Vertex-animated swaying grass/leaves via vanilla `terrain.vsh` overrides (deferred; not part of Approach 1).
- Server-side `sector0:v1` custom protocol changes (none needed — weather uses standard vanilla `ClientboundGameEvent` / lightning packets via a lightweight `crates/sector0_server` weather plugin, while sun, biome, water, and combat event data already exists on the client).

### Anti-Goals (Failure Modes to Actively Prevent)
- Washing out distant infantry/tank silhouettes in peaceful daylight with a permanent muddy grey/brown filter or overly thick fog.
- Blinding or cluttering 3D weapon scopes, Tank DAY optics, FLIR, NVG, UAV EO/FLIR, or Artillery Strategic Map with fog, vignette, rain beads, godrays, or chromatic artifacts.
- Bleed-through of water reflections across tank hulls, player legs, or shorelines, or refraction/fog bleeding onto 1P held weapons and scopes.
- Breaking `Sector0ShaderBridge.UBO_VEC4_COUNT == 57` (`912` bytes) or any existing anti-cheat post-effect (`weapon_fx`, `concussion`, `uav_signal`) at `ShaderTier.OFF`.
- Overriding `assets/minecraft/shaders/core/*` or `assets/minecraft/post_effect/*`.

---

## 3. Constraints & Existing Invariants

- **Engine:** MC `26.4-snapshot-7` uses Mojang RenderPearl with **Reverse-Z depth** (`1.0` near → `0.0` far, `CompareOp.GREATER_THAN_OR_EQUAL`), `RENDERPEARL_DEPTH_IS_ZERO_TO_ONE`, and **OIT** (`oit_composite.fsh` writes closest translucent surface depth into `minecraft:main` depth).
- **Available live sky/weather data:** `LevelRenderState.skyRenderState` exposes `sunAngle`, `moonAngle`, `starAngle`, `rainBrightness`, `starBrightness`, `sunriseAndSunsetColor`, and `skyColor`; `ClientLevel` exposes `getRainLevel`, `getThunderLevel`, `getSkyFlashTime`, biome temperature/precipitation, fluid states, and `LightLayer.SKY`.
- **Server Weather Source (`crates/sector0_server`):** Pinned `mcrs` (`0a84dab`) only implements `/weather clear` and never sends rain/thunder `ClientboundGameEvent` packets or lightning bolts. A lightweight Bevy `WeatherPlugin` in `crates/sector0_server` owns server weather state (`clear` / `rain` / `thunder`), syncs state to joining players using standard vanilla `ClientboundGameEvent` packets (`BeginRaining`, `EndRaining`, `RainLevelChange`, `ThunderLevelChange`) + lightning bolt flashes, and exposes `/s0 weather clear|rain|thunder|lightning` without touching `sector0:v1` or forking `mcrs`.
- **Existing UBO contract (`AGENTS.md` & `OrdnanceAssetRegistryTest`):** `Sector0ShaderData` is fixed at `57 * vec4` (`912` bytes `std140`). Do NOT resize `Sector0ShaderData`; introduce a dedicated sibling UBO (`Sector0AtmosphereData`) bound via `PostPassMixin`, matching the established pattern of `WeaponFxData`, `MedicalFxData`, and `UavSignalData`.
- **Existing post-effect chain order (`GameRendererMixin` + `UavSignalShaderBridge`):**
  1. `sector0:flir` or `sector0:nvg` (when active; suppresses `cinema_*`)
  2. `sector0:cinema_{low,medium,high}` (when tier != `OFF`, not FLIR/NVG/UAV/Iris)
  3. `sector0:concussion` (runs even at `OFF` when concussed; enclosed-armor immune)
  4. `sector0:weapon_fx` (unconditional anti-cheat glare, suppression, fire/barrel heat plumes, 3D scope DoF/chrom, infantry P43 NVG)
  5. `sector0:medical_fx` (injury/medication FX)
  6. `sector0:uav_signal` (strictly LAST whenever UAV live feed is active)
- **Visual aesthetic (`AGENTS.md`):** strict pixel-art / voxel Minecraft style only (including semi-pixelated smoke/dust/spark/water details).
- **GPU QA contract (`AGENTS.md`):** all dynamic, motion, weather, water, explosion, and optics checks must be verified via `sector0-qa` using `qa_filmstrip` contact sheets (and resolving any `!JUMP` / `camera_snap` / `duplicate_frame` alerts).

---

## 4. Approaches Considered

| Approach | Summary | Trade-Offs | Decision |
| :--- | :--- | :--- | :--- |
| **1. Extended `sector0:` Pipeline + World-Space Water Layer + Lightweight Built-In Resource Pack** | Expand the existing zero-conflict `sector0:` post-processing pipeline (`Sector0AtmosphereData` UBO, directional sun/sky shading, godrays, layered weather/combat fog, shockwave refraction, dynamic color grading), add a chunk-cached world-space `Sector0WaterRenderer` overlay (`sector0:core/water_surface`) + bundled Vanilla+ interpolated water texture pack, and enrich `Sector0ParticleEmitter`/`MuzzleBlastPool` with ambient/weather/combat micro-details. | Zero overrides of vanilla `terrain.fsh`/`lightmap.fsh`; 100% safe with OIT, FLIR/NVG, Iris, and MC `26.4+` snapshot updates; 1-frame `F8` switching; ~1–3.8 ms GPU budget across tiers. No full cast sun shadows or vertex-swaying foliage. | **Selected** — fulfills every visual, weather, combat, water, and optics requirement with minimal fragility and strong multi-PC FPS. |
| **2. Hybrid Core-Shader Override (`terrain.vsh/fsh`, `lightmap.fsh`) + Post-Process** | Same post-process & VFX as Approach 1, plus overriding vanilla `terrain.vsh`/`terrain.fsh`/`lightmap.fsh` for vertex waves, swaying foliage, and per-fragment water/normal shading. | Cleaner water/shoreline masks and swaying plants at similar GPU cost (~2–4.5 ms), but directly forks Mojang's evolving `26.4` OIT core shaders, increasing snapshot maintenance risk and complicating clean `OFF`/Iris disabling. | Rejected for initial scope (can be layered later only if vertex-swaying foliage is explicitly desired). |
| **3. Mini-Iris Shadow-Map Engine** | Approach 2 plus a separate shadow-map depth pass from the sun for terrain and vehicles and true 3D shadow-mapped volumetric fog. | Real long cast shadows, but doubles geometry draw cost (`-30..50%` FPS on mid/low PCs), fragile with MC 26.4 MultiDraw/Reverse-Z/OIT, and disproportionate complexity. | Rejected — conflicts with multi-PC FPS target and snapshot stability. |

---

## 5. System Architecture & Design

### 5.1 Environment, Weather & Combat State (`Sector0AtmosphereState` & `Sector0AtmosphereBridge`)

Create two focused client classes in `com.sector0.client.render`:

1. **`Sector0AtmosphereState`** (pure Java, headless-testable, zero GL dependencies):
   - Updated once per render frame from `ClientLevel`, `LevelRenderState` (`skyRenderState`, `weatherRenderState`), `ClientWorldState`, `MuzzleBlastPool`, `ConcussionController`, and optics state.
   - **Solar & Sky Kinematics:**
     - Computes normalized world-space `sunDir` and `moonDir` from `skyRenderState.sunAngle` / `moonAngle`, plus `sunElevation` (`sunDir.y`), `isDay` / `goldenHour01` (peaks smoothly when `sunElevation` is in `[-0.08, 0.28]`), and projects `sunDir` through `VIEW_PROJ` into `sunScreenUv` (`u, v`, plus `sunForwardDot` for front/back facing).
     - Reads real `skyColor` and `sunriseAndSunsetColor` from `skyRenderState` (replacing the hardcoded `(0.58f, 0.72f, 0.90f)` passed to `Sector0ShaderBridge.beginFrame`).
   - **Weather & Biome Profile (smoothed with frame `dt` to prevent harsh biome-border pops):**
     - `rain01` (`level.getRainLevel`), `thunder01` (`level.getThunderLevel`), `lightningFlash01` (from `level.getSkyFlashTime` with smooth exponential decay).
     - `snow01` (smoothly approaches `rain01` when camera biome precipitates snow; `rain01` wet channel separates liquid rain from snow so snowy biomes get frost haze/snow flurries instead of wet glossy puddles).
     - `wetness01`: ramps up smoothly over `~8 s` during outdoor liquid rain (`rain01 * (1 - snow01)`) and dries over `~25 s` after rain stops; forced toward `0` underground (`skyExposure01 < 0.15`).
     - `arid01`: smoothly approaches `1.0` in hot dry biomes (desert/badlands/savanna or predominantly sand ground around camera) and drops toward `0` in rain/snow.
     - `skyExposure01`: smoothed `0..1` sample of `LightLayer.SKY` in a small 5-point cross around the camera eye position so indoor bunkers/tunnels/interiors cleanly suppress godrays, outdoor rain wetness, wind sand, and outdoor fog tint.
     - `windVecXZ`: gently oscillating global wind vector (stronger in rain/thunder and arid biomes) shared by fog drift, water wave direction, and ambient dust/sand particles.
   - **Combat Intensity & Shockwave Tracking:**
     - `combatHaze01` (`0..1`): accumulates from nearby detonations (`BlastFlash`, `ProjectileImpact` with `tntEqKg >= 0.5`), cannon shots, blowout jets, and active fuel fires within `90 m`; decays smoothly over `10–18 s` (2× faster decay in heavy liquid rain as rain washes dust out of the air).
     - `blastDustVeil01` (`0..1`): shorter-lived (`3–7 s`) near-camera suspended dust/ash density fed by close blasts (`< 40 m`) and `ConcussionController.intensity()`, damped indoors when enclosed inside armored vehicles.
     - **Air-Refraction Shockwave Ring Pool (`MAX_SHOCK_RINGS = 4`):** triggered automatically when a major explosion (`tntEqKg >= 1.5`) or `>= 100 mm` main cannon shot occurs within `160 m`. Each ring stores world origin, age, expansion speed (`~75–110 m/s`), max radius (`12–38 m`), and intensity; each frame it projects to screen `(u, v, viewZ, screenRadius, strength)` for depth-guarded refraction in post-processing.
   - **Optics Attenuation Profile (`opticsAtten`):**
     - Computed from live optics/camera state (see Section 5.6) and packed into the UBO so every shader stage respects magnified scopes, tank DAY optics, and strategic/UAV views automatically.

2. **`Sector0AtmosphereBridge`** (`UNIFORM_BLOCK_NAME = "Sector0AtmosphereData"`):
   - Mirrors `WeaponShaderBridge` / `Sector0ShaderBridge` (`MappableRingBuffer`, zero per-frame heap allocations, registered in `PostPassMixin.sector0$bindDynamicShaderUniforms` and `detachBeforePassClose`).
   - Fixed `std140` layout (`16 * vec4 = 256` bytes — verified by unit test):
     - `SunDirElev` (`xyz` = dominant celestial dir sun/moon, `w` = `sunElevation`)
     - `SunScreen` (`xy` = projected screen UV, `z` = `sunForwardDot`, `w` = `godrayStrength`)
     - `SunColor` (`rgb` = real-time sun/moon direct tint, `w` = `goldenHour01`)
     - `SkyHorizon` (`rgb` = real horizon/sunset tint, `w` = `skyExposure01`)
     - `Weather0` (`x` = `liquidRain01`, `y` = `thunder01`, `z` = `snow01`, `w` = `wetness01`)
     - `Weather1` (`x` = `arid01`, `y` = `lightningFlash01`, `z` = `windX`, `w` = `windZ`)
     - `Combat0` (`x` = `combatHaze01`, `y` = `blastDustVeil01`, `z` = `cameraWorldY`, `w` = `groundMistBaseY`, anchored cleanly to `min(level.getSeaLevel(), smoothedLocalGroundY)` so both normal terrain and `MCRS_WORLD_PRESET=flat` at `y = -60` get natural ground-level mist instead of drowning below sea level)
     - `Optics0` (`x` = `scopeAtten01`, `y` = `vignetteScale`, `z` = `glareScale`, `w` = `featureFlagsMask`)
     - `ShockRing[4]` (`x` = `screenU`, `y` = `screenV`, `z` = `screenRadius`, `w` = `strength`)
     - `ShockDepth[4]` (`x` = `ringViewZ`, `y` = `ringThickness`, `z` = `reserved`, `w` = `reserved`)

---

### 5.2 Extended `cinema_{low,medium,high}` Post-Processing Pipeline

All shaders stay strictly under `assets/sector0/shaders/post/` and `assets/sector0/post_effect/`. Existing `Sector0ShaderData` (`57 * vec4`) stays binary-identical; passes that need atmosphere data also declare `Sector0AtmosphereData`.

#### Pass Flow by Tier
- **`cinema_low.json` (2 passes, `< 1.0 ms`):**
  1. `s0_dynamic_light` (up to 6 lights, surface lighting + cheap analytical point-light fog glow)
  2. `s0_atmosphere` (directional sun/sky warm-cool lighting, dynamic time/weather/biome fog & color grading, no godrays, no bloom, no SSAO, no shockwaves)
- **`cinema_medium.json` (7 passes, `< 2.2 ms`, default):**
  1. `s0_dynamic_light` (up to 12 lights, 5-step volumetric spotlights + analytical point-light fog glow, wetness/specular boost)
  2. `s0_godrays` (quarter-res `320×180` screen-space crepuscular sun-ray occlusion & 8-tap dithered radial scatter from `lit` + `MainDepth`, suppressed when `godrayStrength <= 0.01`)
  3. `s0_bloom_extract` (`480×270`) → `s0_kawase_down` (`240×135`) → `s0_kawase_up` (`480×270`)
  4. `s0_atmosphere` (directional sun/sky shading, rain wetness & specular glints, layered height + Mie + weather + combat fog, godrays composite, bloom composite, depth-guarded shockwave air refraction, dynamic Living Vanilla+ color grading + combat shift)
- **`cinema_high.json` (9 passes, `< 3.8 ms`):**
  1. `s0_dynamic_light` (up to 16 lights, 8-step blue-noise volumetric spotlights + 4-step volumetric point-light scattering in fog/smoke/dust)
  2. `s0_godrays` (half-res `480×270`, 12-tap interleaved-gradient-noise radial sun-ray scatter with soft depth-edge halo)
  3. 3-level Dual-Kawase bloom pyramid (`640×360` → `320×180` → `160×90` → `320×180` → `640×360`)
  4. `s0_atmosphere` (6-tap Reverse-Z contact darkening + sun-directional micro-shadow bias, full specular/wetness glints, layered fog, godrays, bloom, shockwave refraction, dynamic Living Vanilla+ color grading)

#### Key Shader Enhancements
1. **Directional Sun/Sky Split-Tone Lighting & Specular Glints (`s0_atmosphere.fsh`):**
   - Uses Reverse-Z reconstructed world position `posRel` and geometric surface normal `surfN` (already computed in `s0_dynamic_light.fsh`, shared cleanly via consistent reconstruction).
   - Applies a gentle **warm-sun / cool-sky directional balance**: surfaces facing `SunDirElev.xyz` receive warm solar lift (stronger at golden hour, muted in rain/overcast and indoors via `skyExposure01`); surfaces facing away receive subtle cool sky-tinted shadow bounce — keeping vanilla block textures crisp while adding instant 3D life and tonal variety.
   - **Specular glints & rain wetness:** computes Blinn-Phong / Fresnel highlight along `halfVec = normalize(sunDir - viewDir)` and grazing sky Fresnel on outdoor upward/angled surfaces:
     - Always subtle on dry sunlit high-contrast angles (keeps metal vehicle armor & sunlit edges lively without turning grass plastic).
     - Ramps smoothly with `wetness01` on outdoor top-facing blocks (`surfN.y > 0.55`), producing damp rain sheen, darker rich wet stone/soil albedo, and soft reflections of sky + lightning flashes + nearby explosion/headlight dynamic lights!
2. **Volumetric Explosion & Muzzle Scattering (`s0_dynamic_light.fsh`):**
   - Extends volumetric light scattering beyond spotlights to **point lights** (explosions, cannon blasts, burning rockets, fires):
     - Computes closest approach distance along the view ray to each bright point light (clamped to `surfDist`, so explosions behind solid walls do NOT glow through walls!), applying inverse-square Mie scatter scaled by `0.25 + rain01 * 0.45 + combatHaze01 * 0.90`.
     - Result: artillery shells, grenades, and tank cannons visibly light up surrounding fog, smoke columns, and battlefield dust in 3D!
3. **Screen-Space Sun Rays (`s0_godrays.fsh`):**
   - Samples `MainDepth` along a ray from `texCoord` toward `SunScreen.xy` (`8` taps on `MEDIUM`, `12` taps on `HIGH`, dithered with interleaved gradient noise to eliminate banding).
   - Sky pixels (`isSkyDepth`) and bright sun-lit cloud gaps emit golden-warm solar rays (tinted by `SunColor` and `SkyHorizon`); opaque trees, buildings, tank silhouettes, and thick smoke occlude rays cleanly.
   - Scales smoothly with `sunForwardDot`, `skyExposure01`, `(1 - liquidRain01 * 0.85)`, `(1 - nightFactor)`, and `Optics0.x` (strongly attenuated in magnified optics).
   - When `combatHaze01 > 0.1`, sun rays pick up a dusty warm beam scattering boost so sunlight cuts visibly through post-explosion dust clouds!
4. **Layered Atmospheric, Weather & Combat Fog (`s0_atmosphere.fsh`):**
   - Replaces the old uniform `dist > 22 m` blue haze with a 3-component physically inspired fog model:
     - **Distance aerial perspective** tinted by real `SkyHorizon` / `SkyColor`, closer in rain/snow/thunder.
     - **Height-based ground/valley mist** concentrated near low elevations / water level (`seaLevelY`), strongest at dawn/morning, rain, and night, gently drifting with `windVecXZ`.
     - **Sun Mie forward-scattering glow** in fog when looking toward the sun/sunset, plus **local `combatHaze01` dust/smoke veil** (warmer ochre-tan in desert/dry terrain, grey-ash over stone/urban, boosted during active explosions & firefights).
   - Strict foreground guard: **zero fog/godrays/SSAO on 1P held weapons, scopes, hands, or 1P body** (`viewZ <= 1.25 m` when `firstPersonOnFoot`, matching `s0_weapon_fx.fsh`).
5. **Depth-Guarded Shockwave Air Refraction (`s0_atmosphere.fsh`):**
   - Evaluates up to 4 active `ShockRing` entries: thin radial refraction annulus (`exp(-pow((d - ringR) / thick, 2.0))`) distorting background UV slightly outward as the pressure wave passes.
   - **Depth guard (identical discipline to `s0_weapon_fx.fsh` `evalHeatPlume`):** never distorts foreground pixels strictly in front of the blast (`sceneZ < ringViewZ - 0.85`) and rejects post-sample UV taps that land on foreground weapons/scopes/turrets (`candZ < sceneZ - 0.85`).
6. **Living Vanilla+ Dynamic Color Grading (`s0_atmosphere.fsh`):**
   - Peaceful daylight: clean, slightly vibrant natural Minecraft colors with warm sunlit highlights, cool shadow tint, and AgX/ACES-fitted highlight rolloff so fire & explosions stay fiery gold-white instead of clipping to flat yellow blocks.
   - Time-of-day & weather shifts: golden-amber dawn/dusk warmth, crisp blue-silver moonlight with readable shadow lift at night, rich damp contrast in rain, clean crisp cool tone in snow, subtle warm sunlit dust warmth in deserts.
   - Combat reaction (`combatHaze01`, `blastDustVeil01`): progressively introduces subtle tactical contrast punch, slight cool-ash shadow grit, and warm fire-highlight emphasis during active nearby firefights — automatically relaxing back to vibrant Living Vanilla+ once combat subsides.
7. **Concussion + Dust Coupling (`s0_concussion.fsh`):**
   - Also binds `Sector0AtmosphereData` (keeping `Sector0ShaderData` untouched).
   - When `ConcussionParams.x > 0.01`, blends a subtle radial dust-haze veil driven by `blastDustVeil01` around peripheral vision and lets active nearby blast flashes briefly illuminate the haze, reinforcing shell-shock immersion without obscuring the center sightline any more than existing concussion blur.

---

### 5.3 Fluid Water System (Resource Pack + World-Space Water Surface Pass)

To achieve both **more fluid water** and **gentle reflections/glints** without overriding `assets/minecraft/shaders/core/terrain.*`, water uses two clean complementary layers:

1. **Bundled Fabric Built-In Resource Pack (`sector0:vanilla_plus_atmosphere`, `DEFAULT_ENABLED`):**
   - Registered via `ResourceManagerHelper.registerBuiltinResourcePack` so every server client receives it automatically with zero manual setup, while still allowing any player to disable it in Minecraft's Resource Packs screen.
   - Contains **strictly minimal** 16×16 pixel-art assets preserving vanilla Minecraft's look:
     - `assets/minecraft/textures/block/water_still.png` + `.mcmeta` (`"interpolate": true`, smoother multi-frame fluid motion and subtle crisp pixel wave crests).
     - `assets/minecraft/textures/block/water_flow.png` + `.mcmeta` (`"interpolate": true`, clearer directional flowing current streaks).
   - Does **not** replace opaque block textures, UI, fonts, or vanilla core shaders.

2. **World-Space Water Surface Reflection & Ripple Overlay (`Sector0WaterRenderer`):**
   - Runs inside `Sector0WorldRenderer.renderWorld(...)` using a dedicated `sector0:core/water_surface` `RenderPipeline` (under `assets/sector0/shaders/core/water_surface.{vsh,fsh}`) with **Reverse-Z depth test (`GREATER_THAN_OR_EQUAL`), `depthWrite = false`, standard alpha blending**, and zero modifications to `terrain.fsh`.
   - **Chunk-Section Surface Cache (zero per-frame full-world scan):**
     - Extracts exposed water top faces (`fluid is WATER` and block above is air/non-water) per `16×16×16` chunk section, greedily merging contiguous flat source-water quads to minimize vertex count.
     - Rebuilds dirty sections incrementally (budget-capped per frame, e.g. max 4 sections/frame) on chunk load/block change/explosion cratering; skips everything beyond tier radius (`LOW: 36 m`, `MEDIUM: 56 m`, `HIGH: 80 m`).
     - Renders quads slightly above the water surface (`+0.004 m`) using actual fluid level height (`0.888 m` for full source blocks, interpolated corner heights for flowing water).
   - **Shader Appearance (`water_surface.vsh` / `water_surface.fsh`):**
     - **Pixel-art animated wave normal:** combines two scrolling directional wave layers quantized softly to a `1/16`-block pixel grid (keeping the Minecraft voxel aesthetic while clearly reading as flowing liquid), driven by `timeSec`, flow direction, and `windVecXZ`.
     - **Schlick Fresnel (`F0 ≈ 0.04`):** looking straight down stays clear and transparent so underwater blocks/vehicles stay visible; grazing angles blend in gentle reflections:
       - Real-time **sky gradient + sunset/horizon glow + soft procedural cloud shimmer** along `reflect(viewDir, waveN)`.
       - Crisp **sun & moon specular sparkle trail (блики)** dancing across wave crests (attenuated by overcast/rain and indoor sky exposure).
       - **Dynamic combat light reflections:** evaluates top active point/spot lights from `Sector0ShaderBridge` (explosions, cannon flashes, burning wrecks, tank headlights) so fireballs and headlights cast warm rippling reflections across nearby water!
     - **Rain & Combat Ripple Rings:**
       - In liquid rain (`liquidRain01 > 0.05` & sky-exposed), draws subtle concentric expanding raindrop ripple rings across the water surface.
       - Maintains a small pool (`MAX_WATER_RIPPLES = 8`) triggered by bullet/shell/grenade water impacts and vehicles driving through water, producing expanding wave rings on the surface normal.
   - **Clean Occlusion & Bypass:**
     - Reverse-Z depth test ensures tank hulls, bridges, shorelines, and legs poking out of water clip the reflection layer cleanly with zero bleed-through.
     - Completely skipped (`0` draw calls) when `ShaderTier == OFF`, water toggle is `OFF`, Iris is active, FLIR/NVG is active, UAV camera is active, or Strategic Artillery View is active.

---

### 5.4 Weather Reactivity Matrix

| Weather / Condition | Lighting & Color Grade | Fog & Sun Rays | Water | Dust & Micro-Particles |
| :--- | :--- | :--- | :--- | :--- |
| **Clear Daylight** | Crisp warm sunlight, cool sky shadows, vivid natural Living Vanilla+ tones | Light aerial horizon haze + subtle low morning valley mist; clean godrays | Gentle pixel ripples, clear sky reflection, crisp sun glints | Subtle sunlit dust motes; strong dry dust plumes from blasts & tank tracks |
| **Dawn / Dusk (Golden Hour)** | Warm amber-gold direct sun, cool violet-blue shadows, rich horizon glow | Warm Mie sun-scatter in fog, prominent golden valley mist & long godrays | Warm golden/amber sunset reflection & sparkle path | Dust motes & combat smoke catch vivid golden backlight |
| **Night** | Cool moonlit blue-silver ambient with readable shadow lift; dynamic lights dominate | Dark cool nocturnal mist; soft faint moonlight glow (no daytime glare) | Dark glassy water with subtle moon sparkle & vivid headlight/explosion reflections | Embers & sparks stand out strongly against cool night haze |
| **Rain / Overcast** | Muted solar contrast, moodier cool-slate shadows, rich darker wet surfaces + outdoor **wetness sheen** | Closer, denser rain mist; godrays smoothly attenuate (`-85%`) | Faster choppy ripples, animated raindrop rings, overcast reflection, strong flash/headlight glints | Dry dust suppressed (`-75%`); replaced by water spray/mud kickup behind tanks & impacts; subtle peripheral lens moisture beads outdoors (off in optics/indoors/enclosed vehicles) |
| **Thunderstorm** | Deeper moody contrast + brief cold-white **lightning flash** illuminating terrain, fog, and wet sheen | Heavy wind-driven storm mist illuminated during lightning | Choppy dark storm waves + lightning sheen | Heavy spray/mist; rapid clearing of battlefield dust |
| **Snow (Cold Biomes)** | High-key crisp winter light, clean cool-white shadow bounce (no wet puddle gloss) | Crisp pale cold fog, soft diffused winter sunbeams | Cold steel-blue reflection, gentle calm ripples | Wind-drifted snow flurries & frosty powder kickup from vehicles/blasts |
| **Arid / Desert (Dry)** | Slightly warmer sunlit tone, bright sunlit highlights | Warm ochre-tinted distant haze; dusty golden sunbeams | Warm horizon reflection | Wind-driven ground sand wisps; dense lingering tan sand clouds from explosions & tank movement |
| **Indoors / Bunker (`skyExposure01 → 0`)** | No outdoor solar tint or rain wetness | Outdoor fog & godrays fade smoothly to zero; dynamic lights & indoor smoke/combat dust remain | Calm dim interior water, no rain rings or sky glare | No sunlit motes, rain beads, or desert wind; combat smoke/sparks/concussion dust still active |

---

### 5.5 Ambient & Combat Micro-Details (`Sector0AmbientVfxController` + `Sector0ParticleEmitter`)

Extend the existing client VFX architecture (`MuzzleBlastPool` + `Sector0ParticleEmitter` + `Sector0VfxRenderer`) rather than building a duplicate renderer:

1. **New `Sector0AmbientVfxController`** (ticked from `Sector0ParticleEmitter.tick`, strict budget cap: `LOW: 40`, `MEDIUM: 96`, `HIGH: 140` active ambient billboards/sparks, zero per-tick allocations; rendered via additive/depth-safe pass so ultra-low-alpha motes never write `OIT_DEPTH_BOUNDS` holes into `MainDepth`):
   - **Sunlit Dust Motes:** sparse tiny pixel-art motes (`SpriteKind.WISP` / new `DUST_MOTE`) drifting slowly on `windVecXZ` within `14 m` of the camera when outdoors in daylight (`skyExposure01 > 0.5`, `liquidRain01 < 0.2`), visibly catching golden sunlight and godrays.
   - **Desert Sand Wisps & Snow Flurries:** low-altitude wind-swept streaks (`0.1–1.8 m` above ground) spawned over nearby sand blocks in dry weather, or gentle drifting snow motes in active cold snowfall.
   - **Fire & Wreck Embers / Ash:** rising glowing pixel sparks and dark floating ash flakes continuously emitted around `ClientWorldState.fuelFirePatches()`, burning/wrecked vehicles, and active `craterSmolders`.
2. **Combat-Reactive Micro-Details (hooked directly into existing `Sector0ParticleEmitter` impact/shot/vehicle handlers):**
   - **Lingering Post-Explosion Dust Veil:** significant impacts (`tntEqKg >= 0.8`) and main cannon muzzle blasts spawn a secondary layer of broad, low-alpha, ground-tinted dust clouds (`6–12 s` lifetime, drifting slowly with `windVecXZ`) in addition to the existing fast blast ring — visibly hanging in sunbeams and illuminated by follow-up shots/explosions.
   - **Gunfire Dust Kickup:** prone/crouched rifle fire and heavy MG bursts near dry ground/sand kick up subtle micro-dust puffs around the muzzle.
   - **Water Impacts & Vehicle Water Spray:** when `handleImpact`, `WeaponBulletImpact`, or `tickVehicleParticles` detects water at/below the impact or vehicle tracks/wheels, emit crisp pixel-art white/cyan water spray plumes + mist + register a ripple in `Sector0WaterRenderer` instead of dry dirt clods!
   - **Rain-Damped Dust:** dry dust opacity and lifetime scale smoothly down with `wetness01` while dark mud clods and fine water-mist spray increase.

---

### 5.6 Optics, Post-Effect Precedence & Conflict Prevention Contract

Every single camera/optical mode in Sector-0 has an explicit, unit-tested contract:

| Active Mode | `cinema_*` | `Sector0WaterRenderer` | `s0_godrays` / Vignette / Rain Beads | `s0_concussion` | `s0_weapon_fx` | `s0_medical_fx` | `s0_uav_signal` | Ambient Dust Motes |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :---: |
| **On Foot (Normal)** | Active (`tier`) | Active (`tier`) | Full (`1.0`) | If concussed | If active | If injured | Off | Active |
| **On Foot + 3D Magnified Scope ADS (`ScopeParams.z > 0.04`)** | Active (`tier`) | Active (`tier`) | **Attenuated:** godrays `0.30×`, vignette `0.0×`, rain beads `0.0×`, shockwave depth-guarded `> 1.25 m` | If concussed | Active (DoF/chrom) | If injured | Off | Active (never on lens) |
| **Tank / Vehicle 3P or Unmagnified** | Active (`tier`) | Active (`tier`) | Full (`1.0`); rain beads `0.0×` if enclosed | Immune if enclosed | If active | If injured | Off | Active |
| **Tank DAY Magnified Optic (`firstPersonOptics`)** | Active (`tier`) | Active (`tier`) | **Attenuated:** godrays `0.35×`, vignette `0.0×`, rain beads `0.0×`, haze `0.85×` | Localized glare only (`<= 0.22`) | If active | If injured | Off | Active |
| **Tank FLIR (`sector0:flir`)** | **Yield (OFF)** | **Yield (OFF)** | **OFF** | **Yield (OFF)** | **Per existing `GameRendererMixin` contract (unchanged)** | Reduced/yield per existing bridge | Off | **Thermal-suppressed (OFF)** |
| **Tank NVG (`sector0:nvg`)** | **Yield (OFF)** | **Yield (OFF)** | **OFF** | **Yield (OFF)** | Active (IR spot/glare) | Per existing bridge | Off | **Suppressed (OFF)** |
| **Infantry Binocular P43 NVG** | **Yield (OFF)** | **Yield (OFF)** | **OFF** | **Yield (OFF)** | Active (P43 tubes + glare) | Per existing bridge | Off | **Suppressed (OFF)** |
| **UAV Camera (EO or FLIR)** | **Yield (OFF)** | **Yield (OFF)** | **OFF** | **Yield (OFF)** | **Yield (OFF)** | Per existing bridge | **Strictly LAST** | **Suppressed (OFF)** |
| **Artillery Strategic Camera** | Active (grade only; fog/haze = `0`) | **Yield (OFF)** | **OFF** (`0.0`) | **Yield (OFF)** | **Yield (OFF)** | **Yield (OFF)** | Off | **Suppressed (OFF)** |
| **External Iris / Oculus Active** | **Yield (OFF)** | **Yield (OFF)** | **OFF** | **Yield (OFF)** | 2D HUD glare fallback | Per existing bridge | Active | Active (world VFX) |
| **`ShaderTier.OFF` (`F8`)** | **OFF** | **OFF** | **OFF** | Active if concussed | Active if triggered | Active if injured | If UAV active | Minimal/OFF (combat VFX unchanged) |

**Additional anti-conflict invariants:**
- **Foreground 1P Depth Guard (`1.25 m`):** whenever `firstPersonOnFoot` is true, fog, godrays, SSAO, rain wetness, and shockwave refraction skip pixels with linearized `viewZ <= 1.25 m`, preventing any halo or fog tint on 1P weapons, 3D scope housings, hands, or 1P body.
- **No double darkening:** `s0_atmosphere.fsh` multiplies its subtle vignette by `Optics0.y` (`0.0` in any 3D scope, tank optic, or strategic view).
- **Safe `PostEffect` validation:** `Sector0ShaderBridge.resolveActivePostEffect` continues to probe `ShaderManager.isPostEffectValid(id, LevelTargetBundle.MAIN_TARGETS)` so any GPU/driver compilation failure degrades silently with zero crash or log spam.

---

### 5.7 Config, Presets & UI (`Sector0ShaderConfig` & `Sector0ShadersScreen`)

Extend `Sector0ShaderConfig` (persisted in `config/sector0-shaders.properties`, defaulting to `true` on upgrade) with two independent user-facing toggles matching the existing minimal UI layout:
- `waterReflectionsEnabled` (`Вода и отражения: ВКЛ/ВЫКЛ`) — independent of `cinema_*` post-passes (still gated by `tier != OFF`, Iris, FLIR/NVG, UAV, Strategic View).
- `sunRaysAndWeatherEnabled` (`Лучи солнца и погода: ВКЛ/ВЫКЛ`) — independent of `atmosphereEnabled` (`Sector0ShaderBridge.resolveActivePostEffect` activates `cinema_*` whenever any of `dynamicLights || bloom || atmosphere || sunRaysAndWeather` is enabled, keeping existing `UavSignalShaderBridge` overloads backward-compatible).

Update `Sector0ShadersScreen` (`F8` / Video Settings → `Шейдеры Sector-0`) descriptions and preset budget hints (`0.0 мс` / `< 1.0 мс` / `< 2.2 мс` / `< 3.8 мс`) cleanly without cluttering the screen.

---

### 5.8 Verification & Live GPU QA Strategy

1. **Automated Unit Tests (`client/src/test/java`):**
   - Preserve all existing assertions (`Sector0ShaderBridge.UBO_VEC4_COUNT == 57`, `UBO_SIZE_BYTES == 912`, `OrdnanceAssetRegistryTest`, `RenderMathTest`, `FpvFlightPredictorTest`, `GearAnimationAndAudioTest`).
   - Add `Sector0AtmosphereTest`:
     - Verifies `Sector0AtmosphereBridge` UBO size (`16 * vec4 = 256` bytes), finite-float guards (`NaN`/`Infinity` clamped cleanly), and zero-allocation ring-buffer packing.
     - Verifies weather & biome smoothing (wetness build/dry curves, snow vs. liquid rain separation, desert arid detection, indoor sky-exposure attenuation, lightning decay).
     - Verifies combat haze accumulation/rain-accelerated decay, shockwave ring pool cap (`4`) and expiry, and water ripple pool cap (`8`).
     - Verifies the full **Optics & Conflict Matrix** (every row of Section 5.6: FLIR, Tank NVG, Infantry P43 NVG, 3D Scope ADS, Tank DAY Optic, UAV EO/FLIR, Strategic Camera, Iris, `ShaderTier.OFF`).
     - Verifies greedy chunk-section water-surface quad extraction & cache invalidation (exposed water only, submerged/covered water skipped, zero floating quads).

2. **Live GPU Verification via `sector0-qa` MCP (`qa_filmstrip` Mandatory):**
   Run against `target\debug\sector0_server.exe` with zero OpenGL/ShaderManager errors in logs (`F3+T` reload + live `F8` switching) and inspect stitched contact sheets via `read_file`:
   - **Strip 1 — Time-of-Day & Godrays:** dawn → noon → golden-hour sunset → night sweep looking across trees/vehicles toward sun; verify distinct Living Vanilla+ palettes, warm/cool lighting split, clean sun rays, and zero banding/flicker.
   - **Strip 2 — Weather & Wetness Transition:** clear → rain → thunderstorm → clear; verify outdoor wetness sheen, raindrop water rings, denser fog, godray suppression, lightning flash, and indoor shelter attenuation (entering a roofed structure cleanly drops wetness/rain beads/godrays).
   - **Strip 3 — Water Fluidity, Reflections & Depth Occlusion:** camera orbit over flowing/still water with a tank parked partially in water + nearby explosion; verify animated pixel ripples, Fresnel sky/sun/explosion glints, water splashes, and **zero reflection bleed-through** across the tank hull or shoreline.
   - **Strip 4 — Combat Micro-Details & Concussion:** 120mm cannon shot + HE shell impact + burning wreck + nearby grenade concussion; verify volumetric explosion fog glow, expanding depth-guarded shockwave refraction ring (zero 1P gun warp!), lingering post-blast dust veil, embers, and concussion dust-veil coupling.
   - **Strip 5 — Full Optics & Conflict Matrix:** cycle On-Foot → 3D Scope ADS → Infantry P43 NVG → Tank DAY Optic → Tank FLIR → Tank NVG → UAV EO/FLIR → Artillery Strategic View → `F8` presets (`OFF/LOW/MEDIUM/HIGH`); verify clean yielding, zero double-vignette/fog blur inside scopes, zero `!JUMP`/`camera_snap` regressions.

---

## 6. What's Left to the Builder

The builder may settle the following implementation details without coming back for design approval, as long as all invariants above hold:
- Exact color-grading coefficients, fog start/density constants, Fresnel curves, and godray falloff exponents (tuned visually against `qa_filmstrip` captures).
- Exact MC `26.4-snapshot-7` `RenderPipeline` registration / uniform binding mechanism for `Sector0WaterRenderer` (`sector0:core/water_surface`), including whether water dynamic-light reflections sample a compact `vec4[4]` top-light subset or share `Sector0ShaderData`.
- Exact pixel-art frame count and animation timing of `water_still.png` / `water_flow.png` inside the built-in `sector0:vanilla_plus_atmosphere` resource pack (must stay 16×16 vanilla pixel-art style).
- Exact internal resolution ratios for `s0_godrays` (`320×180` vs. `480×270` or dynamic fraction) and chunk-section rebuild throttle cap per frame to stay comfortably within the per-tier GPU frame budgets.
- Whether `s0_water_surface` also handles subtle underwater caustics/tint polish or focuses strictly on above-water surface ripples and reflections (above-water surface is required; underwater tint is optional polish if cheap).
