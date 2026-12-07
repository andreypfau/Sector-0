package com.sector0.client.hud;

import com.sector0.client.model.GeoModel;
import com.sector0.client.model.GeoModel.BakedQuad;
import com.sector0.client.model.GeoModel.BakedVertex;
import com.sector0.client.model.GeoModel.GeoBone;
import com.sector0.client.model.VehicleSpec;
import com.sector0.client.model.VehicleSpec.ModuleDef;
import com.sector0.client.model.VehicleSpec.ModuleKind;
import java.util.ArrayList;
import java.util.Collections;
import java.util.IdentityHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Objects;
import org.joml.Matrix4f;
import org.joml.Quaternionf;
import org.joml.Vector3f;

/**
 * Pure-Java 3D War Thunder X-Ray geometry builder driven directly from any vehicle's {@link GeoModel}
 * and {@link VehicleSpec}. Generates:
 * <ul>
 *   <li>Exact 3D framing bounds from the live rigged model so every tank automatically fits the HUD viewport.</li>
 *   <li>Detailed multi-part 3D internal modules (individual ammo rack shells that deplete as fired, turbine/V12 engine
 *       with cooling fans, gearbox &amp; final drives, breech &amp; recoil cylinders, octagonal turret ring, ribbed fuel tanks).</li>
 *   <li>Seated cubic Minecraft-style 3D crewmen (blocky helmet, visor, earcups, torso, bent arms, seated legs &amp; boots)
 *       with optional War Thunder silhouette damage outlines.</li>
 *   <li>Deterministic 3-point studio shading and Fresnel translucent X-Ray armor shading.</li>
 * </ul>
 */
public final class VehicleXRay3DMeshBuilder {
	public enum DamageVisualTier {
		INTACT,
		LIGHT,
		HEAVY,
		DESTROYED
	}

	public record ModuleVisualState(
		DamageVisualTier tier,
		boolean highlightedByHit,
		float revealAlpha
	) {
		public static final ModuleVisualState INTACT_STATE = new ModuleVisualState(DamageVisualTier.INTACT, false, 0.0f);
	}

	public record ModelBounds(
		float centerX,
		float centerY,
		float centerZ,
		float radiusM,
		float halfX,
		float halfY,
		float halfZ
	) {
	}

	/**
	 * Single oriented 3D cuboid part in vehicle hull-local meters (already transformed by parent bone).
	 */
	public record InternalBox(
		String moduleId,
		ModuleKind kind,
		float cx,
		float cy,
		float cz,
		Quaternionf rot,
		float sx,
		float sy,
		float sz,
		int baseArgb,
		int outlineArgb,
		boolean isCrew,
		boolean highlighted
	) {
	}

	// Studio 3-point lighting vectors in view space (+X right, +Y up, +Z toward viewer).
	private static final Vector3f KEY_LIGHT = new Vector3f(-0.42f, 0.68f, 0.60f).normalize();
	private static final Vector3f FILL_LIGHT = new Vector3f(0.64f, 0.22f, 0.73f).normalize();
	private static final Vector3f RIM_LIGHT = new Vector3f(0.25f, 0.55f, -0.80f).normalize();

	private static final int COL_INTACT_MODULE = 0xFF788490;
	private static final int COL_INTACT_DARK = 0xFF54606C;
	private static final int COL_INTACT_ACCENT = 0xFF98A6B4;
	private static final int COL_INTACT_AMMO_CASE = 0xFF8C9276;
	private static final int COL_INTACT_AMMO_TIP = 0xFFD4E0EA;

	private static final int COL_INTACT_CREW_SKIN = 0xFFB0BAC4;
	private static final int COL_INTACT_CREW_SUIT = 0xFF707C88;
	private static final int COL_INTACT_CREW_HELM = 0xFF3E4A56;
	private static final int COL_INTACT_CREW_BOOT = 0xFF323A42;

	private static final int COL_LIGHT = 0xFFF8D83C;
	private static final int COL_LIGHT_OUTLINE = 0xFFFFEE82;
	private static final int COL_HEAVY = 0xFFFF8620;
	private static final int COL_HEAVY_OUTLINE = 0xFFFFB25A;
	private static final int COL_DESTROYED_CORE = 0xFF44161A;
	private static final int COL_DESTROYED_HITCAM = 0xFFE6282C;
	private static final int COL_DESTROYED_OUTLINE = 0xFFFF3A3E;
	private static final Map<GeoModel, ModelBounds> MODEL_BOUNDS_CACHE =
		Collections.synchronizedMap(new IdentityHashMap<>());

	private VehicleXRay3DMeshBuilder() {
	}

	public static DamageVisualTier classifyTier(float hpRatio, boolean destroyed) {
		if (destroyed || !Float.isFinite(hpRatio) || hpRatio <= 0.0f) {
			return DamageVisualTier.DESTROYED;
		}
		if (hpRatio > 0.80f) {
			return DamageVisualTier.INTACT;
		}
		if (hpRatio > 0.45f) {
			return DamageVisualTier.LIGHT;
		}
		return DamageVisualTier.HEAVY;
	}

	public static boolean isCrewKind(ModuleKind kind) {
		return kind == ModuleKind.DRIVER
			|| kind == ModuleKind.GUNNER
			|| kind == ModuleKind.COMMANDER
			|| kind == ModuleKind.LOADER;
	}

	public static boolean isTurretSubtreeBone(GeoModel geo, VehicleSpec spec, String boneName) {
		if (boneName == null) {
			return false;
		}
		String yawBone = spec.turret().yawBone();
		if (boneName.equals(yawBone)) {
			return true;
		}
		int idx = geo.boneIndex(boneName);
		int guard = 0;
		while (idx >= 0 && guard++ < 32) {
			String parent = geo.bones().get(idx).parent();
			if (parent == null) {
				return false;
			}
			if (parent.equals(yawBone)) {
				return true;
			}
			idx = geo.boneIndex(parent);
		}
		return false;
	}

	public static boolean isTrackBone(GeoModel geo, String boneName, String trackRootBone) {
		if (boneName == null || trackRootBone == null) {
			return false;
		}
		if (boneName.equals(trackRootBone)) {
			return true;
		}
		int idx = geo.boneIndex(boneName);
		int guard = 0;
		while (idx >= 0 && guard++ < 32) {
			String parent = geo.bones().get(idx).parent();
			if (parent == null) {
				return false;
			}
			if (parent.equals(trackRootBone)) {
				return true;
			}
			idx = geo.boneIndex(parent);
		}
		return false;
	}

	/**
	 * Computes tight hull-local bounding box and radius from the actual {@link GeoModel} bones
	 * (excluding overly long antennas/muzzle spikes from biasing center, while keeping full barrel in radius).
	 */
	public static ModelBounds computeModelBounds(
		GeoModel geo,
		VehicleSpec spec,
		Map<String, Matrix4f> hullBones
	) {
		Objects.requireNonNull(geo, "geo");
		Objects.requireNonNull(spec, "spec");
		Objects.requireNonNull(hullBones, "hullBones");

		ModelBounds cached = MODEL_BOUNDS_CACHE.get(geo);
		if (cached != null) {
			return cached;
		}

		float minX = Float.POSITIVE_INFINITY, maxX = Float.NEGATIVE_INFINITY;
		float minY = Float.POSITIVE_INFINITY, maxY = Float.NEGATIVE_INFINITY;
		float minZ = Float.POSITIVE_INFINITY, maxZ = Float.NEGATIVE_INFINITY;
		float coreMinX = Float.POSITIVE_INFINITY, coreMaxX = Float.NEGATIVE_INFINITY;
		float coreMinY = Float.POSITIVE_INFINITY, coreMaxY = Float.NEGATIVE_INFINITY;
		float coreMinZ = Float.POSITIVE_INFINITY, coreMaxZ = Float.NEGATIVE_INFINITY;

		Vector3f pt = new Vector3f();
		for (GeoBone bone : geo.bones()) {
			Matrix4f mat = hullBones.get(bone.name());
			if (mat == null || bone.quads().isEmpty()) {
				continue;
			}
			String lower = bone.name().toLowerCase(Locale.ROOT);
			boolean isExtremity = lower.contains("barrel") || lower.contains("antenna") || lower.contains("rcws");
			for (BakedQuad q : bone.quads()) {
				BakedVertex[] vs = {q.v0(), q.v1(), q.v2(), q.v3()};
				for (BakedVertex v : vs) {
					mat.transformPosition(pt.set(v.x(), v.y(), v.z()));
					if (!pt.isFinite()) {
						continue;
					}
					if (pt.x < minX) minX = pt.x;
					if (pt.x > maxX) maxX = pt.x;
					if (pt.y < minY) minY = pt.y;
					if (pt.y > maxY) maxY = pt.y;
					if (pt.z < minZ) minZ = pt.z;
					if (pt.z > maxZ) maxZ = pt.z;
					if (!isExtremity) {
						if (pt.x < coreMinX) coreMinX = pt.x;
						if (pt.x > coreMaxX) coreMaxX = pt.x;
						if (pt.y < coreMinY) coreMinY = pt.y;
						if (pt.y > coreMaxY) coreMaxY = pt.y;
						if (pt.z < coreMinZ) coreMinZ = pt.z;
						if (pt.z > coreMaxZ) coreMaxZ = pt.z;
					}
				}
			}
		}

		if (!Float.isFinite(minX)) {
			return new ModelBounds(0.0f, 1.25f, 0.0f, 4.5f, 1.9f, 1.4f, 4.2f);
		}
		float cx = Float.isFinite(coreMinX) ? 0.5f * (coreMinX + coreMaxX) : 0.5f * (minX + maxX);
		float cy = Float.isFinite(coreMinY) ? 0.5f * (coreMinY + coreMaxY) : 0.5f * (minY + maxY);
		float cz = Float.isFinite(coreMinZ) ? 0.5f * (coreMinZ + coreMaxZ) : 0.5f * (minZ + maxZ);
		float hx = Math.max(1.0f, 0.5f * (maxX - minX));
		float hy = Math.max(0.8f, 0.5f * (maxY - minY));
		float hz = Math.max(2.0f, 0.5f * (maxZ - minZ));
		// Radius centered on hull core covering full hull + tracks + turret + barrel reach cleanly.
		float maxR = 0.0f;
		float[] xs = {minX - cx, maxX - cx};
		float[] ys = {minY - cy, maxY - cy};
		float[] zs = {minZ - cz, maxZ - cz};
		for (float dx : xs) {
			for (float dy : ys) {
				for (float dz : zs) {
					float d = (float) Math.sqrt(dx * dx + dy * dy + dz * dz);
					if (d > maxR) {
						maxR = d;
					}
				}
			}
		}
		ModelBounds bounds = new ModelBounds(cx, cy, cz, Math.max(2.8f, maxR * 0.86f), hx, hy, hz);
		MODEL_BOUNDS_CACHE.put(geo, bounds);
		return bounds;
	}

	/**
	 * Builds all detailed 3D internal module &amp; cubic Minecraft crewman boxes in hull-local meters.
	 * Exterior track, wheel tire, and stabilizer jack modules are omitted here because the real
	 * {@link GeoModel} bones display their translucent silhouette &amp; damage directly.
	 */
	public static List<InternalBox> buildInternalModules(
		VehicleSpec spec,
		Map<String, Matrix4f> hullBones,
		Map<String, ModuleVisualState> statesById,
		int bustleAmmoCount,
		int hullAmmoCount,
		boolean hitcamMode
	) {
		Objects.requireNonNull(spec, "spec");
		Objects.requireNonNull(hullBones, "hullBones");
		float invU = 1.0f / (Float.isFinite(spec.unitsPerMeter()) && spec.unitsPerMeter() > 0.0f ? spec.unitsPerMeter() : 16.0f);

		List<InternalBox> out = new ArrayList<>(192);
		for (ModuleDef mod : spec.modules()) {
			String lowerId = mod.id().toLowerCase(Locale.ROOT);
			if (lowerId.contains("track")
				|| mod.kind() == ModuleKind.WHEEL_TIRE
				|| mod.kind() == ModuleKind.STABILIZER_JACK) {
				continue;
			}
			Matrix4f boneMat = hullBones.get(mod.parentBone());
			if (boneMat == null) {
				continue;
			}
			ModuleVisualState st = statesById != null
				? statesById.getOrDefault(mod.id(), ModuleVisualState.INTACT_STATE)
				: ModuleVisualState.INTACT_STATE;

			// Compute bone-local center & orientation in hull-local meters (matching VehicleRigSolver diag(-1/u, 1/u, 1/u)).
			float[] c = mod.center();
			float[] he = mod.halfExtents();
			Vector3f worldCenter = boneMat.transformPosition(new Vector3f(c[0], c[1], c[2]));
			Quaternionf boneRot = extractBoneHullRotation(boneMat);
			float sx = Math.max(0.12f, Math.abs(he[0]) * 2.0f * invU);
			float sy = Math.max(0.12f, Math.abs(he[1]) * 2.0f * invU);
			float sz = Math.max(0.12f, Math.abs(he[2]) * 2.0f * invU);

			switch (mod.kind()) {
				case DRIVER, GUNNER, COMMANDER, LOADER -> buildCubicSeatedTanker(
					out, mod.id(), mod.kind(), worldCenter, boneRot, sx, sy, sz, st, hitcamMode
				);
				case AMMO_RACK -> {
					float fillRatio = resolveAmmoFillRatio(spec, mod, bustleAmmoCount, hullAmmoCount);
					buildAmmoRackShells(out, mod.id(), worldCenter, boneRot, sx, sy, sz, fillRatio, st, hitcamMode);
				}
				case ENGINE -> buildEngineAssembly(out, mod.id(), worldCenter, boneRot, sx, sy, sz, st, hitcamMode);
				case TRANSMISSION -> buildTransmissionAssembly(out, mod.id(), worldCenter, boneRot, sx, sy, sz, st, hitcamMode);
				case BREECH -> buildBreechAssembly(out, mod.id(), worldCenter, boneRot, sx, sy, sz, st, hitcamMode);
				case TURRET_RING -> buildTurretRing(out, mod.id(), worldCenter, boneRot, sx, sy, sz, st, hitcamMode);
				case TURRET_DRIVE -> buildTurretDrive(out, mod.id(), worldCenter, boneRot, sx, sy, sz, st, hitcamMode);
				case FUEL_TANK -> buildFuelTank(out, mod.id(), worldCenter, boneRot, sx, sy, sz, st, hitcamMode);
				case CANNON_BARREL -> buildCannonBarrel(out, mod.id(), worldCenter, boneRot, sx, sy, sz, st, hitcamMode);
				case OPTICS -> buildOpticsAssembly(out, mod.id(), worldCenter, boneRot, sx, sy, sz, st, hitcamMode);
				case ROCKET_POD -> {
					float fillRatio = resolveAmmoFillRatio(spec, mod, bustleAmmoCount, hullAmmoCount);
					buildAmmoRackShells(out, mod.id(), worldCenter, boneRot, sx, sy, sz, fillRatio, st, hitcamMode);
				}
				case FIRE_CONTROL_COMPUTER -> {
					int col = resolvePartColor(0xFF6CC8E0, st, hitcamMode, 1.0f);
					int outline = resolveOutlineColor(st, hitcamMode);
					boolean hi = st.highlightedByHit() || st.tier() != DamageVisualTier.INTACT;
					addLocalBox(out, mod.id(), mod.kind(), worldCenter, boneRot, 0.0f, 0.0f, 0.0f,
						boneRot, sx * 0.85f, sy * 0.85f, sz * 0.85f, col, outline, false, hi);
				}
				case WHEEL_TIRE, STABILIZER_JACK -> {
					// Handled directly on translucent .geo.json bones via boneDamageTiers.
				}
			}
		}
		return out;
	}

	/**
	 * Builds a recognizable seated cubic Minecraft tanker (helmet + visor + earcups, blocky torso,
	 * angled arms reaching controls/gun, seated thighs, vertical shins &amp; boots) facing {@code -Z} in bone space.
	 */
	private static void buildCubicSeatedTanker(
		List<InternalBox> out,
		String id,
		ModuleKind role,
		Vector3f center,
		Quaternionf boneRot,
		float sx, float sy, float sz,
		ModuleVisualState st,
		boolean hitcamMode
	) {
		// Fit cleanly inside the module volume while keeping unmistakable cubic Minecraft proportions.
		float unit = Math.clamp(Math.min(sy / 0.90f, Math.max(sx, sz) / 0.62f), 0.72f, 1.15f);
		boolean driverRecline = role == ModuleKind.DRIVER;
		float torsoPitch = driverRecline ? 0.28f : 0.06f;

		int headCol = resolvePartColor(COL_INTACT_CREW_SKIN, st, hitcamMode, 1.08f);
		int helmCol = resolvePartColor(COL_INTACT_CREW_HELM, st, hitcamMode, 0.85f);
		int suitCol = resolvePartColor(COL_INTACT_CREW_SUIT, st, hitcamMode, 1.00f);
		int bootCol = resolvePartColor(COL_INTACT_CREW_BOOT, st, hitcamMode, 0.78f);
		int outline = resolveOutlineColor(st, hitcamMode);
		boolean hi = st.highlightedByHit() || st.tier() != DamageVisualTier.INTACT;

		// Local coordinates relative to seated pelvis center: +Y up, -Z forward, +X right.
		float baseY = -0.10f * unit;
		float torsoH = 0.42f * unit;
		float torsoW = 0.34f * unit;
		float torsoD = 0.20f * unit;
		float headS = 0.27f * unit;

		// Torso (slightly reclined for driver)
		Quaternionf torsoRot = new Quaternionf(boneRot).rotateX(torsoPitch);
		addLocalBox(out, id, role, center, boneRot, 0.0f, baseY + torsoH * 0.50f, 0.08f * unit,
			torsoRot, torsoW, torsoH, torsoD, suitCol, outline, true, hi);

		// Head cube + dark tanker helmet dome + visor bar + headset earcups seated cleanly on top of the tilted torso neck
		float torsoTopY = baseY + torsoH * 0.50f * (1.0f + (float) Math.cos(torsoPitch));
		float torsoTopZ = 0.08f * unit + torsoH * 0.50f * (float) Math.sin(torsoPitch);
		float headY = torsoTopY + headS * 0.54f;
		float headZ = torsoTopZ;
		addLocalBox(out, id, role, center, boneRot, 0.0f, headY, headZ,
			boneRot, headS, headS, headS, headCol, outline, true, hi);
		// Padded tanker helmet cap (top + rear ribbed shell)
		addLocalBox(out, id, role, center, boneRot, 0.0f, headY + headS * 0.24f, headZ + 0.01f * unit,
			boneRot, headS * 1.12f, headS * 0.62f, headS * 1.12f, helmCol, outline, true, hi);
		// Headset earcups left/right
		addLocalBox(out, id, role, center, boneRot, -headS * 0.56f, headY - 0.01f * unit, headZ,
			boneRot, 0.05f * unit, 0.12f * unit, 0.12f * unit, helmCol, 0, true, hi);
		addLocalBox(out, id, role, center, boneRot, headS * 0.56f, headY - 0.01f * unit, headZ,
			boneRot, 0.05f * unit, 0.12f * unit, 0.12f * unit, helmCol, 0, true, hi);

		// Left & Right blocky arms reaching forward toward controls / optics / breech
		float armW = 0.115f * unit;
		float armLen = 0.36f * unit;
		float armX = torsoW * 0.5f + armW * 0.45f;
		float armPitch = switch (role) {
			case DRIVER -> -1.08f;     // hands forward on steering T-bar
			case GUNNER -> -1.18f;     // hands on gunner control handles
			case LOADER -> -0.82f;     // angled ready to load shell
			default -> -0.92f;
		};
		Quaternionf armRotL = new Quaternionf(boneRot).rotateX(armPitch).rotateZ(0.08f);
		Quaternionf armRotR = new Quaternionf(boneRot).rotateX(armPitch).rotateZ(-0.08f);
		float shY = baseY + torsoH * 0.78f;
		float shZ = 0.06f * unit;
		addLocalBox(out, id, role, center, boneRot, -armX, shY - 0.06f * unit, shZ - 0.14f * unit,
			armRotL, armW, armLen, armW, suitCol, outline, true, hi);
		addLocalBox(out, id, role, center, boneRot, armX, shY - 0.06f * unit, shZ - 0.14f * unit,
			armRotR, armW, armLen, armW, suitCol, outline, true, hi);

		// Seated thighs extending horizontally forward (-Z)
		float legW = 0.135f * unit;
		float thighLen = 0.36f * unit;
		float hipX = 0.095f * unit;
		float thighY = baseY + 0.03f * unit;
		float thighZ = -0.10f * unit;
		addLocalBox(out, id, role, center, boneRot, -hipX, thighY, thighZ,
			boneRot, legW, legW * 0.96f, thighLen, suitCol, outline, true, hi);
		addLocalBox(out, id, role, center, boneRot, hipX, thighY, thighZ,
			boneRot, legW, legW * 0.96f, thighLen, suitCol, outline, true, hi);

		// Vertical shins + blocky boots at the knee (-Z)
		float shinH = 0.32f * unit;
		float kneeZ = thighZ - thighLen * 0.46f;
		float shinY = thighY - shinH * 0.46f;
		float shinPitch = driverRecline ? -0.36f : 0.05f;
		Quaternionf shinRot = new Quaternionf(boneRot).rotateX(shinPitch);
		addLocalBox(out, id, role, center, boneRot, -hipX, shinY, kneeZ,
			shinRot, legW * 0.94f, shinH, legW * 0.94f, suitCol, outline, true, hi);
		addLocalBox(out, id, role, center, boneRot, hipX, shinY, kneeZ,
			shinRot, legW * 0.94f, shinH, legW * 0.94f, suitCol, outline, true, hi);

		// Blocky boots
		float bootY = shinY - shinH * 0.48f;
		float bootZ = kneeZ - (driverRecline ? 0.10f * unit : 0.04f * unit);
		addLocalBox(out, id, role, center, boneRot, -hipX, bootY, bootZ,
			boneRot, legW * 1.02f, 0.10f * unit, 0.20f * unit, bootCol, 0, true, hi);
		addLocalBox(out, id, role, center, boneRot, hipX, bootY, bootZ,
			boneRot, legW * 1.02f, 0.10f * unit, 0.20f * unit, bootCol, 0, true, hi);
	}

	/**
	 * Builds War Thunder-style packed rows of individual 3D tank shells (casing + warhead nose)
	 * inside the ammo rack bounds, visually emptying as {@code fillRatio} decreases.
	 */
	private static void buildAmmoRackShells(
		List<InternalBox> out,
		String id,
		Vector3f center,
		Quaternionf boneRot,
		float sx, float sy, float sz,
		float fillRatio,
		ModuleVisualState st,
		boolean hitcamMode
	) {
		int caseCol = resolvePartColor(COL_INTACT_AMMO_CASE, st, hitcamMode, 1.0f);
		int tipCol = resolvePartColor(COL_INTACT_AMMO_TIP, st, hitcamMode, 1.15f);
		int frameCol = resolvePartColor(COL_INTACT_DARK, st, hitcamMode, 0.75f);
		int outline = resolveOutlineColor(st, hitcamMode);
		boolean hi = st.highlightedByHit() || st.tier() != DamageVisualTier.INTACT;

		// Thin horizontal rack divider shelf
		addLocalBox(out, id, ModuleKind.AMMO_RACK, center, boneRot, 0.0f, -sy * 0.46f, 0.0f,
			boneRot, sx * 0.98f, Math.min(0.05f, sy * 0.12f), sz * 0.96f, frameCol, 0, false, hi);

		boolean wideRack = sx >= sz * 0.9f;
		int cols = wideRack ? Math.clamp(Math.round(sx / 0.26f), 2, 7) : Math.clamp(Math.round(sx / 0.20f), 2, 3);
		int rows = Math.clamp(Math.round(sy / 0.22f), 2, 3);
		int totalSlots = cols * rows;
		int activeShells = fillRatio <= 0.001f ? 0 : Math.clamp(Math.round(totalSlots * fillRatio), 1, totalSlots);

		float cellX = (sx * 0.88f) / cols;
		float cellY = (sy * 0.82f) / rows;
		float shellDia = Math.clamp(Math.min(cellX, cellY) * 0.66f, 0.07f, 0.145f);
		float shellLen = Math.clamp(sz * 0.88f, 0.35f, 1.15f);
		float bodyLen = shellLen * 0.72f;
		float tipLen = shellLen * 0.24f;

		int idx = 0;
		for (int r = 0; r < rows; r++) {
			float ly = -sy * 0.36f + (r + 0.5f) * cellY;
			for (int c = 0; c < cols; c++) {
				if (idx++ >= activeShells) {
					continue;
				}
				float lx = -sx * 0.44f + (c + 0.5f) * cellX;
				// Propellant casing body
				addLocalBox(out, id, ModuleKind.AMMO_RACK, center, boneRot, lx, ly, shellLen * 0.10f,
					boneRot, shellDia, shellDia, bodyLen, caseCol, outline, false, hi);
				// Tapered metallic projectile warhead pointing toward breech (-Z)
				addLocalBox(out, id, ModuleKind.AMMO_RACK, center, boneRot, lx, ly, -bodyLen * 0.5f - tipLen * 0.35f,
					boneRot, shellDia * 0.72f, shellDia * 0.72f, tipLen, tipCol, 0, false, hi);
			}
		}
	}

	private static void buildEngineAssembly(
		List<InternalBox> out,
		String id,
		Vector3f center,
		Quaternionf boneRot,
		float sx, float sy, float sz,
		ModuleVisualState st,
		boolean hitcamMode
	) {
		int blockCol = resolvePartColor(COL_INTACT_MODULE, st, hitcamMode, 1.0f);
		int accCol = resolvePartColor(COL_INTACT_ACCENT, st, hitcamMode, 1.12f);
		int darkCol = resolvePartColor(COL_INTACT_DARK, st, hitcamMode, 0.82f);
		int outline = resolveOutlineColor(st, hitcamMode);
		boolean hi = st.highlightedByHit() || st.tier() != DamageVisualTier.INTACT;

		// Core turbine/V12 engine block
		addLocalBox(out, id, ModuleKind.ENGINE, center, boneRot, 0.0f, -sy * 0.08f, 0.0f,
			boneRot, sx * 0.62f, sy * 0.72f, sz * 0.84f, blockCol, outline, false, hi);
		// Left & right radiator / air-intake plenum banks
		addLocalBox(out, id, ModuleKind.ENGINE, center, boneRot, -sx * 0.36f, 0.04f * sy, -sz * 0.05f,
			boneRot, sx * 0.24f, sy * 0.62f, sz * 0.72f, darkCol, outline, false, hi);
		addLocalBox(out, id, ModuleKind.ENGINE, center, boneRot, sx * 0.36f, 0.04f * sy, -sz * 0.05f,
			boneRot, sx * 0.24f, sy * 0.62f, sz * 0.72f, darkCol, outline, false, hi);
		// Top twin cooling fan drums / manifold covers
		addLocalBox(out, id, ModuleKind.ENGINE, center, boneRot, -sx * 0.16f, sy * 0.34f, -sz * 0.16f,
			boneRot, sx * 0.26f, sy * 0.22f, sz * 0.26f, accCol, 0, false, hi);
		addLocalBox(out, id, ModuleKind.ENGINE, center, boneRot, sx * 0.16f, sy * 0.34f, -sz * 0.16f,
			boneRot, sx * 0.26f, sy * 0.22f, sz * 0.26f, accCol, 0, false, hi);
		// Rear exhaust turbine duct
		addLocalBox(out, id, ModuleKind.ENGINE, center, boneRot, 0.0f, sy * 0.12f, sz * 0.42f,
			boneRot, sx * 0.42f, sy * 0.42f, sz * 0.20f, accCol, 0, false, hi);
	}

	private static void buildTransmissionAssembly(
		List<InternalBox> out,
		String id,
		Vector3f center,
		Quaternionf boneRot,
		float sx, float sy, float sz,
		ModuleVisualState st,
		boolean hitcamMode
	) {
		int col = resolvePartColor(COL_INTACT_MODULE, st, hitcamMode, 0.96f);
		int acc = resolvePartColor(COL_INTACT_ACCENT, st, hitcamMode, 1.12f);
		int outline = resolveOutlineColor(st, hitcamMode);
		boolean hi = st.highlightedByHit() || st.tier() != DamageVisualTier.INTACT;

		// Central cross-drive gearbox casing
		addLocalBox(out, id, ModuleKind.TRANSMISSION, center, boneRot, 0.0f, 0.0f, 0.0f,
			boneRot, sx * 0.56f, sy * 0.78f, sz * 0.90f, col, outline, false, hi);
		// Full-width drive axle shaft
		addLocalBox(out, id, ModuleKind.TRANSMISSION, center, boneRot, 0.0f, 0.0f, 0.0f,
			boneRot, sx * 1.10f, sy * 0.34f, sz * 0.46f, acc, 0, false, hi);
		// Left & right final drive sprocket drums
		addLocalBox(out, id, ModuleKind.TRANSMISSION, center, boneRot, -sx * 0.52f, 0.0f, 0.0f,
			boneRot, sx * 0.18f, sy * 0.74f, sz * 0.74f, col, outline, false, hi);
		addLocalBox(out, id, ModuleKind.TRANSMISSION, center, boneRot, sx * 0.52f, 0.0f, 0.0f,
			boneRot, sx * 0.18f, sy * 0.74f, sz * 0.74f, col, outline, false, hi);
	}

	private static void buildBreechAssembly(
		List<InternalBox> out,
		String id,
		Vector3f center,
		Quaternionf boneRot,
		float sx, float sy, float sz,
		ModuleVisualState st,
		boolean hitcamMode
	) {
		int col = resolvePartColor(COL_INTACT_ACCENT, st, hitcamMode, 1.05f);
		int dark = resolvePartColor(COL_INTACT_DARK, st, hitcamMode, 0.85f);
		int outline = resolveOutlineColor(st, hitcamMode);
		boolean hi = st.highlightedByHit() || st.tier() != DamageVisualTier.INTACT;

		// Heavy armored breech block
		addLocalBox(out, id, ModuleKind.BREECH, center, boneRot, 0.0f, 0.0f, sz * 0.16f,
			boneRot, sx * 0.94f, sy * 0.90f, sz * 0.56f, col, outline, false, hi);
		// Gun tube cradle extending forward into mantlet
		addLocalBox(out, id, ModuleKind.BREECH, center, boneRot, 0.0f, 0.0f, -sz * 0.36f,
			boneRot, sx * 0.54f, sy * 0.54f, sz * 0.72f, col, outline, false, hi);
		// Twin hydraulic recoil recuperator cylinders (top-left & bottom-right)
		addLocalBox(out, id, ModuleKind.BREECH, center, boneRot, -sx * 0.32f, sy * 0.34f, -sz * 0.18f,
			boneRot, sx * 0.24f, sy * 0.24f, sz * 0.84f, dark, 0, false, hi);
		addLocalBox(out, id, ModuleKind.BREECH, center, boneRot, sx * 0.32f, -sy * 0.34f, -sz * 0.18f,
			boneRot, sx * 0.24f, sy * 0.24f, sz * 0.84f, dark, 0, false, hi);
	}

	private static void buildTurretRing(
		List<InternalBox> out,
		String id,
		Vector3f center,
		Quaternionf boneRot,
		float sx, float sy, float sz,
		ModuleVisualState st,
		boolean hitcamMode
	) {
		int col = resolvePartColor(COL_INTACT_ACCENT, st, hitcamMode, 0.95f);
		int outline = resolveOutlineColor(st, hitcamMode);
		boolean hi = st.highlightedByHit() || st.tier() != DamageVisualTier.INTACT;

		float rx = sx * 0.48f;
		float rz = sz * 0.48f;
		float ringH = Math.clamp(sy, 0.08f, 0.16f);
		float ringThick = Math.clamp(Math.min(rx, rz) * 0.16f, 0.07f, 0.14f);
		int segs = 12;
		float segLen = (float) (2.0 * Math.PI * Math.max(rx, rz) / segs) * 1.04f;
		for (int i = 0; i < segs; i++) {
			float ang = (float) ((2.0 * Math.PI * i) / segs);
			float lx = (float) Math.cos(ang) * rx;
			float lz = (float) Math.sin(ang) * rz;
			Quaternionf segRot = new Quaternionf(boneRot).rotateY(-ang);
			addLocalBox(out, id, ModuleKind.TURRET_RING, center, boneRot, lx, 0.0f, lz,
				segRot, ringThick, ringH, segLen, col, outline, false, hi);
		}
	}

	private static void buildTurretDrive(
		List<InternalBox> out,
		String id,
		Vector3f center,
		Quaternionf boneRot,
		float sx, float sy, float sz,
		ModuleVisualState st,
		boolean hitcamMode
	) {
		int col = resolvePartColor(COL_INTACT_ACCENT, st, hitcamMode, 1.0f);
		int outline = resolveOutlineColor(st, hitcamMode);
		boolean hi = st.highlightedByHit() || st.tier() != DamageVisualTier.INTACT;

		addLocalBox(out, id, ModuleKind.TURRET_DRIVE, center, boneRot, 0.0f, 0.0f, 0.0f,
			boneRot, sx * 0.85f, sy * 0.82f, sz * 0.85f, col, outline, false, hi);
		addLocalBox(out, id, ModuleKind.TURRET_DRIVE, center, boneRot, 0.0f, sy * 0.34f, 0.0f,
			boneRot, sx * 0.44f, sy * 0.44f, sz * 0.44f, col, 0, false, hi);
	}

	private static void buildFuelTank(
		List<InternalBox> out,
		String id,
		Vector3f center,
		Quaternionf boneRot,
		float sx, float sy, float sz,
		ModuleVisualState st,
		boolean hitcamMode
	) {
		int col = resolvePartColor(COL_INTACT_DARK, st, hitcamMode, 1.02f);
		int acc = resolvePartColor(COL_INTACT_MODULE, st, hitcamMode, 1.08f);
		int outline = resolveOutlineColor(st, hitcamMode);
		boolean hi = st.highlightedByHit() || st.tier() != DamageVisualTier.INTACT;

		addLocalBox(out, id, ModuleKind.FUEL_TANK, center, boneRot, 0.0f, 0.0f, 0.0f,
			boneRot, sx * 0.92f, sy * 0.88f, sz * 0.94f, col, outline, false, hi);
		// Ribbed strengthening bands
		addLocalBox(out, id, ModuleKind.FUEL_TANK, center, boneRot, 0.0f, 0.0f, -sz * 0.24f,
			boneRot, sx * 0.98f, sy * 0.92f, Math.min(0.08f, sz * 0.12f), acc, 0, false, hi);
		addLocalBox(out, id, ModuleKind.FUEL_TANK, center, boneRot, 0.0f, 0.0f, sz * 0.24f,
			boneRot, sx * 0.98f, sy * 0.92f, Math.min(0.08f, sz * 0.12f), acc, 0, false, hi);
	}

	private static void buildCannonBarrel(
		List<InternalBox> out,
		String id,
		Vector3f center,
		Quaternionf boneRot,
		float sx, float sy, float sz,
		ModuleVisualState st,
		boolean hitcamMode
	) {
		int col = resolvePartColor(COL_INTACT_ACCENT, st, hitcamMode, 1.05f);
		int outline = resolveOutlineColor(st, hitcamMode);
		boolean hi = st.highlightedByHit() || st.tier() != DamageVisualTier.INTACT;
		addLocalBox(out, id, ModuleKind.CANNON_BARREL, center, boneRot, 0.0f, 0.0f, 0.0f,
			boneRot, Math.min(sx, 0.24f), Math.min(sy, 0.24f), sz * 0.96f, col, outline, false, hi);
	}

	private static void buildOpticsAssembly(
		List<InternalBox> out,
		String id,
		Vector3f center,
		Quaternionf boneRot,
		float sx, float sy, float sz,
		ModuleVisualState st,
		boolean hitcamMode
	) {
		int col = resolvePartColor(0xFF6CC8E0, st, hitcamMode, 1.05f);
		int outline = resolveOutlineColor(st, hitcamMode);
		boolean hi = st.highlightedByHit() || st.tier() != DamageVisualTier.INTACT;
		addLocalBox(out, id, ModuleKind.OPTICS, center, boneRot, 0.0f, 0.0f, 0.0f,
			boneRot, sx * 0.88f, sy * 0.88f, sz * 0.88f, col, outline, false, hi);
	}

	private static void addLocalBox(
		List<InternalBox> out,
		String id,
		ModuleKind kind,
		Vector3f moduleOrigin,
		Quaternionf moduleRot,
		float lx, float ly, float lz,
		Quaternionf worldRot,
		float sx, float sy, float sz,
		int baseArgb,
		int outlineArgb,
		boolean isCrew,
		boolean highlighted
	) {
		Vector3f off = moduleRot.transform(new Vector3f(lx, ly, lz));
		out.add(new InternalBox(
			id, kind,
			moduleOrigin.x + off.x, moduleOrigin.y + off.y, moduleOrigin.z + off.z,
			worldRot,
			sx, sy, sz,
			baseArgb, outlineArgb,
			isCrew, highlighted
		));
	}

	static float resolveAmmoFillRatio(VehicleSpec spec, ModuleDef mod, int bustleAmmoCount, int hullAmmoCount) {
		if (bustleAmmoCount < 0 && hullAmmoCount < 0) {
			return 1.0f;
		}
		int groupCap = 0;
		if (spec != null) {
			for (ModuleDef m : spec.modules()) {
				if (m.kind() == ModuleKind.AMMO_RACK && m.blowoutPanel() == mod.blowoutPanel()) {
					groupCap += Math.max(0, m.ammoCapacity());
				}
			}
		}
		int cap = Math.max(1, groupCap > 0 ? groupCap : mod.ammoCapacity());
		int count = mod.blowoutPanel() ? Math.max(0, bustleAmmoCount) : Math.max(0, hullAmmoCount);
		return Math.clamp((float) count / (float) cap, 0.0f, 1.0f);
	}

	private static int resolvePartColor(int intactArgb, ModuleVisualState st, boolean hitcamMode, float toneMult) {
		int base = switch (st.tier()) {
			case INTACT -> intactArgb;
			case LIGHT -> COL_LIGHT;
			case HEAVY -> COL_HEAVY;
			case DESTROYED -> hitcamMode ? COL_DESTROYED_HITCAM : COL_DESTROYED_CORE;
		};
		if (st.highlightedByHit() && st.revealAlpha() > 0.01f && st.revealAlpha() < 0.99f && st.tier() != DamageVisualTier.INTACT) {
			base = lerpArgb(intactArgb, base, st.revealAlpha());
		}
		return scaleRgb(base, toneMult);
	}

	private static int resolveOutlineColor(ModuleVisualState st, boolean hitcamMode) {
		if (st.tier() == DamageVisualTier.INTACT) {
			return 0;
		}
		if (hitcamMode && !st.highlightedByHit()) {
			return 0;
		}
		if (st.highlightedByHit() && st.revealAlpha() <= 0.05f) {
			return 0;
		}
		return switch (st.tier()) {
			case INTACT -> 0;
			case LIGHT -> COL_LIGHT_OUTLINE;
			case HEAVY -> COL_HEAVY_OUTLINE;
			case DESTROYED -> COL_DESTROYED_OUTLINE;
		};
	}

	/**
	 * Extracts the proper hull-local rotation quaternion from a conformal {@code diag(-1/u, 1/u, 1/u) * M_geo} bone matrix.
	 */
	static Quaternionf extractBoneHullRotation(Matrix4f boneMat) {
		Vector3f fwd = boneMat.transformDirection(new Vector3f(0.0f, 0.0f, -1.0f));
		Vector3f up = boneMat.transformDirection(new Vector3f(0.0f, 1.0f, 0.0f));
		if (fwd.lengthSquared() < 1e-8f || up.lengthSquared() < 1e-8f) {
			return new Quaternionf();
		}
		fwd.normalize();
		up.normalize();
		Vector3f right = fwd.cross(up, new Vector3f());
		if (right.lengthSquared() < 1e-8f) {
			return new Quaternionf();
		}
		right.normalize();
		up = right.cross(fwd, new Vector3f()).normalize();
		// Basis columns: +X = right, +Y = up, +Z = -fwd
		org.joml.Matrix3f basis = new org.joml.Matrix3f(
			right.x, right.y, right.z,
			up.x, up.y, up.z,
			-fwd.x, -fwd.y, -fwd.z
		);
		return new Quaternionf().setFromNormalized(basis).normalize();
	}

	/**
	 * Applies crisp 3-point studio lighting (key + fill + rim) to a solid internal module or crewman face.
	 */
	public static int computeStudioShade(int baseArgb, Vector3f viewNormal) {
		float nx = viewNormal.x, ny = viewNormal.y, nz = viewNormal.z;
		float key = Math.max(0.0f, nx * KEY_LIGHT.x + ny * KEY_LIGHT.y + nz * KEY_LIGHT.z);
		float fill = Math.max(0.0f, nx * FILL_LIGHT.x + ny * FILL_LIGHT.y + nz * FILL_LIGHT.z);
		float rim = Math.max(0.0f, nx * RIM_LIGHT.x + ny * RIM_LIGHT.y + nz * RIM_LIGHT.z);
		float intensity = Math.clamp(0.40f + key * 0.62f + fill * 0.24f + rim * 0.18f, 0.34f, 1.24f);
		return scaleRgb(baseArgb, intensity);
	}

	/**
	 * Computes War Thunder translucent X-Ray Fresnel armor shading from view-space normal:
	 * front-facing plates stay clean &amp; transparent so internal modules pop, while grazing silhouette edges
	 * brighten and thicken cleanly to trace the real {@link GeoModel} contour.
	 */
	public static int computeFresnelShellColor(
		int baseRgb,
		float centerAlpha,
		float edgeAlpha,
		Vector3f viewNormal,
		float masterAlpha
	) {
		float ndotv = Math.clamp(Math.abs(viewNormal.z), 0.0f, 1.0f);
		float fresnel = (1.0f - ndotv) * (1.0f - ndotv);
		float alpha = (centerAlpha + (edgeAlpha - centerAlpha) * fresnel) * Math.clamp(masterAlpha, 0.0f, 1.0f);
		float key = Math.max(0.0f, viewNormal.x * KEY_LIGHT.x + viewNormal.y * KEY_LIGHT.y + viewNormal.z * KEY_LIGHT.z);
		float shade = Math.clamp(0.62f + key * 0.34f + fresnel * 0.42f, 0.55f, 1.32f);
		int a = Math.clamp(Math.round(alpha * 255.0f), 0, 255);
		int r = Math.clamp(Math.round(((baseRgb >>> 16) & 0xFF) * shade), 0, 255);
		int g = Math.clamp(Math.round(((baseRgb >>> 8) & 0xFF) * shade), 0, 255);
		int b = Math.clamp(Math.round((baseRgb & 0xFF) * shade), 0, 255);
		return (a << 24) | (r << 16) | (g << 8) | b;
	}

	private static int scaleRgb(int argb, float mult) {
		int a = argb & 0xFF000000;
		int r = Math.clamp(Math.round(((argb >>> 16) & 0xFF) * mult), 0, 255);
		int g = Math.clamp(Math.round(((argb >>> 8) & 0xFF) * mult), 0, 255);
		int b = Math.clamp(Math.round((argb & 0xFF) * mult), 0, 255);
		return a | (r << 16) | (g << 8) | b;
	}

	private static int lerpArgb(int a, int b, float t) {
		float ct = Math.clamp(t, 0.0f, 1.0f);
		int aa = (a >>> 24) & 0xFF, ar = (a >>> 16) & 0xFF, ag = (a >>> 8) & 0xFF, ab = a & 0xFF;
		int ba = (b >>> 24) & 0xFF, br = (b >>> 16) & 0xFF, bg = (b >>> 8) & 0xFF, bb = b & 0xFF;
		return (Math.round(aa + (ba - aa) * ct) << 24)
			| (Math.round(ar + (br - ar) * ct) << 16)
			| (Math.round(ag + (bg - ag) * ct) << 8)
			| Math.round(ab + (bb - ab) * ct);
	}
}
