package com.sector0.client.vfx;

import com.sector0.client.model.VehicleSpec.OpticDef;

/**
 * Pure-Java optical sensor profile controller mapping per-vehicle {@code flir_gen} (0..3) and
 * active IR spotlight flags into visual grain, scanline density, and HUD sensor tags.
 */
public final class OpticPostEffectController {
	public record FlirProfile(
		int gen,
		boolean flirAvailable,
		float grainAlpha,
		int scanlineStepPx,
		int scanlineAlpha,
		String label
	) {
	}

	private static final FlirProfile GEN_0 = new FlirProfile(0, false, 0.0f, 0, 0, "NVG");
	private static final FlirProfile GEN_1 = new FlirProfile(1, true, 0.24f, 2, 0x28, "FLIR G1");
	private static final FlirProfile GEN_2 = new FlirProfile(2, true, 0.12f, 3, 0x16, "FLIR G2");
	private static final FlirProfile GEN_3 = new FlirProfile(3, true, 0.04f, 4, 0x0A, "FLIR G3");

	private OpticPostEffectController() {
	}

	public static FlirProfile flirProfile(OpticDef optic) {
		if (optic == null) {
			return GEN_3;
		}
		if (!optic.hasFlir() || optic.flirGen() <= 0) {
			return GEN_0;
		}
		return switch (optic.flirGen()) {
			case 1 -> GEN_1;
			case 2 -> GEN_2;
			default -> GEN_3;
		};
	}

	/**
	 * Returns subtle additive green brightness overlay alpha in NVG when own active IR spotlight is lit.
	 */
	public static float ownNvgSpotlightBoostAlpha(boolean nvgActive, boolean ownIrSpotlightOn) {
		return (nvgActive && ownIrSpotlightOn) ? 0.12f : 0.0f;
	}
}
