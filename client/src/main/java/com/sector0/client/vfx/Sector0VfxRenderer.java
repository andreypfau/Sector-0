package com.sector0.client.vfx;

import com.mojang.blaze3d.pipeline.RenderPipeline;
import com.mojang.blaze3d.vertex.PoseStack;
import com.mojang.blaze3d.vertex.VertexConsumer;
import com.mojang.renderpearl.api.pipeline.BlendFunction;
import com.mojang.renderpearl.api.pipeline.ColorTargetState;
import com.mojang.renderpearl.api.pipeline.CompareOp;
import com.mojang.renderpearl.api.pipeline.DepthStencilState;
import com.sector0.client.protocol.Sector0Messages.BlockDecalEntry;
import com.sector0.client.protocol.Sector0Messages.DecalKind;
import com.sector0.client.render.InterpolationMath;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.ClientWorldState.ActiveSmokeCloud;
import com.sector0.client.vfx.CorpseRagdollPool.GibCube;
import com.sector0.client.vfx.CorpseRagdollPool.LimbPart;
import com.sector0.client.vfx.CorpseRagdollPool.RagdollInstance;
import com.sector0.client.vfx.ShellCasingPool.ShellCasing;
import java.util.Collection;
import java.util.EnumMap;
import java.util.List;
import java.util.Objects;
import java.util.concurrent.ConcurrentHashMap;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.renderer.OrderedSubmitNodeCollector;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.oit.OitStage;
import net.minecraft.client.renderer.pipeline.RenderPipelines;
import net.minecraft.client.renderer.pipeline.variant.EntityRenderPipelineVariant;
import net.minecraft.client.renderer.rendertype.RenderSetup;
import net.minecraft.client.renderer.rendertype.RenderType;
import net.minecraft.client.renderer.rendertype.RenderTypes;
import net.minecraft.client.renderer.texture.OverlayTexture;
import net.minecraft.core.BlockPos;
import net.minecraft.resources.Identifier;
import net.minecraft.util.LightCoordsUtil;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.phys.Vec3;
import org.joml.Matrix3f;
import org.joml.Matrix4f;
import org.joml.Quaternionf;
import org.joml.Vector3f;

/**
 * Submits 3D shell casings, articulated pixel ragdoll cuboids & crimson gibs,
 * volumetric smoke plumes (opaque in FLIR when thermal-blocking), and offset
 * exposed-face block decals into Minecraft 26.4's {@link SubmitNodeCollector}.
 */
public final class Sector0VfxRenderer {
	private static final float DECAL_NORMAL_OFFSET_M = 0.008f;
	private static final float[][] FACE_NORMALS = {
		{ 0.0f, -1.0f,  0.0f}, // 0: Down (-Y)
		{ 0.0f,  1.0f,  0.0f}, // 1: Up (+Y)
		{ 0.0f,  0.0f, -1.0f}, // 2: North (-Z)
		{ 0.0f,  0.0f,  1.0f}, // 3: South (+Z)
		{-1.0f,  0.0f,  0.0f}, // 4: West (-X)
		{ 1.0f,  0.0f,  0.0f}  // 5: East (+X)
	};
	private static final float[][][] UNIT_FACE_CORNERS = {
		{{0, 0, 0}, {1, 0, 0}, {1, 0, 1}, {0, 0, 1}}, // Down (-Y)
		{{0, 1, 0}, {0, 1, 1}, {1, 1, 1}, {1, 1, 0}}, // Up (+Y)
		{{0, 0, 0}, {0, 1, 0}, {1, 1, 0}, {1, 0, 0}}, // North (-Z)
		{{0, 0, 1}, {1, 0, 1}, {1, 1, 1}, {0, 1, 1}}, // South (+Z)
		{{0, 0, 0}, {0, 0, 1}, {0, 1, 1}, {0, 1, 0}}, // West (-X)
		{{1, 0, 0}, {1, 1, 0}, {1, 1, 1}, {1, 0, 1}}  // East (+X)
	};
	private static final float[][] SMOKE_LOBE_OFFSETS = {
		{ 0.00f,  0.00f,  0.00f, 0.85f},
		{ 0.42f,  0.18f,  0.22f, 0.68f},
		{-0.38f,  0.24f, -0.26f, 0.66f},
		{ 0.20f, -0.16f, -0.40f, 0.62f},
		{-0.24f, -0.12f,  0.38f, 0.64f}
	};

	private static final EntityRenderPipelineVariant TRANSLUCENT_CULL_NO_DEPTH_WRITE =
		new EntityRenderPipelineVariant(
			"sector0_translucent_cull_no_depth_write",
			new ColorTargetState(BlendFunction.TRANSLUCENT),
			new DepthStencilState(CompareOp.GREATER_THAN_OR_EQUAL, false),
			EntityRenderPipelineVariant.Lighting.DEFAULT,
			true,
			true,
			true,
			true,
			false,
			false,
			false,
			false,
			false
		);
	private static final EnumMap<OitStage, RenderPipeline> TRANSLUCENT_OIT_PIPELINES =
		new EnumMap<>(OitStage.class);
	private static volatile RenderPipeline translucentClassicPipeline;
	private static final ConcurrentHashMap<Identifier, RenderType> TRANSLUCENT_NO_DEPTH_WRITE_TYPES =
		new ConcurrentHashMap<>();

	private final DecalTextureAtlas atlas;
	private final ShellCasingPool casingPool;
	private final CorpseRagdollPool ragdollPool;

	public Sector0VfxRenderer(
		DecalTextureAtlas atlas,
		ShellCasingPool casingPool,
		CorpseRagdollPool ragdollPool
	) {
		this.atlas = Objects.requireNonNull(atlas, "atlas");
		this.casingPool = Objects.requireNonNull(casingPool, "casingPool");
		this.ragdollPool = Objects.requireNonNull(ragdollPool, "ragdollPool");
	}

	public void render(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		OrderedSubmitNodeCollector translucentOrder,
		ClientWorldState worldState,
		Vec3 cam,
		float partialTick,
		boolean flirActive,
		ClientLevel level
	) {
		List<ShellCasing> casings = casingPool.active();
		List<RagdollInstance> ragdolls = ragdollPool.active();
		List<ActiveSmokeCloud> smokeClouds = worldState.smokeClouds();
		Collection<BlockDecalEntry> decals = worldState.decals();

		if (casings.isEmpty() && ragdolls.isEmpty() && smokeClouds.isEmpty() && decals.isEmpty()) {
			return;
		}
		atlas.ensureUploaded();

		if (!casings.isEmpty() || !ragdolls.isEmpty()) {
			collector.submitCustomGeometry(
				poseStack,
				RenderTypes.entityCutoutCull(atlas.solidWhiteTextureId()),
				(pose, vc) -> {
					Matrix4f basePose = pose.pose();
					Matrix3f baseNormal = pose.normal();
					for (ShellCasing c : casings) {
						double wx = InterpolationMath.lerp(c.prevX(), c.x(), partialTick);
						double wy = InterpolationMath.lerp(c.prevY(), c.y(), partialTick);
						double wz = InterpolationMath.lerp(c.prevZ(), c.z(), partialTick);
						Quaternionf rot = c.prevRotation().slerp(c.rotation(), partialTick, new Quaternionf());
						int light = flirActive ? LightCoordsUtil.FULL_BRIGHT : sampleLight(level, wx, wy, wz);
						int color = flirActive ? flirHotColor(c.ageSeconds(), 8.0f, 0xFFF2F2F2, 0xFFA2A2A2) : c.colorArgb();
						emitOrientedBox(
							vc, basePose, baseNormal,
							(float) (wx - cam.x), (float) (wy - cam.y), (float) (wz - cam.z),
							rot, c.widthM(), c.widthM(), c.lengthM(), color, light
						);
					}
					for (RagdollInstance r : ragdolls) {
						int flirColor = flirHotColor(r.ageSeconds(), CorpseRagdollPool.LIFETIME_S, 0xFFECECEC, 0xFF969696);
						for (LimbPart limb : r.limbs()) {
							double wx = InterpolationMath.lerp(limb.prevX(), limb.x(), partialTick);
							double wy = InterpolationMath.lerp(limb.prevY(), limb.y(), partialTick);
							double wz = InterpolationMath.lerp(limb.prevZ(), limb.z(), partialTick);
							Quaternionf rot = limb.prevRotation().slerp(limb.rotation(), partialTick, new Quaternionf());
							int light = flirActive ? LightCoordsUtil.FULL_BRIGHT : sampleLight(level, wx, wy, wz);
							int color = flirActive ? flirColor : limb.colorArgb();
							emitOrientedBox(
								vc, basePose, baseNormal,
								(float) (wx - cam.x), (float) (wy - cam.y), (float) (wz - cam.z),
								rot, limb.sizeX(), limb.sizeY(), limb.sizeZ(), color, light
							);
						}
						for (GibCube gib : r.gibs()) {
							double wx = InterpolationMath.lerp(gib.prevX(), gib.x(), partialTick);
							double wy = InterpolationMath.lerp(gib.prevY(), gib.y(), partialTick);
							double wz = InterpolationMath.lerp(gib.prevZ(), gib.z(), partialTick);
							Quaternionf rot = gib.prevRotation().slerp(gib.rotation(), partialTick, new Quaternionf());
							int light = flirActive ? LightCoordsUtil.FULL_BRIGHT : sampleLight(level, wx, wy, wz);
							int color = flirActive ? flirColor : gib.colorArgb();
							float s = gib.sizeM();
							emitOrientedBox(
								vc, basePose, baseNormal,
								(float) (wx - cam.x), (float) (wy - cam.y), (float) (wz - cam.z),
								rot, s, s, s, color, light
							);
						}
					}
				}
			);
		}

		if (!decals.isEmpty()) {
			translucentOrder.submitCustomGeometry(
				poseStack,
				translucentNoDepthWriteQuads(atlas.atlasTextureId()),
				(pose, vc) -> {
					Matrix4f mat = pose.pose();
					Matrix3f normMat = pose.normal();
					Vector3f norm = new Vector3f();
					Vector3f vpos = new Vector3f();
					for (BlockDecalEntry entry : decals) {
						emitDecalQuad(vc, mat, normMat, entry, cam, flirActive, level, norm, vpos);
					}
				}
			);
		}

		if (!smokeClouds.isEmpty()) {
			submitSmokeClouds(poseStack, collector, translucentOrder, smokeClouds, cam, flirActive, level);
		}
	}

	private void submitSmokeClouds(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		OrderedSubmitNodeCollector translucentOrder,
		List<ActiveSmokeCloud> clouds,
		Vec3 cam,
		boolean flirActive,
		ClientLevel level
	) {
		boolean anyOpaqueThermal = false;
		boolean anyTranslucent = false;
		for (ActiveSmokeCloud cloud : clouds) {
			if (flirActive && cloud.blocksThermal()) {
				anyOpaqueThermal = true;
			} else {
				anyTranslucent = true;
			}
		}

		if (anyOpaqueThermal) {
			collector.submitCustomGeometry(
				poseStack,
				RenderTypes.entityCutoutCull(atlas.solidWhiteTextureId()),
				(pose, vc) -> emitSmokeBatch(pose, vc, clouds, cam, true, true, level)
			);
		}
		if (anyTranslucent) {
			translucentOrder.submitCustomGeometry(
				poseStack,
				translucentNoDepthWriteQuads(atlas.solidWhiteTextureId()),
				(pose, vc) -> emitSmokeBatch(pose, vc, clouds, cam, flirActive, false, level)
			);
		}
	}

	static RenderPipeline translucentNoDepthWritePipeline(OitStage oitStage) {
		if (oitStage == null) {
			RenderPipeline cached = translucentClassicPipeline;
			if (cached != null) {
				return cached;
			}
			RenderPipeline created = RenderPipelines.entity(
				new RenderPipelines.EntityParameters(TRANSLUCENT_CULL_NO_DEPTH_WRITE, null)
			);
			translucentClassicPipeline = created;
			return created;
		}
		synchronized (TRANSLUCENT_OIT_PIPELINES) {
			return TRANSLUCENT_OIT_PIPELINES.computeIfAbsent(
				oitStage,
				stage -> RenderPipelines.entity(new RenderPipelines.EntityParameters(TRANSLUCENT_CULL_NO_DEPTH_WRITE, stage))
			);
		}
	}

	static RenderType translucentNoDepthWriteQuads(Identifier textureId) {
		return TRANSLUCENT_NO_DEPTH_WRITE_TYPES.computeIfAbsent(
			Objects.requireNonNull(textureId, "textureId"),
			id -> RenderType.create(
				"sector0_translucent_no_depth_write",
				RenderSetup.builder(Sector0VfxRenderer::translucentNoDepthWritePipeline)
					.withTexture("Sampler0", id)
					.useLightmap()
					.useOverlay()
					.sortOnUpload()
					.createRenderSetup()
			)
		);
	}

	private static void emitSmokeBatch(
		PoseStack.Pose pose,
		VertexConsumer vc,
		List<ActiveSmokeCloud> clouds,
		Vec3 cam,
		boolean flirActive,
		boolean opaqueThermalOnly,
		ClientLevel level
	) {
		Matrix4f basePose = pose.pose();
		Matrix3f baseNormal = pose.normal();
		Quaternionf rot = new Quaternionf();
		for (ActiveSmokeCloud cloud : clouds) {
			boolean thermalOpaque = flirActive && cloud.blocksThermal();
			if (thermalOpaque != opaqueThermalOnly) {
				continue;
			}
			float duration = Math.max(cloud.durationS(), 0.1f);
			float age = cloud.ageSeconds();
			float growth = Math.clamp(0.28f + age * 0.85f, 0.28f, 1.0f);
			float fade = Math.clamp(cloud.remainingS() / (duration * 0.25f), 0.0f, 1.0f);
			float radius = Math.max(cloud.radiusM(), 0.5f) * growth;

			double[] center = cloud.center();
			int light = flirActive ? LightCoordsUtil.FULL_BRIGHT : sampleLight(level, center[0], center[1], center[2]);
			int alpha = thermalOpaque ? 0xFF : Math.clamp(Math.round(fade * 196.0f), 12, 196);
			int rgb = thermalOpaque ? 0xE2E6EA : (flirActive ? 0xB8BDC2 : 0xC4C9CE);
			int color = (alpha << 24) | rgb;

			float yaw = ((cloud.cloudId() * 37) & 31) * 0.196f + age * 0.12f;
			rot.identity().rotateY(yaw);
			for (float[] lobe : SMOKE_LOBE_OFFSETS) {
				float side = radius * lobe[3];
				float lx = (float) (center[0] - cam.x) + lobe[0] * radius;
				float ly = (float) (center[1] - cam.y) + lobe[1] * radius;
				float lz = (float) (center[2] - cam.z) + lobe[2] * radius;
				emitOrientedBox(vc, basePose, baseNormal, lx, ly, lz, rot, side, side, side, color, light);
			}
		}
	}

	private static void emitDecalQuad(
		VertexConsumer vc,
		Matrix4f mat,
		Matrix3f normMat,
		BlockDecalEntry entry,
		Vec3 cam,
		boolean flirActive,
		ClientLevel level,
		Vector3f norm,
		Vector3f vpos
	) {
		int face = entry.face();
		if (face < 0 || face >= 6) {
			return;
		}
		int[] b = entry.pos();
		float[] fn = FACE_NORMALS[face];
		if (level != null) {
			BlockPos hostPos = new BlockPos(b[0], b[1], b[2]);
			if (level.getBlockState(hostPos).getCollisionShape(level, hostPos).isEmpty()) {
				return;
			}
			BlockPos neighborPos = hostPos.offset(Math.round(fn[0]), Math.round(fn[1]), Math.round(fn[2]));
			BlockState neighborState = level.getBlockState(neighborPos);
			if (neighborState.isSolidRender() || neighborState.isCollisionShapeFullBlock(level, neighborPos)) {
				return;
			}
		}
		int light = flirActive
			? LightCoordsUtil.FULL_BRIGHT
			: sampleLight(level, b[0] + fn[0], b[1] + fn[1], b[2] + fn[2]);

		int color = 0xFFFFFFFF;
		if (flirActive) {
			color = entry.kind() == DecalKind.BLOOD_POOL ? 0xFFEAEAEA : 0xFF888888;
		}

		float[] uv = DecalTextureAtlas.uvBounds(entry.kind());
		float[] uCorners = {uv[0], uv[0], uv[2], uv[2]};
		float[] vCorners = {uv[1], uv[3], uv[3], uv[1]};

		normMat.transform(norm.set(fn[0], fn[1], fn[2])).normalize();
		float baseX = (float) ((double) b[0] - cam.x) + fn[0] * DECAL_NORMAL_OFFSET_M;
		float baseY = (float) ((double) b[1] - cam.y) + fn[1] * DECAL_NORMAL_OFFSET_M;
		float baseZ = (float) ((double) b[2] - cam.z) + fn[2] * DECAL_NORMAL_OFFSET_M;

		float[][] corners = UNIT_FACE_CORNERS[face];
		for (int i = 0; i < 4; i++) {
			float[] c = corners[i];
			mat.transformPosition(vpos.set(baseX + c[0], baseY + c[1], baseZ + c[2]));
			vc.addVertex(
				vpos.x, vpos.y, vpos.z,
				color,
				uCorners[i], vCorners[i],
				OverlayTexture.NO_OVERLAY,
				light,
				norm.x, norm.y, norm.z
			);
		}
	}

	private static void emitOrientedBox(
		VertexConsumer vc,
		Matrix4f basePose,
		Matrix3f baseNormal,
		float cx, float cy, float cz,
		Quaternionf rot,
		float sx, float sy, float sz,
		int argb,
		int light
	) {
		Matrix4f boxMat = new Matrix4f(basePose).translate(cx, cy, cz).rotate(rot);
		Matrix3f boxNorm = new Matrix3f(baseNormal).rotate(rot);
		Vector3f pos = new Vector3f();
		Vector3f norm = new Vector3f();

		for (int face = 0; face < 6; face++) {
			float[] fn = FACE_NORMALS[face];
			boxNorm.transform(norm.set(fn[0], fn[1], fn[2])).normalize();
			float[][] corners = UNIT_FACE_CORNERS[face];
			for (int i = 0; i < 4; i++) {
				float[] c = corners[i];
				float lx = (c[0] - 0.5f) * sx;
				float ly = (c[1] - 0.5f) * sy;
				float lz = (c[2] - 0.5f) * sz;
				boxMat.transformPosition(pos.set(lx, ly, lz));
				vc.addVertex(
					pos.x, pos.y, pos.z,
					argb,
					0.5f, 0.5f,
					OverlayTexture.NO_OVERLAY,
					light,
					norm.x, norm.y, norm.z
				);
			}
		}
	}

	private static int flirHotColor(float ageS, float coolSpanS, int hotArgb, int coolArgb) {
		float t = Math.clamp(ageS / Math.max(coolSpanS, 0.1f), 0.0f, 1.0f);
		int hotLum = (hotArgb >>> 16) & 0xFF;
		int coolLum = (coolArgb >>> 16) & 0xFF;
		int lum = Math.clamp(Math.round(hotLum + (coolLum - hotLum) * t), 0, 255);
		return (0xFF << 24) | (lum << 16) | (lum << 8) | lum;
	}

	private static int sampleLight(ClientLevel level, double x, double y, double z) {
		if (level == null || !Double.isFinite(x) || !Double.isFinite(y) || !Double.isFinite(z)) {
			return LightCoordsUtil.FULL_SKY;
		}
		return LightCoordsUtil.getLightCoords(level, BlockPos.containing(x, y, z));
	}
}
