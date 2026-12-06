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
	public static final int ARMOR_TILE_PX = 32;
	public static final int ARMOR_ATLAS_PX = 64;
	public static final int SMOKE_PUFF_PX = 32;
	public static final int VFX_TILE_PX = 32;
	public static final int VFX_ATLAS_PX = 64;
	public static final int TRACK_TREAD_PX = 32;
	public static final int BLOOD_SPLAT_PX = 64;

	private final Identifier atlasTextureId = Identifier.fromNamespaceAndPath(
		Sector0ClientMod.MOD_ID,
		"vfx/decal_atlas"
	);
	private final Identifier armorDamageAtlasTextureId = Identifier.fromNamespaceAndPath(
		Sector0ClientMod.MOD_ID,
		"vfx/armor_damage_atlas"
	);
	private final Identifier solidWhiteTextureId = Identifier.fromNamespaceAndPath(
		Sector0ClientMod.MOD_ID,
		"vfx/solid_white"
	);
	private final Identifier smokePuffTextureId = Identifier.fromNamespaceAndPath(
		Sector0ClientMod.MOD_ID,
		"vfx/smoke_puff"
	);
	private final Identifier vfxSpriteAtlasId = Identifier.fromNamespaceAndPath(
		Sector0ClientMod.MOD_ID,
		"vfx/vfx_sprite_atlas"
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

	public Identifier armorDamageAtlasTextureId() {
		return armorDamageAtlasTextureId;
	}

	public static float[] armorHoleUvBounds() {
		return new float[] {0.0f, 0.0f, 0.5f, 0.5f};
	}

	public static float[] armorCraterUvBounds() {
		return new float[] {0.5f, 0.0f, 1.0f, 0.5f};
	}

	public static float[] armorRicochetUvBounds() {
		return new float[] {0.0f, 0.5f, 0.5f, 1.0f};
	}

	public static float[] armorHotRimUvBounds() {
		return new float[] {0.5f, 0.5f, 1.0f, 1.0f};
	}

	public Identifier solidWhiteTextureId() {
		return solidWhiteTextureId;
	}

	public Identifier smokePuffTextureId() {
		return smokePuffTextureId;
	}

	public Identifier vfxSpriteAtlasId() {
		return vfxSpriteAtlasId;
	}

	public static float[] vfxSmokeUvBounds() {
		return new float[] {0.0f, 0.0f, 0.5f, 0.5f};
	}

	public static float[] vfxFireUvBounds() {
		return new float[] {0.5f, 0.0f, 1.0f, 0.5f};
	}

	public static float[] vfxFlashUvBounds() {
		return new float[] {0.0f, 0.5f, 0.5f, 1.0f};
	}

	public static float[] vfxShockwaveUvBounds() {
		return new float[] {0.5f, 0.5f, 1.0f, 1.0f};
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

		try (NativeImage armorAtlas = new NativeImage(Format.RGBA, ARMOR_ATLAS_PX, ARMOR_ATLAS_PX, true)) {
			int[] pixels = generateArmorDamageAtlasPixels();
			for (int y = 0; y < ARMOR_ATLAS_PX; y++) {
				int row = y * ARMOR_ATLAS_PX;
				for (int x = 0; x < ARMOR_ATLAS_PX; x++) {
					armorAtlas.setPixel(x, y, pixels[row + x]);
				}
			}
			manager.register(
				armorDamageAtlasTextureId,
				TextureResources.from2dImage(armorDamageAtlasTextureId::toString, armorAtlas, nearestClamp)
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
			// Nearest-neighbor pixel-hybrid smoke (crisp Minecraft-native pixels with soft multi-alpha edges).
			manager.register(
				smokePuffTextureId,
				TextureResources.from2dImage(smokePuffTextureId::toString, smoke, nearestClamp)
			);
		}

		try (NativeImage vfxAtlas = new NativeImage(Format.RGBA, VFX_ATLAS_PX, VFX_ATLAS_PX, true)) {
			int[] pixels = generateVfxSpriteAtlasPixels();
			for (int y = 0; y < VFX_ATLAS_PX; y++) {
				int row = y * VFX_ATLAS_PX;
				for (int x = 0; x < VFX_ATLAS_PX; x++) {
					vfxAtlas.setPixel(x, y, pixels[row + x]);
				}
			}
			manager.register(
				vfxSpriteAtlasId,
				TextureResources.from2dImage(vfxSpriteAtlasId::toString, vfxAtlas, nearestClamp)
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
		int cell = size >= 32 ? 2 : 1;
		for (int y = 0; y < size; y++) {
			float ny = (((y / cell) * cell + cell * 0.5f) * inv) * 2.0f - 1.0f;
			for (int x = 0; x < size; x++) {
				float nx = (((x / cell) * cell + cell * 0.5f) * inv) * 2.0f - 1.0f;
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

				// Broad soft border taper quantized subtly so pixel-hybrid smoke clusters show crisp Minecraft pixels
				// with smooth multi-level translucent outer wisps (matching hybrid voxel smoke reference style).
				float borderGuard = 1.0f - smoothstep(0.18f, 0.99f, r);
				float rawDensity = shape * 1.04f + (fbm - 0.46f) * (0.55f * (1.15f - shape * 0.40f));
				float alphaF = smoothstep(0.02f, 0.92f, rawDensity) * borderGuard * 0.88f;
				// 9-step pixel-art alpha banding keeps translucent feathering broad while giving distinct pixel texture.
				alphaF = Math.round(alphaF * 9.0f) / 9.0f;
				int a = Math.clamp(Math.round(alphaF * 255.0f), 0, 255);
				if (a <= 2) {
					continue;
				}
				// Quantized volumetric pixel self-shading (bright crown, subtle pixel clusters).
				float lit = Math.clamp(0.78f - nx * 0.08f - ny * 0.14f + (fbm - 0.48f) * 0.28f + shape * 0.08f, 0.60f, 1.0f);
				lit = Math.round(lit * 7.0f) / 7.0f;
				int rCol = Math.clamp(Math.round(lit * 250.0f), 0, 255);
				int gCol = Math.clamp(Math.round(lit * 252.0f), 0, 255);
				int bCol = Math.clamp(Math.round(lit * 255.0f), 0, 255);
				out[y * size + x] = (a << 24) | (rCol << 16) | (gCol << 8) | bCol;
			}
		}
		return out;
	}

	/**
	 * Generates the 64x64 nearest-neighbor pixel-hybrid VFX sprite atlas (four 32x32 tiles):
	 * (0,0) billowing pixel smoke/exhaust/dust puff; (1,0) jagged pixel fire/explosion burst;
	 * (0,1) crisp radial starburst muzzle/bullet-impact flash; (1,1) stylized pixel shockwave ring.
	 */
	public static int[] generateVfxSpriteAtlasPixels() {
		int[] out = new int[VFX_ATLAS_PX * VFX_ATLAS_PX];
		int s = VFX_TILE_PX;
		float inv = 1.0f / s;

		// Tile (0,0): pixel-hybrid smoke/dust/exhaust puff.
		int[] smoke = generateSmokePuffPixels(s);
		for (int y = 0; y < s; y++) {
			System.arraycopy(smoke, y * s, out, y * VFX_ATLAS_PX, s);
		}

		// Tile (1,0): jagged pixel-art fire / explosion burst (hot core + irregular flame tongues).
		for (int y = 0; y < s; y++) {
			float ny = ((y + 0.5f) * inv) * 2.0f - 1.0f;
			for (int x = 0; x < s; x++) {
				float nx = ((x + 0.5f) * inv) * 2.0f - 1.0f;
				float r = (float) Math.sqrt(nx * nx + ny * ny);
				if (r >= 0.98f) {
					continue;
				}
				float ang = (float) Math.atan2(ny, nx);
				float spikes = (float) (Math.sin(ang * 5.0 + 0.4) * 0.14 + Math.cos(ang * 7.0 - 0.9) * 0.10);
				float n = valueNoise(nx * 4.0f + 3.2f, ny * 4.0f + 5.7f, 419);
				float dist = r - spikes - (n - 0.5f) * 0.24f;
				float alphaF = (1.0f - smoothstep(0.18f, 0.88f, dist)) * (1.0f - smoothstep(0.70f, 0.98f, r));
				alphaF = Math.round(alphaF * 7.0f) / 7.0f;
				int a = Math.clamp(Math.round(alphaF * 255.0f), 0, 255);
				if (a <= 4) {
					continue;
				}
				float hot = Math.clamp(1.0f - r * 0.72f + (n - 0.45f) * 0.30f, 0.55f, 1.0f);
				hot = Math.round(hot * 6.0f) / 6.0f;
				int lum = Math.clamp(Math.round(hot * 255.0f), 140, 255);
				out[y * VFX_ATLAS_PX + (s + x)] = (a << 24) | (lum << 16) | (lum << 8) | lum;
			}
		}

		// Tile (0,1): crisp radial starburst pixel flash (MG "small explosion" muzzle burst & bullet hits).
		for (int y = 0; y < s; y++) {
			float ny = ((y + 0.5f) * inv) * 2.0f - 1.0f;
			for (int x = 0; x < s; x++) {
				float nx = ((x + 0.5f) * inv) * 2.0f - 1.0f;
				float r = (float) Math.sqrt(nx * nx + ny * ny);
				if (r >= 0.98f) {
					continue;
				}
				float ang = (float) Math.atan2(ny, nx);
				float star = (float) Math.pow(Math.abs(Math.cos(ang * 4.0)), 3.0) * 0.55f
					+ (float) Math.pow(Math.abs(Math.sin(ang * 2.0 + 0.35)), 4.0) * 0.35f;
				float core = 1.0f - smoothstep(0.06f, 0.46f, r);
				float rays = (1.0f - smoothstep(0.10f, 0.42f + star * 0.54f, r)) * (0.45f + 0.55f * star);
				float alphaF = Math.clamp(Math.max(core, rays) * (1.0f - smoothstep(0.78f, 0.98f, r)), 0.0f, 1.0f);
				alphaF = Math.round(alphaF * 6.0f) / 6.0f;
				int a = Math.clamp(Math.round(alphaF * 255.0f), 0, 255);
				if (a <= 4) {
					continue;
				}
				int lum = r < 0.32f ? 255 : Math.clamp(Math.round((1.0f - r * 0.25f) * 255.0f), 190, 255);
				out[(s + y) * VFX_ATLAS_PX + x] = (a << 24) | (lum << 16) | (lum << 8) | lum;
			}
		}

		// Tile (1,1): pixelated-hybrid pressure shockwave ring.
		for (int y = 0; y < s; y++) {
			float ny = ((y + 0.5f) * inv) * 2.0f - 1.0f;
			for (int x = 0; x < s; x++) {
				float nx = ((x + 0.5f) * inv) * 2.0f - 1.0f;
				float r = (float) Math.sqrt(nx * nx + ny * ny);
				if (r >= 0.98f || r < 0.40f) {
					continue;
				}
				float n = valueNoise(nx * 5.0f + 9.1f, ny * 5.0f + 2.3f, 577);
				float ringDist = Math.abs(r - (0.76f + (n - 0.5f) * 0.06f));
				float alphaF = (1.0f - smoothstep(0.03f, 0.22f, ringDist)) * (1.0f - smoothstep(0.86f, 0.98f, r));
				alphaF = Math.round(alphaF * 6.0f) / 6.0f;
				int a = Math.clamp(Math.round(alphaF * 255.0f), 0, 255);
				if (a <= 4) {
					continue;
				}
				out[(s + y) * VFX_ATLAS_PX + (s + x)] = (a << 24) | 0x00FFFFFF;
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

	/**
	 * Generates a crisp pixel-art 64x64 armor damage atlas (four 32x32 tiles):
	 * (0,0) deep jagged shell penetration breach hole with 3D inner shadow, torn steel rim, and soot;
	 * (1,0) hammered non-penetration / ERA blast crater with scorched radial starburst;
	 * (0,1) elongated glancing bare-metal ricochet gouge;
	 * (1,1) jagged molten hot-rim mask (hollow center, bright torn steel lip) for cooling additive glow.
	 */
	public static int[] generateArmorDamageAtlasPixels() {
		int[] out = new int[ARMOR_ATLAS_PX * ARMOR_ATLAS_PX];
		float half = ARMOR_TILE_PX * 0.5f;

		// Tile (0,0): Shell penetration hole + Tile (1,1): Matching molten hot rim
		for (int y = 0; y < ARMOR_TILE_PX; y++) {
			float dy = (y + 0.5f) - half;
			for (int x = 0; x < ARMOR_TILE_PX; x++) {
				float dx = (x + 0.5f) - half;
				float dist = (float) Math.sqrt(dx * dx + dy * dy);
				float ang = (float) Math.atan2(dy, dx);
				int h = pixelHash(x, y, 733);
				float jag = (float) (Math.sin(ang * 5.0 + 0.6) * 0.68 + Math.cos(ang * 9.0 - 1.1) * 0.42);
				float raySpike = (float) Math.pow(Math.max(0.0, Math.cos(ang * 7.0 + 0.35)), 6.0) * 3.4f
					+ (float) Math.pow(Math.max(0.0, Math.sin(ang * 11.0 - 0.8)), 8.0) * 2.4f;
				float boreR = 5.0f + jag * 0.85f;
				float rimR = boreR + 2.3f + ((h & 3) * 0.35f);
				float scorchR = 11.2f + raySpike + (valueNoise(x * 0.35f, y * 0.35f, 809) - 0.5f) * 2.6f;

				// Penetration breach hole pixel
				int penArgb = 0;
				if (dist <= boreR) {
					// Deep hollow pitch-black core with subtle 3D inner-wall bevel (shadow top-left, lit lip bottom-right).
					if (dist < boreR - 1.35f) {
						penArgb = 0xFF040406;
					} else {
						float bevel = (dx * 0.707f + dy * 0.707f) / Math.max(dist, 0.1f);
						int v = bevel > 0.15f ? (0x24 + (int) (bevel * 22.0f)) : (0x0A + (h & 3));
						penArgb = 0xFF000000 | (v << 16) | (v << 8) | (v + 2);
					}
				} else if (dist <= rimR) {
					// Jagged torn raw steel petals & peeled armor edge.
					float bevel = (-dx * 0.707f - dy * 0.707f) / Math.max(dist, 0.1f);
					boolean brightLip = (dist < boreR + 1.45f) && ((h % 5) != 0);
					int base = brightLip ? 0x86 : 0x4E;
					int shade = Math.clamp(base + Math.round(bevel * 28.0f) + ((h % 15) - 7), 0x24, 0xBC);
					penArgb = 0xF8000000 | (shade << 16) | (shade << 8) | Math.min(255, shade + 6);
				} else if (dist <= scorchR && dist < 15.2f) {
					float t = Math.clamp((dist - rimR) / Math.max(1.0f, scorchR - rimR), 0.0f, 1.0f);
					float fade = (1.0f - t) * (1.0f - t);
					boolean crack = Math.abs(Math.sin(ang * 6.0 + 0.5)) < 0.075f && dist < rimR + 4.8f;
					int alpha = crack
						? Math.clamp(Math.round((0.55f + 0.35f * fade) * 255.0f), 70, 225)
						: Math.clamp(Math.round(fade * 195.0f * (0.75f + 0.25f * ((h & 7) / 7.0f))), 0, 200);
					if (alpha > 6) {
						int shade = crack ? 0x10 : (0x18 + (h % 12));
						penArgb = (alpha << 24) | (shade << 16) | ((shade - 1) << 8) | Math.max(0, shade - 3);
					}
				}
				out[y * ARMOR_ATLAS_PX + x] = penArgb;

				// Tile (1,1): Glowing molten torn steel ring around the hollow center (stays transparent inside bore).
				float ringDist = Math.abs(dist - (boreR + 0.65f));
				if (dist >= boreR - 0.6f && ringDist < 2.9f) {
					float glow = (1.0f - ringDist / 2.9f);
					float intensity = glow * glow * (0.82f + 0.18f * ((h & 7) / 7.0f));
					int a = Math.clamp(Math.round(intensity * 255.0f), 0, 255);
					if (a > 6) {
						out[(ARMOR_TILE_PX + y) * ARMOR_ATLAS_PX + (ARMOR_TILE_PX + x)] = (a << 24) | 0x00FFFFFF;
					}
				}
			}
		}

		// Tile (1,0): Non-penetration / ERA blast crater (dented metallic center + wide radial scorch)
		for (int y = 0; y < ARMOR_TILE_PX; y++) {
			float dy = (y + 0.5f) - half;
			for (int x = 0; x < ARMOR_TILE_PX; x++) {
				float dx = (x + 0.5f) - half;
				float dist = (float) Math.sqrt(dx * dx + dy * dy);
				float ang = (float) Math.atan2(dy, dx);
				int h = pixelHash(x, y, 911);
				float raySpike = (float) Math.pow(Math.max(0.0, Math.cos(ang * 8.0 + 0.2)), 5.0) * 3.8f
					+ (float) Math.pow(Math.max(0.0, Math.sin(ang * 5.0 - 0.6)), 6.0) * 2.5f;
				float dentR = 4.2f + (float) Math.sin(ang * 4.0) * 0.55f;
				float scorchR = 11.8f + raySpike;

				int argb = 0;
				if (dist <= dentR) {
					// Shallow dented hammered steel (not a black void).
					float bevel = (dx * 0.707f + dy * 0.707f) / Math.max(dist, 0.5f);
					int shade = Math.clamp(0x52 + Math.round(bevel * 34.0f) + ((h % 13) - 6), 0x1E, 0xA6);
					argb = 0xFA000000 | (shade << 16) | (shade << 8) | Math.min(255, shade + 6);
				} else if (dist <= dentR + 1.8f && (h % 3) != 0) {
					int shade = 0x6E + (h % 26);
					argb = 0xEA000000 | (shade << 16) | (shade << 8) | Math.min(255, shade + 5);
				} else if (dist <= scorchR && dist < 15.3f) {
					float t = Math.clamp((dist - dentR) / Math.max(1.0f, scorchR - dentR), 0.0f, 1.0f);
					float fade = (1.0f - t) * (1.0f - t);
					int alpha = Math.clamp(Math.round(fade * 208.0f * (0.72f + 0.28f * ((h & 7) / 7.0f))), 0, 210);
					if (alpha > 6) {
						int shade = 0x19 + (h % 11);
						argb = (alpha << 24) | (shade << 16) | ((shade - 1) << 8) | Math.max(0, shade - 3);
					}
				}
				out[y * ARMOR_ATLAS_PX + (ARMOR_TILE_PX + x)] = argb;
			}
		}

		// Tile (0,1): Elongated glancing bare-steel ricochet scrape groove
		for (int y = 0; y < ARMOR_TILE_PX; y++) {
			float dy = (y + 0.5f) - half;
			for (int x = 0; x < ARMOR_TILE_PX; x++) {
				float dx = (x + 0.5f) - half;
				int h = pixelHash(x, y, 1031);
				float nx = dx / 13.5f;
				float ny = dy / 4.8f;
				float ell = (float) Math.sqrt(nx * nx + ny * ny);
				if (ell > 1.0f) {
					continue;
				}
				float core = 1.0f - ell;
				int argb = 0;
				if (Math.abs(dy) < 1.6f * (1.0f - Math.abs(nx) * 0.65f)) {
					// Bright scraped bare silver steel core.
					int shade = Math.clamp(0xB4 + Math.round(core * 46.0f) - (h % 14), 0x8C, 0xEA);
					argb = 0xF4000000 | (shade << 16) | (shade << 8) | Math.min(255, shade + 8);
				} else if (Math.abs(dy) < 2.9f * (1.0f - Math.abs(nx) * 0.5f)) {
					// Dark rolled-steel shadow lip & light burn along the scrape.
					int a = Math.clamp(Math.round(core * 210.0f), 0, 210);
					int shade = dy > 0 ? 0x22 : 0x52;
					argb = (a << 24) | (shade << 16) | (shade << 8) | (shade + 3);
				} else {
					int a = Math.clamp(Math.round(core * core * 135.0f), 0, 135);
					if (a > 6) {
						argb = (a << 24) | 0x001E1D1C;
					}
				}
				out[(ARMOR_TILE_PX + y) * ARMOR_ATLAS_PX + x] = argb;
			}
		}
		return out;
	}

	private static int pixelHash(int x, int y, int salt) {
		int h = x * 374761393 + y * 668265263 + salt * 1442695041;
		h = (h ^ (h >>> 13)) * 1274126177;
		return Math.abs(h ^ (h >>> 16));
	}
}
