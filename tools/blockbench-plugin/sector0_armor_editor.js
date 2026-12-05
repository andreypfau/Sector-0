(function () {
  'use strict';

  const PLUGIN_ID = 'sector0_armor_editor';
  const ARMOR_MATERIALS = ['rha', 'composite', 'era', 'spaced', 'structural'];
  const MODULE_KINDS = [
    'ammo_rack',
    'breech',
    'engine',
    'transmission',
    'fuel_tank',
    'turret_ring',
    'turret_drive',
    'driver',
    'gunner',
    'loader',
    'commander',
  ];
  const ANCHOR_KINDS = ['seat', 'optic', 'headlight', 'weapon', 'smoke_launcher', 'exhaust'];
  const SEAT_ROLES = ['driver_main', 'rcws_mg', 'gunner_override', 'commander_sight'];
  const WEAPON_ROLES = ['main_cannon', 'coax_mg', 'rcws_mg'];

  const registeredProps = [];
  const registeredActions = [];
  let menuEntry = null;

  function round3(n) {
    return Math.round((Number(n) || 0) * 1000) / 1000;
  }

  function parseVec3(str, fallback) {
    if (Array.isArray(str) && str.length === 3) {
      return str.map((v) => (Number.isFinite(Number(v)) ? Number(v) : 0));
    }
    if (typeof str !== 'string') return fallback.slice();
    const parts = str.split(',').map((s) => Number(s.trim()));
    if (parts.length !== 3 || parts.some((n) => !Number.isFinite(n))) return fallback.slice();
    return parts;
  }

  function parseNumberList(str, fallback) {
    if (Array.isArray(str)) return str.map(Number).filter((n) => Number.isFinite(n) && n > 0);
    if (typeof str !== 'string') return fallback.slice();
    const list = str
      .split(',')
      .map((s) => Number(s.trim()))
      .filter((n) => Number.isFinite(n) && n > 0);
    return list.length ? list : fallback.slice();
  }

  function parseStringList(str) {
    if (Array.isArray(str)) return str.map((s) => String(s).trim()).filter(Boolean);
    if (typeof str !== 'string') return [];
    return str
      .split(',')
      .map((s) => s.trim())
      .filter(Boolean);
  }

  function listGroupNames() {
    if (typeof Group === 'undefined' || !Array.isArray(Group.all)) return ['root'];
    const names = Group.all.map((g) => g.name).filter(Boolean);
    return names.length ? names : ['root'];
  }

  function findGroupByName(name) {
    if (typeof Group === 'undefined' || !Array.isArray(Group.all)) return null;
    return Group.all.find((g) => g.name === name) || null;
  }

  function resolveParentBoneName(node) {
    if (node && node.sector0_parent_bone) return node.sector0_parent_bone;
    let cur = node ? node.parent : null;
    while (cur && cur !== 'root') {
      if (cur.name) return cur.name;
      cur = cur.parent;
    }
    return 'hull';
  }

  // Blockbench editor coordinates (+X model right, -X model left) map to Bedrock .geo.json
  // coordinates by negating X and mirroring Euler rotation as [rx, -ry, -rz].
  function bbPointToGeo(pt) {
    return [round3(-pt[0]), round3(pt[1]), round3(pt[2])];
  }

  function geoPointToBb(pt) {
    return [round3(-pt[0]), round3(pt[1]), round3(pt[2])];
  }

  function bbRotToGeo(rot) {
    const r = rot || [0, 0, 0];
    return [round3(r[0]), round3(-r[1]), round3(-r[2])];
  }

  function geoRotToBb(rot) {
    const r = rot || [0, 0, 0];
    return [round3(r[0]), round3(-r[1]), round3(-r[2])];
  }

  function bbVecToGeo(vec) {
    return [round3(-vec[0]), round3(vec[1]), round3(vec[2])];
  }

  function cubeToGeoBox(cube) {
    const centerBb = [
      (cube.from[0] + cube.to[0]) * 0.5,
      (cube.from[1] + cube.to[1]) * 0.5,
      (cube.from[2] + cube.to[2]) * 0.5,
    ];
    const halfExtents = [
      Math.max(0.05, Math.abs(cube.to[0] - cube.from[0]) * 0.5),
      Math.max(0.05, Math.abs(cube.to[1] - cube.from[1]) * 0.5),
      Math.max(0.05, Math.abs(cube.to[2] - cube.from[2]) * 0.5),
    ].map(round3);
    return {
      center: bbPointToGeo(centerBb),
      half_extents: halfExtents,
      rotation_deg: bbRotToGeo(cube.rotation),
    };
  }

  function registerProp(Target, type, id, options) {
    const p = new Property(Target, type, id, options);
    registeredProps.push(p);
    return p;
  }

  function defaultTrackSide(isLeft) {
    const prefix = isLeft ? 'l' : 'r';
    const sideName = isLeft ? 'left' : 'right';
    const wheelBones = [];
    const wheelCenters = [];
    for (let i = 1; i <= 7; i++) {
      const bName = `wheel_${prefix}${i}`;
      const g = findGroupByName(bName);
      if (g) {
        wheelBones.push(bName);
        wheelCenters.push(bbPointToGeo(g.origin));
      }
    }
    if (!wheelBones.length) {
      for (let i = 1; i <= 7; i++) {
        wheelBones.push(`wheel_${prefix}${i}`);
        wheelCenters.push([isLeft ? 21.9 : -21.9, 6.8, -41.5 + (i - 1) * 13.5]);
      }
    }
    const idlerGroup = findGroupByName(`idler_${sideName}`);
    const sprocketGroup = findGroupByName(`sprocket_gear_${sideName}`);
    return {
      root_bone: `tracks_${sideName}`,
      belt_bone_to_hide: `track_belt_${sideName}`,
      idler_bone: `idler_${sideName}`,
      idler_center: idlerGroup ? bbPointToGeo(idlerGroup.origin) : [isLeft ? 21.9 : -21.9, 14.5, -54.5],
      idler_radius: 4.2,
      sprocket_bone: `sprocket_gear_${sideName}`,
      sprocket_center: sprocketGroup ? bbPointToGeo(sprocketGroup.origin) : [isLeft ? 21.9 : -21.9, 14.2, 54.0],
      sprocket_radius: 4.5,
      roadwheel_bones: wheelBones,
      roadwheel_centers: wheelCenters,
      roadwheel_radius: 4.9,
      suspension_travel_up: 3.5,
      suspension_travel_down: 2.5,
      upper_sag: 0.4,
      link: {
        size: [9.6, 1.2, 2.4],
        uv_origin: [551, 480],
        uv_size: [10, 2],
        link_spacing: 2.5,
      },
    };
  }

  function defaultProjectConfig() {
    const projectId = (typeof Project !== 'undefined' && Project.name) ? Project.name : 'vehicle';
    return {
      id: projectId,
      display_name: projectId.replace(/_/g, ' '),
      units_per_meter: 16.0,
      mobility: {
        mass_tons: 66.8,
        engine_power_hp: 1500.0,
        max_forward_speed_mps: 18.8,
        max_reverse_speed_mps: 8.5,
        neutral_steer_deg_per_sec: 32.0,
        suspension_stiffness: 420.0,
        suspension_damping: 38.0,
        hull_half_extents_u: [28.8, 12.0, 63.0],
      },
      turret: {
        yaw_bone: 'turret',
        pitch_bone: 'gun_mantlet',
        max_traverse_deg_per_sec: 40.0,
        max_elevation_deg_per_sec: 20.0,
        min_pitch_deg: -10.0,
        max_pitch_deg: 20.0,
        engine_deck_min_pitch_deg: 2.0,
        engine_deck_arc_half_deg: 45.0,
        has_stabilizer: true,
        rcws_yaw_bone: findGroupByName('rcws_mount') ? 'rcws_mount' : null,
        rcws_pitch_bone: findGroupByName('rcws_gun') ? 'rcws_gun' : null,
        rcws_traverse_deg_per_sec: 65.0,
        rcws_min_pitch_deg: -15.0,
        rcws_max_pitch_deg: 60.0,
      },
      tracks_left: defaultTrackSide(true),
      tracks_right: defaultTrackSide(false),
      shells: [
        {
          id: 'm829a4',
          display_name: 'M829A4 APFSDS-T',
          kind: 'apfsds',
          caliber_mm: 120.0,
          mass_kg: 10.0,
          muzzle_velocity_mps: 1680.0,
          pen_0deg_mm: 720.0,
          pen_60deg_mm: 415.0,
          normalization_deg: 2.0,
          ricochet_start_deg: 76.0,
          ricochet_guaranteed_deg: 84.0,
          explosive_mass_kg: 0.0,
          blast_radius_m: 0.25,
          spall_cone_deg: 22.0,
          spall_rays: 18,
          drag_coeff: 0.00018,
        },
        {
          id: 'm830a1',
          display_name: 'M830A1 HEAT-MP-T',
          kind: 'heat',
          caliber_mm: 120.0,
          mass_kg: 11.4,
          muzzle_velocity_mps: 1410.0,
          pen_0deg_mm: 480.0,
          pen_60deg_mm: 240.0,
          normalization_deg: 0.0,
          ricochet_start_deg: 72.0,
          ricochet_guaranteed_deg: 82.0,
          explosive_mass_kg: 2.4,
          blast_radius_m: 4.5,
          spall_cone_deg: 35.0,
          spall_rays: 24,
          drag_coeff: 0.00042,
        },
        {
          id: 'm908_he',
          display_name: 'M908 HE-OR-T',
          kind: 'he',
          caliber_mm: 120.0,
          mass_kg: 13.8,
          muzzle_velocity_mps: 1140.0,
          pen_0deg_mm: 75.0,
          pen_60deg_mm: 40.0,
          normalization_deg: 0.0,
          ricochet_start_deg: 78.0,
          ricochet_guaranteed_deg: 85.0,
          explosive_mass_kg: 3.4,
          blast_radius_m: 5.5,
          spall_cone_deg: 45.0,
          spall_rays: 20,
          drag_coeff: 0.00048,
        },
      ],
    };
  }

  function getProjectConfig() {
    if (typeof Project === 'undefined' || !Project.sector0_vehicle_config) {
      return defaultProjectConfig();
    }
    try {
      const parsed = JSON.parse(Project.sector0_vehicle_config);
      return Object.assign(defaultProjectConfig(), parsed);
    } catch (_err) {
      return defaultProjectConfig();
    }
  }

  function saveProjectConfig(cfg) {
    if (typeof Project === 'undefined') return;
    Project.sector0_vehicle_config = JSON.stringify(cfg, null, 2);
  }

  function ensureHelperGroup(name) {
    let g = findGroupByName(name);
    if (!g) {
      g = new Group({ name, origin: [0, 0, 0] }).init();
    }
    return g;
  }

  function createHelperCube(name, parentBone, centerBb, halfExtents, rotBb, props) {
    const parentGroup = findGroupByName(parentBone) || ensureHelperGroup('sector0_helpers');
    const from = [
      round3(centerBb[0] - halfExtents[0]),
      round3(centerBb[1] - halfExtents[1]),
      round3(centerBb[2] - halfExtents[2]),
    ];
    const to = [
      round3(centerBb[0] + halfExtents[0]),
      round3(centerBb[1] + halfExtents[1]),
      round3(centerBb[2] + halfExtents[2]),
    ];
    Undo.initEdit({ elements: [], outliner: true });
    const cube = new Cube({
      name,
      from,
      to,
      origin: centerBb.slice(),
      rotation: rotBb ? rotBb.slice() : [0, 0, 0],
      export: false,
      shade: false,
      visibility: true,
    });
    Object.assign(cube, props);
    cube.addTo(parentGroup).init();
    Undo.finishEdit('Add Sector-0 helper box');
    Canvas.updateAll();
    return cube;
  }

  function createAnchorLocator(name, parentBone, posBb, props) {
    const parentGroup = findGroupByName(parentBone) || ensureHelperGroup('sector0_helpers');
    Undo.initEdit({ elements: [], outliner: true });
    const loc = new Locator({
      name,
      position: posBb.slice(),
      export: false,
      visibility: true,
    });
    Object.assign(loc, props);
    loc.addTo(parentGroup).init();
    Undo.finishEdit('Add Sector-0 anchor');
    Canvas.updateAll();
    return loc;
  }

  function openAddArmorDialog(existingCube) {
    const groups = listGroupNames();
    const isEdit = Boolean(existingCube);
    const defaultBone = existingCube
      ? resolveParentBoneName(existingCube)
      : (Group.selected ? Group.selected.name : groups[0]);
    const dialog = new Dialog({
      id: 'sector0_armor_plate_dialog',
      title: isEdit ? 'Edit Sector-0 Armor Plate' : 'Add Sector-0 Armor Plate',
      form: {
        id: { label: 'Plate ID', type: 'text', value: existingCube ? existingCube.sector0_id : 'plate_new' },
        parent_bone: { label: 'Parent Bone', type: 'select', options: Object.fromEntries(groups.map((g) => [g, g])), value: defaultBone },
        material: { label: 'Material', type: 'select', options: Object.fromEntries(ARMOR_MATERIALS.map((m) => [m, m.toUpperCase()])), value: existingCube ? existingCube.sector0_material : 'rha' },
        thickness_mm: { label: 'Thickness (mm)', type: 'number', value: existingCube ? existingCube.sector0_thickness_mm : 100, min: 1, step: 5 },
        ke_mult: { label: 'KE Multiplier', type: 'number', value: existingCube ? existingCube.sector0_ke_mult : 1.0, min: 0.05, step: 0.05 },
        ce_mult: { label: 'CE Multiplier', type: 'number', value: existingCube ? existingCube.sector0_ce_mult : 1.0, min: 0.05, step: 0.05 },
        era_charges: { label: 'ERA Charges', type: 'number', value: existingCube ? existingCube.sector0_era_charges : 0, min: 0, max: 16, step: 1 },
        blast_door: { label: 'Is Blast Door', type: 'checkbox', value: existingCube ? Boolean(existingCube.sector0_blast_door) : false },
        ...(isEdit ? {} : {
          size: { label: 'Box Size (u: W,H,L)', type: 'text', value: '32, 4, 24' },
          center: { label: 'Center (Geo u: X,Y,Z)', type: 'text', value: '0, 18, -40' },
        }),
      },
      onConfirm(form) {
        const props = {
          sector0_kind: 'armor_plate',
          sector0_id: String(form.id).trim() || 'plate_new',
          sector0_parent_bone: form.parent_bone,
          sector0_material: form.material,
          sector0_thickness_mm: Number(form.thickness_mm) || 50,
          sector0_ke_mult: Number(form.ke_mult) || 1.0,
          sector0_ce_mult: Number(form.ce_mult) || 1.0,
          sector0_era_charges: Math.max(0, Math.round(Number(form.era_charges) || 0)),
          sector0_blast_door: Boolean(form.blast_door),
        };
        if (existingCube) {
          Undo.initEdit({ elements: [existingCube] });
          Object.assign(existingCube, props);
          existingCube.name = `s0_armor_${props.sector0_id}`;
          existingCube.export = false;
          Undo.finishEdit('Edit Sector-0 armor plate');
        } else {
          const full = parseVec3(form.size, [32, 4, 24]);
          const half = full.map((v) => Math.max(0.1, Math.abs(v) * 0.5));
          const centerGeo = parseVec3(form.center, [0, 18, -40]);
          createHelperCube(`s0_armor_${props.sector0_id}`, form.parent_bone, geoPointToBb(centerGeo), half, [0, 0, 0], props);
        }
        dialog.hide();
      },
    });
    dialog.show();
  }

  function openAddModuleDialog(existingCube) {
    const groups = listGroupNames();
    const isEdit = Boolean(existingCube);
    const defaultBone = existingCube
      ? resolveParentBoneName(existingCube)
      : (Group.selected ? Group.selected.name : groups[0]);
    const dialog = new Dialog({
      id: 'sector0_module_dialog',
      title: isEdit ? 'Edit Sector-0 Module / Crew Box' : 'Add Sector-0 Module / Crew Box',
      form: {
        id: { label: 'Module ID', type: 'text', value: existingCube ? existingCube.sector0_id : 'module_new' },
        kind: { label: 'Kind', type: 'select', options: Object.fromEntries(MODULE_KINDS.map((k) => [k, k])), value: existingCube ? existingCube.sector0_module_kind : 'ammo_rack' },
        parent_bone: { label: 'Parent Bone', type: 'select', options: Object.fromEntries(groups.map((g) => [g, g])), value: defaultBone },
        hp: { label: 'Module HP', type: 'number', value: existingCube ? existingCube.sector0_hp : 150, min: 1, step: 10 },
        blowout_panel: { label: 'Blowout Panel', type: 'checkbox', value: existingCube ? Boolean(existingCube.sector0_blowout_panel) : false },
        blast_door_id: { label: 'Blast Door Plate ID', type: 'text', value: existingCube ? (existingCube.sector0_blast_door_id || '') : '' },
        ammo_capacity: { label: 'Ammo Capacity', type: 'number', value: existingCube ? existingCube.sector0_ammo_capacity : 0, min: 0, step: 1 },
        ...(isEdit ? {} : {
          size: { label: 'Box Size (u: W,H,L)', type: 'text', value: '18, 8, 16' },
          center: { label: 'Center (Geo u: X,Y,Z)', type: 'text', value: '0, 33, 28' },
        }),
      },
      onConfirm(form) {
        const props = {
          sector0_kind: 'module_box',
          sector0_id: String(form.id).trim() || 'module_new',
          sector0_module_kind: form.kind,
          sector0_parent_bone: form.parent_bone,
          sector0_hp: Number(form.hp) || 100,
          sector0_blowout_panel: Boolean(form.blowout_panel),
          sector0_blast_door_id: String(form.blast_door_id || '').trim(),
          sector0_ammo_capacity: Math.max(0, Math.round(Number(form.ammo_capacity) || 0)),
        };
        if (existingCube) {
          Undo.initEdit({ elements: [existingCube] });
          Object.assign(existingCube, props);
          existingCube.name = `s0_mod_${props.sector0_id}`;
          existingCube.export = false;
          Undo.finishEdit('Edit Sector-0 module box');
        } else {
          const full = parseVec3(form.size, [18, 8, 16]);
          const half = full.map((v) => Math.max(0.1, Math.abs(v) * 0.5));
          const centerGeo = parseVec3(form.center, [0, 33, 28]);
          createHelperCube(`s0_mod_${props.sector0_id}`, form.parent_bone, geoPointToBb(centerGeo), half, [0, 0, 0], props);
        }
        dialog.hide();
      },
    });
    dialog.show();
  }

  function openAnchorDialog(existingLoc) {
    const groups = listGroupNames();
    const isEdit = Boolean(existingLoc);
    const defaultBone = existingLoc
      ? resolveParentBoneName(existingLoc)
      : (Group.selected ? Group.selected.name : groups[0]);
    const dialog = new Dialog({
      id: 'sector0_anchor_dialog',
      title: isEdit ? 'Edit Sector-0 Anchor' : 'Add Sector-0 Anchor',
      form: {
        anchor_kind: { label: 'Anchor Kind', type: 'select', options: Object.fromEntries(ANCHOR_KINDS.map((k) => [k, k])), value: existingLoc ? existingLoc.sector0_anchor_kind : 'weapon' },
        id: { label: 'Anchor ID', type: 'text', value: existingLoc ? existingLoc.sector0_id : 'anchor_new' },
        parent_bone: { label: 'Parent Bone', type: 'select', options: Object.fromEntries(groups.map((g) => [g, g])), value: defaultBone },
        ...(isEdit ? {} : { pos: { label: 'Position (Geo u: X,Y,Z)', type: 'text', value: '0, 32.8, -92.9' } }),
        dir: { label: 'Direction (X,Y,Z)', type: 'text', value: existingLoc ? (existingLoc.sector0_dir || '0, 0, -1') : '0, 0, -1' },
        seat_role: { label: 'Seat Role (if seat)', type: 'select', options: Object.fromEntries(SEAT_ROLES.map((r) => [r, r])), value: existingLoc ? (existingLoc.sector0_seat_role || 'driver_main') : 'driver_main' },
        optic_id: { label: 'Linked Optic ID (seat)', type: 'text', value: existingLoc ? (existingLoc.sector0_optic_id || '') : '' },
        zoom_levels: { label: 'Zoom Levels (optic)', type: 'text', value: existingLoc ? (existingLoc.sector0_zoom_levels || '1, 3, 10') : '1, 3, 10' },
        has_flir: { label: 'Optic Has FLIR', type: 'checkbox', value: existingLoc ? Boolean(existingLoc.sector0_has_flir) : true },
        has_nvg: { label: 'Optic Has NVG', type: 'checkbox', value: existingLoc ? Boolean(existingLoc.sector0_has_nvg) : true },
        has_lrf: { label: 'Optic Has LRF', type: 'checkbox', value: existingLoc ? Boolean(existingLoc.sector0_has_lrf) : true },
        cone_deg: { label: 'Headlight Cone (deg)', type: 'number', value: existingLoc ? (existingLoc.sector0_cone_deg || 35) : 35, min: 1, max: 170 },
        range_m: { label: 'Headlight Range (m)', type: 'number', value: existingLoc ? (existingLoc.sector0_range_m || 48) : 48, min: 1 },
        weapon_role: { label: 'Weapon Role', type: 'select', options: Object.fromEntries(WEAPON_ROLES.map((r) => [r, r])), value: existingLoc ? (existingLoc.sector0_weapon_role || 'main_cannon') : 'main_cannon' },
        casing_eject_pos: { label: 'Casing Eject Pos (Geo u)', type: 'text', value: existingLoc ? (existingLoc.sector0_casing_eject_pos || '') : '' },
        casing_eject_dir: { label: 'Casing Eject Dir', type: 'text', value: existingLoc ? (existingLoc.sector0_casing_eject_dir || '') : '' },
        heat_bone: { label: 'Barrel Heat Bone', type: 'text', value: existingLoc ? (existingLoc.sector0_heat_bone || '') : '' },
        heat_per_shot: { label: 'Heat Per Shot', type: 'number', value: existingLoc ? (existingLoc.sector0_heat_per_shot || 0.04) : 0.04, min: 0, step: 0.01 },
        cool_rate: { label: 'Cool Rate /s', type: 'number', value: existingLoc ? (existingLoc.sector0_cool_rate || 0.18) : 0.18, min: 0.01, step: 0.02 },
        reload_s: { label: 'Reload Time (s)', type: 'number', value: existingLoc ? (existingLoc.sector0_reload_s || 0.0) : 0.0, min: 0, step: 0.1 },
        rpm: { label: 'RPM', type: 'number', value: existingLoc ? (existingLoc.sector0_rpm || 600) : 600, min: 1, step: 10 },
        ammo_ids: { label: 'Ammo IDs (comma sep)', type: 'text', value: existingLoc ? (existingLoc.sector0_ammo_ids || 'm829a4, m830a1') : 'm829a4, m830a1' },
        fire_secondary: { label: 'Fires on Space (solo)', type: 'checkbox', value: existingLoc ? Boolean(existingLoc.sector0_fire_secondary) : false },
        charges: { label: 'Smoke Charges', type: 'number', value: existingLoc ? (existingLoc.sector0_charges || 6) : 6, min: 1, max: 32 },
      },
      onConfirm(form) {
        const props = {
          sector0_anchor_kind: form.anchor_kind,
          sector0_id: String(form.id).trim() || 'anchor_new',
          sector0_parent_bone: form.parent_bone,
          sector0_dir: form.dir,
          sector0_seat_role: form.seat_role,
          sector0_optic_id: String(form.optic_id || '').trim(),
          sector0_zoom_levels: form.zoom_levels,
          sector0_has_flir: Boolean(form.has_flir),
          sector0_has_nvg: Boolean(form.has_nvg),
          sector0_has_lrf: Boolean(form.has_lrf),
          sector0_cone_deg: Number(form.cone_deg) || 35,
          sector0_range_m: Number(form.range_m) || 48,
          sector0_weapon_role: form.weapon_role,
          sector0_casing_eject_pos: String(form.casing_eject_pos || '').trim(),
          sector0_casing_eject_dir: String(form.casing_eject_dir || '').trim(),
          sector0_heat_bone: String(form.heat_bone || '').trim(),
          sector0_heat_per_shot: Number(form.heat_per_shot) || 0.04,
          sector0_cool_rate: Number(form.cool_rate) || 0.18,
          sector0_reload_s: Number(form.reload_s) || 0.0,
          sector0_rpm: Number(form.rpm) || 600,
          sector0_ammo_ids: form.ammo_ids,
          sector0_fire_secondary: Boolean(form.fire_secondary),
          sector0_charges: Math.max(1, Math.round(Number(form.charges) || 6)),
        };
        if (existingLoc) {
          Undo.initEdit({ elements: [existingLoc] });
          Object.assign(existingLoc, props);
          existingLoc.name = `s0_${props.sector0_anchor_kind}_${props.sector0_id}`;
          existingLoc.export = false;
          Undo.finishEdit('Edit Sector-0 anchor');
        } else {
          const posGeo = parseVec3(form.pos, [0, 32.8, -92.9]);
          createAnchorLocator(`s0_${props.sector0_anchor_kind}_${props.sector0_id}`, form.parent_bone, geoPointToBb(posGeo), props);
        }
        dialog.hide();
      },
    });
    dialog.show();
  }

  function openVehicleConfigDialog() {
    const cfg = getProjectConfig();
    const dialog = new Dialog({
      id: 'sector0_vehicle_config_dialog',
      title: 'Sector-0 Vehicle Mobility, Turret, Tracks & Shells',
      width: 680,
      form: {
        json: {
          label: 'Vehicle Config JSON',
          type: 'textarea',
          height: 420,
          value: JSON.stringify(cfg, null, 2),
        },
      },
      onConfirm(form) {
        try {
          const parsed = JSON.parse(form.json);
          saveProjectConfig(parsed);
          Blockbench.showQuickMessage('Sector-0 vehicle config saved');
          dialog.hide();
        } catch (err) {
          Blockbench.showMessageBox({ title: 'Invalid JSON', message: String(err) });
        }
      },
    });
    dialog.show();
  }

  function buildVehicleSpec() {
    const cfg = getProjectConfig();
    const armor_plates = [];
    const modules = [];
    const seats = [];
    const optics = [];
    const headlights = [];
    const weapons = [];
    const smoke_launchers = [];
    const exhausts = [];

    for (const cube of Cube.all) {
      if (!cube.sector0_kind) continue;
      const box = cubeToGeoBox(cube);
      const parent_bone = resolveParentBoneName(cube);
      if (cube.sector0_kind === 'armor_plate') {
        armor_plates.push({
          id: cube.sector0_id || cube.name,
          parent_bone,
          center: box.center,
          half_extents: box.half_extents,
          rotation_deg: box.rotation_deg,
          thickness_mm: Number(cube.sector0_thickness_mm) || 50,
          material: ARMOR_MATERIALS.includes(cube.sector0_material) ? cube.sector0_material : 'rha',
          ke_mult: Number(cube.sector0_ke_mult) || 1.0,
          ce_mult: Number(cube.sector0_ce_mult) || 1.0,
          era_charges: Math.max(0, Math.round(Number(cube.sector0_era_charges) || 0)),
          blast_door: Boolean(cube.sector0_blast_door),
        });
      } else if (cube.sector0_kind === 'module_box') {
        const doorId = String(cube.sector0_blast_door_id || '').trim();
        modules.push({
          id: cube.sector0_id || cube.name,
          kind: MODULE_KINDS.includes(cube.sector0_module_kind) ? cube.sector0_module_kind : 'ammo_rack',
          parent_bone,
          center: box.center,
          half_extents: box.half_extents,
          rotation_deg: box.rotation_deg,
          hp: Number(cube.sector0_hp) || 100,
          blowout_panel: Boolean(cube.sector0_blowout_panel),
          blast_door_id: doorId ? doorId : null,
          ammo_capacity: Math.max(0, Math.round(Number(cube.sector0_ammo_capacity) || 0)),
        });
      }
    }

    const locators = typeof Locator !== 'undefined' && Array.isArray(Locator.all) ? Locator.all : [];
    for (const loc of locators) {
      if (!loc.sector0_anchor_kind) continue;
      const parent_bone = resolveParentBoneName(loc);
      const pos = bbPointToGeo(loc.position || [0, 0, 0]);
      const dir = parseVec3(loc.sector0_dir, [0, 0, -1]);
      const id = loc.sector0_id || loc.name;
      switch (loc.sector0_anchor_kind) {
        case 'seat': {
          const opticId = String(loc.sector0_optic_id || '').trim();
          const defaultSeatPos = [pos[0], round3(pos[1] - 8.0), pos[2]];
          const seatPos = loc.sector0_seat_pos
            ? parseVec3(loc.sector0_seat_pos, defaultSeatPos)
            : defaultSeatPos;
          seats.push({
            id,
            role: SEAT_ROLES.includes(loc.sector0_seat_role) ? loc.sector0_seat_role : 'driver_main',
            parent_bone,
            eye_pos: pos,
            seat_pos: seatPos,
            optic_id: opticId ? opticId : null,
          });
          break;
        }
        case 'optic':
          optics.push({
            id,
            parent_bone,
            pos,
            zoom_levels: parseNumberList(loc.sector0_zoom_levels, [1.0, 3.0, 10.0]),
            has_flir: Boolean(loc.sector0_has_flir),
            has_nvg: Boolean(loc.sector0_has_nvg),
            has_lrf: Boolean(loc.sector0_has_lrf),
          });
          break;
        case 'headlight':
          headlights.push({
            id,
            parent_bone,
            pos,
            dir,
            cone_deg: Number(loc.sector0_cone_deg) || 35.0,
            range_m: Number(loc.sector0_range_m) || 48.0,
          });
          break;
        case 'weapon': {
          const role = WEAPON_ROLES.includes(loc.sector0_weapon_role) ? loc.sector0_weapon_role : 'main_cannon';
          const ejectPos = String(loc.sector0_casing_eject_pos || '').trim();
          const ejectDir = String(loc.sector0_casing_eject_dir || '').trim();
          const heatBone = String(loc.sector0_heat_bone || '').trim();
          const seatCtrl = SEAT_ROLES.includes(loc.sector0_seat_control)
            ? loc.sector0_seat_control
            : (role === 'rcws_mg' ? 'rcws_mg' : 'driver_main');
          weapons.push({
            id,
            display_name: loc.sector0_display_name || id.replace(/_/g, ' '),
            role,
            parent_bone,
            muzzle_pos: pos,
            muzzle_dir: dir,
            casing_eject_pos: ejectPos ? parseVec3(ejectPos, pos) : null,
            casing_eject_dir: ejectDir ? parseVec3(ejectDir, [1, 0.3, 0]) : null,
            heat_bone: heatBone ? heatBone : null,
            heat_per_shot: Number(loc.sector0_heat_per_shot) || 0.04,
            cool_rate_per_sec: Number(loc.sector0_cool_rate) || 0.18,
            reload_time_s: Number(loc.sector0_reload_s) || 0.0,
            rpm: Number(loc.sector0_rpm) || 600.0,
            ammo_ids: parseStringList(loc.sector0_ammo_ids),
            seat_control: seatCtrl,
            fire_with_secondary_when_unmanned: Boolean(loc.sector0_fire_secondary),
          });
          break;
        }
        case 'smoke_launcher':
          smoke_launchers.push({
            id,
            parent_bone,
            pos,
            dir,
            charges: Math.max(1, Math.round(Number(loc.sector0_charges) || 6)),
          });
          break;
        case 'exhaust':
          exhausts.push({ id, parent_bone, pos, dir });
          break;
      }
    }

    return {
      id: cfg.id,
      display_name: cfg.display_name,
      units_per_meter: cfg.units_per_meter,
      mobility: cfg.mobility,
      turret: cfg.turret,
      tracks_left: cfg.tracks_left,
      tracks_right: cfg.tracks_right,
      armor_plates,
      modules,
      seats,
      optics,
      headlights,
      weapons,
      shells: cfg.shells,
      smoke_launchers,
      exhausts,
    };
  }

  function importSpecIntoScene(spec) {
    saveProjectConfig({
      id: spec.id,
      display_name: spec.display_name,
      units_per_meter: spec.units_per_meter,
      mobility: spec.mobility,
      turret: spec.turret,
      tracks_left: spec.tracks_left,
      tracks_right: spec.tracks_right,
      shells: spec.shells,
    });
    for (const p of spec.armor_plates || []) {
      createHelperCube(
        `s0_armor_${p.id}`,
        p.parent_bone,
        geoPointToBb(p.center),
        p.half_extents,
        geoRotToBb(p.rotation_deg),
        {
          sector0_kind: 'armor_plate',
          sector0_id: p.id,
          sector0_parent_bone: p.parent_bone,
          sector0_thickness_mm: p.thickness_mm,
          sector0_material: p.material,
          sector0_ke_mult: p.ke_mult,
          sector0_ce_mult: p.ce_mult,
          sector0_era_charges: p.era_charges || 0,
          sector0_blast_door: Boolean(p.blast_door),
        }
      );
    }
    for (const m of spec.modules || []) {
      createHelperCube(
        `s0_mod_${m.id}`,
        m.parent_bone,
        geoPointToBb(m.center),
        m.half_extents,
        geoRotToBb(m.rotation_deg),
        {
          sector0_kind: 'module_box',
          sector0_id: m.id,
          sector0_module_kind: m.kind,
          sector0_parent_bone: m.parent_bone,
          sector0_hp: m.hp,
          sector0_blowout_panel: Boolean(m.blowout_panel),
          sector0_blast_door_id: m.blast_door_id || '',
          sector0_ammo_capacity: m.ammo_capacity || 0,
        }
      );
    }
    for (const s of spec.seats || []) {
      createAnchorLocator(`s0_seat_${s.id}`, s.parent_bone, geoPointToBb(s.eye_pos), {
        sector0_anchor_kind: 'seat',
        sector0_id: s.id,
        sector0_parent_bone: s.parent_bone,
        sector0_seat_role: s.role,
        sector0_seat_pos: (s.seat_pos || s.eye_pos).join(', '),
        sector0_optic_id: s.optic_id || '',
      });
    }
    for (const o of spec.optics || []) {
      createAnchorLocator(`s0_optic_${o.id}`, o.parent_bone, geoPointToBb(o.pos), {
        sector0_anchor_kind: 'optic',
        sector0_id: o.id,
        sector0_parent_bone: o.parent_bone,
        sector0_zoom_levels: (o.zoom_levels || [1]).join(', '),
        sector0_has_flir: Boolean(o.has_flir),
        sector0_has_nvg: Boolean(o.has_nvg),
        sector0_has_lrf: Boolean(o.has_lrf),
      });
    }
    for (const h of spec.headlights || []) {
      createAnchorLocator(`s0_headlight_${h.id}`, h.parent_bone, geoPointToBb(h.pos), {
        sector0_anchor_kind: 'headlight',
        sector0_id: h.id,
        sector0_parent_bone: h.parent_bone,
        sector0_dir: (h.dir || [0, 0, -1]).join(', '),
        sector0_cone_deg: h.cone_deg,
        sector0_range_m: h.range_m,
      });
    }
    for (const w of spec.weapons || []) {
      createAnchorLocator(`s0_weapon_${w.id}`, w.parent_bone, geoPointToBb(w.muzzle_pos), {
        sector0_anchor_kind: 'weapon',
        sector0_id: w.id,
        sector0_display_name: w.display_name || w.id,
        sector0_parent_bone: w.parent_bone,
        sector0_dir: (w.muzzle_dir || [0, 0, -1]).join(', '),
        sector0_weapon_role: w.role,
        sector0_seat_control: w.seat_control || 'driver_main',
        sector0_casing_eject_pos: w.casing_eject_pos ? w.casing_eject_pos.join(', ') : '',
        sector0_casing_eject_dir: w.casing_eject_dir ? w.casing_eject_dir.join(', ') : '',
        sector0_heat_bone: w.heat_bone || '',
        sector0_heat_per_shot: w.heat_per_shot,
        sector0_cool_rate: w.cool_rate_per_sec,
        sector0_reload_s: w.reload_time_s,
        sector0_rpm: w.rpm,
        sector0_ammo_ids: (w.ammo_ids || []).join(', '),
        sector0_fire_secondary: Boolean(w.fire_with_secondary_when_unmanned),
      });
    }
    for (const sm of spec.smoke_launchers || []) {
      createAnchorLocator(`s0_smoke_${sm.id}`, sm.parent_bone, geoPointToBb(sm.pos), {
        sector0_anchor_kind: 'smoke_launcher',
        sector0_id: sm.id,
        sector0_parent_bone: sm.parent_bone,
        sector0_dir: (sm.dir || [0, 0, -1]).join(', '),
        sector0_charges: sm.charges,
      });
    }
    for (const ex of spec.exhausts || []) {
      createAnchorLocator(`s0_exhaust_${ex.id}`, ex.parent_bone, geoPointToBb(ex.pos), {
        sector0_anchor_kind: 'exhaust',
        sector0_id: ex.id,
        sector0_parent_bone: ex.parent_bone,
        sector0_dir: (ex.dir || [0, 0, 1]).join(', '),
      });
    }
  }

  function registerAction(id, def) {
    const action = new Action(id, def);
    registeredActions.push(action);
    return action;
  }

  if (typeof Plugin !== 'undefined' && typeof Plugin.register === 'function') {
    Plugin.register(PLUGIN_ID, {
      title: 'Sector-0 Armor & Vehicle Editor',
      author: 'Sector-0',
      description: 'Author oriented armor plates, internal modules/crew boxes, anchors, and track specs for .sector0.json export.',
      icon: 'shield',
      version: '0.1.0',
      variant: 'both',
      onload() {
        registerProp(ModelProject, 'string', 'sector0_vehicle_config', { default: '' });

        registerProp(Cube, 'string', 'sector0_kind', { default: '' });
        registerProp(Cube, 'string', 'sector0_id', { default: '' });
        registerProp(Cube, 'string', 'sector0_parent_bone', { default: '' });
        registerProp(Cube, 'number', 'sector0_thickness_mm', { default: 50 });
        registerProp(Cube, 'string', 'sector0_material', { default: 'rha' });
        registerProp(Cube, 'number', 'sector0_ke_mult', { default: 1.0 });
        registerProp(Cube, 'number', 'sector0_ce_mult', { default: 1.0 });
        registerProp(Cube, 'number', 'sector0_era_charges', { default: 0 });
        registerProp(Cube, 'boolean', 'sector0_blast_door', { default: false });

        registerProp(Cube, 'string', 'sector0_module_kind', { default: 'ammo_rack' });
        registerProp(Cube, 'number', 'sector0_hp', { default: 100 });
        registerProp(Cube, 'boolean', 'sector0_blowout_panel', { default: false });
        registerProp(Cube, 'string', 'sector0_blast_door_id', { default: '' });
        registerProp(Cube, 'number', 'sector0_ammo_capacity', { default: 0 });

        if (typeof Locator !== 'undefined') {
          registerProp(Locator, 'string', 'sector0_anchor_kind', { default: '' });
          registerProp(Locator, 'string', 'sector0_id', { default: '' });
          registerProp(Locator, 'string', 'sector0_parent_bone', { default: '' });
          registerProp(Locator, 'string', 'sector0_dir', { default: '0, 0, -1' });
          registerProp(Locator, 'string', 'sector0_seat_role', { default: 'driver_main' });
          registerProp(Locator, 'string', 'sector0_seat_pos', { default: '' });
          registerProp(Locator, 'string', 'sector0_optic_id', { default: '' });
          registerProp(Locator, 'string', 'sector0_zoom_levels', { default: '1, 3, 10' });
          registerProp(Locator, 'boolean', 'sector0_has_flir', { default: true });
          registerProp(Locator, 'boolean', 'sector0_has_nvg', { default: true });
          registerProp(Locator, 'boolean', 'sector0_has_lrf', { default: true });
          registerProp(Locator, 'number', 'sector0_cone_deg', { default: 35 });
          registerProp(Locator, 'number', 'sector0_range_m', { default: 48 });
          registerProp(Locator, 'string', 'sector0_weapon_role', { default: 'main_cannon' });
          registerProp(Locator, 'string', 'sector0_display_name', { default: '' });
          registerProp(Locator, 'string', 'sector0_seat_control', { default: 'driver_main' });
          registerProp(Locator, 'string', 'sector0_casing_eject_pos', { default: '' });
          registerProp(Locator, 'string', 'sector0_casing_eject_dir', { default: '' });
          registerProp(Locator, 'string', 'sector0_heat_bone', { default: '' });
          registerProp(Locator, 'number', 'sector0_heat_per_shot', { default: 0.04 });
          registerProp(Locator, 'number', 'sector0_cool_rate', { default: 0.18 });
          registerProp(Locator, 'number', 'sector0_reload_s', { default: 0.0 });
          registerProp(Locator, 'number', 'sector0_rpm', { default: 600 });
          registerProp(Locator, 'string', 'sector0_ammo_ids', { default: 'm829a4, m830a1' });
          registerProp(Locator, 'boolean', 'sector0_fire_secondary', { default: false });
          registerProp(Locator, 'number', 'sector0_charges', { default: 6 });
        }

        const addArmor = registerAction('sector0_add_armor_plate', {
          name: 'Add Sector-0 Armor Plate',
          icon: 'shield',
          click() { openAddArmorDialog(null); },
        });
        const addModule = registerAction('sector0_add_module_box', {
          name: 'Add Sector-0 Module / Crew Box',
          icon: 'view_in_ar',
          click() { openAddModuleDialog(null); },
        });
        const addAnchor = registerAction('sector0_add_anchor', {
          name: 'Add Sector-0 Anchor (Seat/Optic/Weapon/Light)',
          icon: 'my_location',
          click() { openAnchorDialog(null); },
        });
        const editSelected = registerAction('sector0_edit_selected', {
          name: 'Edit Selected Sector-0 Metadata',
          icon: 'tune',
          click() {
            const cube = Cube.selected && Cube.selected[0];
            if (cube && cube.sector0_kind === 'armor_plate') return openAddArmorDialog(cube);
            if (cube && cube.sector0_kind === 'module_box') return openAddModuleDialog(cube);
            const loc = (typeof Locator !== 'undefined' && Locator.selected && Locator.selected[0]) || null;
            if (loc && loc.sector0_anchor_kind) return openAnchorDialog(loc);
            Blockbench.showQuickMessage('Select a Sector-0 armor box, module box, or anchor locator first.');
          },
        });
        const editConfig = registerAction('sector0_edit_vehicle_config', {
          name: 'Configure Mobility, Turret, Tracks & Shells',
          icon: 'settings',
          click() { openVehicleConfigDialog(); },
        });
        const toggleHelpers = registerAction('sector0_toggle_helpers', {
          name: 'Toggle Sector-0 Overlay Visibility',
          icon: 'visibility',
          click() {
            const targets = Cube.all.filter((c) => Boolean(c.sector0_kind));
            const locs = (typeof Locator !== 'undefined' && Array.isArray(Locator.all))
              ? Locator.all.filter((l) => Boolean(l.sector0_anchor_kind))
              : [];
            const all = targets.concat(locs);
            if (!all.length) return;
            const next = !all[0].visibility;
            Undo.initEdit({ elements: all });
            for (const el of all) el.visibility = next;
            Undo.finishEdit('Toggle Sector-0 helpers');
            Canvas.updateAll();
          },
        });
        const importSpec = registerAction('sector0_import_spec', {
          name: 'Import Sector-0 Vehicle Spec (.sector0.json)',
          icon: 'file_upload',
          click() {
            Blockbench.import({
              extensions: ['json'],
              type: 'Sector-0 Vehicle Spec',
            }, (files) => {
              if (!files || !files[0]) return;
              try {
                const spec = JSON.parse(files[0].content);
                importSpecIntoScene(spec);
                Blockbench.showQuickMessage(`Imported ${spec.id || 'vehicle'} Sector-0 metadata`);
              } catch (err) {
                Blockbench.showMessageBox({ title: 'Import Failed', message: String(err) });
              }
            });
          },
        });
        const exportSpec = registerAction('sector0_export_spec', {
          name: 'Export Sector-0 Vehicle Spec (.sector0.json)',
          icon: 'file_download',
          click() {
            const spec = buildVehicleSpec();
            const fileName = `${spec.id || 'vehicle'}.sector0.json`;
            Blockbench.export({
              type: 'Sector-0 Vehicle Spec',
              extensions: ['json'],
              name: fileName.replace(/\.json$/i, ''),
              content: JSON.stringify(spec, null, 2),
            });
          },
        });

        menuEntry = {
          id: 'sector0_menu',
          name: 'Sector-0 Armor & Vehicle',
          icon: 'shield',
          children: [
            addArmor,
            addModule,
            addAnchor,
            editSelected,
            '_',
            editConfig,
            toggleHelpers,
            '_',
            importSpec,
            exportSpec,
          ],
        };
        MenuBar.addAction(menuEntry, 'tools');
      },
      onunload() {
        if (menuEntry && MenuBar.menus && MenuBar.menus.tools) {
          MenuBar.removeAction('tools.sector0_menu');
        }
        for (const action of registeredActions) {
          action.delete();
        }
        registeredActions.length = 0;
        for (const prop of registeredProps) {
          prop.delete();
        }
        registeredProps.length = 0;
      },
    });
  }
})();
