package com.sector0.client.render;

/**
 * Thermal blackbody glow ramp for overheated gun barrels: transparent below {@code 0.15},
 * ramping through deep cherry ({@code #991A05}) at {@code 0.35}, bright glowing orange
 * ({@code #FF6A10}) at {@code 0.75}, and white-hot orange ({@code #FFB84D}) at {@code 1.0}.
 */
public final class ThermalGlowColor {
	public static final float HEAT_THRESHOLD = 0.15f;

	private static final float CHERRY_STOP = 0.35f;
	private static final float ORANGE_STOP = 0.75f;
	private static final float MAX_ALPHA = 0.92f;

	private ThermalGlowColor() {
	}

	public static float glowAlpha(float barrelHeat) {
		if (!Float.isFinite(barrelHeat) || barrelHeat <= HEAT_THRESHOLD) {
			return 0.0f;
		}
		float t = Math.clamp((barrelHeat - HEAT_THRESHOLD) / (1.0f - HEAT_THRESHOLD), 0.0f, 1.0f);
		return t * MAX_ALPHA;
	}

	public static int glowArgb(float barrelHeat) {
		float alpha = glowAlpha(barrelHeat);
		if (alpha <= 0.0f) {
			return 0;
		}
		float h = Math.min(barrelHeat, 1.0f);
		int r;
		int g;
		int b;
		if (h <= CHERRY_STOP) {
			float t = (h - HEAT_THRESHOLD) / (CHERRY_STOP - HEAT_THRESHOLD);
			r = lerpByte(0x66, 0x99, t);
			g = lerpByte(0x0E, 0x1A, t);
			b = lerpByte(0x02, 0x05, t);
		} else if (h <= ORANGE_STOP) {
			float t = (h - CHERRY_STOP) / (ORANGE_STOP - CHERRY_STOP);
			r = lerpByte(0x99, 0xFF, t);
			g = lerpByte(0x1A, 0x6A, t);
			b = lerpByte(0x05, 0x10, t);
		} else {
			float t = (h - ORANGE_STOP) / (1.0f - ORANGE_STOP);
			r = 0xFF;
			g = lerpByte(0x6A, 0xB8, t);
			b = lerpByte(0x10, 0x4D, t);
		}
		int a = Math.clamp(Math.round(alpha * 255.0f), 0, 255);
		return (a << 24) | (r << 16) | (g << 8) | b;
	}

	/**
	 * Modulates base barrel heat along the bore axis ({@code 0.0} at mantlet/breech to {@code 1.0} at muzzle),
	 * peaking across the mid-bore / bore-evacuator zone and cooling toward the heavy mantlet collar.
	 */
	public static float longitudinalBarrelHeat(float baseHeat, float alongBore01) {
		if (!Float.isFinite(baseHeat) || baseHeat <= 0.0f) {
			return 0.0f;
		}
		float u = Float.isFinite(alongBore01) ? Math.clamp(alongBore01, 0.0f, 1.0f) : 0.5f;
		float profile = 0.42f + 0.73f * (float) Math.sin(u * Math.PI * 0.68);
		return Math.clamp(baseHeat * profile, 0.0f, 1.0f);
	}

	/**
	 * Maps normalized thermal intensity {@code [0..1]} to an opaque grayscale FLIR vertex tint
	 * ({@code 0xFF484848} cool ambient up to {@code 0xFFFFFFFF} white-hot) for {@code flir.json}.
	 */
	public static int fromHeat(float heat01) {
		float h = Float.isFinite(heat01) ? Math.clamp(heat01, 0.0f, 1.0f) : 0.0f;
		int lum = lerpByte(0x48, 0xFF, h);
		return 0xFF000000 | (lum << 16) | (lum << 8) | lum;
	}

	private static int lerpByte(int a, int b, float t) {
		return Math.clamp(Math.round(a + (b - a) * Math.clamp(t, 0.0f, 1.0f)), 0, 255);
	}
}
