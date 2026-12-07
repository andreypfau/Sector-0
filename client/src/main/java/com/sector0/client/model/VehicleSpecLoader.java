package com.sector0.client.model;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import com.sector0.client.model.VehicleSpec.ArmorMaterial;
import com.sector0.client.model.VehicleSpec.ArmorPlateDef;
import com.sector0.client.model.VehicleSpec.BackblastDef;
import com.sector0.client.model.VehicleSpec.CabExclusionZoneDef;
import com.sector0.client.model.VehicleSpec.CabRadioDef;
import com.sector0.client.model.VehicleSpec.CabRadioStyle;
import com.sector0.client.model.VehicleSpec.ChassisKind;
import com.sector0.client.model.VehicleSpec.DeployBoneAnimDef;
import com.sector0.client.model.VehicleSpec.DeployKind;
import com.sector0.client.model.VehicleSpec.DeploySpec;
import com.sector0.client.model.VehicleSpec.EngineKind;
import com.sector0.client.model.VehicleSpec.ExhaustDef;
import com.sector0.client.model.VehicleSpec.GuidanceDef;
import com.sector0.client.model.VehicleSpec.GuidanceMode;
import com.sector0.client.model.VehicleSpec.HeadlightDef;
import com.sector0.client.model.VehicleSpec.IndirectFireSpec;
import com.sector0.client.model.VehicleSpec.MlrsFireMode;
import com.sector0.client.model.VehicleSpec.MobilitySpec;
import com.sector0.client.model.VehicleSpec.ModuleDef;
import com.sector0.client.model.VehicleSpec.ModuleKind;
import com.sector0.client.model.VehicleSpec.NationId;
import com.sector0.client.model.VehicleSpec.OpticDef;
import com.sector0.client.model.VehicleSpec.PodReloadDef;
import com.sector0.client.model.VehicleSpec.PodReloadMode;
import com.sector0.client.model.VehicleSpec.PropellantChargeDef;
import com.sector0.client.model.VehicleSpec.ReticleStyle;
import com.sector0.client.model.VehicleSpec.RocketMotorDef;
import com.sector0.client.model.VehicleSpec.RocketPodGridDef;
import com.sector0.client.model.VehicleSpec.SeatDef;
import com.sector0.client.model.VehicleSpec.SeatRole;
import com.sector0.client.model.VehicleSpec.ShellDef;
import com.sector0.client.model.VehicleSpec.ShellKind;
import com.sector0.client.model.VehicleSpec.SmokeLauncherDef;
import com.sector0.client.model.VehicleSpec.TrackLinkDef;
import com.sector0.client.model.VehicleSpec.TrackSideDef;
import com.sector0.client.model.VehicleSpec.TurretDef;
import com.sector0.client.model.VehicleSpec.VehicleClass;
import com.sector0.client.model.VehicleSpec.WeaponDef;
import com.sector0.client.model.VehicleSpec.WeaponRole;
import com.sector0.client.model.VehicleSpec.WheelDef;
import com.sector0.client.model.VehicleSpec.WheelSide;
import com.sector0.client.model.VehicleSpec.WheeledChassisDef;
import java.util.ArrayList;
import java.util.List;
import java.util.Objects;
import java.util.function.Function;

/**
 * Parses {@code .sector0.json} vehicle specs matching {@code crates/sector0_data/src/vehicle.rs}.
 */
public final class VehicleSpecLoader {
	private VehicleSpecLoader() {
	}

	public static VehicleSpec parse(String json) {
		Objects.requireNonNull(json, "json");
		JsonObject o = JsonParser.parseString(json).getAsJsonObject();
		String vehicleClassRaw = optStr(o, "vehicle_class");
		VehicleClass vehicleClass = vehicleClassRaw != null ? VehicleClass.parse(vehicleClassRaw) : VehicleClass.MBT;
		String chassisKindRaw = optStr(o, "chassis_kind");
		ChassisKind chassisKind = chassisKindRaw != null ? ChassisKind.parse(chassisKindRaw) : ChassisKind.TRACKED;
		String nationRaw = optStr(o, "nation");
		NationId nation = nationRaw != null ? NationId.parse(nationRaw) : NationId.USA;

		JsonObject tracksLeftObj = optObj(o, "tracks_left");
		JsonObject tracksRightObj = optObj(o, "tracks_right");
		TrackSideDef tracksLeft = tracksLeftObj != null ? parseTrackSide(tracksLeftObj) : null;
		TrackSideDef tracksRight = tracksRightObj != null ? parseTrackSide(tracksRightObj) : null;

		JsonObject wheeledObj = optObj(o, "wheeled");
		WheeledChassisDef wheeled = wheeledObj != null ? parseWheeled(wheeledObj) : null;
		if (chassisKind == ChassisKind.TRACKED && (tracksLeft == null || tracksRight == null)) {
			throw new IllegalArgumentException("tracked vehicle requires tracks_left and tracks_right");
		}
		if (chassisKind == ChassisKind.WHEELED && wheeled == null) {
			throw new IllegalArgumentException("wheeled vehicle requires wheeled chassis definition");
		}

		JsonObject deployObj = optObj(o, "deploy");
		DeploySpec deploy = deployObj != null ? parseDeploy(deployObj) : null;
		JsonObject indirectObj = optObj(o, "indirect_fire");
		IndirectFireSpec indirectFire = indirectObj != null ? parseIndirectFire(indirectObj) : null;
		JsonObject cabRadioObj = optObj(o, "cab_radio");
		CabRadioDef cabRadio = cabRadioObj != null ? parseCabRadio(cabRadioObj) : null;

		return new VehicleSpec(
			str(o, "id"),
			str(o, "display_name"),
			vehicleClass,
			chassisKind,
			nation,
			flt(o, "units_per_meter"),
			parseMobility(obj(o, "mobility")),
			parseTurret(obj(o, "turret")),
			tracksLeft,
			tracksRight,
			wheeled,
			deploy,
			indirectFire,
			cabRadio,
			list(o, "armor_plates", false, VehicleSpecLoader::parseArmorPlate),
			list(o, "modules", false, VehicleSpecLoader::parseModule),
			list(o, "seats", false, VehicleSpecLoader::parseSeat),
			list(o, "optics", false, VehicleSpecLoader::parseOptic),
			list(o, "headlights", false, VehicleSpecLoader::parseHeadlight),
			list(o, "weapons", false, VehicleSpecLoader::parseWeapon),
			list(o, "shells", false, VehicleSpecLoader::parseShell),
			list(o, "smoke_launchers", false, VehicleSpecLoader::parseSmokeLauncher),
			list(o, "exhausts", true, VehicleSpecLoader::parseExhaust)
		);
	}

	private static MobilitySpec parseMobility(JsonObject o) {
		String engineRaw = optStr(o, "engine_kind");
		EngineKind engineKind = engineRaw != null ? EngineKind.parse(engineRaw) : EngineKind.DIESEL;
		return new MobilitySpec(
			flt(o, "mass_tons"),
			flt(o, "engine_power_hp"),
			flt(o, "max_forward_speed_mps"),
			flt(o, "max_reverse_speed_mps"),
			flt(o, "neutral_steer_deg_per_sec"),
			flt(o, "suspension_stiffness"),
			flt(o, "suspension_damping"),
			vec(o, "hull_half_extents_u", 3),
			engineKind,
			optBool(o, "can_neutral_steer", true),
			optBool(o, "has_ess", false)
		);
	}

	private static TurretDef parseTurret(JsonObject o) {
		return new TurretDef(
			str(o, "yaw_bone"),
			str(o, "pitch_bone"),
			flt(o, "max_traverse_deg_per_sec"),
			flt(o, "max_elevation_deg_per_sec"),
			flt(o, "min_pitch_deg"),
			flt(o, "max_pitch_deg"),
			nullableFlt(o, "min_yaw_deg"),
			nullableFlt(o, "max_yaw_deg"),
			flt(o, "engine_deck_min_pitch_deg"),
			flt(o, "engine_deck_arc_half_deg"),
			bool(o, "has_stabilizer"),
			optBool(o, "detaches_on_cookoff", true),
			optStr(o, "rcws_yaw_bone"),
			optStr(o, "rcws_pitch_bone"),
			optFlt(o, "rcws_traverse_deg_per_sec", 0.0f),
			optFlt(o, "rcws_min_pitch_deg", 0.0f),
			optFlt(o, "rcws_max_pitch_deg", 0.0f),
			optBool(o, "rcws_stabilized", true)
		);
	}

	private static WheeledChassisDef parseWheeled(JsonObject o) {
		return new WheeledChassisDef(
			str(o, "root_bone"),
			flt(o, "max_steer_deg"),
			flt(o, "steer_rate_deg_per_sec"),
			intVal(o, "min_intact_wheels_to_drive"),
			list(o, "wheels", false, VehicleSpecLoader::parseWheel)
		);
	}

	private static WheelDef parseWheel(JsonObject o) {
		return new WheelDef(
			str(o, "id"),
			str(o, "bone"),
			str(o, "module_id"),
			vec(o, "center", 3),
			flt(o, "radius_u"),
			flt(o, "width_u"),
			WheelSide.parse(str(o, "side")),
			intVal(o, "axle_index"),
			bool(o, "steerable"),
			bool(o, "driven"),
			flt(o, "suspension_travel_up"),
			flt(o, "suspension_travel_down")
		);
	}

	private static DeploySpec parseDeploy(JsonObject o) {
		String kindRaw = optStr(o, "kind");
		DeployKind kind = kindRaw != null ? DeployKind.parse(kindRaw) : DeployKind.NONE;
		return new DeploySpec(
			kind,
			optFlt(o, "deploy_time_s", 0.0f),
			optFlt(o, "undeploy_time_s", 0.0f),
			optBool(o, "can_fire_undeployed", true),
			optFlt(o, "recoil_reduction_deployed", 0.0f),
			optFlt(o, "undeployed_dispersion_mult", 1.0f),
			list(o, "animated_bones", true, VehicleSpecLoader::parseDeployBoneAnim)
		);
	}

	private static DeployBoneAnimDef parseDeployBoneAnim(JsonObject o) {
		return new DeployBoneAnimDef(
			str(o, "bone"),
			optVec(o, "deployed_rotation_deg", 3),
			optVec(o, "deployed_offset_u", 3),
			optFlt(o, "phase_start", 0.0f),
			optFlt(o, "phase_end", 1.0f)
		);
	}

	private static CabRadioDef parseCabRadio(JsonObject o) {
		return new CabRadioDef(
			str(o, "parent_bone"),
			str(o, "panel_bone"),
			vec(o, "center_u", 3),
			vec(o, "half_extents_u", 3),
			vec(o, "facing_dir", 3),
			CabRadioStyle.parse(str(o, "style"))
		);
	}

	private static IndirectFireSpec parseIndirectFire(JsonObject o) {
		String mlrsRaw = optStr(o, "mlrs_mode");
		MlrsFireMode mlrsMode = mlrsRaw != null ? MlrsFireMode.parse(mlrsRaw) : MlrsFireMode.NONE;
		JsonObject cabObj = optObj(o, "cab_exclusion_zone");
		CabExclusionZoneDef cab = cabObj != null
			? new CabExclusionZoneDef(flt(cabObj, "yaw_half_deg"), flt(cabObj, "min_pitch_deg"))
			: null;
		JsonObject bbObj = optObj(o, "backblast");
		BackblastDef backblast = bbObj != null ? parseBackblast(bbObj) : null;
		JsonObject podObj = optObj(o, "pod_reload");
		PodReloadDef podReload = podObj != null ? parsePodReload(podObj) : null;
		return new IndirectFireSpec(
			bool(o, "supports_artillery_map"),
			bool(o, "supports_direct_fire"),
			bool(o, "allow_high_angle"),
			optInt(o, "mrsi_max_rounds", 0),
			optFlt(o, "mrsi_burst_reload_s", 0.0f),
			mlrsMode,
			optIntList(o, "salvo_presets"),
			optFlt(o, "salvo_interval_s", 0.0f),
			optInt(o, "max_targets", 0),
			vec(o, "base_dispersion_mrad", 2),
			flt(o, "aim_settle_time_s"),
			cab,
			backblast,
			podReload
		);
	}

	private static BackblastDef parseBackblast(JsonObject o) {
		return new BackblastDef(
			str(o, "parent_bone"),
			vec(o, "pos", 3),
			vec(o, "dir", 3),
			flt(o, "length_m"),
			flt(o, "half_angle_deg"),
			flt(o, "max_infantry_dmg"),
			flt(o, "block_break_range_m")
		);
	}

	private static PodReloadDef parsePodReload(JsonObject o) {
		return new PodReloadDef(
			PodReloadMode.parse(str(o, "reload_mode")),
			flt(o, "pod_reload_s"),
			flt(o, "supply_radius_m"),
			optStr(o, "crane_bone"),
			optStr(o, "pod_bone")
		);
	}

	private static TrackSideDef parseTrackSide(JsonObject o) {
		JsonObject linkObj = obj(o, "link");
		TrackLinkDef link = new TrackLinkDef(
			vec(linkObj, "size", 3),
			vec(linkObj, "uv_origin", 2),
			vec(linkObj, "uv_size", 2),
			flt(linkObj, "link_spacing")
		);
		return new TrackSideDef(
			str(o, "root_bone"),
			str(o, "belt_bone_to_hide"),
			str(o, "idler_bone"),
			vec(o, "idler_center", 3),
			flt(o, "idler_radius"),
			str(o, "sprocket_bone"),
			vec(o, "sprocket_center", 3),
			flt(o, "sprocket_radius"),
			strList(o, "roadwheel_bones"),
			vecList(o, "roadwheel_centers", 3),
			flt(o, "roadwheel_radius"),
			flt(o, "suspension_travel_up"),
			flt(o, "suspension_travel_down"),
			flt(o, "upper_sag"),
			link
		);
	}

	private static ArmorPlateDef parseArmorPlate(JsonObject o) {
		return new ArmorPlateDef(
			str(o, "id"),
			str(o, "parent_bone"),
			vec(o, "center", 3),
			vec(o, "half_extents", 3),
			optVec(o, "rotation_deg", 3),
			flt(o, "thickness_mm"),
			ArmorMaterial.parse(str(o, "material")),
			optFlt(o, "ke_mult", 1.0f),
			optFlt(o, "ce_mult", 1.0f),
			optInt(o, "era_charges", 0),
			optBool(o, "blast_door", false)
		);
	}

	private static ModuleDef parseModule(JsonObject o) {
		return new ModuleDef(
			str(o, "id"),
			ModuleKind.parse(str(o, "kind")),
			str(o, "parent_bone"),
			vec(o, "center", 3),
			vec(o, "half_extents", 3),
			optVec(o, "rotation_deg", 3),
			flt(o, "hp"),
			optBool(o, "blowout_panel", false),
			optStr(o, "blast_door_id"),
			optInt(o, "ammo_capacity", 0),
			optBool(o, "is_ready_rack", false)
		);
	}

	private static SeatDef parseSeat(JsonObject o) {
		return new SeatDef(
			str(o, "id"),
			SeatRole.parse(str(o, "role")),
			str(o, "parent_bone"),
			vec(o, "eye_pos", 3),
			vec(o, "seat_pos", 3),
			optStr(o, "optic_id"),
			optBool(o, "is_enclosed", true)
		);
	}

	private static OpticDef parseOptic(JsonObject o) {
		List<Float> zooms = new ArrayList<>();
		for (JsonElement el : arr(o, "zoom_levels")) {
			zooms.add(finite(el.getAsFloat(), "zoom_levels"));
		}
		boolean hasFlir = optBool(o, "has_flir", false);
		String reticleRaw = optStr(o, "reticle_style");
		ReticleStyle reticle = reticleRaw != null ? ReticleStyle.parse(reticleRaw) : ReticleStyle.NATO_ABRAMS;
		return new OpticDef(
			str(o, "id"),
			str(o, "parent_bone"),
			vec(o, "pos", 3),
			zooms,
			hasFlir,
			optBool(o, "has_nvg", false),
			optBool(o, "has_lrf", false),
			optInt(o, "flir_gen", hasFlir ? 3 : 0),
			reticle,
			optBool(o, "has_ir_spotlight", false)
		);
	}

	private static HeadlightDef parseHeadlight(JsonObject o) {
		return new HeadlightDef(
			str(o, "id"),
			str(o, "parent_bone"),
			vec(o, "pos", 3),
			vec(o, "dir", 3),
			flt(o, "cone_deg"),
			flt(o, "range_m")
		);
	}

	private static WeaponDef parseWeapon(JsonObject o) {
		JsonObject gridObj = optObj(o, "rocket_pod_grid");
		RocketPodGridDef podGrid = gridObj != null ? parseRocketPodGrid(gridObj) : null;
		return new WeaponDef(
			str(o, "id"),
			str(o, "display_name"),
			WeaponRole.parse(str(o, "role")),
			str(o, "parent_bone"),
			vec(o, "muzzle_pos", 3),
			vec(o, "muzzle_dir", 3),
			nullableVec(o, "casing_eject_pos", 3),
			nullableVec(o, "casing_eject_dir", 3),
			optStr(o, "casing_model_id"),
			optFlt(o, "casing_render_scale", 1.0f),
			nullableFlt(o, "recoil_impulse_kn_s"),
			podGrid,
			optStr(o, "heat_bone"),
			optFlt(o, "heat_per_shot", 0.0f),
			optFlt(o, "cool_rate_per_sec", 0.0f),
			optFlt(o, "reload_time_s", 0.0f),
			flt(o, "rpm"),
			strList(o, "ammo_ids"),
			SeatRole.parse(str(o, "seat_control")),
			optBool(o, "fire_with_secondary_when_unmanned", false),
			optInt(o, "mag_capacity", 0),
			optInt(o, "reserve_ammo", 0),
			optFlt(o, "mag_reload_s", 0.0f),
			optIntList(o, "default_shell_weights")
		);
	}

	private static RocketPodGridDef parseRocketPodGrid(JsonObject o) {
		return new RocketPodGridDef(
			intVal(o, "rows"),
			intVal(o, "cols"),
			vec(o, "origin_u", 3),
			vec(o, "col_step_u", 3),
			vec(o, "row_step_u", 3),
			optIntList(o, "fire_order")
		);
	}

	private static ShellDef parseShell(JsonObject o) {
		JsonObject motorObj = optObj(o, "rocket_motor");
		RocketMotorDef motor = motorObj != null ? parseRocketMotor(motorObj) : null;
		JsonObject guidanceObj = optObj(o, "guidance");
		GuidanceDef guidance = guidanceObj != null ? parseGuidance(guidanceObj) : null;
		return new ShellDef(
			str(o, "id"),
			str(o, "display_name"),
			ShellKind.parse(str(o, "kind")),
			flt(o, "caliber_mm"),
			flt(o, "mass_kg"),
			flt(o, "muzzle_velocity_mps"),
			flt(o, "pen_0deg_mm"),
			flt(o, "pen_60deg_mm"),
			flt(o, "normalization_deg"),
			flt(o, "ricochet_start_deg"),
			flt(o, "ricochet_guaranteed_deg"),
			optFlt(o, "explosive_mass_kg", 0.0f),
			optFlt(o, "blast_radius_m", 0.0f),
			flt(o, "spall_cone_deg"),
			intVal(o, "spall_rays"),
			flt(o, "drag_coeff"),
			optFlt(o, "max_flight_time_s", 6.0f),
			optStr(o, "projectile_model_id"),
			optFlt(o, "projectile_render_scale", 1.0f),
			list(o, "propellant_charges", true, VehicleSpecLoader::parsePropellantCharge),
			motor,
			guidance,
			optFlt(o, "smoke_cloud_radius_m", 0.0f),
			optFlt(o, "smoke_cloud_duration_s", 0.0f),
			optBool(o, "smoke_blocks_thermal", false)
		);
	}

	private static PropellantChargeDef parsePropellantCharge(JsonObject o) {
		return new PropellantChargeDef(
			str(o, "id"),
			str(o, "label"),
			flt(o, "muzzle_velocity_mps"),
			optFlt(o, "recoil_scale", 1.0f)
		);
	}

	private static RocketMotorDef parseRocketMotor(JsonObject o) {
		return new RocketMotorDef(
			flt(o, "exit_velocity_mps"),
			flt(o, "burn_time_s"),
			flt(o, "thrust_accel_mps2"),
			optFlt(o, "plume_scale", 1.0f)
		);
	}

	private static GuidanceDef parseGuidance(JsonObject o) {
		String modeRaw = optStr(o, "mode");
		GuidanceMode mode = modeRaw != null ? GuidanceMode.parse(modeRaw) : GuidanceMode.NONE;
		return new GuidanceDef(
			mode,
			flt(o, "nav_constant"),
			flt(o, "max_lat_accel_mps2"),
			flt(o, "midcourse_lat_accel_mps2"),
			flt(o, "terminal_dive_angle_deg"),
			flt(o, "terminal_gate_height_m"),
			optFlt(o, "laser_capture_radius_m", 0.0f)
		);
	}

	private static SmokeLauncherDef parseSmokeLauncher(JsonObject o) {
		return new SmokeLauncherDef(
			str(o, "id"),
			str(o, "parent_bone"),
			vec(o, "pos", 3),
			vec(o, "dir", 3),
			intVal(o, "charges")
		);
	}

	private static ExhaustDef parseExhaust(JsonObject o) {
		return new ExhaustDef(
			str(o, "id"),
			str(o, "parent_bone"),
			vec(o, "pos", 3),
			vec(o, "dir", 3)
		);
	}

	private static <T> List<T> list(JsonObject o, String key, boolean optional, Function<JsonObject, T> fn) {
		if (optional && (!o.has(key) || o.get(key).isJsonNull())) {
			return List.of();
		}
		JsonArray a = arr(o, key);
		List<T> out = new ArrayList<>(a.size());
		for (JsonElement el : a) {
			out.add(fn.apply(el.getAsJsonObject()));
		}
		return out;
	}

	private static List<String> strList(JsonObject o, String key) {
		JsonArray a = arr(o, key);
		List<String> out = new ArrayList<>(a.size());
		for (JsonElement el : a) {
			out.add(el.getAsString());
		}
		return out;
	}

	private static List<Integer> optIntList(JsonObject o, String key) {
		if (!o.has(key) || o.get(key).isJsonNull()) {
			return List.of();
		}
		JsonArray a = arr(o, key);
		List<Integer> out = new ArrayList<>(a.size());
		for (JsonElement el : a) {
			out.add(el.getAsInt());
		}
		return out;
	}

	private static List<float[]> vecList(JsonObject o, String key, int len) {
		JsonArray a = arr(o, key);
		List<float[]> out = new ArrayList<>(a.size());
		for (JsonElement el : a) {
			out.add(parseVec(el.getAsJsonArray(), len, key));
		}
		return out;
	}

	private static String str(JsonObject o, String key) {
		if (!o.has(key) || o.get(key).isJsonNull()) {
			throw new IllegalArgumentException("missing field `" + key + "`");
		}
		return o.get(key).getAsString();
	}

	private static String optStr(JsonObject o, String key) {
		return o.has(key) && !o.get(key).isJsonNull() ? o.get(key).getAsString() : null;
	}

	private static JsonObject obj(JsonObject o, String key) {
		if (!o.has(key) || !o.get(key).isJsonObject()) {
			throw new IllegalArgumentException("missing object `" + key + "`");
		}
		return o.getAsJsonObject(key);
	}

	private static JsonObject optObj(JsonObject o, String key) {
		if (!o.has(key) || o.get(key).isJsonNull()) {
			return null;
		}
		if (!o.get(key).isJsonObject()) {
			throw new IllegalArgumentException("expected object `" + key + "`");
		}
		return o.getAsJsonObject(key);
	}

	private static Float nullableFlt(JsonObject o, String key) {
		return o.has(key) && !o.get(key).isJsonNull() ? finite(o.get(key).getAsFloat(), key) : null;
	}

	private static JsonArray arr(JsonObject o, String key) {
		if (!o.has(key) || !o.get(key).isJsonArray()) {
			throw new IllegalArgumentException("missing array `" + key + "`");
		}
		return o.getAsJsonArray(key);
	}

	private static float flt(JsonObject o, String key) {
		if (!o.has(key) || o.get(key).isJsonNull()) {
			throw new IllegalArgumentException("missing float `" + key + "`");
		}
		return finite(o.get(key).getAsFloat(), key);
	}

	private static float optFlt(JsonObject o, String key, float fallback) {
		return o.has(key) && !o.get(key).isJsonNull() ? finite(o.get(key).getAsFloat(), key) : fallback;
	}

	private static int intVal(JsonObject o, String key) {
		if (!o.has(key) || o.get(key).isJsonNull()) {
			throw new IllegalArgumentException("missing int `" + key + "`");
		}
		return o.get(key).getAsInt();
	}

	private static int optInt(JsonObject o, String key, int fallback) {
		return o.has(key) && !o.get(key).isJsonNull() ? o.get(key).getAsInt() : fallback;
	}

	private static boolean bool(JsonObject o, String key) {
		if (!o.has(key) || o.get(key).isJsonNull()) {
			throw new IllegalArgumentException("missing boolean `" + key + "`");
		}
		return o.get(key).getAsBoolean();
	}

	private static boolean optBool(JsonObject o, String key, boolean fallback) {
		return o.has(key) && !o.get(key).isJsonNull() ? o.get(key).getAsBoolean() : fallback;
	}

	private static float[] vec(JsonObject o, String key, int len) {
		return parseVec(arr(o, key), len, key);
	}

	private static float[] optVec(JsonObject o, String key, int len) {
		return o.has(key) && !o.get(key).isJsonNull() ? vec(o, key, len) : new float[len];
	}

	private static float[] nullableVec(JsonObject o, String key, int len) {
		return o.has(key) && !o.get(key).isJsonNull() ? vec(o, key, len) : null;
	}

	private static float[] parseVec(JsonArray a, int len, String key) {
		if (a.size() != len) {
			throw new IllegalArgumentException(key + " must have length " + len);
		}
		float[] out = new float[len];
		for (int i = 0; i < len; i++) {
			out[i] = finite(a.get(i).getAsFloat(), key);
		}
		return out;
	}

	private static float finite(float v, String key) {
		if (!Float.isFinite(v)) {
			throw new IllegalArgumentException("non-finite float in `" + key + "`");
		}
		return v;
	}
}
