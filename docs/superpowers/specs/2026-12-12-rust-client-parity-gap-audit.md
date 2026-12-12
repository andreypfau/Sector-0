# Sector-0 Java/Fabric vs Rust Client — Complete Parity Gap Audit
Date: 2026-12-12 | Branch: `spike/rust-client` (zero fork of `mcrs` `rev = 0a84dab`)

## Slice 1 — Graphics, Shaders, Optics & VFX
1. **[High] Headlight yaw sign & spec offsets** (`render/light_cluster.rs`): `-yaw_rad` inverted vs `+yaw_rad` in `geo_mesh.rs`; hardcoded Abrams coordinates instead of `spec.headlights`; missing `FLAG_IR_SPOTLIGHT` emission under NVG.
2. **[High] Vertical-surface decals culled** (`render/decal_pass.rs`, `shaders/decal.wgsl`, `render/vfx_pass.rs`): fixed `+Y` decal basis discards wall bullet holes, side-face `BlockDecalBatch`, and tank side-armor `VehicleHitDecal`; disabled in `OFF` preset.
3. **[High] `SmokeCloud` lifetime/velocity/thermal-blocking** (`render/vfx_pass.rs`, `shaders/post_final.wgsl`): 12 static puffs ignored `duration_s`/`velocity`/`blocks_thermal`; ESS smoke too opaque in FLIR.
4. **[Medium] Dead `scope_dof` uniform & static vehicle `heat_scale`** (`shaders/post_final.wgsl`, `render/geo_gbuffer.rs`): `status_fx.w` unread; cold wrecks stayed `heat_scale = 1.0`.
5. **[Medium] Caliber/ImpactKind VFX scaling** (`render/vfx_pass.rs`): 7.62mm coax spawned 1.1m fireball; `Ricochet`/`NonPenetration` spawned scorch crater.

## Slice 2 — Playable Vehicles
6. **[High] `VehicleCue::CrewVoice(0..17)` & `TIRE_BLOWN` silent** (`audio.rs`): all crew voices dropped; autoloader vs human loader reload sound not distinguished.
7. **[High] Wheeled cab doors (`F`) missing** (`vehicle/control.rs`, `geo_mesh.rs`): no `KeyF` toggle, door bone animation, or door clank SFX.
8. **[High] Burning wreck, blowout flame jet, charred hull** (`render/vfx_pass.rs`, `render/geo_gbuffer.rs`, `shaders/geo_gbuffer.wgsl`): `FLAG_FIRE_ACTIVE`, `FLAG_BLOWOUT_VENTING`, `FLAG_KNOCKED_OUT` lacked world VFX & dark hull tint; detached turret lost `destroyed_deco_mask`.
9. **[High] `XRayHit` dropped & per-module damage / RCWS MG HUD missing** (`protocol_bridge.rs`, `render/hud_2d.rs`).
10. **[High] 1P seat camera boresight clamp & `FirstPersonCab` hull yaw delta** (`vehicle/camera.rs`): gunner 1P didn't snap/clamp `view_yaw`/`view_pitch` to boresight `±18°/12°`; cab camera didn't track hull rotation delta.

## Slice 3 — Infantry, Weapons & Medical
11. **[High] Magnified optics ADS `eye_anchor` offset** (`infantry/catalog.rs`, `infantry/state.rs`): hardcoded `slot_optic + (0, 1.05, 0)` instead of parsing optic `.geo.json` `eye_anchor` pivot (`acog/1p78/pso1_4x/pm2_8x`), causing rear ocular clipping on long scopes.
12. **[High] Tactical laser beam & dot missing** (`infantry/control.rs`, `render/vfx_pass.rs`): `LaserVis`/`LaserIr`/`FlashlightLaser` emitted no raycasted beam or impact dot.
13. **[High] Grenades not throwable / not rendered** (`infantry/control.rs`, `render/geo_gbuffer.rs`): `ThrowGrenadeMsg` unused; `active_grenades` not rendered.
14. **[High] KIA Respawn soft-lock & Medical Inspection/Treatment missing** (`infantry/control.rs`, `render/hud_2d.rs`, `protocol_bridge.rs`): `MedicalRespawnRequest`, `` ` `` `MedicalInspectQuery` / `MedicalSessionRequest` / `MedicalActionCommit` / `ProvisionConsumeAction` unwired.
15. **[High] 1P viewmodel bolt kick / skeletal offset unused** (`render/viewmodel_pass.rs`, `shaders/viewmodel.wgsl`): `pose.bolt_kick_m` computed but not applied.
16. **[Medium] Missing weapon draw/reload foley, surface crawl SFX, `GEAR_ACTION_TOGGLE_NVG` on `K`, and `reject_reason` toasts** (`infantry/control.rs`, `audio.rs`).

## Slice 4 — UAVs, Artillery Map, Radio/EW, Gear/Inventory, Audio & Secondary Physics
17. **[High] Missing cursor unlock & mouse interaction across ALL Slice 4 modals** (`tactical/mod.rs`, `artillery.rs`, `uav.rs`, `radio_ew.rs`, `gear_ui.rs`).
18. **[High] UAV Mission Tablet (`P`) had no waypoint placement or overhead camera; missing `UavLauncherInteract` (`E` on launcher) & `UavEquipmentAction` (recover/deploy)** (`tactical/uav.rs`).
19. **[High] Missing 3D recon target boxes, 3D Mavic drift-lead projection, `FiberFilamentSync` line rendering, and `UavDropProjectile` 3D rendering** (`tactical/hud_draw.rs`, `render/hud_2d.rs`, `render/geo_gbuffer.rs`).
20. **[High] Artillery Map missing mouse unproject aim, LMB fire/pin, RMB pan, `G` Strategic↔Trajectory camera, mode `4` Multi-Target / `target_b` Creeping Line, cancel (`action: 1`), `ManualQuadrantInput`, and elliptical dispersion** (`tactical/artillery.rs`, `tactical/hud_draw.rs`).
21. **[High] Live 3D projectiles, shell casings, and ragdoll NPCs/corpses invisible** (`render/vfx_pass.rs`, `protocol_bridge.rs`): `projectiles`, `casings`, `corpses`, `RagdollNpcBatch` not drawn.
22. **[High] Radio/EW missing `EwJammerMountAction` (attach/place/pickup), live UDP `ServerRadioRx` IMA-ADPCM audio playback via `sector0_radio` -> `kira`, and squelch toggle** (`tactical/radio_ew.rs`).
23. **[High] Gear/Inventory one-way only**: Plate Carrier lacked `EQUIP_*`/`SWAP_*_PLATE`; Backpack lacked `flags=0` deposit & inventory grid; Weapon Customize lacked attach swap (`>= 0`); Mag Packing lacked `op=0 OpenSession` & `op=2 SwitchBoxSlot` (`tactical/gear_ui.rs`).
24. **[High] Missing continuous audio loops & spatial attenuation** (`audio.rs`): UAV motor loops (`fpv_scream_loop`, `mavic_buzz_loop`, `puma_motor_loop`, `shahed_engine_loop`), `ew/jammer_hum_loop`, `ew/radio_static_loop`, `gear/nvg_hum_loop`, `med/voice/heartbeat_loop`, `med/voice/heavy_breath_loop`, plus `PlaySoundRequest` gain/pitch support.

## Remaining Non-Blocking Visual Differences Kept Out of Spike Scope (Documented)
- Full 3D PiP hand-held screens with clickable 3D bones (`UavWorkbenchPipRenderer`, `TacticalRadioPipRenderer`, `MagPackingPipRenderer`) — implemented as crisp mouse+keyboard native `wgpu` 2D panels with identical server protocol actions.
- Live OS microphone capture (`cpal`) for TX voice — RX voice/stations decoded natively via `sector0_radio` + `kira`, TX sends `RadioPttState` + UDP keepalives.
- Full 7-node articulated 3D PBD ragdoll mesh limbs & 3P remote-player attached weapon/armor meshes (requires `mcrs` entity-ID-to-Transform exposure without fork).
