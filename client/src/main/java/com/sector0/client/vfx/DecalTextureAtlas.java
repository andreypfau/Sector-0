package com.sector0.client.vfx;

import com.mojang.blaze3d.platform.NativeImage;
import com.mojang.blaze3d.platform.NativeImage.Format;
import com.mojang.blaze3d.systems.RenderSystem;
import com.mojang.renderpearl.api.textures.FilterMode;
import com.mojang.renderpearl.api.textures.GpuSampler;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.protocol.Sector0Messages.DecalKind;
import java.util.Objects;
import net.minecraft.client.Minecraft;
import net.minecraft.client.renderer.texture.TextureManager;
import net.minecraft.client.renderer.texture.TextureResources;
import net.minecraft.resources.Identifier;

/**
 * Generates deterministic 16x16 nearest-neighbor pixel-art decal sprites packed into a 32x32
 * atlas plus a solid white pixel texture for lit/translucent voxel VFX geometry.
 */
public final class DecalTextureAtlas {
	public static final int TILE_PX = 16;
	public static final int ATLAS_PX = 32;
	public static final int SMOKE_PUFF_PX = 64;
	public static final int TRACK_TREAD_PX = 32;
	public static final int BLOOD_SPLAT_PX = 64;

	private final Identifier atlasTextureId = Identifier.fromNamespaceAndPath(
		Sector0ClientMod.MOD_ID,
		"vfx/decal_atlas"
	);
	private final Identifier solidWhiteTextureId = Identifier.fromNamespaceAndPath(
		Sector0ClientMod.MOD_ID,
		"vfx/solid_white"
	);
	private final Identifier smokePuffTextureId = Identifier.fromNamespaceAndPath(
		Sector0ClientMod.MOD_ID,
		"vfx/smoke_puff"
	);
	private final Identifier trackTreadTextureId = Identifier.fromNamespaceAndPath(
		Sector0ClientMod.MOD_ID,
		"vfx/track_tread"
	);
	private final Identifier bloodSplatTextureId = Identifier.fromNamespaceAndPath(
		Sector0ClientMod.MOD_ID,
		"vfx/blood_splat"
	);
	private boolean uploaded;

	public Identifier atlasTextureId() {
		return atlasTextureId;
	}

	public Identifier solidWhiteTextureId() {
		return solidWhiteTextureId;
	}

	public Identifier smokePuffTextureId() {
		return smokePuffTextureId;
	}

	public Identifier trackTreadTextureId() {
		return trackTreadTextureId;
	}

	public Identifier bloodSplatTextureId() {
		return bloodSplatTextureId;
	}

	public static float[] uvBounds(DecalKind kind) {
		Objects.requireNonNull(kind, "kind");
		return switch (kind) {
			case BLAST_SCORCH -> new float[] {0.0f, 0.0f, 0.5f, 0.5f};
			case SHRAPNEL_CHIPS -> new float[] {0.5f, 0.0f, 1.0f, 0.5f};
			case TRACK_RUT -> new float[] {0.0f, 0.5f, 0.5f, 1.0f};
			case BLOOD_POOL -> new float[] {0.5f, 0.5f, 1.0f, 1.0f};
		};
	}

	public void ensureUploaded() {
		if (uploaded) {
			return;
		}
		TextureManager manager = Minecraft.getInstance().getTextureManager();
		GpuSampler nearestClamp = RenderSystem.getSamplerCache().getClampToEdge(FilterMode.NEAREST);
		GpuSampler linearClamp = RenderSystem.getSamplerCache().getClampToEdge(FilterMode.LINEAR);

		try (NativeImage atlas = new NativeImage(Format.RGBA, ATLAS_PX, ATLAS_PX, true)) {
			paintBlastScorch(atlas, 0, 0);
			paintShrapnelChips(atlas, TILE_PX, 0);
			paintTrackRut(atlas, 0, TILE_PX);
			paintBloodPool(atlas, TILE_PX, TILE_PX);
			manager.register(
				atlasTextureId,
				TextureResources.from2dImage(atlasTextureId::toString, atlas, nearestClamp)
			);
		}

		try (NativeImage white = new NativeImage(Format.RGBA, 4, 4, true)) {
			for (int y = 0; y < 4; y++) {
				for (int x = 0; x < 4; x++) {
					white.setPixel(x, y, 0xFFFFFFFF);
				}
			}
			manager.register(
				solidWhiteTextureId,
				TextureResources.from2dImage(solidWhiteTextureId::toString, white, nearestClamp)
			);
		}

		try (NativeImage smoke = new NativeImage(Format.RGBA, SMOKE_PUFF_PX, SMOKE_PUFF_PX, true)) {
			int[] pixels = generateSmokePuffPixels(SMOKE_PUFF_PX);
			for (int y = 0; y < SMOKE_PUFF_PX; y++) {
				int row = y * SMOKE_PUFF_PX;
				for (int x = 0; x < SMOKE_PUFF_PX; x++) {
					smoke.setPixel(x, y, pixels[row + x]);
				}
			}
			manager.register(
				smokePuffTextureId,
				TextureResources.from2dImage(smokePuffTextureId::toString, smoke, linearClamp)
			);
		}

		try (NativeImage tread = new NativeImage(Format.RGBA, TRACK_TREAD_PX, TRACK_TREAD_PX, true)) {
			int[] pixels = generateTrackTreadPixels(TRACK_TREAD_PX);
			for (int y = 0; y < TRACK_TREAD_PX; y++) {
				int row = y * TRACK_TREAD_PX;
				for (int x = 0; x < TRACK_TREAD_PX; x++) {
					tread.setPixel(x, y, pixels[row + x]);
				}
			}
			manager.register(
				trackTreadTextureId,
				TextureResources.from2dImage(trackTreadTextureId::toString, tread, linearClamp)
			);
		}

		try (NativeImage blood = new NativeImage(Format.RGBA, BLOOD_SPLAT_PX, BLOOD_SPLAT_PX, true)) {
			int[] pixels = generateBloodSplatPixels(BLOOD_SPLAT_PX);
			for (int y = 0; y < BLOOD_SPLAT_PX; y++) {
				int row = y * BLOOD_SPLAT_PX;
				for (int x = 0; x < BLOOD_SPLAT_PX; x++) {
					blood.setPixel(x, y, pixels[row + x]);
				}
			}
			manager.register(
				bloodSplatTextureId,
				TextureResources.from2dImage(bloodSplatTextureId::toString, blood, linearClamp)
			);
		}

		uploaded = true;
	}

	/**
	 * Generates an organic multi-lobe billowy smoke puff sprite ({@code size x size} ARGB)
	 * with asymmetric cumulus lobes, domain-warped fBM wisps, dense core, and smooth alpha falloff.
	 */
	static int[] generateSmokePuffPixels(int size) {
		int[] out = new int[size * size];
		float inv = 1.0f / size;
		// Asymmetric overlapping cumulus lobes extending to varied radii to eliminate concentric-disc edges.
		float[][] lobes = {
			{ 0.00f,  0.02f, 0.52f, 1.00f},
			{-0.30f, -0.22f, 0.44f, 0.86f},
			{ 0.34f, -0.14f, 0.40f, 0.84f},
			{-0.26f,  0.28f, 0.42f, 0.82f},
			{ 0.28f,  0.24f, 0.44f, 0.80f},
			{ 0.04f, -0.38f, 0.36f, 0.78f},
			{-0.44f,  0.04f, 0.34f, 0.74f},
			{ 0.42f,  0.08f, 0.32f, 0.72f},
			{-0.06f,  0.40f, 0.34f, 0.70f}
		};
		for (int y = 0; y < size; y++) {
			float ny = ((y + 0.5f) * inv) * 2.0f - 1.0f;
			for (int x = 0; x < size; x++) {
				float nx = ((x + 0.5f) * inv) * 2.0f - 1.0f;
				float r = (float) Math.sqrt(nx * nx + ny * ny);
				if (r >= 0.99f) {
					continue;
				}
				// Domain warp pulls lobe boundaries into swirling turbulent wisps instead of geometric circles.
				float wx = (valueNoise(nx * 2.8f + 4.3f, ny * 2.8f + 1.9f, 107) - 0.5f) * 0.24f;
				float wy = (valueNoise(nx * 2.8f + 11.2f, ny * 2.8f + 7.6f, 151) - 0.5f) * 0.24f;
				float sx = nx + wx;
				float sy = ny + wy;

				float lobeSum = 0.0f;
				float lobeMax = 0.0f;
				for (float[] l : lobes) {
					float dx = sx - l[0];
					float dy = sy - l[1];
					float d = (float) Math.sqrt(dx * dx + dy * dy) / l[2];
					if (d < 1.0f) {
						float u = 1.0f - d * d;
						float w = u * u * l[3];
						lobeSum += w * 0.42f;
						lobeMax = Math.max(lobeMax, w);
					}
				}
				float shape = Math.min(1.0f, lobeMax * 0.78f + lobeSum * 0.48f);

				float n1 = valueNoise(sx * 3.1f + 7.1f, sy * 3.1f + 3.4f, 211);
				float n2 = valueNoise(sx * 6.4f + 13.7f, sy * 6.4f + 9.2f, 353);
				float n3 = valueNoise(sx * 12.0f + 2.3f, sy * 12.0f + 19.1f, 509);
				float fbm = n1 * 0.52f + n2 * 0.32f + n3 * 0.16f;

				// Broad soft border taper so billowing cloud wisps feather gently without concentric rings.
				float borderGuard = 1.0f - smoothstep(0.58f, 0.98f, r);
				float rawDensity = shape * 1.02f + (fbm - 0.50f) * (0.52f * (1.1f - shape * 0.50f));
				float alphaF = smoothstep(0.08f, 0.90f, rawDensity) * borderGuard * 0.95f;
				int a = Math.clamp(Math.round(alphaF * 255.0f), 0, 255);
				if (a <= 2) {
					continue;
				}
				// Subtle volumetric cumulus self-shading (bright sunlit crown, slightly shaded crevices).
				float lit = Math.clamp(0.80f - nx * 0.07f - ny * 0.12f + (fbm - 0.48f) * 0.22f + shape * 0.08f, 0.64f, 1.0f);
				int rCol = Math.clamp(Math.round(lit * 250.0f), 0, 255);
				int gCol = Math.clamp(Math.round(lit * 252.0f), 0, 255);
				int bCol = Math.clamp(Math.round(lit * 255.0f), 0, 255);
				out[y * size + x] = (a << 24) | (rCol << 16) | (gCol << 8) | bCol;
			}
		}
		return out;
	}

	/**
	 * Generates a terrain-tintable rubber-pad chevron track tread sprite ({@code size x size} ARGB)
	 * with twin track-pad blocks, subtle chevron grouser relief, and feathered front/back ends
	 * so arbitrarily oriented diagonal track segments blend into a continuous ribbon.
	 */
	static int[] generateTrackTreadPixels(int size) {
		int[] out = new int[size * size];
		float inv = 1.0f / size;
		for (int y = 0; y < size; y++) {
			float v = (y + 0.5f) * inv;
			float endFeather = smoothstep(0.0f, 0.16f, v) * (1.0f - smoothstep(0.84f, 1.0f, v));
			if (endFeather <= 0.005f) {
				continue;
			}
			for (int x = 0; x < size; x++) {
				float u = (x + 0.5f) * inv;
				float ax = Math.abs(u * 2.0f - 1.0f);
				float sideFeather = 1.0f - smoothstep(0.78f, 0.98f, ax);
				if (sideFeather <= 0.005f) {
					continue;
				}
				// Twin rubber-pad tracks with central guide-horn trough.
				float centerGroove = smoothstep(0.04f, 0.16f, ax);
				float padMask = (0.35f + 0.65f * centerGroove) * sideFeather;

				// 4 angled chevron grouser bars per segment.
				float chevron = v * 4.0f + ax * 0.32f;
				float frac = chevron - (float) Math.floor(chevron);
				float grouser = (frac < 0.54f) ? 1.0f : 0.34f;
				float grain = 0.88f + 0.12f * ((pixelHash(x, y, 277) & 0xFF) / 255.0f);

				float alphaF = endFeather * padMask * (0.28f + 0.62f * grouser) * grain;
				int a = Math.clamp(Math.round(alphaF * 235.0f), 0, 235);
				if (a <= 3) {
					continue;
				}
				// Deep pressed grousers are slightly darker than raised soil ridges (multiplied by terrain vertex tint).
				float shade = (grouser > 0.6f ? 0.82f : 1.0f) * grain;
				int lum = Math.clamp(Math.round(shade * 255.0f), 140, 255);
				out[y * size + x] = (a << 24) | (lum << 16) | (lum << 8) | lum;
			}
		}
		return out;
	}

	/**
	 * Generates an organic multi-lobe blood pool and splatter sprite ({@code size x size} ARGB)
	 * with a dark coagulated crimson core ({@code 0xFF560508}), rich arterial edges ({@code 0xFF9C0E14}),
	 * irregular outer splash droplets, and feathered alpha fading cleanly to zero at all borders.
	 */
	static int[] generateBloodSplatPixels(int size) {
		int[] out = new int[size * size];
		float inv = 1.0f / size;
		// Asymmetric puddle lobes + outer satellite splash droplets.
		float[][] lobes = {
			{ 0.00f,  0.00f, 0.56f, 1.00f},
			{-0.26f, -0.18f, 0.42f, 0.88f},
			{ 0.30f, -0.12f, 0.38f, 0.86f},
			{-0.18f,  0.28f, 0.40f, 0.84f},
			{ 0.24f,  0.24f, 0.36f, 0.82f},
			{ 0.05f, -0.38f, 0.30f, 0.76f},
			{-0.42f,  0.08f, 0.28f, 0.72f},
			{ 0.44f,  0.06f, 0.26f, 0.70f},
			// Outer micro splatter droplets for directional realism.
			{ 0.66f, -0.30f, 0.12f, 0.68f},
			{-0.64f, -0.34f, 0.11f, 0.65f},
			{ 0.58f,  0.46f, 0.10f, 0.64f},
			{-0.56f,  0.50f, 0.13f, 0.66f},
			{ 0.12f, -0.70f, 0.11f, 0.64f},
			{-0.14f,  0.70f, 0.10f, 0.62f}
		};
		for (int y = 0; y < size; y++) {
			float ny = ((y + 0.5f) * inv) * 2.0f - 1.0f;
			for (int x = 0; x < size; x++) {
				float nx = ((x + 0.5f) * inv) * 2.0f - 1.0f;
				float r = (float) Math.sqrt(nx * nx + ny * ny);
				if (r >= 0.98f) {
					continue;
				}
				float wx = (valueNoise(nx * 3.4f + 5.1f, ny * 3.4f + 2.7f, 613) - 0.5f) * 0.22f;
				float wy = (valueNoise(nx * 3.4f + 13.4f, ny * 3.4f + 8.3f, 709) - 0.5f) * 0.22f;
				float sx = nx + wx;
				float sy = ny + wy;

				float lobeMax = 0.0f;
				float lobeSum = 0.0f;
				for (int i = 0; i < lobes.length; i++) {
					float[] l = lobes[i];
					float dx = sx - l[0];
					float dy = sy - l[1];
					float d = (float) Math.sqrt(dx * dx + dy * dy) / l[2];
					if (d < 1.0f) {
						float u = 1.0f - d * d;
						float w = u * u * l[3];
						lobeMax = Math.max(lobeMax, w);
						if (i < 8) {
							lobeSum += w * 0.34f;
						}
					}
				}
				float shape = Math.min(1.0f, lobeMax * 0.86f + lobeSum * 0.42f);
				float n1 = valueNoise(sx * 4.2f + 1.7f, sy * 4.2f + 6.9f, 821);
				float n2 = valueNoise(sx * 9.5f + 9.3f, sy * 9.5f + 4.1f, 947);
				float fbm = n1 * 0.65f + n2 * 0.35f;

				float borderGuard = 1.0f - smoothstep(0.74f, 0.97f, r);
				float density = shape * 1.12f + (fbm - 0.50f) * 0.32f;
				float alphaF = smoothstep(0.14f, 0.58f, density) * borderGuard * 0.94f;
				int a = Math.clamp(Math.round(alphaF * 255.0f), 0, 255);
				if (a <= 3) {
					continue;
				}
				// Coagulated dark crimson center (#560508) blending to rich arterial red edges (#9C0E14).
				float edgeFactor = Math.clamp(1.0f - smoothstep(0.10f, 0.82f, shape) + (fbm - 0.5f) * 0.28f, 0.0f, 1.0f);
				int rCol = Math.clamp(Math.round(0x56 + (0x9C - 0x56) * edgeFactor), 0x42, 0xAC);
				int gCol = Math.clamp(Math.round(0x05 + (0x0E - 0x05) * edgeFactor), 0x03, 0x16);
				int bCol = Math.clamp(Math.round(0x08 + (0x14 - 0x08) * edgeFactor), 0x05, 0x1E);
				out[y * size + x] = (a << 24) | (rCol << 16) | (gCol << 8) | bCol;
			}
		}
		return out;
	}

	private static float valueNoise(float x, float y, int salt) {
		int x0 = (int) Math.floor(x);
		int y0 = (int) Math.floor(y);
		float fx = x - x0;
		float fy = y - y0;
		float ux = fx * fx * (3.0f - 2.0f * fx);
		float uy = fy * fy * (3.0f - 2.0f * fy);
		float a = (pixelHash(x0, y0, salt) & 0xFFFF) / 65535.0f;
		float b = (pixelHash(x0 + 1, y0, salt) & 0xFFFF) / 65535.0f;
		float c = (pixelHash(x0, y0 + 1, salt) & 0xFFFF) / 65535.0f;
		float d = (pixelHash(x0 + 1, y0 + 1, salt) & 0xFFFF) / 65535.0f;
		float top = a + (b - a) * ux;
		float bot = c + (d - c) * ux;
		return top + (bot - top) * uy;
	}

	private static float smoothstep(float edge0, float edge1, float x) {
		float t = Math.clamp((x - edge0) / (edge1 - edge0), 0.0f, 1.0f);
		return t * t * (3.0f - 2.0f * t);
	}

	private static void paintBlastScorch(NativeImage img, int ox, int oy) {
		for (int y = 0; y < TILE_PX; y++) {
			for (int x = 0; x < TILE_PX; x++) {
				float dx = (x + 0.5f) - 8.0f;
				float dy = (y + 0.5f) - 8.0f;
				float dist = (float) Math.sqrt(dx * dx + dy * dy);
				int hash = pixelHash(x, y, 17);
				boolean ray = Math.abs(dx) < 1.3f || Math.abs(dy) < 1.3f || Math.abs(Math.abs(dx) - Math.abs(dy)) < 1.1f;
				float maxR = ray ? 7.3f : 5.6f + (hash % 3) * 0.45f;
				if (dist > maxR) {
					continue;
				}
				int argb;
				if (dist < 1.9f && (hash & 1) == 0) {
					argb = 0xEA3D2418;
				} else if (dist < 4.0f) {
					argb = (hash & 1) == 0 ? 0xDD171514 : 0xD2221F1D;
				} else {
					int alpha = Math.clamp(Math.round((1.0f - (dist - 4.0f) / 3.6f) * 185.0f), 40, 185);
					int shade = 0x1E + (hash % 12);
					argb = (alpha << 24) | (shade << 16) | (shade << 8) | (shade - 2);
				}
				img.setPixel(ox + x, oy + y, argb);
			}
		}
	}

	private static void paintShrapnelChips(NativeImage img, int ox, int oy) {
		for (int y = 0; y < TILE_PX; y++) {
			for (int x = 0; x < TILE_PX; x++) {
				int hash = pixelHash(x, y, 43);
				if ((hash % 11) < 2) {
					img.setPixel(ox + x, oy + y, 0xD824262A);
					if (x + 1 < TILE_PX && (hash & 1) == 0) {
						img.setPixel(ox + x + 1, oy + y, 0xA86E737A);
					}
				} else if ((hash % 19) == 0) {
					img.setPixel(ox + x, oy + y, 0xCC181A1D);
				}
			}
		}
	}

	private static void paintTrackRut(NativeImage img, int ox, int oy) {
		for (int y = 0; y < TILE_PX; y++) {
			for (int x = 0; x < TILE_PX; x++) {
				boolean leftBelt = x >= 2 && x <= 6;
				boolean rightBelt = x >= 9 && x <= 13;
				if (!leftBelt && !rightBelt) {
					continue;
				}
				int grouser = (y + (x & 1)) % 3;
				int hash = pixelHash(x, y, 89);
				int argb = switch (grouser) {
					case 0 -> 0xD4261B11;
					case 1 -> 0xB83A2A1C;
					default -> (hash & 1) == 0 ? 0x804C3927 : 0x90332417;
				};
				img.setPixel(ox + x, oy + y, argb);
			}
		}
	}

	private static void paintBloodPool(NativeImage img, int ox, int oy) {
		for (int y = 0; y < TILE_PX; y++) {
			for (int x = 0; x < TILE_PX; x++) {
				float dx = (x + 0.5f) - 8.0f;
				float dy = (y + 0.5f) - 8.0f;
				float dist = (float) Math.sqrt(dx * dx + dy * dy);
				int hash = pixelHash(x, y, 131);
				float edge = 5.4f + ((hash % 5) - 2) * 0.55f;
				boolean puddle = dist <= edge;
				boolean splatter = !puddle && dist <= 7.4f && (hash % 13) == 0;
				if (!puddle && !splatter) {
					continue;
				}
				int argb;
				if (splatter) {
					argb = 0xCC7B0B0F;
				} else if (dist < 2.6f) {
					argb = 0xEC5A0609;
				} else if (dist < 4.3f) {
					argb = (hash & 1) == 0 ? 0xE27E0A0E : 0xDC981116;
				} else {
					argb = 0xC46A080C;
				}
				img.setPixel(ox + x, oy + y, argb);
			}
		}
	}

	private static int pixelHash(int x, int y, int salt) {
		int h = x * 374761393 + y * 668265263 + salt * 1442695041;
		h = (h ^ (h >>> 13)) * 1274126177;
		return Math.abs(h ^ (h >>> 16));
	}
}
