package com.sector0.client.audio;

import com.sector0.client.state.DetachedTurretSim.SolidBlockQuery;
import net.minecraft.resources.Identifier;

/**
 * Lightweight 12-ray voxel acoustics probe for real-time OpenAL EFX indoor reverb,
 * material-dependent reflectivity, and distance high-frequency air absorption.
 */
public final class RoomAcousticsSolver {
	public static final double MAX_RAY_DIST_M = 20.0;
	public static final double RAY_STEP_M = 0.5;
	public static final float INDOOR_REVERB_MIN_ENCLOSURE = 0.24f;
	public static final float OWN_SHOT_HELMET_LOWPASS_FLOOR = 0.84f;

	/** Query returning acoustic reflectivity in {@code [0.15, 0.95]} for a solid voxel at (x, y, z). */
	@FunctionalInterface
	public interface SurfaceReflectivityQuery {
		float reflectivityAt(int x, int y, int z);
	}

	/**
	 * Acoustic parameters estimated at a listener position.
	 */
	public record RoomAcoustics(
		float enclosure01,
		float roomSizeM,
		float reflectivity01,
		float decayTimeS,
		float reflectionsGain,
		float lateReverbGain,
		float decayHfRatio
	) {
		public static final RoomAcoustics OPEN_AIR = new RoomAcoustics(
			0.0f, (float) MAX_RAY_DIST_M, 0.25f, 0.35f, 0.0f, 0.0f, 0.65f
		);

		public RoomAcoustics lerp(RoomAcoustics target, float alpha) {
			if (target == null) {
				return this;
			}
			float t = Float.isFinite(alpha) ? Math.clamp(alpha, 0.0f, 1.0f) : 0.0f;
			return new RoomAcoustics(
				enclosure01 + (target.enclosure01 - enclosure01) * t,
				roomSizeM + (target.roomSizeM - roomSizeM) * t,
				reflectivity01 + (target.reflectivity01 - reflectivity01) * t,
				decayTimeS + (target.decayTimeS - decayTimeS) * t,
				reflectionsGain + (target.reflectionsGain - reflectionsGain) * t,
				lateReverbGain + (target.lateReverbGain - lateReverbGain) * t,
				decayHfRatio + (target.decayHfRatio - decayHfRatio) * t
			);
		}
	}

	private static final double INV_SQRT2 = 0.7071067811865475;
	// 8 horizontal wall rays + 4 ceiling rays (straight up + 3 tilted 30 deg upward)
	private static final double[][] PROBE_DIRS = {
		// Horizontal wall rays [0..7]
		{1.0, 0.0, 0.0},
		{-1.0, 0.0, 0.0},
		{0.0, 0.0, 1.0},
		{0.0, 0.0, -1.0},
		{INV_SQRT2, 0.0, INV_SQRT2},
		{-INV_SQRT2, 0.0, INV_SQRT2},
		{INV_SQRT2, 0.0, -INV_SQRT2},
		{-INV_SQRT2, 0.0, -INV_SQRT2},
		// Ceiling rays [8..11]
		{0.0, 1.0, 0.0},
		{0.5, 0.8660254, 0.0},
		{-0.5, 0.8660254, 0.0},
		{0.0, 0.8660254, 0.5}
	};
	private static final int HORIZONTAL_RAY_COUNT = 8;
	private static final int CEILING_RAY_COUNT = 4;

	private RoomAcousticsSolver() {
	}

	/**
	 * Casts 12 short voxel rays (8 horizontal + 4 ceiling) to estimate indoor enclosure,
	 * effective room radius, wall reflectivity, and EAX reverb parameters.
	 */
	public static RoomAcoustics probeRoom(
		double originX,
		double originY,
		double originZ,
		SolidBlockQuery solidQuery,
		SurfaceReflectivityQuery reflectivityQuery
	) {
		if (solidQuery == null
			|| !Double.isFinite(originX) || !Double.isFinite(originY) || !Double.isFinite(originZ)) {
			return RoomAcoustics.OPEN_AIR;
		}
		int wallHits = 0;
		int ceilingHits = 0;
		double distSum = 0.0;
		double reflSum = 0.0;
		int totalHits = 0;

		for (int r = 0; r < PROBE_DIRS.length; r++) {
			double dx = PROBE_DIRS[r][0];
			double dy = PROBE_DIRS[r][1];
			double dz = PROBE_DIRS[r][2];
			int lastBx = Integer.MIN_VALUE;
			int lastBy = Integer.MIN_VALUE;
			int lastBz = Integer.MIN_VALUE;
			boolean hit = false;
			for (double d = 0.6; d <= MAX_RAY_DIST_M; d += RAY_STEP_M) {
				int bx = (int) Math.floor(originX + dx * d);
				int by = (int) Math.floor(originY + dy * d);
				int bz = (int) Math.floor(originZ + dz * d);
				if (bx == lastBx && by == lastBy && bz == lastBz) {
					continue;
				}
				lastBx = bx;
				lastBy = by;
				lastBz = bz;
				if (solidQuery.isSolid(bx, by, bz)) {
					hit = true;
					distSum += d;
					float refl = reflectivityQuery != null ? reflectivityQuery.reflectivityAt(bx, by, bz) : 0.72f;
					reflSum += Float.isFinite(refl) ? Math.clamp(refl, 0.15f, 0.95f) : 0.72f;
					totalHits++;
					break;
				}
			}
			if (hit) {
				if (r < HORIZONTAL_RAY_COUNT) {
					wallHits++;
				} else {
					ceilingHits++;
				}
			}
		}

		float wallFrac = wallHits / (float) HORIZONTAL_RAY_COUNT;
		float ceilingFrac = ceilingHits / (float) CEILING_RAY_COUNT;
		// Standing outdoors next to a single wall (ceilingFrac == 0) stays well below indoor reverb threshold.
		float enclosure01 = Math.clamp(ceilingFrac * 0.58f + wallFrac * 0.42f, 0.0f, 1.0f);
		if (ceilingHits == 0 && wallHits <= 3) {
			enclosure01 *= 0.45f;
		}
		if (totalHits == 0 || enclosure01 < 0.05f) {
			return RoomAcoustics.OPEN_AIR;
		}

		float roomSizeM = Math.clamp((float) (distSum / totalHits), 1.4f, (float) MAX_RAY_DIST_M);
		float reflectivity01 = Math.clamp((float) (reflSum / totalHits), 0.18f, 0.94f);
		float sizeNorm = Math.clamp((roomSizeM - 1.4f) / 16.5f, 0.0f, 1.0f);
		float decayTimeS = Math.clamp(0.35f + sizeNorm * 1.42f + reflectivity01 * 0.62f, 0.35f, 2.40f);
		float reflectionsGain = Math.clamp((0.28f + reflectivity01 * 0.96f) * enclosure01, 0.0f, 1.35f);
		float lateReverbGain = Math.clamp((0.36f + reflectivity01 * 0.92f) * enclosure01, 0.0f, 1.40f);
		float decayHfRatio = Math.clamp(0.34f + reflectivity01 * 0.54f, 0.30f, 0.92f);

		return new RoomAcoustics(
			enclosure01,
			roomSizeM,
			reflectivity01,
			decayTimeS,
			reflectionsGain,
			lateReverbGain,
			decayHfRatio
		);
	}

	/** Fast 4-ray ceiling probe at a remote sound source to detect indoor shots heard from outside. */
	public static float probeQuickEnclosure01(
		double originX,
		double originY,
		double originZ,
		SolidBlockQuery solidQuery
	) {
		if (solidQuery == null
			|| !Double.isFinite(originX) || !Double.isFinite(originY) || !Double.isFinite(originZ)) {
			return 0.0f;
		}
		int hits = 0;
		for (int r = HORIZONTAL_RAY_COUNT; r < PROBE_DIRS.length; r++) {
			double dx = PROBE_DIRS[r][0];
			double dy = PROBE_DIRS[r][1];
			double dz = PROBE_DIRS[r][2];
			for (double d = 0.8; d <= 12.0; d += 0.75) {
				int bx = (int) Math.floor(originX + dx * d);
				int by = (int) Math.floor(originY + dy * d);
				int bz = (int) Math.floor(originZ + dz * d);
				if (solidQuery.isSolid(bx, by, bz)) {
					hits++;
					break;
				}
			}
		}
		return hits / (float) CEILING_RAY_COUNT;
	}

	/** Classifies a Minecraft block description ID into surface acoustic reflectivity {@code [0.22..0.90]}. */
	public static float classifyBlockReflectivity(String blockDescriptionId) {
		if (blockDescriptionId == null || blockDescriptionId.isEmpty()) {
			return 0.65f;
		}
		if (blockDescriptionId.contains("iron") || blockDescriptionId.contains("copper")
			|| blockDescriptionId.contains("metal") || blockDescriptionId.contains("anvil")
			|| blockDescriptionId.contains("netherite") || blockDescriptionId.contains("gold")
			|| blockDescriptionId.contains("glass")) {
			return 0.90f;
		}
		if (blockDescriptionId.contains("stone") || blockDescriptionId.contains("concrete")
			|| blockDescriptionId.contains("brick") || blockDescriptionId.contains("cobble")
			|| blockDescriptionId.contains("slate") || blockDescriptionId.contains("andesite")
			|| blockDescriptionId.contains("granite") || blockDescriptionId.contains("diorite")
			|| blockDescriptionId.contains("terracotta") || blockDescriptionId.contains("obsidian")
			|| blockDescriptionId.contains("basalt") || blockDescriptionId.contains("quartz")
			|| blockDescriptionId.contains("tuff") || blockDescriptionId.contains("bedrock")) {
			return 0.86f;
		}
		if (blockDescriptionId.contains("wood") || blockDescriptionId.contains("plank")
			|| blockDescriptionId.contains("log") || blockDescriptionId.contains("bamboo")
			|| blockDescriptionId.contains("barrel") || blockDescriptionId.contains("chest")
			|| blockDescriptionId.contains("bookshelf")) {
			return 0.56f;
		}
		if (blockDescriptionId.contains("wool") || blockDescriptionId.contains("carpet")
			|| blockDescriptionId.contains("hay") || blockDescriptionId.contains("leaves")
			|| blockDescriptionId.contains("moss") || blockDescriptionId.contains("snow")) {
			return 0.24f;
		}
		if (blockDescriptionId.contains("dirt") || blockDescriptionId.contains("grass")
			|| blockDescriptionId.contains("sand") || blockDescriptionId.contains("mud")
			|| blockDescriptionId.contains("clay") || blockDescriptionId.contains("gravel")) {
			return 0.34f;
		}
		return 0.65f;
	}

	/** Returns true for combat/tactical sounds that should feed the real-time OpenAL EFX room reverb bus. */
	public static boolean shouldApplyIndoorReverb(Identifier id) {
		if (id == null || !"sector0".equals(id.getNamespace())) {
			return false;
		}
		String path = id.getPath();
		if (path.startsWith("weapon.")) {
			return !path.startsWith("weapon.shot_tail_")
				&& !path.startsWith("weapon.nvg_")
				&& !path.equals("weapon.tactical_switch");
		}
		if (path.startsWith("grenade.")
			|| path.startsWith("ballistics.")
			|| path.startsWith("artillery.")
			|| path.startsWith("mlrs.")) {
			return true;
		}
		if (path.startsWith("abrams.")) {
			return path.contains("cannon") || path.contains("impact") || path.contains("mg_")
				|| path.contains("era_") || path.contains("cookoff") || path.contains("hatch")
				|| path.contains("reload");
		}
		return path.equals("uav.shahed_explosion")
			|| path.equals("uav.rato_launch")
			|| path.startsWith("player.melee.")
			|| path.equals("player.land_heavy")
			|| path.equals("player.prone_drop")
			|| path.startsWith("gear.ricochet_");
	}

	/**
	 * Returns true for the shooter's own un-occluded primary rifle transient so helmet muffling
	 * keeps a crisp HF floor ({@link #OWN_SHOT_HELMET_LOWPASS_FLOOR}) instead of dulling own shots.
	 */
	public static boolean isOwnCloseRifleShot(Identifier id, boolean relative) {
		if (!relative || id == null || !"sector0".equals(id.getNamespace())) {
			return false;
		}
		String path = id.getPath();
		return path.equals("weapon.ak12_shot_1p")
			|| path.equals("weapon.m4a1_shot_1p")
			|| path.equals("weapon.ak12_shot_suppressed_1p")
			|| path.equals("weapon.m4a1_shot_suppressed_1p")
			|| path.equals("weapon.ak12_shot_near")
			|| path.equals("weapon.m4a1_shot_near")
			|| path.equals("weapon.ak12_shot_suppressed")
			|| path.equals("weapon.m4a1_shot_suppressed")
			|| path.equals("weapon.bolt_clack");
	}

	/**
	 * Atmospheric high-frequency air absorption rolloff with distance: crystal clear up to 18 m,
	 * rolling smoothly down to {@code 0.34} at {@code >= 220 m}.
	 */
	public static float computeDistanceAirAbsorptionGainHf(double distM) {
		if (!Double.isFinite(distM) || distM <= 18.0) {
			return 1.0f;
		}
		double t = Math.clamp((distM - 18.0) / 202.0, 0.0, 1.0);
		return Math.clamp((float) (1.0 - 0.66 * Math.pow(t, 0.78)), 0.34f, 1.0f);
	}

	/**
	 * Computes OpenAL EFX auxiliary wet send gain ({@code 0..0.92}) combining listener room enclosure,
	 * source enclosure, and distance attenuation.
	 */
	public static float computeWetSendGain(
		float listenerEnclosure01,
		float sourceEnclosure01,
		double distM,
		boolean relative
	) {
		float lEnc = Float.isFinite(listenerEnclosure01) ? Math.clamp(listenerEnclosure01, 0.0f, 1.0f) : 0.0f;
		float sEnc = Float.isFinite(sourceEnclosure01) ? Math.clamp(sourceEnclosure01, 0.0f, 1.0f) : lEnc;
		float effectiveEnc = relative ? lEnc : (lEnc * 0.72f + sEnc * 0.28f);
		if (effectiveEnc < INDOOR_REVERB_MIN_ENCLOSURE) {
			return 0.0f;
		}
		float norm = Math.clamp((effectiveEnc - INDOOR_REVERB_MIN_ENCLOSURE) / (1.0f - INDOOR_REVERB_MIN_ENCLOSURE), 0.0f, 1.0f);
		float distScale = relative
			? 1.0f
			: Math.clamp((float) (1.0 - Math.max(0.0, distM - 12.0) / 140.0), 0.22f, 1.0f);
		return Math.clamp(norm * 0.88f * distScale, 0.0f, 0.92f);
	}
}
