package com.sector0.client.audio;

/**
 * Pure-math physical UAV acoustic propagation solver (zero Minecraft/OpenAL dependencies):
 * spherical {@code 1/r} spreading with vanilla OpenAL {@code Attenuation.LINEAR} compensation,
 * ISO 9613-1 atmospheric HF absorption, 3D voxel/terrain wall occlusion, enclosed armored-cabin LPF,
 * rotor/pusher directivity, low-AGL ground reflection warmth, and distant atmospheric wind scintillation.
 */
public final class UavAcousticPhysics {
	public static final float MIN_LOWPASS_GAIN_HF = 0.08f;
	public static final float MAX_LOWPASS_GAIN_HF = 1.0f;
	public static final float CABIN_VOLUME_ATTEN = 0.35f;
	public static final float CABIN_LOWPASS_MULT = 0.34f;

	private static final double EDGE_WINDOW_START_FRAC = 0.78;
	private static final double EDGE_WINDOW_SPAN_FRAC = 0.22;
	private static final double OPENAL_LINEAR_FLOOR = 0.04;
	private static final double OCC_VOLUME_DECAY_PER_BLOCK = 0.32;
	private static final double OCC_VOLUME_MIN = 0.16;
	private static final double OCC_HF_DECAY_PER_BLOCK = 0.62;
	private static final double OCC_HF_MIN = 0.12;
	private static final double LOW_AGL_THRESHOLD_M = 8.0;
	private static final double LOW_AGL_MAX_BOOST = 0.12;
	private static final double WIND_START_DIST_M = 35.0;
	private static final double WIND_RAMP_DIST_M = 140.0;
	private static final double WIND_MAX_DEPTH = 0.16;
	private static final double WIND_MIN_MULT = 0.78;

	public record AcousticPropagationResult(
		float compensatedVolume,
		float lowPassGainHf,
		float physicalGain
	) {
		public static final AcousticPropagationResult SILENT = new AcousticPropagationResult(0.0f, 1.0f, 0.0f);
	}

	private record UavProfile(double dRefM, boolean multirotor, double hfDecayPerM, float minFarGainHf) {
	}

	private static final UavProfile PROFILE_SHAHED_136 = new UavProfile(38.0, false, 0.00231, 0.14f);
	private static final UavProfile PROFILE_LANCET_3 = new UavProfile(22.0, false, 0.00358, 0.20f);
	private static final UavProfile PROFILE_RQ20_PUMA = new UavProfile(15.0, false, 0.00473, 0.22f);
	private static final UavProfile PROFILE_FPV_QUAD_10 = new UavProfile(12.0, true, 0.00745, 0.18f);
	private static final UavProfile PROFILE_MAVIC_3T = new UavProfile(8.0, true, 0.00946, 0.22f);
	private static final UavProfile PROFILE_DEFAULT = new UavProfile(15.0, false, 0.00450, 0.20f);

	private UavAcousticPhysics() {
	}

	public static AcousticPropagationResult computeSample(
		String specId,
		double distanceM,
		double maxRangeM,
		double dxToListener,
		double dyToListener,
		double dzToListener,
		float uavYawRad,
		float uavPitchRad,
		double aglM,
		int occludingBlocks,
		boolean seatEnclosed,
		int uavId,
		double timeSec
	) {
		if (!Double.isFinite(distanceM) || !Double.isFinite(maxRangeM) || maxRangeM <= 0.0) {
			return AcousticPropagationResult.SILENT;
		}
		UavProfile profile = profileFor(specId);
		double d = Math.max(0.0, distanceM);
		int safeOcc = Math.max(0, occludingBlocks);

		float airGainHf = (float) Math.clamp(Math.exp(-profile.hfDecayPerM * d), profile.minFarGainHf, 1.0);
		float occGainHf = safeOcc > 0
			? (float) Math.clamp(Math.exp(-OCC_HF_DECAY_PER_BLOCK * safeOcc), OCC_HF_MIN, 1.0)
			: 1.0f;
		float combinedHf = airGainHf * occGainHf;
		if (seatEnclosed) {
			combinedHf *= CABIN_LOWPASS_MULT;
		}
		float lowPassGainHf = Math.clamp(combinedHf, MIN_LOWPASS_GAIN_HF, MAX_LOWPASS_GAIN_HF);

		if (d >= maxRangeM) {
			return new AcousticPropagationResult(0.0f, lowPassGainHf, 0.0f);
		}

		double sphericalGain = profile.dRefM / (profile.dRefM + d);
		double edgeU = Math.clamp((d / maxRangeM - EDGE_WINDOW_START_FRAC) / EDGE_WINDOW_SPAN_FRAC, 0.0, 1.0);
		double edgeWindow = (1.0 - edgeU) * (1.0 - edgeU);

		double occVol = safeOcc > 0
			? Math.clamp(Math.exp(-OCC_VOLUME_DECAY_PER_BLOCK * safeOcc), OCC_VOLUME_MIN, 1.0)
			: 1.0;
		double cabinVol = seatEnclosed ? CABIN_VOLUME_ATTEN : 1.0;
		double directivity = computeDirectivity(
			profile.multirotor, dxToListener, dyToListener, dzToListener, uavYawRad, uavPitchRad
		);
		double groundBoost = computeLowAglBoost(aglM);
		double windScintillation = computeWindScintillation(d, uavId, timeSec);

		double rawPhysical = sphericalGain * edgeWindow * occVol * cabinVol
			* directivity * groundBoost * windScintillation;
		float physicalGain = Double.isFinite(rawPhysical) ? (float) Math.clamp(rawPhysical, 0.0, 1.0) : 0.0f;

		// Pre-compensate vanilla OpenAL Attenuation.LINEAR (1 - d/R) so effective 3D gain matches 1/r physicalGain.
		double openAlLinear = Math.max(0.0, 1.0 - d / maxRangeM);
		double rawCompensated = physicalGain / Math.max(OPENAL_LINEAR_FLOOR, openAlLinear);
		float compensatedVolume = Double.isFinite(rawCompensated)
			? (float) Math.clamp(rawCompensated, 0.0, 1.0)
			: 0.0f;

		return new AcousticPropagationResult(compensatedVolume, lowPassGainHf, physicalGain);
	}

	private static UavProfile profileFor(String specId) {
		if (specId == null) {
			return PROFILE_DEFAULT;
		}
		return switch (specId) {
			case "shahed_136" -> PROFILE_SHAHED_136;
			case "lancet_3" -> PROFILE_LANCET_3;
			case "rq20_puma" -> PROFILE_RQ20_PUMA;
			case "fpv_quad_10" -> PROFILE_FPV_QUAD_10;
			case "mavic_3t" -> PROFILE_MAVIC_3T;
			default -> PROFILE_DEFAULT;
		};
	}

	private static double computeDirectivity(
		boolean multirotor,
		double dxToListener,
		double dyToListener,
		double dzToListener,
		float uavYawRad,
		float uavPitchRad
	) {
		if (!Double.isFinite(dxToListener) || !Double.isFinite(dyToListener) || !Double.isFinite(dzToListener)) {
			return 1.0;
		}
		double lenSq = dxToListener * dxToListener + dyToListener * dyToListener + dzToListener * dzToListener;
		if (lenSq < 1.0e-8) {
			return 1.0;
		}
		double invLen = 1.0 / Math.sqrt(lenSq);
		double ux = dxToListener * invLen;
		double uy = dyToListener * invLen;
		double uz = dzToListener * invLen;

		if (multirotor) {
			// Rotor wash radiates loudest downward/side (uy <= 0: 1.02..1.12x) and quieter directly above (down to 0.78x).
			return uy <= 0.0 ? 1.02 + 0.10 * (-uy) : 1.02 - 0.24 * uy;
		}

		// Sector-0 UAV forward vector: yaw=0, pitch=0 points along -Z; positive pitch raises nose (+Y).
		double safeYaw = Float.isFinite(uavYawRad) ? uavYawRad : 0.0;
		double safePitch = Float.isFinite(uavPitchRad) ? uavPitchRad : 0.0;
		double cosP = Math.cos(safePitch);
		double fwdX = -Math.sin(safeYaw) * cosP;
		double fwdY = Math.sin(safePitch);
		double fwdZ = -Math.cos(safeYaw) * cosP;
		double cosAspect = Math.clamp(ux * fwdX + uy * fwdY + uz * fwdZ, -1.0, 1.0);
		// Nose-on approach (cosAspect=+1) radiates 0.84x; broadside (0) radiates 1.04x; aft exhaust (-1) radiates 1.14x.
		return cosAspect >= 0.0 ? 1.04 - 0.20 * cosAspect : 1.04 + 0.10 * (-cosAspect);
	}

	private static double computeLowAglBoost(double aglM) {
		if (!Double.isFinite(aglM) || aglM >= LOW_AGL_THRESHOLD_M) {
			return 1.0;
		}
		double frac = Math.clamp(1.0 - Math.max(0.0, aglM) / LOW_AGL_THRESHOLD_M, 0.0, 1.0);
		return 1.0 + LOW_AGL_MAX_BOOST * frac;
	}

	private static double computeWindScintillation(double d, int uavId, double timeSec) {
		if (d <= WIND_START_DIST_M || !Double.isFinite(timeSec)) {
			return 1.0;
		}
		double depth = WIND_MAX_DEPTH * Math.clamp((d - WIND_START_DIST_M) / WIND_RAMP_DIST_M, 0.0, 1.0);
		double p1 = uavId * 1.61803398875;
		double p2 = uavId * 2.71828182846 + 1.13;
		double p3 = uavId * 0.73205080757 + 2.41;
		double wave = 0.52 * Math.sin(timeSec * 1.70 + p1)
			+ 0.31 * Math.sin(timeSec * 3.83 + p2)
			+ 0.17 * Math.sin(timeSec * 7.47 + p3);
		return Math.max(WIND_MIN_MULT, 1.0 + depth * wave);
	}
}
