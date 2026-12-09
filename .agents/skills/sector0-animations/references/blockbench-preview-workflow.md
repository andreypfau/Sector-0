# Blockbench MCP Live Animation Preview Workflow (No Minecraft Needed)

Blockbench 5.2.4 MCP (`mcp__blockbench__*`) is already installed and connected. Use it to **author, numerically measure, and visually preview** both weapon `.animation.json` clips AND 11-bone player body poses directly in Blockbench in `< 1 second` — BEFORE exporting to `assets/` or booting Minecraft.

---

## 1. Connection Check

Call `blockbench:get_status`. If unreachable, tell the user to open Blockbench desktop and click `Tools -> Start MCP Server`.
**Gotcha:** `require` is NOT defined inside `execute_script`. Always use `Blockbench.read([paths], {}, cb)` and `Blockbench.writeFile(path, {content, savetype})`.

---

## 2. Load & Preview Any Sector-0 Weapon + Animation (with Live Mag & 1P Camera POV)

Run this via `blockbench:execute_script` to load a Sector-0 rifle (e.g., `ak12_2023` or `m4a1_block2`), attach temporary visual mag/hand proxies onto `slot_mag`, `slot_mag_extra`, `left_arm_root`, and `right_arm_root` so you can SEE magazine swaps & hand paths live, and switch straight into Animate mode:

```javascript
const base = 'F:/mine_wars/Sector-0/assets/weapons/ak12_2023/';
const magBase = 'F:/mine_wars/Sector-0/assets/weapons/attachments/mag_ak12_30/';
return new Promise((resolve, reject) => {
  Blockbench.read([
    base + 'ak12_2023.geo.json',
    base + 'ak12_2023.animation.json'
  ], {}, (files) => {
    try {
      Codecs.bedrock.load(JSON.parse(files[0].content), files[0]);
      new Texture({name: 'ak12_2023.png'}).fromPath(base + 'ak12_2023.png').add(false);
      Animator.loadFile(files[1]);

      // Optional: add crisp proxy boxes under slot_mag & slot_mag_extra to spot dual-mag overlap or magwell clipping!
      for (const slotName of ['slot_mag', 'slot_mag_extra']) {
        const grp = Group.all.find(g => g.name === slotName);
        if (grp && grp.children.length === 0) {
          const [px, py, pz] = grp.origin;
          const proxy = new Cube({
            name: slotName + '_proxy',
            from: [px - 0.55, py - 5.2, pz - 1.1],
            to:   [px + 0.55, py + 0.2, pz + 1.1],
            color: slotName === 'slot_mag' ? 3 : 5
          }).addTo(grp).init();
        }
      }
      Modes.options.animate.select();
      Canvas.updateAll();
      resolve({
        cubes: Cube.all.length,
        animations: Animation.all.map(a => ({name: a.name, len: a.length}))
      });
    } catch (e) {
      reject(e && e.stack ? e.stack : String(e));
    }
  });
});
```

### Measure & Visually Inspect
1. **Numerical audit:** Call `blockbench:analyze_animation {animation: "reload_tactical", samples: 24}` — inspect travel distances, loop closure (`loop_gap == 0` for loops), and bone keyframe counts.
2. **Multi-frame side/3/4 strip:** Call `blockbench:preview_animation {animation: "reload_tactical", times: [0, 0.5, 1.0, 1.7, 2.3, 2.8, 3.6], views: ["front_right", "left"]}` and inspect EVERY rendered PNG with `read_file`.
3. **True 1st-Person POV Camera Preview inside Blockbench:** Place Blockbench's viewport camera at the shooter's eye (`position: [-5.5, 4.8, 13.5]`, `target: [0.0, 1.8, -6.0]`) via `blockbench:set_camera_angle`, then scrub `Timeline.setTime(t)` + `Animator.preview()` + `blockbench:screenshot` at critical reload/ADS/draw timestamps to inspect exact 1P framing!
4. **Clean up:** Delete any `*_proxy` cubes and switch to `Modes.options.edit.select(); Timeline.setTime(0);` BEFORE exporting `.geo.json` or `.animation.json` (`Animator.buildFile(undefined, false)`), or call `blockbench:close_project` when done previewing.

---

## 3. Preview Sector-0 11-Bone Soldier Body Animations in Blockbench (Vault, Climb, Grenade, Crawl)

Whenever authoring or revising **procedural 11-bone `ArticulatedPlayerPose` / `HeldItemPoseLibrary` poses** (like 1B Speed Vault, 2B Wall Climb, Grenade Pin/Cook/Throw, or Prone Crawl), spawn a lightweight **Sector-0 11-bone soldier rig + reference obstacle block** right inside Blockbench (`16 u = 1 m`, exact `PELVIS=12u`, `TORSO=12u`, `HEAD=8u`, `SEG=6u`) and keyframe your exact Java pose equations across `p = 0.0, 0.15, 0.30, 0.45, 0.60, 0.75, 0.90, 1.0`:

```javascript
// Build exact Sector-0 11-bone preview soldier (16 u = 1 m, -Z forward, +X right) + optional 1-block barrier!
newProject(Formats.bedrock);
Project.name = 'sector0_soldier_anim_preview';
const mkGroup = (name, origin, parent) => {
  const g = new Group({name, origin}).init();
  if (parent) g.addTo(parent);
  return g;
};
const mkCube = (name, from, to, color, parent) =>
  new Cube({name, from, to, color}).addTo(parent).init();

const pelvis = mkGroup('pelvis', [0, 12, 0], null);
const torso  = mkGroup('torso',  [0, 12, 0], pelvis);
mkCube('torso_box', [-4, 12, -2], [4, 24, 2], 4, torso);
const head   = mkGroup('head',   [0, 24, 0], torso);
mkCube('head_box',  [-4, 24, -4], [4, 32, 4], 6, head);

const armUpperR = mkGroup('arm_upper_right', [6, 22, 0], torso);
mkCube('arm_upper_right_box', [4, 16, -2],  [8, 22, 2], 2, armUpperR);
const armLowerR = mkGroup('arm_lower_right', [6, 16, 0], armUpperR);
mkCube('arm_lower_right_box', [4, 10, -2],  [8, 16, 2], 1, armLowerR);

const armUpperL = mkGroup('arm_upper_left', [-6, 22, 0], torso);
mkCube('arm_upper_left_box', [-8, 16, -2], [-4, 22, 2], 2, armUpperL);
const armLowerL = mkGroup('arm_lower_left', [-6, 16, 0], armUpperL);
mkCube('arm_lower_left_box', [-8, 10, -2], [-4, 16, 2], 1, armLowerL);

const legUpperR = mkGroup('leg_upper_right', [2, 12, 0], pelvis);
mkCube('leg_upper_right_box', [0, 6, -2],   [4, 12, 2], 5, legUpperR);
const legLowerR = mkGroup('leg_lower_right', [2, 6, 0],  legUpperR);
mkCube('leg_lower_right_box', [0, 0, -2],   [4, 6, 2],  3, legLowerR);

const legUpperL = mkGroup('leg_upper_left', [-2, 12, 0], pelvis);
mkCube('leg_upper_left_box', [-4, 6, -2],  [0, 12, 2], 5, legUpperL);
const legLowerL = mkGroup('leg_lower_left', [-2, 6, 0],  legUpperL);
mkCube('leg_lower_left_box', [-4, 0, -2],  [0, 6, 2],  3, legLowerL);

// Optional 1-block reference obstacle at Z = [-24, -8], Y = [0, 16] (16u = 1 block):
const env = mkGroup('env_block', [0, 0, 0], null);
mkCube('barrier_1b', [-12, 0, -24], [12, 16, -8], 0, env);
Canvas.updateAll();
return {groups: Group.all.length, cubes: Cube.all.length};
```

**Sign mapping from Java `ArticulatedPlayerPose` -> Blockbench preview keyframes:**
- Verify every pose visually with `preview_animation {views: ["left", "front_right", "back"]}` AND `analyze_animation` BEFORE porting final angles into Java!
- You will instantly spot backwards elbows, upright stiff vaults, wall-clipping chests, or sky-pointing prone boots in 5 seconds instead of 10 minutes of Gradle rebuilds!
