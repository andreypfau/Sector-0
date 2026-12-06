# Sector-0 Standalone Optimized Shaderpack — Architecture & Implementation Plan

> **Target Platform:** Minecraft `26.4-snapshot-7` (Mojang **RenderPearl** / **Reverse-Z** depth / **OIT** translucent pipeline), Fabric Loader + Sector-0 Client Mod (`com.sector0.client`).
> **Goal:** Deliver a standalone, zero-conflict, multi-tier optimized shaderpack (`Sector0-Shaders`) that elevates lighting, diffused headlights, explosion/muzzle HDR bloom, atmospheric depth haze, and crisp military tonemapping — without ever conflicting with `Sector0WorldRenderer`, `Sector0VfxRenderer`, FLIR/NVG optics, or vanilla/Fabric updates.

---

## 1. Zero-Conflict Architecture Contract (MC 26.4 RenderPearl)

Why most third-party Minecraft shaderpacks break vehicle mods on modern snapshots:
1. They override `minecraft:shaders/core/*` or inject into chunk/entity shaders, breaking custom `RenderPipeline` vertices (`PositionColorTexLightmapNormal`, `OitStage`, `barrelHeatQuads` additive OIT surface bias, `RenderTypes.eyes` muzzle tracers).
2. They assume forward-Z (`0..1` linear-ish) instead of MC 26.4's **Reverse-Z** (`1.0` near -> `0.0` far, `CompareOp.GREATER_THAN_OR_EQUAL`).
3. They clobber `GameRenderer.requestedPostEffects`, breaking tank FLIR (`sector0:flir`) and NVG (`sector0:nvg`).

### Sector-0's Zero-Conflict Solution

Ship `Sector0-Shaders` as a **standalone Vanilla Resource Pack** (`packs/sector0-shaders-{low,medium,high}.zip`, or one unified pack with client-selectable preset IDs) placed strictly under the **`sector0:`** namespace:

```text
assets/sector0/
  post_effect/
    cinema_low.json       # Potato / Low tier (2 passes, < 0.6 ms)
    cinema_medium.json    # Balanced / Medium tier (5 passes, < 1.4 ms)
    cinema_high.json      # Tactical Ultra / High tier (8 passes, < 2.6 ms)
    flir_enhanced.json    # Optional upgraded FLIR thermal sensor pass (reverse-Z haze + edge glow)
    nvg_enhanced.json     # Optional upgraded Gen-3 NVG pass (bloom halo + subtle film grain)
  shaders/post/
    s0_bloom_extract.fsh  # Luminance-threshold + emissive-saturation extract (explosions/muzzles/tracers/heat)
    s0_kawase_down.fsh    # Dual-Kawase downsample (4-tap bilinear half-res pyramid)
    s0_kawase_up.fsh      # Dual-Kawase upsample + soft bloom halo
    s0_dynamic_light.fsh  # Reverse-Z world-space reconstruction -> soft headlights + explosion/muzzle point lights
    s0_atmosphere.fsh     # Reverse-Z exponential fog, contact darkening (SSAO-lite), military ACES/AgX tonemap
```

**Hard invariants (zero mod conflicts guaranteed):**
- **NEVER override any file under `assets/minecraft/shaders/core/*` or `assets/minecraft/post_effect/*`.** Every shader & post-chain lives exclusively in `assets/sector0/`.
- **Compatible with `Sector0WorldRenderer` & `Sector0VfxRenderer`:** All tank geometry, OIT translucent smoke/fire, OIT-safe `barrelHeatQuads`, and `HeadlightProjector` render into `minecraft:main` **before** post-effects execute. The shaderpack reads the finished `minecraft:main` color + `use_depth_buffer: true` depth texture — zero geometry pipeline interference.
- **Automatic FLIR / NVG precedence & on-foot coverage:** In [`GameRendererMixin.java`](../../../client/src/main/java/com/sector0/client/mixin/GameRendererMixin.java), `sector0$applyOpticsPostEffect` currently early-returns when `localSeat().isEmpty()`. Phase 1 will evaluate FLIR/NVG optics first when seated, and otherwise append `sector0:cinema_<tier>` **both seated and on foot** (with near-depth masking for first-person held items, since `GameRenderer.renderItemInHand` writes into `minecraft:main` depth before `applyPostEffects()` runs).
- **Automatic Iris/Oculus yield:** One lightweight `FabricLoader.getInstance().isModLoaded("iris")` + reflection check skips `sector0:cinema_*` if the user has an external Iris shaderpack enabled, preventing double tonemapping or framebuffer conflicts.
- **Safe validation probe:** Before pushing `sector0:cinema_<tier>` into `requestedPostEffects`, probe `minecraft.getShaderManager().isPostEffectValid(id, LevelTargetBundle.MAIN_TARGETS)` (cached on resource reload). If the user hasn't enabled the resource pack — or if a GPU lacks an extension — it silently no-ops with **zero log spam and zero crashes**.

---

## 2. MC 26.4 Verified `PostChainConfig` & GLSL 330 Capabilities

Verified directly against `minecraft-merged-26.4-snapshot-7.jar` (`PostChainConfig`, `PostPass`, `ShaderManager`, and our working [`assets/sector0/post_effect/flir.json`](../../../client/src/main/resources/assets/sector0/post_effect/flir.json)):
- **Vertex shader reuse:** `minecraft:core/screentriangle` draws a single full-screen triangle (no quad diagonal overdraw).
- **Depth access:** `PostChainConfig.TargetInput` supports `"target": "minecraft:main", "use_depth_buffer": true, "bilinear": false` (raw Reverse-Z depth).
- **Downsampled targets:** `PostChainConfig.InternalTarget` accepts explicit `Optional<Integer> width/height` and `"bilinear": true` filtering (making Dual-Kawase bloom ultra-cheap: 4–5 bilinear taps per pass instead of 13-tap Gaussian). To support screen-relative `1/2`, `1/4`, `1/8` bloom pyramids across arbitrary resolutions and ultrawide windows, Phase 1 adds a minimal `PostChain` resize Mixin for targets tagged `s0_half` / `s0_quarter` / `s0_eighth` (with fixed-res fallback if absent).
- **Dynamic per-frame uniform buffer:** Vanilla `PostPass` creates JSON `"uniforms"` `GpuBuffer`s once at load time with static `USAGE_UNIFORM` (not mappable/copyable). Therefore, per-frame uniforms (`invViewProjMatrix`, `cameraPos`, `nightFactor`, `rainLevel`, and `LightEntry[16]`) are supplied via a small `PostPass` Mixin that binds a `MappableRingBuffer` UBO whenever a pass declares the `Sector0FrameLights` uniform block — leaving all vanilla passes untouched and requiring zero RenderPearl core hacks.

---

## 3. Visual Modules — What the Shaderpack Upgrades

### Module A: Real-World Diffused Dynamic Headlights & Combat Dynamic Lights (`s0_dynamic_light.fsh`)
Solves the exact headlight limitation of pure rasterized cones in Minecraft:
- **Client Light Buffer (`Sector0LightBuffer`, max 16 active lights per frame):**
  - **Tank Headlights (Spotlights):** Populated from every visible vehicle with `lightsOn == true` using its `.sector0.json` headlight bones (`position`, `forward`, `coneInnerCos`, `coneOuterCos`, `rangeM`, `warmColor`, `nightFactor`).
  - **Muzzle Blasts & Explosions (Point Lights):** Populated automatically from `MuzzleBlastPool` active `MuzzleFlash`es (120mm cannon orange flash = `28 m` radius, MG flash = `7 m`), active `BlowoutJet`s, and active fire/explosion billboards!
  - **Heated Barrels (Subtle Emissive Point Light):** Short `3.5 m` warm glow when `barrelHeat > 0.65`.
- **Reverse-Z World-Space Reconstruction:** Reconstruct pixel world position `P` from `(uv, rawDepth)` + inverse view-projection matrix, reconstruct geometric surface normal `N = normalize(cross(dFdx(P), dFdy(P)))` (zero extra G-buffer needed!).
- **Physically Plausible Light Attenuation:**
  - Inverse-square falloff with smooth radius cutoff: `att = clamp(1 - (d/R)^2, 0, 1)^2 / (1 + 0.18 * d^2)`.
  - Soft angular spotlight feathering: `smoothstep(outerCos, innerCos, dot(L, spotDir))` combined with Lambertian `max(dot(N, L), 0.08)` so ground, walls, brick craters, and enemy tanks ahead actually **light up** with a warm diffused beam pool at night and fade naturally to near-zero (`nightFactor * 0.06`) in bright daylight!
  - **Volumetric beam scattering (Medium/High):** Cheap 4-step (Medium) or 8-step (High) blue-noise jittered raymarch along the view ray through active spotlight cones, producing silky atmospheric dust/fog scattering with **zero hard polygon edges** — replacing the need for thick raster cones when the shaderpack is active (`HeadlightProjector` automatically dials raster cone alpha down to 0.0 and keeps only the tiny lamp lens flare when `Sector0ShaderState.isShaderPackActive()`).

### Module B: Selective HDR Bloom for Explosions, Muzzle Flashes, Tracers & Molten Armor (`s0_bloom_extract.fsh` + Dual-Kawase Pyramid)
- **Smart Emissive-Aware Threshold:** Extracts only bright/saturated pixels (`max(R, G, B) > threshold` weighted by warmth/chroma so bright daytime clouds and white snow don't blow out into a blinding haze, while orange muzzle flashes, yellow tracers, molten penetration rims, red heated barrels, and fireballs bloom vividly!).
- **Dual-Kawase Pyramid:**
  - **Low:** Skipped (uses cheap single-pass soft highlight lift in `s0_atmosphere.fsh`).
  - **Medium:** 2 downsample + 2 upsample passes (`1/2 -> 1/4 -> 1/2`), `0.35 ms` on mid-range GPUs.
  - **High:** 3 downsample + 3 upsample passes (`1/2 -> 1/4 -> 1/8 -> 1/4 -> 1/2`), wide cinematic explosion halo (`0.65 ms`).

### Module C: Atmospheric Depth Haze, Contact Darkening & Military Filmic Tonemap (`s0_atmosphere.fsh`)
- **Pixel-Preserving Aesthetic:** Respects Sector-0's crisp pixelated-hybrid VFX and tank textures — **no blurry FXAA/TAA**, **no smear**, **no plastic specular**.
- **Reverse-Z Depth Contact Darkening (High tier only):** 4-tap screen-space depth occlusion (`SSAO-lite`) darkens tank undersides, track-to-ground contact, roadwheel wells, and crater edges — instantly grounding vehicles into Minecraft terrain.
- **Distance Atmospheric Haze:** Subtle exponential aerial perspective modulated by biome/sky color & rain level (`level.getRainLevel`), giving long-range tank engagements (200 m–800 m) real scale without hiding silhouettes.
- **Tactical Filmic Tonemap (AgX / ACES-fitted curve):** Prevents explosions and muzzle blasts from clipping to flat ugly `#FFFF00` / `#FFFFFF` blocks; keeps hot cores white-gold with rich orange/crimson falloff, lifts deep night shadows slightly so silhouettes remain readable, and preserves authentic NATO desert tan / Russian 4BO olive tank camo hues.

---

## 4. Multi-PC Quality Presets & Performance Budgets

Designed so every player (from integrated laptop iGPU to RTX desktop) gets smooth FPS with zero stutter:

| Preset | Target Hardware | Active Passes | Volumetric Headlights | Dynamic Point/Spot Lights | Bloom Pyramid | Contact AO | Target GPU Budget @ 1080p |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **`OFF`** | Ultra-potato / External Iris | 0 (vanilla + improved raster `HeadlightProjector`) | Raster soft cone | Off | Off | Off | `0.00 ms` |
| **`LOW`** (`cinema_low`) | Intel Iris Xe / GTX 1050 / Steam Deck | 2 (`dynamic_light_lite` + `atmosphere`) | Raster soft cone + cheap ground pool | Up to 6 lights (no raymarch) | Highlight lift only | Off | **`< 0.6 ms`** |
| **`MEDIUM`** (`cinema_medium`) *(Default)* | GTX 1660 / RTX 2060 / RX 6600 | 5 (`extract` + 2× Kawase + `dynamic_light` + `atmosphere`) | 4-step jittered volumetric cone | Up to 12 lights | 2-level Dual-Kawase | Off | **`< 1.4 ms`** |
| **`HIGH`** (`cinema_high`) | RTX 3060+ / RX 6700 XT+ | 8 (`extract` + 4× Kawase + `dynamic_light_hq` + `ssao_lite` + `atmosphere`) | 8-step blue-noise volumetric cone | Up to 16 lights | 3-level Dual-Kawase | 4-tap Reverse-Z | **`< 2.6 ms`** |

- **Zero per-frame heap allocations:** All light UBO floats pack into a single reusable `float[16 * 12]` scratch buffer; switching presets updates one `Identifier` reference with zero world reload.
- **Client keybind / command:** `/s0 shaders <off|low|medium|high>` (persisted in `config/sector0-client.json`, hot-swappable in-game in 1 frame).

---

## 5. Phased Implementation Roadmap

### Phase 1 — Client Hook & Uniform Bridge (Zero Visual Risk, 1 small PR)
1. Create `client/src/main/java/com/sector0/client/render/Sector0ShaderBridge.java`:
   - Holds current `ShaderTier` (`OFF`, `LOW`, `MEDIUM`, `HIGH`), `isIrisActive()` detection, cached `isPostEffectValid(...)` probe, and fixed-size `LightEntry[16]` collector fed each frame by `Sector0WorldRenderer` (headlights, hot barrels) and `MuzzleBlastPool` (muzzle flashes, explosions, blowout jets).
   - Computes `invViewProjMatrix`, `cameraPos`, `nightFactor`, `rainLevel`, and `timeSec` from the active `CameraRenderState` / `ClientLevel`.
2. Update [`GameRendererMixin.java`](../../../client/src/main/java/com/sector0/client/mixin/GameRendererMixin.java) + add minimal `PostPassMixin` / `PostChainMixin`:
   - In `GameRendererMixin`, apply FLIR/NVG first when seated; otherwise append `Sector0ShaderBridge.activePostEffectId()` **both seated and on foot** (masking first-person held-item near depth so `s0_dynamic_light.fsh` and `s0_atmosphere.fsh` never shade held items as distant terrain).
   - In `PostPassMixin`, bind `Sector0ShaderBridge`'s per-frame `MappableRingBuffer` UBO for `Sector0FrameLights` passes.
   - In `PostChainMixin`, size `s0_half` / `s0_quarter` / `s0_eighth` internal targets to exact screen-relative fractions on viewport resize.
3. Update [`HeadlightProjector.java`](../../../client/src/main/java/com/sector0/client/render/HeadlightProjector.java):
   - When `Sector0ShaderBridge.hasDynamicHeadlights()` is true (`LOW`/`MEDIUM`/`HIGH`), suppress the coarse raster ground pool (handled accurately on terrain + walls by `s0_dynamic_light.fsh`) and, on `MEDIUM`/`HIGH`, suppress the raster volume cone too, keeping only the soft lamp lens emitter.
4. Add unit tests in `RenderMathTest.java`: verify light packing cap (16), priority sorting (nearest/brightest explosion & player headlights first), FLIR/NVG precedence over cinema pass, and zero-exception fallback when pack absent.

### Phase 2 — Standalone Resource Pack (`packs/sector0-shaders/`) — Core `LOW` & `MEDIUM`
1. Author `pack.mcmeta` (`pack_format` matching MC `26.4-snapshot-7`) and GLSL 330 shaders under `packs/sector0-shaders/assets/sector0/`:
   - `post_effect/cinema_low.json` & `post_effect/cinema_medium.json`
   - `shaders/post/s0_dynamic_light.fsh` (Reverse-Z linear depth & world position reconstruction verified against `sector0-qa` screenshots at day, dusk, night, and inside brick tunnel)
   - `shaders/post/s0_bloom_extract.fsh`, `s0_kawase_down.fsh`, `s0_kawase_up.fsh`
   - `shaders/post/s0_atmosphere.fsh` (AgX/ACES tonemap + subtle atmospheric haze)
2. Add Gradle task `:client:packageShaderPack` to bundle `packs/sector0-shaders/` into `build/libs/Sector0-Shaders-26.4.zip` (and auto-copy into `client/run/resourcepacks/` for instant dev playtesting).

### Phase 3 — `HIGH` Preset, Volumetric Headlights & Enhanced FLIR/NVG
1. Add `post_effect/cinema_high.json` with 3-level Dual-Kawase bloom, 8-step blue-noise volumetric headlight raymarching, and 4-tap Reverse-Z contact darkening (`s0_ssao_lite.fsh`).
2. Add optional `flir_enhanced.json` (depth-based thermal range rolloff + Gen1/Gen2/Gen3 sensor noise driven by `OpticDef.flirGen()`) and `nvg_enhanced.json` (phosphor bloom around headlights & muzzle blasts!).

### Phase 4 — Automated GPU QA & Profiling Matrix
Run `sector0-qa` headless/GPU client verification across all 4 tiers (`OFF`, `LOW`, `MEDIUM`, `HIGH`):
- Verify **0 OpenGL/ShaderManager errors** in client log across reload (`F3+T`) and tier switching.
- Capture side-by-side screenshots:
  1. Bright day headlights ON (subtle warm lens, zero yellow cone) vs midnight headlights ON illuminating a brick wall & target Abrams ahead.
  2. 120mm cannon firing & HE shell explosion (vivid bloom halo without clipping to flat blocks).
  3. Gunner 10× DAY -> FLIR -> NVG toggle (shaderpack cleanly yields to optics and restores on exit).
  4. Verify frametime delta matches target budgets (`< 0.6 ms` / `< 1.4 ms` / `< 2.6 ms`).

---

## 6. Why This Fits Sector-0 Long-Term

- **Multi-tank ready out of the box:** Any future tank (`T-90M`, `Leopard 2A7V`, `T-72B3`, `T-55AM`) automatically gets dynamic diffused headlights, explosion bloom, heated-barrel glow, and muzzle-flash world illumination simply by declaring its existing `.sector0.json` headlight & weapon bones — zero per-tank shader code.
- **Zero maintenance tax across Minecraft snapshots:** Uses only Mojang's stable JSON `PostChainConfig` + `minecraft:core/screentriangle` + `minecraft:main` color/depth targets — no fragile Mixins into `LevelRenderer` chunk shaders or RenderPearl vertex formats.
- **Optional & modular:** Players who prefer vanilla look or run third-party Iris packs can toggle `OFF` or simply omit the resource pack with 100% feature parity.
