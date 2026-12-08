package com.sector0.client.radio.ui;

import com.mojang.blaze3d.platform.NativeImage;
import com.mojang.blaze3d.platform.NativeImage.Format;
import com.mojang.blaze3d.systems.RenderSystem;
import com.mojang.renderpearl.api.textures.FilterMode;
import com.mojang.renderpearl.api.textures.GpuSampler;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.audio.Sector0AudioEngine;
import com.sector0.client.model.VehicleSpec.CabRadioStyle;
import com.sector0.client.protocol.Sector0Limits;
import com.sector0.client.radio.RadioClientState;
import com.sector0.client.radio.RadioInteractionResolver.ScreenAnchor;
import java.util.Objects;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.Font;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.GuiPipeline;
import net.minecraft.client.renderer.texture.TextureManager;
import net.minecraft.client.renderer.texture.TextureResources;
import net.minecraft.resources.Identifier;

/**
 * Shared pseudo-3D military hardware UI toolkit: procedural {@link FilterMode#NEAREST} knurled knobs
 * lit from a fixed top-left light source, tactile press-travel buttons with 2-layer backlit LED halos,
 * 2-phase guarded red-cap toggle switches, crisp pixel 7-segment digits, and pure-math easing/spring helpers.
 */
public final class Pseudo3DUiToolkit {
	public static final int KNOB_KNURL_TEETH = 24;
	public static final int KNOB_ATLAS_FRAMES = 8;
	public static final int KNOB_CELL_W = 46;
	public static final int KNOB_CELL_H = 54;
	public static final int KNOB_CAP_CENTER_Y = 23;
	public static final int KNOB_RIM_RADIUS = 19;
	public static final int KNOB_SKIRT_DROP_PX = 5;

	public static final int ICON_PX = 16;
	public static final int ICON_COUNT = 10;

	private static final float BUTTON_DOWN_TIME_S = 0.065f;
	private static final float BUTTON_UP_TIME_S = 0.095f;
	private static final float LED_GLOW_TIME_S = 0.120f;
	private static final float KNOB_SPRING_TAU_S = 0.035f;
	private static final float GUARD_COVER_TIME_S = 0.12f;
	private static final float GUARD_LEVER_TIME_S = 0.10f;

	private static final float LIGHT_X = -0.70710678f;
	private static final float LIGHT_Y = -0.70710678f;

	private static final Identifier KNOB_ATLAS_ID = Identifier.fromNamespaceAndPath(
		Sector0ClientMod.MOD_ID, "radio/ui_knobs"
	);
	private static final Identifier ICON_ATLAS_ID = Identifier.fromNamespaceAndPath(
		Sector0ClientMod.MOD_ID, "radio/ui_icons"
	);
	private static volatile boolean texturesUploaded;

	public enum HardwareIcon {
		PWR(0),
		UAV(1),
		RF(2),
		NARROW(3),
		WIDE(4),
		SCAN(5),
		MUTE(6),
		EXT_BOLT(7),
		STEP_LEFT(8),
		STEP_RIGHT(9);

		private final int index;

		HardwareIcon(int index) {
			this.index = index;
		}

		public int uPx() {
			return index * ICON_PX;
		}
	}

	public enum KnobMaterial {
		BAKELITE(0),
		RUBBER(1);

		private final int rowIndex;

		KnobMaterial(int rowIndex) {
			this.rowIndex = rowIndex;
		}

		public int vPx() {
			return rowIndex * KNOB_CELL_H;
		}
	}

	public record PanelTheme(
		int bodyBaseArgb,
		int bodyDarkArgb,
		int bevelLightArgb,
		int bevelShadowArgb,
		int grainAccentArgb,
		int glassBgArgb,
		int bezelRimArgb,
		int primaryAccentArgb,
		int secondaryAccentArgb,
		int labelStampArgb,
		KnobMaterial knobMaterial,
		boolean drawSideGrabHandles
	) {
		public static final PanelTheme RU_ANALOG_AMBER = new PanelTheme(
			0xFF2B2E33,
			0xFF1D1F23,
			0xFF4F555D,
			0xFF101215,
			0xFF34383E,
			0xFF120D07,
			0xFF3E3A33,
			0xFFFFB238,
			0xFF56DCF2,
			0xFFB8B4A8,
			KnobMaterial.BAKELITE,
			false
		);

		public static final PanelTheme USA_TACTICAL_GREEN = new PanelTheme(
			0xFF252D27,
			0xFF191F1B,
			0xFF435046,
			0xFF0E1310,
			0xFF2D3730,
			0xFF08110B,
			0xFF2F3E34,
			0xFF54F278,
			0xFF56DCF2,
			0xFFB4C4B6,
			KnobMaterial.RUBBER,
			true
		);

		public static final PanelTheme EW_OLIVE_ARMOR = new PanelTheme(
			0xFF262A28,
			0xFF1A1D1B,
			0xFF484E4A,
			0xFF0E100F,
			0xFF2E3330,
			0xFF0B0E11,
			0xFF383E3A,
			0xFFFF4A2A,
			0xFF38D4FF,
			0xFFBCC4BE,
			KnobMaterial.RUBBER,
			true
		);

		public static PanelTheme forCabStyle(CabRadioStyle style) {
			return style == CabRadioStyle.USA_TACTICAL_GREEN ? USA_TACTICAL_GREEN : RU_ANALOG_AMBER;
		}
	}

	public record PanelTransform(
		float centerX,
		float centerY,
		float scaleX,
		float scaleY,
		float alpha,
		float bgDimAlpha
	) {
	}

	private Pseudo3DUiToolkit() {
	}

	// ---- Pure-math animation, easing & quantization helpers ----

	public static float clamp01(float v) {
		return Float.isFinite(v) ? Math.clamp(v, 0.0f, 1.0f) : 0.0f;
	}

	public static float easeOutCubic(float t) {
		float u = clamp01(t);
		float inv = 1.0f - u;
		return 1.0f - inv * inv * inv;
	}

	public static float easeInQuad(float t) {
		float u = clamp01(t);
		return u * u;
	}

	public static int quantizeFreqStep(int currentKhz, int steps, boolean fineShift) {
		int stepKhz = fineShift ? 50 : 100;
		int clamped = RadioClientState.clampFreqKhz(currentKhz);
		if (steps == 0) {
			long rounded = Math.round(clamped / (double) stepKhz) * (long) stepKhz;
			return clampFreqLong(rounded);
		}
		long snapped;
		if (clamped % stepKhz == 0) {
			snapped = (long) clamped + (long) steps * stepKhz;
		} else {
			long base = steps > 0
				? ((clamped / stepKhz) + 1L) * stepKhz
				: (clamped / stepKhz) * (long) stepKhz;
			snapped = base + (long) (steps - Integer.signum(steps)) * stepKhz;
		}
		return clampFreqLong(snapped);
	}

	private static int clampFreqLong(long freqKhz) {
		if (freqKhz <= Sector0Limits.RADIO_FREQ_MIN_KHZ) {
			return Sector0Limits.RADIO_FREQ_MIN_KHZ;
		}
		if (freqKhz >= Sector0Limits.RADIO_FREQ_MAX_KHZ) {
			return Sector0Limits.RADIO_FREQ_MAX_KHZ;
		}
		return (int) freqKhz;
	}

	public static float stepButtonSpring(float currentDepth, float targetDepth, float dtSec) {
		float cur = clamp01(currentDepth);
		float target = clamp01(targetDepth);
		if (!Float.isFinite(dtSec) || dtSec <= 0.0f) {
			return cur;
		}
		if (target > cur) {
			return Math.min(target, cur + dtSec / BUTTON_DOWN_TIME_S);
		}
		if (target < cur) {
			return Math.max(target, cur - dtSec / BUTTON_UP_TIME_S);
		}
		return cur;
	}

	public static float stepLedGlow(float currentGlow, boolean lit, float dtSec) {
		float cur = clamp01(currentGlow);
		float target = lit ? 1.0f : 0.0f;
		if (!Float.isFinite(dtSec) || dtSec <= 0.0f) {
			return cur;
		}
		float step = dtSec / LED_GLOW_TIME_S;
		if (target > cur) {
			return Math.min(1.0f, cur + step);
		}
		return Math.max(0.0f, cur - step);
	}

	public static float stepKnobSpringAngle(float visualAngleRad, float targetAngleRad, float dtSec) {
		float vis = Float.isFinite(visualAngleRad) ? visualAngleRad : targetAngleRad;
		float target = Float.isFinite(targetAngleRad) ? targetAngleRad : vis;
		if (!Float.isFinite(dtSec) || dtSec <= 0.0f) {
			return vis;
		}
		float alpha = 1.0f - (float) Math.exp(-dtSec / KNOB_SPRING_TAU_S);
		return vis + (target - vis) * alpha;
	}

	public static float computePulse01(double timeSec) {
		double s = Double.isFinite(timeSec) ? Math.sin(timeSec * Math.PI * 2.0 * 2.2) : 0.0;
		return (float) (0.82 + 0.18 * (0.5 + 0.5 * s));
	}

	public static PanelTransform computeAnchorExpandTransform(
		ScreenAnchor anchor,
		float screenW,
		float screenH,
		float panelW,
		float panelH,
		float rawProgress,
		boolean closing
	) {
		ScreenAnchor safeAnchor = anchor != null ? anchor : new ScreenAnchor(0.50f, 0.68f, 0.16f);
		float safeW = Math.max(1.0f, Float.isFinite(screenW) ? screenW : 640.0f);
		float safeH = Math.max(1.0f, Float.isFinite(screenH) ? screenH : 360.0f);
		float safePw = Math.max(1.0f, panelW);
		float safePh = Math.max(1.0f, panelH);

		float t = closing ? easeInQuad(rawProgress) : easeOutCubic(rawProgress);
		float targetScale = Math.min((safeW * 0.84f) / safePw, (safeH * 0.72f) / safePh);
		float anchorScale = Math.clamp(safeAnchor.scale() * (safeH / safePh), 0.10f * targetScale, 0.45f * targetScale);
		float baseScale = anchorScale + (targetScale - anchorScale) * t;
		float horizSettle = t < 0.7f ? (0.92f + 0.08f * (t / 0.7f)) : 1.0f;

		float ax = safeAnchor.xNorm() * safeW;
		float ay = safeAnchor.yNorm() * safeH;
		float cx = ax + (safeW * 0.5f - ax) * t;
		float cy = ay + (safeH * 0.5f - ay) * t;
		float alpha = 0.35f + 0.65f * t;
		float bgDim = 0.46f * t;
		return new PanelTransform(cx, cy, baseScale * horizSettle, baseScale, alpha, bgDim);
	}

	public static PanelTransform computeBottomRiseTransform(
		float screenW,
		float screenH,
		float panelW,
		float panelH,
		float rawProgress,
		boolean closing
	) {
		float safeW = Math.max(1.0f, Float.isFinite(screenW) ? screenW : 640.0f);
		float safeH = Math.max(1.0f, Float.isFinite(screenH) ? screenH : 360.0f);
		float safePw = Math.max(1.0f, panelW);
		float safePh = Math.max(1.0f, panelH);

		float t = closing ? easeInQuad(rawProgress) : easeOutCubic(rawProgress);
		float targetScale = Math.min((safeW * 0.78f) / safePw, (safeH * 0.66f) / safePh);
		float scale = (0.65f + 0.35f * t) * targetScale;
		float cx = safeW * 0.5f;
		float startY = safeH * 0.86f;
		float cy = startY + (safeH * 0.5f - startY) * t;
		float alpha = 0.25f + 0.75f * t;
		float bgDim = 0.48f * t;
		return new PanelTransform(cx, cy, scale, scale, alpha, bgDim);
	}

	public static int applyAlpha(int argb, float alphaMul) {
		float mul = clamp01(alphaMul);
		int baseA = (argb >>> 24) & 0xFF;
		int outA = Math.clamp(Math.round(baseA * mul), 0, 255);
		return (outA << 24) | (argb & 0x00FFFFFF);
	}

	public static int lerpArgb(int a, int b, float t) {
		float u = clamp01(t);
		int aa = (a >>> 24) & 0xFF;
		int ar = (a >>> 16) & 0xFF;
		int ag = (a >>> 8) & 0xFF;
		int ab = a & 0xFF;
		int ba = (b >>> 24) & 0xFF;
		int br = (b >>> 16) & 0xFF;
		int bg = (b >>> 8) & 0xFF;
		int bb = b & 0xFF;
		int oa = Math.round(aa + (ba - aa) * u);
		int or = Math.round(ar + (br - ar) * u);
		int og = Math.round(ag + (bg - ag) * u);
		int ob = Math.round(ab + (bb - ab) * u);
		return (oa << 24) | (or << 16) | (og << 8) | ob;
	}

	public static int scaleRgb(int argb, float mul) {
		int a = (argb >>> 24) & 0xFF;
		int r = Math.clamp(Math.round(((argb >>> 16) & 0xFF) * mul), 0, 255);
		int g = Math.clamp(Math.round(((argb >>> 8) & 0xFF) * mul), 0, 255);
		int b = Math.clamp(Math.round((argb & 0xFF) * mul), 0, 255);
		return (a << 24) | (r << 16) | (g << 8) | b;
	}

	// ---- Procedural NEAREST-neighbor texture generation ----

	public static void ensureTexturesUploaded() {
		if (texturesUploaded) {
			return;
		}
		Minecraft mc = Minecraft.getInstance();
		if (mc == null || mc.getTextureManager() == null) {
			return;
		}
		TextureManager manager = mc.getTextureManager();
		GpuSampler nearest = RenderSystem.getSamplerCache().getClampToEdge(FilterMode.NEAREST);

		int atlasW = KNOB_CELL_W * KNOB_ATLAS_FRAMES;
		int atlasH = KNOB_CELL_H * 2;
		try (NativeImage knobImg = new NativeImage(Format.RGBA, atlasW, atlasH, true)) {
			for (int row = 0; row < 2; row++) {
				int base = row == 0 ? 0xFF272220 : 0xFF212923;
				int rim = row == 0 ? 0xFF4C4541 : 0xFF424E45;
				int skirt = row == 0 ? 0xFF110F0E : 0xFF0E1310;
				for (int f = 0; f < KNOB_ATLAS_FRAMES; f++) {
					float phaseRad = (float) (f * (2.0 * Math.PI / (KNOB_KNURL_TEETH * KNOB_ATLAS_FRAMES)));
					int[] cell = generateKnobCellPixels(phaseRad, base, rim, skirt);
					copyBlock(knobImg, f * KNOB_CELL_W, row * KNOB_CELL_H, KNOB_CELL_W, KNOB_CELL_H, cell);
				}
			}
			manager.register(KNOB_ATLAS_ID, TextureResources.from2dImage(KNOB_ATLAS_ID::toString, knobImg, nearest));
		}

		int iconsW = ICON_PX * ICON_COUNT;
		try (NativeImage iconsImg = new NativeImage(Format.RGBA, iconsW, ICON_PX, true)) {
			int[] px = generateIconAtlasPixels();
			copyBlock(iconsImg, 0, 0, iconsW, ICON_PX, px);
			manager.register(ICON_ATLAS_ID, TextureResources.from2dImage(ICON_ATLAS_ID::toString, iconsImg, nearest));
		}

		texturesUploaded = true;
	}

	/**
	 * Generates one procedural pseudo-3D rotary knob cell ({@code KNOB_CELL_W x KNOB_CELL_H} ARGB)
	 * with a (+4, +6) drop shadow, +5 px cylindrical side skirt, 24 rotating knurl teeth lit by
	 * fixed top-left light {@code normalize(-0.7, -0.7)}, and beveled top cap.
	 */
	public static int[] generateKnobCellPixels(float phaseRad, int capBaseArgb, int rimBaseArgb, int skirtDarkArgb) {
		int w = KNOB_CELL_W;
		int h = KNOB_CELL_H;
		int[] out = new int[w * h];
		float cx = w * 0.5f;
		float cy = KNOB_CAP_CENTER_Y;
		float outerR = KNOB_RIM_RADIUS;
		float capR = outerR - 3.6f;

		// 1. Two-step pixel drop shadow offset (+4, +6) away from (-0.7, -0.7) light.
		float shCx = cx + 4.0f;
		float shCy = cy + 6.0f + KNOB_SKIRT_DROP_PX * 0.5f;
		for (int y = 0; y < h; y++) {
			for (int x = 0; x < w; x++) {
				float dx = x + 0.5f - shCx;
				float dy = y + 0.5f - shCy;
				float dist = (float) Math.hypot(dx, dy);
				if (dist <= outerR + 1.5f) {
					int a = dist <= outerR - 1.5f ? 0x8A : 0x44;
					out[y * w + x] = a << 24;
				}
			}
		}

		// 2. Cylindrical side skirt extruded downward by +5 px with vertical knurl ribs shaded from top-left light.
		for (int y = (int) Math.floor(cy); y < h; y++) {
			float dyCenter = (y + 0.5f) - cy;
			if (dyCenter < 0.0f) {
				continue;
			}
			for (int x = 0; x < w; x++) {
				float dx = (x + 0.5f) - cx;
				if (Math.abs(dx) > outerR) {
					continue;
				}
				float ellipseDy = dyCenter - KNOB_SKIRT_DROP_PX;
				float yLimit = (float) Math.sqrt(Math.max(0.0f, outerR * outerR - dx * dx));
				if (dyCenter <= yLimit + KNOB_SKIRT_DROP_PX && ellipseDy <= yLimit) {
					// Cylinder horizontal normal (nx, nz) + top-left light shading
					float nx = dx / outerR;
					float cylLight = Math.clamp(0.46f - nx * 0.36f, 0.14f, 0.90f);
					double theta = Math.atan2(0.85, nx) + phaseRad;
					double teethWave = Math.cos(theta * KNOB_KNURL_TEETH);
					float knurlMod = teethWave > 0.0 ? 1.16f : 0.72f;
					float depthShade = 1.0f - Math.clamp((dyCenter - yLimit * 0.45f) / 10.0f, 0.0f, 0.32f);
					int col = scaleRgb(lerpArgb(skirtDarkArgb, rimBaseArgb, cylLight * 0.65f), knurlMod * depthShade);
					out[y * w + x] = 0xFF000000 | (col & 0x00FFFFFF);
				}
			}
		}

		// 3. Rotating 24-tooth knurled rim + beveled top cap shaded from FIXED (-0.7, -0.7) light.
		for (int y = 0; y < h; y++) {
			float dy = (y + 0.5f) - cy;
			for (int x = 0; x < w; x++) {
				float dx = (x + 0.5f) - cx;
				float r = (float) Math.hypot(dx, dy);
				if (r > outerR + 0.4f) {
					continue;
				}
				float invR = r > 1e-4f ? 1.0f / r : 0.0f;
				float nx = dx * invR;
				float ny = dy * invR;
				float ndotl = nx * LIGHT_X + ny * LIGHT_Y;

				if (r > capR) {
					// Knurl ring with 24 rotating teeth
					double angle = Math.atan2(dy, dx) - phaseRad;
					double tooth = Math.cos(angle * KNOB_KNURL_TEETH);
					float toothRadius = outerR - (tooth < 0.0 ? 1.15f : 0.0f);
					if (r > toothRadius) {
						continue;
					}
					float diffuse = 0.52f + 0.34f * ndotl;
					float spec = (float) Math.pow(Math.max(0.0f, ndotl), 4.0) * 0.45f;
					float toothShade = tooth >= 0.0 ? 1.16f : 0.68f;
					float bevelBoost = r < capR + 1.2f ? (ndotl > 0.0f ? 1.15f : 0.80f) : 1.0f;
					int col = scaleRgb(rimBaseArgb, (diffuse + spec) * toothShade * bevelBoost);
					out[y * w + x] = 0xFF000000 | (col & 0x00FFFFFF);
				} else if (r > capR - 1.4f) {
					// 1 px top-left bevel highlight / bottom-right shadow bevel
					float bevel = 0.85f + 0.48f * ndotl;
					int col = scaleRgb(rimBaseArgb, bevel);
					out[y * w + x] = 0xFF000000 | (col & 0x00FFFFFF);
				} else {
					// Matte top cap with subtle directional gradient & micro grain
					float radialGrad = 1.02f + 0.14f * ndotl - 0.08f * (r / capR);
					int grainHash = ((x * 73856093) ^ (y * 19349663)) & 3;
					float grain = grainHash == 0 ? 0.96f : (grainHash == 3 ? 1.04f : 1.0f);
					int col = scaleRgb(capBaseArgb, radialGrad * grain);
					out[y * w + x] = 0xFF000000 | (col & 0x00FFFFFF);
				}
			}
		}

		return out;
	}

	static int[] generateIconAtlasPixels() {
		int stride = ICON_PX * ICON_COUNT;
		int[] buf = new int[stride * ICON_PX];
		int w = 0xFFFFFFFF;
		int soft = 0xFFB8C2CC;

		// 0: PWR (IEC broken circle + vertical stem)
		int ox = HardwareIcon.PWR.uPx();
		paintCircleOutline(buf, stride, ox, 8, 8, 5, w, true);
		rect(buf, stride, ox, 7, 2, 8, 8, w);
		rect(buf, stride, ox, 6, 2, 6, 4, 0);
		rect(buf, stride, ox, 9, 2, 9, 4, 0);

		// 1: UAV (quadcopter silhouette + rotors + slash)
		ox = HardwareIcon.UAV.uPx();
		rect(buf, stride, ox, 6, 6, 9, 9, w);
		rect(buf, stride, ox, 4, 4, 5, 5, soft);
		rect(buf, stride, ox, 10, 4, 11, 5, soft);
		rect(buf, stride, ox, 4, 10, 5, 11, soft);
		rect(buf, stride, ox, 10, 10, 11, 11, soft);
		rect(buf, stride, ox, 2, 2, 5, 3, w);
		rect(buf, stride, ox, 10, 2, 13, 3, w);
		rect(buf, stride, ox, 2, 12, 5, 13, w);
		rect(buf, stride, ox, 10, 12, 13, 13, w);
		for (int i = 2; i <= 13; i++) {
			px(buf, stride, ox, i, 15 - i, 0xFFFF7058);
		}

		// 2: RF (vertical antenna + radiating wave arcs)
		ox = HardwareIcon.RF.uPx();
		rect(buf, stride, ox, 7, 5, 8, 13, w);
		rect(buf, stride, ox, 6, 3, 9, 5, w);
		rect(buf, stride, ox, 4, 5, 4, 9, soft);
		rect(buf, stride, ox, 2, 3, 2, 11, soft);
		rect(buf, stride, ox, 11, 5, 11, 9, soft);
		rect(buf, stride, ox, 13, 3, 13, 11, soft);

		// 3: NARROW (tight focused beam column)
		ox = HardwareIcon.NARROW.uPx();
		rect(buf, stride, ox, 4, 2, 4, 13, soft);
		rect(buf, stride, ox, 11, 2, 11, 13, soft);
		rect(buf, stride, ox, 6, 3, 9, 12, w);

		// 4: WIDE (broad spread spectrum brackets)
		ox = HardwareIcon.WIDE.uPx();
		rect(buf, stride, ox, 2, 2, 2, 13, w);
		rect(buf, stride, ox, 13, 2, 13, 13, w);
		rect(buf, stride, ox, 4, 5, 11, 10, soft);
		rect(buf, stride, ox, 6, 3, 9, 12, w);

		// 5: SCAN (crosshair & pulse ring)
		ox = HardwareIcon.SCAN.uPx();
		paintCircleOutline(buf, stride, ox, 8, 8, 5, w, false);
		rect(buf, stride, ox, 7, 7, 8, 8, w);
		rect(buf, stride, ox, 1, 7, 3, 8, soft);
		rect(buf, stride, ox, 12, 7, 14, 8, soft);
		rect(buf, stride, ox, 7, 1, 8, 3, soft);
		rect(buf, stride, ox, 7, 12, 8, 14, soft);

		// 6: MUTE (speaker cone + slash)
		ox = HardwareIcon.MUTE.uPx();
		rect(buf, stride, ox, 3, 6, 5, 9, w);
		rect(buf, stride, ox, 6, 4, 7, 11, w);
		rect(buf, stride, ox, 8, 3, 9, 12, w);
		for (int i = 3; i <= 12; i++) {
			px(buf, stride, ox, i, 15 - i, 0xFFFF6848);
		}

		// 7: EXT_BOLT (high-voltage external generator bolt)
		ox = HardwareIcon.EXT_BOLT.uPx();
		rect(buf, stride, ox, 8, 1, 10, 4, w);
		rect(buf, stride, ox, 6, 4, 9, 7, w);
		rect(buf, stride, ox, 5, 7, 11, 8, w);
		rect(buf, stride, ox, 7, 8, 10, 11, w);
		rect(buf, stride, ox, 5, 11, 7, 14, w);

		// 8: STEP_LEFT (crisp pixel left-pointing triangle)
		ox = HardwareIcon.STEP_LEFT.uPx();
		for (int dy = 0; dy <= 5; dy++) {
			int half = 5 - dy;
			rect(buf, stride, ox, 11 - dy, 8 - half, 11 - dy, 8 + half, w);
		}

		// 9: STEP_RIGHT (crisp pixel right-pointing triangle)
		ox = HardwareIcon.STEP_RIGHT.uPx();
		for (int dy = 0; dy <= 5; dy++) {
			int half = 5 - dy;
			rect(buf, stride, ox, 4 + dy, 8 - half, 4 + dy, 8 + half, w);
		}

		return buf;
	}

	private static void paintCircleOutline(int[] buf, int stride, int ox, int cx, int cy, int r, int argb, boolean openTop) {
		for (int y = 0; y < ICON_PX; y++) {
			for (int x = 0; x < ICON_PX; x++) {
				if (openTop && y < cy - 2 && Math.abs(x - cx) <= 2) {
					continue;
				}
				double d = Math.hypot(x - cx + 0.0, y - cy + 0.0);
				if (Math.abs(d - r) <= 0.72) {
					px(buf, stride, ox, x, y, argb);
				}
			}
		}
	}

	private static void copyBlock(NativeImage img, int dstX, int dstY, int w, int h, int[] pixels) {
		for (int y = 0; y < h; y++) {
			int row = y * w;
			for (int x = 0; x < w; x++) {
				img.setPixel(dstX + x, dstY + y, pixels[row + x]);
			}
		}
	}

	private static void rect(int[] buf, int stride, int ox, int x0, int y0, int x1, int y1, int argb) {
		for (int y = y0; y <= y1; y++) {
			int row = y * stride;
			for (int x = x0; x <= x1; x++) {
				buf[row + ox + x] = argb;
			}
		}
	}

	private static void px(int[] buf, int stride, int ox, int x, int y, int argb) {
		if (x >= 0 && x < ICON_PX && y >= 0 && y < ICON_PX) {
			buf[y * stride + ox + x] = argb;
		}
	}

	// ---- Hardware panel housing, screws, and 7-segment display ----

	public static void drawHardwareChassis(
		GuiGraphicsExtractor gfx,
		int x,
		int y,
		int w,
		int h,
		PanelTheme theme,
		float alpha
	) {
		if (theme.drawSideGrabHandles()) {
			drawGrabHandle(gfx, x - 9, y + 26, 9, h - 52, true, theme, alpha);
			drawGrabHandle(gfx, x + w, y + 26, 9, h - 52, false, theme, alpha);
		}

		// Outer drop shadow & chamfered dark plate
		gfx.fill(x + 4, y + 6, x + w + 5, y + h + 7, applyAlpha(0x78000000, alpha));
		gfx.fill(x + 2, y, x + w - 2, y + h, applyAlpha(theme.bodyBaseArgb(), alpha));
		gfx.fill(x, y + 2, x + w, y + h - 2, applyAlpha(theme.bodyBaseArgb(), alpha));

		// Subtle horizontal brushed-metal / hammered steel bands
		for (int gy = y + 4; gy < y + h - 4; gy += 6) {
			gfx.fill(x + 4, gy, x + w - 4, gy + 2, applyAlpha(theme.grainAccentArgb(), alpha * 0.42f));
		}

		// Inner dark recessed faceplate panel
		gfx.fill(x + 6, y + 6, x + w - 6, y + h - 6, applyAlpha(theme.bodyDarkArgb(), alpha * 0.48f));
		gfx.outline(x + 6, y + 6, w - 12, h - 12, applyAlpha(theme.bevelShadowArgb(), alpha * 0.85f));

		// Top-left specular bevel highlight & bottom-right deep shadow bevel
		gfx.horizontalLine(x + 2, x + w - 3, y, applyAlpha(theme.bevelLightArgb(), alpha));
		gfx.horizontalLine(x + 1, x + w - 2, y + 1, applyAlpha(theme.bevelLightArgb(), alpha * 0.7f));
		gfx.verticalLine(x, y + 2, y + h - 3, applyAlpha(theme.bevelLightArgb(), alpha * 0.85f));
		gfx.horizontalLine(x + 2, x + w - 3, y + h - 1, applyAlpha(theme.bevelShadowArgb(), alpha));
		gfx.horizontalLine(x + 1, x + w - 2, y + h - 2, applyAlpha(theme.bevelShadowArgb(), alpha * 0.85f));
		gfx.verticalLine(x + w - 1, y + 2, y + h - 3, applyAlpha(theme.bevelShadowArgb(), alpha));

		// Recessed corner Torx screws
		drawTorxScrew(gfx, x + 11, y + 11, theme, alpha);
		drawTorxScrew(gfx, x + w - 11, y + 11, theme, alpha);
		drawTorxScrew(gfx, x + 11, y + h - 11, theme, alpha);
		drawTorxScrew(gfx, x + w - 11, y + h - 11, theme, alpha);
	}

	private static void drawGrabHandle(
		GuiGraphicsExtractor gfx,
		int x,
		int y,
		int w,
		int h,
		boolean leftSide,
		PanelTheme theme,
		float alpha
	) {
		int mountH = 12;
		int barW = 4;
		int barX = leftSide ? x : (x + w - barW);
		// Mounting brackets top/bottom
		gfx.fill(x, y, x + w, y + mountH, applyAlpha(theme.bodyDarkArgb(), alpha));
		gfx.fill(x, y + h - mountH, x + w, y + h, applyAlpha(theme.bodyDarkArgb(), alpha));
		gfx.horizontalLine(x, x + w - 1, y, applyAlpha(theme.bevelLightArgb(), alpha));
		gfx.horizontalLine(x, x + w - 1, y + h - mountH, applyAlpha(theme.bevelLightArgb(), alpha));
		// Protective steel grab bar
		gfx.fill(barX, y + 2, barX + barW, y + h - 2, applyAlpha(theme.bevelLightArgb(), alpha * 0.9f));
		gfx.verticalLine(barX, y + 2, y + h - 3, applyAlpha(0xFF707C72, alpha));
		gfx.verticalLine(barX + barW - 1, y + 2, y + h - 3, applyAlpha(theme.bevelShadowArgb(), alpha));
	}

	public static void drawTorxScrew(GuiGraphicsExtractor gfx, int cx, int cy, PanelTheme theme, float alpha) {
		gfx.fill(cx - 4, cy - 4, cx + 5, cy + 5, applyAlpha(theme.bevelShadowArgb(), alpha));
		gfx.fill(cx - 3, cy - 3, cx + 4, cy + 4, applyAlpha(0xFF565C64, alpha));
		gfx.horizontalLine(cx - 3, cx + 2, cy - 3, applyAlpha(0xFF889098, alpha));
		gfx.verticalLine(cx - 3, cy - 3, cy + 2, applyAlpha(0xFF808890, alpha));
		// Torx cross slot
		gfx.horizontalLine(cx - 2, cx + 2, cy, applyAlpha(0xFF15181C, alpha));
		gfx.verticalLine(cx, cy - 2, cy + 2, applyAlpha(0xFF15181C, alpha));
	}

	public static void drawLedLevelBar(
		GuiGraphicsExtractor gfx,
		int x,
		int y,
		int segments,
		int segW,
		int segH,
		int gap,
		float ratio01,
		int activeArgb,
		int warnArgb,
		float alpha
	) {
		int totalW = segments * segW + Math.max(0, segments - 1) * gap + 4;
		int totalH = segH + 4;
		gfx.fill(x, y, x + totalW, y + totalH, applyAlpha(0xFF0C0E10, alpha));
		gfx.outline(x, y, totalW, totalH, applyAlpha(0xFF2E343A, alpha));
		float r = clamp01(ratio01);
		int litCount = r <= 0.01f ? 0 : Math.max(1, Math.round(r * segments));
		for (int i = 0; i < segments; i++) {
			int sx = x + 2 + i * (segW + gap);
			int sy = y + 2;
			boolean lit = i < litCount;
			int col = lit
				? (i >= segments - 1 && warnArgb != 0 ? warnArgb : activeArgb)
				: 0xFF1B2024;
			if (lit) {
				gfx.fill(sx - 1, sy - 1, sx + segW + 1, sy + segH + 1, applyAlpha(col, alpha * 0.24f));
			}
			gfx.fill(sx, sy, sx + segW, sy + segH, applyAlpha(col, alpha));
		}
	}

	/**
	 * Formats frequency in kHz as {@code "88.0"} (or {@code "88.05"} when fine-tuned to 50 kHz).
	 */
	public static String formatFreqLabel(int freqKhz) {
		int clamped = RadioClientState.clampFreqKhz(freqKhz);
		if (clamped % 100 != 0) {
			return String.format(java.util.Locale.ROOT, "%.2f", clamped / 1000.0);
		}
		return String.format(java.util.Locale.ROOT, "%.1f", clamped / 1000.0);
	}

	public static int measureSevenSegmentWidth(String text, int segScale) {
		if (text == null || text.isEmpty()) {
			return 0;
		}
		int s = Math.max(1, segScale);
		int digitW = s * 4;
		int dotW = s * 2;
		int gap = Math.max(1, s);
		int width = 0;
		for (int i = 0; i < text.length(); i++) {
			char c = text.charAt(i);
			if (i > 0) {
				width += gap;
			}
			width += (c == '.') ? dotW : digitW;
		}
		return width;
	}

	public static int measureSevenSegmentHeight(int segScale) {
		return Math.max(1, segScale) * 7;
	}

	/**
	 * Crisp pixel 7-segment renderer shared by {@link VehicleRadioScreen},
	 * {@link EwJammerConfigScreen}, and Task 10 {@code TacticalRadioScreen}.
	 */
	public static void drawSevenSegmentDigits(
		GuiGraphicsExtractor gfx,
		String text,
		int x,
		int y,
		int segScale,
		int litArgb,
		int dimArgb
	) {
		if (text == null || text.isEmpty()) {
			return;
		}
		int s = Math.max(1, segScale);
		int digitW = s * 4;
		int digitH = s * 7;
		int gap = Math.max(1, s);
		int curX = x;
		for (int i = 0; i < text.length(); i++) {
			char c = text.charAt(i);
			if (c == '.') {
				gfx.fill(curX, y + digitH - s, curX + s, y + digitH, litArgb);
				curX += s * 2 + gap;
				continue;
			}
			int mask = sevenSegMask(c);
			drawOneSevenSegDigit(gfx, curX, y, s, digitW, digitH, mask, litArgb, dimArgb);
			curX += digitW + gap;
		}
	}

	private static void drawOneSevenSegDigit(
		GuiGraphicsExtractor gfx,
		int x,
		int y,
		int s,
		int w,
		int h,
		int mask,
		int litArgb,
		int dimArgb
	) {
		int midY = y + h / 2 - s / 2;
		// Segments: bit 0=A(top), 1=B(top-right), 2=C(bot-right), 3=D(bot), 4=E(bot-left), 5=F(top-left), 6=G(mid)
		drawSegRect(gfx, x + s, y, x + w - s, y + s, (mask & 1) != 0, litArgb, dimArgb);
		drawSegRect(gfx, x + w - s, y + s, x + w, midY, (mask & 2) != 0, litArgb, dimArgb);
		drawSegRect(gfx, x + w - s, midY + s, x + w, y + h - s, (mask & 4) != 0, litArgb, dimArgb);
		drawSegRect(gfx, x + s, y + h - s, x + w - s, y + h, (mask & 8) != 0, litArgb, dimArgb);
		drawSegRect(gfx, x, midY + s, x + s, y + h - s, (mask & 16) != 0, litArgb, dimArgb);
		drawSegRect(gfx, x, y + s, x + s, midY, (mask & 32) != 0, litArgb, dimArgb);
		drawSegRect(gfx, x + s, midY, x + w - s, midY + s, (mask & 64) != 0, litArgb, dimArgb);
	}

	private static void drawSegRect(
		GuiGraphicsExtractor gfx,
		int x0,
		int y0,
		int x1,
		int y1,
		boolean lit,
		int litArgb,
		int dimArgb
	) {
		if (lit) {
			gfx.fill(x0 - 1, y0 - 1, x1 + 1, y1 + 1, applyAlpha(litArgb, 0.20f));
			gfx.fill(x0, y0, x1, y1, litArgb);
		} else if ((dimArgb >>> 24) > 0) {
			gfx.fill(x0, y0, x1, y1, dimArgb);
		}
	}

	private static int sevenSegMask(char c) {
		return switch (c) {
			case '0' -> 0b0111111;
			case '1' -> 0b0000110;
			case '2' -> 0b1011011;
			case '3' -> 0b1001111;
			case '4' -> 0b1100110;
			case '5' -> 0b1101101;
			case '6' -> 0b1111101;
			case '7' -> 0b0000111;
			case '8' -> 0b1111111;
			case '9' -> 0b1101111;
			case '-' -> 0b1000000;
			default -> 0;
		};
	}

	public record IconBlitRect(
		int dstX,
		int dstY,
		int dstW,
		int dstH,
		float u,
		float v,
		int uWidth,
		int vHeight,
		int texW,
		int texH
	) {
	}

	public static IconBlitRect computeIconBlitRect(HardwareIcon icon, int x, int y, int size) {
		int safeSize = Math.max(1, size);
		return new IconBlitRect(
			x, y,
			safeSize, safeSize,
			(float) icon.uPx(), 0.0f,
			ICON_PX, ICON_PX,
			ICON_PX * ICON_COUNT, ICON_PX
		);
	}

	public static void drawIcon(GuiGraphicsExtractor gfx, HardwareIcon icon, int x, int y, int size, int tintArgb) {
		if (icon == null) {
			return;
		}
		ensureTexturesUploaded();
		IconBlitRect rect = computeIconBlitRect(icon, x, y, size);
		gfx.blit(
			GuiPipeline.TEXTURED,
			ICON_ATLAS_ID,
			rect.dstX(), rect.dstY(),
			rect.u(), rect.v(),
			rect.dstW(), rect.dstH(),
			rect.uWidth(), rect.vHeight(),
			rect.texW(), rect.texH(),
			tintArgb
		);
	}

	// ---- Interactive Pseudo-3D Widgets ----

	public interface StepListener {
		void onSteps(int deltaSteps, boolean fineShift);
	}

	public static final class Pseudo3DKnob {
		private final String stamp;
		private final int cx;
		private final int cy;
		private final int radius;
		private final boolean bounded;
		private final StepListener stepListener;

		private float normalizedValue;
		private float targetAngleRad;
		private float visualAngleRad;
		private float tickBounce;
		private boolean dragging;
		private double lastDragX;
		private double lastDragY;
		private double dragAccum;
		private int tickSoundToggle;
		private int tickEmitCount;

		public Pseudo3DKnob(
			String stamp,
			int cx,
			int cy,
			int radius,
			boolean bounded,
			StepListener stepListener
		) {
			this.stamp = Objects.requireNonNull(stamp, "stamp");
			this.cx = cx;
			this.cy = cy;
			this.radius = Math.max(12, radius);
			this.bounded = bounded;
			this.stepListener = Objects.requireNonNull(stepListener, "stepListener");
		}

		public void setNormalizedValue(float value01, boolean immediate) {
			this.normalizedValue = clamp01(value01);
			if (bounded) {
				this.targetAngleRad = (float) Math.toRadians(-135.0 + this.normalizedValue * 270.0);
			} else {
				this.targetAngleRad = (float) Math.toRadians(-135.0) + this.normalizedValue * (float) (Math.PI * 16.0);
			}
			if (immediate) {
				this.visualAngleRad = this.targetAngleRad;
			}
		}

		public void tick(float dtSec) {
			visualAngleRad = stepKnobSpringAngle(visualAngleRad, targetAngleRad, dtSec);
			if (tickBounce > 0.0f && Float.isFinite(dtSec) && dtSec > 0.0f) {
				tickBounce = Math.max(0.0f, tickBounce - dtSec * 8.0f);
			}
		}

		public boolean contains(double mx, double my) {
			double dx = mx - cx;
			double dy = my - cy;
			double hitR = radius + 6.0;
			return dx * dx + dy * dy <= hitR * hitR;
		}

		public boolean isDragging() {
			return dragging;
		}

		public boolean mouseClicked(double mx, double my, int button, boolean enabled) {
			if (button == 0 && contains(mx, my)) {
				if (!enabled) {
					return true;
				}
				dragging = true;
				lastDragX = mx;
				lastDragY = my;
				dragAccum = 0.0;
				return true;
			}
			return false;
		}

		public boolean mouseDragged(double mx, double my, boolean shiftDown, boolean enabled) {
			if (!dragging) {
				return false;
			}
			double dx = mx - lastDragX;
			double dy = my - lastDragY;
			lastDragX = mx;
			lastDragY = my;
			if (!enabled) {
				return true;
			}
			dragAccum += (-dy + dx * 0.35);
			double pxPerStep = shiftDown ? 7.5 : 5.5;
			int steps = 0;
			while (dragAccum >= pxPerStep) {
				dragAccum -= pxPerStep;
				steps++;
			}
			while (dragAccum <= -pxPerStep) {
				dragAccum += pxPerStep;
				steps--;
			}
			if (steps != 0) {
				emitSteps(steps, shiftDown);
			}
			return true;
		}

		public boolean mouseReleased(int button) {
			if (button == 0 && dragging) {
				dragging = false;
				dragAccum = 0.0;
				return true;
			}
			return false;
		}

		public boolean mouseScrolled(double mx, double my, double scrollY, boolean shiftDown, boolean enabled) {
			if (!contains(mx, my) || !Double.isFinite(scrollY) || Math.abs(scrollY) < 1e-4) {
				return false;
			}
			if (enabled) {
				emitSteps(scrollY > 0.0 ? 1 : -1, shiftDown);
			}
			return true;
		}

		int tickEmitCount() {
			return tickEmitCount;
		}

		private void emitSteps(int steps, boolean fineShift) {
			float prevNorm = normalizedValue;
			stepListener.onSteps(steps, fineShift);
			if (Math.abs(normalizedValue - prevNorm) > 1e-6f) {
				tickBounce = 1.0f;
				tickSoundToggle = (tickSoundToggle + 1) & 3;
				tickEmitCount++;
				float pitch = 0.94f + tickSoundToggle * 0.04f;
				Sector0AudioEngine.playRadioUiSound(Sector0AudioEngine.RADIO_KNOB_TICK, 0.72f, pitch);
			}
		}

		public void render(
			GuiGraphicsExtractor gfx,
			Font font,
			PanelTheme theme,
			boolean hovered,
			boolean enabled,
			float dimMul,
			float alpha
		) {
			ensureTexturesUploaded();
			float effAlpha = alpha * (enabled ? dimMul : dimMul * 0.78f);

			// 1. Scale tick arc around knob (13 radial ticks; lit LED arc dots on active range)
			int tickCount = 13;
			float tickInner = radius + 4.0f;
			float tickOuter = radius + 7.5f;
			for (int i = 0; i < tickCount; i++) {
				float frac = i / (float) (tickCount - 1);
				float rad = (float) Math.toRadians(-135.0 + frac * 270.0);
				float sx = (float) Math.sin(rad);
				float sy = (float) -Math.cos(rad);
				int tx = Math.round(cx + sx * tickOuter);
				int ty = Math.round(cy + sy * tickOuter);
				int ix = Math.round(cx + sx * tickInner);
				int iy = Math.round(cy + sy * tickInner);
				boolean dotLit = enabled && (bounded ? (normalizedValue > 0.005f && frac <= normalizedValue + 0.02f) : (i % 3 == 0));
				int tickCol = dotLit ? theme.primaryAccentArgb() : 0xFF565E66;
				gfx.fill(Math.min(ix, tx), Math.min(iy, ty), Math.max(ix, tx) + 2, Math.max(iy, ty) + 2,
					applyAlpha(tickCol, effAlpha * (dotLit ? 0.92f : 0.65f)));
			}

			// 2. Procedural 24-tooth knurled knob atlas frame wrapped mod 2*pi/24
			double toothPeriod = (2.0 * Math.PI) / KNOB_KNURL_TEETH;
			double wrapped = ((visualAngleRad % toothPeriod) + toothPeriod) % toothPeriod;
			int frameIdx = Math.floorMod((int) Math.round((wrapped / toothPeriod) * KNOB_ATLAS_FRAMES), KNOB_ATLAS_FRAMES);

			float scaleRatio = (radius * 2.0f) / (KNOB_RIM_RADIUS * 2.0f);
			int drawW = Math.round(KNOB_CELL_W * scaleRatio);
			int drawH = Math.round(KNOB_CELL_H * scaleRatio);
			int drawX = Math.round(cx - drawW * 0.5f);
			int drawY = Math.round(cy - KNOB_CAP_CENTER_Y * scaleRatio);
			int tint = applyAlpha(0xFFFFFFFF, effAlpha);

			gfx.blit(
				GuiPipeline.TEXTURED,
				KNOB_ATLAS_ID,
				drawX, drawY,
				(float) (frameIdx * KNOB_CELL_W), (float) theme.knobMaterial().vPx(),
				drawW, drawH,
				KNOB_CELL_W, KNOB_CELL_H,
				KNOB_CELL_W * KNOB_ATLAS_FRAMES, KNOB_CELL_H * 2,
				tint
			);

			// Hover rim highlight
			if (hovered || dragging) {
				int rHover = radius + 1;
				for (int step = 0; step < 24; step++) {
					double a = step * (Math.PI * 2.0 / 24.0);
					int hx = Math.round(cx + (float) Math.cos(a) * rHover);
					int hy = Math.round(cy + (float) Math.sin(a) * rHover);
					gfx.fill(hx, hy, hx + 1, hy + 1, applyAlpha(theme.primaryAccentArgb(), effAlpha * 0.55f));
				}
			}

			// 3. Recessed glowing pointer notch rotating at visualAngleRad (+ tiny tactile bounce)
			float pointerAngle = visualAngleRad + tickBounce * 0.04f;
			float pxDir = (float) Math.sin(pointerAngle);
			float pyDir = (float) -Math.cos(pointerAngle);
			int notchCol = enabled ? theme.primaryAccentArgb() : 0xFF565E62;
			float rStart = radius * 0.25f;
			float rEnd = radius * 0.78f;
			for (int s = 0; s <= 10; s++) {
				float dist = rStart + (rEnd - rStart) * (s / 10.0f);
				int nx = Math.round(cx + pxDir * dist);
				int ny = Math.round(cy + pyDir * dist);
				// Recessed shadow right/down of notch + bright glowing indicator core
				gfx.fill(nx + 1, ny + 1, nx + 2, ny + 2, applyAlpha(0xAA000000, effAlpha));
				gfx.fill(nx - 1, ny - 1, nx + 2, ny + 2, applyAlpha(notchCol, effAlpha * 0.26f));
				gfx.fill(nx, ny, nx + 1, ny + 1, applyAlpha(notchCol, effAlpha));
			}

			// 4. Stamped hardware label below skirt
			if (font != null && !stamp.isEmpty()) {
				int textW = font.width(stamp);
				gfx.text(font, stamp, cx - textW / 2, cy + radius + 9, applyAlpha(theme.labelStampArgb(), effAlpha), false);
			}
		}
	}

	public static final class Pseudo3DButton {
		private final int x;
		private final int y;
		private final int w;
		private final int h;
		private String stamp;
		private final HardwareIcon icon;
		private final boolean latchable;
		private final boolean pulseWhenLit;
		private final Runnable onPress;

		private int ledArgb;
		private boolean lit;
		private boolean latched;
		private boolean pointerDown;
		private float momentaryHoldTimerS;
		private float pressDepth;
		private float ledGlow;

		public Pseudo3DButton(
			int x,
			int y,
			int w,
			int h,
			String stamp,
			HardwareIcon icon,
			boolean latchable,
			int ledArgb,
			boolean pulseWhenLit,
			Runnable onPress
		) {
			this.x = x;
			this.y = y;
			this.w = w;
			this.h = h;
			this.stamp = stamp == null ? "" : stamp;
			this.icon = icon;
			this.latchable = latchable;
			this.ledArgb = ledArgb;
			this.pulseWhenLit = pulseWhenLit;
			this.onPress = Objects.requireNonNull(onPress, "onPress");
		}

		public void setLit(boolean lit) {
			this.lit = lit;
		}

		public void setLedArgb(int ledArgb) {
			this.ledArgb = ledArgb;
		}

		public void setStamp(String stamp) {
			this.stamp = stamp == null ? "" : stamp;
		}

		public void setLatched(boolean latched) {
			this.latched = latched;
		}

		public void snapState(boolean lit, boolean latched) {
			this.lit = lit;
			this.latched = latched;
			this.ledGlow = lit ? 1.0f : 0.0f;
			this.pressDepth = (latchable && latched) ? 0.68f : 0.0f;
		}

		public void tick(float dtSec) {
			if (momentaryHoldTimerS > 0.0f && Float.isFinite(dtSec) && dtSec > 0.0f) {
				momentaryHoldTimerS = Math.max(0.0f, momentaryHoldTimerS - dtSec);
			}
			float targetDepth = (pointerDown || momentaryHoldTimerS > 0.0f)
				? 1.0f
				: ((latchable && latched) ? 0.68f : 0.0f);
			pressDepth = stepButtonSpring(pressDepth, targetDepth, dtSec);
			ledGlow = stepLedGlow(ledGlow, lit, dtSec);
		}

		public boolean contains(double mx, double my) {
			return mx >= x - 1 && mx <= x + w + 1 && my >= y - 1 && my <= y + h + 2;
		}

		public boolean mouseClicked(double mx, double my, int button, boolean enabled) {
			if (button == 0 && contains(mx, my)) {
				if (!enabled) {
					return true;
				}
				pointerDown = true;
				momentaryHoldTimerS = 0.065f;
				onPress.run();
				return true;
			}
			return false;
		}

		public boolean mouseReleased(int button) {
			if (button == 0 && pointerDown) {
				pointerDown = false;
				return true;
			}
			return false;
		}

		public void render(
			GuiGraphicsExtractor gfx,
			Font font,
			PanelTheme theme,
			double timeSec,
			boolean hovered,
			boolean enabled,
			float dimMul,
			float alpha
		) {
			float effAlpha = alpha * (enabled ? dimMul : dimMul * 0.72f);
			float pulse = (pulseWhenLit && lit) ? computePulse01(timeSec) : 1.0f;
			float glow = ledGlow * pulse * (enabled ? 1.0f : 0.25f);

			// 1. Recessed dark housing well
			gfx.fill(x - 2, y - 2, x + w + 2, y + h + 4, applyAlpha(0xFF0A0C0E, effAlpha));
			gfx.outline(x - 2, y - 2, w + 4, h + 6, applyAlpha(theme.bevelShadowArgb(), effAlpha));

			// Reflected colored LED spill onto adjacent metal well lip
			if (glow > 0.05f) {
				gfx.outline(x - 2, y - 2, w + 4, h + 6, applyAlpha(ledArgb, effAlpha * 0.32f * glow));
			}

			// 2. Physical travel offset (up-left when released, +2..3 px down-right into well when pressed)
			int sinkY = Math.round(pressDepth * 3.0f);
			int sinkX = Math.round(pressDepth * 1.0f);
			int bx = (x - 1) + sinkX;
			int by = (y - 2) + sinkY;

			// Bottom 3D extrusion face shrinks as button enters well; drop shadow sits below extrusion and collapses
			int extrudeH = Math.max(1, Math.round((1.0f - pressDepth) * 3.0f));
			int skirtBottom = by + h - 1 + extrudeH;
			int shadowH = Math.max(0, Math.round((1.0f - pressDepth) * 3.0f));
			if (shadowH > 0) {
				gfx.fill(bx + 1, skirtBottom, bx + w + 1, skirtBottom + shadowH, applyAlpha(0x88000000, effAlpha));
			}

			int faceCol = hovered && enabled ? scaleRgb(theme.bodyBaseArgb(), 1.15f) : theme.bodyBaseArgb();
			if (pressDepth > 0.5f) {
				faceCol = scaleRgb(faceCol, 0.90f);
			}
			int bottomEdgeCol = scaleRgb(theme.bodyDarkArgb(), 0.72f);

			gfx.fill(bx, by + h - 1, bx + w, skirtBottom, applyAlpha(bottomEdgeCol, effAlpha));
			gfx.fill(bx, by, bx + w, by + h, applyAlpha(faceCol, effAlpha));

			// Top specular bevel fades slightly when depressed
			int topBevelCol = scaleRgb(theme.bevelLightArgb(), 1.0f - pressDepth * 0.35f);
			gfx.horizontalLine(bx, bx + w - 1, by, applyAlpha(topBevelCol, effAlpha));
			gfx.verticalLine(bx, by, by + h - 1, applyAlpha(topBevelCol, effAlpha * 0.85f));
			gfx.verticalLine(bx + w - 1, by, by + h - 1, applyAlpha(theme.bevelShadowArgb(), effAlpha));

			// 3. 2-layer backlit LED bloom & icon/lens inside button face
			int unlitGlass = 0xFF1F2429;
			int activeCol = lerpArgb(unlitGlass, ledArgb, glow);

			// Backlit LED strip bar along top edge of keycap
			int barW = Math.max(8, w - 12);
			int barX = bx + (w - barW) / 2;
			int barY = by + 3;
			if (glow > 0.04f) {
				// Soft outer pixel halo bloom
				gfx.fill(barX - 2, barY - 2, barX + barW + 2, barY + 5, applyAlpha(ledArgb, effAlpha * 0.25f * glow));
				gfx.fill(bx - 1, by - 1, bx + w + 1, by + h + 1, applyAlpha(ledArgb, effAlpha * 0.14f * glow));
			}
			gfx.fill(barX, barY, barX + barW, barY + 2, applyAlpha(activeCol, effAlpha));

			boolean tallSquare = h >= 30;
			int contentCol = glow > 0.15f ? lerpArgb(0xFFB4BDC6, ledArgb, 0.65f * glow) : 0xFFA2ABB4;
			if (icon != null) {
				int iconSize = tallSquare ? 16 : (stamp.isEmpty() ? 12 : 10);
				int ix = bx + (w - iconSize) / 2;
				int iy = tallSquare ? (by + 9) : (stamp.isEmpty() ? (by + 8) : (by + 8));
				if (!tallSquare && !stamp.isEmpty()) {
					ix = bx + 4;
				}
				if (glow > 0.08f) {
					drawIcon(gfx, icon, ix - 1, iy, iconSize, applyAlpha(ledArgb, effAlpha * 0.28f * glow));
				}
				drawIcon(gfx, icon, ix, iy, iconSize, applyAlpha(contentCol, effAlpha));
			}

			if (font != null && !stamp.isEmpty()) {
				int textW = font.width(stamp);
				int tx;
				int ty;
				if (tallSquare) {
					tx = bx + (w - textW) / 2;
					ty = by + h - 10;
				} else if (icon != null) {
					tx = bx + 16 + (w - 18 - textW) / 2;
					ty = by + (h - 7) / 2 + 1;
				} else {
					tx = bx + (w - textW) / 2;
					ty = by + (h - 7) / 2 + 1;
				}
				gfx.text(font, stamp, tx, ty, applyAlpha(contentCol, effAlpha), false);
			}
		}
	}

	/**
	 * Pure-Java testable 2-phase (0.22 s) flip-guard toggle state machine.
	 */
	public static final class GuardedToggleState {
		private boolean targetOn;
		private boolean engaged;
		private float coverOpen01;
		private float lever01;

		public GuardedToggleState(boolean initialOn) {
			snap(initialOn);
		}

		public void snap(boolean on) {
			this.targetOn = on;
			this.engaged = on;
			this.coverOpen01 = on ? 1.0f : 0.0f;
			this.lever01 = on ? 1.0f : 0.0f;
		}

		public void click() {
			targetOn = !targetOn;
		}

		/**
		 * Advances the 2-phase animation. Returns {@code true} on the frame when {@link #isEngaged()} transitions.
		 */
		public boolean tick(float dtSec) {
			if (!Float.isFinite(dtSec) || dtSec <= 0.0f) {
				return false;
			}
			boolean prevEngaged = engaged;
			float rem = dtSec;
			if (targetOn) {
				if (coverOpen01 < 1.0f) {
					float needed = (1.0f - coverOpen01) * GUARD_COVER_TIME_S;
					if (rem >= needed) {
						coverOpen01 = 1.0f;
						rem -= needed;
					} else {
						coverOpen01 += rem / GUARD_COVER_TIME_S;
						rem = 0.0f;
					}
				}
				if (rem > 0.0f && lever01 < 1.0f) {
					lever01 = Math.min(1.0f, lever01 + rem / GUARD_LEVER_TIME_S);
				}
				if (lever01 >= 0.5f) {
					engaged = true;
				}
			} else {
				if (lever01 > 0.0f) {
					float needed = lever01 * GUARD_LEVER_TIME_S;
					if (rem >= needed) {
						lever01 = 0.0f;
						rem -= needed;
					} else {
						lever01 -= rem / GUARD_LEVER_TIME_S;
						rem = 0.0f;
					}
				}
				if (rem > 0.0f && coverOpen01 > 0.0f) {
					coverOpen01 = Math.max(0.0f, coverOpen01 - rem / GUARD_COVER_TIME_S);
				}
				if (lever01 <= 0.5f) {
					engaged = false;
				}
			}
			return engaged != prevEngaged;
		}

		public boolean isAnimating() {
			return targetOn != engaged;
		}

		public boolean targetOn() {
			return targetOn;
		}

		public boolean isEngaged() {
			return engaged;
		}

		public float coverOpen01() {
			return coverOpen01;
		}

		public float lever01() {
			return lever01;
		}
	}

	public record GuardedToggleLayout(
		int beaconCy,
		int txLabelY,
		int swTop,
		int swBot,
		int hingeY,
		int openCoverTopY,
		int openCoverBotY,
		int pwrLabelY
	) {
	}

	public static final class Pseudo3DGuardedToggle {
		private final int x;
		private final int y;
		private final int w;
		private final int h;
		private final GuardedToggleState state;
		private final java.util.function.Consumer<Boolean> onToggleCommitted;
		private final String topLabel;
		private final String bottomLabel;
		private float beaconGlow;

		public static GuardedToggleLayout computeLayout(int y, int h) {
			int beaconCy = y + 10;
			int txLabelY = beaconCy + 7;
			int swTop = y + 35;
			int swBot = y + h - 13;
			int hingeY = swTop - 2;
			return new GuardedToggleLayout(
				beaconCy,
				txLabelY,
				swTop,
				swBot,
				hingeY,
				hingeY - 5,
				hingeY + 1,
				y + h - 10
			);
		}

		public Pseudo3DGuardedToggle(
			int x,
			int y,
			int w,
			int h,
			boolean initialOn,
			java.util.function.Consumer<Boolean> onToggleCommitted
		) {
			this(x, y, w, h, "TX", "PWR", initialOn, onToggleCommitted);
		}

		public Pseudo3DGuardedToggle(
			int x,
			int y,
			int w,
			int h,
			String topLabel,
			String bottomLabel,
			boolean initialOn,
			java.util.function.Consumer<Boolean> onToggleCommitted
		) {
			this.x = x;
			this.y = y;
			this.w = w;
			this.h = h;
			this.topLabel = topLabel != null ? topLabel : "TX";
			this.bottomLabel = bottomLabel != null ? bottomLabel : "PWR";
			this.state = new GuardedToggleState(initialOn);
			this.beaconGlow = initialOn ? 1.0f : 0.0f;
			this.onToggleCommitted = Objects.requireNonNull(onToggleCommitted, "onToggleCommitted");
		}

		public GuardedToggleState state() {
			return state;
		}

		public void snapState(boolean on) {
			state.snap(on);
			beaconGlow = on ? 1.0f : 0.0f;
		}

		public void tick(float dtSec) {
			if (state.tick(dtSec)) {
				Sector0AudioEngine.playRadioUiSound(
					Sector0AudioEngine.RADIO_TOGGLE_CLUNK,
					0.88f,
					state.isEngaged() ? 1.05f : 0.92f
				);
				onToggleCommitted.accept(state.isEngaged());
			}
			beaconGlow = stepLedGlow(beaconGlow, state.isEngaged(), dtSec);
		}

		public void flushPendingOnClose() {
			if (state.targetOn() != state.isEngaged()) {
				boolean target = state.targetOn();
				state.snap(target);
				onToggleCommitted.accept(target);
			}
		}

		public boolean contains(double mx, double my) {
			return mx >= x - 2 && mx <= x + w + 2 && my >= y - 4 && my <= y + h + 2;
		}

		public boolean mouseClicked(double mx, double my, int button) {
			if (button == 0 && contains(mx, my)) {
				state.click();
				Sector0AudioEngine.playRadioUiSound(Sector0AudioEngine.RADIO_BUTTON_PRESS, 0.55f, 1.15f);
				return true;
			}
			return false;
		}

		public void render(GuiGraphicsExtractor gfx, Font font, PanelTheme theme, double timeSec, boolean hovered, float alpha) {
			// Heavy recessed steel housing around guarded toggle
			gfx.fill(x, y, x + w, y + h, applyAlpha(0xFF14171A, alpha));
			gfx.outline(x, y, w, h, applyAlpha(theme.bevelShadowArgb(), alpha));
			gfx.horizontalLine(x, x + w - 1, y, applyAlpha(theme.bevelLightArgb(), alpha * 0.65f));

			GuardedToggleLayout layout = computeLayout(y, h);

			// Top pulsing red TX beacon LED
			int beaconCx = x + w / 2;
			int beaconCy = layout.beaconCy();
			float pulse = state.isEngaged() ? computePulse01(timeSec) : 1.0f;
			float glow = beaconGlow * pulse;
			if (glow > 0.04f) {
				gfx.fill(beaconCx - 8, beaconCy - 7, beaconCx + 9, beaconCy + 8, applyAlpha(0xFFFF241A, alpha * 0.24f * glow));
				gfx.fill(beaconCx - 6, beaconCy - 5, beaconCx + 7, beaconCy + 6, applyAlpha(0xFFFF3A28, alpha * 0.42f * glow));
			}
			gfx.fill(beaconCx - 4, beaconCy - 4, beaconCx + 5, beaconCy + 5, applyAlpha(0xFF0A0C0E, alpha));
			int ledCore = lerpArgb(0xFF3A1412, 0xFFFF3428, glow);
			gfx.fill(beaconCx - 3, beaconCy - 3, beaconCx + 4, beaconCy + 4, applyAlpha(ledCore, alpha));
			gfx.fill(beaconCx - 2, beaconCy - 2, beaconCx, beaconCy, applyAlpha(lerpArgb(0xFF522220, 0xFFFFC0B8, glow), alpha));

			if (font != null) {
				int txW = font.width(topLabel);
				gfx.text(font, topLabel, beaconCx - txW / 2, layout.txLabelY(), applyAlpha(glow > 0.3f ? 0xFFFF6E5E : theme.labelStampArgb(), alpha), false);
			}

			// Recessed switch socket
			int swCx = x + w / 2;
			int swTop = layout.swTop();
			int swBot = layout.swBot();
			int swCy = (swTop + swBot) / 2;
			int swW = w - 14;
			int swX0 = swCx - swW / 2;
			gfx.fill(swX0, swTop, swX0 + swW, swBot, applyAlpha(0xFF0B0D0F, alpha));
			gfx.outline(swX0, swTop, swW, swBot - swTop, applyAlpha(hovered ? 0xFF8A949E : 0xFF3A4046, alpha));

			// Hex nut collar at lever base
			gfx.fill(swCx - 5, swCy - 4, swCx + 6, swCy + 5, applyAlpha(0xFF5B626A, alpha));
			gfx.fill(swCx - 3, swCy - 2, swCx + 4, swCy + 3, applyAlpha(0xFF282D32, alpha));

			// Metallic toggle bat lever (down when 0, up when 1)
			float leverDir = 1.0f - state.lever01() * 2.0f; // +1 = down, -1 = up
			int tipY = Math.round(swCy + leverDir * 11.0f);
			int shaftTop = Math.min(swCy, tipY);
			int shaftBot = Math.max(swCy, tipY);
			gfx.fill(swCx - 2, shaftTop, swCx + 3, shaftBot + 1, applyAlpha(0xFF9EA6B0, alpha));
			gfx.verticalLine(swCx - 2, shaftTop, shaftBot, applyAlpha(0xFFD8E0E8, alpha));
			gfx.verticalLine(swCx + 2, shaftTop, shaftBot, applyAlpha(0xFF454C52, alpha));
			// Metallic ball tip
			gfx.fill(swCx - 3, tipY - 3, swCx + 4, tipY + 4, applyAlpha(0xFFAEB8C2, alpha));
			gfx.fill(swCx - 2, tipY - 2, swCx + 1, tipY + 1, applyAlpha(0xFFE8F0F6, alpha));

			// Red translucent flip-guard safety cover hinged at swTop - 2
			int hingeY = layout.hingeY();
			float closed01 = 1.0f - state.coverOpen01();
			if (closed01 > 0.04f) {
				int coverH = Math.max(4, Math.round((swBot - hingeY + 2) * closed01));
				int cy0 = hingeY;
				int cy1 = hingeY + coverH;
				int cx0 = swX0 - 2;
				int cx1 = swX0 + swW + 2;
				gfx.fill(cx0 + 2, cy0 + 2, cx1 + 2, cy1 + 2, applyAlpha(0x55000000, alpha * closed01));
				gfx.fill(cx0, cy0, cx1, cy1, applyAlpha(0xCC9A1A18, alpha));
				gfx.outline(cx0, cy0, cx1 - cx0, cy1 - cy0, applyAlpha(0xFFEF4B3D, alpha));
				// Diagonal specular glare across acrylic cover
				for (int g = 2; g < coverH - 2 && g < (cx1 - cx0) - 4; g += 3) {
					gfx.fill(cx0 + 2 + g, cy0 + 2, cx0 + 4 + g, cy0 + 4, applyAlpha(0x48FFFFFF, alpha));
				}
			} else {
				// Flipped-open red cover silhouette parked above hinge
				int cx0 = swX0 - 2;
				int cx1 = swX0 + swW + 2;
				int openTop = layout.openCoverTopY();
				int openBot = layout.openCoverBotY();
				gfx.fill(cx0, openTop, cx1, openBot, applyAlpha(0xD8B4221E, alpha));
				gfx.outline(cx0, openTop, cx1 - cx0, openBot - openTop, applyAlpha(0xFFF25546, alpha));
			}

			// Steel hinge bracket at top of switch socket
			gfx.fill(swX0 - 2, hingeY - 1, swX0 + swW + 2, hingeY + 2, applyAlpha(0xFF606870, alpha));

			// Bottom plate stamp
			if (font != null) {
				int pW = font.width(bottomLabel);
				gfx.text(font, bottomLabel, swCx - pW / 2, layout.pwrLabelY(), applyAlpha(theme.labelStampArgb(), alpha), false);
			}
		}
	}
}
