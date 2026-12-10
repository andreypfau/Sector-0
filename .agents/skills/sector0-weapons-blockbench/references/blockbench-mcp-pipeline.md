# Blockbench MCP `0.4.1` Weapon & Animation Pipeline

Use the native Blockbench MCP `0.4.1` tools directly — avoid `execute_script` hacks unless a bulk operation requires it.

---

## 1. Strict Tab Hygiene
1. Call `get_status` first. **NEVER close or modify tabs the user already had open.**
2. Open every model via `load_project` (or `new_project`) into its own tab, perform edits/verification/exports, and call `close_project({ force: true })` ONLY on the tab you opened.

---

## 2. Modeling & Texturing Audit Loop in Blockbench MCP
```json
// 1) Load model + texture + animation in one native call
load_project({
  "path": "F:/mine_wars/Sector-0/assets/weapons/awm_338/awm_338.geo.json",
  "texture_path": "F:/mine_wars/Sector-0/assets/weapons/awm_338/awm_338.png",
  "animation_path": "F:/mine_wars/Sector-0/assets/weapons/awm_338/awm_338.animation.json",
  "animation_filter": ["idle", "fire", "bolt_cycle", "reload_tactical", "reload_empty", "draw_first"]
})

// 2) Geometry & UV health check (must have 0 coplanar z-fight, 0 floating parts, 0 OOB UVs)
check_model({})

// 3) Visual multi-angle inspection — ALWAYS inspect every returned PNG via read_file!
screenshot_views({
  "views": ["front_right", "left", "right", "top"],
  "inspect": true,
  "inspect_limit": 4
})
```
**Electron Texture Cache Gotcha:** If you overwrite a `.png` on disk while Blockbench previously loaded that same path, Blockbench's Electron renderer can display the cached old PNG. Either load a fresh filename during preview or verify UV/alpha/palette programmatically with Python before concluding a texture bug!

---

## 3. Animation Validation & Contact-Sheet Preview (`0.4.1`)
Run `analyze_animation` on **every** modified clip (`fire`, `bolt_cycle`, `reload_tactical`, `reload_empty`, `draw`, `draw_first`, `run_loop`):
```json
analyze_animation({
  "animation": "reload_empty",
  "hz": 40,
  "exclusive_scale_pairs": [["slot_mag", "slot_mag_extra"]]
})
```
**Required gate:** `0` issues across:
- `dual_visible_overlap` (magazine swap invariant!)
- `unclosed_rest_pose` (clean return to `[0, 0, 0]`!)
- `velocity_spike` (zero 1-frame teleports!)
- `uneven_catmullrom_spacing` / `catmullrom_overshoot`
- `duplicate_keyframe_time`
- `sound_effect_out_of_bounds`

Then render a **visible-proxies contact sheet** (`preview_animation`) attaching colored proxy boxes to `slot_mag`, `slot_mag_extra`, `hand_right_ik`, and `hand_left_ik` so you can verify hand travel, upward bolt lift, and zero dual-mags at a glance:
```json
preview_animation({
  "animation": "reload_empty",
  "frames": 8,
  "columns": 4,
  "contact_sheet": true,
  "views": ["first_person", "left"],
  "proxies": [
    { "bone": "slot_mag", "size": [1.35, 5.0, 3.2], "offset": [0, -2.5, 0], "color": "#444a54", "name": "mag1" },
    { "bone": "slot_mag_extra", "size": [1.35, 5.0, 3.2], "offset": [0, -2.5, 0], "color": "#d9a536", "name": "mag2" },
    { "bone": "hand_right_ik", "size": [2.2, 2.2, 2.2], "color": "#e2a87c", "name": "rhand" },
    { "bone": "hand_left_ik", "size": [2.2, 2.2, 2.2], "color": "#c88d65", "name": "lhand" }
  ],
  "save_path": "<scratch_dir>/preview_reload_empty.png"
})
```
**ALWAYS inspect the saved contact-sheet PNG via `read_file`**!

---

## 4. Automated Pre-QA Verification Checklist (Run Before GPU QA)
Verify all 8 invariants mathematically across all modified assets:
1. **Texel density uniformity (solid faces `dim > 0.15 u`):** `1.8 <= p10 <= median ≈ 2.0 <= p90 <= 2.2 px/u`, `100%` per-face UV, `0` OOB UV pixels. *(Thin `0.06 u` cutout plates exempt on rim faces / mirrored front-back cutout UVs.)*
2. **Palette discipline:** `24–45` target (`<= 48` hard cap) unique opaque RGB colors per weapon (`12–16`, cap `<= 18` per magazine); alpha values strictly `0` or `255` (no semi-transparent muddy fringes).
3. **Static rotation signs:** Every `pistol_grip` has `rx > 0` (`+15°..+21°`); every `trigger` has `rx < 0` (`-14°..-20°`); curved rifle mags have `rx < 0`; pistol mags match grip `rx > 0`.
4. **Animated bolt lift sign:** Bolt-action `charging_handle` rotates **`rotZ < 0`** (`-58°..-68°`) so knob lifts UP (`+Y`), never down through trigger guard.
5. **Single-mag exclusivity:** At 120 sample points across `reload_tactical` & `reload_empty`, `!(slot_mag_vis && slot_mag_extra_vis)`.
6. **Anchor parity:** `.sector0.json` anchors match `.geo.json` bone pivots within `0.01 u`.
7. **Hollow optics `0/9`:** Zero opaque cubes intersecting the optical axis inside scopes/collimators.
8. **Dual-Client GPU QA (`sector0-qa` + `qa_filmstrip`):** Inspect 1P+3P paired contact sheets (`idle`, `ADS`, `fire`, `bolt_cycle`, `reload`, `sprint`) via `read_file`, then stop all QA clients and servers cleanly!
