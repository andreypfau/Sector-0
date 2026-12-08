package com.sector0.client.uav;

import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.model.GeoModel;
import com.sector0.client.model.GeoModelLoader;
import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.util.List;
import java.util.Objects;
import java.util.Optional;
import java.util.concurrent.ConcurrentHashMap;
import java.util.regex.Pattern;
import net.minecraft.resources.Identifier;

/**
 * Lazy thread-safe classpath cache for 3D UAV and launcher {@code .geo.json} models,
 * textures ({@code sector0:uav/<id>/<id>.png}), and lightweight render metadata from
 * {@code .uav.json} / {@code .launcher.json}.
 */
public final class UavAssetRegistry {
	public static final String ID_SHAHED_136 = "shahed_136";
	public static final String ID_SHAHED_LAUNCHER_RAIL = "shahed_launcher_rail";
	public static final String ID_RQ20_PUMA = "rq20_puma";
	public static final String ID_LANCET_3 = "lancet_3";
	public static final String ID_LANCET_3_CATAPULT = "lancet_3_catapult";
	public static final String ID_FPV_QUAD_10 = "fpv_quad_10";
	public static final String ID_MAVIC_3T = "mavic_3t";
	public static final List<String> ALL_IDS = List.of(
		ID_SHAHED_136,
		ID_SHAHED_LAUNCHER_RAIL,
		ID_RQ20_PUMA,
		ID_LANCET_3,
		ID_LANCET_3_CATAPULT,
		ID_FPV_QUAD_10,
		ID_MAVIC_3T
	);
	public static final float UAV_UNITS_PER_METER = 16.0f;

	private static final Pattern SAFE_ID = Pattern.compile("[a-z0-9_.-]+");
	private static final UavAssetRegistry SHARED = new UavAssetRegistry();

	public record UavAssets(
		String id,
		GeoModel geo,
		Identifier textureId,
		float unitsPerMeter,
		float flirHeat,
		String flirHotBone,
		float railSlideLengthU,
		float railSlideDurationS,
		float elevonMaxDeg
	) {
		public UavAssets(String id, GeoModel geo, Identifier textureId, float unitsPerMeter) {
			this(id, geo, textureId, unitsPerMeter, 0.25f, null, 0.0f, 0.0f, 20.0f);
		}

		public UavAssets {
			id = Objects.requireNonNull(id, "id");
			geo = Objects.requireNonNull(geo, "geo");
			textureId = Objects.requireNonNull(textureId, "textureId");
			if (!Float.isFinite(unitsPerMeter) || unitsPerMeter <= 0.0f) {
				throw new IllegalArgumentException("unitsPerMeter must be positive");
			}
			flirHeat = Float.isFinite(flirHeat) ? Math.clamp(flirHeat, 0.0f, 1.0f) : 0.25f;
			railSlideLengthU = Float.isFinite(railSlideLengthU) ? Math.max(0.0f, railSlideLengthU) : 0.0f;
			railSlideDurationS = Float.isFinite(railSlideDurationS) ? Math.max(0.0f, railSlideDurationS) : 0.0f;
			elevonMaxDeg = Float.isFinite(elevonMaxDeg) ? Math.max(0.0f, elevonMaxDeg) : 20.0f;
		}
	}

	private final ConcurrentHashMap<String, UavAssets> cache = new ConcurrentHashMap<>();

	public static UavAssetRegistry shared() {
		return SHARED;
	}

	public UavAssets get(String uavOrLauncherId) {
		Objects.requireNonNull(uavOrLauncherId, "uavOrLauncherId");
		String trimmed = uavOrLauncherId.trim();
		if (!SAFE_ID.matcher(trimmed).matches() || trimmed.contains("..")) {
			throw new IllegalArgumentException("invalid uavOrLauncherId: " + uavOrLauncherId);
		}
		return cache.computeIfAbsent(trimmed, UavAssetRegistry::loadFromClasspath);
	}

	public Optional<UavAssets> tryGet(String uavOrLauncherId) {
		if (uavOrLauncherId == null || uavOrLauncherId.isBlank()) {
			return Optional.empty();
		}
		try {
			return Optional.of(get(uavOrLauncherId));
		} catch (RuntimeException ex) {
			return Optional.empty();
		}
	}

	private static UavAssets loadFromClasspath(String id) {
		String base = "/assets/" + Sector0ClientMod.MOD_ID + "/uav/" + id + "/" + id;
		String geoJson = readUtf8Required(base + ".geo.json");
		if (!resourceExists(base + ".png")) {
			throw new IllegalArgumentException("missing UAV texture resource: " + base + ".png");
		}
		GeoModel geo = GeoModelLoader.parse(geoJson);
		Identifier textureId = Identifier.fromNamespaceAndPath(
			Sector0ClientMod.MOD_ID,
			"uav/" + id + "/" + id + ".png"
		);

		float unitsPerMeter = UAV_UNITS_PER_METER;
		float flirHeat = defaultFlirHeat(id);
		String flirHotBone = null;
		float slideLenU = 0.0f;
		float slideDurS = 0.0f;
		float elevonMaxDeg = 20.0f;

		String specJson = readUtf8Optional(base + ".uav.json");
		boolean isLauncher = false;
		if (specJson == null) {
			specJson = readUtf8Optional(base + ".launcher.json");
			isLauncher = specJson != null;
		}
		if (specJson != null) {
			JsonObject root = JsonParser.parseString(specJson).getAsJsonObject();
			unitsPerMeter = optFloat(root, "units_per_meter", unitsPerMeter);
			JsonObject model = optObj(root, "model");
			if (model != null) {
				if (isLauncher) {
					slideLenU = optFloat(model, "rail_slide_length_u", slideLenU);
					slideDurS = optFloat(model, "rail_slide_duration_s", slideDurS);
				} else {
					flirHeat = optFloat(model, "flir_engine_heat", flirHeat);
					elevonMaxDeg = optFloat(model, "elevon_max_deg", elevonMaxDeg);
					JsonObject bones = optObj(model, "bones");
					if (bones != null) {
						flirHotBone = optStr(bones, "engine_hot");
					}
				}
			}
		}

		return new UavAssets(
			id, geo, textureId, unitsPerMeter, flirHeat, flirHotBone, slideLenU, slideDurS, elevonMaxDeg
		);
	}

	private static float defaultFlirHeat(String id) {
		return switch (id) {
			case ID_SHAHED_136 -> 0.95f;
			case ID_FPV_QUAD_10 -> 0.35f;
			case ID_MAVIC_3T -> 0.30f;
			case ID_LANCET_3 -> 0.28f;
			case ID_RQ20_PUMA -> 0.22f;
			default -> 0.08f;
		};
	}

	private static JsonObject optObj(JsonObject obj, String key) {
		JsonElement el = obj.get(key);
		return el != null && el.isJsonObject() ? el.getAsJsonObject() : null;
	}

	private static String optStr(JsonObject obj, String key) {
		JsonElement el = obj.get(key);
		return el != null && el.isJsonPrimitive() ? el.getAsString() : null;
	}

	private static float optFloat(JsonObject obj, String key, float fallback) {
		JsonElement el = obj.get(key);
		if (el == null || !el.isJsonPrimitive()) {
			return fallback;
		}
		float v = el.getAsFloat();
		return Float.isFinite(v) ? v : fallback;
	}

	private static boolean resourceExists(String resourcePath) {
		try (InputStream in = UavAssetRegistry.class.getResourceAsStream(resourcePath)) {
			return in != null;
		} catch (IOException ex) {
			return false;
		}
	}

	private static String readUtf8Optional(String resourcePath) {
		try (InputStream in = UavAssetRegistry.class.getResourceAsStream(resourcePath)) {
			return in == null ? null : new String(in.readAllBytes(), StandardCharsets.UTF_8);
		} catch (IOException ex) {
			return null;
		}
	}

	private static String readUtf8Required(String resourcePath) {
		try (InputStream in = UavAssetRegistry.class.getResourceAsStream(resourcePath)) {
			if (in == null) {
				throw new IllegalArgumentException("missing UAV asset resource: " + resourcePath);
			}
			return new String(in.readAllBytes(), StandardCharsets.UTF_8);
		} catch (IOException ex) {
			throw new IllegalStateException("failed to read UAV asset resource: " + resourcePath, ex);
		}
	}
}
