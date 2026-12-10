package com.sector0.client.render;

import com.sector0.client.model.GeoModel;
import com.sector0.client.model.GeoModel.BakedQuad;
import com.sector0.client.model.GeoModel.BakedVertex;
import com.sector0.client.model.GeoModel.GeoBone;
import java.util.Arrays;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.function.Predicate;
import net.minecraft.core.component.DataComponents;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.world.item.BlockItem;
import net.minecraft.world.item.BowItem;
import net.minecraft.world.item.CrossbowItem;
import net.minecraft.world.item.Item;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.ShieldItem;
import net.minecraft.world.item.TridentItem;
import org.joml.Matrix4f;
import org.joml.Vector3f;

/**
 * Reusable zero-GC camera-relative triangle collector for the Sector-0 3-tile Entity Shadow Atlas.
 * Packs {@code (posX, posY, posZ, casterId)} = 4 floats per vertex ({@code 16} bytes/vertex).
 */
public final class Sector0ShadowCollector {
	public static final int FLOATS_PER_VERTEX = 4;
	public static final int MAX_TRIANGLES = 131_072; // 65,536 quads max safety cap
	private static final int INITIAL_TRIANGLE_CAPACITY = 4096;

	public enum HeldItemSilhouette {
		NONE,
		BLOCK,
		SHIELD,
		BOW,
		CROSSBOW,
		TRIDENT,
		TOOL_BLADE,
		TORCH_ROD,
		GENERIC
	}

	private float[] data = new float[INITIAL_TRIANGLE_CAPACITY * 3 * FLOATS_PER_VERTEX];
	private int vertexCount;

	// Scratch vectors/matrices reused across emit calls (render-thread single-threaded collector)
	private final Matrix4f scratchMat = new Matrix4f();
	private final Vector3f v0 = new Vector3f();
	private final Vector3f v1 = new Vector3f();
	private final Vector3f v2 = new Vector3f();
	private final Vector3f v3 = new Vector3f();
	private final Vector3f c000 = new Vector3f();
	private final Vector3f c100 = new Vector3f();
	private final Vector3f c110 = new Vector3f();
	private final Vector3f c010 = new Vector3f();
	private final Vector3f c001 = new Vector3f();
	private final Vector3f c101 = new Vector3f();
	private final Vector3f c111 = new Vector3f();
	private final Vector3f c011 = new Vector3f();

	public void clear() {
		vertexCount = 0;
	}

	public int vertexCount() {
		return vertexCount;
	}

	public int triangleCount() {
		return vertexCount / 3;
	}

	public float[] rawData() {
		return data;
	}

	public boolean isEmpty() {
		return vertexCount == 0;
	}

	public void emitTriangle(
		float x0, float y0, float z0,
		float x1, float y1, float z1,
		float x2, float y2, float z2,
		int casterId
	) {
		if (vertexCount + 3 > MAX_TRIANGLES * 3) {
			return;
		}
		if (!Float.isFinite(x0) || !Float.isFinite(y0) || !Float.isFinite(z0)
			|| !Float.isFinite(x1) || !Float.isFinite(y1) || !Float.isFinite(z1)
			|| !Float.isFinite(x2) || !Float.isFinite(y2) || !Float.isFinite(z2)) {
			return;
		}
		ensureCapacityVertices(vertexCount + 3);
		int off = vertexCount * FLOATS_PER_VERTEX;
		float cid = (float) casterId;
		data[off] = x0;
		data[off + 1] = y0;
		data[off + 2] = z0;
		data[off + 3] = cid;
		data[off + 4] = x1;
		data[off + 5] = y1;
		data[off + 6] = z1;
		data[off + 7] = cid;
		data[off + 8] = x2;
		data[off + 9] = y2;
		data[off + 10] = z2;
		data[off + 11] = cid;
		vertexCount += 3;
	}

	public void emitQuad(
		float x0, float y0, float z0,
		float x1, float y1, float z1,
		float x2, float y2, float z2,
		float x3, float y3, float z3,
		int casterId
	) {
		if (vertexCount + 6 > MAX_TRIANGLES * 3) {
			return;
		}
		if (!Float.isFinite(x0) || !Float.isFinite(y0) || !Float.isFinite(z0)
			|| !Float.isFinite(x1) || !Float.isFinite(y1) || !Float.isFinite(z1)
			|| !Float.isFinite(x2) || !Float.isFinite(y2) || !Float.isFinite(z2)
			|| !Float.isFinite(x3) || !Float.isFinite(y3) || !Float.isFinite(z3)) {
			return;
		}
		ensureCapacityVertices(vertexCount + 6);
		int off = vertexCount * FLOATS_PER_VERTEX;
		float cid = (float) casterId;
		// Tri 1: v0, v1, v2
		data[off] = x0;
		data[off + 1] = y0;
		data[off + 2] = z0;
		data[off + 3] = cid;
		data[off + 4] = x1;
		data[off + 5] = y1;
		data[off + 6] = z1;
		data[off + 7] = cid;
		data[off + 8] = x2;
		data[off + 9] = y2;
		data[off + 10] = z2;
		data[off + 11] = cid;
		// Tri 2: v0, v2, v3
		data[off + 12] = x0;
		data[off + 13] = y0;
		data[off + 14] = z0;
		data[off + 15] = cid;
		data[off + 16] = x2;
		data[off + 17] = y2;
		data[off + 18] = z2;
		data[off + 19] = cid;
		data[off + 20] = x3;
		data[off + 21] = y3;
		data[off + 22] = z3;
		data[off + 23] = cid;
		vertexCount += 6;
	}

	/**
	 * Emits all 6 faces (12 triangles) of a local-space box transformed by {@code mat} into camera-relative space.
	 */
	public void emitBox(
		Matrix4f mat,
		float minX, float minY, float minZ,
		float maxX, float maxY, float maxZ,
		int casterId
	) {
		if (mat == null || vertexCount + 36 > MAX_TRIANGLES * 3) {
			return;
		}
		mat.transformPosition(minX, minY, minZ, c000);
		mat.transformPosition(maxX, minY, minZ, c100);
		mat.transformPosition(maxX, maxY, minZ, c110);
		mat.transformPosition(minX, maxY, minZ, c010);
		mat.transformPosition(minX, minY, maxZ, c001);
		mat.transformPosition(maxX, minY, maxZ, c101);
		mat.transformPosition(maxX, maxY, maxZ, c111);
		mat.transformPosition(minX, maxY, maxZ, c011);
		// -Z, +Z, -X, +X, -Y, +Y
		emitQuad(c000.x, c000.y, c000.z, c010.x, c010.y, c010.z, c110.x, c110.y, c110.z, c100.x, c100.y, c100.z, casterId);
		emitQuad(c001.x, c001.y, c001.z, c101.x, c101.y, c101.z, c111.x, c111.y, c111.z, c011.x, c011.y, c011.z, casterId);
		emitQuad(c000.x, c000.y, c000.z, c001.x, c001.y, c001.z, c011.x, c011.y, c011.z, c010.x, c010.y, c010.z, casterId);
		emitQuad(c100.x, c100.y, c100.z, c110.x, c110.y, c110.z, c111.x, c111.y, c111.z, c101.x, c101.y, c101.z, casterId);
		emitQuad(c000.x, c000.y, c000.z, c100.x, c100.y, c100.z, c101.x, c101.y, c101.z, c001.x, c001.y, c001.z, casterId);
		emitQuad(c010.x, c010.y, c010.z, c011.x, c011.y, c011.z, c111.x, c111.y, c111.z, c110.x, c110.y, c110.z, casterId);
	}

	/**
	 * Emits all non-skipped bones' pre-baked quads from a {@link GeoModel}. Both {@code rootTransform} and
	 * {@code boneMats} match the exact world-render convention ({@code worldMat = rootTransform * boneMat}).
	 */
	public void emitGeoModel(
		GeoModel geo,
		Map<String, Matrix4f> boneMats,
		Matrix4f rootTransform,
		Predicate<String> skipBone,
		long destroyedDecoMask,
		int casterId
	) {
		if (geo == null || boneMats == null || boneMats.isEmpty()) {
			return;
		}
		for (GeoBone bone : geo.bones()) {
			String name = bone.name();
			if (bone.quads().isEmpty() || (skipBone != null && skipBone.test(name))) {
				continue;
			}
			Matrix4f bm = boneMats.get(name);
			if (bm == null) {
				continue;
			}
			if (rootTransform != null) {
				scratchMat.set(rootTransform).mul(bm);
			} else {
				scratchMat.set(bm);
			}
			emitBakedQuads(bone.quads(), scratchMat, destroyedDecoMask, casterId);
		}
	}

	public void emitBakedQuads(List<BakedQuad> quads, Matrix4f worldMat, long destroyedDecoMask, int casterId) {
		if (quads == null || quads.isEmpty() || worldMat == null) {
			return;
		}
		for (int i = 0; i < quads.size(); i++) {
			BakedQuad q = quads.get(i);
			if (destroyedDecoMask != 0L && q.decoBit() >= 0 && ((destroyedDecoMask >>> q.decoBit()) & 1L) != 0L) {
				continue;
			}
			BakedVertex bv0 = q.v0();
			BakedVertex bv1 = q.v1();
			BakedVertex bv2 = q.v2();
			BakedVertex bv3 = q.v3();
			worldMat.transformPosition(bv0.x(), bv0.y(), bv0.z(), v0);
			worldMat.transformPosition(bv1.x(), bv1.y(), bv1.z(), v1);
			worldMat.transformPosition(bv2.x(), bv2.y(), bv2.z(), v2);
			worldMat.transformPosition(bv3.x(), bv3.y(), bv3.z(), v3);
			emitQuad(v0.x, v0.y, v0.z, v1.x, v1.y, v1.z, v2.x, v2.y, v2.z, v3.x, v3.y, v3.z, casterId);
		}
	}

	/**
	 * Classifies any non-Sector-0 vanilla Minecraft {@link ItemStack} into a crisp voxel shadow silhouette.
	 */
	public static HeldItemSilhouette classifyVanillaItem(ItemStack stack) {
		if (stack == null || stack.isEmpty()) {
			return HeldItemSilhouette.NONE;
		}
		Item item = stack.getItem();
		if (item instanceof ShieldItem) {
			return HeldItemSilhouette.SHIELD;
		}
		if (item instanceof BowItem) {
			return HeldItemSilhouette.BOW;
		}
		if (item instanceof CrossbowItem) {
			return HeldItemSilhouette.CROSSBOW;
		}
		if (item instanceof TridentItem) {
			return HeldItemSilhouette.TRIDENT;
		}
		String path = BuiltInRegistries.ITEM.getKey(item).getPath().toLowerCase(Locale.ROOT);
		if (path.contains("torch") || path.contains("rod") || path.contains("stick") || path.contains("candle") || path.contains("spyglass")) {
			return HeldItemSilhouette.TORCH_ROD;
		}
		if (item instanceof BlockItem) {
			return HeldItemSilhouette.BLOCK;
		}
		if (stack.has(DataComponents.WEAPON) || stack.has(DataComponents.TOOL)
			|| path.contains("sword") || path.contains("axe") || path.contains("pickaxe")
			|| path.contains("shovel") || path.contains("hoe") || path.contains("mace") || path.contains("spear")) {
			return HeldItemSilhouette.TOOL_BLADE;
		}
		return HeldItemSilhouette.GENERIC;
	}

	/**
	 * Emits a recognizable voxel shadow silhouette for a vanilla Minecraft item held in the articulated lower arm
	 * ({@code handMat} = camera-relative {@code rArmLM} or {@code lArmLM}, where wrist sits at {@code y = -0.33 m}
	 * and forward is {@code -Z}).
	 */
	public void emitVanillaHeldItem(ItemStack stack, Matrix4f handMat, boolean leftHand, int casterId) {
		HeldItemSilhouette kind = classifyVanillaItem(stack);
		if (kind != HeldItemSilhouette.NONE) {
			emitHeldItemSilhouette(kind, handMat, leftHand, casterId);
		}
	}

	public void emitHeldItemSilhouette(HeldItemSilhouette kind, Matrix4f handMat, boolean leftHand, int casterId) {
		if (kind == null || kind == HeldItemSilhouette.NONE || handMat == null) {
			return;
		}
		float side = leftHand ? -1.0f : 1.0f;
		// Wrist origin in lower-arm bone space: elbow=(0,0,0), fist=(0, -0.33, -0.05)
		float wy = -0.33f;
		switch (kind) {
			case BLOCK -> emitBox(
				handMat,
				-0.18f, wy - 0.18f, -0.40f,
				0.18f, wy + 0.18f, -0.04f,
				casterId
			);
			case SHIELD -> emitBox(
				handMat,
				side * 0.08f - 0.04f, wy - 0.36f, -0.36f,
				side * 0.08f + 0.04f, wy + 0.56f, 0.18f,
				casterId
			);
			case BOW -> {
				// Upper limb, lower limb, and vertical bow riser held ahead of the fist
				emitBox(handMat, -0.03f, wy - 0.42f, -0.34f, 0.03f, wy + 0.44f, -0.26f, casterId);
				emitBox(handMat, -0.025f, wy + 0.30f, -0.28f, 0.025f, wy + 0.48f, -0.08f, casterId);
				emitBox(handMat, -0.025f, wy - 0.46f, -0.28f, 0.025f, wy - 0.28f, -0.08f, casterId);
			}
			case CROSSBOW -> {
				// Stock/body + wide horizontal bow prod
				emitBox(handMat, -0.045f, wy - 0.05f, -0.58f, 0.045f, wy + 0.05f, 0.06f, casterId);
				emitBox(handMat, -0.34f, wy - 0.03f, -0.48f, 0.34f, wy + 0.03f, -0.38f, casterId);
			}
			case TRIDENT -> {
				// Long shaft + 3-prong head
				emitBox(handMat, -0.03f, wy - 0.03f, -1.10f, 0.03f, wy + 0.03f, 0.32f, casterId);
				emitBox(handMat, -0.14f, wy - 0.03f, -1.32f, 0.14f, wy + 0.03f, -1.04f, casterId);
			}
			case TOOL_BLADE -> {
				// Angled hilt + sword blade / tool head extending forward (-Z) and slightly down/out
				emitBox(handMat, -0.03f, wy - 0.03f, -0.16f, 0.03f, wy + 0.03f, 0.08f, casterId);
				emitBox(handMat, -0.045f, wy - 0.06f, -0.74f, 0.045f, wy + 0.08f, -0.14f, casterId);
			}
			case TORCH_ROD -> emitBox(
				handMat,
				-0.045f, wy - 0.06f, -0.44f,
				0.045f, wy + 0.36f, -0.08f,
				casterId
			);
			case GENERIC -> emitBox(
				handMat,
				-0.09f, wy - 0.11f, -0.24f,
				0.09f, wy + 0.11f, -0.04f,
				casterId
			);
			case NONE -> {
			}
		}
	}

	private void ensureCapacityVertices(int neededVertices) {
		int neededFloats = neededVertices * FLOATS_PER_VERTEX;
		if (neededFloats <= data.length) {
			return;
		}
		int newLen = data.length;
		int maxFloats = MAX_TRIANGLES * 3 * FLOATS_PER_VERTEX;
		while (newLen < neededFloats && newLen < maxFloats) {
			newLen = Math.min(maxFloats, newLen * 2);
		}
		data = Arrays.copyOf(data, newLen);
	}
}
