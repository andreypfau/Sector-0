package com.sector0.client.render;

import com.mojang.blaze3d.pipeline.RenderPipeline;
import com.mojang.blaze3d.vertex.DefaultVertexFormat;
import com.mojang.blaze3d.vertex.PoseStack;
import com.mojang.blaze3d.vertex.VertexConsumer;
import com.mojang.renderpearl.api.pipeline.BlendFunction;
import com.mojang.renderpearl.api.pipeline.ColorTargetState;
import com.mojang.renderpearl.api.pipeline.CompareOp;
import com.mojang.renderpearl.api.pipeline.DepthStencilState;
import com.mojang.renderpearl.api.pipeline.PrimitiveTopology;
import com.sector0.client.input.OpticsState.FirstPersonOpticRole;
import com.sector0.client.model.GeoModel;
import com.sector0.client.model.GeoModel.BakedQuad;
import com.sector0.client.model.GeoModel.BakedVertex;
import com.sector0.client.model.GeoModel.GeoBone;
import com.sector0.client.model.TrackSplineSolver;
import com.sector0.client.model.TrackSplineSolver.TrackLinkPose;
import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.model.VehicleAssetRegistry.VehicleAssets;
import com.sector0.client.model.VehicleRigSolver;
import com.sector0.client.model.VehicleRigSolver.RigPose;
import com.sector0.client.model.VehicleSpec.WeaponDef;
import com.sector0.client.protocol.Sector0Flags;
import com.sector0.client.protocol.Sector0Messages.VehicleState;
import com.sector0.client.render.HeadlightProjector.LightQuad;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.ClientWorldState.ActiveProjectile;
import com.sector0.client.state.DetachedTurretSim;
import com.sector0.client.state.DetachedTurretSim.SolidBlockQuery;
import com.sector0.client.state.VehicleClientEntity;
import com.sector0.client.state.VehicleClientEntity.SnapshotBracket;
import com.sector0.client.vfx.Sector0VfxRenderer;
import java.util.EnumMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Objects;
import java.util.function.BooleanSupplier;
import java.util.function.IntFunction;
import java.util.function.IntPredicate;
import net.fabricmc.fabric.api.client.rendering.v1.level.LevelRenderContext;
import net.fabricmc.fabric.api.client.rendering.v1.level.LevelRenderEvents;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.renderer.OrderedSubmitNodeCollector;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.oit.OitStage;
import net.minecraft.client.renderer.pipeline.RenderPipelines;
import net.minecraft.client.renderer.rendertype.RenderSetup;
import net.minecraft.client.renderer.rendertype.RenderType;
import net.minecraft.client.renderer.rendertype.RenderTypes;
import net.minecraft.client.renderer.texture.OverlayTexture;
import net.minecraft.core.BlockPos;
import net.minecraft.util.LightCoordsUtil;
import net.minecraft.world.phys.Vec3;
import org.joml.Matrix3f;
import org.joml.Matrix4f;
import org.joml.Quaternionf;
import org.joml.Vector3f;

/**
 * Renders Sector-0 vehicles, conforming track links, emissive barrel heat overlays,
 * detached turrets, projectile tracers, and additive headlights via Minecraft 26.4
 * {@link LevelRenderEvents#COLLECT_SUBMITS}.
 */
public final class Sector0WorldRenderer {
	private static final float HEAT_BONE_SCALE = 1.015f;
	private static final float HEAT_NORMAL_PUSH_GEO = 0.03f;
	private static final float MIN_TRACER_TRAVELED_M = 0.12f;
	private static final int CHARRED_WRECK_TINT = 0xFF625B54;
	private static final int FLIR_WRECK_TINT = 0xFF787878;

	private static final EnumMap<OitStage, RenderPipeline> ADDITIVE_OIT_PIPELINES = new EnumMap<>(OitStage.class);
	private static volatile RenderPipeline additiveClassicPipeline;
	private static volatile RenderType additiveNoDepthQuads;
	private static volatile long currentFrameTimeNs;
	private static BooleanSupplier flirActiveSupplier = () -> false;
	private static IntFunction<FirstPersonOpticRole> firstPersonOpticRoleResolver = vehicleId -> FirstPersonOpticRole.NONE;
	private static Sector0VfxRenderer vfxRenderer;

	public record TracerSegment(
		double tailX, double tailY, double tailZ,
		double tipX, double tipY, double tipZ,
		float effectiveLenM,
		float coreHalfWidthM,
		float haloHalfWidthM
	) {
	}

	public static long updateFrameTimeNs() {
		long now = System.nanoTime();
		currentFrameTimeNs = now;
		return now;
	}

	public static long frameTimeNs() {
		long t = currentFrameTimeNs;
		return t != 0L ? t : System.nanoTime();
	}

	public static final class LevelSolidBlockQuery implements SolidBlockQuery {
		private final ClientLevel level;
		private final BlockPos.MutableBlockPos cursor = new BlockPos.MutableBlockPos();

		public LevelSolidBlockQuery(ClientLevel level) {
			this.level = Objects.requireNonNull(level, "level");
		}

		@Override
		public boolean isSolid(int x, int y, int z) {
			cursor.set(x, y, z);
			return !level.getBlockState(cursor).getCollisionShape(level, cursor).isEmpty();
		}
	}

	public record InterpolatedVehiclePose(
		double x,
		double y,
		double z,
		Quaternionf chassisRot,
		float[] leftOffsets,
		float[] rightOffsets,
		float leftTrackDist,
		float rightTrackDist,
		Map<String, Matrix4f> hullBones
	) {
		public double[] toWorldPoint(String boneName, float[] geoPos, float fallbackYOffsetM) {
			Vector3f local = new Vector3f(0.0f, fallbackYOffsetM, 0.0f);
			Matrix4f bone = boneName == null ? null : hullBones.get(boneName);
			if (bone != null && geoPos != null && geoPos.length == 3) {
				bone.transformPosition(local.set(geoPos));
			}
			Vector3f worldOff = chassisRot.transform(local, new Vector3f());
			return new double[] {x + worldOff.x, y + worldOff.y, z + worldOff.z};
		}

		public float[] toWorldDirection(String boneName, float[] geoDir) {
			Vector3f localDir = new Vector3f(0.0f, 0.0f, -1.0f);
			Matrix4f bone = boneName == null ? null : hullBones.get(boneName);
			if (bone != null && geoDir != null && geoDir.length == 3) {
				bone.transformDirection(localDir.set(geoDir));
			}
			Vector3f worldDir = chassisRot.transform(localDir, new Vector3f());
			if (worldDir.lengthSquared() > 1e-8f) {
				worldDir.normalize();
			} else {
				worldDir.set(0.0f, 0.0f, -1.0f);
			}
			return new float[] {worldDir.x, worldDir.y, worldDir.z};
		}
	}

	public static InterpolatedVehiclePose interpolatePose(
		VehicleClientEntity entity,
		VehicleAssets va
	) {
		return interpolatePoseNs(entity, va, frameTimeNs());
	}

	public static InterpolatedVehiclePose interpolatePose(
		VehicleClientEntity entity,
		VehicleAssets va,
		long nowMs
	) {
		long frameNs = currentFrameTimeNs != 0L ? currentFrameTimeNs : nowMs * 1_000_000L;
		return interpolatePoseNs(entity, va, frameNs);
	}

	public static InterpolatedVehiclePose interpolatePoseNs(
		VehicleClientEntity entity,
		VehicleAssets va,
		long frameTimeNs
	) {
		return interpolateBracket(entity, va, entity.sampleAtFrameNs(frameTimeNs), frameTimeNs);
	}

	private static InterpolatedVehiclePose interpolateBracket(
		VehicleClientEntity entity,
		VehicleAssets va,
		SnapshotBracket bracket,
		long frameTimeNs
	) {
		VehicleState prev = bracket.prev();
		VehicleState curr = bracket.next();
		float alpha = bracket.alpha();

		double vx = InterpolationMath.lerp(prev.pos()[0], curr.pos()[0], alpha);
		double vy = InterpolationMath.lerp(prev.pos()[1], curr.pos()[1], alpha);
		double vz = InterpolationMath.lerp(prev.pos()[2], curr.pos()[2], alpha);

		Quaternionf chassisRot = InterpolationMath.chassisRotationYXZ(prev.yawRad(), prev.pitchRad(), prev.rollRad())
			.slerp(InterpolationMath.chassisRotationYXZ(curr.yawRad(), curr.pitchRad(), curr.rollRad()), alpha);

		float turretYaw = InterpolationMath.lerpAngleRad(prev.turretYawRad(), curr.turretYawRad(), alpha);
		float turretPitch = InterpolationMath.lerpAngleRad(prev.turretPitchRad(), curr.turretPitchRad(), alpha);
		float rcwsYaw = InterpolationMath.lerpAngleRad(prev.rcwsYawRad(), curr.rcwsYawRad(), alpha);
		float rcwsPitch = InterpolationMath.lerpAngleRad(prev.rcwsPitchRad(), curr.rcwsPitchRad(), alpha);

		float[] leftOffsets = lerpFloatArray(prev.leftWheelOffsets(), curr.leftWheelOffsets(), alpha);
		float[] rightOffsets = lerpFloatArray(prev.rightWheelOffsets(), curr.rightWheelOffsets(), alpha);
		float leftTrackDist = InterpolationMath.lerp(prev.leftTrackDistance(), curr.leftTrackDistance(), alpha);
		float rightTrackDist = InterpolationMath.lerp(prev.rightTrackDistance(), curr.rightTrackDistance(), alpha);
		float barrelRecoilU = entity.barrelRecoilOffsetU(frameTimeNs);
		float rcwsRecoilU = entity.rcwsRecoilOffsetU(frameTimeNs);

		RigPose rigPose = new RigPose(
			turretYaw, turretPitch, rcwsYaw, rcwsPitch,
			leftOffsets, rightOffsets, leftTrackDist, rightTrackDist,
			entity.isTurretDetached(), barrelRecoilU, rcwsRecoilU
		);
		Map<String, Matrix4f> hullBones = VehicleRigSolver.solveHullLocalBones(va.geo(), va.spec(), rigPose);
		return new InterpolatedVehiclePose(
			vx, vy, vz, chassisRot, leftOffsets, rightOffsets, leftTrackDist, rightTrackDist, hullBones
		);
	}

	private Sector0WorldRenderer() {
	}

	public static void setFlirActiveSupplier(BooleanSupplier supplier) {
		flirActiveSupplier = Objects.requireNonNull(supplier, "supplier");
	}

	public static void setFirstPersonOpticRoleResolver(IntFunction<FirstPersonOpticRole> resolver) {
		firstPersonOpticRoleResolver = Objects.requireNonNull(resolver, "resolver");
	}

	public static void setGunnerFirstPersonPredicate(IntPredicate predicate) {
		Objects.requireNonNull(predicate, "predicate");
		firstPersonOpticRoleResolver = vehicleId ->
			predicate.test(vehicleId) ? FirstPersonOpticRole.GUNNER : FirstPersonOpticRole.NONE;
	}

	public static void setVfxRenderer(Sector0VfxRenderer renderer) {
		vfxRenderer = Objects.requireNonNull(renderer, "renderer");
	}

	public static void register(ClientWorldState worldState, VehicleAssetRegistry assets) {
		Objects.requireNonNull(worldState, "worldState");
		Objects.requireNonNull(assets, "assets");
		LevelRenderEvents.COLLECT_SUBMITS.register(ctx -> renderWorld(ctx, worldState, assets));
	}

	private static void renderWorld(
		LevelRenderContext ctx,
		ClientWorldState worldState,
		VehicleAssetRegistry assets
	) {
		var vehicles = worldState.vehicles();
		List<ActiveProjectile> projectiles = worldState.projectiles();
		Vec3 cam = ctx.levelState().cameraRenderState.pos;
		float partialTick = Math.clamp(ctx.levelState().worldPartialTicks, 0.0f, 1.0f);
		long frameNs = frameTimeNs();
		boolean flirActive = flirActiveSupplier.getAsBoolean();
		ClientLevel level = Minecraft.getInstance().level;

		PoseStack poseStack = ctx.poseStack();
		SubmitNodeCollector collector = ctx.submitNodeCollector();
		OrderedSubmitNodeCollector translucentOrder = collector.order(1);

		if (vfxRenderer != null) {
			vfxRenderer.render(poseStack, collector, translucentOrder, worldState, cam, partialTick, flirActive, level);
		}
		if (vehicles.isEmpty() && projectiles.isEmpty()) {
			return;
		}
		SolidBlockQuery solidQuery = level != null ? new LevelSolidBlockQuery(level) : (x, y, z) -> false;

		for (VehicleClientEntity entity : vehicles) {
			VehicleAssets va = assets.get(entity.specId());
			SnapshotBracket bracket = entity.sampleAtFrameNs(frameNs);
			VehicleState prev = bracket.prev();
			VehicleState curr = bracket.next();
			float alpha = bracket.alpha();
			InterpolatedVehiclePose interp = interpolateBracket(entity, va, bracket, frameNs);
			double vx = interp.x();
			double vy = interp.y();
			double vz = interp.z();
			Quaternionf chassisRot = interp.chassisRot();
			Map<String, Matrix4f> hullBones = interp.hullBones();

			List<TrackLinkPose> leftLinks = entity.isTrackDestroyed(false)
				? TrackSplineSolver.solveBroken(va.spec().tracksLeft(), interp.leftOffsets())
				: TrackSplineSolver.solve(va.spec().tracksLeft(), interp.leftOffsets(), interp.leftTrackDist());
			List<TrackLinkPose> rightLinks = entity.isTrackDestroyed(true)
				? TrackSplineSolver.solveBroken(va.spec().tracksRight(), interp.rightOffsets())
				: TrackSplineSolver.solve(va.spec().tracksRight(), interp.rightOffsets(), interp.rightTrackDist());
			int vehicleLight = flirActive ? LightCoordsUtil.FULL_BRIGHT : sampleWorldLight(level, vx, vy + 1.0, vz);
			int vehicleTint = entity.isKnockedOut()
				? (flirActive ? FLIR_WRECK_TINT : CHARRED_WRECK_TINT)
				: 0xFFFFFFFF;
			float dirtLevel = (!flirActive && !entity.isKnockedOut()) ? entity.dirtLevel() : 0.0f;
			int dirtTintRgb = entity.dirtTintRgb();
			int dirtSeed = entity.vehicleId() * 0x45D9F3B;
			FirstPersonOpticRole activeOpticRole = firstPersonOpticRoleResolver.apply(entity.vehicleId());
			if (activeOpticRole == null) {
				activeOpticRole = FirstPersonOpticRole.NONE;
			}
			final FirstPersonOpticRole cullRole = activeOpticRole;
			float unitsPerMeter = va.spec().unitsPerMeter();

			poseStack.pushPose();
			poseStack.translate(vx - cam.x, vy - cam.y, vz - cam.z);
			poseStack.rotate(chassisRot);

			collector.submitCustomGeometry(
				poseStack,
				RenderTypes.entityCutoutCull(va.textureId()),
				(pose, vc) -> {
					emitBones(pose, vc, va.geo(), hullBones, unitsPerMeter, vehicleLight, vehicleTint, dirtLevel, dirtTintRgb, dirtSeed, cullRole);
					emitTrackLinks(pose, vc, va.leftLinkQuads(), leftLinks, unitsPerMeter, vehicleLight, vehicleTint, dirtLevel, dirtTintRgb, dirtSeed ^ 0x1A2B3C4D);
					emitTrackLinks(pose, vc, va.rightLinkQuads(), rightLinks, unitsPerMeter, vehicleLight, vehicleTint, dirtLevel, dirtTintRgb, dirtSeed ^ 0x5E6F7A8B);
				}
			);

			submitHeatOverlays(
				poseStack, translucentOrder, va, hullBones, prev.barrelHeat(), curr.barrelHeat(), alpha, cullRole
			);
			poseStack.popPose();

			entity.detachedTurretSim().ifPresent(turret -> submitDetachedTurret(
				poseStack, collector, translucentOrder, va, turret, prev.barrelHeat(), curr.barrelHeat(), alpha,
				partialTick, cam, flirActive, level
			));

			if ((curr.flags() & Sector0Flags.FLAG_HEADLIGHTS) != 0 && !va.spec().headlights().isEmpty()) {
				List<LightQuad> lightQuads = HeadlightProjector.project(
					va.spec().headlights(), hullBones, vx, vy, vz, chassisRot,
					cam.x, cam.y, cam.z, solidQuery
				);
				if (!lightQuads.isEmpty()) {
					translucentOrder.submitCustomGeometry(poseStack, additiveNoDepthQuads(), (pose, vc) -> {
						Matrix4f mat = pose.pose();
						for (LightQuad q : lightQuads) {
							vc.addVertex(mat, q.x0(), q.y0(), q.z0()).setColor(q.c0());
							vc.addVertex(mat, q.x1(), q.y1(), q.z1()).setColor(q.c1());
							vc.addVertex(mat, q.x2(), q.y2(), q.z2()).setColor(q.c2());
							vc.addVertex(mat, q.x3(), q.y3(), q.z3()).setColor(q.c3());
						}
					});
				}
			}
		}

		if (!projectiles.isEmpty()) {
			translucentOrder.submitCustomGeometry(poseStack, additiveNoDepthQuads(), (pose, vc) -> {
				Matrix4f mat = pose.pose();
				for (ActiveProjectile p : projectiles) {
					emitTracer(mat, vc, p, partialTick, cam);
				}
			});
		}
	}

	private static void submitDetachedTurret(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		OrderedSubmitNodeCollector translucentOrder,
		VehicleAssets va,
		DetachedTurretSim turret,
		float[] prevHeat,
		float[] currHeat,
		float stateAlpha,
		float partialTick,
		Vec3 cam,
		boolean flirActive,
		ClientLevel level
	) {
		double tx = InterpolationMath.lerp(turret.prevX(), turret.x(), partialTick);
		double ty = InterpolationMath.lerp(turret.prevY(), turret.y(), partialTick);
		double tz = InterpolationMath.lerp(turret.prevZ(), turret.z(), partialTick);
		Quaternionf rot = turret.prevRotation().slerp(turret.rotation(), partialTick, new Quaternionf());
		int light = flirActive ? LightCoordsUtil.FULL_BRIGHT : sampleWorldLight(level, tx, ty + 0.5, tz);
		int tint = flirActive ? FLIR_WRECK_TINT : CHARRED_WRECK_TINT;
		Map<String, Matrix4f> turretBones = VehicleRigSolver.solveDetachedTurretSubtree(va.geo(), va.spec());
		if (turretBones.isEmpty()) {
			return;
		}
		float unitsPerMeter = va.spec().unitsPerMeter();

		poseStack.pushPose();
		poseStack.translate(tx - cam.x, ty - cam.y, tz - cam.z);
		poseStack.rotate(rot);

		collector.submitCustomGeometry(
			poseStack,
			RenderTypes.entityCutoutCull(va.textureId()),
			(pose, vc) -> emitBones(pose, vc, va.geo(), turretBones, unitsPerMeter, light, tint, 0.0f, 0, 0, FirstPersonOpticRole.NONE)
		);
		submitHeatOverlays(poseStack, translucentOrder, va, turretBones, prevHeat, currHeat, stateAlpha, FirstPersonOpticRole.NONE);
		poseStack.popPose();
	}

	private static void submitHeatOverlays(
		PoseStack poseStack,
		OrderedSubmitNodeCollector translucentOrder,
		VehicleAssets va,
		Map<String, Matrix4f> bones,
		float[] prevHeat,
		float[] currHeat,
		float alpha,
		FirstPersonOpticRole opticRole
	) {
		List<WeaponDef> weapons = va.spec().weapons();
		for (int i = 0; i < weapons.size(); i++) {
			WeaponDef weapon = weapons.get(i);
			String heatBoneName = weapon.heatBone();
			if (heatBoneName == null) {
				continue;
			}
			if (shouldCullBoneForFirstPersonOptic(va.geo(), heatBoneName, opticRole)) {
				continue;
			}
			Matrix4f boneHullMat = bones.get(heatBoneName);
			if (boneHullMat == null) {
				continue;
			}
			float hp = i < prevHeat.length ? prevHeat[i] : 0.0f;
			float hc = i < currHeat.length ? currHeat[i] : 0.0f;
			float heat = InterpolationMath.lerp(hp, hc, alpha);
			if (ThermalGlowColor.glowAlpha(heat) <= 0.0f) {
				continue;
			}
			GeoBone bone = va.geo().findBone(heatBoneName).orElse(null);
			if (bone == null || bone.quads().isEmpty()) {
				continue;
			}
			translucentOrder.submitCustomGeometry(
				poseStack,
				additiveNoDepthQuads(),
				(pose, vc) -> emitInflatedHeatBone(pose, vc, bone, boneHullMat, heat)
			);
		}
	}

	static boolean shouldCullBoneForGunnerFirstPerson(GeoModel geo, String boneName) {
		return shouldCullBoneForFirstPersonOptic(geo, boneName, FirstPersonOpticRole.GUNNER);
	}

	static boolean shouldCullBoneForFirstPersonOptic(GeoModel geo, String boneName, FirstPersonOpticRole opticRole) {
		if (boneName == null || opticRole == null || opticRole == FirstPersonOpticRole.NONE) {
			return false;
		}
		return switch (opticRole) {
			case NONE -> false;
			case GUNNER -> isTurretInteriorOrBarrelBone(geo, boneName);
			case COMMANDER -> isTurretInteriorOrBarrelBone(geo, boneName)
				|| isBoneOrDescendant(geo, boneName, "commander_sight")
				|| isRcwsBone(geo, boneName);
			case RCWS -> isRcwsBone(geo, boneName);
		};
	}

	private static boolean isTurretInteriorOrBarrelBone(GeoModel geo, String boneName) {
		if ("turret".equals(boneName)
			|| "turret_shell".equals(boneName)
			|| "gun_mantlet".equals(boneName)
			|| "barrel".equals(boneName)
			|| "cheek_left".equals(boneName)
			|| "cheek_right".equals(boneName)
			|| "turret_bustle".equals(boneName)
			|| "bustle".equals(boneName)
			|| "turret_roof".equals(boneName)
			|| "turret_top".equals(boneName)) {
			return true;
		}
		return hasAncestor(geo, boneName, "turret_shell")
			|| hasAncestor(geo, boneName, "gun_mantlet")
			|| hasAncestor(geo, boneName, "barrel");
	}

	private static boolean isRcwsBone(GeoModel geo, String boneName) {
		if ("rcws_mount".equals(boneName)
			|| "rcws_base".equals(boneName)
			|| "rcws_gun".equals(boneName)) {
			return true;
		}
		return hasAncestor(geo, boneName, "rcws_mount")
			|| hasAncestor(geo, boneName, "rcws_base")
			|| hasAncestor(geo, boneName, "rcws_gun");
	}

	private static boolean isBoneOrDescendant(GeoModel geo, String boneName, String ancestorName) {
		return ancestorName.equals(boneName) || hasAncestor(geo, boneName, ancestorName);
	}

	private static boolean hasAncestor(GeoModel geo, String boneName, String ancestorName) {
		if (geo == null) {
			return false;
		}
		int idx = geo.boneIndex(boneName);
		int maxDepth = geo.bones().size();
		for (int depth = 0; depth < maxDepth && idx >= 0; depth++) {
			String parent = geo.bones().get(idx).parent();
			if (parent == null) {
				return false;
			}
			if (ancestorName.equals(parent)) {
				return true;
			}
			idx = geo.boneIndex(parent);
		}
		return false;
	}

	/**
	 * Blends a lower-tank cube/link ARGB tint chaotically toward {@code dirtTintRgb} based on geo height
	 * ({@code hFactor = clamp((24 - geoMidY) / 22, 0, 1)}) and a deterministic spatial/cube hash ({@code 0.25..1.0}).
	 */
	static int computeChaoticDirtTint(
		int baseTintArgb,
		float dirtLevel,
		int dirtTintRgb,
		float geoMidX,
		float geoMidY,
		float geoMidZ,
		int seedHash
	) {
		if (!Float.isFinite(dirtLevel) || dirtLevel <= 0.02f) {
			return baseTintArgb;
		}
		float hFactor = Math.clamp((24.0f - geoMidY) / 22.0f, 0.0f, 1.0f);
		if (hFactor <= 0.001f) {
			return baseTintArgb;
		}
		int qx = (int) Math.floor(geoMidX * 0.22f);
		int qy = (int) Math.floor(geoMidY * 0.35f);
		int qz = (int) Math.floor(geoMidZ * 0.22f);
		int h = seedHash ^ (qx * 374761393) ^ (qy * 668265263) ^ (qz * 1442695041);
		h = (h ^ (h >>> 13)) * 1274126177;
		h = h ^ (h >>> 16);
		float hash01 = (h & 0xFFFF) / 65535.0f;
		float hashWeight = 0.25f + 0.75f * hash01;
		float patchBlend = Math.clamp(dirtLevel * hFactor * hashWeight * 0.72f, 0.0f, 0.72f);
		if (patchBlend <= 0.004f) {
			return baseTintArgb;
		}
		int a = baseTintArgb & 0xFF000000;
		int br = (baseTintArgb >>> 16) & 0xFF;
		int bg = (baseTintArgb >>> 8) & 0xFF;
		int bb = baseTintArgb & 0xFF;
		int dr = (dirtTintRgb >>> 16) & 0xFF;
		int dg = (dirtTintRgb >>> 8) & 0xFF;
		int db = dirtTintRgb & 0xFF;
		int r = Math.clamp(Math.round(br + (dr - br) * patchBlend), 0, 255);
		int g = Math.clamp(Math.round(bg + (dg - bg) * patchBlend), 0, 255);
		int b = Math.clamp(Math.round(bb + (db - bb) * patchBlend), 0, 255);
		return a | (r << 16) | (g << 8) | b;
	}

	private static void emitBones(
		PoseStack.Pose pose,
		VertexConsumer vc,
		GeoModel geo,
		Map<String, Matrix4f> boneMats,
		float unitsPerMeter,
		int packedLight,
		int tintArgb,
		float dirtLevel,
		int dirtTintRgb,
		int dirtSeed,
		FirstPersonOpticRole opticRole
	) {
		Matrix4f basePose = pose.pose();
		Matrix3f baseNormal = pose.normal();
		Matrix4f worldMat = new Matrix4f();
		Matrix3f normalMat = new Matrix3f();
		Matrix3f boneRot = new Matrix3f();
		Vector3f pos = new Vector3f();
		Vector3f norm = new Vector3f();
		boolean applyDirt = dirtLevel > 0.02f;

		for (GeoBone bone : geo.bones()) {
			if (shouldCullBoneForFirstPersonOptic(geo, bone.name(), opticRole)) {
				continue;
			}
			Matrix4f boneHullMat = boneMats.get(bone.name());
			if (boneHullMat == null || bone.quads().isEmpty()) {
				continue;
			}
			worldMat.set(basePose).mul(boneHullMat);
			// boneHullMat = diag(-1/u, 1/u, 1/u) * M_geo is conformal with factor 1/u; scaling by u yields unit orthogonal normals.
			boneRot.set(boneHullMat);
			normalMat.set(baseNormal).mul(boneRot).scale(unitsPerMeter);
			if (applyDirt) {
				int boneSeed = dirtSeed ^ (bone.name().hashCode() * 0x9E3779B9);
				emitQuadsWithDirt(vc, bone.quads(), worldMat, normalMat, packedLight, tintArgb, dirtLevel, dirtTintRgb, boneSeed, pos, norm);
			} else {
				emitQuads(vc, bone.quads(), worldMat, normalMat, packedLight, tintArgb, pos, norm);
			}
		}
	}

	private static void emitTrackLinks(
		PoseStack.Pose pose,
		VertexConsumer vc,
		List<BakedQuad> linkQuads,
		List<TrackLinkPose> poses,
		float unitsPerMeter,
		int packedLight,
		int tintArgb,
		float dirtLevel,
		int dirtTintRgb,
		int dirtSeed
	) {
		if (linkQuads.isEmpty() || poses.isEmpty()) {
			return;
		}
		float invU = 1.0f / unitsPerMeter;
		Matrix4f basePose = pose.pose();
		Matrix3f baseNormal = pose.normal();
		Matrix4f worldMat = new Matrix4f();
		Matrix3f normalMat = new Matrix3f();
		Vector3f pos = new Vector3f();
		Vector3f norm = new Vector3f();
		boolean applyDirt = dirtLevel > 0.02f;

		for (int i = 0; i < poses.size(); i++) {
			TrackLinkPose lp = poses.get(i);
			worldMat.set(basePose).scale(-invU, invU, invU).translate(lp.x(), lp.y(), lp.z()).rotateX(lp.pitchRad());
			normalMat.set(baseNormal).scale(-1.0f, 1.0f, 1.0f).rotateX(lp.pitchRad());
			int linkTint = applyDirt
				? computeChaoticDirtTint(tintArgb, dirtLevel, dirtTintRgb, lp.x(), lp.y(), lp.z(), dirtSeed + i * 31)
				: tintArgb;
			emitQuads(vc, linkQuads, worldMat, normalMat, packedLight, linkTint, pos, norm);
		}
	}

	private static void emitQuadsWithDirt(
		VertexConsumer vc,
		List<BakedQuad> quads,
		Matrix4f worldMat,
		Matrix3f normalMat,
		int packedLight,
		int baseTintArgb,
		float dirtLevel,
		int dirtTintRgb,
		int boneSeed,
		Vector3f pos,
		Vector3f norm
	) {
		for (int i = 0; i < quads.size(); i++) {
			BakedQuad q = quads.get(i);
			float midX = 0.25f * (q.v0().x() + q.v1().x() + q.v2().x() + q.v3().x());
			float midY = 0.25f * (q.v0().y() + q.v1().y() + q.v2().y() + q.v3().y());
			float midZ = 0.25f * (q.v0().z() + q.v1().z() + q.v2().z() + q.v3().z());
			int quadTint = computeChaoticDirtTint(
				baseTintArgb, dirtLevel, dirtTintRgb, midX, midY, midZ, boneSeed ^ ((i / 6) * 0x27D4EB2D)
			);
			normalMat.transform(norm.set(q.nx(), q.ny(), q.nz()));
			if (norm.lengthSquared() > 1e-8f) {
				norm.normalize();
			} else {
				norm.set(0.0f, 1.0f, 0.0f);
			}
			emitVertex(vc, worldMat, q.v0(), packedLight, quadTint, norm, pos);
			emitVertex(vc, worldMat, q.v1(), packedLight, quadTint, norm, pos);
			emitVertex(vc, worldMat, q.v2(), packedLight, quadTint, norm, pos);
			emitVertex(vc, worldMat, q.v3(), packedLight, quadTint, norm, pos);
		}
	}

	private static void emitQuads(
		VertexConsumer vc,
		List<BakedQuad> quads,
		Matrix4f worldMat,
		Matrix3f normalMat,
		int packedLight,
		int tintArgb,
		Vector3f pos,
		Vector3f norm
	) {
		for (BakedQuad q : quads) {
			normalMat.transform(norm.set(q.nx(), q.ny(), q.nz()));
			if (norm.lengthSquared() > 1e-8f) {
				norm.normalize();
			} else {
				norm.set(0.0f, 1.0f, 0.0f);
			}
			emitVertex(vc, worldMat, q.v0(), packedLight, tintArgb, norm, pos);
			emitVertex(vc, worldMat, q.v1(), packedLight, tintArgb, norm, pos);
			emitVertex(vc, worldMat, q.v2(), packedLight, tintArgb, norm, pos);
			emitVertex(vc, worldMat, q.v3(), packedLight, tintArgb, norm, pos);
		}
	}

	private static void emitVertex(
		VertexConsumer vc,
		Matrix4f worldMat,
		BakedVertex v,
		int packedLight,
		int tintArgb,
		Vector3f norm,
		Vector3f pos
	) {
		worldMat.transformPosition(pos.set(v.x(), v.y(), v.z()));
		vc.addVertex(
			pos.x, pos.y, pos.z,
			tintArgb,
			v.u(), v.v(),
			OverlayTexture.NO_OVERLAY,
			packedLight,
			norm.x, norm.y, norm.z
		);
	}

	private static void emitInflatedHeatBone(
		PoseStack.Pose pose,
		VertexConsumer vc,
		GeoBone bone,
		Matrix4f boneHullMat,
		float baseHeat
	) {
		List<BakedQuad> quads = bone.quads();
		float minX = Float.POSITIVE_INFINITY, minY = Float.POSITIVE_INFINITY, minZ = Float.POSITIVE_INFINITY;
		float maxX = Float.NEGATIVE_INFINITY, maxY = Float.NEGATIVE_INFINITY, maxZ = Float.NEGATIVE_INFINITY;
		for (BakedQuad q : quads) {
			for (BakedVertex v : q.vertices()) {
				minX = Math.min(minX, v.x());
				minY = Math.min(minY, v.y());
				minZ = Math.min(minZ, v.z());
				maxX = Math.max(maxX, v.x());
				maxY = Math.max(maxY, v.y());
				maxZ = Math.max(maxZ, v.z());
			}
		}
		float cx = 0.5f * (minX + maxX);
		float cy = 0.5f * (minY + maxY);
		float cz = 0.5f * (minZ + maxZ);
		float invSpanZ = 1.0f / Math.max(maxZ - minZ, 1e-3f);

		Matrix4f worldMat = new Matrix4f(pose.pose()).mul(boneHullMat);
		Vector3f pos = new Vector3f();
		for (BakedQuad q : quads) {
			emitInflatedVertex(vc, worldMat, q.v0(), q.nx(), q.ny(), q.nz(), cx, cy, cz, maxZ, invSpanZ, baseHeat, pos);
			emitInflatedVertex(vc, worldMat, q.v1(), q.nx(), q.ny(), q.nz(), cx, cy, cz, maxZ, invSpanZ, baseHeat, pos);
			emitInflatedVertex(vc, worldMat, q.v2(), q.nx(), q.ny(), q.nz(), cx, cy, cz, maxZ, invSpanZ, baseHeat, pos);
			emitInflatedVertex(vc, worldMat, q.v3(), q.nx(), q.ny(), q.nz(), cx, cy, cz, maxZ, invSpanZ, baseHeat, pos);
		}
	}

	private static void emitInflatedVertex(
		VertexConsumer vc,
		Matrix4f worldMat,
		BakedVertex v,
		float nx, float ny, float nz,
		float cx, float cy, float cz,
		float maxZ, float invSpanZ,
		float baseHeat,
		Vector3f pos
	) {
		float alongBore01 = Math.clamp((maxZ - v.z()) * invSpanZ, 0.0f, 1.0f);
		int argb = ThermalGlowColor.glowArgb(ThermalGlowColor.longitudinalBarrelHeat(baseHeat, alongBore01));
		float x = cx + (v.x() - cx) * HEAT_BONE_SCALE + nx * HEAT_NORMAL_PUSH_GEO;
		float y = cy + (v.y() - cy) * HEAT_BONE_SCALE + ny * HEAT_NORMAL_PUSH_GEO;
		float z = cz + (v.z() - cz) * HEAT_BONE_SCALE + nz * HEAT_NORMAL_PUSH_GEO;
		worldMat.transformPosition(pos.set(x, y, z));
		vc.addVertex(pos.x, pos.y, pos.z).setColor(argb);
	}

	/**
	 * Computes a strictly forward-only tracer segment between {@code origin} and interpolated {@code tip}.
	 * Returns {@code null} until clear of the muzzle ({@code >= 0.12 m}); tail never extends behind {@code origin}.
	 */
	public static TracerSegment computeTracerSegment(
		double originX, double originY, double originZ,
		double tipX, double tipY, double tipZ,
		float vx, float vy, float vz,
		float caliberMm
	) {
		float speedSq = vx * vx + vy * vy + vz * vz;
		if (!Float.isFinite(speedSq) || speedSq < 1e-4f) {
			return null;
		}
		float speed = (float) Math.sqrt(speedSq);
		float dirX = vx / speed;
		float dirY = vy / speed;
		float dirZ = vz / speed;

		double dx = tipX - originX;
		double dy = tipY - originY;
		double dz = tipZ - originZ;
		double traveled = Math.sqrt(dx * dx + dy * dy + dz * dz);
		double forwardDist = dx * dirX + dy * dirY + dz * dirZ;
		if (!Double.isFinite(traveled) || traveled < MIN_TRACER_TRAVELED_M || forwardDist < MIN_TRACER_TRAVELED_M) {
			return null;
		}

		float safeCaliber = Float.isFinite(caliberMm) && caliberMm > 0.0f ? caliberMm : 12.7f;
		float desiredLen = safeCaliber >= 40.0f
			? Math.clamp(speed * 0.035f, 1.5f, 12.0f)
			: Math.clamp(speed * 0.0085f, 2.2f, 6.8f);
		float effectiveLen = (float) Math.min(desiredLen, Math.min(traveled, forwardDist));
		if (effectiveLen < MIN_TRACER_TRAVELED_M) {
			return null;
		}

		double tailX = tipX - dirX * effectiveLen;
		double tailY = tipY - dirY * effectiveLen;
		double tailZ = tipZ - dirZ * effectiveLen;
		float coreHw;
		float haloHw;
		if (safeCaliber >= 90.0f) {
			coreHw = 0.058f;
			haloHw = 0.185f;
		} else if (safeCaliber >= 40.0f) {
			coreHw = 0.042f;
			haloHw = 0.130f;
		} else if (safeCaliber >= 10.0f) {
			coreHw = 0.026f;
			haloHw = 0.082f;
		} else {
			coreHw = 0.021f;
			haloHw = 0.066f;
		}
		return new TracerSegment(tailX, tailY, tailZ, tipX, tipY, tipZ, effectiveLen, coreHw, haloHw);
	}

	private static void emitTracer(
		Matrix4f mat,
		VertexConsumer vc,
		ActiveProjectile p,
		float partialTick,
		Vec3 cam
	) {
		float[] vel = p.velocity();
		double tipWx = InterpolationMath.lerp(p.prevX(), p.x(), partialTick);
		double tipWy = InterpolationMath.lerp(p.prevY(), p.y(), partialTick);
		double tipWz = InterpolationMath.lerp(p.prevZ(), p.z(), partialTick);

		TracerSegment seg = computeTracerSegment(
			p.originX(), p.originY(), p.originZ(),
			tipWx, tipWy, tipWz,
			vel[0], vel[1], vel[2],
			p.caliberMm()
		);
		if (seg == null) {
			return;
		}

		emitDualLayerTracer(
			mat, vc,
			(float) (seg.tailX() - cam.x), (float) (seg.tailY() - cam.y), (float) (seg.tailZ() - cam.z),
			(float) (seg.tipX() - cam.x), (float) (seg.tipY() - cam.y), (float) (seg.tipZ() - cam.z),
			seg.coreHalfWidthM(), seg.haloHalfWidthM(),
			p.caliberMm(), p.shellId(), 1.0f
		);
	}

	/**
	 * Emits a dual-layer additive tracer (hot inner needle core + wider caliber-colored luminous bloom halo)
	 * strictly between {@code (tailX, tailY, tailZ)} and {@code (tipX, tipY, tipZ)}.
	 */
	public static void emitDualLayerTracer(
		Matrix4f mat,
		VertexConsumer vc,
		float tailX, float tailY, float tailZ,
		float tipX, float tipY, float tipZ,
		float coreHw,
		float haloHw,
		float caliberMm,
		String shellId,
		float alphaScale
	) {
		float clampedAlpha = Math.clamp(alphaScale, 0.0f, 1.0f);
		if (clampedAlpha <= 0.01f) {
			return;
		}
		Vector3f dir = new Vector3f(tipX - tailX, tipY - tailY, tipZ - tailZ);
		if (dir.lengthSquared() < 1e-6f) {
			return;
		}
		dir.normalize();
		Vector3f refUp = Math.abs(dir.y) > 0.95f ? new Vector3f(0.0f, 0.0f, 1.0f) : new Vector3f(0.0f, 1.0f, 0.0f);
		Vector3f right = dir.cross(refUp, new Vector3f()).normalize();
		Vector3f up = right.cross(dir, new Vector3f()).normalize();

		int coreTip;
		int coreTail;
		int haloTip;
		int haloTail;
		String lowerId = shellId == null ? "" : shellId.toLowerCase(Locale.ROOT);
		boolean isHeatOrHe = lowerId.contains("heat") || lowerId.contains("_he")
			|| lowerId.contains("m830") || lowerId.contains("m908");
		if (caliberMm >= 90.0f) {
			if (isHeatOrHe) {
				coreTip = scaleAlpha(0xFFFFF8D8, clampedAlpha);
				coreTail = scaleAlpha(0x56FF9224, clampedAlpha);
				haloTip = scaleAlpha(0xEEFF6C18, clampedAlpha);
				haloTail = 0x00D82408;
			} else {
				coreTip = scaleAlpha(0xFFFFFFFF, clampedAlpha);
				coreTail = scaleAlpha(0x62FFE890, clampedAlpha);
				haloTip = scaleAlpha(0xEEFFC446, clampedAlpha);
				haloTail = 0x00FF7014;
			}
		} else if (caliberMm >= 40.0f) {
			coreTip = scaleAlpha(0xFFFFF6D6, clampedAlpha);
			coreTail = scaleAlpha(0x4AFFA430, clampedAlpha);
			haloTip = scaleAlpha(0xE0FF8C24, clampedAlpha);
			haloTail = 0x00D83808;
		} else {
			// Crisp glowing white-yellow / warm golden-amber MG tracer bolts for high daylight readability.
			coreTip = scaleAlpha(0xFFFFFFFF, clampedAlpha);
			coreTail = scaleAlpha(0x58FFE89C, clampedAlpha);
			haloTip = scaleAlpha(0xEAFFC94A, clampedAlpha);
			haloTail = 0x00FF7414;
		}

		// Layer 1: wider luminous outer bloom halo fading cleanly to 0x00 at tail.
		emitTaperedTube(mat, vc, tailX, tailY, tailZ, tipX, tipY, tipZ, right, up, haloHw, haloHw * 0.40f, haloTip, haloTail);
		// Layer 2: blazing hot inner needle core.
		emitTaperedTube(mat, vc, tailX, tailY, tailZ, tipX, tipY, tipZ, right, up, coreHw, coreHw * 0.34f, coreTip, coreTail);
		// Layer 3: incandescent projectile head flare bulb so 120mm shells read unmistakably in mid-air flight.
		if (caliberMm >= 40.0f) {
			float flareR = haloHw * 1.45f;
			float flareL = haloHw * 2.1f;
			int flareCenter = scaleAlpha(0xFFFFFFFF, clampedAlpha);
			int flareEdge = scaleAlpha(haloTip & 0x00FFFFFF, clampedAlpha * 0.08f);
			emitFlareDiamond(mat, vc, tipX, tipY, tipZ, dir, right, flareL, flareR, flareCenter, flareEdge);
			emitFlareDiamond(mat, vc, tipX, tipY, tipZ, dir, up, flareL, flareR, flareCenter, flareEdge);
		}
	}

	private static void emitFlareDiamond(
		Matrix4f mat,
		VertexConsumer vc,
		float cx, float cy, float cz,
		Vector3f along,
		Vector3f side,
		float halfLen,
		float halfRad,
		int centerColor,
		int edgeColor
	) {
		float fx = cx + along.x * halfLen, fy = cy + along.y * halfLen, fz = cz + along.z * halfLen;
		float bx = cx - along.x * halfLen, by = cy - along.y * halfLen, bz = cz - along.z * halfLen;
		float px = cx + side.x * halfRad, py = cy + side.y * halfRad, pz = cz + side.z * halfRad;
		float nx = cx - side.x * halfRad, ny = cy - side.y * halfRad, nz = cz - side.z * halfRad;

		vc.addVertex(mat, fx, fy, fz).setColor(edgeColor);
		vc.addVertex(mat, px, py, pz).setColor(centerColor);
		vc.addVertex(mat, bx, by, bz).setColor(edgeColor);
		vc.addVertex(mat, nx, ny, nz).setColor(centerColor);

		vc.addVertex(mat, nx, ny, nz).setColor(centerColor);
		vc.addVertex(mat, bx, by, bz).setColor(edgeColor);
		vc.addVertex(mat, px, py, pz).setColor(centerColor);
		vc.addVertex(mat, fx, fy, fz).setColor(edgeColor);
	}

	private static void emitTaperedTube(
		Matrix4f mat,
		VertexConsumer vc,
		float tailX, float tailY, float tailZ,
		float tipX, float tipY, float tipZ,
		Vector3f right,
		Vector3f up,
		float tipHw,
		float tailHw,
		int tipColor,
		int tailColor
	) {
		float[] rxTip = { right.x * tipHw, up.x * tipHw, -right.x * tipHw, -up.x * tipHw };
		float[] ryTip = { right.y * tipHw, up.y * tipHw, -right.y * tipHw, -up.y * tipHw };
		float[] rzTip = { right.z * tipHw, up.z * tipHw, -right.z * tipHw, -up.z * tipHw };

		float[] rxTail = { right.x * tailHw, up.x * tailHw, -right.x * tailHw, -up.x * tailHw };
		float[] ryTail = { right.y * tailHw, up.y * tailHw, -right.y * tailHw, -up.y * tailHw };
		float[] rzTail = { right.z * tailHw, up.z * tailHw, -right.z * tailHw, -up.z * tailHw };

		for (int i = 0; i < 4; i++) {
			int next = (i + 1) & 3;
			vc.addVertex(mat, tipX + rxTip[i], tipY + ryTip[i], tipZ + rzTip[i]).setColor(tipColor);
			vc.addVertex(mat, tipX + rxTip[next], tipY + ryTip[next], tipZ + rzTip[next]).setColor(tipColor);
			vc.addVertex(mat, tailX + rxTail[next], tailY + ryTail[next], tailZ + rzTail[next]).setColor(tailColor);
			vc.addVertex(mat, tailX + rxTail[i], tailY + ryTail[i], tailZ + rzTail[i]).setColor(tailColor);
		}
	}

	private static int scaleAlpha(int argb, float factor) {
		int a = (argb >>> 24) & 0xFF;
		int scaled = Math.clamp(Math.round(a * factor), 0, 255);
		return (scaled << 24) | (argb & 0x00FFFFFF);
	}

	static RenderPipeline additiveNoDepthPipeline(OitStage oitStage) {
		if (oitStage == null) {
			RenderPipeline cached = additiveClassicPipeline;
			if (cached != null) {
				return cached;
			}
			RenderPipeline created = buildAdditiveNoDepthPipeline(null);
			additiveClassicPipeline = created;
			return created;
		}
		synchronized (ADDITIVE_OIT_PIPELINES) {
			return ADDITIVE_OIT_PIPELINES.computeIfAbsent(oitStage, Sector0WorldRenderer::buildAdditiveNoDepthPipeline);
		}
	}

	private static RenderPipeline buildAdditiveNoDepthPipeline(OitStage oitStage) {
		RenderPipeline.Builder builder = RenderPipeline.builder(RenderPipelines.MATRICES_FOG_SNIPPET)
			.withVertexShader("core/rendertype_lightning")
			.withFragmentShader("core/rendertype_lightning")
			.withVertexBinding(0, DefaultVertexFormat.POSITION_COLOR)
			.withPrimitiveTopology(PrimitiveTopology.QUADS)
			.withDepthStencilState(new DepthStencilState(CompareOp.GREATER_THAN_OR_EQUAL, false));
		return RenderPipelines.finishDynamicPipeline(
			builder,
			"sector0_additive_no_depth",
			true,
			oitStage,
			b -> b.withColorTargetState(new ColorTargetState(BlendFunction.LIGHTNING)),
			b -> b.withShaderDefine("OIT_ADDITIVE"),
			null,
			null
		);
	}

	public static RenderType additiveNoDepthQuads() {
		RenderType cached = additiveNoDepthQuads;
		if (cached != null) {
			return cached;
		}
		RenderType created = RenderType.create(
			"sector0_additive_no_depth",
			RenderSetup.builder(Sector0WorldRenderer::additiveNoDepthPipeline)
				.sortOnUpload()
				.createRenderSetup()
		);
		additiveNoDepthQuads = created;
		return created;
	}

	private static int sampleWorldLight(ClientLevel level, double x, double y, double z) {
		if (level == null || !Double.isFinite(x) || !Double.isFinite(y) || !Double.isFinite(z)) {
			return LightCoordsUtil.FULL_SKY;
		}
		return LightCoordsUtil.getLightCoords(level, BlockPos.containing(x, y, z));
	}

	private static float[] lerpFloatArray(float[] prev, float[] curr, float t) {
		int len = Math.max(prev.length, curr.length);
		if (len == 0) {
			return new float[0];
		}
		float[] out = new float[len];
		for (int i = 0; i < len; i++) {
			float a = i < prev.length ? prev[i] : 0.0f;
			float b = i < curr.length ? curr[i] : 0.0f;
			out[i] = InterpolationMath.lerp(a, b, t);
		}
		return out;
	}
}
