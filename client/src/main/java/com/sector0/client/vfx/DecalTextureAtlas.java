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

	private final Identifier atlasTextureId = Identifier.fromNamespaceAndPath(
		Sector0ClientMod.MOD_ID,
		"vfx/decal_atlas"
	);
	private final Identifier solidWhiteTextureId = Identifier.fromNamespaceAndPath(
		Sector0ClientMod.MOD_ID,
		"vfx/solid_white"
	);
	private boolean uploaded;

	public Identifier atlasTextureId() {
		return atlasTextureId;
	}

	public Identifier solidWhiteTextureId() {
		return solidWhiteTextureId;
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

		uploaded = true;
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
