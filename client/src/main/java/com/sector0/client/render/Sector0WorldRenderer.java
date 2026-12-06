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
import java.util.Map;
import java.util.Objects;
import java.util.function.BooleanSupplier;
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
	private static final int TRACER_TIP_COLOR = 0xFFFFF2B8;
	private static final int TRACER_TAIL_COLOR = 0x88FF7A14;

	private static final EnumMap<OitStage, RenderPipeline> ADDITIVE_OIT_PIPELINES = new EnumMap<>(OitStage.class);
	private static volatile RenderPipeline additiveClassicPipeline;
	private static volatile RenderType additiveNoDepthQuads;
	private static volatile long currentFrameTimeNs;
	private static BooleanSupplier flirActiveSupplier = () -> false;
	private static Sector0VfxRenderer vfxRenderer;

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
		return interpolateBracket(entity, va, entity.sampleAtFrameNs(frameTimeNs));
	}

	private static InterpolatedVehiclePose interpolateBracket(
		VehicleClientEntity entity,
		VehicleAssets va,
		SnapshotBracket bracket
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

		RigPose rigPose = new RigPose(
			turretYaw, turretPitch, rcwsYaw, rcwsPitch,
			leftOffsets, rightOffsets, leftTrackDist, rightTrackDist, entity.isTurretDetached()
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
			InterpolatedVehiclePose interp = interpolateBracket(entity, va, bracket);
			double vx = interp.x();
			double vy = interp.y();
			double vz = interp.z();
			Quaternionf chassisRot = interp.chassisRot();
			Map<String, Matrix4f> hullBones = interp.hullBones();

			List<TrackLinkPose> leftLinks = TrackSplineSolver.solve(va.spec().tracksLeft(), interp.leftOffsets(), interp.leftTrackDist());
			List<TrackLinkPose> rightLinks = TrackSplineSolver.solve(va.spec().tracksRight(), interp.rightOffsets(), interp.rightTrackDist());
			int vehicleLight = flirActive ? LightCoordsUtil.FULL_BRIGHT : sampleWorldLight(level, vx, vy + 1.0, vz);
			float unitsPerMeter = va.spec().unitsPerMeter();

			poseStack.pushPose();
			poseStack.translate(vx - cam.x, vy - cam.y, vz - cam.z);
			poseStack.rotate(chassisRot);

			collector.submitCustomGeometry(
				poseStack,
				RenderTypes.entityCutoutCull(va.textureId()),
				(pose, vc) -> {
					emitBones(pose, vc, va.geo(), hullBones, unitsPerMeter, vehicleLight);
					emitTrackLinks(pose, vc, va.leftLinkQuads(), leftLinks, unitsPerMeter, vehicleLight);
					emitTrackLinks(pose, vc, va.rightLinkQuads(), rightLinks, unitsPerMeter, vehicleLight);
				}
			);

			submitHeatOverlays(poseStack, collector, va, hullBones, prev.barrelHeat(), curr.barrelHeat(), alpha);
			poseStack.popPose();

			entity.detachedTurretSim().ifPresent(turret -> submitDetachedTurret(
				poseStack, collector, va, turret, prev.barrelHeat(), curr.barrelHeat(), alpha,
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
			(pose, vc) -> emitBones(pose, vc, va.geo(), turretBones, unitsPerMeter, light)
		);
		submitHeatOverlays(poseStack, collector, va, turretBones, prevHeat, currHeat, stateAlpha);
		poseStack.popPose();
	}

	private static void submitHeatOverlays(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		VehicleAssets va,
		Map<String, Matrix4f> bones,
		float[] prevHeat,
		float[] currHeat,
		float alpha
	) {
		List<WeaponDef> weapons = va.spec().weapons();
		for (int i = 0; i < weapons.size(); i++) {
			WeaponDef weapon = weapons.get(i);
			String heatBoneName = weapon.heatBone();
			if (heatBoneName == null) {
				continue;
			}
			Matrix4f boneHullMat = bones.get(heatBoneName);
			if (boneHullMat == null) {
				continue;
			}
			float hp = i < prevHeat.length ? prevHeat[i] : 0.0f;
			float hc = i < currHeat.length ? currHeat[i] : 0.0f;
			int argb = ThermalGlowColor.glowArgb(InterpolationMath.lerp(hp, hc, alpha));
			if (argb == 0) {
				continue;
			}
			GeoBone bone = va.geo().findBone(heatBoneName).orElse(null);
			if (bone == null || bone.quads().isEmpty()) {
				continue;
			}
			collector.submitCustomGeometry(
				poseStack,
				RenderTypes.debugQuads(),
				(pose, vc) -> emitInflatedHeatBone(pose, vc, bone, boneHullMat, argb)
			);
		}
	}

	private static void emitBones(
		PoseStack.Pose pose,
		VertexConsumer vc,
		GeoModel geo,
		Map<String, Matrix4f> boneMats,
		float unitsPerMeter,
		int packedLight
	) {
		Matrix4f basePose = pose.pose();
		Matrix3f baseNormal = pose.normal();
		Matrix4f worldMat = new Matrix4f();
		Matrix3f normalMat = new Matrix3f();
		Matrix3f boneRot = new Matrix3f();
		Vector3f pos = new Vector3f();
		Vector3f norm = new Vector3f();

		for (GeoBone bone : geo.bones()) {
			Matrix4f boneHullMat = boneMats.get(bone.name());
			if (boneHullMat == null || bone.quads().isEmpty()) {
				continue;
			}
			worldMat.set(basePose).mul(boneHullMat);
			// boneHullMat = diag(-1/u, 1/u, 1/u) * M_geo is conformal with factor 1/u; scaling by u yields unit orthogonal normals.
			boneRot.set(boneHullMat);
			normalMat.set(baseNormal).mul(boneRot).scale(unitsPerMeter);
			emitQuads(vc, bone.quads(), worldMat, normalMat, packedLight, pos, norm);
		}
	}

	private static void emitTrackLinks(
		PoseStack.Pose pose,
		VertexConsumer vc,
		List<BakedQuad> linkQuads,
		List<TrackLinkPose> poses,
		float unitsPerMeter,
		int packedLight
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

		for (TrackLinkPose lp : poses) {
			worldMat.set(basePose).scale(-invU, invU, invU).translate(lp.x(), lp.y(), lp.z()).rotateX(lp.pitchRad());
			normalMat.set(baseNormal).scale(-1.0f, 1.0f, 1.0f).rotateX(lp.pitchRad());
			emitQuads(vc, linkQuads, worldMat, normalMat, packedLight, pos, norm);
		}
	}

	private static void emitQuads(
		VertexConsumer vc,
		List<BakedQuad> quads,
		Matrix4f worldMat,
		Matrix3f normalMat,
		int packedLight,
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
			emitVertex(vc, worldMat, q.v0(), packedLight, norm, pos);
			emitVertex(vc, worldMat, q.v1(), packedLight, norm, pos);
			emitVertex(vc, worldMat, q.v2(), packedLight, norm, pos);
			emitVertex(vc, worldMat, q.v3(), packedLight, norm, pos);
		}
	}

	private static void emitVertex(
		VertexConsumer vc,
		Matrix4f worldMat,
		BakedVertex v,
		int packedLight,
		Vector3f norm,
		Vector3f pos
	) {
		worldMat.transformPosition(pos.set(v.x(), v.y(), v.z()));
		vc.addVertex(
			pos.x, pos.y, pos.z,
			0xFFFFFFFF,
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
		int argb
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

		Matrix4f worldMat = new Matrix4f(pose.pose()).mul(boneHullMat);
		Vector3f pos = new Vector3f();
		for (BakedQuad q : quads) {
			emitInflatedVertex(vc, worldMat, q.v0(), q.nx(), q.ny(), q.nz(), cx, cy, cz, argb, pos);
			emitInflatedVertex(vc, worldMat, q.v1(), q.nx(), q.ny(), q.nz(), cx, cy, cz, argb, pos);
			emitInflatedVertex(vc, worldMat, q.v2(), q.nx(), q.ny(), q.nz(), cx, cy, cz, argb, pos);
			emitInflatedVertex(vc, worldMat, q.v3(), q.nx(), q.ny(), q.nz(), cx, cy, cz, argb, pos);
		}
	}

	private static void emitInflatedVertex(
		VertexConsumer vc,
		Matrix4f worldMat,
		BakedVertex v,
		float nx, float ny, float nz,
		float cx, float cy, float cz,
		int argb,
		Vector3f pos
	) {
		float x = cx + (v.x() - cx) * HEAT_BONE_SCALE + nx * HEAT_NORMAL_PUSH_GEO;
		float y = cy + (v.y() - cy) * HEAT_BONE_SCALE + ny * HEAT_NORMAL_PUSH_GEO;
		float z = cz + (v.z() - cz) * HEAT_BONE_SCALE + nz * HEAT_NORMAL_PUSH_GEO;
		worldMat.transformPosition(pos.set(x, y, z));
		vc.addVertex(pos.x, pos.y, pos.z).setColor(argb);
	}

	private static void emitTracer(
		Matrix4f mat,
		VertexConsumer vc,
		ActiveProjectile p,
		float partialTick,
		Vec3 cam
	) {
		float[] vel = p.velocity();
		float speedSq = vel[0] * vel[0] + vel[1] * vel[1] + vel[2] * vel[2];
		if (speedSq < 1e-4f) {
			return;
		}
		float speed = (float) Math.sqrt(speedSq);
		Vector3f dir = new Vector3f(vel[0] / speed, vel[1] / speed, vel[2] / speed);
		Vector3f refUp = Math.abs(dir.y) > 0.95f ? new Vector3f(0.0f, 0.0f, 1.0f) : new Vector3f(0.0f, 1.0f, 0.0f);
		Vector3f right = dir.cross(refUp, new Vector3f()).normalize();
		Vector3f up = right.cross(dir, new Vector3f()).normalize();

		float tipX = (float) (InterpolationMath.lerp(p.prevX(), p.x(), partialTick) - cam.x);
		float tipY = (float) (InterpolationMath.lerp(p.prevY(), p.y(), partialTick) - cam.y);
		float tipZ = (float) (InterpolationMath.lerp(p.prevZ(), p.z(), partialTick) - cam.z);

		float streakLen = Math.clamp(speed * 0.035f, 1.5f, 12.0f);
		float hw = Math.clamp(p.caliberMm() * 0.0005f, 0.025f, 0.08f);
		float tailX = tipX - dir.x * streakLen;
		float tailY = tipY - dir.y * streakLen;
		float tailZ = tipZ - dir.z * streakLen;

		float[] rx = { right.x * hw, up.x * hw, -right.x * hw, -up.x * hw };
		float[] ry = { right.y * hw, up.y * hw, -right.y * hw, -up.y * hw };
		float[] rz = { right.z * hw, up.z * hw, -right.z * hw, -up.z * hw };

		for (int i = 0; i < 4; i++) {
			int next = (i + 1) & 3;
			vc.addVertex(mat, tipX + rx[i], tipY + ry[i], tipZ + rz[i]).setColor(TRACER_TIP_COLOR);
			vc.addVertex(mat, tipX + rx[next], tipY + ry[next], tipZ + rz[next]).setColor(TRACER_TIP_COLOR);
			vc.addVertex(mat, tailX + rx[next], tailY + ry[next], tailZ + rz[next]).setColor(TRACER_TAIL_COLOR);
			vc.addVertex(mat, tailX + rx[i], tailY + ry[i], tailZ + rz[i]).setColor(TRACER_TAIL_COLOR);
		}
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

	static RenderType additiveNoDepthQuads() {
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
