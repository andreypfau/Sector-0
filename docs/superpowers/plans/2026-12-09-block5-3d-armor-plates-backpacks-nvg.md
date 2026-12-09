# Block 5 Implementation Plan — Volumetric 3D Armor, Insertable Plates, Backpacks, All-Damage Routing, Infantry NVG & Gear Animations

**Spec Reference:** [2026-12-09-weapons-animations-immersion-overhaul-design.md](../specs/2026-12-09-weapons-animations-immersion-overhaul-design.md) (§7, §1.5 `0x37`/`0x3C`/`0x3D`/`0x3E`, §8.1)  
**Branch Target:** `feat/weapons-overhaul-block5` (branched from approved `feat/weapons-overhaul-block4`, NEVER merged to `main` until user approval).

---

## Core Non-Negotiable Constraints
1. **Protocol `sector0:v1` Lockstep Parity:**
   - C→S: `0x37 GearActionRequestMsg` (`action_kind: u8`, `param_a: u8`, `param_b: u8`, `flags: u8`).
   - S→C: `0x3C PlayerGearSyncMsg`, `0x3D BackpackContentsSyncMsg`, `0x3E ArmorImpactEventMsg` (`0x37` S→C remains `WeaponHitFeedback`).
   - Cross-language golden hex vectors verified in both `wire_roundtrip.rs` and `Sector0CodecTest.java`.
2. **All 10 3D Gear Items in Creative Inventory Contract:** `helmet_6b47`, `helmet_opscore_fast`, `vest_6b45`, `vest_jpc_avs`, `plate_uhmwpe_3`, `plate_ceramic_4`, `plate_steel_5`, `backpack_assault_small`, `backpack_tactical_med`, `backpack_raid_large` — packaged via `client/build.gradle` (`assets/sector0/gear_models`), with 16×16 icons in `textures/item/`, `items/<id>.json`, `models/item/<id>.json`, `en_us.json`, `ru_ru.json`, `sector0:equipment` tab, and `CreativeInventoryParityTest` green.
3. **ALL Damage Types Routed Through Recalibrated `ArmorLoadout`:** bullets (open face, covered vs high-cut ears, helmet ricochet, independent front/back plates, soft aramid), shrapnel, blast overpressure, blunt impact (melee bash, hull/barrel), fire burn — without changing real ammo stats in `weapons_catalog.json`.
4. **Infantry NVG (`K`) Shader + Audio Muffling:** green-phosphor ocular tube shader (`nvg.json` -> `weapon_fx.json`, 100% compatible with Block 1 3D scopes) + subtle EOP hum + OpenAL EFX low-pass combined cleanly with helmet ear muffling (`6Б47 = 0.62`, `Ops-Core FAST = 0.92`).
5. **No Instant `E`-Screen Armor Swaps + Tactile 5A Plate Swap + Pull-Off-Back Backpack Open/Close:** visible simultaneously in 1P and 3P, with zero clipping against `vest_6b45`/`vest_jpc_avs`, weapons, sprint, prone, or combat roll.
6. **Mandatory Gate (§8.1):** Fresh `pro` `Animation Quality Reviewer` subagent must inspect code, animation tracks, and ALL live `sector0-qa` GPU screenshots and return verdict **`APPROVED`**.

---

## Task Breakdown (TDD-First, Atomic Commits)

### Task 1: Recalibrated `sector0_medical::armor_hook` + Gear Catalog + Protocol `0x37`/`0x3C`/`0x3D`/`0x3E`
- **Files:**
  - `crates/sector0_medical/src/armor_hook.rs` + `crates/sector0_medical/tests/tarkov_medical.rs`
  - `crates/sector0_weapons/src/stamina.rs` (activate `total_gear_kg` encumbrance table: `0..12`, `12..26`, `26..42`, `>42 kg`)
  - `crates/sector0_protocol/src/{messages,codec}.rs` + `crates/sector0_protocol/tests/wire_roundtrip.rs`
  - `client/src/main/java/com/sector0/client/protocol/Sector0{Messages,Codec}.java` + `Sector0CodecTest.java`
- **Physics in `armor_hook.rs`:**
  - Add `ArmorMaterial { Aramid, Uhmwpe, Ceramic, Steel }`, `ArmorZonePlate` fields `material: ArmorMaterial`, `covers_ears: bool`, `ricochet_max_angle_deg: f32`, `ricochet_base_chance: f32`.
  - Recalibrated class stop curve: `Class 2 = 22.0`, `Class 3 = 32.0`, `Class 4 = 44.5`, `Class 5 = 54.0` scaled by `(0.42 + 0.58 * dur_ratio)`; material destructibility (`Steel = 0.28`, `Aramid = 0.40`, `Uhmwpe = 0.45`, `Ceramic = 0.55`, `eff_armor_dmg = armor_damage * 0.35 * destructibility`).
  - Head sub-zones: open face (`side == 0 && v <= 0.68`) bypasses helmet; ears (`side == 2 || 3` && `v <= 0.52`) covered only if `helmet.covers_ears`.
  - Helmet & steel grazing ricochet: `ArmorSurfaceResult::RicochetedOffArmor` when `graze_angle_deg <= ricochet_max_angle_deg`, `P = base * (1 - angle/max)^0.65`, `15%` armor durability loss, `0` flesh damage/bleed, triggers mild acoustic tinnitus + flinch.
  - Non-ballistic attenuation helper `evaluate_environmental_armor_mitigation(armor, zone, side, cause, raw_dmg)` for `Blast` (`×0.72` torso/stomach, `×0.78` helmet), `BluntImpact` (`×0.55..0.65` + reduced fracture chance), `Fire` (`×0.60` torso aramid).

### Task 2: Server Gear State, Backpack Storage, All-Damage Routing & Timed Gear Action State Machine
- **Files:**
  - `crates/sector0_server/src/gear_plugin.rs` (new — `PlayerGearState`, `PlayerBackpackSlot`, `BackpackStorageRegistry`, `GearActionRuntime`, encumbrance mass calculator, `0x37` handler, `0x3C`/`0x3D`/`0x3E` sync)
  - `crates/sector0_server/src/equipment_items.rs` (add 10 gear item definitions + armor-slot-safe durability/NBT writeback for slots `36..39`)
  - `crates/sector0_server/src/{weapon_plugin.rs,ballistics_plugin.rs,destruct_plugin.rs,grenade_plugin.rs,medical_plugin.rs,npc_plugin.rs,vehicle_plugin.rs,main.rs}`
- **Behavior:**
  - Sync worn `Slots[38]` (vest + embedded `front_plate` / `back_plate` NBT) & `Slots[39]` (helmet) -> `PlayerArmorLoadout` + write durability losses back to NBT on hit!
  - Route ALL damage sources through `armor_hook` (small arms, vehicle MG/autocannon, shrapnel with true dome/side coordinates, blast splash, melee bash blunt, fuel fire) and broadcast `0x3E ArmorImpactEventMsg` (sparks/ceramic dust/ricochet clang).
  - Server-authoritative `PlayerBackpackSlot` + `BackpackStorageRegistry` (`12`/`21`/`30` slots, cold storage, hard rejection of nested containers/shulkers/bundles, preserved across `MedicalRespawnRequest`).
  - Reject raw instant `E`-inventory equip/unequip of Sector-0 helmets/vests on slots `38`/`39` so every swap runs through timed `0x37` (`EquipVest 1.20 s`, `UnequipVest 1.00 s`, `EquipHelmet 0.65 s`, `UnequipHelmet 0.55 s`, `SwapPlate 2.20 s`, `OpenBackpack 0.50 s`, `CloseBackpack 0.45 s`).
  - Feed real `total_gear_kg` into `PlayerStaminaComponent` (Block 3 encumbrance curve!).

### Task 3: 3D Volumetric Gear Assets, Creative Inventory Parity & 1P/3P Rendering (`GearAssetRegistry`, `GearWorldRenderer`, `ArticulatedPlayerRenderer`)
- **Files:**
  - `assets/gear/**` (produced by parallel `Blockbench 3D Tactical Gear Modeler` subagent) + `client/build.gradle` (`assets/sector0/gear_models`)
  - `client/src/main/resources/assets/sector0/{items,models/item,textures/item,lang}/`
  - `client/src/main/java/com/sector0/client/gear/{GearAssetRegistry,GearClientState,GearWorldRenderer,PlateCarrierHudOverlay,BackpackScreen}.java`
  - `client/src/main/java/com/sector0/client/render/ArticulatedPlayerRenderer.java`
  - `client/src/main/java/com/sector0/client/radio/EquipmentWorldRenderer.java` (wire live `PlayerArmorPredicate`!)
  - `client/src/main/java/com/sector0/client/Sector0ClientMod.java` + `CreativeInventoryParityTest.java`
- **Rendering & Clipping Prevention:**
  - Attach `helmet_6b47` / `helmet_opscore_fast` to `head` bone; `vest_6b45` / `vest_jpc_avs` (with animated `flap_front`, `flap_back`, `plate_front_bone`, `plate_back_bone`) to `torso` bone; `backpack_*` to `torso` with automatic `+0.08 m` rear offset when vest is worn, secondary spring bounce (`±2.5°`) on sprint, roll tuck, and prone shoulder lift (`0` clipping!).
  - Render 1P & 3P animated gear actions: vest lift-over-head + Velcro cummerbund cinch, helmet buckle snap, tactile 5A front/back flap pull + old plate extract + new plate slide-in + slap shut, and **pull-off-back backpack arc to front chest** with `flap_top` opening `-105°` and physically holding the open 3D pack in front of the torso while managing slots (`B`)!
  - Intercept `E`-inventory click/shift-click on Sector-0 helmets/vests -> close inventory & send `0x37` timed equip/unequip.

### Task 4: Infantry NVG (`K`) Ocular Tube Shader + EOP Hum + Helmet/NVG Audio Muffling
- **Files:**
  - `client/src/main/resources/assets/sector0/post_effect/nvg.json`
  - `client/src/main/resources/assets/sector0/shaders/post/s0_nvg.{vsh,fsh}` (new)
  - `client/src/main/java/com/sector0/client/render/NvgShaderBridge.java` (new, hooked into `PostPassMixin` & `Sector0ClientMod`)
  - `client/src/main/java/com/sector0/client/audio/{Sector0AudioEngine,ConcussionAudioMixer}.java` + `SoundEngineMixin.java`
  - `sounds.json` + `.ogg` gear foley (`gear.vest_velcro`, `gear.helmet_buckle`, `gear.plate_slide_ceramic/steel/uhmwpe`, `gear.backpack_zip_open/close`, `gear.rattle_heavy`, `gear.nvg_hum_loop`, `gear.ricochet_helmet`).
- **Behavior:**
  - `s0_nvg.fsh` renders P43 green phosphor amplification, dynamic film grain, soft binocular ocular tube vignette + lens edge falloff (100% compatible with Block 1 3D scopes & `weapon_fx.json` chaining!).
  - Active NVG plays subtle looping `gear.nvg_hum_loop` and applies OpenAL EFX audio muffling (`AL_LOWPASS_GAINHF = 0.72`), combined cleanly via `Math.min` with `helmet_6b47` (`0.62`), `helmet_opscore_fast` (`0.92`), tinnitus, and drugs!

### Task 5: Full Verification + Live GPU QA + Mandatory Fresh `pro` `Animation Quality Reviewer` Gate (§8.1)
- Run full Rust (`fmt`, `clippy`, `test --workspace`, `build`) + Java (`test`, `jar` including `CreativeInventoryParityTest`) + live `sector0-qa` GPU QA capturing all 10 gear pieces in 1P/3P, vest/helmet equip animations, 5A plate swap front/back, pull-off-back backpack open/hold/close, NVG `K` shader + 3D optic compatibility, helmet ricochet + plate stop sparks, and encumbrance movement feel.
- Run fresh `pro` `Animation Quality Reviewer` subagent inspecting code + ALL live GPU screenshots until **`APPROVED`**.
