package com.sector0.client.vfx;

import com.mojang.blaze3d.platform.NativeImage;
import com.mojang.blaze3d.platform.NativeImage.Format;
import com.mojang.blaze3d.systems.RenderSystem;
import com.mojang.renderpearl.api.textures.FilterMode;
import com.mojang.renderpearl.api.textures.GpuSampler;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.protocol.Sector0Messages.DecalKind;
import com.sector0.client.protocol.Sector0Messages.ImpactKind;
import com.sector0.client.protocol.Sector0Messages.VehicleHitDecal;
import com.sector0.client.vfx.MuzzleBlastPool.SpriteKind;
import java.util.Objects;
import net.minecraft.client.Minecraft;
import net.minecraft.client.renderer.texture.TextureManager;
import net.minecraft.client.renderer.texture.TextureResources;
import net.minecraft.resources.Identifier;

/**
 * Generates deterministic semi-pixelated 32x32 nearest-neighbor decal, armor damage, and VFX
 * sprite atlases (128x128, 4x4 grid) plus solid-white, smoke-puff, track-tread, and blood-splat textures.
 */
public final class DecalTextureAtlas {
	public static final int TILE_PX = 32;
	public static final int ATLAS_PX = 128;
	public static final int ARMOR_TILE_PX = 32;
	public static final int ARMOR_ATLAS_PX = 128;
	public static final int SMOKE_PUFF_PX = 32;
	public static final int VFX_TILE_PX = 32;
	public static final int VFX_ATLAS_PX = 128;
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
	public static final Identifier BULLET_HOLE_STONE_TEXTURE = Identifier.fromNamespaceAndPath(
		Sector0ClientMod.MOD_ID,
		"textures/vfx/bullet_hole_stone.png"
	);
	public static final Identifier BULLET_HOLE_METAL_TEXTURE = Identifier.fromNamespaceAndPath(
		Sector0ClientMod.MOD_ID,
		"textures/vfx/bullet_hole_metal.png"
	);
	public static final Identifier BULLET_HOLE_WOOD_TEXTURE = Identifier.fromNamespaceAndPath(
		Sector0ClientMod.MOD_ID,
		"textures/vfx/bullet_hole_wood.png"
	);
	public static final Identifier GLARE_STARBURST_TEXTURE = Identifier.fromNamespaceAndPath(
		Sector0ClientMod.MOD_ID,
		"textures/vfx/glare_starburst.png"
	);
	private boolean uploaded;

	public Identifier atlasTextureId() {
		return atlasTextureId;
	}

	public Identifier armorDamageAtlasTextureId() {
		return armorDamageAtlasTextureId;
	}

	private static final float[][] TILE_UV_4X4 = buildTileUv4x4Table();

	private static float[][] buildTileUv4x4Table() {
		float[][] table = new float[16][4];
		for (int row = 0; row < 4; row++) {
			for (int col = 0; col < 4; col++) {
				float u0 = col * 0.25f;
				float v0 = row * 0.25f;
				table[row * 4 + col] = new float[] {u0, v0, u0 + 0.25f, v0 + 0.25f};
			}
		}
		return table;
	}

	private static float[] tileUv4x4(int col, int row) {
		return TILE_UV_4X4[(row & 3) * 4 + (col & 3)];
	}

	public static float[] armorHoleUvBounds() {
		return tileUv4x4(0, 0);
	}

	public static float[] armorCraterUvBounds() {
		return tileUv4x4(2, 1);
	}

	public static float[] armorRicochetUvBounds() {
		return tileUv4x4(0, 2);
	}

	public static float[] armorHotRimUvBounds() {
		return tileUv4x4(3, 0);
	}

	public static float[] armorDecalUvBounds(int shellStyle, ImpactKind kind, int variant) {
		int v3 = Math.floorMod(variant, 3);
		if (kind == ImpactKind.RICOCHET) {
			return tileUv4x4(v3, 2);
		}
		if (shellStyle == VehicleHitDecal.SHELL_STYLE_AUTOCANNON_BULLET) {
			return tileUv4x4(v3, 3);
		}
		if (shellStyle == VehicleHitDecal.SHELL_STYLE_HE_BLAST) {
			return tileUv4x4(2, 1);
		}
		if (kind == ImpactKind.NON_PENETRATION) {
			return tileUv4x4(2, 1);
		}
		if (shellStyle == VehicleHitDecal.SHELL_STYLE_HEAT) {
			return tileUv4x4(Math.floorMod(variant, 2), 1);
		}
		return tileUv4x4(v3, 0);
	}

	public static float[] armorHotRimUvBounds(int shellStyle, ImpactKind kind) {
		if (kind == ImpactKind.RICOCHET) {
			return tileUv4x4(3, 2);
		}
		if (shellStyle == VehicleHitDecal.SHELL_STYLE_HEAT || shellStyle == VehicleHitDecal.SHELL_STYLE_HE_BLAST) {
			return tileUv4x4(3, 1);
		}
		if (shellStyle == VehicleHitDecal.SHELL_STYLE_AUTOCANNON_BULLET) {
			return tileUv4x4(3, 3);
		}
		return tileUv4x4(3, 0);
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

	public static float[] vfxUvBounds(SpriteKind kind) {
		if (kind == null) {
			return tileUv4x4(0, 0);
		}
		return switch (kind) {
			case SMOKE -> tileUv4x4(0, 0);
			case EJECTA_CLUMP -> tileUv4x4(1, 0);
			case FIRE -> tileUv4x4(2, 0);
			case FLASH -> tileUv4x4(3, 0);
			case SHOCKWAVE -> tileUv4x4(0, 1);
			case SHOCK_DOME -> tileUv4x4(1, 1);
			case EJECTA_PLUME -> tileUv4x4(2, 1);
			case WISP -> tileUv4x4(3, 1);
			case PIXEL_FLASH -> tileUv4x4(0, 2);
			case AIRBURST_STAR -> tileUv4x4(1, 2);
			case SHAPED_JET -> tileUv4x4(2, 2);
			case FRAG_SPARK -> tileUv4x4(3, 2);
			case VOXEL_FLAME -> tileUv4x4(0, 3);
			case PROP_DUST -> tileUv4x4(1, 3);
			case EW_PULSE -> tileUv4x4(2, 3);
			case RATO_PLUME -> tileUv4x4(3, 3);
		};
	}

	public static FilterMode vfxSpriteAtlasFilterMode() {
		return FilterMode.NEAREST;
	}

	public static float[] vfxSmokeUvBounds() {
		return vfxUvBounds(SpriteKind.SMOKE);
	}

	public static float[] vfxFireUvBounds() {
		return vfxUvBounds(SpriteKind.FIRE);
	}

	public static float[] vfxFlashUvBounds() {
		return vfxUvBounds(SpriteKind.FLASH);
	}

	public static float[] vfxShockwaveUvBounds() {
		return vfxUvBounds(SpriteKind.SHOCKWAVE);
	}

	public Identifier trackTreadTextureId() {
		return trackTreadTextureId;
	}

	public Identifier bloodSplatTextureId() {
		return bloodSplatTextureId;
	}

	public Identifier bulletHoleStoneTextureId() {
		return BULLET_HOLE_STONE_TEXTURE;
	}

	public Identifier bulletHoleMetalTextureId() {
		return BULLET_HOLE_METAL_TEXTURE;
	}

	public Identifier bulletHoleWoodTextureId() {
		return BULLET_HOLE_WOOD_TEXTURE;
	}

	public Identifier glareStarburstTextureId() {
		return GLARE_STARBURST_TEXTURE;
	}

	public static Identifier bulletHoleTextureForMaterial(int materialClass) {
		return switch (materialClass) {
			case 2 -> BULLET_HOLE_WOOD_TEXTURE;
			case 6 -> BULLET_HOLE_METAL_TEXTURE;
			default -> BULLET_HOLE_STONE_TEXTURE;
		};
	}

	public static float[] uvBounds(DecalKind kind) {
		return uvBounds(kind, 0);
	}

	public static float[] uvBounds(DecalKind kind, int variant) {
		Objects.requireNonNull(kind, "kind");
		int col = variant & 3;
		return switch (kind) {
			case BLAST_SCORCH -> tileUv4x4(col, 0);
			case SHRAPNEL_CHIPS -> tileUv4x4(col, 1);
			case TRACK_RUT -> tileUv4x4(0, 2);
			case BLOOD_POOL -> tileUv4x4(0, 3);
		};
	}

	public void ensureUploaded() {
		if (uploaded) {
			return;
		}
		TextureManager manager = Minecraft.getInstance().getTextureManager();
		GpuSampler nearestClamp = RenderSystem.getSamplerCache().getClampToEdge(FilterMode.NEAREST);
		GpuSampler linearClamp = RenderSystem.getSamplerCache().getClampToEdge(FilterMode.LINEAR);

		uploadRgba(manager, atlasTextureId, ATLAS_PX, generateBlockDecalAtlasPixels(), nearestClamp);
		uploadRgba(manager, armorDamageAtlasTextureId, ARMOR_ATLAS_PX, generateArmorDamageAtlasPixels(), nearestClamp);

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

		uploadRgba(manager, smokePuffTextureId, SMOKE_PUFF_PX, generateSmokePuffPixels(SMOKE_PUFF_PX), nearestClamp);
		GpuSampler vfxSampler = RenderSystem.getSamplerCache().getClampToEdge(vfxSpriteAtlasFilterMode());
		uploadRgba(manager, vfxSpriteAtlasId, VFX_ATLAS_PX, generateVfxSpriteAtlasPixels(), vfxSampler);
		uploadRgba(manager, trackTreadTextureId, TRACK_TREAD_PX, generateTrackTreadPixels(TRACK_TREAD_PX), linearClamp);
		uploadRgba(manager, bloodSplatTextureId, BLOOD_SPLAT_PX, generateBloodSplatPixels(BLOOD_SPLAT_PX), linearClamp);

		uploaded = true;
	}

	private static void uploadRgba(
		TextureManager manager,
		Identifier id,
		int size,
		int[] pixels,
		GpuSampler sampler
	) {
		try (NativeImage img = new NativeImage(Format.RGBA, size, size, true)) {
			for (int y = 0; y < size; y++) {
				int row = y * size;
				for (int x = 0; x < size; x++) {
					img.setPixel(x, y, pixels[row + x]);
				}
			}
			manager.register(id, TextureResources.from2dImage(id::toString, img, sampler));
		}
	}

	/**
	 * Generates the 128x128 nearest-neighbor semi-pixelated block decal atlas (4x4 of 32x32 tiles):
	 * Row 0: 4 organic off-center seamless BlastScorch soot/ash patches (no centered polka-dot discs);
	 * Row 1: 4 varied ShrapnelChips clusters with cool stone/metal chip highlights;
	 * Row 2 (0,2): TrackRut fallback; Row 3 (0,3): BloodPool.
	 */
	public static int[] generateBlockDecalAtlasPixels() {
		int[] out = new int[ATLAS_PX * ATLAS_PX];
		for (int v = 0; v < 4; v++) {
			paintBlastScorchVariant(out, v * TILE_PX, 0, v);
			paintShrapnelChipsVariant(out, v * TILE_PX, TILE_PX, v);
		}
		paintTrackRutTile(out, 0, 2 * TILE_PX);
		paintBloodPoolTile(out, 0, 3 * TILE_PX);
		return out;
	}

	private static void paintBlastScorchVariant(int[] out, int ox, int oy, int variant) {
		// Offset centroids break grid repetition so adjacent crater blocks never read as polka-dot spots.
		float[][] centroids = {
			{-0.32f, -0.24f},
			{ 0.36f, -0.22f},
			{-0.28f,  0.34f},
			{ 0.34f,  0.30f}
		};
		float cx = centroids[variant][0];
		float cy = centroids[variant][1];
		boolean bridgeEdges = (variant == 1 || variant == 3);
		int saltBase = 173 + variant * 97;
		float inv = 1.0f / TILE_PX;

		for (int y = 0; y < TILE_PX; y++) {
			int cyCell = (y / 2) * 2;
			float ny = ((cyCell + 1.0f) * inv) * 2.0f - 1.0f;
			for (int x = 0; x < TILE_PX; x++) {
				int cxCell = (x / 2) * 2;
				float nx = ((cxCell + 1.0f) * inv) * 2.0f - 1.0f;

				float wx = (valueNoise(nx * 2.6f + 3.1f + variant * 4.7f, ny * 2.6f + 1.4f, saltBase) - 0.5f) * 0.42f;
				float wy = (valueNoise(nx * 2.6f + 9.2f, ny * 2.6f + 6.3f + variant * 3.9f, saltBase + 19) - 0.5f) * 0.42f;
				float sx = nx + wx;
				float sy = ny + wy;

				float dPrimary = (float) Math.hypot((sx - cx) * 0.92f, (sy - cy) * 1.08f);
				float dSecondary = (float) Math.hypot((sx + cx * 0.55f) * 1.15f, (sy - cy * 0.35f) * 0.85f);
				float fbm = valueNoise(sx * 3.2f + variant * 5.3f, sy * 3.2f + 2.1f, saltBase + 41) * 0.62f
					+ valueNoise(sx * 6.8f + 1.7f, sy * 6.8f + variant * 7.1f, saltBase + 73) * 0.38f;

				float lobeA = Math.max(0.0f, 1.0f - dPrimary / 1.08f);
				float lobeB = Math.max(0.0f, 1.0f - dSecondary / 0.86f) * 0.78f;
				float density = Math.max(lobeA, lobeB) * 0.86f + (fbm - 0.40f) * 0.65f;

				float edgeMax = Math.max(Math.abs(nx), Math.abs(ny));
				float edgeGuard;
				if (bridgeEdges) {
					// Let low 1-2/7 soot wisps gently bridge two edges (towards centroid sign) for seamless stains.
					boolean onBridgeEdge = (nx * Math.signum(cx) > 0.65f) || (ny * Math.signum(cy) > 0.65f);
					edgeGuard = onBridgeEdge
						? (1.0f - smoothstep(0.76f, 1.24f, edgeMax) * 0.55f)
						: (1.0f - smoothstep(0.68f, 0.98f, edgeMax));
				} else {
					edgeGuard = 1.0f - smoothstep(0.64f, 0.96f, edgeMax);
				}

				float alphaF = smoothstep(0.18f, 0.88f, density) * edgeGuard * 0.72f;
				alphaF = Math.round(alphaF * 7.0f) / 7.0f;
				int a = Math.clamp(Math.round(alphaF * 255.0f), 0, 0xB8);

				// Fine 1-px ash/char flecks inside & around the soot body.
				int fineH = pixelHash(x, y, saltBase + 131);
				if (a <= 4) {
					if (density > 0.24f && edgeMax < 0.92f && (fineH % 23) == 0) {
						out[(oy + y) * ATLAS_PX + (ox + x)] = 0x583A2E26;
					}
					continue;
				}
				boolean ashFleck = (fineH % 17) == 0;
				int rCol;
				int gCol;
				int bCol;
				if (ashFleck) {
					rCol = 0x3A;
					gCol = 0x2E;
					bCol = 0x26;
				} else {
					float tone = Math.clamp(fbm * 0.75f + (1.0f - lobeA) * 0.25f, 0.0f, 1.0f);
					tone = Math.round(tone * 5.0f) / 5.0f;
					rCol = Math.clamp(Math.round(0x18 + (0x2E - 0x18) * tone), 0x16, 0x32);
					gCol = Math.clamp(Math.round(0x16 + (0x2A - 0x16) * tone), 0x14, 0x2E);
					bCol = Math.clamp(Math.round(0x15 + (0x27 - 0x15) * tone), 0x13, 0x2A);
				}
				out[(oy + y) * ATLAS_PX + (ox + x)] = (a << 24) | (rCol << 16) | (gCol << 8) | bCol;
			}
		}
	}

	private static void paintShrapnelChipsVariant(int[] out, int ox, int oy, int variant) {
		int salt = 401 + variant * 113;
		int clusterCount = 12 + variant * 2;
		for (int i = 0; i < clusterCount; i++) {
			int h = pixelHash(i, variant, salt);
			int cx = 3 + (h % (TILE_PX - 6));
			int cy = 3 + ((h / 29) % (TILE_PX - 6));
			int w = 1 + ((h >>> 8) & 1);
			int hh = 1 + ((h >>> 9) & 1);
			// Dark pitted pockmark.
			for (int dy = 0; dy < hh; dy++) {
				for (int dx = 0; dx < w; dx++) {
					int px = cx + dx;
					int py = cy + dy;
					if (px >= 1 && px < TILE_PX - 1 && py >= 1 && py < TILE_PX - 1) {
						out[(oy + py) * ATLAS_PX + (ox + px)] = (dx == 0 && dy == 0) ? 0xD816171A : 0xC4202328;
					}
				}
			}
			// 1-px (+1,+1) cool stone/metal chip highlight so shrapnel reads on both dark mud and bright brick.
			int hx = cx + w;
			int hy = cy + hh;
			if (hx < TILE_PX - 1 && hy < TILE_PX - 1) {
				out[(oy + hy) * ATLAS_PX + (ox + hx)] = 0xA48A8E94;
			}
			// Short 2-3 px hairline crack radiating from larger chips.
			if ((h & 3) == 0) {
				int dirX = ((h >>> 10) & 1) == 0 ? 1 : -1;
				int dirY = ((h >>> 11) & 1) == 0 ? 1 : -1;
				for (int step = 1; step <= 2; step++) {
					int kx = cx + dirX * step;
					int ky = cy + ((step == 2) ? dirY : 0);
					if (kx >= 1 && kx < TILE_PX - 1 && ky >= 1 && ky < TILE_PX - 1) {
						if (((out[(oy + ky) * ATLAS_PX + (ox + kx)] >>> 24) & 0xFF) == 0) {
							out[(oy + ky) * ATLAS_PX + (ox + kx)] = 0x901C1E22;
						}
					}
				}
			}
		}
	}

	private static void paintTrackRutTile(int[] out, int ox, int oy) {
		for (int y = 0; y < TILE_PX; y++) {
			for (int x = 0; x < TILE_PX; x++) {
				boolean leftBelt = x >= 4 && x <= 12;
				boolean rightBelt = x >= 19 && x <= 27;
				if (!leftBelt && !rightBelt) {
					continue;
				}
				int grouser = (y / 2 + ((x / 2) & 1)) % 3;
				int hash = pixelHash(x, y, 89);
				int argb = switch (grouser) {
					case 0 -> 0xD4261B11;
					case 1 -> 0xB83A2A1C;
					default -> (hash & 1) == 0 ? 0x804C3927 : 0x90332417;
				};
				out[(oy + y) * ATLAS_PX + (ox + x)] = argb;
			}
		}
	}

	private static void paintBloodPoolTile(int[] out, int ox, int oy) {
		int[] splat = generateBloodSplatPixels(TILE_PX);
		for (int y = 0; y < TILE_PX; y++) {
			System.arraycopy(splat, y * TILE_PX, out, (oy + y) * ATLAS_PX + ox, TILE_PX);
		}
	}

	/**
	 * Generates an organic multi-lobe billowy smoke puff sprite ({@code size x size} ARGB)
	 * with asymmetric cumulus lobes, domain-warped fBM wisps, dense core, and 9-step pixel-art alpha.
	 */
	static int[] generateSmokePuffPixels(int size) {
		int[] out = new int[size * size];
		float inv = 1.0f / size;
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

				float borderGuard = 1.0f - smoothstep(0.18f, 0.99f, r);
				float rawDensity = shape * 1.04f + (fbm - 0.46f) * (0.55f * (1.15f - shape * 0.40f));
				float alphaF = smoothstep(0.02f, 0.92f, rawDensity) * borderGuard * 0.88f;
				alphaF = Math.round(alphaF * 9.0f) / 9.0f;
				int a = Math.clamp(Math.round(alphaF * 255.0f), 0, 255);
				if (a <= 2) {
					continue;
				}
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
	 * Generates the 128x128 nearest-neighbor semi-pixelated VFX sprite atlas (4x4 grid of 32x32 tiles):
	 * Row 0: (0,0) SMOKE, (1,0) EJECTA_CLUMP, (2,0) FIRE, (3,0) FLASH;
	 * Row 1: (0,1) SHOCKWAVE, (1,1) SHOCK_DOME, (2,1) EJECTA_PLUME, (3,1) WISP.
	 */
	public static int[] generateVfxSpriteAtlasPixels() {
		int[] out = new int[VFX_ATLAS_PX * VFX_ATLAS_PX];
		int s = VFX_TILE_PX;
		float inv = 1.0f / s;

		// (0,0) SMOKE
		int[] smoke = generateSmokePuffPixels(s);
		for (int y = 0; y < s; y++) {
			System.arraycopy(smoke, y * s, out, y * VFX_ATLAS_PX, s);
		}

		// (1,0) EJECTA_CLUMP: dense ragged soil/soot clump (cell=2 body + cell=1 outer clods, 6 alpha steps)
		for (int y = 0; y < s; y++) {
			float ny = (((y / 2) * 2 + 1.0f) * inv) * 2.0f - 1.0f;
			float nyFine = ((y + 0.5f) * inv) * 2.0f - 1.0f;
			for (int x = 0; x < s; x++) {
				float nx = (((x / 2) * 2 + 1.0f) * inv) * 2.0f - 1.0f;
				float nxFine = ((x + 0.5f) * inv) * 2.0f - 1.0f;
				float rFine = (float) Math.hypot(nxFine, nyFine);
				if (rFine >= 0.96f) {
					continue;
				}
				float ang = (float) Math.atan2(ny, nx);
				float jag = (float) (Math.sin(ang * 4.0 + 0.8) * 0.14 + Math.cos(ang * 7.0 - 0.5) * 0.10);
				float n = valueNoise(nx * 3.8f + 5.1f, ny * 3.8f + 2.3f, 317);
				float r = (float) Math.hypot(nx, ny);
				float dist = r - jag - (n - 0.5f) * 0.28f;
				float alphaF = (1.0f - smoothstep(0.28f, 0.78f, dist)) * (1.0f - smoothstep(0.72f, 0.96f, rFine));
				int h = pixelHash(x, y, 331);
				if (alphaF < 0.16f && rFine > 0.45f && rFine < 0.88f && (h % 19) == 0 && n > 0.48f) {
					alphaF = 0.67f;
				}
				alphaF = Math.round(alphaF * 6.0f) / 6.0f;
				int a = Math.clamp(Math.round(alphaF * 255.0f), 0, 245);
				if (a <= 4) {
					continue;
				}
				float lit = Math.clamp(0.76f - ny * 0.14f + (n - 0.5f) * 0.34f, 0.50f, 1.0f);
				lit = Math.round(lit * 6.0f) / 6.0f;
				int lum = Math.clamp(Math.round(lit * 245.0f), 115, 250);
				out[y * VFX_ATLAS_PX + (s + x)] = (a << 24) | (lum << 16) | (lum << 8) | lum;
			}
		}

		// (2,0) FIRE: jagged pixel-art flame burst
		for (int y = 0; y < s; y++) {
			float ny = ((y + 0.5f) * inv) * 2.0f - 1.0f;
			for (int x = 0; x < s; x++) {
				float nx = ((x + 0.5f) * inv) * 2.0f - 1.0f;
				float r = (float) Math.sqrt(nx * nx + ny * ny);
				if (r >= 0.96f) {
					continue;
				}
				float ang = (float) Math.atan2(ny, nx);
				float spikes = (float) (Math.sin(ang * 5.0 + 0.4) * 0.14 + Math.cos(ang * 7.0 - 0.9) * 0.10);
				float n = valueNoise(nx * 4.0f + 3.2f, ny * 4.0f + 5.7f, 419);
				float dist = r - spikes - (n - 0.5f) * 0.24f;
				float alphaF = (1.0f - smoothstep(0.18f, 0.88f, dist)) * (1.0f - smoothstep(0.70f, 0.96f, r));
				alphaF = Math.round(alphaF * 7.0f) / 7.0f;
				int a = Math.clamp(Math.round(alphaF * 255.0f), 0, 255);
				if (a <= 4) {
					continue;
				}
				float hot = Math.clamp(1.0f - r * 0.72f + (n - 0.45f) * 0.30f, 0.55f, 1.0f);
				hot = Math.round(hot * 6.0f) / 6.0f;
				int lum = Math.clamp(Math.round(hot * 255.0f), 140, 255);
				out[y * VFX_ATLAS_PX + (2 * s + x)] = (a << 24) | (lum << 16) | (lum << 8) | lum;
			}
		}

		// (3,0) FLASH: crisp radial starburst muzzle & impact flash
		for (int y = 0; y < s; y++) {
			float ny = ((y + 0.5f) * inv) * 2.0f - 1.0f;
			for (int x = 0; x < s; x++) {
				float nx = ((x + 0.5f) * inv) * 2.0f - 1.0f;
				float r = (float) Math.sqrt(nx * nx + ny * ny);
				if (r >= 0.96f) {
					continue;
				}
				float ang = (float) Math.atan2(ny, nx);
				float star = (float) Math.pow(Math.abs(Math.cos(ang * 4.0)), 3.0) * 0.55f
					+ (float) Math.pow(Math.abs(Math.sin(ang * 2.0 + 0.35)), 4.0) * 0.35f;
				float core = 1.0f - smoothstep(0.06f, 0.46f, r);
				float rays = (1.0f - smoothstep(0.10f, 0.42f + star * 0.54f, r)) * (0.45f + 0.55f * star);
				float alphaF = Math.clamp(Math.max(core, rays) * (1.0f - smoothstep(0.76f, 0.96f, r)), 0.0f, 1.0f);
				alphaF = Math.round(alphaF * 6.0f) / 6.0f;
				int a = Math.clamp(Math.round(alphaF * 255.0f), 0, 255);
				if (a <= 4) {
					continue;
				}
				int lum = r < 0.32f ? 255 : Math.clamp(Math.round((1.0f - r * 0.25f) * 255.0f), 190, 255);
				out[y * VFX_ATLAS_PX + (3 * s + x)] = (a << 24) | (lum << 16) | (lum << 8) | lum;
			}
		}

		// (0,1) SHOCKWAVE: flat ground/muzzle pressure ring
		for (int y = 0; y < s; y++) {
			float ny = ((y + 0.5f) * inv) * 2.0f - 1.0f;
			for (int x = 0; x < s; x++) {
				float nx = ((x + 0.5f) * inv) * 2.0f - 1.0f;
				float r = (float) Math.sqrt(nx * nx + ny * ny);
				if (r >= 0.96f || r < 0.40f) {
					continue;
				}
				float n = valueNoise(nx * 5.0f + 9.1f, ny * 5.0f + 2.3f, 577);
				float ringDist = Math.abs(r - (0.76f + (n - 0.5f) * 0.06f));
				float alphaF = (1.0f - smoothstep(0.03f, 0.22f, ringDist)) * (1.0f - smoothstep(0.84f, 0.96f, r));
				alphaF = Math.round(alphaF * 6.0f) / 6.0f;
				int a = Math.clamp(Math.round(alphaF * 255.0f), 0, 255);
				if (a <= 4) {
					continue;
				}
				out[(s + y) * VFX_ATLAS_PX + x] = (a << 24) | 0x00FFFFFF;
			}
		}

		// (1,1) SHOCK_DOME: Wilson condensation dome (crisp 2-px shock rim lum=1.0 + cool interior band lum=0.72)
		for (int y = 0; y < s; y++) {
			float ny = ((y + 0.5f) * inv) * 2.0f - 1.0f;
			for (int x = 0; x < s; x++) {
				float nx = ((x + 0.5f) * inv) * 2.0f - 1.0f;
				float r = (float) Math.hypot(nx, ny);
				if (r >= 0.96f) {
					continue;
				}
				float n = valueNoise(nx * 4.5f + 2.7f, ny * 4.5f + 8.3f, 643);
				float rimCenter = 0.82f + (n - 0.5f) * 0.04f;
				float rimDist = Math.abs(r - rimCenter);
				float shockRim = 1.0f - smoothstep(0.03f, 0.14f, rimDist);
				float innerBand = (1.0f - smoothstep(0.30f, 0.84f, Math.abs(r - 0.56f))) * 0.42f;
				float alphaF = Math.clamp(Math.max(shockRim * 0.92f, innerBand) * (1.0f - smoothstep(0.86f, 0.96f, r)), 0.0f, 1.0f);
				alphaF = Math.round(alphaF * 7.0f) / 7.0f;
				int a = Math.clamp(Math.round(alphaF * 255.0f), 0, 235);
				if (a <= 4) {
					continue;
				}
				float lumF = shockRim > 0.45f ? 1.0f : 0.72f;
				int rCol = Math.clamp(Math.round(lumF * 242.0f), 150, 255);
				int gCol = Math.clamp(Math.round(lumF * 248.0f), 160, 255);
				int bCol = Math.clamp(Math.round(lumF * 255.0f), 175, 255);
				out[(s + y) * VFX_ATLAS_PX + (s + x)] = (a << 24) | (rCol << 16) | (gCol << 8) | bCol;
			}
		}

		// (2,1) EJECTA_PLUME: tall tapered vertical dirt/rubble spire (w=0.72 base -> w=0.24 tip, low centroid)
		for (int y = 0; y < s; y++) {
			float ny = (((y / 2) * 2 + 1.0f) * inv) * 2.0f - 1.0f; // -1 top, +1 bottom
			float nyFine = ((y + 0.5f) * inv) * 2.0f - 1.0f;
			float v01 = (ny + 1.0f) * 0.5f; // 0 top -> 1 bottom
			float halfWidth = 0.24f + (0.72f - 0.24f) * (float) Math.pow(Math.clamp(v01, 0.0f, 1.0f), 0.75);
			for (int x = 0; x < s; x++) {
				float nx = (((x / 2) * 2 + 1.0f) * inv) * 2.0f - 1.0f;
				float nxFine = ((x + 0.5f) * inv) * 2.0f - 1.0f;
				if (Math.abs(nxFine) >= 0.94f || Math.abs(nyFine) >= 0.94f) {
					continue;
				}
				float n = valueNoise(nx * 4.2f + 1.9f, ny * 3.1f + 6.4f, 709);
				float normX = Math.abs(nx) / Math.max(halfWidth, 0.12f);
				float vertMask = smoothstep(-0.90f, -0.52f, ny) * (1.0f - smoothstep(0.68f, 0.94f, ny));
				float core = (1.0f - smoothstep(0.28f, 1.05f, normX - (n - 0.5f) * 0.36f)) * vertMask;
				int h = pixelHash(x, y, 719);
				float alphaF = core;
				// Cell=1 flying soil clods shedding off the sides of the spire.
				if (alphaF < 0.16f && normX < 1.32f && vertMask > 0.25f && (h % 17) == 0) {
					alphaF = 0.67f;
				}
				alphaF = Math.round(alphaF * 6.0f) / 6.0f;
				int a = Math.clamp(Math.round(alphaF * 255.0f), 0, 248);
				if (a <= 4) {
					continue;
				}
				float lit = Math.clamp(0.84f - v01 * 0.26f + (n - 0.5f) * 0.28f, 0.48f, 1.0f);
				lit = Math.round(lit * 6.0f) / 6.0f;
				int lum = Math.clamp(Math.round(lit * 245.0f), 110, 250);
				out[(s + y) * VFX_ATLAS_PX + (2 * s + x)] = (a << 24) | (lum << 16) | (lum << 8) | lum;
			}
		}

		// (3,1) WISP: thin ragged residual smolder/penetration smoke wisp (cell=2, 6 alpha steps capped 0.62)
		for (int y = 0; y < s; y++) {
			float ny = (((y / 2) * 2 + 1.0f) * inv) * 2.0f - 1.0f;
			for (int x = 0; x < s; x++) {
				float nx = (((x / 2) * 2 + 1.0f) * inv) * 2.0f - 1.0f;
				float r = (float) Math.hypot(nx, ny);
				if (r >= 0.95f) {
					continue;
				}
				float curveX = nx - (float) Math.sin(ny * 2.6 + 0.5) * 0.24f;
				float n = valueNoise(curveX * 3.6f + 8.1f, ny * 2.8f + 4.2f, 823);
				float ribbon = 1.0f - smoothstep(0.10f, 0.54f, Math.abs(curveX) - (n - 0.48f) * 0.30f);
				float border = 1.0f - smoothstep(0.45f, 0.95f, r);
				float alphaF = Math.clamp(ribbon * border * 0.62f, 0.0f, 0.62f);
				alphaF = Math.round(alphaF * 6.0f) / 6.0f;
				int a = Math.clamp(Math.round(alphaF * 255.0f), 0, 160);
				if (a <= 4) {
					continue;
				}
				float lit = Math.clamp(0.76f - ny * 0.10f + (n - 0.5f) * 0.24f, 0.58f, 0.96f);
				lit = Math.round(lit * 5.0f) / 5.0f;
				int lum = Math.clamp(Math.round(lit * 245.0f), 140, 245);
				out[(s + y) * VFX_ATLAS_PX + (3 * s + x)] = (a << 24) | (lum << 16) | (lum << 8) | lum;
			}
		}

		// Row 2 & 3 (slots 8..15): crisp 2x2 blocky Minecraft pixel-art sprites for UAV/grenade VFX.
		paintVfxPixelFlash(out, 0, 2 * s);
		paintVfxAirburstStar(out, s, 2 * s);
		paintVfxShapedJet(out, 2 * s, 2 * s);
		paintVfxFragSpark(out, 3 * s, 2 * s);
		paintVfxVoxelFlame(out, 0, 3 * s);
		paintVfxPropDust(out, s, 3 * s);
		paintVfxEwPulse(out, 2 * s, 3 * s);
		paintVfxRatoPlume(out, 3 * s, 3 * s);

		return out;
	}

	private static void fillVfxBlock2x2(int[] out, int ox, int oy, int bx, int by, int argb) {
		if (argb == 0 || bx == 0 && by == 0) {
			return;
		}
		int row0 = (oy + by) * VFX_ATLAS_PX + (ox + bx);
		int row1 = row0 + VFX_ATLAS_PX;
		out[row0] = argb;
		out[row0 + 1] = argb;
		out[row1] = argb;
		out[row1 + 1] = argb;
	}

	private static float vfxNormCoord(int blockStart) {
		return ((blockStart + 1.0f) / VFX_TILE_PX) * 2.0f - 1.0f;
	}

	private static void paintVfxPixelFlash(int[] out, int ox, int oy) {
		for (int by = 0; by < VFX_TILE_PX; by += 2) {
			float ny = vfxNormCoord(by);
			for (int bx = 0; bx < VFX_TILE_PX; bx += 2) {
				float nx = vfxNormCoord(bx);
				float ax = Math.abs(nx);
				float ay = Math.abs(ny);
				boolean cardinalSpike = (ax <= 0.14f && ay <= 0.88f) || (ay <= 0.14f && ax <= 0.88f);
				boolean diagDiamond = (ax + ay) <= 0.62f;
				if (!cardinalSpike && !diagDiamond) {
					continue;
				}
				float manhattan = ax + ay;
				int a = manhattan <= 0.34f ? 255 : (manhattan <= 0.62f ? 215 : 155);
				int lum = manhattan <= 0.34f ? 255 : 225;
				fillVfxBlock2x2(out, ox, oy, bx, by, (a << 24) | (lum << 16) | (lum << 8) | lum);
			}
		}
	}

	private static void paintVfxAirburstStar(int[] out, int ox, int oy) {
		for (int by = 0; by < VFX_TILE_PX; by += 2) {
			float ny = vfxNormCoord(by);
			for (int bx = 0; bx < VFX_TILE_PX; bx += 2) {
				float nx = vfxNormCoord(bx);
				float r = (float) Math.hypot(nx, ny);
				if (r > 0.90f) {
					continue;
				}
				float ax = Math.abs(nx);
				float ay = Math.abs(ny);
				boolean core = r <= 0.34f;
				boolean diagonalRay = Math.abs(ax - ay) <= 0.14f && r <= 0.78f;
				boolean cardinalPellet = (ax <= 0.10f || ay <= 0.10f) && r >= 0.44f && r <= 0.86f
					&& ((pixelHash(bx, by, 907) % 3) != 0);
				if (!core && !diagonalRay && !cardinalPellet) {
					continue;
				}
				int a = core ? 255 : (diagonalRay ? 205 : 175);
				int lum = core ? 255 : 230;
				fillVfxBlock2x2(out, ox, oy, bx, by, (a << 24) | (lum << 16) | (lum << 8) | lum);
			}
		}
	}

	private static void paintVfxShapedJet(int[] out, int ox, int oy) {
		for (int by = 0; by < VFX_TILE_PX; by += 2) {
			float ny = vfxNormCoord(by);
			for (int bx = 0; bx < VFX_TILE_PX; bx += 2) {
				float nx = vfxNormCoord(bx);
				float ax = Math.abs(nx);
				boolean lance = ax <= 0.14f && Math.abs(ny) <= 0.90f;
				boolean throat = ax <= 0.38f && ny >= 0.16f && ny <= 0.68f;
				boolean chevron = Math.abs(Math.abs(ny - 0.18f) - ax * 1.45f) <= 0.16f && ax <= 0.62f && ny >= -0.35f;
				if (!lance && !throat && !chevron) {
					continue;
				}
				int a = lance ? 255 : (throat ? 225 : 165);
				int lum = lance ? 255 : 220;
				fillVfxBlock2x2(out, ox, oy, bx, by, (a << 24) | (lum << 16) | (lum << 8) | lum);
			}
		}
	}

	private static void paintVfxFragSpark(int[] out, int ox, int oy) {
		for (int by = 2; by < VFX_TILE_PX - 2; by += 2) {
			float ny = vfxNormCoord(by);
			for (int bx = 2; bx < VFX_TILE_PX - 2; bx += 2) {
				float nx = vfxNormCoord(bx);
				float r = (float) Math.hypot(nx, ny);
				int h = pixelHash(bx, by, 1013);
				boolean centerCross = (Math.abs(nx) <= 0.10f && Math.abs(ny) <= 0.42f)
					|| (Math.abs(ny) <= 0.10f && Math.abs(nx) <= 0.42f);
				boolean outerSpeck = r >= 0.38f && r <= 0.86f && (h % 5) == 0;
				if (!centerCross && !outerSpeck) {
					continue;
				}
				int a = r <= 0.20f ? 255 : (centerCross ? 215 : 190);
				int lum = (h & 1) == 0 ? 255 : 225;
				fillVfxBlock2x2(out, ox, oy, bx, by, (a << 24) | (lum << 16) | (lum << 8) | lum);
			}
		}
	}

	private static void paintVfxVoxelFlame(int[] out, int ox, int oy) {
		// Minecraft-style stepped voxel flame: blocky hot base + jagged climbing flame tongues.
		for (int by = 0; by < VFX_TILE_PX; by += 2) {
			float ny = vfxNormCoord(by); // -1 top, +1 bottom
			float baseWidth = 0.72f * (1.0f - smoothstep(-0.85f, 0.82f, -ny));
			for (int bx = 0; bx < VFX_TILE_PX; bx += 2) {
				float nx = vfxNormCoord(bx);
				if (ny > 0.88f || ny < -0.88f) {
					continue;
				}
				int h = pixelHash(bx, by, 1129);
				float tongueEdge = baseWidth + ((h % 3) - 1) * 0.11f;
				boolean inFlame = Math.abs(nx) <= tongueEdge && (ny >= -0.30f || (h % 4) != 0);
				boolean floatingEmber = ny < -0.35f && ny >= -0.82f && Math.abs(nx) <= 0.36f && (h % 7) == 0;
				if (!inFlame && !floatingEmber) {
					continue;
				}
				boolean core = Math.abs(nx) <= 0.28f && ny >= 0.08f && ny <= 0.68f;
				int a = core ? 255 : (inFlame ? 215 : 175);
				int lum = core ? 255 : (ny > 0.15f ? 235 : 195);
				fillVfxBlock2x2(out, ox, oy, bx, by, (a << 24) | (lum << 16) | (lum << 8) | lum);
			}
		}
	}

	private static void paintVfxPropDust(int[] out, int ox, int oy) {
		for (int by = 0; by < VFX_TILE_PX; by += 2) {
			float ny = vfxNormCoord(by);
			for (int bx = 0; bx < VFX_TILE_PX; bx += 2) {
				float nx = vfxNormCoord(bx);
				float ellip = (float) Math.hypot(nx / 0.90f, ny / 0.56f);
				if (ellip > 0.96f || (ellip < 0.24f && (pixelHash(bx, by, 1217) & 1) == 0)) {
					continue;
				}
				int step = Math.clamp(Math.round((1.0f - ellip * 0.65f) * 5.0f), 1, 5);
				int a = Math.clamp(step * 42, 42, 210);
				int lum = 200 + (step * 10);
				fillVfxBlock2x2(out, ox, oy, bx, by, (a << 24) | (lum << 16) | (lum << 8) | lum);
			}
		}
	}

	private static void paintVfxEwPulse(int[] out, int ox, int oy) {
		for (int by = 0; by < VFX_TILE_PX; by += 2) {
			float ny = vfxNormCoord(by);
			for (int bx = 0; bx < VFX_TILE_PX; bx += 2) {
				float nx = vfxNormCoord(bx);
				float r = (float) Math.hypot(nx, ny);
				boolean outerRing = r >= 0.66f && r <= 0.88f;
				boolean innerRing = r >= 0.28f && r <= 0.42f;
				boolean cardinalGap = (Math.abs(nx) <= 0.10f || Math.abs(ny) <= 0.10f) && r > 0.55f;
				if (!(outerRing && !cardinalGap) && !innerRing) {
					continue;
				}
				int a = innerRing ? 205 : 165;
				int lum = innerRing ? 255 : 225;
				fillVfxBlock2x2(out, ox, oy, bx, by, (a << 24) | (lum << 16) | (lum << 8) | lum);
			}
		}
	}

	private static void paintVfxRatoPlume(int[] out, int ox, int oy) {
		for (int by = 0; by < VFX_TILE_PX; by += 2) {
			float ny = vfxNormCoord(by);
			for (int bx = 0; bx < VFX_TILE_PX; bx += 2) {
				float nx = vfxNormCoord(bx);
				float dMain = (float) Math.hypot(nx * 1.05f, (ny - 0.08f) * 0.95f);
				float dUpper = (float) Math.hypot((nx - 0.22f) * 1.35f, (ny + 0.34f) * 1.35f);
				float dSide = (float) Math.hypot((nx + 0.28f) * 1.35f, (ny - 0.12f) * 1.35f);
				float d = Math.min(dMain, Math.min(dUpper, dSide));
				if (d > 0.82f) {
					continue;
				}
				int step = Math.clamp(Math.round((1.0f - d * 0.72f) * 6.0f), 2, 6);
				int a = Math.clamp(step * 40, 80, 240);
				int lum = dMain <= 0.32f ? 255 : (195 + step * 8);
				fillVfxBlock2x2(out, ox, oy, bx, by, (a << 24) | (lum << 16) | (lum << 8) | lum);
			}
		}
	}

	/**
	 * Generates a terrain-tintable rubber-pad chevron track tread sprite ({@code size x size} ARGB).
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
				float centerGroove = smoothstep(0.04f, 0.16f, ax);
				float padMask = (0.35f + 0.65f * centerGroove) * sideFeather;

				float chevron = v * 4.0f + ax * 0.32f;
				float frac = chevron - (float) Math.floor(chevron);
				float grouser = (frac < 0.54f) ? 1.0f : 0.34f;
				float grain = 0.88f + 0.12f * ((pixelHash(x, y, 277) & 0xFF) / 255.0f);

				float alphaF = endFeather * padMask * (0.28f + 0.62f * grouser) * grain;
				int a = Math.clamp(Math.round(alphaF * 235.0f), 0, 235);
				if (a <= 3) {
					continue;
				}
				float shade = (grouser > 0.6f ? 0.82f : 1.0f) * grain;
				int lum = Math.clamp(Math.round(shade * 255.0f), 140, 255);
				out[y * size + x] = (a << 24) | (lum << 16) | (lum << 8) | lum;
			}
		}
		return out;
	}

	/**
	 * Generates a crisp Minecraft-style pixelated blood pool and splatter sprite ({@code size x size} ARGB)
	 * quantized onto a coarse {@code 16x16} pixel grid with stepped crimson shades and blocky satellite droplets.
	 */
	public static int[] generateBloodSplatPixels(int size) {
		int[] out = new int[size * size];
		final int grid = 16;
		int[] cellArgb = new int[grid * grid];
		// Discrete 4-tone dark/arterial crimson palette (zero blurry alpha feathering).
		final int colClot = 0xF0440407;
		final int colDeep = 0xEC62060B;
		final int colMid = 0xE6800C13;
		final int colEdge = 0xD89B141C;
		final int colDrop = 0xD4760A10;

		float[][] lobes = {
			{ 0.00f,  0.00f, 0.56f, 1.00f},
			{-0.26f, -0.18f, 0.42f, 0.88f},
			{ 0.30f, -0.12f, 0.38f, 0.86f},
			{-0.18f,  0.28f, 0.40f, 0.84f},
			{ 0.24f,  0.24f, 0.36f, 0.82f},
			{ 0.05f, -0.38f, 0.30f, 0.76f},
			{-0.42f,  0.08f, 0.28f, 0.72f},
			{ 0.44f,  0.06f, 0.26f, 0.70f}
		};
		for (int gy = 0; gy < grid; gy++) {
			float ny = ((gy + 0.5f) / grid) * 2.0f - 1.0f;
			for (int gx = 0; gx < grid; gx++) {
				float nx = ((gx + 0.5f) / grid) * 2.0f - 1.0f;
				float r = (float) Math.sqrt(nx * nx + ny * ny);
				if (r >= 0.92f) {
					continue;
				}
				float wx = (valueNoise(nx * 3.2f + 5.1f, ny * 3.2f + 2.7f, 613) - 0.5f) * 0.20f;
				float wy = (valueNoise(nx * 3.2f + 13.4f, ny * 3.2f + 8.3f, 709) - 0.5f) * 0.20f;
				float sx = nx + wx;
				float sy = ny + wy;

				float lobeMax = 0.0f;
				float lobeSum = 0.0f;
				for (float[] l : lobes) {
					float dx = sx - l[0];
					float dy = sy - l[1];
					float d = (float) Math.sqrt(dx * dx + dy * dy) / l[2];
					if (d < 1.0f) {
						float u = 1.0f - d * d;
						float w = u * u * l[3];
						lobeMax = Math.max(lobeMax, w);
						lobeSum += w * 0.34f;
					}
				}
				float shape = Math.min(1.0f, lobeMax * 0.88f + lobeSum * 0.40f);
				float n = valueNoise(gx * 0.85f + 1.7f, gy * 0.85f + 6.9f, 821);
				float density = shape * 1.15f + (n - 0.50f) * 0.26f;
				if (density < 0.28f) {
					continue;
				}
				int pxCol;
				if (density >= 0.82f) {
					pxCol = colClot;
				} else if (density >= 0.60f) {
					pxCol = colDeep;
				} else if (density >= 0.42f) {
					pxCol = colMid;
				} else {
					pxCol = colEdge;
				}
				cellArgb[gy * grid + gx] = pxCol;
			}
		}
		// Crisp single-cell pixel splatter droplets scattered outside main pool (strictly inside border).
		int[][] drops = {
			{2, 4}, {13, 3}, {14, 10}, {3, 12}, {11, 13}, {7, 1}, {9, 14}, {1, 8}
		};
		for (int[] d : drops) {
			if (cellArgb[d[1] * grid + d[0]] == 0) {
				cellArgb[d[1] * grid + d[0]] = colDrop;
			}
		}

		for (int y = 0; y < size; y++) {
			int gy = Math.min(grid - 1, (y * grid) / size);
			for (int x = 0; x < size; x++) {
				int gx = Math.min(grid - 1, (x * grid) / size);
				out[y * size + x] = cellArgb[gy * grid + gx];
			}
		}
		return out;
	}

	/**
	 * Generates the 128x128 nearest-neighbor semi-pixelated armor damage atlas (4x4 of 32x32 tiles):
	 * Row 0: 3 KineticAp petaled breach holes + (3,0) narrow hot rim;
	 * Row 1: 2 HEAT radial-scorch pinholes + (2,1) HE hammered blast dent + (3,1) wide hot rim;
	 * Row 2: 3 asymmetric tapered Ricochet scrapes (-U narrow entry -> +U wide steel burr) + (3,2) hot scrape;
	 * Row 3: 3 Autocannon/Bullet pocks + (3,3) compact hot rim.
	 */
	public static int[] generateArmorDamageAtlasPixels() {
		int[] out = new int[ARMOR_ATLAS_PX * ARMOR_ATLAS_PX];
		for (int v = 0; v < 3; v++) {
			paintKineticApTile(out, v * ARMOR_TILE_PX, 0, v);
			paintRicochetTile(out, v * ARMOR_TILE_PX, 2 * ARMOR_TILE_PX, v);
			paintAutocannonTile(out, v * ARMOR_TILE_PX, 3 * ARMOR_TILE_PX, v);
		}
		paintHotRimTile(out, 3 * ARMOR_TILE_PX, 0, 5.2f, 2.6f, 733);
		paintHeatTile(out, 0, ARMOR_TILE_PX, 0);
		paintHeatTile(out, ARMOR_TILE_PX, ARMOR_TILE_PX, 1);
		paintHeBlastDentTile(out, 2 * ARMOR_TILE_PX, ARMOR_TILE_PX);
		paintHotRimTile(out, 3 * ARMOR_TILE_PX, ARMOR_TILE_PX, 6.2f, 3.6f, 911);
		paintHotRicochetScrapeTile(out, 3 * ARMOR_TILE_PX, 2 * ARMOR_TILE_PX);
		paintHotRimTile(out, 3 * ARMOR_TILE_PX, 3 * ARMOR_TILE_PX, 3.2f, 1.8f, 1171);
		return out;
	}

	private static void paintKineticApTile(int[] out, int ox, int oy, int variant) {
		float half = ARMOR_TILE_PX * 0.5f;
		int salt = 733 + variant * 137;
		float phaseA = 0.6f + variant * 1.15f;
		float phaseB = -1.1f + variant * 0.85f;
		int petals = 5 + variant;
		for (int y = 0; y < ARMOR_TILE_PX; y++) {
			float dy = (y + 0.5f) - half;
			float dyCell = ((y / 2) * 2 + 1.0f) - half;
			for (int x = 0; x < ARMOR_TILE_PX; x++) {
				float dx = (x + 0.5f) - half;
				float dxCell = ((x / 2) * 2 + 1.0f) - half;
				float dist = (float) Math.hypot(dx, dy);
				if (dist >= 15.1f) {
					continue;
				}
				float ang = (float) Math.atan2(dy, dx);
				int h = pixelHash(x, y, salt);
				float jag = (float) (Math.sin(ang * petals + phaseA) * 0.72 + Math.cos(ang * (petals + 4) + phaseB) * 0.44);
				float boreR = (4.6f + variant * 0.25f) + jag * 0.85f;
				float rimR = boreR + 2.4f + ((h & 3) * 0.35f);
				float scorchR = 10.6f + (float) Math.pow(Math.max(0.0, Math.cos(ang * (6 + variant) + phaseA)), 5.0) * 2.8f
					+ (valueNoise(dxCell * 0.32f + variant * 3.0f, dyCell * 0.32f, salt + 41) - 0.5f) * 2.4f;

				int argb = 0;
				if (dist <= boreR) {
					if (dist < boreR - 1.30f) {
						argb = 0xFF040507;
					} else {
						float bevel = (dx * 0.707f + dy * 0.707f) / Math.max(dist, 0.1f);
						int vCol = bevel > 0.15f ? (0x24 + (int) (bevel * 22.0f)) : (0x0A + (h & 3));
						argb = 0xFF000000 | (vCol << 16) | (vCol << 8) | Math.min(255, vCol + 4);
					}
				} else if (dist <= rimR) {
					float bevel = (-dx * 0.707f - dy * 0.707f) / Math.max(dist, 0.1f);
					boolean brightLip = (dist < boreR + 1.45f) && ((h % 5) != 0);
					int base = brightLip ? 0x86 : 0x4C;
					int shade = Math.clamp(base + Math.round(bevel * 26.0f) + ((h % 13) - 6), 0x26, 0xAE);
					argb = 0xF8000000 | (shade << 16) | (Math.min(255, shade + 2) << 8) | Math.min(255, shade + 8);
				} else if (dist <= scorchR) {
					float distCell = (float) Math.hypot(dxCell, dyCell);
					float t = Math.clamp((distCell - rimR) / Math.max(1.0f, scorchR - rimR), 0.0f, 1.0f);
					float fade = Math.round((1.0f - t) * (1.0f - t) * 6.0f) / 6.0f;
					int a = Math.clamp(Math.round(fade * 195.0f), 0, 0xC8);
					if (a > 6) {
						int shade = 0x18 + (h % 10);
						argb = (a << 24) | (shade << 16) | (shade << 8) | Math.max(0, shade - 2);
					}
				}
				out[(oy + y) * ARMOR_ATLAS_PX + (ox + x)] = argb;
			}
		}
	}

	private static void paintHeatTile(int[] out, int ox, int oy, int variant) {
		float half = ARMOR_TILE_PX * 0.5f;
		int salt = 881 + variant * 157;
		int rayCount = variant == 0 ? 11 : 13;
		float phase = variant * 0.9f;
		for (int y = 0; y < ARMOR_TILE_PX; y++) {
			float dy = (y + 0.5f) - half;
			float dyCell = ((y / 2) * 2 + 1.0f) - half;
			for (int x = 0; x < ARMOR_TILE_PX; x++) {
				float dx = (x + 0.5f) - half;
				float dxCell = ((x / 2) * 2 + 1.0f) - half;
				float dist = (float) Math.hypot(dx, dy);
				if (dist >= 15.2f) {
					continue;
				}
				float ang = (float) Math.atan2(dy, dx);
				int h = pixelHash(x, y, salt);
				float pinholeR = 2.65f + (float) Math.sin(ang * 5.0 + phase) * 0.35f;
				float lipR = pinholeR + 1.65f;
				float starRay = (float) Math.pow(Math.abs(Math.cos(ang * rayCount * 0.5f + phase)), 6.0) * 6.2f
					+ (float) Math.pow(Math.abs(Math.sin(ang * (rayCount - 3) * 0.5f - phase)), 8.0) * 3.8f;
				float scorchR = 7.4f + starRay;

				int argb = 0;
				if (dist <= pinholeR) {
					argb = 0xFF040406;
				} else if (dist <= lipR) {
					// Copper-tinged molten splash ring around shaped-charge jet entry.
					int rCol = Math.clamp(0x6E + (h % 26), 0x58, 0x9E);
					int gCol = Math.clamp(0x5A + (h % 20), 0x46, 0x82);
					int bCol = Math.clamp(0x4E + (h % 16), 0x3C, 0x6E);
					argb = 0xF4000000 | (rCol << 16) | (gCol << 8) | bCol;
				} else if (dist <= scorchR) {
					float distCell = (float) Math.hypot(dxCell, dyCell);
					float t = Math.clamp((distCell - lipR) / Math.max(1.0f, scorchR - lipR), 0.0f, 1.0f);
					float fade = Math.round((1.0f - t) * (1.0f - t) * 6.0f) / 6.0f;
					int a = Math.clamp(Math.round(fade * 200.0f), 0, 0xC8);
					if (a > 6) {
						int shade = 0x16 + (h % 10);
						argb = (a << 24) | (shade << 16) | (Math.max(0, shade - 1) << 8) | Math.max(0, shade - 2);
					}
				}
				out[(oy + y) * ARMOR_ATLAS_PX + (ox + x)] = argb;
			}
		}
	}

	private static void paintHeBlastDentTile(int[] out, int ox, int oy) {
		float half = ARMOR_TILE_PX * 0.5f;
		for (int y = 0; y < ARMOR_TILE_PX; y++) {
			float dy = (y + 0.5f) - half;
			float dyCell = ((y / 2) * 2 + 1.0f) - half;
			for (int x = 0; x < ARMOR_TILE_PX; x++) {
				float dx = (x + 0.5f) - half;
				float dxCell = ((x / 2) * 2 + 1.0f) - half;
				float dist = (float) Math.hypot(dx, dy);
				if (dist >= 15.3f) {
					continue;
				}
				float ang = (float) Math.atan2(dy, dx);
				int h = pixelHash(x, y, 911);
				float raySpike = (float) Math.pow(Math.max(0.0, Math.cos(ang * 8.0 + 0.2)), 5.0) * 3.6f
					+ (float) Math.pow(Math.max(0.0, Math.sin(ang * 5.0 - 0.6)), 6.0) * 2.4f;
				float dentR = 4.4f + (float) Math.sin(ang * 4.0) * 0.65f;
				float scorchR = 11.8f + raySpike;

				int argb = 0;
				if (dist <= dentR) {
					float bevel = (dx * 0.707f + dy * 0.707f) / Math.max(dist, 0.5f);
					int shade = Math.clamp(0x52 + Math.round(bevel * 34.0f) + ((h % 13) - 6), 0x26, 0xA8);
					argb = 0xFA000000 | (shade << 16) | (shade << 8) | Math.min(255, shade + 6);
				} else if (dist <= dentR + 1.9f && (h % 3) != 0) {
					int shade = 0x6E + (h % 26);
					argb = 0xEA000000 | (shade << 16) | (shade << 8) | Math.min(255, shade + 6);
				} else if (dist <= scorchR) {
					float distCell = (float) Math.hypot(dxCell, dyCell);
					float t = Math.clamp((distCell - dentR) / Math.max(1.0f, scorchR - dentR), 0.0f, 1.0f);
					float fade = Math.round((1.0f - t) * (1.0f - t) * 6.0f) / 6.0f;
					int a = Math.clamp(Math.round(fade * 200.0f), 0, 0xC8);
					if (a > 6) {
						int shade = 0x18 + (h % 10);
						argb = (a << 24) | (shade << 16) | ((shade - 1) << 8) | Math.max(0, shade - 3);
					}
				}
				out[(oy + y) * ARMOR_ATLAS_PX + (ox + x)] = argb;
			}
		}
	}

	private static void paintRicochetTile(int[] out, int ox, int oy, int variant) {
		float half = ARMOR_TILE_PX * 0.5f;
		int salt = 1031 + variant * 149;
		float curveAmp = (variant - 1) * 0.75f;
		for (int y = 0; y < ARMOR_TILE_PX; y++) {
			float dyRaw = (y + 0.5f) - half;
			for (int x = 0; x < ARMOR_TILE_PX; x++) {
				float dx = (x + 0.5f) - half;
				float u = dx / 13.5f; // -1 entry (-U) -> +1 exit (+U)
				if (u < -0.96f || u > 0.96f) {
					continue;
				}
				float tFwd = Math.clamp((u + 0.96f) / 1.92f, 0.0f, 1.0f); // 0 entry -> 1 exit
				float dy = dyRaw - (float) Math.sin(tFwd * Math.PI) * curveAmp;
				int h = pixelHash(x, y, salt);

				// Forward-biased taper: narrow sharp entry at -U, wider rolled steel burr peaking at +0.25..+0.65 U.
				float widthProfile = (0.38f + 0.95f * smoothstep(0.08f, 0.76f, tFwd))
					* (1.0f - smoothstep(0.78f, 0.99f, tFwd));
				float coreHalfY = (1.65f + variant * 0.12f) * widthProfile;
				float lipHalfY = (2.85f + variant * 0.15f) * widthProfile;
				float sootHalfY = (4.35f) * widthProfile;
				float ady = Math.abs(dy);
				if (ady > sootHalfY || widthProfile <= 0.02f) {
					continue;
				}

				int argb = 0;
				if (ady <= coreHalfY) {
					// Narrow darker entry notch on -U, brightening to peak bare cool-steel sheen on +U.
					float sheen = smoothstep(0.10f, 0.72f, tFwd);
					int base = Math.round(0x52 + (0xD4 - 0x52) * sheen);
					int shade = Math.clamp(base - (h % 14), 0x3A, 0xDF);
					argb = 0xF4000000 | (shade << 16) | (Math.min(255, shade + 4) << 8) | Math.min(255, shade + 10);
				} else if (ady <= lipHalfY) {
					// Rolled steel shadow/burr lip (heavier towards exit end).
					int a = Math.clamp(Math.round((0.55f + 0.45f * tFwd) * 215.0f), 0, 215);
					int shade = dy > 0 ? (0x24 + (h & 7)) : (0x62 + Math.round(tFwd * 42.0f));
					argb = (a << 24) | (shade << 16) | (shade << 8) | Math.min(255, shade + 6);
				} else {
					float t = Math.clamp((ady - lipHalfY) / Math.max(0.5f, sootHalfY - lipHalfY), 0.0f, 1.0f);
					float fade = Math.round((1.0f - t) * (1.0f - t) * 5.0f) / 5.0f;
					int a = Math.clamp(Math.round(fade * 145.0f), 0, 145);
					if (a > 6) {
						argb = (a << 24) | 0x001E1D1C;
					}
				}
				out[(oy + y) * ARMOR_ATLAS_PX + (ox + x)] = argb;
			}
		}
	}

	private static void paintHotRicochetScrapeTile(int[] out, int ox, int oy) {
		float half = ARMOR_TILE_PX * 0.5f;
		for (int y = 0; y < ARMOR_TILE_PX; y++) {
			float dy = (y + 0.5f) - half;
			for (int x = 0; x < ARMOR_TILE_PX; x++) {
				float dx = (x + 0.5f) - half;
				float u = dx / 13.5f;
				if (u < -0.55f || u > 0.94f) {
					continue;
				}
				// Glowing friction streak peaks at +0.25..+0.65 U.
				float along = smoothstep(-0.55f, 0.30f, u) * (1.0f - smoothstep(0.68f, 0.94f, u));
				float halfY = 2.1f * (0.45f + 0.55f * along);
				float ady = Math.abs(dy);
				if (ady > halfY || along <= 0.02f) {
					continue;
				}
				float radial = 1.0f - ady / halfY;
				float intensity = along * radial * radial;
				int a = Math.clamp(Math.round(intensity * 255.0f), 0, 255);
				if (a > 6) {
					out[(oy + y) * ARMOR_ATLAS_PX + (ox + x)] = (a << 24) | 0x00FFFFFF;
				}
			}
		}
	}

	private static void paintAutocannonTile(int[] out, int ox, int oy, int variant) {
		float half = ARMOR_TILE_PX * 0.5f;
		int salt = 1171 + variant * 131;
		for (int y = 0; y < ARMOR_TILE_PX; y++) {
			float dy = (y + 0.5f) - half;
			for (int x = 0; x < ARMOR_TILE_PX; x++) {
				float dx = (x + 0.5f) - half;
				float dist = (float) Math.hypot(dx, dy);
				if (dist >= 13.5f) {
					continue;
				}
				float ang = (float) Math.atan2(dy, dx);
				int h = pixelHash(x, y, salt);
				float pitR = 2.2f + variant * 0.25f + (float) Math.sin(ang * 4.0 + variant) * 0.35f;
				float chipR = pitR + 1.8f + ((h & 1) * 0.6f);
				float scorchR = 6.8f + (float) Math.cos(ang * 5.0 + variant * 1.3f) * 1.4f;
				int argb = 0;
				if (dist <= pitR) {
					argb = 0xFF0A0B0E;
				} else if (dist <= chipR) {
					int shade = Math.clamp(0x78 + (h % 36), 0x60, 0xB2);
					argb = 0xEE000000 | (shade << 16) | (shade << 8) | Math.min(255, shade + 6);
				} else if (dist <= scorchR) {
					float t = Math.clamp((dist - chipR) / Math.max(1.0f, scorchR - chipR), 0.0f, 1.0f);
					float fade = Math.round((1.0f - t) * (1.0f - t) * 5.0f) / 5.0f;
					int a = Math.clamp(Math.round(fade * 160.0f), 0, 160);
					if (a > 6) {
						argb = (a << 24) | 0x001D1C1B;
					}
				}
				out[(oy + y) * ARMOR_ATLAS_PX + (ox + x)] = argb;
			}
		}
	}

	private static void paintHotRimTile(int[] out, int ox, int oy, float ringR, float ringWidth, int salt) {
		float half = ARMOR_TILE_PX * 0.5f;
		for (int y = 0; y < ARMOR_TILE_PX; y++) {
			float dy = (y + 0.5f) - half;
			for (int x = 0; x < ARMOR_TILE_PX; x++) {
				float dx = (x + 0.5f) - half;
				float dist = (float) Math.hypot(dx, dy);
				if (dist < ringR - ringWidth * 0.55f || dist >= 15.0f) {
					continue;
				}
				int h = pixelHash(x, y, salt);
				float ringDist = Math.abs(dist - ringR);
				if (ringDist < ringWidth) {
					float glow = 1.0f - ringDist / ringWidth;
					float intensity = glow * glow * (0.82f + 0.18f * ((h & 7) / 7.0f));
					int a = Math.clamp(Math.round(intensity * 255.0f), 0, 255);
					if (a > 6) {
						out[(oy + y) * ARMOR_ATLAS_PX + (ox + x)] = (a << 24) | 0x00FFFFFF;
					}
				}
			}
		}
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

	private static int pixelHash(int x, int y, int salt) {
		int h = x * 374761393 + y * 668265263 + salt * 1442695041;
		h = (h ^ (h >>> 13)) * 1274126177;
		return Math.abs(h ^ (h >>> 16));
	}
}
