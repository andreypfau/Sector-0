# Modeling & Pixel-Art Blueprint (MCSP Standard for Sector-0)

This guide gives exact geo-unit dimensions (`32 u = 1 m`), geometry construction patterns, `2.0 px/u` per-face UV rules, and curated discrete pixel-art palettes verified against MCSP (`m4`, `scar`, `ak74`, `dvl10`) and Sector-0's visible Minecraft arms.

---

## 1. Exact Per-Class Proportion Blueprints (`32 u = 1 m`)

All coordinates are in **raw `.geo.json` space** where:
- Forward (muzzle) = **`-Z`**, Rear (buttstock) = **`+Z`**
- Up = **`+Y`**, Down = **`-Y`**
- Weapon's **RIGHT** side (ejection port, AK/SVDS/AWM bolt handle) = **`-X`** (because `WeaponWorldRenderer` mirrors `-X` via `scaling(-invU, invU, invU)`!)
- Bore axis height = **`Y ≈ 2.20–2.45 u`** (rifles/snipers), **`Y ≈ 1.95–2.20 u`** (pistols); pistol grip top meets lower receiver around **`(0, 0.20, +0.20)`** so `hand_right_ik` sits near **`(0, -1.60, +1.05)`**!

### A. Assault Rifles (`ak12_2023`, `m4a1_block2`) — Target `60–86` Gun Cubes (`128×128`)
| Part | Width X (u) | Height Y (u) | Length Z (u) | Key Silhouette Details |
|---|---|---|---|---|
| Upper + Lower Receiver | `2.15–2.30` | `3.60–4.00` (`Y=0.0..3.8`) | `10.5–11.5` (`Z=-5.5..+5.5`) | Chamfered top rail (`1.35 u`), recessed ejection port + `0.06 u` flat dust-cover/selector, magwell flare (`2.45 u`), `0.06 u` alpha-cutout trigger guard (`1.9×1.1 u`) |
| Handguard (Hollow Shell!) | `2.15–2.35` | `2.65–2.95` (`Y=0.95..3.75`) | `10.5–12.5` (`Z=-17.0..-5.5`) | Left/Right **`0.06 u` flat alpha-cutout plates** with crisp M-LOK / cooling slots (`alpha=0`) revealing dark `45°`-rotated barrel inside + slim solid top/bottom rail spines! |
| Barrel + Muzzle | `0.80–0.90` (`45°` Z) | `0.80–0.90` | `16.0–18.5` (`Z=-22.0..-5.5`) | Single `45°`-Z-rotated barrel cube + gas block + slim muzzle collar (`1.15 u`) + open flash-hider prongs / dual-chamber brake |
| Pistol Grip | `1.52–1.60` | `4.40–4.70` | `2.20–2.45` | **2–3 stacked blocks** with **`+18°..+20°` X-rot** (bottom rakes rearward `+Z`!), beavertail upper merge + subtle flared heel |
| Stock | `1.55–1.85` | `4.80–5.40` | `8.5–9.8` (`Z=+5.5..+14.8`) | Contrasting buffer tube (`1.15×1.15` `45°` on M4, folding hinge on AK-12) + angled cheek rest + textured dark rubber buttpad + open sling slot |
| Curved Magazine (separate asset) | `1.36` | `7.2–8.2` | `3.2–3.5` | **3 rotated segments** (`-4°`, `-9°`, `-15°` X-rot curving forward `-Z`!) + **2 staggered `45°`-rotated golden brass rounds** visible on top (`round_top_1`, `round_top_2`)! |
| Bolt / Charging Handle | `1.20` (`bolt`) / `1.45` (`handle`) | `0.95` / `0.55` | `3.8–4.4` | Bright brushed steel bolt visible inside port; AK/SVDS thin protruding `-X` hooked handle (`-1.15..-2.10 X`), M4 rear T-handle |

### B. Bolt-Action Sniper (`awm_338`, MCSP `dvl10`-inspired) — Target `62–88` Gun Cubes (`128×128`)
| Part | Width X (u) | Height Y (u) | Length Z (u) | Key Silhouette Details |
|---|---|---|---|---|
| Chassis + Action Receiver | `2.25–2.45` | `3.85–4.20` (`Y=-0.1..3.9`) | `11.5` (`Z=-5.8..+5.7`) | Distinctive OD-green AI thumbhole chassis wrapping a dark fluted steel action (`1.90 u`), full-length Picatinny rail (`alpha=0` notched side edge), flush `0.06 u` cutout trigger guard |
| Chassis Forend + Free-Float Shroud | `2.15–2.30` | `2.45–2.75` (`Y=0.8..3.4`) | `11.8` (`Z=-17.6..-5.8`) | Tapered lower OD chassis with `0.06 u` side vent plates (`alpha=0`) + long free-float **`0.95×0.95 u` `45°`-rotated heavy fluted dark steel barrel** extending to `Z = -26.2 u` (`muzzle_awm_brake` adds `3.1 u` dual-chamber solid baffled brake)! |
| Thumbhole Stock | `1.65–1.95` | `5.20–5.70` | `9.8` (`Z=+5.7..+15.5`, total bare L = **`41.7 u`**) | Open thumbhole frame (top cheek riser + bottom monopod strut + rear vertical buttpad) + angled **`+18°` X-rot** ergonomic grip (`1.55 × 4.50 × 2.30 u`) |
| Manual Bolt (`bolt_carrier`) + Handle (`charging_handle`) | `1.05` (`45°` bolt) | `0.95` | `6.8` | Bright silver fluted bolt body belongs to **`bolt_carrier`** (slides `+Z`, does NOT roll); swept `-X` bolt arm + tactical knob (`X = -2.25 u`) belongs to **`charging_handle`** (`pivot=[0, 2.55, 1.20]`, child of `bolt_carrier`) so `-60°` Z rotation lifts only the handle cleanly ABOVE the receiver! |
| Box Magazine (`mag_awm_5`, separate asset) | `1.38` | `4.6` | `3.6` | Crisp matte-black `.338 LM` steel box mag with flared baseplate + 2 big golden `.338` brass cartridges on top! |

### C. Semi-Auto DMR (`svds`) — Target `60–86` Gun Cubes (`128×128`)
| Part | Width X (u) | Height Y (u) | Length Z (u) | Key Silhouette Details |
|---|---|---|---|---|
| Milled Receiver + Dust Cover | `2.15` | `3.70` (`Y=0.1..3.8`) | `11.5` (`Z=-5.5..+6.0`) | Ribbed stamped/milled steel receiver, side dovetail rail (`0.08 u` flat plate on `+X` left side), big flat `0.08 u` AK-style safety selector (`-X`), `0.06 u` cutout trigger guard |
| Polymer Ribbed Handguard | `2.10` | `2.60` (`Y=1.0..3.6`) | `12.0` (`Z=-17.5..-5.5`) | Tapered dark polymer halves with **`0.06 u` alpha-cutout horizontal vent slots** showing the slim gas tube & `45°`-rotated `0.85 u` barrel (`Z = -26.5 u`) + open hooded front sight post |
| Skeletonized Folding Stock | `1.55–1.80` | `4.90` | `9.8` (`Z=+6.0..+15.8`) | Left-side hinge + top steel tube + **downward-sloping (`-12°` X-rot!)** lower tubular strut + adjustable black polymer cheek pad + ribbed rubber buttpad |
| Pistol Grip & 10-rd Mag | `1.52 × 4.45` (`+19°` X) | `5.8` (mag) | `3.5` (mag) | Angled rearward `+19°` polymer grip; 10-round waffle steel mag curving **forward (`-9°` X-rot!)** with bright `7.62×54R` brass top rounds |

### D. Tactical 9mm Pistol (`glock17`, `42–60` cubes) & Heavy Magnum Pistol (`deagle_50`, `48–68` cubes) (`128×128`)
> **CRITICAL:** Never make pistols `< 1.5 u` wide or `< 10 u` long! Minecraft hands will completely engulf them. Build pistols with crisp, bold, blocky Minecraft-tactical presence!

| Part | `glock17` (u) | `deagle_50` (u) | Key Silhouette Details |
|---|---|---|---|
| Slide (`bolt_carrier`) | `W=1.68 × H=1.48 × L=10.6` (`Z=-7.4..+3.2`) | `W=1.96 × H=1.75 × L=12.8` (`Z=-9.2..+3.6`) | Chamfered top edges (2 narrow `45°` or stepped top rails), crisp rear & front serrations in pixel art, **open ejection port recess** revealing dark barrel hood (Glock) or **bright golden `.50 AE` chamber + triangular fluted barrel** (Deagle), glowing 3-dot green tritium sights (Glock) / combat black blade sights (Deagle) |
| Barrel (`barrel_assembly`) | `0.78×0.78 × L=6.8` (`45°` Z, `Z=-7.6..-0.8`) + hood `1.05×0.78×2.1` | `1.12×1.12 × L=8.8` (`Z=-9.4..-0.6`, triangular fluted top rib) | Dark blued steel muzzle crown peeking `0.2 u` past slide (Glock); iconic fixed heavy triangular fluted stainless barrel with golden `.50 AE` chamber breech (Deagle) |
| Lower Frame (`receiver`) | `W=1.62 × H=1.05 × L=10.2` | `W=1.88 × H=1.18 × L=12.2` | Under-barrel Picatinny dust-cover rail, extended beavertail tang, **`0.06 u` alpha-cutout trigger guard** with `-16°` curved trigger inside, slide-stop lever (`bolt_catch` on `+X` left side!) |
| Pistol Grip (`pistol_grip`) | `W=1.52 × H=4.85 × D=2.35`, **`+17°` X-rot** | `W=1.64 × H=5.10 × D=2.65`, **`+16°` X-rot** | **REARWARD rake (`+16°..+17°`)**, textured stippled FDE/charcoal panels (Glock) or contoured black wrap-around rubber panels (Deagle), flared magwell heel |
| Magazine (`mag_glock_17` / `mag_deagle_7`) | `W=1.22 × H=4.95 × D=1.95`, **`+17°` X-rot** | `W=1.34 × H=5.15 × D=2.35`, **`+16°` X-rot** | Matches grip rake angle **1:1**, extended basepad, bright brass `9×19` / `.50 AE` top rounds |

---

## 2. MCSP Geometry Recipes (The 4 Tricks That Eliminate "Clunky Blockiness")

1. **45°-Rotated Round Parts (`barrel`, `bolt`, `buffer_tube`, `suppressor`, `rounds`):**
   - A `0.85 × 0.85 × 18.0 u` cube rotated `[0, 0, 45]` catches two distinct lighting planes on its diamond facet and reads instantly as a cylindrical steel barrel/bolt/suppressor in 1 cube!
2. **Thin `0.06 u` Alpha-Cutout Plates (`M-LOK handguard`, `trigger_guard`, `AK selector`, `Picatinny teeth`):**
   - Because Sector-0 uses `RenderTypes.entityCutout(texId)` (NoCull + binary alpha cutout), a `0.06 u` plate with `alpha=0` slots shows crisp see-through holes from BOTH sides with zero Z-fighting and zero extra cubes!
   - Always place a darker core (`barrel_assembly`, dark receiver interior wall) behind cutout handguard slots so depth reads immediately in 1P and 3P.
3. **Hollow `0/9` Optics (`optic_pm2_8x`, `optic_pso1_4x`, `optic_eotech_exps3`, `optic_1p87`):**
   - Build every scope tube or holosight hood from **4 separate thin outer walls (`top`, `bottom`, `left`, `right`)** around an empty interior bore, plus external elevation/windage turrets (`0.8–1.0 u` cubes) and rail clamp feet. NEVER put a solid cube across the line of sight!
4. **Zero-Drift Anchor Bones:**
   - Every cube belongs to its functional bone (`receiver`, `handguard`, `pistol_grip`, `stock`, `barrel_assembly`, `bolt_carrier`, `charging_handle`, `trigger`, `fire_selector`, `bolt_catch`, `irons_front`, `irons_rear`).
   - Empty marker bones (`muzzle_point`, `eject_port`, `sight_iron_aim`, `hand_right_ik`, `hand_left_ik`, `slot_optic`, `slot_muzzle`, `slot_underbarrel`, `slot_tactical`, `slot_mag`, `slot_mag_extra`, `camera`) have `cubes: []` and exact pivots copied verbatim into `.sector0.json`.

---

## 3. Exact `2.0 px/u` Per-Face UV & Curated Pixel-Art Texturing Recipe

### UV Allocation Contract
- Texture size: **`128×128`** for firearms & optics, **`64×64`** for magazines.
- For every cube of size `(sx, sy, sz)` and every face of 2D dimensions `(w, h)`:
  - `uv_w = max(1, int(round(w * 2.0)))`
  - `uv_h = max(1, int(round(h * 2.0)))`
  - Exception: omit degenerate faces of `0.06 u` flat cutout plates (or give their 1px edge strip a `1×uv_h` dark metal strip while their two broad faces share or mirror the cutout alpha rectangle).
- Pack faces with a strict shelf packer (`1 px` padding around every packed island; raise `AssertionError` if `y + h > tex_h` — NEVER wrap back to `(0, 0)`!).
- Note: `0.06 u` thin alpha-cutout plates are explicitly exempted from `p90 <= 2.2 px/u` on their `0.06 u` rim faces and may share their cutout UV rectangle across their front/back broad faces.
- Result check across all solid faces (`dim > 0.15 u`): `p10(px/u) >= 1.8`, `median(px/u) ≈ 2.0`, `p90(px/u) <= 2.2`, `0` OOB UVs!

### Curated Discrete Palettes (`24–45` Unique Colors Max!)
Choose **ONLY** from discrete 5-step hue-shifted ramps (cool shadows, warm/neutral highlights) — NEVER add per-pixel Gaussian RGB noise!

| Material Family | 5-Step Discrete Ramp (Dark Crevice → Shadow → Mid → Light → Edge Highlight) | Use For |
|---|---|---|
| **Matte Parkered / Gunmetal Steel** | `#181A1F`, `#252830`, `#343942`, `#454C57`, `#5C6472` | Receivers, barrels, rails, iron sights, brakes, AK-12/SVDS steel |
| **FDE / Desert Tan Anodized** (MCSP M4/SCAR) | `#53473C`, `#6F6152`, `#8A7B69`, `#A3937F`, `#BBAE99` | M4A1 Block II FDE handguard/receiver, Glock 17 FDE frame |
| **OD Olive Drab Polymer** (MCSP DVL-10) | `#28311F`, `#3A462C`, `#4E5D3B`, `#62734B`, `#788B5F` | AWM `.338` chassis, olive accents |
| **Dark Tactical Polymer / Rubber** | `#16171A`, `#212327`, `#2E3136`, `#3D4148`, `#4E535C` | Grips, stocks, PMAGs, Glock slide (`nDLC`), SVDS handguard |
| **Brushed Stainless / Fluted Bolt** | `#5D626B`, `#7C838E`, `#9FA6B2`, `#C2C9D4`, `#E1E6EE` | Desert Eagle stainless body/slide, AWM bolt, AK/SVDS carrier |
| **Terracotta / Copper / Bakelite** | `#5B2B1C`, `#7B3D27`, `#9B5135`, `#B86A4A`, `#CE8461` | M4 buffer tube accent, AK bakelite/wood details |
| **Live Brass / Gold Cartridge** | `#8E6313`, `#BC881D`, `#E3AE2A`, `#F8CC4B` | Top rounds in magazines, Deagle `.50 AE` chamber, ejection port |
| **Tritium / Optic Accent** | `#2EE66B` (green tritium), `#E83B3B` (safety dot / red reticle accent), `#7CB8D4` (lens tint) | Sights, selector marks, objective lens rim |

### Pixel-Art Surface Paint Passes (In Exact Order)
1. **Base fill:** Fill face with ramp index `2` (midtone).
2. **Clustered 2×1 / 2×2 weathered tonal blocks:** Deterministically hash `(u // 2, v)` or `(u // 2, v // 2)` to shift selected pixels by `-1` or `+1` ramp step (~28% coverage) — creates MCSP's signature crisp hand-painted Minecraft camo/wear!
3. **Directional bevel lighting (clamped to `[0, 4]`):** Stack onto Step 2 and clamp strictly to ramp indices `[0, 4]`: top row (`v = 0`) `+1` (highlight), bottom row (`v = h - 1`) `-1` (ambient occlusion), vertical panel seam columns `-1`.
4. **Crisp 1 px mechanical details:** Dark crevice pixels (`idx 0`) for receiver takedown pins, rivets, Picatinny rail notches (every 2 px), slide serrations (alternating dark/mid vertical 1 px stripes at rear/front of pistol slides), grip stippling checkerboard (`idx 1`/`idx 2`), ejection port dark recess!
5. **1-bit binary alpha cutouts (`alpha = 0` ONLY on cutout plates):** Punch crisp rectangular M-LOK vents (e.g. `4×2 px` holes every `6 px` horizontally, framed by `1 px` dark bevel border), trigger-guard open loop (leaving a `1 px` rim around `alpha=0` void + `2 px` dark trigger silhouette inside), and Picatinny top tooth notches!
