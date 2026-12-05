# Sector-0 Milestone 1B — Thin Fabric Client (`26.4-snapshot-7`) & Abrams Renderer Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build the thin Java 25 Fabric client mod (`client/`) targeting Minecraft `26.4-snapshot-7` that connects to `sector0_server` over `sector0:v1` and renders the M1A2 SEPv3 Abrams with procedural conforming pixel tracks, decoupled turret/RCWS + 1st-person optics (zoom/FLIR/NVG/LRF), tactical + X-ray hitcam HUD, overheated glowing barrels, forward dynamic headlights, 3D ejected shell casings, track mud/dust/exhaust/smoke VFX, pixel block blast decals, downed crawl state, and pixel ragdoll/dismemberment.

**Architecture:** All authoritative simulation remains on `sector0_server` (Rust); `client/` is a thin presentation and input layer so Milestone 6 can swap it for `mcrs_minecraft_client` without rewriting game rules. Deterministic logic (binary `sector0:v1` codec, `.geo.json`/`.sector0.json` loaders, skeletal rig + track spline math, interpolation, optics/input state, VFX pools) lives in pure-Java packages verified with fast JUnit 5 tests, while thin Fabric/Minecraft adapters handle networking, 3D world rendering, camera/FOV/FLIR mixins, keybinds, HUD, and particles. Canonical vehicle assets live once in repo-root `assets/vehicles/m1a2_sepv3_abrams/` and are packaged into the mod JAR by Gradle `processResources` (single source of truth).

**Tech Stack:** Java 25 (OpenJDK `25.0.3 LTS`), Gradle `9.8.2` wrapper, `net.fabricmc.fabric-loom` `1.19.7` (unobfuscated Mojang mappings), Minecraft `26.4-snapshot-7`, Fabric Loader `0.20.1`, Fabric API `0.166.0+26.4` (verified release for `26.4-snapshot-7`), Gson (bundled), JOML (bundled), JUnit Jupiter `5.11.4`.

**Spec:** `docs/superpowers/specs/2026-12-05-sector-0-design.md` (Milestone 1 — Criteria #3 & Architecture §5).

## Global Constraints

- **Target Minecraft & Fabric toolchain:** `minecraft_version = 26.4-snapshot-7` (unobfuscated, protocol `1073742169`), `loader_version = 0.20.1`, `fabric_api_version = 0.166.0+26.4`, `loom_version = 1.19.7`, Java `25`, Gradle `9.8.2`.
- **Thin client non-negotiable:** Zero authoritative armor penetration, spalling, suspension physics, cratering, or medical damage math in Java; the client renders server state and sends player inputs/actions over `sector0:v1`.
- **Exact wire contract:** Channel `sector0:v1`, big-endian binary framing `[u16 PROTOCOL_VERSION=1][u8 discriminant][fields...]`, `MAX_SERVERBOUND_FRAME = 32_767`, `MAX_CLIENTBOUND_FRAME = 262_144`, raw bytes inside Minecraft `CustomPacketPayload` (no extra VarInt length prefix — matches `mcrs` `RawBytes`).
- **Coordinate parity with Rust `sector0_data` / `sector0_ballistics`:** `16.0` Blockbench units = `1.0` m; world space is right-handed (`-Z` forward, `+X` right, `+Y` up, bottom `y = 0`). `.geo.json` mirrors X (`+X_geo` left -> `-X_world` left) and uses Bedrock ZYX rotations `(-rz, +ry, -rx)`. World matrix is `T(pos) * R_YXZ(yaw, pitch, roll) * diag(-1/u, 1/u, 1/u) * M_geo`, with baked cube quads wound CCW after X-reflection (`det > 0` outward normals).
- **Minecraft pixel-art voxel aesthetic:** Nearest-neighbor texture sampling (`m1a2_sepv3_abrams.png`, `1024×1024`), cuboid pixel casings/tracks/ragdoll limbs/smoke plumes, and crisp `16×16` procedural pixel-art decals; no photorealistic meshes or textures.
- **No duplicated assets:** `client/build.gradle` pulls `../assets/vehicles/**` into `assets/sector0/vehicles/` during `processResources`; never commit duplicate copies of `.geo.json`, `.sector0.json`, or `.png` under `client/`.
- **Single-repo / no `mcrs` changes:** All Plan 1B edits live inside `client/` (and optional root `.gitignore` / verification doc updates if needed); Rust server crates remain untouched unless an integration bug is proven.

## Review Focus

1. **Malformed or drifted `sector0:v1` frames:** Truncated bytes, wrong `PROTOCOL_VERSION`, unknown discriminant/enum tag, trailing unread bytes, oversized counts (`> MAX_DECAL_BATCH` / `> MAX_SPALL_RAYS` / `> MAX_WHEELS_PER_SIDE`), or `NaN`/`Infinity` floats must throw `Sector0ProtocolException` and be dropped without crashing Netty or corrupting state. *(Pinned in Task 2.)*
2. **Bedrock `.geo.json` X-mirror, yaw sign & quad winding inversion:** Naive negative X scaling turns all normals inward (invisible tank) and un-negated turret yaw rotates opposite to server OBBs; tests must prove CITV sits on `-X_world` (left), RCWS sits on `+X_world` (right), positive `turret_yaw_rad` swings the barrel toward `-X_world`, and baked cube face normals point outward with CCW winding. *(Pinned in Task 3.)*
3. **Unbounded VFX/state leaks on rapid fire, despawn, or disconnect:** Sustained MG/RCWS firing (550–750 RPM), repeated HE blasts, `VehicleDespawn`, or server disconnect must enforce hard pool caps (`MAX_CASINGS = 256`, `MAX_DECALS = 4096`, `MAX_RAGDOLLS = 64`), expire old entries, remove orphaned detached turrets/seat locks, and wipe `ClientWorldState` on disconnect. *(Pinned in Task 2 & Task 6.)*
4. **Optics/FLIR/Zoom FOV & camera lock leaking after exit, knockout, or downed state:** Receiving `FLAG_KNOCKED_OUT`, `MedicalState(lifeState != ALIVE)`, `VehicleDespawn`, disconnect, or pressing Exit (`E`) must immediately restore normal FOV, camera mode, and disable FLIR/NVG overlays. *(Pinned in Task 5.)*
5. **Far-origin precision, `±π` angle wraparound & duplicate turrets:** Chassis interpolation must interpolate `double` world positions before subtracting `cameraPos`, lerp `yaw_rad`/`turret_yaw_rad`/`rcws_yaw_rad` along the shortest angular arc across `±π`, and hide the attached `turret` bone subtree as soon as `FLAG_TURRET_DETACHED` is set so attached and detached turrets never double-render. *(Pinned in Task 4.)*

## File Structure

```text
client/
├── gradlew / gradlew.bat
├── gradle/wrapper/
│   ├── gradle-wrapper.jar
│   └── gradle-wrapper.properties
├── gradle.properties
├── settings.gradle
├── build.gradle
├── src/main/resources/
│   ├── fabric.mod.json
│   └── sector0.mixins.json
├── src/main/java/com/sector0/client/
│   ├── Sector0ClientMod.java                  # ClientModInitializer wiring network, renderers, HUD, input, VFX
│   ├── protocol/
│   │   ├── Sector0Limits.java                 # Exact constants matching crates/sector0_protocol/src/limits.rs
│   │   ├── Sector0ProtocolException.java      # Typed decode/encode validation error
│   │   ├── Sector0Flags.java                  # FLAG_HEADLIGHTS .. FLAG_TURRET_RING_DISABLED + crew mask bits
│   │   ├── Sector0Messages.java               # Enums + ClientMessage / ServerMessage sealed records
│   │   └── Sector0Codec.java                  # Big-endian encodeClient/decodeClient/encodeServer/decodeServer
│   ├── state/
│   │   ├── VehicleClientEntity.java           # Prev/curr VehicleState snapshots, spec/geo ref, local detached turret
│   │   ├── ClientWorldState.java              # Authoritative mirror of vehicles, projectiles, smoke, decals, xray, medical, ragdolls, seat
│   │   └── DetachedTurretSim.java             # Local tumble/bounce integrator matching sector0_vehicle_physics
│   ├── net/
│   │   ├── Sector0Payload.java                # CustomPacketPayload (sector0:v1) + raw-bytes StreamCodec
│   │   └── Sector0Network.java                # PayloadTypeRegistry, ClientPlayNetworking receiver/sender, disconnect reset
│   ├── model/
│   │   ├── GeoModel.java                      # Parsed .geo.json bones, cubes, baked CCW outward quads + UVs
│   │   ├── GeoModelLoader.java                # Gson parser + cube quad baker (box & per-face UV, X-mirror winding fix)
│   │   ├── VehicleSpec.java                   # Parsed .sector0.json schema (turret, tracks, seats, optics, headlights, weapons, shells, armor/modules)
│   │   ├── VehicleSpecLoader.java             # Gson parser + validation against GeoModel
│   │   ├── VehicleAssetRegistry.java          # Loads/caches GeoModel + VehicleSpec + texture Identifier by spec_id
│   │   ├── TrackSplineSolver.java             # Exact Java port of sector0_vehicle_physics::solve_track_links
│   │   └── VehicleRigSolver.java              # Hull-local bone Mat4 solver matching BoneWorldTransforms + wheel offsets/spin
│   ├── render/
│   │   ├── InterpolationMath.java             # Double lerp + shortest-arc angle lerp across ±π
│   │   ├── ThermalGlowColor.java              # barrel_heat [0..1] -> cherry/orange emissive RGBA + FLIR glow
│   │   ├── Sector0WorldRenderer.java          # LevelRenderEvents renderer: vehicles, instanced tracks, overheat glow, detached turret, tracers, headlights
│   │   └── HeadlightProjector.java            # Pixel-friendly forward cone beam + terrain light-patch projection
│   ├── input/
│   │   ├── OpticsState.java                   # Active seat, 1st-person optics flag, zoom index, OpticMode, LRF drop, safety reset
│   │   ├── VehicleInputController.java        # Pure-Java WT decoupled aim, WASD/Space/LMB/seat/ammo/toggle controller + 20 Hz packet builder
│   │   ├── Sector0Keybinds.java               # Fabric KeyBinding registration + Minecraft client tick bridge
│   │   └── BallisticReticleMath.java          # LRF drop mil-offset & screen-space projection for dual reticle
│   ├── hud/
│   │   ├── XRayProjection.java                # Pure-Java hull/turret/module/spall-ray orthographic projection & hitcam timer
│   │   └── Sector0HudRenderer.java            # HudElementRegistry: dual reticle, 1st-person optics + FLIR/NVG frame, tactical HUD, X-ray widget, 7-zone medical HUD
│   ├── vfx/
│   │   ├── ShellCasingPool.java               # Capped (256) physical bouncing/piling 3D pixel casings
│   │   ├── CorpseRagdollPool.java             # Capped (64) articulated 6-limb pixel ragdoll + dismemberment/gibs
│   │   ├── DecalTextureAtlas.java             # Procedural 16×16 pixel-art textures (BlastScorch, ShrapnelChips, TrackRut, BloodPool)
│   │   ├── Sector0VfxRenderer.java            # Renders 3D casings, pixel ragdolls, FLIR-opaque smoke cubes, exposed-face block decals
│   │   └── Sector0ParticleEmitter.java        # Block-material track mud/dirt/sand/snow/sparks, exhaust, muzzle blast dust, overheat wisps, blowout flame
│   └── mixin/
│       ├── CameraMixin.java                   # Seated 3rd-person / 1st-person optic anchor camera + downed crawl eye height
│       └── GameRendererMixin.java             # Optic zoom FOV scaling & FLIR/NVG visual overlay hook
└── src/test/java/com/sector0/client/
    ├── AssetPackagingTest.java                # Task 1: verifies canonical Abrams assets packaged on classpath
    ├── protocol/Sector0CodecTest.java         # Task 2: round-trip, Rust golden hex parity, truncation/NaN/bounds rejection
    ├── state/ClientWorldStateTest.java        # Task 2: despawn, disconnect wipe, decal FIFO cap
    ├── model/GeoAndTrackSolverTest.java       # Task 3: Abrams 53 bones/475 cubes, X-mirror, CCW normals, yaw sign, track spline parity
    ├── render/RenderMathTest.java             # Task 4: ±π wrap lerp, far-origin precision, ThermalGlowColor, detached turret tumble/rest
    ├── input/VehicleInputAndOpticsTest.java   # Task 5: decoupled aim, Space secondary, RCWS seat, knockout/downed/exit optics reset, LRF drop
    ├── hud/XRayProjectionTest.java            # Task 5: X-ray hitcam projection, color tiers, expiry
    └── vfx/VfxPoolsTest.java                  # Task 6: ShellCasingPool cap/bounce/pile, CorpseRagdollPool 3 dismemberment modes + blood decal
```

---

### Task 1: Fabric `26.4-snapshot-7` Gradle Workspace, Wrapper, Shared Assets & Mod Entrypoint

**Files:**
- Create: `client/gradlew`, `client/gradlew.bat`, `client/gradle/wrapper/gradle-wrapper.properties`, `client/gradle/wrapper/gradle-wrapper.jar`
- Create: `client/settings.gradle`, `client/gradle.properties`, `client/build.gradle`
- Create: `client/src/main/resources/fabric.mod.json`, `client/src/main/resources/sector0.mixins.json`
- Create: `client/src/main/java/com/sector0/client/Sector0ClientMod.java`
- Modify: `.gitignore` (ignore `client/.gradle/`, `client/build/`, `client/run/`, `client/.idea/`)
- Test: `client/src/test/java/com/sector0/client/AssetPackagingTest.java`

**Interfaces:**
- Consumes: Repo-root canonical assets `assets/vehicles/m1a2_sepv3_abrams/{m1a2_sepv3_abrams.geo.json,m1a2_sepv3_abrams.sector0.json,m1a2_sepv3_abrams.png}`.
- Produces:
  - Buildable Gradle `9.8.2` + Fabric Loom `1.19.7` project targeting `26.4-snapshot-7` / Fabric Loader `0.20.1` / Fabric API `0.166.0+26.4` on Java `25`.
  - Classpath & JAR resource path `/assets/sector0/vehicles/m1a2_sepv3_abrams/m1a2_sepv3_abrams.{geo.json,sector0.json,png}`.
  - Entrypoint `com.sector0.client.Sector0ClientMod implements ClientModInitializer` with `public static final String MOD_ID = "sector0";`.

- [ ] **Step 1: Bootstrap Gradle `9.8.2` wrapper and Gradle build scripts in `client/`**

Download the official Gradle `9.8.2` wrapper files (`gradlew`, `gradlew.bat`, `gradle/wrapper/gradle-wrapper.jar`, `gradle/wrapper/gradle-wrapper.properties` matching `FabricMC/fabric-example-mod` with `distributionUrl=https\://services.gradle.org/distributions/gradle-9.8.2-bin.zip`) and configure:
- `client/settings.gradle`: Fabric Maven (`https://maven.fabricmc.net/`), `mavenCentral()`, `gradlePluginPortal()`, `rootProject.name = 'sector0-client'`.
- `client/gradle.properties`:
  ```properties
  org.gradle.jvmargs=-Xmx2G
  minecraft_version=26.4-snapshot-7
  loader_version=0.20.1
  loom_version=1.19.7
  fabric_api_version=0.166.0+26.4
  mod_version=0.1.0
  maven_group=com.sector0
  ```
- `client/build.gradle`: apply `id 'net.fabricmc.fabric-loom' version "${loom_version}"`, Java 25 (`options.release = 25`), `minecraft`, `implementation` for `fabric-loader` and `fabric-api` (unobfuscated 26.4 syntax — no `modImplementation`), JUnit Jupiter `5.11.4` (`testImplementation` + `testRuntimeOnly 'org.junit.platform:junit-platform-launcher'`) with `useJUnitPlatform()`, and a `processResources` block copying `file("../assets/vehicles")` into `"assets/sector0/vehicles"` (excluding `*.bbmodel` backup files to keep the JAR slim) while expanding `${version}` in `fabric.mod.json`.
- Update root `.gitignore` to ignore `client/.gradle/`, `client/build/`, `client/run/`.

- [ ] **Step 2: Create `fabric.mod.json`, `sector0.mixins.json`, and `Sector0ClientMod.java`**

- `client/src/main/resources/fabric.mod.json`: `id = "sector0"`, `environment = "client"`, `entrypoints.client = ["com.sector0.client.Sector0ClientMod"]`, `mixins = ["sector0.mixins.json"]`, `depends = { "fabricloader": ">=0.20.0", "minecraft": "26.4-snapshot-7", "java": ">=25", "fabric-api": "*" }`.
- `client/src/main/resources/sector0.mixins.json`: `package = "com.sector0.client.mixin"`, `compatibilityLevel = "JAVA_25"`, empty `"client": []` array (populated in Task 5).
- `Sector0ClientMod`: `public static final String MOD_ID = "sector0";` and `onInitializeClient()` logging initialization via SLF4J.

- [ ] **Step 3: Write the failing test `client/src/test/java/com/sector0/client/AssetPackagingTest.java`**

```java
class AssetPackagingTest {
    @Test
    void packagesCanonicalAbramsAssetsWithoutDuplication() throws Exception {
        String base = "/assets/sector0/vehicles/m1a2_sepv3_abrams/";
        try (var geo = getClass().getResourceAsStream(base + "m1a2_sepv3_abrams.geo.json");
             var spec = getClass().getResourceAsStream(base + "m1a2_sepv3_abrams.sector0.json");
             var tex = getClass().getResourceAsStream(base + "m1a2_sepv3_abrams.png")) {
            assertNotNull(geo, "geo.json must be packaged from ../assets/vehicles");
            assertNotNull(spec, "sector0.json must be packaged from ../assets/vehicles");
            assertNotNull(tex, "texture png must be packaged from ../assets/vehicles");
            assertTrue(geo.readAllBytes().length > 10_000);
            assertTrue(spec.readAllBytes().length > 10_000);
            assertTrue(tex.readAllBytes().length > 10_000);
        }
        assertNull(getClass().getResourceAsStream(base + "m1a2_sepv3_abrams.bbmodel"),
            "bbmodel source backup must not be shipped inside client JAR");
    }
}
```

- [ ] **Step 4: Run Gradle compile & test to verify `26.4-snapshot-7` Loom workspace works**

Run: `cd client; .\gradlew.bat test compileJava`
Expected: Downloads/caches Minecraft `26.4-snapshot-7` + Fabric API `0.166.0+26.4`, compiles `Sector0ClientMod`, and PASSES `AssetPackagingTest`.
*(Note: If `loom_version=1.19.7` requires a minor Gradle/Loom tweak for `26.4-snapshot-7`, verify and pin the exact working Loom release here before committing.)*

- [ ] **Step 5: Commit**

```bash
git add .gitignore client/
git commit -m "feat(client): bootstrap Fabric 26.4-snapshot-7 Gradle workspace and shared assets"
```

---

### Task 2: `sector0:v1` Java Binary Codec, Fabric Networking & `ClientWorldState`

**Files:**
- Create: `client/src/main/java/com/sector0/client/protocol/Sector0Limits.java`
- Create: `client/src/main/java/com/sector0/client/protocol/Sector0ProtocolException.java`
- Create: `client/src/main/java/com/sector0/client/protocol/Sector0Flags.java`
- Create: `client/src/main/java/com/sector0/client/protocol/Sector0Messages.java`
- Create: `client/src/main/java/com/sector0/client/protocol/Sector0Codec.java`
- Create: `client/src/main/java/com/sector0/client/state/VehicleClientEntity.java`
- Create: `client/src/main/java/com/sector0/client/state/ClientWorldState.java`
- Create: `client/src/main/java/com/sector0/client/net/Sector0Payload.java`
- Create: `client/src/main/java/com/sector0/client/net/Sector0Network.java`
- Modify: `client/src/main/java/com/sector0/client/Sector0ClientMod.java`
- Test: `client/src/test/java/com/sector0/client/protocol/Sector0CodecTest.java`
- Test: `client/src/test/java/com/sector0/client/state/ClientWorldStateTest.java`

**Interfaces:**
- Consumes: `Sector0ClientMod.MOD_ID` from Task 1; exact wire specification from `crates/sector0_protocol/src/{limits.rs,messages.rs,codec.rs}`.
- Produces:
  - `Sector0Limits`: `CHANNEL = "sector0:v1"`, `PROTOCOL_VERSION = 1`, `MAX_SERVERBOUND_FRAME = 32_767`, `MAX_CLIENTBOUND_FRAME = 262_144`, `MAX_STR_LEN = 128`, `MAX_WHEELS_PER_SIDE = 16`, `MAX_BARREL_HEATS = 8`, `MAX_MODULE_STATES = 64`, `MAX_PATH_POINTS = 32`, `MAX_SPALL_RAYS = 128`, `MAX_MODULE_DELTAS = 64`, `MAX_DECAL_BATCH = 2048`.
  - `Sector0Flags`: bitmasks `FLAG_HEADLIGHTS = 1 << 0` .. `FLAG_TURRET_RING_DISABLED = 1 << 9`, plus `CREW_DRIVER = 1 << 0`, `CREW_GUNNER = 1 << 1`, `CREW_LOADER = 1 << 2`, `CREW_COMMANDER = 1 << 3`.
  - `Sector0Messages`: enums `OpticMode`, `SeatActionKind`, `ImpactKind`, `DecalKind`, `BodyZone`, `LifeStateKind`, `DismembermentKind` (matching exact `u8` wire tags); sealed `ClientMessage` (`VehicleInput`, `SeatAction`, `LrfPing`, `SmokeDeploy`, `FireExtinguisher`); sealed `ServerMessage` (`VehicleSpawn`, `VehicleDespawn`, `VehicleState`, `ProjectileSpawn`, `ProjectileImpact`, `XRayHit`, `TurretDetach`, `SmokeCloud`, `BlockDecalBatch`, `MedicalState`, `CorpseRagdoll`).
  - `Sector0Codec`: `byte[] encodeClient(ClientMessage)`, `ClientMessage decodeClient(byte[])`, `byte[] encodeServer(ServerMessage)`, `ServerMessage decodeServer(byte[])` throwing `Sector0ProtocolException`.
  - `ClientWorldState`: `apply(ServerMessage, long nowMs)`, `tick(float dtSeconds)`, `clear()`, `Optional<VehicleClientEntity> vehicle(int id)`, `Collection<VehicleClientEntity> vehicles()`, `Optional<SeatBinding> localSeat()`, `setLocalSeat(int vehicleId, String seatId)`, `clearLocalSeat()`, `Optional<MedicalState> localMedical(int localPlayerEntityId)`, `Optional<ActiveXRayHit> activeXRay()`, `List<ActiveProjectile> projectiles()`, `List<ActiveSmokeCloud> smokeClouds()`, `Collection<BlockDecalEntry> decals()`, `List<CorpseRagdoll> drainPendingRagdolls()`, `List<ProjectileSpawn> drainPendingShotEvents()`, `List<ProjectileImpact> drainPendingImpactEvents()`.
  - `Sector0Network`: `register(ClientWorldState state)`, `send(ClientMessage msg)`.

- [ ] **Step 1: Write the failing protocol & state tests (`Sector0CodecTest.java`, `ClientWorldStateTest.java`)**

Include explicit tests for:
1. `roundtripsEveryClientAndServerMessageVariant()` — every one of the 5 `ClientMessage` and 11 `ServerMessage` variants (both `Some` and `None` optionals for `lrfDistanceM`, `crewSwapTimerS`, `hitVehicleId`, `destroyedZone`).
2. `matchesRustGoldenWireBytes()` — exact byte equality against `crates/sector0_protocol/tests/wire_roundtrip.rs`:
   - `SmokeDeploy` -> `{0x00, 0x01, 0x04}`
   - `LrfPing(0x01020304, [1.0f, -2.0f, 0.5f])` -> `{0x00, 0x01, 0x03, 0x01, 0x02, 0x03, 0x04, 0x3F, (byte)0x80, 0, 0, (byte)0xC0, 0, 0, 0, 0x3F, 0, 0, 0}`
   - `VehicleDespawn(0x11223344)` -> `{0x00, 0x01, 0x02, 0x11, 0x22, 0x33, 0x44}`
3. **Review Focus #1 (`rejectsMalformedTruncatedNonFiniteAndOversizedFrames`)**:
   - Strict prefix truncation `0..bytes.length - 1` of encoded `VehicleInput` and `XRayHit` throws `Sector0ProtocolException`.
   - Trailing unread byte (`0xAA`), wrong version (`0x00, 0x02`), unknown discriminant (`0xFF`), invalid bool byte (`0x02`), invalid enum tag (`99`), `Float.NaN` / `Double.POSITIVE_INFINITY` in encode & decode, oversized `decals` count (`MAX_DECAL_BATCH + 1`), and frame length `> MAX_CLIENTBOUND_FRAME` all throw `Sector0ProtocolException` without `OutOfMemoryError` or unchecked exceptions.
4. **Review Focus #3 (`clearsStateOnDespawnAndDisconnectAndCapsDecals`)**:
   - `VehicleDespawn` removes the vehicle and clears `localSeat` if seated in that vehicle.
   - `BlockDecalBatch` repeated past `MAX_DECALS = 4096` evicts oldest entries FIFO (`decals().size() <= 4096`).
   - `clear()` (called on disconnect) wipes vehicles, projectiles, smoke clouds, decals, active X-ray, medical map, pending ragdolls, and local seat.

- [ ] **Step 2: Run tests to verify they fail**

Run: `cd client; .\gradlew.bat test --tests "com.sector0.client.protocol.*" --tests "com.sector0.client.state.*"`
Expected: FAIL (classes not defined).

- [ ] **Step 3: Implement `Sector0Limits`, `Sector0ProtocolException`, `Sector0Flags`, `Sector0Messages`, `Sector0Codec`**

Implement big-endian manual `ByteArrayOutputStream`/`ByteBuffer` reader & writer mirroring `crates/sector0_protocol/src/codec.rs` line-for-line:
- Unsigned `u16` length prefix for strings (UTF-8, strict `CharsetDecoder` with `CodingErrorAction.REPORT` so invalid UTF-8 throws `Sector0ProtocolException`) and slices (`MAX_STR_LEN`, `MAX_WHEELS_PER_SIDE`, etc.).
- Check `Float.isFinite` / `Double.isFinite` on every encode and decode.
- Preallocate lists capped to `Math.min(count, remainingBytes)` so malformed short frames cannot allocate large arrays.
- Verify zero trailing unread bytes at end of `decodeClient` / `decodeServer`.

- [ ] **Step 4: Implement `VehicleClientEntity`, `ClientWorldState`, `Sector0Payload`, `Sector0Network` and wire into `Sector0ClientMod`**

- Inspect `26.4-snapshot-7` Fabric networking classes via `javap` from Gradle cache to confirm exact `CustomPacketPayload` / `Identifier` (or `ResourceLocation`) / `PayloadTypeRegistry` / `ClientPlayNetworking` / `ClientPlayConnectionEvents` signatures.
- `Sector0Payload`: `CustomPacketPayload.Type<Sector0Payload>` for `sector0:v1`; `StreamCodec` writes raw `payload.bytes()` directly (`buf.writeBytes`) and reads all `buf.readableBytes()` (guarding `<= MAX_CLIENTBOUND_FRAME`).
- `Sector0Network.register(state)`: registers both `playS2C()` and `playC2S()` payload types, decodes clientbound bytes with `Sector0Codec.decodeServer`, logs and drops `Sector0ProtocolException` without disconnecting, dispatches `state.apply(msg, System.currentTimeMillis())` on the client thread, and clears `state` on `ClientPlayConnectionEvents.DISCONNECT`.
- Wire `ClientWorldState` singleton and `Sector0Network.register(state)` in `Sector0ClientMod.onInitializeClient()`.

- [ ] **Step 5: Run tests and full compilation to verify pass**

Run: `cd client; .\gradlew.bat test compileJava`
Expected: PASS (`AssetPackagingTest`, `Sector0CodecTest`, `ClientWorldStateTest`, clean `compileJava`).

- [ ] **Step 6: Commit**

```bash
git add client/src/
git commit -m "feat(client): add sector0:v1 binary codec, Fabric networking, and ClientWorldState"
```

---

### Task 3: `.geo.json` + `.sector0.json` Loader, Skeletal Bone Rig & Conforming Track-Link Solver

**Files:**
- Create: `client/src/main/java/com/sector0/client/model/GeoModel.java`
- Create: `client/src/main/java/com/sector0/client/model/GeoModelLoader.java`
- Create: `client/src/main/java/com/sector0/client/model/VehicleSpec.java`
- Create: `client/src/main/java/com/sector0/client/model/VehicleSpecLoader.java`
- Create: `client/src/main/java/com/sector0/client/model/VehicleAssetRegistry.java`
- Create: `client/src/main/java/com/sector0/client/model/TrackSplineSolver.java`
- Create: `client/src/main/java/com/sector0/client/model/VehicleRigSolver.java`
- Test: `client/src/test/java/com/sector0/client/model/GeoAndTrackSolverTest.java`

**Interfaces:**
- Consumes: Packaged `/assets/sector0/vehicles/m1a2_sepv3_abrams/*` from Task 1.
- Produces:
  - `GeoModel`: `textureWidth`, `textureHeight`, `List<GeoBone> bones`, `Optional<GeoBone> findBone(String name)`, `int totalCubes()`. Each `GeoBone` holds `name`, `parent`, `float[3] pivot`, `float[3] rotationDeg`, `Quaternionf restRotationQuat`, and pre-baked `List<BakedQuad> quads` (4 vertices `[x,y,z]` in `.geo.json` rest units, outward normal `[nx,ny,nz]` in `.geo.json` space, normalized `[u,v]` per vertex, with vertex winding reversed so that after X-reflection `diag(-1/u, 1/u, 1/u)` every quad is right-handed CCW outward!).
  - `GeoModelLoader.parse(String json) -> GeoModel` (handles both legacy box UV `[u, v]` + `mirror` and per-face Bedrock UV maps `{north, south, east, west, up, down}` with signed `uv_size` and cube-level `pivot`/`rotation`/`inflate`).
  - `VehicleSpec` / `VehicleSpecLoader.parse(String json) -> VehicleSpec` (full records for `TurretDef`, `TrackSideDef`, `TrackLinkDef`, `ArmorPlateDef`, `ModuleDef`, `SeatDef`, `OpticDef`, `HeadlightDef`, `WeaponDef`, `ShellDef`, `SmokeLauncherDef`, `ExhaustDef`).
  - `VehicleRigSolver.solveHullLocalBones(GeoModel geo, VehicleSpec spec, RigPose pose) -> Map<String, Matrix4f>`:
    - `RigPose(float turretYawRad, float turretPitchRad, float rcwsYawRad, float rcwsPitchRad, float[] leftWheelOffsets, float[] rightWheelOffsets, float leftTrackDist, float rightTrackDist, boolean turretDetached)`.
    - Returns matrices `M_hull_m = diag(-1/u, 1/u, 1/u) * M_geo` (in hull-local meters, ready to left-multiply by `T(chassisPos - cameraPos) * R_YXZ(yaw, pitch, roll)`).
    - Applies exact Rust signs (`rotateY(-turretYawRad)` on `yaw_bone`, `rotateX(+turretPitchRad)` on `pitch_bone`, `rotateY(-rcwsYawRad)` on `rcws_yaw_bone`, `rotateX(+rcwsPitchRad)` on `rcws_pitch_bone`), translates roadwheel bones `wheel_l1..7`/`wheel_r1..7` by `+wheelOffset` along Y and spins wheels/idlers/sprockets around X by `trackDist / radius`, skips `track_belt_left`/`track_belt_right` (hidden for instanced links), and omits the `turret` subtree when `turretDetached == true`.
    - Also provides `solveDetachedTurretSubtree(GeoModel geo, VehicleSpec spec) -> Map<String, Matrix4f>` centered at the `turret` bone pivot (in meters, X-mirrored) so Task 4 can render the tumbling detached turret cleanly.
  - `TrackSplineSolver.solve(TrackSideDef side, float[] wheelOffsets, float travelDistance) -> List<TrackLinkPose>` (exact port of `crates/sector0_vehicle_physics/src/tracks.rs`, returning `TrackLinkPose(float x, float y, float z, float pitchRad)` in `.geo.json` units + `GeoModelLoader.bakeBoxQuads(...)` helper to bake a single pixel track link from `TrackLinkDef.size/uvOrigin/uvSize`).
  - `VehicleAssetRegistry`: lazy classpath/resource cache returning `VehicleAssets(VehicleSpec, GeoModel, List<BakedQuad> leftLinkQuads, List<BakedQuad> rightLinkQuads, Identifier textureId)`.

- [ ] **Step 1: Write the failing test `client/src/test/java/com/sector0/client/model/GeoAndTrackSolverTest.java`**

Include tests loading real `m1a2_sepv3_abrams.geo.json` & `m1a2_sepv3_abrams.sector0.json`:
1. `parsesAbramsGeoAndSpecWithExactCounts()` — 53 bones, 475 cubes, `textureWidth == 1024`, `textureHeight == 1024`, 7 left & 7 right roadwheels, 3 weapons (`m256_120mm`, `coax_m240`, `crows_m2`), 4 seats, 3 optics, 2 headlights.
2. **Review Focus #2 (`preservesBedrockXMirrorYawSignAndOutwardCcwWinding`)**:
   - In rest pose, `commander_sight` (CITV) transforms to `-X_world` (left side of hull) and `rcws_gun` (CROWS) transforms to `+X_world` (right side of hull).
   - Setting `turretYawRad = +Math.PI / 2` rotates the `m256_120mm` muzzle (`barrel` bone) from `-Z_world` (forward) to `-X_world` (left, matching Rust right-handed `+yaw` CCW!).
   - Setting `turretPitchRad = +0.2f` raises the muzzle `+Y_world`.
   - For a unit cube transformed by `diag(-1/16, 1/16, 1/16)`, every baked quad's `(v1 - v0) × (v2 - v0)` points in the same hemisphere as the transformed outward face normal (`dot > 0.99f`, proving CCW outward winding after X-reflection!).
3. `appliesRoadwheelSuspensionOffsetsAndHidesDetachedTurret()` — setting `leftWheelOffsets[3] = 2.0f` shifts `wheel_l4` upward by `2.0 / 16.0` m; `turretDetached = true` removes `turret`, `gun_mantlet`, `barrel`, and `rcws_gun` from solved hull bones while `solveDetachedTurretSubtree` contains them centered at `(0,0,0)`.
4. `trackSplineSolverMatchesRustClosedLoopAndBumpDeformation()` — flat rest pose yields `> 60` evenly spaced links whose `y` sits within `[0.0, 22.0]`; raising middle wheel offset by `+3.0u` lifts links near `z = -0.5` upward; advancing `travelDistance` shifts link phases smoothly without changing link count; `NaN` inputs are sanitized without throwing.

- [ ] **Step 2: Run test to verify it fails**

Run: `cd client; .\gradlew.bat test --tests "com.sector0.client.model.*"`
Expected: FAIL (classes not defined).

- [ ] **Step 3: Implement `GeoModel`, `GeoModelLoader`, `VehicleSpec`, `VehicleSpecLoader`, `VehicleAssetRegistry`**

- Exact `bedrockRotationToQuat(rxDeg, ryDeg, rzDeg)`: `new Quaternionf().rotationZYX((float)Math.toRadians(-rzDeg), (float)Math.toRadians(ryDeg), (float)Math.toRadians(-rxDeg))` — matches `crates/sector0_data/src/geo.rs:99`.
- Cube baking: apply `inflate` on all 6 faces, apply optional cube `rotation` around cube `pivot` (or bone pivot), emit all 6 faces with exact Bedrock UV mapping (support both per-face `uv`/`uv_size` and box UV `[u,v]` with `mirror`), and reverse quad vertex order `(v0, v3, v2, v1)` so X-reflection produces positive CCW winding.

- [ ] **Step 4: Implement `TrackSplineSolver` and `VehicleRigSolver`**

- Port `crates/sector0_vehicle_physics/src/tracks.rs` verbatim (`SPROCKET_STEPS = 6`, `UPPER_STEPS = 8`, `IDLER_STEPS = 7`, `MAX_TRACK_LINKS = 4096`, `pitch_rad = Math.atan2(dy, -dz)`, `rem_euclid` via `Math.floorMod`/positive modulo).
- Port `resolve_geo_bone` from `crates/sector0_ballistics/src/armor_trace.rs` with roadwheel Y offset (`+offset` along Y in `.geo.json` units) and roadwheel/idler/sprocket spin around X (`-trackDist / radius` so forward motion rolls the bottom of the wheel rearward).
- Exclude `tracks_left.belt_bone_to_hide` (`track_belt_left`) and `tracks_right.belt_bone_to_hide` (`track_belt_right`) from rendered hull bones.

- [ ] **Step 5: Run tests and verify pass**

Run: `cd client; .\gradlew.bat test compileJava`
Expected: PASS (all model & track tests pass).

- [ ] **Step 6: Commit**

```bash
git add client/src/
git commit -m "feat(client): add .geo.json/.sector0.json loaders, skeletal rig, and track spline solver"
```

---

### Task 4: 3D World Renderer — Abrams Model, Conforming Pixel Tracks, Detached Turret, Barrel Overheat Glow & Dynamic Headlights

**Files:**
- Create: `client/src/main/java/com/sector0/client/render/InterpolationMath.java`
- Create: `client/src/main/java/com/sector0/client/render/ThermalGlowColor.java`
- Create: `client/src/main/java/com/sector0/client/state/DetachedTurretSim.java`
- Create: `client/src/main/java/com/sector0/client/render/HeadlightProjector.java`
- Create: `client/src/main/java/com/sector0/client/render/Sector0WorldRenderer.java`
- Modify: `client/src/main/java/com/sector0/client/state/VehicleClientEntity.java`
- Modify: `client/src/main/java/com/sector0/client/state/ClientWorldState.java`
- Modify: `client/src/main/java/com/sector0/client/Sector0ClientMod.java`
- Test: `client/src/test/java/com/sector0/client/render/RenderMathTest.java`

**Interfaces:**
- Consumes: `ClientWorldState`, `VehicleClientEntity` (Task 2); `VehicleAssetRegistry`, `VehicleRigSolver`, `TrackSplineSolver`, `GeoModel` (Task 3).
- Produces:
  - `InterpolationMath`: `double lerp(double a, double b, float t)`, `float lerpAngleRad(float a, float b, float t)` (shortest arc across `±π`), `Quaternionf chassisRotationYXZ(float yaw, float pitch, float roll)`.
  - `ThermalGlowColor`: `int glowArgb(float barrelHeat)` (`0` transparent below `0.15`, ramping cherry `#991A05` at `0.35` -> bright glowing orange `#FF6A10` at `0.75` -> white-hot orange `#FFB84D` at `1.0`), `float glowAlpha(float barrelHeat)`.
  - `DetachedTurretSim`: local ballistic integrator (`step(float dt, SolidBlockQuery world)`) matching `crates/sector0_vehicle_physics/src/detached_turret.rs` (gravity `-9.81`, air drag `0.15`, bounce `0.22`, ground clearance `0.4m`, rest stop) initialized from `TurretDetachMsg` and held on `VehicleClientEntity`.
  - `HeadlightProjector`: computes forward volumetric cone quads + terrain-raycast ground illumination patch quads from `HeadlightDef` (`pos`, `dir`, `cone_deg`, `range_m`) in camera-relative coordinates.
  - `Sector0WorldRenderer.register(ClientWorldState state, VehicleAssetRegistry assets)`: hooks into Fabric `26.4-snapshot-7` `LevelRenderEvents` (inspected via `javap` to use exact `26.4-snapshot-7` API) to render vehicles, instanced tracks, emissive barrel heat overlay, detached turrets, projectile tracers, and dynamic headlights.

- [ ] **Step 1: Write the failing test `client/src/test/java/com/sector0/client/render/RenderMathTest.java`**

Include tests covering **Review Focus #5**:
1. `interpolatesAnglesAcrossPiBoundaryAlongShortestArc()` — `lerpAngleRad(3.10f, -3.10f, 0.5f)` wraps across `π` (magnitude `> 3.0`, NOT `0.0`); `lerpAngleRad(-3.10f, 3.10f, 0.5f)` mirrors cleanly.
2. `preservesSubMillimeterPrecisionAtFarWorldCoordinates()` — `lerp(100_000.125, 100_000.625, 0.5f) - 100_000.0` equals `0.375` within `1e-6`.
3. `thermalGlowTransitionsFromOffToCherryToBrightOrange()` — `glowAlpha(0.10f) == 0f`; `glowAlpha(0.50f) > 0.25f`; red channel dominates green at `0.4f`; green rises toward orange at `0.9f`; `NaN` returns `0`.
4. `detachedTurretLaunchesTumblesAndComesToRestOnFlatGround()` — initializing `DetachedTurretSim` from upward velocity `(1.0, 12.0, -0.5)` over a flat `y = -60` floor rises above start, lands, bounces, and reaches `resting == true` at `y >= -59.6` within 10 s; verifying `VehicleClientEntity` hides attached turret when `FLAG_TURRET_DETACHED` is set (never rendering both).

- [ ] **Step 2: Run test to verify it fails**

Run: `cd client; .\gradlew.bat test --tests "com.sector0.client.render.*"`
Expected: FAIL.

- [ ] **Step 3: Implement `InterpolationMath`, `ThermalGlowColor`, and `DetachedTurretSim`**

- `chassisRotationYXZ(yaw, pitch, roll)` uses `new Quaternionf().rotationYXZ(yaw, pitch, roll)` (matching `glam::Quat::from_euler(EulerRot::YXZ, yaw, pitch, roll)`).
- Attach `DetachedTurretSim` inside `VehicleClientEntity` when `ClientWorldState` applies `TurretDetachMsg`, and step active detached turrets on every client tick against the Minecraft `ClientLevel` solid block check.

- [ ] **Step 4: Inspect `26.4-snapshot-7` rendering hooks and implement `HeadlightProjector` + `Sector0WorldRenderer`**

- Inspect `LevelRenderEvents`, `RenderType` / `RenderTypes` / `RenderPipeline`, `MultiBufferSource`, `VertexConsumer`, `LightTexture`, and `OverlayTexture` in the cached `26.4-snapshot-7` + `fabric-api-0.166.0+26.4` jars using `javap`.
- `Sector0WorldRenderer`:
  - Renders each `VehicleClientEntity` using camera-relative `(lerpDouble(prevPos, currPos, pt) - cameraPos)` and `chassisRotationYXZ(lerpAngle...)`.
  - Draws every bone in `VehicleRigSolver.solveHullLocalBones` using `assets.textureId()` with nearest-neighbor cutout/solid render type and block/sky world light sampled at vehicle center (or full-bright `LightTexture.FULL_BRIGHT` when FLIR thermal mode is active!).
  - Draws instanced pixel track links for both sides using `TrackSplineSolver.solve` with interpolated `wheelOffsets` and `trackDistance`.
  - Overlays full-bright translucent emissive quads (`ThermalGlowColor.glowArgb(heat)`) slightly inflated (`1.015x`) over each weapon's `heat_bone` when `barrel_heat[idx] > 0.15f`.
  - When `detachedTurret != null`, renders `VehicleRigSolver.solveDetachedTurretSubtree` at its interpolated world pose (`FLAG_TURRET_DETACHED` hides the hull-attached turret).
  - Draws bright pixel tracer streaks for `ClientWorldState.projectiles()`.
  - When `(flags & FLAG_HEADLIGHTS) != 0`, invokes `HeadlightProjector` to render additive forward pixel light cones from `spec.headlights` plus ground light pools where the beam hits terrain.
- Register `Sector0WorldRenderer` in `Sector0ClientMod.onInitializeClient()`.

- [ ] **Step 5: Run tests and verify full build**

Run: `cd client; .\gradlew.bat test compileJava`
Expected: PASS.

- [ ] **Step 6: Commit**

```bash
git add client/src/
git commit -m "feat(client): add 3D Abrams renderer, instanced tracks, barrel heat glow, detached turret, and headlights"
```

---

### Task 5: Controls, Camera, 1st-Person Optics (Zoom / FLIR / NVG / LRF), Tactical HUD & X-Ray Hitcam

**Files:**
- Create: `client/src/main/java/com/sector0/client/input/OpticsState.java`
- Create: `client/src/main/java/com/sector0/client/input/BallisticReticleMath.java`
- Create: `client/src/main/java/com/sector0/client/input/VehicleInputController.java`
- Create: `client/src/main/java/com/sector0/client/input/Sector0Keybinds.java`
- Create: `client/src/main/java/com/sector0/client/hud/XRayProjection.java`
- Create: `client/src/main/java/com/sector0/client/hud/Sector0HudRenderer.java`
- Create: `client/src/main/java/com/sector0/client/mixin/CameraMixin.java`
- Create: `client/src/main/java/com/sector0/client/mixin/GameRendererMixin.java`
- Modify: `client/src/main/resources/sector0.mixins.json`
- Modify: `client/src/main/java/com/sector0/client/Sector0ClientMod.java`
- Test: `client/src/test/java/com/sector0/client/input/VehicleInputAndOpticsTest.java`
- Test: `client/src/test/java/com/sector0/client/hud/XRayProjectionTest.java`

**Interfaces:**
- Consumes: `ClientWorldState`, `Sector0Network`, `Sector0Messages`, `Sector0Flags` (Task 2); `VehicleAssetRegistry`, `VehicleRigSolver` (Task 3); `InterpolationMath` (Task 4).
- Produces:
  - `OpticsState`: tracks `boolean firstPersonOptics`, `int zoomIndex`, `OpticMode opticMode`, `float currentZoom(OpticDef)`, `float fovDivisor(OpticDef)`, `boolean isFlirActive()`, `boolean isNvgActive()`, `void cycleZoom(OpticDef, int delta)`, `void cycleSensorMode(OpticDef)`, `void resetAll()`.
  - `BallisticReticleMath`: `float ballisticDropMeters(float distanceM, float muzzleVelMps, float dragCoeff)`, `Optional<float[]> projectWorldToScreen(Vector3f camRelWorld, Matrix4f viewProj, int screenW, int screenH)`.
  - `VehicleInputController`: pure-Java controller taking sampled key states + camera ray aim target, emitting `VehicleInput` (at 20 Hz), `SeatAction` (`E` enter nearest `<= 12m` into `driver_main` or `Shift+E` into `rcws_mg`, `E` exit with local exit offset `chassisPos + right * 3m`, `[`/`]` cycle `driver_main`/`rcws_mg`/`gunner_override`/`commander_sight`), `LrfPing` (`V`), `SmokeDeploy` (`G`), `FireExtinguisher` (`F`), toggles (`L` headlights, `T` stabilizer, `1/2/3` ammo slot, `RMB`/`Shift` optics, scroll/`Z` zoom, `K` FLIR/NVG), and **enforcing automatic `optics.resetAll()` + unseating** whenever `FLAG_KNOCKED_OUT`, `MedicalState.lifeState != ALIVE`, vehicle despawn, or disconnect occurs.
  - `XRayProjection`: projects `XRayHit` hull-local meters (`entry_point`, `path_points`, `spall_rays`), `VehicleSpec.modules`, and target turret outline into a `140×100` HUD box with damage color tiers (green `> 0.7`, yellow `> 0.35`, orange `> 0.0`, red/black destroyed) and 5.5 s display fade.
  - `Sector0HudRenderer`: renders dual desired/actual barrel reticle, 1st-person ballistic scope with LRF drop tick & FLIR/NVG framing (with FLIR-opaque screen occlusion when viewing through `SmokeCloud.blocksThermal`), tactical HUD (compass, hull/turret/crew silhouette, speed km/h + gear + RPM, bustle/hull ammo + reload bar + crew-swap countdown, seat label, system flags `STAB/LIGHTS/FPE/SMOKE/FLIR/NVG/LRF/FIRE/BLOWOUT`), X-ray hitcam widget, and Tarkov 7-zone medical HUD + downed crawl banner.
  - `CameraMixin` & `GameRendererMixin`: override seated camera position (3rd-person orbit over turret or exact 1st-person `OpticDef` bone anchor), apply lowered crawl eye height (`0.55m`) when local player `LifeStateKind.DOWNED`, scale FOV by `1 / optics.currentZoom()`, and tint/desaturate viewport for NVG (phosphor green + scanlines) / FLIR (white-hot thermal contrast).

- [ ] **Step 1: Write the failing tests (`VehicleInputAndOpticsTest.java`, `XRayProjectionTest.java`)**

Include tests covering **Review Focus #4** and core controls:
1. `mapsWasdSpaceLmbAndTogglesIntoVehicleInputMsg()` — `W+D+Space` produces `throttle=1, steer=1, fireSecondary=true, firePrimary=false`; `LMB` sets `firePrimary=true`; `1/2/3` selects ammo slots `0/1/2`; `L` toggles headlights; `T` toggles stabilizer.
2. `shiftEnterDirectlyTargetsRcwsSeatAndBracketsCycleAllFourSeats()` — `E` near Abrams emits `SeatAction(ENTER, id, "driver_main")`; `Shift+E` emits `SeatAction(ENTER, id, "rcws_mg")`; `]` cycles `driver_main -> rcws_mg -> gunner_override -> commander_sight -> driver_main`.
3. **Review Focus #4 (`forcesOpticsFovAndFlirResetOnKnockoutDownedDespawnAndExit`)** — enable 1st-person optics + `10x` zoom + `FLIR`, then verify each trigger (`FLAG_KNOCKED_OUT`, `MedicalState(DOWNED)`, `VehicleDespawn`, `Exit`, `disconnect`) immediately restores `firstPersonOptics == false`, `opticMode == NORMAL`, `fovDivisor == 1.0f`, and clears `localSeat`.
4. `computesBallisticDropForLrfRangeAndValidatesXRayProjection()` — `ballisticDropMeters(1000f, 1680f, 0.00018f)` lies in `[1.6f, 2.2f]` (realistic `0.5 * g * t^2`); `XRayProjection` maps hull-local entry/spall points strictly inside the `[0..width, 0..height]` widget bounds and expires after 5.5 s.

- [ ] **Step 2: Run tests to verify they fail**

Run: `cd client; .\gradlew.bat test --tests "com.sector0.client.input.*" --tests "com.sector0.client.hud.*"`
Expected: FAIL.

- [ ] **Step 3: Implement `OpticsState`, `BallisticReticleMath`, `VehicleInputController`, and `XRayProjection`**

- Keep `VehicleInputController` 100% pure Java with injected `Consumer<ClientMessage>` sink so every keybind and state transition is unit-tested without launching Minecraft.
- Ensure `AimWorld` defaults to a raycast up to `2000 m` along the camera look vector (clamping NaN/Inf safely).

- [ ] **Step 4: Implement `Sector0Keybinds`, `Sector0HudRenderer`, `CameraMixin`, `GameRendererMixin`, and register in `sector0.mixins.json` & `Sector0ClientMod`**

- Inspect `26.4-snapshot-7` `Camera`, `GameRenderer`, `GuiGraphics`, `KeyMapping`, and Fabric `HudElementRegistry` / `ClientTickEvents` signatures via `javap` before writing the adapters.
- While seated, suppress vanilla `Space` jump and sync local player position smoothly to the server's `seat_pos` (and apply local `chassisPos + right * 3m` on `Exit` to stay aligned with `vehicle_plugin.rs:831`).
- In `Sector0HudRenderer`, draw crisp integer-pixel lines/rects (no blurry scaling) for compass, dual reticle, 1st-person sight with LRF auto-drop tick, module/crew silhouette, ammo/reload, system flags, X-ray hitcam widget, and 7-zone medical diagram.
- In FLIR mode, draw high-contrast thermal framing and render `SmokeCloud` volumes with `blocksThermal == true` as opaque white-gray thermal clouds occluding targets behind them.

- [ ] **Step 5: Run tests and full compilation to verify pass**

Run: `cd client; .\gradlew.bat test compileJava`
Expected: PASS.

- [ ] **Step 6: Commit**

```bash
git add client/src/
git commit -m "feat(client): add WT controls, 1st-person optics/FLIR/LRF, tactical HUD, and X-ray hitcam"
```

---

### Task 6: Client Pixel VFX — 3D Ejected Shell Casings, Track Mud/Dust, Exhaust/Muzzle/Smoke Clouds, Block Blast Decals & Pixel Ragdoll/Dismemberment + Final Integration Verification

**Files:**
- Create: `client/src/main/java/com/sector0/client/vfx/ShellCasingPool.java`
- Create: `client/src/main/java/com/sector0/client/vfx/CorpseRagdollPool.java`
- Create: `client/src/main/java/com/sector0/client/vfx/DecalTextureAtlas.java`
- Create: `client/src/main/java/com/sector0/client/vfx/Sector0VfxRenderer.java`
- Create: `client/src/main/java/com/sector0/client/vfx/Sector0ParticleEmitter.java`
- Modify: `client/src/main/java/com/sector0/client/Sector0ClientMod.java`
- Test: `client/src/test/java/com/sector0/client/vfx/VfxPoolsTest.java`

**Interfaces:**
- Consumes: `ClientWorldState` (Task 2); `VehicleAssetRegistry`, `VehicleRigSolver` (Task 3); `InterpolationMath` (Task 4); `OpticsState` (Task 5).
- Produces:
  - `ShellCasingPool`: `MAX_CASINGS = 256`, `LIFETIME_S = 15.0f`, `spawn(double x, double y, double z, float vx, float vy, float vz, float caliberMm)`, `step(float dt, SolidBlockQuery world)`, `List<ShellCasing> active()`, `clear()`. Simulates gravity, tumble spin, ground/hull bounce, and resting piles on the tank deck/ground.
  - `CorpseRagdollPool`: `MAX_RAGDOLLS = 64`, `LIFETIME_S = 45.0f`, `spawn(CorpseRagdoll msg)` returning optional synthetic `BlockDecalEntry(BLOOD_POOL)` when `msg.spawnBloodPool()` is true; decomposes humanoid into 6 pixel-art cuboids (`HEAD`, `TORSO`, `LEFT_ARM`, `RIGHT_ARM`, `LEFT_LEG`, `RIGHT_LEG`):
    - `INTACT_RAGDOLL`: all 6 limbs tumble together with velocity + ground bounce.
    - `ZONE_DESTROYED`: hides the destroyed zone (e.g. `Head`) and spawns 10 pixel crimson gib cubes from that zone's origin while remaining body falls.
    - `FULL_BLAST_SCATTER`: detaches and scatters all 6 limbs + 20 pixel gib cubes radially with blast impulse.
  - `DecalTextureAtlas`: generates crisp `16×16` nearest-neighbor `NativeImage` / `DynamicTexture` pixel-art sprites for `BlastScorch`, `ShrapnelChips`, `TrackRut`, `BloodPool`.
  - `Sector0VfxRenderer`: renders 3D brass/steel pixel casings, articulated pixel ragdoll cuboids & gibs, volumetric expanding pixel `SmokeCloud` plumes (opaque in FLIR when `blocksThermal`), and polygon-offset exposed-face `BlockDecalEntry` quads (`face 0..5` matching `sector0_destruct` `Down/Up/North/South/West/East`).
  - `Sector0ParticleEmitter`: runs each client tick to spawn:
    - Block-material-aware track particles (mud/dirt/sand/snow/stone sparks via `BlockParticleOption` / dust) under moving/slipping roadwheels based on the actual block below each wheel + `left_slip`/`right_slip`.
    - Engine exhaust smoke from `spec.exhausts` (scaled by `engine_rpm`, dark black smoke when `FLAG_ENGINE_DISABLED` or engine HP `< 0.5`).
    - Muzzle blast shockwave dust ring on `m256_120mm` `ProjectileSpawn`, plus `ShellCasingPool.spawn` on any weapon with `casing_eject_pos` (e.g. `crows_m2` 12.7mm and `m256_120mm` stub base).
    - Overheat barrel smoke wisps when `barrel_heat > 0.55`, fuel fire flames on `FLAG_FIRE_ACTIVE`, and tall upward flame column from `bustle` roof on `FLAG_BLOWOUT_VENTING`.

- [ ] **Step 1: Write the failing test `client/src/test/java/com/sector0/client/vfx/VfxPoolsTest.java`**

Include tests covering **Review Focus #3** and ragdoll modes:
1. `shellCasingPoolBouncesSettlesAndEnforces256Cap()` — spawning 300 casings keeps `active().size() == 256` (FIFO eviction); stepping a casing above a flat `y = -60` floor drops, bounces, settles at rest (`y >= -60.0`), and despawns after `15.1 s`.
2. `corpseRagdollHandlesIntactZoneDestroyedAndFullBlastScatter()` —
   - `INTACT_RAGDOLL`: 6 limbs present, 0 gibs.
   - `ZONE_DESTROYED` (`Head`, `spawnBloodPool = true`): `HEAD` limb absent (5 limbs left), `>= 8` pixel gibs spawned, returns a `DecalKind.BLOOD_POOL` decal on `face = 1` (Up) at the block below `pos`.
   - `FULL_BLAST_SCATTER`: all 6 limbs detached with diverging velocities + `>= 16` gibs; pool caps at `64` ragdolls and expires after `45.1 s`.

- [ ] **Step 2: Run test to verify it fails**

Run: `cd client; .\gradlew.bat test --tests "com.sector0.client.vfx.*"`
Expected: FAIL.

- [ ] **Step 3: Implement `ShellCasingPool` and `CorpseRagdollPool`**

- Pure Java using the same `DetachedTurretSim.SolidBlockQuery` interface so gravity and ground bounce are unit-tested without Minecraft.
- Wire `ShellCasingPool` and `CorpseRagdollPool` clear calls into `ClientWorldState.clear()` / disconnect handler.

- [ ] **Step 4: Implement `DecalTextureAtlas`, `Sector0VfxRenderer`, and `Sector0ParticleEmitter`, and wire into `Sector0ClientMod`**

- Generate deterministic seeded `16×16` pixel-art RGBA textures for all 4 `DecalKind` values in `DecalTextureAtlas` (zero external image files needed, strictly Minecraft 16px block style).
- Render `BlockDecalEntry` quads offset `0.008m` along face normal `(0=-Y, 1=+Y, 2=-Z, 3=+Z, 4=-X, 5=+X)` so there is zero Z-fighting against world blocks.
- Hook `Sector0VfxRenderer` into `Sector0WorldRenderer`'s `LevelRenderEvents` pass and `Sector0ParticleEmitter` into `ClientTickEvents.END_CLIENT_TICK`.

- [ ] **Step 5: Run full cross-repo verification (Java client JAR + JUnit + Rust workspace)**

Run:
1. `cd client; .\gradlew.bat clean test build`
   Expected: All JUnit 5 tests PASS (`AssetPackagingTest`, `Sector0CodecTest`, `ClientWorldStateTest`, `GeoAndTrackSolverTest`, `RenderMathTest`, `VehicleInputAndOpticsTest`, `XRayProjectionTest`, `VfxPoolsTest`) and produces `client/build/libs/sector0-client-0.1.0.jar`.
2. `$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"; cargo test --workspace`
   Expected: All 64 Rust workspace tests still PASS (`0 failed`), confirming zero regression on `sector0_server`.

- [ ] **Step 6: Commit**

```bash
git add client/src/
git commit -m "feat(client): add 3D shell casings, track/exhaust/smoke VFX, block decals, and pixel ragdoll"
```

---

## Plan Self-Review

1. **Spec coverage:** Every item in Milestone 1 Criterion #3 (`docs/superpowers/specs/2026-12-05-sector-0-design.md:180`) is covered:
   - `sector0:v1` connection & wire parity -> Task 2
   - Abrams `.geo.json` procedural render + conforming 7-wheel pixel tracks -> Tasks 3 & 4
   - VFX of track mud/dust/exhaust/muzzle/blowout/fire/thermal smoke -> Task 6
   - Decoupled turret + dual reticle + 1st-person optics (zoom/FLIR/NVG/LRF) + `Space` secondary & 2nd-player RCWS + tactical HUD + X-ray hitcam -> Task 5
   - Glowing overheated barrel + physical 3D ejected/piling shell casings -> Tasks 4 & 6
   - Forward dynamic headlights -> Task 4
   - Blowout roof flame & detached tumbling turret -> Tasks 4 & 6
   - Pixel block blast/shrapnel/blood decals -> Task 6
   - Downed crawl camera/HUD + Tarkov 7-zone medical HUD + pixel ragdoll/dismemberment -> Tasks 5 & 6
2. **Step scan:** Every task has concrete file paths, exact interfaces, named TDD tests with exact values, and Gradle verification commands; no placeholders or full-file code dumps.
3. **Type consistency:** Checked `Sector0Messages`, `ClientWorldState`, `VehicleClientEntity`, `VehicleRigSolver`, `TrackSplineSolver`, `OpticsState`, `DetachedTurretSim.SolidBlockQuery`, and `VehicleAssetRegistry` signatures across Tasks 1–6 — all names and types align.
4. **Review Focus:** All 5 failure modes are listed once in `## Review Focus` and pinned to explicit unit tests in Tasks 2, 3, 4, 5, and 6.
5. **Proportion:** Concise (~320 lines) compared to the full multi-thousand-line client implementation it specifies.
