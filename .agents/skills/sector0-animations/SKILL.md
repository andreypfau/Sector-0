---
name: sector0-animations
description: Use when authoring, modifying, rigging, reviewing, or debugging any 1P/3P player animation, parkour vault or wall climb, grenade/consumable/gear action, weapon model/reload/recoil, first-person camera perspective, or client-server animation sync in Sector-0.
---

# Sector-0 Animations, 1P Perspective & Tactical Voxel Craft

## Overview

**Core principle:** Every animation in Sector-0 must look like a real physical human body moving continuously at monitor FPS (`60–240 Hz`) in a **single unified 1P = 3P world**, with zero 1-frame teleports, zero camera-in-body/wall perspective breaks, zero floating hands, and zero weapon-in-body clipping.

**Violating the letter of these rules is violating the spirit of these rules.** Never trade smoothness, perspective integrity, or visual verification for speed.

**REQUIRED SUB-SKILLS:**
- When building or previewing models/animations in Blockbench: load `blockbench-mcp-modeling` and `modeling-military-blockbench`.
- Before claiming any animation fix complete: load `superpowers:verification-before-completion`.

---

## 1. The 8 Non-Negotiable Sector-0 Animation Laws

1. **Unified 1P = 3P Real Body (No Fake 2D/Detached Hands):** The player's hands in 1P are the SAME physical 2-segment arms seen in 3P. Never split a non-firearm item (grenades, food, syringes, radio, gear) onto a separate legacy 1P-only renderer that disagrees with 3P or breaks look-down body continuity. Firearms use weapon-locked 2-bone IK arms ONLY because rifle sights require millimeter optic alignment; every other item uses the unified 11-bone skeleton.
2. **Zero 1-Frame Teleports (Mandatory Temporal Pose Crossfading):** Stateless `if/else` state flips (`Idle -> PinPull -> Cook -> Throw`, `Idle -> Parkour -> Idle`, `Idle -> Gear -> Idle`, `Ragdoll -> GetUp`, `Reload -> Idle`, `Draw/Holster`) are BANNED from snapping bones directly. Every entity's 11-bone `Pose11` output AND every 1P body/camera offset (`totalRearM`, `rollDropYM`, parkour camera pitch/roll, gear glance pitch, hold-to-IK hand blend) MUST pass through a **`dt`-independent exponential damper or `0.10–0.22 s` smoothstep crossfade** (`alpha = 1 - exp(-dt * rate)` — NEVER raw frame-rate-dependent `* 0.22f`!).
3. **144 Hz Render-Clock Continuity (Never 20 Hz Stepped Motion):** All local AND remote animations (including remote `0x39` roll, parkour, grenades, gear, goggles, provisions) must interpolate smoothly at render FPS. Remote `0x39` quantized progress (`rollProgressQ`, `actionProgressQ`) must NEVER be fed raw at 5 Hz — extrapolate smoothly using the exact action duration table and gently converge on packet arrival.
4. **Single Source of Truth for Durations (Client == Server == JSON):** Every action duration (`reload_tactical`, `reload_empty`, `draw`, `draw_first`, `put_away`, `grenade_pin`, `grenade_cook`, `grenade_throw`, `vault_1b`, `mantle_1b`, `climb_2b`, `gear_*`, `roll`) MUST match across Rust server, Java client controller, remote `smoothRemoteActionProgress01`, and `.animation.json` `animation_length` (target speed scale `1.0x`, never stretching a `0.35 s` clip to `0.70 s` or a `2.0 s` clip to `3.7 s`).
5. **Real-World Biomechanics First (Never Upright Cardboard Hops):** Before writing angles for parkour, crawling, throwing, reloading, or recoil, ground the pose in real human motion (see [references/biomechanics-and-recipes.md](references/biomechanics-and-recipes.md)):
   - **Whole-body involvement:** Pelvis, spine, shoulders, head, BOTH arms, AND legs move together with anticipation, weight shift, overshoot, and follow-through.
   - **No mid-air zero-velocity stalls:** Never split a continuous vault/jump arc into two back-to-back `smoothstep` halves (`smoothstep'(1) == 0` freezes the body dead in mid-air). Preserve entry/exit momentum.
   - **World-locked contact IK must stay reachable:** If a vault/climb apex moves the shoulder farther than `0.86 m` from the planted hand anchor, lower the pelvis/tuck the torso over the obstacle instead of letting the hand detach and float in air.
6. **Unbreakable First-Person Perspective & Zero Clipping:**
   - The 1P camera must NEVER enter a solid wall (e.g., keep wall-climb standoff `>= 0.36 m` from solid face so `0.30 m` player AABB and `0.05 m` camera near-plane stay strictly outside blocks) and NEVER enter the player's own neck, chest, vest, or shoulders (`totalRearM` shifts smoothly, torso front + vest depth stays behind near-plane).
   - Looking down views cleanly from **upper-chest nipple line** down over worn vest/armor and legs — never hollow inside the neck stump.
   - **Hard 3D Clearance Gate:** In EVERY armed stance (standing hipfire/ADS/sprint/reload, crouch, prone idle/ADS/crawl), transform rifle spine points (`buttpad..handguard`) into `torsoM^-1` and `headM^-1` and assert **zero penetration** into torso or head AND **zero floating support hand** (`handTip.distance(target) < 0.015 m`).
7. **Smooth Splines Without Ringing (TaCZ Standard):**
   - Use **centripetal / non-uniform Catmull-Rom** (or Hermite/Bezier) splines for organic motion — NEVER uniform Catmull-Rom across uneven keyframe intervals (ratio `> 4:1` causes wild magazine/arm overshoot).
   - Loop clips (`loop: true`) must wrap tangents cyclically across `t = 0` / `t = length` for `C1` seam continuity.
   - Use `linear` strictly for binary visibility toggles (`scale` `0 <-> 1`) and static holds; keep strict **single-mag invariant** (never both `slot_mag` and `slot_mag_extra` visible simultaneously).
8. **Full-Fledged Seamless Skinned Skeleton (Zero Joint Separation, Vanilla Model Silhouette Preserved):**
   - **NEVER change the visual Minecraft player model at rest** (exact `8×12×4` torso, `4×12×4`/`3×12×4` arms, `4×12×4` legs, `8×8×8` head, exact `64×64` skin, 2nd layers, and `64×32` armor UVs — no spheres, no non-Minecraft proportions).
   - **ZERO joint cracks or limb-from-torso separations ("расслоения") in ANY animation** (run, crouch, prone crawl, vault, climb, ADS, reload, grenade throw, roll):
     - **Continuous skinned elbows & knees:** Replace disconnected rigid boxes (`JOINT_OVERLAP_M = 0.036 m` is 3.5× too small for a `90°` bend!) with a single continuous 2-segment skinned limb mesh sharing a **bisector joint ring (`half-angle`)** so outer joints bend seamlessly with zero V-gap, zero protruding box corner, and zero z-fighting.
     - **Continuous skinned waist / spine + sealed hip sockets:** Split the `8×12×4` torso mesh across `pelvisM` (lower hips) -> bisector waist ring -> `torsoM` (upper chest) with continuous vanilla UVs, AND seat thigh tops inside sealed pelvis hip sockets (`+1.6 px` socket tuck or medial-ring pelvis blend) so leaning/twisting/striding NEVER opens a triangular gap between legs and torso.
     - **Sealed anatomical shoulder sockets + clavicle follow:** Drive subtle anatomical clavicle/scapula translation (`≤ 0.8 px`) as arms raise/reach/abduct AND seal the medial shoulder face into `torsoM` (continuous shoulder crease / tucked inner collar inset by `0.002 m`) so arms NEVER peel away from the chest at any angle — including in 1P (do NOT slice the 1P torso below shoulder level at `y = 9 px` leaving arms floating in air!).
     - **Sealed neck collar:** Subtle `-0.8 px` head base socket tuck inset by `0.002 m` so `±65°` head pitch never reveals a gap under the chin/occiput.
     - **No bone detachment in keyframes:** Child limbs must rotate at their joint sockets, never translate away (`analyze_animation` flags `joint_separation` if `> 1.5 u`).

---

## 2. Tactical Weapon Voxel Style Contract (Superb Warfare / TaCZ / Point Blank)

Match the exact Minecraft military voxel aesthetic approved by the user (see [references/user-taste-and-review-rubric.md](references/user-taste-and-review-rubric.md)):
- **Clean Voxel Budget:** `60–120 cubes` per rifle (bold, readable shapes — never 500-cube aliasing CAD noise, never 15-cube flat bars), `20–36 cubes` per optic (strictly hollow unobstructed bore, `0/9` ray hits), `14–22 cubes` per magazine.
- **True Structural Negative Space:** Perforated/slotted M-LOK/RIS handguards showing the dark barrel inside (thin frame ribs or crisp alpha cutout slots), open trigger guards, open skeletonized stock windows, open muzzle brake ports, visible **bright brass bolt carrier / chamber round** inside the ejection port.
- **Minecraft Pixel-Art Texel Density (`128x128` rifles, `64x64` optics/mags, `NEAREST`):** Deliberate `~2–4 px/u` pixel art with 1px top highlight bevels, dark panel seams, 3-shade camo/tan/olive/gunmetal pixel variation, crisp pale cyan/sky optic lens glints, and bold two-tone contrast (Coyote FDE + matte black, Olive camo + dark steel). Per-face integer UV packing (`box_uv: false`), zero `alpha = 0` holes on opaque surfaces.
- **Real Live-Fire Audio Only:** Firearm gunshots MUST use genuine real-world recorded CC0/Public Domain live-fire masters (`<= 2 ms` onset-to-peak, mono 44.1 kHz Vorbis) — never synthetic/AI firecracker shots.

---

## 3. Mandatory Preview & Verification Workflow

Execute in order — never skip straight to "looks good in code":

1. **Preview in Blockbench MCP FIRST (No Minecraft Boot Needed):**
   - We have upgraded **BlockbenchMCP `0.4.1`** connected to Blockbench 5.2.4 (`load_project` `.geo.json`+texture+animations, `import_animations`, `export_animations`, `get_animation`, `edit_animation`, `add_keyframes` with `post`/`bezier`/`close_rest`/`replace_existing`/`sound_effects`, `analyze_animation` with velocity/spline/single-mag/distance checks, `preview_animation` with `contact_sheet`/`first_person`/`proxies`/`obstacle`/`motion_trail`/`onion_skin`, and `create_rig` `preset:"minecraft_articulated"`).
   - Load any `.geo.json` + `.png` + `.animation.json` OR spawn the `minecraft_articulated` 11-bone soldier rig using [references/blockbench-preview-workflow.md](references/blockbench-preview-workflow.md).
   - Run `analyze_animation` (catch velocity spikes, uneven Catmull-Rom spacing/overshoot, dual-mag overlap, unclosed rest poses, sound OOB) AND `preview_animation({ contact_sheet: true, views: [..., "first_person"] })` and inspect the contact sheet with `read_file`. Fix flaws BEFORE exporting to `assets/`.
2. **Mathematical & Contract Unit Tests:**
   - Run full Gradle (`.\gradlew.bat test build --console=plain`) and Rust (`cargo test --workspace`) suites.
   - Any new or modified pose/action MUST include automated assertions for: (a) finite/anatomical joint bounds, (b) transition continuity (`maxDeltaDegPerFrame` across state boundaries — zero snaps!), (c) 3D torso/head clearance & hand-target contact (`< 1.5 cm`), and (d) client-server duration parity.
3. **Dual-Client Live GPU QA (`sector0-qa` MCP):**
   - Spawn BOTH `actor` and `cam` clients (`1280x720`). Single-client F5 is NOT sufficient for verifying remote `0x39` sync, remote roll/parkour/grenade smoothness, or 3P shoulder/head clearance.
   - Capture sequential frames of: 1P POV (including look-down, climb/vault, grenade pin/cook/throw, reload end), 3P BACK/SIDE/FRONT (proving zero weapon-in-body/head clipping & zero floating left hand), and remote peer view. Inspect EVERY screenshot with `read_file`.

---

## 4. Reference Manuals (Load On Demand)

- **[references/biomechanics-and-recipes.md](references/biomechanics-and-recipes.md)** — Exact real-world biomechanics & Sector-0 11-bone / TaCZ recipes for 1B Speed Vault, 2B Wall Climb, Grenade 6-Phase Sequence, Full-Body Prone Crawl, Weapon Reload/Draw/Recoil, Gear, Medical, and Ragdoll Get-Up.
- **[references/blockbench-preview-workflow.md](references/blockbench-preview-workflow.md)** — Ready-to-run BlockbenchMCP `0.4.1` workflows (`load_project` `.geo.json`, `get_animation`, `edit_animation`, `analyze_animation`, `preview_animation` contact sheets/1P POV/proxies/obstacle, `export_animations`, and `create_rig` `minecraft_articulated`) to iterate without launching Minecraft.
- **[references/user-taste-and-review-rubric.md](references/user-taste-and-review-rubric.md)** — User Approved vs Instant-Fail ledger from all playtests + 7 weapon style refs + full P0/P1/P2 Animation & Server Review Rubric.

---

## 5. Rationalization Table & Red Flags

| Excuse | Reality |
|---|---|
| "Just route 1P grenades/items to legacy Pass B for speed" | Breaks unified 1P=3P, causes shoulder seams & missing body/arms on look-down — user explicitly banned detached client-only hands. |
| "Add one 0.18s blend for this specific transition" | Leaves 15 other state boundaries teleporting. Solve pose transitions once in the shared per-entity 11-bone crossfader. |
| "Single-client F5 is enough to verify 3P" | F5 hides 5 Hz `0x39` remote stepping, missing remote durations, dead client->server event senders, and remote parkour anchor drift. |
| "Two smoothstep halves make a smooth vault arc" | `smoothstep'(1) == 0` causes a dead mid-air stop at apex. Use a single continuous cubic/Hermite arc preserving sprint velocity. |
| "Paint M-LOK vents as dark pixels on a solid box" | Looks flat vs the user's 7 reference guns. Carve real negative space (ribbed frame or cutout vents) revealing the dark barrel inside. |
| "Uniform Catmull-Rom is close enough" | On uneven reload timestamps (`>4:1`), uniform Catmull-Rom rings wildly and snaps mags across the viewport. |
| "Skip Blockbench preview, I'll check in Minecraft later" | Iterating keyframes blind wastes 10x time and ships backwards bends & floating contacts. Preview in Blockbench first (< 1 s). |
| "Just hide shoulder/hip/elbow gaps with tiny rigid box overlap (`0.57 px`)" | At `45°–90°` bends, rigid boxes split open `1.4–2.0 px` showing daylight cracks between arms/legs and chest. Use continuous skinned bisector rings + sealed sockets on the exact same `VertexConsumer` pipeline — 100% vanilla silhouette at rest, zero gaps in motion. |

### Red Flags — STOP Immediately
- Any `*= 0.85f` or `+= (target - cur) * 0.22f` without `dt`
- Any instant branch flip in `ArticulatedPlayerPose`, `HeldItemPoseLibrary`, `GearClientState`, or `totalRearM` without damping/crossfade
- Any `setPos` placing player center closer than `0.34 m` to a solid wall face
- Any client duration differing from server Rust duration or JSON `animation_length`
- Any claim of "fixed" without inspecting rendered Blockbench frames AND dual-client `sector0-qa` screenshots via `read_file`
- Any visible daylight gap or wedge separation at shoulders, hips/waist, elbows, knees, or neck during sprint, crouch, crawl, ADS, vault, climb, or grenade throw
