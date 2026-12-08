package com.sector0.client.model;

import com.sector0.client.Sector0ClientMod;
import com.sector0.client.model.GeoModel.BakedQuad;
import com.sector0.client.model.GeoModel.BakedVertex;
import com.sector0.client.model.GeoModel.GeoBone;
import com.sector0.client.model.VehicleSpec.ShellKind;
import com.sector0.client.model.VehicleSpec.WeaponRole;
import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.Optional;
import java.util.concurrent.ConcurrentHashMap;
import java.util.regex.Pattern;
import net.minecraft.resources.Identifier;
import org.joml.Matrix3f;
import org.joml.Matrix4f;
import org.joml.Vector3f;
import org.slf4j.Logger;
import org.slf4j.LoggerFactory;

/**
 * Lazy thread-safe classpath cache for 3D ordnance and shell casing {@code .geo.json} models,
 * calibrated to exact 1:1 world meters (nose along {@code -Z}, tail/nozzle along {@code +Z})
 * with automatic fallback resolvers so all MBTs and artillery/MLRS vehicles work without spec edits.
 */
public final class OrdnanceAssetRegistry {
	public static final String ID_PG7VL_WARHEAD = "pg7vl_warhead";
	public static final String ID_OG7V_WARHEAD = "og7v_warhead";
	public static final String ID_FIBER_SPOOL_MODULE = "fiber_spool_module";
	public static final String ID_VOG_17_DROP = "vog_17_drop";
	public static final String ID_HEDP_DROP_MUN = "hedp_drop_mun";
	public static final String ID_M67_FRAG_GRENADE = "m67_frag_grenade";
	public static final String ID_F1_FRAG_GRENADE = "f1_frag_grenade";

	private static final Logger LOGGER = LoggerFactory.getLogger(Sector0ClientMod.MOD_ID);
	private static final Pattern SAFE_ID = Pattern.compile("[a-z0-9_.-]+");
	private static final OrdnanceMeta DEFAULT_META = new OrdnanceMeta(16.0f, 0.0f, 0.0f, 0.0f, 0.0f);
	private static final OrdnanceAssetRegistry SHARED = new OrdnanceAssetRegistry();

	// Physical 1:1 meter calibration for the 8 ordnance/casing models + 7 UAV/grenade ordnance models.
	private static final Map<String, OrdnanceMeta> CALIBRATION = Map.ofEntries(
		Map.entry("apfsds_120_125",     new OrdnanceMeta(28.2f,  0.42f, 0.00f, 0.0f, 18.0f)),
		Map.entry("heat_he_120_125",    new OrdnanceMeta(30.1f,  0.37f, 0.00f, 0.0f, 32.0f)),
		Map.entry("artillery_155_he",   new OrdnanceMeta(29.0f,  0.45f, 0.00f, 0.0f, 45.0f)),
		Map.entry("rocket_122_grad",    new OrdnanceMeta(16.0f,  1.43f, 0.22f, 3.4f, 12.0f)),
		Map.entry("rocket_227_gmlrs",   new OrdnanceMeta(16.05f, 1.98f, 0.36f, 5.2f,  8.0f)),
		Map.entry("casing_120_stub",    new OrdnanceMeta(58.2f,  0.00f, 0.00f, 0.0f,  0.0f)),
		Map.entry("casing_152_brass",   new OrdnanceMeta(35.6f,  0.00f, 0.00f, 0.0f,  0.0f)),
		Map.entry("casing_127_brass",   new OrdnanceMeta(100.0f, 0.00f, 0.00f, 0.0f,  0.0f)),
		Map.entry(ID_PG7VL_WARHEAD,     DEFAULT_META),
		Map.entry(ID_OG7V_WARHEAD,      DEFAULT_META),
		Map.entry(ID_FIBER_SPOOL_MODULE, DEFAULT_META),
		Map.entry(ID_VOG_17_DROP,       DEFAULT_META),
		Map.entry(ID_HEDP_DROP_MUN,     DEFAULT_META),
		Map.entry(ID_M67_FRAG_GRENADE,  DEFAULT_META),
		Map.entry(ID_F1_FRAG_GRENADE,   DEFAULT_META)
	);

	public record OrdnanceMeta(
		float unitsPerMeter,
		float nozzleBackOffsetM,
		float plumeRadiusM,
		float plumeLenM,
		float spinRadPerSec
	) {
		public OrdnanceMeta {
			if (!Float.isFinite(unitsPerMeter) || unitsPerMeter <= 0.0f) {
				throw new IllegalArgumentException("unitsPerMeter must be positive");
			}
		}
	}

	public record OrdnanceAssets(
		String id,
		GeoModel geo,
		List<BakedQuad> flatQuadsMeters,
		Identifier textureId,
		OrdnanceMeta meta,
		float lengthM
	) {
		public OrdnanceAssets {
			id = Objects.requireNonNull(id, "id");
			geo = Objects.requireNonNull(geo, "geo");
			flatQuadsMeters = List.copyOf(Objects.requireNonNull(flatQuadsMeters, "flatQuadsMeters"));
			textureId = Objects.requireNonNull(textureId, "textureId");
			meta = Objects.requireNonNull(meta, "meta");
		}
	}

	private final ConcurrentHashMap<String, Optional<OrdnanceAssets>> cache = new ConcurrentHashMap<>();

	public static OrdnanceAssetRegistry shared() {
		return SHARED;
	}

	public Optional<OrdnanceAssets> get(String ordnanceId) {
		if (ordnanceId == null || ordnanceId.isBlank()) {
			return Optional.empty();
		}
		String id = ordnanceId.trim();
		if (!SAFE_ID.matcher(id).matches() || id.contains("..")) {
			return Optional.empty();
		}
		return cache.computeIfAbsent(id, OrdnanceAssetRegistry::loadFromClasspath);
	}

	public Optional<OrdnanceAssets> tryGet(String ordnanceId) {
		return get(ordnanceId);
	}

	public static OrdnanceMeta calibrationOrDefault(String ordnanceId) {
		if (ordnanceId == null) {
			return DEFAULT_META;
		}
		return CALIBRATION.getOrDefault(ordnanceId, DEFAULT_META);
	}

	/**
	 * Resolves the 3D projectile ordnance model ID from explicit spec override or automatic caliber/kind fallback.
	 * Returns {@code null} for small-caliber {@link ShellKind#BULLET} rounds (tracer ribbon only).
	 */
	public static String resolveProjectileModelId(String explicitModelId, ShellKind kind, float caliberMm) {
		if (explicitModelId != null && !explicitModelId.isBlank()) {
			return explicitModelId.trim();
		}
		float cal = Float.isFinite(caliberMm) ? caliberMm : 0.0f;
		if (kind == ShellKind.BULLET || (kind == null && cal < 40.0f)) {
			return null;
		}
		if (kind == ShellKind.ROCKET || kind == ShellKind.GUIDED_ROCKET) {
			return cal >= 200.0f ? "rocket_227_gmlrs" : "rocket_122_grad";
		}
		if (kind == ShellKind.GUIDED_ARTILLERY || cal >= 140.0f) {
			return "artillery_155_he";
		}
		if (kind == ShellKind.APFSDS) {
			return "apfsds_120_125";
		}
		if (kind == ShellKind.HEAT || kind == ShellKind.HE || kind == ShellKind.APHE || kind == ShellKind.SMOKE_SHELL) {
			return "heat_he_120_125";
		}
		return cal >= 40.0f ? "heat_he_120_125" : null;
	}

	/**
	 * Resolves projectile render scale: preserves non-default explicit scales, else applies spec §5.3 defaults.
	 */
	public static float resolveProjectileRenderScale(float explicitScale, ShellKind kind, float caliberMm) {
		return resolveProjectileRenderScale(null, explicitScale, kind, caliberMm);
	}

	public static float resolveProjectileRenderScale(
		String explicitModelId,
		float explicitScale,
		ShellKind kind,
		float caliberMm
	) {
		boolean validExplicit = Float.isFinite(explicitScale) && explicitScale > 0.0f;
		if (validExplicit && (Math.abs(explicitScale - 1.0f) > 1e-4f
			|| (explicitModelId != null && !explicitModelId.isBlank()))) {
			return explicitScale;
		}
		float cal = Float.isFinite(caliberMm) ? caliberMm : 0.0f;
		if (kind == ShellKind.ROCKET || kind == ShellKind.GUIDED_ROCKET || kind == ShellKind.BULLET) {
			return 1.0f;
		}
		if (kind == ShellKind.GUIDED_ARTILLERY || cal >= 140.0f) {
			return cal >= 154.0f ? 1.25f : 1.22f;
		}
		if (kind == ShellKind.APFSDS) {
			return cal >= 115.0f ? 1.35f : 1.15f;
		}
		if (cal >= 40.0f) {
			return cal >= 115.0f ? 1.30f : 1.10f;
		}
		return 1.0f;
	}

	/**
	 * Resolves ejected 3D shell casing model ID from explicit spec override or automatic caliber/role fallback.
	 */
	public static String resolveCasingModelId(String explicitModelId, WeaponRole role, float caliberMm) {
		if (explicitModelId != null && !explicitModelId.isBlank()) {
			return explicitModelId.trim();
		}
		if (role == WeaponRole.MLRS_LAUNCHER) {
			return null;
		}
		float cal = Float.isFinite(caliberMm) && caliberMm > 0.0f ? caliberMm : 12.7f;
		if (cal < 30.0f) {
			return "casing_127_brass";
		}
		if ((cal >= 95.0f && cal <= 110.0f) || cal >= 145.0f) {
			return "casing_152_brass";
		}
		if (cal >= 115.0f && cal <= 135.0f) {
			return "casing_120_stub";
		}
		return cal >= 140.0f ? "casing_152_brass" : (cal >= 40.0f ? "casing_120_stub" : "casing_127_brass");
	}

	/**
	 * Resolves casing render scale: preserves non-default explicit scales, else applies spec §5.3 defaults.
	 */
	public static float resolveCasingRenderScale(float explicitScale, float caliberMm) {
		if (Float.isFinite(explicitScale) && explicitScale > 0.0f && Math.abs(explicitScale - 1.0f) > 1e-4f) {
			return explicitScale;
		}
		float cal = Float.isFinite(caliberMm) && caliberMm > 0.0f ? caliberMm : 12.7f;
		if (cal >= 145.0f) {
			return 1.15f;
		}
		if (cal >= 115.0f) {
			return 1.40f;
		}
		if (cal >= 95.0f) {
			return 0.85f;
		}
		if (cal >= 10.0f) {
			return 1.70f;
		}
		return 1.05f;
	}

	private static Optional<OrdnanceAssets> loadFromClasspath(String id) {
		String base = "/assets/" + Sector0ClientMod.MOD_ID + "/ordnance/" + id + "/" + id;
		String geoJson = readUtf8Optional(base + ".geo.json");
		if (geoJson == null || !resourceExists(base + ".png")) {
			return Optional.empty();
		}
		try {
			GeoModel geo = GeoModelLoader.parse(geoJson);
			OrdnanceMeta meta = CALIBRATION.getOrDefault(id, DEFAULT_META);
			List<BakedQuad> quads = bakeMetersQuads(geo, meta.unitsPerMeter());
			if (quads.isEmpty()) {
				return Optional.empty();
			}
			float minZ = Float.POSITIVE_INFINITY;
			float maxZ = Float.NEGATIVE_INFINITY;
			for (BakedQuad q : quads) {
				for (BakedVertex v : q.vertices()) {
					minZ = Math.min(minZ, v.z());
					maxZ = Math.max(maxZ, v.z());
				}
			}
			float lengthM = Float.isFinite(minZ) && Float.isFinite(maxZ) ? Math.max(0.0f, maxZ - minZ) : 0.0f;
			Identifier textureId = Identifier.fromNamespaceAndPath(
				Sector0ClientMod.MOD_ID,
				"ordnance/" + id + "/" + id + ".png"
			);
			return Optional.of(new OrdnanceAssets(id, geo, quads, textureId, meta, lengthM));
		} catch (RuntimeException ex) {
			LOGGER.warn("Failed to load ordnance model `{}`: {}", id, ex.getMessage());
			return Optional.empty();
		}
	}

	private static List<BakedQuad> bakeMetersQuads(GeoModel geo, float unitsPerMeter) {
		List<GeoBone> bones = geo.bones();
		Matrix4f[] geoCache = new Matrix4f[bones.size()];
		boolean[] visiting = new boolean[bones.size()];
		float invU = 1.0f / unitsPerMeter;
		Matrix4f mirrorScale = new Matrix4f().scaling(-invU, invU, invU);

		int estQuads = 0;
		for (GeoBone bone : bones) {
			estQuads += bone.quads().size();
		}
		List<BakedQuad> out = new ArrayList<>(estQuads);
		Matrix4f metersMat = new Matrix4f();
		Matrix3f normalMat = new Matrix3f();
		Vector3f pos = new Vector3f();
		Vector3f norm = new Vector3f();

		for (int i = 0; i < bones.size(); i++) {
			GeoBone bone = bones.get(i);
			if (bone.quads().isEmpty()) {
				continue;
			}
			Matrix4f boneGeoMat = resolveRestGeoBone(geo, i, geoCache, visiting);
			metersMat.set(mirrorScale).mul(boneGeoMat);
			// Conformal factor 1/u with X-reflection -> scaling 3x3 by u produces unit orthogonal outward normals.
			normalMat.set(metersMat).scale(unitsPerMeter);

			for (BakedQuad q : bone.quads()) {
				BakedVertex v0 = transformVertex(metersMat, q.v0(), pos);
				BakedVertex v1 = transformVertex(metersMat, q.v1(), pos);
				BakedVertex v2 = transformVertex(metersMat, q.v2(), pos);
				BakedVertex v3 = transformVertex(metersMat, q.v3(), pos);
				normalMat.transform(norm.set(q.nx(), q.ny(), q.nz()));
				if (norm.lengthSquared() > 1e-8f) {
					norm.normalize();
				} else {
					norm.set(0.0f, 1.0f, 0.0f);
				}
				out.add(new BakedQuad(v0, v1, v2, v3, norm.x, norm.y, norm.z, q.decoBit()));
			}
		}
		return List.copyOf(out);
	}

	private static Matrix4f resolveRestGeoBone(GeoModel geo, int idx, Matrix4f[] cache, boolean[] visiting) {
		if (cache[idx] != null) {
			return cache[idx];
		}
		if (visiting[idx]) {
			return new Matrix4f();
		}
		visiting[idx] = true;
		GeoBone bone = geo.bones().get(idx);
		Matrix4f parentMat = new Matrix4f();
		if (bone.parent() != null) {
			int pIdx = geo.boneIndex(bone.parent());
			if (pIdx >= 0) {
				parentMat = resolveRestGeoBone(geo, pIdx, cache, visiting);
			}
		}
		visiting[idx] = false;
		float[] pivot = bone.pivot();
		Matrix4f local = new Matrix4f()
			.translation(pivot[0], pivot[1], pivot[2])
			.rotate(bone.restRotationQuat())
			.translate(-pivot[0], -pivot[1], -pivot[2]);
		Matrix4f mat = new Matrix4f(parentMat).mul(local);
		cache[idx] = mat;
		return mat;
	}

	private static BakedVertex transformVertex(Matrix4f mat, BakedVertex v, Vector3f scratch) {
		mat.transformPosition(scratch.set(v.x(), v.y(), v.z()));
		return new BakedVertex(scratch.x, scratch.y, scratch.z, v.u(), v.v());
	}

	private static boolean resourceExists(String resourcePath) {
		try (InputStream in = OrdnanceAssetRegistry.class.getResourceAsStream(resourcePath)) {
			return in != null;
		} catch (IOException ex) {
			return false;
		}
	}

	private static String readUtf8Optional(String resourcePath) {
		try (InputStream in = OrdnanceAssetRegistry.class.getResourceAsStream(resourcePath)) {
			if (in == null) {
				return null;
			}
			return new String(in.readAllBytes(), StandardCharsets.UTF_8);
		} catch (IOException ex) {
			LOGGER.warn("Failed to read ordnance resource `{}`: {}", resourcePath, ex.getMessage());
			return null;
		}
	}
}
