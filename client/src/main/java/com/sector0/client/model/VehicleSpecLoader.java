package com.sector0.client.model;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import com.sector0.client.model.VehicleSpec.ArmorMaterial;
import com.sector0.client.model.VehicleSpec.ArmorPlateDef;
import com.sector0.client.model.VehicleSpec.EngineKind;
import com.sector0.client.model.VehicleSpec.ExhaustDef;
import com.sector0.client.model.VehicleSpec.HeadlightDef;
import com.sector0.client.model.VehicleSpec.MobilitySpec;
import com.sector0.client.model.VehicleSpec.ModuleDef;
import com.sector0.client.model.VehicleSpec.ModuleKind;
import com.sector0.client.model.VehicleSpec.NationId;
import com.sector0.client.model.VehicleSpec.OpticDef;
import com.sector0.client.model.VehicleSpec.ReticleStyle;
import com.sector0.client.model.VehicleSpec.SeatDef;
import com.sector0.client.model.VehicleSpec.SeatRole;
import com.sector0.client.model.VehicleSpec.ShellDef;
import com.sector0.client.model.VehicleSpec.ShellKind;
import com.sector0.client.model.VehicleSpec.SmokeLauncherDef;
import com.sector0.client.model.VehicleSpec.TrackLinkDef;
import com.sector0.client.model.VehicleSpec.TrackSideDef;
import com.sector0.client.model.VehicleSpec.TurretDef;
import com.sector0.client.model.VehicleSpec.WeaponDef;
import com.sector0.client.model.VehicleSpec.WeaponRole;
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
		String nationRaw = optStr(o, "nation");
		NationId nation = nationRaw != null ? NationId.parse(nationRaw) : NationId.USA;
		return new VehicleSpec(
			str(o, "id"),
			str(o, "display_name"),
			nation,
			flt(o, "units_per_meter"),
			parseMobility(obj(o, "mobility")),
			parseTurret(obj(o, "turret")),
			parseTrackSide(obj(o, "tracks_left")),
			parseTrackSide(obj(o, "tracks_right")),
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
			flt(o, "engine_deck_min_pitch_deg"),
			flt(o, "engine_deck_arc_half_deg"),
			bool(o, "has_stabilizer"),
			optStr(o, "rcws_yaw_bone"),
			optStr(o, "rcws_pitch_bone"),
			optFlt(o, "rcws_traverse_deg_per_sec", 0.0f),
			optFlt(o, "rcws_min_pitch_deg", 0.0f),
			optFlt(o, "rcws_max_pitch_deg", 0.0f),
			optBool(o, "rcws_stabilized", true)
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
			optStr(o, "optic_id")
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
		return new WeaponDef(
			str(o, "id"),
			str(o, "display_name"),
			WeaponRole.parse(str(o, "role")),
			str(o, "parent_bone"),
			vec(o, "muzzle_pos", 3),
			vec(o, "muzzle_dir", 3),
			nullableVec(o, "casing_eject_pos", 3),
			nullableVec(o, "casing_eject_dir", 3),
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

	private static ShellDef parseShell(JsonObject o) {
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
			flt(o, "drag_coeff")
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
