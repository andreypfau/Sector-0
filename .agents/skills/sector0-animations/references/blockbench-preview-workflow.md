# Blockbench MCP Live Animation Workflow (v0.4.1 — No Minecraft Needed)

Blockbench 5.2.4 + upgraded **BlockbenchMCP `0.4.1`** (`mcp__blockbench__*`) provides native tools to **load, inspect, surgically edit, measure, preview in 1P/3P contact sheets, and export** both weapon `.animation.json` clips AND 11-bone Minecraft player body animations in `< 1 second` — BEFORE exporting to `assets/` or booting Minecraft.

---

## 1. Connection Check & Safety

- Call `blockbench:get_status`. If unreachable, ask the user to start Blockbench and enable `Tools -> Start MCP Server`.
- **Tab hygiene:** Never modify or close the user's pre-existing open tabs (e.g. `tac_klesh2ps`). Open preview work in a fresh tab via `load_project` or `new_project`, and close ONLY your temporary tab via `close_project` when finished.
- **Note on `execute_script`:** Only needed for rare edge cases now — all standard Bedrock I/O, keyframe editing, auditing, and contact-sheet previews are native MCP tools.

---

## 2. Weapon Reload / Draw / Recoil Workflow (Native One-Call I/O)

### A. Load `.geo.json` + `.png` + `.animation.json` in ONE Call
```json
load_project({
  "path": "F:/mine_wars/Sector-0/assets/weapons/ak12_2023/ak12_2023.geo.json",
  "texture_path": "F:/mine_wars/Sector-0/assets/weapons/ak12_2023/ak12_2023.png",
  "animation_path": "F:/mine_wars/Sector-0/assets/weapons/ak12_2023/ak12_2023.animation.json"
})
```
Use `import_animations({ path })` to load additional `.animation.json` files into an open project.

### B. Inspect & Surgically Edit Keyframes Without Rebuilding From Scratch
- **Read full clip:** `get_animation({ animation: "reload_tactical" })` (optional `bone`, `channel` filter) returns sorted keyframes, `post` 2-point snaps, Bezier handles, and `sound_effects`.
- **Author / overwrite tracks cleanly:** `add_keyframes` supports:
  - `replace_existing: true` (replaces any keyframe within `1.5 ms` instead of stacking duplicates)
  - `clear_bones: true` (or `["slot_mag", "left_arm_root"]`) to wipe tracks before rewriting
  - `close_rest: true` (stamps rest `[0,0,0]`/`[1,1,1]` at `t=0` and `t=length` on one-shot actions so reload/draw clips never pop back to idle!)
  - `post: [x, y, z]` for 2-point discontinuous step swaps (`slot_mag` `1 -> 0` on one frame)
  - Bezier handles (`bezier_left_time`, `bezier_left_value`, `bezier_right_time`, `bezier_right_value`, `bezier_linked`)
  - Synced `sound_effects: [{ time, effect }]`
- **Surgical transforms (`edit_animation`):**
  - `retime_to: 3.6` — proportionally scales EVERY bone keyframe, Bezier handle time, AND `sound_effects` cue to hit exact server duration `1:1`!
  - `shift_time: { delta: 0.15, bone?: "..." }` — add anticipation or shift a track cleanly.
  - `delete_keyframes: { bone, channel, from_time, to_time }` — prune stray keys.
  - `mirror: { from_side: "right", to_side: "left", time_offset?: 0.5 }` — X-axis mirror (`pos.x, rot.y, rot.z` negated) + optional gait phase wrap.
  - `copy_pose: { from_time, to_time, bones? }` — lock holds or return to exact sampled pose.
  - `sound_effects` / `clear_sound_effects` — manage timeline sound cues.

### C. Deep Numerical Audit (`analyze_animation` — Always Run Before Visual Preview!)
```json
analyze_animation({
  "animation": "reload_tactical",
  "hz": 40,
  "exclusive_scale_pairs": [["slot_mag", "slot_mag_extra"]],
  "track_distances": [["left_arm_root", "handguard"]]
})
```
Automatically catches:
- **`velocity_spike`**: abrupt visible bone snaps (`deg/s`, `units/s`, single-frame jumps), automatically ignoring hidden `scale == [0,0,0]` bones!
- **`uneven_catmullrom_spacing` & `catmullrom_overshoot`**: flags `> 4:1` Catmull-Rom interval ratios and curve overshoot past surrounding keyframes!
- **`duplicate_keyframe_time`**: keys within `2 ms` on the same track.
- **`dual_visible_overlap`**: verifies single-mag invariant (`slot_mag` & `slot_mag_extra` auto-checked whenever present and scale-animated!).
- **`unclosed_rest_pose`**: catches one-shot clips ending displaced at `t = length`.
- **`sound_effect_out_of_bounds`**: flags cues outside `[0, animation_length]`.
- **Smart `stiff_limbs`**: skips empty 0-cube weapon anchor bones (`left_arm_root`/`right_arm_root`) so weapon models get zero false positives.

### D. Single-Image Contact-Sheet Visual Review (`preview_animation`)
```json
preview_animation({
  "animation": "reload_tactical",
  "times": "keyframes",
  "max_frames": 6,
  "views": ["front_right"],
  "width": 360,
  "height": 300,
  "contact_sheet": true,
  "columns": 3,
  "proxies": [
    { "bone": "slot_mag", "size": [1.8, 6.2, 2.8], "offset": [0, -3.1, 0], "color": "#d99b26" },
    { "bone": "slot_mag_extra", "size": [1.8, 6.2, 2.8], "offset": [0, -3.1, 0], "color": "#e05252" }
  ]
})
```
- `proxies` render as vibrant color-coded Three.js meshes even on `single_texture` Bedrock models and are **100% auto-deleted in `finally`** (never touch Undo or exported geometry!).
- Add `motion_trail: "slot_mag"` or `onion_skin: true` to inspect 3D movement arcs directly on the render.
- Add `save_path` to persist the contact sheet PNG for side-by-side comparison.

### E. Export Clean `.animation.json`
```json
export_animations({
  "path": "F:/mine_wars/Sector-0/assets/weapons/ak12_2023/ak12_2023.animation.json"
})
```
Writes clean 2-space pretty Bedrock/GeckoLib `1.8.0` JSON preserving `catmullrom`, `bezier`, `hold_on_last_frame`, and `sound_effects`.

---

## 3. Sector-0 11-Bone Soldier Body Preview (Vault, Wall Climb, Grenade, Prone Crawl)

Build the exact `16 u = 1 m` articulated Minecraft player rig (`pelvis`, `torso`, `head`, 1P `camera` bone at eye height, `arm_upper/lower_{right,left}`, `leg_upper/lower_{right,left}`) in **ONE native call**:

```json
new_project({ "format": "bedrock", "name": "sector0_parkour_preview", "texture_width": 64, "texture_height": 64 })
create_rig({ "type": "humanoid", "preset": "minecraft_articulated", "slim": false, "include_camera": true })
```

Then keyframe your pose sequence with `add_keyframes`, verify physics with `analyze_animation`, and render BOTH 3P side view AND true unobstructed 1st-person POV (head auto-hidden during 1P capture, FOV restored after!) with a temporary reference obstacle (`"1b"`, `"2b"`, or `"fence"`):

```json
preview_animation({
  "animation": "vault_1b",
  "frames": 6,
  "views": ["left", "first_person"],
  "fov": 75,
  "contact_sheet": true,
  "columns": 4,
  "obstacle": "1b",
  "motion_trail": "arm_lower_right"
})
```

Inspect the returned contact sheet via `read_file` BEFORE porting final angles into Java `ArticulatedPlayerPose` / `HeldItemPoseLibrary` — you catch wall-clipping chests, backwards elbows, upright stiff vaults, and 1P perspective issues in 5 seconds instead of 10-minute Gradle/client cycles.
