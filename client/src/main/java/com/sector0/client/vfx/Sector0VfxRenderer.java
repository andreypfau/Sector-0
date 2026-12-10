package com.sector0.client.vfx;

import com.mojang.blaze3d.pipeline.RenderPipeline;
import com.mojang.blaze3d.vertex.PoseStack;
import com.mojang.blaze3d.vertex.VertexConsumer;
import com.mojang.renderpearl.api.pipeline.BlendFunction;
import com.mojang.renderpearl.api.pipeline.ColorTargetState;
import com.mojang.renderpearl.api.pipeline.CompareOp;
import com.mojang.renderpearl.api.pipeline.DepthStencilState;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.map.ArtilleryStrategicCamera;
import com.sector0.client.model.OrdnanceAssetRegistry;
import com.sector0.client.model.OrdnanceAssetRegistry.OrdnanceAssets;
import com.sector0.client.protocol.Sector0Messages.BlockDecalEntry;
import com.sector0.client.protocol.Sector0Messages.DecalKind;
import com.sector0.client.protocol.Sector0Messages.PlayerWeaponVisualSync;
import com.sector0.client.render.HeadlightProjector;
import com.sector0.client.render.HeadlightProjector.LightQuad;
import com.sector0.client.render.InterpolationMath;
import com.sector0.client.render.Sector0ShaderBridge;
import com.sector0.client.render.Sector0ShadowCollector;
import com.sector0.client.render.Sector0ShadowRenderer;
import com.sector0.client.render.Sector0WorldRenderer;
import com.sector0.client.render.Sector0WorldRenderer.LevelSolidBlockQuery;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.ClientWorldState.ActiveSmokeCloud;
import com.sector0.client.state.ClientWorldState.ActiveWeaponBullet;
import com.sector0.client.uav.FiberFilamentRenderer;
import com.sector0.client.vfx.MuzzleBlastPool.BloodDecal;
import com.sector0.client.vfx.MuzzleBlastPool.BlowoutJet;
import com.sector0.client.vfx.MuzzleBlastPool.BulletHoleDecal;
import com.sector0.client.vfx.MuzzleBlastPool.CustomBillboard;
import com.sector0.client.vfx.MuzzleBlastPool.DirtClod;
import com.sector0.client.vfx.MuzzleBlastPool.InstantTracer;
import com.sector0.client.vfx.MuzzleBlastPool.MuzzleFlash;
import com.sector0.client.vfx.MuzzleBlastPool.MuzzleFlashStyle;
import com.sector0.client.vfx.MuzzleBlastPool.ShockwaveRing;
import com.sector0.client.vfx.MuzzleBlastPool.SmallArmsVaporTrail;
import com.sector0.client.vfx.MuzzleBlastPool.SparkStreak;
import com.sector0.client.vfx.MuzzleBlastPool.SpriteKind;
import com.sector0.client.vfx.MuzzleBlastPool.TrackMark;
import com.sector0.client.vfx.RagdollNpcManager.NpcSkinLimb;
import com.sector0.client.vfx.RagdollNpcManager.NpcWeaponAttachment;
import com.sector0.client.vfx.RagdollNpcManager.RenderBox;
import com.sector0.client.vfx.RagdollNpcManager.SoldierLimb;
import com.sector0.client.vfx.ShellCasingPool.ShellCasing;
import com.sector0.client.weapon.FirstPersonArmRenderer;
import com.sector0.client.weapon.FlashlightGlareSolver;
import com.sector0.client.weapon.WeaponClientState;
import com.sector0.client.weapon.WeaponShaderBridge;
import com.sector0.client.weapon.WeaponWorldRenderer;
import com.sector0.client.weapon.WeaponSpecLoader.AttachSlotKind;
import com.sector0.client.weapon.WeaponSpecLoader.TacticalMode;
import net.minecraft.client.Minecraft;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.level.ClipContext;
import net.minecraft.world.phys.HitResult;
import java.util.ArrayList;
import java.util.Collection;
import java.util.Comparator;
import java.util.EnumMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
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
import net.minecraft.core.Direction;
import net.minecraft.resources.Identifier;
import net.minecraft.util.LightCoordsUtil;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.phys.Vec3;
import org.joml.Matrix3f;
import org.joml.Matrix4f;
import org.joml.Quaternionf;
import org.joml.Vector3f;

/**
 * Submits detailed multi-part octagonal 3D shell casings, articulated pixel ragdoll cuboids & crimson gibs,
 * camera-facing procedural billowing smoke plumes (opaque in FLIR when thermal-blocking), offset
 * exposed-face block decals, and custom additive 3D muzzle blasts/shockwaves/sparks/blowout fire jets.
 */
public final class Sector0VfxRenderer {
	private static final float DECAL_NORMAL_OFFSET_M = 0.008f;
	private static final float TICK_DT_S = 0.05f;
	private static final int CASING_SIDES = 8;

	private static final float[] OCT_COS = new float[CASING_SIDES];
	private static final float[] OCT_SIN = new float[CASING_SIDES];
	private static final float[] FACET_SHADE = {
		1.08f, 1.02f, 0.92f, 0.85f, 0.88f, 0.95f, 1.04f, 1.10f
	};
	static {
		for (int i = 0; i < CASING_SIDES; i++) {
			double theta = (2.0 * Math.PI * i) / CASING_SIDES;
			OCT_COS[i] = (float) Math.cos(theta);
			OCT_SIN[i] = (float) Math.sin(theta);
		}
	}

	private static final float[][] FACE_NORMALS = {
		{ 0.0f, -1.0f,  0.0f}, // 0: Down (-Y)
		{ 0.0f,  1.0f,  0.0f}, // 1: Up (+Y)
		{ 0.0f,  0.0f, -1.0f}, // 2: North (-Z)
		{ 0.0f,  0.0f,  1.0f}, // 3: South (+Z)
		{-1.0f,  0.0f,  0.0f}, // 4: West (-X)
		{ 1.0f,  0.0f,  0.0f}  // 5: East (+X)
	};
	private static final Direction[] FACE_DIRECTIONS = {
		Direction.DOWN,
		Direction.UP,
		Direction.NORTH,
		Direction.SOUTH,
		Direction.WEST,
		Direction.EAST
	};
	private static final float[][][] UNIT_FACE_CORNERS = {
		{{0, 0, 0}, {1, 0, 0}, {1, 0, 1}, {0, 0, 1}}, // Down (-Y)
		{{0, 1, 0}, {0, 1, 1}, {1, 1, 1}, {1, 1, 0}}, // Up (+Y)
		{{0, 0, 0}, {0, 1, 0}, {1, 1, 0}, {1, 0, 0}}, // North (-Z)
		{{0, 0, 1}, {1, 0, 1}, {1, 1, 1}, {0, 1, 1}}, // South (+Z)
		{{0, 0, 0}, {0, 0, 1}, {0, 1, 1}, {0, 1, 0}}, // West (-X)
		{{1, 0, 0}, {1, 1, 0}, {1, 1, 1}, {1, 0, 1}}  // East (+X)
	};
	// {ox, oy, oz, sizeScale, swirlSpeed, thermalShade01} relative to cloud radius (12 staggered puffs).
	private static final float[][] SMOKE_BILLBOARD_OFFSETS = {
		{ 0.00f,  0.04f,  0.00f, 1.24f,  0.14f, 1.00f},
		{ 0.10f,  0.12f, -0.08f, 1.18f, -0.12f, 0.98f},
		{ 0.46f,  0.18f,  0.22f, 1.06f, -0.18f, 0.93f},
		{-0.44f,  0.24f, -0.24f, 1.04f,  0.21f, 0.92f},
		{ 0.24f, -0.12f, -0.46f, 1.00f, -0.15f, 0.89f},
		{-0.28f, -0.10f,  0.44f, 1.02f,  0.16f, 0.90f},
		{ 0.06f,  0.46f, -0.12f, 0.94f, -0.22f, 0.95f},
		{-0.36f,  0.08f,  0.28f, 0.92f,  0.19f, 0.88f},
		{ 0.38f,  0.32f, -0.24f, 0.90f, -0.17f, 0.91f},
		{-0.18f,  0.40f,  0.30f, 0.86f,  0.24f, 0.87f},
		{ 0.50f, -0.04f, -0.16f, 0.82f, -0.20f, 0.84f},
		{-0.50f,  0.02f, -0.06f, 0.84f,  0.17f, 0.85f}
	};

	public record CasingQuad(
		float x0, float y0, float z0,
		float x1, float y1, float z1,
		float x2, float y2, float z2,
		float x3, float y3, float z3,
		float nx, float ny, float nz,
		int argb
	) {
	}

	private record SmokeBillboard(
		float lx, float ly, float lz,
		float halfSize,
		float swirlRad,
		float[] uv,
		int colorArgb,
		int light,
		double distSq
	) {
	}

	private static final List<CasingQuad> DEFAULT_LARGE_STUB_MESH = buildCasingMesh(
		120.0f, ShellCasingPool.LARGE_STUB_WIDTH_M, ShellCasingPool.LARGE_STUB_LENGTH_M
	);
	private static final List<CasingQuad> DEFAULT_SMALL_CARTRIDGE_MESH = buildCasingMesh(
		12.7f, ShellCasingPool.SMALL_CARTRIDGE_WIDTH_M, ShellCasingPool.SMALL_CARTRIDGE_LENGTH_M
	);
	private static final List<CasingQuad> RIFLE_545_STEEL_MESH = buildRifleCasingMesh(
		ShellCasingPool.RIFLE_CASING_WIDTH_M * 1.28f, ShellCasingPool.RIFLE_CASING_LENGTH_M * 1.28f,
		0xFF7B856E, 0xFF626B56, 0xFFD0864E
	);
	private static final List<CasingQuad> RIFLE_556_BRASS_MESH = buildRifleCasingMesh(
		ShellCasingPool.RIFLE_CASING_WIDTH_M * 1.28f, ShellCasingPool.RIFLE_CASING_LENGTH_M * 1.28f,
		0xFFF2CC5A, 0xFFD9AE3E, 0xFFC29032
	);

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
	private static final EntityRenderPipelineVariant ADDITIVE_EMISSIVE_NO_DEPTH_WRITE =
		new EntityRenderPipelineVariant(
			"sector0_additive_emissive_no_depth_write",
			new ColorTargetState(BlendFunction.LIGHTNING),
			new DepthStencilState(CompareOp.GREATER_THAN_OR_EQUAL, false),
			EntityRenderPipelineVariant.Lighting.NONE,
			true,
			true,
			true,
			true,
			false,
			true,
			false,
			false,
			true
		);
	private static final EnumMap<OitStage, RenderPipeline> TRANSLUCENT_OIT_PIPELINES =
		new EnumMap<>(OitStage.class);
	private static volatile RenderPipeline translucentClassicPipeline;
	private static final ConcurrentHashMap<Identifier, RenderType> TRANSLUCENT_NO_DEPTH_WRITE_TYPES =
		new ConcurrentHashMap<>();
	private static final EnumMap<OitStage, RenderPipeline> ADDITIVE_EMISSIVE_OIT_PIPELINES =
		new EnumMap<>(OitStage.class);
	private static volatile RenderPipeline additiveEmissiveClassicPipeline;
	private static final ConcurrentHashMap<Identifier, RenderType> ADDITIVE_EMISSIVE_NO_DEPTH_WRITE_TYPES =
		new ConcurrentHashMap<>();

	private final DecalTextureAtlas atlas;
	private final ShellCasingPool casingPool;
	private final HumanoidRagdollSolver ragdollSolver;
	private final MuzzleBlastPool muzzleBlastPool;
	private final RagdollNpcManager ragdollNpcManager;

	public Sector0VfxRenderer(
		DecalTextureAtlas atlas,
		ShellCasingPool casingPool,
		HumanoidRagdollSolver ragdollSolver
	) {
		this(atlas, casingPool, ragdollSolver, new MuzzleBlastPool(), new RagdollNpcManager());
	}

	public Sector0VfxRenderer(
		DecalTextureAtlas atlas,
		ShellCasingPool casingPool,
		HumanoidRagdollSolver ragdollSolver,
		MuzzleBlastPool muzzleBlastPool
	) {
		this(atlas, casingPool, ragdollSolver, muzzleBlastPool, new RagdollNpcManager());
	}

	public Sector0VfxRenderer(
		DecalTextureAtlas atlas,
		ShellCasingPool casingPool,
		HumanoidRagdollSolver ragdollSolver,
		MuzzleBlastPool muzzleBlastPool,
		RagdollNpcManager ragdollNpcManager
	) {
		this.atlas = Objects.requireNonNull(atlas, "atlas");
		this.casingPool = Objects.requireNonNull(casingPool, "casingPool");
		this.ragdollSolver = Objects.requireNonNull(ragdollSolver, "ragdollSolver");
		this.muzzleBlastPool = Objects.requireNonNull(muzzleBlastPool, "muzzleBlastPool");
		this.ragdollNpcManager = Objects.requireNonNull(ragdollNpcManager, "ragdollNpcManager");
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
		render(poseStack, collector, translucentOrder, worldState, cam, partialTick, flirActive, false, 0.5f, level);
	}

	public void render(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		OrderedSubmitNodeCollector translucentOrder,
		ClientWorldState worldState,
		Vec3 cam,
		float partialTick,
		boolean flirActive,
		boolean nvgActive,
		float camNightFactor,
		ClientLevel level
	) {
		List<ShellCasing> casings = casingPool.active();
		boolean hasPlayerRagdolls = !ragdollSolver.isEmpty();
		List<DirtClod> dirtClods = muzzleBlastPool.dirtClods();
		List<TrackMark> trackMarks = muzzleBlastPool.trackMarks();
		List<BloodDecal> bloodDecals = muzzleBlastPool.bloodDecals();
		List<BulletHoleDecal> bulletHoles = muzzleBlastPool.bulletHoleDecals();
		List<CustomBillboard> customBillboards = muzzleBlastPool.customBillboards();
		List<ActiveSmokeCloud> smokeClouds = worldState.smokeClouds();
		List<ActiveWeaponBullet> weaponBullets = worldState.activeWeaponBullets();
		Collection<BlockDecalEntry> decals = worldState.decals();
		boolean hasFiberFilaments = !worldState.fiberFilaments().isEmpty();
		boolean hasRagdollNpcs = !ragdollNpcManager.isEmpty();
		boolean hasAdditiveBlast = muzzleBlastPool.hasAdditiveEffects();
		boolean hasTacticalBeams = hasActiveTacticalBeams(worldState);

		if (casings.isEmpty()
			&& !hasPlayerRagdolls
			&& dirtClods.isEmpty()
			&& trackMarks.isEmpty()
			&& bloodDecals.isEmpty()
			&& bulletHoles.isEmpty()
			&& customBillboards.isEmpty()
			&& smokeClouds.isEmpty()
			&& weaponBullets.isEmpty()
			&& decals.isEmpty()
			&& !hasFiberFilaments
			&& !hasRagdollNpcs
			&& !hasAdditiveBlast
			&& !hasTacticalBeams) {
			return;
		}
		atlas.ensureUploaded();

		Map<OrdnanceAssets, List<ShellCasing>> byModel = null;
		List<ShellCasing> missing = null;
		if (!casings.isEmpty()) {
			OrdnanceAssetRegistry ordnanceRegistry = OrdnanceAssetRegistry.shared();
			for (ShellCasing c : casings) {
				OrdnanceAssets ord = ordnanceRegistry.get(c.casingModelId()).orElse(null);
				if (ord != null) {
					if (byModel == null) {
						byModel = new LinkedHashMap<>();
					}
					byModel.computeIfAbsent(ord, k -> new ArrayList<>()).add(c);
				} else {
					if (missing == null) {
						missing = new ArrayList<>();
					}
					missing.add(c);
				}
			}
		}
		Map<OrdnanceAssets, List<ShellCasing>> modeledCasings = byModel != null ? byModel : Map.of();
		List<ShellCasing> fallbackCasings = missing != null ? missing : List.of();

		for (Map.Entry<OrdnanceAssets, List<ShellCasing>> entry : modeledCasings.entrySet()) {
			OrdnanceAssets ord = entry.getKey();
			List<ShellCasing> group = entry.getValue();
			Identifier textureId = flirActive ? atlas.solidWhiteTextureId() : ord.textureId();
			collector.submitCustomGeometry(
				poseStack,
				RenderTypes.entityCutoutCull(textureId),
				(pose, vc) -> {
					Matrix4f basePose = pose.pose();
					Matrix3f baseNormal = pose.normal();
					Matrix4f worldMat = new Matrix4f();
					Matrix3f normMat = new Matrix3f();
					Quaternionf rot = new Quaternionf();
					Vector3f pos = new Vector3f();
					Vector3f norm = new Vector3f();
					for (ShellCasing c : group) {
						double wx = InterpolationMath.lerp(c.prevX(), c.x(), partialTick);
						double wy = InterpolationMath.lerp(c.prevY(), c.y(), partialTick);
						double wz = InterpolationMath.lerp(c.prevZ(), c.z(), partialTick);
						c.prevRotation().slerp(c.rotation(), partialTick, rot);
						float hot01 = Math.clamp(1.0f - c.ageSeconds() / 1.5f, 0.0f, 1.0f);
						int tint;
						int light;
						if (flirActive) {
							tint = flirHotColor(c.ageSeconds(), 8.0f, 0xFFF2F2F2, 0xFFA2A2A2);
							light = LightCoordsUtil.FULL_BRIGHT;
						} else {
							int worldLight = sampleLight(level, wx, wy, wz);
							light = hot01 > 0.01f
								? LightCoordsUtil.lightCoordsWithEmission(worldLight, Math.round(hot01 * 11.0f))
								: worldLight;
							tint = hot01 > 0.01f
								? (0xFF000000 | lerpRgb(0xFFFFFF, 0xFFE0B4, hot01 * 0.45f))
								: 0xFFFFFFFF;
						}
						worldMat.set(basePose)
							.translate((float) (wx - cam.x), (float) (wy - cam.y), (float) (wz - cam.z))
							.rotate(rot)
							.scale(c.renderScale());
						normMat.set(baseNormal).rotate(rot);
						Sector0WorldRenderer.emitQuads(vc, ord.flatQuadsMeters(), worldMat, normMat, light, tint, pos, norm);
					}
				}
			);
		}

		if (!fallbackCasings.isEmpty() || hasPlayerRagdolls || !dirtClods.isEmpty() || hasRagdollNpcs) {
			List<RenderBox> npcBoxes = (hasRagdollNpcs || hasPlayerRagdolls)
				? new ArrayList<>(ragdollNpcManager.activeCount() * 12 + 16)
				: List.of();
			List<NpcSkinLimb> npcSkinLimbs = hasRagdollNpcs
				? new ArrayList<>(ragdollNpcManager.activeCount() * 6 + 6)
				: List.of();
			List<RagdollNpcManager.NpcGearAttachment> npcGearAttachments = hasRagdollNpcs
				? new ArrayList<>(ragdollNpcManager.activeCount() * 2 + 4)
				: List.of();
			List<NpcWeaponAttachment> npcWeaponAttachments = hasRagdollNpcs
				? new ArrayList<>(ragdollNpcManager.activeCount() + 2)
				: List.of();
			List<RagdollNpcManager.LivingArticulatedNpc> livingArticulatedNpcs = hasRagdollNpcs
				? new ArrayList<>(ragdollNpcManager.activeCount() + 2)
				: List.of();
			if (hasRagdollNpcs) {
				boolean strategicActive = ArtilleryStrategicCamera.shared().isActive();
				java.util.function.IntPredicate npcVis = strategicActive
					? npcId -> ArtilleryStrategicCamera.isNpcVisibleInStrategicView(npcId, true, worldState)
					: null;
				// Living standing NPCs render 1-to-1 through the exact articulated player pipeline (11-bone body + 2-bone IK rifle + gear + shadow).
				ragdollNpcManager.collectLivingArticulatedNpcs(partialTick, livingArticulatedNpcs, npcVis);
				for (RagdollNpcManager.LivingArticulatedNpc artNpc : livingArticulatedNpcs) {
					int npcLight = flirActive ? LightCoordsUtil.FULL_BRIGHT : sampleLight(level, artNpc.x(), artNpc.y() + 1.0, artNpc.z());
					com.sector0.client.render.ArticulatedPlayerRenderer.submitLivingArticulatedNpc(
						poseStack, collector, cam, artNpc, npcLight, flirActive, atlas.solidWhiteTextureId()
					);
				}
				// Downed, leaning, getting-up, and ragdolled/dismembered corpses continue through the 6-limb physics renderer.
				ragdollNpcManager.collectNpcSkinLimbs(partialTick, npcSkinLimbs, npcVis, true);
				ragdollNpcManager.collectRenderBoxes(partialTick, npcBoxes, npcVis, true, true);
				ragdollNpcManager.collectNpcGearAttachments(partialTick, npcGearAttachments, npcVis, true);
				ragdollNpcManager.collectNpcWeaponAttachments(partialTick, npcWeaponAttachments, npcVis, true);
			}
			if (hasPlayerRagdolls) {
				ragdollSolver.collectRenderBoxes(partialTick, npcBoxes);
			}
			if (Sector0ShadowRenderer.isCollecting() && (!npcBoxes.isEmpty() || !npcSkinLimbs.isEmpty())) {
				Sector0ShadowCollector shadowCol = Sector0ShadowRenderer.collector();
				float maxR = Sector0ShadowRenderer.collectRangeM() + 6.0f;
				double maxRSq = (double) maxR * (double) maxR;
				Matrix4f ragMat = new Matrix4f();
				for (NpcSkinLimb sl : npcSkinLimbs) {
					double rdx = sl.x() - cam.x;
					double rdy = sl.y() - cam.y;
					double rdz = sl.z() - cam.z;
					if (rdx * rdx + rdy * rdy + rdz * rdz > maxRSq) {
						continue;
					}
					ragMat.translationRotate((float) rdx, (float) rdy, (float) rdz, sl.rotation());
					float hx = sl.sizeX() * 0.5f;
					float hy = sl.sizeY() * 0.5f;
					float hz = sl.sizeZ() * 0.5f;
					shadowCol.emitBox(ragMat, -hx, -hy, -hz, hx, hy, hz, 0);
				}
				for (RenderBox b : npcBoxes) {
					double rdx = b.x() - cam.x;
					double rdy = b.y() - cam.y;
					double rdz = b.z() - cam.z;
					if (rdx * rdx + rdy * rdy + rdz * rdz > maxRSq) {
						continue;
					}
					ragMat.translationRotate((float) rdx, (float) rdy, (float) rdz, b.rotation());
					float hx = b.sizeX() * 0.5f;
					float hy = b.sizeY() * 0.5f;
					float hz = b.sizeZ() * 0.5f;
					shadowCol.emitBox(ragMat, -hx, -hy, -hz, hx, hy, hz, 0);
				}
			}
			if (!npcSkinLimbs.isEmpty()) {
				Identifier npcSkinTex = flirActive
					? atlas.solidWhiteTextureId()
					: Identifier.fromNamespaceAndPath("sector0", "textures/entity/npc_soldier_military.png");
				collector.submitCustomGeometry(
					poseStack,
					RenderTypes.entityCutoutCull(npcSkinTex),
					(pose, vc) -> {
						Matrix4f basePose = pose.pose();
						Matrix3f baseNormal = pose.normal();
						Matrix4f worldMat = new Matrix4f();
						Matrix3f normMat = new Matrix3f();
						Quaternionf skinRot = new Quaternionf();
						for (NpcSkinLimb sl : npcSkinLimbs) {
							int light = flirActive ? LightCoordsUtil.FULL_BRIGHT : sampleLight(level, sl.x(), sl.y(), sl.z());
							int tint = flirActive
								? (sl.livingWarm()
									? 0xFFF2F2F2
									: flirHotColor(sl.deadAgeS(), 25.0f, 0xFFD6D6D6, 0xFF969696))
								: 0xFFFFFFFF;
							// Flip Y by 180 deg so Minecraft skin front (-Z) aligns with NPC forward (+Z).
							skinRot.set(sl.rotation()).rotateY((float) Math.PI);
							worldMat.set(basePose)
								.translate((float) (sl.x() - cam.x), (float) (sl.y() - cam.y), (float) (sl.z() - cam.z))
								.rotate(skinRot);
							normMat.set(baseNormal).rotate(skinRot);
							float hx = sl.sizeX() * 0.5f;
							float hy = sl.sizeY() * 0.5f;
							float hz = sl.sizeZ() * 0.5f;
							int u0, v0, bw, bd, bh;
							switch (sl.limb()) {
								case HEAD -> { u0 = 0; v0 = 0; bw = 8; bd = 8; bh = 8; }
								case TORSO -> { u0 = 16; v0 = 16; bw = 8; bd = 4; bh = 12; }
								case LEFT_ARM -> { u0 = 32; v0 = 48; bw = 4; bd = 4; bh = 12; }
								case RIGHT_ARM -> { u0 = 40; v0 = 16; bw = 4; bd = 4; bh = 12; }
								case LEFT_LEG -> { u0 = 16; v0 = 48; bw = 4; bd = 4; bh = 12; }
								case RIGHT_LEG -> { u0 = 0; v0 = 16; bw = 4; bd = 4; bh = 12; }
								default -> { u0 = 16; v0 = 16; bw = 8; bd = 4; bh = 12; }
							}
							FirstPersonArmRenderer.emitFullSkinBox(
								vc, worldMat, normMat,
								-hx, hx, -hy, hy, -hz, hz,
								u0, v0, bw, bd, bh,
								64.0f, 64.0f, tint, light
							);
						}
					}
				);
			}
			collector.submitCustomGeometry(
				poseStack,
				RenderTypes.entityCutoutCull(atlas.solidWhiteTextureId()),
				(pose, vc) -> {
					Matrix4f basePose = pose.pose();
					Matrix3f baseNormal = pose.normal();
					Quaternionf clodRot = new Quaternionf();
					for (ShellCasing c : fallbackCasings) {
						double wx = InterpolationMath.lerp(c.prevX(), c.x(), partialTick);
						double wy = InterpolationMath.lerp(c.prevY(), c.y(), partialTick);
						double wz = InterpolationMath.lerp(c.prevZ(), c.z(), partialTick);
						Quaternionf rot = c.prevRotation().slerp(c.rotation(), partialTick, new Quaternionf());
						int light = flirActive ? LightCoordsUtil.FULL_BRIGHT : sampleLight(level, wx, wy, wz);
						int flirOverride = flirActive
							? flirHotColor(c.ageSeconds(), 8.0f, 0xFFF2F2F2, 0xFFA2A2A2)
							: 0;
						emitShellCasing(
							vc, basePose, baseNormal,
							(float) (wx - cam.x), (float) (wy - cam.y), (float) (wz - cam.z),
							rot, c, flirOverride, light
						);
					}
					for (RenderBox b : npcBoxes) {
						int light = flirActive ? LightCoordsUtil.FULL_BRIGHT : sampleLight(level, b.x(), b.y(), b.z());
						int color = flirActive
							? (b.livingWarm()
								? 0xFFF2F2F2
								: flirHotColor(b.deadAgeS(), 25.0f, 0xFFD6D6D6, 0xFF969696))
							: b.colorArgb();
						emitOrientedBox(
							vc, basePose, baseNormal,
							(float) (b.x() - cam.x), (float) (b.y() - cam.y), (float) (b.z() - cam.z),
							b.rotation(), b.sizeX(), b.sizeY(), b.sizeZ(), color, light
						);
					}
					for (DirtClod clod : dirtClods) {
						double wx = InterpolationMath.lerp(clod.prevX(), clod.x(), partialTick);
						double wy = InterpolationMath.lerp(clod.prevY(), clod.y(), partialTick);
						double wz = InterpolationMath.lerp(clod.prevZ(), clod.z(), partialTick);
						double cdx = wx - cam.x;
						double cdy = wy - cam.y;
						double cdz = wz - cam.z;
						if (cdx * cdx + cdy * cdy + cdz * cdz > 96.0 * 96.0) {
							continue;
						}
						float rx = InterpolationMath.lerp(clod.prevRotX(), clod.rotX(), partialTick);
						float ry = InterpolationMath.lerp(clod.prevRotY(), clod.rotY(), partialTick);
						float rz = InterpolationMath.lerp(clod.prevRotZ(), clod.rotZ(), partialTick);
						clodRot.rotationXYZ(rx, ry, rz);
						int light = flirActive ? LightCoordsUtil.FULL_BRIGHT : sampleLight(level, wx, wy, wz);
						int color = flirActive ? 0xFF727272 : clod.argb();
						float s = clod.sizeM();
						emitOrientedBox(
							vc, basePose, baseNormal,
							(float) cdx, (float) cdy, (float) cdz,
							clodRot, s, s * 0.82f, s * 1.15f, color, light
						);
					}
				}
			);
			if (!npcGearAttachments.isEmpty()) {
				com.sector0.client.gear.GearWorldRenderer.submitNpcGearAttachments(
					poseStack, collector, cam, level, flirActive, npcGearAttachments
				);
			}
			if (!npcWeaponAttachments.isEmpty()) {
				WeaponWorldRenderer.submitNpcWeaponAttachments(
					poseStack, collector, cam, level, flirActive, npcWeaponAttachments
				);
			}
		}

		if (!trackMarks.isEmpty()) {
			translucentOrder.submitCustomGeometry(
				poseStack,
				translucentNoDepthWriteQuads(atlas.trackTreadTextureId()),
				(pose, vc) -> emitTrackMarks(pose, vc, trackMarks, partialTick, cam, flirActive, level)
			);
		}

		if (!bloodDecals.isEmpty()) {
			translucentOrder.submitCustomGeometry(
				poseStack,
				translucentNoDepthWriteQuads(atlas.bloodSplatTextureId()),
				(pose, vc) -> emitBloodDecals(pose, vc, bloodDecals, partialTick, cam, flirActive, level)
			);
		}

		if (!bulletHoles.isEmpty()) {
			submitBulletHoleDecals(poseStack, translucentOrder, bulletHoles, cam, flirActive, level);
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

		if (!smokeClouds.isEmpty() || !customBillboards.isEmpty()) {
			submitSmokeAndBillboards(poseStack, translucentOrder, smokeClouds, customBillboards, partialTick, cam, flirActive, level);
		}

		if (hasFiberFilaments) {
			FiberFilamentRenderer.render(poseStack, translucentOrder, atlas, worldState, cam, partialTick, flirActive, level);
		}

		if (hasAdditiveBlast) {
			List<MuzzleFlash> flashes = muzzleBlastPool.muzzleFlashes();
			List<ShockwaveRing> rings = muzzleBlastPool.shockwaveRings();
			List<SparkStreak> sparks = muzzleBlastPool.sparkStreaks();
			List<BlowoutJet> jets = muzzleBlastPool.blowoutJets();
			List<InstantTracer> instantTracers = muzzleBlastPool.instantTracers();
			List<SmallArmsVaporTrail> vaporTrails = muzzleBlastPool.smallArmsVaporTrails();
			double frameTimeSec = (Sector0WorldRenderer.frameTimeNs() % 3_600_000_000_000L) * 1e-9;
			if (!rings.isEmpty()) {
				translucentOrder.submitCustomGeometry(
					poseStack,
					additiveEmissiveNoDepthWriteQuads(atlas.vfxSpriteAtlasId()),
					(pose, vc) -> {
						Matrix4f mat = pose.pose();
						Matrix3f normMat = pose.normal();
						for (ShockwaveRing ring : rings) {
							emitPixelShockwaveRing(mat, normMat, vc, ring, partialTick, cam);
						}
					}
				);
			}
			boolean hasSmallArmsFlash = false;
			for (MuzzleFlash flash : flashes) {
				if (flash.isSmallArms()) {
					hasSmallArmsFlash = true;
					break;
				}
			}
			if (hasSmallArmsFlash) {
				var mc = net.minecraft.client.Minecraft.getInstance();
				boolean localFirstPerson = mc != null && mc.options != null && mc.options.getCameraType().isFirstPerson();
				var camObj = mc != null && mc.gameRenderer != null ? mc.gameRenderer.mainCamera() : null;
				Vector3f camRight = camObj != null ? new Vector3f(-camObj.leftVector().x(), -camObj.leftVector().y(), -camObj.leftVector().z()) : new Vector3f(1.0f, 0.0f, 0.0f);
				Vector3f camUp = camObj != null ? new Vector3f(camObj.upVector().x(), camObj.upVector().y(), camObj.upVector().z()) : new Vector3f(0.0f, 1.0f, 0.0f);
				translucentOrder.submitCustomGeometry(
					poseStack,
					RenderTypes.entityTranslucent(com.sector0.client.weapon.WeaponWorldRenderer.MUZZLE_FLASH_PIXEL_ATLAS),
					(pose, vc) -> {
						Matrix4f mat = pose.pose();
						Vector3f p = new Vector3f();
						for (MuzzleFlash flash : flashes) {
							if (!flash.isSmallArms()) {
								continue;
							}
							double dx = flash.x() - cam.x;
							double dy = flash.y() - cam.y;
							double dz = flash.z() - cam.z;
							// 1P renders its own zero-latency view-space pixel flash right on dynamicMuzzleLocalM; avoid double flash (except in UAV camera)!
							if (localFirstPerson && !com.sector0.client.uav.UavCameraState.shared().isActive() && (dx * dx + dy * dy + dz * dz) < 1.35 * 1.35) {
								continue;
							}
							emitSmallArmsPixelFlashBillboard(mat, vc, p, flash, partialTick, cam, camRight, camUp);
						}
					}
				);
			}
			translucentOrder.submitCustomGeometry(
				poseStack,
				Sector0WorldRenderer.additiveNoDepthQuads(),
				(pose, vc) -> {
					Matrix4f mat = pose.pose();
					for (MuzzleFlash flash : flashes) {
						if (!flash.isSmallArms()) {
							emitMuzzleFlash(mat, vc, flash, partialTick, cam);
						}
					}
					Vector3f sparkDir = new Vector3f();
					Vector3f sparkRefUp = new Vector3f();
					Vector3f sparkRight = new Vector3f();
					Vector3f sparkUp = new Vector3f();
					for (SparkStreak spark : sparks) {
						emitSparkStreak(mat, vc, spark, partialTick, cam, sparkDir, sparkRefUp, sparkRight, sparkUp);
					}
					for (BlowoutJet jet : jets) {
						emitBlowoutJet(mat, vc, jet, frameTimeSec, cam);
					}
					for (InstantTracer tracer : instantTracers) {
						emitInstantTracer(mat, vc, tracer, partialTick, cam);
					}
					for (SmallArmsVaporTrail trail : vaporTrails) {
						emitSmallArmsVaporTrail(mat, vc, trail, partialTick, cam);
					}
				}
			);
		}

		if (!weaponBullets.isEmpty()) {
			translucentOrder.submitCustomGeometry(
				poseStack,
				Sector0WorldRenderer.additiveNoDepthQuads(),
				(pose, vc) -> {
					Matrix4f mat = pose.pose();
					for (ActiveWeaponBullet b : weaponBullets) {
						emitSmallArmsBulletVisual(mat, vc, b, partialTick, cam);
					}
				}
			);
		}

		if (hasTacticalBeams && level != null) {
			submitTacticalLasersAndFlashlights(
				poseStack, translucentOrder, worldState, smokeClouds, cam, flirActive, nvgActive, camNightFactor, level
			);
		}
	}

	/**
	 * Builds an 8-sided multi-part cylindrical 3D shell casing mesh centered around local origin along Z
	 * ({@code -lengthM/2} rear primer base to {@code +lengthM/2} front open mouth) with outward CCW winding.
	 */
	public static List<CasingQuad> buildCasingMesh(float caliberMm, float widthM, float lengthM) {
		float r = Math.max(widthM * 0.5f, 0.005f);
		float len = Math.max(lengthM, 0.01f);
		float z0 = -len * 0.5f;
		float zEnd = len * 0.5f;
		List<CasingQuad> quads = new ArrayList<>(64);

		if (caliberMm >= 40.0f) {
			// 120mm aft combustible-case spent steel/brass stub (M829A4 / M830A1).
			float zRimEnd = z0 + len * 0.18f;
			float zLipStart = z0 + len * 0.86f;
			addAnnulus(quads, z0, r * 0.44f, r * 1.12f, false, 0xFFC8A658);
			addAnnulus(quads, z0 - 0.0015f, r * 0.20f, r * 0.44f, false, 0xFF3E3428);
			addOctDisc(quads, z0 - 0.0025f, r * 0.20f, false, 0xFF1A1614);
			addFrustum(quads, z0, zRimEnd, r * 1.12f, r * 1.12f, 0xFFC8A658);
			addAnnulus(quads, zRimEnd, r * 0.98f, r * 1.12f, true, 0xFF9F8448);
			addFrustum(quads, zRimEnd, zLipStart, r * 1.00f, r * 0.96f, 0xFFB89E66);
			addFrustum(quads, zLipStart, zEnd, r * 0.96f, r * 0.88f, 0xFF5A4E44);
			addAnnulus(quads, zEnd, r * 0.72f, r * 0.88f, true, 0xFF4D423A);
			addOctDisc(quads, zEnd - 0.002f, r * 0.72f, true, 0xFF181412);
		} else {
			// Small-caliber bottleneck brass cartridge (7.62mm / 12.7mm).
			float zRimEnd = z0 + len * 0.10f;
			float zShoulderStart = z0 + len * 0.68f;
			float zNeckStart = z0 + len * 0.82f;
			addAnnulus(quads, z0, r * 0.44f, r * 1.06f, false, 0xFFD4AD48);
			addOctDisc(quads, z0 - 0.001f, r * 0.44f, false, 0xFFB5865E);
			addFrustum(quads, z0, zRimEnd, r * 1.06f, r * 1.06f, 0xFFD4AD48);
			addFrustum(quads, zRimEnd, zShoulderStart, r * 1.00f, r * 0.92f, 0xFFDDB652);
			addFrustum(quads, zShoulderStart, zNeckStart, r * 0.92f, r * 0.60f, 0xFFC49844);
			addFrustum(quads, zNeckStart, zEnd, r * 0.60f, r * 0.58f, 0xFFB88D3E);
			addAnnulus(quads, zEnd, r * 0.44f, r * 0.58f, true, 0xFF9C7634);
			addOctDisc(quads, zEnd - 0.001f, r * 0.44f, true, 0xFF161311);
		}
		return List.copyOf(quads);
	}

	private static void emitShellCasing(
		VertexConsumer vc,
		Matrix4f basePose,
		Matrix3f baseNormal,
		float cx, float cy, float cz,
		Quaternionf rot,
		ShellCasing casing,
		int flirOverrideArgb,
		int light
	) {
		List<CasingQuad> mesh = selectCasingMesh(casing);
		Matrix4f worldMat = new Matrix4f(basePose).translate(cx, cy, cz).rotate(rot);
		Matrix3f normMat = new Matrix3f(baseNormal).rotate(rot);
		Vector3f pos = new Vector3f();
		Vector3f norm = new Vector3f();

		for (CasingQuad q : mesh) {
			int color = flirOverrideArgb != 0 ? flirOverrideArgb : q.argb();
			normMat.transform(norm.set(q.nx(), q.ny(), q.nz())).normalize();

			worldMat.transformPosition(pos.set(q.x0(), q.y0(), q.z0()));
			vc.addVertex(pos.x, pos.y, pos.z, color, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, light, norm.x, norm.y, norm.z);
			worldMat.transformPosition(pos.set(q.x1(), q.y1(), q.z1()));
			vc.addVertex(pos.x, pos.y, pos.z, color, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, light, norm.x, norm.y, norm.z);
			worldMat.transformPosition(pos.set(q.x2(), q.y2(), q.z2()));
			vc.addVertex(pos.x, pos.y, pos.z, color, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, light, norm.x, norm.y, norm.z);
			worldMat.transformPosition(pos.set(q.x3(), q.y3(), q.z3()));
			vc.addVertex(pos.x, pos.y, pos.z, color, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, light, norm.x, norm.y, norm.z);
		}
	}

	private static List<CasingQuad> selectCasingMesh(ShellCasing c) {
		if (ShellCasingPool.CASING_545_STEEL.equals(c.casingModelId())) {
			return RIFLE_545_STEEL_MESH;
		}
		if (ShellCasingPool.CASING_556_BRASS.equals(c.casingModelId())) {
			return RIFLE_556_BRASS_MESH;
		}
		if (c.caliberMm() >= 40.0f
			&& Math.abs(c.widthM() - ShellCasingPool.LARGE_STUB_WIDTH_M) < 1e-4f
			&& Math.abs(c.lengthM() - ShellCasingPool.LARGE_STUB_LENGTH_M) < 1e-4f) {
			return DEFAULT_LARGE_STUB_MESH;
		}
		if (c.caliberMm() < 40.0f
			&& Math.abs(c.widthM() - ShellCasingPool.SMALL_CARTRIDGE_WIDTH_M) < 1e-4f
			&& Math.abs(c.lengthM() - ShellCasingPool.SMALL_CARTRIDGE_LENGTH_M) < 1e-4f) {
			return DEFAULT_SMALL_CARTRIDGE_MESH;
		}
		return buildCasingMesh(c.caliberMm(), c.widthM(), c.lengthM());
	}

	private static List<CasingQuad> buildRifleCasingMesh(
		float widthM,
		float lengthM,
		int bodyArgb,
		int neckArgb,
		int primerArgb
	) {
		float r = Math.max(widthM * 0.5f, 0.005f);
		float len = Math.max(lengthM, 0.01f);
		float z0 = -len * 0.5f;
		float zEnd = len * 0.5f;
		float zRimEnd = z0 + len * 0.12f;
		float zShoulder = z0 + len * 0.68f;
		float zNeck = z0 + len * 0.82f;
		List<CasingQuad> quads = new ArrayList<>(64);
		addAnnulus(quads, z0, r * 0.44f, r * 1.06f, false, neckArgb);
		addOctDisc(quads, z0 - 0.0005f, r * 0.44f, false, primerArgb);
		addFrustum(quads, z0, zRimEnd, r * 1.06f, r * 1.06f, neckArgb);
		addFrustum(quads, zRimEnd, zShoulder, r * 1.00f, r * 0.90f, bodyArgb);
		addFrustum(quads, zShoulder, zNeck, r * 0.90f, r * 0.58f, neckArgb);
		addFrustum(quads, zNeck, zEnd, r * 0.58f, r * 0.56f, neckArgb);
		addOctDisc(quads, zEnd - 0.0005f, r * 0.45f, true, 0xFF151210);
		return List.copyOf(quads);
	}

	private static void addFrustum(
		List<CasingQuad> out,
		float zA, float zB,
		float rA, float rB,
		int baseArgb
	) {
		Vector3f e1 = new Vector3f();
		Vector3f e2 = new Vector3f();
		Vector3f n = new Vector3f();
		for (int i = 0; i < CASING_SIDES; i++) {
			int next = (i + 1) & (CASING_SIDES - 1);
			float x0 = rA * OCT_COS[i];
			float y0 = rA * OCT_SIN[i];
			float x1 = rA * OCT_COS[next];
			float y1 = rA * OCT_SIN[next];
			float x2 = rB * OCT_COS[next];
			float y2 = rB * OCT_SIN[next];
			float x3 = rB * OCT_COS[i];
			float y3 = rB * OCT_SIN[i];

			e1.set(x1 - x0, y1 - y0, 0.0f);
			e2.set(x3 - x0, y3 - y0, zB - zA);
			e1.cross(e2, n);
			if (n.lengthSquared() > 1e-10f) {
				n.normalize();
			} else {
				n.set(OCT_COS[i], OCT_SIN[i], 0.0f);
			}
			int shaded = shadeRgb(baseArgb, FACET_SHADE[i]);
			out.add(new CasingQuad(
				x0, y0, zA, x1, y1, zA, x2, y2, zB, x3, y3, zB,
				n.x, n.y, n.z, shaded
			));
		}
	}

	private static void addAnnulus(
		List<CasingQuad> out,
		float z,
		float rInner,
		float rOuter,
		boolean facePosZ,
		int argb
	) {
		float nz = facePosZ ? 1.0f : -1.0f;
		for (int i = 0; i < CASING_SIDES; i++) {
			int next = (i + 1) & (CASING_SIDES - 1);
			int a = facePosZ ? i : next;
			int b = facePosZ ? next : i;
			out.add(new CasingQuad(
				rInner * OCT_COS[a], rInner * OCT_SIN[a], z,
				rOuter * OCT_COS[a], rOuter * OCT_SIN[a], z,
				rOuter * OCT_COS[b], rOuter * OCT_SIN[b], z,
				rInner * OCT_COS[b], rInner * OCT_SIN[b], z,
				0.0f, 0.0f, nz, argb
			));
		}
	}

	private static void addOctDisc(
		List<CasingQuad> out,
		float z,
		float radius,
		boolean facePosZ,
		int argb
	) {
		float nz = facePosZ ? 1.0f : -1.0f;
		for (int k = 0; k < CASING_SIDES; k += 2) {
			int k1 = (k + 1) & (CASING_SIDES - 1);
			int k2 = (k + 2) & (CASING_SIDES - 1);
			if (facePosZ) {
				out.add(new CasingQuad(
					0.0f, 0.0f, z,
					radius * OCT_COS[k], radius * OCT_SIN[k], z,
					radius * OCT_COS[k1], radius * OCT_SIN[k1], z,
					radius * OCT_COS[k2], radius * OCT_SIN[k2], z,
					0.0f, 0.0f, nz, argb
				));
			} else {
				out.add(new CasingQuad(
					0.0f, 0.0f, z,
					radius * OCT_COS[k2], radius * OCT_SIN[k2], z,
					radius * OCT_COS[k1], radius * OCT_SIN[k1], z,
					radius * OCT_COS[k], radius * OCT_SIN[k], z,
					0.0f, 0.0f, nz, argb
				));
			}
		}
	}

	private static int shadeRgb(int argb, float factor) {
		int a = argb & 0xFF000000;
		int r = Math.clamp(Math.round(((argb >>> 16) & 0xFF) * factor), 0, 255);
		int g = Math.clamp(Math.round(((argb >>> 8) & 0xFF) * factor), 0, 255);
		int b = Math.clamp(Math.round((argb & 0xFF) * factor), 0, 255);
		return a | (r << 16) | (g << 8) | b;
	}

	private void submitSmokeAndBillboards(
		PoseStack poseStack,
		OrderedSubmitNodeCollector translucentOrder,
		List<ActiveSmokeCloud> clouds,
		List<CustomBillboard> customBillboards,
		float partialTick,
		Vec3 cam,
		boolean flirActive,
		ClientLevel level
	) {
		boolean hasTranslucent = !clouds.isEmpty();
		boolean hasAdditive = false;
		for (CustomBillboard b : customBillboards) {
			if (b.additive()) {
				hasAdditive = true;
			} else {
				hasTranslucent = true;
			}
			if (hasTranslucent && hasAdditive) {
				break;
			}
		}
		if (hasTranslucent) {
			translucentOrder.submitCustomGeometry(
				poseStack,
				translucentNoDepthWriteQuads(atlas.vfxSpriteAtlasId()),
				(pose, vc) -> emitSmokeBillboards(pose, vc, clouds, customBillboards, partialTick, cam, flirActive, level)
			);
		}
		if (hasAdditive) {
			translucentOrder.submitCustomGeometry(
				poseStack,
				additiveEmissiveNoDepthWriteQuads(atlas.vfxSpriteAtlasId()),
				(pose, vc) -> emitAdditiveBillboards(pose, vc, customBillboards, partialTick, cam, flirActive)
			);
		}
	}

	static RenderPipeline additiveEmissiveNoDepthWritePipeline(OitStage oitStage) {
		if (oitStage == null) {
			RenderPipeline cached = additiveEmissiveClassicPipeline;
			if (cached != null) {
				return cached;
			}
			RenderPipeline created = RenderPipelines.entity(
				new RenderPipelines.EntityParameters(ADDITIVE_EMISSIVE_NO_DEPTH_WRITE, null)
			);
			additiveEmissiveClassicPipeline = created;
			return created;
		}
		synchronized (ADDITIVE_EMISSIVE_OIT_PIPELINES) {
			return ADDITIVE_EMISSIVE_OIT_PIPELINES.computeIfAbsent(
				oitStage,
				stage -> RenderPipelines.entity(new RenderPipelines.EntityParameters(ADDITIVE_EMISSIVE_NO_DEPTH_WRITE, stage))
			);
		}
	}

	public static RenderType additiveEmissiveNoDepthWriteQuads(Identifier textureId) {
		return ADDITIVE_EMISSIVE_NO_DEPTH_WRITE_TYPES.computeIfAbsent(
			Objects.requireNonNull(textureId, "textureId"),
			id -> RenderType.create(
				"sector0_additive_emissive_no_depth_write",
				RenderSetup.builder(Sector0VfxRenderer::additiveEmissiveNoDepthWritePipeline)
					.withTexture("Sampler0", id)
					.useLightmap()
					.useOverlay()
					.sortOnUpload()
					.createRenderSetup()
			)
		);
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

	public static RenderType translucentNoDepthWriteQuads(Identifier textureId) {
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

	private static void emitTrackMarks(
		PoseStack.Pose pose,
		VertexConsumer vc,
		List<TrackMark> marks,
		float partialTick,
		Vec3 cam,
		boolean flirActive,
		ClientLevel level
	) {
		Matrix4f mat = pose.pose();
		Matrix3f normMat = pose.normal();
		Vector3f norm = new Vector3f();
		Vector3f vpos = new Vector3f();
		BlockPos.MutableBlockPos supportPos = new BlockPos.MutableBlockPos();
		normMat.transform(norm.set(0.0f, 1.0f, 0.0f)).normalize();

		for (TrackMark tm : marks) {
			float alpha = tm.currentAlpha(partialTick);
			if (alpha <= 0.01f) {
				continue;
			}
			float hw = tm.widthM() * 0.5f;
			float hl = tm.lengthM() * 0.5f;
			if (level != null && !hasFullTopFootprint(level, supportPos, tm.x(), tm.y(), tm.z(), tm.yawRad(), hw, hl)) {
				continue;
			}
			float cx = (float) (tm.x() - cam.x);
			float cy = (float) (tm.y() - cam.y);
			float cz = (float) (tm.z() - cam.z);

			float fx = (float) Math.sin(tm.yawRad());
			float fz = (float) Math.cos(tm.yawRad());
			float rx = -fz;
			float rz = fx;

			int rgb = flirActive
				? (flirHotColor(tm.ageS(), tm.lifetimeS() * 0.45f, 0xFFA2A2A2, 0xFF727272) & 0x00FFFFFF)
				: tm.tintRgb();
			int color = withAlpha(rgb, alpha);
			int light = flirActive ? LightCoordsUtil.FULL_BRIGHT : sampleLight(level, tm.x(), tm.y() + 0.1, tm.z());

			// Strict CCW winding when viewed from +Y so upward normal faces sky at every diagonal angle.
			emitBillboardVertex(vc, mat, cx - rx * hw - fx * hl, cy, cz - rz * hw - fz * hl, color, 0.0f, 1.0f, light, norm, vpos);
			emitBillboardVertex(vc, mat, cx + rx * hw - fx * hl, cy, cz + rz * hw - fz * hl, color, 1.0f, 1.0f, light, norm, vpos);
			emitBillboardVertex(vc, mat, cx + rx * hw + fx * hl, cy, cz + rz * hw + fz * hl, color, 1.0f, 0.0f, light, norm, vpos);
			emitBillboardVertex(vc, mat, cx - rx * hw + fx * hl, cy, cz - rz * hw + fz * hl, color, 0.0f, 0.0f, light, norm, vpos);
		}
	}

	private static void emitBloodDecals(
		PoseStack.Pose pose,
		VertexConsumer vc,
		List<BloodDecal> decals,
		float partialTick,
		Vec3 cam,
		boolean flirActive,
		ClientLevel level
	) {
		Matrix4f mat = pose.pose();
		Matrix3f normMat = pose.normal();
		Vector3f norm = new Vector3f();
		Vector3f vpos = new Vector3f();
		BlockPos.MutableBlockPos supportPos = new BlockPos.MutableBlockPos();
		normMat.transform(norm.set(0.0f, 1.0f, 0.0f)).normalize();

		for (BloodDecal bd : decals) {
			float alpha = bd.currentAlpha(partialTick);
			if (alpha <= 0.01f) {
				continue;
			}
			float hx = bd.currentRadiusX(partialTick);
			float hz = bd.currentRadiusZ(partialTick);
			if (level != null && !hasFullTopFootprint(level, supportPos, bd.x(), bd.y(), bd.z(), bd.yawRad(), hx, hz)) {
				continue;
			}
			float cx = (float) (bd.x() - cam.x);
			float cy = (float) (bd.y() - cam.y);
			float cz = (float) (bd.z() - cam.z);

			float fx = (float) Math.sin(bd.yawRad());
			float fz = (float) Math.cos(bd.yawRad());
			float rx = -fz;
			float rz = fx;

			int rgb = flirActive
				? (flirHotColor(bd.ageS(), 30.0f, 0xFFDCDCDC, 0xFF989898) & 0x00FFFFFF)
				: bd.tintRgb();
			int color = withAlpha(rgb, alpha);
			int light = flirActive ? LightCoordsUtil.FULL_BRIGHT : sampleLight(level, bd.x(), bd.y() + 0.1, bd.z());

			emitBillboardVertex(vc, mat, cx - rx * hx - fx * hz, cy, cz - rz * hx - fz * hz, color, 0.0f, 1.0f, light, norm, vpos);
			emitBillboardVertex(vc, mat, cx + rx * hx - fx * hz, cy, cz + rz * hx - fz * hz, color, 1.0f, 1.0f, light, norm, vpos);
			emitBillboardVertex(vc, mat, cx + rx * hx + fx * hz, cy, cz + rz * hx + fz * hz, color, 1.0f, 0.0f, light, norm, vpos);
			emitBillboardVertex(vc, mat, cx - rx * hx + fx * hz, cy, cz - rz * hx + fz * hz, color, 0.0f, 0.0f, light, norm, vpos);
		}
	}

	private static boolean hasFullTopFootprint(
		ClientLevel level,
		BlockPos.MutableBlockPos pos,
		double x,
		double y,
		double z,
		float yawRad,
		float halfX,
		float halfZ
	) {
		int by = (int) Math.floor(y - 0.10);
		int cbx = (int) Math.floor(x);
		int cbz = (int) Math.floor(z);
		if (!isFullTopSupport(level, pos.set(cbx, by, cbz))) {
			return false;
		}
		pos.set(cbx, by + 1, cbz);
		BlockState above = level.getBlockState(pos);
		if (above.isSolidRender() || above.isCollisionShapeFullBlock(level, pos)) {
			return false;
		}
		float hx = Math.max(0.0f, halfX) * 0.94f;
		float hz = Math.max(0.0f, halfZ) * 0.94f;
		if (hx < 1e-3f && hz < 1e-3f) {
			return true;
		}
		double fx = Math.sin(yawRad);
		double fz = Math.cos(yawRad);
		double rx = -fz;
		double rz = fx;
		return isFullTopSupport(level, pos.set((int) Math.floor(x - rx * hx - fx * hz), by, (int) Math.floor(z - rz * hx - fz * hz)))
			&& isFullTopSupport(level, pos.set((int) Math.floor(x + rx * hx - fx * hz), by, (int) Math.floor(z + rz * hx - fz * hz)))
			&& isFullTopSupport(level, pos.set((int) Math.floor(x + rx * hx + fx * hz), by, (int) Math.floor(z + rz * hx + fz * hz)))
			&& isFullTopSupport(level, pos.set((int) Math.floor(x - rx * hx + fx * hz), by, (int) Math.floor(z - rz * hx + fz * hz)));
	}

	private static boolean isFullTopSupport(ClientLevel level, BlockPos pos) {
		BlockState state = level.getBlockState(pos);
		return Block.isFaceFull(state.getShape(level, pos), Direction.UP);
	}

	private static void emitSmokeBillboards(
		PoseStack.Pose pose,
		VertexConsumer vc,
		List<ActiveSmokeCloud> clouds,
		List<CustomBillboard> customBillboards,
		float partialTick,
		Vec3 cam,
		boolean flirActive,
		ClientLevel level
	) {
		List<SmokeBillboard> sprites = new ArrayList<>(
			clouds.size() * SMOKE_BILLBOARD_OFFSETS.length + customBillboards.size()
		);
		for (ActiveSmokeCloud cloud : clouds) {
			boolean thermalBlocking = flirActive && cloud.blocksThermal();
			float duration = Math.max(cloud.durationS(), 0.1f);
			float age = cloud.ageSeconds();
			float growth = Math.clamp(0.32f + age * 0.92f, 0.32f, 1.05f);
			float fade = Math.clamp(cloud.remainingS() / (duration * 0.25f), 0.0f, 1.0f);
			float radius = Math.max(cloud.radiusM(), 0.5f) * growth;

			double[] center = cloud.center();
			int light = flirActive ? LightCoordsUtil.FULL_BRIGHT : sampleLight(level, center[0], center[1], center[2]);
			int baseAlpha;
			if (thermalBlocking) {
				baseAlpha = Math.clamp(Math.round(fade * 242.0f), 16, 242);
			} else if (flirActive) {
				// Non-thermal ESS smoke is nearly transparent through FLIR thermal imagers!
				baseAlpha = Math.clamp(Math.round(fade * 24.0f), 4, 24);
			} else {
				baseAlpha = Math.clamp(Math.round(fade * (cloud.blocksThermal() ? 212.0f : 228.0f)), 14, 228);
			}

			float cloudSeedYaw = ((cloud.cloudId() * 37) & 31) * 0.196f;
			float cosY = (float) Math.cos(cloudSeedYaw);
			float sinY = (float) Math.sin(cloudSeedYaw);

			for (int i = 0; i < SMOKE_BILLBOARD_OFFSETS.length; i++) {
				float[] lobe = SMOKE_BILLBOARD_OFFSETS[i];
				float ox = (lobe[0] * cosY - lobe[2] * sinY) * radius;
				float oy = lobe[1] * radius;
				float oz = (lobe[0] * sinY + lobe[2] * cosY) * radius;
				float lx = (float) (center[0] - cam.x) + ox;
				float ly = (float) (center[1] - cam.y) + oy;
				float lz = (float) (center[2] - cam.z) + oz;
				float halfSize = radius * lobe[3] * 0.80f;
				float swirl = cloudSeedYaw + i * 0.95f + age * lobe[4];
				double distSq = (double) lx * lx + (double) ly * ly + (double) lz * lz;

				int rgb;
				int puffAlpha = baseAlpha;
				if (thermalBlocking) {
					int lum = Math.clamp(Math.round(0xCE + (0xF0 - 0xCE) * lobe[5]), 0xCC, 0xF2);
					rgb = (lum << 16) | (lum << 8) | Math.min(255, lum + 2);
					if (i >= 8) {
						puffAlpha = Math.clamp(Math.round(baseAlpha * 0.82f), 12, 242);
					}
				} else if (flirActive) {
					rgb = 0x585C60;
				} else if (!cloud.blocksThermal()) {
					// Dense bright white-cream ESS diesel vapor trail in daylight/NVG.
					rgb = shadeRgb(0xFFECEEE8, 0.94f + 0.06f * lobe[5]) & 0x00FFFFFF;
				} else {
					rgb = shadeRgb(0xFFD2D6DA, 0.92f + 0.08f * lobe[5]) & 0x00FFFFFF;
				}
				int color = (puffAlpha << 24) | rgb;
				sprites.add(new SmokeBillboard(
					lx, ly, lz, halfSize, swirl, DecalTextureAtlas.vfxSmokeUvBounds(), color, light, distSq
				));
			}
		}

		double maxBillboardDist = com.sector0.client.map.ArtilleryStrategicCamera.shared().isActive() ? 480.0 : 280.0;
		double maxBillboardDistSq = maxBillboardDist * maxBillboardDist;
		for (CustomBillboard b : customBillboards) {
			if (b.additive()) {
				continue;
			}
			float age = b.ageS() + partialTick * TICK_DT_S;
			float t = age / b.lifetimeS();
			if (t >= 1.0f) {
				continue;
			}
			double wx = InterpolationMath.lerp(b.prevX(), b.x(), partialTick);
			double wy = InterpolationMath.lerp(b.prevY(), b.y(), partialTick);
			double wz = InterpolationMath.lerp(b.prevZ(), b.z(), partialTick);
			float lx = (float) (wx - cam.x);
			float ly = (float) (wy - cam.y);
			float lz = (float) (wz - cam.z);
			double distSq = (double) lx * lx + (double) ly * ly + (double) lz * lz;
			if (distSq > maxBillboardDistSq) {
				continue;
			}
			float fadeIn;
			float fadeOut;
			if (b.spriteKind() == SpriteKind.SHOCK_DOME) {
				// Crisp snap-in and sharp collapse for Wilson condensation domes.
				fadeIn = smoothstep01(t / 0.04f);
				fadeOut = 1.0f - smoothstep01((t - 0.45f) / 0.55f);
			} else {
				fadeIn = smoothstep01(t / 0.10f);
				// Gradual power dissipation curve so smoke plumes and shell trails dissolve organically down to 0
				// instead of holding dense alpha and snapping off abruptly at end-of-life.
				float rem = Math.clamp((1.0f - t) / 0.85f, 0.0f, 1.0f);
				fadeOut = (float) Math.pow(rem, 1.85);
			}
			float alpha = b.maxAlpha() * fadeIn * fadeOut;
			if (alpha <= 0.01f) {
				continue;
			}
			float ease = 1.0f - (1.0f - t) * (1.0f - t);
			float halfSize = b.startRadiusM() + (b.endRadiusM() - b.startRadiusM()) * ease;
			float swirl = InterpolationMath.lerp(b.prevSpinRad(), b.spinRad(), partialTick);
			int rgb;
			if (flirActive) {
				rgb = b.hotThermal()
					? (flirHotColor(age, b.lifetimeS(), 0xFFEAEAEA, 0xFFA2A2A2) & 0x00FFFFFF)
					: 0x949494;
			} else {
				rgb = lerpRgb(b.startRgb(), b.endRgb(), t);
			}
			int light;
			if (flirActive) {
				light = LightCoordsUtil.FULL_BRIGHT;
			} else {
				int worldLight = sampleLight(level, wx, wy, wz);
				light = b.spriteKind() == SpriteKind.SHOCK_DOME
					? LightCoordsUtil.lightCoordsWithEmission(worldLight, 9)
					: worldLight;
			}
			sprites.add(new SmokeBillboard(
				lx, ly, lz, halfSize, swirl, uvForSpriteKind(b.spriteKind()), withAlpha(rgb, alpha), light, distSq
			));
		}

		// Sort back-to-front so overlapping billowing clouds, exhaust, wreck plumes, and track dust layer cleanly.
		sprites.sort(Comparator.comparingDouble(SmokeBillboard::distSq).reversed());
		emitSortedCameraBillboards(pose, vc, sprites);
	}

	private static void emitAdditiveBillboards(
		PoseStack.Pose pose,
		VertexConsumer vc,
		List<CustomBillboard> customBillboards,
		float partialTick,
		Vec3 cam,
		boolean flirActive
	) {
		double maxBillboardDist = com.sector0.client.map.ArtilleryStrategicCamera.shared().isActive() ? 480.0 : 280.0;
		double maxBillboardDistSq = maxBillboardDist * maxBillboardDist;
		List<SmokeBillboard> sprites = new ArrayList<>(32);
		for (CustomBillboard b : customBillboards) {
			if (!b.additive()) {
				continue;
			}
			float age = b.ageS() + partialTick * TICK_DT_S;
			float t = age / b.lifetimeS();
			if (t >= 1.0f) {
				continue;
			}
			double wx = InterpolationMath.lerp(b.prevX(), b.x(), partialTick);
			double wy = InterpolationMath.lerp(b.prevY(), b.y(), partialTick);
			double wz = InterpolationMath.lerp(b.prevZ(), b.z(), partialTick);
			float lx = (float) (wx - cam.x);
			float ly = (float) (wy - cam.y);
			float lz = (float) (wz - cam.z);
			double distSq = (double) lx * lx + (double) ly * ly + (double) lz * lz;
			if (distSq > maxBillboardDistSq) {
				continue;
			}
			float fadeIn = smoothstep01(t / 0.14f);
			float fadeOut = 1.0f - smoothstep01((t - 0.25f) / 0.75f);
			float alpha = b.maxAlpha() * fadeIn * fadeOut;
			if (alpha <= 0.01f) {
				continue;
			}
			float ease = 1.0f - (1.0f - t) * (1.0f - t);
			float halfSize = b.startRadiusM() + (b.endRadiusM() - b.startRadiusM()) * ease;
			float swirl = InterpolationMath.lerp(b.prevSpinRad(), b.spinRad(), partialTick);
			int rgb = flirActive ? 0xFFFFFF : lerpRgb(b.startRgb(), b.endRgb(), t);
			sprites.add(new SmokeBillboard(
				lx, ly, lz, halfSize, swirl, uvForSpriteKind(b.spriteKind()),
				withAlpha(rgb, alpha), LightCoordsUtil.FULL_BRIGHT, distSq
			));
		}
		if (!sprites.isEmpty()) {
			emitSortedCameraBillboards(pose, vc, sprites);
		}
	}

	private static float[] uvForSpriteKind(SpriteKind kind) {
		return DecalTextureAtlas.vfxUvBounds(kind);
	}

	private static void emitSortedCameraBillboards(
		PoseStack.Pose pose,
		VertexConsumer vc,
		List<SmokeBillboard> sprites
	) {
		Matrix4f mat = pose.pose();
		Matrix3f normMat = pose.normal();
		Vector3f toCam = new Vector3f();
		Vector3f refUp = new Vector3f();
		Vector3f right = new Vector3f();
		Vector3f up = new Vector3f();
		Vector3f rRot = new Vector3f();
		Vector3f uRot = new Vector3f();
		Vector3f norm = new Vector3f();
		Vector3f vpos = new Vector3f();

		for (SmokeBillboard sb : sprites) {
			toCam.set(-sb.lx(), -sb.ly(), -sb.lz());
			if (toCam.lengthSquared() < 1e-6f) {
				toCam.set(0.0f, 0.0f, 1.0f);
			} else {
				toCam.normalize();
			}
			if (Math.abs(toCam.y) > 0.95f) {
				refUp.set(1.0f, 0.0f, 0.0f);
			} else {
				refUp.set(0.0f, 1.0f, 0.0f);
			}
			refUp.cross(toCam, right).normalize();
			toCam.cross(right, up).normalize();

			float cs = (float) Math.cos(sb.swirlRad()) * sb.halfSize();
			float sn = (float) Math.sin(sb.swirlRad()) * sb.halfSize();
			rRot.set(right.x * cs + up.x * sn, right.y * cs + up.y * sn, right.z * cs + up.z * sn);
			uRot.set(-right.x * sn + up.x * cs, -right.y * sn + up.y * cs, -right.z * sn + up.z * cs);

			normMat.transform(norm.set(toCam)).normalize();
			int color = sb.colorArgb();
			int light = sb.light();
			float[] uv = sb.uv();
			float u0 = uv[0], v0 = uv[1], u1 = uv[2], v1 = uv[3];

			emitBillboardVertex(vc, mat, sb.lx() - rRot.x - uRot.x, sb.ly() - rRot.y - uRot.y, sb.lz() - rRot.z - uRot.z, color, u0, v1, light, norm, vpos);
			emitBillboardVertex(vc, mat, sb.lx() + rRot.x - uRot.x, sb.ly() + rRot.y - uRot.y, sb.lz() + rRot.z - uRot.z, color, u1, v1, light, norm, vpos);
			emitBillboardVertex(vc, mat, sb.lx() + rRot.x + uRot.x, sb.ly() + rRot.y + uRot.y, sb.lz() + rRot.z + uRot.z, color, u1, v0, light, norm, vpos);
			emitBillboardVertex(vc, mat, sb.lx() - rRot.x + uRot.x, sb.ly() - rRot.y + uRot.y, sb.lz() - rRot.z + uRot.z, color, u0, v0, light, norm, vpos);
		}
	}

	private static float smoothstep01(float x) {
		float t = Math.clamp(x, 0.0f, 1.0f);
		return t * t * (3.0f - 2.0f * t);
	}

	private static int lerpRgb(int c0, int c1, float t) {
		float cl = Math.clamp(t, 0.0f, 1.0f);
		int r = Math.round(((c0 >>> 16) & 0xFF) + (((c1 >>> 16) & 0xFF) - ((c0 >>> 16) & 0xFF)) * cl);
		int g = Math.round(((c0 >>> 8) & 0xFF) + (((c1 >>> 8) & 0xFF) - ((c0 >>> 8) & 0xFF)) * cl);
		int b = Math.round((c0 & 0xFF) + ((c1 & 0xFF) - (c0 & 0xFF)) * cl);
		return (Math.clamp(r, 0, 255) << 16) | (Math.clamp(g, 0, 255) << 8) | Math.clamp(b, 0, 255);
	}

	private static void emitBillboardVertex(
		VertexConsumer vc,
		Matrix4f mat,
		float x, float y, float z,
		int argb,
		float u, float v,
		int light,
		Vector3f norm,
		Vector3f vpos
	) {
		mat.transformPosition(vpos.set(x, y, z));
		vc.addVertex(vpos.x, vpos.y, vpos.z, argb, u, v, OverlayTexture.NO_OVERLAY, light, norm.x, norm.y, norm.z);
	}

	private static void emitSmallArmsPixelFlashBillboard(
		Matrix4f mat,
		VertexConsumer vc,
		Vector3f tmp,
		MuzzleFlash f,
		float partialTick,
		Vec3 cam,
		Vector3f camRight,
		Vector3f camUp
	) {
		float age = f.ageS() + partialTick * TICK_DT_S;
		float t = age / Math.max(f.lifetimeS(), 0.01f);
		if (t >= 1.0f) {
			return;
		}
		float bloom = t < 0.22f ? (0.76f + 0.28f * (t / 0.22f)) : (1.04f + 0.34f * ((t - 0.22f) / 0.78f));
		float alpha = (1.0f - t) * (1.0f - t * 0.35f) * (f.isSuppressed() ? 0.50f : 0.92f);
		if (alpha <= 0.015f) {
			return;
		}
		float half = Math.max(0.08f, f.radiusM()) * bloom;
		float cx = (float) (f.x() + f.dirX() * 0.07f - cam.x);
		float cy = (float) (f.y() + f.dirY() * 0.07f - cam.y);
		float cz = (float) (f.z() + f.dirZ() * 0.07f - cam.z);

		int variant = Math.floorMod(Math.round(f.rollRad() * 57.3f), 4);
		float u0 = (variant & 1) * 0.5f + 0.008f;
		float u1 = u0 + 0.484f;
		float v0 = ((variant >>> 1) & 1) * 0.5f + 0.008f;
		float v1 = v0 + 0.484f;
		float cosR = (float) Math.cos(f.rollRad());
		float sinR = (float) Math.sin(f.rollRad());
		float rx = (camRight.x * cosR + camUp.x * sinR) * half;
		float ry = (camRight.y * cosR + camUp.y * sinR) * half;
		float rz = (camRight.z * cosR + camUp.z * sinR) * half;
		float ux = (-camRight.x * sinR + camUp.x * cosR) * half;
		float uy = (-camRight.y * sinR + camUp.y * cosR) * half;
		float uz = (-camRight.z * sinR + camUp.z * cosR) * half;

		int gCol = Math.clamp(Math.round(255.0f - t * 52.0f), 190, 255);
		int bCol = Math.clamp(Math.round(255.0f - t * 125.0f), 115, 255);
		int argb = (Math.clamp(Math.round(alpha * 255.0f), 0, 255) << 24) | (255 << 16) | (gCol << 8) | bCol;

		mat.transformPosition(tmp.set(cx - rx - ux, cy - ry - uy, cz - rz - uz));
		vc.addVertex(tmp.x, tmp.y, tmp.z, argb, u0, v1, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 1.0f, 0.0f);
		mat.transformPosition(tmp.set(cx + rx - ux, cy + ry - uy, cz + rz - uz));
		vc.addVertex(tmp.x, tmp.y, tmp.z, argb, u1, v1, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 1.0f, 0.0f);
		mat.transformPosition(tmp.set(cx + rx + ux, cy + ry + uy, cz + rz + uz));
		vc.addVertex(tmp.x, tmp.y, tmp.z, argb, u1, v0, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 1.0f, 0.0f);
		mat.transformPosition(tmp.set(cx - rx + ux, cy - ry + uy, cz - rz + uz));
		vc.addVertex(tmp.x, tmp.y, tmp.z, argb, u0, v0, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 1.0f, 0.0f);
	}

	private static void emitMuzzleFlash(
		Matrix4f mat,
		VertexConsumer vc,
		MuzzleFlash f,
		float partialTick,
		Vec3 cam
	) {
		float age = f.ageS() + partialTick * TICK_DT_S;
		float t = age / Math.max(f.lifetimeS(), 0.01f);
		if (t >= 1.0f) {
			return;
		}
		float intensity = Math.clamp(1.0f - t * 0.78f, 0.0f, 1.0f);
		float scale = 0.80f + 0.38f * (float) Math.sin(t * Math.PI * 0.65);

		float ox = (float) (f.x() - cam.x);
		float oy = (float) (f.y() - cam.y);
		float oz = (float) (f.z() - cam.z);

		Vector3f dir = new Vector3f(f.dirX(), f.dirY(), f.dirZ());
		Vector3f refUp = Math.abs(dir.y) > 0.95f ? new Vector3f(0.0f, 0.0f, 1.0f) : new Vector3f(0.0f, 1.0f, 0.0f);
		Vector3f right = dir.cross(refUp, new Vector3f()).normalize();
		Vector3f up = right.cross(dir, new Vector3f()).normalize();

		boolean directionalJet = f.sideFinRadiusM() <= 1e-4f;
		float len = f.lengthM() * scale;
		float rad = f.radiusM() * scale;
		float midFrac = directionalJet ? 0.34f : 0.45f;
		float baseScale = directionalJet ? 0.28f : 0.40f;
		int coreColor = withAlpha(directionalJet ? 0xFFFCE2 : 0xFFF9CE, intensity * 0.96f);
		int midColor = withAlpha(directionalJet ? 0xFF8C1C : 0xFF7A16, intensity * 0.86f);
		int tipColor = withAlpha(0xC82008, 0.0f);

		// 4 crossed double-sided longitudinal flame fins rotated by per-shot rollRad for snappy variety.
		for (int i = 0; i < 4; i++) {
			double ang = (Math.PI * i) / 4.0 + f.rollRad();
			float c = (float) Math.cos(ang);
			float s = (float) Math.sin(ang);
			float ax = (right.x * c + up.x * s) * rad;
			float ay = (right.y * c + up.y * s) * rad;
			float az = (right.z * c + up.z * s) * rad;

			float mx = ox + dir.x * (len * midFrac);
			float my = oy + dir.y * (len * midFrac);
			float mz = oz + dir.z * (len * midFrac);
			float tx = ox + dir.x * len;
			float ty = oy + dir.y * len;
			float tz = oz + dir.z * len;

			// Base-to-mid bright white-yellow -> fiery orange fin.
			emitDoubleSidedQuad(
				mat, vc,
				ox - ax * baseScale, oy - ay * baseScale, oz - az * baseScale, coreColor,
				ox + ax * baseScale, oy + ay * baseScale, oz + az * baseScale, coreColor,
				mx + ax, my + ay, mz + az, midColor,
				mx - ax, my - ay, mz - az, midColor
			);
			// Mid-to-tip tapering orange -> crimson fade.
			emitDoubleSidedQuad(
				mat, vc,
				mx - ax, my - ay, mz - az, midColor,
				mx + ax, my + ay, mz + az, midColor,
				tx + ax * 0.08f, ty + ay * 0.08f, tz + az * 0.08f, tipColor,
				tx - ax * 0.08f, ty - ay * 0.08f, tz - az * 0.08f, tipColor
			);
		}

		// Inner white-hot throat & exhaust core cone.
		float coreLen = len * (directionalJet ? 0.62f : 0.56f);
		float coreRad = rad * (directionalJet ? 0.52f : 0.44f);
		float cx = ox + dir.x * coreLen;
		float cy = oy + dir.y * coreLen;
		float cz = oz + dir.z * coreLen;
		int hotCenter = withAlpha(0xFFFFFF, intensity);
		int hotRim = withAlpha(0xFFD252, intensity * 0.38f);
		for (int i = 0; i < CASING_SIDES; i++) {
			int next = (i + 1) & (CASING_SIDES - 1);
			float r0x = (right.x * OCT_COS[i] + up.x * OCT_SIN[i]) * coreRad;
			float r0y = (right.y * OCT_COS[i] + up.y * OCT_SIN[i]) * coreRad;
			float r0z = (right.z * OCT_COS[i] + up.z * OCT_SIN[i]) * coreRad;
			float r1x = (right.x * OCT_COS[next] + up.x * OCT_SIN[next]) * coreRad;
			float r1y = (right.y * OCT_COS[next] + up.y * OCT_SIN[next]) * coreRad;
			float r1z = (right.z * OCT_COS[next] + up.z * OCT_SIN[next]) * coreRad;
			emitDoubleSidedQuad(
				mat, vc,
				ox + r0x * 0.35f, oy + r0y * 0.35f, oz + r0z * 0.35f, hotCenter,
				ox + r1x * 0.35f, oy + r1y * 0.35f, oz + r1z * 0.35f, hotCenter,
				cx + r1x * 0.12f, cy + r1y * 0.12f, cz + r1z * 0.12f, hotRim,
				cx + r0x * 0.12f, cy + r0y * 0.12f, cz + r0z * 0.12f, hotRim
			);
		}

		// Rocket exhaust / tube ignition uses directional jet only (sideFinRadiusM == 0): never emit sideways petals or starburst.
		if (directionalJet) {
			return;
		}

		// 120mm cannon side shockwave pressure petals vs per-muzzle rifle flash vs MG starburst cross.
		if (f.mainCannon()) {
			float sideR = f.sideFinRadiusM() * scale;
			float bx = ox + dir.x * 0.35f;
			float by = oy + dir.y * 0.35f;
			float bz = oz + dir.z * 0.35f;
			int petalBase = withAlpha(0xFFE699, intensity * 0.82f);
			int petalTip = withAlpha(0xFF5A10, 0.0f);
			for (int sgn = -1; sgn <= 1; sgn += 2) {
				float sx = bx + right.x * sideR * sgn;
				float sy = by + right.y * sideR * sgn;
				float sz = bz + right.z * sideR * sgn;
				float wx = dir.x * 0.32f;
				float wy = dir.y * 0.32f;
				float wz = dir.z * 0.32f;
				emitDoubleSidedQuad(
					mat, vc,
					bx - wx, by - wy, bz - wz, petalBase,
					bx + wx, by + wy, bz + wz, petalBase,
					sx + wx * 0.25f, sy + wy * 0.25f, sz + wz * 0.25f, petalTip,
					sx - wx * 0.25f, sy - wy * 0.25f, sz - wz * 0.25f, petalTip
				);
			}
		} else if (f.style() == MuzzleFlashStyle.AK12_BRAKE_SIDE_FINS) {
			// AK-12 compensator vents sharp glowing gas jets diagonally sideways (±right + slight forward).
			float sideR = f.sideFinRadiusM() * scale;
			float bx = ox + dir.x * 0.055f;
			float by = oy + dir.y * 0.055f;
			float bz = oz + dir.z * 0.055f;
			int finBase = withAlpha(0xFFF6C6, intensity * 0.92f);
			int finTip = withAlpha(0xFF6214, 0.0f);
			for (int sgn = -1; sgn <= 1; sgn += 2) {
				float jx = right.x * sgn + dir.x * 0.32f;
				float jy = right.y * sgn + dir.y * 0.32f;
				float jz = right.z * sgn + dir.z * 0.32f;
				float sx = bx + jx * sideR;
				float sy = by + jy * sideR;
				float sz = bz + jz * sideR;
				float hw = sideR * 0.22f;
				emitDoubleSidedQuad(
					mat, vc,
					bx - up.x * hw, by - up.y * hw, bz - up.z * hw, finBase,
					bx + up.x * hw, by + up.y * hw, bz + up.z * hw, finBase,
					sx + up.x * (hw * 0.18f), sy + up.y * (hw * 0.18f), sz + up.z * (hw * 0.18f), finTip,
					sx - up.x * (hw * 0.18f), sy - up.y * (hw * 0.18f), sz - up.z * (hw * 0.18f), finTip
				);
			}
		} else if (f.style() == MuzzleFlashStyle.M4_THREE_PRONG_STAR) {
			// M4A1 SureFire 3-prong flash hider characteristic 3-lobe 120-degree star.
			float starR = f.sideFinRadiusM() * scale;
			float bx = ox + dir.x * 0.055f;
			float by = oy + dir.y * 0.055f;
			float bz = oz + dir.z * 0.055f;
			int starCenter = withAlpha(0xFFFFDE, intensity * 0.95f);
			int starTip = withAlpha(0xFF7218, 0.0f);
			for (int i = 0; i < 3; i++) {
				double ang = (Math.PI * 2.0 * i) / 3.0 + f.rollRad();
				float c = (float) Math.cos(ang);
				float s = (float) Math.sin(ang);
				float rx = right.x * c + up.x * s;
				float ry = right.y * c + up.y * s;
				float rz = right.z * c + up.z * s;
				float tx = -right.x * s + up.x * c;
				float ty = -right.y * s + up.y * c;
				float tz = -right.z * s + up.z * c;
				float hw = starR * 0.17f;
				float tipX = bx + rx * starR + dir.x * (starR * 0.28f);
				float tipY = by + ry * starR + dir.y * (starR * 0.28f);
				float tipZ = bz + rz * starR + dir.z * (starR * 0.28f);
				emitDoubleSidedQuad(
					mat, vc,
					bx - tx * hw, by - ty * hw, bz - tz * hw, starCenter,
					bx + tx * hw, by + ty * hw, bz + tz * hw, starCenter,
					tipX + tx * (hw * 0.15f), tipY + ty * (hw * 0.15f), tipZ + tz * (hw * 0.15f), starTip,
					tipX - tx * (hw * 0.15f), tipY - ty * (hw * 0.15f), tipZ - tz * (hw * 0.15f), starTip
				);
			}
		} else {
			float starR = f.sideFinRadiusM() * scale;
			float bx = ox + dir.x * 0.09f;
			float by = oy + dir.y * 0.09f;
			float bz = oz + dir.z * 0.09f;
			int starCenter = withAlpha(0xFFFFDE, intensity * 0.96f);
			int starTip = withAlpha(0xFF6B14, 0.0f);
			for (int i = 0; i < 6; i++) {
				double ang = (Math.PI * 2.0 * i) / 6.0 + f.rollRad();
				float c = (float) Math.cos(ang);
				float s = (float) Math.sin(ang);
				float rx = right.x * c + up.x * s;
				float ry = right.y * c + up.y * s;
				float rz = right.z * c + up.z * s;
				float tx = -right.x * s + up.x * c;
				float ty = -right.y * s + up.y * c;
				float tz = -right.z * s + up.z * c;
				float hw = starR * 0.16f;
				float tipX = bx + rx * starR;
				float tipY = by + ry * starR;
				float tipZ = bz + rz * starR;
				emitDoubleSidedQuad(
					mat, vc,
					bx - tx * hw, by - ty * hw, bz - tz * hw, starCenter,
					bx + tx * hw, by + ty * hw, bz + tz * hw, starCenter,
					tipX + tx * (hw * 0.15f), tipY + ty * (hw * 0.15f), tipZ + tz * (hw * 0.15f), starTip,
					tipX - tx * (hw * 0.15f), tipY - ty * (hw * 0.15f), tipZ - tz * (hw * 0.15f), starTip
				);
			}
		}
	}

	/**
	 * Builds a right-handed tangent basis {@code (rightOut, upOut)} on a surface with outward normal
	 * {@code (nx, ny, nz)} such that {@code rightOut × upOut == +normal} (CCW front-facing outward!).
	 */
	public static void computeOutwardDecalBasis(
		float nx, float ny, float nz,
		Vector3f rightOut,
		Vector3f upOut
	) {
		Vector3f axis = new Vector3f(nx, ny, nz);
		if (!axis.isFinite() || axis.lengthSquared() < 1e-6f) {
			axis.set(0.0f, 1.0f, 0.0f);
		} else {
			axis.normalize();
		}
		Vector3f ref = Math.abs(axis.y) > 0.92f
			? new Vector3f(1.0f, 0.0f, 0.0f)
			: new Vector3f(0.0f, 1.0f, 0.0f);
		axis.cross(ref, rightOut).normalize();
		axis.cross(rightOut, upOut).normalize();
	}

	private void submitBulletHoleDecals(
		PoseStack poseStack,
		OrderedSubmitNodeCollector translucentOrder,
		List<BulletHoleDecal> holes,
		Vec3 cam,
		boolean flirActive,
		ClientLevel level
	) {
		Map<Identifier, List<BulletHoleDecal>> byTex = new LinkedHashMap<>();
		for (BulletHoleDecal h : holes) {
			double dx = h.x() - cam.x;
			double dy = h.y() - cam.y;
			double dz = h.z() - cam.z;
			if (dx * dx + dy * dy + dz * dz > 72.0 * 72.0) {
				continue;
			}
			Identifier tex = DecalTextureAtlas.bulletHoleTextureForMaterial(h.materialClass());
			byTex.computeIfAbsent(tex, k -> new ArrayList<>()).add(h);
		}
		for (Map.Entry<Identifier, List<BulletHoleDecal>> entry : byTex.entrySet()) {
			List<BulletHoleDecal> group = entry.getValue();
			translucentOrder.submitCustomGeometry(
				poseStack,
				translucentNoDepthWriteQuads(entry.getKey()),
				(pose, vc) -> {
					Matrix4f mat = pose.pose();
					Matrix3f normMat = pose.normal();
					Vector3f axis = new Vector3f();
					Vector3f ref = new Vector3f();
					Vector3f right = new Vector3f();
					Vector3f up = new Vector3f();
					Vector3f rRot = new Vector3f();
					Vector3f uRot = new Vector3f();
					Vector3f norm = new Vector3f();
					Vector3f vpos = new Vector3f();
					for (BulletHoleDecal h : group) {
						float fade = h.ageS() > h.lifetimeS() - 8.0f
							? Math.clamp((h.lifetimeS() - h.ageS()) / 8.0f, 0.0f, 1.0f)
							: 1.0f;
						if (fade <= 0.01f) {
							continue;
						}
						axis.set(h.nx(), h.ny(), h.nz()).normalize();
						computeOutwardDecalBasis(axis.x, axis.y, axis.z, right, up);
						float half = h.sizeM() * 0.5f;
						float cs = (float) Math.cos(h.rollRad()) * half;
						float sn = (float) Math.sin(h.rollRad()) * half;
						rRot.set(right.x * cs + up.x * sn, right.y * cs + up.y * sn, right.z * cs + up.z * sn);
						uRot.set(-right.x * sn + up.x * cs, -right.y * sn + up.y * cs, -right.z * sn + up.z * cs);
						float cx = (float) (h.x() - cam.x) + axis.x * DECAL_NORMAL_OFFSET_M;
						float cy = (float) (h.y() - cam.y) + axis.y * DECAL_NORMAL_OFFSET_M;
						float cz = (float) (h.z() - cam.z) + axis.z * DECAL_NORMAL_OFFSET_M;
						normMat.transform(norm.set(axis)).normalize();
						int light = flirActive ? LightCoordsUtil.FULL_BRIGHT : sampleLight(level, h.x() + axis.x * 0.1, h.y() + axis.y * 0.1, h.z() + axis.z * 0.1);
						int color = withAlpha(flirActive ? 0x909090 : 0xFFFFFF, fade * 0.94f);
						emitBillboardVertex(vc, mat, cx - rRot.x - uRot.x, cy - rRot.y - uRot.y, cz - rRot.z - uRot.z, color, 0.0f, 1.0f, light, norm, vpos);
						emitBillboardVertex(vc, mat, cx + rRot.x - uRot.x, cy + rRot.y - uRot.y, cz + rRot.z - uRot.z, color, 1.0f, 1.0f, light, norm, vpos);
						emitBillboardVertex(vc, mat, cx + rRot.x + uRot.x, cy + rRot.y + uRot.y, cz + rRot.z + uRot.z, color, 1.0f, 0.0f, light, norm, vpos);
						emitBillboardVertex(vc, mat, cx - rRot.x + uRot.x, cy - rRot.y + uRot.y, cz - rRot.z + uRot.z, color, 0.0f, 0.0f, light, norm, vpos);
					}
				}
			);
		}
	}

	private static void emitSmallArmsBulletVisual(
		Matrix4f mat,
		VertexConsumer vc,
		ActiveWeaponBullet b,
		float partialTick,
		Vec3 cam
	) {
		double wx = InterpolationMath.lerp(b.prevX(), b.x(), partialTick);
		double wy = InterpolationMath.lerp(b.prevY(), b.y(), partialTick);
		double wz = InterpolationMath.lerp(b.prevZ(), b.z(), partialTick);
		float speed = b.speedMps();
		if (speed < 25.0f) {
			return;
		}
		float invSpd = 1.0f / speed;
		float dx = b.vx() * invSpd;
		float dy = b.vy() * invSpd;
		float dz = b.vz() * invSpd;

		float tipX = (float) (wx - cam.x);
		float tipY = (float) (wy - cam.y);
		float tipZ = (float) (wz - cam.z);

		double stepDx = b.x() - b.prevX();
		double stepDy = b.y() - b.prevY();
		double stepDz = b.z() - b.prevZ();
		double stepDist = Math.sqrt(stepDx * stepDx + stepDy * stepDy + stepDz * stepDz);
		double estTraveled = Math.max(0.0, Math.min(b.traveledM(), b.traveledM() - (1.0 - partialTick) * stepDist));

		double tipDist = Math.sqrt((double) tipX * tipX + (double) tipY * tipY + (double) tipZ * tipZ);
		if (b.isTracer() && estTraveled >= ActiveWeaponBullet.TRACER_IGNITION_DIST_M) {
			// Luminous distance-compensated tracer streak + camera-facing incandescent head glow so the shooter
			// AND distant observers unmistakably see vivid green (5.45 T) / red-orange (5.56 M856) bolts out to 350 m!
			float desiredLen = Math.clamp(speed * 0.028f, 6.0f, 22.0f);
			double distPastIgn = estTraveled - ActiveWeaponBullet.TRACER_IGNITION_DIST_M;
			float len = (float) Math.min(Math.min(desiredLen, estTraveled), Math.max(1.5, distPastIgn + 1.5));
			int haloRgb = b.tracerRgb();
			if (len > 0.08f) {
				float tailX = tipX - dx * len;
				float tailY = tipY - dy * len;
				float tailZ = tipZ - dz * len;
				float midDist = (float) Math.max(1.0, tipDist - len * 0.35);
				float haloHalfW = Math.clamp(Math.max(0.060f, midDist * 0.0034f), 0.060f, 0.65f);
				float coreHalfW = Math.clamp(Math.max(0.026f, midDist * 0.0016f), 0.026f, 0.28f);
				emitAdditiveRibbonSegment(mat, vc, tailX, tailY, tailZ, tipX, tipY, tipZ, haloHalfW, withAlpha(haloRgb, 0.08f), withAlpha(haloRgb, 0.98f));
				emitAdditiveRibbonSegment(mat, vc, tailX, tailY, tailZ, tipX, tipY, tipZ, coreHalfW, withAlpha(haloRgb, 0.35f), 0xFFFFFFFF);
			}
			// Camera-facing blazing tracer core bloom (always bright even when flying straight away from your eye!)
			float headR = Math.clamp(Math.max(0.095f, (float) tipDist * 0.0060f), 0.095f, 1.10f);
			emitCameraFacingGlowDiamond(mat, vc, tipX, tipY, tipZ, headR, withAlpha(haloRgb, 0.95f));
			emitCameraFacingGlowDiamond(mat, vc, tipX, tipY, tipZ, headR * 0.48f, 0xFFFFFFFF);

			// Render visible glowing kinked ricochet arc if this tracer just bounced!
			if (b.hasBounced() && b.bounceKinkAgeS() < 0.20f) {
				float fade = Math.clamp(1.0f - b.bounceKinkAgeS() / 0.20f, 0.0f, 1.0f);
				float kx = (float) (b.bounceKinkX() - cam.x);
				float ky = (float) (b.bounceKinkY() - cam.y);
				float kz = (float) (b.bounceKinkZ() - cam.z);
				float kinkDist = (float) Math.max(1.0, Math.sqrt((double) kx * kx + (double) ky * ky + (double) kz * kz));
				float bounceW = Math.clamp(Math.max(0.050f, kinkDist * 0.0028f), 0.050f, 0.48f);
				float preLen = (float) Math.min(3.2, b.traveledM());
				float px = kx - b.preBounceDirX() * preLen;
				float py = ky - b.preBounceDirY() * preLen;
				float pz = kz - b.preBounceDirZ() * preLen;
				emitAdditiveRibbonSegment(mat, vc, px, py, pz, kx, ky, kz, bounceW, withAlpha(haloRgb, 0.0f), withAlpha(haloRgb, 0.88f * fade));
				emitAdditiveRibbonSegment(mat, vc, kx, ky, kz, tipX, tipY, tipZ, bounceW, withAlpha(haloRgb, 0.92f * fade), 0xFFFFFFFF);
			}
			return;
		}

		// Non-tracer ball/AP: crisp supersonic air-wake streak + subtle hot jacket glint out to 220 m
		if (estTraveled < 0.35 || tipDist > 220.0) {
			return;
		}
		float desiredTail = Math.clamp(speed * 0.022f, 4.0f, 16.0f);
		float tailLen = (float) Math.min(desiredTail, Math.max(0.0, Math.min(b.traveledM(), estTraveled - 0.20)));
		if (tailLen <= 0.08f) {
			return;
		}
		float tailX = tipX - dx * tailLen;
		float tailY = tipY - dy * tailLen;
		float tailZ = tipZ - dz * tailLen;
		float midDist = (float) Math.max(1.0, tipDist - tailLen * 0.4);
		float airHalfW = Math.clamp(Math.max(0.018f, midDist * 0.00115f), 0.018f, 0.19f);
		float distFade = Math.clamp(1.0f - (float) (tipDist / 225.0), 0.25f, 1.0f);
		emitAdditiveRibbonSegment(
			mat, vc,
			tailX, tailY, tailZ,
			tipX, tipY, tipZ,
			airHalfW,
			0x00E8F1F8,
			withAlpha(0xF0F6FC, 0.56f * distFade)
		);
		float glintR = Math.clamp(Math.max(0.032f, (float) tipDist * 0.0019f), 0.032f, 0.28f);
		emitCameraFacingGlowDiamond(mat, vc, tipX, tipY, tipZ, glintR, withAlpha(0xFFE6B8, 0.62f * distFade));
	}

	private static void emitSmallArmsVaporTrail(
		Matrix4f mat,
		VertexConsumer vc,
		SmallArmsVaporTrail trail,
		float partialTick,
		Vec3 cam
	) {
		float age = trail.ageS() + partialTick * TICK_DT_S;
		float t = age / Math.max(trail.lifetimeS(), 0.01f);
		if (t >= 1.0f) {
			return;
		}
		float fade = (1.0f - t) * (1.0f - t * 0.45f);
		float tailU = Math.clamp(t * 0.35f, 0.0f, 0.65f);
		double dx = trail.x1() - trail.x0();
		double dy = trail.y1() - trail.y0();
		double dz = trail.z1() - trail.z0();
		float sx = (float) (trail.x0() + dx * tailU - cam.x);
		float sy = (float) (trail.y0() + dy * tailU - cam.y);
		float sz = (float) (trail.z0() + dz * tailU - cam.z);
		float ex = (float) (trail.x1() - cam.x);
		float ey = (float) (trail.y1() - cam.y);
		float ez = (float) (trail.z1() - cam.z);
		double endDistSq = (double) ex * ex + (double) ey * ey + (double) ez * ez;
		if (endDistSq > 280.0 * 280.0) {
			return;
		}
		float mx = (sx + ex) * 0.5f;
		float my = (sy + ey) * 0.5f;
		float mz = (sz + ez) * 0.5f;
		float midDist = (float) Math.max(1.0, Math.sqrt((double) mx * mx + (double) my * my + (double) mz * mz));
		int rgb = trail.rgb();
		if (trail.isTracer()) {
			float haloW = Math.clamp(Math.max(0.054f, midDist * 0.0031f), 0.054f, 0.55f);
			float coreW = Math.clamp(Math.max(0.024f, midDist * 0.0014f), 0.024f, 0.24f);
			emitAdditiveRibbonSegment(mat, vc, sx, sy, sz, ex, ey, ez, haloW, withAlpha(rgb, 0.08f * fade), withAlpha(rgb, 0.94f * fade));
			emitAdditiveRibbonSegment(mat, vc, sx, sy, sz, ex, ey, ez, coreW, withAlpha(rgb, 0.30f * fade), withAlpha(0xFFFFFF, 0.98f * fade));
			float endDist = (float) Math.max(1.0, Math.sqrt(endDistSq));
			float tipR = Math.clamp(Math.max(0.085f, endDist * 0.0052f), 0.085f, 0.95f);
			emitCameraFacingGlowDiamond(mat, vc, ex, ey, ez, tipR, withAlpha(rgb, 0.90f * fade));
			emitCameraFacingGlowDiamond(mat, vc, ex, ey, ez, tipR * 0.45f, withAlpha(0xFFFFFF, 0.95f * fade));
		} else {
			float airW = Math.clamp(Math.max(0.018f, midDist * 0.0011f), 0.018f, 0.18f);
			emitAdditiveRibbonSegment(mat, vc, sx, sy, sz, ex, ey, ez, airW, rgb & 0x00FFFFFF, withAlpha(rgb, 0.52f * fade));
		}
	}

	private static void emitCameraFacingGlowDiamond(
		Matrix4f mat,
		VertexConsumer vc,
		float cx, float cy, float cz,
		float radius,
		int color
	) {
		float distSq = cx * cx + cy * cy + cz * cz;
		if (distSq < 1e-4f || radius <= 1e-4f) {
			return;
		}
		float invD = 1.0f / (float) Math.sqrt(distSq);
		Vector3f toCam = new Vector3f(-cx * invD, -cy * invD, -cz * invD);
		Vector3f refUp = Math.abs(toCam.y) > 0.94f ? new Vector3f(1.0f, 0.0f, 0.0f) : new Vector3f(0.0f, 1.0f, 0.0f);
		Vector3f r = toCam.cross(refUp, new Vector3f()).normalize().mul(radius);
		Vector3f u = r.cross(toCam, new Vector3f()).normalize().mul(radius);
		emitDoubleSidedQuad(
			mat, vc,
			cx - r.x, cy - r.y, cz - r.z, color,
			cx + u.x, cy + u.y, cz + u.z, color,
			cx + r.x, cy + r.y, cz + r.z, color,
			cx - u.x, cy - u.y, cz - u.z, color
		);
	}

	private static void emitAdditiveRibbonSegment(
		Matrix4f mat,
		VertexConsumer vc,
		float x0, float y0, float z0,
		float x1, float y1, float z1,
		float halfWidth,
		int tailColor,
		int tipColor
	) {
		Vector3f dir = new Vector3f(x1 - x0, y1 - y0, z1 - z0);
		if (dir.lengthSquared() < 1e-8f) {
			return;
		}
		dir.normalize();
		// Camera-facing billboarded ribbon perpendicular to BOTH bullet velocity and view ray so the shooter
		// sees a crisp luminous streak converging from barrel to crosshair instead of an edge-on plane!
		Vector3f mid = new Vector3f((x0 + x1) * 0.5f, (y0 + y1) * 0.5f, (z0 + z1) * 0.5f);
		Vector3f billSide = dir.cross(mid, new Vector3f());
		if (billSide.lengthSquared() > 1e-6f) {
			billSide.normalize().mul(halfWidth);
			emitDoubleSidedQuad(
				mat, vc,
				x0 - billSide.x, y0 - billSide.y, z0 - billSide.z, tailColor,
				x0 + billSide.x, y0 + billSide.y, z0 + billSide.z, tailColor,
				x1 + billSide.x, y1 + billSide.y, z1 + billSide.z, tipColor,
				x1 - billSide.x, y1 - billSide.y, z1 - billSide.z, tipColor
			);
		}
		Vector3f refUp = Math.abs(dir.y) > 0.94f ? new Vector3f(1.0f, 0.0f, 0.0f) : new Vector3f(0.0f, 1.0f, 0.0f);
		Vector3f right = dir.cross(refUp, new Vector3f()).normalize().mul(halfWidth);
		Vector3f up = right.cross(dir, new Vector3f()).normalize().mul(halfWidth);
		emitDoubleSidedQuad(
			mat, vc,
			x0 - right.x, y0 - right.y, z0 - right.z, tailColor,
			x0 + right.x, y0 + right.y, z0 + right.z, tailColor,
			x1 + right.x, y1 + right.y, z1 + right.z, tipColor,
			x1 - right.x, y1 - right.y, z1 - right.z, tipColor
		);
		emitDoubleSidedQuad(
			mat, vc,
			x0 - up.x, y0 - up.y, z0 - up.z, tailColor,
			x0 + up.x, y0 + up.y, z0 + up.z, tailColor,
			x1 + up.x, y1 + up.y, z1 + up.z, tipColor,
			x1 - up.x, y1 - up.y, z1 - up.z, tipColor
		);
	}

	private static boolean hasActiveTacticalBeams(ClientWorldState worldState) {
		WeaponClientState ws = worldState.weaponState();
		if (ws.isHoldingFirearm() && ws.tacticalMode() != TacticalMode.OFF) {
			return true;
		}
		for (PlayerWeaponVisualSync vis : ws.allRemoteWeaponVisuals().values()) {
			if (vis != null && !vis.weaponId().isEmpty() && (vis.tacticalFlags() & 0x07) != 0) {
				return true;
			}
		}
		return false;
	}

	private record TacticalBeamRender(
		double ox, double oy, double oz,
		float dx, float dy, float dz,
		double endX, double endY, double endZ,
		boolean hit,
		int rgb,
		float alpha,
		float dotRadiusM
	) {
	}

	private record StarburstRender(
		double x, double y, double z,
		float halfSizeM,
		float alpha,
		int rgb
	) {
	}

	private void submitTacticalLasersAndFlashlights(
		PoseStack poseStack,
		OrderedSubmitNodeCollector translucentOrder,
		ClientWorldState worldState,
		List<ActiveSmokeCloud> smokeClouds,
		Vec3 cam,
		boolean flirActive,
		boolean nvgActive,
		float camNightFactor,
		ClientLevel level
	) {
		Minecraft mc = Minecraft.getInstance();
		if (mc == null || level == null) {
			return;
		}
		int localId = mc.player != null ? mc.player.getId() : Integer.MIN_VALUE;
		WeaponClientState ws = worldState.weaponState();
		LevelSolidBlockQuery terrain = new LevelSolidBlockQuery(level);
		boolean rasterPoolFallback = !flirActive && !nvgActive && !Sector0ShaderBridge.hasActiveDynamicHeadlights();

		List<TacticalBeamRender> lasers = new ArrayList<>();
		List<LightQuad> flashlightQuads = new ArrayList<>();
		List<StarburstRender> starbursts = new ArrayList<>();

		// Local player tactical laser / flashlight
		if (ws.isHoldingFirearm() && ws.tacticalMode() != TacticalMode.OFF && mc.player != null) {
			double[] orig = ws.hasLastMuzzleTransform()
				? ws.lastMuzzleWorldPos()
				: new double[] {mc.player.getX(), mc.player.getEyeY() - 0.10, mc.player.getZ()};
			float[] dir = ws.hasLastMuzzleTransform()
				? ws.lastMuzzleForwardDir()
				: new float[] {(float) mc.player.getLookAngle().x, (float) mc.player.getLookAngle().y, (float) mc.player.getLookAngle().z};
			String tacId = ws.equippedAttachment(AttachSlotKind.TACTICAL_SIDE);
			collectTacticalEmitterVisuals(
				level, terrain, smokeClouds, cam, nvgActive, camNightFactor, rasterPoolFallback,
				true, orig[0], orig[1], orig[2], dir[0], dir[1], dir[2],
				tacId, ws.tacticalMode(), lasers, flashlightQuads, starbursts
			);
		}

		// Remote peers tactical lasers / flashlights / Tarkov enemy lens starburst!
		for (PlayerWeaponVisualSync vis : ws.allRemoteWeaponVisuals().values()) {
			if (vis == null || vis.entityId() == localId || vis.weaponId().isEmpty()) {
				continue;
			}
			TacticalMode mode = TacticalMode.fromWireTag(vis.tacticalFlags() & 0x07);
			if (mode == TacticalMode.OFF) {
				continue;
			}
			Entity peer = level.getEntity(vis.entityId());
			if (peer == null || !peer.isAlive()) {
				continue;
			}
			Vec3 look = peer.getLookAngle();
			Vec3 emit = peer.getEyePosition().add(look.scale(0.55)).add(0.0, -0.10, 0.0);
			if (emit.distanceToSqr(cam) > 96.0 * 96.0) {
				continue;
			}
			String tacId = vis.equippedAttachments().size() > AttachSlotKind.TACTICAL_SIDE.index()
				? vis.equippedAttachments().get(AttachSlotKind.TACTICAL_SIDE.index())
				: "";
			collectTacticalEmitterVisuals(
				level, terrain, smokeClouds, cam, nvgActive, camNightFactor, rasterPoolFallback,
				false, emit.x, emit.y, emit.z, (float) look.x, (float) look.y, (float) look.z,
				tacId, mode, lasers, flashlightQuads, starbursts
			);
		}

		if (!lasers.isEmpty() || !flashlightQuads.isEmpty()) {
			translucentOrder.submitCustomGeometry(
				poseStack,
				Sector0WorldRenderer.additiveNoDepthQuads(),
				(pose, vc) -> {
					Matrix4f mat = pose.pose();
					for (LightQuad q : flashlightQuads) {
						vc.addVertex(mat, q.x0(), q.y0(), q.z0()).setColor(q.c0());
						vc.addVertex(mat, q.x1(), q.y1(), q.z1()).setColor(q.c1());
						vc.addVertex(mat, q.x2(), q.y2(), q.z2()).setColor(q.c2());
						vc.addVertex(mat, q.x3(), q.y3(), q.z3()).setColor(q.c3());
					}
					for (TacticalBeamRender b : lasers) {
						float x0 = (float) (b.ox() - cam.x);
						float y0 = (float) (b.oy() - cam.y);
						float z0 = (float) (b.oz() - cam.z);
						float x1 = (float) (b.endX() - cam.x);
						float y1 = (float) (b.endY() - cam.y);
						float z1 = (float) (b.endZ() - cam.z);
						int beamCol = withAlpha(b.rgb(), b.alpha());
						emitAdditiveRibbonSegment(mat, vc, x0, y0, z0, x1, y1, z1, 0.004f, beamCol, withAlpha(b.rgb(), b.alpha() * 0.72f));
						if (b.hit()) {
							// Bright camera-facing laser dot scaled cleanly with distance (0.018..0.07 m)
							Vector3f toCam = new Vector3f(-x1, -y1, -z1);
							if (toCam.lengthSquared() > 1e-6f) {
								toCam.normalize();
							} else {
								toCam.set(0.0f, 0.0f, 1.0f);
							}
							Vector3f refUp = Math.abs(toCam.y) > 0.94f ? new Vector3f(1.0f, 0.0f, 0.0f) : new Vector3f(0.0f, 1.0f, 0.0f);
							Vector3f right = refUp.cross(toCam, new Vector3f()).normalize().mul(b.dotRadiusM());
							Vector3f up = toCam.cross(right, new Vector3f()).normalize().mul(b.dotRadiusM());
							int dotCol = withAlpha(b.rgb(), 0.96f);
							emitDoubleSidedQuad(
								mat, vc,
								x1 - right.x - up.x, y1 - right.y - up.y, z1 - right.z - up.z, dotCol,
								x1 + right.x - up.x, y1 + right.y - up.y, z1 + right.z - up.z, dotCol,
								x1 + right.x + up.x, y1 + right.y + up.y, z1 + right.z + up.z, dotCol,
								x1 - right.x + up.x, y1 - right.y + up.y, z1 - right.z + up.z, dotCol
							);
						}
					}
				}
			);
		}

		// World-space Tarkov blinding lens starburst over enemy flashlight emitters (grows up to 0.85 m!)
		if (!starbursts.isEmpty()) {
			translucentOrder.submitCustomGeometry(
				poseStack,
				additiveEmissiveNoDepthWriteQuads(atlas.glareStarburstTextureId()),
				(pose, vc) -> {
					Matrix4f mat = pose.pose();
					Matrix3f normMat = pose.normal();
					Vector3f toCam = new Vector3f();
					Vector3f refUp = new Vector3f();
					Vector3f right = new Vector3f();
					Vector3f up = new Vector3f();
					Vector3f norm = new Vector3f();
					Vector3f vpos = new Vector3f();
					for (StarburstRender sb : starbursts) {
						float cx = (float) (sb.x() - cam.x);
						float cy = (float) (sb.y() - cam.y);
						float cz = (float) (sb.z() - cam.z);
						toCam.set(-cx, -cy, -cz);
						if (toCam.lengthSquared() < 1e-6f) {
							continue;
						}
						toCam.normalize();
						refUp.set(Math.abs(toCam.y) > 0.94f ? 1.0f : 0.0f, Math.abs(toCam.y) > 0.94f ? 0.0f : 1.0f, 0.0f);
						refUp.cross(toCam, right).normalize().mul(sb.halfSizeM());
						toCam.cross(right, up).normalize().mul(sb.halfSizeM());
						normMat.transform(norm.set(toCam)).normalize();
						int color = withAlpha(sb.rgb(), sb.alpha());
						emitBillboardVertex(vc, mat, cx - right.x - up.x, cy - right.y - up.y, cz - right.z - up.z, color, 0.0f, 1.0f, LightCoordsUtil.FULL_BRIGHT, norm, vpos);
						emitBillboardVertex(vc, mat, cx + right.x - up.x, cy + right.y - up.y, cz + right.z - up.z, color, 1.0f, 1.0f, LightCoordsUtil.FULL_BRIGHT, norm, vpos);
						emitBillboardVertex(vc, mat, cx + right.x + up.x, cy + right.y + up.y, cz + right.z + up.z, color, 1.0f, 0.0f, LightCoordsUtil.FULL_BRIGHT, norm, vpos);
						emitBillboardVertex(vc, mat, cx - right.x + up.x, cy - right.y + up.y, cz - right.z + up.z, color, 0.0f, 0.0f, LightCoordsUtil.FULL_BRIGHT, norm, vpos);
					}
				}
			);
		}
	}

	private static void collectTacticalEmitterVisuals(
		ClientLevel level,
		LevelSolidBlockQuery terrain,
		List<ActiveSmokeCloud> smokeClouds,
		Vec3 cam,
		boolean nvgActive,
		float camNightFactor,
		boolean rasterPoolFallback,
		boolean isLocal,
		double ox, double oy, double oz,
		float dx, float dy, float dz,
		String tacId,
		TacticalMode mode,
		List<TacticalBeamRender> outLasers,
		List<LightQuad> outFlashlightQuads,
		List<StarburstRender> outStarbursts
	) {
		boolean visLaser = mode == TacticalMode.LASER_VIS || mode == TacticalMode.FLASHLIGHT_LASER;
		boolean irLaser = mode == TacticalMode.LASER_IR || mode == TacticalMode.IR_FLOOD;
		boolean visLight = FlashlightGlareSolver.isVisibleFlashlightActive(tacId, mode);
		boolean irFlood = FlashlightGlareSolver.isIrFloodActive(tacId, mode);

		boolean inSmoke = isNearAnySmokeCloud(ox + dx * 2.5, oy + dy * 2.5, oz + dz * 2.5, smokeClouds);

		if (visLaser || (irLaser && nvgActive)) {
			Vec3 start = new Vec3(ox, oy, oz);
			Vec3 end = start.add(dx * 120.0, dy * 120.0, dz * 120.0);
			HitResult hr = level.clip(new ClipContext(
				start, end, ClipContext.Block.COLLIDER, ClipContext.Fluid.NONE, net.minecraft.world.phys.shapes.CollisionContext.empty()
			));
			boolean hit = hr.getType() != HitResult.Type.MISS;
			Vec3 hitPos = hit ? hr.getLocation().subtract(dx * 0.015, dy * 0.015, dz * 0.015) : end;
			double dist = hitPos.distanceTo(cam);
			float dotR = Math.clamp(0.018f + (float) dist * 0.0009f, 0.018f, 0.070f);
			int rgb;
			float alpha;
			if (!visLaser) {
				// Pure IR laser: invisible naked-eye (already skipped above), crisp bright green-white under NVG!
				rgb = 0xB8FFC4;
				alpha = 0.65f;
			} else {
				// Perst-4 crisp green laser vs PEQ-15 red laser
				rgb = "tac_perst4".equals(tacId) ? 0x38FF5E : 0xFF3428;
				alpha = inSmoke ? 0.45f : (0.04f + 0.14f * camNightFactor);
			}
			outLasers.add(new TacticalBeamRender(
				ox, oy, oz, dx, dy, dz,
				hitPos.x, hitPos.y, hitPos.z, hit,
				rgb, alpha, dotR
			));
		}

		if (visLight) {
			outFlashlightQuads.addAll(HeadlightProjector.projectTacticalFlashlight(
				ox, oy, oz, dx, dy, dz,
				cam.x, cam.y, cam.z, terrain, camNightFactor, inSmoke, rasterPoolFallback
			));
		}

		// World-space starburst over remote enemy flashlight/IR flood lens obscuring silhouette (Spec §7.4)
		if (!isLocal && (visLight || (irFlood && nvgActive))) {
			double distM = Math.sqrt((ox - cam.x) * (ox - cam.x) + (oy - cam.y) * (oy - cam.y) + (oz - cam.z) * (oz - cam.z));
			if (distM > 0.3 && distM < FlashlightGlareSolver.MAX_GLARE_DIST_M) {
				float g = WeaponShaderBridge.smoothedGlare01();
				double toCamX = (cam.x - ox) / distM;
				double toCamY = (cam.y - oy) / distM;
				double toCamZ = (cam.z - oz) / distM;
				float cosBeam = (float) (dx * toCamX + dy * toCamY + dz * toCamZ);
				if (cosBeam > 0.85f) {
					float size = Math.clamp(0.14f + 0.71f * g, 0.14f, 0.85f);
					float alpha = Math.clamp(0.28f + 0.72f * g, 0.25f, 1.0f);
					outStarbursts.add(new StarburstRender(
						ox, oy, oz, size * 0.5f, alpha, nvgActive ? 0xD8FFE0 : 0xF4FAFF
					));
				}
			}
		}
	}

	private static boolean isNearAnySmokeCloud(double x, double y, double z, List<ActiveSmokeCloud> clouds) {
		if (clouds == null || clouds.isEmpty()) {
			return false;
		}
		for (ActiveSmokeCloud c : clouds) {
			double[] center = c.center();
			double dx = x - center[0];
			double dy = y - center[1];
			double dz = z - center[2];
			double r = c.radiusM() + 1.5;
			if (dx * dx + dy * dy + dz * dz <= r * r) {
				return true;
			}
		}
		return false;
	}

	private static void emitPixelShockwaveRing(
		Matrix4f mat,
		Matrix3f normMat,
		VertexConsumer vc,
		ShockwaveRing r,
		float partialTick,
		Vec3 cam
	) {
		float age = r.ageS() + partialTick * TICK_DT_S;
		float t = age / Math.max(r.lifetimeS(), 0.01f);
		if (t >= 1.0f) {
			return;
		}
		float ease = 1.0f - (1.0f - t) * (1.0f - t);
		float radius = r.startRadiusM() + (r.endRadiusM() - r.startRadiusM()) * ease;
		float alpha = Math.clamp((1.0f - t) * (1.0f - t * 0.25f) * 0.78f, 0.0f, 0.78f);
		if (alpha <= 0.01f) {
			return;
		}
		int color = withAlpha(r.baseRgb(), alpha);
		float[] uv = DecalTextureAtlas.vfxShockwaveUvBounds();

		Vector3f axis = new Vector3f(r.nx(), r.ny(), r.nz());
		if (axis.lengthSquared() < 1e-6f) {
			axis.set(0.0f, 1.0f, 0.0f);
		} else {
			axis.normalize();
		}
		Vector3f ref = Math.abs(axis.y) > 0.92f ? new Vector3f(1.0f, 0.0f, 0.0f) : new Vector3f(0.0f, 1.0f, 0.0f);
		Vector3f right = axis.cross(ref, new Vector3f()).normalize().mul(radius);
		Vector3f up = right.cross(axis, new Vector3f()).normalize().mul(radius);

		float cx = (float) (r.x() - cam.x);
		float cy = (float) (r.y() - cam.y);
		float cz = (float) (r.z() - cam.z);

		Vector3f norm = normMat.transform(new Vector3f(axis)).normalize();
		Vector3f negNorm = new Vector3f(norm).negate();
		Vector3f vpos = new Vector3f();
		float u0 = uv[0], v0 = uv[1], u1 = uv[2], v1 = uv[3];

		// Front and back faces so muzzle-axis and ground shockwaves read crisply from both sides.
		emitBillboardVertex(vc, mat, cx - right.x - up.x, cy - right.y - up.y, cz - right.z - up.z, color, u0, v1, LightCoordsUtil.FULL_BRIGHT, norm, vpos);
		emitBillboardVertex(vc, mat, cx + right.x - up.x, cy + right.y - up.y, cz + right.z - up.z, color, u1, v1, LightCoordsUtil.FULL_BRIGHT, norm, vpos);
		emitBillboardVertex(vc, mat, cx + right.x + up.x, cy + right.y + up.y, cz + right.z + up.z, color, u1, v0, LightCoordsUtil.FULL_BRIGHT, norm, vpos);
		emitBillboardVertex(vc, mat, cx - right.x + up.x, cy - right.y + up.y, cz - right.z + up.z, color, u0, v0, LightCoordsUtil.FULL_BRIGHT, norm, vpos);

		emitBillboardVertex(vc, mat, cx - right.x + up.x, cy - right.y + up.y, cz - right.z + up.z, color, u0, v0, LightCoordsUtil.FULL_BRIGHT, negNorm, vpos);
		emitBillboardVertex(vc, mat, cx + right.x + up.x, cy + right.y + up.y, cz + right.z + up.z, color, u1, v0, LightCoordsUtil.FULL_BRIGHT, negNorm, vpos);
		emitBillboardVertex(vc, mat, cx + right.x - up.x, cy + right.y - up.y, cz + right.z - up.z, color, u1, v1, LightCoordsUtil.FULL_BRIGHT, negNorm, vpos);
		emitBillboardVertex(vc, mat, cx - right.x - up.x, cy - right.y - up.y, cz - right.z - up.z, color, u0, v1, LightCoordsUtil.FULL_BRIGHT, negNorm, vpos);
	}

	private static void emitSparkStreak(
		Matrix4f mat,
		VertexConsumer vc,
		SparkStreak s,
		float partialTick,
		Vec3 cam,
		Vector3f dir,
		Vector3f refUp,
		Vector3f right,
		Vector3f up
	) {
		float age = s.ageS() + partialTick * TICK_DT_S;
		float t = age / Math.max(s.lifetimeS(), 0.01f);
		if (t >= 1.0f) {
			return;
		}
		float hx = (float) (InterpolationMath.lerp(s.prevX(), s.x(), partialTick) - cam.x);
		float hy = (float) (InterpolationMath.lerp(s.prevY(), s.y(), partialTick) - cam.y);
		float hz = (float) (InterpolationMath.lerp(s.prevZ(), s.z(), partialTick) - cam.z);
		if ((double) hx * hx + (double) hy * hy + (double) hz * hz > 96.0 * 96.0) {
			return;
		}
		float vx = s.vx();
		float vy = s.vy();
		float vz = s.vz();
		float speedSq = vx * vx + vy * vy + vz * vz;
		if (speedSq < 1e-4f) {
			return;
		}
		float speed = (float) Math.sqrt(speedSq);
		dir.set(vx / speed, vy / speed, vz / speed);
		if (Math.abs(dir.y) > 0.92f) {
			refUp.set(1.0f, 0.0f, 0.0f);
		} else {
			refUp.set(0.0f, 1.0f, 0.0f);
		}
		dir.cross(refUp, right).normalize();
		right.cross(dir, up).normalize();
		float sc = s.sizeScale();
		float streakLen = Math.clamp(speed * 0.032f * sc, 0.14f * sc, 0.72f * sc);
		float tx = hx - dir.x * streakLen;
		float ty = hy - dir.y * streakLen;
		float tz = hz - dir.z * streakLen;

		float fade = Math.clamp(1.0f - t * t, 0.0f, 1.0f);
		int headColor = withAlpha(s.coreRgb(), fade * 0.96f);
		int tailColor = withAlpha(0xFF4208, 0.0f);
		float hw = 0.024f * sc * (0.65f + 0.35f * fade);

		emitDoubleSidedQuad(
			mat, vc,
			hx - right.x * hw, hy - right.y * hw, hz - right.z * hw, headColor,
			hx + right.x * hw, hy + right.y * hw, hz + right.z * hw, headColor,
			tx + right.x * hw * 0.3f, ty + right.y * hw * 0.3f, tz + right.z * hw * 0.3f, tailColor,
			tx - right.x * hw * 0.3f, ty - right.y * hw * 0.3f, tz - right.z * hw * 0.3f, tailColor
		);
		emitDoubleSidedQuad(
			mat, vc,
			hx - up.x * hw, hy - up.y * hw, hz - up.z * hw, headColor,
			hx + up.x * hw, hy + up.y * hw, hz + up.z * hw, headColor,
			tx + up.x * hw * 0.3f, ty + up.y * hw * 0.3f, tz + up.z * hw * 0.3f, tailColor,
			tx - up.x * hw * 0.3f, ty - up.y * hw * 0.3f, tz - up.z * hw * 0.3f, tailColor
		);
	}

	private static void emitBlowoutJet(
		Matrix4f mat,
		VertexConsumer vc,
		BlowoutJet jet,
		double frameTimeSec,
		Vec3 cam
	) {
		float ox = (float) (jet.x() - cam.x);
		float oy = (float) (jet.y() - cam.y);
		float oz = (float) (jet.z() - cam.z);

		float flicker = 0.90f + 0.14f * (float) Math.sin(frameTimeSec * 28.0 + jet.vehicleId() * 1.7)
			+ 0.07f * (float) Math.cos(frameTimeSec * 47.0 + jet.vehicleId() * 3.1);
		float h = jet.heightM() * flicker;
		float rBase = jet.radiusM() * (0.92f + 0.10f * flicker);

		int baseColor = 0xF2FFF6C0;
		int midColor = 0xDCFF6B14;
		int tipColor = 0x00C82008;

		// 6 vertical roaring flame fins around the turret blowout panel axis.
		for (int i = 0; i < 6; i++) {
			double ang = (Math.PI * i) / 6.0 + frameTimeSec * 1.8;
			float fx = (float) Math.cos(ang) * rBase;
			float fz = (float) Math.sin(ang) * rBase;
			float midH = h * 0.48f;
			float swayX = (float) Math.sin(frameTimeSec * 16.0 + i) * 0.18f;
			float swayZ = (float) Math.cos(frameTimeSec * 14.0 + i) * 0.18f;

			emitDoubleSidedQuad(
				mat, vc,
				ox - fx * 0.65f, oy, oz - fz * 0.65f, baseColor,
				ox + fx * 0.65f, oy, oz + fz * 0.65f, baseColor,
				ox + fx + swayX * 0.4f, oy + midH, oz + fz + swayZ * 0.4f, midColor,
				ox - fx + swayX * 0.4f, oy + midH, oz - fz + swayZ * 0.4f, midColor
			);
			emitDoubleSidedQuad(
				mat, vc,
				ox - fx + swayX * 0.4f, oy + midH, oz - fz + swayZ * 0.4f, midColor,
				ox + fx + swayX * 0.4f, oy + midH, oz + fz + swayZ * 0.4f, midColor,
				ox + fx * 0.16f + swayX, oy + h, oz + fz * 0.16f + swayZ, tipColor,
				ox - fx * 0.16f + swayX, oy + h, oz - fz * 0.16f + swayZ, tipColor
			);
		}
	}

	private static void emitInstantTracer(
		Matrix4f mat,
		VertexConsumer vc,
		InstantTracer t,
		float partialTick,
		Vec3 cam
	) {
		float age = t.ageS() + partialTick * TICK_DT_S;
		float frac = age / Math.max(t.lifetimeS(), 0.01f);
		if (frac >= 1.0f) {
			return;
		}
		float safeCaliber = Float.isFinite(t.caliberMm()) && t.caliberMm() > 0.0f ? t.caliberMm() : 12.7f;
		boolean cannon = safeCaliber >= 40.0f;

		double ox = t.originX() - cam.x;
		double oy = t.originY() - cam.y;
		double oz = t.originZ() - cam.z;
		double dx = t.endX() - t.originX();
		double dy = t.endY() - t.originY();
		double dz = t.endZ() - t.originZ();
		double dist = Math.sqrt(dx * dx + dy * dy + dz * dz);
		if (dist < 0.25) {
			return;
		}

		// Sweep head rapidly from muzzle -> impact, then pull tail forward so even 40m shots visually fly across space.
		float headT;
		float tailT;
		if (cannon) {
			headT = Math.clamp(frac / 0.28f, 0.14f, 1.0f);
			tailT = Math.clamp((frac - 0.16f) / 0.84f, 0.0f, Math.max(0.0f, headT - 0.10f));
		} else {
			headT = Math.clamp(frac / 0.42f, 0.12f, 1.0f);
			float boltFrac = (float) Math.min(0.45, Math.max(2.6, Math.min(6.5, dist * 0.22)) / dist);
			tailT = Math.clamp(headT - boltFrac, 0.0f, Math.max(0.0f, headT - 0.06f));
		}

		float rem = Math.clamp(1.0f - frac, 0.0f, 1.0f);
		float alphaScale = rem * rem * (3.0f - 2.0f * rem);
		float settleY = -frac * frac * (cannon ? 0.16f : 0.08f);
		float coreHw;
		float haloHw;
		if (safeCaliber >= 90.0f) {
			coreHw = 0.074f;
			haloHw = 0.26f;
		} else if (cannon) {
			coreHw = 0.054f;
			haloHw = 0.185f;
		} else if (safeCaliber >= 10.0f) {
			coreHw = 0.026f;
			haloHw = 0.082f;
		} else {
			coreHw = 0.021f;
			haloHw = 0.066f;
		}
		Sector0WorldRenderer.emitDualLayerTracer(
			mat, vc,
			(float) (ox + dx * tailT), (float) (oy + dy * tailT + settleY), (float) (oz + dz * tailT),
			(float) (ox + dx * headT), (float) (oy + dy * headT + settleY * 0.5f), (float) (oz + dz * headT),
			coreHw, haloHw, safeCaliber, t.shellId(), alphaScale
		);
	}

	private static void emitDoubleSidedQuad(
		Matrix4f mat,
		VertexConsumer vc,
		float x0, float y0, float z0, int c0,
		float x1, float y1, float z1, int c1,
		float x2, float y2, float z2, int c2,
		float x3, float y3, float z3, int c3
	) {
		vc.addVertex(mat, x0, y0, z0).setColor(c0);
		vc.addVertex(mat, x1, y1, z1).setColor(c1);
		vc.addVertex(mat, x2, y2, z2).setColor(c2);
		vc.addVertex(mat, x3, y3, z3).setColor(c3);

		vc.addVertex(mat, x3, y3, z3).setColor(c3);
		vc.addVertex(mat, x2, y2, z2).setColor(c2);
		vc.addVertex(mat, x1, y1, z1).setColor(c1);
		vc.addVertex(mat, x0, y0, z0).setColor(c0);
	}

	private static int withAlpha(int rgb, float alpha01) {
		int a = Math.clamp(Math.round(Math.clamp(alpha01, 0.0f, 1.0f) * 255.0f), 0, 255);
		return (a << 24) | (rgb & 0x00FFFFFF);
	}

	public static final double MAX_BLOCK_DECAL_RENDER_DIST_M = 120.0;

	private static int blockDecalHash(int bx, int by, int bz, int face) {
		int h = bx * 374761393 + by * 668265263 + bz * 2147483647 + face * 1442695041;
		h = (h ^ (h >>> 13)) * 1274126177;
		return h ^ (h >>> 16);
	}

	static int computeBlockDecalVariant(int bx, int by, int bz, int face) {
		return blockDecalHash(bx, by, bz, face) & 3;
	}

	static int computeBlockDecalRotSteps(int bx, int by, int bz, int face) {
		return (blockDecalHash(bx, by, bz, face) >>> 2) & 3;
	}

	static boolean computeBlockDecalFlipU(int bx, int by, int bz, int face) {
		return ((blockDecalHash(bx, by, bz, face) >>> 4) & 1) != 0;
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
		if (entry.kind() == DecalKind.TRACK_RUT) {
			// Track treads are rendered as smooth free-oriented fading TrackMark ribbons, not block-grid squares.
			return;
		}
		int face = entry.face();
		if (face < 0 || face >= 6) {
			return;
		}
		int[] b = entry.pos();
		double dxCam = (b[0] + 0.5) - cam.x;
		double dyCam = (b[1] + 0.5) - cam.y;
		double dzCam = (b[2] + 0.5) - cam.z;
		if (dxCam * dxCam + dyCam * dyCam + dzCam * dzCam > MAX_BLOCK_DECAL_RENDER_DIST_M * MAX_BLOCK_DECAL_RENDER_DIST_M) {
			return;
		}
		float[] fn = FACE_NORMALS[face];
		if (level != null) {
			BlockPos hostPos = new BlockPos(b[0], b[1], b[2]);
			BlockState hostState = level.getBlockState(hostPos);
			// Require a full visual face on the host block so decals never float beside fences, slabs, stairs, or panes.
			if (!Block.isFaceFull(hostState.getShape(level, hostPos), FACE_DIRECTIONS[face])) {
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

		int variant = computeBlockDecalVariant(b[0], b[1], b[2], face);
		int rotSteps = computeBlockDecalRotSteps(b[0], b[1], b[2], face);
		boolean flipU = computeBlockDecalFlipU(b[0], b[1], b[2], face);
		float[] uv = DecalTextureAtlas.uvBounds(entry.kind(), variant);
		float uLo = flipU ? uv[2] : uv[0];
		float uHi = flipU ? uv[0] : uv[2];
		float[] baseU = {uLo, uLo, uHi, uHi};
		float[] baseV = {uv[1], uv[3], uv[3], uv[1]};

		normMat.transform(norm.set(fn[0], fn[1], fn[2])).normalize();
		float baseX = (float) ((double) b[0] - cam.x) + fn[0] * DECAL_NORMAL_OFFSET_M;
		float baseY = (float) ((double) b[1] - cam.y) + fn[1] * DECAL_NORMAL_OFFSET_M;
		float baseZ = (float) ((double) b[2] - cam.z) + fn[2] * DECAL_NORMAL_OFFSET_M;

		float[][] corners = UNIT_FACE_CORNERS[face];
		for (int i = 0; i < 4; i++) {
			float[] c = corners[i];
			int uvIdx = (i + rotSteps) & 3;
			mat.transformPosition(vpos.set(baseX + c[0], baseY + c[1], baseZ + c[2]));
			vc.addVertex(
				vpos.x, vpos.y, vpos.z,
				color,
				baseU[uvIdx], baseV[uvIdx],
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
